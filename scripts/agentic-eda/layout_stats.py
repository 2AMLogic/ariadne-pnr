#!/usr/bin/env python3
"""Measure a layout from its DEF, LEF and Verilog text alone.

Runs INSIDE the pinned, network-less container (see container.sh) on files
that come from an untrusted download, so it only ever parses text.

  layout_stats.py --def F.def [--lef L.lef ...] [--verilog F.v] --out stats.json

It reports, each as a number or an explicit "unverified":

  grid       every placed instance sits on a row origin and a site step
  sites      the site the DEF's rows sit on, and the sites the LEF defines
  wiring     routed length per metal layer, via placements, unrouted nets
  area       instance area by LEF class, when the LEF library is supplied
  netlist    DEF against Verilog: instances, ports and every connection

Wire length is the sum over signal nets of each drawn segment's longer side,
vias excluded, in the microns the DEF declares. A routed point is
"( x y [ext] )": its third value is not measured. A rectangle in the
routing, "RECT ( dx1 dy1 dx2 dy2 )", lies relative to the previous point.
It is metal over the wire, not a segment: it is counted, never measured,
and that point is the one a following point joins. The length is reported
only when every routed point was read and a routed net has a segment;
otherwise `wiring.signal_wire` is "unverified" with what was seen. A DEF
whose site spans n stock sites declares every length n times too large, so
`sites` records the DEF's site and the LEF's for compare.py to derive the
real size of a declared micron. Cell sizes, overlaps and keep-outs need the
LEF library and are checked by OpenROAD's check_placement (score.tcl), not
here.
"""

import argparse
import collections
import json
import re
import sys

NUM = r"-?\d+"
FLOAT = r"-?\d+(?:\.\d+)?"
# A wiring point is "( x y [ext] )": the third number, when present, is an
# extension the writer states for the wire. It is not a length and is counted
# apart, never dropped.
POINT = re.compile(r"\(\s*(\*|%s)\s+(\*|%s)(?:\s+(%s))?\s*\)" % (NUM, NUM, NUM))
RECT = re.compile(r"\(\s*(%s)\s+(%s)\s*\)" % (NUM, NUM))
RECT_DELTAS = re.compile(r"\(\s*(%s)\s+(%s)\s+(%s)\s+(%s)\s*\)" % (NUM, NUM, NUM, NUM))
COMPONENT = re.compile(
    r"^\s*-\s+(\S+)\s+(\S+)"
    r"(?:.*?\+\s+(PLACED|FIXED|COVER|UNPLACED)\s+\(\s*(%s)\s+(%s)\s*\)\s*(\S+)?)?\s*;"
    % (NUM, NUM)
)
PIN_LOCATION = re.compile(
    r"\+\s+(FIXED|PLACED|COVER|UNPLACED)\s+\(\s*(%s)\s+(%s)\s*\)" % (NUM, NUM)
)
CONNECTION = re.compile(r"\(\s*(\S+)\s+(\S+)\s*\)")
DIRECTIVE = re.compile(r"\+\s*(?:USE|ROUTED|FIXED|COVER|SHIELDNET|PROPERTY|STYLE)\b")
MACRO = re.compile(r"^MACRO\s+(\S+)", re.M)
MACRO_SIZE = re.compile(r"^\s+SIZE\s+(%s)\s+BY\s+(%s)\s*;" % (FLOAT, FLOAT), re.M)
MACRO_CLASS = re.compile(r"^\s+CLASS\s+([A-Z_ ]+?)\s*;", re.M)
SITE_BLOCK = re.compile(r"^SITE\s+(\S+)\s*$([\s\S]*?)^END\s+\1\s*$", re.M)
TOKEN = re.compile(
    r"\s+|//[^\n]*|/\*[\s\S]*?\*/|\"(?:[^\"\\]|\\.)*\""
    r"|\\[^\s]+|[A-Za-z_$][\w$]*(?:\[\d+\])*|\d+'[bodh][0-9a-fxz_]+|\d+|."
)
NET_DECLARATIONS = (
    "wire",
    "reg",
    "tri",
    "tri0",
    "tri1",
    "wand",
    "wor",
    "supply0",
    "supply1",
)
EXAMPLES = 20
WIRE_KEYWORDS = frozenset(
    (
        "NEW",
        "+",
        "ROUTED",
        "FIXED",
        "COVER",
        "SHAPE",
        "RECT",
        "MASK",
        "USE",
        "STYLE",
        "PROPERTY",
        "SHIELDNET",
        "PORT",
        "VERTICAL",
        "HORIZONTAL",
    )
)


