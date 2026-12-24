"""Tests for rescale_def.py: dividing every coordinate of a DEF on a copy.

python3 -m unittest discover -s scripts/agentic-eda -p 'test_*.py'

The shapes below are the ones the released ASAP7 DEFs use.
"""

import unittest
from unittest import mock

import rescale_def


def run(text, factor=4, units=4000, round_half_up=False):
    rescaler = rescale_def.Rescaler(factor, units, round_half_up)
    return "".join(
        rescaler.line(line, number)
        for number, line in enumerate(text.splitlines(True), 1)
    )


DEF = """\
VERSION 5.8 ;
UNITS DISTANCE MICRONS 4000 ;
DIEAREA ( 0 0 ) ( 4752000 4752000 ) ;
ROW ROW_0 asap7sc7p5t 17280 17280 N DO 5460 BY 1 STEP 864 0 ;
TRACKS X 4320 DO 1375 STEP 864 LAYER M2 M3 ;
VIAS 1 ;
- rvia1
 + RECT M1 ( -144 -144 ) ( 144 144 )
 + RECT V1 ( -144 -144 ) ( 144 144 )
END VIAS
COMPONENTS 2 ;
- be_top/dcache/data_mem_0__data_mem/mem fakeram7_512x64 + FIXED ( 31104 103680 ) FN ;
- _061139_ NAND3_X2 + PLACED ( 4320 21600 ) N ;
END COMPONENTS
PINS 1 ;
- trace_rv_i_tval_ip[9] + NET trace_rv_i_tval_ip[9] + DIRECTION OUTPUT + USE SIGNAL
 + LAYER M5 ( -192 -1536 ) ( 192 0 ) 100
 + FIXED ( 4694016 4752000 ) N ;
END PINS
SPECIALNETS 1 ;
- VSS ( * VSS ) + USE GROUND
 + ROUTED M1 288 + SHAPE FOLLOWPIN ( 1437696 224640 0 ) ( 3314304 224640 0 )
 NEW M1 288 + SHAPE FOLLOWPIN ( 1437696 233280 0 ) ( 3314304 233280 0 )
 + USE GROUND
END SPECIALNETS
NETS 2 ;
- _061140_ ( _061139_ ZN ) ( acc_514 A1 )
 + ROUTED M4 ( 1050944 1184448 0 ) ( 1054704 1184448 )
   NEW rvia3 ( 1054704 1184448 )
   RECT ( 1053952 -96 ) ( 1054704 96 )
- vdd_0_0[3] ( PIN vdd_0_0[3] )
 + ROUTED M4 ( 356288 1184448 0 ) ( 359744 1184448 )
END NETS
END DESIGN
"""

SCALED = """\
VERSION 5.8 ;
UNITS DISTANCE MICRONS 4000 ;
DIEAREA ( 0 0 ) ( 1188000 1188000 ) ;
ROW ROW_0 asap7sc7p5t 4320 4320 N DO 5460 BY 1 STEP 216 0 ;
TRACKS X 1080 DO 1375 STEP 216 LAYER M2 M3 ;
VIAS 1 ;
- rvia1
 + RECT M1 ( -36 -36 ) ( 36 36 )
 + RECT V1 ( -36 -36 ) ( 36 36 )
END VIAS
COMPONENTS 2 ;
- be_top/dcache/data_mem_0__data_mem/mem fakeram7_512x64 + FIXED ( 7776 25920 ) FN ;
- _061139_ NAND3_X2 + PLACED ( 1080 5400 ) N ;
END COMPONENTS
PINS 1 ;
- trace_rv_i_tval_ip[9] + NET trace_rv_i_tval_ip[9] + DIRECTION OUTPUT + USE SIGNAL
 + LAYER M5 ( -48 -384 ) ( 48 0 ) 25
 + FIXED ( 1173504 1188000 ) N ;
END PINS
SPECIALNETS 1 ;
- VSS ( * VSS ) + USE GROUND
 + ROUTED M1 72 + SHAPE FOLLOWPIN ( 359424 56160 0 ) ( 828576 56160 0 )
 NEW M1 72 + SHAPE FOLLOWPIN ( 359424 58320 0 ) ( 828576 58320 0 )
 + USE GROUND
END SPECIALNETS
NETS 2 ;
- _061140_ ( _061139_ ZN ) ( acc_514 A1 )
 + ROUTED M4 ( 262736 296112 0 ) ( 263676 296112 )
   NEW rvia3 ( 263676 296112 )
   RECT ( 263488 -24 ) ( 263676 24 )
- vdd_0_0[3] ( PIN vdd_0_0[3] )
 + ROUTED M4 ( 89072 296112 0 ) ( 89936 296112 )
END NETS
END DESIGN
"""


