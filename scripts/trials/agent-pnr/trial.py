#!/usr/bin/env python3
"""The submission channel of the agent place-and-route trial (#79).

    trial.py stage --design DESIGN --work DIR --baseline DIR
    trial.py judge --work DIR --checker PATH [--once] [--cap N --store DIR --container NAME]
    trial.py table --work DIR

`stage` copies a design's pinned inputs beside the baseline that
`scripts/checker/run.py` built, and the request every submission is judged
with. `judge` watches the directory the agent submits into: it freezes each
submission, judges it on the host and returns the checker's report alone.
`table` prints the ledger as Markdown. The protocol is
`docs/trials/agent-pnr-protocol.md`. Standard library only; the tools run as
programs.
"""

import argparse
import datetime
import hashlib
import json
import os
import shutil
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent.parent / "checker"))
import run as checker  # noqa: E402  the baseline's pins, request and OpenROAD shim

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


def now():
    return datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds").replace("+00:00", "Z")


def digest(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def library_gds():
    """The GDS of the standard-cell library the request times against."""
    library = checker.request("top")["metrics"]["sta"]["cell_library"]
    pdk = checker.pdk_root() / checker.MANIFEST["pdk"]["name"]
    return pdk / "libs.ref" / library / "gds" / f"{library}.gds"


def stage(design, work, baseline):
    """Copy the design's inputs into the trial and write its request."""
    spec = checker.MANIFEST["designs"][design]
    build = Path(baseline).resolve() / design / "build"
    pdk = checker.pdk_root() / checker.MANIFEST["pdk"]["name"]
    inputs = work / "inputs"
    inputs.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(build / "netlist.v", inputs / "input.v")
    shutil.copyfile(build / "floorplan.def", inputs / "floorplan.def")
    for name, entry in checker.MANIFEST["pdk"]["files"].items():
        shutil.copyfile(pdk / entry["path"], inputs / name)
        checker.pinned(inputs / name, entry["sha256"])
    (inputs / "physical.lib").write_text(
        checker.physical_liberty((inputs / "cells.lef").read_text(), (inputs / "cells.lib").read_text())
    )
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


def freeze(submission, frozen):
    """Copy a submission as it stood, returning its files by digest and size."""
    frozen.mkdir(parents=True)
    files = {}
    for path in sorted(submission.iterdir()):
        if path.is_symlink() or not path.is_file():
            files[path.name] = {"entry": "symlink" if path.is_symlink() else "not a regular file"}
            continue
        shutil.copyfile(path, frozen / path.name)
        files[path.name] = {"sha256": digest(frozen / path.name), "bytes": (frozen / path.name).stat().st_size}
    return files


def check_inputs(inputs):
    """Refuse an input whose digest differs from `pins.json`."""
    pins = json.loads((inputs / "pins.json").read_text())["files"]
    bad = [name for name, expected in pins.items() if digest(inputs / name) != expected]
    if bad:
        sys.exit(f"{inputs}: SHA-256 differs from pins.json for {', '.join(bad)}")
    return sorted(pins)


def request(inputs, layout):
    """The baseline's request; without a layout, without the stack that needs one."""
    document = json.loads((inputs / "request.json").read_text())
    if not layout:
        document["submission"].pop("gds", None)
        document.pop("stack", None)
    return document


def extract_spef(judge_root, directory, timeout):
    """OpenRCX on the submitted DEF, on the host. The agent gets the status alone."""
    shutil.copyfile(HERE / "extract-def.tcl", directory / "extract-def.tcl")
    env = checker.environment(judge_root)
    env.update(
        OPENROAD_TRIAL_TECH=str(directory / "tech.lef"),
        OPENROAD_TRIAL_CELLS=str(directory / "cells.lef"),
        OPENROAD_TRIAL_DEF=str(directory / "routed.def"),
        OPENROAD_TRIAL_RULES=checker.TOOLS["rcx_rules"],
        OPENROAD_TRIAL_OUT=str(directory / "output.spef"),
    )
    try:
        run = subprocess.run(
            ["openroad", "-no_init", "-exit", "extract-def.tcl"],
            cwd=directory, env=env, capture_output=True, text=True, timeout=timeout,
        )
    except subprocess.TimeoutExpired:
        return {"status": "timeout"}
    if run.returncode != 0 or not (directory / "output.spef").exists():
        (directory / "extract.log").write_text(run.stdout + run.stderr)
        return {"status": "failed"}
    return {"status": "written", "sha256": digest(directory / "output.spef")}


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


def judge_one(work, submission, checker_bin, timeout):
    frozen = work / "frozen" / submission.name
    judge_dir = work / "judge" / submission.name
    seen = now()
    files = freeze(submission, frozen)
    record = {
        "record": "submission", "id": submission.name,
        "renamed_at": datetime.datetime.fromtimestamp(submission.stat().st_ctime, datetime.timezone.utc)
        .isoformat(timespec="seconds").replace("+00:00", "Z"),
        "seen_at": seen, "files": files,
    }
    shutil.rmtree(judge_dir, ignore_errors=True)
    judge_dir.mkdir(parents=True)
    report_dir = work / "reports" / submission.name
    shutil.rmtree(report_dir, ignore_errors=True)
    report_dir.mkdir(parents=True)
    started = time.monotonic()

    def finish(verdict, reason=None, report=None, **extra):
        record.update(verdict=verdict, seconds=round(time.monotonic() - started, 1), judged_at=now(), **extra)
        if reason:
            record["reason"] = reason
        if report is not None:
            (report_dir / "report.json").write_text(json.dumps(report, indent=2) + "\n")
        return record

    problems = [f"{name} is missing" for name in REQUIRED if name not in files]
    problems += [f"{name} is {files[name]['entry']}" for name, f in files.items() if "entry" in f]
    problems += [f"{name} is not a submission file" for name in files if name not in REQUIRED + OPTIONAL]
    if problems:
        return finish(
            "invalid", "; ".join(problems),
            {"trial": "agent-pnr", "id": submission.name, "verdict": "invalid", "reason": "; ".join(problems),
             "required": list(REQUIRED), "optional": list(OPTIONAL)},
            gates={}, metrics={},
        )
    for name in files:
        os.link(frozen / name, judge_dir / name)
    for name in INPUTS:
        os.link(work / "inputs" / name, judge_dir / name)
    layout = "output.gds" in files
    record["request"] = "with_stack" if layout else "def_only"
    spef = extract_spef(work / "judge", judge_dir, timeout)
    record["spef"] = spef
    document = request(work / "inputs", layout)
    if spef["status"] != "written":
        document["submission"].pop("spef", None)
    (judge_dir / "request.json").write_text(json.dumps(document, indent=2) + "\n")
    try:
        run = subprocess.run(
            [str(checker_bin), "request.json", "--output", "report.json"],
            cwd=judge_dir, env=checker.environment(work / "judge"), capture_output=True, text=True, timeout=timeout,
        )
    except subprocess.TimeoutExpired:
        return finish("invalid", f"the checker did not finish within {timeout} s", gates={}, metrics={})
    if not (judge_dir / "report.json").exists():
        (judge_dir / "checker.log").write_text(run.stdout + run.stderr)
        return finish("invalid", f"the checker exited {run.returncode} without a report", gates={}, metrics={})
    report = json.loads((judge_dir / "report.json").read_text())
    gates, metrics = summarize(report)
    return finish(report["verdict"], report=report, exit=run.returncode, gates=gates, metrics=metrics,
                  level=level(gates, layout))


def read_ledger(work):
    path = work / "ledger.jsonl"
    if not path.exists():
        return []
    return [json.loads(line) for line in path.read_text().splitlines() if line.strip()]


def append(work, record):
    with open(work / "ledger.jsonl", "a") as ledger:
        ledger.write(json.dumps(record, sort_keys=True) + "\n")


def pending(work):
    """Submissions not yet judged, oldest first."""
    out = work / "out" / "submit"
    judged = {r["id"] for r in read_ledger(work) if r.get("record") == "submission"}
    found = [(p.stat().st_ctime, p) for p in out.iterdir() if p.is_dir() and not p.name.endswith(".tmp")]
    return [p for _, p in sorted(found) if p.name not in judged]


def judge(work, checker_bin, args):
    while True:
        for submission in pending(work):
            record = judge_one(work, submission, checker_bin, args.timeout)
            append(work, record)
            print(json.dumps({k: record.get(k) for k in ("id", "verdict", "level", "seconds", "reason")}), flush=True)
            if args.cap and credits_since(work, args) >= args.cap:
                subprocess.run(["docker", "stop", args.container], capture_output=True)
                append(work, {"record": "stopped", "at": now(), "credits": credits_since(work, args), "cap": args.cap})
                return
        done = work / "out" / "DONE"
        if done.exists() and not any(r.get("record") == "done" for r in read_ledger(work)):
            append(work, {"record": "done", "id": done.read_text().strip(), "at": now()})
        if args.once or any(r.get("record") in ("done", "stopped") for r in read_ledger(work)):
            return
        time.sleep(args.poll)


def credits_since(work, args):
    import tokens

    since = args.since or read_ledger(work)[0]["seen_at"]
    report = tokens.usage(args.store, args.session, args.directory, since, None)
    return report["credits"].get("glm-5.4") or 0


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
            print(f"\n`DONE` named {r['id']} at {r['at']}.")
        if r.get("record") == "stopped":
            print(f"\nStopped at the credit cap: {r['credits']:.0f} of {r['cap']} at {r['at']}.")


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    commands = parser.add_subparsers(dest="command", required=True)
    stage_parser = commands.add_parser("stage")
    stage_parser.add_argument("--design", choices=sorted(checker.MANIFEST["designs"]), required=True)
    stage_parser.add_argument("--work", type=Path, required=True)
    stage_parser.add_argument("--baseline", type=Path, required=True, help="the work directory of `run.py baseline`")
    judge_parser = commands.add_parser("judge")
    judge_parser.add_argument("--work", type=Path, required=True)
    judge_parser.add_argument("--checker", type=Path, required=True, help="the ariadne-check binary")
    judge_parser.add_argument("--once", action="store_true", help="judge what is waiting and exit")
    judge_parser.add_argument("--timeout", type=int, default=7200, help="seconds for each tool")
    judge_parser.add_argument("--poll", type=float, default=2.0, help="seconds between looks at the spool")
    judge_parser.add_argument("--cap", type=float, help="plan credits that stop the run")
    judge_parser.add_argument("--store", type=Path, help="the harness's session store, for the cap")
    judge_parser.add_argument("--session", action="append", default=[], help="a session id in the store; repeatable")
    judge_parser.add_argument("--directory", action="append", default=[], help="a directory the store attributes sessions to")
    judge_parser.add_argument("--since", help="RFC3339; the first submission's arrival by default")
    judge_parser.add_argument("--container", help="the container `--cap` stops")
    table_parser = commands.add_parser("table")
    table_parser.add_argument("--work", type=Path, required=True)
    table_parser.add_argument("--limit", type=int, default=200, help="rows before the ledger is summarized")
    check_parser = commands.add_parser("check-inputs")
    check_parser.add_argument("--inputs", type=Path, required=True)
    args = parser.parse_args()
    if args.command == "stage":
        return stage(args.design, args.work.resolve(), args.baseline)
    if args.command == "check-inputs":
        print(", ".join(check_inputs(args.inputs)))
        return
    checker_bin = None
    if args.command == "judge":
        if args.cap and not (args.store and args.container):
            parser.error("--cap needs --store and --container")
        work = args.work.resolve()
        checker.openroad_shim(work / "judge")
        checker_bin = args.checker.resolve()
        return judge(work, checker_bin, args)
    return table(args.work.resolve(), args)


if __name__ == "__main__":
    main()
