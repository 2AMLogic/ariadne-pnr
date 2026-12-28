"""Exercise the engine runner's process and submission boundaries without a PDK."""

import contextlib
import io
import json
import os
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import run


class EngineRun(unittest.TestCase):
    def setUp(self):
        self.work = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.design = self.work / "counter"
        self.result = self.design / "engine.json"
        self.binary = self.work / "bin" / "place_route"
        self.binary.parent.mkdir()
        self.enterContext(patch.dict(os.environ))
        self.enterContext(contextlib.redirect_stdout(io.StringIO()))
        self.enterContext(patch.object(run, "openroad_shim"))
        self.enterContext(patch.object(run, "synthesize", side_effect=self.synthesize))
        self.enterContext(patch.object(run, "measured", side_effect=self.measured))
        pdk = self.work / "pdk" / "sky130A"
        pdk.mkdir(parents=True)
        files = {}
        for name in ("tech.lef", "cells.lef", "cells.lib"):
            source = pdk / name
            source.write_text(name)
            files[name] = {"path": name, "sha256": run.sha256(source)}
        os.environ["PDK_ROOT"] = str(pdk.parent)
        self.enterContext(patch.dict(run.MANIFEST, pdk={"name": pdk.name, "files": files}))

    @staticmethod
    def synthesize(build, submission, work, steps):
        (build / "netlist.v").write_text(build.parent.name)
        return {"instance_count": 50}

    @staticmethod
    def measured(name, command, build, work, *, extra_env=None):
        if name == "place_pins":
            (build / "floorplan.def").write_text("DIEAREA ( 0 0 ) ( 4000 6000 ) ;\nCOMPONENTS 0 ;")
        elif name == "extract_spef":
            (build / "rcx.spef").write_bytes((build / "routed.def").read_bytes())
        elif name != "floorplan":
            raise AssertionError(f"unexpected step {name}")
        return {}, ""

    @staticmethod
    def executable(path, body):
        path.write_text("#!/bin/sh\n" + body + "\n")
        path.chmod(0o755)

    def execute(self):
        run.engine("counter", self.work, self.binary, None)
        return json.loads(self.result.read_text())

    def test_only_an_identified_stage_error_is_a_completed_stop(self):
        for stage in ("place", "route"):
            message = f"place_route: {stage}: work limit\n{stage} (Debug): WorkLimit"
            self.executable(self.binary, f"echo '{message}' >&2\nexit 1")
            result = self.execute()
            self.assertEqual((result["outcome"], result["stage"]), ("stopped", stage))
            self.assertEqual(result["gcell_um"], [1.84, 2.72])
            grid = (self.design / result["run_directory"] / "build/routable.def").read_text()
            self.assertIn("GCELLGRID X 0 DO 3 STEP 1840", grid)
            self.assertIn("GCELLGRID Y 0 DO 3 STEP 2720", grid)

        last_result = self.result.read_bytes()
        for body, status in [
            ("echo 'place_route: cannot read the DEF' >&2\nexit 1", 1),
            ("exit 2", 2),
            ("exit 3", 3),
            ("exit 101", 101),
            ("kill -TERM $$", -15),
        ]:
            with self.subTest(status=status):
                self.executable(self.binary, body)
                with self.assertRaisesRegex(SystemExit, f"engine exited {status}"):
                    self.execute()
                self.assertEqual(self.result.read_bytes(), last_result)

    def test_failed_merge_and_retry_keep_submissions_separate(self):
        baseline = self.design / "submission"
        baseline.mkdir(parents=True)
        names = ("routed.def", "output.gds", "output.spef", "input.v",
                 "output.v", "request.json", "report.json")
        for name in names:
            (baseline / name).write_text("baseline")

        self.executable(self.binary, "cp netlist.v routed.def\necho '{}' >place.json\necho '{}' >route.json")
        klt = self.binary.with_name("klt")
        merge = """cp routed.def merged.gds
printf '{"gds_path":"%s/merged.gds"}' "$PWD"
"""
        self.executable(klt, merge)
        self.executable(self.binary.with_name("openroad"), "exit 0")

        first = self.execute()
        last_result = self.result.read_bytes()
        self.executable(klt, "exit 3")
        with self.assertRaisesRegex(SystemExit, "GDS merge exited 3"):
            self.execute()
        self.assertEqual(self.result.read_bytes(), last_result)
        failed, = (attempt for attempt in (self.design / "engine-runs").iterdir()
                   if attempt != self.design / first["run_directory"])
        self.assertFalse((failed / "submission/request.json").exists())
        self.assertTrue(all((baseline / name).read_text() == "baseline" for name in names))
        self.executable(klt, merge)
        retry = self.execute()
        self.assertNotEqual(first["run_directory"], retry["run_directory"])
        for result in (first, retry):
            self.assertEqual(result["outcome"], "routed")
            attempt = self.design / result["run_directory"]
            submission = attempt / "submission"
            for name in ("input.v", "output.v", "routed.def", "output.gds", "output.spef"):
                self.assertEqual((submission / name).read_text(), attempt.name)
            self.assertEqual(json.loads((submission / "request.json").read_text()), run.request("counter"))
