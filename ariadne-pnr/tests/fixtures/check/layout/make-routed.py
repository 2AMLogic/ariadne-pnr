# Regenerates the four layouts of the routed design in this directory. They
# are original shapes at 1000 DBU per micron, made for the checker's layout
# connectivity tests with KLayout 0.30.12 in batch mode:
#
#   klayout -b -r make-routed.py
#
# Each layout is a hand-made drawing of routed.def in the layer stack the
# request names: M1 is (1, 0), the via V1 is (2, 0) and M2 is (3, 0). The
# cells sit where the DEF places them with the pin rectangles cells.lef
# gives, turned by each orientation, and the top-level pins are where their
# DEF port puts them. Every net's wiring joins the pins its DEF net names
# and touches no other net:
#
#   routed.gds          the control
#   routed_open.gds     n_4 is wired up to a missing via, so u_buf0/A is cut off
#   routed_short.gds    an M1 bar across the runs of n_2 and n_3 shorts them
#   routed_power.gds    the via that joins u_buf0's VPWR rail to the rest of
#                       VPWR is missing
#
# The signal routes follow the DEF's wires for n_1, n_2, n_4, n_5 and n_6.
# The DEF draws clk, n_0 and n_3 all along y = 0, one on top of another, so
# here they take tracks of their own; the layout is a drawing of the
# design's placement and connectivity, not a merge of the DEF's wiring. The
# supply nets are one wire each in the DEF, so the straps, bars and spines
# below are the layout's own network. Nothing here comes from another
# tool's test files. The GDS timestamps are zeroed so that regenerating
# reproduces the committed bytes and the checker records the same digest.
import os
import re
import struct

import pya

HERE = os.path.dirname(os.path.abspath(__file__))
FIXTURE = os.path.dirname(HERE)

M1, V1, M2 = (1, 0), (2, 0), (3, 0)
LAYER = {"M1": M1, "M2": M2}
VIA_HALF = 50  # cells.lef draws M1_V1_M2 as (-0.05 -0.05) (0.05 0.05) on each layer
WIDTH = 100  # the WIDTH of M1 and M2 in technology.lef

# GDSII stream records that open with two modification times, each six
# binary 16-bit fields: BGNLIB, LIBNAME, BGNSTR and BGNELNM.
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


def dbu(text):
    """A LEF distance in microns as an integer at 1000 DBU per micron."""
    whole, _, fraction = text.partition(".")
    return int(whole) * 1000 + int((fraction + "000")[:3])


def rotate(orient, x, y):
    """The linear map of a DEF orientation, as metrics/geometry.rs has it."""
    return {
        "N": (x, y),
        "S": (-x, -y),
        "W": (-y, x),
        "E": (y, -x),
        "FN": (-x, y),
        "FW": (y, x),
        "FS": (x, -y),
        "FE": (-y, -x),
    }[orient]


def anchor(orient, w, h):
    """Where a macro's LEF origin lies once its box starts at zero."""
    return {
        "N": (0, 0),
        "FW": (0, 0),
        "S": (w, h),
        "W": (h, 0),
        "E": (0, w),
        "FN": (w, 0),
        "FS": (0, h),
        "FE": (h, w),
    }[orient]


def lef_macros(path):
    """Each MACRO's SIZE and, per pin, its (layer, rectangle) list."""
    macros = {}
    macro = pin = layer = None
    with open(path) as source:
        for line in source:
            line = line.split("#", 1)[0].strip()
            for statement in line.split(";"):
                words = statement.split()
                if not words:
                    continue
                key = words[0].upper()
                if key == "MACRO":
                    macro = words[1]
                    macros[macro] = {"size": None, "pins": {}}
                elif key == "SIZE":
                    macros[macro]["size"] = (dbu(words[1]), dbu(words[3]))
                elif key == "PIN":
                    pin = words[1]
                    macros[macro]["pins"][pin] = []
                elif key == "LAYER" and pin:
                    layer = words[1]
                elif key == "RECT" and pin:
                    macros[macro]["pins"][pin].append(
                        (layer, tuple(dbu(word) for word in words[1:5]))
                    )
                elif key == "END" and len(words) > 1:
                    if pin and words[1].upper() == pin.upper():
                        pin = layer = None
                    elif macro and words[1].upper() == macro.upper():
                        macro = None
    return macros


def def_entries(text, section):
    """The entries of a DEF section, each from its leading `-` to `;`."""
    body = text.split(section, 1)[1].split("END " + section.split()[0], 1)[0]
    body = body.split(";", 1)[1]
    return [entry for entry in re.split(r"\s-\s", body) if entry.strip()]


