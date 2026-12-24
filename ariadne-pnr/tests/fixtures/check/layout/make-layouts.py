# Regenerates the two layouts in this directory. They are original shapes on
# the sky130 met1 drawing layer (68/20) at 1000 DBU per micron, made for the
# checker's DRC tests with KLayout 0.30.12 in batch mode:
#
#   klayout -b -r make-layouts.py
#
# Two 1.0 x 1.0 micron runs of met1, 0.35 micron apart in met1_spaced.gds,
# which the curated sky130 deck reports clean, and 0.05 micron apart in
# met1_crowded.gds, which it reports as met1.space.1. Nothing here comes
# from another tool's test files; the layer number is the public sky130
# met1 drawing layer. The GDS timestamps are zeroed so that regenerating
# reproduces the committed bytes and the checker records the same digest.
import os
import struct

import pya

HERE = os.path.dirname(os.path.abspath(__file__))

# GDSII stream records that open with two modification times, each six
# binary 16-bit fields: BGNLIB, LIBNAME, BGNSTR and BGNELNM. A record too
# short to hold them, as this writer emits LIBNAME, is left alone.
STAMPED = {0x0102, 0x0206, 0x0502, 0x2602}


def zero_stamps(path):
    data = bytearray(open(path, "rb").read())
    at = 0
    while at + 4 <= len(data):
        length, kind = struct.unpack_from(">HH", data, at)
        if length < 4:
            break
        if kind in STAMPED and length >= 28:
            start = at + 4
            data[start : start + 24] = bytes(24)
        at += length
    with open(path, "wb") as out:
        out.write(data)


for name, gap in (("met1_spaced", 350), ("met1_crowded", 50)):
    layout = pya.Layout()
    layout.dbu = 0.001
    top = layout.create_cell("top")
    met1 = layout.layer(68, 20)
    top.shapes(met1).insert(pya.Box(0, 0, 1000, 1000))
    top.shapes(met1).insert(pya.Box(1000 + gap, 0, 2000 + gap, 1000))
    path = os.path.join(HERE, f"{name}.gds")
    layout.write(path)
    zero_stamps(path)
