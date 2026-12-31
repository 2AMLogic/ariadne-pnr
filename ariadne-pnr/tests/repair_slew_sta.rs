//! The slew repair of the long-wire fixture, checked by OpenSTA inside
//! OpenROAD, run as an external binary. Before and after the repair the
//! design is timed at one corner: a Liberty library whose output transition
//! tables are the lines the model is given, and a SPEF written from the
//! placement over the Steiner tree with the model's resistance and
//! capacitance per DBU. Every sink of the long net is above the limit
//! before, and at or below it after. The delay calculator is `arnoldi`:
//! OpenSTA's default, `dmp_ceff_elmore`, was observed to carry the driver's
//! transition to the sinks of the long net unchanged. The test needs `openroad` on `PATH`;
//! without it it prints `SKIPPED` and returns, which is not evidence of a
//! verdict. Reproduce with
//!
//! ```text
//! cargo test -p ariadne-pnr --test repair_slew_sta -- --nocapture
//! ```
mod builders;
#[path = "repair/common.rs"]
mod common;
#[path = "repair/slew.rs"]
mod fixtures;

use ariadne_pnr::def::{Connection, Design, Placement};
use ariadne_pnr::metrics::steiner;
use ariadne_pnr::repair::{self, Guidance, RepairOptions};
use common::*;
use fixtures::*;
use std::collections::HashMap;
use std::fmt::Write;
use std::process::Command;

fn openroad() -> bool {
    let ready = Command::new("openroad")
        .arg("-version")
        .output()
        .is_ok_and(|output| output.status.success());
    if !ready {
        eprintln!("SKIPPED: this test needs openroad on PATH and it is not installed");
    }
    ready
}

/// The fixture LEF with the two routing layers its pins are drawn on.
fn lef() -> String {
    let layers: String = [("M1", "HORIZONTAL"), ("M2", "VERTICAL")]
        .iter()
        .map(|(name, direction)| {
            format!(
                "LAYER {name} TYPE ROUTING ; DIRECTION {direction} ; PITCH 0.2 ; \
                 WIDTH 0.1 ; END {name}\n"
            )
        })
        .collect();
    lef_text().replacen("END UNITS\n", &format!("END UNITS\n{layers}"), 1)
}

/// Liberty of the fixture's buffers and inverter, times in ns and loads in
/// fF, with the slew thresholds of the model.
fn liberty(options: &RepairOptions) -> String {
    let slew = options.slew.as_ref().unwrap();
    let mut text = String::from(
        "library (slew) {\n delay_model : table_lookup;\n time_unit : \"1ns\";\n \
         capacitive_load_unit (1, ff);\n voltage_unit : \"1V\";\n \
         nom_voltage : 1.8;\n nom_temperature : 25;\n nom_process : 1;\n",
    );
    for edge in ["rise", "fall"] {
        for (name, value) in [
            ("slew_lower_threshold_pct", 10),
            ("slew_upper_threshold_pct", 90),
            ("input_threshold_pct", 50),
            ("output_threshold_pct", 50),
        ] {
            writeln!(text, " {name}_{edge} : {value};").unwrap();
        }
    }
    text.push_str(
        " lu_table_template (load) { variable_1 : total_output_net_capacitance; \
         index_1 (\"0, 1000\"); }\n",
    );
    for (cell, output, function, sense) in [
        ("RBUF_1", "Z", "A", "positive_unate"),
        ("RBUF_2", "Z", "A", "positive_unate"),
        ("RBUF_4", "Z", "A", "positive_unate"),
        ("RINV_1", "ZN", "!A", "negative_unate"),
    ] {
        let drive = slew.cell_drivers[cell];
        let capacitance = options.pin_capacitance_ff[&(cell.to_owned(), "A".to_owned())];
        let low = drive.intrinsic_slew_ps / 1000.0;
        let high = low + drive.slew_ps_per_ff;
        writeln!(
            text,
            " cell ({cell}) {{\n  pin (A) {{ direction : input; capacitance : {capacitance}; }}\n  \
             pin ({output}) {{ direction : output; function : \"{function}\";\n   \
             timing () {{ related_pin : \"A\"; timing_sense : {sense};\n    \
             cell_rise (load) {{ values (\"0.01, 0.01\"); }}\n    \
             cell_fall (load) {{ values (\"0.01, 0.01\"); }}\n    \
             rise_transition (load) {{ values (\"{low}, {high}\"); }}\n    \
             fall_transition (load) {{ values (\"{low}, {high}\"); }} }} }}\n }}"
        )
        .unwrap();
    }
    text + "}\n"
}

