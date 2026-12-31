//! The opt-in clock transition limit of `cts::buffer::insert` on the cell
//! library of `cts/common.rs`. Every transition asserted is summed here from
//! the nodes of the trees by the documented estimate, independently of the
//! module. No external tool runs.
mod builders;
#[path = "cts/common.rs"]
mod common;

use ariadne_pnr::cts::buffer::{insert, BufferError, Buffered, Kind, Request, Tree, SKEW_BOUND};
use ariadne_pnr::cts::request::RequestError;
use ariadne_pnr::cts::Wire;
use ariadne_pnr::def::Design;
use ariadne_pnr::legalize;
use ariadne_pnr::repair::SlewDriver;
use common::*;

fn model(intrinsic_slew_ps: f64, slew_ps_per_ff: f64) -> Option<SlewDriver> {
    Some(SlewDriver {
        intrinsic_slew_ps,
        slew_ps_per_ff,
    })
}

fn close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= 1e-9 * expected.abs().max(1.0),
        "{actual} != {expected}"
    );
}

/// `(node, transition in ps)` of every sink and buffer input of `tree` that a
/// modeled driver drives.
fn pins(tree: &Tree, request: &Request) -> Vec<(usize, f64)> {
    let (r, c) = (request.wire.resistance, request.wire.capacitance);
    let count = tree.nodes.len();
    // What each node adds to its stage, and each driver's stage load.
    let mut seen = vec![0.0; count];
    let mut load = vec![0.0; count];
    for index in (0..count).rev() {
        let node = &tree.nodes[index];
        seen[index] = match node.kind {
            Kind::Sink { sink: _ } => request.pin_capacitance_ff.values().next().copied().unwrap(),
            Kind::Buffer { cell } => request.buffers[cell].input_capacitance_ff,
            Kind::Source | Kind::Junction => load[index],
        };
        if let Some(parent) = node.parent {
            load[parent] += seen[index] + c * node.edge_length;
        }
    }
    let mut found = Vec::new();
    for (index, node) in tree.nodes.iter().enumerate() {
        if !matches!(node.kind, Kind::Sink { .. } | Kind::Buffer { .. }) {
            continue;
        }
        // Back to the driver, adding Elmore's delay of each edge.
        let (mut at, mut delay_fs) = (index, 0.0);
        let driver = loop {
            let edge = tree.nodes[at].edge_length;
            delay_fs += r * edge * (c * edge / 2.0 + seen[at]);
            at = tree.nodes[at].parent.unwrap();
            if matches!(tree.nodes[at].kind, Kind::Source | Kind::Buffer { .. }) {
                break at;
            }
        };
        let drive = match tree.nodes[driver].kind {
            Kind::Buffer { cell } => request.buffers[cell].slew,
            _ => request.source_slew,
        };
        if let Some(drive) = drive {
            let output = drive.intrinsic_slew_ps + drive.slew_ps_per_ff * load[driver];
            found.push((index, output.hypot(9f64.ln() * delay_fs / 1000.0)));
        }
    }
    found
}

fn worst(tree: &Tree, request: &Request) -> Option<f64> {
    pins(tree, request)
        .into_iter()
        .map(|(_, value)| value)
        .reduce(f64::max)
}

fn buffers(tree: &Tree) -> usize {
    tree.nodes
        .iter()
        .filter(|node| matches!(node.kind, Kind::Buffer { .. }))
        .count()
}

/// The buffers above each sink.
fn depths(tree: &Tree) -> Vec<usize> {
    let mut depth = vec![0; tree.nodes.len()];
    let mut found = Vec::new();
    for (index, node) in tree.nodes.iter().enumerate() {
        if let Some(parent) = node.parent {
            depth[index] =
                depth[parent] + usize::from(matches!(tree.nodes[parent].kind, Kind::Buffer { .. }));
        }
        if matches!(node.kind, Kind::Sink { .. }) {
            found.push(depth[index]);
        }
    }
    found
}

