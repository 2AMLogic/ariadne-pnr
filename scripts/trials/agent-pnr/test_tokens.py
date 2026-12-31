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


class Classes(unittest.TestCase):
    def test_openai_usage_follows_the_stores_arithmetic(self):
        usage = {"prompt_tokens": 1200, "completion_tokens": 40, "total_tokens": 1240,
                 "prompt_tokens_details": {"cached_tokens": 1000}, "completion_tokens_details": {"reasoning_tokens": 12}}
        # 1200 prompt, 1000 of them cached: 200 uncached. 40 completion, 12 of them reasoning: 28 the rest.
        self.assertEqual(tokens.classes(usage), {"input": 200, "cache_read": 1000, "cache_write": 0, "output": 28, "reasoning": 12})
        bare = {"prompt_tokens": 7, "completion_tokens": 3}
        self.assertEqual(tokens.classes(bare), {"input": 7, "cache_read": 0, "cache_write": 0, "output": 3, "reasoning": 0})
        self.assertAlmostEqual(tokens.credits(tokens.classes(usage), "glm-5.4"), (200 * 4.6 + 1000 * 1.1 + 40 * 16) / 10_000)

    def test_anthropic_usage_is_read_too(self):
        usage = {"input_tokens": 200, "output_tokens": 40, "cache_read_input_tokens": 1000, "cache_creation_input_tokens": 50}
        self.assertEqual(tokens.classes(usage), {"input": 200, "cache_read": 1000, "cache_write": 50, "output": 40, "reasoning": 0})

    def test_a_missing_or_malformed_count_is_no_class(self):
        for usage in (None, {}, {"prompt_tokens": 10}, {"prompt_tokens": "10", "completion_tokens": 1},
                      {"prompt_tokens": 10, "completion_tokens": 1, "prompt_tokens_details": "x"},
                      {"prompt_tokens": 10, "completion_tokens": 1, "prompt_tokens_details": {"cached_tokens": None}},
                      {"prompt_tokens": 10, "completion_tokens": -1}):
            with self.subTest(usage=usage):
                self.assertIsNone(tokens.classes(usage))


