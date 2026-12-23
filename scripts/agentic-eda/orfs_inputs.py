#!/usr/bin/env python3
"""Record the OpenROAD-flow-scripts inputs of each design, with digests.

Runs INSIDE the pinned, network-less container (see container.sh) and reads
only the flow's own files:

  orfs_inputs.py --out inputs.json

For every design it resolves the flow's configuration the way the flow does
(platform first, then the design), and hashes the RTL, constraints and macro
models so a later run can tell whether its inputs moved. A design without a
configuration on a platform is recorded as such, not guessed.
"""

import argparse
import hashlib
import json
import os
import re
import sys

FLOW = "/OpenROAD-flow-scripts/flow"
DESIGNS = [
    "bp_fe",
    "bp_be",
    "swerv_wrapper",
    "black_parrot",
    "bp_multi",
    "ariane133",
    "ariane136",
]
DESIGN_DIRS = {"bp_fe": "bp_fe_top", "bp_be": "bp_be_top", "bp_multi": "bp_multi_top"}
PLATFORMS = {"nangate45": "ng45", "asap7": "asap7"}
BUILTINS = {"DESIGN_HOME": FLOW + "/designs"}
WANTED = [
    "DESIGN_NAME",
    "DESIGN_NICKNAME",
    "PLATFORM",
    "SYNTH_HIERARCHICAL",
    "DIE_AREA",
    "CORE_AREA",
    "CORE_UTILIZATION",
    "PLACE_DENSITY",
    "PLACE_DENSITY_LB_ADDON",
    "ABC_AREA",
    "MACRO_PLACE_HALO",
    "RTLMP_MIN_CHANNEL_SIZE",
    "GPL_RANDOM_SEED",
    "GPL_KEEP_OVERFLOW",
    "GPL_PLACE_IOS",
]
CLOCK = re.compile(r"^\s*set\s+clk_period\s+(\S+)", re.M)
CREATE_CLOCK = re.compile(r"create_clock[^\n]*-period\s+(\S+)")


def sha256(path):
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for block in iter(lambda: handle.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def read_config(path):
    """export NAME = value lines, backslash continuations joined."""
    values = {}
    with open(path, "r", encoding="utf-8", errors="replace") as handle:
        text = handle.read().replace("\\\n", " ")
    for line in text.splitlines():
        match = re.match(r"\s*export\s+(\w+)\s*(:?\+=|=|\?=)\s*(.*)$", line)
        if match and match.group(2) != "?=":
            values[match.group(1)] = match.group(3).split("#", 1)[0].strip()
    return values


def expand(text, values, depth=0):
    if depth > 20:
        return text
    return re.sub(
        r"\$\((\w+)\)",
        lambda m: expand(values.get(m.group(1), ""), values, depth + 1),
        text,
    )


def file_record(path):
    if not os.path.isfile(path):
        return {"path": path, "status": "missing"}
    return {"path": path, "bytes": os.path.getsize(path), "sha256": sha256(path)}


def design_record(platform, design):
    directory = os.path.join(FLOW, "designs", platform, DESIGN_DIRS.get(design, design))
    config = os.path.join(directory, "config.mk")
    if not os.path.isfile(config):
        return {
            "status": "no configuration in the pinned flow",
            "config": config,
            "rtl": [],
            "sdc": None,
        }
    platform_config = read_config(
        os.path.join(FLOW, "platforms", platform, "config.mk")
    )
    values = dict(platform_config)
    values.update(read_config(config))
    values["PLATFORM_DIR"] = FLOW + "/platforms/" + values.get("PLATFORM", platform)
    values.update(BUILTINS)
    record = {"status": "configured", "config": file_record(config), "settings": {}}
    for name in WANTED:
        if name in values:
            record["settings"][name] = expand(values[name], values)
    record["rtl"] = [
        file_record(os.path.join(FLOW, expand(item, values)))
        for item in values.get("VERILOG_FILES", "").split()
    ]
    sdc = (
        os.path.join(FLOW, expand(values["SDC_FILE"], values))
        if values.get("SDC_FILE")
        else None
    )
    if sdc and os.path.isfile(sdc):
        text = open(sdc, "r", encoding="utf-8", errors="replace").read()
        period = CLOCK.search(text) or CREATE_CLOCK.search(text)
        record["sdc"] = dict(
            file_record(sdc),
            clock_period_as_written=period.group(1) if period else None,
        )
    else:
        record["sdc"] = {"path": sdc, "status": "missing"} if sdc else None
    record["macro_models"] = [
        os.path.basename(os.path.join(FLOW, expand(item, values)))
        for item in values.get("ADDITIONAL_LEFS", "").split()
    ]
    return record


def platform_record(platform):
    base = os.path.join(FLOW, "platforms", platform)
    config = read_config(os.path.join(base, "config.mk"))
    names = [
        "TECH_LEF",
        "SC_LEF",
        "LIB_FILES",
        "RCX_RULES",
        "KLAYOUT_DRC_FILE",
        "GDS_FILES",
    ]
    files = {}
    for name in names:
        values = dict(config)
        values["PLATFORM_DIR"] = base
        for item in expand(config.get(name, ""), values).split():
            path = os.path.join(FLOW, item)
            if "$" in path:
                continue
            files.setdefault(name, []).append(file_record(path))
    return {
        "config": file_record(os.path.join(base, "config.mk")),
        "files": files,
        "macro_lef_present": sorted(
            name[8:-4]
            for name in os.listdir(os.path.join(base, "lef"))
            if name.startswith("fakeram") and name.endswith(".lef")
        ),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--out", required=True)
    args = parser.parse_args()
    result = {"schema_version": 1, "flow_root": FLOW, "platforms": {}, "designs": {}}
    for platform, node in PLATFORMS.items():
        result["platforms"][platform] = platform_record(platform)
        for design in DESIGNS:
            result["designs"]["%s-%s" % (node, design)] = design_record(
                platform, design
            )
    with open(args.out, "w", encoding="utf-8") as handle:
        json.dump(result, handle, indent=1, sort_keys=True)
        handle.write("\n")
    for name, record in result["designs"].items():
        print("%-20s %s" % (name, record["status"]))
    return 0


if __name__ == "__main__":
    sys.exit(main())
