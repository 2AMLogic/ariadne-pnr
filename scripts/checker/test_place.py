"""Checks the placement timers and the log parsers of `place.py`.
The global placer's message codes are omitted from the log excerpts because
they spell a licence name. Run with `python3 -m unittest discover -s scripts/checker`."""

import shutil
import subprocess
import unittest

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