def verified(**pairs):
    return dict(status="verified", **pairs)


def unverified(reason):
    return dict(status="unverified", reason=reason)


def bounded(items):
    """Deterministic, bounded view of a set of names."""
    ordered = sorted(items)
    return {"count": len(ordered), "examples": ordered[:EXAMPLES]}


def is_number(text):
    return re.fullmatch(NUM, text) is not None


def def_name(token):
    """DEF escapes special characters with a backslash; Verilog names do not."""
    return re.sub(r"\\(.)", r"\1", token)


class WireScanner:
    """Walks the routing statements of net entries: NEW layer [width] points."""

    def __init__(self):
        self.length = collections.Counter()
        self.vias = 0
        self.via_names = collections.Counter()
        self.unresolved_points = 0
        self.extended_points = 0
        self.points = 0
        self.unread_points = 0
        self.diagonal = 0
        self.rects = 0
        self.wire_statements = 0

    def scan(self, text):
        tokens = re.findall(r"\([^()]*\)|[^\s()]+", text)
        layer = None
        previous = None
        index = 0
        while index < len(tokens):
            token = tokens[index]
            if token == "NEW":
                self.wire_statements += 1
                index, layer = index + 2, tokens[index + 1]
                previous = None
                if index < len(tokens) and is_number(tokens[index]):
                    index += 1
            elif token == "+":
                index, layer, previous = self.directive(tokens, index, layer)
            elif token == "RECT":
                index, previous = self.rectangle(tokens, index, previous)
            elif token.startswith("("):
                previous = self.point(layer, tokens, index, previous)
                index += 1
            else:
                index += 1
        return self

    def directive(self, tokens, index, layer):
        """Handle "+ NAME ..." at `index`; return the next index and wire state."""
        name = tokens[index + 1]
        if name in ("ROUTED", "FIXED", "COVER"):
            self.wire_statements += 1
            index += 3
            layer = tokens[index - 1]
            if index < len(tokens) and is_number(tokens[index]):
                index += 1
            return index, layer, None
        if name == "RECT":
            if RECT.fullmatch(tokens[index + 3]) and RECT.fullmatch(tokens[index + 4]):
                self.rects += 1
                return index + 5, layer, None
            return index + 3, layer, None
        return index + 3, layer, None

    def rectangle(self, tokens, index, previous):
        """Consume a "RECT ( dx1 dy1 dx2 dy2 )" at `index`; return the next
        index and the point a following point joins.

        The deltas place the rectangle relative to the previous point. It is
        metal over the wire, not a segment, so it is counted and never
        measured, and the previous point stays the one the next point joins.
        A RECT whose group is not four values is not read, and is counted as
        such.
        """
        group = tokens[index + 1] if index + 1 < len(tokens) else ""
        if RECT_DELTAS.fullmatch(group) is None:
            self.points += 1
            self.unread_points += 1
            return index + 2, None
        self.rects += 1
        return index + 2, previous

    def point(self, layer, tokens, index, previous):
        """Consume one point; return the point a following point joins.

        A point is "( x y [ext] )". A "*" in the DEF means "same as the
        previous point", so it needs a previous point in the same path to
        resolve. The optional third value is the wire's extension past the
        point: it is counted, never measured. A point of any other form is
        not read, and is counted as such.
        """
        self.points += 1
        match = POINT.fullmatch(tokens[index])
        if match is None:
            self.unread_points += 1
            return None
        if match.group(3) is not None:
            self.extended_points += 1
        here = list(previous or (None, None))
        for axis, value in enumerate(match.groups()[:2]):
            if value != "*":
                here[axis] = int(value)
        if None in here:
            self.unresolved_points += 1
            return None
        here = tuple(here)
        if previous is not None and layer is not None:
            dx = abs(here[0] - previous[0])
            dy = abs(here[1] - previous[1])
            if dx and dy:
                self.diagonal += 1
            self.length[layer] += max(dx, dy)
        following = tokens[index + 1] if index + 1 < len(tokens) else ""
        if (
            following
            and following != ";"
            and not following.startswith("(")
            and following not in WIRE_KEYWORDS
        ):
            self.vias += 1
            self.via_names[following] += 1
        return here


