//! The slew fixtures: the parameters and guidance laid over the designs of
//! `common.rs`, and the model worked by hand for a net along one row.
#![allow(dead_code)]
use super::common::*;
use ariadne_pnr::def::{Connection, Design, Placement};
use ariadne_pnr::repair::{RepairOptions, SlewDriver, SlewOptions};
use std::collections::HashMap;

/// The transition limit of the long-wire fixture, in ps.
pub const LIMIT: f64 = 200.0;
/// The wire resistance of the long-wire fixture, in Ω/DBU.
pub const RESISTANCE: f64 = 1.0;

fn driver(intrinsic_slew_ps: f64, slew_ps_per_ff: f64) -> SlewDriver {
    SlewDriver {
        intrinsic_slew_ps,
        slew_ps_per_ff,
    }
}

/// Every cell of the fixtures that drives, the buffers stronger in turn.
fn cell_drivers(scale: f64) -> HashMap<String, SlewDriver> {
    [
        ("RBUF_1", 2.0),
        ("RBUF_2", 1.0),
        ("RBUF_4", 0.5),
        ("RINV_1", 1.0),
        ("RNAND2_1", 1.0),
        ("RDFF_1", 1.0),
    ]
    .into_iter()
    .map(|(cell, per_ff)| (cell.to_owned(), driver(10.0, per_ff * scale)))
    .collect()
}

/// The upsizing fixture's options: a nearly resistance-free wire and buffers
/// of 20, 10 and 5 ps/fF.
pub fn upsizing_options(limit: f64) -> RepairOptions {
    let mut options = options();
    for port in ["out1", "out2", "out3"] {
        options.port_capacitance_ff.insert(port.to_owned(), 1.0);
    }
    options.slew = Some(SlewOptions {
        wire_resistance_ohm_per_dbu: 0.001,
        cell_drivers: cell_drivers(10.0),
        port_drivers: ["in", "b", "clk"]
            .into_iter()
            .map(|port| (port.to_owned(), driver(20.0, 1.0)))
            .collect(),
        max_transition_ps: Some(limit),
        cell_max_transition_ps: HashMap::new(),
    });
    options
}

/// The long-wire fixtures' options: capacitance, wire and fanout bounds no
/// net of them reaches, and a resistive wire.
pub fn chain_options(limit: f64) -> RepairOptions {
    let mut options = options();
    for value in options.max_capacitance_ff.values_mut() {
        *value = 100.0;
    }
    options.max_wire_length_dbu = Some(100_000.0);
    options.max_fanout = Some(16);
    options.slew = Some(SlewOptions {
        wire_resistance_ohm_per_dbu: RESISTANCE,
        cell_drivers: cell_drivers(1.0),
        port_drivers: [("in".to_owned(), driver(10.0, 1.0))].into_iter().collect(),
        max_transition_ps: Some(limit),
        cell_max_transition_ps: HashMap::new(),
    });
    options
}

const GROUPS: &str = r#"[{"cells":[
    {"name":"RBUF_1","drive_ps_per_ff":50.0,"footprint":"RBUF"},
    {"name":"RBUF_2","drive_ps_per_ff":25.0,"footprint":"RBUF"},
    {"name":"RBUF_4","drive_ps_per_ff":12.0,"footprint":"RBUF"}]}]"#;

