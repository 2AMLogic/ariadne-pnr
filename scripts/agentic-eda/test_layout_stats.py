"""Tests for layout_stats.py: routed points, the DEF's site, the platform's sites.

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

ROUTED = """VERSION 5.8 ;
DESIGN top ;
UNITS DISTANCE MICRONS 1000 ;
DIEAREA ( 0 0 ) ( 100000 100000 ) ;
ROW ROW_0 asap7sc7p5t 17280 17280 N DO 96 BY 1 STEP 864 0 ;
COMPONENTS 1 ;
   - u1 INV_X1 + PLACED ( 17280 17280 ) N ;
END COMPONENTS
NETS 1 ;
   - n1 ( PIN i ) ( u1 A ) + USE SIGNAL
     + ROUTED M2 %s ;
END NETS
END DESIGN
"""

TWO_NETS = """VERSION 5.8 ;
DESIGN top ;
UNITS DISTANCE MICRONS 1000 ;
DIEAREA ( 0 0 ) ( 10000 10000 ) ;
NETS 2 ;
   - wired ( PIN a ) ( PIN b ) + USE SIGNAL
     + ROUTED M2 ( 0 0 ) ( 0 500 ) ;
   - open ( PIN c ) ( PIN d ) + USE SIGNAL ;
END NETS
END DESIGN
"""

WIRED = """VERSION 5.8 ;
DESIGN top ;
UNITS DISTANCE MICRONS 1000 ;
DIEAREA ( 0 0 ) ( 10000 10000 ) ;
NETS 1 ;
   - wired ( PIN a ) ( PIN b ) + USE SIGNAL
     + ROUTED M2 ( 0 0 ) ( 0 500 )%(via)s ;
END NETS
SPECIALNETS 1 ;
   - vdd ( PIN vdd ) + USE POWER
     + ROUTED M1 200 ( 0 0 ) ( 1000 0 )%(via)s ;
END SPECIALNETS
END DESIGN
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


