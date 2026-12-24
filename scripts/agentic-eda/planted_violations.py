#!/usr/bin/env python3
"""Prove the tech-LEF deck counts planted violations and leaves legal boxes alone.

  scripts/agentic-eda/planted_violations.py --work DIR

Needs docker and the image pinned in container.sh. KLayout in that image
writes a GDS of six boxes on metal2 (13/0, database unit 0.5 nm), where the
Nangate45 tech LEF asks for a width and a spacing of 0.07 um. lef_deck.py
writes its deck from the platform's files and KLayout runs it on that GDS.
The geometry, in um, each group far from the others:

  one box 0.07 wide                                    legal
  one box 0.06 wide                                    metal2.width 1
  two boxes 0.07 wide, 0.07 apart                      legal
  two boxes 0.07 wide, 0.06 apart                      metal2.space 1

Every box is 1.0 long. Exit status 0 when the report holds exactly the items
in EXPECTED, 1 otherwise.
"""

import argparse
import json
import os
import sys

import score

PLATFORM = "/OpenROAD-flow-scripts/flow/platforms/nangate45"
# (left, width) of each box in um; all run from y = 0 to y = 1.
BOXES = [(0.0, 0.07), (1.0, 0.06), (2.0, 0.07), (2.14, 0.07), (3.0, 0.07), (3.13, 0.07)]
EXPECTED = {"metal2.width": 1, "metal2.space": 1}
WRITE_GDS = """\
import pya
layout = pya.Layout()
layout.dbu = 0.0005
top = layout.create_cell("top")
layer = layout.layer(13, 0)
for left, width in %r:
    top.shapes(layer).insert(pya.DBox(left, 0.0, left + width, 1.0))
layout.write("/data/work/planted.gds")
"""


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--work", required=True, help="where the GDS, deck and report go")
    args = parser.parse_args()
    args.work = os.path.abspath(args.work)
    os.makedirs(args.work, exist_ok=True)
    mounts = [
        ("ro", os.path.dirname(os.path.abspath(__file__)), "/data/scripts"),
        ("rw", args.work, "/data/work"),
    ]
    with open(os.path.join(args.work, "write_gds.py"), "w", encoding="utf-8") as handle:
        handle.write(WRITE_GDS % BOXES)
    for name in ("planted.gds", "planted.lyrdb", "summary.json"):
        path = os.path.join(args.work, name)
        if os.path.exists(path):
            os.remove(path)

    command = (
        "source /OpenROAD-flow-scripts/env.sh >/dev/null 2>&1 && "
        "klayout -b -z -r /data/work/write_gds.py && "
        f"python3 /data/scripts/lef_deck.py --lef {PLATFORM}/lef/NangateOpenCellLibrary.tech.lef "
        f"--lyt {PLATFORM}/FreePDK45.lyt --out /data/work/lef-deck.drc && "
        "klayout -b -z -rd in_gds=/data/work/planted.gds "
        "-rd report_file=/data/work/planted.lyrdb -r /data/work/lef-deck.drc && "
        "python3 /data/scripts/drc_summary.py --lyrdb /data/work/planted.lyrdb "
        "--out /data/work/summary.json"
    )
    log = os.path.join(args.work, "planted.log")
    code = score.run(score.container(mounts, ["bash", "-c", command]), log, 600)
    path = os.path.join(args.work, "summary.json")
    if code != 0 or not os.path.exists(path):
        print(f"the deck wrote no result (exit {code}); see {log}")
        return 1
    summary = score.load(path)
    print(json.dumps(summary, indent=1, sort_keys=True))
    ok = summary.get("by_category") == EXPECTED and summary.get("violations") == sum(
        EXPECTED.values()
    )
    print("ok" if ok else f"WRONG, expected {EXPECTED}")
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
