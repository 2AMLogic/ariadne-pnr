"""Write the GDS files of this directory as the flow's merge writes a layout.

Runs inside the pinned image, where KLayout's Python module is the klayout
binary's own; see README.md.

    klayout -zz -b -r make.py
"""

import time

import pya


def layout(x):
    """TOP holds a box and CHILD, which holds a box of its own."""
    ly = pya.Layout()
    ly.dbu = 0.001
    top = ly.create_cell("TOP")
    child = ly.create_cell("CHILD")
    top.shapes(ly.layer(1, 0)).insert(pya.Box(0, 0, 1000, 1000))
    child.shapes(ly.layer(2, 0)).insert(pya.Box(0, 0, 500, 500))
    top.insert(pya.CellInstArray(child.cell_index(), pya.Trans(x, 0)))
    return ly


ly = layout(2000)
ly.write("/out/dated_first.gds")
time.sleep(3)
ly.write("/out/dated_second.gds")
layout(2001).write("/out/moved.gds")
