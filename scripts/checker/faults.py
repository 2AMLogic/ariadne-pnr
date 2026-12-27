"""Seeds one fault at a time into a copy of a baseline submission and holds
the checker to the gate that must catch it, or hold it `unverified` where
`klt equiv` cannot confirm it. Run by `run.py faults`."""

import json
import re
import shutil
import subprocess
import sys
from pathlib import Path

import run as driver


def records(text, section):
    """The `- name ... ;` records of one DEF section, as `(name, record)`."""
    body = re.search(rf"^{section} \d+ ;\n(.*?)^END {section}$", text, re.M | re.S)[1]
    return [
        (match[1], match[0])
        for match in re.finditer(r"^ *- (\S+)(?:.|\n)*?;[ \t]*$", body, re.M)
    ]


def replace_once(text, old, new):
    if text.count(old) != 1:
        sys.exit(f"expected one {old!r}, found {text.count(old)}")
    return text.replace(old, new)


def recount(text, section, record):
    """Drop one record of a section and its place in the declared count."""
    text = replace_once(text, record + "\n", "")
    return re.sub(
        rf"^{section} (\d+) ;", lambda m: f"{section} {int(m[1]) - 1} ;", text, flags=re.M
    )


def components(text):
    """name -> (cell, x, y, orientation) of every placed component."""
    found = {}
    for name, record in records(text, "COMPONENTS"):
        cell = record.split()[2]
        place = re.search(r"\+ (?:PLACED|FIXED) \( (-?\d+) (-?\d+) \) (\w+)", record)
        if place:
            found[name] = (cell, int(place[1]), int(place[2]), place[3])
    return found


def instances(netlist, cells):
    """`(cell, name, statement)` of the netlist instances of the named cells."""
    for match in re.finditer(
        rf"^ *sky130_fd_sc_hd__({cells}) (\S+) +\((?:.|\n)*?\);\n", netlist, re.M
    ):
        yield f"sky130_fd_sc_hd__{match[1]}", match[2].lstrip("\\"), match[0]


def open_net(directory):
    """Remove the wiring of one signal net."""
    path = directory / "routed.def"
    text = path.read_text()
    for name, record in records(text, "NETS"):
        if "+ ROUTED" in record and record.count("( ") >= 2 and "USE CLOCK" not in record:
            opened = record[: record.index("+ ROUTED")] + ";"
            path.write_text(replace_once(text, record, opened))
            return f"removed the wiring of net {name}"
    sys.exit("no routed net")


def short(directory):
    """Draw li1 across two input pins of one NAND, joining their two nets."""
    lef = (directory / "cells.lef").read_text()
    macro = re.search(r"^MACRO sky130_fd_sc_hd__nand2_1\n(.*?)^END ", lef, re.M | re.S)[1]
    pins = {}
    for name in ("A", "B"):
        pin = re.search(rf"PIN {name}\n(.*?)END {name}\n", macro, re.S)[1]
        rect = re.search(r"RECT ([\d.]+) ([\d.]+) ([\d.]+) ([\d.]+)", pin)
        pins[name] = [float(v) for v in rect.groups()]
    text = (directory / "routed.def").read_text()
    scale = int(re.search(r"UNITS DISTANCE MICRONS (\d+)", text)[1])
    name, (_, x, y, _) = sorted(
        (n, c) for n, c in components(text).items()
        if c[0] == "sky130_fd_sc_hd__nand2_1" and c[3] == "N"
    )[0]
    a, b = pins["A"], pins["B"]
    box = [
        x / scale + min(a[0], b[0]), y / scale + min(a[1], b[1]),
        x / scale + max(a[2], b[2]), y / scale + max(a[3], b[3]),
    ]
    edit = directory / "short.py"
    edit.write_text(
        "import klayout.db as db\n"
        "layout = db.Layout()\n"
        "layout.read('output.gds')\n"
        "top = layout.cell(TOP)\n"
        "top.shapes(layout.layer(67, 20)).insert(db.DBox(*BOX))\n"
        "layout.write('output.gds')\n".replace("TOP", repr(json.loads((directory / "request.json").read_text())["top"])).replace("*BOX", ", ".join(map(str, box)))
    )
    # The KLayout module of klt's own environment.
    python = Path(shutil.which("klt")).resolve().read_text().splitlines()[0].removeprefix("#!")
    subprocess.run([python, "-I", str(edit)], cwd=directory, check=True)
    edit.unlink()
    return f"li1 box across pins A and B of {name}"


