"""Tests for score.py: the container command the checker runs under, and what
the digest of a merged GDS covers.

The files under fixtures/gds_dates are what KLayout 0.30.7 wrote in the image
pinned in container.sh; see the README there.

python3 -m unittest discover -s scripts/agentic-eda -p 'test_*.py'
"""

import argparse
import hashlib
import json
import os
import struct
import tempfile
import unittest
from unittest import mock

import score

HERE = os.path.dirname(os.path.abspath(__file__))
FIXTURES = os.path.join(HERE, "fixtures", "gds_dates")
HEADER, BGNLIB, LIBNAME, UNITS, ENDLIB = 0x00, 0x01, 0x02, 0x03, 0x04
BGNSTR, STRNAME, ENDSTR, BOUNDARY, LAYER, DATATYPE, XY, ENDEL = (
    0x05,
    0x06,
    0x07,
    0x08,
    0x0D,
    0x0E,
    0x10,
    0x11,
)
DATED = (BGNLIB, BGNSTR)


def date(second):
    """One GDS date: a moment on 2026-12-24, to the second."""
    return struct.pack(">6h", 2026, 12, 24, 6, 9, second)


def record(kind, body=b""):
    data_type = 0x02 if body else 0x00
    return struct.pack(">HBB", len(body) + 4, kind, data_type) + body


def box(x):
    """A closed box from (x, 0) to (x + 1000, 1000) on layer 1."""
    corners = ((x, 0), (x + 1000, 0), (x + 1000, 1000), (x, 1000), (x, 0))
    coordinates = [value for corner in corners for value in corner]
    return (
        record(BOUNDARY)
        + record(LAYER, b"\x00\x01")
        + record(DATATYPE, b"\x00\x00")
        + record(XY, struct.pack(">10i", *coordinates))
        + record(ENDEL)
    )


def library(modified=None, created=None, content=None):
    """One library holding one structure, each opened by its dated record."""
    modified = date(27) if modified is None else modified
    created = date(27) if created is None else created
    return (
        record(HEADER, b"\x02\x58")
        + record(BGNLIB, modified + modified)
        + record(LIBNAME, b"LIB\0")
        + record(UNITS, bytes(16))
        + record(BGNSTR, created + modified)
        + record(STRNAME, b"TOP\0")
        + (box(0) if content is None else content)
        + record(ENDSTR)
        + record(ENDLIB)
    )


def records(data):
    """The GDS records of a file as (record type, body) pairs."""
    offset, found = 0, []
    while offset < len(data):
        length, kind, _ = struct.unpack(">HBB", data[offset : offset + 4])
        found.append((kind, data[offset + 4 : offset + length]))
        offset += length
    return found


def dated_bytes(data):
    """Offsets of the bytes inside the BGNLIB and BGNSTR records."""
    inside, offset = set(), 0
    for kind, body in records(data):
        if kind in DATED:
            inside.update(range(offset + 4, offset + 4 + len(body)))
        offset += len(body) + 4
    return inside


