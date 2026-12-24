"""Tests for constraints.py: rewriting a flow constraints file for a period.

python3 -m unittest discover -s scripts/agentic-eda -p 'test_*.py'
"""

import json
import os
import unittest

import constraints
import score

LITERAL = """\
create_clock [get_ports clk_i] -name CLK -period 3.4 -waveform {0 1.7}
create_clock -name vclk -period 3.4
set_clock_latency 0.3825 [get_clocks {CLK}]
set_input_delay -clock vclk -max 1.275 [get_ports reset_i]
set_input_delay -clock vclk -min 0.425 [get_ports reset_i]
set_input_delay -clock vclk -max 1.275 [get_ports {cce_inst_boot_rom_data_i[95]}]
# create_clock -period 9 -waveform {0 4.5} in a comment stays
set_input_delay -clock vclk [expr $clk_period * 0.2] -max [all_inputs]
"""

WAVEFORM_FIRST = """\
create_clock -name CLK -waveform {0 0.9} -period 1.8 [get_ports clk_i]
create_clock -waveform {0 0.9} -period 1.8 -name vclk
set_clock_latency 0.27 [get_clocks {CLK}]
"""

VARIABLE = """\
set clk_name CLK
set clk_period 6.0
set clk_io_pct 0.2
set min_arrival [expr $clk_period * $clk_io_pct]
create_clock -name $clk_name -period $clk_period $clk_port
create_clock -name vclk_$clk_name -period $clk_period
set_clock_latency 0.605 [get_clocks $clk_name]
set_input_delay -clock $clk_io_name -max 3.42 [get_ports reset_i]
set_input_delay -clock $clk_io_name -min $min_arrival [get_ports reset_i]
"""

VARIABLE_WAVEFORM = """\
set clk_name CLK
set clk_period 6.0
create_clock -waveform {0 3.0} -name $clk_name -period $clk_period $clk_port
create_clock -name vclk -period $clk_period -waveform {0 3.0}
"""

DERIVED = """\
set clk_period 3.0
create_clock -name $clk_name -period $clk_period $clk_port
set_clock_latency 0.535 [get_clocks $clk_name]
set_input_delay [expr $clk_period * $clk_io_pct] -clock $clk_io_name $non_clock_inputs
set_max_delay [expr { $clk_period * 0.8 }] -from $x -to $y
"""

SOURCED = """\
current_design swerv_wrapper
set clk_period 1600
set in2reg_max [expr { $clk_period * 0.8 }]
source $::env(PLATFORM_DIR)/constraints.sdc
"""


class ClockPeriodTest(unittest.TestCase):
    def test_reads_a_literal_period(self):
        self.assertEqual(constraints.clock_period(LITERAL), 3.4)

    def test_reads_a_variable_period(self):
        self.assertEqual(constraints.clock_period(VARIABLE), 6.0)

    def test_no_period(self):
        self.assertIsNone(constraints.clock_period("set_input_delay 1 [all_inputs]\n"))


