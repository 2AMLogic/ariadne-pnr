"""Tests for report_rows.tcl on text the pinned OpenROAD wrote.

The files under fixtures/check_types are what `report_check_types` wrote in
the image pinned in container.sh (OpenROAD 26Q3-1510-g6cb3f2b704) for the
design in forced_violations/; see the README there. They need tclsh, as the
Tcl they exercise does.

python3 -m unittest discover -s scripts/agentic-eda -p 'test_*.py'
"""

import os
import shutil
import subprocess
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
TCL = os.path.join(HERE, "report_rows.tcl")
FIXTURES = os.path.join(HERE, "fixtures", "check_types")

VIOLATORS = """if {[catch {check_types_violators $text} message]} {
    puts "ERROR $message"
} else {
    puts "COUNT $message"
}
"""
WORST = """set worst [check_types_worst $text TITLE]
if {[dict size $worst]} {
    puts "RESULT=[list [dict get $worst pin] [dict get $worst limit] [dict get $worst value] [dict get $worst slack] [dict get $worst verdict]]"
} else {
    puts "RESULT="
}
"""


def word(text):
    """One Tcl word; the texts here hold no brace to break it."""
    if "{" in text or "}" in text:
        raise ValueError(f"a brace in {text!r} would end the Tcl word")
    return "{" + text + "}"


@unittest.skipUnless(
    shutil.which("tclsh"), "SKIPPED: this test needs tclsh and it is not installed"
)
class ReportRowsTest(unittest.TestCase):
    def run_tcl(self, script):
        with tempfile.TemporaryDirectory() as directory:
            probe = os.path.join(directory, "probe.tcl")
            with open(probe, "w", encoding="utf-8") as handle:
                handle.write(f"source {word(TCL)}\n")
                handle.write(script)
            return subprocess.run(
                ["tclsh", probe], capture_output=True, text=True, check=False
            )

    def reading(self, path):
        return f"set handle [open {word(path)} r]\nset text [read $handle]\nclose $handle\n"

    def text_file(self, text):
        with tempfile.NamedTemporaryFile("w", suffix=".rpt", delete=False) as handle:
            handle.write(text)
        self.addCleanup(os.unlink, handle.name)
        return handle.name

    def fixture(self, name):
        return os.path.join(FIXTURES, name)

    def violators(self, path):
        result = self.run_tcl(self.reading(path) + VIOLATORS)
        self.assertEqual(result.returncode, 0, result.stderr)
        return result.stdout.strip()

    def worst(self, path, title):
        result = self.run_tcl(self.reading(path) + WORST.replace("TITLE", word(title)))
        self.assertEqual(result.returncode, 0, result.stderr)
        return result.stdout.strip().replace("RESULT=", "", 1)

    def test_an_empty_report_counts_no_violators(self):
        self.assertEqual(self.violators(self.fixture("empty.rpt")), "COUNT 0")

    def test_violator_rows_are_counted_not_report_lines(self):
        self.assertEqual(
            self.violators(self.fixture("max_slew_two_violators.rpt")), "COUNT 2"
        )
        self.assertEqual(
            self.violators(self.fixture("max_capacitance_two_violators.rpt")), "COUNT 2"
        )
        self.assertEqual(
            self.violators(self.fixture("max_fanout_one_violator.rpt")), "COUNT 1"
        )

    def test_a_line_after_the_rows_that_is_not_one_is_an_error(self):
        with open(
            self.fixture("max_fanout_one_violator.rpt"), encoding="utf-8"
        ) as handle:
            text = handle.read()
        result = self.violators(self.text_file(text + "another kind of line\n"))
        self.assertTrue(result.startswith("ERROR"), result)

    def test_a_report_without_its_heading_is_an_error(self):
        with open(
            self.fixture("max_fanout_one_violator.rpt"), encoding="utf-8"
        ) as handle:
            lines = handle.read().split("\n")
        result = self.violators(self.text_file("\n".join(lines[3:])))
        self.assertTrue(result.startswith("ERROR"), result)

    def test_text_that_is_not_a_check_report_is_an_error(self):
        result = self.violators(
            self.text_file("Pin                                    Limit    Slew\n")
        )
        self.assertTrue(result.startswith("ERROR"), result)

    def test_the_worst_check_is_read_from_a_probe_written_to_a_file(self):
        self.assertEqual(
            self.worst(self.fixture("probe_plain_max_slew.txt"), "max slew"),
            "u1/ZN 0.20 0.01 0.19 MET",
        )
        # A worst pin on its falling edge, as OpenROAD wrote for swerv_wrapper.
        self.assertEqual(
            self.worst(
                self.text_file(
                    "max slew\n\n"
                    "Pin _144822_/ZN v\n"
                    "max slew    0.20\n"
                    "slew        0.16\n"
                    "----------------\n"
                    "Slack       0.03 (MET)\n"
                ),
                "max slew",
            ),
            "_144822_/ZN 0.20 0.16 0.03 MET",
        )
        self.assertEqual(
            self.worst(self.fixture("probe_forced_max_slew.txt"), "max slew"),
            "z 0.00 0.01 -0.00 VIOLATED",
        )
        self.assertEqual(
            self.worst(
                self.fixture("probe_forced_max_capacitance.txt"), "max capacitance"
            ),
            "b 0.00 3.40 -3.40 VIOLATED",
        )
        self.assertEqual(
            self.worst(self.fixture("probe_forced_max_fanout.txt"), "max fanout"),
            "b 0 2 -2 VIOLATED",
        )

    def test_the_worst_check_is_also_read_from_the_table_form(self):
        self.assertEqual(
            self.worst(self.fixture("verbose_plain.txt"), "max slew"),
            "u1/ZN 0.20 0.01 0.19 MET",
        )
        self.assertEqual(
            self.worst(self.fixture("verbose_plain.txt"), "max capacitance"),
            "u1/ZN 60.73 1.70 59.03 MET",
        )
        self.assertEqual(
            self.worst(self.fixture("verbose_forced.txt"), "max fanout"),
            "b 0 2 -2 VIOLATED",
        )
        self.assertEqual(
            self.worst(self.fixture("verbose_forced.txt"), "max slew"),
            "z 0.00 0.01 -0.00 VIOLATED",
        )

    def test_the_first_violator_of_a_report_is_its_worst_check(self):
        self.assertEqual(
            self.worst(
                self.fixture("max_capacitance_two_violators.rpt"), "max capacitance"
            ),
            "b 0.00 3.40 -3.40 VIOLATED",
        )

    def test_a_type_without_a_limit_has_no_worst_check(self):
        self.assertEqual(
            self.worst(self.fixture("verbose_plain.txt"), "max fanout"), ""
        )
        self.assertEqual(
            self.worst(self.fixture("probe_plain_max_slew.txt"), "max fanout"), ""
        )

    def test_an_empty_report_has_no_worst_check(self):
        self.assertEqual(self.worst(self.fixture("empty.rpt"), "max slew"), "")


if __name__ == "__main__":
    unittest.main()
