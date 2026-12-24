"""Tests for compare.py: the DEF-unit derivation and the flattening of a score.

python3 -m unittest discover -s scripts/agentic-eda -p 'test_*.py'
"""

import contextlib
import io
import json
import os
import sys
import tempfile
import unittest

import compare


def sites(
    site="asap7sc7p5t",
    stock_site=None,
    step=0.216,
    pitch=(1.08,),
    stock=(0.054, 0.27),
    **overrides,
):
    """The `layout.sites` entry of a score, as layout_stats.py writes it."""
    steps = list(step) if isinstance(step, (list, tuple)) else [step]
    entry = {
        "def": {
            "status": "verified",
            "by_name": {site: {"rows": 566, "step_um": steps}},
            "row_pitch_um": list(pitch),
        },
        "library": {"status": "verified", "um": {stock_site or site: list(stock)}},
    }
    entry.update(overrides)
    return entry


class DefUnitTest(unittest.TestCase):
    def assertRefused(self, entry, *words):
        unit = compare.def_unit(entry)
        self.assertEqual(unit["status"], "unverified", unit)
        self.assertNotIn("def_unit_um", unit)
        for word in words:
            self.assertIn(word, unit["reason"])
        return unit

    def test_a_layout_written_in_the_platforms_units_keeps_its_microns(self):
        unit = compare.def_unit(
            sites(
                site="FreePDK45_38x28_10R_NP_162NW_34O",
                step=0.19,
                pitch=(1.4,),
                stock=(0.19, 1.4),
            )
        )
        self.assertEqual(unit["status"], "derived")
        self.assertEqual(unit["def_unit_um"], 1.0)
        self.assertEqual(unit["site_ratio"], 1)

    def test_a_site_four_stock_sites_wide_and_high_is_a_quarter_micron(self):
        unit = compare.def_unit(sites())
        self.assertEqual(unit["status"], "derived")
        self.assertEqual(unit["def_unit_um"], 0.25)
        self.assertEqual(unit["site_ratio"], 4)
        self.assertEqual(
            unit["sites"],
            {"asap7sc7p5t": {"def_um": [0.216, 1.08], "stock_um": [0.054, 0.27]}},
        )

    def test_rounding_in_the_written_sizes_is_tolerated(self):
        unit = compare.def_unit(sites(step=0.2160000001, pitch=(1.0799999999,)))
        self.assertEqual(unit["status"], "derived")
        self.assertEqual(unit["def_unit_um"], 0.25)

    def test_a_site_stretched_in_one_direction_only_is_refused(self):
        self.assertRefused(sites(pitch=(0.54,)), "4", "2", "wide", "high")

    def test_a_site_that_is_not_a_whole_multiple_is_refused(self):
        self.assertRefused(sites(step=0.2376, pitch=(1.188,)), "4.4", "whole")

    def test_a_site_smaller_than_the_stock_site_is_refused(self):
        self.assertRefused(sites(step=0.027, pitch=(0.135,)), "0.5", "whole")

    def test_a_score_that_records_no_site_is_refused(self):
        self.assertRefused(None, "does not record")
        self.assertRefused({}, "does not record")

    def test_a_def_without_rows_is_refused(self):
        self.assertRefused(
            sites(
                **{
                    "def": {
                        "status": "unverified",
                        "reason": "the DEF declares no rows",
                    }
                }
            ),
            "no rows",
        )

    def test_unknown_platform_sites_are_refused_with_their_reason(self):
        entry = sites(
            library={
                "status": "unverified",
                "reason": "no LEF library supplied: the platform's site sizes are unknown",
            }
        )
        self.assertRefused(entry, "no LEF library supplied")

    def test_a_site_the_platform_does_not_define_is_refused(self):
        self.assertRefused(
            sites(site="asap7sc7p5t_R", stock_site="asap7sc7p5t"), "asap7sc7p5t_R"
        )

    def test_rows_at_more_than_one_pitch_are_refused(self):
        self.assertRefused(sites(pitch=(1.08, 2.16)), "2 pitches")

    def test_rows_with_more_than_one_step_on_a_site_are_refused(self):
        self.assertRefused(sites(step=(0.216, 0.432)), "2 steps")

    def test_sites_in_the_same_multiple_are_derived(self):
        entry = sites()
        entry["def"]["by_name"]["asap7sc7p5t_R"] = {"rows": 12, "step_um": [0.216]}
        entry["library"]["um"]["asap7sc7p5t_R"] = [0.054, 0.27]
        unit = compare.def_unit(entry)
        self.assertEqual((unit["status"], unit["def_unit_um"]), ("derived", 0.25))
        self.assertEqual(sorted(unit["sites"]), ["asap7sc7p5t", "asap7sc7p5t_R"])

    def test_sites_in_different_multiples_are_refused(self):
        entry = sites()
        entry["def"]["by_name"]["asap7sc7p5t_R"] = {"rows": 12, "step_um": [0.108]}
        entry["library"]["um"]["asap7sc7p5t_R"] = [0.054, 0.54]
        self.assertRefused(entry, "asap7sc7p5t_R", "2", "4")