/// The netlist of a design whose ports are named as their nets.
fn verilog(design: &Design) -> String {
    let ports: Vec<&str> = design.pins.iter().map(|pin| pin.name.as_str()).collect();
    let mut text = format!("module top ({});\n", ports.join(", "));
    for pin in &design.pins {
        let direction = match pin.direction {
            Some(ariadne_pnr::def::PinDirection::Input) => "input",
            _ => "output",
        };
        writeln!(text, "  {direction} {};", pin.name).unwrap();
    }
    for net in &design.nets {
        if !ports.contains(&net.name.as_str()) {
            writeln!(text, "  wire {};", net.name).unwrap();
        }
    }
    for component in &design.components {
        let connections: Vec<String> = design
            .nets
            .iter()
            .flat_map(|net| {
                net.connections
                    .iter()
                    .filter_map(move |connection| match connection {
                        Connection::Component {
                            component: owner,
                            pin,
                        } if *owner == component.name => Some(format!(".{pin}({})", net.name)),
                        _ => None,
                    })
            })
            .collect();
        writeln!(
            text,
            "  {} {} ({});",
            component.model,
            component.name,
            connections.join(", ")
        )
        .unwrap();
    }
    text + "endmodule\n"
}

/// Twice the pin's point in DBU, from the fixture's own cell table.
fn point(design: &Design, connection: &Connection) -> (i128, i128) {
    let (x, y) = match connection {
        Connection::Component { component, pin } => {
            let found = design
                .components
                .iter()
                .find(|entry| entry.name == *component)
                .unwrap();
            let (Placement::Placed(at) | Placement::Fixed(at) | Placement::Cover(at)) =
                found.placement
            else {
                panic!("{component} is placed");
            };
            pin_center(&found.model, pin, at.location)
        }
        Connection::Pin(name) => {
            let port = design.pins.iter().find(|pin| pin.name == *name).unwrap();
            let (Placement::Placed(at) | Placement::Fixed(at) | Placement::Cover(at)) =
                port.ports[0].placement
            else {
                panic!("{name} is placed");
            };
            (at.location.0 as f64, at.location.1 as f64)
        }
    };
    ((2.0 * x).round() as i128, (2.0 * y).round() as i128)
}

/// The wire parasitics of every net of the placement, in Ω and fF.
fn spef(design: &Design, options: &RepairOptions) -> String {
    let resistance = options.slew.as_ref().unwrap().wire_resistance_ohm_per_dbu;
    let mut text = String::from("*SPEF \"IEEE 1481-1998\"\n*DESIGN \"top\"\n");
    for key in ["DATE", "VENDOR", "PROGRAM", "VERSION", "DESIGN_FLOW"] {
        writeln!(text, "*{key} \"-\"").unwrap();
    }
    text.push_str(
        "*DIVIDER /\n*DELIMITER :\n*BUS_DELIMITER [ ]\n*T_UNIT 1 NS\n*C_UNIT 1 FF\n\
         *R_UNIT 1 OHM\n*L_UNIT 1 HENRY\n",
    );
    for net in &design.nets {
        let points: Vec<_> = net.connections.iter().map(|c| point(design, c)).collect();
        let tree = steiner::tree(&points).unwrap();
        let mut names: HashMap<usize, String> = HashMap::new();
        let mut pins = String::new();
        // Pins that share a point, joined by a negligible resistance.
        let mut joined = Vec::new();
        for (connection, at) in net.connections.iter().zip(&points) {
            let index = tree.points.iter().position(|p| p == at).unwrap();
            let name = match connection {
                Connection::Component { component, pin } => {
                    let way = if pin.starts_with('Z') { "O" } else { "I" };
                    writeln!(pins, "*I {component}:{pin} {way}").unwrap();
                    format!("{component}:{pin}")
                }
                Connection::Pin(name) => {
                    let port = design.pins.iter().find(|pin| pin.name == *name).unwrap();
                    let way = match port.direction {
                        Some(ariadne_pnr::def::PinDirection::Input) => "I",
                        _ => "O",
                    };
                    writeln!(pins, "*P {name} {way}").unwrap();
                    name.clone()
                }
            };
            match names.get(&index) {
                Some(first) => joined.push((first.clone(), name)),
                None => {
                    names.insert(index, name);
                }
            }
        }
        let node = |index: usize| {
            names
                .get(&index)
                .cloned()
                .unwrap_or_else(|| format!("{}:{index}", net.name))
        };
        let mut capacitance = vec![0.0; tree.points.len()];
        let mut resistors = String::new();
        for (k, &(a, b)) in tree.edges.iter().enumerate() {
            let (p, q) = (tree.points[a], tree.points[b]);
            let length = ((p.0 - q.0).abs() + (p.1 - q.1).abs()) as f64 / 2.0;
            let half = options.wire_capacitance_ff_per_dbu * length / 2.0;
            capacitance[a] += half;
            capacitance[b] += half;
            let ohms = resistance * length;
            writeln!(resistors, "{} {} {} {ohms}", k + 1, node(a), node(b)).unwrap();
        }
        for (k, (a, b)) in joined.iter().enumerate() {
            writeln!(resistors, "{} {a} {b} 0.001", tree.edges.len() + k + 1).unwrap();
        }
        let total: f64 = capacitance.iter().sum();
        write!(text, "\n*D_NET {} {total}\n*CONN\n{pins}*CAP\n", net.name).unwrap();
        for (index, value) in capacitance.iter().enumerate() {
            writeln!(text, "{} {} {value}", index + 1, node(index)).unwrap();
        }
        write!(text, "*RES\n{resistors}*END\n").unwrap();
    }
    text
}

