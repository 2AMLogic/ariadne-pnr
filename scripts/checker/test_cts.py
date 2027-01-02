"""Checks the CTS runner, Liberty reduction, connectivity and arrival parsing
without invoking external tools."""

import contextlib
import io
import json
import os
import re
import subprocess
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import cts

LIBERTY = """
library ("l") {
    pulling_resistance_unit : "1kohm";
    slew_derate_from_library : 1.0;
    slew_lower_threshold_pct_rise : 20.0;
    slew_upper_threshold_pct_rise : 80.0;
    cell ("ff") {
        ff ("IQ", "IQ_N") {}
        pin ("CLK") {
            rise_capacitance : 0.002;
        }
        pin ("CLK2") {
            capacitance : 0.0;
        }
    }
    cell ("buf") {
        pin ("A") {
            direction : "input";
            rise_capacitance : 0.0020000000;
        }
        pin ("X") {
            direction : "output";
            function : "(A)";
            max_capacitance : 0.1000000000;
            timing () {
                cell_rise ("t") {
                    index_1("0.1, 0.3");
                    index_2("0.01, 0.05, 0.1");
                    values("0.11, 0.15, 0.20", \\
                        "0.11, 0.15, 0.20");
                }
                rise_transition ("t") {
                    index_1("0.1, 0.3");
                    index_2("0.01, 0.05, 0.1");
                    values("0.02, 0.10, 0.20", \\
                        "0.02, 0.10, 0.20");
                }
            }
        }
    }
}
"""


def design(components, nets, ports=(("clk", "clk"),)):
    def section(name, records):
        return f"{name} {len(records)} ;\n" + "".join(f"    - {r} ;\n" for r in records) + f"END {name}\n"

    return (
        section("COMPONENTS", [f"{name} {master} + PLACED ( 0 0 ) N" for name, master in components])
        + section("PINS", [f"{name} + NET {net} + DIRECTION INPUT" for name, net in ports])
        + section("NETS", [f"{name} {ends} + USE SIGNAL" for name, ends in nets])
    )


BEFORE = design(
    [("f1", "ff"), ("f2", "ff")],
    [("clk", "( PIN clk ) ( f1 CLK ) ( f2 CLK )"), ("d", "( f1 Q ) ( f2 D )")],
)
BUFFERS = {"buf": ("A", "X")}


def after(clock_nets, extra=(("b", "buf"),), signal="( f1 Q ) ( f2 D )"):
    return design([("f1", "ff"), ("f2", "ff"), *extra], [*clock_nets, ("d", signal)])


GOOD = [("clk", "( PIN clk ) ( b A )"), ("n", "( b X ) ( f1 CLK ) ( f2 CLK )")]


