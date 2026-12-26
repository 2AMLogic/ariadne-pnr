import argparse
import hashlib
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import trial  # noqa: E402

PASS, FAIL, UNVERIFIED = "pass", "fail", "unverified"
SEVEN = trial.GATES


def gates(**statuses):
    """Every gate passing, except those `statuses` names."""
    return {name: {"status": statuses.get(name, PASS), "codes": []} for name in SEVEN}


class Levels(unittest.TestCase):
    def test_each_level_includes_the_ones_before(self):
        self.assertEqual(trial.level(gates(inputs_unchanged=FAIL), True), "L1")
        self.assertEqual(trial.level(gates(equivalence=UNVERIFIED), False), "L1")
        self.assertEqual(trial.level(gates(placement_legal=FAIL), True), "L2")
        self.assertEqual(trial.level(gates(nets_routed=UNVERIFIED), False), "L3")
        self.assertEqual(trial.level(gates(power_connected=FAIL), True), "L3")
        self.assertEqual(trial.level(gates(), False), "L4")
        self.assertEqual(trial.level(gates(drc_clean=UNVERIFIED), True), "L5")
        self.assertEqual(trial.level(gates(), True), "L6")

    def test_a_missing_gate_is_not_a_pass(self):
        self.assertEqual(trial.level({}, True), "L1")
        self.assertEqual(trial.level({"placement_legal": {"status": PASS}}, True), "L1")

    def test_without_a_layout_no_submission_reaches_connected(self):
        self.assertEqual(trial.level(gates(drc_clean=PASS), False), "L4")