def score(entry=None, electrical=None):
    """A score with the fields measured() reads; `entry` is layout.sites."""
    layout = {
        "wiring": {"signal_wire_um_total": 1438184.048},
        "area": {
            "status": "unverified",
            "reason": "cell area needs the LEF of fakeram7_512x64",
        },
        "grid": {"status": "verified"},
        "netlist_agreement": {"status": "verified"},
    }
    if entry is not None:
        layout["sites"] = entry
    result = {
        "status": "unverified",
        "reason": "the pinned platform cannot supply fakeram7_512x64",
    }
    if electrical is not None:
        slack = {
            "setup-worst_slack": 0.816,
            "hold-worst_slack": 0.042,
            "setup-wns": 0.0,
            "hold-wns": 0.0,
        }
        stage = {"status": "verified", "slack": slack}
        result = {
            "status": "verified",
            "result": {
                "timing": {"ideal": stage, "propagated": stage},
                "power": {"status": "unverified", "reason": "report_power failed"},
                "electrical": electrical,
            },
        }
    return {"node": "asap7", "layout": layout, "openroad": result}


def unread_score(reason):
    """A score whose layout routed its nets but whose wire the scanner did not read."""
    unread = score()
    del unread["layout"]["wiring"]["signal_wire_um_total"]
    unread["layout"]["wiring"]["signal_wire"] = {
        "status": "unverified",
        "reason": reason,
    }
    return unread


def compare_main(table, scores):
    """Run compare.main() on `scores`, each slug with its score: the exit
    status, the printed text and the comparison it wrote."""
    with tempfile.TemporaryDirectory() as directory:
        table_path = os.path.join(directory, "table3.json")
        scores_dir = os.path.join(directory, "scores")
        out = os.path.join(directory, "comparison.json")
        os.makedirs(scores_dir)
        for path, document in [(table_path, table)] + [
            (os.path.join(scores_dir, slug + ".json"), document)
            for slug, document in scores.items()
        ]:
            with open(path, "w", encoding="utf-8") as handle:
                json.dump(document, handle)
        argv, sys.argv = (
            sys.argv,
            [
                "compare.py",
                *scores,
                "--table3",
                table_path,
                "--scores",
                scores_dir,
                "--out",
                out,
            ],
        )
        try:
            with contextlib.redirect_stdout(io.StringIO()) as printed:
                status = compare.main()
        finally:
            sys.argv = argv
        with open(out, encoding="utf-8") as handle:
            comparison = json.load(handle)
    return status, printed.getvalue(), comparison


def unpropagated(mine, reason):
    """A score whose propagated-clock pass failed after the ideal one ran."""
    mine["openroad"]["result"]["timing"]["propagated"] = {
        "status": "unverified",
        "reason": reason,
    }
    return mine