/// Builds under an active limit and checks everything a success promises.
fn build(design: &Design, request: &Request) -> Buffered {
    let library = library();
    let buffered = insert(design, &library, request).unwrap();
    let limit = request.max_transition_ps.unwrap();
    let summary = buffered.report.summary.transition.unwrap();
    assert_eq!(summary.limit_ps, limit);
    assert_eq!(summary.source_modeled, request.source_slew.is_some());
    for (tree, reported) in buffered.trees.iter().zip(summary.worst_ps) {
        match worst(tree, request) {
            Some(expected) => close(reported.unwrap(), expected),
            None => assert_eq!(reported, None),
        }
    }
    let rebalanced = &buffered.trees[2];
    for (node, value) in pins(rebalanced, request) {
        assert!(value <= limit, "node {node}: {value} over {limit}");
    }
    for (index, node) in rebalanced.nodes.iter().enumerate() {
        if let Kind::Buffer { cell } = node.kind {
            assert!(rebalanced.load[index] <= request.buffers[cell].max_load_ff);
        }
    }
    assert!(rebalanced.skew <= SKEW_BOUND * rebalanced.latency);
    assert!(legalize::verify(&buffered.design, &library)
        .unwrap()
        .is_legal());
    let again = insert(design, &library, request).unwrap();
    assert_eq!(buffered.design, again.design);
    assert_eq!(buffered.report.to_json(), again.report.to_json());
    buffered
}

/// A source at the left of one row and sinks at `xs` along it.
fn row(xs: &[i64]) -> Design {
    let mut components = vec![cell("u_clk", "CtsDrv", (1000, 0))];
    let mut clk = vec![comp("u_clk", "CK")];
    for (index, &x) in xs.iter().enumerate() {
        components.push(cell(&format!("s{index}"), "CtsFF", (x, 0)));
        clk.push(comp(&format!("s{index}"), "CK"));
    }
    design("row", 4, components, vec![], vec![net("clk", clk)])
}

/// A request over one cell whose load limit no tree here reaches.
fn loose(wire: Wire, sink: f64, limit: f64) -> Request {
    let mut cell = buffer(1000.0, 1.0, 1.0, 10.0);
    cell.slew = model(1.0, 0.1);
    let mut request = request("clk", wire, vec![cell], sink);
    request.max_transition_ps = Some(limit);
    request.source_slew = model(1.0, 0.1);
    request
}

const WIRE: Wire = Wire {
    resistance: 1.0,
    capacitance: 2e-4,
};

/// Four sinks on a line: 20 fF of pins, far below the cell's limit.
fn four(limit: f64) -> (Design, Request) {
    (row(&[5000, 9000, 17000, 21000]), loose(WIRE, 5.0, limit))
}

/// Eight sinks over a 146.5 by 146 micron die on met3-like wire, one buffer
/// whose delay dwarfs the wire's, so that only a level-by-level plan balances.
fn scattered(limit: f64) -> (Design, Request) {
    let at = [
        (67000, 24000),
        (82000, 98000),
        (67000, 138000),
        (25000, 132000),
        (55000, 12000),
        (110500, 44000),
        (8500, 22000),
        (40000, 86000),
    ];
    let mut components = vec![cell("u_clk", "CtsDrv", (0, 0))];
    let mut clk = vec![comp("u_clk", "CK")];
    for (index, &at) in at.iter().enumerate() {
        components.push(cell(&format!("s{index}"), "CtsFF", at));
        clk.push(comp(&format!("s{index}"), "CK"));
    }
    let design = sized(
        "scattered",
        73,
        293,
        components,
        vec![],
        vec![net("clk", clk)],
    );
    let wire = Wire {
        resistance: 1.66281e-4,
        capacitance: 2.14962e-4,
    };
    let mut cell = buffer(1000.0, 2.228, 2340.21, 135006.0);
    cell.slew = model(10.0, 1.5);
    let mut request = request("clk", wire, vec![cell], 1.877);
    request.max_transition_ps = Some(limit);
    request.source_slew = model(10.0, 1.0);
    (design, request)
}

