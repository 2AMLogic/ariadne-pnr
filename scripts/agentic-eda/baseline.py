#!/usr/bin/env python3
"""Run the pinned flow on one Nangate45 design for a baseline.

  scripts/agentic-eda/baseline.py --work DIR [--limit SECONDS] LAYOUT_ID...

The flow in the image is copied into DIR/baseline-flow/<LAYOUT_ID>/flow and
run there, writable, on two CPUs, under `timeout` when --limit is given. No
downloaded file is read. DIR/baseline-flow/<LAYOUT_ID>/run.json records the
command, the time limit, the exit status and how far the flow got; once the
flow has written its result, DIR/baseline/<LAYOUT_ID>/6_final.def and 6_final.v
point at it for score.py --source baseline.
"""

import argparse
import datetime
import glob
import os
import subprocess
import sys
import time

from score import DESIGN_DIRS, container, dump

FLOW = "/OpenROAD-flow-scripts/flow"
TAIL = 200


def now():
    return datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def tail(path):
    """The last line with text in a log, cut to TAIL characters."""
    with open(path, "rb") as handle:
        handle.seek(max(0, os.path.getsize(path) - 8192))
        lines = [
            line
            for line in handle.read().decode("utf-8", "replace").splitlines()
            if line.strip()
        ]
    return lines[-1][:TAIL] if lines else ""


def run_dir(flow, kind, marker):
    """The flow's directory of one kind (logs, results), or None before it made one.

    The design's nickname is the configuration directory's name unless the
    design states another, as bp_fe_top does, so the directory is read back
    rather than derived: of those the flow made, the one holding the marker
    file is the design's own.
    """
    made = sorted(glob.glob(os.path.join(flow, kind, "nangate45", "*", "base")))
    if not made:
        return None
    holding = [path for path in made if os.path.exists(os.path.join(path, marker))]
    return (holding or made)[-1]


def log_dir(flow):
    """Where the flow writes the tool output of its steps."""
    return run_dir(flow, "logs", "5_2_route.log")


def final_dir(flow):
    """Where the flow writes 6_final.def and 6_final.v."""
    return run_dir(flow, "results", "6_final.def")


def progress(directory, started):
    """How far a flow run got, read from its step logs.

    The flow writes each step's tool output to <step>.log, named <step>.tmp.log
    until the step returns, so a .tmp.log is a step the time limit cut off.
    Each log is given with the seconds after the start of the run when it was
    last written, and the newest with its last line.
    """
    if directory is None or not os.path.isdir(directory):
        return {"status": "unverified", "reason": "the flow wrote no log directory"}
    logs = []
    for path in glob.glob(os.path.join(directory, "*.log")):
        written = os.stat(path).st_mtime
        logs.append(
            {
                "file": os.path.basename(path),
                "bytes": os.path.getsize(path),
                "last_write_after_s": round(written - started, 1),
                "_written": written,
            }
        )
    if not logs:
        return {"status": "unverified", "reason": "the flow wrote no step log"}
    logs.sort(key=lambda entry: entry.pop("_written"))
    newest = logs[-1]["file"]
    finished = [entry["file"] for entry in logs if not entry["file"].endswith(".tmp.log")]
    return {
        "status": "verified",
        "step_cut_off": newest[: -len(".tmp.log")] if newest.endswith(".tmp.log") else None,
        "last_step_ended": finished[-1] if finished else None,
        "newest_log_last_line": tail(os.path.join(directory, newest)),
        "logs": logs,
    }


def link_baseline(work, layout_id, final):
    """Point work/baseline/<LAYOUT_ID>/6_final.{def,v} at the flow's result.

    The links are relative to their own directory, so they resolve inside the
    container as well, where the work directory has another path.
    """
    links = os.path.join(work, "baseline", layout_id)
    os.makedirs(links, exist_ok=True)
    for kind in ("def", "v"):
        link = os.path.join(links, "6_final." + kind)
        if os.path.lexists(link):
            os.remove(link)
        os.symlink(os.path.relpath(os.path.join(final, "6_final." + kind), links), link)
    return links


def baseline(layout_id, args):
    node, _, design = layout_id.partition("-")
    if node != "ng45" or not design:
        raise SystemExit(
            "the pinned flow has a configuration on Nangate45 only: %s" % layout_id
        )
    root = os.path.join(args.work, "baseline-flow", layout_id)
    flow = os.path.join(root, "flow")
    os.makedirs(root, exist_ok=True)
    if not os.path.exists(os.path.join(flow, "Makefile")):
        subprocess.check_call(
            container([("rw", root, "/copy")], ["bash", "-c", "cp -a %s /copy/flow" % FLOW])
        )
    make = "NUM_CORES=2 make DESIGN_CONFIG=designs/nangate45/%s/config.mk" % DESIGN_DIRS.get(
        design, design
    )
    limit = args.limit or None
    shell = "source /OpenROAD-flow-scripts/env.sh >/dev/null 2>&1 && cd %s && %s" % (
        FLOW,
        make if limit is None else "timeout -k 60 %d %s" % (limit, make),
    )
    started = time.time()
    record = {
        "schema_version": 1,
        "id": layout_id,
        "source": "baseline",
        "node": node,
        "design": design,
        "started": datetime.datetime.fromtimestamp(started, datetime.timezone.utc).strftime(
            "%Y-%m-%dT%H:%M:%SZ"
        ),
        "command": make,
        "time_limit_s": limit,
    }
    with open(os.path.join(root, "flow.log"), "a", encoding="utf-8") as log:
        log.write("# %s\n" % shell)
        log.flush()
        code = subprocess.call(
            container([("rw", flow, FLOW)], ["bash", "-c", shell]),
            stdout=log,
            stderr=subprocess.STDOUT,
        )
    ended = time.time()
    record.update(
        {
            "ended": datetime.datetime.fromtimestamp(ended, datetime.timezone.utc).strftime(
                "%Y-%m-%dT%H:%M:%SZ"
            ),
            "exit_status": code,
            "timed_out": limit is not None
            and code in (124, 137)
            and ended - started >= limit,
            "seconds": round(ended - started, 1),
            "progress": progress(log_dir(flow), started),
        }
    )
    final = final_dir(flow)
    record["finished"] = final is not None and all(
        os.path.exists(os.path.join(final, "6_final." + kind)) for kind in ("def", "v")
    )
    if record["finished"]:
        record["linked_from"] = link_baseline(args.work, layout_id, final)
    dump(record, os.path.join(root, "run.json"))
    print(
        "%s: exit %s after %s s, finished %s, step cut off %s"
        % (
            layout_id,
            code,
            record["seconds"],
            record["finished"],
            record["progress"].get("step_cut_off"),
        )
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("layouts", nargs="+")
    parser.add_argument("--work", required=True)
    parser.add_argument(
        "--limit",
        type=int,
        default=0,
        help="seconds to give the flow; 0 gives it no limit",
    )
    args = parser.parse_args()
    args.work = os.path.abspath(args.work)
    os.makedirs(args.work, exist_ok=True)
    for layout_id in args.layouts:
        baseline(layout_id, args)
    return 0


if __name__ == "__main__":
    sys.exit(main())