class Metered(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.meter = Path(self.temp.name)

    def row(self, minutes, **row):
        with open(self.meter / "meter.jsonl", "a") as stream:
            stream.write(json.dumps({"at": rfc(minutes), "turn": True, "status": 200, "ended": "done",
                                     "model": "glm-5.4", **row}) + "\n")

    def usage(self, **usage):
        return {"prompt_tokens": usage.get("prompt", 100), "completion_tokens": usage.get("completion", 10),
                "prompt_tokens_details": {"cached_tokens": usage.get("cached", 900)},
                "completion_tokens_details": {"reasoning_tokens": usage.get("reasoning", 5)}}

    def test_rows_are_summed_by_class_in_the_window(self):
        self.row(1, usage=self.usage())
        self.row(2, usage=self.usage(prompt=200, cached=0, completion=20, reasoning=0))
        self.row(3, turn=False, path="/models")
        self.row(4, usage=self.usage(prompt=7))
        self.row(-5, usage=self.usage(prompt=400))
        report = tokens.metered(self.meter, rfc(0), rfc(3))
        # The first row's prompt is 900 cached tokens and 100 others; the second's are all uncached.
        self.assertEqual(report["tokens"], {"input": 200, "cache_read": 900, "cache_write": 0, "output": 25, "reasoning": 5})
        self.assertEqual((report["turns"], report["sessions"], report["incomplete_turns"]), (2, 1, 0))
        self.assertAlmostEqual(report["credits"]["glm-5.4"], (200 * 4.6 + 900 * 1.1 + 30 * 16) / 10_000)

    def test_a_reported_usage_counts_whatever_the_path(self):
        self.row(1, turn=False, path="/videos/generations", usage=self.usage())
        report = tokens.metered(self.meter, rfc(0), None)
        self.assertEqual((report["turns"], report["in_flight"], report["tokens"]["cache_read"]), (1, 0, 900))
        # Not a turn, so there are no bytes to bound it by: its cost is unknown.
        self.row(2, turn=False, usage={"total_tokens": 5}, request_bytes=10, output_bytes=0)
        report = tokens.metered(self.meter, rfc(0), None)
        self.assertEqual((report["bounded_turns"], report["incomplete_turns"]), (0, 1))

    def test_a_row_that_is_no_object_is_skipped(self):
        (self.meter / "meter.jsonl").write_text('[1]\n"x"\nnull\n')
        self.assertEqual(tokens.metered(self.meter, rfc(0), None)["turns"], 0)

    def test_an_answered_turn_without_a_readable_usage_is_incomplete(self):
        self.row(1)
        self.row(2, usage=None)
        self.row(3, ended="upstream")
        self.row(4, ended="client")
        self.row(5, usage={"prompt_tokens": 1})
        report = tokens.metered(self.meter, rfc(0), None)
        self.assertEqual((report["turns"], report["incomplete_turns"]), (0, 5))

    def test_a_turn_read_whole_counts_whatever_became_of_the_harness_afterwards(self):
        self.row(1, ended="client", usage=self.usage())
        self.row(2, ended="closed", usage=self.usage())
        report = tokens.metered(self.meter, rfc(0), None)
        self.assertEqual((report["turns"], report["incomplete_turns"]), (2, 0))

    def test_a_turn_answered_without_its_usage_is_counted_at_its_upper_bound(self):
        self.row(1, usage=None, request_bytes=1000, output_bytes=50)
        report = tokens.metered(self.meter, rfc(0), None)
        self.assertEqual((report["turns"], report["bounded_turns"], report["incomplete_turns"]), (0, 1, 0))
        self.assertEqual(report["tokens"], {"input": 1000, "cache_read": 0, "cache_write": 0, "output": 50, "reasoning": 0})
        self.assertAlmostEqual(report["credits"]["glm-5.4"], (1000 * 4.6 + 50 * 16) / 10_000)

    def test_cut_bound_uses_only_an_observed_matching_turn_in_the_window(self):
        self.row(1, id=1, request_bytes=1000, output_bytes=50)
        self.row(2, id=2, extends_cut_turn=1, usage=self.usage(prompt=800, cached=750))
        for since, until, expected in ((0, 2, 1000), (0, 3, 850), (2, 3, 50)):
            with self.subTest(since=since, until=until):
                report = tokens.metered(self.meter, rfc(since), rfc(until))
                self.assertEqual(report["tokens"]["input"], expected)
                self.assertEqual(report["by_model"]["glm-5.4"]["input"], expected)
        self.assertAlmostEqual(report["credits"]["glm-5.4"], (50 * 4.6 + 750 * 1.1 + 10 * 16) / 10_000)

    def test_only_the_last_of_two_consecutive_cuts_can_be_revised(self):
        self.row(1, id=1, request_bytes=1000, output_bytes=12)
        self.row(2, id=2, extends_cut_turn=1, request_bytes=1100, output_bytes=15)
        self.row(3, id=3, extends_cut_turn=2, usage=self.usage(prompt=500, cached=475))
        report = tokens.metered(self.meter, rfc(0), None)
        self.assertEqual((report["bounded_turns"], report["turns"]), (2, 1))
        self.assertEqual(report["tokens"]["input"], 1000 + 500 + 25)
        self.assertEqual(report["tokens"]["output"], 12 + 15 + 5)

    def test_fallback_when_followup_is_unlinked_unpriced_or_a_looser_bound(self):
        self.row(1, id=1, request_bytes=1000, output_bytes=50)
        self.row(2, id=2, usage=self.usage(prompt=40, cached=0))
        self.row(3, id=3, request_bytes=100, output_bytes=5)
        self.row(4, id=4, extends_cut_turn=3, usage=self.usage(prompt=200, cached=200))
        self.row(5, id=5, request_bytes=500, output_bytes=0)
        self.row(6, id=6, extends_cut_turn=5, status=429)
        self.row(7, id=7, request_bytes=300, output_bytes=10)
        self.row(8, id=8, extends_cut_turn=7, usage=self.usage(prompt=2, cached=0), model="other")
        result = tokens.metered(self.meter, rfc(0), None)
        self.assertEqual(result["by_model"]["glm-5.4"]["input"], 1940)
        self.assertEqual(result["bounded_turns"], 4)

    def test_a_turn_in_flight_has_no_tokens_yet(self):
        self.row(1, event="start", id=1, turn=None, status=None, ended=None)
        report = tokens.metered(self.meter, rfc(0), None)
        self.assertEqual((report["turns"], report["incomplete_turns"], report["in_flight"]), (0, 0, 1))
        self.row(2, id=1, usage=self.usage())
        report = tokens.metered(self.meter, rfc(0), None)
        self.assertEqual((report["turns"], report["incomplete_turns"], report["in_flight"]), (1, 0, 0))

    def test_a_turn_the_model_refused_spent_nothing(self):
        self.row(1, status=429)
        self.row(2, status=None, ended="upstream")
        self.row(3, status=502)
        report = tokens.metered(self.meter, rfc(0), None)
        self.assertEqual((report["turns"], report["incomplete_turns"], report["failed_turns"]), (0, 0, 3))
        self.assertEqual(report["tokens"]["input"], 0)

    def test_a_request_the_proxy_refused_is_listed_and_not_counted(self):
        self.row(1, refused="not under the model's path", path="/v1/x")
        report = tokens.metered(self.meter, rfc(0), None)
        self.assertEqual(report["refused"], [{"at": rfc(1), "path": "/v1/x", "reason": "not under the model's path"}])
        self.assertEqual(report["turns"], 0)

    def test_no_meter_is_no_session_and_a_cut_row_is_skipped(self):
        self.assertEqual(tokens.metered(self.meter, rfc(0), None)["sessions"], 0)
        (self.meter / "meter.jsonl").write_text('{"at": "2026-12-25T19:0')
        self.assertEqual(tokens.metered(self.meter, rfc(0), None)["sessions"], 0)

    def test_the_model_comes_from_the_response_or_the_request(self):
        self.row(1, usage=self.usage(), model=None, request={"model": "glm-5.4"})
        self.row(2, usage=self.usage(), model="glm-5.4-flash", request={})
        report = tokens.metered(self.meter, rfc(0), None)
        self.assertEqual(sorted(report["credits"]), ["glm-5.4", "glm-5.4-flash"])
        self.assertIsNone(report["credits"]["glm-5.4-flash"])


if __name__ == "__main__":
    unittest.main()