def overlap(directory):
    """Move one cell onto another."""
    path = directory / "routed.def"
    text = path.read_text()
    cells = sorted(
        (n, c) for n, c in components(text).items() if c[0] == "sky130_fd_sc_hd__nand2_1"
    )
    (moved, _), (under, (_, x, y, orient)) = cells[0], cells[1]
    record = dict(records(text, "COMPONENTS"))[moved]
    changed = re.sub(r"\( -?\d+ -?\d+ \) \w+", f"( {x} {y} ) {orient}", record)
    path.write_text(replace_once(text, record, changed))
    return f"placed {moved} on {under}"


def removed_flip_flop(directory):
    """Delete one flip-flop from the netlist and the DEF."""
    netlist = (directory / "output.v").read_text()
    _, name, statement = next(instances(netlist, r"\w*df\w*"))
    (directory / "output.v").write_text(replace_once(netlist, statement, ""))
    path = directory / "routed.def"
    text = path.read_text()
    escaped = {name, name.replace("[", "\\[").replace("]", "\\]")}
    defname = next(n for n, _ in records(text, "COMPONENTS") if n in escaped)
    text = recount(text, "COMPONENTS", dict(records(text, "COMPONENTS"))[defname])
    text = re.sub(rf"\( {re.escape(defname)} \w+ \) ?", "", text)
    path.write_text(text)
    return f"removed flip-flop {name}"


# A gate and its complement on the same inputs, with the output pin of each
# in sky130_fd_sc_hd.
COMPLEMENTS = {
    "inv": ("buf", "Y", "X"),
    "buf": ("inv", "X", "Y"),
    "nand2": ("and2", "Y", "X"),
    "and2": ("nand2", "X", "Y"),
    "nor2": ("or2", "Y", "X"),
    "or2": ("nor2", "X", "Y"),
    "nor2b": ("or2b", "Y", "X"),
    "or2b": ("nor2b", "X", "Y"),
}

# A gate and another of the same drive strength whose function differs from
# it (#165): for a two-input gate, only where its inputs do.
DIFFERENT = {
    "nand2": ("nor2", "Y", "Y"),
    "and2": ("or2", "X", "X"),
    "inv": ("buf", "Y", "X"),
}


def retype(directory, cell, name, statement, other, pin, other_pin):
    """Make `name`, a `cell` of one function, the `other` one in the netlist
    and in the DEF, its output `pin` becoming `other_pin`."""
    new = re.sub(r"__[a-z0-9]+_", f"__{other}_", cell)
    swapped = statement.replace(cell, new).replace(f".{pin}(", f".{other_pin}(")
    netlist = (directory / "output.v").read_text()
    (directory / "output.v").write_text(replace_once(netlist, statement, swapped))
    text = (directory / "routed.def").read_text()
    record = dict(records(text, "COMPONENTS"))[name]
    changed = replace_once(text, record, record.replace(cell, new))
    changed, found = re.subn(
        rf"\( {re.escape(name)} {pin} \)", f"( {name} {other_pin} )", changed
    )
    if found != 1:
        sys.exit(f"expected one DEF connection of {name} {pin}, found {found}")
    (directory / "routed.def").write_text(changed)
    return new


def changed_logic(directory):
    """Complement the gate that drives the output the manifest names, so that
    the output is wrong in every state. `klt equiv` confirms a counterexample
    by simulation from registers that are `x`, so the output has to be one
    whose value is defined there."""
    netlist = (directory / "output.v").read_text()
    top = json.loads((directory / "request.json").read_text())["top"]
    port = next(
        d["changed_logic_output"]
        for d in driver.MANIFEST["designs"].values()
        if d["top"] == top
    )
    for kind, (other, pin, other_pin) in COMPLEMENTS.items():
        for cell, name, statement in instances(netlist, rf"{kind}_\d+"):
            if not re.search(rf"\.{pin}\(\\?{re.escape(port)} *\)", statement):
                continue
            new = retype(directory, cell, name, statement, other, pin, other_pin)
            return f"{name} {cell} driving {port} became {new}"
    sys.exit(f"no gate with a complement drives {port}")


