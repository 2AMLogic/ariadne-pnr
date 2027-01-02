#!/usr/bin/env python3
"""The submission channel of the agent place-and-route trial (#79).

    trial.py stage --design DESIGN --work DIR --baseline DIR
    trial.py judge --work DIR --image IMAGE [--once]
    trial.py supervise --work DIR --container NAME --limit S [--cap N --meter DIR | --cap N --store DIR --session ID]
    trial.py check-inputs --inputs DIR [--copy DIR]
    trial.py table --work DIR

`stage` copies a design's pinned inputs, checked against the receipt of the
baseline that `scripts/checker/run.py` built, and the request every submission
is judged with. `judge` watches the directory the agent submits into: it takes
a snapshot of each submission, has it judged by tools in a container of their
own, with no network and no credential, and returns the checker's report
alone. `supervise` stops the agent's container at the deadline, at `DONE` or
at the credit cap, counted from the proxy's meter, which the agent cannot
reach, or from the harness's store. `table` prints the ledger as Markdown. The protocol is
`docs/trials/agent-pnr-protocol.md`. Standard library only; the tools run as
programs.
"""

import argparse
import datetime
import errno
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
import tempfile
import time
import uuid
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent.parent / "checker"))
import run as checker  # noqa: E402  the baseline's pins and request
import tokens  # noqa: E402
from budget import Budget, SETTLE  # noqa: E402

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
MAX_DONE = 256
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
    """Read a regular file, with one extra byte to detect overflow."""
    try:
        source = os.open(path, NO_FOLLOW_FILE, dir_fd=directory)
    except OSError:
        return None
    with os.fdopen(source, "rb") as stream:
        if not stat.S_ISREG(os.fstat(stream.fileno()).st_mode):
            return None
        return stream.read(limit + 1)


def library_gds(document):
    """The GDS of the standard-cell library the request times against."""
    library = document["metrics"]["sta"]["cell_library"]
    pdk = checker.pdk_root() / checker.MANIFEST["pdk"]["name"]
    return pdk / "libs.ref" / library / "gds" / f"{library}.gds"


def against_receipt(inputs, receipt):
    """Refuse an input that is not the one the baseline was judged on."""
    pins = json.loads(receipt.read_text())["sha256"]
    bad = [name for name in (*INPUTS, "request.json") if pins.get(name) != digest(inputs / name)]
    if bad:
        sys.exit(f"{receipt}: the baseline recorded another SHA-256 for {', '.join(bad)}")


def stage(design, work, baseline):
    """Copy the design's inputs and request from the verified baseline."""
    spec = checker.MANIFEST["designs"][design]
    judged = Path(baseline).resolve() / design
    pdk = checker.pdk_root() / checker.MANIFEST["pdk"]["name"]
    work.mkdir(parents=True, exist_ok=True)
    if any(work.iterdir()):
        sys.exit(f"{work}: stage needs a fresh trial directory")
    with tempfile.TemporaryDirectory(dir=work, prefix=".stage-") as partial:
        inputs = Path(partial)
        for name in ("input.v", "floorplan.def", "physical.lib", "request.json"):
            shutil.copyfile(judged / "submission" / name, inputs / name)
        for name, entry in checker.MANIFEST["pdk"]["files"].items():
            shutil.copyfile(pdk / entry["path"], inputs / name)
            checker.pinned(inputs / name, entry["sha256"])
        against_receipt(inputs, judged / "baseline.json")
        document = request(inputs, layout=True)
        if document["top"] != spec["top"]:
            sys.exit(f"{judged}: the baseline request names a different top module")
        gds = library_gds(document)
        shutil.copyfile(gds, inputs / gds.name)
        files = {name: digest(inputs / name) for name in (*INPUTS, gds.name, "request.json")}
        (inputs / "pins.json").write_text(
            json.dumps({"design": design, "top": spec["top"], "files": files}, indent=2, sort_keys=True) + "\n"
        )
        inputs.rename(work / "inputs")
    for directory in ("out/submit", "reports", "frozen", "judge"):
        (work / directory).mkdir(parents=True, exist_ok=True)
    print(json.dumps({"design": design, "top": spec["top"], "files": files}, indent=2))


def snapshot_of(frozen):
    """Where the record of a snapshot is kept: apart from the snapshots, so
    that no submission's name can be another's record."""
    return frozen.parent.parent / "snapshots" / f"{frozen.name}.json"