#[test]
fn a_single_rc_path_matches_the_hand_calculation() {
    // The source's pin is at x = 1750 and the sink's at 5250: 3500 DBU of
    // wire, 0.7 fF, before a 5 fF pin.
    let design = row(&[5000]);
    let mut request = loose(WIRE, 5.0, 100.0);
    request.source_slew = model(2.0, 0.5);
    let buffered = build(&design, &request);
    let elmore_ps = 3500.0 * (0.7 / 2.0 + 5.0) / 1000.0;
    let expected = (2.0f64 + 0.5 * 5.7).hypot(9f64.ln() * elmore_ps);
    assert_eq!(buffered.report.summary.buffers, 0);
    for found in buffered.report.summary.transition.unwrap().worst_ps {
        close(found.unwrap(), expected);
    }
}

#[test]
fn a_load_under_the_capacitance_limit_is_buffered_for_its_transition() {
    let (design, mut request) = four(100.0);
    request.max_transition_ps = None;
    let without = insert(&design, &library(), &request).unwrap();
    assert_eq!(without.report.summary.buffers, 0);
    assert_eq!(without.report.summary.transition, None);
    assert!(!without.report.to_json().contains("transition"));
    assert!(worst(&without.trees[2], &request).unwrap() > 100.0);

    request.max_transition_ps = Some(100.0);
    let buffered = build(&design, &request);
    assert!(buffered.report.summary.buffers > 0);
    // Planned bottom-up: no buffer has a level's junction on its output.
    let tree = &buffered.trees[2];
    assert!((0..tree.nodes.len() - 1).any(|index| {
        matches!(tree.nodes[index].kind, Kind::Buffer { .. })
            && tree.nodes[index + 1].kind != Kind::Junction
    }));
}

#[test]
fn placement_that_slows_a_pin_is_planned_again() {
    let (design, request) = four(100.0);
    let first = build(&design, &request);
    let [designed, _, rebalanced] = first.report.summary.transition.unwrap().worst_ps;
    // The plan holds 96 ps as designed, and placement takes it over.
    assert!(designed.unwrap() <= 96.0 && rebalanced.unwrap() > 96.0);

    let (design, request) = four(96.0);
    let second = build(&design, &request);
    assert_ne!(first.trees[0], second.trees[0]);
}

#[test]
fn the_sources_wire_to_a_child_buffer_is_judged() {
    // Two sinks far from the source: driven directly they are too slow, and
    // behind a buffer the slowest pin is that buffer's input.
    let design = row(&[30000, 32000]);
    let request = loose(WIRE, 5.0, 400.0);
    let buffered = build(&design, &request);
    let tree = &buffered.trees[2];
    let (node, value) = pins(tree, &request)
        .into_iter()
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap();
    assert!(matches!(tree.nodes[node].kind, Kind::Buffer { .. }));
    // The wire, not the source's output transition, makes most of it.
    assert!(value > 200.0, "{value}");
}

#[test]
fn a_tighter_limit_adds_levels() {
    let (design, request) = scattered(100.0);
    let shallow = build(&design, &request);
    let (design, mut request) = scattered(40.0);
    let deep = build(&design, &request);
    assert!(buffers(&deep.trees[2]) > buffers(&shallow.trees[2]));
    // A level-by-level plan: every sink behind the same number of buffers,
    // and a junction for the load wire on each buffer's output.
    for buffered in [&shallow, &deep] {
        let tree = &buffered.trees[2];
        let found = depths(tree);
        assert!(found.iter().all(|&depth| depth == found[0] && depth > 0));
        for (index, node) in tree.nodes.iter().enumerate() {
            if matches!(node.kind, Kind::Buffer { .. }) {
                assert_eq!(tree.nodes[index + 1].kind, Kind::Junction);
            }
        }
    }
    assert!(depths(&deep.trees[2])[0] > depths(&shallow.trees[2])[0]);

    for loose_limit in [1e65, 1e200] {
        request.buffers[0].max_load_ff = loose_limit;
        let relaxed = build(&design, &request);
        assert_eq!(relaxed.design, deep.design, "{loose_limit} fF");
        assert_eq!(relaxed.trees, deep.trees, "{loose_limit} fF");
    }
}

