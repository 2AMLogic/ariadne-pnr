import argparse
import contextlib
import fcntl
import hashlib
import io
import json
import os
import shutil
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
    result = {name: {"status": statuses.get(name, PASS), "checks": {}, "codes": []} for name in SEVEN}
    for gate, check in (("nets_routed", "wired"), ("power_connected", "pins")):
        result[gate]["checks"] = {check: result[gate]["status"], "klt_components": PASS}
    return result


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

    def test_layout_connectivity_cannot_lower_the_def_score_or_raise_it_without_evidence(self):
        for failed in ("nets_routed", "power_connected"):
            report = gates()
            self.assertEqual(trial.level(report, False), "L4")
            for status in (FAIL, UNVERIFIED):
                report[failed]["status"] = status
                report[failed]["checks"]["klt_components"] = status
                self.assertEqual(trial.level(report, True), "L4")
            del report[failed]["checks"]["klt_components"]
            self.assertEqual(trial.level(report, True), "L4")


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
        self.spool = os.open(self.root, trial.NO_FOLLOW_DIR)
        self.addCleanup(os.close, self.spool)

    def test_files_are_copied_with_their_digest_and_size(self):
        files = trial.freeze(self.spool, self.root / "frozen" / "0001")
        self.assertEqual(files["routed.def"], {"sha256": hashlib.sha256(b"DEF\n").hexdigest(), "bytes": 4})
        self.assertEqual((self.root / "frozen" / "0001" / "output.v").read_bytes(), b"module top; endmodule\n")

    def test_a_symlink_is_recorded_and_never_followed(self):
        secret = self.root / "elsewhere"
        secret.write_bytes(b"not for the agent")
        (self.submission / "output.gds").symlink_to(secret)
        files = trial.freeze(self.spool, self.root / "frozen" / "0001")
        self.assertEqual(files["output.gds"], {"entry": "symlink"})
        self.assertFalse((self.root / "frozen" / "0001" / "output.gds").exists())

    def test_a_directory_is_recorded_as_no_file(self):
        (self.submission / "nested").mkdir()
        files = trial.freeze(self.spool, self.root / "frozen" / "0001")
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
        self.spool = trial.open_out(self.work, "submit")
        self.addCleanup(os.close, self.spool)

    def test_an_incomplete_submission_is_kept_and_refused_without_the_checker(self):
        self.submission = self.submission.with_name("0007")
        self.submission.with_name("0007.tmp").rename(self.submission)
        record = trial.judge_one(self.work, self.submission.name, self.spool, Path("/no/checker"), 60)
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
        record = trial.judge_one(self.work, "0008", self.spool, Path("/no/checker"), 60)
        self.assertEqual(record["verdict"], "invalid")
        self.assertEqual(record["reason"], "routed.def is symlink")

    def test_a_file_that_is_not_a_submission_file_is_refused(self):
        (self.submission / "routed.def").write_bytes(b"DEF\n")
        (self.submission / "notes.txt").write_bytes(b"hi\n")
        self.submission.rename(self.submission.with_name("0009"))
        record = trial.judge_one(self.work, "0009", self.spool, Path("/no/checker"), 60)
        self.assertEqual(record["reason"], "notes.txt is not a submission file")

    def test_a_directory_still_being_written_is_left_alone(self):
        self.assertEqual(trial.pending(self.work, self.spool, set()), [])
        self.submission.rename(self.submission.with_name("0010"))
        self.assertEqual(trial.pending(self.work, self.spool, set()), ["0010"])
        self.assertEqual(trial.pending(self.work, self.spool, {"0010"}), [])


