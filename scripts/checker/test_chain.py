"""Exercise the chain runner's diagnostics and publication gate without a PDK or a tool."""

import contextlib
import io
import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import chain


class Openroad(unittest.TestCase):
    def test_stage_invocation_and_diagnostics(self):
        work = Path(self.enterContext(tempfile.TemporaryDirectory()))
        run = work / "build"
        logs = run / "logs"
        logs.mkdir(parents=True)
        stdout = "ARIADNE IMPORT OK\n[WARNING TEST-1] from stdout\n"
        stderr = "[WARNING ODB-0220] ignored\n[ERROR TEST-2] from stderr\n"
        (logs / "read-route.err").write_text(stderr)
        with patch.object(chain.driver, "measured", return_value=({}, stdout)) as measured:
            log, findings = chain.openroad(
                "read-route", "import-def.tcl", run, work, "route", {"OPENROAD_CHECKER_DEF": "custom.def"}
            )
        measured.assert_called_once_with(
            "read-route", ["openroad", "-no_init", "-exit", "import-def.tcl"], run, work,
            extra_env={
                "OPENROAD_CHECKER_LEF": f"{run / 'tech.lef'} {run / 'cells.lef'}",
                "OPENROAD_CHECKER_TECH_LEF": str(run / "tech.lef"),
                "OPENROAD_CHECKER_CELL_LEF": str(run / "cells.lef"),
                "OPENROAD_CHECKER_DEF": "custom.def",
            },
        )
        self.assertEqual((run / "import-def.tcl").read_bytes(), (chain.HERE / "import-def.tcl").read_bytes())
        self.assertEqual(log, stdout + stderr)
        self.assertEqual(findings, ["[WARNING TEST-1] from stdout", "[ERROR TEST-2] from stderr"])