#[test]
fn without_a_source_model_the_root_stage_is_reported_unmodeled() {
    let (design, mut request) = scattered(100.0);
    request.source_slew = None;
    let buffered = build(&design, &request);
    let summary = buffered.report.summary.transition.unwrap();
    assert!(buffered.report.summary.buffers > 0);
    assert!(summary.unmodeled_pins > 0);
    assert!(buffered
        .report
        .to_json()
        .contains("\"root_stage\":\"unmodeled\""));

    // No buffer is needed, so no receiving pin is modeled at all.
    let design = row(&[5000]);
    let mut request = loose(WIRE, 5.0, 1000.0);
    request.source_slew = None;
    let buffered = build(&design, &request);
    let summary = buffered.report.summary.transition.unwrap();
    assert_eq!(summary.worst_ps, [None; 3]);
    assert_eq!(summary.unmodeled_pins, 1);
}

#[test]
fn a_placed_tree_that_stays_over_the_limit_is_a_typed_error() {
    let (design, request) = scattered(39.8);
    let input = design.clone();
    match insert(&design, &library(), &request) {
        Err(BufferError::TransitionExceeded {
            transition_ps,
            limit_ps,
            ..
        }) => assert!(transition_ps > limit_ps && limit_ps == 39.8),
        other => panic!("{other:?}"),
    }
    assert_eq!(design, input);
}

#[test]
fn a_stage_no_cell_can_drive_in_time_is_a_typed_error() {
    // 20 fF of sinks over an 8 fF limit need buffers, and every buffer's
    // intrinsic transition is over the limit.
    let design = row(&[5000, 9000, 17000, 21000]);
    let mut request = loose(WIRE, 5.0, 50.0);
    request.buffers[0].max_load_ff = 8.0;
    request.buffers[0].slew = model(60.0, 0.1);
    request.source_slew = None;
    let input = design.clone();
    assert_eq!(
        insert(&design, &library(), &request),
        Err(BufferError::TransitionUnreachable { limit_ps: 50.0 })
    );
    assert_eq!(design, input);
}

#[test]
fn only_a_cell_with_a_model_is_inserted_under_a_limit() {
    let (design, mut request) = four(100.0);
    let mut unmodeled = strong_buffer(2000.0, 1.0, 1.0, 10.0);
    unmodeled.slew = None;
    request.buffers.insert(0, unmodeled);
    let buffered = build(&design, &request);
    assert!(buffered
        .report
        .buffers
        .kept
        .iter()
        .all(|buffer| buffer.cell == "CtsBuf"));

    for cell in &mut request.buffers {
        cell.slew = None;
    }
    assert_eq!(
        insert(&design, &library(), &request),
        Err(BufferError::TransitionModelMissing)
    );
}

#[test]
fn the_worst_covers_the_pins_a_truncated_report_omits() {
    let at: Vec<(i64, i64)> = (1..=300)
        .map(|i: i64| {
            let site = i * 15485863 % (72 * 280);
            (500 * (8 + site % 280), 2000 * (site / 280))
        })
        .collect();
    let mut components = vec![cell("u_clk", "CtsDrv", (0, 0))];
    let mut clk = vec![comp("u_clk", "CK")];
    for (index, &at) in at.iter().enumerate() {
        components.push(cell(&format!("s{index}"), "CtsFF", at));
        clk.push(comp(&format!("s{index}"), "CK"));
    }
    let design = sized("many", 73, 293, components, vec![], vec![net("clk", clk)]);
    let mut request = scattered(100.0).1;
    request.buffers[0].max_load_ff = 100.0;
    let buffered = build(&design, &request);
    assert!(buffered.report.sinks.omitted > 0);
}