def freeze(spool, frozen):
    """Take a host-owned snapshot of a submission, returning its files by digest
    and size. Only the files a submission may hold are read. The snapshot
    appears whole, with what was found under `snapshots/` beside `frozen/`.
    Open the submission by name within the spool used for discovery."""
    directory = os.open(frozen.name, NO_FOLLOW_DIR, dir_fd=spool)
    try:
        meta = snapshot_of(frozen)
        partial = meta.with_suffix(".partial")
        meta.parent.mkdir(parents=True, exist_ok=True)
        frozen.parent.mkdir(parents=True, exist_ok=True)
        shutil.rmtree(partial, ignore_errors=True)
        partial.mkdir()
        files = {}
        arrived = os.fstat(directory).st_ctime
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
            try:
                mode = os.stat(name, dir_fd=directory, follow_symlinks=False).st_mode
            except FileNotFoundError:
                files[name] = {"entry": "unreadable"}
                continue
            if not stat.S_ISREG(mode):
                files[name] = {"entry": "symlink" if stat.S_ISLNK(mode) else "not a regular file"}
            elif name in LIMITS:
                files[name] = copy_regular(name, directory, partial / name, LIMITS[name])
            else:
                files[name] = {"entry": "not a submission file"}
    finally:
        os.close(directory)
    publish(meta, json.dumps({"arrived": arrived, "files": files}))
    os.rename(partial, frozen)
    return files


def check_inputs(inputs, copy=None):
    """Refuse an input whose digest differs from `pins.json`; with `copy`, check
    the agent's copy of the inputs too, which may hold nothing else."""
    pins = json.loads((inputs / "pins.json").read_text())["files"]
    bad = [name for name, expected in pins.items()
           if not (inputs / name).is_file() or digest(inputs / name) != expected]
    if bad:
        sys.exit(f"{inputs}: SHA-256 differs from pins.json for {', '.join(bad)}")
    if copy:
        if "request.json" not in pins:
            sys.exit(f"{inputs}: request.json has no pin; stage from the baseline receipt")
        expected = {**pins, "pins.json": digest(inputs / "pins.json")}
        actual = {p.name: p for p in copy.iterdir()}
        bad = sorted(actual.keys() - expected.keys())
        for name, pin in expected.items():
            path = actual.get(name)
            if path is None or path.is_symlink() or not path.is_file() or digest(path) != pin:
                bad.append(name)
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
    references["extract-def.tcl"] = checker.HERE / "extract-spef-def.tcl"
    command = [
        "env",
        "OPENROAD_CHECKER_TECH_LEF=tech.lef",
        "OPENROAD_CHECKER_CELL_LEF=cells.lef",
        "OPENROAD_CHECKER_DEF=routed.def",
        f"OPENROAD_CHECKER_RULES={checker.TOOLS['rcx_rules']}",
        "OPENROAD_CHECKER_OUT=output.spef",
        "openroad", "-no_init", "-exit", "extract-def.tcl",
    ]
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
            "checks": {check["name"]: check["status"] for check in gate["checks"]},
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

    def passed_check(gate, check):
        return gates.get(gate, {}).get("checks", {}).get(check) == "pass"

    if not passed("inputs_unchanged", "def_netlist_agree", "equivalence"):
        return "L1"
    if not passed("placement_legal"):
        return "L2"
    if not (passed_check("nets_routed", "wired") and passed_check("power_connected", "pins")):
        return "L3"
    if not layout or not all(passed_check(gate, "klt_components")
                             for gate in ("nets_routed", "power_connected")):
        return "L4"
    return "L6" if passed("drc_clean") else "L5"


def judge_one(work, name, spool, image, timeout):
    """Judge one submission; every way out of this publishes a report."""
    frozen = work / "frozen" / name
    scratch = work / "judge" / name
    seen = now()
    # A snapshot with no ledger row is one an interruption left: judge it.
    unread = None
    try:
        if not frozen.is_dir():
            if spool is None:
                raise FileNotFoundError("accepted snapshot is missing")
            freeze(spool, frozen)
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
        if len(data) > MAX_REPORT:
            return invalid(f"the checker report exceeded {MAX_REPORT} bytes")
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


