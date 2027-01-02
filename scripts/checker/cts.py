"""Buffers the clock net of the engine's SERV placement with `ariadne-cts`
and with OpenROAD's clock tree synthesis, both from the same placed DEF, and
times the trees with OpenSTA over estimated wire parasitics.
`docs/cts-serv-sky130.md` records the results and the method. Run by
`run.py cts`, after `run.py place` in the same work directory."""

import json
import re
import shutil
import subprocess
import sys
import tempfile
from collections import Counter
from pathlib import Path

import place
import run as driver

HERE = Path(__file__).resolve().parent
# The cells both clock tree builders may insert, and the one OpenROAD puts at
# the root.
BUFFERS = [f"sky130_fd_sc_hd__clkbuf_{size}" for size in (4, 8, 16)]
ROOT_BUFFER = BUFFERS[-1]
# The input transition the linear buffer models are taken at, in ns: a point
# of the Liberty delay tables' input axis.
SLEW_NS = 0.122474
# The limit of the slew-bounded request, on the engine's 10-90 % transition.
SLEW_TARGET_PS = 150.0
WIRE_LAYER = "met3"


# --- Liberty, only as far as the request needs it ---------------------------


def group(text, header):
    """The body of the first Liberty group whose opening matches `header`."""
    match = re.search(header + r"\s*\{", text)
    if not match:
        sys.exit(f"the Liberty library has no group {header}")
    depth = 1
    for brace in re.finditer(r"[{}]", text[match.end() :]):
        depth += 1 if brace[0] == "{" else -1
        if depth == 0:
            return text[match.end() : match.end() + brace.start()]
    sys.exit(f"the Liberty group {header} does not close")


# Liberty group names may be quoted or bare: the SKY130 and GF180MCU libraries
# differ.
def cell_group(liberty, cell):
    return group(liberty, rf'\bcell\s*\(\s*"?{re.escape(cell)}"?\s*\)')


def pin_group(cell, pin):
    return group(cell, rf'\bpin\s*\(\s*"?{re.escape(pin)}"?\s*\)')


def attribute(body, name):
    match = re.search(rf'^\s*{name}\s*:\s*"?([^";]+?)"?\s*;', body, re.M)
    if not match:
        sys.exit(f"the Liberty group has no attribute {name}")
    return match[1]


def input_capacitance(pin):
    """The rising-edge capacitance of an input pin, in the library's unit. A
    library that states no edge-specific value states `capacitance`."""
    named = "rise_capacitance" if re.search(r"^\s*rise_capacitance\s*:", pin, re.M) else "capacitance"
    return float(attribute(pin, named))


def table(timing, name):
    """A two-axis table: the input transitions, the loads and the rows."""
    body = group(timing, rf'\b{name}\s*\([^)]*\)')

    def numbers(text):
        return [float(value) for value in text.split(",")]

    first = numbers(re.search(r'index_1\("([^"]+)"\)', body)[1])
    second = numbers(re.search(r'index_2\("([^"]+)"\)', body)[1])
    values = body[body.index("values(") :]
    return first, second, [numbers(row) for row in re.findall(r'"([^"]+)"', values)]


def interpolate(axis, values, at):
    """Linear interpolation inside the axis; nothing is extrapolated."""
    for i in range(len(axis) - 1):
        if axis[i] <= at <= axis[i + 1]:
            part = (at - axis[i]) / (axis[i + 1] - axis[i])
            return values[i] + part * (values[i + 1] - values[i])
    sys.exit(f"{at} is outside the table axis {axis[0]} to {axis[-1]}")


def at_slew(data, slew):
    """The loads of a table and its row at the input transition `slew`."""
    slews, loads, rows = data
    return loads, [interpolate(slews, [row[j] for row in rows], slew) for j in range(len(loads))]


def fit(points):
    """The least-squares line through `(x, y)` points: intercept and slope."""
    n = len(points)
    mean_x = sum(x for x, _ in points) / n
    mean_y = sum(y for _, y in points) / n
    slope = sum((x - mean_x) * (y - mean_y) for x, y in points) / sum(
        (x - mean_x) ** 2 for x, _ in points
    )
    return mean_y - slope * mean_x, slope