class CtsCommand(unittest.TestCase):
    def setUp(self):
        self.work = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.serv = self.work / "serv"
        previous = self.serv / "placement-run"
        placed = previous / "placement" / "engine" / "placed.def"
        placed.parent.mkdir(parents=True)
        placed.write_text("UNITS DISTANCE MICRONS 1000 ;\n" + BEFORE)
        self.placement_manifest = self.serv / "placement.json"
        self.placement_manifest.write_text(json.dumps({
            "run_directory": previous.name,
            "engine": {"sha256": cts.driver.sha256(placed)},
        }))
        submission = previous / "submission"
        submission.mkdir()
        files = {}
        self.inputs = [placed]
        for name, content in (("tech.lef", ""), ("cells.lef", ""), ("cells.lib", LIBERTY)):
            path = submission / name
            path.write_text(content)
            files[name] = {"path": name, "sha256": cts.driver.sha256(path)}
            self.inputs.append(path)

        buffered_def = after(GOOD)
        report = {
            "summary": dict(buffers=1, sinks=2, latency_fs={}, skew_fs={},
                            wirelength_dbu={}, detour_dbu={}, largest_load_ff=4.0),
            "sinks": {
                "omitted": 0,
                "items": [
                    {"pin": pin, "arrival_fs": dict.fromkeys(("designed", "legalized", "rebalanced"), 1e5)}
                    for pin in ("f1/CLK", "f2/CLK")
                ],
            },
            "buffers": {"items": [{"cell": "buf"}]},
        }
        self.fail_matched = False
        self.transition = {
            "limit_ps": cts.SLEW_TARGET_PS,
            "worst_ps": {"designed": 98.0, "legalized": 160.0, "rebalanced": cts.SLEW_TARGET_PS},
            "root_stage": "modeled",
            "unmodeled_pins": 0,
        }

        def engine(command, **_):
            if command[:3] == ["docker", "image", "inspect"]:
                return subprocess.CompletedProcess(command, 0)
            request = Path(command[command.index("--request") + 1]).name
            if self.fail_matched and request == "request-matched.json":
                return subprocess.CompletedProcess(command, 101, stderr="matched engine failure\n")
            result = report
            if request == "request-slew.json" and self.transition is not None:
                result = report | {"summary": report["summary"] | {"transition": self.transition}}
            Path(command[command.index("--def-out") + 1]).write_text(buffered_def)
            Path(command[command.index("--output") + 1]).write_text(json.dumps(result))
            return subprocess.CompletedProcess(command, 0, stderr="")

        def measured_openroad(name, script, cwd, work, *, extra_env=None):
            if name == "layer-rc":
                return {}, "set_layer_rc -layer met3 -capacitance 2e-04 -resistance 1.5e-04\n"
            if name == "cts-openroad":
                Path(extra_env["OPENROAD_CHECKER_OUT"]).write_text(buffered_def)
                return {}, ""
            if name.startswith("check-"):
                return {}, "ARIADNE CHECK_PLACEMENT passed\n"
            self.assertTrue(name.startswith("time-"), name)
            slew = 0.15 if name == "time-engine-slew" else 0.1
            return {}, f"ARIADNE ARRIVAL f1/CLK 0.5 0.5 {slew}\nARIADNE ARRIVAL f2/CLK 0.5 0.5 {slew}\n"

        self.stdout = self.enterContext(contextlib.redirect_stdout(io.StringIO()))
        pdk = cts.driver.MANIFEST["pdk"] | {"files": files}
        self.enterContext(patch.dict(cts.driver.MANIFEST, pdk=pdk))
        self.pdk_root = self.work / "pdk"
        self.enterContext(
            patch.dict(os.environ, PDK_ROOT=str(self.pdk_root), XDG_CACHE_HOME=str(self.work / "cache"))
        )
        self.enterContext(patch.object(cts.place, "version", return_value="test"))
        self.enterContext(patch.object(cts, "BUFFERS", ["buf"]))
        self.enterContext(patch.object(cts.driver, "measured_openroad", side_effect=measured_openroad))
        self.enterContext(patch.object(cts.shutil, "which", return_value="docker"))
        self.enterContext(patch.object(cts.subprocess, "run", side_effect=engine))

    def run_cli(self):
        argv = ["run.py", "cts", "serv", "--work", str(self.work), "--cts", "ariadne-cts"]
        with patch.object(cts.sys, "argv", argv):
            cts.driver.main()

    def test_failed_matched_serv_run_keeps_last_passing_summary(self):
        self.run_cli()
        published = self.serv / "cts.json"
        passing = published.read_bytes()
        summary = json.loads(passing)
        self.assertEqual(summary["engine-matched"]["connectivity"]["verdict"], "passed")
        self.assertEqual(summary["transition_matched_limits"]["exit"], 0)
        self.assertEqual(summary["slew_bounded"]["exit"], 0)
        self.assertEqual(summary["engine-slew"]["connectivity"]["verdict"], "passed")
        self.assertEqual(summary["engine-slew"]["report"]["transition"], self.transition)
        self.assertAlmostEqual(summary["engine-slew"]["timing"]["largest_clock_slew_10_90_ps"], 200.0)
        self.assertFalse(self.pdk_root.exists())
        self.assertNotIn(str(self.pdk_root), (self.work / "bin" / "openroad").read_text())

        self.fail_matched = True
        with self.assertRaisesRegex(SystemExit, "exit 101.*matched engine failure"):
            self.run_cli()
        self.assertEqual(published.read_bytes(), passing)
        failed, = (attempt for attempt in (self.serv / "cts-runs").iterdir()
                   if attempt != self.serv / summary["run_directory"])
        attempt_summary = json.loads((failed / "cts" / "cts.json").read_text())
        matched = attempt_summary["transition_matched_limits"]
        self.assertEqual(matched["exit"], 101)
        self.assertEqual(matched["diagnostic"], "matched engine failure")
        self.assertEqual((failed / "cts" / "engine-matched.err").read_text(), "matched engine failure\n")

    def test_absent_saved_placement_inputs_skip_even_with_the_pdk_installed(self):
        installed = self.pdk_root / cts.driver.MANIFEST["pdk"]["name"]
        installed.mkdir(parents=True)
        for entry in cts.driver.MANIFEST["pdk"]["files"].values():
            (installed / entry["path"]).touch()
        for path in (self.placement_manifest, *self.inputs):
            with self.subTest(path=path.name):
                original = path.read_bytes()
                path.unlink()
                self.stdout.seek(0)
                self.stdout.truncate()
                try:
                    self.run_cli()
                finally:
                    path.write_bytes(original)
                self.assertIn("SKIPPED:", self.stdout.getvalue())
                self.assertIn(str(path), self.stdout.getvalue())
                self.assertFalse((self.serv / "cts-runs").exists())

    def test_changed_saved_placement_input_fails_digest_check(self):
        for path in self.inputs:
            with self.subTest(path=path.name):
                original = path.read_bytes()
                path.write_text("changed")
                try:
                    with self.assertRaisesRegex(SystemExit, r"SHA-256 .* the manifest pins"):
                        self.run_cli()
                finally:
                    path.write_bytes(original)
                self.assertFalse((self.serv / "cts.json").exists())

    def test_invalid_modeled_transition_keeps_last_passing_summary(self):
        self.run_cli()
        published = self.serv / "cts.json"
        passing = published.read_bytes()
        valid = self.transition
        cases = [
            (None, "missing summary.transition"),
            (valid | {"limit_ps": 100.0}, "requested .* limit"),
            (valid | {"root_stage": "unmodeled", "unmodeled_pins": 1}, "model every receiving pin"),
        ]
        cases.extend(
            (valid | {"worst_ps": {"rebalanced": value}}, "rebalanced worst transition")
            for value in (None, True, "100", -1.0, float("nan"), float("inf"), 150.01)
        )
        for transition, message in cases:
            with self.subTest(transition=transition):
                self.transition = transition
                with self.assertRaisesRegex(SystemExit, message):
                    self.run_cli()
                self.assertEqual(published.read_bytes(), passing)