def parse_pin(info, text):
    parts = text.split()
    match = PIN_LOCATION.search(text)
    info["pins"][def_name(parts[1])] = {
        "net": def_name(parts[parts.index("NET") + 1]),
        "direction": parts[parts.index("DIRECTION") + 1]
        if "DIRECTION" in parts
        else "",
        "use": parts[parts.index("USE") + 1].rstrip(";") if "USE" in parts else "",
        "location": (int(match.group(2)), int(match.group(3))) if match else None,
    }


def parse_net(nets, name, text, scanner):
    head = DIRECTIVE.split(text, maxsplit=1)[0]
    connections = set()
    for match in CONNECTION.finditer(head):
        first, second = (def_name(part) for part in match.groups())
        if not is_number(first) and "*" not in (first, second):
            connections.add((first, second))
    body = text[len(head) :]
    statements = scanner.wire_statements
    if body:
        scanner.scan(body)
    nets[name] = {
        "connections": connections,
        "routed": scanner.wire_statements > statements,
    }


def read_def(path):
    """One pass over a DEF file, keeping the sections this script measures."""
    info = {
        "design": None,
        "dbu": None,
        "die_um": None,
        "rows": [],
        "tracks": collections.Counter(),
        "components": {},
        "pins": {},
        "nets": {},
        "special": {},
        "via_defs": 0,
        "blockages": 0,
        "signal_scanner": WireScanner(),
        "special_scanner": WireScanner(),
    }
    section = None
    entry = []

    def flush(entry_text):
        if section == "PINS":
            parse_pin(info, entry_text)
        elif section == "NETS":
            parse_net(
                info["nets"],
                def_name(entry_text.split()[1]),
                entry_text,
                info["signal_scanner"],
            )
        elif section == "SPECIALNETS":
            parse_net(
                info["special"],
                def_name(entry_text.split()[1]),
                entry_text,
                info["special_scanner"],
            )
        elif section == "VIAS":
            info["via_defs"] += 1

    with open(path, "r", errors="replace") as handle:
        for line in handle:
            stripped = line.strip()
            if not stripped:
                continue
            word = stripped.split(None, 1)[0]
            if word in (
                "COMPONENTS",
                "PINS",
                "NETS",
                "SPECIALNETS",
                "VIAS",
                "BLOCKAGES",
            ):
                if word == "BLOCKAGES":
                    info["blockages"] = int(stripped.split()[1])
                section = word
                entry = []
                continue
            if word == "END":
                section = None
                entry = []
                continue
            if section is None:
                read_header(info, stripped)
            elif section == "COMPONENTS":
                match = COMPONENT.match(stripped)
                if match:
                    info["components"][def_name(match.group(1))] = {
                        "master": match.group(2),
                        "status": match.group(3) or "UNPLACED",
                        "x": int(match.group(4)) if match.group(4) else None,
                        "y": int(match.group(5)) if match.group(5) else None,
                        "orient": match.group(6) or "",
                    }
            elif section in ("PINS", "NETS", "SPECIALNETS", "VIAS"):
                entry.append(stripped)
                if stripped.endswith(";"):
                    flush(" ".join(entry))
                    entry = []
    return info


def read_header(info, line):
    if line.startswith("DESIGN "):
        info["design"] = line.split()[1]
    elif line.startswith("UNITS DISTANCE MICRONS"):
        info["dbu"] = int(line.split()[3])
    elif line.startswith("DIEAREA"):
        values = [int(v) for v in re.findall(NUM, line)]
        info["die_um"] = [
            (values[2] - values[0]) / info["dbu"],
            (values[3] - values[1]) / info["dbu"],
        ]
    elif line.startswith("ROW "):
        parts = line.split()
        info["rows"].append(
            {
                "name": parts[1],
                "site": parts[2],
                "x": int(parts[3]),
                "y": int(parts[4]),
                "orient": parts[5],
                "count": int(parts[7]),
                "step": int(parts[parts.index("STEP") + 1]),
            }
        )
    elif line.startswith("TRACKS "):
        info["tracks"][line.split("LAYER")[1].strip().rstrip(";").strip()] += 1


