#!/usr/bin/env python3
"""Score released Agentic-EDA layouts with the pinned open tools.

Runs on the host but never touches the downloads itself: every step that
reads a layout runs inside the network-less container (container.sh), and
only the JSON those steps write is read back here.

  scripts/agentic-eda/score.py --work DIR [--results DIR] [--drc SECONDS]
      [--lef-drc SECONDS] [--source release|baseline] [--skip-klayout] LAYOUT_ID...

A layout id is <node>-<design>, for example ng45-bp_fe. With --source baseline
the files <work>/baseline/<LAYOUT_ID>/6_final.def and 6_final.v are scored
instead: an OpenROAD-flow-scripts run of the same design, used to calibrate
the scorer. With --structure-only no tool runs: only the DEF's site, grid,
wiring, area and netlist are measured from text, which is enough to derive a
layout's DEF unit (compare.py) without scoring it. Every metric leaves as
either a number or an "unverified" entry naming the input that is missing.
"""

import argparse
import hashlib
import json
import os
import re
import struct
import subprocess
import sys
import time

import compare
from constraints import (
    Refused,
    clock_period,
    inline_platform,
    retarget,
    sourced_platform_files,
)

HERE = os.path.dirname(os.path.abspath(__file__))
FLOW = "/OpenROAD-flow-scripts/flow"
DEFAULT_IMAGE = "openroad/orfs@sha256:bb7f31697fb8466ab61852fc796376cc16d9df38f762ccb733218b8a5e55824b"
DESIGN_DIRS = {"bp_fe": "bp_fe_top", "bp_be": "bp_be_top", "bp_multi": "bp_multi_top"}
SDC_FILES = {"ariane133": "ariane.sdc"}
# The DEF names its block after the design, which some layouts share.
TOP_NAMES = {"ariane133": "ariane", "ariane136": "ariane"}
CONFIGURED = {("asap7", "swerv_wrapper")}
# Table 3 of the paper states the period each layout was timed at, in ns. The
# flow's constraints files carry other periods for some designs; see
# constraints.py. test_constraints.py checks this against table3.json.
TABLE3_CLOCK_NS = {
    "ng45-bp_fe": 1.8,
    "ng45-bp_be": 2.6,
    "ng45-swerv_wrapper": 2.0,
    "ng45-black_parrot": 2.0,
    "ng45-bp_multi": 0.8,
    "ng45-ariane133": 4.0,
    "ng45-ariane136": 3.0,
    "asap7-bp_fe": 1.8,
    "asap7-bp_be": 2.6,
    "asap7-swerv_wrapper": 2.0,
    "asap7-black_parrot": 2.0,
    "asap7-bp_multi": 0.8,
    "asap7-ariane133": 4.0,
    "asap7-ariane136": 3.0,
}
YOSYS = {
    "binary": "/OpenROAD-flow-scripts/tools/install/yosys/bin/yosys",
    "version": "Yosys 0.68",
    "timeout_s": 600,
}
SAFE_TOKEN = re.compile(r"^[A-Za-z0-9_./+$-]+$")
MACRO_FILE = re.compile(r"^[A-Za-z][A-Za-z0-9_]*$")
DRC_STATEMENT = re.compile(r'^"([^"]+)" in: (\S+):(\d+)\s*$', re.M)
# The container ends a tool that runs out of time itself; the host-side limit
# is a backstop for a container that does not.
GRACE = 120
GDS_HEADER = struct.Struct(">HBB")
GDS_BGNLIB, GDS_BGNSTR = 0x01, 0x05
GDS_DATE_BYTES = 24

ASAP7_NLDM_TT = [
    "lib/NLDM/asap7sc7p5t_AO_%s_TT_nldm_211120.lib.gz",
    "lib/NLDM/asap7sc7p5t_INVBUF_%s_TT_nldm_220122.lib.gz",
    "lib/NLDM/asap7sc7p5t_OA_%s_TT_nldm_211120.lib.gz",
    "lib/NLDM/asap7sc7p5t_SEQ_%s_TT_nldm_220123.lib",
    "lib/NLDM/asap7sc7p5t_SIMPLE_%s_TT_nldm_211120.lib.gz",
]
NODES = {
    "ng45": {
        "platform": "nangate45",
        "tech_lef": "lef/NangateOpenCellLibrary.tech.lef",
        "std_lefs": ["lef/NangateOpenCellLibrary.macro.mod.lef"],
        "liberty": ["lib/NangateOpenCellLibrary_typical.lib"],
        "macro_lef": "lef/{macro}.lef",
        "macro_lib": "lib/{macro}.lib",
        "rcx_rules": "rcx_patterns.rules",
        "drc_deck": "drc/FreePDK45.lydrc",
        "klayout_tech": "FreePDK45.lyt",
        "has_design_config": True,
        "tech_dbu_per_micron": 2000,
        "liberty_time_unit_ns": 1.0,
    },
    "asap7": {
        "platform": "asap7",
        "tech_lef": "lef/asap7_tech_1x_201209.lef",
        "std_lefs": [
            "lef/asap7sc7p5t_28_R_1x_220121a.lef",
            "lef/asap7sc7p5t_28_L_1x_220121a.lef",
            "lef/asap7sc7p5t_28_SL_1x_220121a.lef",
        ],
        # The flow's typical-corner NLDM set (TC_NLDM_LIB_FILES) for the
        # three VT tags of its LEFs: five groups, the sequential one included.
        "liberty": [
            template % tag
            for template in ASAP7_NLDM_TT
            for tag in ("RVT", "LVT", "SLVT")
        ],
        "macro_lef": "lef/{macro}.lef",
        "macro_lib": None,
        "rcx_rules": "rcx_patterns.rules",
        "drc_deck": "drc/asap7.lydrc",
        "klayout_tech": "KLayout/asap7.lyt",
        "has_design_config": False,
        "tech_dbu_per_micron": 1000,
        "liberty_time_unit_ns": 0.001,
    },
}
IMAGE = {}
TOOLS = {}
IN_IMAGE = set()


