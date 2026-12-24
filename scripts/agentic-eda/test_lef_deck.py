"""Tests for the deck lef_deck.py writes from a tech LEF and a layer map.

python3 -m unittest discover -s scripts/agentic-eda -p 'test_*.py'
"""

import json
import os
import subprocess
import sys
import tempfile
import unittest

import lef_deck

LEF = """
VERSION 5.8 ;
UNITS
  DATABASE MICRONS 2000 ;
END UNITS
PROPERTYDEFINITIONS
  LAYER LEF58_PITCH STRING ;
  LAYER LEF58_TYPE STRING ;
END PROPERTYDEFINITIONS
LAYER poly
  TYPE MASTERSLICE ;
END poly
LAYER metal1
  TYPE ROUTING ;
  SPACING 0.065 ;   # a comment;
  WIDTH 0.07 ;
  PITCH 0.14 ;
END metal1
LAYER via1
  TYPE CUT ;
  SPACING 0.08 ;
  WIDTH 0.07 ;
END via1
LAYER metal2
  TYPE ROUTING ;
  SPACINGTABLE
      WIDTH 0.0000       0.0700     0.0900
      WIDTH 0.0900       0.0900     0.0900      ;
  WIDTH 0.07 ;
END metal2
LAYER metal9
  TYPE ROUTING ;
  SPACINGTABLE
    PARALLELRUNLENGTH 0.2 0.5
      WIDTH 0.0000 0.2 0.4 ;
  WIDTH 0.2 ;
END metal9
VIA via1 DEFAULT
  LAYER metal1 ;
    RECT -0.035 -0.035 0.035 0.035 ;
  LAYER via1 ;
    RECT -0.035 -0.035 0.035 0.035 ;
END via1
MACRO cell
  PIN a
    LAYER metal1 ;
    RECT 0 0 0.07 0.07 ;
  END a
  OBS
    LAYER metal1 ;
  END OBS
END cell
END LIBRARY
"""
LYT = """
<lefdef>
  <layer-map>layer_map('OUTLINE : 235/0';'metal1 : 11/0';'metal1.PIN : 11/0';
                      'metal2 : 13/0';'via1 : 12/0';'metal9 : 27/0');</layer-map>
</lefdef>
"""


class LayersTest(unittest.TestCase):
    def test_each_top_level_layer_block_is_read(self):
        found = lef_deck.layers(LEF)
        self.assertEqual(
            found["metal1"],
            {"name": "metal1", "type": "ROUTING", "spacing_um": [0.065], "width_um": 0.07},
        )
        self.assertEqual(found["via1"], {"name": "via1", "type": "CUT", "spacing_um": [0.08], "width_um": 0.07})
        self.assertEqual(found["poly"], {"name": "poly", "type": "MASTERSLICE"})

    def test_a_spacing_table_keeps_its_rows(self):
        table = lef_deck.layers(LEF)["metal2"]["spacing_table"]
        self.assertEqual(
            (table["rows"], table["parallel_run_length"]),
            ([[0.0, 0.07, 0.09], [0.09, 0.09, 0.09]], False),
        )
        table = lef_deck.layers(LEF)["metal9"]["spacing_table"]
        self.assertEqual((table["rows"], table["parallel_run_length"]), ([[0.0, 0.2, 0.4]], True))

    def test_a_layer_inside_a_via_a_macro_or_a_property_is_not_a_layer_of_the_deck(self):
        self.assertEqual(set(lef_deck.layers(LEF)), {"poly", "metal1", "via1", "metal2", "metal9"})


class LayerMapTest(unittest.TestCase):
    def test_every_mapped_name_is_read_with_its_two_numbers(self):
        mapped = lef_deck.layer_map(LYT)
        self.assertEqual(
            mapped,
            {
                "OUTLINE": (235, 0),
                "metal1": (11, 0),
                "metal1.PIN": (11, 0),
                "metal2": (13, 0),
                "via1": (12, 0),
                "metal9": (27, 0),
            },
        )