class Summarize(unittest.TestCase):
    def test_gates_carry_their_codes_and_metrics_their_value_or_reason(self):
        report = {
            "verdict": "fail",
            "gates": [
                {"name": "nets_routed", "status": "fail", "checks": [
                    {"name": "wired", "status": "fail", "findings": [{"code": "net_unrouted"}, {"code": "net_unrouted"}]}]},
                {"name": "drc_clean", "status": "unverified", "checks": [
                    {"name": "klt_drc", "status": "unverified", "findings": [{"code": "layout_missing"}]}]},
            ],
            "metrics": [
                {"name": "cell_area_um2", "status": "measured", "value": 12.5},
                {"name": "power_w", "status": "unverified", "value": None, "findings": [{"code": "spef_missing"}]},
            ],
        }
        gates, metrics = trial.summarize(report)
        self.assertEqual(gates["nets_routed"], {"status": "fail", "checks": {"wired": "fail"}, "codes": ["net_unrouted"]})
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

    def test_rows_and_done_share_one_ledger_read(self):
        with tempfile.TemporaryDirectory() as temp:
            work = Path(temp)
            submission = {
                "record": "submission", "renamed_at": "2026-12-25T19:00:00Z", "seconds": 1, "verdict": "fail",
            }
            trial.append(work, {**submission, "id": "s1"})
            read_ledger = trial.read_ledger

            def read_then_finish(work):
                records = read_ledger(work)
                if len(records) == 1:
                    trial.append(work, {**submission, "id": "s2"})
                    trial.append(work, {"record": "done", "id": "s2", "judged": True, "at": "2026-12-25T19:01:00Z"})
                return records

            def render():
                with contextlib.redirect_stdout(io.StringIO()) as output:
                    trial.table(work, argparse.Namespace(limit=200))
                return output.getvalue()

            with mock.patch.object(trial, "read_ledger", side_effect=read_then_finish) as read:
                first = render()
            self.assertIn("| s1 |", first)
            self.assertNotIn("| s2 |", first)
            self.assertNotIn("`DONE`", first)
            read.assert_called_once_with(work)

            second = render()
            self.assertIn("| s1 |", second)
            self.assertIn("| s2 |", second)
            self.assertIn("`DONE` named s2", second)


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
        self.spool = trial.open_out(self.work, "submit")
        self.addCleanup(os.close, self.spool)
        self.args = argparse.Namespace(once=False, timeout=1, poll=0)

    def submit(self, name, **files):
        directory = self.work / "out" / "submit" / name
        directory.mkdir()
        for file, data in (files or {"routed.def": b"DEF\n", "output.v": b"v\n"}).items():
            (directory / file.replace("_", ".")).write_bytes(data)
        return directory

    def report(self, name):
        return json.loads((self.work / "reports" / name / "report.json").read_text())

    def judge_with(self, tool, name="0001"):
        with mock.patch.object(trial, "sandbox", tool):
            return trial.judge_one(self.work, name, self.spool, "image", 60)

    def test_a_linked_directory_is_no_submission(self):
        (self.work / "elsewhere").mkdir()
        (self.work / "out" / "submit" / "0001").symlink_to(self.work / "elsewhere")
        self.assertEqual(trial.pending(self.work, self.spool, set()), [])

    def test_a_linked_spool_is_not_followed(self):
        (self.work / "out" / "submit").rmdir()
        (self.work / "out" / "submit").symlink_to(self.work / "inputs")
        with self.assertRaises(OSError):
            trial.open_out(self.work, "submit")

    def test_snapshot_uses_the_spool_opened_for_discovery(self):
        submission = self.submit("0001")
        pending = trial.pending

        def move_spool(work, spool, judged):
            found = pending(work, spool, judged)
            submission.parent.rename(self.work / "original")
            submission.parent.mkdir()
            self.submit("0001", routed_def=b"replacement DEF", output_v=b"replacement Verilog")
            return found

        self.args.once = True
        with mock.patch.object(trial, "pending", move_spool), mock.patch.object(trial, "sandbox", return_value=2):
            trial.judge(self.work, "image", self.args)
        self.assertEqual((self.work / "frozen" / "0001" / "routed.def").read_bytes(), b"DEF\n")

    def test_a_linked_completion_file_is_not_read(self):
        (self.work / "out" / "DONE").symlink_to(self.work / "inputs" / "request.json")
        self.assertIsNone(trial.done_marker(self.work))

    def test_an_oversized_completion_marker_is_invalid(self):
        (self.work / "out" / "DONE").write_text("x" * (trial.MAX_DONE + 1))
        with self.assertRaisesRegex(SystemExit, "incomplete run"):
            trial.judge(self.work, "image", self.args)
        done, = trial.recorded(self.work, "done")
        self.assertIsNone(done["id"])
        self.assertFalse(done["judged"])

    def test_a_file_over_its_limit_is_refused_and_not_kept(self):
        self.submit("0001")
        with mock.patch.dict(trial.LIMITS, {"routed.def": 3}):
            record = self.judge_with(None)
        self.assertEqual(record["reason"], "routed.def is larger than 3 bytes")
        self.assertFalse((self.work / "frozen" / "0001" / "routed.def").exists())

    def test_names_cannot_collide_with_snapshot_records(self):
        for name in ("0001", "0001.json"):
            self.submit(name)
            trial.freeze(self.spool, self.work / "frozen" / name)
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

    def test_restart_scores_the_host_snapshot_even_when_the_spool_is_gone(self):
        spool = self.submit("0001").parent
        trial.freeze(self.spool, self.work / "frozen" / "0001")
        spool.rename(self.work / "withdrawn")
        (self.work / "out" / "DONE").write_text("0001\n")

        def tools(image, scratch, references, command, timeout):
            if command[0] == "ariadne-check":
                (scratch / "report.json").write_text(json.dumps({"verdict": FAIL, "gates": [], "metrics": []}))
            return 1

        with mock.patch.object(trial, "sandbox", side_effect=tools):
            trial.judge(self.work, "image", self.args)
            trial.judge(self.work, "image", self.args)
        record, = trial.recorded(self.work, "submission")
        self.assertEqual(record["files"]["routed.def"]["bytes"], 4)
        self.assertEqual((record["id"], record["level"]), ("0001", "L1"))
        self.assertEqual(self.report("0001")["verdict"], FAIL)
        done, = trial.recorded(self.work, "done")
        self.assertTrue(done["judged"])

    def test_a_second_judge_leaves_the_active_judges_work_alone(self):
        self.submit("0001")
        lock = os.open(self.work / "judge", trial.NO_FOLLOW_DIR)
        self.addCleanup(os.close, lock)
        fcntl.flock(lock, fcntl.LOCK_EX)
        with self.assertRaisesRegex(SystemExit, "another judge is active"):
            trial.judge(self.work, "image", self.args)
        self.assertEqual(trial.read_ledger(self.work), [])

    def test_done_with_unknown_or_unscored_id_leaves_an_incomplete_run(self):
        self.submit("0001", output_v=b"module top; endmodule\n")
        self.args.once = True
        trial.judge(self.work, "image", self.args)
        for name in ("0001", "missing", ""):
            with self.subTest(name=name):
                (self.work / "out" / "DONE").write_text(name + "\n")
                self.args.once = False
                with self.assertRaisesRegex(SystemExit, "incomplete run"):
                    trial.judge(self.work, "image", self.args)
                done, = trial.recorded(self.work, "done")
                self.assertEqual(done["id"], name or None)
                self.assertFalse(done["judged"])
                (self.work / "ledger.jsonl").write_text(
                    json.dumps(trial.recorded(self.work, "submission")[0]) + "\n"
                )

    def test_a_row_cut_short_does_not_hide_the_next(self):
        (self.work / "ledger.jsonl").write_text('{"record": "submis')
        trial.append(self.work, {"record": "done", "id": "1"})
        self.assertEqual(trial.read_ledger(self.work), [{"record": "done", "id": "1"}])

    def test_what_arrives_before_done_is_judged_before_the_run_closes(self):
        self.submit("0001")
        judged = []

        def judge_one(work, name, spool, image, timeout):
            if not judged:
                self.submit("0002")
                (self.work / "out" / "DONE").write_text("0002\n")
            judged.append(name)
            return {"record": "submission", "id": name, "level": "L1"}

        with mock.patch.object(trial, "judge_one", judge_one):
            trial.judge(self.work, "image", self.args)
        self.assertEqual(judged, ["0001", "0002"])
        self.assertEqual(trial.recorded(self.work, "done")[0]["judged"], True)


