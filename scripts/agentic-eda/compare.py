#!/usr/bin/env python3
"""Put the measured scores next to the paper's Table 3 values.

  compare.py --table3 table3.json --scores DIR [--out comparison.json] LAYOUT_ID...

Reads only JSON produced by score.py and the transcribed table, so it runs
on the host. Each metric gets one of three verdicts:

  consistent  the measurement agrees with the paper within the stated tolerance
  differs     both numbers exist and fall outside it
  unverified  the measurement could not be made; the reason is carried over

The tolerances are printed with the results so a reader can re-judge them.
"""

import argparse
import json
import os
import re
import sys

# A relative tolerance is a fraction of the table's value; an absolute one is
# in the metric's own unit. Zero means the counts must be equal.
RELATIVE_TOLERANCE = {
    "routed_wirelength_mm": 0.0005,
    "area_um2": 0.0005,
    "power_mw": 0.01,
}
ABSOLUTE_TOLERANCE = {
    "setup_ns": 0.05,
    "hold_ns": 0.05,
    "max_capacitance_violations": 0,
    "max_transition_violations": 0,
}
DEF_UNIT_UM = {"ng45": 1.0, "asap7": 0.25}
PHYSICAL_CLASSES = ("WELLTAP", "SPACER")


def load(path):
    with open(path, "r", encoding="utf-8") as handle:
        return json.load(handle)


def openroad(score):
    return (
        score["openroad"].get("result")
        if score["openroad"]["status"] == "verified"
        else None
    )


def worst_slack(result, clock, mode):
    return result["timing"][clock]["slack"]["%s-worst_slack" % mode]


def measured(score):
    """Flatten one score into the metrics Table 3 reports."""
    layout = score["layout"]
    unit = DEF_UNIT_UM[score["node"]]
    values = {}
    wiring = layout["wiring"]
    values["routed_wirelength_mm"] = dict(
        value=wiring["signal_wire_um_total"] * unit / 1000.0,
        def_unit_value_mm=wiring["signal_wire_um_total"] / 1000.0,
        def_unit_um=unit,
    )
    area = layout["area"]
    if area["status"] == "verified":
        physical = sum(
            value
            for name, value in area["instance_area_um2_by_class"].items()
            if any(tag in name for tag in PHYSICAL_CLASSES)
        )
        values["area_um2"] = dict(
            value=area["instance_area_um2"] - physical,
            includes_tap_and_filler_cells=area["instance_area_um2"],
        )
    else:
        values["area_um2"] = {"status": "unverified", "reason": area["reason"]}
    result = openroad(score)
    if result is None:
        reason = score["openroad"]["reason"]
        for name in (
            "setup_ns",
            "hold_ns",
            "power_mw",
            "max_capacitance_violations",
            "max_transition_violations",
        ):
            values[name] = {"status": "unverified", "reason": reason}
        return values
    slack = {}
    for mode in ("setup", "hold"):
        for clock in ("ideal", "propagated"):
            stage = result["timing"].get(clock)
            slack["%s_%s_ns" % (mode, clock)] = (
                None
                if stage["status"] != "verified"
                else stage["slack"]["%s-worst_slack" % mode]
            )
        values["%s_ns" % mode] = dict(
            value=slack["%s_propagated_ns" % mode],
            ideal_clock_value=slack["%s_ideal_ns" % mode],
            wns=result["timing"]["propagated"]["slack"]["%s-wns" % mode]
            if result["timing"]["propagated"]["status"] == "verified"
            else None,
        )
    power = result["power"]
    if power["status"] == "verified":
        total = re.search(
            r'"Total"\s*:\s*\{[^}]*"total"\s*:\s*([0-9.e+-]+)', power["report"]
        )
        values["power_mw"] = dict(
            value=float(total.group(1)) * 1000.0, input_activity=power["input_activity"]
        )
    else:
        values["power_mw"] = {"status": "unverified", "reason": power["reason"]}
    for name, rule in (
        ("max_capacitance_violations", "max_capacitance"),
        ("max_transition_violations", "max_transition"),
    ):
        check = result["electrical"].get(rule, {})
        if check.get("status") == "verified":
            values[name] = dict(value=check["violators"])
        else:
            values[name] = {"status": "unverified", "reason": check.get("reason")}
    return values