class ContentDigestTest(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.path = os.path.join(directory.name, "top.gds")

    def write(self, data):
        with open(self.path, "wb") as handle:
            handle.write(data)
        return self.path

    def digest(self, data):
        return score.gds_content_sha256(self.write(data))

    def test_the_digest_is_of_the_file_with_its_dates_zeroed(self):
        zero = bytes(12)
        self.assertEqual(self.digest(library()), self.digest(library(zero, zero)))
        written = library()
        self.assertNotEqual(self.digest(written), hashlib.sha256(written).hexdigest())

    def test_the_dates_are_the_only_bytes_left_out(self):
        written = library()
        first, left_out = self.digest(written), dated_bytes(written)
        self.assertEqual(len(left_out), 48)
        for position in range(len(written)):
            changed = written[:position] + bytes([written[position] ^ 1])
            changed += written[position + 1 :]
            with self.subTest(position=position):
                try:
                    other = self.digest(changed)
                except ValueError:
                    other = None
                if position in left_out:
                    self.assertEqual(other, first)
                else:
                    self.assertNotEqual(other, first)

    def test_a_moved_box_changes_the_digest(self):
        self.assertNotEqual(
            self.digest(library()), self.digest(library(content=box(1)))
        )

    def test_a_file_that_is_not_records_is_refused(self):
        for name, data in (
            ("a truncated record", library()[:-3]),
            ("a header without its length", library() + b"\x00\x06"),
            ("a length below four", b"\x00\x03\x00\x02\x00\x06\x00\x02\x02\x58"),
            ("a record past the end", b"\x00\xff\x00\x02\x00\x06\x00\x02\x02\x58"),
        ):
            with self.subTest(name), self.assertRaises(ValueError):
                self.digest(data)

    def test_the_record_carries_the_digest_or_says_why_not(self):
        written = library()
        first = self.digest(written)
        entry = score.merged_digest(self.path)
        self.assertEqual(entry["status"], "verified")
        self.assertEqual(entry["content_sha256"], first)
        self.write(written[:-3])
        entry = score.merged_digest(self.path)
        self.assertEqual(entry["status"], "unverified")
        self.assertIn(f"byte {len(written) - 4}", entry["reason"])


class DrcProgressTest(unittest.TestCase):
    """The record of a KLayout run the time limit cut off.

    In batch mode KLayout names each statement of a deck as it starts it,
    with the line it reads; the earlier runs said only that the deck did not
    finish.
    """

    LOG = (
        "FEOL checks\n"
        '"polygons" in: FreePDK45.lydrc:42\n'
        "    Elapsed: 0.180s  Memory: 484.00M\n"
        '"width" in: FreePDK45.lydrc:129\n'
        "    Edge pairs: 0 (flat)  0 (hierarchical)\n"
        '"or" in: FreePDK45.lydrc:131\n'
    )

    def test_the_last_statement_named_is_where_the_run_stopped(self):
        self.assertEqual(
            score.drc_progress(self.LOG),
            {
                "status": "verified",
                "deck": "FreePDK45.lydrc",
                "statements": 3,
                "last": {"operation": "or", "line": 131},
            },
        )

    def test_a_log_without_a_statement_is_unverified(self):
        for text in ("", "OpenROAD 26Q3\n[WARNING] something\n"):
            with self.subTest(text=text):
                entry = score.drc_progress(text)
                self.assertEqual(entry["status"], "unverified")


class KLayoutWritesTest(unittest.TestCase):
    def read(self, name):
        with open(os.path.join(FIXTURES, name + ".gds"), "rb") as handle:
            return handle.read()

    def digest(self, name):
        return score.gds_content_sha256(os.path.join(FIXTURES, name + ".gds"))

    def assertDifferOnlyIn(self, kinds, first, second):
        """Two files with the same records, whose records of these types differ."""
        one, two = records(first), records(second)
        self.assertEqual([(k, len(b)) for k, b in one], [(k, len(b)) for k, b in two])
        self.assertEqual({k for (k, a), (_, b) in zip(one, two) if a != b}, set(kinds))

    def test_two_writes_of_one_layout_give_one_digest(self):
        first, second = self.read("dated_first"), self.read("dated_second")
        self.assertNotEqual(
            hashlib.sha256(first).hexdigest(), hashlib.sha256(second).hexdigest()
        )
        self.assertDifferOnlyIn(DATED, first, second)
        self.assertEqual(self.digest("dated_first"), self.digest("dated_second"))

    def test_a_moved_reference_changes_the_digest(self):
        self.assertDifferOnlyIn(
            DATED + (XY,), self.read("dated_first"), self.read("moved")
        )
        self.assertNotEqual(self.digest("dated_first"), self.digest("moved"))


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


class SummariseDrc(unittest.TestCase):
    """The one drc_summary.py command that all three deck paths run."""

    MOUNTS = [("ro", "/host/scripts", "/data/scripts")]

    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = directory.name

    def summarise(self, status, written):
        def stub(command, log_path):
            if written is not None:
                with open(os.path.join(self.root, "s.json"), "w") as handle:
                    json.dump(written, handle)
            return status

        with mock.patch.object(score, "run", side_effect=stub) as run:
            result = score.summarise_drc(
                self.MOUNTS, "/logs", self.root, "/guest", "r.lyrdb", "s.json", "s.log"
            )
        run.assert_called_once_with(
            score.container(
                self.MOUNTS,
                [
                    "python3",
                    "/data/scripts/drc_summary.py",
                    "--lyrdb",
                    "/guest/reports/r.lyrdb",
                    "--out",
                    "/guest/s.json",
                ],
            ),
            os.path.join("/logs", "s.log"),
        )
        return result

    def test_the_written_summary_is_returned(self):
        self.assertEqual(self.summarise(0, {"total": 3}), (0, {"total": 3}))

    def test_a_failed_run_returns_no_summary(self):
        self.assertEqual(self.summarise(1, {"total": 3}), (1, None))

    def test_a_run_that_writes_nothing_returns_no_summary(self):
        self.assertEqual(self.summarise(0, None), (0, None))


class OpenRoadLibraryTest(unittest.TestCase):
    """score() looks a layout's libraries up once and OpenROAD gets that choice."""

    MASTER = "fakeram45_64x32"

    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.work = work.name
        design = score.design_dir("ng45", "bp_fe")
        platform = score.platform_dir("ng45")
        table = score.NODES["ng45"]
        self.macro_lib = os.path.join(design, "lib", self.MASTER + ".lib")
        self.in_image = {
            os.path.join(platform, entry)
            for entry in [table["tech_lef"], *table["std_lefs"], *table["liberty"]]
        }
        self.in_image |= {
            os.path.join(design, "lef", self.MASTER + ".lef"),
            self.macro_lib,
        }

    def run_score(self, in_image):
        """score() on one layout; the OpenROAD result, the lookups, the calls."""
        source = os.path.join(self.work, "input")
        with open(source, "w", encoding="utf-8") as handle:
            handle.write("input\n")
        layout = {
            "id": "ng45-bp_fe",
            "source": "release",
            "node": "ng45",
            "design": "bp_fe",
            "slug": "ng45-bp_fe",
            "top": "bp_fe_top",
            "def_path": source,
            "verilog_path": source,
            "def_guest": "/data/work/unpacked/ng45-bp_fe.def",
            "verilog_guest": "/data/work/unpacked/ng45-bp_fe.v",
            "seconds": {},
        }
        args = argparse.Namespace(
            work=self.work,
            results=None,
            structure_only=False,
            recount=False,
            skip_klayout=True,
            ariadne_check=None,
            openroad_timeout=60,
            cc_model="model",
            spef_round_trip=False,
        )
        root = os.path.join(self.work, "ng45-bp_fe")

        def stub(command, log_path, timeout=None):
            if "/data/scripts/layout_stats.py" in command:
                stats = {
                    "instances": {"by_master": {self.MASTER: 1}},
                    "area": {"status": "unverified"},
                    "grid": {"status": "unverified"},
                    "design": {"dbu_per_micron": 2000},
                }
                score.dump(stats, os.path.join(root, "stats", "stats.json"))
            else:
                session = os.path.basename(log_path)[: -len(".log")]
                score.dump({"timing": {}}, os.path.join(root, session, "score.json"))
            return 0

        files = [
            {"label": label, "headline": "flow", "path": "/data/work/%s.sdc" % label}
            for label in ("flow", "other")
        ]
        with (
            mock.patch.object(score, "IN_IMAGE", in_image),
            mock.patch.object(score, "run", side_effect=stub),
            mock.patch.object(score, "collateral", wraps=score.collateral) as lookup,
            mock.patch.object(
                score, "constraints_for", return_value=(files, {})
            ) as constraints,
            mock.patch.object(score, "write_caller") as caller,
            mock.patch("builtins.print"),
        ):
            score.score(layout, args)
        result = score.load(os.path.join(root, "score.json"))
        return result["openroad"], lookup, constraints, caller

    def test_every_session_reads_the_one_selection(self):
        _, lookup, _, caller = self.run_score(self.in_image)
        self.assertEqual(lookup.call_count, 1)
        self.assertEqual(caller.call_count, 2)
        for call in caller.call_args_list:
            self.assertIn(self.macro_lib, call[0][1]["lib"])

    def test_a_missing_model_is_reported_before_the_constraints(self):
        result, _, constraints, caller = self.run_score(
            self.in_image - {self.macro_lib}
        )
        self.assertEqual(result["status"], "unverified")
        self.assertIn("cannot supply " + self.MASTER, result["reason"])
        constraints.assert_not_called()
        caller.assert_not_called()


if __name__ == "__main__":
    unittest.main()