EXTENDED = DEF.replace(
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


class ExtendedPointWiringTest(unittest.TestCase):
    def test_a_point_that_states_an_extension_still_has_a_length(self):
        wiring = stats(EXTENDED)["wiring"]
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


def routed(points):
    """The `wiring` entry for one signal net routed as `points` on M2."""
    return stats(ROUTED % points)["wiring"]


class WireAssertions:
    def assertWire(self, points, total, **fields):
        wiring = routed(points)
        self.assertEqual(wiring["status"], "verified")
        self.assertNotIn("signal_wire", wiring)
        self.assertAlmostEqual(wiring["signal_wire_um_total"], total)
        for name, value in fields.items():
            self.assertEqual(wiring[name], value)
        return wiring

    def assertRefused(self, points, *phrases):
        wiring = routed(points)
        self.assertEqual(wiring["status"], "verified")
        self.assertNotIn("signal_wire_um", wiring)
        self.assertNotIn("signal_wire_um_total", wiring)
        self.assertEqual(wiring["signal_wire"]["status"], "unverified")
        reason = wiring["signal_wire"]["reason"]
        for phrase in phrases:
            self.assertIn(phrase, reason)
        return wiring


class RoutedPointTest(WireAssertions, unittest.TestCase):
    def test_a_third_value_counts_the_length_of_the_same_point_without_it(self):
        for points in (
            "( 100 0 ) ( 100 500 )",
            "( 100 0 0 ) ( 100 500 0 )",
            "( 100 0 ) ( * 500 7 )",
            "( 100 0 224 ) ( 100 500 224 )",
            "( 100 0 224 ) ( * 500 224 )",
        ):
            with self.subTest(points=points):
                self.assertWire(points, 0.5)

    def test_the_third_value_does_not_enter_the_length(self):
        self.assertWire("( 0 0 0 ) ( 0 500 900 )", 0.5)
        self.assertWire("( 0 0 300 ) ( 0 500 300 )", 0.5)
        self.assertWire("( 0 0 12 ) ( 0 500 -3 )", 0.5)

    def test_a_star_with_a_third_value_joins_the_previous_point(self):
        wiring = self.assertWire("( 100 0 ) ( * 500 7 ) ( 600 * 7 )", 1.0)
        self.assertEqual(wiring["signal_wire_um"], {"M2": 1.0})
        self.assertEqual(wiring["unresolved_extension_points"], 0)

    def test_points_with_a_third_value_are_counted(self):
        wiring = self.assertWire("( 100 0 0 ) ( * 500 7 )", 0.5)
        self.assertEqual(wiring["points_with_an_extension"], 2)
        wiring = self.assertWire("( 100 0 ) ( 100 500 )", 0.5)
        self.assertEqual(wiring["points_with_an_extension"], 0)

    def test_an_unresolved_star_with_a_third_value_is_counted_not_guessed(self):
        wiring = self.assertWire("( * 500 7 ) ( 100 500 ) ( 100 900 )", 0.4)
        self.assertEqual(wiring["unresolved_extension_points"], 1)

    def test_a_via_after_a_point_with_a_third_value_is_counted(self):
        wiring = self.assertWire(
            "( 0 0 0 ) ( 100 0 0 ) VIA1 NEW M3 ( 100 0 0 ) ( 100 500 0 ) VIA2", 0.6
        )
        self.assertEqual(wiring["signal_wire_um"], {"M2": 0.1, "M3": 0.5})
        self.assertEqual(wiring["via_placements"], 2)

    def test_a_point_form_the_scanner_does_not_read_is_refused(self):
        self.assertRefused(
            "( 100 0 0 0 ) ( 100 500 0 0 )",
            "1 signal nets are routed, yet no routed segment was read",
            "of 2 routed points, 2 did not match the point grammar",
            "0 have a * with no previous point",
        )

    def test_one_unread_point_leaves_the_whole_length_unverified(self):
        self.assertRefused(
            "( 100 0 ) ( 100 500 ) ( 100 900 0 0 )",
            "1 of 3 routed points on signal nets did not match the point grammar",
        )

    def test_routed_points_nothing_can_join_are_refused_as_a_zero_length(self):
        self.assertRefused(
            "( * 0 ) ( * 500 )",
            "1 signal nets are routed, yet no routed segment was read",
            "of 2 routed points, 0 did not match the point grammar",
            "2 have a * with no previous point",
        )

    def test_a_def_without_nets_has_no_wire_to_read(self):
        wiring = stats(DEF)["wiring"]
        self.assertNotIn("signal_wire", wiring)
        self.assertEqual(wiring["signal_wire_um_total"], 0.0)


class RoutedRectangleTest(WireAssertions, unittest.TestCase):
    def test_an_in_path_rectangle_is_counted_and_never_measured(self):
        for deltas in ("( -20 -20 20 20 )", "( 0 0 9000 20 )"):
            with self.subTest(deltas=deltas):
                wiring = self.assertWire(
                    "( 100 0 ) ( 100 500 ) RECT %s" % deltas,
                    0.5,
                    rectangle_extensions=1,
                )
                self.assertEqual(wiring["signal_wire_um"], {"M2": 0.5})
        plain = self.assertWire("( 100 0 ) ( 100 500 )", 0.5)
        self.assertEqual(plain["rectangle_extensions"], 0)

    def test_the_point_a_rectangle_is_written_against_joins_the_next_point(self):
        wiring = self.assertWire(
            "( 100 0 ) ( 100 500 ) RECT ( -20 -20 20 20 ) ( 600 * )",
            1.0,
            rectangle_extensions=1,
        )
        self.assertEqual(wiring["unresolved_extension_points"], 0)

    def test_a_rectangle_after_a_via_keeps_the_via_and_the_point(self):
        self.assertWire(
            "( 100 0 ) ( 100 500 ) VIA1 RECT ( -20 -20 20 20 ) ( 600 * )",
            1.0,
            rectangle_extensions=1,
            via_placements=1,
        )

    def test_a_rectangle_alone_is_not_a_wire(self):
        self.assertRefused("RECT ( 0 0 9000 20 )", "yet no routed segment was read")

    def test_a_four_value_group_that_does_not_follow_rect_is_refused(self):
        self.assertRefused(
            "( 100 0 ) ( 100 500 ) ( -20 -20 20 20 )",
            "1 of 3 routed points on signal nets did not match the point grammar",
        )

    def test_a_rectangle_that_is_not_four_values_is_refused(self):
        self.assertRefused(
            "( 100 0 ) ( 100 500 ) RECT ( -20 -20 20 )",
            "1 of 3 routed points on signal nets did not match the point grammar",
        )

    def test_a_rectangle_after_a_directive_is_counted_and_never_measured(self):
        self.assertWire(
            "( 100 0 ) ( 100 500 ) + RECT M2 ( 0 0 ) ( 9000 20 )",
            0.5,
            rectangle_extensions=1,
        )


class WiringTest(unittest.TestCase):
    def vias(self, text):
        wiring = stats(text)["wiring"]
        return wiring["via_placements"], wiring["signal_via_placements"]

    def test_a_net_without_a_wire_statement_is_unrouted(self):
        unrouted = stats(TWO_NETS)["wiring"]["unrouted_signal_nets"]
        self.assertEqual(unrouted, {"count": 1, "examples": ["open"]})

    def test_fixed_and_cover_wires_count_as_routed(self):
        for keyword in ("FIXED", "COVER"):
            with self.subTest(keyword=keyword):
                text = TWO_NETS.replace(
                    "+ USE SIGNAL ;",
                    "+ USE SIGNAL + %s M2 ( 0 0 ) ( 0 500 ) ;" % keyword,
                )
                unrouted = stats(text)["wiring"]["unrouted_signal_nets"]
                self.assertEqual(unrouted, {"count": 0, "examples": []})

    def test_the_end_of_an_entry_is_not_a_via(self):
        self.assertEqual(self.vias(WIRED % {"via": ""}), (0, 0))

    def test_a_via_named_before_the_end_of_an_entry_is_counted(self):
        self.assertEqual(self.vias(WIRED % {"via": "via1"}), (2, 1))

    def test_a_def_of_unrouted_nets_has_no_wire_to_read(self):
        text = TWO_NETS.replace(
            "   - wired ( PIN a ) ( PIN b ) + USE SIGNAL\n"
            "     + ROUTED M2 ( 0 0 ) ( 0 500 ) ;\n",
            "   - wired ( PIN a ) ( PIN b ) + USE SIGNAL ;\n",
        )
        wiring = stats(text)["wiring"]
        self.assertEqual(wiring["unrouted_signal_nets"]["count"], 2)
        self.assertNotIn("signal_wire", wiring)
        self.assertEqual(wiring["signal_wire_um_total"], 0.0)


if __name__ == "__main__":
    unittest.main()