def pending(work, spool, judged):
    """Names to judge, oldest first, including accepted host snapshots."""
    found = {}
    frozen = work / "frozen"
    if frozen.is_dir():
        for entry in frozen.iterdir():
            if entry.name not in judged and ID.fullmatch(entry.name) and entry.is_dir():
                found[entry.name] = json.loads(snapshot_of(entry).read_text())["arrived"]
    if spool is not None:
        with os.scandir(spool) as entries:
            for entry in entries:
                if entry.name in judged or entry.name in found or not ID.fullmatch(entry.name):
                    continue
                try:
                    info = entry.stat(follow_symlinks=False)
                except FileNotFoundError:
                    continue
                if stat.S_ISDIR(info.st_mode):
                    found[entry.name] = info.st_ctime
    return sorted(found, key=lambda name: (found[name], name))


def done_marker(work):
    """What `out/DONE` names, or None while there is none."""
    try:
        directory = open_out(work)
    except FileNotFoundError:
        return None
    try:
        data = read_bounded("DONE", MAX_DONE, directory)
    finally:
        os.close(directory)
    if data is None:
        return None
    return "" if len(data) > MAX_DONE else data.decode("utf-8", "replace").strip()


def judge(work, image, args):
    # A restarted judge may reuse snapshots once the earlier process is gone.
    lock = os.open(work / "judge", NO_FOLLOW_DIR)
    try:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            sys.exit(f"{work}: another judge is active")
        return judge_loop(work, image, args)
    finally:
        os.close(lock)


def judge_loop(work, image, args):
    while True:
        rows = read_ledger(work)
        previous = next((r for r in rows if r.get("record") == "done"), None)
        if previous is not None:
            if not previous.get("judged", True):
                sys.exit(previous.get("reason", "incomplete run: DONE has no scored submission"))
            return
        submissions = {r["id"]: r for r in rows if r.get("record") == "submission"}
        # Read how the run stands before listing: what was submitted before it
        # ended is then in the list, and is judged before the run is closed.
        stopped = any(r.get("record") == "stopped" for r in rows)
        done = done_marker(work)
        try:
            spool = open_out(work, "submit")
        except OSError as error:
            if error.errno not in (errno.ENOENT, errno.ENOTDIR, errno.ELOOP):
                raise
            spool = None  # Accepted snapshots still belong to this run.
        try:
            for name in pending(work, spool, submissions):
                record = judge_one(work, name, spool, image, args.timeout)
                append(work, record)
                submissions[name] = record
                print(json.dumps({k: record.get(k) for k in ("id", "verdict", "level", "seconds", "reason")}), flush=True)
        finally:
            if spool is not None:
                os.close(spool)
        if done is not None:
            final_id = done if ID.fullmatch(done) else None
            scored = submissions.get(final_id, {}).get("level") in LEVELS
            result = {"record": "done", "id": final_id, "at": now(), "judged": scored}
            if not scored:
                result["reason"] = "incomplete run: DONE does not name a scored submission"
            append(work, result)
            if not scored:
                sys.exit(result["reason"])
            return
        if args.once or stopped:
            return
        time.sleep(args.poll)


class IncompleteAccounting(LookupError):
    """A turn was recorded but its cost is unknown."""


def credits_since(args, since):
    """Plan credits spent since `since`, from the proxy's meter or the store;
    raises when they cannot be known."""
    if args.meter:
        report = tokens.metered(args.meter, since, None)
    else:
        report = tokens.usage(args.store, args.session, args.directory, since, None)
    if not report["sessions"]:
        raise LookupError("no turn of this run is on record")
    if report["incomplete_turns"]:
        raise IncompleteAccounting("an assistant turn has incomplete token counts")
    if None in report["credits"].values():
        raise IncompleteAccounting("a model has no credit multipliers")
    return sum(report["credits"].values()), report["turns"]


def settled(args, since, spent, wait):
    """Credits once no turn is in flight, or `wait` seconds have passed. The
    proxy reads an answer to its usage even after the harness stops reading it,
    so the cost of the last turn arrives after the stop."""
    if not args.meter:
        return spent
    deadline = time.monotonic() + wait
    while True:
        try:
            report = tokens.metered(args.meter, since, None)
        except (OSError, ValueError):
            return None
        if not report.get("in_flight"):
            known = report["sessions"] and not report["incomplete_turns"] and None not in report["credits"].values()
            return sum(report["credits"].values()) if known else None
        if time.monotonic() >= deadline:
            return None
        time.sleep(1)