def def_records(path):
    """Components, top-level pins and net connections of a DEF file."""
    with open(path) as source:
        text = "".join(line.split("#", 1)[0] for line in source)
    components = []
    for entry in def_entries(text, "COMPONENTS"):
        words = entry.split()
        status = words.index(next(w for w in words if w in ("PLACED", "FIXED", "COVER")))
        components.append(
            (words[0], words[1], int(words[status + 2]), int(words[status + 3]), words[status + 5])
        )
    pins = []
    for entry in def_entries(text, "PINS"):
        words = entry.split()
        layer = words[words.index("LAYER") + 1]
        first = words.index("(")
        rect = (
            int(words[first + 1]),
            int(words[first + 2]),
            int(words[first + 5]),
            int(words[first + 6]),
        )
        status = words.index(next(w for w in words if w in ("PLACED", "FIXED", "COVER")))
        pins.append(
            (
                words[0],
                words[words.index("NET") + 1],
                layer,
                rect,
                int(words[status + 2]),
                int(words[status + 3]),
                words[status + 5],
            )
        )
    nets = []
    for section in ("NETS", "SPECIALNETS"):
        for entry in def_entries(text, section):
            words = entry.replace("(", " ( ").replace(")", " ) ").split()
            connections = []
            for index, word in enumerate(words):
                if word == "(":
                    inside = words[index + 1 : words.index(")", index)]
                    connections.append(tuple(inside))
            nets.append((words[0], connections))
    return components, pins, nets


def placed(orient, size, x, y, rect):
    """A LEF rectangle of a macro at (x, y), in DEF DBU."""
    (ax, ay) = anchor(orient, *size)
    corners = [rotate(orient, rx, ry) for rx, ry in rect]
    return (
        x + ax + min(cx for cx, _ in corners),
        y + ay + min(cy for _, cy in corners),
        x + ax + max(cx for cx, _ in corners),
        y + ay + max(cy for _, cy in corners),
    )


