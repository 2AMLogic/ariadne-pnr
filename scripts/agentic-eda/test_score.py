"""Tests for score.py: the container command the checker runs under.

python3 -m unittest discover -s scripts/agentic-eda -p 'test_*.py'
"""

import argparse
import json
import os
import tempfile
import unittest
from unittest import mock

import score

ENV = "source /OpenROAD-flow-scripts/env.sh"
CHECKER = "/tool/ariadne-check"
GUEST = "/data/work/ng45-bp_fe/check"


class AriadneCheckTest(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.work = work.name
        root = os.path.join(self.work, "ng45-bp_fe", "check")
        os.makedirs(os.path.join(self.work, "ng45-bp_fe", "logs"))
        os.makedirs(root)
        report = os.path.join(root, "report.json")
        with open(report, "w", encoding="utf-8") as handle:
            json.dump({"verdict": "unverified", "gates": [], "tools": {}}, handle)
        platform = score.platform_dir("ng45")
        table = score.NODES["ng45"]
        lefs = [table["tech_lef"]] + table["std_lefs"]
        self.copies = [f"cp {os.path.join(platform, lef)} {GUEST}/lef/" for lef in lefs]
        self.copies += [
            f"cp {os.path.join(platform, lib)} {GUEST}/lib/" for lib in table["liberty"]
        ]
        in_image = mock.patch.object(
            score, "IN_IMAGE", {copy.split()[1] for copy in self.copies}
        )
        in_image.start()
        self.addCleanup(in_image.stop)

    def script(self):
        """The shell script score.py hands the container for the checker."""
        args = argparse.Namespace(
            ariadne_check="/host/tool-dir", openroad_timeout=60, work=self.work
        )
        layout = {
            "node": "ng45",
            "design": "bp_fe",
            "masters": {},
            "slug": "ng45-bp_fe",
            "top": "bp_fe_top",
            "def_guest": "/data/work/unpacked/ng45-bp_fe.def",
            "verilog_guest": "/data/work/unpacked/ng45-bp_fe.v",
            "seconds": {},
        }
        with mock.patch.object(score, "run", return_value=0) as run:
            result = score.score_ariadne_check(
                layout, args, [("ro", "/host/scripts", "/data/scripts")], self.work
            )
        self.assertEqual(result["status"], "verified", result)
        command = run.call_args[0][0]
        self.assertEqual(command[-3:-1], ["bash", "-c"], command)
        return command[-1]

    def test_the_checker_runs_with_the_flows_environment_sourced(self):
        """`openroad` is on the checker's path only once env.sh is sourced."""
        script = self.script()
        self.assertIn(ENV, script)
        self.assertLess(script.index(ENV), script.index(CHECKER))

    def test_the_lef_and_liberty_are_copied_before_the_checker_runs(self):
        script = self.script()
        for copy in self.copies:
            self.assertIn(copy, script)
            self.assertLess(script.index(copy), script.index(CHECKER))


if __name__ == "__main__":
    unittest.main()
