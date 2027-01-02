"""An upper bound on the density that fill rectangles of one size can reach.

    density_bound.py LAYOUT REQUEST [--cell-um 0.298]

`ariadne-density-fill` is greedy, so its shortfall alone does not show that a
target is out of reach. This bound does. It needs the `klayout` and `scipy`
packages and shares no code with the engine.

The lower left corner of every rectangle is rounded down to a cell. A cell no
legal corner touches is left out. Two rectangles conflict when their corners
lie in one window of cells in which the Euclidean gap is always below the
spacing, so each window holds at most one. The linear relaxation of that
packing bounds the count. The die edge has no spacing here, circles around
circuit shapes are drawn slightly small and each keep-out is relaxed by 2 nm,
so every approximation allows more fill. LAYOUT must be the unfilled GDSII,
whose top cell box is taken as the die.
"""

import argparse
import json
import math
from bisect import bisect_left
from collections import defaultdict

import klayout.db as kdb
import numpy
from scipy.optimize import linprog
from scipy.sparse import coo_matrix


def disc(radius, scale=1.0):
    points = (2 * math.pi * i / 64 for i in range(64))
    return kdb.Polygon([kdb.Point(int(scale * radius * math.cos(a)), int(scale * radius * math.sin(a))) for a in points])


def windows(width, height, spacing):
    """The boxes of corner offsets in which two rectangles are always too close."""
    diagonal = spacing / math.sqrt(2)
    return [(width + spacing, height), (width, height + spacing), (width + diagonal, height + diagonal)]


def bound(layout, entry, cell_um):
    """The most rectangles of a fill layer, or of a support layer by itself."""
    top, unit = layout.top_cell(), round(1 / layout.dbu)
    nm = unit / 1000
    die = kdb.Region(top.bbox())
    frame = die.sized(40 * unit) - die

    def drawn(pair):
        return kdb.Region(top.begin_shapes_rec(layout.layer(*pair))).merged()

    shapes = [(entry, 0)]
    if entry.get("support"):
        shapes.append((entry["support"], entry["support"]["inset_nm"]))
    barred, conflicts = kdb.Region(), []
    for part, inset in shapes:
        width, height = entry["width_nm"] - 2 * inset, entry["height_nm"] - 2 * inset
        conflicts += windows(width / 1000, height / 1000, part["spacing_nm"] / 1000)
        keep = [(pair, part["circuit_spacing_nm"]) for pair in part["drawn"]]
        keep += [(item["gds"], item["spacing_nm"]) for item in part["keepouts"]]
        near = frame.dup()
        for pair, spacing in keep:
            near += drawn(pair).minkowski_sum(disc(spacing * nm, 0.9999))
        slack = round(2 * nm)
        reach = kdb.Box(slack - round((width + inset) * nm), slack - round((height + inset) * nm),
                        -slack - round(inset * nm), -slack - round(inset * nm))
        barred += near.merged().minkowski_sum(reach)
    cell = cell_um * unit
    cells = set()
    for shape in (die - barred.merged()).merged().decompose_trapezoids_to_region().each():
        box = shape.bbox()
        for i in range(math.floor(box.left / cell), math.floor(box.right / cell) + 1):
            for j in range(math.floor(box.bottom / cell), math.floor(box.top / cell) + 1):
                cells.add((i, j))
    index = {cell: n for n, cell in enumerate(sorted(cells))}
    columns = defaultdict(list)
    for i, j in index:
        columns[i].append(j)

    cliques = set()
    for wide, tall in {(math.floor(x / cell_um + 1e-9), math.floor(y / cell_um + 1e-9)) for x, y in conflicts}:
        for i in columns:
            span = [k for k in range(i, i + wide) if k in columns]
            for j in {j for k in span for j in columns[k]}:
                cliques.add(tuple(
                    index[k, row] for k in span
                    for row in columns[k][bisect_left(columns[k], j):bisect_left(columns[k], j + tall)]
                ))
    covered = sum((drawn(pair) for pair in entry["drawn"]), kdb.Region()) + drawn(entry["fill"])
    area, before = die.area(), covered.merged().area()
    count = 0
    if index:
        rows = [(n, member) for n, clique in enumerate(sorted(cliques)) for member in clique]
        matrix = coo_matrix((numpy.ones(len(rows)), tuple(zip(*rows))), shape=(len(cliques), len(index)))
        solved = linprog(-numpy.ones(len(index)), A_ub=matrix.tocsr(), b_ub=numpy.ones(len(cliques)), method="highs-ipm")
        if not solved.success:
            raise SystemExit(f"{entry['layer']}: {solved.message}")
        count = math.floor(-solved.fun + 1e-6)
    size = entry["width_nm"] * entry["height_nm"] * nm * nm
    return {
        "layer": entry["layer"], "before_pct": round(100 * before / area, 4), "rectangles_at_most": count,
        "density_at_most_pct": round(100 * (before + count * size) / area, 4),
    }


def alone(entry):
    """A support layer as if it were filled for its own sake."""
    support = entry["support"]
    size = {key: entry[key] - 2 * support["inset_nm"] for key in ("width_nm", "height_nm")}
    return support | size


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("layout")
    parser.add_argument("request")
    parser.add_argument("--cell-um", type=float, default=0.298)
    args = parser.parse_args()
    layout = kdb.Layout()
    layout.read(args.layout)
    with open(args.request) as file:
        entries = json.load(file)["layers"]
    entries += [alone(entry) for entry in entries if entry.get("support")]
    for entry in entries:
        print(json.dumps(bound(layout, entry, args.cell_um)), flush=True)
