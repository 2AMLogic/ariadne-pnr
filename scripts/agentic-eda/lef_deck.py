#!/usr/bin/env python3
"""Write a KLayout DRC deck of the width and spacing the tech LEF states.

  lef_deck.py --lef tech.lef --lyt klayout.lyt --out deck.lydrc [--threads N]

The deck checks, on a merged GDS, what the router had to hold: that each
routing layer's wires are as wide as the LEF's WIDTH and as far apart as its
smallest spacing, and that each cut layer's cuts are as far apart as its
SPACING. It checks nothing else: no front-end rule, no enclosure, area,
off-grid or antenna rule, and not the wider spacing a SPACINGTABLE asks
between wide wires. The numbers are read from the two files each time; none is
written here. The GDS layer of a LEF layer is the one the flow's KLayout
technology file maps it to, which is where the merged GDS carries it.

The deck is written in KLayout's DRC language and runs inside the pinned
container on a merged GDS.
"""

import argparse
import json
import re
import sys

COMMENT = re.compile(r"#[^\n]*")
# END and a LAYER that opens a block name their object and end with the line,
# not with a semicolon.
END = re.compile(r"\bEND\s+([^\s;]+)")
LAYER = re.compile(r"\b(LAYER\s+[^\s;]+)[ \t]*(?=\n)")
PROPERTYDEFINITIONS = re.compile(r"\b(PROPERTYDEFINITIONS)[ \t]*(?=\n)")
MAPPED = re.compile(r"'([A-Za-z0-9_.]+)\s*:\s*(\d+)/(\d+)'")
# A LAYER statement inside one of these belongs to that object: a MACRO's
# pin or obstruction, or a property that a layer may carry.
CONTAINERS = (
    "MACRO",
    "VIA",
    "SITE",
    "VIARULE",
    "LAYERSNAPSPACING",
    "PROPERTYDEFINITIONS",
)
WORDS = {
    "width": "a shape narrower than",
    "space": "two shapes closer than",
}


def statements(text):
    """The statements of a LEF file as lists of tokens, comments dropped.

    An END, a LAYER that opens a block and a PROPERTYDEFINITIONS end with
    the line and carry no semicolon; each is given one, so that every
    statement ends the same way.
    """
    text = COMMENT.sub("", text)
    text = PROPERTYDEFINITIONS.sub(r"\1 ;", text)
    text = LAYER.sub(r"\1 ;", END.sub(r"END \1 ;", text))
    for statement in text.split(";"):
        tokens = statement.split()
        if tokens:
            yield tokens


def numbers(tokens):
    return [float(token) for token in tokens]


def layers(lef_text):
    """The top-level LAYER blocks of a tech LEF, by name.

    Each holds its TYPE, its WIDTH, every plain SPACING and, where it has a
    SPACINGTABLE, the table's rows (a wire width, then its spacing to each
    width) and whether the spacing depends on the parallel run length.
    """
    found = {}
    inside = []
    current = None
    for tokens in statements(lef_text):
        key = tokens[0]
        if current is None and not inside and key == "LAYER":
            current = found.setdefault(tokens[1], {"name": tokens[1]})
            continue
        if current is not None and key == "END" and tokens[1:] == [current["name"]]:
            current = None
            continue
        if key in CONTAINERS:
            inside.append(tokens[1] if len(tokens) > 1 else key)
            continue
        # A MACRO ends its PIN and OBS blocks with END too; only the one that
        # names the object opened last closes it.
        if key == "END" and inside and tokens[1:] == [inside[-1]]:
            inside.pop()
            continue
        if current is None:
            continue
        if key == "TYPE":
            current["type"] = tokens[1]
        elif key == "WIDTH":
            current["width_um"] = float(tokens[1])
        elif key == "SPACING":
            current.setdefault("spacing_um", []).append(float(tokens[1]))
        elif key == "SPACINGTABLE":
            table = current.setdefault("spacing_table", {"rows": [], "parallel_run_length": False})
            table["parallel_run_length"] |= "PARALLELRUNLENGTH" in tokens
            row = None
            for token in tokens[1:]:
                if token == "WIDTH":
                    row = []
                    table["rows"].append(row)
                elif row is not None:
                    try:
                        row.append(float(token))
                    except ValueError:
                        pass
    return found


def layer_map(lyt_text):
    """The GDS layer and datatype of each LEF layer, from a KLayout technology file.

    The file states its LEF/DEF layer map as `layer_map('metal1 : 11/0'; ...)`.
    """
    mapped = {}
    for name, layer, datatype in MAPPED.findall(lyt_text):
        mapped.setdefault(name, (int(layer), int(datatype)))
    return mapped


def checks(found, mapped):
    """The checks of the deck, in the order the LEF states the layers.

    A routing layer is checked for width and spacing, a cut layer for spacing
    alone. The spacing limit is the smallest value the LEF states for the
    layer: a SPACINGTABLE asks for more between wide wires or along a long
    parallel run, never for less, so its smallest entry holds for every pair.
    """
    plan = []
    for layer in found.values():
        if layer["name"] not in mapped:
            continue
        limits = list(layer.get("spacing_um", []))
        table = layer.get("spacing_table")
        if table:
            limits += [value for row in table["rows"] for value in row[1:]]
        if layer.get("type") == "ROUTING" and "width_um" in layer:
            plan.append((layer["name"], "width", layer["width_um"]))
        if limits:
            plan.append((layer["name"], "space", min(limits)))
    return plan


def deck(plan, mapped, threads):
    """The DRC deck: one input per checked layer, one output per check."""
    lines = [
        "# Written by lef_deck.py: the tech LEF's WIDTH and SPACING on each",
        "# routing and cut layer, and nothing else.",
        "source($in_gds)",
        "report(\"tech-LEF minimum width and spacing\", $report_file)",
        "threads(%d)" % threads,
    ]
    variables = {}
    for index, name in enumerate(dict.fromkeys(name for name, _, _ in plan)):
        lines.append("l%d = input(%d, %d)" % (index, *mapped[name]))
        variables[name] = "l%d" % index
    for name, rule, limit in plan:
        lines.append(
            '%s.%s(%g.um).output("%s.%s", "%s: %s %g um, the LEF\'s limit")'
            % (variables[name], rule, limit, name, rule, name, WORDS[rule], limit)
        )
    return "\n".join(lines) + "\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--lef", required=True)
    parser.add_argument("--lyt", required=True)
    parser.add_argument("--out", required=True)
    parser.add_argument("--record", help="where to write the plan as JSON")
    parser.add_argument("--threads", type=int, default=2)
    args = parser.parse_args()
    with open(args.lef, encoding="utf-8") as handle:
        found = layers(handle.read())
    with open(args.lyt, encoding="utf-8") as handle:
        mapped = layer_map(handle.read())
    plan = checks(found, mapped)
    if not plan:
        sys.exit(
            "no routing or cut layer of %s is mapped to a GDS layer by %s: the deck "
            "would hold no check" % (args.lef, args.lyt)
        )
    with open(args.out, "w", encoding="utf-8") as handle:
        handle.write(deck(plan, mapped, args.threads))
    if args.record:
        record = {
            "checks": [
                {"layer": name, "rule": rule, "limit_um": limit} for name, rule, limit in plan
            ],
            "layers_not_checked": sorted(set(found) - {name for name, _, _ in plan}),
        }
        with open(args.record, "w", encoding="utf-8") as handle:
            json.dump(record, handle, indent=1)
            handle.write("\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
