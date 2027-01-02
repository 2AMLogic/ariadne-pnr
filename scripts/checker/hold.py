"""Time the endpoints of a design with OpenSTA and repair its hold violations
with `ariadne-repair --hold-request`.

The repair runs between clock-tree synthesis and fill, on wire parasitics
estimated from the placement. Each delay cell is described by the least and
the most delay that the library gives it over the `slew_ns` and `load_pf`
ranges of the settings, on either edge."""

import json
import re
import shutil
import sys

import cts
import run as driver

EDGES = ("rise", "fall")


def slacks(log):
    """The worst hold and setup slack of each endpoint in the output of
    `time-hold.tcl`, in ns, with the startpoint of its path."""
    found = {}
    for check in ("hold", "setup"):
        lines = re.findall(rf"^ARIADNE SLACK {check} (\S+) (\S+) (\S+)$", log, re.M)
        count = re.search(rf"^ARIADNE SLACKS {check} (\d+)$", log, re.M)
        if not count or int(count[1]) != len(lines):
            sys.exit(f"the timing log is missing {check} endpoints")
        found[check] = {end: {"startpoint": start, "slack_ns": float(slack)} for slack, start, end in lines}
        if len(found[check]) != len(lines):
            sys.exit(f"the timing log repeats a {check} endpoint")
    if not found["hold"]:
        sys.exit("the timing log has no hold endpoint")
    return found


def summary(found):
    """Worst and total negative slack of each check, and the endpoints that
    fail hold from the worst up."""
    result = {}
    for check, ends in found.items():
        values = [entry["slack_ns"] for entry in ends.values()]
        result[f"{check}_wns_ns"] = min(values) if values else None
        result[f"{check}_tns_ns"] = round(sum(value for value in values if value < 0), 6)
    result["hold_violations"] = [
        {"endpoint": end, **entry}
        for end, entry in sorted(found["hold"].items(), key=lambda item: (item[1]["slack_ns"], item[0]))
        if entry["slack_ns"] < 0
    ]
    return result


def evidence(design, found):
    """The `ariadne-pnr/hold-timing/1` document."""
    return {
        "schema": "ariadne-pnr/hold-timing/1",
        "design": design,
        "endpoints_omitted": 0,
        "endpoints": [
            {
                "endpoint": end,
                "startpoint": entry["startpoint"],
                "hold_slack_ps": round(entry["slack_ns"] * 1000, 3),
                "setup_slack_ps": round(found["setup"][end]["slack_ns"] * 1000, 3) if end in found["setup"] else None,
            }
            for end, entry in sorted(found["hold"].items())
        ],
    }


def window(axis, bounds):
    """The table breakpoints inside `bounds`, and the bounds. Interpolation
    is linear between breakpoints, so a table takes its extremes at these."""
    low, high = bounds
    return [low, *(value for value in axis if low < value < high), high]


def delay_cell(liberty, cell, slews, loads):
    """A delay cell of the request: the least and the most delay of its one
    arc over the ranges, in ps. The cell must not invert."""
    model, _ = cts.buffer_model(liberty, cell)
    timing = cts.group(
        cts.pin_group(cts.cell_group(liberty, cell), model["output"]), r"\btiming\s*\(\)"
    )
    delays = []
    for edge in EDGES:
        data = cts.table(timing, f"cell_{edge}")
        for slew in window(data[0], slews):
            axis, row = cts.at_slew(data, slew)
            delays += [cts.interpolate(axis, row, load) for load in window(axis, loads)]
    return {
        "cell": cell,
        "min_delay_ps": round(min(delays) * 1000, 3),
        "max_delay_ps": round(max(delays) * 1000, 3),
    }


def request(liberty, settings):
    """The `ariadne-pnr/hold-repair-request/1` document."""
    return {
        "schema": "ariadne-pnr/hold-repair-request/1",
        **{key: settings[key] for key in ("hold_margin_ps", "setup_margin_ps", "max_cells_per_endpoint")},
        "delay_cells": [
            delay_cell(liberty, cell, settings["slew_ns"], settings["load_pf"])
            for cell in settings["delay_cells"]
        ],
    }


def measure(name, run, work, lef, design_def, constraints, steps, *, rc=None, rc_environment=None, spef=None):
    """The endpoint slacks of `design_def` under the checker's constraints,
    with the wires of `spef` or those the RC script gives the placement."""
    shutil.copyfile(driver.HERE / "time-hold.tcl", run / "time-hold.tcl")
    env = {
        "OPENROAD_CHECKER_LEF": " ".join(str(run / part) for part in lef),
        "OPENROAD_CHECKER_LIB": str(run / "cells.lib"),
        "OPENROAD_CHECKER_DEF": str(run / design_def),
        "OPENROAD_CHECKER_CLOCK_PORT": constraints["clock_port"],
        "OPENROAD_CHECKER_PERIOD": str(constraints["clock_period_ns"]),
        "OPENROAD_CHECKER_INPUT_DELAY": str(constraints["input_delay_ns"]),
        "OPENROAD_CHECKER_OUTPUT_DELAY": str(constraints["output_delay_ns"]),
    }
    if spef:
        env["OPENROAD_CHECKER_SPEF"] = str(spef)
    else:
        pairs = (part for pair in (rc_environment or {}).items() for part in pair)
        env |= {"OPENROAD_CHECKER_RC": rc, "OPENROAD_CHECKER_RC_ENV": " ".join(pairs)}
    steps[name], log = driver.measured_openroad(name, "time-hold.tcl", run, work, extra_env=env)
    return slacks(log)


def write(path, value):
    path.write_text(json.dumps(value, indent=2) + "\n")
