"""Exercise the chain runner's publication gate without a PDK or a tool."""

import contextlib
import io
import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import chain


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
    def chain(design, work, directory, binaries):
        (directory / "logs").mkdir(parents=True)
        (directory / "netlist.v").write_text("")
        for stage in chain.STAGES:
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
        for stage in chain.PLACED:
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

    def test_a_failed_power_grid_prevents_publication(self):
        verdicts = {"supplies": {"VPWR": "passed", "VGND": "failed: PSM-0069"}}
        with patch.object(chain, "power_grid", return_value=verdicts):
            with self.assertRaisesRegex(SystemExit, "check_power_grid VGND"):
                chain.run("serv", self.work, None)
        self.assertFalse((self.work / "serv" / "chain.json").exists())


if __name__ == "__main__":
    unittest.main()
