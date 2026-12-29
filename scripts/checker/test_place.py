"""Checks the placement command, its timers and the log parsers of `place.py`.
The global placer's message codes are omitted from the log excerpts because
they spell a licence name. Run with `python3 -m unittest discover -s scripts/checker`."""

import contextlib
import io
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import place

PASSED = """[INFO ODB-0134] Finished DEF file: /work/serv/placement/engine/placed.def
ARIADNE CHECK_PLACEMENT passed
"""

FAILED = """[INFO ODB-0134] Finished DEF file: /work/serv/placement/engine/global.def
[WARNING DPL-0006] Site aligned check failed (591).
 _3_
 _4_
[ERROR DPL-0033] detailed placement checks failed during check placement.
ARIADNE CHECK_PLACEMENT failed: DPL-0033
"""

PLACED = """Placement target density:       0.7000
Iteration | Overflow |     HPWL (um) |  HPWL(%) |   Penalty | Group
---------------------------------------------------------------
        0 |   0.6971 |  1.357517e+04 |   +0.00% |  6.07e-14 |
      331 |   0.0996 |  1.729201e+04 |          |  3.19e-07 |
---------------------------------------------------------------
Global placement finished at iteration 331
Iteration | Violations |    Illegal |    Illegal
---------------------------------------------
        0 |         46 |         8 |        38
        1 |          0 |         0 |         0
total displacement       2204.7 u
average displacement        3.7 u
max displacement           21.2 u
original HPWL           17324.2 u
legalized HPWL          19231.7 u
delta HPWL                   11 %
ARIADNE PLACE global_s 0.137 detailed_s 0.013
"""

FLOORPLAN = """VERSION 5.8 ;
DESIGN serv_top ;
DIEAREA ( 0 0 ) ( 146790 146790 ) ;
ROW ROW_0 unithd 5060 5440 N DO 297 BY 1 STEP 460 0 ;
ROW ROW_1 unithd 5060 8160 FS DO 297 BY 1 STEP 460 0 ;
TRACKS X 230 DO 319 STEP 460 LAYER li1 ;
COMPONENTS 591 ;
    - _3_ sky130_fd_sc_hd__inv_1 + UNPLACED ;
END COMPONENTS
PINS 306 ;
END PINS
NETS 696 ;
END NETS
END DESIGN
"""


class PlaceCommand(unittest.TestCase):
    def test_serv_placers_receive_the_shared_floorplan_and_lefs(self):
        work = Path(self.enterContext(tempfile.TemporaryDirectory()))
        design = work / "serv"
        result = design / "placement.json"
        pdk = work / "pdk" / "sky130A"
        pdk.mkdir(parents=True)
        files = {}
        for name in ("tech.lef", "cells.lef", "cells.lib"):
            source = pdk / name
            source.write_text(name)
            files[name] = {"path": name, "sha256": place.driver.sha256(source)}
        # A completed baseline, which a placement must leave alone.
        baseline = [design / "submission" / "tech.lef", design / "build/.klt/route.odb"]
        for path in baseline:
            path.parent.mkdir(parents=True)
            path.write_text("baseline")

        reference_def = FLOORPLAN
        failing_step = None

        def measured(name, command, cwd, work, *, extra_env=None):
            if name == failing_step:
                raise SystemExit(f"{name} exited 1")
            attempt = cwd.parent
            floorplan = attempt / "build" / "floorplan.def"
            lefs = [str(attempt / "submission" / lef) for lef in ("tech.lef", "cells.lef")]
            if name == "floorplan":
                return {}, ""
            if name == "place_pins":
                Path(extra_env["OPENROAD_CHECKER_OUT"]).write_text(FLOORPLAN)
                return {}, ""
            if name.startswith(("place-engine", "place-detailed")):
                detailed = name.startswith("place-detailed")
                self.assertEqual("--detailed-placement" in command, detailed)
                self.assertEqual(
                    command[1:7], ["--lef", lefs[0], "--lef", lefs[1], "--def", str(floorplan)]
                )
                self.assertEqual(Path(command[0]).name, "ariadne-place")
                for flag in ("--def-out", "--global-def-out"):
                    Path(command[command.index(flag) + 1]).write_bytes(floorplan.read_bytes())
                report = {
                    "movable": 591, "stop": "overflow_reached", "iterations": 174,
                    "final_overflow": 0.1, "final_hpwl": 10, "legalization": {"cells": 591},
                    "verification": {"placed": 591, "violations": 0},
                }
                if detailed:
                    report["detailed_placement"] = {"moves_kept": 1}
                Path(command[command.index("--output") + 1]).write_text(json.dumps(report))
                return {"seconds": 0.1}, ""
            if name == "place-openroad":
                self.assertEqual(extra_env["OPENROAD_CHECKER_LEF"], " ".join(lefs))
                self.assertEqual(extra_env["OPENROAD_CHECKER_DEF"], str(floorplan))
                Path(extra_env["OPENROAD_CHECKER_OUT"]).write_text(reference_def)
                return {}, PLACED
            if name in ("check-engine", "check-detailed", "check-openroad"):
                return {}, PASSED
            self.assertIn(name, ("metrics-engine", "metrics-detailed", "metrics-openroad"))
            report = {"wirelength": {"total_hpwl": 10, "total_steiner": 11}, "displacement": {}}
            Path(command[command.index("--output") + 1]).write_text(json.dumps(report))
            return {}, ""

        args = ["run.py", "place", "serv", "--work", str(work), "--placer", "ariadne-place", "--metrics", "metrics"]
        self.enterContext(patch.object(sys, "argv", args))
        self.enterContext(patch.dict(os.environ, OPENROAD_CHECKER_DEF="caller.def"))
        os.environ["PDK_ROOT"] = str(pdk.parent)
        original_env = dict(os.environ)
        self.enterContext(contextlib.redirect_stdout(io.StringIO()))
        self.enterContext(patch.dict(place.driver.MANIFEST, pdk={"name": pdk.name, "files": files}))
        self.enterContext(patch.object(place.driver, "fetch", side_effect=lambda _, d: d.mkdir(parents=True)))
        self.enterContext(patch.object(place.driver, "openroad_shim"))
        self.enterContext(patch.object(place.driver, "synthesize", return_value={}))
        self.enterContext(patch.object(place.driver, "measured", side_effect=measured))
        self.enterContext(patch.object(place, "version", return_value="test"))
        place.driver.main()

        self.assertEqual(dict(os.environ), original_env)
        summary = json.loads(result.read_text())
        attempt = design / summary["run_directory"]
        floorplan = attempt / "build" / "floorplan.def"
        self.assertEqual(summary["top"], "serv_top")
        self.assertEqual(summary["floorplan"]["sha256"], place.driver.sha256(floorplan))
        self.assertTrue(summary["engine"]["repeat_identical"])
        self.assertEqual(summary["engine"]["summary"]["verification"]["placed"], 591)
        self.assertEqual(summary["engine"]["repeat_elapsed_s"], 0.1)
        self.assertTrue(summary["detailed"]["repeat_identical"])
        self.assertEqual(summary["detailed"]["summary"]["detailed_placement"], {"moves_kept": 1})
        for tool in ("engine", "detailed", "openroad"):
            self.assertEqual(summary[tool]["check_placement"]["verdict"], "passed")

        def snapshot():
            kept = [*baseline, result, *(p for p in attempt.rglob("*") if p.is_file())]
            return {p: p.read_bytes() for p in kept}

        completed = snapshot()

        def fails(message):
            with self.assertRaisesRegex(SystemExit, message):
                place.driver.main()
            self.assertEqual(snapshot(), completed)

        (pdk / "tech.lef").write_text("another technology")
        fails("tech.lef")
        (pdk / "tech.lef").write_text("tech.lef")
        for failing_step in ("floorplan", "place-engine", "metrics-openroad"):
            fails(f"{failing_step} exited 1")
        failing_step = None
        reference_def = FLOORPLAN.replace("COMPONENTS 591", "COMPONENTS 0")
        fails("declares 0 components, floorplan has 591")
        reference_def = FLOORPLAN
        with patch.object(place, "check_verdict", return_value={"verdict": "failed"}):
            fails("check_placement found violations")

        place.driver.main()
        retry = json.loads(result.read_text())
        self.assertNotEqual(retry["run_directory"], summary["run_directory"])
        self.assertEqual({p: p.read_bytes() for p in completed if p != result},
                         {p: b for p, b in completed.items() if p != result})


