import datetime
import json
import sqlite3
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import tokens  # noqa: E402

T0 = datetime.datetime(2026, 12, 25, 19, 0, tzinfo=datetime.timezone.utc)


def at(minutes):
    return int((T0 + datetime.timedelta(minutes=minutes)).timestamp() * 1000)


def rfc(minutes):
    return (T0 + datetime.timedelta(minutes=minutes)).isoformat().replace("+00:00", "Z")


class Store(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.store = Path(self.temp.name)
        self.db = sqlite3.connect(self.store / "opencode.db")
        self.db.execute("create table session (id text primary key, directory text)")
        self.db.execute("create table message (id text primary key, session_id text, time_created integer, data text)")

    def session(self, name, directory):
        self.db.execute("insert into session values (?, ?)", (name, directory))

    def turn(self, session, created, model="glm-5.4", role="assistant", total=True, completed=False, **token):
        full = {"input": 0, "output": 0, "reasoning": 0, "cache": {"read": 0, "write": 0}, **token}
        if total:
            full["total"] = full["input"] + full["output"] + full["reasoning"] + full["cache"]["read"]
        data = {"role": role, "modelID": model, "tokens": full, "time": {"created": created}}
        if completed:
            data["time"]["completed"] = created + 1
        self.db.execute(
            "insert into message values (?, ?, ?, ?)",
            (f"m{created}{session}{role}", session, created, json.dumps(data)),
        )

    def usage(self, sessions=(), directories=(), since=rfc(0), until=None):
        self.db.commit()
        return tokens.usage(self.store, sessions, directories, since, until)


class Usage(Store):
    def test_turns_are_summed_by_class_in_the_window(self):
        self.session("s1", "/work")
        self.session("s2", "/elsewhere")
        self.turn("s1", at(1), input=100, output=10, reasoning=5, cache={"read": 900, "write": 0})
        self.turn("s1", at(2), input=200, output=20, cache={"read": 0, "write": 50})
        self.turn("s1", at(3), role="user", input=999)
        self.turn("s1", at(4), input=7)  # the past: excluded by `until`
        self.turn("s2", at(1), input=500)  # another directory
        self.turn("s1", at(-5), input=400)  # before the window
        report = self.usage(sessions=["s1"], since=rfc(0), until=rfc(3))
        self.assertEqual(report["turns"], 2)
        self.assertEqual(report["sessions"], 1)
        self.assertEqual(report["tokens"], {"input": 300, "cache_read": 900, "cache_write": 50, "output": 30, "reasoning": 5})
        self.assertEqual(list(report["by_model"]), ["glm-5.4"])

    def test_by_directory(self):
        self.session("s1", "/work")
        self.session("s2", "/work")
        self.turn("s1", at(1), input=1)
        self.turn("s2", at(1), input=2)
        self.assertEqual(self.usage(directories=["/work"])["tokens"]["input"], 3)
        self.assertEqual(self.usage(directories=["/other"])["tokens"]["input"], 0)

    def test_a_turn_in_progress_can_have_no_tokens_yet(self):
        self.session("s1", "/work")
        self.turn("s1", at(1))
        report = self.usage(sessions=["s1"])
        self.assertEqual((report["turns"], report["tokens"]["input"]), (0, 0))
        self.assertEqual(report["incomplete_turns"], 0)

    def test_a_completed_turn_without_a_total_still_counts_toward_the_cap(self):
        self.session("s1", "/work")
        self.turn("s1", at(1), input=1000, completed=True)
        self.turn("s1", at(2), input=1_000_000, output=1000, total=False, completed=True)
        report = self.usage(sessions=["s1"])
        self.assertEqual(report["turns"], 2)
        self.assertEqual(report["incomplete_turns"], 0)
        self.assertAlmostEqual(report["credits"]["glm-5.4"], 462.06)

    def test_a_completed_turn_can_leave_an_incomplete_meter(self):
        self.session("s1", "/work")
        self.turn("s1", at(1), input=1000, completed=True)
        self.turn("s1", at(2), total=False, completed=True)
        self.turn("s1", at(3), input=1000, output=None, total=False, completed=True)
        report = self.usage(sessions=["s1"])
        self.assertEqual(report["turns"], 1)
        self.assertEqual(report["incomplete_turns"], 2)
        self.assertAlmostEqual(report["credits"]["glm-5.4"], 0.46)

    def test_nothing_named_is_refused(self):
        with self.assertRaises(SystemExit):
            self.usage()


class Credits(Store):
    def test_the_plan_weights_and_the_divisor(self):
        # (100 input x 4.6 + 900 cached x 1.1 + (10 output + 5 reasoning) x 16) / 10,000
        self.assertEqual(tokens.credits({"input": 100, "cache_read": 900, "cache_write": 0, "output": 10, "reasoning": 5}, "glm-5.4"), 0.169)
        self.assertAlmostEqual(tokens.credits({"input": 1, "cache_read": 0, "cache_write": 0, "output": 0, "reasoning": 0}, "glm-5.4"), 0.00046)

    def test_a_model_without_weights_gets_no_estimate(self):
        self.assertIsNone(tokens.credits({"input": 1, "cache_read": 0, "cache_write": 0, "output": 0, "reasoning": 0}, "glm-5.4-flash"))
        self.session("s1", "/work")
        self.turn("s1", at(1), model="other", input=100)
        self.assertIsNone(self.usage(sessions=["s1"])["credits"]["other"])


if __name__ == "__main__":
    unittest.main()
