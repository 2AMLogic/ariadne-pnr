"""Checks the Liberty reduction, the connectivity comparison and the arrival
parser of `cts.py`, which need no tool."""

import unittest

import cts

LIBERTY = """
library ("l") {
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

    def test_layer_rc_units(self):
        setup = "set_layer_rc -layer met3 -capacitance 2e-04 -resistance 1.5e-04\n"
        resistance, capacitance = cts.layer_rc(setup, "met3")
        self.assertAlmostEqual(resistance, 0.15)
        self.assertAlmostEqual(capacitance, 0.2)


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