def wire(top, layer, points, width=WIDTH):
    for (x1, y1), (x2, y2) in zip(points, points[1:]):
        if x1 == x2:
            box = (x1 - width // 2, min(y1, y2), x1 + width // 2, max(y1, y2))
        else:
            box = (min(x1, x2), y1 - width // 2, max(x1, x2), y1 + width // 2)
        top.shapes(layer).insert(pya.Box(*box))


def via(top, x, y):
    """The via's three pads, kept so that a fault can take one via out."""
    shapes = []
    for layer in (M1, V1, M2):
        shapes.append(
            top.shapes(layer).insert(
                pya.Box(x - VIA_HALF, y - VIA_HALF, x + VIA_HALF, y + VIA_HALF)
            )
        )
    return shapes


# The signal routes: for each net, its wires and the vias between them.
SIGNAL = {
    "clk": [
        ("via", (500, 0)),
        ("M1", [(500, 0), (500, 2000)]),
        ("via", (500, 2000)),
        ("M2", [(500, 2000), (4325, 2000), (5325, 2000)]),
        ("via", (4325, 2000)),
        ("M1", [(4325, 2000), (4325, 925)]),
        ("via", (5325, 2000)),
        ("M1", [(5325, 2000), (5325, 3075)]),
    ],
    "n_0": [
        ("via", (1500, 0)),
        ("M1", [(1500, 0), (1500, 1075)]),
        ("via", (1500, 1075)),
        ("M2", [(1500, 1075), (3125, 1075)]),
        ("via", (3125, 1075)),
    ],
    "n_1": [
        ("M1", [(3775, 1075), (3775, 1500)]),
        ("via", (3775, 1500)),
        ("M2", [(3775, 1500), (4175, 1500)]),
        ("via", (4175, 1500)),
        ("M1", [(4175, 1500), (4175, 925)]),
    ],
    "n_2": [
        ("M1", [(4775, 925), (4775, 7000)]),
        ("via", (4775, 7000)),
        ("M2", [(4775, 7000), (1500, 7000), (1500, 8000)]),
    ],
    "n_3": [
        ("via", (2500, 0)),
        ("M1", [(2500, 0), (2500, 500)]),
        ("via", (2500, 500)),
        ("M2", [(2500, 500), (5175, 500)]),
        ("via", (5175, 500)),
        ("M1", [(5175, 500), (5175, 3075)]),
    ],
    "n_4": [
        ("M1", [(5775, 3075), (5775, 3500)]),
        ("via", (5775, 3500)),
        ("M2", [(5775, 3500), (6175, 3500)]),
        ("via", (6175, 3500)),
        ("M1", [(6175, 3500), (6175, 2925)]),
    ],
    "n_5": [
        ("M1", [(6775, 2925), (6775, 3600)]),
        ("via", (6775, 3600)),
        ("M2", [(6775, 3600), (7175, 3600)]),
        ("via", (7175, 3600)),
        ("M1", [(7175, 3600), (7175, 3075)]),
    ],
    "n_6": [
        ("M1", [(7775, 3075), (7775, 7200)]),
        ("via", (7775, 7200)),
        ("M2", [(7775, 7200), (2500, 7200), (2500, 8000)]),
    ],
}

# The supply network the layout adds: M2 bars along the rows and across to
# the capacitor, M1 spines and straps between them, and a via wherever an
# M1 shape is meant to join the M2 shape it crosses.
POWER = {
    "VPWR": {
        "M2": [
            (3000, 150, 4700, 300),
            (3300, 2150, 8000, 2300),
            (3300, 4150, 9000, 4300),
            (3300, 7900, 10000, 8000),
        ],
        "M1": [
            (4500, 150, 4600, 1850),
            (6400, 2150, 6500, 3850),
            (3300, 150, 3400, 7950),
        ],
        "vias": [
            (4550, 225), (4550, 1775), (6450, 2225), (6450, 3775),
            (3350, 225), (3350, 2225), (3350, 4225), (3350, 7950),
        ],
        "wire": [(13900, 7950), (13500, 7950)],
    },
    "VGND": {
        "M2": [
            (3000, 600, 10200, 750),
            (4400, 600, 4500, 1400),
            (3500, 2600, 8000, 2750),
            (6400, 2600, 6500, 3400),
            (3500, 4600, 9000, 4750),
        ],
        "M1": [
            (3500, 600, 3600, 4750),
            (10100, 0, 10200, 750),
        ],
        "vias": [
            (3550, 675), (3550, 2675), (3550, 4675), (10150, 50), (10150, 675),
        ],
        "wire": [(13900, 50), (13500, 50)],
    },
}

# What each seeded fault removes or adds: (net, kind, value).
FAULTS = {
    "routed": [],
    "routed_open": [("n_4", "via", (6175, 3500))],
    "routed_short": [("n_2", "M1", [(4775, 1250), (5175, 1250)])],
    "routed_power": [("VPWR", "via", (6450, 3775))],
}


def build(macros, components, pins, fault):
    layout = pya.Layout()
    layout.dbu = 0.001
    for number in (M1, V1, M2):
        layout.layer(*number)
    top = layout.create_cell("chip")
    for _, model, x, y, orient in components:
        size = macros[model]["size"]
        for rectangles in macros[model]["pins"].values():
            for layer, (x1, y1, x2, y2) in rectangles:
                box = placed(orient, size, x, y, [(x1, y1), (x2, y2)])
                top.shapes(LAYER[layer]).insert(pya.Box(*box))
    for _, _, layer, (x1, y1, x2, y2), x, y, orient in pins:
        corners = [rotate(orient, cx, cy) for cx, cy in [(x1, y1), (x2, y2)]]
        box = (
            x + min(cx for cx, _ in corners),
            y + min(cy for _, cy in corners),
            x + max(cx for cx, _ in corners),
            y + max(cy for _, cy in corners),
        )
        top.shapes(LAYER[layer]).insert(pya.Box(*box))
    vias = {}
    for net, route in SIGNAL.items():
        for kind, value in route:
            if kind == "via":
                vias[(net, value)] = via(top, *value)
            else:
                wire(top, LAYER[kind], value)
    for net, network in POWER.items():
        for layer, boxes in network.items():
            if layer == "vias":
                for point in boxes:
                    vias[(net, point)] = via(top, *point)
            elif layer == "wire":
                wire(top, M2, boxes, 200)
            else:
                for box in boxes:
                    top.shapes(LAYER[layer]).insert(pya.Box(*box))
    for net, kind, value in FAULTS[fault]:
        if kind == "via":
            for shape in vias[(net, value)]:
                shape.delete()
        else:
            wire(top, LAYER[kind], value)
    path = os.path.join(HERE, f"{fault}.gds")
    layout.write(path)
    zero_stamps(path)


if __name__ == "__main__":
    macros = lef_macros(os.path.join(FIXTURE, "cells.lef"))
    components, pins, _ = def_records(os.path.join(FIXTURE, "routed.def"))
    for fault in FAULTS:
        build(macros, components, pins, fault)