class RetargetTest(unittest.TestCase):
    def test_period_alone_keeps_the_stated_delays(self):
        files, old, ratio = constraints.retarget(LITERAL, 0.8)
        text = files["period"]["text"]
        self.assertEqual((old, ratio), (3.4, 0.8 / 3.4))
        self.assertIn(
            "create_clock [get_ports clk_i] -name CLK -period 0.8 -waveform {0 0.4}",
            text,
        )
        self.assertIn("create_clock -name vclk -period 0.8", text)
        self.assertIn("set_clock_latency 0.3825 [get_clocks {CLK}]", text)
        self.assertIn(
            "set_input_delay -clock vclk -max 1.275 [get_ports reset_i]", text
        )
        self.assertIn(
            "# create_clock -period 9 -waveform {0 4.5} in a comment stays", text
        )
        self.assertIn(
            "set_input_delay -clock vclk [expr $clk_period * 0.2] -max [all_inputs]",
            text,
        )
        self.assertEqual(
            files["period"]["changes"],
            {"create_clock": 2, "clk_period": 0, "delays": 0},
        )

    def test_scaled_multiplies_the_stated_delays_by_the_ratio(self):
        files, _, _ = constraints.retarget(LITERAL, 0.8)
        scaled = files["scaled"]["text"]
        self.assertIn(
            "set_input_delay -clock vclk -max 0.3 [get_ports reset_i]", scaled
        )
        self.assertIn(
            "set_input_delay -clock vclk -min 0.1 [get_ports reset_i]", scaled
        )
        self.assertIn(
            "set_input_delay -clock vclk -max 0.3 [get_ports {cce_inst_boot_rom_data_i[95]}]",
            scaled,
        )
        self.assertIn("boot_rom_data_i[95]", scaled)
        self.assertIn("] -max [all_inputs]", scaled)
        self.assertEqual(files["scaled"]["changes"]["delays"], 4)

    def test_a_variable_period_and_the_file_that_derives_its_delays(self):
        files, old, _ = constraints.retarget(VARIABLE, 2.0)
        self.assertEqual(old, 6.0)
        text = files["period"]["text"]
        self.assertIn("set clk_period 2\n", text)
        self.assertIn(
            "create_clock -name $clk_name -period $clk_period $clk_port", text
        )
        self.assertEqual(
            files["period"]["changes"],
            {"create_clock": 0, "clk_period": 1, "delays": 0},
        )
        self.assertIn(
            "set_input_delay -clock $clk_io_name -max 1.14 [get_ports reset_i]",
            files["scaled"]["text"],
        )

        files, _, _ = constraints.retarget(DERIVED, 4.0)
        # The latency is a number, so the scaled file differs; the delays that
        # derive from the period are the same text in both.
        self.assertEqual(list(files), ["period", "scaled"])
        self.assertIn(
            "set_clock_latency 0.535 [get_clocks $clk_name]", files["period"]["text"]
        )
        self.assertIn(
            "set_clock_latency 0.7133333333 [get_clocks $clk_name]",
            files["scaled"]["text"],
        )
        self.assertIn(
            "set_input_delay [expr $clk_period * $clk_io_pct] -clock $clk_io_name $non_clock_inputs",
            files["scaled"]["text"],
        )

    def test_same_period_leaves_one_file_unchanged(self):
        files, _, ratio = constraints.retarget(LITERAL, 3.4)
        self.assertEqual(ratio, 1.0)
        self.assertEqual(list(files), ["period"])
        self.assertEqual(files["period"]["text"], LITERAL)

    def test_a_waveform_is_rewritten_wherever_it_sits_on_the_line(self):
        files, old, _ = constraints.retarget(WAVEFORM_FIRST, 2.6)
        self.assertEqual(old, 1.8)
        self.assertEqual(
            files["period"]["text"],
            "create_clock -name CLK -waveform {0 1.3} -period 2.6 [get_ports clk_i]\n"
            "create_clock -waveform {0 1.3} -period 2.6 -name vclk\n"
            "set_clock_latency 0.27 [get_clocks {CLK}]\n",
        )
        self.assertEqual(
            files["period"]["changes"],
            {"create_clock": 2, "clk_period": 0, "delays": 0},
        )
        scaled = files["scaled"]["text"]
        self.assertIn(
            "create_clock -name CLK -waveform {0 1.3} -period 2.6 [get_ports clk_i]",
            scaled,
        )
        self.assertIn("create_clock -waveform {0 1.3} -period 2.6 -name vclk", scaled)
        self.assertIn("set_clock_latency 0.39 [get_clocks {CLK}]", scaled)

    def test_a_variable_clock_s_waveform_is_rewritten_wherever_it_sits(self):
        files, old, _ = constraints.retarget(VARIABLE_WAVEFORM, 2.0)
        self.assertEqual(old, 6.0)
        self.assertEqual(list(files), ["period"])
        self.assertEqual(
            files["period"]["text"],
            "set clk_name CLK\n"
            "set clk_period 2\n"
            "create_clock -waveform {0 1} -name $clk_name -period $clk_period $clk_port\n"
            "create_clock -name vclk -period $clk_period -waveform {0 1}\n",
        )
        self.assertEqual(
            files["period"]["changes"],
            {"create_clock": 0, "clk_period": 1, "delays": 0},
        )

    def test_a_waveform_written_in_terms_of_clk_period_follows_the_variable(self):
        text = (
            "set clk_period 6.0\n"
            "create_clock -name a -period $clk_period -waveform [list 0 [expr $clk_period / 2]]\n"
            "create_clock -waveform [list 0 [expr {$clk_period * 0.4}]] -name b -period $clk_period\n"
        )
        files, _, _ = constraints.retarget(text, 2.0)
        self.assertEqual(
            files["period"]["text"],
            "set clk_period 2\n"
            "create_clock -name a -period $clk_period -waveform [list 0 [expr $clk_period / 2]]\n"
            "create_clock -waveform [list 0 [expr {$clk_period * 0.4}]] -name b -period $clk_period\n",
        )

    def assertRefused(self, text, *words):
        with self.assertRaises(constraints.Refused) as caught:
            constraints.retarget(text, 2.0)
        for word in words:
            self.assertIn(word, str(caught.exception))

    def test_refuses_what_it_does_not_understand(self):
        self.assertRefused("create_clock -period $p clk\n", "no clock period")
        self.assertRefused(
            "create_clock -name c -period 4 clk\nset clk_period 9\n", "twice"
        )
        self.assertRefused(
            "create_clock -period 4 -waveform {0 1} clk\n", "half the period"
        )
        self.assertRefused(
            "create_clock -waveform {0 0.8} -period 1.8 clk\n", "half the period"
        )
        self.assertRefused(
            "set clk_period 6\ncreate_clock -period $clk_period -waveform {0 2} clk\n",
            "half the period",
        )
        self.assertRefused(
            "create_clock -waveform {0 0.9 1.8 2.7} -period 3.6 clk\n",
            "no accepted form",
        )
        self.assertRefused(
            "set clk_period 6\ncreate_clock -period $clk_period -waveform [list 0 3] clk\n",
            "no accepted form",
        )
        self.assertRefused(
            "set clk_period 6\ncreate_clock -waveform [list 0 3] -period $clk_period clk\n",
            "no accepted form",
        )
        self.assertRefused(
            "create_clock -period 1.8 clk # -waveform {0 0.9}\n", "no accepted form"
        )
        self.assertRefused(
            "create_clock -name a -period 4 p1\n"
            "create_clock -period $clk_period -waveform {0 1} p2\n",
            "no clk_period",
        )
        self.assertRefused(LITERAL + "set clk_period 9\n", "twice")
        self.assertRefused(
            VARIABLE + "create_clock -name late -period 5 clk\n", "twice"
        )
        self.assertRefused(
            "set clk_period 6\ncreate_clock -period $other clk\n", "accepted form"
        )
        self.assertRefused("set_input_delay 1 [all_inputs]\n", "no clock period")


