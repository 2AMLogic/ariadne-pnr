//! Hold repair through `ariadne-repair`, on an original cell library and a
//! design small enough to time by hand. The tests time a DEF with a walk over
//! its nets and one delay per cell, which shares nothing with the pass but
//! the DEF reader: the evidence of a run is the timing of its input, and the
//! output is timed the same way.
mod builders;
#[path = "repair/common.rs"]
mod common;

use ariadne_pnr::def::{self, Component, Connection, Design, Net, Placement, Route, Use};
use ariadne_pnr::lef::{self, Technology};
use ariadne_pnr::legalize;
use ariadne_pnr::repair::hold::{
    repair_hold, DelayCell, EndpointTiming, HoldOptions, HoldRepaired, HoldTiming, SkipReason,
};
use ariadne_pnr::repair::RepairError;
use common::*;
use std::collections::HashMap;
use std::fmt::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const HOLD: f64 = 50.0;
const SETUP: f64 = 50.0;
/// The delay of each cell, in ps; a flip-flop's is from `CK` to `Q`. That of
/// a delay cell lies inside the bounds of [`options_of`].
const DELAYS: &[(&str, f64)] = &[
    ("RINV_1", 10.0),
    ("RNAND2_1", 10.0),
    ("RBUF_4", 400.0),
    ("RDFF_1", 20.0),
    ("RDLY_1", 80.0),
    ("RDLY_4", 320.0),
];

/// The fixture LEF with two delay cells, 1.2 and 3 microns wide, and a wide
/// one that LEF gives a second output.
fn lef_of_delays() -> String {
    let mut text = lef_text().replace("END LIBRARY\n", "");
    for (name, width, extra) in [
        ("RDLY_1", "1.2", ""),
        ("RDLY_4", "3.0", ""),
        (
            "RDLY_X",
            "1.2",
            "PIN ZN DIRECTION OUTPUT ; PORT LAYER M1 ; RECT 0.5 0.9 0.6 1.0 ; END END ZN\n",
        ),
    ] {
        write!(
            text,
            "MACRO {name} CLASS CORE ; ORIGIN 0 0 ; SIZE {width} BY 2.0 ; SYMMETRY X Y ; SITE RCSite ;\n\
             PIN A DIRECTION INPUT ; USE SIGNAL ; PORT LAYER M1 ; RECT 0.1 0.9 0.25 1.05 ; END END A\n\
             PIN Z DIRECTION OUTPUT ; USE SIGNAL ; PORT LAYER M1 ; RECT 0.9 0.9 1.05 1.05 ; END END Z\n\
             {extra}END {name}\n"
        )
        .unwrap();
    }
    text + "END LIBRARY\n"
}

fn technology() -> Technology {
    lef::parse(&lef_of_delays()).unwrap()
}

/// Three flip-flops on one clock. `a` reaches `ff1` through an inverter.
/// `ff1` feeds `ff2` directly and an inverter that drives the port `y`. `ff3`
/// is behind a NAND gate with a fast input from `a` and a slow one through
/// two buffers of 400 ps.
fn pipeline() -> Design {
    let components = vec![
        cell("u1", "RINV_1", (2000, 0)),
        cell("ff1", "RDFF_1", (6000, 0)),
        cell("ff2", "RDFF_1", (12_000, 0)),
        cell("u2", "RINV_1", (18_000, 0)),
        cell("slow1", "RBUF_4", (2000, 2000)),
        cell("slow2", "RBUF_4", (5000, 2000)),
        cell("u3", "RNAND2_1", (8000, 2000)),
        cell("ff3", "RDFF_1", (12_000, 2000)),
    ];
    let pins = vec![
        input("a", (0, 1000)),
        input("clk", (0, 3000)),
        output("y", (20_000, 1000)),
        output("q2", (16_000, 1000)),
        output("q3", (16_000, 3000)),
    ];
    let nets = vec![
        net(
            "a",
            vec![
                pin("a"),
                comp("u1", "A"),
                comp("slow1", "A"),
                comp("u3", "A"),
            ],
        ),
        net("d1", vec![comp("u1", "ZN"), comp("ff1", "D")]),
        net(
            "s[0]",
            vec![comp("ff1", "Q"), comp("ff2", "D"), comp("u2", "A")],
        ),
        net("y", vec![comp("u2", "ZN"), pin("y")]),
        net("w1", vec![comp("slow1", "Z"), comp("slow2", "A")]),
        net("w2", vec![comp("slow2", "Z"), comp("u3", "B")]),
        net("d3", vec![comp("u3", "Y"), comp("ff3", "D")]),
        net("q2", vec![comp("ff2", "Q"), pin("q2")]),
        net("q3", vec![comp("ff3", "Q"), pin("q3")]),
        Net {
            purpose: Some(Use::Clock),
            ..net(
                "clk",
                vec![
                    pin("clk"),
                    comp("ff1", "CK"),
                    comp("ff2", "CK"),
                    comp("ff3", "CK"),
                ],
            )
        },
    ];
    design("pipeline", 2, components, pins, nets)
}

