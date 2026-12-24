#!/usr/bin/env python3
"""Put the measured scores next to the paper's Table 3 values.

  compare.py --table3 table3.json --scores DIR [--out comparison.json] LAYOUT_ID...

Reads only JSON produced by score.py and the transcribed table, so it runs
on the host. Each metric gets one of three verdicts:

  consistent  the measurement agrees with the paper within the stated tolerance
  differs     both numbers exist and fall outside it
  unverified  the measurement could not be made; the reason is carried over

The tolerances are printed with the results so a reader can re-judge them.

A layout's wirelength is reported in the microns the DEF declares. The factor
that turns a declared micron into a real one is derived per layout from the
DEF's site against the platform's stock site (def_unit); a DEF whose site is
not a whole number of stock sites leaves the wirelength unverified. A wire
the text scanner could not read (layout_stats.py) is unverified with its
reason, before any unit is derived.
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
SITE_RATIO_TOLERANCE = 1e-6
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


class Refused(Exception):
    """The DEF unit cannot be derived; the message says why."""


def def_unit(sites):
    """Real microns in one micron the DEF declares, from its rows and the platform's sites.

    A layout written in the platform's own units has rows one stock site wide
    and high, and the factor is 1. One whose site spans n stock sites in both
    directions declares every length n times too large, and the factor is 1/n.
    Any other shape comes back `unverified` with the reason, never a guess.
    """
    try:
        return derive_unit(sites or {})
    except Refused as refused:
        return {"status": "unverified", "reason": str(refused)}


def derive_unit(sites):
    in_def, library = sites.get("def", {}), sites.get("library", {})
    if in_def.get("status") != "verified":
        raise Refused(
            in_def.get("reason")
            or "the score does not record the DEF's site; score the layout again"
        )
    if library.get("status") != "verified":
        raise Refused(
            "the platform's site sizes are unknown: %s" % library.get("reason")
        )
    pitches = in_def["row_pitch_um"]
    if len(pitches) != 1:
        raise Refused(
            "the rows sit at %d pitches (%s microns), so the DEF site has no one height"
            % (len(pitches), ", ".join("%g" % p for p in pitches))
        )
    pitch = pitches[0]
    ratios, sizes = {}, {}
    for name, entry in sorted(in_def["by_name"].items()):
        stock = library["um"].get(name)
        if stock is None:
            raise Refused("the platform LEF does not define site %s" % name)
        steps = entry["step_um"]
        if len(steps) != 1:
            raise Refused(
                "the rows on site %s have %d steps, not one" % (name, len(steps))
            )
        wide, high = steps[0] / stock[0], pitch / stock[1]
        if abs(wide - high) > SITE_RATIO_TOLERANCE * max(wide, high):
            raise Refused(
                "the DEF site %s is %.4g stock sites wide and %.4g high: not one scale"
                % (name, wide, high)
            )
        ratio = round(wide)
        if ratio < 1 or abs(wide - ratio) > SITE_RATIO_TOLERANCE * max(1, ratio):
            raise Refused(
                "the DEF site %s is %.4g stock sites wide and high: not a whole multiple"
                % (name, wide)
            )
        ratios[name] = ratio
        sizes[name] = {"def_um": [steps[0], pitch], "stock_um": list(stock)}
    if len(set(ratios.values())) != 1:
        raise Refused(
            "the DEF sites are different multiples of the stock site: %s"
            % ", ".join("%s %d" % (name, n) for name, n in sorted(ratios.items()))
        )
    ratio = next(iter(ratios.values()))
    return {
        "status": "derived",
        "def_unit_um": 1.0 / ratio,
        "site_ratio": ratio,
        "sites": sizes,
    }


def headline_label(clock):
    """The constraints the headline session read, as the record states them.

    Records written before `headline` list every file they read under
    `rewritten`. A record with no clock block read the flow's own file.
    """
    label = clock.get("headline")
    if label is None:
        written = clock.get("rewritten") or {}
        label = "table3-period" if "table3-period" in written else "as-written"
    return "as the flow wrote them" if label == "as-written" else label


def measured(score):
    """Flatten one score into the metrics Table 3 reports."""
    layout = score["layout"]
    values = {}
    wiring = layout["wiring"]
    wire = wiring.get("signal_wire")
    if wire is not None:
        values["routed_wirelength_mm"] = {
            "status": "unverified",
            "reason": wire["reason"],
        }
    else:
        declared_mm = wiring["signal_wire_um_total"] / 1000.0
        unit = def_unit(layout.get("sites"))
        if unit["status"] == "derived":
            values["routed_wirelength_mm"] = dict(
                unit,
                value=declared_mm * unit["def_unit_um"],
                as_declared_mm=declared_mm,
            )
        else:
            values["routed_wirelength_mm"] = dict(unit, as_declared_mm=declared_mm)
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
    timing = result["timing"]
    if timing.get("status", "verified") != "verified":
        # The tool ran but timed nothing: the constraints failed, or
        # there is no path it can time.
        for name in (
            "setup_ns",
            "hold_ns",
            "power_mw",
            "max_capacitance_violations",
            "max_transition_violations",
        ):
            values[name] = {"status": "unverified", "reason": timing["reason"]}
        return values
    # A layout the paper timed at another period was scored under two files.
    # The one that keeps the flow's stated delays can state an input delay
    # longer than the period, which no flow runs with; the one that scales
    # them with the period is judged, and the other is kept alongside.
    variants = score["openroad"].get("variants") or {}
    scaled = variants.get("table3-scaled")
    clock = score["openroad"].get("clock") or {}
    if scaled and scaled.get("status") == "verified":
        chosen, timing = "table3-scaled", scaled["timing"]
    else:
        chosen = headline_label(clock)

    def worst(under, mode, clock_mode):
        stage = under.get(clock_mode) or {}
        if stage.get("status") != "verified":
            return None
        return stage["slack"]["%s-worst_slack" % mode]

    for mode in ("setup", "hold"):
        propagated = timing.get("propagated") or {}
        slack = worst(timing, mode, "propagated")
        values["%s_ns" % mode] = dict(
            value=slack,
            ideal_clock_value=worst(timing, mode, "ideal"),
            wns=propagated["slack"]["%s-wns" % mode]
            if propagated.get("status") == "verified"
            else None,
            constraints=chosen,
        )
        if slack is None:
            values["%s_ns" % mode].update(
                status="unverified", reason=propagated.get("reason")
            )
        # Table 3's period was wanted and the flow's file could not be
        # rewritten: the slack is not the retimed one.
        if "retarget" in clock:
            values["%s_ns" % mode]["retarget_refused"] = clock["retarget"]["reason"]
    # The periods the tool held, and the slack under the other file.
    clocks = (timing.get("ideal") or {}).get("clocks") or []
    periods = sorted(
        {clock["period_ns"] for clock in clocks if clock.get("period_ns") is not None}
    )
    others = dict(variants)
    if chosen == "table3-scaled":
        others.pop("table3-scaled")
        others["table3-period"] = {"status": "verified", "timing": result["timing"]}
    other = {}
    for label, extra in sorted(others.items()):
        if extra.get("status") != "verified":
            other[label] = {"status": "unverified", "reason": extra.get("reason")}
            continue
        other[label] = dict(
            {"status": "verified"},
            **{
                "%s_%s_ns" % (mode, clock_mode): worst(
                    extra["timing"], mode, clock_mode
                )
                for mode in ("setup", "hold")
                for clock_mode in ("ideal", "propagated")
            },
        )
    for name in ("setup_ns", "hold_ns"):
        if periods:
            values[name]["clock_periods_ns"] = periods
        if other:
            values[name]["other_constraints"] = other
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
    if mine.get("value") is None:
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
            if "clock_periods_ns" in mine["setup_ns"]:
                metrics["clock_period_ns"]["openroad"] = mine["setup_ns"][
                    "clock_periods_ns"
                ]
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
            if "table3" in metric and metric.get("value") is not None:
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
        clock = entry["metrics"]["clock_period_ns"]
        if "openroad" in clock:
            print(
                "  %-28s table %-9s openroad %s"
                % (
                    "clock_period_ns",
                    clock["table3"],
                    ", ".join("%g" % period for period in clock["openroad"]),
                )
            )
        for label, other in sorted(
            entry["metrics"]["setup_ns"].get("other_constraints", {}).items()
        ):
            print("  %-28s %s" % (label, json.dumps(other, sort_keys=True)))
    return 0


if __name__ == "__main__":
    sys.exit(main())