class MeasuredTest(unittest.TestCase):
    def test_wirelength_is_scaled_by_the_derived_unit(self):
        metric = compare.measured(score(sites()))["routed_wirelength_mm"]
        self.assertEqual(metric["status"], "derived")
        self.assertAlmostEqual(metric["as_declared_mm"], 1438.184048)
        self.assertAlmostEqual(metric["value"], 359.546012)

    def test_an_underivable_unit_leaves_the_wirelength_unverified(self):
        metric = compare.measured(score())["routed_wirelength_mm"]
        self.assertEqual(metric["status"], "unverified")
        self.assertNotIn("value", metric)
        self.assertIn("does not record", metric["reason"])
        self.assertAlmostEqual(metric["as_declared_mm"], 1438.184048)
        verdict = compare.judge("routed_wirelength_mm", 359.5, metric)
        self.assertEqual(verdict, "unverified")

    def test_a_check_without_a_limit_stays_unverified(self):
        electrical = {
            rule: {"status": "unverified", "reason": f"no {title} limit is loaded"}
            for rule, title in (
                ("max_transition", "max slew"),
                ("max_capacitance", "max capacitance"),
            )
        }
        values = compare.measured(score(electrical=electrical))
        for name in ("max_transition_violations", "max_capacitance_violations"):
            self.assertEqual(values[name]["status"], "unverified")
            self.assertIn("limit is loaded", values[name]["reason"])
            self.assertEqual(compare.judge(name, 0, values[name]), "unverified")

    def test_timing_that_timed_nothing_is_unverified(self):
        result = {
            "status": "verified",
            "result": {
                "timing": {
                    "status": "unverified",
                    "reason": "timing under the constraints as written failed: OpenROAD timed no setup path",
                }
            },
        }
        values = compare.measured({"layout": score()["layout"], "openroad": result})
        for name in ("setup_ns", "hold_ns", "power_mw", "max_capacitance_violations"):
            self.assertEqual(values[name]["status"], "unverified")
            self.assertIn("timed no setup path", values[name]["reason"])

    def test_a_propagated_pass_that_failed_leaves_the_slack_unverified(self):
        reason = "OpenROAD timed no setup path, so the worst setup slack is infinite"
        values = compare.measured(unpropagated(score(electrical={}), reason))
        for name, slack in (("setup_ns", 0.816), ("hold_ns", 0.042)):
            self.assertEqual(
                values[name],
                {
                    "status": "unverified",
                    "reason": reason,
                    "value": None,
                    "ideal_clock_value": slack,
                    "wns": None,
                    "constraints": "as the flow wrote them",
                },
            )
            self.assertEqual(compare.judge(name, 0.1, values[name]), "unverified")
        self.assertEqual(compare.judge("setup_ns", 0.1, {"value": None}), "unverified")

    def test_the_periods_the_tool_held_and_the_other_constraints(self):
        clocks = [{"name": "CLK", "period_ns": 2.0}, {"name": "vclk", "period_ns": 2.0}]

        def stage(setup, hold):
            return {
                "status": "verified",
                "clocks": clocks,
                "slack": {
                    "setup-worst_slack": setup,
                    "hold-worst_slack": hold,
                    "setup-wns": 0.0,
                    "hold-wns": 0.0,
                },
            }

        mine = score(electrical={})
        mine["openroad"]["result"]["timing"] = {
            "ideal": stage(0.816, 0.042),
            "propagated": stage(0.816, 0.042),
        }
        scaled = {
            "status": "verified",
            "timing": {
                "ideal": stage(0.202, 0.038),
                "propagated": {"status": "unverified", "reason": "clock tree failed"},
            },
        }
        mine["openroad"]["variants"] = {
            "table3-scaled": scaled,
            "table3-other": {"status": "unverified", "reason": "OpenROAD stopped"},
        }
        values = compare.measured(mine)
        # The scaled file is the one judged; the period-only one stays alongside.
        self.assertEqual(values["setup_ns"]["constraints"], "table3-scaled")
        self.assertIsNone(values["setup_ns"]["value"])
        self.assertEqual(values["setup_ns"]["ideal_clock_value"], 0.202)
        self.assertEqual(values["hold_ns"]["clock_periods_ns"], [2.0])
        other = values["hold_ns"]["other_constraints"]
        self.assertEqual(
            other["table3-period"],
            {
                "status": "verified",
                "setup_ideal_ns": 0.816,
                "setup_propagated_ns": 0.816,
                "hold_ideal_ns": 0.042,
                "hold_propagated_ns": 0.042,
            },
        )
        self.assertEqual(
            other["table3-other"],
            {"status": "unverified", "reason": "OpenROAD stopped"},
        )
        # Under one file only, that file's slack is the value.
        mine["openroad"]["variants"] = {}
        mine["openroad"]["clock"] = {"retimed": True, "headline": "table3-period"}
        values = compare.measured(mine)
        self.assertEqual(values["setup_ns"]["constraints"], "table3-period")
        self.assertEqual(values["setup_ns"]["value"], 0.816)
        self.assertNotIn("other_constraints", values["setup_ns"])
        mine["openroad"]["clock"] = {"retimed": False, "headline": "as-written"}
        self.assertEqual(
            compare.measured(mine)["setup_ns"]["constraints"], "as the flow wrote them"
        )

    def test_the_constraints_named_are_the_file_read_not_the_one_wanted(self):
        def labelled(clock):
            mine = score()
            stage = {
                "status": "verified",
                "slack": {
                    "setup-worst_slack": 0.1,
                    "setup-wns": 0.0,
                    "hold-worst_slack": 0.1,
                    "hold-wns": 0.0,
                },
            }
            mine["openroad"] = {
                "status": "verified",
                "result": {
                    "timing": {
                        "status": "verified",
                        "ideal": stage,
                        "propagated": stage,
                    },
                    "power": {"status": "unverified", "reason": "x"},
                    "electrical": {"status": "unverified", "reason": "x"},
                    "area": {"status": "unverified", "reason": "x"},
                },
                "clock": clock,
            }
            return compare.measured(mine)["setup_ns"]

        # --clock file: retimed, yet the flow's own file is what was read.
        entry = labelled({"retimed": True, "headline": "as-written"})
        self.assertEqual(entry["constraints"], "as the flow wrote them")
        self.assertNotIn("retarget_refused", entry)
        # A refused rewrite says so.
        entry = labelled(
            {
                "retimed": True,
                "headline": "as-written",
                "retarget": {"status": "unverified", "reason": "two clocks"},
            }
        )
        self.assertEqual(entry["constraints"], "as the flow wrote them")
        self.assertEqual(entry["retarget_refused"], "two clocks")
        # Records written before `headline` list the files they read.
        for name, label in (
            ("as-written", "as the flow wrote them"),
            ("table3-period", "table3-period"),
        ):
            entry = labelled({"retimed": True, "rewritten": {name: {}}})
            self.assertEqual(entry["constraints"], label)

    def test_violator_counts_are_compared_as_they_are(self):
        electrical = {
            "max_transition": {"status": "verified", "violators": 768},
            "max_capacitance": {"status": "verified", "violators": 144},
        }
        values = compare.measured(score(electrical=electrical))
        transition = values["max_transition_violations"]
        capacitance = values["max_capacitance_violations"]
        self.assertEqual(transition["value"], 768)
        self.assertEqual(capacitance["value"], 144)
        self.assertEqual(
            compare.judge("max_transition_violations", 768, transition), "consistent"
        )
        self.assertEqual(
            compare.judge("max_capacitance_violations", 144, capacitance), "consistent"
        )
        self.assertEqual(
            compare.judge("max_transition_violations", 0, transition), "differs"
        )

    def test_a_wire_length_the_scanner_did_not_read_is_unverified(self):
        reason = "2204 of 3062772 routed points on signal nets did not match the point grammar"
        unread = unread_score(reason)
        unread["layout"]["sites"] = sites()
        metric = compare.measured(unread)["routed_wirelength_mm"]
        self.assertEqual(metric, {"status": "unverified", "reason": reason})
        self.assertEqual(
            compare.judge("routed_wirelength_mm", 906.8, metric), "unverified"
        )