#[test]
fn values_out_of_range_are_refused_from_the_library() {
    let (design, request) = four(100.0);
    let library = library();
    let refused = |request: &Request| insert(&design, &library, request).unwrap_err();
    for bad in [0.0, -0.0, -1.0, f64::NAN, f64::INFINITY] {
        let mut changed = request.clone();
        changed.max_transition_ps = Some(bad);
        assert_eq!(
            refused(&changed),
            BufferError::InvalidOption("max_transition_ps")
        );
    }
    for bad in [-0.0, -1.0, f64::NAN, f64::INFINITY] {
        for (field, pair) in [
            ("intrinsic_slew_ps", model(bad, 0.1)),
            ("slew_ps_per_ff", model(1.0, bad)),
        ] {
            // Models are judged with or without a limit.
            for limit in [None, Some(100.0)] {
                let mut changed = request.clone();
                changed.max_transition_ps = limit;
                changed.source_slew = pair;
                assert_eq!(
                    refused(&changed),
                    BufferError::InvalidOption("source_driver")
                );
                changed.source_slew = None;
                changed.buffers[0].slew = pair;
                assert_eq!(
                    refused(&changed),
                    BufferError::InvalidBuffer {
                        cell: "CtsBuf".to_owned(),
                        field
                    }
                );
            }
        }
    }
}

/// A request document with `top` among its keys and `cell` among the
/// buffer's.
fn document(top: &str, cell: &str) -> String {
    format!(
        r#"{{"schema":"ariadne-pnr/cts-request/1","net":"clk",
        "wire":{{"resistance_ohm_per_dbu":1.0,"capacitance_ff_per_dbu":0.0001}},
        "buffers":[{{"cell":"CtsBuf","input":"A","output":"Z",
        "input_capacitance_ff":1.0,"drive_resistance_ohm":1.0,
        "intrinsic_delay_fs":10.0,"max_load_ff":6.0{cell}}}]{top}}}"#
    )
}

#[test]
fn the_document_reads_the_limit_and_the_models() {
    let read = Request::parse_json(&document(
        r#","max_transition_ps":100,
        "source_driver":{"intrinsic_slew_ps":2.0,"slew_ps_per_ff":0}"#,
        r#","intrinsic_slew_ps":3.0,"slew_ps_per_ff":0.5"#,
    ))
    .unwrap();
    assert_eq!(read.max_transition_ps, Some(100.0));
    assert_eq!(read.source_slew, model(2.0, 0.0));
    assert_eq!(read.buffers[0].slew, model(3.0, 0.5));

    let absent = Request::parse_json(&document("", "")).unwrap();
    for (top, cell) in [
        (r#","max_transition_ps":null,"source_driver":null"#, ""),
        (
            r#","source_driver":{"intrinsic_slew_ps":null,"slew_ps_per_ff":null}"#,
            r#","intrinsic_slew_ps":null,"slew_ps_per_ff":null"#,
        ),
        (r#","source_driver":{}"#, ""),
    ] {
        assert_eq!(Request::parse_json(&document(top, cell)).unwrap(), absent);
    }
}

#[test]
fn the_document_refuses_incomplete_and_signed_values() {
    let refused = |top: &str, cell: &str| {
        let found = Request::parse_json(&document(top, cell));
        assert!(
            matches!(found, Err(RequestError::Format(_))),
            "{top} {cell}: {found:?}"
        );
    };
    for value in ["-1", "-0", "-0.0", "-1e-400", "1e999", "\"1\""] {
        refused(&format!(r#","max_transition_ps":{value}"#), "");
        for (first, second) in [
            ("intrinsic_slew_ps", "slew_ps_per_ff"),
            ("slew_ps_per_ff", "intrinsic_slew_ps"),
        ] {
            let pair = format!(r#""{first}":{value},"{second}":1.0"#);
            refused(&format!(r#","source_driver":{{{pair}}}"#), "");
            refused("", &format!(",{pair}"));
        }
    }
    for half in [
        r#""intrinsic_slew_ps":1.0"#,
        r#""slew_ps_per_ff":1.0"#,
        r#""intrinsic_slew_ps":1.0,"slew_ps_per_ff":null"#,
    ] {
        refused(&format!(r#","source_driver":{{{half}}}"#), "");
        refused("", &format!(",{half}"));
    }
    refused(r#","source_driver":{"other":1}"#, "");
    refused(r#","source_driver":1"#, "");
}