class Publication(unittest.TestCase):
    def setUp(self):
        self.work = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.errors = []
        self.enterContext(contextlib.redirect_stdout(io.StringIO()))
        self.enterContext(patch.object(chain, "chain", side_effect=self.chain))
        self.enterContext(patch.object(chain, "openroad", side_effect=self.openroad))
        self.enterContext(patch.object(chain, "power_grid", return_value={}))
        self.enterContext(patch.object(chain, "equivalence", return_value=({}, {"status": "equivalent"})))
        self.enterContext(patch.object(chain.place, "version", return_value="stub"))

    @staticmethod
    def chain(design, work, directory, binaries, settings):
        (directory / "logs").mkdir(parents=True)
        (directory / "netlist.v").write_text("")
        for stage in (*chain.STAGES, chain.HOLD):
            (directory / chain.def_name(stage)).write_text("COMPONENTS 0 ;\n")
        return directory, [], {}

    def openroad(self, name, script, run, work, stage, extra=None):
        log = "ARIADNE IMPORT OK stub\nARIADNE CHECK_PLACEMENT passed\n"
        (run / "logs" / f"{name}.out").write_text(log)
        return log, [f"[WARNING X-1] {n}" for n in range(25)] + self.errors

    def test_an_error_past_the_listed_diagnostics_prevents_publication(self):
        published = self.work / "serv" / "chain.json"
        self.errors = ["[ERROR X-2] late"]
        with self.assertRaisesRegex(SystemExit, "did not read"):
            chain.run("serv", self.work, None)
        self.assertFalse(published.exists())

        self.errors = []
        chain.run("serv", self.work, None)
        stage = json.loads(published.read_text())["stages"]["power"]
        self.assertEqual((stage["openroad_errors"], len(stage["openroad_diagnostics"])), (0, 20))

    def test_a_failed_placement_check_of_any_placed_stage_prevents_publication(self):
        for stage in chain.PRE_ROUTE[chain.PRE_ROUTE.index("place"):]:
            def openroad(name, *arguments, failing=f"check-{stage}"):
                log, findings = self.openroad(name, *arguments)
                if name == failing:
                    log = "ARIADNE CHECK_PLACEMENT failed DPL-0033\n"
                    (arguments[1] / "logs" / f"{name}.out").write_text(log)
                return log, findings

            with self.subTest(stage), patch.object(chain, "openroad", side_effect=openroad):
                with self.assertRaisesRegex(SystemExit, f"did not pass the {stage} DEF"):
                    chain.run("serv", self.work, None)
                self.assertFalse((self.work / "serv" / "chain.json").exists())

    def test_routed_chain_compares_the_reports_and_requires_a_checker_pass(self):
        published = self.work / "counter" / "chain.json"

        def build(design, work, directory, binaries, settings):
            run, _, steps = self.chain(design, work, directory / "build", binaries, settings)
            submission = directory / "submission"
            submission.mkdir()
            report = {"verdict": verdict, "gates": []}
            (submission / "report.json").write_text(json.dumps(report))
            second = directory.name == "2"
            (submission / "output.spef").write_bytes(b"changed" if second and different == "spef" else b"extracted")
            vias = 2 if second and different == "route" else 1
            totals = {"unrouted": unrouted, "violations": violations, "vias": vias}
            (run / "route.json").write_text(json.dumps({"totals": totals}))
            return run, ["route.json", "../submission/output.spef", "../submission/report.json"], steps

        verdict, different = "pass", False
        unrouted, violations = 0, 0
        grids = {"supplies": {"VPWR": "passed", "VGND": "passed"}}
        with patch.object(chain, "power_grid", return_value=grids) as grid:
            chain.run("counter", self.work, None, build=build)
            self.assertEqual(grid.call_args.args[-1], "route")
        verdict = "unverified"
        with self.assertRaisesRegex(SystemExit, "ariadne-check: unverified"):
            chain.run("counter", self.work, None, build=build)
        chain.run("counter", self.work, None, build=build, allow_unverified=True)
        self.assertEqual(json.loads(published.read_text())["check"]["verdict"], "unverified")
        previous = published.read_bytes()
        verdict = "fail"
        with self.assertRaisesRegex(SystemExit, "ariadne-check: fail"):
            chain.run("counter", self.work, None, build=build, allow_unverified=True)
        verdict = "pass"
        for different, filename in (("route", "route.json"), ("spef", "../submission/output.spef")):
            with self.subTest(filename), self.assertRaisesRegex(SystemExit, f"different {filename}"):
                chain.run("counter", self.work, None, build=build)
        different = False
        for unrouted, violations in ((1, 0), (0, 1)):
            with self.subTest(unrouted=unrouted, violations=violations):
                with self.assertRaisesRegex(SystemExit, "unjoined terminals or violations"):
                    chain.run("counter", self.work, None, build=build)
        self.assertEqual(published.read_bytes(), previous)

    def test_both_builds_and_the_verification_use_settings_read_once(self):
        hold = {"cells": ["override"]}
        supplies = [{"net": "VDD_TEST"}, {"net": "VSS_TEST"}]
        embedded = {"hdl_toplevel": "embedded_top"}
        separate = {"hdl_toplevel": "separate_top"}
        base = {"power": {"supplies": supplies}, "hold": {"cells": ["file"]}}
        for name, own, extra, expected in (
            ("separate floorplan", base, None, base | {"floorplan": separate}),
            ("embedded floorplan and hold override", base | {"floorplan": embedded}, {"hold": hold},
             base | {"floorplan": embedded, "hold": hold}),
        ):
            with self.subTest(name):
                here = self.work / name
                design = here / "designs" / "toy"
                design.mkdir(parents=True)
                (design / "settings.json").write_text(json.dumps(own))
                (design / "floorplan.json").write_text(json.dumps(separate))
                received = []

                def build(design_name, work, directory, binaries, settings):
                    received.append((directory, json.loads(json.dumps(settings))))
                    # Edits after the attempt starts must not reach the second build or the verification.
                    for path in design.iterdir():
                        path.write_text("{}")
                    return self.chain(design_name, work, directory, binaries, settings)

                with (
                    patch.object(chain, "HERE", here),
                    patch.object(chain, "power_grid", return_value={}) as grid,
                    patch.object(chain, "equivalence", return_value=({}, {"status": "equivalent"})) as equivalence,
                ):
                    chain.run("toy", here, None, build=build, settings_name="settings.json", extra_settings=extra)
                self.assertEqual([settings for _, settings in received], [expected, expected])
                first, second = (directory for directory, _ in received)
                self.assertNotEqual(first, second)
                self.assertEqual(grid.call_args.args[4], ["VDD_TEST", "VSS_TEST"])
                self.assertEqual(equivalence.call_args.args[2], expected["floorplan"]["hdl_toplevel"])
                published = json.loads((here / "toy" / "chain.json").read_text())
                self.assertEqual(tuple(published["stages"]), chain.sequence(expected))
                self.assertIn(chain.HOLD, published["stages"])

    def test_a_failed_power_grid_prevents_publication(self):
        verdicts = {"supplies": {"VPWR": "passed", "VGND": "failed: PSM-0069"}}
        with patch.object(chain, "power_grid", return_value=verdicts):
            with self.assertRaisesRegex(SystemExit, "check_power_grid VGND"):
                chain.run("serv", self.work, None)
        self.assertFalse((self.work / "serv" / "chain.json").exists())


if __name__ == "__main__":
    unittest.main()
