#!/usr/bin/env python3
"""Write a copy of a DEF with every coordinate divided by a whole factor.

Runs INSIDE the pinned, network-less container (see container.sh), because it
reads a downloaded layout:

  rescale_def.py --def IN.def --counted-in 16000 --units 1000 \
      --out OUT.def --record record.json

The Agentic-EDA ASAP7 DEFs declare 4000 database units per micron but count in
16000ths: their site step is the stock 0.054 um site and their via cuts are the
published 18, 24 and 32 nm ones only at 16000 per micron, and Table 3's
wirelength is a quarter of the declared one. OpenROAD refuses a DEF whose unit is
finer than the LEF's (1000 for ASAP7) and scales one whose unit is coarser, so
such a layout can be read at its true size only as a copy re-counted in the
LEF's unit: every integer divided by 16 and the header set to 1000.

The copy is lossless or absent: the script exits 3, writing no copy, when one
coordinate is not a whole multiple of the factor or when it meets a construct
it does not know. The released ASAP7 DEFs count some wire centrelines in
half-units, which no unit OpenROAD accepts can carry; with --round those are
rounded half up, by half a written unit at most, and the record counts them
section by section. Names are never touched; only the integers the DEF grammar
uses as distances are. Section by section:

  ROW, TRACKS, DIEAREA, VIAS   the coordinates and steps
  COMPONENTS                   placement points
  PINS                         placement points, layer rectangles and their spacing
  NETS, SPECIALNETS            the wiring of a net after its first ROUTED, FIXED
                               or COVER keyword; what precedes it is names

Exit status: 0 copy written, 2 usage or I/O error, 3 refused (reason on stderr
and in the record).
"""

import argparse
import hashlib
import json
import os
import re
import sys
from collections import Counter

INTEGER = re.compile(r"(?<![\w.\]\[])-?\d+(?![\w\]\[])")
POINT = re.compile(r"\(\s*(-?\d+)\s+(-?\d+)(?:\s+(-?\d+))?\s*\)")
NUMERIC = re.compile(r"-?\d+")
WIRING = re.compile(r"^\s*\+\s+(?:ROUTED|FIXED|COVER|NEW)\b")
WIRING_KEYWORD = re.compile(r"\+\s+(?:ROUTED|FIXED|COVER)\b")
OPTION = re.compile(r"^\s*\+\s+([A-Za-z_]+)")
NAMED_SECTIONS = ("VIAS", "COMPONENTS", "PINS", "NETS", "SPECIALNETS")
NOT_HANDLED = ("GCELLGRID", "SITE", "CANPLACE", "CANNOTOCCUPY")


class Refused(Exception):
    """The DEF states something the copy cannot carry over exactly."""