fn document(violations: &[(&str, f64)], buffers: bool) -> String {
    let violations: Vec<String> = violations
        .iter()
        .map(|(pin, limit)| {
            format!(r#"{{"pin":"{pin}","kind":"max_transition","limit":{limit:?},"value":999.0}}"#)
        })
        .collect();
    let buffers = if buffers {
        r#"[{"name":"RBUF_2","drive_ps_per_ff":25.0,"footprint":"RBUF"}]"#
    } else {
        "[]"
    };
    format!(
        r#"{{"design":"top","summary":{{"nets_truncated":false}},"nets":[],"violations":[{}],"cell_groups":{GROUPS},"buffer_cells":{buffers}}}"#,
        violations.join(",")
    )
}

/// A guidance with no violation and no record, only the cell group.
pub fn quiet_guidance() -> String {
    document(&[], false)
}

/// [`quiet_guidance`] with `max_transition` violations of `(pin, limit)`,
/// and the buffer cell when `buffers`.
pub fn chain_guidance(violations: &[(&str, f64)], buffers: bool) -> String {
    document(violations, buffers)
}

/// One load 19 thousand DBU from its driver. `blocked` fills the middle of
/// the row with fixed cells.
pub fn far_design(blocked: bool) -> Design {
    let mut components = vec![
        cell("drv", "RBUF_1", (1000, 0)),
        cell("s", "RINV_1", (20_000, 0)),
    ];
    if blocked {
        for k in 0..5 {
            let x = 7000 + 2000 * k;
            components.push(fixed(&format!("f{k}"), "RDFF_1", (x, 0)));
        }
    }
    let pins = vec![input("in", (1175, 975)), output("o", (20_825, 975))];
    let nets = vec![
        net("in", vec![pin("in"), comp("drv", "A")]),
        net("far", vec![comp("drv", "Z"), comp("s", "A")]),
        net("o", vec![comp("s", "ZN"), pin("o")]),
    ];
    design("far", 1, components, pins, nets)
}

/// `count` port-to-port nets, `i0` to `o0` and so on.
pub fn port_design(count: usize) -> Design {
    let mut pins = Vec::new();
    let mut nets = Vec::new();
    for k in 0..count {
        let x = 100 * k as i64;
        let (from, to) = (format!("i{k}"), format!("o{k}"));
        pins.push(input(&from, (x, 0)));
        let mut load = output(&to, (x, 2000));
        load.net.clone_from(&from);
        pins.push(load);
        nets.push(net(&from, vec![pin(&from), pin(&to)]));
    }
    design("ports", 1, vec![], pins, nets)
}

/// The largest transition of `net`, by hand, for a net whose pins lie on one
/// horizontal line with the driver leftmost: the wire is that line, and the
/// Elmore delay of each load sums, over the pieces up to it, the piece's
/// resistance times half its own capacitance and all beyond it.
pub fn line_worst(design: &Design, net: &str, options: &RepairOptions) -> f64 {
    let slew = options.slew.as_ref().unwrap();
    let entry = design.nets.iter().find(|entry| entry.name == net).unwrap();
    let mut driver = None;
    let mut loads = Vec::new();
    for connection in &entry.connections {
        let Connection::Component { component, pin } = connection else {
            continue;
        };
        let found = design
            .components
            .iter()
            .find(|entry| entry.name == *component)
            .unwrap();
        let (Placement::Placed(at) | Placement::Fixed(at) | Placement::Cover(at)) = found.placement
        else {
            panic!("{component} is placed");
        };
        let (x, y) = pin_center(&found.model, pin, at.location);
        assert_eq!(y, 975.0, "{net} is on one line");
        if pin == "Z" || pin == "ZN" {
            driver = Some((x, slew.cell_drivers[&found.model]));
        } else {
            let capacitance = options.pin_capacitance_ff[&(found.model.clone(), pin.clone())];
            loads.push((x, capacitance));
        }
    }
    let (start, drive) = driver.expect("a cell drives the net");
    loads.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert!(loads[0].0 >= start);
    let c = options.wire_capacitance_ff_per_dbu;
    let end = loads.last().unwrap().0;
    let pins: f64 = loads.iter().map(|load| load.1).sum();
    let output = drive.intrinsic_slew_ps + drive.slew_ps_per_ff * (pins + c * (end - start));
    let (mut at, mut delay, mut worst) = (start, 0.0, output);
    for &(x, _) in &loads {
        let length = x - at;
        let beyond: f64 =
            loads.iter().filter(|l| l.0 >= x).map(|l| l.1).sum::<f64>() + c * (end - x);
        delay += slew.wire_resistance_ohm_per_dbu * length * (c * length / 2.0 + beyond);
        at = x;
        let wire = 9.0_f64.ln() * delay / 1000.0;
        worst = worst.max((output * output + wire * wire).sqrt());
    }
    worst
}
