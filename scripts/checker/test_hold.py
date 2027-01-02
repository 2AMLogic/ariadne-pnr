"""Check the hold timing reader and the delay-cell models without a PDK or a tool."""

import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import chain
import gf180_counter as gf
import hold

LOG = """\
ARIADNE SLACK hold -0.100000 rst u1/D
ARIADNE SLACK hold -0.200000 rst u2/D
ARIADNE SLACK hold 1.500000 u1/Q q[0]
ARIADNE SLACKS hold 3
ARIADNE SLACK setup 9.000000 u2/Q u1/D
ARIADNE SLACK setup 8.000000 u1/Q q[0]
ARIADNE SLACKS setup 2
"""


def table(name, rows):
    values = ", ".join(f'"{row}"' for row in rows)
    return f'{name}(t) {{ index_1("0.1, 0.3"); index_2("0.01, 0.03, 0.05"); values({values}); }}\n'


def library(function="I"):
    delays = table("cell_rise", ["0.5, 0.4, 0.9", "0.7, 0.6, 1.1"]) + table(
        "cell_fall", ["0.6, 0.8, 0.9", "0.8, 1.0, 1.1"]
    )
    slews = table("rise_transition", ["0.1, 0.2, 0.3", "0.1, 0.2, 0.3"])
    return f"""library(l) {{
cell("dly") {{
pin("I") {{
direction : "input";
capacitance : 0.002;
}}
pin("Z") {{
direction : "output";
function : "{function}";
max_capacitance : 0.05;
timing() {{ {delays}{slews} }}
}}
}}
}}"""


class Timing(unittest.TestCase):
    def test_the_evidence_states_the_slacks_of_every_hold_endpoint(self):
        document = hold.evidence("top", hold.slacks(LOG))
        self.assertEqual(
            document["endpoints"],
            [
                {"endpoint": "q[0]", "startpoint": "u1/Q", "hold_slack_ps": 1500.0, "setup_slack_ps": 8000.0},
                {"endpoint": "u1/D", "startpoint": "rst", "hold_slack_ps": -100.0, "setup_slack_ps": 9000.0},
                {"endpoint": "u2/D", "startpoint": "rst", "hold_slack_ps": -200.0, "setup_slack_ps": None},
            ],
        )
        self.assertEqual((document["design"], document["endpoints_omitted"]), ("top", 0))

    def test_the_summary_names_the_violations_from_the_worst_up(self):
        found = hold.summary(hold.slacks(LOG))
        self.assertEqual((found["hold_wns_ns"], found["hold_tns_ns"]), (-0.2, -0.3))
        self.assertEqual((found["setup_wns_ns"], found["setup_tns_ns"]), (8.0, 0))
        self.assertEqual([entry["endpoint"] for entry in found["hold_violations"]], ["u2/D", "u1/D"])

    def test_a_cut_log_is_refused(self):
        for cut, message in (
            (LOG.replace("ARIADNE SLACKS hold 3\n", ""), "missing hold"),
            (LOG.replace("ARIADNE SLACK setup 8.000000 u1/Q q[0]\n", ""), "missing setup"),
            (LOG.replace("u2/D", "u1/D"), "repeats a hold"),
            ("ARIADNE SLACKS hold 0\nARIADNE SLACKS setup 0\n", "no hold endpoint"),
        ):
            with self.subTest(message), self.assertRaisesRegex(SystemExit, message):
                hold.slacks(cut)


class DelayCells(unittest.TestCase):
    def test_the_bounds_are_the_extremes_over_both_edges_inside_the_ranges(self):
        # The rising delay dips to 0.4 ns at the middle load of the table.
        found = hold.delay_cell(library(), "dly", [0.1, 0.2], [0.02, 0.04])
        self.assertEqual(found, {"cell": "dly", "min_delay_ps": 400.0, "max_delay_ps": 950.0})
        self.assertEqual(hold.delay_cell(library(), "dly", [0.3, 0.3], [0.01, 0.01])["max_delay_ps"], 800.0)

    def test_an_inverting_cell_and_a_range_outside_the_table_are_refused(self):
        with self.assertRaisesRegex(SystemExit, "non-inverting"):
            hold.delay_cell(library("(!I)"), "dly", [0.1, 0.2], [0.01, 0.02])
        with self.assertRaisesRegex(SystemExit, "outside the table"):
            hold.delay_cell(library(), "dly", [0.05, 0.2], [0.01, 0.02])


class Stage(unittest.TestCase):
    def test_the_stage_is_opt_in_and_keeps_the_other_names(self):
        plain = chain.sequence({"route": {}})
        self.assertEqual(plain, chain.STAGES)
        self.assertEqual(chain.sequence({}), chain.PRE_ROUTE)
        repaired = chain.sequence({"route": {}, "hold": {}})
        self.assertEqual([stage for stage in repaired if stage != chain.HOLD], list(plain))
        self.assertEqual(repaired[repaired.index("cts") + 1], chain.HOLD)
        self.assertEqual(chain.def_name(chain.HOLD), "5-hold.def")
        self.assertEqual(chain.def_name("fill"), "6-fill.def")

    def test_the_repair_is_timed_under_the_constraints_of_the_checker(self):
        extra = gf.hold_settings("counter")
        checker = json.loads((gf.HERE / "designs/counter" / gf.SETTINGS).read_text())["checker"]
        sta = gf.checker_request("counter", checker)["metrics"]["sta"]
        with tempfile.TemporaryDirectory() as tmp:
            run = Path(tmp)
            with patch.object(hold.driver, "measured_openroad", return_value=({}, LOG)) as timed:
                hold.measure("t", run, run, ("a", "b"), "5-cts.def", extra["hold"]["constraints"], {},
                             rc="rc", rc_environment=extra["hold"]["layer_rc_environment"])
                env = timed.call_args.kwargs["extra_env"]
                hold.measure("t", run, run, ("a", "b"), "5-cts.def", sta, {}, spef=run / "x.spef")
                routed = timed.call_args.kwargs["extra_env"]
        for key, name in (("PERIOD", "clock_period_ns"), ("INPUT_DELAY", "input_delay_ns"),
                          ("OUTPUT_DELAY", "output_delay_ns"), ("CLOCK_PORT", "clock_port")):
            self.assertEqual(env[f"OPENROAD_CHECKER_{key}"], str(sta[name]))
            self.assertEqual(routed[f"OPENROAD_CHECKER_{key}"], str(sta[name]))
        self.assertEqual(env["OPENROAD_CHECKER_RC_ENV"], "METAL_OPTION 5LM_1TM CORNER TC")
        self.assertNotIn("OPENROAD_CHECKER_SPEF", env)
        self.assertNotIn("OPENROAD_CHECKER_RC", routed)


if __name__ == "__main__":
    unittest.main()
