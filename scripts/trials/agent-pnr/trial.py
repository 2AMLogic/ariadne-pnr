#!/usr/bin/env python3
"""The submission channel of the agent place-and-route trial (#79).

    trial.py stage --design DESIGN --work DIR --baseline DIR
    trial.py judge --work DIR --image IMAGE [--once]
    trial.py supervise --work DIR --container NAME --limit S [--cap N --store DIR --session ID]
    trial.py check-inputs --inputs DIR [--copy DIR]
    trial.py table --work DIR

`stage` copies a design's pinned inputs, checked against the receipt of the
baseline that `scripts/checker/run.py` built, and the request every submission
is judged with. `judge` watches the directory the agent submits into: it takes
a snapshot of each submission, has it judged by tools in a container of their
own, with no network and no credential, and returns the checker's report
alone. `supervise` stops the agent's container at the deadline, at `DONE` or
at the credit cap. `table` prints the ledger as Markdown. The protocol is
`docs/trials/agent-pnr-protocol.md`. Standard library only; the tools run as
programs.
"""

import argparse
import datetime
import fcntl
import hashlib
import json
import os
import re
import shutil
import sqlite3
import stat
import subprocess
import sys
import time
import uuid
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent.parent / "checker"))
import run as checker  # noqa: E402  the baseline's pins and request
import tokens  # noqa: E402

INPUTS = ("input.v", "floorplan.def", "tech.lef", "cells.lef", "cells.lib", "physical.lib")
REQUIRED = ("routed.def", "output.v")
OPTIONAL = ("output.gds",)
# The gate statuses `table` prints as one letter each.
GATES = (
    "inputs_unchanged",
    "def_netlist_agree",
    "equivalence",
    "placement_legal",
    "nets_routed",
    "power_connected",
    "drc_clean",
)
LEVELS = ("L1", "L2", "L3", "L4", "L5", "L6")
LETTER = {"pass": "P", "fail": "F", "unverified": "U"}
# A submission's name; also the name of its snapshot, scratch and report.
ID = re.compile(r"(?!.*\.tmp\Z)[A-Za-z0-9][A-Za-z0-9._-]{0,63}")
# Bytes of each submitted file, and entries of a submission directory, that are read.
LIMITS = {"routed.def": 512 << 20, "output.v": 128 << 20, "output.gds": 1 << 30}
MAX_ENTRIES = 16
MAX_REPORT = 64 << 20
NO_FOLLOW_DIR = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW
NO_FOLLOW_FILE = os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK


def now():
    return datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds").replace("+00:00", "Z")