def fit_to_limit(loads, values, limit):
    """The least-squares line through `values` at the table's loads below
    `limit` and at it: intercept, slope, the number of points and the largest
    residual."""
    points = [(x, y) for x, y in zip(loads, values) if x < limit]
    points.append((limit, interpolate(loads, values, limit)))
    intercept, slope = fit(points)
    residual = max(abs(intercept + slope * x - y) for x, y in points)
    return intercept, slope, len(points), residual


def load_at_transition(loads, transitions, slew):
    """The load at which the output transition equals `slew`."""
    for i in range(len(loads) - 1):
        if transitions[i] <= slew <= transitions[i + 1]:
            part = (slew - transitions[i]) / (transitions[i + 1] - transitions[i])
            return loads[i] + part * (loads[i + 1] - loads[i])
    sys.exit(f"no load of the table gives an output transition of {slew} ns")


def buffer_model(liberty, cell, matched=False, slew=SLEW_NS):
    """The engine's linear model of a buffer's rising edge. The load limit is
    the Liberty `max_capacitance`; with `matched` it is the load whose output
    transition equals the input transition the model is taken at, so a buffer
    at its limit hands the next one the transition assumed for it. Delay is a
    least-squares line through `cell_rise` at the table's loads below the limit
    and at the limit. Returns the request entry and the figures behind it."""
    body = cell_group(liberty, cell)
    directions = {
        name: attribute(pin_group(body, name), "direction")
        for name in re.findall(r'^\s*pin\s*\(\s*"?([^")\s]+)"?\s*\)', body, re.M)
    }
    inputs = [name for name, direction in directions.items() if direction == "input"]
    outputs = [name for name, direction in directions.items() if direction == "output"]
    if len(inputs) != 1 or len(outputs) != 1:
        sys.exit(f"{cell} is not a buffer")
    (input_pin,), (output_pin,) = inputs, outputs
    output = pin_group(body, output_pin)
    if attribute(output, "function") not in (input_pin, f"({input_pin})"):
        sys.exit(f"{cell} does not have a non-inverting function")
    timing = group(output, r"\btiming\s*\(\)")
    limit = float(attribute(output, "max_capacitance"))
    if matched:
        loads, transitions = at_slew(table(timing, "rise_transition"), slew)
        limit = min(limit, load_at_transition(loads, transitions, slew))
    delay_loads, delays = at_slew(table(timing, "cell_rise"), slew)
    intercept, slope, points, residual = fit_to_limit(delay_loads, delays, limit)
    # Liberty units are ns and pF, so a slope in ns/pF is in kohm.
    entry = {
        "cell": cell,
        "input": input_pin,
        "output": output_pin,
        "input_capacitance_ff": input_capacitance(pin_group(body, input_pin)) * 1000,
        "drive_resistance_ohm": slope * 1000,
        "intrinsic_delay_fs": intercept * 1e6,
        "max_load_ff": limit * 1000,
    }
    return entry, {"cell": cell, "points": points, "largest_residual_ps": residual * 1000}


def to_10_90(liberty):
    """The factor from a transition the library states, between its own
    thresholds, to one from 10 % to 90 %, the edge taken as linear."""
    lower, upper, derate = (
        float(attribute(liberty, name))
        for name in ("slew_lower_threshold_pct_rise", "slew_upper_threshold_pct_rise", "slew_derate_from_library")
    )
    return derate * 80.0 / (upper - lower)


def slew_model(liberty, entry, slew=SLEW_NS):
    """The engine's linear model of a buffer's rising output transition, from
    10 % to 90 %: a least-squares line through `rise_transition` at the loads
    below the load limit and at it. `entry` is the buffer's request entry from
    `buffer_model`, which names the cell, its output pin and the limit. A
    negative intercept, which the request refuses, is raised to zero. Returns
    the request's pair and the figures behind it."""
    cell = entry["cell"]
    output = pin_group(cell_group(liberty, cell), entry["output"])
    limit = entry["max_load_ff"] / 1000
    loads, transitions = at_slew(table(group(output, r"\btiming\s*\(\)"), "rise_transition"), slew)
    intercept, slope, points, residual = fit_to_limit(loads, transitions, limit)
    scale = to_10_90(liberty)
    # ns to ps; a slope in ns/pF is one in ps/fF.
    pair = {"intrinsic_slew_ps": max(intercept, 0.0) * scale * 1000, "slew_ps_per_ff": slope * scale}
    return pair, {"cell": cell, "points": points, "largest_residual_ps": residual * scale * 1000}