class MainTest(unittest.TestCase):
    def test_a_layout_whose_wire_was_not_read_compares_as_unverified(self):
        reason = "127206 signal nets are routed, yet no routed segment was read"
        table = {
            "nodes": [
                {
                    "id": "asap7",
                    "designs": [
                        {
                            "design": "black_parrot",
                            "ours": {"rwl_mm": 922.2},
                            "openroad": {"rwl_mm": None},
                            "t_clk_ns": 6.0,
                            "macros": 3,
                        }
                    ],
                }
            ]
        }
        unread = dict(unread_score(reason), klayout={"status": "unverified"})
        status, printed, comparison = compare_main(
            table, {"asap7-black_parrot": unread}
        )
        self.assertEqual(status, 0)
        metrics = comparison["layouts"]["asap7-black_parrot"]["metrics"]
        self.assertEqual(
            metrics["routed_wirelength_mm"],
            {
                "status": "unverified",
                "reason": reason,
                "verdict": "unverified",
                "table3": 922.2,
            },
        )
        self.assertIn("unverified: " + reason, printed)

    def test_a_layout_whose_propagated_pass_failed_compares_as_unverified(self):
        reason = "OpenROAD timed no setup path, so the worst setup slack is infinite"
        table = {
            "nodes": [
                {
                    "id": "asap7",
                    "designs": [
                        {
                            "design": "black_parrot",
                            "ours": {"setup_ns": 0.143, "hold_ns": 0.089},
                            "openroad": {"setup_ns": None, "hold_ns": None},
                            "t_clk_ns": 6.0,
                            "macros": 3,
                        }
                    ],
                }
            ]
        }
        mine = unpropagated(score(electrical={}), reason)
        mine["klayout"] = {"status": "unverified"}
        mine["openroad"]["result"]["placement"] = {"status": "verified", "violations": 0}
        status, printed, comparison = compare_main(table, {"asap7-black_parrot": mine})
        self.assertEqual(status, 0)
        metrics = comparison["layouts"]["asap7-black_parrot"]["metrics"]
        for name, paper in (("setup_ns", 0.143), ("hold_ns", 0.089)):
            self.assertEqual(metrics[name]["verdict"], "unverified")
            self.assertEqual(metrics[name]["status"], "unverified")
            self.assertEqual(metrics[name]["reason"], reason)
            self.assertIsNone(metrics[name]["value"])
            self.assertEqual(metrics[name]["table3"], paper)
            self.assertIn("  %-28s unverified: %s" % (name, reason), printed)


if __name__ == "__main__":
    unittest.main()
