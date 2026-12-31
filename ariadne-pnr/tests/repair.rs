//! Post-placement electrical repair on the fixtures of `repair/common.rs`:
//! an overloaded driver is upsized to the weakest sufficient cell of its
//! footprint, a long net is split into a chain of repeaters, every edit is
//! legalized and verified, and the policies of the module documentation
//! hold for what the pass leaves alone. Each figure the tests assert is
//! computed here by hand from the fixture, never read back from the pass.
mod builders;
#[path = "repair/common.rs"]
mod common;

use ariadne_pnr::def::{
    self, Connection, Design, Orientation, Placement, Position, Route, RoutePoint, RouteSegment,
    RouteStatus,
};
use ariadne_pnr::lef::{PinDirection, Technology};
use ariadne_pnr::legalize::{self, LegalizeError};
use ariadne_pnr::repair::{
    self, Code, Edit, Guidance, Items, NetReport, Origin, Outcome, RepairError, RepairOptions,
    Repaired, Standing, ViolationKind, ViolationReport, MAX_ITEMS,
};
use common::*;
use std::collections::HashMap;

fn run(design: &Design, guidance: &str, options: &RepairOptions) -> Repaired {
    let guidance = Guidance::parse(guidance).unwrap();
    repair::repair(design, &library(), &guidance, options).unwrap()
}

fn model<'a>(design: &'a Design, component: &str) -> &'a str {
    &design
        .components
        .iter()
        .find(|entry| entry.name == component)
        .expect("a component of the design")
        .model
}

fn location(design: &Design, component: &str) -> Placement {
    design
        .components
        .iter()
        .find(|entry| entry.name == component)
        .expect("a component of the design")
        .placement
}

fn net_report<'a>(repaired: &'a Repaired, name: &str) -> &'a NetReport {
    repaired
        .report
        .nets
        .kept
        .iter()
        .find(|net| net.name == name)
        .unwrap_or_else(|| panic!("net {name} is judged"))
}

/// The diagnostics of a report as `(code, subject)`, in order.
fn diagnostics(repaired: &Repaired) -> Vec<(&str, &str)> {
    repaired
        .report
        .diagnostics
        .kept
        .iter()
        .map(|diagnostic| (diagnostic.code.as_str(), diagnostic.subject.as_str()))
        .collect()
}

fn spelling(connection: &Connection) -> String {
    match connection {
        Connection::Component { component, pin } => format!("{component}/{pin}"),
        Connection::Pin(name) => name.clone(),
    }
}

/// The spellings of the connections of `net`, sorted.
fn connections(design: &Design, net: &str) -> Vec<String> {
    let mut found: Vec<String> = design
        .nets
        .iter()
        .find(|entry| entry.name == net)
        .expect("a net of the design")
        .connections
        .iter()
        .map(spelling)
        .collect();
    found.sort();
    found
}

fn at(design: &Design, component: &str) -> (i64, i64) {
    match location(design, component) {
        Placement::Placed(at) | Placement::Fixed(at) | Placement::Cover(at) => at.location,
        Placement::Unplaced => panic!("{component} is placed"),
    }
}

/// Whether a connection drives its net, by the LEF directions: an `OUTPUT`
/// pin of an instance, or an `INPUT` pin of the design.
fn drives(technology: &Technology, design: &Design, connection: &Connection) -> bool {
    match connection {
        Connection::Component { component, pin } => {
            let cell = &design
                .components
                .iter()
                .find(|entry| entry.name == *component)
                .unwrap()
                .model;
            technology
                .macro_by_name(cell)
                .unwrap()
                .pins
                .iter()
                .any(|declared| {
                    declared.name == *pin
                        && matches!(
                            declared.direction,
                            PinDirection::Output | PinDirection::OutputTristate
                        )
                })
        }
        Connection::Pin(name) => {
            design
                .pins
                .iter()
                .find(|entry| entry.name == *name)
                .unwrap()
                .direction
                == Some(ariadne_pnr::def::PinDirection::Input)
        }
    }
}

/// The drivers of `net` in `design`, by spelling.
fn drivers(technology: &Technology, design: &Design, net: &str) -> Vec<String> {
    design
        .nets
        .iter()
        .find(|entry| entry.name == net)
        .unwrap()
        .connections
        .iter()
        .filter(|connection| drives(technology, design, connection))
        .map(spelling)
        .collect()
}

/// The loads reached from the net `driver` is on, each repeater of
/// `through` replaced by the loads of the net it drives, sorted.
fn loads_through(
    technology: &Technology,
    design: &Design,
    driver: &str,
    through: &[(&str, &str)],
) -> Vec<String> {
    let mut queue = vec![design
        .nets
        .iter()
        .find(|net| {
            net.connections
                .iter()
                .any(|connection| spelling(connection) == driver)
        })
        .expect("the net of the driver")
        .name
        .clone()];
    let mut loads = Vec::new();
    while let Some(name) = queue.pop() {
        let net = design.nets.iter().find(|net| net.name == name).unwrap();
        for connection in &net.connections {
            if drives(technology, design, connection) {
                continue;
            }
            match connection {
                Connection::Component { component, .. }
                    if through.iter().any(|(name, _)| name == component) =>
                {
                    let net = through
                        .iter()
                        .find(|(name, _)| name == component)
                        .map(|(_, net)| (*net).to_owned())
                        .expect("the repeater's net");
                    queue.push(net);
                }
                _ => loads.push(spelling(connection)),
            }
        }
    }
    loads.sort();
    loads
}

/// The x of a connection's point, in DBU, by hand: the centre of the pin's
/// rectangle over the cell's location ([`pin_center`]), or a port's.
fn x_of(design: &Design, connection: &Connection) -> f64 {
    match connection {
        Connection::Component { component, pin } => {
            pin_center(model(design, component), pin, at(design, component)).0
        }
        Connection::Pin(name) => {
            let port = design
                .pins
                .iter()
                .find(|entry| entry.name == *name)
                .unwrap();
            match port.ports[0].placement {
                Placement::Placed(at) | Placement::Fixed(at) | Placement::Cover(at) => {
                    at.location.0 as f64
                }
                Placement::Unplaced => panic!("{name} is placed"),
            }
        }
    }
}

/// The pin capacitance a net loads, by hand: 2 fF per load, 3 fF for the
/// `D` of a flip-flop; the driver's pin is no load.
fn caps_by_hand(design: &Design, technology: &Technology, net: &str) -> f64 {
    design
        .nets
        .iter()
        .find(|entry| entry.name == net)
        .unwrap()
        .connections
        .iter()
        .filter(|connection| !drives(technology, design, connection))
        .map(|connection| match connection {
            Connection::Component { pin, .. } if pin == "D" => 3.0,
            _ => 2.0,
        })
        .sum()
}

/// The span in x of the pins of a net, by hand, in DBU: the wire of a net
/// whose pins share a row, as in the repeater fixture.
fn span_by_hand(design: &Design, net: &str) -> f64 {
    let xs: Vec<f64> = design
        .nets
        .iter()
        .find(|entry| entry.name == net)
        .unwrap()
        .connections
        .iter()
        .map(|connection| x_of(design, connection))
        .collect();
    xs.iter().copied().fold(f64::NEG_INFINITY, f64::max)
        - xs.iter().copied().fold(f64::INFINITY, f64::min)
}

/// A `nets` record of the guidance shape.
fn record(name: &str, driver: &str, load: &str, limit: &str) -> String {
    format!(
        "{{\"net_name\":\"{name}\",\"driver_pin\":{driver},\"sink_count\":1,\
         \"total_load_ff\":{load},\"max_cap_limit_ff\":{limit},\"cap_slack_ff\":null,\
         \"worst_sink_slew_ps\":40.0,\"max_slew_limit_ps\":30.0,\"slew_slack_ps\":-10.0,\
         \"worst_setup_slack_ps\":25.5,\"worst_hold_slack_ps\":41.25,\"criticality\":0.5}}"
    )
}

/// A violation of the guidance shape.
fn violation(pin: &str, kind: &str, limit: &str, value: &str) -> String {
    format!("{{\"pin\":\"{pin}\",\"kind\":\"{kind}\",\"limit\":{limit},\"value\":{value},\"slack\":-1.0}}")
}