class ChecksTest(unittest.TestCase):
    def setUp(self):
        self.found = lef_deck.layers(LEF)
        self.mapped = lef_deck.layer_map(LYT)

    def test_routing_layers_get_width_and_spacing_and_cut_layers_spacing(self):
        # metal2's table asks 0.07 between narrow wires; metal9's table, which
        # depends on the run length, asks 0.2 at the least.
        self.assertEqual(
            lef_deck.checks(self.found, self.mapped),
            [
                ("metal1", "width", 0.07),
                ("metal1", "space", 0.065),
                ("via1", "space", 0.08),
                ("metal2", "width", 0.07),
                ("metal2", "space", 0.07),
                ("metal9", "width", 0.2),
                ("metal9", "space", 0.2),
            ],
        )

    def test_a_layer_the_map_does_not_carry_is_not_checked(self):
        del self.mapped["metal2"]
        self.assertEqual(
            [name for name, _, _ in lef_deck.checks(self.found, self.mapped)],
            ["metal1", "metal1", "via1", "metal9", "metal9"],
        )


class DeckTest(unittest.TestCase):
    def test_each_layer_is_read_once_and_each_check_writes_its_own_category(self):
        plan = [("metal1", "width", 0.07), ("metal1", "space", 0.065), ("via1", "space", 0.08)]
        text = lef_deck.deck(plan, {"metal1": (11, 0), "via1": (12, 0)}, 2)
        self.assertEqual(
            text,
            "# Written by lef_deck.py: the tech LEF's WIDTH and SPACING on each\n"
            "# routing and cut layer, and nothing else.\n"
            "source($in_gds)\n"
            'report("tech-LEF minimum width and spacing", $report_file)\n'
            "threads(2)\n"
            "l0 = input(11, 0)\n"
            "l1 = input(12, 0)\n"
            'l0.width(0.07.um).output("metal1.width", "metal1: a shape narrower than 0.07 um, the LEF\'s limit")\n'
            'l0.space(0.065.um).output("metal1.space", "metal1: two shapes closer than 0.065 um, the LEF\'s limit")\n'
            'l1.space(0.08.um).output("via1.space", "via1: two shapes closer than 0.08 um, the LEF\'s limit")\n',
        )


class MainTest(unittest.TestCase):
    def test_a_deck_without_a_check_is_refused(self):
        with tempfile.TemporaryDirectory() as directory:
            lef, lyt, out = (os.path.join(directory, name) for name in ("tech.lef", "klayout.lyt", "deck.drc"))
            for path, text in ((lef, LEF), (lyt, "<technology><name>x</name></technology>")):
                with open(path, "w", encoding="utf-8") as handle:
                    handle.write(text)
            done = subprocess.run(
                [sys.executable, lef_deck.__file__, "--lef", lef, "--lyt", lyt, "--out", out],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual(done.returncode, 1)
            self.assertIn("would hold no check", done.stderr)
            self.assertFalse(os.path.exists(out))

    def test_the_files_give_the_deck_and_the_record(self):
        with tempfile.TemporaryDirectory() as directory:
            lef, lyt = (os.path.join(directory, name) for name in ("tech.lef", "klayout.lyt"))
            out, record = (os.path.join(directory, name) for name in ("deck.lydrc", "plan.json"))
            for path, text in ((lef, LEF), (lyt, LYT)):
                with open(path, "w", encoding="utf-8") as handle:
                    handle.write(text)
            done = subprocess.run(
                [sys.executable, lef_deck.__file__, "--lef", lef, "--lyt", lyt, "--out", out, "--record", record],
                capture_output=True,
                text=True,
                check=False,
            )
            self.assertEqual((done.returncode, done.stderr), (0, ""))
            with open(out, encoding="utf-8") as handle:
                self.assertIn("l0.width(0.07.um)", handle.read())
            with open(record, encoding="utf-8") as handle:
                plan = json.load(handle)
        self.assertEqual(plan["checks"][:2], [{"layer": "metal1", "rule": "width", "limit_um": 0.07}, {"layer": "metal1", "rule": "space", "limit_um": 0.065}])
        # metal9 is checked for width alone: its spacing depends on the run length.
        self.assertEqual(plan["layers_not_checked"], ["poly"])


if __name__ == "__main__":
    unittest.main()
