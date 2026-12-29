#!/usr/bin/env python3
"""Compare `ariadne-check`'s antenna gate with OpenROAD `check_antennas`.

Both tools are given the same LEF files and DEF, by path. The comparison is of
the sets of violating nets, and the JSON it prints holds each tool's own
numbers so that a difference can be traced to a rule or an input. A missing
tool or input is reported as an explicit skip.

    python3 scripts/checker/antenna.py --checker target/release/ariadne-check \\
        --lef tech.lef --lef cells.lef --def routed.def [--expect NET]

Exit status: 0 compared or skipped, 1 an `--expect` net that a tool did not
report, 2 a tool that ran and failed.
"""

import argparse
import hashlib
import json
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path


def skip(reason):
    print(json.dumps({"status": "skipped", "reason": reason}, indent=2))
    sys.exit(0)


def broken(tool, output):
    print(f"{tool} failed:\n{output}", file=sys.stderr)
    sys.exit(2)


def ours(checker, lefs, routed, work):
    """The antenna gate of one `ariadne-check` run. The other gates have no
    inputs here and stay unverified."""
    absent = {"binary": "ariadne-antenna-compare-absent"}
    request = {
        "schema": "ariadne-pnr/check-request/1",
        "top": "compare",
        "inputs": {"netlist": "none.v", "def": "none.def", "lef": lefs, "liberty": ["none.lib"]},
        "submission": {"def": routed, "netlist": "none.v"},
        "tools": {"yosys": absent, "klt": absent, "openroad": absent},
        "max_findings": 1000,
    }
    (work / "request.json").write_text(json.dumps(request))
    run = subprocess.run([checker, str(work / "request.json")], capture_output=True, text=True)
    if run.returncode not in (0, 1, 3):
        broken("ariadne-check", run.stderr)
    gate = next(g for g in json.loads(run.stdout)["gates"] if g["name"] == "antenna_ratios")
    part = gate["checks"][0]
    violations, unverified = {}, {}
    for finding in part["findings"]:
        found = violations if finding["code"] == "antenna_ratio" else unverified
        found.setdefault(finding["subject"], []).append(finding["message"])
    return {
        "status": gate["status"],
        "counts": part["counts"],
        "omitted": part["omitted"],
        "violations": violations,
        "unverified": unverified,
    }


def theirs(openroad, lefs, routed, work):
    """The version and violating nets of OpenROAD's `check_antennas`."""
    version = subprocess.run([openroad, "-version"], capture_output=True, text=True)
    report = work / "antennas.rpt"
    script = work / "antennas.tcl"
    script.write_text(
        "".join(f"read_lef {{{lef}}}\n" for lef in lefs)
        + f"read_def {{{routed}}}\ncheck_antennas -report_file {{{report}}}\n"
    )
    run = subprocess.run(
        [openroad, "-no_init", "-exit", str(script)], capture_output=True, text=True
    )
    if run.returncode != 0 or not report.exists():
        broken("openroad", run.stdout + run.stderr)
    violations, net, pin, layer, previous = {}, None, None, None, ""
    for line in report.read_text().splitlines():
        if match := re.match(r"Net: (.*?)(?: \(VIOLATED\))?$", line.strip()):
            net = match[1]
        elif match := re.match(r"Pin:\s+(\S+)", line.strip()):
            pin = match[1]
        elif match := re.match(r"Layer: (\S+)", line.strip()):
            layer = match[1]
        elif "Required ratio" in line and "(VIOLATED)" in line:
            text = " ".join(f"{previous} {line}".replace("(VIOLATED)", "").split())
            violations.setdefault(net, []).append(f"pin {pin} on layer {layer}: {text}")
        previous = line
    return version.stdout.strip(), violations


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--checker", default="ariadne-check")
    parser.add_argument("--openroad", default="openroad")
    parser.add_argument("--lef", action="append", required=True, help="technology LEF first")
    parser.add_argument("--def", dest="routed", required=True)
    parser.add_argument("--pdk-version", help="recorded as given")
    parser.add_argument("--expect", action="append", default=[], help="a net both must report")
    args = parser.parse_args()

    for tool in (args.checker, args.openroad):
        if shutil.which(tool) is None:
            skip(f"no {tool} on this host")
    for path in [*args.lef, args.routed]:
        if not Path(path).is_file():
            skip(f"no input {path}")
    lefs = [str(Path(path).resolve()) for path in args.lef]
    routed = str(Path(args.routed).resolve())
    inputs = {
        Path(path).name: hashlib.sha256(Path(path).read_bytes()).hexdigest()
        for path in [*lefs, routed]
    }
    with tempfile.TemporaryDirectory() as directory:
        work = Path(directory)
        checker = ours(shutil.which(args.checker), lefs, routed, work)
        version, other = theirs(args.openroad, lefs, routed, work)
    mine = set(checker["violations"])
    missed = [net for net in args.expect if net not in mine or net not in other]
    print(
        json.dumps(
            {
                "status": "compared",
                "openroad_version": version,
                "pdk_version": args.pdk_version,
                "input_sha256": inputs,
                "agree": sorted(mine & set(other)),
                "only_ariadne": sorted(mine - set(other)),
                "only_openroad": sorted(set(other) - mine),
                "ariadne": checker,
                "openroad_violations": other,
                "expected_but_not_reported": missed,
            },
            indent=2,
            sort_keys=True,
        )
    )
    sys.exit(1 if missed else 0)


if __name__ == "__main__":
    main()