/// The earliest and the latest arrival at the driver of `net`, in ps, with
/// every input at zero and an ideal clock.
fn arrival(design: &Design, net: &str) -> (f64, f64) {
    let found = design.nets.iter().find(|entry| entry.name == net).unwrap();
    for connection in &found.connections {
        let Connection::Component { component, pin } = connection else {
            continue;
        };
        if !["Z", "ZN", "Y", "Q"].contains(&pin.as_str()) {
            continue;
        }
        let model = &design
            .components
            .iter()
            .find(|entry| entry.name == *component)
            .unwrap()
            .model;
        let delay = DELAYS.iter().find(|(cell, _)| cell == model).unwrap().1;
        if pin == "Q" {
            return (delay, delay);
        }
        let inputs: Vec<(f64, f64)> = design
            .nets
            .iter()
            .filter(|entry| {
                entry.connections.iter().any(|end| {
                    matches!(end, Connection::Component { component: owner, pin }
                        if owner == component && ["A", "B"].contains(&pin.as_str()))
                })
            })
            .map(|entry| arrival(design, &entry.name))
            .collect();
        let early = inputs.iter().map(|at| at.0).fold(f64::MAX, f64::min);
        let late = inputs.iter().map(|at| at.1).fold(f64::MIN, f64::max);
        return (early + delay, late + delay);
    }
    (0.0, 0.0)
}

/// The timing of every flip-flop input at a clock period.
fn time(design: &Design, period: f64) -> HoldTiming {
    let endpoints = ["ff1", "ff2", "ff3"]
        .iter()
        .map(|name| {
            let data = comp(name, "D");
            let net = design
                .nets
                .iter()
                .find(|net| net.connections.contains(&data))
                .unwrap();
            let (early, late) = arrival(design, &net.name);
            EndpointTiming {
                endpoint: format!("{name}/D"),
                startpoint: Some("launch".to_owned()),
                hold_slack_ps: early - HOLD,
                setup_slack_ps: Some(period - SETUP - late),
            }
        })
        .collect();
    HoldTiming {
        design: design.name.clone(),
        endpoints_omitted: 0,
        endpoints,
    }
}

fn delay(cell: &str, min: f64, max: f64) -> DelayCell {
    DelayCell {
        cell: cell.to_owned(),
        min_delay_ps: min,
        max_delay_ps: max,
    }
}

fn options_of(cells: Vec<DelayCell>) -> HoldOptions {
    HoldOptions {
        hold_margin_ps: 0.0,
        setup_margin_ps: 0.0,
        max_cells_per_endpoint: 4,
        delay_cells: cells,
    }
}

fn request_text(options: &HoldOptions) -> String {
    let cells: Vec<String> = options
        .delay_cells
        .iter()
        .map(|cell| {
            format!(
                r#"{{"cell":"{}","min_delay_ps":{},"max_delay_ps":{}}}"#,
                cell.cell, cell.min_delay_ps, cell.max_delay_ps
            )
        })
        .collect();
    format!(
        r#"{{"schema":"ariadne-pnr/hold-repair-request/1","hold_margin_ps":{},"setup_margin_ps":{},"max_cells_per_endpoint":{},"delay_cells":[{}]}}"#,
        options.hold_margin_ps,
        options.setup_margin_ps,
        options.max_cells_per_endpoint,
        cells.join(",")
    )
}

