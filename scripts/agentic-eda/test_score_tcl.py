"""Tests for the parts of score.tcl that need no OpenROAD.

score.tcl is one script for the tool, so these tests lift its JSON helpers and
its placement-report block out of the file, unchanged, and run them in tclsh
with `check_placement` standing in as a no-op. Two defects are pinned here: an
infinite slack reached a score as `INF`, which is not JSON, and a JSON
placement report was counted by its lines.

python3 -m unittest discover -s scripts/agentic-eda -p 'test_*.py'
"""

import json
import os
import shutil
import subprocess
import tempfile
import unittest

HERE = os.path.dirname(os.path.abspath(__file__))
with open(os.path.join(HERE, "score.tcl"), encoding="utf-8") as handle:
    SOURCE = handle.read()
HELPERS = (
    "infinite",
    "jstr",
    "jnum",
    "jobj",
    "jarr",
    "unverified",
    "verified",
    "file_text",
    "count_lines",
    "tail_number",
    "write_path_report",
    "endpoint_slack",
    "reg2reg",
    "read_spef_back",
    "tscale",
    "slack_metrics",
)
PLACEMENT_START = (
    '    set placement_report [file join $report_dir "placement_violations.rpt"]\n'
)
PLACEMENT_END = "        : $placement_status}]\n"
NEEDS_TCLSH = "SKIPPED: this test needs tclsh and it is not installed"


def braced(text):
    """The first braced word of `text`."""
    start = text.index("{")
    depth = 0
    for index in range(start, len(text)):
        if text[index] == "{":
            depth += 1
        elif text[index] == "}":
            depth -= 1
            if depth == 0:
                return text[start : index + 1]
    raise AssertionError("unbalanced braces")


def procedure(name):
    """`proc name {args} {body}` as score.tcl writes it."""
    rest = SOURCE[SOURCE.index("proc %s " % name) :]
    head = rest[: rest.index("{")]
    arguments = braced(rest)
    rest = rest[len(head) + len(arguments) :]
    space = rest[: len(rest) - len(rest.lstrip())]
    return head + arguments + space + braced(rest) + "\n"


def word(text):
    """One Tcl word; the paths here hold no brace to break it."""
    return "{" + text + "}"


start = SOURCE.index(PLACEMENT_START)
PLACEMENT = SOURCE[start : SOURCE.index(PLACEMENT_END, start) + len(PLACEMENT_END)]
PROLOGUE = "".join(procedure(name) for name in HELPERS)
PROLOGUE += "proc check_placement {args} {\n    return\n}\n"
PROLOGUE += "proc placement {report_dir} {\n    set placement_status verified\n"
PROLOGUE += PLACEMENT + "    return [dict get $result placement]\n}\n"


def run(script):
    if not shutil.which("tclsh"):
        raise unittest.SkipTest(NEEDS_TCLSH)
    with tempfile.TemporaryDirectory() as directory:
        probe = os.path.join(directory, "probe.tcl")
        with open(probe, "w", encoding="utf-8") as handle:
            handle.write(PROLOGUE + script)
        done = subprocess.run(
            ["tclsh", probe], capture_output=True, text=True, check=False
        )
    if done.returncode != 0:
        raise AssertionError(done.stderr)
    return done.stdout


class JsonHelpersTest(unittest.TestCase):
    def test_an_infinite_or_undefined_number_is_null(self):
        values = "a [jnum INF] b [jnum -Inf] c [jnum NaN] d [jnum 2.5] e [jnum x] f [jnum -0.0196]"
        self.assertEqual(
            json.loads(run("puts [jobj [dict create %s]]" % values)),
            {"a": None, "b": None, "c": None, "d": 2.5, "e": None, "f": -0.0196},
        )

    def test_a_string_is_escaped(self):
        out = run("puts [jobj [dict create text [jstr %s]]]" % word('a "b"\\c'))
        self.assertEqual(json.loads(out), {"text": 'a "b"\\c'})


@unittest.skipUnless(shutil.which("tclsh"), NEEDS_TCLSH)
class PlacementReportTest(unittest.TestCase):
    def placement(self, text=None, markers=None):
        with tempfile.TemporaryDirectory() as directory:
            if markers is not None:
                text = (
                    '{"DPL": {"category": {"Blocked_layers_failures": {"violations": [%s]}}}}'
                    % (
                        ",".join(
                            '{"shape": [1], "sources": [2]}' for _ in range(markers)
                        )
                    )
                )
            if text is not None:
                path = os.path.join(directory, "placement_violations.rpt")
                with open(path, "w", encoding="utf-8") as handle:
                    handle.write(text)
            return json.loads(run("puts [placement %s]" % word(directory)))

    def test_no_report_is_no_violation(self):
        self.assertEqual(
            self.placement(),
            {
                "status": "verified",
                "violations": 0,
                "tool_message": "",
                "report": "placement_violations.rpt",
            },
        )

    def test_a_text_report_is_counted_by_its_lines(self):
        entry = self.placement("one\ntwo\n\nthree\n")
        self.assertEqual((entry["violations"], "report_format" in entry), (3, False))

    def test_a_json_report_is_counted_by_its_markers(self):
        entry = self.placement(markers=5830)
        self.assertEqual(
            (entry["violations"], entry["report_format"], entry["markers_capped"]),
            (5830, "json", False),
        )

    def test_a_capped_report_says_so(self):
        entry = self.placement(markers=10000)
        self.assertEqual((entry["violations"], entry["markers_capped"]), (10000, True))