def sha256(path):
    digest = hashlib.sha256()
    with open(path, "rb") as handle:
        for block in iter(lambda: handle.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


class Rescaler:
    def __init__(self, factor, units, round_half_up=False):
        self.factor = factor
        self.units = units
        self.round_half_up = round_half_up
        self.rounded = Counter()
        self.counts = Counter()
        self.section = None
        self.in_wiring = False
        self.via_names = set()

    def quotient(self, text, line, number):
        value = int(text)
        remainder = value % self.factor
        if remainder:
            if not self.round_half_up:
                raise Refused(
                    "line %d: %d is not a multiple of %d: %s"
                    % (number, value, self.factor, line.strip()[:120])
                )
            self.rounded[self.section or "TOP"] += 1
            if 2 * remainder >= self.factor:
                return value // self.factor + 1
        return value // self.factor

    def points(self, line, where, number):
        """Rebuild every point on the line from whole quotients."""

        def one(match):
            values = [
                self.quotient(group, line, number)
                for group in match.groups()
                if group is not None
            ]
            self.counts[where] += 1
            return "( %s )" % " ".join(str(value) for value in values)

        return POINT.sub(one, line)

    def outside(self, line, where, number):
        """Divide the integers that stand outside every parenthesis.

        In the wiring of a net and on a pin those are a wire width and a
        spacing; the DEF states a count only after DO or BY, which are skipped.
        """
        out = []
        position = 0
        for match in INTEGER.finditer(line):
            before = line[: match.start()]
            depth = before.count("(") - before.count(")")
            word = re.search(r"([A-Za-z_]+)\s*$", before)
            if depth or (word and word.group(1) in ("DO", "BY", "MASK")):
                continue
            out.append(line[position : match.start()])
            out.append(str(self.quotient(match.group(0), line, number)))
            position = match.end()
            self.counts[where] += 1
        out.append(line[position:])
        return "".join(out)

    def units_line(self, line, number):
        """UNITS DISTANCE MICRONS n ;"""
        fields = line.split()
        if (
            len(fields) != 5
            or fields[:3] != ["UNITS", "DISTANCE", "MICRONS"]
            or fields[4] != ";"
        ):
            raise Refused(
                "line %d: a UNITS in a form this script does not know" % number
            )
        self.counts["UNITS"] += 1
        return "UNITS DISTANCE MICRONS %d ;%s" % (
            self.units,
            line[len(line.rstrip("\n")) :],
        )

    def row(self, line, number):
        """ROW name site x y orient DO count BY count STEP dx dy"""
        fields = line.split()
        end = [";"] if fields[-1:] == [";"] else []
        fields = fields[: len(fields) - len(end)]
        end_of_line = line[len(line.rstrip("\n")) :]
        anchors = (0, "ROW"), (6, "DO"), (8, "BY"), (10, "STEP")
        if len(fields) != 13 or tuple(fields[index] for index, _ in anchors) != tuple(
            text for _, text in anchors
        ):
            raise Refused("line %d: a ROW in a form this script does not know" % number)
        return (
            self.fields(fields, (3, 4, 11, 12), line, number, "ROW")
            + (" ;" if end else "")
            + end_of_line
        )

    def tracks(self, line, number):
        """TRACKS X|Y start DO count STEP step LAYER ..."""
        fields = line.split()
        if len(fields) < 9 or (fields[0], fields[3], fields[5], fields[7]) != (
            "TRACKS",
            "DO",
            "STEP",
            "LAYER",
        ):
            raise Refused(
                "line %d: a TRACKS in a form this script does not know" % number
            )
        return (
            self.fields(fields, (2, 6), line, number, "TRACKS")
            + line[len(line.rstrip("\n")) :]
        )

    def fields(self, fields, indices, line, number, where):
        for index in indices:
            fields[index] = str(self.quotient(fields[index], line, number))
            self.counts[where] += 1
        return " ".join(fields)

    def net(self, line, number):
        option = OPTION.match(line)
        if not self.in_wiring:
            # Before the wiring there is only the list of connections, which
            # are names, and options that state no distance.
            if option is None:
                return line
            if option.group(1) not in ("ROUTED", "FIXED", "COVER"):
                if INTEGER.search(line):
                    raise Refused(
                        "line %d: net option %s states a number before the wiring"
                        % (number, option.group(1))
                    )
                return line
            self.start_wiring(line, number)
        elif option and not WIRING.match(line) and INTEGER.search(line):
            raise Refused(
                "line %d: net option %s states a number inside the wiring"
                % (number, option.group(1))
            )
        return self.outside(
            self.points(line, self.section, number), self.section, number
        )

    def start_wiring(self, line, number):
        """`+ ROUTED layer [width] [+ SHAPE name] ( ...`: a name, then a distance."""
        words = line.split("(", 1)[0].split()
        rest = words[2:]
        if not rest or INTEGER.fullmatch(rest[0]):
            raise Refused(
                "line %d: a layer named like a number, or none: %s"
                % (number, line.strip()[:120])
            )
        numbers = [word for word in rest[1:] if NUMERIC.fullmatch(word)]
        if self.section == "NETS" and numbers:
            raise Refused("line %d: a width on the wire of a regular net" % number)
        if len(numbers) > 1:
            raise Refused(
                "line %d: more than one number before the first point" % number
            )
        self.in_wiring = True

    def line(self, line, number):
        stripped = line.strip()
        if not stripped or stripped.startswith("#"):
            return line
        if stripped.startswith("END "):
            ended, self.section, self.in_wiring = self.section, None, False
            if ended == "VIAS":
                numeric = sorted(
                    name for name in self.via_names if INTEGER.fullmatch(name)
                )
                if numeric:
                    raise Refused(
                        "a via is named like a number: %s" % ", ".join(numeric)
                    )
            return line
        if self.section is None:
            head = stripped.split(None, 1)[0]
            if head in NAMED_SECTIONS:
                self.section = head
                return line
            if head == "ROW":
                return self.row(line, number)
            if head == "TRACKS":
                return self.tracks(line, number)
            if head == "DIEAREA":
                return self.points(line, "DIEAREA", number)
            if head == "UNITS":
                return self.units_line(line, number)
            if head in NOT_HANDLED:
                raise Refused("line %d: %s is not handled" % (number, head))
            return line
        if stripped.startswith("-"):
            self.in_wiring = False
            if self.section == "VIAS":
                self.via_names.add(stripped.split()[1])
                return line
            if self.section in ("NETS", "SPECIALNETS"):
                # The wiring may begin on the entry's own line, after the names.
                start = WIRING_KEYWORD.search(line)
                if start:
                    return line[: start.start()] + self.net(
                        line[start.start() :], number
                    )
                return line
            # A component or a pin states its position on its own line.
        if self.section == "VIAS":
            return self.points(line, "VIAS", number)
        if self.section == "COMPONENTS":
            return self.points(line, "COMPONENTS", number)
        if self.section == "PINS":
            return self.outside(self.points(line, "PINS", number), "PINS", number)
        return self.net(line, number)


def rescale(source, target, factor, units, round_half_up=False):
    rescaler = Rescaler(factor, units, round_half_up)
    lines = 0
    with (
        open(source, "r", encoding="utf-8", errors="surrogateescape") as handle,
        open(target, "w", encoding="utf-8", errors="surrogateescape") as sink,
    ):
        for number, line in enumerate(handle, 1):
            lines = number
            sink.write(rescaler.line(line, number))
    record = {"lines": lines, "integers_divided": dict(sorted(rescaler.counts.items()))}
    if round_half_up:
        record["rounded_half_up"] = dict(sorted(rescaler.rounded.items()))
        record["rounding_at_most_written_units"] = 0.5
    return record


def write_record(path, record):
    with open(path, "w", encoding="utf-8") as handle:
        json.dump(record, handle, indent=1, sort_keys=True)
        handle.write("\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--def", dest="layout", required=True)
    parser.add_argument(
        "--counted-in",
        type=int,
        required=True,
        help="units per micron the integers of the DEF are counted in, which the "
        "site and via sizes show and its header does not state",
    )
    parser.add_argument(
        "--units",
        type=int,
        required=True,
        help="units per micron to write, the LEF's own",
    )
    parser.add_argument(
        "--round",
        action="store_true",
        help="round a coordinate that is not a whole multiple of the divisor, half up, "
        "and count the rounded integers in the record",
    )
    parser.add_argument("--out", required=True)
    parser.add_argument("--record", required=True)
    args = parser.parse_args()
    if args.counted_in <= args.units or args.counted_in % args.units:
        print(
            "rescale_def: --counted-in must be a whole multiple of --units above it",
            file=sys.stderr,
        )
        return 2
    divisor = args.counted_in // args.units
    record = {
        "source_sha256": sha256(args.layout),
        "counted_in_per_micron": args.counted_in,
        "written_per_micron": args.units,
        "divisor": divisor,
        "status": "refused",
    }
    partial = args.out + ".part"
    try:
        record.update(rescale(args.layout, partial, divisor, args.units, args.round))
    except Refused as refused:
        record["reason"] = str(refused)
        if os.path.exists(partial):
            os.remove(partial)
        write_record(args.record, record)
        print("rescale_def: refused: %s" % refused, file=sys.stderr)
        return 3
    os.replace(partial, args.out)
    record["status"] = "written"
    record["copy_sha256"] = sha256(args.out)
    write_record(args.record, record)
    print(
        "rescale_def: wrote %s: %d lines, integers divided by %d %s"
        % (args.out, record["lines"], divisor, record["integers_divided"])
    )
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except OSError as error:
        print("rescale_def: %s" % error, file=sys.stderr)
        sys.exit(2)
