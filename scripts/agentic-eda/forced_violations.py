#!/usr/bin/env python3
"""Prove the electrical checks count violators and refuse a check without a limit.

  scripts/agentic-eda/forced_violations.py --work DIR

Needs docker and the image pinned in container.sh. It routes the five-gate
Nangate45 design in forced_violations/ inside that image, then scores it with
score.tcl twice: under constraints that set no limit (plain.sdc) and under
limits the design cannot meet (forced.sdc). The counts follow from the
netlist:

  max transition    the output ports y and z, the only pins given a limit: 2
  max capacitance   the input ports a and b, each driving at least 1 fF:     2
  max fanout        port b, which drives two gates against a limit of 0.5:   1

Under the plain constraints the fanout check must come back `unverified`,
because the Nangate45 library states no fanout limit and the constraints set
none. Exit status 0 when score.tcl reports exactly that, 1 otherwise.
"""

import argparse
import os
import sys

import score

PLATFORM = "/OpenROAD-flow-scripts/flow/platforms/nangate45"
SCORER = {
    "lef": [
        PLATFORM + "/lef/NangateOpenCellLibrary.tech.lef",
        PLATFORM + "/lef/NangateOpenCellLibrary.macro.mod.lef",
    ],
    "lib": [PLATFORM + "/lib/NangateOpenCellLibrary_typical.lib"],
    "rcx-rules": [PLATFORM + "/rcx_patterns.rules"],
    "cc-model": ["101"],
    "expected-top": ["top"],
}
TITLES = {
    "max_transition": "max slew",
    "max_capacitance": "max capacitance",
    "max_fanout": "max fanout",
}
EXPECTED = {
    "plain": {"max_transition": 0, "max_capacitance": 0, "max_fanout": "unverified"},
    "forced": {"max_transition": 2, "max_capacitance": 2, "max_fanout": 1},
}
OPENROAD = (
    "source /OpenROAD-flow-scripts/env.sh >/dev/null 2>&1 && "
    "openroad -no_init -threads 2 -exit {}"
)


def holds(entry, want, rule):
    """Whether one electrical entry is what the netlist says it must be."""
    if want == "unverified":
        return entry.get(
            "status"
        ) == "unverified" and f"no {TITLES[rule]} limit" in entry.get("reason", "")
    return (
        entry.get("status") == "verified"
        and entry.get("violators") == want
        and bool(entry.get("limit_probe"))
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--work", required=True, help="where the DEF and reports go")
    args = parser.parse_args()
    args.work = os.path.abspath(args.work)
    os.makedirs(args.work, exist_ok=True)
    mounts = [
        ("ro", os.path.dirname(os.path.abspath(__file__)), "/data/scripts"),
        ("rw", args.work, "/data/work"),
    ]

    build = os.path.join(args.work, "build.log")
    code = score.run(
        score.container(
            mounts,
            [
                "bash",
                "-c",
                OPENROAD.format("/data/scripts/forced_violations/build.tcl"),
            ],
        ),
        build,
        600,
    )
    if code != 0:
        print(f"routing the design failed (exit {code}); see {build}")
        return 1

    failures = 0
    for name, expected in EXPECTED.items():
        guest = "/data/work/" + name
        score.write_caller(
            os.path.join(args.work, name, "caller.tcl"),
            dict(
                SCORER,
                **{
                    "def": ["/data/work/top.def"],
                    "out": [guest + "/score.json"],
                    "report-dir": [guest],
                    "sdc": [f"/data/scripts/forced_violations/{name}.sdc"],
                },
            ),
        )
        code = score.run(
            score.container(
                mounts, ["bash", "-c", OPENROAD.format(guest + "/caller.tcl")]
            ),
            os.path.join(args.work, name + ".log"),
            600,
        )
        path = os.path.join(args.work, name, "score.json")
        if code != 0 or not os.path.exists(path):
            print(f"{name}: OpenROAD wrote no result (exit {code})")
            failures += 1
            continue
        result = score.load(path)
        for rule, want in expected.items():
            entry = result.get("electrical", {}).get(rule, {})
            if holds(entry, want, rule):
                verdict = "ok"
            else:
                verdict = f"WRONG, expected {want}"
                failures += 1
            probe = entry.get("limit_probe")
            compared = (
                f"{probe['pin']} against a limit of {probe['limit']}: {probe['verdict']}"
                if probe
                else entry.get("reason", "")
            )
            print(
                f"{name:<6} {rule:<16} {entry.get('status'):<10} "
                f"{entry.get('violators', '-')!s:<10} {compared}  {verdict}"
            )
    print(f"{failures} wrong of {sum(len(e) for e in EXPECTED.values())}")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