@unittest.skipUnless(shutil.which("tclsh"), NEEDS_TCLSH)
class RegisterToRegisterTest(unittest.TestCase):
    """The slack of the register-to-register paths alone.

    report_worst_slack selects no paths, so the number is read from what
    report_checks prints for the two pin sets. These tests stand in for that
    command with the text OpenROAD writes.
    """

    def reg2reg(self, setup="0.180255\n", hold="0.081566\n"):
        prologue = (
            "set ::time_scale 1.0\n"
            "proc report_to_variable {args} {\n"
            "    return [dict get [dict create max {%s} min {%s}] [lindex $args 2]]\n"
            "}\n"
            "proc all_registers {args} {\n"
            "    return [list pin_[string map {- {}} [lindex $args 0]]]\n"
            "}\n"
            "proc report_checks {args} {\n"
            # tclsh passes `> file` to a proc as two words; the tool's command
            # writes to the file. The stub does what the tool does.
            "    set redirect [lsearch -exact $args >]\n"
            "    set handle [open [lindex $args [expr {$redirect + 1}]] w]\n"
            "    puts $handle [lrange $args 0 [expr {$redirect - 1}]]\n"
            "    close $handle\n"
            "}\n" % (setup, hold)
        )
        with tempfile.TemporaryDirectory() as directory:
            out = run(prologue + "puts [reg2reg ideal %s]\n" % word(directory))
            paths = sorted(os.listdir(directory))
            written = {}
            for name in paths:
                with open(os.path.join(directory, name), encoding="utf-8") as handle:
                    written[name] = handle.read()
        return json.loads(out), paths, written

    def test_setup_and_hold_are_read_apart_from_the_io_delays(self):
        entry, paths, written = self.reg2reg()
        self.assertEqual(
            entry,
            {
                "status": "verified",
                "scope": "from a register's clock pin to a register's data pin: "
                "no input or output delay",
                "setup-worst_slack": 0.180255,
                "hold-worst_slack": 0.081566,
                "worst_setup_path_report": "worst_ideal_setup_reg2reg.rpt",
                "worst_hold_path_report": "worst_ideal_hold_reg2reg.rpt",
            },
        )
        self.assertEqual(paths, ["worst_ideal_hold_reg2reg.rpt", "worst_ideal_setup_reg2reg.rpt"])
        for corner, tag in (("max", "setup"), ("min", "hold")):
            self.assertIn("-path_delay %s -from pin_clock_pins -to pin_data_pins" % corner, written["worst_ideal_%s_reg2reg.rpt" % tag])

    def test_no_such_path_is_unverified_with_the_tools_words(self):
        for silent in ("", "No paths found.\n"):
            entry, paths, _ = self.reg2reg(setup=silent)
            self.assertEqual(entry["status"], "unverified")
            self.assertEqual(
                entry["reason"],
                "OpenROAD timed no register-to-register setup path: no number at "
                "the end of: %s" % silent.rstrip("\n"),
            )
            self.assertEqual(paths, [])

    def test_an_infinite_slack_is_unverified(self):
        entry, paths, _ = self.reg2reg(hold="INF\n")
        self.assertEqual(entry, {"status": "unverified", "reason": "OpenROAD timed no register-to-register hold path"})
        self.assertEqual(paths, ["worst_ideal_setup_reg2reg.rpt"])


class SpefRoundTripTest(unittest.TestCase):
    def test_the_file_written_is_the_file_read(self):
        prologue = (
            "set ::written {}\n"
            "set ::read {}\n"
            "proc write_spef {path} {set ::written $path}\n"
            "proc read_spef {path} {set ::read $path; return 1}\n"
        )
        out = run(prologue + "puts [read_spef_back %s]" % word("/reports/nangate45/base"))
        self.assertEqual(json.loads(out), 1)
        with tempfile.TemporaryDirectory() as directory:
            out = run(prologue + "read_spef_back %s\nputs [list $::written $::read]" % word(directory))
        self.assertEqual(out.split(), [os.path.join(directory, "parasitics.spef")] * 2)

    def test_a_spef_that_does_not_read_back_raises(self):
        prologue = "proc write_spef {path} {}\nproc read_spef {path} {error \"no network\"}\n"
        out = run(
            prologue
            + "puts [catch {read_spef_back %s} message]::$message" % word("/reports")
        )
        self.assertEqual(out.strip(), "1::no network")


class TimeScaleTest(unittest.TestCase):
    """A Liberty in picoseconds has the tool report in picoseconds."""

    PROLOGUE = (
        "set ::answers [list 0 -0 911.891663 0 -0 5.269035]\n"
        "proc report_to_variable {args} {\n"
        "    set answer [lindex $::answers 0]\n"
        "    set ::answers [lrange $::answers 1 end]\n"
        "    return $answer\\n\n"
        "}\n"
    )

    def test_slack_is_scaled_into_nanoseconds(self):
        for scale, setup, hold in ((1.0, 911.891663, 5.269035), (0.001, 0.911891663, 0.005269035)):
            with self.subTest(scale=scale):
                out = run(self.PROLOGUE + "set ::time_scale %s\nputs [jobj [slack_metrics]]" % scale)
                slack = json.loads(out)
                self.assertAlmostEqual(slack["setup-worst_slack"], setup, places=9)
                self.assertAlmostEqual(slack["hold-worst_slack"], hold, places=9)
                self.assertEqual((slack["setup-wns"], slack["hold-tns"]), (0.0, -0.0))

    def test_an_infinite_slack_stays_infinite(self):
        prologue = "set ::time_scale 0.001\nputs [list [tscale 2] [tscale -Inf]]"
        self.assertEqual(run(prologue).split(), ["0.002", "-Inf"])


if __name__ == "__main__":
    unittest.main()