class Model(unittest.TestCase):
    def test_line_through_the_delay_table(self):
        entry, figures = cts.buffer_model(LIBERTY, "buf", slew=0.2)
        self.assertEqual((entry["input"], entry["output"]), ("A", "X"))
        self.assertAlmostEqual(entry["input_capacitance_ff"], 2.0)
        self.assertAlmostEqual(entry["max_load_ff"], 100.0)
        # 0.10 ns + 1 ns/pF: 1 kohm and 100000 fs.
        self.assertAlmostEqual(entry["drive_resistance_ohm"], 1000.0)
        self.assertAlmostEqual(entry["intrinsic_delay_fs"], 100000.0)
        self.assertLess(figures["largest_residual_ps"], 1e-9)

    def test_limit_matched_to_the_input_transition(self):
        entry, _ = cts.buffer_model(LIBERTY, "buf", matched=True, slew=0.1)
        self.assertAlmostEqual(entry["max_load_ff"], 50.0)

    def test_line_through_the_transition_table_at_10_90(self):
        entry, _ = cts.buffer_model(LIBERTY, "buf", slew=0.2)
        pair, _ = cts.slew_model(LIBERTY, entry, slew=0.2)
        # The 20-80 % table rises 2 ns/pF from about zero; 10-90 % is 4/3 of it.
        loads, transitions = [0.01, 0.05, 0.1], [0.02, 0.10, 0.20]
        intercept, slope = cts.fit(list(zip(loads, transitions)))
        self.assertAlmostEqual(pair["slew_ps_per_ff"], slope * 4 / 3)
        self.assertAlmostEqual(pair["intrinsic_slew_ps"], max(intercept, 0.0) * 4000 / 3)

    def test_layer_rc_units(self):
        setup = "set_layer_rc -layer met3 -capacitance 2e-04 -resistance 1.5e-04\n"
        resistance, capacitance = cts.layer_rc(setup, "met3", LIBERTY)
        self.assertAlmostEqual(resistance, 0.15)
        self.assertAlmostEqual(capacitance, 0.2)


