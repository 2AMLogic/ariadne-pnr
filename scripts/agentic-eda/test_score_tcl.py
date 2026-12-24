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


if __name__ == "__main__":
    unittest.main()