def judge(name, paper, mine):
    if "value" not in mine:
        return "unverified"
    if paper is None:
        return "no paper value"
    if name in RELATIVE_TOLERANCE:
        gap = abs(mine["value"] - paper) / max(abs(paper), 1e-9)
        return "consistent" if gap <= RELATIVE_TOLERANCE[name] else "differs"
    gap = abs(mine["value"] - paper)
    return "consistent" if gap <= ABSOLUTE_TOLERANCE[name] else "differs"


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("layouts", nargs="+")
    parser.add_argument("--table3", required=True)
    parser.add_argument("--scores", required=True)
    parser.add_argument("--out")
    args = parser.parse_args()
    table = load(args.table3)
    paper_rows = {}
    for node in table["nodes"]:
        for row in node["designs"]:
            paper_rows["%s-%s" % (node["id"], row["design"])] = dict(
                row["ours"],
                clock_period_ns=row["t_clk_ns"],
                macros=row["macros"],
                openroad_baseline=row["openroad"],
            )
    output = {
        "schema_version": 1,
        "relative_tolerances": RELATIVE_TOLERANCE,
        "absolute_tolerances": ABSOLUTE_TOLERANCE,
        "layouts": {},
    }
    for layout_id in args.layouts:
        for source, slug in (
            ("release", layout_id),
            ("baseline", "baseline-" + layout_id),
        ):
            path = os.path.join(args.scores, slug + ".json")
            if not os.path.exists(path):
                continue
            score = load(path)
            mine = measured(score)
            if source == "release":
                paper, row_name = paper_rows[layout_id], "ours"
            else:
                paper, row_name = paper_rows[layout_id]["openroad_baseline"], "openroad"
            names = {
                "routed_wirelength_mm": "rwl_mm",
                "area_um2": "area_um2",
                "power_mw": "power_mw",
                "setup_ns": "setup_ns",
                "hold_ns": "hold_ns",
                "max_capacitance_violations": "max_cap",
                "max_transition_violations": "max_tran",
            }
            metrics = {}
            for name, column in names.items():
                entry = dict(
                    mine[name], verdict=judge(name, paper.get(column), mine[name])
                )
                if paper.get(column) is not None:
                    entry["table3"] = paper[column]
                metrics[name] = entry
            metrics["clock_period_ns"] = {
                "table3": paper_rows[layout_id]["clock_period_ns"]
            }
            gates = {
                "placement_violations": score["layout"]["grid"],
                "def_verilog_agreement": score["layout"]["netlist_agreement"],
                "drc": score["klayout"],
                "ariadne_check": {
                    name: gate["status"]
                    for name, gate in score.get("ariadne_check", {})
                    .get("gates", {})
                    .items()
                },
            }
            if openroad(score):
                gates["placement_violations"] = openroad(score)["placement"]
            output["layouts"][slug] = {
                "source": source,
                "table3_row": row_name,
                "metrics": metrics,
                "gates": gates,
            }
    text = json.dumps(output, indent=1, sort_keys=True) + "\n"
    if args.out:
        with open(args.out, "w", encoding="utf-8") as handle:
            handle.write(text)
    for slug, entry in output["layouts"].items():
        print(slug, "(Table 3 row: %s)" % entry["table3_row"])
        for name, metric in entry["metrics"].items():
            if "table3" in metric and "value" in metric:
                print(
                    "  %-28s table %-9s measured %-12s %s"
                    % (
                        name,
                        metric["table3"],
                        round(metric["value"], 4),
                        metric["verdict"],
                    )
                )
            elif "status" in metric:
                print("  %-28s unverified: %s" % (name, metric["reason"]))
    return 0


if __name__ == "__main__":
    sys.exit(main())