class RescaleTest(unittest.TestCase):
    def assertRefused(self, text, *words):
        with self.assertRaises(rescale_def.Refused) as caught:
            run(text)
        for word in words:
            self.assertIn(word, str(caught.exception))

    def test_divides_every_distance_and_nothing_else(self):
        self.assertEqual(run(DEF), SCALED)

    def test_counts(self):
        rescaler = rescale_def.Rescaler(4, 4000)
        for number, line in enumerate(DEF.splitlines(True), 1):
            rescaler.line(line, number)
        self.assertEqual(
            dict(rescaler.counts),
            {
                "UNITS": 1,
                "DIEAREA": 2,
                "ROW": 4,
                "TRACKS": 2,
                "VIAS": 4,
                "COMPONENTS": 2,
                "PINS": 4,
                "SPECIALNETS": 6,
                "NETS": 7,
            },
        )

    def test_the_new_unit_must_divide_the_old(self):
        for counted_in, units in ((1000, 1000), (16000, 600), (4000, 8000)):
            argv = [
                "rescale_def.py",
                "--def",
                "in",
                "--counted-in",
                str(counted_in),
                "--units",
                str(units),
                "--out",
                "out",
                "--record",
                "r",
            ]
            with mock.patch("sys.argv", argv):
                self.assertEqual(rescale_def.main(), 2)

    def test_writes_the_header_in_the_new_unit(self):
        header = "UNITS DISTANCE MICRONS 4000 ;\n"
        self.assertEqual(
            run(header, factor=16, units=1000), "UNITS DISTANCE MICRONS 1000 ;\n"
        )
        self.assertEqual(run(header), "UNITS DISTANCE MICRONS 4000 ;\n")
        self.assertRefused("UNITS DISTANCE MICRONS 4000\n", "UNITS")

    def test_rounds_only_when_asked_and_counts_it(self):
        text = DEF.replace(
            "( 1050944 1184448 0 ) ( 1054704 1184448 )",
            "( 1050946 1184448 0 ) ( 1054704 1184448 )",
        )
        self.assertRefused(text, "1050946")
        rescaler = rescale_def.Rescaler(4, 4000, True)
        out = "".join(
            rescaler.line(line, n) for n, line in enumerate(text.splitlines(True), 1)
        )
        self.assertIn("+ ROUTED M4 ( 262737 296112 0 ) ( 263676 296112 )", out)
        self.assertEqual(dict(rescaler.rounded), {"NETS": 1})
        self.assertEqual(run(DEF).count("262736"), 1)

    def test_refuses_a_coordinate_that_does_not_divide(self):
        self.assertRefused(
            DEF.replace("( 1050944 1184448 0 )", "( 1050945 1184448 0 )"), "1050945"
        )
        self.assertRefused(DEF.replace("17280 17280 N DO", "17281 17280 N DO"), "17281")

    def test_wiring_that_begins_on_the_entry_line(self):
        text = DEF.replace(
            "- VSS ( * VSS ) + USE GROUND\n + ROUTED M1 288",
            "- VSS ( * VSS ) + ROUTED M1 288",
        )
        want = SCALED.replace(
            "- VSS ( * VSS ) + USE GROUND\n + ROUTED M1 72",
            "- VSS ( * VSS ) + ROUTED M1 72",
        )
        self.assertEqual(run(text), want)

    def test_refuses_what_it_does_not_know(self):
        self.assertRefused(
            DEF.replace(" + ROUTED M4", " + SUBNET s ROUTED M4"), "SUBNET"
        )
        self.assertRefused(
            DEF.replace("+ ROUTED M4 ( 1050944", "+ ROUTED 68 ( 1050944"),
            "named like a number",
        )
        self.assertRefused(
            DEF.replace("+ ROUTED M4 ( 1050944", "+ ROUTED M4 100 ( 1050944"), "width"
        )
        self.assertRefused(
            DEF.replace(" + ROUTED M1 288", " + WEIGHT 2\n + ROUTED M1 288"), "WEIGHT"
        )
        self.assertRefused(DEF.replace("- rvia1", "- 7"), "named like a number")
        self.assertRefused(
            DEF.replace("ROW ROW_0 asap7sc7p5t", "GCELLGRID X 0 DO 1"), "GCELLGRID"
        )


if __name__ == "__main__":
    unittest.main()