def site_sizes(text):
    """Return site -> (width, height) in microns for every SITE that states a SIZE."""
    sizes = {}
    for site in SITE_BLOCK.finditer(text):
        size = re.search(
            r"^\s+SIZE\s+(%s)\s+BY\s+(%s)\s*;" % (FLOAT, FLOAT), site.group(2), re.M
        )
        if size:
            sizes[site.group(1)] = (float(size.group(1)), float(size.group(2)))
    return sizes


def read_lef(paths):
    """Return master -> (width, height, class) and site -> (width, height), microns."""
    masters, sites = {}, {}
    for path in paths:
        with open(path, "r", errors="replace") as handle:
            text = handle.read()
        sites.update(site_sizes(text))
        starts = [m.start() for m in MACRO.finditer(text)] + [len(text)]
        for match, end in zip(MACRO.finditer(text), starts[1:], strict=False):
            body = text[match.start() : end]
            size = MACRO_SIZE.search(body)
            klass = MACRO_CLASS.search(body)
            if size:
                masters[match.group(1)] = (
                    float(size.group(1)),
                    float(size.group(2)),
                    klass.group(1).strip() if klass else "",
                )
    return masters, sites


class UnionFind:
    def __init__(self):
        self.parent = {}

    def find(self, item):
        parent = self.parent.setdefault(item, item)
        if parent != item:
            self.parent[item] = parent = self.find(parent)
        return parent

    def union(self, a, b):
        ra, rb = self.find(a), self.find(b)
        if ra != rb:
            self.parent[max(ra, rb)] = min(ra, rb)


def tokenize(text):
    return [
        m.group(0)
        for m in TOKEN.finditer(text)
        if not m.group(0).isspace()
        and not m.group(0).startswith("//")
        and not m.group(0).startswith("/*")
    ]


def plain(token):
    return token[1:] if token.startswith("\\") else token


class VerilogReader:
    """Structural summary of one flat gate-level module."""

    def __init__(self, tokens):
        self.tokens = tokens
        self.index = 0
        self.aliases = UnionFind()
        self.ports = {}
        self.instances = {}
        self.pins = collections.defaultdict(set)
        self.buses = {}
        self.assigns = 0

    def peek(self, ahead=0):
        position = self.index + ahead
        return self.tokens[position] if position < len(self.tokens) else ""

    def skip_parentheses(self):
        depth = 0
        while self.index < len(self.tokens):
            token = self.tokens[self.index]
            self.index += 1
            if token == "(":
                depth += 1
            elif token == ")" and depth:
                depth -= 1
                if depth == 0:
                    return

    def declared_ports(self, direction):
        """input/output [msb:lsb] name, name ... ; with bus ports expanded to bits."""
        self.index += 1
        low = high = None
        if self.peek() == "[":
            high, low = int(self.peek(1)), int(self.peek(3))
            self.index += 5
        while self.peek() not in (";", ""):
            name = plain(self.tokens[self.index])
            self.index += 1
            if name == ",":
                continue
            if low is None:
                self.ports[name] = direction
            else:
                for bit in range(low, high + 1):
                    self.ports["%s[%d]" % (name, bit)] = direction
        self.index += 1

    def skip_declaration(self):
        """Step over a net declaration; it carries no connectivity."""
        while self.peek() not in (";", ""):
            self.index += 1
        self.index += 1

    def expression(self):
        """Net names inside one pin connection, up to its closing parenthesis."""
        names = []
        depth = 0
        while self.index < len(self.tokens):
            token = self.tokens[self.index]
            if token == "{":
                depth += 1
            elif token == "}":
                depth -= 1
            elif token == ")" and depth == 0:
                return names
            elif token != "," and not re.match(r"^\d+'", token):
                names.append(plain(token))
            self.index += 1
        return names

    def read(self):
        module = None
        while self.index < len(self.tokens):
            token = self.tokens[self.index]
            if token == "module":
                module = plain(self.peek(1))
                self.index += 2
                if self.peek() == "(":
                    self.skip_parentheses()
                self.index += 1
            elif token in ("input", "output", "inout"):
                self.declared_ports(token)
            elif token in NET_DECLARATIONS:
                self.skip_declaration()
            elif token == "assign":
                self.assigns += 1
                self.index += 1
                left = plain(self.tokens[self.index])
                self.index += 2
                self.aliases.union(left, plain(self.tokens[self.index]))
                self.index += 1
            elif token in ("endmodule", "specify", "endspecify") or token.startswith(
                "`"
            ):
                self.index += 1
            else:
                self.instance()
        nets = collections.defaultdict(set)
        for net, pins in self.pins.items():
            nets[self.aliases.find(net)] |= pins
        self.module = module
        for port in self.ports:
            nets[self.aliases.find(port)].add(("PIN", port))
        self.nets = nets
        return self

    def instance(self):
        master = plain(self.tokens[self.index])
        self.index += 1
        if self.peek() == "#":
            self.index += 1
            self.skip_parentheses()
        name = plain(self.tokens[self.index])
        self.index += 1
        self.instances[name] = master
        if self.peek() != "(":
            while self.peek() not in (";", ""):
                self.index += 1
            self.index += 1
            return
        self.index += 1
        while self.peek() not in (")", ""):
            if self.peek() != ".":
                self.index += 1
                continue
            pin = plain(self.peek(1))
            self.index += 3
            connected = self.expression()
            for net in connected:
                self.pins[net].add((name, pin))
            if len(connected) > 1:
                self.buses[(name, pin)] = connected
            self.index += 1
            if self.peek() == ",":
                self.index += 1
        self.index += 2