class OtherLibraryStyle(unittest.TestCase):
    """GF180MCU spells group names bare, states one `capacitance` per input
    and writes its RC values resistance first."""

    def test_bare_names_and_a_single_capacitance(self):
        liberty = re.sub(r'\b(cell|pin) \("([^"]+)"\)', r"\1(\2)", LIBERTY)
        liberty = liberty.replace("rise_capacitance :", "capacitance :")
        self.assertNotEqual(liberty, LIBERTY)
        self.assertEqual(
            cts.buffer_model(liberty, "buf", slew=0.2), cts.buffer_model(LIBERTY, "buf", slew=0.2)
        )

    def test_the_request_resistance_follows_the_library_unit(self):
        text = "UNITS DISTANCE MICRONS 2000 ;\n"
        # SKY130 states kohm, GF180MCU bare ohm; the request is in ohm/DBU.
        for stated, value, expected in (
            ('"1kohm"', "1.5e-04", 1.5e-4 * 1000 / 2000),
            ("1ohm", "2.25637e-04", 2.25637e-4 / 2000),
        ):
            with self.subTest(stated):
                liberty = LIBERTY.replace('"1kohm"', stated)
                setup = f"set_layer_rc -layer Metal4 -resistance {value} -capacitance 2e-04\n"
                request = cts.cts_request(text, "clk", setup, liberty, [], {}, "Metal4")
                self.assertAlmostEqual(request["wire"]["resistance_ohm_per_dbu"] / expected, 1.0)

    def test_a_space_before_the_colon_is_optional(self):
        pin = "rise_capacitance: 0.004;\ncapacitance : 0.001;\n"
        self.assertEqual(cts.input_capacitance(pin), 0.004)

    def test_rc_values_in_either_order(self):
        setup = "set_layer_rc -layer Metal4 -resistance 1.5e-04 -capacitance 2e-04\n"
        resistance, capacitance = cts.layer_rc(setup, "Metal4", LIBERTY)
        self.assertAlmostEqual(resistance, 0.15)
        self.assertAlmostEqual(capacitance, 0.2)