def settled_budget(budget, wait):
    state = budget.drained(wait)
    if state["reason"] is None:
        return {"reason": "accounting unavailable", "credits": None}
    unknown = state["unknown"] or state["reserved"]
    result = {"reason": state["reason"], "credits": None if unknown else state["charged"] / tokens.CREDIT_SCALE,
              "bounded_turns": state["bounded_turns"]}
    if state["reserved"]:
        result["reserved_credits"] = state["reserved"] / tokens.CREDIT_SCALE
        if not state["unknown"]:
            result["credit_upper_bound"] = (state["charged"] + state["reserved"]) / tokens.CREDIT_SCALE
    return result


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
    started_at = tokens.instant(since) / 1000
    deadline = started_at + args.limit
    reason, spent = None, None
    metered = False
    budget = Budget(args.meter) if args.meter else None
    if budget and not budget.path.exists():
        budget = None  # historical meter and store runs have no admission controller
    try:
        while reason is None:
            grace_expired = time.time() - started_at > args.grace
            if budget:
                try:
                    state = budget.state()
                    reason = state["reason"]
                    if args.cap is not None and state["cap"] / tokens.CREDIT_SCALE != args.cap:
                        reason = "proxy cap differs from supervisor cap"
                    elif reason is None and state["charged"] >= state["cap"]:
                        reason = "credit cap"
                    elif reason is None and grace_expired and not (state["charged"] or state["reserved"]):
                        reason = "accounting unavailable"
                except sqlite3.Error:
                    reason = "accounting unavailable"
            elif args.cap:
                try:
                    spent, turns = credits_since(args, since)
                    metered = metered or bool(turns)
                    if spent >= args.cap:
                        reason = "credit cap"
                    elif not turns and (metered or grace_expired):
                        reason = "accounting unavailable"
                        spent = None
                except IncompleteAccounting:
                    reason, spent = "accounting unavailable", None
                except (OSError, LookupError, ValueError, sqlite3.Error):
                    # The agent's session may not exist yet at the launch.
                    if metered or grace_expired:
                        reason, spent = "accounting unavailable", None
            if time.time() >= deadline:
                reason = reason or "time limit"
            elif done_marker(work) is not None:
                reason = reason or "done"
            elif not running(args.container):
                reason = reason or "the container ended"
            if reason is None:
                time.sleep(args.poll)
    finally:
        reason = reason or "the supervisor failed"
        if budget:
            try:
                reason = budget.stop(reason)  # fence admissions before stopping the client
            except sqlite3.Error:
                reason = "accounting unavailable"
        while not stop(args.container):
            print(f"{args.container} is still running; trying again", file=sys.stderr, flush=True)
            time.sleep(args.poll)
        if budget:
            try:
                result = settled_budget(budget, SETTLE)
            except sqlite3.Error:
                result = {"reason": "accounting unavailable", "credits": None}
        else:
            result = {"reason": reason, "credits": settled(args, since, spent, SETTLE)}
        append(work, {"record": "stopped", "at": now(), **result, "cap": args.cap,
                      "metered_by": "proxy" if args.meter else "store"})


def table(work, args):
    """The ledger as Markdown: one row per submission, then how the run ended."""
    ledger = read_ledger(work)
    rows = [r for r in ledger if r.get("record") == "submission"]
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
    for r in ledger:
        if r.get("record") == "done":
            named = f"named {r['id']}" if r["id"] else "gave no valid submission ID"
            missing = "" if r.get("judged", True) else " The run is incomplete."
            print(f"\n`DONE` {named} at {r['at']}.{missing}")
        if r.get("record") == "stopped":
            spent = "unknown" if r.get("credits") is None else str(r["credits"])
            print(f"\nStopped at {r['at']}: {r['reason']}. Credits: {spent}, cap: {r.get('cap') or 'none'}.")
            if r.get("bounded_turns"):
                print(f"The meter counted {r['bounded_turns']} turn(s) at an upper bound.")
            if r.get("credit_upper_bound") is not None:
                print(f"Including outstanding reservations, at most {r['credit_upper_bound']} credits.")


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
    watch.add_argument("--meter", type=Path, help="the directory proxy.py writes meter.jsonl to, for the cap")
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
        if args.cap and not (args.meter or (args.store and (args.session or args.directory))):
            parser.error("--cap needs --meter, or --store and --session or --directory")
        return supervise(args.work.resolve(), args)
    return table(args.work.resolve(), args)


if __name__ == "__main__":
    main()