BUS_PIN = re.compile(r"^(.*)\[(\d+)\]$")


def bus_bit_order(def_nets, buses):
    """Check concatenated pin connections against DEF bit indices.

    A concatenation lists a bus pin from its highest bit down, which the
    netlist itself does not state. The order is checked only where the DEF
    gives exactly as many contiguous bits as the concatenation has elements.
    """
    index = collections.defaultdict(dict)
    for net, connections in def_nets.items():
        for instance, pin in connections:
            match = BUS_PIN.fullmatch(pin)
            if match:
                index[(instance, match.group(1))][int(match.group(2))] = net
    checked, wrong = 0, set()
    for key, elements in buses.items():
        bits = index.get(key, {})
        if len(bits) != len(elements) or max(bits) - min(bits) + 1 != len(elements):
            continue
        checked += 1
        top = max(bits)
        for position, net in enumerate(elements):
            if bits[top - position] != net:
                wrong.add("%s.%s[%d]" % (key[0], key[1], top - position))
    return checked, wrong


def netlist_agreement(info, reader):
    def_instances = info["components"]
    instances, nets, ports = reader.instances, reader.nets, reader.ports
    power_pins = {
        n for n, pin in info["pins"].items() if pin["use"] in ("POWER", "GROUND")
    }
    both = set(def_instances) & set(instances)
    master_diff = {n for n in both if def_instances[n]["master"] != instances[n]}
    def_ports = set(info["pins"]) - power_pins
    ver_ports = set(ports)
    direction_diff = {
        n
        for n in def_ports & ver_ports
        if info["pins"][n]["direction"].lower() != ports[n]
    }
    def_nets, ver_nets, def_raw = {}, {}, {}
    for net, entry in info["nets"].items():
        if entry["connections"]:
            def_raw[net] = entry["connections"]
            def_nets[net] = {
                (inst, BUS_PIN.sub(r"\1", pin) if inst != "PIN" else pin)
                for inst, pin in entry["connections"]
            }
    for net, pins in nets.items():
        if pins:
            ver_nets[net] = set(pins)
    differs = {
        net
        for net in def_nets.keys() & ver_nets.keys()
        if def_nets[net] != ver_nets[net]
    }
    only_def = set(def_instances) - set(instances)
    ordered, wrong = bus_bit_order(def_raw, reader.buses)
    return verified(
        module_matches_design=(reader.module == info["design"]),
        instances={
            "def": len(def_instances),
            "verilog": len(instances),
            "only_in_def": bounded(only_def),
            "only_in_def_by_master": dict(
                collections.Counter(
                    def_instances[n]["master"] for n in only_def
                ).most_common(EXAMPLES)
            ),
            "only_in_verilog": bounded(set(instances) - set(def_instances)),
            "master_differs": bounded(master_diff),
        },
        ports={
            "def_signal": len(def_ports),
            "def_power_ground": len(power_pins),
            "verilog": len(ver_ports),
            "only_in_def": bounded(def_ports - ver_ports),
            "only_in_verilog": bounded(ver_ports - def_ports),
            "direction_differs": bounded(direction_diff),
        },
        nets={
            "def": len(def_nets),
            "verilog": len(ver_nets),
            "only_in_def": bounded(def_nets.keys() - ver_nets.keys()),
            "only_in_verilog": bounded(ver_nets.keys() - def_nets.keys()),
            "connections_differ": bounded(differs),
        },
        concatenated_pins={
            "checked_in_bit_order": ordered,
            "bit_order_or_member_differs": bounded(wrong),
        },
    )