class Supervise(unittest.TestCase):
    def run_it(self, usage, meter=None, **overrides):
        """`usage` answers `tokens.usage` (store) or `tokens.metered` (proxy meter)."""
        args = argparse.Namespace(container="c", limit=10**9, cap=100, store=Path("/s"), session=["x"], meter=meter,
                                  directory=[], grace=0, poll=0)
        vars(args).update(overrides)
        started = subprocess.CompletedProcess([], 0, "2026-01-01T00:00:00.123456789Z\n", "")
        with tempfile.TemporaryDirectory() as temp, \
                mock.patch.object(trial.subprocess, "run", return_value=started), \
                mock.patch.object(trial, "running", return_value=True), \
                mock.patch.object(trial, "stop", side_effect=[False, True]) as stop, \
                mock.patch.object(trial.tokens, "usage", usage), mock.patch.object(trial.tokens, "metered", usage):
            work = Path(temp)
            (work / "out").mkdir()
            trial.supervise(work, args)
            self.assertEqual(stop.call_count, 2)  # recorded only once it is stopped
            record, = trial.recorded(work, "stopped")
            if record["reason"] == "accounting unavailable":
                self.assertIsNone(record["credits"])
            return record["reason"]

    def test_the_cap_stops_the_run_with_nothing_submitted(self):
        report = {"sessions": 1, "turns": 3, "incomplete_turns": 0, "credits": {"glm-5.4": 125.0}}
        self.assertEqual(self.run_it(lambda *a: report, limit=10**12), "credit cap")
        self.assertEqual(self.run_it(lambda *a: report, meter=Path("/m"), limit=10**12), "credit cap")

    def test_the_meter_stops_the_run_and_is_named_in_the_record(self):
        report = {"sessions": 1, "turns": 3, "incomplete_turns": 0, "credits": {"glm-5.4": 125.0}}
        args = argparse.Namespace(container="c", limit=10**12, cap=100, store=None, session=[], meter=Path("/m"),
                                  directory=[], grace=0, poll=0)
        started = subprocess.CompletedProcess([], 0, "2026-01-01T00:00:00.123456789Z\n", "")
        with tempfile.TemporaryDirectory() as temp, \
                mock.patch.object(trial.subprocess, "run", return_value=started), \
                mock.patch.object(trial, "running", return_value=True), \
                mock.patch.object(trial, "stop", return_value=True), \
                mock.patch.object(trial.tokens, "metered", return_value=report) as metered, \
                mock.patch.object(trial.tokens, "usage") as usage:
            work = Path(temp)
            (work / "out").mkdir()
            trial.supervise(work, args)
            record, = trial.recorded(work, "stopped")
        self.assertEqual((record["reason"], record["credits"], record["metered_by"]), ("credit cap", 125.0, "proxy"))
        self.assertEqual(metered.call_args.args[0], Path("/m"))
        usage.assert_not_called()

    def test_unknown_accounting_stops_the_run(self):
        for report in ({"sessions": 0, "turns": 0, "incomplete_turns": 0, "credits": {}},
                       {"sessions": 1, "turns": 1, "incomplete_turns": 0, "credits": {"other": None}}):
            self.assertEqual(self.run_it(lambda *a, r=report: r, limit=10**12), "accounting unavailable")

    def test_accounting_cannot_become_incomplete_after_metering_starts(self):
        known = {"sessions": 1, "turns": 1, "incomplete_turns": 0, "credits": {"glm-5.4": 0.46}}
        incomplete = {**known, "incomplete_turns": 1}
        usage = mock.Mock(side_effect=[known, incomplete])
        self.assertEqual(self.run_it(usage, grace=10**12), "accounting unavailable")
        self.assertEqual(usage.call_count, 2)

    def test_a_failed_read_after_metering_starts_ends_the_run(self):
        known = {"sessions": 1, "turns": 1, "incomplete_turns": 0, "credits": {"glm-5.4": 0.46}}
        usage = mock.Mock(side_effect=[known, OSError("store unavailable")])
        self.assertEqual(self.run_it(usage, grace=10**12), "accounting unavailable")

    def test_the_deadline_stops_the_run(self):
        self.assertEqual(self.run_it(None, cap=None, limit=1), "time limit")

    def test_the_record_waits_for_a_turn_still_being_read(self):
        flowing = {"sessions": 1, "turns": 1, "incomplete_turns": 0, "in_flight": 1, "credits": {"glm-5.4": 10.0}}
        drained = {"sessions": 1, "turns": 2, "incomplete_turns": 0, "in_flight": 0, "credits": {"glm-5.4": 14.0}}
        args = argparse.Namespace(container="c", limit=1, cap=100, store=None, session=[], meter=Path("/m"),
                                  directory=[], grace=0, poll=0)
        started = subprocess.CompletedProcess([], 0, "2026-01-01T00:00:00.123456789Z\n", "")
        with tempfile.TemporaryDirectory() as temp, \
                mock.patch.object(trial.subprocess, "run", return_value=started), \
                mock.patch.object(trial, "running", return_value=True), \
                mock.patch.object(trial, "stop", return_value=True), \
                mock.patch.object(trial.tokens, "metered", side_effect=[flowing, flowing, drained]) as metered:
            work = Path(temp)
            (work / "out").mkdir()
            trial.supervise(work, args)
            record, = trial.recorded(work, "stopped")
        self.assertEqual((record["reason"], record["credits"]), ("time limit", 14.0))
        self.assertGreaterEqual(metered.call_count, 3)

    def test_a_cap_names_where_it_is_counted(self):
        command = [sys.executable, str(Path(trial.__file__)), "supervise", "--work", "/w", "--container", "c",
                   "--limit", "1", "--cap", "5"]
        for extra in ([], ["--store", "/s"], ["--session", "x"]):
            with self.subTest(extra=extra):
                refused = subprocess.run([*command, *extra], capture_output=True, text=True)
                self.assertEqual(refused.returncode, 2)
                self.assertIn("--cap needs --meter", refused.stderr)
        accepted = subprocess.run([*command, "--meter", "/m"], capture_output=True, text=True)
        self.assertNotIn("--cap needs", accepted.stderr)