def resistance_unit(liberty):
    """The library's `pulling_resistance_unit` in ohm. OpenROAD reads RC
    values in the units of the Liberty it loaded."""
    stated = attribute(liberty, "pulling_resistance_unit")
    match = re.fullmatch(r"(\d+(?:\.\d*)?)\s*(k?)ohm", stated)
    if not match:
        sys.exit(f"cannot read the Liberty resistance unit {stated}")
    return float(match[1]) * (1000 if match[2] else 1)


def layer_rc(setup, layer, liberty):
    """The resistance (ohm/um) and capacitance (fF/um) that an OpenROAD RC
    script sets for a layer, its resistance per um in the Liberty's unit and
    its capacitance in pF/um."""
    match = re.search(rf"^set_layer_rc -layer {layer} (.+?)\s*$", setup, re.M)
    values = dict(re.findall(r"-(resistance|capacitance) (\S+)", match[1])) if match else {}
    if len(values) != 2:
        sys.exit(f"the RC script sets no layer {layer}")
    return float(values["resistance"]) * resistance_unit(liberty), float(values["capacitance"]) * 1000


# --- DEF connectivity --------------------------------------------------------


def section(text, name):
    """The records of a DEF section, each as its token list."""
    match = re.search(rf"^{name} (\d+) ;\n(.*?)^END {name}$", text, re.M | re.S)
    if not match:
        sys.exit(f"the DEF has no {name} section")
    records = [record.split() for record in re.split(r"\s;(?=\s|$)", match[2]) if record.strip()]
    if len(records) != int(match[1]):
        sys.exit(f"{name} declares {match[1]} records and holds {len(records)}")
    return records