class CheckVerdict(unittest.TestCase):
    def test_a_silent_check_passes(self):
        self.assertEqual(place.check_verdict(PASSED), {"verdict": "passed", "failed_checks": []})

    def test_each_failed_check_is_counted_and_the_verdict_is_failed(self):
        self.assertEqual(
            place.check_verdict(FAILED),
            {
                "verdict": "failed",
                "failed_checks": [{"code": "DPL-0006", "check": "Site aligned", "count": 591}],
            },
        )


class OpenroadTimes(unittest.TestCase):
    @unittest.skipUnless(shutil.which("tclsh"), "tclsh is required")
    def test_placement_timers_exclude_both_def_writes(self):
        # Advance a fake clock in each command to test the actual Tcl timing
        # boundaries without sleeping or running OpenROAD.
        run = subprocess.run(
            ["tclsh"],
            cwd=place.HERE,
            input="""
rename clock real_clock
set now 0
proc clock {unit} { return $::now }
proc read_lef {path} { incr ::now 100 }
proc read_def {path} { incr ::now 200 }
proc global_placement {} { incr ::now 120 }
proc detailed_placement {} { incr ::now 30 }
proc write_def {path} { incr ::now 250 }
set env(OPENROAD_CHECKER_LEF) {tech.lef cells.lef}
set env(OPENROAD_CHECKER_DEF) floorplan.def
set env(OPENROAD_CHECKER_GLOBAL) global.def
set env(OPENROAD_CHECKER_OUT) placed.def
source place.tcl
""",
            capture_output=True,
            check=True,
            text=True,
        )
        self.assertEqual(run.stderr, "")
        self.assertEqual(place.openroad_times(run.stdout), {"global_s": 0.12, "detailed_s": 0.03})

    def test_the_timers_the_analysis_and_the_last_global_iteration_are_read(self):
        self.assertEqual(
            place.openroad_times(PLACED),
            {
                "global_s": 0.137,
                "detailed_s": 0.013,
                "original_hpwl_um": 17324.2,
                "legalized_hpwl_um": 19231.7,
                "total_displacement_um": 2204.7,
                "average_displacement_um": 3.7,
                "max_displacement_um": 21.2,
                "target_density": 0.7,
                "iterations": 331,
                "final_overflow": 0.0996,
            },
        )

    def test_a_log_without_the_timers_stops_the_run(self):
        with self.assertRaises(SystemExit):
            place.openroad_times("Global placement finished at iteration 331\n")


class DefCount(unittest.TestCase):
    def test_the_declared_counts_are_read(self):
        self.assertEqual(place.def_count(FLOORPLAN, "COMPONENTS"), 591)
        self.assertEqual(place.def_count(FLOORPLAN, "PINS"), 306)
        self.assertEqual(place.def_count(FLOORPLAN, "NETS"), 696)


if __name__ == "__main__":
    unittest.main()
