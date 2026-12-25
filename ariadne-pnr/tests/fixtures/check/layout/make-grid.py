"""Writes a clean DEF of ROWS x COLS inverters in chains, for timing the
`def_geometry` check. Usage, from the crate directory:

    python3 tests/fixtures/check/layout/make-grid.py ROWS COLS OUTDIR
    cargo run --release --bin ariadne-check -- OUTDIR/request.json

OUTDIR gets grid.def, a request and copies of the fixture's two LEF files.
The request names no usable tool, so only the DEF checks have what they need.
"""
import os
import shutil
import sys

rows, cols, out = int(sys.argv[1]), int(sys.argv[2]), sys.argv[3]
here = os.path.dirname(os.path.abspath(__file__))
os.makedirs(out, exist_ok=True)
for name in ("technology.lef", "cells.lef"):
    shutil.copy(os.path.join(here, "..", name), out)

lines = ["VERSION 5.8 ;", "DESIGN grid ;", "UNITS DISTANCE MICRONS 1000 ;"]
lines.append(f"COMPONENTS {rows * cols} ;")
for r in range(rows):
    for c in range(cols):
        lines.append(f"- u{r}_{c} LC_INV_1 + PLACED ( {c * 1000} {r * 2000} ) N ;")
lines.append("END COMPONENTS")
lines.append(f"NETS {rows * (cols - 1)} ;")
for r in range(rows):
    for c in range(cols - 1):
        y = r * 2000 + 1075
        lines.append(
            f"- n{r}_{c} ( u{r}_{c} Y ) ( u{r}_{c + 1} A ) "
            f"+ ROUTED M1 ( {c * 1000 + 775} {y} ) ( {c * 1000 + 1175} {y} ) ;"
        )
lines.append("END NETS")
lines.append("SPECIALNETS 2 ;")
for net, use, x, edge, rail in (
    ("VPWR", "POWER", -500, 0, 225),
    ("VGND", "GROUND", cols * 1000 + 500, cols * 1000, 675),
):
    lines.append(f"- {net} ( * {net} ) + USE {use}")
    lines.append(f"  + ROUTED M1 100 ( {x} {rail} ) ( {x} {(rows - 1) * 2000 + rail} )")
    for r in range(rows):
        y = r * 2000 + rail
        lines.append(f"  NEW M2 150 ( {x} {y} ) ( {edge} {y} )")
        lines.append(f"  NEW M1 0 ( {x} {y} ) M1_V1_M2")
    lines.append(";")
lines += ["END SPECIALNETS", "END DESIGN", ""]
with open(os.path.join(out, "grid.def"), "w") as f:
    f.write("\n".join(lines))
missing = '{"binary": "ariadne-no-tool"}'
with open(os.path.join(out, "request.json"), "w") as f:
    f.write(
        '{"schema": "ariadne-pnr/check-request/1", "top": "grid",\n'
        ' "inputs": {"netlist": "none.v", "def": "none.def",\n'
        '            "lef": ["technology.lef", "cells.lef"], "liberty": ["none.lib"]},\n'
        ' "submission": {"def": "grid.def", "netlist": "none.v"},\n'
        f' "tools": {{"yosys": {missing}, "klt": {missing}, "openroad": {missing}}}}}\n'
    )