def signal_wire(scanner, routed_nets, dbu):
    """The `wiring` fields for the signal wire: its length in the microns the
    DEF declares, or `signal_wire` as `unverified` with what was seen.

    The sum is a measurement only when every routed point was read and at
    least one segment was. A routed layout that yields no segment, or a
    point form the scanner does not know, is refused rather than reported
    as a length.
    """
    points, unread, unresolved = (
        scanner.points,
        scanner.unread_points,
        scanner.unresolved_points,
    )
    total = sum(scanner.length.values())
    if routed_nets and not total:
        return {
            "signal_wire": unverified(
                "%d signal nets are routed, yet no routed segment was read: of %d "
                "routed points, %d did not match the point grammar and %d have a * "
                "with no previous point" % (routed_nets, points, unread, unresolved)
            )
        }
    if unread:
        return {
            "signal_wire": unverified(
                "%d of %d routed points on signal nets did not match the point "
                "grammar, so the wire length is incomplete" % (unread, points)
            )
        }
    return {
        "signal_wire_um": {k: v / dbu for k, v in sorted(scanner.length.items())},
        "signal_wire_um_total": total / dbu,
    }


def def_sites(rows, pitches, dbu):
    """The site the DEF's rows sit on, in the microns the DEF declares."""
    if not rows:
        return unverified("the DEF declares no rows, so its site is not stated")
    by_name = {}
    for row in rows:
        entry = by_name.setdefault(row["site"], {"rows": 0, "steps": set()})
        entry["rows"] += 1
        entry["steps"].add(row["step"])
    return verified(
        by_name={
            name: {
                "rows": entry["rows"],
                "step_um": sorted(step / dbu for step in entry["steps"]),
            }
            for name, entry in sorted(by_name.items())
        },
        row_pitch_um=[pitch / dbu for pitch in pitches],
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--def", dest="def_file", required=True)
    parser.add_argument("--lef", action="append", default=[])
    parser.add_argument("--verilog")
    parser.add_argument("--out", required=True)
    args = parser.parse_args()

    info = read_def(args.def_file)
    dbu = info["dbu"]
    result = {
        "schema_version": 1,
        "design": {
            "name": info["design"],
            "dbu_per_micron": dbu,
            "die_um": info["die_um"],
            "rows": len(info["rows"]),
            "via_definitions": info["via_defs"],
            "blockages": info["blockages"],
            "tracks_statements_per_layer": dict(sorted(info["tracks"].items())),
        },
    }

    status = collections.Counter(c["status"] for c in info["components"].values())
    by_master = collections.Counter(c["master"] for c in info["components"].values())
    result["instances"] = {
        "count": len(info["components"]),
        "distinct_masters": len(by_master),
        "placement_status": dict(sorted(status.items())),
        "by_master": dict(sorted(by_master.items())),
    }

    masters = read_lef(args.lef)[0] if args.lef else {}
    # Grid: rows give the legal y origins and x steps. A cell taller than one
    # row still starts on one, so only the origin is checked. Macros are held
    # apart: a macro placer is free to put them between rows.
    rows_by_y = collections.defaultdict(list)
    for row in info["rows"]:
        rows_by_y[row["y"]].append(
            (row["x"], row["x"] + row["count"] * row["step"], row["step"])
        )
    ys = sorted(rows_by_y)
    pitches = sorted({b - a for a, b in zip(ys, ys[1:], strict=False)})
    off_row, off_site, outside, placed = set(), set(), set(), 0
    for name, comp in info["components"].items():
        if comp["x"] is None:
            continue
        placed += 1
        if info["die_um"] and not (
            0 <= comp["x"] <= info["die_um"][0] * dbu
            and 0 <= comp["y"] <= info["die_um"][1] * dbu
        ):
            outside.add(name)
        candidates = rows_by_y.get(comp["y"], [])
        if not candidates:
            off_row.add(name)
        elif not any(
            x0 <= comp["x"] <= x1 and (comp["x"] - x0) % step == 0
            for x0, x1, step in candidates
        ):
            off_site.add(name)

    def cells_only(names):
        return {
            n
            for n in names
            if not masters.get(info["components"][n]["master"], ("", "", ""))[
                2
            ].startswith("BLOCK")
        }

    def macros_only(names):
        return {n for n in names} - cells_only(names)

    result["grid"] = verified(
        placed_instances=placed,
        row_pitch_um=[p / dbu for p in pitches],
        outside_die=bounded(outside),
        origin_not_on_a_row=bounded(cells_only(off_row)),
        macro_origin_not_on_a_row=bounded(macros_only(off_row)),
        origin_not_on_a_site_step=bounded(cells_only(off_site)),
        macro_origin_not_on_a_site_step=bounded(macros_only(off_site)),
        note="origins only; cell sizes, overlaps and keep-outs need the LEF library",
    )
    result["sites"] = {
        "def": def_sites(info["rows"], pitches, dbu),
        "library": unverified(
            "no LEF library supplied: the platform's site sizes are unknown"
        ),
    }

    signal, special = info["signal_scanner"], info["special_scanner"]
    nets = info["nets"]
    multi = {n for n, v in nets.items() if len(v["connections"]) >= 2}
    unrouted = {n for n in multi if not nets[n]["routed"]}
    result["wiring"] = verified(
        signal_nets=len(nets),
        signal_nets_with_fewer_than_two_connections=len(nets) - len(multi),
        unrouted_signal_nets=bounded(unrouted),
        **signal_wire(signal, sum(net["routed"] for net in nets.values()), dbu),
        special_wire_um={k: v / dbu for k, v in sorted(special.length.items())},
        via_placements=signal.vias + special.vias,
        signal_via_placements=signal.vias,
        non_rectilinear_segments=signal.diagonal,
        rectangle_extensions=signal.rects,
        unresolved_extension_points=signal.unresolved_points,
        points_with_an_extension=signal.extended_points,
        definition="sum over signal nets of each drawn segment's longer side; vias and"
        " rectangles excluded",
    )

    if args.lef:
        masters, sites = read_lef(args.lef)
        area = collections.Counter()
        missing = set()
        for comp in info["components"].values():
            size = masters.get(comp["master"])
            if size is None:
                missing.add(comp["master"])
                continue
            area[comp["master"]] += size[0] * size[1]
        total = sum(area.values())
        classes = collections.Counter()
        for master, value in area.items():
            classes[masters[master][2]] += value
        die = info["die_um"][0] * info["die_um"][1] if info["die_um"] else None
        result["sites"]["library"] = verified(
            um={k: list(v) for k, v in sorted(sites.items())}
        )
        result["area"] = verified(
            library_masters=len(masters),
            masters_missing_from_library=bounded(missing),
            instance_area_um2=total,
            instance_area_um2_by_class=dict(sorted(classes.items())),
            die_area_um2=die,
            instance_area_over_die=(total / die) if die else None,
        )
    else:
        result["area"] = unverified("no LEF library supplied: cell areas are unknown")

    if args.verilog:
        reader = VerilogReader(
            tokenize(open(args.verilog, "r", errors="replace").read())
        ).read()
        result["netlist_agreement"] = netlist_agreement(info, reader)
    else:
        result["netlist_agreement"] = unverified("no Verilog netlist supplied")

    with open(args.out, "w", encoding="utf-8") as handle:
        json.dump(result, handle, indent=1, sort_keys=True)
        handle.write("\n")
    return 0


if __name__ == "__main__":
    sys.exit(main())