/// The slowest transition OpenSTA finds at each of `pins`, in ps.
fn time(design: &Design, options: &RepairOptions, pins: &[String], name: &str) -> Vec<f64> {
    let dir =
        std::env::temp_dir().join(format!("ariadne-repair-sta-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let port = options.slew.as_ref().unwrap().port_drivers["in"];
    let input = (port.intrinsic_slew_ps + port.slew_ps_per_ff * 2.0) / 1000.0;
    let script = format!(
        "read_lef cells.lef\nread_liberty cells.lib\nread_verilog design.v\nlink_design top\n\
         read_spef design.spef\nset_delay_calculator arnoldi\n\
         set_input_transition {input} [all_inputs]\n\
         foreach p {{{}}} {{ puts \"SLEW $p [get_property [get_pins $p] slew_max]\" }}\n",
        pins.join(" ")
    );
    for (file, text) in [
        ("cells.lef", lef()),
        ("cells.lib", liberty(options)),
        ("design.v", verilog(design)),
        ("design.spef", spef(design, options)),
        ("time.tcl", script),
    ] {
        std::fs::write(dir.join(file), text).unwrap();
    }
    let output = Command::new("openroad")
        .args(["-no_splash", "-exit", "time.tcl"])
        .current_dir(&dir)
        .output()
        .expect("openroad runs");
    let log = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success(), "openroad on {name}:\n{log}");
    let found: Vec<f64> = log
        .lines()
        .filter_map(|line| line.strip_prefix("SLEW "))
        .map(|line| {
            let value = line.split_whitespace().nth(1).unwrap();
            1000.0 * value.parse::<f64>().unwrap()
        })
        .collect();
    assert_eq!(found.len(), pins.len(), "openroad on {name}:\n{log}");
    let _ = std::fs::remove_dir_all(&dir);
    found
}

#[test]
fn opensta_sees_the_sinks_move_from_above_the_limit_to_within_it() {
    if !openroad() {
        return;
    }
    let design = chain_design();
    let options = chain_options(LIMIT);
    let guidance = Guidance::parse(&chain_guidance(&[], true)).unwrap();
    let repaired = repair::repair(&design, &library(), &guidance, &options).unwrap();
    // The sinks the repair targets: those above the limit before it.
    let sinks: Vec<String> = (3..=8).map(|k| format!("s{k}/A")).collect();
    let before = time(&design, &options, &sinks, "before");
    let after = time(&repaired.design, &options, &sinks, "after");
    for ((sink, before), after) in sinks.iter().zip(before).zip(after) {
        eprintln!("RESULT {sink}: {before:.1} ps before, {after:.1} ps after, limit {LIMIT} ps");
        assert!(before > LIMIT, "{sink} before: {before}");
        assert!(after <= LIMIT, "{sink} after: {after}");
    }
}