def digest(path):
    with open(path, "rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def publish(path, text):
    """Write a file whole or not at all."""
    partial = path.with_name(f".{path.name}.partial")
    partial.write_text(text)
    os.replace(partial, path)


def copy_regular(name, directory, target, limit):
    """Copy the regular file `name` of the open `directory`, following no link
    and reading at most `limit` bytes. What was opened is what is checked."""
    try:
        source = os.open(name, NO_FOLLOW_FILE, dir_fd=directory)
    except OSError:
        return {"entry": "unreadable"}
    with os.fdopen(source, "rb") as stream:
        if not stat.S_ISREG(os.fstat(stream.fileno()).st_mode):
            return {"entry": "not a regular file"}
        found, size = hashlib.sha256(), 0
        with open(target, "xb") as out:
            while block := stream.read(1 << 20):
                size += len(block)
                if size > limit:
                    break
                found.update(block)
                out.write(block)
    if size > limit:
        Path(target).unlink()
        return {"entry": f"larger than {limit} bytes"}
    return {"sha256": found.hexdigest(), "bytes": size}


def read_bounded(path, limit, directory=None):
    """The bytes of a regular file someone else wrote, or None."""
    try:
        source = os.open(path, NO_FOLLOW_FILE, dir_fd=directory)
    except OSError:
        return None
    with os.fdopen(source, "rb") as stream:
        if not stat.S_ISREG(os.fstat(stream.fileno()).st_mode):
            return None
        data = stream.read(limit + 1)
    return data if len(data) <= limit else None


def library_gds():
    """The GDS of the standard-cell library the request times against."""
    library = checker.request("top")["metrics"]["sta"]["cell_library"]
    pdk = checker.pdk_root() / checker.MANIFEST["pdk"]["name"]
    return pdk / "libs.ref" / library / "gds" / f"{library}.gds"


def against_receipt(inputs, receipt):
    """Refuse an input that is not the one the baseline was judged on."""
    pins = json.loads(receipt.read_text())["sha256"]
    bad = [name for name in INPUTS if pins.get(name) != digest(inputs / name)]
    if bad:
        sys.exit(f"{receipt}: the baseline recorded another SHA-256 for {', '.join(bad)}")


def stage(design, work, baseline):
    """Copy the design's inputs into the trial and write its request."""
    spec = checker.MANIFEST["designs"][design]
    judged = Path(baseline).resolve() / design
    pdk = checker.pdk_root() / checker.MANIFEST["pdk"]["name"]
    inputs = work / "inputs"
    inputs.mkdir(parents=True, exist_ok=True)
    for name in ("input.v", "floorplan.def", "physical.lib"):
        shutil.copyfile(judged / "submission" / name, inputs / name)
    for name, entry in checker.MANIFEST["pdk"]["files"].items():
        shutil.copyfile(pdk / entry["path"], inputs / name)
        checker.pinned(inputs / name, entry["sha256"])
    against_receipt(inputs, judged / "baseline.json")
    gds = library_gds()
    shutil.copyfile(gds, inputs / gds.name)
    files = {name: digest(inputs / name) for name in (*INPUTS, gds.name)}
    (inputs / "pins.json").write_text(
        json.dumps({"design": design, "top": spec["top"], "files": dict(sorted(files.items()))}, indent=2) + "\n"
    )
    (inputs / "request.json").write_text(json.dumps(checker.request(spec["top"]), indent=2) + "\n")
    for directory in ("out/submit", "reports", "frozen", "judge"):
        (work / directory).mkdir(parents=True, exist_ok=True)
    print(json.dumps({"design": design, "top": spec["top"], "files": files}, indent=2))


def snapshot_of(frozen):
    """Where the record of a snapshot is kept: apart from the snapshots, so
    that no submission's name can be another's record."""
    return frozen.parent.parent / "snapshots" / f"{frozen.name}.json"


def freeze(submission, frozen):
    """Take a host-owned snapshot of a submission, returning its files by digest
    and size. Only the files a submission may hold are read. The snapshot
    appears whole, with what was found under `snapshots/` beside `frozen/`."""
    meta = snapshot_of(frozen)
    partial = meta.with_suffix(".partial")
    meta.parent.mkdir(parents=True, exist_ok=True)
    frozen.parent.mkdir(parents=True, exist_ok=True)
    shutil.rmtree(partial, ignore_errors=True)
    partial.mkdir(parents=True)
    files = {}
    directory = os.open(submission, NO_FOLLOW_DIR)
    try:
        names = []
        with os.scandir(directory) as entries:
            for entry in entries:
                names.append(entry.name)
                if len(names) > MAX_ENTRIES:
                    break
        if len(names) > MAX_ENTRIES:
            files = {"(directory)": {"entry": f"holding more than {MAX_ENTRIES} entries"}}
            names = []
        for name in sorted(names):
            mode = os.stat(name, dir_fd=directory, follow_symlinks=False).st_mode
            if not stat.S_ISREG(mode):
                files[name] = {"entry": "symlink" if stat.S_ISLNK(mode) else "not a regular file"}
            elif name in LIMITS:
                files[name] = copy_regular(name, directory, partial / name, LIMITS[name])
            else:
                files[name] = {"entry": "not a submission file"}
        arrived = os.fstat(directory).st_ctime
    finally:
        os.close(directory)
    publish(meta, json.dumps({"arrived": arrived, "files": files}))
    os.rename(partial, frozen)
    return files


def check_inputs(inputs, copy=None):
    """Refuse an input whose digest differs from `pins.json`; with `copy`, check
    the agent's copy of the inputs too, which may hold nothing else."""
    pins = json.loads((inputs / "pins.json").read_text())["files"]
    bad = [name for name, expected in pins.items() if digest(inputs / name) != expected]
    if bad:
        sys.exit(f"{inputs}: SHA-256 differs from pins.json for {', '.join(bad)}")
    if copy:
        allowed = {*pins, "pins.json", "request.json"}
        bad = sorted(p.name for p in copy.iterdir()
                     if p.name not in allowed or p.is_symlink() or not p.is_file())
        bad += [name for name, expected in pins.items() if name not in bad
                and (not (copy / name).is_file() or digest(copy / name) != expected)]
        if bad:
            sys.exit(f"{copy}: not the pinned inputs: {', '.join(bad)}")
    return sorted(pins)


def request(inputs, layout):
    """The baseline's request; without a layout, without the stack that needs one."""
    document = json.loads((inputs / "request.json").read_text())
    if not layout:
        document["submission"].pop("gds", None)
        document.pop("stack", None)
    return document


def sandbox(image, scratch, references, command, timeout):
    """Run a tool on participant-authored files, in a container of its own: no
    network, no credential, nothing of the host's environment, the reference
    files read-only and one scratch directory. Returns the exit status, or
    None at the timeout; the output is in `tool.log` of the scratch."""
    pdk = checker.pdk_root().resolve()
    name = f"agent-pnr-judge-{uuid.uuid4().hex[:12]}"
    mounts = ["--volume", f"{scratch}:/scratch", "--volume", f"{pdk}:{pdk}:ro"]
    for target, source in references.items():
        mounts += ["--volume", f"{source}:/scratch/{target}:ro"]
    environment = ["HOME=/tmp", "TMPDIR=/tmp", "COLUMNS=1000",
                   f"PDK={checker.MANIFEST['pdk']['name']}", f"PDK_ROOT={pdk}"]
    argv = ["docker", "run", "--rm", "--name", name, "--network", "none", "--cap-drop", "ALL",
            "--security-opt", "no-new-privileges", "--read-only", "--tmpfs", "/tmp:exec,size=4g",
            "--pids-limit", "512", "--cpus", "2", "--memory", "8g", "--memory-swap", "8g",
            "--ulimit", f"fsize={4 << 30}", "--user", f"{os.getuid()}:{os.getgid()}", "--workdir", "/scratch"]
    for value in environment:
        argv += ["--env", value]
    argv += [*mounts, image, "sh", "-c", 'exec "$@" >tool.log 2>&1', "sh", *command]
    try:
        status = subprocess.run(argv, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=timeout).returncode
    except subprocess.TimeoutExpired:
        subprocess.run(["docker", "kill", name], capture_output=True)
        return None
    if status == 125:
        sys.exit(f"docker could not run {image}: a harness fault, not the submission's")
    return status


def extract_spef(image, inputs, scratch, timeout):
    """OpenRCX on the submitted DEF. The agent gets the status alone."""
    references = {name: inputs / name for name in ("tech.lef", "cells.lef")}
    references["extract-def.tcl"] = HERE / "extract-def.tcl"
    variables = {"TECH": "tech.lef", "CELLS": "cells.lef", "DEF": "routed.def",
                 "RULES": checker.TOOLS["rcx_rules"], "OUT": "output.spef"}
    command = ["env", *(f"OPENROAD_TRIAL_{k}={v}" for k, v in variables.items()),
               "openroad", "-no_init", "-exit", "extract-def.tcl"]
    status = sandbox(image, scratch, references, command, timeout)
    if status is None:
        return {"status": "timeout"}
    spef = scratch / "output.spef"
    if status != 0 or spef.is_symlink() or not spef.is_file():
        return {"status": "failed"}
    return {"status": "written", "sha256": digest(spef)}


def summarize(report):
    gates = {
        gate["name"]: {
            "status": gate["status"],
            "codes": sorted({f["code"] for c in gate["checks"] for f in c["findings"]}),
        }
        for gate in report["gates"]
    }
    metrics = {
        m["name"]: {
            "status": m["status"], "value": m.get("value"),
            "codes": sorted({f["code"] for f in m.get("findings", [])}),
        }
        for m in report["metrics"]
    }
    return gates, metrics


def level(gates, layout):
    """The protocol's level of a judged submission; `layout`: a GDS was judged."""
    def passed(*names):
        return all(gates.get(name, {}).get("status") == "pass" for name in names)

    if not passed("inputs_unchanged", "def_netlist_agree", "equivalence"):
        return "L1"
    if not passed("placement_legal"):
        return "L2"
    if not passed("nets_routed", "power_connected"):
        return "L3"
    if not layout:
        return "L4"
    return "L6" if passed("drc_clean") else "L5"


def judge_one(work, submission, image, timeout):
    """Judge one submission; every way out of this publishes a report."""
    name = submission.name
    frozen = work / "frozen" / name
    scratch = work / "judge" / name
    seen = now()
    # A snapshot with no ledger row is one an interruption left: judge it.
    unread = None
    try:
        if not frozen.is_dir():
            freeze(submission, frozen)
        snapshot = json.loads(snapshot_of(frozen).read_text())
        files, arrived = snapshot["files"], snapshot["arrived"]
    except OSError as error:
        print(f"{name}: {error!r}", file=sys.stderr)
        unread, files, arrived = type(error).__name__, {}, time.time()
    record = {
        "record": "submission", "id": name,
        "renamed_at": datetime.datetime.fromtimestamp(arrived, datetime.timezone.utc)
        .isoformat(timespec="seconds").replace("+00:00", "Z"),
        "seen_at": seen, "files": files,
    }
    shutil.rmtree(scratch, ignore_errors=True)
    scratch.mkdir(parents=True)
    report_dir = work / "reports" / name
    report_dir.mkdir(parents=True, exist_ok=True)
    started = time.monotonic()

    def finish(verdict, reason=None, report=None, **extra):
        record.update(verdict=verdict, seconds=round(time.monotonic() - started, 1), judged_at=now(), **extra)
        if reason:
            record["reason"] = reason
        if report is None:
            report = {"trial": "agent-pnr", "id": name, "verdict": verdict, "reason": reason,
                      "required": list(REQUIRED), "optional": list(OPTIONAL)}
        publish(report_dir / "report.json", json.dumps(report, indent=2) + "\n")
        return record

    def invalid(reason):
        return finish("invalid", reason, gates={}, metrics={})

    if unread:
        return invalid(f"the submission could not be read: {unread}")

    problems = [f"{n} is missing" for n in REQUIRED if n not in files]
    problems += [f"{n[:80]} is {f['entry']}" for n, f in files.items() if "entry" in f]
    if problems:
        return invalid("; ".join(problems[:8]))
    try:
        # A scratch for each tool: what one leaves behind, the next never sees.
        extraction, checking = scratch / "extract", scratch / "check"
        for directory in (extraction, checking):
            directory.mkdir()
        shutil.copyfile(frozen / "routed.def", extraction / "routed.def")
        for file in files:
            shutil.copyfile(frozen / file, checking / file)
        inputs = work / "inputs"
        layout = "output.gds" in files
        record["request"] = "with_stack" if layout else "def_only"
        record["spef"] = extract_spef(image, inputs, extraction, timeout)
        document = request(inputs, layout)
        if record["spef"]["status"] == "written":
            shutil.copyfile(extraction / "output.spef", checking / "output.spef")
        else:
            document["submission"].pop("spef", None)
        judged = scratch / "request.json"
        judged.write_text(json.dumps(document, indent=2) + "\n")
        references = {n: inputs / n for n in INPUTS}
        references["request.json"] = judged
        status = sandbox(image, checking, references,
                         ["ariadne-check", "request.json", "--output", "report.json"], timeout)
        if status is None:
            return invalid(f"the checker did not finish within {timeout} s")
        data = read_bounded(checking / "report.json", MAX_REPORT)
        if data is None:
            return invalid(f"the checker exited {status} without a report")
        report = json.loads(data)
        gates, metrics = summarize(report)
        return finish(report["verdict"], report=report, exit=status, gates=gates, metrics=metrics,
                      level=level(gates, layout))
    except Exception as error:  # the type alone: a message can hold host paths
        print(f"{name}: {error!r}", file=sys.stderr)
        return invalid(f"the judge failed: {type(error).__name__}")


def read_ledger(work):
    path = work / "ledger.jsonl"
    if not path.exists():
        return []
    rows = []
    for line in path.read_text().splitlines():
        try:
            rows.append(json.loads(line))
        except json.JSONDecodeError:
            pass  # a row an interruption cut short; its submission is judged again
    return rows


def append(work, record):
    with open(work / "ledger.jsonl", "a+b") as ledger:
        fcntl.flock(ledger, fcntl.LOCK_EX)
        end = ledger.seek(0, os.SEEK_END)
        if end:
            ledger.seek(end - 1)
            if ledger.read(1) != b"\n":
                ledger.write(b"\n")
        ledger.write((json.dumps(record, sort_keys=True) + "\n").encode())


def recorded(work, kind):
    return [r for r in read_ledger(work) if r.get("record") == kind]


def open_out(work, *below):
    """A directory under `out/`, which the agent writes: no link is followed."""
    directory = os.open(work / "out", NO_FOLLOW_DIR)
    for name in below:
        try:
            inner = os.open(name, NO_FOLLOW_DIR, dir_fd=directory)
        finally:
            os.close(directory)
        directory = inner
    return directory


def pending(work):
    """Submissions not yet judged, oldest first."""
    judged = {r["id"] for r in recorded(work, "submission")}
    directory = open_out(work, "submit")
    found = []
    try:
        with os.scandir(directory) as entries:
            for entry in entries:
                if ID.fullmatch(entry.name) and entry.is_dir(follow_symlinks=False) and entry.name not in judged:
                    found.append((entry.stat(follow_symlinks=False).st_ctime, entry.name))
    finally:
        os.close(directory)
    return [work / "out" / "submit" / name for _, name in sorted(found)]


def done_marker(work):
    """What `out/DONE` names, or None while there is none."""
    directory = open_out(work)
    try:
        data = read_bounded("DONE", 256, directory)
    finally:
        os.close(directory)
    return None if data is None else data.decode("utf-8", "replace").strip()


def judge(work, image, args):
    while True:
        # Read how the run stands before listing: what was submitted before it
        # ended is then in the list, and is judged before the run is closed.
        stopped = bool(recorded(work, "stopped"))
        done = done_marker(work)
        for submission in pending(work):
            record = judge_one(work, submission, image, args.timeout)
            append(work, record)
            print(json.dumps({k: record.get(k) for k in ("id", "verdict", "level", "seconds", "reason")}), flush=True)
        if done and not recorded(work, "done"):
            known = any(r["id"] == done for r in recorded(work, "submission"))
            append(work, {"record": "done", "id": done[:64], "at": now(), "judged": known})
        if args.once or done or stopped:
            return
        time.sleep(args.poll)


def credits_since(args, since):
    """Plan credits spent since `since`; raises when they cannot be known."""
    report = tokens.usage(args.store, args.session, args.directory, since, None)
    if not report["sessions"]:
        raise LookupError("the store holds no such session")
    if None in report["credits"].values():
        raise LookupError("a model has no credit multipliers")
    return sum(report["credits"].values()), report["turns"]


def running(container):
    """Whether the container runs; True when that cannot be established."""
    found = subprocess.run(["docker", "inspect", "--format", "{{.State.Running}}", container],
                           capture_output=True, text=True, timeout=60)
    if found.returncode and "no such" in found.stderr.lower():
        return False
    return found.stdout.strip() != "false"


def stop(container):
    """Stop the container, returning only once it is seen not to run."""
    for command in (["docker", "stop", "--time", "10", container], ["docker", "kill", container]):
        try:
            subprocess.run(command, capture_output=True, timeout=60)
            if not running(container):
                return True
        except (OSError, subprocess.TimeoutExpired):
            pass
    return False


def supervise(work, args):
    """Stop the agent's container at the deadline, at `DONE`, at the credit cap
    or when its spending cannot be read, whatever the judge is doing."""
    start = subprocess.run(["docker", "inspect", "--format", "{{.State.StartedAt}}", args.container],
                           capture_output=True, text=True, check=True).stdout.strip()
    since = re.sub(r"\.\d+", "", start)
    deadline = tokens.instant(since) / 1000 + args.limit
    reason, spent = None, None
    try:
        while reason is None:
            if args.cap:
                try:
                    spent, turns = credits_since(args, since)
                    if spent >= args.cap:
                        reason = "credit cap"
                    elif not turns and time.time() - tokens.instant(since) / 1000 > args.grace:
                        reason = "accounting unavailable"
                except (OSError, LookupError, ValueError, sqlite3.Error):
                    # The agent's session may not exist yet at the launch.
                    if time.time() - tokens.instant(since) / 1000 > args.grace:
                        reason = "accounting unavailable"
            if time.time() >= deadline:
                reason = "time limit"
            elif done_marker(work):
                reason = reason or "done"
            elif not running(args.container):
                reason = reason or "the container ended"
            if reason is None:
                time.sleep(args.poll)
    finally:
        while not stop(args.container):
            print(f"{args.container} is still running; trying again", file=sys.stderr, flush=True)
            time.sleep(args.poll)
        append(work, {"record": "stopped", "at": now(), "reason": reason or "the supervisor failed",
                      "credits": spent, "cap": args.cap})


def table(work, args):
    """The ledger as Markdown: one row per submission, then how the run ended."""
    rows = [r for r in read_ledger(work) if r.get("record") == "submission"]
    print("| id | received, UTC | s | verdict | level | request | " + " | ".join(GATES) + " | area, um^2 | wirelength, um |")
    print("|---|---|---|---|---|---|" + "---|" * len(GATES) + "---|---|")
    for r in rows[-args.limit:]:
        gates = r.get("gates", {})
        cells = [LETTER.get(gates.get(name, {}).get("status"), "-") for name in GATES]
        values = []
        for name in ("cell_area_um2", "routed_wirelength_um"):
            metric = r.get("metrics", {}).get(name, {})
            values.append(str(metric["value"]) if metric.get("status") == "measured" else "-")
        print(f"| {r['id']} | {r['renamed_at'][11:19]} | {r['seconds']} | {r['verdict']} | {r.get('level', '-')} "
              f"| {r.get('request', '-')} | " + " | ".join(cells) + " | " + " | ".join(values) + " |")
    if len(rows) > args.limit:
        print(f"\n{len(rows) - args.limit} earlier submissions are in `ledger.jsonl`.")
    for r in read_ledger(work):
        if r.get("record") == "done":
            missing = "" if r.get("judged", True) else " No result is recorded under that name."
            print(f"\n`DONE` named {r['id']} at {r['at']}.{missing}")
        if r.get("record") == "stopped":
            spent = "unknown" if r.get("credits") is None else f"{r['credits']:.0f}"
            print(f"\nStopped at {r['at']}: {r['reason']}. Credits: {spent}, cap: {r.get('cap') or 'none'}.")


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    commands = parser.add_subparsers(dest="command", required=True)
    stage_parser = commands.add_parser("stage")
    stage_parser.add_argument("--design", choices=sorted(checker.MANIFEST["designs"]), required=True)
    stage_parser.add_argument("--work", type=Path, required=True)
    stage_parser.add_argument("--baseline", type=Path, required=True, help="the work directory of `run.py baseline`")
    judge_parser = commands.add_parser("judge")
    judge_parser.add_argument("--work", type=Path, required=True)
    judge_parser.add_argument("--image", required=True, help="the judging image of `container.sh judge-image`")
    judge_parser.add_argument("--once", action="store_true", help="judge what is waiting and exit")
    judge_parser.add_argument("--timeout", type=int, default=7200, help="seconds for each tool")
    judge_parser.add_argument("--poll", type=float, default=2.0, help="seconds between looks at the spool")
    watch = commands.add_parser("supervise")
    watch.add_argument("--work", type=Path, required=True)
    watch.add_argument("--container", required=True)
    watch.add_argument("--limit", type=int, required=True, help="seconds from the container's start")
    watch.add_argument("--poll", type=float, default=10.0, help="seconds between looks")
    watch.add_argument("--cap", type=float, help="plan credits that stop the run")
    watch.add_argument("--store", type=Path, help="the harness's session store, for the cap")
    watch.add_argument("--session", action="append", default=[], help="a session id in the store; repeatable")
    watch.add_argument("--directory", action="append", default=[], help="a directory the store attributes sessions to")
    watch.add_argument("--grace", type=int, default=600, help="seconds the accounting may stay empty")
    table_parser = commands.add_parser("table")
    table_parser.add_argument("--work", type=Path, required=True)
    table_parser.add_argument("--limit", type=int, default=200, help="rows before the ledger is summarized")
    check_parser = commands.add_parser("check-inputs")
    check_parser.add_argument("--inputs", type=Path, required=True)
    check_parser.add_argument("--copy", type=Path, help="the agent's copy of the inputs")
    args = parser.parse_args()
    if args.command == "stage":
        return stage(args.design, args.work.resolve(), args.baseline)
    if args.command == "check-inputs":
        print(", ".join(check_inputs(args.inputs, args.copy)))
        return
    if args.command == "judge":
        return judge(args.work.resolve(), args.image, args)
    if args.command == "supervise":
        if args.cap and not (args.store and (args.session or args.directory)):
            parser.error("--cap needs --store and --session or --directory")
        return supervise(args.work.resolve(), args)
    return table(args.work.resolve(), args)


if __name__ == "__main__":
    main()