fn timing_text(timing: &HoldTiming) -> String {
    let endpoints: Vec<String> = timing
        .endpoints
        .iter()
        .map(|entry| {
            let setup = entry
                .setup_slack_ps
                .map_or("null".to_owned(), |slack| slack.to_string());
            format!(
                r#"{{"endpoint":"{}","startpoint":"launch","hold_slack_ps":{},"setup_slack_ps":{setup}}}"#,
                entry.endpoint, entry.hold_slack_ps
            )
        })
        .collect();
    format!(
        r#"{{"schema":"ariadne-pnr/hold-timing/1","design":"{}","endpoints_omitted":{},"endpoints":[{}]}}"#,
        timing.design,
        timing.endpoints_omitted,
        endpoints.join(",")
    )
}

/// A fresh directory with the LEF.
fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("repair-hold-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("cells.lef"), lef_of_delays()).unwrap();
    dir
}

/// `ariadne-repair` in hold mode on the DEF `text`, into `out.def` and
/// `out.json` of `dir`.
fn command(dir: &Path, text: &str, request: &str, timing: &str) -> Output {
    for (name, text) in [
        ("in.def", text),
        ("request.json", request),
        ("timing.json", timing),
    ] {
        std::fs::write(dir.join(name), text).unwrap();
    }
    Command::new(env!("CARGO_BIN_EXE_ariadne-repair"))
        .current_dir(dir)
        .args(["--lef", "cells.lef", "--def", "in.def"])
        .args([
            "--hold-request",
            "request.json",
            "--hold-timing",
            "timing.json",
        ])
        .args(["--def-out", "out.def", "--output", "out.json"])
        .output()
        .unwrap()
}

/// A run that must succeed: the DEF and the report it wrote.
fn run(dir: &Path, text: &str, options: &HoldOptions, timing: &HoldTiming) -> (String, String) {
    let output = command(dir, text, &request_text(options), &timing_text(timing));
    let error = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "{error}");
    let read = |name| std::fs::read_to_string(dir.join(name)).unwrap();
    (read("out.def"), read("out.json"))
}

fn location(component: &Component) -> (i64, i64) {
    match component.placement {
        Placement::Placed(at) | Placement::Fixed(at) | Placement::Cover(at) => at.location,
        Placement::Unplaced => panic!("{} is placed", component.name),
    }
}

fn text_of(design: &Design) -> String {
    format!("{}\n", def::write(design).unwrap())
}

fn model_counts(design: &Design) -> HashMap<&str, usize> {
    let mut counts = HashMap::new();
    for component in &design.components {
        *counts.entry(component.model.as_str()).or_insert(0) += 1;
    }
    counts
}

