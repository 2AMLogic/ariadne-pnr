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


class DensityFill(unittest.TestCase):
    def check(self, **options):
        """`check_routed` on a stub merge. Returns the commands it measured,
        the files two runs compare and the GDS the checker saw."""
        work = Path(self.enterContext(tempfile.TemporaryDirectory()))
        run, submission = work / "build", work / "submission"
        run.mkdir()
        submission.mkdir()
        made, steps, commands, seen = [], {}, [], []

        def merge(*arguments, **keywords):
            self.assertNotIn("density_fill", keywords)
            (submission / "output.gds").write_bytes(b"merged")
            (submission / "output.spef").write_bytes(b'*DATE "today"\n')

        def measured(name, command, *arguments):
            commands.append(command)
            self.assertEqual((run / "unfilled.gds").read_bytes(), b"merged")
            Path(command[command.index("--gds-out") + 1]).write_bytes(b"filled")
            return {}, ""

        def verdict(*arguments, **keywords):
            seen.append((submission / "output.gds").read_bytes())
            return {}, "{}"

        with patch.object(chain.driver, "checker_submission", side_effect=merge), \
                patch.object(chain.driver, "measured", side_effect=measured), \
                patch.object(chain.driver, "verdict", side_effect=verdict):
            chain.check_routed(run, submission, work, Path("/bin"), "top", made, steps, **options)
        return commands, made, seen

    def test_the_checker_reads_the_filled_gds_and_both_runs_compare_it(self):
        request = chain.HERE / "designs/counter/density-fill-gf180mcuD.json"
        commands, made, seen = self.check(density_fill=request)
        self.assertEqual(seen, [b"filled"])
        self.assertEqual(len(commands), 1)
        self.assertEqual(commands[0][0], "/bin/ariadne-density-fill")
        self.assertEqual(commands[0][commands[0].index("--def") + 1], "8-route.def")
        for name in ("density-fill-request.json", "density-fill.json", "unfilled.gds", "../submission/output.gds"):
            self.assertIn(name, made)

    def test_a_chain_without_fill_submits_the_merged_gds(self):
        commands, made, seen = self.check()
        self.assertEqual((commands, seen), ([], [b"merged"]))
        self.assertFalse([name for name in made if "fill" in name])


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

        def build(design, work, directory, binaries):
            run, _, steps = self.chain(design, work, directory / "build", binaries)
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

    def test_a_failed_power_grid_prevents_publication(self):
        verdicts = {"supplies": {"VPWR": "passed", "VGND": "failed: PSM-0069"}}
        with patch.object(chain, "power_grid", return_value=verdicts):
            with self.assertRaisesRegex(SystemExit, "check_power_grid VGND"):
                chain.run("serv", self.work, None)
        self.assertFalse((self.work / "serv" / "chain.json").exists())


if __name__ == "__main__":
    unittest.main()