class ClockLoads(unittest.TestCase):
    def test_shared_pin_is_read_once_for_both_sinks(self):
        components, ports, nets = cts.netlist(BEFORE)
        with patch.object(cts, "cell_group", wraps=cts.cell_group) as lookup:
            pins, sinks, clocked = cts.clock_loads(components, nets, ports["clk"], "clk", LIBERTY)
        lookup.assert_called_once_with(LIBERTY, "ff")
        self.assertEqual(pins, {("ff", "CLK"): 2.0})
        self.assertEqual(sinks, ["f1/CLK", "f2/CLK"])
        self.assertEqual(clocked, {"f1", "f2"})

    def test_distinct_pins_on_one_master_include_zero_capacitance(self):
        components, ports, nets = cts.netlist(BEFORE)
        nets["clk"].update({("f1", "CLK2"), ("f2", "CLK2")})
        with patch.object(cts, "input_capacitance", wraps=cts.input_capacitance) as read:
            pins, sinks, _ = cts.clock_loads(components, nets, ports["clk"], "clk", LIBERTY)
        self.assertEqual(read.call_count, 2)
        self.assertEqual(pins, {("ff", "CLK"): 2.0, ("ff", "CLK2"): 0.0})
        self.assertEqual(sinks, ["f1/CLK", "f1/CLK2", "f2/CLK", "f2/CLK2"])

    def test_one_lookup_per_master_keeps_off_clock_flip_flops(self):
        components, ports, nets = cts.netlist(BEFORE)
        components.update(f3="ff", b1="buf", b2="buf")
        nets["clk"].add(("b1", "A"))
        _, _, clocked = cts.clock_loads(components, nets, ports["clk"], "clk", LIBERTY)
        with patch.object(cts, "cell_group", wraps=cts.cell_group) as lookup:
            flops = cts.flip_flops(components, LIBERTY)
        self.assertEqual([call.args[1] for call in lookup.call_args_list], ["ff", "buf"])
        self.assertEqual(flops, {"f1", "f2", "f3"})
        self.assertEqual(flops - clocked, {"f3"})
        self.assertEqual(clocked - flops, {"b1"})


class Connectivity(unittest.TestCase):
    def departures(self, text):
        return cts.compare(BEFORE, text, "clk", BUFFERS)

    def test_one_buffer_passes(self):
        result = self.departures(after(GOOD))
        self.assertEqual(result["verdict"], "passed", result["first_departures"])
        self.assertEqual(result["sinks_reached"], 2)
        self.assertEqual(result["buffers_per_path"], [1])

    def test_each_departure_is_found(self):
        cases = {
            "lost sink": after([GOOD[0], ("n", "( b X ) ( f1 CLK )")]),
            "moved signal endpoint": after(GOOD, signal="( f1 Q )"),
            "driver conflict": after([GOOD[0], ("n", "( b X ) ( f1 CLK ) ( f2 CLK ) ( f1 Q )")]),
            "cycle": after([("clk", "( PIN clk ) ( b A )"), ("n", "( b X ) ( c A ) ( f1 CLK ) ( f2 CLK )"),
                            ("m", "( c X ) ( b A )")], extra=(("b", "buf"), ("c", "buf"))),
            "disconnected branch": after([*GOOD, ("m", "( c X )")], extra=(("b", "buf"), ("c", "buf"))),
            "inverter": after(GOOD, extra=(("b", "inv"),)),
            "changed master": design([("f1", "ff"), ("f2", "other"), ("b", "buf")], [*GOOD, ("d", "( f1 Q ) ( f2 D )")]),
        }  # fmt: skip
        for name, text in cases.items():
            with self.subTest(name):
                self.assertEqual(self.departures(text)["verdict"], "failed")

    def test_loads_that_drive_nothing(self):
        text = after([GOOD[0], ("n", "( b X ) ( f1 CLK ) ( f2 CLK ) ( load A )")], extra=(("b", "buf"), ("load", "inv")))
        self.assertEqual(cts.added_loads(BEFORE, text), {"inv": 1})


class Arrivals(unittest.TestCase):
    def test_every_sink_must_be_timed_once(self):
        log = "ARIADNE ARRIVAL f1/CLK 0.5 0.5 0.1\nARIADNE ARRIVAL f2/CLK INF -INF 0.0\nARIADNE ARRIVAL g/CLK 1 1 0.2\n"
        found, missing, extra = cts.arrivals(log, ["f1/CLK", "f2/CLK", "f3/CLK"])
        self.assertEqual(found, {"f1/CLK": 0.5})
        self.assertEqual(missing, ["f2/CLK", "f3/CLK"])
        self.assertEqual(extra, ["g/CLK"])
        self.assertEqual(cts.largest_slew(log), 0.2)


if __name__ == "__main__":
    unittest.main()
