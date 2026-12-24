#!/usr/bin/env python3
"""Score released Agentic-EDA layouts with the pinned open tools.

Runs on the host but never touches the downloads itself: every step that
reads a layout runs inside the network-less container (container.sh), and
only the JSON those steps write is read back here.

  scripts/agentic-eda/score.py --work DIR [--results DIR] [--drc SECONDS]
      [--source release|baseline] [--skip-klayout] LAYOUT_ID...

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

HERE = os.path.dirname(os.path.abspath(__file__))
FLOW = "/OpenROAD-flow-scripts/flow"
DEFAULT_IMAGE = "openroad/orfs@sha256:bb7f31697fb8466ab61852fc796376cc16d9df38f762ccb733218b8a5e55824b"
DESIGN_DIRS = {"bp_fe": "bp_fe_top", "bp_be": "bp_be_top", "bp_multi": "bp_multi_top"}
SDC_FILES = {"ariane133": "ariane.sdc"}
CONFIGURED = {("asap7", "swerv_wrapper")}
YOSYS = {
    "binary": "/OpenROAD-flow-scripts/tools/install/yosys/bin/yosys",
    "version": "Yosys 0.68",
    "timeout_s": 600,
}
SAFE_TOKEN = re.compile(r"^[A-Za-z0-9_./+$-]+$")
MACRO_FILE = re.compile(r"^[A-Za-z][A-Za-z0-9_]*$")
GDS_HEADER = struct.Struct(">HBB")
GDS_BGNLIB, GDS_BGNSTR = 0x01, 0x05
GDS_DATE_BYTES = 24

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
        "has_design_config": True,
    },
    "asap7": {
        "platform": "asap7",
        "tech_lef": "lef/asap7_tech_1x_201209.lef",
        "std_lefs": [
            "lef/asap7sc7p5t_28_R_1x_220121a.lef",
            "lef/asap7sc7p5t_28_L_1x_220121a.lef",
            "lef/asap7sc7p5t_28_SL_1x_220121a.lef",
        ],
        "liberty": [
            "lib/NLDM/asap7sc7p5t_AO_RVT_TT_nldm_211120.lib.gz",
            "lib/NLDM/asap7sc7p5t_AO_LVT_TT_nldm_211120.lib.gz",
            "lib/NLDM/asap7sc7p5t_AO_SLVT_TT_nldm_211120.lib.gz",
        ],
        "macro_lef": "lef/{macro}.lef",
        "macro_lib": None,
        "rcx_rules": "rcx_patterns.rules",
        "drc_deck": "drc/asap7.lydrc",
        "has_design_config": False,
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


def collateral(node, masters):
    """LEF and Liberty files for the masters a layout uses, and the ones the
    pinned platform cannot supply."""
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
        lef = os.path.join(platform, table["macro_lef"].format(macro=master))
        lib = (
            os.path.join(platform, table["macro_lib"].format(macro=master))
            if table["macro_lib"]
            else None
        )
        if lef not in IN_IMAGE or lib is None or lib not in IN_IMAGE:
            missing.append(master)
            continue
        lefs.append(lef)
        libs.append(lib)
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
    listing = (
        "find %s/platforms -name '*.lef' -o -name '*.lib' -o -name '*.gz' | sort" % FLOW
    )
    log = os.path.join(args.work, "image-files.log")
    run(container(mounts, ["bash", "-c", listing]), log)
    with open(log, encoding="utf-8") as handle:
        IN_IMAGE.update(line.strip() for line in handle if line.startswith(FLOW))
    versions = (
        "source /OpenROAD-flow-scripts/env.sh >/dev/null 2>&1; "
        "echo openroad=$(openroad -version 2>&1 | head -1); "
        "echo yosys=$(yosys -V); echo klayout=$(klayout -v)"
    )
    log = os.path.join(args.work, "tool-versions.log")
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


def score_openroad(layout, args, mounts, log_dir):
    lefs, libs, missing = collateral(layout["node"], layout["masters"])
    if missing:
        return unverified(
            "the pinned platform cannot supply %s, and the library the layout "
            "was built against is not released" % ", ".join(missing)
        )
    directory = design_dir(layout["node"], layout["design"])
    sdc = (
        [os.path.join(directory, SDC_FILES.get(layout["design"], "constraint.sdc"))]
        if directory
        else []
    )
    guest = "/data/work/%s/openroad" % layout["slug"]
    write_caller(
        os.path.join(args.work, layout["slug"], "openroad", "caller.tcl"),
        {
            "lef": lefs,
            "lib": libs,
            "def": [layout["def_guest"]],
            "out": [guest + "/score.json"],
            "report-dir": [guest],
            "sdc": sdc,
            "rcx-rules": [
                os.path.join(
                    platform_dir(layout["node"]), NODES[layout["node"]]["rcx_rules"]
                )
            ],
            "cc-model": [str(args.cc_model)],
            "expected-top": [layout["top"]],
        },
    )
    command = [
        "bash",
        "-c",
        "source /OpenROAD-flow-scripts/env.sh >/dev/null 2>&1 && "
        "openroad -no_init -threads 2 -exit %s/caller.tcl" % guest,
    ]
    started = time.time()
    code = run(
        container(mounts, command),
        os.path.join(log_dir, "openroad.log"),
        args.openroad_timeout,
    )
    layout["seconds"]["openroad"] = round(time.time() - started, 1)
    path = os.path.join(args.work, layout["slug"], "openroad", "score.json")
    if code == "timeout":
        return unverified("OpenROAD did not finish within %s s" % args.openroad_timeout)
    if not os.path.exists(path):
        return unverified("OpenROAD wrote no result (exit %s)" % code)
    result = load(path)
    if "error" in result:
        return unverified("OpenROAD stopped: %s" % result["error"])
    return {"status": "verified", "exit_status": code, "result": result}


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
    summary = os.path.join(root, "drc-summary.json")
    if os.path.exists(merged) and os.path.exists(report):
        # An earlier run left a complete DRC report behind: summarise it.
        code = run(
            container(
                mounts,
                [
                    "python3",
                    "/data/scripts/drc_summary.py",
                    "--lyrdb",
                    "%s/reports/6_drc.lyrdb" % guest,
                    "--out",
                    guest + "/drc-summary.json",
                ],
            ),
            os.path.join(log_dir, "klayout-summary.log"),
        )
        if code == 0 and os.path.exists(summary):
            result = load(summary)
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
        return unverified(
            "merging the DEF into the library GDS failed (exit %s)" % code
        )
    result = {"merged_gds": merged_digest(merged), "merge_exit_status": code}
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
        "source /OpenROAD-flow-scripts/env.sh >/dev/null 2>&1 && cd %s && klayout -zz "
        "-rd in_gds=%s/results/6_1_merged.gds -rd report_file=%s/reports/6_drc.lyrdb -r %s"
        % (FLOW, guest, guest, deck)
    )
    started = time.time()
    code = run(
        container(mounts, ["bash", "-c", drc]),
        os.path.join(log_dir, "klayout-drc.log"),
        args.drc,
    )
    layout["seconds"]["klayout_drc"] = round(time.time() - started, 1)
    if code == "timeout" or not os.path.exists(report):
        result.update(unverified("KLayout DRC did not finish within %s s" % args.drc))
        return result
    code = run(
        container(
            mounts,
            [
                "python3",
                "/data/scripts/drc_summary.py",
                "--lyrdb",
                "%s/reports/6_drc.lyrdb" % guest,
                "--out",
                guest + "/drc-summary.json",
            ],
        ),
        os.path.join(log_dir, "klayout-summary.log"),
    )
    if code != 0 or not os.path.exists(summary):
        result.update(
            unverified("the KLayout DRC report could not be read (exit %s)" % code)
        )
        return result
    result.update(load(summary))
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
    lefs, _, missing = collateral(layout["node"], layout["masters"])
    # Every macro LEF the platform has goes to the area sum; the masters the
    # library lacks are then reported inside the result.
    macro_lefs = sorted(
        path
        for path in IN_IMAGE
        if path.startswith(platform_dir(layout["node"]) + "/lef/fakeram")
        and path.endswith(".lef")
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
    if args.structure_only:
        tools = {
            name: unverified("not requested (--structure-only)")
            for name in ("openroad", "klayout", "ariadne_check")
        }
    else:
        tools = {
            "openroad": score_openroad(layout, args, mounts, log_dir),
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
    parser.add_argument("--skip-klayout", action="store_true")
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
    args = parser.parse_args()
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
                "top": DESIGN_DIRS.get(design, design),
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