class Pins(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        for directory in ("inputs", "copy"):
            (self.root / directory).mkdir()
            (self.root / directory / "input.v").write_bytes(b"netlist")
            (self.root / directory / "request.json").write_bytes(b'{"top":"serv"}\n')
        inputs = self.root / "inputs"
        (inputs / "pins.json").write_text(json.dumps({
            "files": {name: trial.digest(inputs / name) for name in ("input.v", "request.json")},
        }))
        shutil.copyfile(inputs / "pins.json", self.root / "copy" / "pins.json")

    def test_the_agents_copy_is_checked_too(self):
        inputs, copy = self.root / "inputs", self.root / "copy"
        self.assertEqual(trial.check_inputs(inputs, copy), ["input.v", "request.json"])
        (copy / "extra").write_bytes(b"x")
        with self.assertRaises(SystemExit):
            trial.check_inputs(inputs, copy)
        os.unlink(copy / "extra")
        (copy / "input.v").write_bytes(b"other")
        with self.assertRaises(SystemExit):
            trial.check_inputs(inputs, copy)

    def test_the_agents_copy_requires_both_metadata_files(self):
        inputs, copy = self.root / "inputs", self.root / "copy"
        for name in ("pins.json", "request.json"):
            with self.subTest(name=name):
                (copy / name).unlink()
                with self.assertRaisesRegex(SystemExit, name):
                    trial.check_inputs(inputs, copy)
                (copy / name).write_text("{}\n")
                with self.assertRaisesRegex(SystemExit, name):
                    trial.check_inputs(inputs, copy)
                shutil.copyfile(inputs / name, copy / name)

    def test_a_changed_request_cannot_be_replaced_in_both_copies(self):
        inputs, copy = self.root / "inputs", self.root / "copy"
        for directory in (inputs, copy):
            (directory / "request.json").write_text('{"top":"another"}\n')
        with self.assertRaisesRegex(SystemExit, "SHA-256 differs.*request.json"):
            trial.check_inputs(inputs, copy)

    def test_stage_preserves_the_receipted_request_and_refuses_changed_bytes(self):
        baseline = self.root / "baseline"
        source = baseline / "serv" / "submission"
        source.mkdir(parents=True)
        pdk = self.root / "pdk"
        pdk.mkdir()
        pdk_files = {}
        for name in trial.INPUTS:
            (source / name).write_text(name + "\n")
            if name in ("tech.lef", "cells.lef", "cells.lib"):
                shutil.copyfile(source / name, pdk / name)
                pdk_files[name] = {"path": name, "sha256": trial.digest(pdk / name)}
        request = trial.checker.request("serv")
        request["metrics"]["sta"]["clock_period_ns"] = 10
        request_bytes = json.dumps(request).encode() + b"\n"
        (source / "request.json").write_bytes(request_bytes)
        receipt = {"sha256": {path.name: trial.digest(path) for path in source.iterdir()}}
        (source.parent / "baseline.json").write_text(json.dumps(receipt))
        gds = pdk / "cells.gds"
        gds.write_bytes(b"GDS")
        manifest = {"designs": {"serv": {"top": "serv"}}, "pdk": {"name": "pdk", "files": pdk_files}}
        with mock.patch.object(trial.checker, "MANIFEST", manifest), \
                mock.patch.object(trial.checker, "pdk_root", return_value=self.root), \
                mock.patch.object(trial, "library_gds", return_value=gds):
            work = self.root / "trial"
            trial.stage("serv", work, baseline)
            self.assertEqual((work / "inputs" / "request.json").read_bytes(), request_bytes)
            self.assertEqual(trial.request(work / "inputs", False)["metrics"]["sta"]["clock_period_ns"], 10)
            self.assertIn("request.json", trial.check_inputs(work / "inputs"))
            with self.assertRaisesRegex(SystemExit, "fresh trial directory"):
                trial.stage("serv", work, baseline)
            for name in ("request.json", "input.v"):
                with self.subTest(name=name):
                    original = (source / name).read_bytes()
                    (source / name).write_bytes(b"changed")
                    unstaged = self.root / ("changed-" + name)
                    with self.assertRaisesRegex(SystemExit, name):
                        trial.stage("serv", unstaged, baseline)
                    self.assertEqual(list(unstaged.iterdir()), [])
                    (source / name).write_bytes(original)


class Workspace(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.work = self.root / "work"
        self.repo = self.root / "fixture"
        self.container = Path(trial.__file__).with_name("container.sh")
        (self.work / "inputs").mkdir(parents=True)
        subprocess.run(["git", "init", "-q", str(self.repo)], check=True)
        (self.repo / "README.md").write_text("# Fixture\n")
        subprocess.run(["git", "-C", str(self.repo), "add", "README.md"], check=True)
        subprocess.run(["git", "-C", str(self.repo), "-c", "user.name=trial",
                        "-c", "user.email=trial@localhost", "commit", "-qm", "fixture"], check=True)

    def workspace(self):
        return subprocess.run(["bash", self.container, "workspace", "--work", self.work,
                               "--repo", self.repo, "--commit", "HEAD"], capture_output=True, text=True)

    def test_an_operator_stop_closes_admission_before_it_stops_the_agent(self):
        meter = self.root / "meter"
        meter.mkdir()
        budget = trial.Budget(meter)
        budget.create(10)
        seen = self.root / "seen"
        # `docker exec` runs budget.py here; stopping the agent notes the reason then on record.
        docker = self.root / "bin" / "docker"
        docker.parent.mkdir()
        docker.write_text(f"""#!{sys.executable}
import subprocess, sys
sys.path.insert(0, {str(self.container.parent)!r})
from budget import Budget
args = sys.argv[1:]
if args[0] == "inspect":
    print(10)
elif args[0] == "exec":
    sys.exit(subprocess.run([sys.executable, {str(self.container.with_name("budget.py"))!r},
                             {str(meter)!r}, args[-1]]).returncode)
else:
    with open({str(seen)!r}, "a") as log:
        print(args[-1], Budget({str(meter)!r}).state()["reason"], file=log)
""")
        docker.chmod(0o755)
        stopped = subprocess.run(["bash", self.container, "stop", "trial"], capture_output=True, text=True,
                                 env={**os.environ, "PATH": f"{docker.parent}{os.pathsep}{os.environ['PATH']}"})
        self.assertEqual(stopped.returncode, 0, stopped.stderr)
        self.assertEqual(seen.read_text().splitlines(), ["trial operator stop", "trial-proxy operator stop"])

    def test_workspace_cannot_be_replaced_after_it_is_prepared(self):
        prepared = self.workspace()
        self.assertEqual(prepared.returncode, 0, prepared.stderr)
        self.assertNotEqual(self.workspace().returncode, 0)
        self.assertEqual((self.work / "workspace" / "ariadne-pnr" / "README.md").read_text(), "# Fixture\n")

    def test_workspace_and_start_refuse_old_evidence(self):
        self.assertEqual(self.workspace().returncode, 0)
        done = self.work / "out" / "DONE"
        done.parent.mkdir()
        done.write_text("0001\n")
        report = self.work / "reports" / "0001" / "report.json"
        report.parent.mkdir(parents=True)
        report.write_text("{}\n")
        start = subprocess.run(["bash", self.container, "start", "--work", self.work, "--name", "trial",
                                "--image", "fixture", "--limit", "1"], capture_output=True, text=True)
        self.assertIn("already holds trial evidence", start.stderr)
        self.assertNotEqual(start.returncode, 0)
        # Even without the old workspace, its run evidence reserves the directory.
        (self.work / "workspace").rename(self.work / "old-workspace")
        self.assertIn("already holds trial evidence", self.workspace().stderr)
        self.assertEqual(report.read_text(), "{}\n")
        self.assertEqual(done.read_text(), "0001\n")

    def test_the_agent_runs_only_on_a_network_with_the_proxy(self):
        self.workspace()
        start = subprocess.run(["bash", self.container, "start", "--work", self.work, "--name", "trial",
                                "--image", "fixture", "--limit", "1", "--agent"], capture_output=True, text=True)
        self.assertEqual(start.returncode, 2)
        self.assertIn("--agent needs --network", start.stderr)
        self.assertFalse((self.work / "started").exists())
        self.assertFalse(subprocess.run(["docker", "inspect", "trial"], capture_output=True).returncode == 0)

    def test_a_network_with_a_route_out_is_refused(self):
        self.workspace()
        docker = self.work / "bin" / "docker"
        docker.parent.mkdir()
        docker.write_text("#!/bin/sh\necho false\n")
        docker.chmod(0o755)
        start = subprocess.run(["bash", self.container, "start", "--work", self.work, "--name", "trial",
                                "--image", "fixture", "--limit", "1", "--network", "bridge", "--agent"],
                               capture_output=True, text=True,
                               env={**os.environ, "PATH": f"{docker.parent}{os.pathsep}{os.environ['PATH']}"})
        self.assertEqual(start.returncode, 2)
        self.assertIn("not an internal network", start.stderr)
        self.assertFalse((self.work / "started").exists())

    def test_networked_cap_requires_the_proxys_own_fresh_budget(self):
        self.assertEqual(self.workspace().returncode, 0)
        meter = self.work / "meter"
        meter.mkdir()
        docker = self.work / "docker"
        docker.write_text("""#!/bin/sh
case "$*" in
    *Internal*) echo true ;;
    *Containers*) echo trial-proxy ;;
    *Mounts*) echo "134000 $FIXTURE_METER" ;;
    *) exit 1 ;;
esac
""")
        docker.chmod(0o755)
        command = ["bash", self.container, "start", "--work", self.work, "--name", "trial", "--image",
                   "fixture", "--limit", "86400", "--network", "fixture", "--agent", "--meter", str(meter)]
        env = {**os.environ, "PATH": f"{self.work}{os.pathsep}{os.environ['PATH']}", "FIXTURE_METER": str(meter)}
        for cap, error in (("100", "must match the running proxy"), ("134000", "no matching fresh hard cap")):
            refused = subprocess.run([*command, "--cap", cap], env=env, capture_output=True, text=True)
            self.assertNotEqual(refused.returncode, 0)
            self.assertIn(error, refused.stderr)
            self.assertFalse((self.work / "started").exists())


if __name__ == "__main__":
    unittest.main()
