"""Check the GF180 counter's routing coverage and PDK choices without a PDK."""

import json
import tempfile
import unittest
from pathlib import Path

import gf180_counter as gf


class Counter(unittest.TestCase):
    def test_the_clock_report_must_cover_every_terminal_of_the_powered_def(self):
        with tempfile.TemporaryDirectory() as tmp:
            run = Path(tmp)
            (run / "7-power.def").write_text(
                "COMPONENTS 1 ;\n- u ff ;\nEND COMPONENTS\n"
                "PINS 1 ;\n- clk + NET clock ;\nEND PINS\n"
                "NETS 2 ;\n- clock ( u CK ) + USE CLOCK ;\n- unused ( u Q ) ;\nEND NETS\n"
            )
            net = {"name": "clock", "terminals": 2}
            report = {"nets": [net], "totals": {"nets": 1}, "nets_omitted": 0}
            path = run / "route.json"
            path.write_text(json.dumps(report))
            gf.verify_route(run)
            for wrong in ({"name": "unused"}, {"terminals": 1}):
                with self.subTest(wrong):
                    path.write_text(json.dumps(report | {"nets": [net | wrong]}))
                    with self.assertRaisesRegex(SystemExit, "signal terminals"):
                        gf.verify_route(run)

    def test_the_route_stream_and_the_checker_use_the_same_gf_layers(self):
        checker = json.loads((gf.HERE / "designs/counter" / gf.SETTINGS).read_text())["checker"]
        request = gf.checker_request("counter", checker)
        stack = request["stack"]
        self.assertEqual(
            {entry["name"]: entry["layer"] for entry in stack["conductors"] + stack["vias"]},
            checker["layer_map"],
        )
        self.assertEqual(stack["vias"][-1]["between"], ["Metal4", "Metal5"])
        self.assertEqual(stack["wells"], ["Nwell", "Pwell"])
        self.assertEqual(request["drc"]["deck"], "gf180mcu")
        self.assertEqual(request["metrics"]["sta"]["cell_library"], "gf180mcu_fd_sc_mcu7t5v0")
        self.assertEqual(request["metrics"]["sta"]["corner"], "tt_025C_5v00")
        self.assertIn("rules.openrcx.gf180mcuD.nom", request["metrics"]["extractor"])


if __name__ == "__main__":
    unittest.main()