#[test]
fn a_known_hold_violation_is_cleared_and_setup_still_holds() {
    let before = pipeline();
    let timing = time(&before, 2000.0);
    let slacks: Vec<_> = timing
        .endpoints
        .iter()
        .map(|entry| (entry.hold_slack_ps, entry.setup_slack_ps.unwrap()))
        .collect();
    assert_eq!(slacks, [(-40.0, 1940.0), (-30.0, 1930.0), (-40.0, 1140.0)]);

    let dir = scratch("cleared");
    let options = options_of(vec![delay("RDLY_1", 60.0, 100.0)]);
    let (text, report) = run(&dir, &text_of(&before), &options, &timing);
    let after = def::validate(&text, &technology()).unwrap();
    for entry in &time(&after, 2000.0).endpoints {
        assert!(entry.hold_slack_ps >= 0.0, "{entry:?}");
        assert!(entry.setup_slack_ps.unwrap() >= 0.0, "{entry:?}");
    }
    assert!(legalize::verify(&after, &technology()).unwrap().is_legal());
    // Nothing moved, and the other load of ff1 is still driven by it.
    assert_eq!(
        after.components[..before.components.len()],
        before.components
    );
    assert_eq!(model_counts(&after)["RDLY_1"], 3);
    let shared = after.nets.iter().find(|net| net.name == "s[0]").unwrap();
    assert_eq!(
        shared.connections,
        [comp("ff1", "Q"), comp("s_0__hold1", "A"), comp("u2", "A")]
    );
    for expected in [
        r#""evidence":{"endpoints":3,"failing":3,"omitted":0}"#,
        r#""edits":{"total":3,"returned":3,"omitted":0,"items":[{"component":"d1_hold1","cell":"RDLY_1","from_net":"d1","net":"d1_hold1_out","endpoint":"ff1/D"}"#,
        r#"{"endpoint":"ff1/D","startpoint":"launch","net":"d1","hold_slack_ps":-40,"setup_slack_ps":1940,"target_hold_slack_ps":0,"cell":"RDLY_1","cells":1,"added_delay_ps":{"min":60,"max":100},"estimated_hold_slack_ps":20,"estimated_setup_slack_ps":1840}"#,
        r#""skipped":{"total":0,"#,
    ] {
        assert!(report.contains(expected), "{expected}\n{report}");
    }

    // Equal inputs repeat both files, and the repaired design needs no more.
    assert_eq!(
        run(&dir, &text_of(&before), &options, &timing),
        (text.clone(), report)
    );
    let (again, report) = run(&dir, &text, &options, &time(&after, 2000.0));
    assert_eq!(again, text);
    assert!(report.contains(r#""edits":{"total":0,"#), "{report}");
}

#[test]
fn an_endpoint_without_the_setup_margin_keeps_its_connections() {
    let before = pipeline();
    // The slow input leaves ff3 40 ps of setup slack at 900 ps.
    let mut timing = time(&before, 900.0);
    assert_eq!(timing.endpoints[2].setup_slack_ps, Some(40.0));
    let options = options_of(vec![delay("RDLY_1", 60.0, 100.0)]);
    let dir = scratch("setup");
    let (text, report) = run(&dir, &text_of(&before), &options, &timing);
    let after = def::validate(&text, &technology()).unwrap();
    let net = |design: &Design| design.nets.iter().find(|net| net.name == "d3").cloned();
    assert_eq!(net(&after), net(&before));
    let retimed = time(&after, 900.0);
    assert_eq!(retimed.endpoints[2], timing.endpoints[2]);
    assert!(retimed.endpoints[..2]
        .iter()
        .all(|entry| entry.hold_slack_ps >= 0.0));
    let skipped = r#"{"endpoint":"ff3/D","startpoint":"launch","net":"d3","hold_slack_ps":-40,"setup_slack_ps":40,"target_hold_slack_ps":0,"reason":"setup_margin","message":"#;
    assert!(report.contains(skipped), "{report}");

    // Alone, that endpoint leaves the file as it was, and so does one whose
    // setup slack is not known.
    timing.endpoints.drain(..2);
    for (setup, reason) in [(Some(40.0), "setup_margin"), (None, "missing_setup_slack")] {
        timing.endpoints[0].setup_slack_ps = setup;
        let (text, report) = run(&dir, &text_of(&before), &options, &timing);
        assert_eq!(text, text_of(&before));
        assert!(
            report.contains(&format!(r#""reason":"{reason}""#)),
            "{report}"
        );
        assert!(report.contains(r#""legalization":null"#), "{report}");
    }
}

#[test]
fn a_design_that_holds_is_copied_byte_for_byte() {
    let design = pipeline();
    let mut timing = time(&design, 2000.0);
    for entry in &mut timing.endpoints {
        entry.hold_slack_ps = 0.0;
    }
    timing.endpoints_omitted = 7;
    // A comment and spacing that the DEF writer does not keep.
    let text = format!("# by hand\n{}", text_of(&design)).replace(" ;\n", "   ;\n");
    let options = options_of(vec![delay("RDLY_1", 60.0, 100.0)]);
    let dir = scratch("holds");
    let (copied, report) = run(&dir, &text, &options, &timing);
    assert_eq!(copied, text);
    assert!(
        report
            .contains(r#""evidence":{"endpoints":3,"failing":0,"omitted":7},"edits":{"total":0,"#),
        "{report}"
    );
}

fn repaired(design: &Design, timing: &HoldTiming, options: &HoldOptions) -> HoldRepaired {
    repair_hold(design, &technology(), timing, options).unwrap()
}

fn evidence(entries: &[(&str, f64)]) -> HoldTiming {
    HoldTiming {
        design: "pipeline".to_owned(),
        endpoints_omitted: 0,
        endpoints: entries
            .iter()
            .map(|&(endpoint, slack)| EndpointTiming {
                endpoint: endpoint.to_owned(),
                startpoint: None,
                hold_slack_ps: slack,
                setup_slack_ps: Some(1000.0),
            })
            .collect(),
    }
}

#[test]
fn skipped_endpoints_are_bounded_separately_from_the_timing_evidence() {
    let mut timing = evidence(&[]);
    timing.endpoints_omitted = 7;
    timing.endpoints = (0..259)
        .rev()
        .map(|i| EndpointTiming {
            endpoint: format!("missing{i:03}/D"),
            startpoint: None,
            hold_slack_ps: -22.0,
            setup_slack_ps: Some(123.0),
        })
        .collect();
    let options = options_of(vec![delay("RDLY_1", 60.0, 100.0)]);
    let report = repaired(&pipeline(), &timing, &options).report;

    // Equal slacks are ordered by endpoint name before the list is bounded.
    let items = (0..256)
        .map(|i| format!(r#"{{"endpoint":"missing{i:03}/D","startpoint":null,"net":null,"hold_slack_ps":-22,"setup_slack_ps":123,"target_hold_slack_ps":0,"reason":"unknown_pin","message":"no connection of a regular net has this spelling"}}"#))
        .collect::<Vec<_>>()
        .join(",");
    assert_eq!(
        report.to_json(),
        [
            r#"{"schema":"ariadne-pnr/hold-repair/1","design":"pipeline","hold_margin_ps":0,"setup_margin_ps":0,"max_cells_per_endpoint":4,"#,
            r#""evidence":{"endpoints":259,"failing":259,"omitted":7},"#,
            r#""edits":{"total":0,"returned":0,"omitted":0,"items":[]},"#,
            r#""endpoints":{"total":0,"returned":0,"omitted":0,"items":[]},"#,
            r#""skipped":{"total":259,"returned":256,"omitted":3,"items":["#,
            &items,
            r#"]},"unusable_cells":[],"legalization":null}"#,
        ].concat()
    );
}

/// The reason each endpoint is skipped for, in the order of the report.
fn reasons(result: &HoldRepaired) -> Vec<(&str, SkipReason)> {
    let skipped = &result.report.skipped.kept;
    skipped
        .iter()
        .map(|entry| (entry.timing.endpoint.as_str(), entry.reason))
        .collect()
}

#[test]
fn the_chain_of_least_width_that_bears_the_setup_margin_is_used() {
    let design = pipeline();
    let both = vec![delay("RDLY_4", 300.0, 330.0), delay("RDLY_1", 60.0, 100.0)];
    let mut options = options_of(both);
    options.hold_margin_ps = 20.0;
    let chosen = |slack: f64, options: &HoldOptions| {
        let result = repaired(&design, &evidence(&[("ff1/D", slack)]), options);
        let edited = result.report.edited.kept.first()?.clone();
        assert_eq!(result.report.edits.total(), edited.cells);
        Some((edited.cell, edited.cells))
    };
    let one = |n| Some(("RDLY_1".to_owned(), n));
    // At the margin there is nothing to repair; below it, one cell.
    assert_eq!(chosen(20.0, &options), None);
    assert_eq!(chosen(19.0, &options), one(1));
    // 1.2 microns a cell: two are narrower than one RDLY_4, three are not.
    assert_eq!(chosen(-100.0, &options), one(2));
    assert_eq!(chosen(-101.0, &options), Some(("RDLY_4".to_owned(), 1)));
    // 1000 ps of slack bear three RDLY_1 with a margin of 700 ps and not one
    // RDLY_4, and with 701 ps neither.
    options.setup_margin_ps = 700.0;
    assert_eq!(chosen(-101.0, &options), one(3));
    options.setup_margin_ps = 701.0;
    assert_eq!(chosen(-101.0, &options), None);

    // A chain runs from the net to the endpoint.
    options.setup_margin_ps = 700.0;
    let result = repaired(&design, &evidence(&[("ff1/D", -101.0)]), &options);
    let net = |name: &str| {
        let nets = &result.design.nets;
        nets.iter()
            .find(|net| net.name == name)
            .unwrap()
            .connections
            .clone()
    };
    assert_eq!(net("d1"), [comp("u1", "ZN"), comp("d1_hold1", "A")]);
    assert_eq!(
        net("d1_hold1_out"),
        [comp("d1_hold1", "Z"), comp("d1_hold2", "A")]
    );
    assert_eq!(
        net("d1_hold2_out"),
        [comp("d1_hold2", "Z"), comp("d1_hold3", "A")]
    );
    assert_eq!(
        net("d1_hold3_out"),
        [comp("d1_hold3", "Z"), comp("ff1", "D")]
    );
}

#[test]
fn a_cell_that_is_no_delay_buffer_and_a_chain_that_is_too_short_are_reported() {
    let design = pipeline();
    let timing = evidence(&[("ff1/D", -500.0)]);
    let cells = vec![
        delay("RDLY_X", 900.0, 900.0),
        delay("MISSING", 900.0, 900.0),
        delay("RDLY_1", 60.0, 100.0),
    ];
    let result = repaired(&design, &timing, &options_of(cells));
    assert_eq!(reasons(&result), [("ff1/D", SkipReason::NoDelayCell)]);
    assert_eq!(result.design, design);
    let unusable: Vec<&str> = result
        .report
        .unusable_cells
        .iter()
        .map(|(cell, _)| cell.as_str())
        .collect();
    assert_eq!(unusable, ["RDLY_X", "MISSING"]);
}

#[test]
fn a_net_the_pass_may_not_edit_is_left_alone() {
    let options = options_of(vec![delay("RDLY_1", 60.0, 100.0)]);
    let skips = |change: &dyn Fn(&mut Design), endpoint: &str, reason: SkipReason| {
        let mut design = pipeline();
        change(&mut design);
        let result = repaired(&design, &evidence(&[(endpoint, -1.0)]), &options);
        assert_eq!(reasons(&result), [(endpoint, reason)]);
        assert_eq!(result.design, design, "{reason:?}");
    };
    let same = |_: &mut Design| {};
    skips(&same, "ff9/D", SkipReason::UnknownPin);
    skips(&same, "ff1/Q", SkipReason::NotALoad);
    skips(&same, "ff1/CK", SkipReason::ClockNet);
    skips(
        &|design| design.nets[1].purpose = Some(Use::Analog),
        "ff1/D",
        SkipReason::NonDigitalNet,
    );
    skips(
        &|design| design.special_nets.push(net("d1", vec![])),
        "ff1/D",
        SkipReason::SpecialNet,
    );
    skips(
        &|design| design.nets[1].connections.push(comp("*", "EN")),
        "ff1/D",
        SkipReason::WildcardConnection,
    );
    skips(
        &|design| design.nets[1].connections.push(comp("u9", "A")),
        "ff1/D",
        SkipReason::UnresolvedNet,
    );
    skips(
        &|design| design.nets[1].connections.push(comp("u2", "ZN")),
        "ff1/D",
        SkipReason::NoSingleDriver,
    );
    skips(
        &|design| design.nets[1].connections.push(comp("ff1", "D")),
        "ff1/D",
        SkipReason::AmbiguousPin,
    );
    let routed = |design: &mut Design| {
        design.nets[1].routes.push(Route {
            status: def::RouteStatus::Routed,
            segments: vec![],
        });
    };
    skips(&routed, "ff1/D", SkipReason::RoutedNet);
}

#[test]
fn a_port_endpoint_follows_its_new_net() {
    let options = options_of(vec![delay("RDLY_1", 60.0, 100.0)]);
    let result = repaired(&pipeline(), &evidence(&[("q2", -1.0)]), &options);
    let port = result
        .design
        .pins
        .iter()
        .find(|pin| pin.name == "q2")
        .unwrap();
    assert_eq!(port.net, "q2_hold1_out");
    let last = result.design.nets.last().unwrap();
    assert_eq!(last.connections, [comp("q2_hold1", "Z"), pin("q2")]);
    // The file still binds the port to one net.
    let read = def::validate(&text_of(&result.design), &technology()).unwrap();
    assert_eq!(read.nets, result.design.nets);
}

#[test]
fn a_chain_without_free_sites_is_skipped_and_the_others_are_placed() {
    // Two rows of 200 sites. The fillers leave one gap of six sites, the
    // width of one delay cell, beside the cells of the pipeline.
    let mut design = pipeline();
    let mut free = vec![vec![true; SITES as usize]; 2];
    for component in &design.components {
        let (x, y) = location(component);
        let width = CELLS
            .iter()
            .find(|cell| cell.0 == component.model)
            .unwrap()
            .1;
        let first = (x / SITE) as usize;
        free[(y / ROW) as usize][first..first + (width * 5.0).round() as usize].fill(false);
    }
    free[1][150..156].fill(false);
    for (row, sites) in free.iter().enumerate() {
        let mut at = 0;
        while at < sites.len() {
            if sites[at..].len() >= 5 && sites[at..at + 5].iter().all(|free| *free) {
                let name = format!("fill_{row}_{at}");
                let place = (at as i64 * SITE, row as i64 * ROW);
                design.components.push(cell(&name, "RHALF_1", place));
                at += 5;
            } else {
                at += 1;
            }
        }
    }
    let options = options_of(vec![delay("RDLY_1", 60.0, 100.0)]);
    let timing = evidence(&[("ff1/D", -10.0), ("ff2/D", -30.0), ("ff3/D", -20.0)]);
    let result = repaired(&design, &timing, &options);
    // The worst slack has the gap.
    assert_eq!(result.report.edited.kept.len(), 1);
    assert_eq!(result.report.edited.kept[0].timing.endpoint, "ff2/D");
    assert_eq!(
        reasons(&result),
        [
            ("ff3/D", SkipReason::NoLegalSites),
            ("ff1/D", SkipReason::NoLegalSites)
        ]
    );
    let added = result.design.components.last().unwrap();
    let at = location(added);
    assert_eq!(at, (150 * SITE, ROW));
    assert_eq!(result.design.nets.len(), design.nets.len() + 1);
}

#[test]
fn documents_and_arguments_that_do_not_read_write_nothing() {
    let dir = scratch("refused");
    let design = pipeline();
    let text = text_of(&design);
    let request = request_text(&options_of(vec![delay("RDLY_1", 60.0, 100.0)]));
    let timing = timing_text(&evidence(&[("ff1/D", -1.0)]));
    let refused = |request: &str, timing: &str, message: &str| {
        let output = command(&dir, &text, request, timing);
        let error = String::from_utf8_lossy(&output.stderr).into_owned();
        assert_eq!(output.status.code(), Some(1), "{message}: {error}");
        assert!(error.contains(message), "{message}: {error}");
        assert!(!dir.join("out.def").exists() && !dir.join("out.json").exists());
    };
    for (from, to, message) in [
        (
            "repair-request/1",
            "repair-request/2",
            "the schema of the hold request",
        ),
        (
            r#""hold_margin_ps":0"#,
            r#""hold_margin_ps":-1"#,
            "option hold_margin_ps",
        ),
        (
            r#""setup_margin_ps":0"#,
            r#""setup_margin_ps":"0""#,
            "setup_margin_ps must be",
        ),
        (
            r#"endpoint":4"#,
            r#"endpoint":0"#,
            "option max_cells_per_endpoint",
        ),
        (
            r#"endpoint":4"#,
            r#"endpoint":1.5"#,
            "must be a whole number",
        ),
        (
            r#""max_delay_ps":100"#,
            r#""max_delay_ps":10"#,
            "option delay_cells",
        ),
        (r#""cell":"#, r#""pin":"Z","cell":"#, "unknown key pin"),
    ] {
        assert!(request.contains(from), "{from}");
        refused(&request.replacen(from, to, 1), &timing, message);
    }
    for (from, to, message) in [
        (
            "pipeline",
            "other",
            "the hold timing is of design other, not pipeline",
        ),
        (
            r#""hold_slack_ps":-1"#,
            r#""hold_slack_ps":null"#,
            "hold_slack_ps must be",
        ),
        (r#""endpoints_omitted":0,"#, "", "endpoints_omitted must be"),
    ] {
        assert!(timing.contains(from), "{from}");
        refused(&request, &timing.replacen(from, to, 1), message);
    }
    let entry = &timing[timing.find("[{").unwrap() + 1..timing.len() - 2];
    let twice = timing.replacen(entry, &format!("{entry},{entry}"), 1);
    refused(&request, &twice, "option endpoints");

    for (arguments, message) in [
        (
            &["--hold-request", "request.json"][..],
            "--hold-timing is required",
        ),
        (
            &["--hold-timing", "timing.json"][..],
            "--hold-request is required",
        ),
        (
            &[
                "--hold-request",
                "r",
                "--hold-timing",
                "t",
                "--guidance",
                "g",
            ][..],
            "hold repair takes no --request and no --guidance",
        ),
        (&[][..], "--request is required"),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_ariadne-repair"))
            .current_dir(&dir)
            .args([
                "--lef",
                "cells.lef",
                "--def",
                "in.def",
                "--def-out",
                "out.def",
            ])
            .args(arguments)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2));
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(error.contains(message), "{message}: {error}");
    }
}

#[test]
fn an_illegal_input_is_refused() {
    let mut design = pipeline();
    design.components[0] = cell("u1", "RINV_1", (6000, 0));
    let options = options_of(vec![delay("RDLY_1", 60.0, 100.0)]);
    let result = repair_hold(&design, &technology(), &evidence(&[]), &options);
    assert!(matches!(result, Err(RepairError::Verify(_))), "{result:?}");
}