def unverified(reason):
    return {"status": "unverified", "reason": reason}


def run(command, log_path, timeout=None):
    """Run one container step; return its exit status, logging everything."""
    with open(log_path, "w", encoding="utf-8") as log:
        log.write("$ %s\n" % " ".join(command))
        log.flush()
        try:
            return subprocess.call(
                command, stdout=log, stderr=subprocess.STDOUT, timeout=timeout
            )
        except subprocess.TimeoutExpired:
            log.write("\n<timed out after %s s>\n" % timeout)
            return "timeout"


def container(mounts, command):
    parts = [os.path.join(HERE, "container.sh")]
    for mode, host, guest in mounts:
        parts += ["--" + mode, "%s:%s" % (host, guest)]
    return parts + ["--"] + list(command)


def sha256(path):
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for block in iter(lambda: handle.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def gds_content_sha256(path):
    """The SHA-256 of a GDS file with the two dates of every BGNLIB and BGNSTR
    record set to zero, every other byte as written.

    A GDS writer stamps the time of writing into those two records, so two
    files of one layout written at different times differ there and nowhere
    else. Raises ValueError when the file is not a sequence of GDS records.
    """
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        offset = 0
        while True:
            head = handle.read(GDS_HEADER.size)
            if not head:
                return digest.hexdigest()
            if len(head) != GDS_HEADER.size:
                raise ValueError("record at byte %d has no complete header" % offset)
            length, kind, _ = GDS_HEADER.unpack(head)
            if length < GDS_HEADER.size:
                raise ValueError(
                    "record at byte %d states a length of %d" % (offset, length)
                )
            body = handle.read(length - GDS_HEADER.size)
            if len(body) != length - GDS_HEADER.size:
                raise ValueError("record at byte %d is truncated" % offset)
            if kind in (GDS_BGNLIB, GDS_BGNSTR):
                dates = min(len(body), GDS_DATE_BYTES)
                body = bytes(dates) + body[dates:]
            digest.update(head)
            digest.update(body)
            offset += length


def merged_digest(path):
    """Identify a merged GDS by its content; see gds_content_sha256."""
    try:
        return {
            "status": "verified",
            "content_sha256": gds_content_sha256(path),
            "note": "the file with the dates of its BGNLIB and BGNSTR records set to "
            "zero: KLayout stamps the time of writing into them",
        }
    except ValueError as error:
        return unverified("the merged GDS cannot be read as GDS records: %s" % error)


def load(path):
    with open(path, "r", encoding="utf-8") as handle:
        return json.load(handle)


def dump(value, *paths):
    text = json.dumps(value, indent=1, sort_keys=True) + "\n"
    for path in paths:
        os.makedirs(os.path.dirname(path), exist_ok=True)
        with open(path, "w", encoding="utf-8") as handle:
            handle.write(text)


def platform_dir(node):
    return os.path.join(FLOW, "platforms", NODES[node]["platform"])


def design_dir(node, design):
    """The flow's configuration directory for a design, when it has one."""
    if not NODES[node]["has_design_config"] and (node, design) not in CONFIGURED:
        return None
    return os.path.join(
        FLOW, "designs", NODES[node]["platform"], DESIGN_DIRS.get(design, design)
    )


def collateral(node, masters, directory=None):
    """LEF and Liberty files for the masters a layout uses, and the ones the
    pinned flow cannot supply. A design may carry its own macro models next to
    its configuration (`lef/` and `lib/`); they come before the platform's."""
    table = NODES[node]
    platform = platform_dir(node)
    lefs = [os.path.join(platform, table["tech_lef"])]
    lefs += [os.path.join(platform, entry) for entry in table["std_lefs"]]
    libs = [os.path.join(platform, entry) for entry in table["liberty"]]
    missing = [os.path.basename(path) for path in lefs + libs if path not in IN_IMAGE]
    for master in sorted(masters):
        if not master.startswith("fakeram"):
            continue
        if not MACRO_FILE.match(master):
            missing.append(master)
            continue
        candidates = []
        if directory:
            candidates.append(
                (
                    os.path.join(directory, "lef", "%s.lef" % master),
                    os.path.join(directory, "lib", "%s.lib" % master),
                )
            )
        candidates.append(
            (
                os.path.join(platform, table["macro_lef"].format(macro=master)),
                os.path.join(platform, table["macro_lib"].format(macro=master))
                if table["macro_lib"]
                else None,
            )
        )
        found = next(
            (pair for pair in candidates if all(path in IN_IMAGE for path in pair)),
            None,
        )
        if found is None:
            missing.append(master)
            continue
        lefs.append(found[0])
        libs.append(found[1])
    return lefs, libs, missing


def write_caller(path, opts):
    """Write the small Tcl script OpenROAD is given; every token is checked."""
    lines = ["set opts [dict create \\"]
    for key, values in opts.items():
        for value in values:
            if not SAFE_TOKEN.match(value):
                raise SystemExit("refusing to put %r into a Tcl script" % value)
        lines.append(
            "    %s [list %s] \\" % (key, " ".join("{%s}" % v for v in values))
        )
    lines.append("]")
    lines.append("source /data/scripts/score.tcl")
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8") as handle:
        handle.write("\n".join(lines) + "\n")


def measure_image(args):
    """Record what the pinned image holds, asking it directly."""
    reference = os.environ.get("AGENTIC_EDA_IMAGE", DEFAULT_IMAGE)
    info = (
        subprocess.run(
            [
                "docker",
                "image",
                "inspect",
                "--format",
                "{{.Id}} {{.Created}}",
                reference,
            ],
            capture_output=True,
            text=True,
        )
        .stdout.strip()
        .split()
    )
    IMAGE.update(
        {
            "reference": reference,
            "id": info[0] if info else "",
            "created": info[-1] if info else "",
        }
    )
    mounts = [("ro", HERE, "/data/scripts")]
    # Two scorers may share one work directory; the listings are per process.
    listing = os.path.join(args.work, "image-files.%d.log" % os.getpid())
    run(
        container(
            mounts,
            [
                "bash",
                "-c",
                "find %s/platforms -name '*.lef' -o -name '*.lib' -o -name '*.gz' | sort; "
                "find %s/designs \\( -path '*/lef/*.lef' -o -path '*/lib/*.lib' \\) | sort"
                % (FLOW, FLOW),
            ],
        ),
        listing,
    )
    with open(listing, encoding="utf-8") as handle:
        IN_IMAGE.update(line.strip() for line in handle if line.startswith(FLOW))
    os.remove(listing)
    versions = (
        "source /OpenROAD-flow-scripts/env.sh >/dev/null 2>&1; "
        "echo openroad=$(openroad -version 2>&1 | head -1); "
        "echo yosys=$(yosys -V); echo klayout=$(klayout -v)"
    )
    log = os.path.join(args.work, "tool-versions.%d.log" % os.getpid())
    run(container(mounts, ["bash", "-c", versions]), log)
    with open(log, encoding="utf-8") as handle:
        for line in handle:
            if "=" in line and line.split("=", 1)[0] in (
                "openroad",
                "yosys",
                "klayout",
            ):
                name, value = line.strip().split("=", 1)
                TOOLS[name] = value
    os.remove(log)


def score_openroad(layout, args, mounts, log_dir, variant):
    """One OpenROAD session on the layout under one constraints file."""
    lefs, libs, missing = collateral(
        layout["node"], layout["masters"], design_dir(layout["node"], layout["design"])
    )
    if missing:
        return unverified(
            "the pinned platform cannot supply %s, and the library the layout "
            "was built against is not released" % ", ".join(missing)
        )
    # The headline file writes where earlier scores kept their reports; each
    # further constraints file gets a directory of its own.
    tag = "" if variant["label"] == variant["headline"] else "-" + variant["label"]
    root = os.path.join(args.work, layout["slug"], "openroad" + tag)
    guest = "/data/work/%s/openroad%s" % (layout["slug"], tag)
    opts = {
        "lef": lefs,
        "lib": libs,
        "def": [layout.get("def_scored_guest") or layout["def_guest"]],
        "out": [guest + "/score.json"],
        "report-dir": [guest],
        "sdc": [variant["path"]],
        "rcx-rules": [
            os.path.join(
                platform_dir(layout["node"]), NODES[layout["node"]]["rcx_rules"]
            )
        ],
        "cc-model": [str(args.cc_model)],
        "spef-round-trip": [str(int(args.spef_round_trip))],
        "expected-top": [layout["top"]],
    }
    if NODES[layout["node"]]["liberty_time_unit_ns"] != 1.0:
        # The tool reports in the Liberty's time unit, a picosecond on
        # ASAP7; the record is in nanoseconds.
        opts["time-scale"] = [str(NODES[layout["node"]]["liberty_time_unit_ns"])]
    write_caller(os.path.join(root, "caller.tcl"), opts)
    command = [
        "bash",
        "-c",
        "source /OpenROAD-flow-scripts/env.sh >/dev/null 2>&1 && "
        "openroad -no_init -threads 2 -exit %s/caller.tcl" % guest,
    ]
    started = time.time()
    code = run(
        container(mounts, command),
        os.path.join(log_dir, "openroad%s.log" % tag),
        args.openroad_timeout,
    )
    layout["seconds"]["openroad" + tag] = round(time.time() - started, 1)
    path = os.path.join(root, "score.json")
    if code == "timeout":
        return unverified("OpenROAD did not finish within %s s" % args.openroad_timeout)
    if not os.path.exists(path):
        return unverified("OpenROAD wrote no result (exit %s)" % code)
    try:
        result = load(path)
    except ValueError as error:
        return unverified(
            "OpenROAD wrote a result this script cannot read (%s): %s"
            % (error, os.path.basename(path))
        )
    if "error" in result:
        return unverified("OpenROAD stopped: %s" % result["error"])
    return {"status": "verified", "exit_status": code, "result": result}


def constraints_for(layout, args, mounts, log_dir):
    """The constraints files OpenROAD reads, and the record of where each is from.

    The flow's file is copied out of the image and hashed. Under --clock table3
    a layout the paper timed at another period is scored on a rewritten copy
    (constraints.py); the flow's own file is never touched. A file that sources
    the platform's constraints is inlined first, because `read_sdc` has no
    PLATFORM_DIR. Returns the files, the first being the headline, or None with
    an `unverified` entry when the flow has no constraints for the design.
    """
    directory = design_dir(layout["node"], layout["design"])
    if directory is None:
        return None, unverified("the pinned flow has no constraints for this design")
    root = os.path.join(args.work, layout["slug"], "openroad")
    os.makedirs(root, exist_ok=True)
    guest = "/data/work/%s/openroad" % layout["slug"]
    exported = []

    def export(container_path, name):
        path = os.path.join(root, name)
        code = run(
            container(mounts, ["cp", container_path, guest + "/" + name]),
            os.path.join(log_dir, "sdc-export.log"),
        )
        if code != 0 or not os.path.exists(path):
            raise Refused("%s could not be copied out of the image" % container_path)
        exported.append(
            {"container_path": container_path, "file": name, "sha256": sha256(path)}
        )
        return path

    flow_sdc = os.path.join(
        directory, SDC_FILES.get(layout["design"], "constraint.sdc")
    )
    period = TABLE3_CLOCK_NS[layout["id"]]
    unit = NODES[layout["node"]]["liberty_time_unit_ns"]
    record = {
        "table3_period_ns": period,
        "retimed": False,
        "file_time_unit_ns": unit,
    }
    try:
        path = export(flow_sdc, "sdc-as-written.sdc")
        text = open(path, encoding="utf-8").read()
        platform_text = {}
        for name in sourced_platform_files(text):
            platform_path = export(
                os.path.join(platform_dir(layout["node"]), name), "platform-" + name
            )
            platform_text[name] = open(platform_path, encoding="utf-8").read()
        text, _ = inline_platform(text, platform_text)
        record["files"] = exported
        written = clock_period(text)
        record["period_as_written_ns"] = None if written is None else written * unit
        record["retimed"] = (
            written is None or abs(record["period_as_written_ns"] - period) > 1e-9
        )
    except Refused as refused:
        record["retarget"] = unverified(str(refused))
        return None, record
    files = []
    if record["retimed"] and args.clock == "table3":
        try:
            rewritten, _, _ = retarget(text, period / unit)
            record["ratio"] = period / record["period_as_written_ns"]
        except Refused as refused:
            record["retarget"] = unverified(str(refused))
            rewritten = {}
        for name, entry in rewritten.items():
            files.append(
                {
                    "label": "table3-" + name,
                    "file": "constraint-table3-%s.sdc" % name,
                    "text": entry["text"],
                    "changes": entry["changes"],
                }
            )
    if not files:
        files.append(
            {"label": "as-written", "file": "sdc-as-written.sdc", "text": None}
        )
    headline = files[0]["label"]
    # The file the reported slack is from; compare.py reads it.
    record["headline"] = headline
    for entry in files:
        if entry["text"] is not None:
            with open(
                os.path.join(root, entry["file"]), "w", encoding="utf-8"
            ) as handle:
                handle.write(entry["text"])
        entry["sha256"] = sha256(os.path.join(root, entry["file"]))
        entry["path"] = guest + "/" + entry["file"]
        entry["headline"] = headline
    record["rewritten"] = {
        entry["label"]: {"sha256": entry["sha256"], "changes": entry.get("changes")}
        for entry in files
    }
    return files, record


def drc_progress(log_text):
    """How far a KLayout DRC run got, from what it prints in batch mode.

    Before each statement of a deck KLayout names the operation and the line
    it reads, so the last one named is where a run that did not finish stopped.
    """
    reached = DRC_STATEMENT.findall(log_text)
    if not reached:
        return unverified("KLayout named no statement of the deck")
    operation, deck, line = reached[-1]
    return {
        "status": "verified",
        "deck": deck,
        "statements": len(reached),
        "last": {"operation": operation, "line": int(line)},
    }


def read_text(path):
    with open(path, encoding="utf-8", errors="replace") as handle:
        return handle.read()


def summarise_drc(mounts, log_dir, root, guest, report_name, summary_name, log_name):
    """Run drc_summary.py on a KLayout report inside the container.

    Return its exit status and the summary it wrote, or None for the summary
    if it failed or wrote none. root and guest name one directory, on the host
    and in the container.
    """
    code = run(
        container(
            mounts,
            [
                "python3",
                "/data/scripts/drc_summary.py",
                "--lyrdb",
                "%s/reports/%s" % (guest, report_name),
                "--out",
                "%s/%s" % (guest, summary_name),
            ],
        ),
        os.path.join(log_dir, log_name),
    )
    summary = os.path.join(root, summary_name)
    if code != 0 or not os.path.exists(summary):
        return code, None
    return code, load(summary)


def score_lef_drc(layout, args, mounts, log_dir, root, guest):
    """The tech LEF's minimum width and spacing on the merged GDS.

    lef_deck.py writes the deck from the platform's tech LEF and KLayout
    technology file, copied out of the image, and KLayout runs it on the
    merged GDS. The deck holds no front-end, enclosure, area, off-grid or
    antenna rule, so its count is not the flow deck's count.
    """
    platform = platform_dir(layout["node"])
    table = NODES[layout["node"]]
    sources = [
        ("lef", os.path.join(platform, table["tech_lef"])),
        ("lyt", os.path.join(platform, table["klayout_tech"])),
    ]
    exported = {}
    for kind, container_path in sources:
        name = os.path.basename(container_path)
        path = os.path.join(root, name)
        code = run(
            container(mounts, ["cp", container_path, guest + "/" + name]),
            os.path.join(log_dir, "lef-drc-export-%s.log" % kind),
        )
        if code != 0 or not os.path.exists(path):
            return unverified(
                "%s could not be copied out of the image (exit %s)" % (container_path, code)
            )
        exported[kind] = {"container_path": container_path, "sha256": sha256(path)}
    deck = os.path.join(root, "lef-deck.drc")
    plan = os.path.join(root, "lef-deck.json")
    with open(os.path.join(log_dir, "lef-deck.log"), "w", encoding="utf-8") as log:
        subprocess.call(
            [
                sys.executable,
                os.path.join(HERE, "lef_deck.py"),
                "--lef",
                os.path.join(root, os.path.basename(sources[0][1])),
                "--lyt",
                os.path.join(root, os.path.basename(sources[1][1])),
                "--out",
                deck,
                "--record",
                plan,
                "--threads",
                "2",
            ],
            stdout=log,
            stderr=subprocess.STDOUT,
        )
    if not os.path.exists(deck) or not os.path.exists(plan):
        return unverified("lef_deck.py wrote no deck")
    report = os.path.join(root, "reports", "6_lef_drc.lyrdb")
    if os.path.exists(report):
        os.remove(report)
    drc = (
        "source /OpenROAD-flow-scripts/env.sh >/dev/null 2>&1 && cd %s && "
        "timeout -s KILL %d klayout -b -z -rd in_gds=%s/results/6_1_merged.gds "
        "-rd report_file=%s/reports/6_lef_drc.lyrdb -r %s/lef-deck.drc"
        % (FLOW, args.lef_drc, guest, guest, guest)
    )
    started = time.time()
    log = os.path.join(log_dir, "klayout-lef-drc.log")
    code = run(container(mounts, ["bash", "-c", drc]), log, args.lef_drc + GRACE)
    seconds = round(time.time() - started, 1)
    if code == "timeout" or not os.path.exists(report):
        return dict(
            unverified(
                "the tech-LEF deck did not finish within %s s (exit %s)"
                % (args.lef_drc, code)
            ),
            seconds=seconds,
        )
    code, summed = summarise_drc(
        mounts,
        log_dir,
        root,
        guest,
        "6_lef_drc.lyrdb",
        "lef-drc-summary.json",
        "klayout-lef-summary.log",
    )
    if summed is None:
        return unverified("the tech-LEF deck's report could not be read (exit %s)" % code)
    written = load(plan)
    if not written["checks"] or not summed["categories_checked"]:
        return unverified(
            "the deck holds no check: no routing or cut layer of the tech LEF is "
            "mapped to a GDS layer, so its empty report is no result"
        )
    result = dict(
        summed,
        seconds=seconds,
        deck="the tech LEF's WIDTH and smallest SPACING on each routing and cut "
        "layer, written by lef_deck.py; no front-end, enclosure, area, off-grid "
        "or antenna rule, and no wider spacing for wide wires",
        checks=written["checks"],
        layers_not_checked=written["layers_not_checked"],
        sources=exported,
        deck_sha256=sha256(deck),
        report="6_lef_drc.lyrdb",
    )
    return result


def score_klayout(layout, args, mounts, log_dir):
    directory = design_dir(layout["node"], layout["design"])
    if directory is None:
        return unverified(
            "the pinned flow has no %s configuration for this design, so its library "
            "GDS and DRC deck cannot be applied" % NODES[layout["node"]]["platform"]
        )
    guest = "/data/work/%s/klayout" % layout["slug"]
    root = os.path.join(args.work, layout["slug"], "klayout")
    for name in ("results", "objects", "reports", "logs"):
        os.makedirs(os.path.join(root, name), exist_ok=True)
    target = os.path.join(root, "results", "6_final.def")
    merged = os.path.join(root, "results", "6_1_merged.gds")
    report = os.path.join(root, "reports", "6_drc.lyrdb")
    deck_log = os.path.join(log_dir, "klayout-drc.log")
    if os.path.exists(merged) and os.path.exists(report):
        # An earlier run left a complete DRC report behind: summarise it.
        _, result = summarise_drc(
            mounts,
            log_dir,
            root,
            guest,
            "6_drc.lyrdb",
            "drc-summary.json",
            "klayout-summary.log",
        )
        if result is not None:
            result.update(
                {
                    "merged_gds": merged_digest(merged),
                    "deck": os.path.basename(
                        os.path.join(
                            platform_dir(layout["node"]),
                            NODES[layout["node"]]["drc_deck"],
                        )
                    ),
                }
            )
            return result
    if not os.path.exists(target):
        os.symlink(os.path.relpath(layout["def_path"], os.path.dirname(target)), target)
    config = os.path.relpath(os.path.join(directory, "config.mk"), FLOW)
    make = (
        "source /OpenROAD-flow-scripts/env.sh >/dev/null 2>&1 && cd %s && make DESIGN_CONFIG=%s "
        "RESULTS_DIR=%s/results OBJECTS_DIR=%s/objects REPORTS_DIR=%s/reports LOG_DIR=%s/logs "
        "NUM_CORES=1 do-klayout_tech do-klayout do-gds-merged"
        % (FLOW, config, guest, guest, guest, guest)
    )
    code = 0
    if not os.path.exists(merged):
        code = run(
            container(mounts, ["bash", "-c", make]),
            os.path.join(log_dir, "klayout-merge.log"),
            args.klayout_timeout,
        )
    if code != 0 or not os.path.exists(merged):
        # The flow's merge writes its file before it counts the cells it
        # could not fill; a later run must not take that file for a merge.
        if code != 0 and os.path.exists(merged):
            os.remove(merged)
        return unverified(
            "merging the DEF into the library GDS failed (exit %s)" % code
        )
    result = {"merged_gds": merged_digest(merged), "merge_exit_status": code}
    if args.lef_drc:
        result["lef_drc"] = score_lef_drc(layout, args, mounts, log_dir, root, guest)
    if not args.drc:
        result.update(
            unverified(
                "the flow's KLayout DRC deck was not run: pass --drc SECONDS; it "
                "takes longer than an hour on two cores even for the smallest design"
            )
        )
        return result
    deck = os.path.join(platform_dir(layout["node"]), NODES[layout["node"]]["drc_deck"])
    drc = (
        "source /OpenROAD-flow-scripts/env.sh >/dev/null 2>&1 && cd %s && "
        "timeout -s KILL %d klayout -b -z -rd in_gds=%s/results/6_1_merged.gds "
        "-rd report_file=%s/reports/6_drc.lyrdb -r %s"
        % (FLOW, args.drc, guest, guest, deck)
    )
    started = time.time()
    code = run(container(mounts, ["bash", "-c", drc]), deck_log, args.drc + GRACE)
    layout["seconds"]["klayout_drc"] = round(time.time() - started, 1)
    if code == "timeout" or not os.path.exists(report):
        result.update(unverified("KLayout DRC did not finish within %s s" % args.drc))
        # Batch mode names each statement of the deck as it starts it.
        if os.path.exists(deck_log):
            result["drc_progress"] = drc_progress(read_text(deck_log))
        return result
    code, summed = summarise_drc(
        mounts,
        log_dir,
        root,
        guest,
        "6_drc.lyrdb",
        "drc-summary.json",
        "klayout-summary.log",
    )
    if summed is None:
        result.update(
            unverified("the KLayout DRC report could not be read (exit %s)" % code)
        )
        return result
    result.update(summed)
    result["deck"] = os.path.basename(deck)
    return result


def score_ariadne_check(layout, args, mounts, log_dir):
    """Run this repository's checker on the same DEF and netlist.

    It is built on the host as a static binary and mounted read-only; the
    input netlist and reference floorplan the release does not carry are
    named and left absent, so the checker reports them itself.
    """
    directory = design_dir(layout["node"], layout["design"])
    if not args.ariadne_check:
        return unverified("not requested (--ariadne-check DIR)")
    if directory is None:
        return unverified(
            "the pinned flow has no LEF and Liberty selection for this design"
        )
    lefs, libs, missing = collateral(layout["node"], layout["masters"])
    if missing:
        return unverified("the pinned platform cannot supply %s" % ", ".join(missing))
    guest = "/data/work/%s/check" % layout["slug"]
    root = os.path.join(args.work, layout["slug"], "check")
    request = {
        "schema": "ariadne-pnr/check-request/1",
        "top": layout["top"],
        "inputs": {
            "netlist": "input.v",
            "def": "floorplan.def",
            "lef": ["lef/" + os.path.basename(path) for path in lefs],
            "liberty": ["lib/" + os.path.basename(path) for path in libs],
        },
        "submission": {
            "def": os.path.relpath(layout["def_guest"], guest),
            "netlist": os.path.relpath(layout["verilog_guest"], guest),
        },
        "tools": {"yosys": YOSYS},
        "max_findings": 20,
    }
    os.makedirs(os.path.join(root, "lef"), exist_ok=True)
    os.makedirs(os.path.join(root, "lib"), exist_ok=True)
    with open(os.path.join(root, "request.json"), "w", encoding="utf-8") as handle:
        json.dump(request, handle, indent=1, sort_keys=True)
        handle.write("\n")
    copies = " && ".join(
        "cp %s %s/%s/" % (path, guest, kind)
        for kind, paths in (("lef", lefs), ("lib", libs))
        for path in paths
    )
    command = [
        "bash",
        "-c",
        "source /OpenROAD-flow-scripts/env.sh >/dev/null 2>&1 && %s && "
        "/tool/ariadne-check %s/request.json --output %s/report.json"
        % (copies, guest, guest),
    ]
    started = time.time()
    code = run(
        container(mounts + [("ro", args.ariadne_check, "/tool")], command),
        os.path.join(log_dir, "ariadne-check.log"),
        args.openroad_timeout,
    )
    layout["seconds"]["ariadne_check"] = round(time.time() - started, 1)
    path = os.path.join(root, "report.json")
    if not os.path.exists(path):
        return unverified("ariadne-check wrote no report (exit %s)" % code)
    report = load(path)
    gates = {}
    for gate in report["gates"]:
        gates[gate["name"]] = {
            "status": gate["status"],
            "checks": [
                {
                    "name": check["name"],
                    "status": check["status"],
                    "findings": [
                        dict(
                            status=f["status"],
                            code=f["code"],
                            subject=f["subject"],
                            message=f["message"],
                        )
                        for f in check["findings"][:5]
                    ],
                }
                for check in gate["checks"]
            ],
        }
    return {
        "status": "verified",
        "verdict": report["verdict"],
        "exit_status": code,
        "gates": gates,
        "tools": report["tools"],
        "report_sha256": sha256(path),
    }


def recount(layout, args, mounts, log_dir, text):
    """A copy of the DEF re-counted in the LEF's unit, for OpenROAD to read it.

    compare.def_unit reads the DEF's site against the platform's: a site n
    stock sites wide means the integers count n times the units the header
    declares. rescale_def.py writes the copy inside the container and its own
    record; the released file is never touched. Returns the copy's container
    path, or None when there is nothing to do or no copy was written, with the
    record either way.
    """
    unit = compare.def_unit(text.get("sites"))
    declared = text["design"]["dbu_per_micron"]
    record = {"declared_per_micron": declared, "status": "not needed"}
    if unit["status"] != "derived" or unit["site_ratio"] == 1:
        return None, record
    counted = declared * unit["site_ratio"]
    record.update(
        {
            "counted_in_per_micron": counted,
            "def_unit": unit,
            "status": "not requested",
        }
    )
    if not args.recount:
        return None, record
    guest = "/data/work/%s/recounted" % layout["slug"]
    root = os.path.join(args.work, layout["slug"], "recounted")
    for stale in ("def-recounted.def", "record.json", "def-recounted.def.part"):
        if os.path.exists(os.path.join(root, stale)):
            os.remove(os.path.join(root, stale))
    os.makedirs(root, exist_ok=True)
    code = run(
        container(
            mounts,
            [
                "python3",
                "/data/scripts/rescale_def.py",
                "--def",
                layout["def_guest"],
                "--counted-in",
                str(counted),
                "--units",
                str(NODES[layout["node"]]["tech_dbu_per_micron"]),
                "--round",
                "--out",
                guest + "/def-recounted.def",
                "--record",
                guest + "/record.json",
            ],
        ),
        os.path.join(log_dir, "rescale.log"),
    )
    path = os.path.join(root, "record.json")
    if not os.path.exists(path):
        return None, dict(
            record,
            status="failed",
            reason="rescale_def.py wrote no record (exit %s)" % code,
        )
    record.update(load(path))
    if record["status"] != "written":
        return None, dict(record, status="refused")
    return guest + "/def-recounted.def", record


def openroad_scores(layout, args, mounts, log_dir):
    """OpenROAD under each constraints file; the first is the headline.

    Each file gets its own session: reading a second constraints file into a
    session leaves the first behind (measured on bp_be: re-reading the same
    file after another gave a different worst slack), so nothing is shared.
    Power, the electrical checks and area are reported for the headline only.
    """
    # The models come first: without them no constraint can be applied, and
    # that is the reason to report.
    _, _, missing = collateral(
        layout["node"], layout["masters"], design_dir(layout["node"], layout["design"])
    )
    if missing:
        return unverified(
            "the pinned platform cannot supply %s, and the library the layout "
            "was built against is not released" % ", ".join(missing)
        )
    files, record = constraints_for(layout, args, mounts, log_dir)
    if files is None:
        if "retarget" in record:
            return unverified(
                "the flow's constraints could not be prepared for OpenROAD: %s"
                % record["retarget"]["reason"]
            )
        return unverified(
            "the pinned flow has no constraints for this design, so timing, power "
            "and the electrical checks have no input"
        )
    recount = layout.get("recount") or {}
    if recount.get("status") in ("not requested", "failed", "refused"):
        return unverified(
            "the DEF declares %s units per micron but counts in %s, finer than the "
            "LEF's %s, which OpenROAD refuses; no copy re-counted in the LEF's unit "
            "was read: %s"
            % (
                recount["declared_per_micron"],
                recount["counted_in_per_micron"],
                NODES[layout["node"]]["tech_dbu_per_micron"],
                "pass --recount to write one"
                if recount["status"] == "not requested"
                else recount.get("reason", "rescale_def.py wrote no copy"),
            )
        )
    headline = score_openroad(layout, args, mounts, log_dir, files[0])
    headline["clock"] = record
    if headline["status"] == "verified" and len(files) > 1:
        headline["variants"] = {}
        for variant in files[1:]:
            extra = score_openroad(layout, args, mounts, log_dir, variant)
            if extra["status"] == "verified":
                extra = {
                    "status": "verified",
                    "exit_status": extra["exit_status"],
                    "timing": extra["result"]["timing"],
                }
            headline["variants"][variant["label"]] = extra
    return headline


def score(layout, args):
    mounts = [("ro", HERE, "/data/scripts"), ("rw", args.work, "/data/work")]
    log_dir = os.path.join(args.work, layout["slug"], "logs")
    for name in ("logs", "stats", "openroad"):
        os.makedirs(os.path.join(args.work, layout["slug"], name), exist_ok=True)
    stats = "/data/work/%s/stats/stats.json" % layout["slug"]
    command = [
        "python3",
        "/data/scripts/layout_stats.py",
        "--def",
        layout["def_guest"],
        "--verilog",
        layout["verilog_guest"],
        "--out",
        stats,
    ]
    code = run(container(mounts, command), os.path.join(log_dir, "layout_stats.log"))
    if code != 0:
        raise SystemExit(
            "layout_stats failed for %s; see %s" % (layout["slug"], log_dir)
        )
    stats_path = os.path.join(args.work, layout["slug"], "stats", "stats.json")
    os.rename(stats_path, stats_path + ".no-lef")
    layout["masters"] = load(stats_path + ".no-lef")["instances"]["by_master"]
    directory = design_dir(layout["node"], layout["design"])
    lefs, _, missing = collateral(layout["node"], layout["masters"], directory)
    # Every macro LEF the platform has goes to the area sum; the masters the
    # library lacks are then reported inside the result.
    macro_lefs = sorted(
        path
        for path in IN_IMAGE
        if path.endswith(".lef")
        and (
            path.startswith(platform_dir(layout["node"]) + "/lef/fakeram")
            or (directory and path.startswith(directory + "/lef/"))
        )
    )
    for lef in lefs + macro_lefs:
        command += ["--lef", lef]
    code = run(container(mounts, command), os.path.join(log_dir, "layout_stats.log"))
    if code != 0:
        raise SystemExit(
            "layout_stats with LEF failed for %s; see %s" % (layout["slug"], log_dir)
        )
    layout_text = load(stats_path)
    area = layout_text["area"]
    if area["status"] == "verified" and area["masters_missing_from_library"]["count"]:
        layout_text["area"] = dict(
            unverified(
                "cell area needs the LEF of %s, which the pinned platform lacks"
                % ", ".join(area["masters_missing_from_library"]["examples"][:5])
            ),
            partial_instance_area_um2_of_known_masters=area["instance_area_um2"],
            die_in_declared_def_units_um2=area["die_area_um2"],
        )
    layout["recount"] = None
    if args.structure_only:
        tools = {
            name: unverified("not requested (--structure-only)")
            for name in ("openroad", "klayout", "ariadne_check")
        }
    else:
        if not missing:
            scored, layout["recount"] = recount(
                layout, args, mounts, log_dir, layout_text
            )
            layout["def_scored_guest"] = scored
        tools = {
            "openroad": openroad_scores(layout, args, mounts, log_dir),
            "klayout": (
                unverified("not requested (--skip-klayout)")
                if args.skip_klayout
                else score_klayout(layout, args, mounts, log_dir)
            ),
            "ariadne_check": score_ariadne_check(layout, args, mounts, log_dir),
        }
    result = {
        "schema_version": 1,
        "id": layout["id"],
        "source": layout["source"],
        "node": layout["node"],
        "design": layout["design"],
        "inputs": {
            "def": {
                "container_path": layout["def_guest"],
                "sha256": sha256(layout["def_path"]),
            },
            "verilog": {
                "container_path": layout["verilog_guest"],
                "sha256": sha256(layout["verilog_path"]),
            },
        },
        "image": IMAGE,
        "tools": TOOLS,
        "seconds": layout["seconds"],
        "layout": layout_text,
        **tools,
    }
    if layout.get("recount"):
        result["inputs"]["def"]["recounted"] = layout["recount"]
    out = os.path.join(args.work, layout["slug"], "score.json")
    targets = [out] + (
        [os.path.join(args.results, "%s.json" % layout["slug"])] if args.results else []
    )
    dump(result, *targets)
    print(
        "%s: grid %s, openroad %s, klayout %s -> %s"
        % (
            layout["slug"],
            result["layout"]["grid"]["status"],
            result["openroad"]["status"],
            result["klayout"]["status"],
            out,
        )
    )
    if layout.get("recount") and layout["recount"]["status"] != "not needed":
        print("  DEF re-counted: %s" % layout["recount"]["status"])
    for name in ("openroad", "klayout", "ariadne_check"):
        if result[name]["status"] == "unverified":
            print("  %s unverified: %s" % (name, result[name]["reason"]))
    if result["ariadne_check"]["status"] == "verified":
        print(
            "  ariadne-check verdict %s: %s"
            % (
                result["ariadne_check"]["verdict"],
                ", ".join(
                    "%s %s" % (name, gate["status"])
                    for name, gate in result["ariadne_check"]["gates"].items()
                ),
            )
        )


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("layouts", nargs="+")
    parser.add_argument("--work", required=True)
    parser.add_argument("--results")
    parser.add_argument("--source", choices=("release", "baseline"), default="release")
    parser.add_argument(
        "--drc",
        type=int,
        default=0,
        help="seconds for the KLayout DRC deck; 0 skips it",
    )
    parser.add_argument(
        "--lef-drc",
        type=int,
        default=0,
        help="seconds for a KLayout deck of the tech LEF's minimum width and spacing "
        "on the merged GDS (lef_deck.py); 0 skips it. It is not the flow's deck",
    )
    parser.add_argument("--skip-klayout", action="store_true")
    parser.add_argument(
        "--recount",
        action="store_true",
        help="read a DEF whose header understates its unit through a copy re-counted "
        "in the LEF's unit (rescale_def.py); the copy rounds the wire centrelines the "
        "DEF states in half-units and the record counts them",
    )
    parser.add_argument(
        "--structure-only",
        action="store_true",
        help="measure only what the DEF, LEF and Verilog text states; run no tool",
    )
    parser.add_argument(
        "--ariadne-check",
        help="directory holding a static ariadne-check binary, built on the host with "
        "RUSTFLAGS='-C target-feature=+crt-static'; runs it on the same files",
    )
    parser.add_argument("--openroad-timeout", type=int, default=7200)
    parser.add_argument("--klayout-timeout", type=int, default=1800)
    parser.add_argument(
        "--cc-model",
        type=int,
        default=101,
        help="OpenRCX coupling model: 101 keeps coupling caps, 10 grounds them (the "
        "flow's default)",
    )
    parser.add_argument(
        "--spef-round-trip",
        action="store_true",
        help="write the extracted parasitics to a SPEF and read that back before "
        "timing, as the flow's own final report does; by default timing reads the "
        "extraction in memory",
    )
    parser.add_argument(
        "--clock",
        choices=("table3", "file"),
        help="period to time a released layout at: table3 (default) rewrites the "
        "flow's constraints to the paper's period where they differ and records "
        "the rewrite; file times it as the flow wrote it. A baseline is always "
        "timed as the flow wrote it, because the flow ran on that file",
    )
    args = parser.parse_args()
    args.clock = args.clock or ("table3" if args.source == "release" else "file")
    args.work = os.path.abspath(args.work)
    args.results = os.path.abspath(args.results) if args.results else None
    os.makedirs(args.work, exist_ok=True)
    measure_image(args)
    for layout_id in args.layouts:
        node, _, design = layout_id.partition("-")
        if node not in NODES or not design:
            raise SystemExit("not a <node>-<design> layout id: %s" % layout_id)
        if args.source == "release":
            slug = layout_id
            paths = [
                os.path.join(args.work, "unpacked", "%s.%s" % (layout_id, kind))
                for kind in ("def", "v")
            ]
            guests = [
                "/data/work/unpacked/%s.%s" % (layout_id, kind) for kind in ("def", "v")
            ]
        else:
            slug = "baseline-" + layout_id
            paths = [
                os.path.join(args.work, "baseline", layout_id, "6_final." + kind)
                for kind in ("def", "v")
            ]
            guests = [
                "/data/work/baseline/%s/6_final.%s" % (layout_id, kind)
                for kind in ("def", "v")
            ]
        if not all(os.path.exists(path) for path in paths):
            raise SystemExit(
                "missing %s: unpack the release or run the baseline first" % paths[0]
            )
        score(
            {
                "id": layout_id,
                "slug": slug,
                "source": args.source,
                "node": node,
                "design": design,
                "top": TOP_NAMES.get(design, DESIGN_DIRS.get(design, design)),
                "def_path": paths[0],
                "verilog_path": paths[1],
                "def_guest": guests[0],
                "verilog_guest": guests[1],
                "seconds": {},
            },
            args,
        )
    return 0


if __name__ == "__main__":
    sys.exit(main())
