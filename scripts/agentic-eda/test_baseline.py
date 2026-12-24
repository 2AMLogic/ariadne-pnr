"""Tests for the run record baseline.py writes.

The record is how a baseline that did not finish still counts: it names the
command, the time limit and the step the limit cut off, read from the step
logs the flow leaves behind.

python3 -m unittest discover -s scripts/agentic-eda -p 'test_*.py'
"""

import os
import tempfile
import time
import unittest

import baseline


def write(path, text, written):
    with open(path, "w", encoding="utf-8") as handle:
        handle.write(text)
    os.utime(path, (written, written))


class ProgressTest(unittest.TestCase):
    def progress(self, logs):
        with tempfile.TemporaryDirectory() as directory:
            started = 1_000_000.0
            for name, (text, after) in logs.items():
                write(os.path.join(directory, name), text, started + after)
            return baseline.progress(directory, started)

    def test_the_tmp_log_is_the_step_the_limit_cut_off(self):
        record = self.progress(
            {
                "2_1_floorplan.log": ("Floorplan completed\n\n", 10),
                "3_1_place_gp.log": ("overflow 0.02\n", 30.5),
                "4_1_cts.tmp.log": ("[INFO CTS-0045] Creating clock tree\n", 60),
                "1_synth.json": ("", 1),
            }
        )
        self.assertEqual(record["status"], "verified")
        self.assertEqual(record["step_cut_off"], "4_1_cts")
        self.assertEqual(record["last_step_ended"], "3_1_place_gp.log")
        self.assertEqual(
            record["newest_log_last_line"], "[INFO CTS-0045] Creating clock tree"
        )
        self.assertEqual(
            [(entry["file"], entry["last_write_after_s"]) for entry in record["logs"]],
            [("2_1_floorplan.log", 10.0), ("3_1_place_gp.log", 30.5), ("4_1_cts.tmp.log", 60.0)],
        )

    def test_a_run_that_ended_between_steps_cuts_off_none(self):
        record = self.progress({"1_synth.log": ("done\n", 5), "2_1_floorplan.log": ("\n", 9)})
        self.assertEqual(
            (record["step_cut_off"], record["last_step_ended"], record["newest_log_last_line"]),
            (None, "2_1_floorplan.log", ""),
        )

    def test_a_cut_off_in_the_first_step_has_ended_none(self):
        record = self.progress({"1_1_yosys.tmp.log": ("Running synthesis\n", 5)})
        self.assertEqual(
            (record["status"], record["step_cut_off"], record["last_step_ended"]),
            ("verified", "1_1_yosys", None),
        )

    def test_no_log_is_unverified(self):
        self.assertEqual(self.progress({})["status"], "unverified")
        with tempfile.TemporaryDirectory() as directory:
            record = baseline.progress(os.path.join(directory, "none"), 0.0)
        self.assertEqual(record["status"], "unverified")


class TailTest(unittest.TestCase):
    def test_the_last_line_with_text_is_cut(self):
        with tempfile.TemporaryDirectory() as directory:
            path = os.path.join(directory, "step.log")
            write(path, "first\nsecond\n" + "x" * 500 + "\n\n  \n", time.time())
            line = baseline.tail(path)
        self.assertEqual((len(line), line[:10]), (baseline.TAIL, "x" * 10))


class PathsTest(unittest.TestCase):
    def test_the_directory_is_read_back_under_the_nickname_the_design_states(self):
        with tempfile.TemporaryDirectory() as flow:
            for nickname, files in (("bp_fe_top", []), ("bp_fe", ["5_2_route.log"])):
                base = os.path.join(flow, "logs", "nangate45", nickname, "base")
                os.makedirs(base)
                for name in files:
                    write(os.path.join(base, name), "done\n", time.time())
            self.assertEqual(baseline.log_dir(flow), os.path.join(flow, "logs", "nangate45", "bp_fe", "base"))
            self.assertIsNone(baseline.final_dir(flow))
            base = os.path.join(flow, "results", "nangate45", "bp_fe", "base")
            os.makedirs(base)
            write(os.path.join(base, "6_final.def"), "def\n", time.time())
            self.assertEqual(baseline.final_dir(flow), base)

    def test_the_links_are_relative_and_resolve(self):
        with tempfile.TemporaryDirectory() as work:
            final = os.path.join(work, "baseline-flow", "ng45-bp_fe", "flow", "results", "nangate45", "bp_fe_top", "base")
            os.makedirs(final)
            for kind in ("def", "v"):
                write(os.path.join(final, "6_final." + kind), kind, time.time())
            links = baseline.link_baseline(work, "ng45-bp_fe", final)
            self.assertEqual(links, os.path.join(work, "baseline", "ng45-bp_fe"))
            link = os.path.join(links, "6_final.def")
            self.assertTrue(os.path.islink(link))
            self.assertFalse(os.path.isabs(os.readlink(link)))
            with open(link, encoding="utf-8") as handle:
                self.assertEqual(handle.read(), "def")
            stale = os.path.join(links, "6_final.v")
            os.remove(stale)
            write(stale, "stale", time.time())
            baseline.link_baseline(work, "ng45-bp_fe", final)
            self.assertTrue(os.path.islink(stale))
            with open(stale, encoding="utf-8") as handle:
                self.assertEqual(handle.read(), "v")


if __name__ == "__main__":
    unittest.main()