def netlist(text):
    """Components by master, ports by net and net endpoints of a DEF."""
    components = {record[1]: record[2] for record in section(text, "COMPONENTS")}
    ports = {record[1]: record[record.index("NET") + 1] for record in section(text, "PINS")}
    nets = {}
    for record in section(text, "NETS"):
        end = record.index("+") if "+" in record else len(record)
        terms = record[2:end]
        if len(terms) % 4 or terms[::4] != ["("] * (len(terms) // 4):
            sys.exit(f"net {record[1]} does not read")
        ends = [(terms[i + 1], terms[i + 2]) for i in range(0, len(terms), 4)]
        if record[1] in nets or len(set(ends)) != len(ends):
            sys.exit(f"net {record[1]} repeats a net or a connection")
        nets[record[1]] = set(ends)
    return components, ports, nets


def spelling(end):
    return end[1] if end[0] == "PIN" else f"{end[0]}/{end[1]}"


def compare(before, after, port, buffers):
    """Whether `after` is `before` with only non-inverting buffers inserted on
    the clock net of the input port `port`. `buffers` maps each such cell to
    its `(input, output)` pins. Returns every departure found, in order, and
    the figures of the walk from the source."""
    components, ports, nets = netlist(before)
    new_components, new_ports, new_nets = netlist(after)
    source = ("PIN", port)
    clock = ports[port]
    original_sinks = nets[clock] - {source}
    found = []
    for name, master in components.items():
        if new_components.get(name) != master:
            found.append(f"original instance {name} is missing or changed its master")
    added = {name: master for name, master in new_components.items() if name not in components}
    for name, master in sorted(added.items()):
        if master not in buffers:
            found.append(f"added instance {name} of {master} is not a listed buffer")
    for name, net in ports.items():
        if name not in new_ports or (net != clock and new_ports[name] != net):
            found.append(f"port {name} is missing or changed its net")
    for name in sorted(set(new_ports) - set(ports)):
        found.append(f"port {name} was added")
    for name, ends in nets.items():
        if name != clock and new_nets.get(name) != ends:
            found.append(f"signal net {name} changed its endpoints")
    split = {name: ends for name, ends in new_nets.items() if name == clock or name not in nets}
    holders = Counter(end for ends in new_nets.values() for end in ends)
    for end, count in sorted(holders.items()):
        if count > 1:
            found.append(f"terminal {spelling(end)} is on {count} nets")

    # The walk: from the source's net, through each buffer to the net its
    # output drives.
    home = {end: name for name, ends in split.items() for end in ends}
    reached = Counter()
    visited_nets, visited_buffers = set(), set()
    depths = {}
    pending = [(home.get(source), source, 0)]
    while pending:
        net, driving, depth = pending.pop()
        if net is None:
            found.append(f"driver {spelling(driving)} is on no clock net")
            continue
        if net in visited_nets:
            found.append(f"clock net {net} is reached twice: a cycle or a driver conflict")
            continue
        visited_nets.add(net)
        for end in sorted(split[net] - {driving}):
            name, pin = end
            master = added.get(name)
            if master in buffers:
                into, out = buffers[master]
                if pin != into:
                    found.append(f"driver conflict on {net}: {spelling(end)}")
                elif name in visited_buffers:
                    found.append(f"buffer {name} is reached twice")
                else:
                    visited_buffers.add(name)
                    output = (name, out)
                    pending.append((home.get(output), output, depth + 1))
            elif end in original_sinks:
                reached[end] += 1
                depths[spelling(end)] = depth
            else:
                found.append(f"clock net {net} has an additional load {spelling(end)}")
    for end in sorted(original_sinks):
        if reached[end] != 1:
            found.append(f"clock sink {spelling(end)} is reached {reached[end]} times")
    for name in sorted(set(split) - visited_nets):
        found.append(f"net {name} is disconnected from the clock source")
    for name in sorted(set(added) - visited_buffers):
        found.append(f"added instance {name} is not on the clock tree")
    return {
        "verdict": "passed" if not found else "failed",
        "departures": len(found),
        "first_departures": found[:20],
        "original_sinks": len(original_sinks),
        "sinks_reached": len(reached),
        "added_instances": dict(sorted(Counter(added.values()).items())),
        "clock_nets": len(split),
        "buffers_per_path": sorted(set(depths.values())),
    }


# --- The request -------------------------------------------------------------


def clock_loads(components, nets, net, port, liberty):
    """What `net`, the net of the input port `port`, drives: the Liberty input
    capacitance in fF of each `(master, pin)` on it, the sinks by name and the
    instances they belong to."""
    pins, clocked, sinks = {}, set(), []
    for end in nets[net] - {("PIN", port)}:
        name, pin = end
        if name == "PIN":
            sys.exit(f"clock net {net} drives the port {pin}; no capacitance is chosen for a port")
        master = components[name]
        if (master, pin) not in pins:
            body = pin_group(cell_group(liberty, master), pin)
            pins[master, pin] = input_capacitance(body) * 1000
        clocked.add(name)
        sinks.append(spelling(end))
    return pins, sorted(sinks), clocked


def flip_flops(components, liberty):
    """All flip-flop instances, including those off the clock net."""
    # Visit masters in DEF order so the first missing cell is reported first.
    masters = {
        master
        for master in dict.fromkeys(components.values())
        if re.search(r"^\s*ff \(", cell_group(liberty, master), re.MULTILINE)
    }
    return {name for name, master in components.items() if master in masters}


def cts_request(text, net, setup, liberty, buffers, pins, wire_layer=WIRE_LAYER):
    """The `ariadne-pnr/cts-request/1` document for `net` of the DEF `text`,
    with the wire parasitics that the RC script `setup` states."""
    resistance, capacitance = layer_rc(setup, wire_layer, liberty)
    dbu = int(re.search(r"^UNITS DISTANCE MICRONS (\d+) ;$", text, re.M)[1])
    return {
        "schema": "ariadne-pnr/cts-request/1",
        "net": net,
        "wire": {
            "resistance_ohm_per_dbu": resistance / dbu,
            "capacitance_ff_per_dbu": capacitance / dbu,
        },
        "buffers": buffers,
        "pin_capacitance_ff": [
            {"cell": cell, "pin": pin, "capacitance_ff": value} for (cell, pin), value in sorted(pins.items())
        ],
    }


# --- Timing ------------------------------------------------------------------


def arrivals(log, sinks):
    """The rising-edge arrival at each of `sinks` from `time-clock.tcl`, in
    ns, and every sink without one. The smallest and largest analysis
    arrivals must agree: a tree has one path to a pin."""
    rows = {}
    for pin, low, high in re.findall(r"^ARIADNE ARRIVAL (\S+) (\S+) (\S+) \S+$", log, re.M):
        rows[pin] = (low, high)
    found, missing = {}, []
    for pin in sinks:
        try:
            low, high = (float(value) for value in rows[pin])
        except (KeyError, ValueError):
            missing.append(pin)
            continue
        if not (abs(low) < 1e6 and abs(high) < 1e6 and abs(high - low) < 1e-6):
            missing.append(pin)
            continue
        found[pin] = high
    return found, missing, sorted(set(rows) - set(sinks))


def largest_slew(log):
    """The largest rise transition `time-clock.tcl` printed for a clock pin,
    in ns."""
    return max(float(value) for value in re.findall(r"^ARIADNE ARRIVAL \S+ \S+ \S+ (\S+)$", log, re.M))


def added_loads(before, after):
    """The added instances that are on a net only as its load: every one of
    their other pins is unconnected, so they drive nothing."""
    components, _, _ = netlist(before)
    new_components, _, nets = netlist(after)
    pins = Counter(name for ends in nets.values() for name, _ in ends)
    return dict(
        sorted(
            Counter(
                master for name, master in new_components.items() if name not in components and pins[name] == 1
            ).items()
        )
    )


def spread(values, unit):
    low, high = min(values), max(values)
    return {f"min_{unit}": low, f"max_{unit}": high, f"skew_{unit}": high - low}


# --- The experiment ----------------------------------------------------------


def time_tree(name, placed, sinks, out, work, env):
    _, log = driver.measured_openroad(
        f"time-{name}", "time-clock.tcl", out, work, extra_env=env | {"OPENROAD_CHECKER_DEF": str(placed)}
    )
    found, missing, extra = arrivals(log, sinks)
    (out / f"arrivals-{name}.json").write_text(json.dumps(found, indent=2) + "\n")
    result = {
        "sinks_expected": len(sinks),
        "sinks_timed": len(found),
        "missing_or_unclocked": missing,
        "unexpected_register_clock_pins": extra,
        "parasitic_warnings": sorted(set(re.findall(r"^\[(?:WARNING|ERROR) [A-Z]+-\d+\].*$", log, re.M)))[:20],
    }
    if found:
        result |= spread(found.values(), "ns") | {"largest_clock_slew_ns": largest_slew(log)}
    return result, found


def missing_prerequisite(inputs):
    """The first missing saved input or OpenROAD prerequisite, if any."""
    for path in inputs:
        if not path.is_file():
            return f"the saved placement input {path} is not present"
    image = driver.TOOLS["openroad_image"]
    if not shutil.which("docker"):
        return "docker is not on PATH"
    if subprocess.run(["docker", "image", "inspect", image], capture_output=True).returncode:
        return f"the image {image} is not present"
    return None


def run(design, work, cts):
    """One attempt in a fresh directory. Publishes `<work>/<design>/cts.json`
    after checking the trees. SERV requires both extra CTS configurations."""
    published = work / design / "placement.json"
    if not published.is_file():
        print(f"SKIPPED: no {published}; run `run.py place {design}` into this work directory first")
        return
    placement = json.loads(published.read_text())
    previous = work / design / placement["run_directory"]
    placed = previous / "placement" / "engine" / "placed.def"
    inputs = [previous / "submission" / name for name in ("tech.lef", "cells.lef", "cells.lib")]
    if missing := missing_prerequisite((placed, *inputs)):
        print(f"SKIPPED: {missing}; no clock tree was compared")
        return
    driver.pinned(placed, placement["engine"]["sha256"])

    runs = work / design / "cts-runs"
    runs.mkdir(parents=True, exist_ok=True)
    attempt = Path(tempfile.mkdtemp(prefix="attempt-", dir=runs))
    out = attempt / "cts"
    out.mkdir()
    driver.openroad_shim(work)
    lef = []
    for path in inputs:
        name = path.name
        shutil.copyfile(path, out / name)
        driver.pinned(out / name, driver.MANIFEST["pdk"]["files"][name]["sha256"])
        if name.endswith(".lef"):
            lef.append(out / name)
    for name in ("cts-openroad.tcl", "cts-rc.tcl", "time-clock.tcl", "check-placement.tcl"):
        shutil.copyfile(HERE / name, out / name)
    shutil.copyfile(placed, out / "placed.def")
    placed = out / "placed.def"

    text = placed.read_text()
    constraints = json.loads((HERE / "designs" / design / "floorplan.json").read_text())["constraints"]
    port = constraints["clock_port"]
    components, ports, nets = netlist(text)
    net = ports[port]
    liberty = (out / "cells.lib").read_text()
    pins, sinks, clocked = clock_loads(components, nets, net, port, liberty)
    flops = flip_flops(components, liberty)

    env = {
        "OPENROAD_CHECKER_LEF": " ".join(str(path) for path in lef),
        "OPENROAD_CHECKER_LIB": str(out / "cells.lib"),
        "OPENROAD_CHECKER_RC": driver.TOOLS["layer_rc"],
        "OPENROAD_CHECKER_CLOCK_PORT": port,
        "OPENROAD_CHECKER_PERIOD": str(constraints["clock_period_ns"]),
    }
    _, setup = driver.measured_openroad("layer-rc", "cts-rc.tcl", out, work, extra_env=env)
    models = [buffer_model(liberty, cell) for cell in BUFFERS]
    request = cts_request(text, net, setup, liberty, [entry for entry, _ in models], pins)
    (out / "request.json").write_text(json.dumps(request, indent=2) + "\n")

    summary = {
        "design": design,
        "versions": {
            "openroad": place.version(work, "openroad", "-version"),
            "rustc": place.version(work, "rustc", "--version"),
        },
        "input": {
            "sha256": driver.sha256(placed),
            "components": len(components),
            "clock_net": net,
            "clock_sinks": len(sinks),
            "flip_flops": len(flops),
            "flip_flops_off_the_clock_net": sorted(flops - clocked),
            "clock_loads_that_are_not_flip_flops": sorted(clocked - flops),
        },
        "model": {
            "slew_ns": SLEW_NS,
            "wire_layer": WIRE_LAYER,
            "wire": request["wire"],
            "buffers": request["buffers"],
            "fit": [figures for _, figures in models],
            "sink_capacitance_ff": {f"{cell}/{pin}": value for (cell, pin), value in sorted(pins.items())},
        },
    }

    def stop(reason):
        summary["failure"] = reason
        (out / "cts.json").write_text(json.dumps(summary, indent=2) + "\n")
        sys.exit(f"{reason}; see {out}")

    # The SERV benchmark requires the tighter load limits to work.
    matched = request | {"buffers": [buffer_model(liberty, cell, matched=True)[0] for cell in BUFFERS]}
    (out / "request-matched.json").write_text(json.dumps(matched, indent=2) + "\n")
    command = [
        str(cts), *place.lef_arguments(lef), "--def", str(placed),
        "--request", str(out / "request-matched.json"),
        "--def-out", str(out / "engine-matched.def"),
        "--output", str(out / "engine-matched-report.json"),
    ]  # fmt: skip
    matched_status = subprocess.run(command, capture_output=True, text=True, env=driver.environment(work))
    (out / "engine-matched.err").write_text(matched_status.stderr)
    diagnostic = matched_status.stderr.strip()
    summary["transition_matched_limits"] = {
        "max_load_ff": {entry["cell"]: entry["max_load_ff"] for entry in matched["buffers"]},
        "exit": matched_status.returncode,
        "diagnostic": diagnostic,
    }
    matched_built = matched_status.returncode == 0
    if design == "serv" and not matched_built:
        stop(f"ariadne-cts refused the transition-matched design (exit {matched_status.returncode}): {diagnostic}")

    # The same request with a transition limit: identical inputs otherwise.
    # The timer drives the clock port ideally, so the source's model is zero.
    pairs = [slew_model(liberty, entry) for entry in request["buffers"]]
    bounded = request | {
        "buffers": [entry | pair for entry, (pair, _) in zip(request["buffers"], pairs)],
        "max_transition_ps": SLEW_TARGET_PS,
        "source_driver": {"intrinsic_slew_ps": 0.0, "slew_ps_per_ff": 0.0},
    }
    (out / "request-slew.json").write_text(json.dumps(bounded, indent=2) + "\n")
    command = [
        str(cts), *place.lef_arguments(lef), "--def", str(placed),
        "--request", str(out / "request-slew.json"),
        "--def-out", str(out / "engine-slew.def"),
        "--output", str(out / "engine-slew-report.json"),
    ]  # fmt: skip
    slew_status = subprocess.run(command, capture_output=True, text=True, env=driver.environment(work))
    (out / "engine-slew.err").write_text(slew_status.stderr)
    diagnostic = slew_status.stderr.strip()
    summary["slew_bounded"] = {
        "max_transition_ps": SLEW_TARGET_PS,
        "models": bounded["buffers"],
        "fit": [figures for _, figures in pairs],
        "exit": slew_status.returncode,
        "diagnostic": diagnostic,
    }
    slew_built = slew_status.returncode == 0
    if design == "serv" and not slew_built:
        stop(f"ariadne-cts refused the slew-bounded design (exit {slew_status.returncode}): {diagnostic}")
    if slew_built:
        slew_report = json.loads((out / "engine-slew-report.json").read_text())["summary"]
        transition = slew_report.get("transition")
        limit = bounded["max_transition_ps"]
        if not isinstance(transition, dict):
            stop("slew-bounded report is missing summary.transition")
        if transition.get("limit_ps") != limit:
            stop(f"slew-bounded report must have the requested {limit} ps limit")
        if transition.get("root_stage") != "modeled" or transition.get("unmodeled_pins") != 0:
            stop("slew-bounded report must model every receiving pin")
        worst_by_phase = transition.get("worst_ps")
        worst = worst_by_phase.get("rebalanced") if isinstance(worst_by_phase, dict) else None
        if type(worst) not in (int, float) or not 0 <= worst <= limit:
            stop(f"slew-bounded report must have a rebalanced worst transition within {limit} ps, got {worst!r}")

    # The engine, twice: equal inputs must give equal bytes.
    for suffix in ("", "-repeat"):
        command = [
            str(cts), *place.lef_arguments(lef), "--def", str(placed),
            "--request", str(out / "request.json"),
            "--def-out", str(out / f"engine{suffix}.def"),
            "--output", str(out / f"engine-report{suffix}.json"),
        ]  # fmt: skip
        status = subprocess.run(command, capture_output=True, text=True, env=driver.environment(work))
        (out / f"engine{suffix}.err").write_text(status.stderr)
        if status.returncode:
            stop(f"ariadne-cts refused the design (exit {status.returncode}): {status.stderr.strip()}")
    for name in ("engine{}.def", "engine-report{}.json"):
        if (out / name.format("")).read_bytes() != (out / name.format("-repeat")).read_bytes():
            stop("two runs of ariadne-cts wrote different outputs")

    driver.measured_openroad(
        "cts-openroad", "cts-openroad.tcl", out, work,
        extra_env=env | {
            "OPENROAD_CHECKER_DEF": str(placed),
            "OPENROAD_CHECKER_OUT": str(out / "openroad.def"),
            "OPENROAD_CHECKER_BUFFERS": " ".join(BUFFERS),
            "OPENROAD_CHECKER_ROOT": ROOT_BUFFER,
        },
    )  # fmt: skip

    buffer_pins = {entry["cell"]: (entry["input"], entry["output"]) for entry in request["buffers"]}
    report = json.loads((out / "engine-report.json").read_text())
    timed = {}
    names = ("engine", "openroad") + (("engine-matched",) if matched_built else ())
    names += ("engine-slew",) if slew_built else ()
    for name in names:
        tree = out / f"{name}.def"
        _, log = driver.measured_openroad(
            f"check-{name}", "check-placement.tcl", out, work, extra_env=env | {"OPENROAD_CHECKER_DEF": str(tree)}
        )
        figures, timed[name] = time_tree(name, tree, sinks, out, work, env)
        summary[name] = {
            "sha256": driver.sha256(tree),
            "check_placement": place.check_verdict(log),
            "connectivity": compare(text, tree.read_text(), port, buffer_pins),
            "added_loads_driving_nothing": added_loads(text, tree.read_text()),
            "moved_original_instances": moved(text, tree.read_text()),
            "timing": figures,
        }
    if matched_built:
        figures = json.loads((out / "engine-matched-report.json").read_text())
        summary["engine-matched"]["report"] = {
            "buffers": figures["summary"]["buffers"],
            "sinks": figures["summary"]["sinks"],
            "latency_fs": figures["summary"]["latency_fs"],
            "skew_fs": figures["summary"]["skew_fs"],
            "wirelength_dbu": figures["summary"]["wirelength_dbu"],
            "detour_dbu": figures["summary"]["detour_dbu"],
            "largest_load_ff": figures["summary"]["largest_load_ff"],
            "buffers_by_cell": dict(sorted(Counter(b["cell"] for b in figures["buffers"]["items"]).items())),
        }
    if slew_built:
        summary["engine-slew"]["report"] = {
            key: slew_report.get(key)
            for key in ("buffers", "sinks", "latency_fs", "skew_fs", "wirelength_dbu", "detour_dbu", "transition")
        }
    # The timer measures between the library's thresholds; the limit is 10-90 %.
    for name in names:
        measured = summary[name]["timing"].get("largest_clock_slew_ns")
        if measured is not None:
            summary[name]["timing"]["largest_clock_slew_10_90_ps"] = measured * to_10_90(liberty) * 1000
    listed = report["sinks"]
    summary["engine"] |= {
        "report": {
            "buffers": report["summary"]["buffers"],
            "sinks": report["summary"]["sinks"],
            "sinks_omitted": listed["omitted"],
            "latency_fs": report["summary"]["latency_fs"],
            "skew_fs": report["summary"]["skew_fs"],
            "wirelength_dbu": report["summary"]["wirelength_dbu"],
            "detour_dbu": report["summary"]["detour_dbu"],
            "buffers_by_cell": dict(sorted(Counter(b["cell"] for b in report["buffers"]["items"]).items())),
        }
    }
    # Each listed sink of the engine report beside both external arrivals.
    per_pin = [
        {
            "pin": sink["pin"],
            **{f"elmore_{phase}_ns": value / 1e6 for phase, value in sink["arrival_fs"].items()},
            "external_engine_ns": timed["engine"].get(sink["pin"]),
            "external_openroad_ns": timed["openroad"].get(sink["pin"]),
        }
        for sink in listed["items"]
    ]
    (out / "per-pin.json").write_text(json.dumps(per_pin, indent=2) + "\n")
    summary["elmore_spread"] = {
        phase: spread([row[f"elmore_{phase}_ns"] for row in per_pin], "ns")
        for phase in ("designed", "legalized", "rebalanced")
    }
    errors = [
        row["external_engine_ns"] - row["elmore_rebalanced_ns"]
        for row in per_pin
        if row["external_engine_ns"] is not None
    ]
    if errors:
        summary["external_minus_rebalanced_ns"] = {"min": min(errors), "max": max(errors)}

    summary["run_directory"] = str(attempt.relative_to(work / design))
    failed = [
        f"{name}: {what}"
        for name in names
        for what, bad in (
            ("check_placement", summary[name]["check_placement"]["verdict"] != "passed"),
            # The reference may add cells of its own; only its sinks must hold.
            ("connectivity", name != "openroad" and summary[name]["connectivity"]["verdict"] != "passed"),
            ("untimed sinks", bool(summary[name]["timing"]["missing_or_unclocked"])),
        )
        if bad
    ]
    if not summary["engine"]["report"]["buffers"]:
        failed.append("engine: no buffer inserted")
    if failed:
        stop(", ".join(failed))
    result = json.dumps(summary, indent=2) + "\n"
    (out / "cts.json").write_text(result)
    print(result, end="")
    pending = attempt / "cts.json.tmp"
    pending.write_text(result)
    pending.replace(work / design / "cts.json")


def moved(before, after):
    """How many original instances changed location or orientation."""

    def places(text):
        return {
            record[1]: record[record.index("(") : record.index("(") + 5]
            for record in section(text, "COMPONENTS")
        }

    new = places(after)
    return sum(new.get(name) != at for name, at in places(before).items())
