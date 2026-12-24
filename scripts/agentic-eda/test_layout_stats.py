"""Tests for layout_stats.py: the DEF's site and the platform's sites.

python3 -m unittest discover -s scripts/agentic-eda -p 'test_*.py'
"""

import json
import os
import subprocess
import sys
import tempfile
import unittest

SCRIPT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "layout_stats.py")

DEF = """VERSION 5.8 ;
DESIGN top ;
UNITS DISTANCE MICRONS 4000 ;
DIEAREA ( 0 0 ) ( 100000 100000 ) ;
ROW ROW_0 asap7sc7p5t 17280 17280 N DO 96 BY 1 STEP 864 0 ;
ROW ROW_1 asap7sc7p5t 17280 21600 FS DO 96 BY 1 STEP 864 0 ;
ROW ROW_2 asap7sc7p5t 17280 25920 N DO 96 BY 1 STEP 864 0 ;
COMPONENTS 1 ;
   - u1 INV_X1 + PLACED ( 17280 17280 ) N ;
END COMPONENTS
END DESIGN
"""

LEF = """VERSION 5.8 ;
UNITS
  DATABASE MICRONS 1000 ;
END UNITS
SITE asap7sc7p5t
  CLASS CORE ;
  SIZE 0.054 BY 0.270 ;
  SYMMETRY Y ;
END asap7sc7p5t
MACRO INV_X1
  CLASS CORE ;
  ORIGIN 0.000 0.000 ;
  SIZE 0.054 BY 0.270 ;
END INV_X1
END LIBRARY
"""

LEF_WITH_A_SIZELESS_SITE = """VERSION 5.8 ;
UNITS
  DATABASE MICRONS 1000 ;
END UNITS
SITE no_size_site
  CLASS CORE ;
  SYMMETRY Y ;
END no_size_site
MACRO BIG
  CLASS CORE ;
  SIZE 1.000 BY 1.000 ;
END BIG
END LIBRARY
"""


def stats(def_text, lef_text=None):
    """Run layout_stats.py on the given texts and return what it wrote."""
    with tempfile.TemporaryDirectory() as directory:
        def_path = os.path.join(directory, "top.def")
        out_path = os.path.join(directory, "stats.json")
        with open(def_path, "w", encoding="utf-8") as handle:
            handle.write(def_text)
        command = [sys.executable, SCRIPT, "--def", def_path, "--out", out_path]
        if lef_text is not None:
            lef_path = os.path.join(directory, "platform.lef")
            with open(lef_path, "w", encoding="utf-8") as handle:
                handle.write(lef_text)
            command += ["--lef", lef_path]
        subprocess.run(command, check=True)
        with open(out_path, encoding="utf-8") as handle:
            return json.load(handle)


WIRED = DEF.replace(
    "END COMPONENTS\nEND DESIGN",
    "END COMPONENTS\n"
    "NETS 2 ;\n"
    "- wide ( u1 Z ) ( PIN o )\n"
    " + ROUTED M2 ( 4000 0 224 ) ( 4000 8000 224 )\n"
    " NEW M3 ( 4000 8000 256 ) ( 12000 8000 256 ) ;\n"
    "- plain ( u1 Z ) ( PIN p )\n"
    " + ROUTED M2 ( 4000 16000 ) ( 4000 20000 ) ;\n"
    "END NETS\n"
    "END DESIGN",
)


class WiringTest(unittest.TestCase):
    def test_a_point_that_states_an_extension_still_has_a_length(self):
        wiring = stats(WIRED)["wiring"]
        self.assertEqual(wiring["status"], "verified")
        self.assertAlmostEqual(wiring["signal_wire_um"]["M2"], 2.0 + 1.0)
        self.assertAlmostEqual(wiring["signal_wire_um"]["M3"], 2.0)
        self.assertAlmostEqual(wiring["signal_wire_um_total"], 5.0)
        self.assertEqual(wiring["points_with_an_extension"], 4)
        self.assertEqual(wiring["unrouted_signal_nets"]["count"], 0)

    def test_points_without_an_extension_count_none(self):
        self.assertEqual(stats(DEF)["wiring"]["points_with_an_extension"], 0)


class SitesTest(unittest.TestCase):
    def test_the_def_site_is_recorded_in_declared_microns(self):
        sites = stats(DEF)["sites"]["def"]
        self.assertEqual(sites["status"], "verified")
        self.assertEqual(
            sites["by_name"], {"asap7sc7p5t": {"rows": 3, "step_um": [0.216]}}
        )
        self.assertEqual(sites["row_pitch_um"], [1.08])

    def test_the_platform_sites_are_recorded_apart_from_the_area(self):
        result = stats(DEF, LEF)
        self.assertEqual(
            result["sites"]["library"],
            {"status": "verified", "um": {"asap7sc7p5t": [0.054, 0.27]}},
        )
        self.assertNotIn("site_um", result["area"])

    def test_without_a_lef_the_platform_sites_say_so(self):
        library = stats(DEF)["sites"]["library"]
        self.assertEqual(library["status"], "unverified")
        self.assertIn("no LEF library", library["reason"])

    def test_a_site_without_a_size_takes_no_macro_size(self):
        library = stats(DEF, LEF_WITH_A_SIZELESS_SITE)["sites"]["library"]
        self.assertEqual(library, {"status": "verified", "um": {}})

    def test_a_def_without_rows_cannot_state_its_site(self):
        text = DEF.replace("ROW ROW_0", "# ROW ROW_0").replace(
            "ROW ROW_1", "# ROW ROW_1"
        )
        text = text.replace("ROW ROW_2", "# ROW ROW_2")
        site = stats(text)["sites"]["def"]
        self.assertEqual(site["status"], "unverified")
        self.assertIn("no rows", site["reason"])


if __name__ == "__main__":
    unittest.main()