class InlinePlatformTest(unittest.TestCase):
    def test_lists_the_platform_files_once_each(self):
        self.assertEqual(
            constraints.sourced_platform_files(SOURCED), ["constraints.sdc"]
        )
        twice = (
            SOURCED
            + "source $::env(PLATFORM_DIR)/constraints.sdc\nsource $::env(PLATFORM_DIR)/other.sdc \n"
        )
        self.assertEqual(
            constraints.sourced_platform_files(twice), ["constraints.sdc", "other.sdc"]
        )
        self.assertEqual(constraints.sourced_platform_files(LITERAL), [])

    def test_inlines_the_sourced_file(self):
        text, used = constraints.inline_platform(
            SOURCED, {"constraints.sdc": "create_clock -period $clk_period clk\n"}
        )
        self.assertEqual(used, ["constraints.sdc"])
        self.assertNotIn("source $::env", text)
        self.assertIn(
            "# inlined from the platform file constraints.sdc\ncreate_clock -period $clk_period clk\n",
            text,
        )

    def test_refuses_a_file_it_was_not_given(self):
        with self.assertRaises(constraints.Refused):
            constraints.inline_platform(SOURCED, {})
        self.assertEqual(constraints.inline_platform(LITERAL, {}), (LITERAL, []))


class Table3ClockTest(unittest.TestCase):
    def test_the_periods_score_py_timed_at_are_table_3(self):
        path = os.path.join(
            os.path.dirname(os.path.abspath(__file__)),
            "..",
            "..",
            "docs",
            "evaluations",
            "agentic-eda",
            "table3.json",
        )
        with open(path, encoding="utf-8") as handle:
            table = json.load(handle)
        expected = {}
        for node in table["nodes"]:
            for row in node["designs"]:
                expected["%s-%s" % (node["id"], row["design"])] = row["t_clk_ns"]
        self.assertEqual(score.TABLE3_CLOCK_NS, expected)


if __name__ == "__main__":
    unittest.main()