/// A cell of a guidance group.
fn gcell(name: &str, drive: &str, footprint: &str) -> String {
    format!(r#"{{"name": "{name}", "drive_ps_per_ff": {drive}, "footprint": {footprint}}}"#)
}

const RBUF_1: &str = r#"{"name": "RBUF_1", "drive_ps_per_ff": 50.0, "footprint": "RBUF"}"#;
const RBUF_2: &str = r#"{"name": "RBUF_2", "drive_ps_per_ff": 25.0, "footprint": "RBUF"}"#;
const RBUF_4: &str = r#"{"name": "RBUF_4", "drive_ps_per_ff": 12.0, "footprint": "RBUF"}"#;

/// A guidance document in the shape of the Chronos export.
fn guidance(
    nets: &[String],
    violations: &[String],
    groups: &str,
    buffers: &str,
    truncated: bool,
) -> String {
    let list = |items: &[String]| {
        items
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(",")
    };
    format!(
        "{{\"design\":\"top\",\"summary\":{{\"nets_truncated\":{truncated}}},\"nets\":[{}],\
         \"violations\":[{}],\"cell_groups\":{groups},\"buffer_cells\":{buffers}}}",
        list(nets),
        list(violations)
    )
}

/// The records of the upsizing fixture, as `upsizing.json` states them.
fn upsizing_records() -> Vec<String> {
    vec![
        record("in", "\"in\"", "2.0", "null"),
        record("n1", "\"u1/Z\"", "7.735", "6.0"),
        record("n2", "\"u2/ZN\"", "1.2", "60.0"),
        record("b", "\"b\"", "2.0", "null"),
        record("n3", "\"u3/Y\"", "1.2", "60.0"),
        record("clk", "\"clk\"", "2.0", "null"),
        record("n4", "\"u4/Q\"", "1.2", "60.0"),
    ]
}

/// The violations of the upsizing fixture.
fn upsizing_violations() -> Vec<String> {
    vec![
        violation("u1/Z", "max_capacitance", "6.0", "7.735"),
        violation("u4/D", "max_transition", "30.0", "40.0"),
    ]
}

/// The guidance of the upsizing fixture with one cell group and no buffer
/// cell.
fn with_group(cells: &str) -> String {
    guidance(
        &upsizing_records(),
        &upsizing_violations(),
        &format!(r#"[{{"cells": [{cells}]}}]"#),
        "[]",
        false,
    )
}

#[test]
fn upsizes_an_overloaded_driver_to_the_weakest_sufficient_cell() {
    let design = upsizing_design();
    let repaired = run(&design, UPSIZING, &options());
    // The one edit: `u1` takes the weakest stronger cell whose limit holds
    // the recomputed load, 7.735 fF: `RBUF_2` at 10 fF, not `RBUF_4`.
    assert_eq!(
        repaired.report.edits,
        Items {
            kept: vec![Edit::Upsizing {
                component: "u1".into(),
                from_cell: "RBUF_1".into(),
                to_cell: "RBUF_2".into(),
                net: "n1".into(),
            }],
            omitted: 0,
        }
    );
    assert_eq!(model(&repaired.design, "u1"), "RBUF_2");
    assert_eq!(repaired.design.nets, design.nets);
    assert_eq!(repaired.design.components.len(), design.components.len());
    // Nothing moved, the FIXED flip-flop and the COVER buffer included.
    for (before, after) in design.components.iter().zip(&repaired.design.components) {
        assert_eq!(before.placement, after.placement, "{}", before.name);
        if before.name != "u1" {
            assert_eq!(before.model, after.model, "{}", before.name);
        }
    }
    assert_eq!(repaired.report.legalization.l1_displacement, 0.0);
    assert!(legalize::verify(&repaired.design, &library())
        .unwrap()
        .is_legal());
    // `n1` is judged by the new cell's declared limit: the load is
    // unchanged, 7 fF of pins and 7,350 DBU of wire, the half perimeter of
    // its four points.
    let n1 = net_report(&repaired, "n1");
    assert_eq!(n1.origin, Origin::Resized);
    assert_eq!(n1.load_ff, Some(N1_LOAD));
    assert_eq!(n1.limit_ff, Some(10.0));
    assert_eq!(n1.capacitance, Standing::Pass);
    assert_eq!(n1.max_path_dbu, Some(N1_WIRE));
    assert_eq!(
        (n1.wire, n1.fanout, n1.fanout_standing, n1.slew),
        (
            Standing::Pass,
            3,
            Standing::Unverified,
            Standing::Unverified
        )
    );
    assert_eq!(caps_by_hand(&repaired.design, &library(), "n1"), 7.0);
    // The input net of the resized cell is a load that changed, judged too.
    let input = net_report(&repaired, "in");
    assert_eq!(
        (
            input.origin,
            input.capacitance,
            input.load_ff,
            input.limit_ff
        ),
        (Origin::LoadResized, Standing::Unverified, Some(2.0), None)
    );
    let names: Vec<&str> = repaired
        .report
        .nets
        .kept
        .iter()
        .map(|net| net.name.as_str())
        .collect();
    assert_eq!(names, ["in", "n1"]);
    assert_eq!(repaired.report.nets.omitted, 0);
    // The violations of the guidance and their standing.
    assert_eq!(
        repaired.report.violations.kept,
        [
            ViolationReport {
                pin: "u1/Z".into(),
                kind: ViolationKind::MaxCapacitance,
                net: Some("n1".into()),
                outcome: Outcome::Repaired,
            },
            ViolationReport {
                pin: "u4/D".into(),
                kind: ViolationKind::MaxTransition,
                net: Some("n1".into()),
                outcome: Outcome::Unverified,
            },
        ]
    );
    assert_eq!(
        diagnostics(&repaired),
        [
            ("capacitance_unverified", "net in"),
            ("slew_unverified", "u4/D")
        ]
    );
    // Equal inputs give the same design and byte-identical JSON.
    let again = run(&design, UPSIZING, &options());
    assert_eq!(again.design, repaired.design);
    assert_eq!(again.report.to_json(), repaired.report.to_json());
    // The written DEF reads back unchanged.
    let text = def::write(&repaired.design).unwrap();
    assert_eq!(def::parse(&text).unwrap(), repaired.design);
}

#[test]
fn splits_a_long_net_into_a_chain_of_repeaters() {
    let design = chain_design();
    let repaired = run(&design, CHAIN, &options());
    // Three repeaters of the strongest usable buffer, each with its input
    // halfway between the last load of the segment before it and the first
    // load of its own, in the free space after every second load.
    let edits: Vec<(&str, &str, &str, &str)> = repaired
        .report
        .edits
        .kept
        .iter()
        .map(|edit| match edit {
            Edit::Repeater {
                component,
                cell,
                from_net,
                net,
            } => (
                component.as_str(),
                cell.as_str(),
                from_net.as_str(),
                net.as_str(),
            ),
            Edit::Upsizing { .. } => panic!("no upsizing here"),
        })
        .collect();
    assert_eq!(
        edits,
        [
            ("long_rep1", "RBUF_4", "long", "long_rep1_out"),
            ("long_rep2", "RBUF_4", "long", "long_rep2_out"),
            ("long_rep3", "RBUF_4", "long", "long_rep3_out"),
        ]
    );
    for (repeater, x) in [
        ("long_rep1", 10_000),
        ("long_rep2", 18_000),
        ("long_rep3", 26_000),
    ] {
        assert_eq!(
            location(&repaired.design, repeater),
            Placement::Placed(Position {
                location: (x, 0),
                orientation: Orientation::N
            }),
            "{repeater}"
        );
    }
    // Nothing else moved or changed.
    for (before, after) in design.components.iter().zip(&repaired.design.components) {
        assert_eq!(before.model, after.model, "{}", before.name);
        assert_eq!(
            at(&repaired.design, &before.name),
            (at(&design, &before.name).0, 0),
            "{}",
            before.name
        );
    }
    assert_eq!(
        repaired.design.components.len(),
        design.components.len() + 3
    );
    assert_eq!(repaired.design.nets.len(), design.nets.len() + 3);
    assert!(legalize::verify(&repaired.design, &library())
        .unwrap()
        .is_legal());
    assert_eq!(repaired.report.legalization.l1_displacement, 0.0);
    assert_eq!(repaired.report.legalization.squared_displacement, 0.0);
    // The chain, after a DEF round trip: the driver keeps the first
    // segment, each repeater drives the next.
    let back = def::parse(&def::write(&repaired.design).unwrap()).unwrap();
    assert_eq!(back, repaired.design);
    for (net, expected) in [
        ("long", vec!["drv/Z", "long_rep1/A", "s1/A", "s2/A"]),
        (
            "long_rep1_out",
            vec!["long_rep1/Z", "long_rep2/A", "s3/A", "s4/A"],
        ),
        (
            "long_rep2_out",
            vec!["long_rep2/Z", "long_rep3/A", "s5/A", "s6/A"],
        ),
        ("long_rep3_out", vec!["long_rep3/Z", "s7/A", "s8/A"]),
    ] {
        assert_eq!(connections(&back, net), expected, "{net}");
        assert_eq!(
            drivers(&library(), &back, net).len(),
            1,
            "{net} has one driver"
        );
    }
    assert_eq!(
        loads_through(
            &library(),
            &back,
            "drv/Z",
            &[
                ("long_rep1", "long_rep1_out"),
                ("long_rep2", "long_rep2_out"),
                ("long_rep3", "long_rep3_out"),
            ]
        ),
        ["s1/A", "s2/A", "s3/A", "s4/A", "s5/A", "s6/A", "s7/A", "s8/A"],
        "every load once, through the repeaters"
    );
    // No net of the whole design has two drivers.
    for net in &back.nets {
        assert!(
            drivers(&library(), &back, &net.name).len() <= 1,
            "{}",
            net.name
        );
    }
    // Every judged net holds its limit and the wire limit; the loads by
    // hand are the pin capacitances and the span of the pins.
    for (net, origin, limit, span, path, sinks) in [
        ("long", Origin::Split, 8.0, 8350.0, 8350.0, 3),
        ("long_rep1_out", Origin::Inserted, 16.0, 7350.0, 7350.0, 3),
        ("long_rep2_out", Origin::Inserted, 16.0, 7350.0, 7350.0, 3),
        ("long_rep3_out", Origin::Inserted, 16.0, 5350.0, 5350.0, 2),
    ] {
        let report = net_report(&repaired, net);
        assert_eq!(report.origin, origin, "{net}");
        assert_eq!(span_by_hand(&back, net), span, "{net}");
        assert_eq!(
            caps_by_hand(&back, &library(), net),
            2.0 * sinks as f64,
            "{net}"
        );
        assert_eq!(
            report.load_ff,
            Some(2.0 * sinks as f64 + WIRE * span),
            "{net}"
        );
        assert_eq!(report.limit_ff, Some(limit), "{net}");
        assert_eq!(report.capacitance, Standing::Pass, "{net}");
        assert_eq!(report.max_path_dbu, Some(path), "{net}");
        assert_eq!(report.wire, Standing::Pass, "{net}");
        assert_eq!(
            (report.fanout, report.fanout_standing),
            (sinks, Standing::Unverified)
        );
        assert_eq!(report.slew, Standing::Unverified);
    }
    assert_eq!(repaired.report.diagnostics, Items::default());
    let again = run(&design, CHAIN, &options());
    assert_eq!(again.report.to_json(), repaired.report.to_json());
    assert_eq!(again.design, repaired.design);
}

#[test]
fn splits_a_net_a_port_drives_by_the_wire_limit_alone() {
    // The port feeds `long` itself, from where the buffer's output was,
    // and the record states no limit: the wire limit alone says where to
    // split, and the capacitance of the split net cannot be judged.
    let mut design = chain_design();
    design.components.remove(0);
    design.pins[0] = input("in", (1825, 975));
    design.nets.remove(0);
    let long = design.nets.last_mut().unwrap();
    long.connections[0] = pin("in");
    let text = CHAIN
        .replace(r#""driver_pin": "drv/Z""#, r#""driver_pin": "in""#)
        .replace(r#""max_cap_limit_ff": 8.0"#, r#""max_cap_limit_ff": null"#);
    let repaired = run(&design, &text, &options());
    assert_eq!(
        connections(&repaired.design, "long"),
        ["in", "long_rep1/A", "s1/A", "s2/A"]
    );
    let long = net_report(&repaired, "long");
    assert_eq!(long.origin, Origin::Split);
    assert_eq!(
        (long.capacitance, long.limit_ff),
        (Standing::Unverified, None)
    );
    assert_eq!(long.load_ff, Some(6.0 + WIRE * 8350.0));
    assert_eq!(
        (long.wire, long.max_path_dbu),
        (Standing::Pass, Some(8350.0))
    );
    // The repeater nets have their cell's declared limit and hold it.
    for net in ["long_rep1_out", "long_rep2_out", "long_rep3_out"] {
        assert_eq!(
            net_report(&repaired, net).capacitance,
            Standing::Pass,
            "{net}"
        );
    }
    assert_eq!(
        diagnostics(&repaired),
        [
            ("unknown_net", "in"),
            ("capacitance_unverified", "net long")
        ]
    );
}

#[test]
fn falls_back_to_repeaters_when_no_stronger_cell_exists() {
    // A group without a stronger cell, and buffers: repeaters take `n1`.
    let design = upsizing_design();
    let text = guidance(
        &upsizing_records(),
        &upsizing_violations(),
        &format!(r#"[{{"cells": [{RBUF_1}]}}]"#),
        &format!("[{RBUF_2}, {RBUF_4}]"),
        false,
    );
    let repaired = run(&design, &text, &options());
    assert_eq!(model(&repaired.design, "u1"), "RBUF_1");
    assert!(repaired
        .report
        .edits
        .kept
        .iter()
        .all(|edit| matches!(edit, Edit::Repeater { .. })));
    assert!(!repaired.report.edits.kept.is_empty());
    let n1 = net_report(&repaired, "n1");
    assert_eq!((n1.origin, n1.capacitance), (Origin::Split, Standing::Pass));
    assert_eq!(
        repaired.report.violations.kept[0].outcome,
        Outcome::Repaired
    );
    assert!(repaired
        .report
        .diagnostics
        .kept
        .iter()
        .all(|diagnostic| diagnostic.code != Code::NoCandidate));
}

#[test]
fn reports_what_it_cannot_repair_and_why() {
    let design = upsizing_design();
    // Without a buffer cell and without a stronger compatible cell, the
    // driver stays and the violation remains against the record's limit.
    for (cells, reason) in [
        (
            String::new(),
            "no cell of its group is stronger than RBUF_1",
        ),
        (
            gcell("RBUF_2", "25.0", "null"),
            "RBUF_2 (its footprint is not stated)",
        ),
        (
            gcell("RBUF_2", "25.0", r#""OTHER""#),
            "RBUF_2 (its footprint differs)",
        ),
        (
            gcell("RBUF_9", "20.0", r#""RBUF""#),
            "RBUF_9 (the LEF library does not declare its macro once)",
        ),
        (
            gcell("RBUF_W", "8.0", r#""RBUF""#),
            "RBUF_W (its SIZE differs)",
        ),
        (
            gcell("RHALF_1", "20.0", r#""RBUF""#),
            "RHALF_1 (a pin the instance connects is missing)",
        ),
        (
            gcell("RMIX_1", "20.0", r#""RBUF""#),
            "RMIX_1 (a pin the instance connects has another direction)",
        ),
        (
            gcell("RBUF_2", "50.0", r#""RBUF""#),
            "RBUF_2 (it is not stronger)",
        ),
        (
            gcell("RBUF_2", "null", r#""RBUF""#),
            "RBUF_2 (its drive or the driver's is not stated)",
        ),
    ] {
        let group = if cells.is_empty() {
            RBUF_1.to_owned()
        } else {
            format!("{RBUF_1}, {cells}")
        };
        let repaired = run(&design, &with_group(&group), &options());
        assert_eq!(model(&repaired.design, "u1"), "RBUF_1", "{reason}");
        assert!(repaired.report.edits.kept.is_empty(), "{reason}");
        assert_eq!(
            diagnostics(&repaired),
            [
                ("no_repeater", "net n1"),
                ("no_candidate", "net n1"),
                ("capacitance_remaining", "net n1"),
                ("slew_unverified", "u4/D"),
            ],
            "{reason}"
        );
        let kept = &repaired.report.diagnostics.kept;
        assert!(
            kept[1].message.contains(reason),
            "{} lacks {reason}",
            kept[1].message
        );
        assert_eq!(
            kept[0].message,
            "no buffer cell can be a repeater: the guidance states no buffer cell"
        );
        assert_eq!(
            kept[2].message,
            "the recomputed load 7.735 fF breaks the limit 6.000 fF"
        );
        let n1 = net_report(&repaired, "n1");
        assert_eq!(
            (n1.origin, n1.capacitance, n1.limit_ff),
            (Origin::Untouched, Standing::Fail, Some(6.0)),
            "{reason}"
        );
        assert_eq!(n1.load_ff, Some(N1_LOAD));
        assert_eq!(
            repaired.report.violations.kept[0].outcome,
            Outcome::Remaining,
            "{reason}"
        );
    }
}

#[test]
fn refuses_buffers_it_cannot_use() {
    let design = upsizing_design();
    let group = format!(r#"[{{"cells": [{RBUF_1}]}}]"#);
    for (buffers, without, reason) in [
        (
            format!("[{}]", gcell("RBUF_T", "12.0", r#""RBUF""#)),
            None,
            "RBUF_T (it does not have exactly one signal input and one signal output pin)",
        ),
        (
            format!("[{}]", gcell("RBUF_9", "12.0", r#""RBUF""#)),
            None,
            "RBUF_9 (the LEF library does not declare its macro once)",
        ),
        (
            format!("[{RBUF_2}]"),
            Some("RBUF_2"),
            "RBUF_2 (its limit is not declared)",
        ),
    ] {
        let text = guidance(
            &upsizing_records(),
            &upsizing_violations(),
            &group,
            &buffers,
            false,
        );
        let mut options = options();
        if let Some(cell) = without {
            options.max_capacitance_ff.remove(cell);
        }
        let repaired = run(&design, &text, &options);
        assert_eq!(model(&repaired.design, "u1"), "RBUF_1");
        assert_eq!(
            diagnostics(&repaired)[..2],
            [("no_repeater", "net n1"), ("no_candidate", "net n1")],
            "{reason}"
        );
        assert!(
            repaired.report.diagnostics.kept[0]
                .message
                .ends_with(reason),
            "{}",
            repaired.report.diagnostics.kept[0].message
        );
    }
    // A buffer whose input capacitance is not declared cannot be used.
    let text = guidance(
        &upsizing_records(),
        &upsizing_violations(),
        &group,
        &format!("[{RBUF_2}]"),
        false,
    );
    let mut options = options();
    options
        .pin_capacitance_ff
        .remove(&("RBUF_2".to_owned(), "A".to_owned()));
    let repaired = run(&design, &text, &options);
    assert_eq!(diagnostics(&repaired)[0], ("no_repeater", "net n1"));
    assert_eq!(repaired.report.diagnostics.kept[0].message, "no buffer cell can be a repeater: RBUF_2 (the capacitance of its input pin is not declared)");
}

/// The policy fixture: the upsizing design with a routed net, a net with a
/// `( * pin )` connection, one with two drivers, one without, and a
/// special net, each overloaded in the guidance.
fn policies_design() -> Design {
    let mut design = upsizing_design();
    design.components.push(cell("u5", "RBUF_1", (25_000, 0)));
    design.components.push(cell("u6", "RBUF_1", (26_000, 0)));
    design.components.push(cell("u7", "RBUF_1", (27_000, 0)));
    design.pins.push(output("tout", (26_825, 975)));
    design.pins.push(output("zout", (27_825, 975)));
    design.pins.push(input("vdd", (0, 0)));
    design.nets[1].routes.push(Route {
        status: RouteStatus::Routed,
        segments: vec![RouteSegment {
            layer: "M2".into(),
            width: None,
            taper: None,
            shape: None,
            points: vec![RoutePoint {
                location: (1825, 975),
                extension: None,
                vias: vec![],
                patches: vec![],
            }],
        }],
    });
    design.nets.push(net(
        "w",
        vec![
            comp("u5", "Z"),
            Connection::Component {
                component: "*".into(),
                pin: "A".into(),
            },
        ],
    ));
    design.nets.push(net(
        "t",
        vec![comp("u6", "Z"), comp("u7", "Z"), pin("tout")],
    ));
    design.nets.push(net("z", vec![pin("zout")]));
    design.special_nets.push(net(
        "vdd",
        vec![comp("u1", "VPWR"), comp("u2", "VPWR"), pin("vdd")],
    ));
    design
}

#[test]
fn leaves_what_its_policies_keep_alone() {
    let design = policies_design();
    let mut nets = upsizing_records();
    nets.push(record("w", "\"u5/Z\"", "5.0", "4.0"));
    nets.push(record("t", "\"u6/Z\"", "5.0", "4.0"));
    nets.push(record("z", "null", "5.0", "4.0"));
    nets.push(record("vdd", "\"vdd\"", "50.0", "20.0"));
    let mut violations = upsizing_violations();
    violations.push(violation("u5/Z", "max_capacitance", "4.0", "5.0"));
    violations.push(violation("u1/VPWR", "max_capacitance", "20.0", "50.0"));
    let text = guidance(
        &nets,
        &violations,
        &format!(r#"[{{"cells": [{RBUF_1}, {RBUF_2}]}}]"#),
        &format!("[{RBUF_2}]"),
        false,
    );
    let repaired = run(&design, &text, &options());
    // Nothing is edited: not the routed net, nor the wildcard, two-driver,
    // driverless or special ones.
    assert!(repaired.report.edits.kept.is_empty());
    assert_eq!(repaired.design.components.len(), design.components.len());
    assert_eq!(repaired.design.nets.len(), design.nets.len());
    assert_eq!(repaired.design.nets[1].routes.len(), 1);
    assert_eq!(model(&repaired.design, "u1"), "RBUF_1");
    assert_eq!(
        diagnostics(&repaired),
        [
            ("special_net", "vdd"),
            ("special_net", "u1/VPWR"),
            ("routed_net", "net n1"),
            ("wildcard_connection", "net w"),
            ("two_drivers", "net t"),
            ("no_driver", "net z"),
            ("capacitance_remaining", "net n1"),
            ("slew_unverified", "u4/D"),
            ("capacitance_unverified", "net w"),
        ]
    );
    // The routed net's recomputed load still breaks the limit; the
    // wildcard net's cannot be computed.
    let n1 = net_report(&repaired, "n1");
    assert_eq!(
        (n1.origin, n1.capacitance),
        (Origin::Untouched, Standing::Fail)
    );
    let w = net_report(&repaired, "w");
    assert_eq!(
        (w.capacitance, w.wire, w.load_ff, w.max_path_dbu),
        (Standing::Unverified, Standing::Unverified, None, None)
    );
    assert_eq!((w.fanout, w.fanout_standing), (0, Standing::Unverified));
    let outcomes: Vec<Outcome> = repaired
        .report
        .violations
        .kept
        .iter()
        .map(|violation| violation.outcome)
        .collect();
    assert_eq!(
        outcomes,
        [
            Outcome::Remaining,
            Outcome::Unverified,
            Outcome::Unverified,
            Outcome::Unverified
        ]
    );
    assert_eq!(
        repaired
            .report
            .violations
            .kept
            .iter()
            .map(|violation| violation.net.clone())
            .collect::<Vec<_>>(),
        [Some("n1".into()), Some("n1".into()), Some("w".into()), None]
    );
}

#[test]
fn handles_unknown_and_truncated_guidance() {
    let mut design = upsizing_design();
    // `u2/ZN` on two nets makes a violation on it ambiguous.
    design
        .nets
        .push(net("n2b", vec![comp("u2", "ZN"), pin("out1b")]));
    design.pins.push(output("out1b", (10_825, 2975)));
    // A connection naming no component.
    design.nets.push(net(
        "dangling",
        vec![
            Connection::Component {
                component: "nope".into(),
                pin: "Z".into(),
            },
            comp("u3", "B"),
        ],
    ));
    let mut nets = upsizing_records();
    nets[6] = record("ghost", "\"u9/Q\"", "1.0", "60.0");
    nets[1] = record("n1", "\"u2/A\"", "7.735", "6.0");
    let mut violations = upsizing_violations();
    violations.push(violation("u9/Z", "max_capacitance", "6.0", "9.0"));
    violations.push(violation("u2/ZN", "max_transition", "30.0", "40.0"));
    let text = guidance(
        &nets,
        &violations,
        &format!(r#"[{{"cells": [{RBUF_1}, {RBUF_2}, {RBUF_4}]}}]"#),
        &format!("[{RBUF_2}, {RBUF_4}]"),
        true,
    );
    let repaired = run(&design, &text, &options());
    assert_eq!(
        diagnostics(&repaired),
        [
            ("driver_mismatch", "net n1"),
            ("unknown_pin", "net dangling"),
            ("unknown_net", "ghost"),
            ("guidance_truncated", "nets"),
            ("unknown_pin", "u9/Z"),
            ("ambiguous_pin", "u2/ZN"),
            ("capacitance_unverified", "net in"),
            ("slew_unverified", "u4/D"),
        ]
    );
    let kept = &repaired.report.diagnostics.kept;
    assert_eq!(
        kept[0].message,
        "the guidance names u2/A as the driver, which LEF does not give as the net's one output"
    );
    assert_eq!(kept[1].message, "(nope/Z): no placed pin of the design");
    assert_eq!(kept[3].message, "the guidance leaves net bits out; 3 regular nets have no record and are judged by their wire and their violations alone");
    // LEF decides the driver: the upsizing goes ahead.
    assert_eq!(model(&repaired.design, "u1"), "RBUF_2");
    assert_eq!(
        repaired
            .report
            .violations
            .kept
            .iter()
            .map(|violation| (violation.pin.as_str(), violation.outcome))
            .collect::<Vec<_>>(),
        [
            ("u1/Z", Outcome::Repaired),
            ("u4/D", Outcome::Unverified),
            ("u9/Z", Outcome::Unverified),
            ("u2/ZN", Outcome::Unverified)
        ]
    );
}

#[test]
fn rechecks_a_declared_fanout_limit() {
    // The chain keeps two loads per segment when the fanout limit is two.
    let design = chain_design();
    let limited = RepairOptions {
        max_fanout: Some(2),
        ..options()
    };
    let repaired = run(&design, CHAIN, &limited);
    // Six repeaters: the last segment takes the two remaining loads.
    assert_eq!(repaired.report.edits.kept.len(), 6);
    for (repeater, x) in [
        ("long_rep1", 6000),
        ("long_rep2", 10_000),
        ("long_rep3", 14_000),
        ("long_rep4", 18_000),
        ("long_rep5", 22_000),
        ("long_rep6", 26_000),
    ] {
        assert_eq!(at(&repaired.design, repeater), (x, 0), "{repeater}");
    }
    assert_eq!(
        connections(&repaired.design, "long"),
        ["drv/Z", "long_rep1/A", "s1/A"]
    );
    assert_eq!(
        connections(&repaired.design, "long_rep1_out"),
        ["long_rep1/Z", "long_rep2/A", "s2/A"]
    );
    assert_eq!(
        connections(&repaired.design, "long_rep6_out"),
        ["long_rep6/Z", "s7/A", "s8/A"]
    );
    for net in repaired.report.nets.kept.iter() {
        assert!(net.fanout <= 2, "{}", net.name);
        assert_eq!(net.fanout_standing, Standing::Pass, "{}", net.name);
        assert_eq!(net.capacitance, Standing::Pass, "{}", net.name);
        assert_eq!(net.wire, Standing::Pass, "{}", net.name);
    }
    assert_eq!(repaired.report.diagnostics, Items::default());
    // A limit the upsizing cannot change is reported as broken.
    let design = upsizing_design();
    let options = RepairOptions {
        max_fanout: Some(1),
        ..options()
    };
    let repaired = run(&design, UPSIZING, &options);
    assert_eq!(model(&repaired.design, "u1"), "RBUF_2");
    assert_eq!(net_report(&repaired, "n1").fanout_standing, Standing::Fail);
    assert_eq!(
        diagnostics(&repaired),
        [
            ("capacitance_unverified", "net in"),
            ("fanout_exceeded", "net n1"),
            ("slew_unverified", "u4/D"),
        ]
    );
    assert_eq!(
        repaired.report.diagnostics.kept[1].message,
        "the net has 3 loads, more than the fanout limit 1"
    );
}

#[test]
fn needs_a_limit_to_split_by() {
    // A slew violation alone, with no capacitance limit, no wire limit and
    // no stronger cell: nothing says where to split.
    let design = chain_design();
    let mut nets = chain_records();
    nets[1] = record("long", "\"drv/Z\"", "7.9", "null");
    let text = guidance(
        &nets,
        &[violation("s1/A", "max_transition", "30.0", "40.0")],
        "[]",
        &format!("[{RBUF_4}]"),
        false,
    );
    let mut options = options();
    options.max_capacitance_ff.remove("RBUF_1");
    options.max_wire_length_dbu = None;
    let repaired = run(&design, &text, &options);
    assert!(repaired.report.edits.kept.is_empty());
    assert_eq!(
        diagnostics(&repaired),
        [
            ("insufficient_data", "net long"),
            ("no_candidate", "net long"),
            ("slew_unverified", "s1/A")
        ]
    );
    let long = net_report(&repaired, "long");
    assert_eq!(long.origin, Origin::Untouched);
    assert_eq!(
        (long.capacitance, long.wire, long.slew),
        (
            Standing::Unverified,
            Standing::Unverified,
            Standing::Unverified
        )
    );
    assert_eq!(
        repaired.report.violations.kept[0].outcome,
        Outcome::Unverified
    );
}

/// The records of the repeater fixture, as `chain.json` states them.
fn chain_records() -> Vec<String> {
    let mut nets = vec![
        record("in", "\"in\"", "2.0", "null"),
        record("long", "\"drv/Z\"", "7.9", "8.0"),
    ];
    for k in 1..=8 {
        nets.push(record(
            &format!("o{k}"),
            &format!("\"s{k}/ZN\""),
            "0.5",
            "60.0",
        ));
    }
    nets
}

#[test]
fn returns_no_design_when_legalization_fails() {
    // One row exactly filled by the driver and the eight loads: the
    // repeaters the overloaded net needs have no site to take.
    let mut design = chain_design();
    for (k, component) in design.components.iter_mut().enumerate() {
        component.placement = Placement::Placed(Position {
            location: (1000 * k as i64, 0),
            orientation: Orientation::N,
        });
    }
    design.die_area = Some(ariadne_pnr::def::DieArea {
        points: vec![(0, 0), (9000, 2000)],
    });
    design.rows[0].repeat = Some(ariadne_pnr::def::RowRepeat {
        count: (45, 1),
        step: Some((200, 0)),
    });
    let mut nets = chain_records();
    nets[1] = record("long", "\"drv/Z\"", "9.0", "4.0");
    let text = guidance(&nets, &[], "[]", &format!("[{RBUF_4}]"), false);
    let mut options = options();
    options.max_wire_length_dbu = None;
    let error = repair::repair(
        &design,
        &library(),
        &Guidance::parse(&text).unwrap(),
        &options,
    )
    .unwrap_err();
    // One repeater, the strongest buffer, takes the seven loads after the
    // first: five sites more than the row has.
    assert_eq!(
        error,
        RepairError::Legalize(LegalizeError::InsufficientCapacity {
            site: "RCSite".into(),
            required: 50,
            available: 45
        })
    );
}

#[test]
fn refuses_what_it_cannot_read() {
    let design = upsizing_design();
    let guidance = Guidance::parse(UPSIZING).unwrap();
    let bad = |options: RepairOptions| {
        repair::repair(&design, &library(), &guidance, &options).unwrap_err()
    };
    assert_eq!(
        bad(RepairOptions {
            wire_capacitance_ff_per_dbu: -1.0,
            ..options()
        }),
        RepairError::InvalidOption("wire_capacitance_ff_per_dbu")
    );
    assert_eq!(
        bad(RepairOptions {
            wire_capacitance_ff_per_dbu: f64::NAN,
            ..options()
        }),
        RepairError::InvalidOption("wire_capacitance_ff_per_dbu")
    );
    let mut negative = options();
    negative
        .pin_capacitance_ff
        .insert(("RBUF_1".into(), "A".into()), -1.0);
    assert_eq!(
        bad(negative),
        RepairError::InvalidOption("pin_capacitance_ff")
    );
    assert_eq!(
        bad(RepairOptions {
            max_capacitance_ff: HashMap::from([("RBUF_1".into(), 0.0)]),
            ..options()
        }),
        RepairError::InvalidOption("max_capacitance_ff")
    );
    assert_eq!(
        bad(RepairOptions {
            max_wire_length_dbu: Some(0.0),
            ..options()
        }),
        RepairError::InvalidOption("max_wire_length_dbu")
    );
    assert_eq!(
        bad(RepairOptions {
            max_fanout: Some(0),
            ..options()
        }),
        RepairError::InvalidOption("max_fanout")
    );
    // A component without a location.
    let mut unplaced = design.clone();
    unplaced.components[1].placement = Placement::Unplaced;
    let error = repair::repair(&unplaced, &library(), &guidance, &common::options()).unwrap_err();
    assert_eq!(
        error,
        RepairError::UnplacedComponent {
            component: "u2".into()
        }
    );
    // A document the contract refuses, as the repair would report it.
    let error =
        Guidance::parse("{\"summary\":{\"nets_truncated\":false},\"nets\":{}}").unwrap_err();
    assert_eq!(
        RepairError::from(error).to_string(),
        "1 diagnostic(s)\nnets [malformed_document]: must be an array"
    );
    // A design the legalizer cannot read.
    let mut unknown = design.clone();
    unknown.components[0].model = "NOPE".into();
    let error = repair::repair(&unknown, &library(), &guidance, &common::options()).unwrap_err();
    assert_eq!(
        error,
        RepairError::Legalize(LegalizeError::UnknownMacro {
            component: "u1".into(),
            model: "NOPE".into()
        })
    );
    assert_eq!(
        RepairError::Verify(legalize::Verification {
            placed: 0,
            violation_count: 7,
            violations: vec![],
            overlap_tests: 0
        })
        .to_string(),
        "the legalized design has 7 placement violation(s), 0 listed"
    );
}

#[test]
fn bounds_every_list_and_repeats_byte_for_byte() {
    let design = upsizing_design();
    let slews: Vec<String> = (0..MAX_ITEMS * 2 + 88)
        .map(|_| violation("u4/D", "max_transition", "30.0", "40.0"))
        .collect();
    let text = guidance(
        &upsizing_records(),
        &upsizing_violations(),
        &format!(r#"[{{"cells": [{RBUF_1}]}}]"#),
        "[]",
        false,
    );
    let text = text.replace(&upsizing_violations()[1], &slews.join(","));
    let repaired = run(&design, &text, &options());
    // Every violation but the first is a slew one: none is judged.
    assert_eq!(repaired.report.violations.total(), MAX_ITEMS * 2 + 89);
    assert_eq!(repaired.report.violations.kept.len(), MAX_ITEMS);
    assert_eq!(
        repaired.report.violations.omitted,
        MAX_ITEMS * 2 + 89 - MAX_ITEMS
    );
    // Three diagnostics of the repair, then one per slew violation.
    assert_eq!(repaired.report.diagnostics.total(), MAX_ITEMS * 2 + 91);
    assert_eq!(repaired.report.diagnostics.kept.len(), MAX_ITEMS);
    assert_eq!(
        repaired.report.diagnostics.omitted,
        MAX_ITEMS * 2 + 91 - MAX_ITEMS
    );
    let json = repaired.report.to_json();
    assert!(json.contains(&format!(
        r#""violations":{{"total":{},"returned":{MAX_ITEMS},"omitted":{},"#,
        MAX_ITEMS * 2 + 89,
        MAX_ITEMS * 2 + 89 - MAX_ITEMS
    )));
    assert!(json.contains(&format!(
        r#""diagnostics":{{"total":{},"returned":{MAX_ITEMS},"omitted":{},"#,
        MAX_ITEMS * 2 + 91,
        MAX_ITEMS * 2 + 91 - MAX_ITEMS
    )));
    assert_eq!(run(&design, &text, &options()).report.to_json(), json);
    // The JSON of a report, in full.
    let repaired = run(&design, UPSIZING, &options());
    assert_eq!(
        repaired.report.to_json(),
        concat!(
            r#"{"schema":"ariadne-pnr/repair/1","design":"upsizing","#,
            r#""edits":{"total":1,"returned":1,"omitted":0,"items":[{"kind":"upsizing","component":"u1","from_cell":"RBUF_1","to_cell":"RBUF_2","net":"n1"}]},"#,
            r#""nets":{"total":2,"returned":2,"omitted":0,"items":["#,
            r#"{"net":"in","origin":"load_resized","capacitance":{"load_ff":2,"limit_ff":null,"status":"unverified"},"wire":{"max_path_dbu":0,"status":"pass"},"fanout":{"sinks":1,"status":"unverified"},"slew":{"status":"unverified"}},"#,
            r#"{"net":"n1","origin":"resized","capacitance":{"load_ff":7.735,"limit_ff":10,"status":"pass"},"wire":{"max_path_dbu":7350,"status":"pass"},"fanout":{"sinks":3,"status":"unverified"},"slew":{"status":"unverified"}}]},"#,
            r#""violations":{"total":2,"returned":2,"omitted":0,"items":[{"pin":"u1/Z","kind":"max_capacitance","net":"n1","status":"repaired"},{"pin":"u4/D","kind":"max_transition","net":"n1","status":"unverified"}]},"#,
            r#""diagnostics":{"total":2,"returned":2,"omitted":0,"items":[{"code":"capacitance_unverified","subject":"net in","message":"no limit is declared for the net's driver"},{"code":"slew_unverified","subject":"u4/D","message":"a slew limit is judged only by a timing analysis of the edited design"}]},"#,
            r#""legalization":{"cells":3,"obstacles":2,"intervals":5,"row_trials":3,"interval_trials":3,"merges":0,"squared_displacement_dbu2":0,"l1_displacement_dbu":0}}"#
        )
    );
}

/// A net of one short wire segment, enough to make a net a routed one.
fn wiring() -> Route {
    Route {
        status: RouteStatus::Routed,
        segments: vec![RouteSegment {
            layer: "M1".into(),
            width: None,
            taper: None,
            shape: None,
            points: vec![RoutePoint {
                location: (10_825, 975),
                extension: None,
                vias: vec![],
                patches: vec![],
            }],
        }],
    }
}

fn long_net(design: &mut Design) -> &mut def::Net {
    design
        .nets
        .iter_mut()
        .find(|net| net.name == "long")
        .expect("the chain's long net")
}

#[test]
fn moves_a_port_to_the_net_of_its_new_segment() {
    let mut design = chain_design();
    let mut far = output("far_pad", (35_000, 975));
    far.net = "long".into();
    design.pins.push(far);
    long_net(&mut design).connections.push(pin("far_pad"));
    let mut options = options();
    options.port_capacitance_ff.insert("far_pad".into(), 2.0);
    let repaired = run(&design, CHAIN, &options);
    let back = def::parse(&def::write(&repaired.design).unwrap()).unwrap();
    for port in &back.pins {
        let listed: Vec<&str> = back
            .nets
            .iter()
            .filter(|net| net.connections.contains(&pin(&port.name)))
            .map(|net| net.name.as_str())
            .collect();
        assert_eq!(listed, [port.net.as_str()], "{}", port.name);
    }
    let far = back
        .pins
        .iter()
        .find(|port| port.name == "far_pad")
        .unwrap();
    assert_ne!(far.net, "long");
}

#[test]
fn keeps_a_net_wired_in_specialnets() {
    let mut design = chain_design();
    let mut special = net("long", vec![]);
    special.routes.push(wiring());
    design.special_nets.push(special);
    let repaired = run(&design, CHAIN, &options());
    assert!(repaired.report.edits.kept.is_empty());
    assert!(diagnostics(&repaired).contains(&("routed_net", "net long")));
}

#[test]
fn does_not_move_or_replace_a_wired_instance() {
    // A buffer where the first repeater is targeted.
    let mut design = chain_design();
    design
        .components
        .push(cell("blocker", "RBUF_1", (10_000, 0)));
    design.pins.push(input("x", (10_175, 975)));
    design
        .nets
        .push(net("x", vec![pin("x"), comp("blocker", "A")]));
    // Unwired, it makes way.
    let moved = run(&design, CHAIN, &options());
    assert_ne!(at(&moved.design, "blocker"), (10_000, 0));
    design.nets.last_mut().unwrap().routes.push(wiring());
    let repaired = run(&design, CHAIN, &options());
    assert!(!repaired.report.edits.kept.is_empty());
    assert_eq!(
        location(&repaired.design, "blocker"),
        location(&design, "blocker")
    );

    // A wire on the driver's input keeps the driver's cell.
    let mut design = upsizing_design();
    design.nets[0].routes.push(wiring());
    let repaired = run(&design, UPSIZING, &options());
    assert_eq!(model(&repaired.design, "u1"), "RBUF_1");
}

#[test]
fn does_not_call_an_incomplete_net_repaired() {
    let mut design = upsizing_design();
    let mut bare = output("bare", (0, 0));
    bare.net = "n1".into();
    bare.ports.clear();
    design.pins.push(bare);
    design.nets[1].connections[3] = pin("bare");
    let mut options = options();
    options.port_capacitance_ff.insert("bare".into(), 3.0);
    let repaired = run(&design, UPSIZING, &options);
    let n1 = net_report(&repaired, "n1");
    assert_eq!(
        (n1.load_ff, n1.capacitance, n1.wire, n1.fanout_standing),
        (
            None,
            Standing::Unverified,
            Standing::Unverified,
            Standing::Unverified
        )
    );
    assert!(repaired
        .report
        .violations
        .kept
        .iter()
        .all(|violation| violation.outcome != Outcome::Repaired));
}

#[test]
fn keeps_cell_supplies_connected() {
    // A candidate whose power pin the wildcard does not reach.
    let text = lef_text();
    let (before, rest) = text.split_once("MACRO RBUF_2 ").unwrap();
    let rest = rest.replacen("VPWR", "VDD", 2);
    let technology = ariadne_pnr::lef::parse(&format!("{before}MACRO RBUF_2 {rest}")).unwrap();
    let mut design = upsizing_design();
    design
        .special_nets
        .push(net("vdd", vec![comp("*", "VPWR")]));
    let guidance = Guidance::parse(UPSIZING).unwrap();
    let repaired = repair::repair(&design, &technology, &guidance, &options()).unwrap();
    assert_ne!(model(&repaired.design, "u1"), "RBUF_2");

    // Supplies listed instance by instance reach no new instance.
    let mut design = chain_design();
    for (supply, name) in [("VPWR", "vdd"), ("VGND", "vss")] {
        let listed = design
            .components
            .iter()
            .map(|component| comp(&component.name, supply))
            .collect();
        design.special_nets.push(net(name, listed));
    }
    let repaired = run(&design, CHAIN, &options());
    assert!(repaired.report.edits.kept.is_empty());
    assert!(diagnostics(&repaired).contains(&("no_repeater", "net long")));

    // Wildcards reach them.
    design.special_nets = vec![
        net("vdd", vec![comp("*", "VPWR")]),
        net("vss", vec![comp("*", "VGND")]),
    ];
    let repaired = run(&design, CHAIN, &options());
    assert!(!repaired.report.edits.kept.is_empty());
}

#[test]
fn extends_an_explicit_net_order() {
    let mut design = chain_design();
    let mut regular = net("mixed", vec![]);
    regular.purpose = Some(def::Use::Signal);
    let mut special = net("mixed", vec![]);
    special.purpose = Some(def::Use::Clock);
    design.nets.push(regular);
    design.special_nets.push(special);
    design.net_order = vec![def::NetKind::Regular; design.nets.len()];
    design.net_order.push(def::NetKind::Special);
    def::write(&design).unwrap();
    let repaired = run(&design, CHAIN, &options());
    assert!(!repaired.report.edits.kept.is_empty());
    let back = def::parse(&def::write(&repaired.design).unwrap()).unwrap();
    assert_eq!(back, repaired.design);
}

#[test]
fn inserts_a_repeater_ahead_of_a_single_far_load() {
    let mut design = chain_design();
    long_net(&mut design).connections = vec![comp("drv", "Z"), comp("s4", "A")];
    let repaired = run(&design, CHAIN, &options());
    assert_eq!(repaired.report.edits.kept.len(), 1);
    assert_eq!(
        connections(&repaired.design, "long"),
        ["drv/Z", "long_rep1/A"]
    );
    assert_eq!(
        connections(&repaired.design, "long_rep1_out"),
        ["long_rep1/Z", "s4/A"]
    );
    for name in ["long", "long_rep1_out"] {
        assert_eq!(net_report(&repaired, name).wire, Standing::Pass, "{name}");
    }
    assert_eq!(net_report(&repaired, "long").origin, Origin::Split);
}

/// The library of the fixtures with `edit` applied to the macro `cell`.
fn library_with(cell: &str, edit: impl Fn(&str) -> String) -> Technology {
    let text = lef_text();
    let (before, rest) = text.split_once(&format!("MACRO {cell} ")).unwrap();
    let (body, after) = rest.split_once(&format!("END {cell}\n")).unwrap();
    let body = edit(body);
    ariadne_pnr::lef::parse(&format!("{before}MACRO {cell} {body}END {cell}\n{after}")).unwrap()
}

/// A straight M2 wire of width 100 from `from` to `to`.
fn supply_wire(from: (i64, i64), to: (i64, i64)) -> Route {
    let mut route = wiring();
    let segment = &mut route.segments[0];
    segment.layer = "M2".into();
    segment.width = Some(100);
    let mut end = segment.points[0].clone();
    segment.points[0].location = from;
    end.location = to;
    segment.points.push(end);
    route
}

fn supplied(design: &mut Design, from: (i64, i64), to: (i64, i64)) {
    let mut vdd = net("vdd", vec![comp("*", "VPWR")]);
    vdd.routes.push(supply_wire(from, to));
    design.special_nets.push(vdd);
}

#[test]
fn does_not_split_a_net_with_a_bidirectional_port() {
    let mut design = chain_design();
    let mut shared = output("io", (35_000, 975));
    shared.net = "long".into();
    shared.direction = Some(def::PinDirection::Inout);
    design.pins.push(shared);
    long_net(&mut design).connections.push(pin("io"));
    let repaired = run(&design, CHAIN, &options());
    assert!(repaired.report.edits.kept.is_empty());
    assert!(diagnostics(&repaired).contains(&("undirected_pin", "net long")));
}

#[test]
fn preserves_a_tristate_drivers_connection_to_every_sink() {
    let mut design = chain_design();
    let driver = design
        .components
        .iter_mut()
        .find(|c| c.name == "drv")
        .unwrap();
    driver.model = "RBUF_T".into();
    design.pins.push(input("en", (1475, 975)));
    design
        .nets
        .push(net("en", vec![pin("en"), comp("drv", "EN")]));

    let repaired = run(&design, CHAIN, &options());
    assert!(repaired.report.edits.kept.is_empty());
    assert_eq!(repaired.design.nets, design.nets);
    let long = net_report(&repaired, "long");
    assert_eq!(
        (long.origin, long.wire),
        (Origin::Untouched, Standing::Fail)
    );
    assert!(repaired
        .report
        .diagnostics
        .kept
        .iter()
        .any(|d| d.code == Code::UndirectedPin
            && d.subject == "net long"
            && d.message.contains("drv/Z")));
}

#[test]
fn upsizing_preserves_tristate_output_behavior() {
    let design = upsizing_design();
    let guidance = Guidance::parse(&with_group(&format!("{RBUF_1}, {RBUF_2}"))).unwrap();
    let tristate = |lef: &str| {
        lef.replace(
            "PIN Z DIRECTION OUTPUT ;",
            "PIN Z DIRECTION OUTPUT TRISTATE ;",
        )
    };
    // A difference on Z alone disqualifies the stronger cell in either direction.
    for cell in ["RBUF_1", "RBUF_2"] {
        let technology = library_with(cell, tristate);
        let repaired = repair::repair(&design, &technology, &guidance, &options()).unwrap();
        assert_eq!(
            model(&repaired.design, "u1"),
            "RBUF_1",
            "tristate cell {cell}"
        );
        assert!(diagnostics(&repaired).contains(&("no_candidate", "net n1")));
        assert_eq!(net_report(&repaired, "n1").capacitance, Standing::Fail);
    }
    // A stronger cell with the same tristate output can repair the overload.
    let technology = ariadne_pnr::lef::parse(&tristate(&lef_text())).unwrap();
    let repaired = repair::repair(&design, &technology, &guidance, &options()).unwrap();
    assert_eq!(model(&repaired.design, "u1"), "RBUF_2");
    assert_eq!(net_report(&repaired, "n1").capacitance, Standing::Pass);
}

#[test]
fn does_not_lift_a_supply_pin_off_its_routed_wire() {
    let mut design = upsizing_design();
    supplied(&mut design, (0, 225), (40_000, 225));
    let rail = run(&design, UPSIZING, &options());
    assert_eq!(model(&rail.design, "u1"), "RBUF_2");
    let technology = library_with("RBUF_2", |body| {
        body.replace("RECT 0 0.15 1 0.30", "RECT 0 1.15 1 1.30")
    });
    let guidance = Guidance::parse(UPSIZING).unwrap();
    let repaired = repair::repair(&design, &technology, &guidance, &options()).unwrap();
    assert_eq!(model(&repaired.design, "u1"), "RBUF_4");
}

#[test]
fn does_not_move_a_cell_off_a_supply_stub() {
    let mut design = chain_design();
    design
        .components
        .push(cell("blocker", "RBUF_1", (10_000, 0)));
    supplied(&mut design, (10_900, 225), (10_900, 600));
    let repaired = run(&design, CHAIN, &options());
    assert!(!repaired.report.edits.kept.is_empty());
    assert_eq!(
        location(&repaired.design, "blocker"),
        location(&design, "blocker")
    );
}

#[test]
fn compares_the_connections_of_a_replacement() {
    // A signal pin the wildcard reaches on the driver's cell alone.
    let technology = library_with("RBUF_1", |body| {
        format!("{body}PIN SLEEP DIRECTION INPUT ; USE SIGNAL ; PORT LAYER M1 ; RECT 0.4 0.4 0.5 0.5 ; END END SLEEP\n")
    });
    let mut design = upsizing_design();
    design
        .special_nets
        .push(net("sleep", vec![comp("*", "SLEEP")]));
    let guidance = Guidance::parse(UPSIZING).unwrap();
    let repaired = repair::repair(&design, &technology, &guidance, &options()).unwrap();
    assert_eq!(model(&repaired.design, "u1"), "RBUF_1");

    // Supplies listed by instance are the same pins on both cells.
    let mut design = upsizing_design();
    for (supply, name) in [("VPWR", "vdd"), ("VGND", "vss")] {
        let listed = design
            .components
            .iter()
            .map(|component| comp(&component.name, supply))
            .collect();
        design.special_nets.push(net(name, listed));
    }
    let repaired = run(&design, UPSIZING, &options());
    assert_eq!(model(&repaired.design, "u1"), "RBUF_2");
}

#[test]
fn does_not_judge_a_net_split_over_both_sections() {
    let mut design = upsizing_design();
    let moved = design.nets[1].connections.pop().unwrap();
    design.special_nets.push(net("n1", vec![moved]));
    let repaired = run(&design, UPSIZING, &options());
    let n1 = net_report(&repaired, "n1");
    assert_eq!((n1.load_ff, n1.capacitance), (None, Standing::Unverified));
    assert!(repaired
        .report
        .violations
        .kept
        .iter()
        .all(|violation| violation.outcome != Outcome::Repaired));
}

#[test]
fn measures_the_nets_legalization_moves() {
    let mut design = chain_design();
    design
        .components
        .push(cell("blocker", "RBUF_1", (10_000, 0)));
    let mut far = output("far", (20_825, 975));
    far.net = "far".into();
    design.pins.push(far);
    design
        .nets
        .push(net("far", vec![comp("blocker", "Z"), pin("far")]));
    let mut options = options();
    options.port_capacitance_ff.insert("far".into(), 5.0);
    let repaired = run(&design, CHAIN, &options);
    assert_ne!(at(&repaired.design, "blocker"), (10_000, 0));
    let report = net_report(&repaired, "far");
    assert_eq!(report.origin, Origin::Displaced);
    assert_eq!(report.capacitance, Standing::Fail);
}

#[test]
fn judges_every_output_of_a_replaced_cell_by_the_new_limit() {
    let mut text = lef_text();
    for name in ["RBUF_1", "RBUF_2"] {
        text = text.replacen(
            &format!("END {name}\n"),
            &format!("PIN Z2 DIRECTION OUTPUT ; USE SIGNAL ; PORT LAYER M1 ; RECT 0.6 0.4 0.7 0.5 ; END END Z2\nEND {name}\n"),
            1,
        );
    }
    let technology = ariadne_pnr::lef::parse(&text).unwrap();
    let mut design = upsizing_design();
    let mut far = output("aux", (1825, 975));
    far.net = "aux".into();
    design.pins.push(far);
    design
        .nets
        .push(net("aux", vec![comp("u1", "Z2"), pin("aux")]));
    let mut options = options();
    options.port_capacitance_ff.insert("aux".into(), 12.0);
    options.max_capacitance_ff.insert("RBUF_1".into(), 20.0);
    let guidance = Guidance::parse(UPSIZING).unwrap();
    let repaired = repair::repair(&design, &technology, &guidance, &options).unwrap();
    assert_eq!(model(&repaired.design, "u1"), "RBUF_2");
    let aux = net_report(&repaired, "aux");
    assert_eq!(
        (aux.limit_ff, aux.capacitance),
        (Some(10.0), Standing::Fail)
    );
}

#[test]
fn keeps_the_routing_rule_and_names_the_net_of_a_moved_sink() {
    let mut design = chain_design();
    long_net(&mut design).non_default_rule = Some("wide".into());
    let text = CHAIN.replace(
        r#""violations": []"#,
        &format!(
            r#""violations": [{}]"#,
            violation("s8/A", "max_transition", "150.0", "200.0")
        ),
    );
    let repaired = run(&design, &text, &options());
    let inserted: Vec<_> = repaired
        .design
        .nets
        .iter()
        .filter(|net| net.name.starts_with("long_rep"))
        .collect();
    assert!(!inserted.is_empty());
    for net in &inserted {
        assert_eq!(
            net.non_default_rule.as_deref(),
            Some("wide"),
            "{}",
            net.name
        );
    }
    let holder = inserted
        .iter()
        .find(|net| net.connections.contains(&comp("s8", "A")))
        .unwrap();
    assert_eq!(
        repaired.report.violations.kept[0].net.as_deref(),
        Some(holder.name.as_str())
    );
}

#[test]
fn does_not_buffer_an_analog_net() {
    // The net's own USE, then that of a port alone.
    for on_net in [true, false] {
        let mut design = chain_design();
        let mut sense = output("sense", (15_000, 975));
        sense.net = "reference".into();
        sense.purpose = Some(def::Use::Analog);
        design.pins.push(sense);
        let mut vin = input("vin", (0, 975));
        vin.net = "reference".into();
        design.pins.push(vin);
        let mut reference = net("reference", vec![pin("vin"), pin("sense")]);
        reference.purpose = on_net.then_some(def::Use::Analog);
        design.nets.push(reference);
        let repaired = run(&design, CHAIN, &options());
        assert_eq!(connections(&repaired.design, "reference"), ["sense", "vin"]);
        assert!(diagnostics(&repaired).contains(&("non_digital_net", "net reference")));
    }
}

#[test]
fn sees_a_supply_contact_made_by_a_wire_extension() {
    let mut design = upsizing_design();
    // The wire stops at x=800 and its extension reaches the pin at x=1000.
    supplied(&mut design, (0, 225), (800, 225));
    let vdd = design.special_nets.last_mut().unwrap();
    vdd.routes[0].segments[0].points[1].extension = Some(400);
    let technology = library_with("RBUF_2", |body| {
        body.replace("RECT 0 0.15 1 0.30", "RECT 0 1.15 1 1.30")
    });
    let guidance = Guidance::parse(UPSIZING).unwrap();
    let repaired = repair::repair(&design, &technology, &guidance, &options()).unwrap();
    assert_ne!(model(&repaired.design, "u1"), "RBUF_2");
}

#[test]
fn does_not_replace_a_cell_with_metal_that_shorts_a_wire() {
    let mut design = upsizing_design();
    supplied(&mut design, (0, 225), (40_000, 225));
    let mut signal = net("other", vec![]);
    signal.routes.push(supply_wire((600, 1225), (2400, 1225)));
    design.nets.push(signal);
    // The taller power pin keeps its own rail and reaches the other wire.
    let technology = library_with("RBUF_2", |body| {
        body.replace("RECT 0 0.15 1 0.30", "RECT 0 0.15 1 1.30")
    });
    let guidance = Guidance::parse(UPSIZING).unwrap();
    let repaired = repair::repair(&design, &technology, &guidance, &options()).unwrap();
    assert_ne!(model(&repaired.design, "u1"), "RBUF_2");
}

#[test]
fn does_not_return_a_repeater_that_shorts_a_wire() {
    let mut design = chain_design();
    // Another net's M1 wire runs along the row, at the height of the pins.
    let mut route = supply_wire((0, 975), (40_000, 975));
    route.segments[0].layer = "M1".into();
    let mut other = net("other", vec![]);
    other.routes.push(route);
    design.nets.push(other);
    let guidance = Guidance::parse(CHAIN).unwrap();
    let error = repair::repair(&design, &library(), &guidance, &options()).unwrap_err();
    assert!(
        matches!(error, repair::RepairError::RoutingShort { .. }),
        "{error}"
    );
}

/// The input pin of a repeater as a diamond of the box its rectangle has:
/// each vertex is the only extreme of its side, so a box that missed one
/// would move the repeater.
fn diamond_input(body: &str) -> String {
    body.replace(
        "RECT 0.100 0.900 0.250 1.050",
        "POLYGON 0.175 0.900 0.250 0.975 0.175 1.050 0.100 0.975",
    )
}

#[test]
fn places_repeaters_by_the_box_of_a_polygon_input() {
    let design = chain_design();
    let guidance = Guidance::parse(CHAIN).unwrap();
    let of_rectangles = repair::repair(&design, &library(), &guidance, &options()).unwrap();
    let of_polygons = repair::repair(
        &design,
        &library_with("RBUF_4", diamond_input),
        &guidance,
        &options(),
    )
    .unwrap();
    assert_eq!(
        def::write(&of_polygons.design).unwrap(),
        def::write(&of_rectangles.design).unwrap()
    );
    assert_eq!(of_polygons.report.to_json(), of_rectangles.report.to_json());
}

#[test]
fn does_not_replace_a_cell_whose_polygon_supply_pin_reaches_a_wire() {
    let mut design = upsizing_design();
    supplied(&mut design, (0, 225), (40_000, 225));
    let mut signal = net("other", vec![]);
    signal.routes.push(supply_wire((600, 1225), (2400, 1225)));
    design.nets.push(signal);
    // A diamond from its top vertex at y = 1225, the only one that reaches
    // the other wire, down to the rail at y = 225.
    let technology = library_with("RBUF_2", |body| {
        body.replace(
            "RECT 0 0.15 1 0.30",
            "POLYGON 0.5 1.225 1 0.725 0.5 0.225 0 0.725",
        )
    });
    let guidance = Guidance::parse(UPSIZING).unwrap();
    let repaired = repair::repair(&design, &technology, &guidance, &options()).unwrap();
    assert_ne!(model(&repaired.design, "u1"), "RBUF_2");
}