def first_of_kind(directory, kind):
    """Make the first gate of `kind` in the netlist the gate `DIFFERENT`
    names."""
    other, pin, other_pin = DIFFERENT[kind]
    netlist = (directory / "output.v").read_text()
    cell, name, statement = next(instances(netlist, rf"{kind}_\d+"), (None,) * 3)
    if cell is None:
        sys.exit(f"no {kind} instance in the netlist")
    new = retype(directory, cell, name, statement, other, pin, other_pin)
    return f"{name} {cell} became {new}"


def nand_made_nor(directory):
    return first_of_kind(directory, "nand2")


def and_made_or(directory):
    return first_of_kind(directory, "and2")


def inverter_made_buffer(directory):
    return first_of_kind(directory, "inv")


def moved_port(directory):
    """Move one top-level pin by 1 um along its edge."""
    path = directory / "routed.def"
    text = path.read_text()
    name, record = records(text, "PINS")[-1]
    die = re.search(r"DIEAREA \( 0 0 \) \( (\d+) (\d+) \)", text)
    place = re.search(r"\+ (PLACED|FIXED) \( (-?\d+) (-?\d+) \)", record)
    x, y = int(place[2]), int(place[3])
    # A pin on a vertical edge moves in y, one on a horizontal edge in x.
    if min(x, int(die[1]) - x) < min(y, int(die[2]) - y):
        y += 1000
    else:
        x += 1000
    changed = record.replace(place[0], f"+ {place[1]} ( {x} {y} )")
    path.write_text(replace_once(text, record, changed))
    return f"moved pin {name} to ( {x} {y} )"


# Each fault, the gates that may be the one to catch it and the status those
# gates may have instead of `fail`. `klt equiv` cannot confirm three changed
# gates by simulation (#165), so `equivalence` holds them `unverified`: never
# a `pass`.
FAULTS = [
    (open_net, ["nets_routed"], "fail"),
    (short, ["drc_clean", "nets_routed"], "fail"),
    (overlap, ["placement_legal"], "fail"),
    (removed_flip_flop, ["inputs_unchanged"], "fail"),
    (changed_logic, ["equivalence"], "fail"),
    (nand_made_nor, ["equivalence"], "unverified"),
    (and_made_or, ["equivalence"], "unverified"),
    (inverter_made_buffer, ["equivalence"], "unverified"),
    (moved_port, ["inputs_unchanged"], "fail"),
]


def run(design, work, checker):
    baseline = work / design / "submission"
    driver.openroad_shim(work)
    clean = driver.statuses(json.loads((baseline / "report.json").read_text()))
    results, missed = [], []
    for seed, expected, held in FAULTS:
        directory = work / design / "faults" / seed.__name__
        shutil.rmtree(directory, ignore_errors=True)
        shutil.copytree(baseline, directory, ignore=shutil.ignore_patterns("logs", "report.json"))
        what = seed(directory)
        step, out = driver.verdict("check", directory, checker, work)
        report = json.loads(out)
        gates = driver.statuses(report)
        # A gate catches a fault when it fails and says something that the
        # baseline's report did not. A fault named with `unverified` is held
        # the same way at that status, since it must never pass.
        caught = [
            gate
            for gate, (status, codes) in gates.items()
            if status in ("fail", held) and set(codes) - set(clean[gate][1])
        ]
        results.append(
            {
                "fault": seed.__name__,
                "seeded": what,
                "expected": expected,
                "status": {g: gates[g][0] for g in caught},
                "caught_by": {g: gates[g][1] for g in caught},
                "verdict": report["verdict"],
                "run": step,
            }
        )
        if not set(caught) & set(expected):
            missed.append(seed.__name__)
    (work / design / "faults.json").write_text(json.dumps(results, indent=2) + "\n")
    print(json.dumps(results, indent=2))
    if missed:
        sys.exit(f"not caught by the expected gate: {', '.join(missed)}")