class Request(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.inputs = Path(self.temp.name)
        (self.inputs / "request.json").write_text(json.dumps(trial.checker.request("top")))

    def test_with_a_layout_it_is_the_baselines_request(self):
        self.assertEqual(trial.request(self.inputs, True), trial.checker.request("top"))

    def test_without_a_layout_the_stack_and_the_gds_are_dropped(self):
        document = trial.request(self.inputs, False)
        self.assertNotIn("gds", document["submission"])
        self.assertNotIn("stack", document)
        self.assertEqual(document["inputs"], trial.checker.request("top")["inputs"])
        self.assertEqual(document["drc"], trial.checker.request("top")["drc"])
        self.assertEqual(document["metrics"], trial.checker.request("top")["metrics"])


class Freeze(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.submission = self.root / "0001"
        self.submission.mkdir()
        (self.submission / "routed.def").write_bytes(b"DEF\n")
        (self.submission / "output.v").write_bytes(b"module top; endmodule\n")

    def test_files_are_copied_with_their_digest_and_size(self):
        files = trial.freeze(self.submission, self.root / "frozen" / "0001")
        self.assertEqual(files["routed.def"], {"sha256": hashlib.sha256(b"DEF\n").hexdigest(), "bytes": 4})
        self.assertEqual((self.root / "frozen" / "0001" / "output.v").read_bytes(), b"module top; endmodule\n")

    def test_a_symlink_is_recorded_and_never_followed(self):
        secret = self.root / "elsewhere"
        secret.write_bytes(b"not for the agent")
        (self.submission / "output.gds").symlink_to(secret)
        files = trial.freeze(self.submission, self.root / "frozen" / "0001")
        self.assertEqual(files["output.gds"], {"entry": "symlink"})
        self.assertFalse((self.root / "frozen" / "0001" / "output.gds").exists())

    def test_a_directory_is_recorded_as_no_file(self):
        (self.submission / "nested").mkdir()
        files = trial.freeze(self.submission, self.root / "frozen" / "0001")
        self.assertEqual(files["nested"], {"entry": "not a regular file"})


class Judge(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.work = Path(self.temp.name)
        for name in ("out/submit", "reports", "judge"):
            (self.work / name).mkdir(parents=True)
        self.submission = self.work / "out" / "submit" / "0007.tmp"
        self.submission.mkdir()
        (self.submission / "output.v").write_bytes(b"module top; endmodule\n")

    def test_an_incomplete_submission_is_kept_and_refused_without_the_checker(self):
        self.submission = self.submission.with_name("0007")
        self.submission.with_name("0007.tmp").rename(self.submission)
        record = trial.judge_one(self.work, self.submission, Path("/no/checker"), 60)
        self.assertEqual(record["verdict"], "invalid")
        self.assertEqual(record["reason"], "routed.def is missing")
        self.assertIn("output.v", record["files"])
        report = json.loads((self.work / "reports" / "0007" / "report.json").read_text())
        self.assertEqual((report["verdict"], report["id"]), ("invalid", "0007"))
        self.assertEqual(sorted(report["required"]), ["output.v", "routed.def"])
        self.assertTrue((self.work / "frozen" / "0007" / "output.v").exists())

    def test_a_symlink_is_refused(self):
        (self.submission / "routed.def").symlink_to(self.submission / "output.v")
        self.submission.rename(self.submission.with_name("0008"))
        record = trial.judge_one(self.work, self.submission.with_name("0008"), Path("/no/checker"), 60)
        self.assertEqual(record["verdict"], "invalid")
        self.assertEqual(record["reason"], "routed.def is symlink")

    def test_a_file_that_is_not_a_submission_file_is_refused(self):
        (self.submission / "routed.def").write_bytes(b"DEF\n")
        (self.submission / "notes.txt").write_bytes(b"hi\n")
        self.submission.rename(self.submission.with_name("0009"))
        record = trial.judge_one(self.work, self.submission.with_name("0009"), Path("/no/checker"), 60)
        self.assertEqual(record["reason"], "notes.txt is not a submission file")

    def test_a_directory_still_being_written_is_left_alone(self):
        self.assertEqual(trial.pending(self.work), [])
        self.submission.rename(self.submission.with_name("0010"))
        found = trial.pending(self.work)
        self.assertEqual([p.name for p in found], ["0010"])
        trial.append(self.work, {"record": "submission", "id": "0010", "verdict": "invalid"})
        self.assertEqual(trial.pending(self.work), [])


class Summarize(unittest.TestCase):
    def test_gates_carry_their_codes_and_metrics_their_value_or_reason(self):
        report = {
            "verdict": "fail",
            "gates": [
                {"name": "nets_routed", "status": "fail", "checks": [
                    {"name": "wired", "findings": [{"code": "net_unrouted"}, {"code": "net_unrouted"}]}]},
                {"name": "drc_clean", "status": "unverified", "checks": [
                    {"name": "klt_drc", "findings": [{"code": "layout_missing"}]}]},
            ],
            "metrics": [
                {"name": "cell_area_um2", "status": "measured", "value": 12.5},
                {"name": "power_w", "status": "unverified", "value": None, "findings": [{"code": "spef_missing"}]},
            ],
        }
        gates, metrics = trial.summarize(report)
        self.assertEqual(gates["nets_routed"], {"status": "fail", "codes": ["net_unrouted"]})
        self.assertEqual(metrics["cell_area_um2"], {"status": "measured", "value": 12.5, "codes": []})
        self.assertEqual(metrics["power_w"], {"status": "unverified", "value": None, "codes": ["spef_missing"]})


class Table(unittest.TestCase):
    def test_one_row_per_submission_then_how_the_run_ended(self):
        with tempfile.TemporaryDirectory() as temp:
            work = Path(temp)
            trial.append(work, {
                "record": "submission", "id": "0001", "renamed_at": "2026-12-25T19:00:00Z", "seconds": 12.5,
                "verdict": "fail", "level": "L3", "request": "def_only",
                "gates": gates(nets_routed=FAIL, drc_clean=UNVERIFIED),
                "metrics": {"cell_area_um2": {"status": "measured", "value": 8524.4256},
                            "routed_wirelength_um": {"status": "unverified", "value": None}},
            })
            trial.append(work, {"record": "done", "id": "0001", "at": "2026-12-25T19:01:00Z"})
            table = subprocess.run(
                [sys.executable, str(Path(trial.__file__)), "table", "--work", str(work)],
                capture_output=True, text=True, check=True,
            ).stdout
        self.assertIn("| 0001 | 19:00:00 | 12.5 | fail | L3 | def_only | P | P | P | P | F | P | U | 8524.4256 | - |", table)
        self.assertIn("`DONE` named 0001 at 2026-12-25T19:01:00Z.", table)


class CheckInputs(unittest.TestCase):
    def test_a_changed_input_is_refused(self):
        with tempfile.TemporaryDirectory() as temp:
            inputs = Path(temp)
            (inputs / "input.v").write_bytes(b"netlist")
            (inputs / "pins.json").write_text(json.dumps({"files": {"input.v": hashlib.sha256(b"netlist").hexdigest()}}))
            self.assertEqual(trial.check_inputs(inputs), ["input.v"])
            (inputs / "input.v").write_bytes(b"another")
            with self.assertRaises(SystemExit) as refused:
                trial.check_inputs(inputs)
            self.assertIn("input.v", str(refused.exception))


class Intake(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.work = Path(self.temp.name)
        for name in ("out/submit", "reports", "judge", "inputs"):
            (self.work / name).mkdir(parents=True)
        (self.work / "inputs" / "request.json").write_text(json.dumps(trial.checker.request("top")))

    def submit(self, name, **files):
        directory = self.work / "out" / "submit" / name
        directory.mkdir()
        for file, data in (files or {"routed.def": b"DEF\n", "output.v": b"v\n"}).items():
            (directory / file.replace("_", ".")).write_bytes(data)
        return directory

    def report(self, name):
        return json.loads((self.work / "reports" / name / "report.json").read_text())

    def judge_with(self, tool, name="0001"):
        directory = self.work / "out" / "submit" / name
        with mock.patch.object(trial, "sandbox", tool):
            return trial.judge_one(self.work, directory, "image", 60)

    def test_a_linked_directory_is_no_submission(self):
        (self.work / "elsewhere").mkdir()
        (self.work / "out" / "submit" / "0001").symlink_to(self.work / "elsewhere")
        self.assertEqual(trial.pending(self.work), [])

    def test_a_linked_spool_is_not_followed(self):
        (self.work / "out" / "submit").rmdir()
        (self.work / "out" / "submit").symlink_to(self.work / "inputs")
        with self.assertRaises(OSError):
            trial.pending(self.work)

    def test_a_linked_completion_file_is_not_read(self):
        (self.work / "out" / "DONE").symlink_to(self.work / "inputs" / "request.json")
        self.assertIsNone(trial.done_marker(self.work))

    def test_a_file_over_its_limit_is_refused_and_not_kept(self):
        self.submit("0001")
        with mock.patch.dict(trial.LIMITS, {"routed.def": 3}):
            record = self.judge_with(None)
        self.assertEqual(record["reason"], "routed.def is larger than 3 bytes")
        self.assertFalse((self.work / "frozen" / "0001" / "routed.def").exists())

    def test_names_cannot_collide_with_snapshot_records(self):
        for name in ("0001", "0001.json"):
            trial.freeze(self.submit(name), self.work / "frozen" / name)
        self.assertEqual(sorted(p.name for p in (self.work / "frozen").iterdir()), ["0001", "0001.json"])

    def test_a_checker_without_a_report_still_gets_the_agent_one(self):
        for name, status, reason in (("0001", None, "did not finish"), ("0002", 2, "without a report")):
            self.submit(name)
            record = self.judge_with(lambda *a, status=status: status, name)
            self.assertIn(reason, record["reason"])
            self.assertIn(reason, self.report(name)["reason"])

    def test_a_failure_of_the_judge_is_reported_without_its_message(self):
        def broken(*args):
            raise ValueError("/a/host/path")

        self.submit("0001")
        self.assertEqual(self.judge_with(broken)["reason"], "the judge failed: ValueError")
        self.assertNotIn("/a/host/path", json.dumps(self.report("0001")))

    def test_a_snapshot_without_a_ledger_row_is_judged_again(self):
        directory = self.submit("0001")
        trial.freeze(directory, self.work / "frozen" / "0001")
        (directory / "routed.def").write_bytes(b"changed afterwards\n")
        record = self.judge_with(lambda *a: 2)
        self.assertEqual(record["files"]["routed.def"]["bytes"], 4)

    def test_a_row_cut_short_does_not_hide_the_next(self):
        (self.work / "ledger.jsonl").write_text('{"record": "submis')
        trial.append(self.work, {"record": "done", "id": "1"})
        self.assertEqual(trial.read_ledger(self.work), [{"record": "done", "id": "1"}])

    def test_what_arrives_before_done_is_judged_before_the_run_closes(self):
        self.submit("0001")
        judged = []

        def judge_one(work, submission, image, timeout):
            if not judged:
                self.submit("0002")
                (self.work / "out" / "DONE").write_text("0002\n")
            judged.append(submission.name)
            return {"record": "submission", "id": submission.name}

        with mock.patch.object(trial, "judge_one", judge_one):
            trial.judge(self.work, "image", argparse.Namespace(once=False, timeout=1, poll=0))
        self.assertEqual(judged, ["0001", "0002"])
        self.assertEqual(trial.recorded(self.work, "done")[0]["judged"], True)


class Supervise(unittest.TestCase):
    def run_it(self, usage, **overrides):
        args = argparse.Namespace(container="c", limit=10**9, cap=100, store=Path("/s"), session=["x"],
                                  directory=[], grace=0, poll=0)
        vars(args).update(overrides)
        started = subprocess.CompletedProcess([], 0, "2026-01-01T00:00:00.123456789Z\n", "")
        with tempfile.TemporaryDirectory() as temp, \
                mock.patch.object(trial.subprocess, "run", return_value=started), \
                mock.patch.object(trial, "running", return_value=True), \
                mock.patch.object(trial, "stop", side_effect=[False, True]) as stop, \
                mock.patch.object(trial.tokens, "usage", usage):
            work = Path(temp)
            (work / "out").mkdir()
            trial.supervise(work, args)
            self.assertEqual(stop.call_count, 2)  # recorded only once it is stopped
            return trial.recorded(work, "stopped")[0]["reason"]

    def test_the_cap_stops_the_run_with_nothing_submitted(self):
        report = {"sessions": 1, "turns": 3, "credits": {"glm-5.4": 125.0}}
        self.assertEqual(self.run_it(lambda *a: report, limit=10**12), "credit cap")

    def test_unknown_accounting_stops_the_run(self):
        for report in ({"sessions": 0, "turns": 0, "credits": {}},
                       {"sessions": 1, "turns": 1, "credits": {"other": None}}):
            self.assertEqual(self.run_it(lambda *a, r=report: r, limit=10**12), "accounting unavailable")

    def test_the_deadline_stops_the_run(self):
        self.assertEqual(self.run_it(None, cap=None, limit=1), "time limit")


class Pins(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        for directory in ("inputs", "copy"):
            (self.root / directory).mkdir()
            (self.root / directory / "input.v").write_bytes(b"netlist")
        self.pin = hashlib.sha256(b"netlist").hexdigest()
        (self.root / "inputs" / "pins.json").write_text(json.dumps({"files": {"input.v": self.pin}}))

    def test_the_agents_copy_is_checked_too(self):
        inputs, copy = self.root / "inputs", self.root / "copy"
        self.assertEqual(trial.check_inputs(inputs, copy), ["input.v"])
        (copy / "extra").write_bytes(b"x")
        with self.assertRaises(SystemExit):
            trial.check_inputs(inputs, copy)
        os.unlink(copy / "extra")
        (copy / "input.v").write_bytes(b"other")
        with self.assertRaises(SystemExit):
            trial.check_inputs(inputs, copy)

    def test_an_input_the_baseline_did_not_record_is_refused(self):
        receipt = self.root / "baseline.json"
        receipt.write_text(json.dumps({"sha256": {name: self.pin for name in trial.INPUTS}}))
        for name in trial.INPUTS:
            (self.root / "inputs" / name).write_bytes(b"netlist")
        trial.against_receipt(self.root / "inputs", receipt)
        (self.root / "inputs" / "input.v").write_bytes(b"regenerated")
        with self.assertRaises(SystemExit):
            trial.against_receipt(self.root / "inputs", receipt)


if __name__ == "__main__":
    unittest.main()
