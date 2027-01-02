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

    def test_the_density_fill_request_keeps_the_deck_limits(self):
        request = json.loads((gf.HERE / "designs/counter" / gf.DENSITY_FILL).read_text())
        layers = {entry["layer"]: entry for entry in request["layers"]}
        drawn = json.loads((gf.HERE / "designs/counter" / gf.SETTINGS).read_text())["checker"]["layer_map"]
        poly2 = [30, 0]

        def near(entry):
            return {tuple(item["gds"]): item["spacing_nm"] for item in entry["keepouts"]}

        for i in range(1, 6):
            metal = layers.pop(f"Metal{i}")
            layer = drawn[f"Metal{i}"]
            self.assertEqual((metal["drawn"], metal["fill"]), ([layer], [layer[0], 4]))
            # DM.1, DM.2b, DM.3 and Mn.4.
            self.assertEqual((metal["width_nm"], metal["height_nm"]), (2000, 2000))
            self.assertGreaterEqual(metal["spacing_nm"], 980)
            self.assertGreaterEqual(metal["circuit_spacing_nm"], 2000)
            self.assertGreater(metal["target_pct"], 30)
            # DM.4 to DM.7. The layer before Metal1 is Poly2.
            around = [drawn[f"Metal{i - 1}"] if i > 1 else poly2]
            around += [drawn[f"Metal{i + 1}"]] if i < 5 else []
            for pair in around:
                self.assertGreaterEqual(near(metal).get(tuple(pair), 0), 1000, (i, pair))
            # GR.2 applies to every metal. EF.18 and EF.19 cover Metal1 and Metal2.
            self.assertEqual(near(metal)[167, 5], 10000)
            if i <= 2:
                self.assertEqual(near(metal)[125, 5], request["grid_nm"])
        poly = layers.pop("Poly2")
        self.assertFalse(layers)
        active = poly["support"]
        self.assertEqual((poly["fill"], active["fill"]), ([30, 4], [22, 4]))
        # DPF.1, DCF.1c, DPF.2b, DCF.2b, DPF.5, DCF.4, PL.8 and DCF.1d.
        self.assertEqual((poly["width_nm"], poly["height_nm"], active["inset_nm"]), (5600, 5600, 300))
        self.assertGreaterEqual(poly["spacing_nm"], 1100)
        self.assertGreaterEqual(active["spacing_nm"], 1900)
        self.assertGreaterEqual(poly["circuit_spacing_nm"], 5000)
        self.assertGreaterEqual(active["circuit_spacing_nm"], 3500)
        self.assertGreater(poly["target_pct"], 14)
        self.assertEqual(near(poly)[167, 5], 10000)  # GR.2
        # DPF.12 and DPF.13.
        for name in ("Metal1", "Metal2"):
            self.assertGreaterEqual(near(poly).get(tuple(drawn[name]), 0), 2000, name)
        self.assertLessEqual(active["max_pct"], 70)


if __name__ == "__main__":
    unittest.main()
