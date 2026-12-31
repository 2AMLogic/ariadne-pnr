//! Bottom-up clock buffer insertion on the cell library of `cts/common.rs`:
//! hand-checkable four- and sixteen-sink cases whose path delays are summed
//! here independently and balance before legalization, the legalization of
//! the inserted cells and the rebalancing after it, every refusal, the
//! determinism of the DEF and the JSON, and the bound of the report. Every
//! figure the tests assert is computed here by hand from the fixture, never
//! read back from the pass, except where a test says it compares the two.
mod builders;
#[path = "cts/common.rs"]
mod common;

use ariadne_pnr::cts::buffer::{insert, BufferError, Kind, Request, SCHEMA, SKEW_BOUND};
use ariadne_pnr::cts::{CtsError, Wire};
use ariadne_pnr::def::{
    self, Design, NetKind, NonDefaultRule, PinShape, Placement, Route, RoutePoint, RouteSegment,
    RouteStatus, RuleLayer, Taper,
};
use ariadne_pnr::legalize;
use ariadne_pnr::power;
use ariadne_pnr::repair::SlewDriver;
use common::*;
use std::collections::HashMap;

/// Ohms and femtofarads per DBU: a unit wire for the hand cases.
const UNIT: Wire = Wire {
    resistance: 1.0,
    capacitance: 0.0,
};
const THIN: Wire = Wire {
    resistance: 1.0,
    capacitance: 1e-4,
};

fn close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= 1e-9 * expected.abs().max(1.0),
        "{actual} != {expected}"
    );
}

/// The relative skew of a set of arrival times.
fn relative_skew(arrivals: &[f64]) -> f64 {
    let largest = arrivals.iter().copied().fold(0.0, f64::max);
    let smallest = arrivals.iter().copied().fold(largest, f64::min);
    (largest - smallest) / largest.max(f64::MIN_POSITIVE)
}

/// The arrival time of every sink of `tree`, summed independently of the
/// module from its nodes by the documented model: an edge drives its own
/// wire and everything below it down to the buffer inputs, and a buffer adds
/// its intrinsic delay and its drive resistance times the load on its
/// output. `caps` gives the capacitance of each sink in the net's order.
fn arrivals(tree: &ariadne_pnr::cts::buffer::Tree, request: &Request, caps: &[f64]) -> Vec<f64> {
    let (r, c) = (request.wire.resistance, request.wire.capacitance);
    let count = tree.nodes.len();
    let mut seen = vec![0.0; count];
    let mut stage = vec![0.0; count];
    for index in (0..count).rev() {
        let node = &tree.nodes[index];
        seen[index] = match node.kind {
            Kind::Sink { sink } => caps[sink],
            Kind::Buffer { cell } => request.buffers[cell].input_capacitance_ff,
            Kind::Source | Kind::Junction => stage[index],
        };
        if let Some(parent) = node.parent {
            stage[parent] += seen[index] + c * node.edge_length;
        }
    }
    let mut arrival = vec![0.0; count];
    for index in 0..count {
        let node = &tree.nodes[index];
        let mut at = 0.0;
        if let Some(parent) = node.parent {
            at =
                arrival[parent] + r * node.edge_length * (c * node.edge_length / 2.0 + seen[index]);
        }
        if let Kind::Buffer { cell } = node.kind {
            at += request.buffers[cell].intrinsic_delay_fs
                + request.buffers[cell].drive_resistance_ohm * stage[index];
        }
        arrival[index] = at;
    }
    let mut sinks = vec![0.0; caps.len()];
    for (index, node) in tree.nodes.iter().enumerate() {
        if let Kind::Sink { sink } = node.kind {
            sinks[sink] = arrival[index];
        }
    }
    sinks
}

/// The depths of the sinks: the buffers on each path from the source.
fn depths(tree: &ariadne_pnr::cts::buffer::Tree) -> Vec<usize> {
    let mut depth = vec![0; tree.nodes.len()];
    let mut sinks = vec![0; tree.arrivals.len()];
    for (index, node) in tree.nodes.iter().enumerate() {
        if let Some(parent) = node.parent {
            depth[index] = depth[parent] + usize::from(matches!(node.kind, Kind::Buffer { .. }));
        }
        if let Kind::Sink { sink } = node.kind {
            sinks[sink] = depth[index];
        }
    }
    sinks
}

/// The hand case: four sinks of 5 fF on one line, two pairs 4000 DBU apart
/// with 8000 DBU between the pairs, driven by `u_clk` at the left, and one
/// buffer cell of 1 fF input, 1 ohm, 10 fs and an 8 fF limit over a wire
/// without capacitance.
fn hand_case() -> Design {
    let components = vec![
        cell("u_clk", "CtsDrv", (1000, 0)),
        cell("s0", "CtsFF", (5000, 0)),
        cell("s1", "CtsFF", (9000, 0)),
        cell("s2", "CtsFF", (17000, 0)),
        cell("s3", "CtsFF", (21000, 0)),
    ];
    let nets = vec![net(
        "clk",
        vec![
            comp("u_clk", "CK"),
            comp("s0", "CK"),
            comp("s1", "CK"),
            comp("s2", "CK"),
            comp("s3", "CK"),
        ],
    )];
    design("hand", 1, components, vec![], nets)
}

fn hand_request(wire: Wire) -> Request {
    request("clk", wire, vec![buffer(8.0, 1.0, 1.0, 10.0)], 5.0)
}

/// The sixteen-sink case: a 4 by 4 grid of sinks 4000 DBU apart, the four
/// of the last column 3 fF and the others 2 fF, so the branches differ in
/// load; two buffer cells.
fn grid_case() -> (Design, Request, Vec<f64>) {
    let mut components = vec![cell("u_clk", "CtsDrv", (1000, 12000))];
    let mut clk = vec![comp("u_clk", "CK")];
    let mut caps = Vec::new();
    for row in 0..4 {
        for column in 0..4 {
            let index = 4 * row + column;
            let (model, cap) = if column == 3 {
                ("CtsFFL", 3.0)
            } else {
                ("CtsFF", 2.0)
            };
            components.push(cell(
                &format!("s{index}"),
                model,
                (5000 + 4000 * column, 2000 * row),
            ));
            clk.push(comp(&format!("s{index}"), "CK"));
            caps.push(cap);
        }
    }
    let nets = vec![net("clk", clk)];
    let mut pin_capacitance = HashMap::new();
    pin_capacitance.insert(("CtsFF".to_owned(), "CK".to_owned()), 2.0);
    pin_capacitance.insert(("CtsFFL".to_owned(), "CK".to_owned()), 3.0);
    let request = Request {
        net: "clk".to_owned(),
        wire: THIN,
        buffers: vec![
            buffer(6.0, 1.0, 1.0, 10.0),
            strong_buffer(20.0, 2.0, 0.5, 8.0),
        ],
        pin_capacitance_ff: pin_capacitance,
        port_capacitance_ff: HashMap::new(),
        max_transition_ps: None,
        source_slew: None,
    };
    (design("grid", 8, components, vec![], nets), request, caps)
}

/// What every phase of a pass must satisfy: the designed and the rebalanced
/// tree balance within the bound, the arrivals agree with the independent
/// sums, every buffer meets its limit, and the figures agree.
fn verify(buffered: &ariadne_pnr::cts::buffer::Buffered, request: &Request, caps: &[f64]) {
    let report = &buffered.report;
    for (phase, tree) in buffered.trees.iter().enumerate() {
        let found = arrivals(tree, request, caps);
        for (&a, &b) in tree.arrivals.iter().zip(&found) {
            close(a, b);
        }
        let latency = found.iter().copied().fold(0.0, f64::max);
        close(tree.latency, latency);
        close(
            tree.skew,
            latency - found.iter().copied().fold(latency, f64::min),
        );
        let phase_report = match phase {
            0 => report.summary.designed,
            1 => report.summary.legalized,
            _ => report.summary.rebalanced,
        };
        close(phase_report.latency, latency);
        close(phase_report.skew, tree.skew);
        close(phase_report.wirelength, tree.wirelength);
        if phase != 1 {
            assert!(
                relative_skew(&found) <= SKEW_BOUND,
                "phase {phase}: relative skew {} of {found:?}",
                relative_skew(&found)
            );
        }
    }
    for (index, node) in buffered.trees[2].nodes.iter().enumerate() {
        if let Kind::Buffer { cell } = node.kind {
            assert!(
                buffered.trees[2].load[index] <= request.buffers[cell].max_load_ff,
                "buffer {index} loads {} over {}",
                buffered.trees[2].load[index],
                request.buffers[cell].max_load_ff
            );
        }
    }
    let largest = buffered.trees[2]
        .nodes
        .iter()
        .enumerate()
        .filter(|(_, node)| matches!(node.kind, Kind::Buffer { .. }))
        .map(|(index, _)| buffered.trees[2].load[index])
        .fold(f64::NEG_INFINITY, f64::max);
    if report.summary.buffers > 0 {
        let (value, _, _) = report.summary.largest_load.clone().unwrap();
        close(value, largest);
    } else {
        assert!(report.summary.largest_load.is_none());
    }
    assert_eq!(report.summary.sinks, caps.len());
    assert_eq!(
        report.summary.buffers,
        buffered.trees[0]
            .nodes
            .iter()
            .filter(|node| matches!(node.kind, Kind::Buffer { .. }))
            .count()
    );
    assert_eq!(report.summary.stages, report.summary.buffers + 1);
}

#[test]
fn four_sinks_of_unequal_depths_balance_by_hand() {
    let hand = hand_case();
    let request = hand_request(UNIT);
    let buffered = insert(&hand, &library(), &request).unwrap();
    let caps = [5.0; 4];
    let designed = &buffered.trees[0];
    verify(&buffered, &request, &caps);
    // s0 and s2 take a buffer beside the pin: their pairs exceed the limit,
    // and the buffer beside s0 and beside s2 is the heavier side on a tie.
    // The pair of s0 and s1 then exceeds it again, and takes a buffer at
    // its merging point: three buffers, at depths 2, 1, 1 and 0.
    assert_eq!(buffered.report.summary.buffers, 3);
    let depths = depths(designed);
    assert_eq!(depths, [2, 1, 1, 0]);
    // By hand, in fs over the unit wire without capacitance. The buffer
    // beside s0: 10 + 1 * 5 = 15. The pair of s0 and s1 is balanced with
    // wires of 19985 / 6 and 2415 / 6 DBU, delay 20075 / 6 to either; the
    // buffer at its merging point adds 10 + 1 * 6 = 16. The top merge
    // balances 20171 / 6 against 20075 / 6 with wires of 71984 / 7 and
    // 12016 / 7 DBU: 573101 / 42 from the merging point to every sink, and
    // the source wire of 718799 / 42 DBU drives 7 fF.
    for &arrival in &designed.arrivals {
        close(arrival, 573101.0 / 42.0 + 7.0 * 718799.0 / 42.0);
    }
    let buffers: Vec<(f64, f64)> = designed
        .nodes
        .iter()
        .enumerate()
        .filter(|(_, node)| matches!(node.kind, Kind::Buffer { .. }))
        .map(|(index, node)| (node.input.0, buffered.trees[0].load[index]))
        .collect();
    assert_eq!(
        buffers,
        vec![(8580.833333333334, 6.0), (5250.0, 5.0), (17250.0, 5.0)]
    );
    // The buffers beside the pins and the pair's buffer land on sites the
    // sinks hold: the legalizer moves all three, the designed wire is no
    // longer balanced, and the rebalancing balances it again.
    assert!(buffered
        .report
        .buffers
        .kept
        .iter()
        .all(|b| b.displacement > 0.0));
    assert!(buffered.report.summary.legalized.skew > 0.0);
    assert_eq!(buffered.report.buffers.kept[0].cell, "CtsBuf");
}

#[test]
fn sixteen_sinks_of_unequal_loads_balance_with_two_buffer_cells() {
    let (design, request, caps) = grid_case();
    let buffered = insert(&design, &library(), &request).unwrap();
    verify(&buffered, &request, &caps);
    assert!(buffered.report.summary.buffers >= 4);
    let depths = depths(&buffered.trees[0]);
    assert!(
        depths.iter().copied().max() > depths.iter().copied().min(),
        "{depths:?}"
    );
    let cells: Vec<&str> = buffered
        .report
        .buffers
        .kept
        .iter()
        .map(|buffer| buffer.cell.as_str())
        .collect();
    assert!(cells.contains(&"CtsBufStrong"));
    assert_eq!(buffered.report.sinks.total(), 16);
}

/// Three six-site runs. The driver and the two sinks can move within
/// them, while the one-site taps stay fixed.
fn tapped_row() -> Design {
    sized(
        "tapped",
        1,
        20,
        vec![
            cell("u_clk", "CtsDrv", (0, 0)),
            fixed("tap0", "CtsFill", (6 * SITE, 0)),
            cell("s0", "CtsFF", (8 * SITE, 0)),
            fixed("tap1", "CtsFill", (13 * SITE, 0)),
            cell("s1", "CtsFF", (15 * SITE, 0)),
        ],
        vec![],
        vec![net(
            "clk",
            vec![comp("u_clk", "CK"), comp("s0", "CK"), comp("s1", "CK")],
        )],
    )
}

fn library_with_strong_buffer_width(wide_sites: i64) -> ariadne_pnr::lef::Technology {
    let mut technology = library();
    let wide = technology
        .macros
        .iter_mut()
        .find(|m| m.name == "CtsBufStrong")
        .unwrap();
    wide.size = Some((wide_sites * SITE, ROW));
    technology
}

#[test]
fn buffer_selection_respects_the_widest_free_run() {
    let design = tapped_row();
    let narrow = buffer(8.0, 1.0, 1.0, 10.0);
    let wide = strong_buffer(12.0, 2.0, 0.5, 8.0);
    // Only the wide cell can drive the 10 fF merge. With the narrow
    // cell alone CTS buffers a 5 fF sink instead.
    for (wide_sites, candidates, expected) in [
        (7, vec![narrow.clone()], "CtsBuf"),
        (6, vec![wide.clone(), narrow.clone()], "CtsBufStrong"),
        (7, vec![wide, narrow], "CtsBuf"),
    ] {
        let technology = library_with_strong_buffer_width(wide_sites);
        let mut request = request("clk", UNIT, candidates, 5.0);
        let slew = Some(SlewDriver {
            intrinsic_slew_ps: 1.0,
            slew_ps_per_ff: 1.0,
        });
        for cell in &mut request.buffers {
            cell.slew = slew;
        }
        request.source_slew = slew;
        request.max_transition_ps = Some(100.0);
        let buffered = insert(&design, &technology, &request).unwrap_or_else(|e| {
            panic!("expected {expected} with a {wide_sites}-site strong cell: {e}")
        });
        verify(&buffered, &request, &[5.0; 2]);
        let transition = buffered.report.summary.transition.unwrap();
        assert!(transition.worst_ps[2].unwrap() <= 100.0);
        assert_eq!(buffered.report.summary.buffers, 1);
        let inserted = &buffered.report.buffers.kept[0];
        assert_eq!(inserted.cell, expected);
        assert_eq!(request.buffers[inserted.cell_index].cell, expected);
        assert!(buffered
            .design
            .components
            .iter()
            .any(|component| component.name == inserted.component && component.model == expected));
        for tap in design
            .components
            .iter()
            .filter(|c| matches!(c.placement, Placement::Fixed(_)))
        {
            assert!(buffered.design.components.contains(tap));
        }
        assert!(legalize::verify(&buffered.design, &technology)
            .unwrap()
            .is_legal());
    }
}

#[test]
fn an_oversized_buffer_is_an_error_only_when_needed() {
    let design = tapped_row();
    let technology = library_with_strong_buffer_width(7);
    let wide = strong_buffer(8.0, 1.0, 1.0, 10.0);
    let required = request("clk", UNIT, vec![wide.clone()], 5.0);
    assert!(matches!(
        insert(&design, &technology, &required),
        Err(BufferError::Legalize(legalize::LegalizeError::Unassigned { component }))
            if component == "clk_buf1"
    ));

    let direct = request("clk", UNIT, vec![wide], 4.0);
    let buffered = insert(&design, &technology, &direct).unwrap();
    assert_eq!(buffered.report.summary.buffers, 0);
}

#[test]
fn a_sink_no_buffer_can_drive_is_a_named_error_only_when_a_buffer_is_required() {
    let hand = hand_case();
    let mut heavy = hand_request(UNIT);
    heavy
        .pin_capacitance_ff
        .insert(("CtsFF".to_owned(), "CK".to_owned()), 50.0);
    // Four heavy sinks: their pairs exceed every limit and no buffer holds
    // a sink of 50 fF alone.
    assert_eq!(
        insert(&hand, &library(), &heavy),
        Err(BufferError::SinkTooHeavy {
            pin: "s0/CK".to_owned()
        })
    );
    // One heavy sink alone needs no buffer: the source drives it.
    let components = vec![
        cell("u_clk", "CtsDrv", (1000, 0)),
        cell("s0", "CtsFF", (5000, 0)),
    ];
    let nets = vec![net("clk", vec![comp("u_clk", "CK"), comp("s0", "CK")])];
    let one = design("one", 1, components, vec![], nets);
    let mut request = request("clk", UNIT, vec![buffer(8.0, 1.0, 1.0, 10.0)], 50.0);
    request.pin_capacitance_ff.clear();
    request
        .pin_capacitance_ff
        .insert(("CtsFF".to_owned(), "CK".to_owned()), 50.0);
    let buffered = insert(&one, &library(), &request).unwrap();
    assert_eq!(buffered.report.summary.buffers, 0);
    assert_eq!(buffered.report.stages.kept.len(), 1);
    assert_eq!(buffered.report.wire.total(), 1);
    assert_eq!(buffered.design.nets[0].connections, one.nets[0].connections);
}

#[test]
fn a_merge_whose_wire_alone_exceeds_every_limit_is_a_named_error() {
    let components = vec![
        cell("u_clk", "CtsDrv", (1000, 0)),
        cell("s0", "CtsFF", (5000, 0)),
        cell("s1", "CtsFF", (35000, 0)),
    ];
    let nets = vec![net(
        "clk",
        vec![comp("u_clk", "CK"), comp("s0", "CK"), comp("s1", "CK")],
    )];
    let design = design("far", 1, components, vec![], nets);
    // 30000 DBU of wire at 1e-3 fF per DBU is 30 fF, over the 20 fF limit
    // of the only cell, with both sinks buffered.
    let request = request(
        "clk",
        Wire {
            resistance: 1.0,
            capacitance: 1e-3,
        },
        vec![buffer(20.0, 2.0, 1.0, 10.0)],
        15.0,
    );
    assert_eq!(
        insert(&design, &library(), &request),
        Err(BufferError::LoadExceeded { merge: 0 })
    );
}

#[test]
fn every_refusal_is_a_typed_error() {
    let good = hand_case();
    let technology = library();
    let hand = hand_request(UNIT);
    let run = |design: &Design, request: &Request| insert(design, &technology, request);
    let mut request = hand.clone();
    request.net = "nclk".to_owned();
    assert_eq!(
        run(&good, &request),
        Err(BufferError::UnknownNet {
            net: "nclk".to_owned()
        })
    );
    let mut request = hand.clone();
    request.buffers.clear();
    assert_eq!(
        run(&good, &request),
        Err(BufferError::InvalidOption("buffers"))
    );
    let mut request = hand.clone();
    request.wire.resistance = -1.0;
    assert_eq!(
        run(&good, &request),
        Err(BufferError::InvalidOption("wire.resistance"))
    );
    let mut request = hand.clone();
    request.buffers[0].max_load_ff = 0.0;
    assert_eq!(
        run(&good, &request),
        Err(BufferError::InvalidBuffer {
            cell: "CtsBuf".to_owned(),
            field: "max_load_ff"
        })
    );
    let mut request = hand.clone();
    request.buffers[0].cell = "NoBuf".to_owned();
    assert_eq!(
        run(&good, &request),
        Err(BufferError::UnknownCell {
            cell: "NoBuf".to_owned()
        })
    );
    let mut request = hand.clone();
    request.buffers[0].input = "Y".to_owned();
    assert_eq!(
        run(&good, &request),
        Err(BufferError::UnknownPin {
            cell: "CtsBuf".to_owned(),
            pin: "Y".to_owned()
        })
    );
    let mut request = hand.clone();
    request.buffers[0].input = "VPWR".to_owned();
    assert_eq!(
        run(&good, &request),
        Err(BufferError::NotABuffer {
            cell: "CtsBuf".to_owned()
        })
    );
    let mut request = hand.clone();
    request.buffers[0].output = "A".to_owned();
    assert_eq!(
        run(&good, &request),
        Err(BufferError::NotABuffer {
            cell: "CtsBuf".to_owned()
        })
    );
    let mut request = hand.clone();
    request.pin_capacitance_ff.clear();
    assert_eq!(
        run(&good, &request),
        Err(BufferError::UndeclaredCapacitance {
            pin: "s0/CK".to_owned()
        })
    );
    // The net's policies.
    let mut wild = good.clone();
    wild.nets[0].connections.push(wildcard("VPWR"));
    assert_eq!(
        run(&wild, &hand),
        Err(BufferError::WildcardConnection {
            net: "clk".to_owned()
        })
    );
    let mut routed = good.clone();
    routed.nets[0].routes.push(Route {
        status: RouteStatus::Routed,
        segments: vec![RouteSegment {
            layer: "M1".to_owned(),
            width: None,
            taper: None,
            shape: None,
            points: vec![RoutePoint {
                location: (1750, 1000),
                extension: None,
                vias: vec![],
                patches: vec![],
            }],
        }],
    });
    assert_eq!(
        run(&routed, &hand),
        Err(BufferError::RoutedNet {
            net: "clk".to_owned()
        })
    );
    let mut special = good.clone();
    special
        .special_nets
        .push(net("clk", vec![comp("s0", "VPWR")]));
    assert_eq!(
        run(&special, &hand),
        Err(BufferError::SpecialNet {
            net: "clk".to_owned()
        })
    );
    let mut unplaced = good.clone();
    unplaced.components[1].placement = Placement::Unplaced;
    assert_eq!(
        run(&unplaced, &hand),
        Err(BufferError::UnplacedComponent {
            component: "s0".to_owned()
        })
    );
    let mut unknown = good.clone();
    unknown.nets[0].connections.push(comp("nobody", "CK"));
    assert_eq!(
        run(&unknown, &hand),
        Err(BufferError::UnknownConnection {
            pin: "nobody/CK".to_owned()
        })
    );
    let mut nodriver = good.clone();
    nodriver.nets[0].connections.remove(0);
    assert_eq!(
        run(&nodriver, &hand),
        Err(BufferError::NoDriver {
            net: "clk".to_owned()
        })
    );
    let mut two = good.clone();
    two.components.push(cell("u_clk2", "CtsDrv", (2500, 0)));
    two.nets[0].connections.push(comp("u_clk2", "CK"));
    assert_eq!(
        run(&two, &hand),
        Err(BufferError::TwoDrivers {
            net: "clk".to_owned()
        })
    );
    let mut undirected = good.clone();
    undirected.nets[0].connections.push(comp("s0", "VPWR"));
    assert_eq!(
        run(&undirected, &hand),
        Err(BufferError::UndirectedPin {
            pin: "s0/VPWR".to_owned()
        })
    );
    let mut none = good.clone();
    none.nets[0].connections.truncate(1);
    assert_eq!(
        run(&none, &hand),
        Err(BufferError::NoSinks {
            net: "clk".to_owned()
        })
    );
    // A supply pin of the buffer that no wildcard reaches, in a design
    // that connects supply pins by name.
    let mut named = good.clone();
    named.special_nets = vec![net("vdd", vec![comp("u_clk", "VPWR"), comp("s0", "VPWR")])];
    assert_eq!(
        run(&named, &hand),
        Err(BufferError::UnconnectedSupply {
            cell: "CtsBuf".to_owned(),
            pin: "VPWR".to_owned()
        })
    );
    // Without any supply connection in the design, none is modelled.
    let mut none = good.clone();
    none.special_nets.clear();
    assert!(run(&none, &hand).is_ok());
}

#[test]
fn identical_requests_give_identical_def_and_json() {
    let (design, request, caps) = grid_case();
    let first = insert(&design, &library(), &request).unwrap();
    let second = insert(&design, &library(), &request).unwrap();
    assert_eq!(
        def::write(&first.design).unwrap(),
        def::write(&second.design).unwrap()
    );
    assert_eq!(first.report.to_json(), second.report.to_json());
    assert_eq!(first, second);
    assert!(caps.iter().sum::<f64>() > 0.0);
    let json = first.report.to_json();
    for member in [
        "\"schema\":\"ariadne-pnr/cts/1\"",
        "\"phases\":{\"designed\"",
        "\"largest_load_ff\":{\"value_ff\"",
        "\"omitted\":0",
        "\"orientation\":\"N\"",
        &format!("\"schema\":\"{SCHEMA}\""),
    ] {
        assert!(json.contains(member), "{member} not in {json}");
    }
    // The DEF reads back, is legal and keeps the tree connected.
    let text = def::write(&first.design).unwrap();
    let read = def::validate(&text, &library()).unwrap();
    assert_eq!(read, first.design);
    assert!(legalize::verify(&read, &library()).unwrap().is_legal());
    assert_eq!(
        first.design.nets.len(),
        design.nets.len() + first.report.summary.buffers
    );
    assert_eq!(
        first.design.components.len(),
        design.components.len() + first.report.summary.buffers
    );
}

#[test]
fn a_truncated_report_still_summarizes_the_whole_tree() {
    // 600 sinks in 20 rows of 30: more edges, buffers and sinks than a
    // report lists. Stagger the cells so their supply rails start apart.
    let rows: usize = 20;
    let per_row: usize = 30;
    let mut components = vec![cell("u_clk", "CtsDrv", (1000, ROW * (rows / 2) as i64))];
    let mut clk = vec![comp("u_clk", "CK")];
    let mut caps = Vec::new();
    for row in 0..rows {
        for column in 0..per_row {
            let index = per_row * row + column;
            components.push(cell(
                &format!("s{index}"),
                "CtsFF",
                (
                    5000 * column as i64 + 500 + 2500 * (row % 2) as i64,
                    ROW * row as i64,
                ),
            ));
            clk.push(comp(&format!("s{index}"), "CK"));
            caps.push(2.0);
        }
    }
    let nets = vec![net("clk", clk)];
    let design = sized("many", rows, 320, components, vec![], nets);
    let request = request(
        "clk",
        THIN,
        vec![
            buffer(4.0, 1.0, 1.0, 10.0),
            strong_buffer(20.0, 1.0, 1.0, 10.0),
        ],
        2.0,
    );
    let buffered = insert(&design, &library(), &request).unwrap();
    let report = &buffered.report;
    assert!(
        report.summary.buffers > ariadne_pnr::cts::buffer::MAX_ITEMS,
        "{}",
        report.summary.buffers
    );
    assert_eq!(report.sinks.total(), 600);
    assert_eq!(report.sinks.kept.len(), ariadne_pnr::cts::buffer::MAX_ITEMS);
    assert_eq!(
        report.sinks.omitted,
        600 - ariadne_pnr::cts::buffer::MAX_ITEMS
    );
    assert_eq!(
        report.buffers.omitted,
        report.summary.buffers - ariadne_pnr::cts::buffer::MAX_ITEMS
    );
    assert_eq!(
        report.stages.omitted,
        report.summary.stages - ariadne_pnr::cts::buffer::MAX_ITEMS
    );
    assert_eq!(
        report.wire.omitted,
        report.wire.total() - ariadne_pnr::cts::buffer::MAX_ITEMS
    );
    let found = arrivals(&buffered.trees[2], &request, &caps);
    assert!(relative_skew(&found) <= SKEW_BOUND);
    close(
        report.summary.rebalanced.skew,
        found.iter().copied().fold(0.0, f64::max)
            - found.iter().copied().fold(f64::INFINITY, f64::min),
    );
    close(
        report.summary.rebalanced.latency,
        found.iter().copied().fold(0.0, f64::max),
    );
    let json = report.to_json();
    assert!(
        json.contains("\"omitted\":344"),
        "the sink list names its truncation"
    );
    assert!(json.contains(&format!("\"sinks\":{}", 600)));
}

#[test]
fn a_top_level_port_can_drive_the_net_and_be_a_sink() {
    let components = vec![
        cell("s0", "CtsFF", (5000, 0)),
        cell("s1", "CtsFF", (9000, 0)),
    ];
    let mut port = output("clk_out", (13250, 1000));
    port.net = "clk".into();
    let pins = vec![input("clk", (1750, 1000)), port];
    let nets = vec![net(
        "clk",
        vec![
            pin("clk"),
            comp("s0", "CK"),
            comp("s1", "CK"),
            pin("clk_out"),
        ],
    )];
    let design = design("ports", 1, components, pins, nets);
    let mut request = request("clk", UNIT, vec![buffer(8.0, 1.0, 1.0, 10.0)], 5.0);
    request
        .port_capacitance_ff
        .insert("clk_out".to_owned(), 7.0);
    let buffered = insert(&design, &library(), &request).unwrap();
    verify(&buffered, &request, &[5.0, 5.0, 7.0]);
    // The pair of s0 and s1 takes a buffer beside s0 and meets clk_out at
    // a merge of 6 and 7 fF, over the limit: the heavier side without a
    // buffer, the port, takes one beside it, and the port moves to the
    // buffer's net.
    assert_eq!(buffered.report.summary.buffers, 2);
    let buffer = &buffered.report.buffers.kept[1];
    assert_eq!(buffer.input_net, "clk");
    assert_eq!(buffer.net, "clk_buf2_out");
    let port = buffered
        .design
        .pins
        .iter()
        .find(|port| port.name == "clk_out")
        .unwrap();
    assert_eq!(port.net, "clk_buf2_out");
    assert_eq!(
        connections(&buffered.design, "clk"),
        ["clk", "clk_buf1/A", "clk_buf2/A", "s1/CK"]
    );
    assert_eq!(
        connections(&buffered.design, "clk_buf1_out"),
        ["clk_buf1/Z", "s0/CK"]
    );
    assert_eq!(
        connections(&buffered.design, "clk_buf2_out"),
        ["clk_buf2/Z", "clk_out"]
    );
}

/// Every edge of the designed and the rebalanced tree is at least as long as
/// the Manhattan distance between its ends.
#[test]
fn no_edge_is_shorter_than_the_distance_between_its_ends_in_two_dimensions() {
    let components = vec![
        cell("u_clk", "CtsDrv", (1000, 0)),
        cell("s0", "CtsFF", (16000, 2000)),
        cell("s1", "CtsFF", (8000, 4000)),
        cell("s2", "CtsFF", (4000, 2000)),
        cell("s3", "CtsFF", (32000, 6000)),
    ];
    let clk = ["u_clk", "s0", "s1", "s2", "s3"]
        .map(|name| comp(name, "CK"))
        .to_vec();
    let design = design("skewed", 5, components, vec![], vec![net("clk", clk)]);
    let request = request("clk", THIN, vec![buffer(8.0, 1.0, 1.0, 10.0)], 5.0);
    let buffered = insert(&design, &library(), &request).unwrap();
    for tree in [&buffered.trees[0], &buffered.trees[2]] {
        for node in &tree.nodes {
            let Some(parent) = node.parent else { continue };
            let from = tree.nodes[parent].output;
            let least = (node.input.0 - from.0).abs() + (node.input.1 - from.1).abs();
            assert!(
                node.edge_length >= least - 1e-6,
                "{node:?} from {from:?}: {} < {least}",
                node.edge_length
            );
        }
    }
    verify(&buffered, &request, &[5.0; 4]);
}

#[test]
fn legalization_keeps_a_routed_data_pin_on_its_wire() {
    let mut design = hand_case();
    design.pins.push(output("q", (6750, 1800)));
    let mut data = net("q", vec![comp("s0", "Q"), pin("q")]);
    data.routes.push(Route {
        status: RouteStatus::Routed,
        segments: vec![RouteSegment {
            layer: "M1".into(),
            width: None,
            taper: None,
            shape: None,
            points: [(6750, 1000), (6750, 1800)]
                .map(|location| RoutePoint {
                    location,
                    extension: None,
                    vias: vec![],
                    patches: vec![],
                })
                .to_vec(),
        }],
    });
    design.nets.push(data);
    let buffered = insert(&design, &library(), &hand_request(UNIT)).unwrap();
    assert_eq!(at(&buffered.design, "s0"), (5000, 0));
    assert!(matches!(
        buffered
            .design
            .components
            .iter()
            .find(|component| component.name == "s0")
            .unwrap()
            .placement,
        Placement::Placed(_)
    ));
}

#[test]
fn a_placed_stage_over_its_limit_returns_no_design() {
    let components = vec![
        cell("u_clk", "CtsDrv", (1000, 0)),
        cell("s0", "CtsFF", (5000, 0)),
        cell("s1", "CtsFF", (9000, 0)),
    ];
    let clk = ["u_clk", "s0", "s1"].map(|name| comp(name, "CK")).to_vec();
    let design = design("tight", 1, components, vec![], vec![net("clk", clk)]);
    let request = request("clk", THIN, vec![buffer(5.0, 1.0, 1.0, 10.0)], 5.0);
    let found = insert(&design, &library(), &request);
    assert!(
        matches!(
            found,
            Err(BufferError::StageOverload { load_ff, limit_ff, .. }) if load_ff > limit_ff
        ),
        "{found:?}"
    );
}

#[test]
fn a_port_spelled_like_a_component_pin_moves_to_one_net() {
    let components = vec![
        cell("s0", "CtsFF", (5000, 0)),
        cell("s1", "CtsFF", (9000, 0)),
    ];
    let mut port = output("s1/CK", (13250, 1000));
    port.net = "clk".into();
    let pins = vec![input("clk", (1750, 1000)), port];
    let nets = vec![net(
        "clk",
        vec![pin("clk"), comp("s0", "CK"), comp("s1", "CK"), pin("s1/CK")],
    )];
    let design = design("twins", 1, components, pins, nets);
    let mut request = request("clk", UNIT, vec![buffer(8.0, 1.0, 1.0, 10.0)], 5.0);
    request.port_capacitance_ff.insert("s1/CK".to_owned(), 7.0);
    let buffered = insert(&design, &library(), &request).unwrap();
    for terminal in &design.nets[0].connections {
        let stages = buffered
            .design
            .nets
            .iter()
            .filter(|net| net.connections.contains(terminal))
            .count();
        assert_eq!(stages, 1, "{terminal:?}");
    }
}

#[test]
fn clock_stages_cover_all_physical_endpoints_and_reserve_pin_only_net_names() {
    let mut design = hand_case();
    let moved = design.nets[0].connections.pop().unwrap();
    design.nets.push(net("clk", vec![moved, comp("s0", "CK")]));
    design.net_order = vec![
        NetKind::Regular,
        NetKind::Special,
        NetKind::Regular,
        NetKind::Special,
    ];
    let mut clock_port = output("clock_port", (38000, 1000));
    clock_port.net = "clk".into();
    let reserved = input("clk_buf1_out", (1500, 1000));
    design.pins.extend([clock_port, reserved.clone()]);

    let technology = library();
    def::validate(&def::write(&design).unwrap(), &technology).unwrap();
    let mut request = hand_request(UNIT);
    request.port_capacitance_ff.insert("clock_port".into(), 5.0);
    let buffered = insert(&design, &technology, &request).unwrap();
    verify(&buffered, &request, &[5.0; 5]);

    let read = def::validate(&def::write(&buffered.design).unwrap(), &technology).unwrap();
    assert_eq!(read.nets.iter().filter(|net| net.name == "clk").count(), 1);
    assert_eq!(
        read.pins.iter().find(|port| port.name == reserved.name),
        Some(&reserved)
    );
    assert!(!read.nets.iter().any(|net| net.name == reserved.net));
    assert!(buffered.report.summary.buffers > 0);
    for stage in &buffered.report.stages.kept {
        let net = read.nets.iter().find(|net| net.name == stage.net).unwrap();
        let drivers = net
            .connections
            .iter()
            .filter(|connection| {
                let def::Connection::Component { component, pin } = connection else {
                    return false;
                };
                let instance = read
                    .components
                    .iter()
                    .find(|entry| entry.name == *component)
                    .unwrap();
                let cell = technology.macro_by_name(&instance.model).unwrap();
                cell.pins.iter().any(|port| {
                    port.name == *pin && port.direction == ariadne_pnr::lef::PinDirection::Output
                })
            })
            .count();
        assert_eq!(drivers, 1, "{}", stage.net);
    }
    for terminal in design
        .nets
        .iter()
        .flat_map(|net| &net.connections)
        .cloned()
        .chain([pin("clock_port")])
    {
        let stages: Vec<_> = read
            .nets
            .iter()
            .filter(|net| net.connections.contains(&terminal))
            .collect();
        assert_eq!(stages.len(), 1, "{terminal:?}");
        if terminal == pin("clock_port") {
            let port = read
                .pins
                .iter()
                .find(|port| port.name == "clock_port")
                .unwrap();
            assert_eq!(port.net, stages[0].name);
            let sink = buffered
                .report
                .sinks
                .kept
                .iter()
                .find(|sink| sink.pin == port.name)
                .unwrap();
            assert_eq!(sink.net, port.net);
        }
    }

    let mut routed = design;
    routed.nets[1].routes.push(data_wire());
    assert_eq!(
        insert(&routed, &technology, &request),
        Err(BufferError::RoutedNet { net: "clk".into() })
    );
}

#[test]
fn a_clock_net_can_be_declared_entirely_in_pins() {
    let mut clock_out = output("clock_out", (15000, 1000));
    clock_out.net = "clk".into();
    let design = design(
        "ports_only",
        1,
        vec![],
        vec![input("clk", (1750, 1000)), clock_out],
        vec![],
    );
    let mut request = hand_request(UNIT);
    request.port_capacitance_ff.insert("clock_out".into(), 5.0);
    let buffered = insert(&design, &library(), &request).unwrap();
    assert_eq!(buffered.report.sinks.total(), 1);
    assert_eq!(
        buffered.design.nets[0].connections,
        [pin("clk"), pin("clock_out")]
    );
}

fn data_wire() -> Route {
    Route {
        status: RouteStatus::Routed,
        segments: vec![RouteSegment {
            layer: "M1".into(),
            width: None,
            taper: None,
            shape: None,
            points: [(8000, 500), (8000, 1500)]
                .map(|location| RoutePoint {
                    location,
                    extension: None,
                    vias: vec![],
                    patches: vec![],
                })
                .to_vec(),
        }],
    }
}

#[test]
fn placement_checks_effective_wire_width_and_port_metal() {
    let technology = library();
    let request = hand_request(UNIT);
    let mut design = hand_case();
    let mut port = input("data", (8000, 1000));
    let shape = |half_width: i64| PinShape::Rect {
        layer: "M1".into(),
        rule: None,
        corners: [(-half_width, -50), (half_width, 50)],
    };
    port.ports[0].shapes = vec![shape(50)];
    design.pins.push(port);
    let mut data = net("data", vec![pin("data")]);
    data.routes.push(data_wire());
    design.nets.push(data);
    let run = |design: &Design| {
        let design = def::validate(&def::write(design).unwrap(), &technology).unwrap();
        insert(&design, &technology, &request)
    };
    let clear = run(&design).unwrap();
    assert_eq!(at(&clear.design, "clk_buf1"), (8000, 0));

    design.non_default_rules.push(NonDefaultRule {
        name: "wide".into(),
        layers: vec![RuleLayer {
            layer: "M1".into(),
            width: 500,
            diag_width: None,
            spacing: None,
            wire_extension: None,
        }],
        ..Default::default()
    });
    let short = Err(BufferError::RoutingShort {
        component: "clk_buf1".into(),
    });
    design.nets[1].non_default_rule = Some("wide".into());
    assert_eq!(run(&design), short);
    design.nets[1].routes[0].segments[0].taper = Some(Taper::Default);
    run(&design).unwrap();
    design.nets[1].non_default_rule = None;
    design.nets[1].routes[0].segments[0].taper = Some(Taper::Rule("wide".into()));
    assert_eq!(run(&design), short);
    design.nets[1].routes[0].segments[0].taper = None;
    design.pins[0].ports[0].shapes = vec![shape(250)];
    assert_eq!(run(&design), short);

    design.nets[1].routes[0].segments[0].taper = Some(Taper::Rule("missing".into()));
    assert!(matches!(
        insert(&design, &technology, &request),
        Err(BufferError::RoutingUnverified { net, .. }) if net == "data"
    ));
    design.nets.pop();
    assert_eq!(run(&design), short);
}

#[test]
fn a_buffer_cannot_bridge_distinct_supply_domains() {
    let technology = library();
    let request = hand_request(UNIT);
    let mut design = hand_case();
    design.special_nets[0].purpose = Some(def::Use::Power);
    let control = insert(&design, &technology, &request).unwrap();
    assert_eq!(at(&control.design, "clk_buf2"), (4500, 0));
    assert_eq!(at(&control.design, "s0"), (5500, 0));

    let mut other_supply = net("vdda", vec![comp("s0", "VPWR")]);
    other_supply.purpose = Some(def::Use::Power);
    design.special_nets.push(other_supply);
    let design = def::validate(&def::write(&design).unwrap(), &technology).unwrap();
    assert!(
        matches!(insert(&design, &technology, &request), Err(BufferError::NetShort { net, other_net }) if net == "vdd" && other_net == "vdda")
    );
}

fn on_m1(mut pin: def::Pin) -> def::Pin {
    let PinShape::Rect { layer, .. } = &mut pin.ports[0].shapes[0] else {
        unreachable!("the test port is rectangular");
    };
    *layer = "M1".into();
    pin
}

#[test]
fn legalization_cannot_disconnect_a_data_pin_from_its_port() {
    let technology = library();
    let request = hand_request(UNIT);
    let mut design = hand_case();
    design.pins.push(on_m1(output("data", (6750, 1000))));
    let mut remote = on_m1(output("remote", (29000, 1000)));
    remote.net = "data".into();
    design.pins.push(remote);
    // Q already touches data directly in this partly connected net. There
    // is no route record and remote has yet to be wired.
    design.nets.push(net("data", vec![comp("s0", "Q")]));
    let design = def::validate(&def::write(&design).unwrap(), &technology).unwrap();
    assert!(
        matches!(insert(&design, &technology, &request), Err(BufferError::NetOpen { net }) if net == "data")
    );
}

#[test]
fn a_clock_split_cannot_put_touching_fixed_terminals_on_different_nets() {
    let technology = library();
    let request = hand_request(UNIT);
    let mut design = hand_case();
    design.components[1] = fixed("s0", "CtsFF", (5000, 0));
    design.pins.push(input("clk", (5250, 1000)));
    design.nets[0].connections[0] = pin("clk");
    // On M2 the terminals are isolated, and s0 is moved to a new clock net.
    let control = insert(&design, &technology, &request).unwrap();
    assert!(!connections(&control.design, "clk").contains(&"s0/CK".into()));

    design.pins[0] = on_m1(design.pins[0].clone());
    let design = def::validate(&def::write(&design).unwrap(), &technology).unwrap();
    assert!(
        matches!(insert(&design, &technology, &request), Err(BufferError::NetShort { net, other_net }) if net == "clk" && other_net == "clk_buf2_out")
    );
}

#[test]
fn highly_unequal_sink_loads_balance_when_the_source_is_at_the_heavy_sink() {
    let light = 1e-8;
    let heavy = 7.0;
    for (light_x, heavy_x) in [(250, 30250), (30250, 250)] {
        let mut a = output("light", (light_x, 1000));
        let mut b = output("heavy", (heavy_x, 1000));
        a.net = "clk".into();
        b.net = "clk".into();
        let design = design(
            "unequal",
            1,
            vec![],
            vec![input("clk", (heavy_x, 1000)), a, b],
            vec![],
        );
        let mut request = request("clk", UNIT, vec![buffer(10.0, 1.0, 1.0, 10.0)], 0.0);
        request.port_capacitance_ff = [("light".into(), light), ("heavy".into(), heavy)].into();
        let buffered = insert(&design, &library(), &request).unwrap();
        assert_eq!(buffered.report.summary.buffers, 0);
        verify(&buffered, &request, &[light, heavy]);
    }
}

#[test]
fn a_capacitance_free_merge_requires_equal_child_delays_without_wire_capacitance() {
    let mut design = hand_case();
    for sink in &mut design.components[3..] {
        sink.model = "CtsFFL".into();
    }
    let mut request = hand_request(UNIT);
    request.buffers = vec![
        buffer(2.0, 0.0, 1.0, 10.0),
        strong_buffer(20.0, 0.0, 1.0, 10.0),
    ];
    request
        .pin_capacitance_ff
        .insert(("CtsFFL".into(), "CK".into()), 3.0);
    assert!(matches!(
        insert(&design, &library(), &request),
        Err(BufferError::Tree(CtsError::Unbalanceable { .. }))
    ));

    let buffered = insert(&hand_case(), &library(), &request).unwrap();
    verify(&buffered, &request, &[5.0; 4]);
    assert_eq!(buffered.report.summary.buffers, 2);
    assert_eq!(buffered.report.summary.designed.skew, 0.0);
    assert_eq!(buffered.report.summary.rebalanced.skew, 0.0);
}

#[test]
fn a_buffer_master_must_identify_a_usable_cell_and_one_model() {
    let mut request = hand_request(UNIT);
    let valid = request.buffers[0].clone();
    request.buffers[0].cell = "CtsFF".into();
    request.buffers[0].input = "D".into();
    request.buffers[0].output = "Q".into();
    assert_eq!(
        insert(&hand_case(), &library(), &request),
        Err(BufferError::NotABuffer {
            cell: "CtsFF".into()
        })
    );

    request.buffers = vec![valid.clone(), buffer(20.0, 1.0, 1.0, 10.0)];
    assert_eq!(
        insert(&hand_case(), &library(), &request),
        Err(BufferError::ConflictingBufferModel {
            cell: "CtsBuf".into()
        })
    );
    request.buffers[1] = valid;
    insert(&hand_case(), &library(), &request).unwrap();
}

/// The fixture library with the first `from` rectangle of each pair, that of
/// the first cell declaring it, rewritten.
fn redrawn(edits: &[(&str, &str)]) -> ariadne_pnr::lef::Technology {
    let mut technology = ariadne_pnr::lef::parse(TECHNOLOGY).unwrap();
    let mut macros = MACROS.to_owned();
    for (from, to) in edits {
        assert!(macros.contains(from), "{from}");
        macros = macros.replacen(from, to, 1);
    }
    ariadne_pnr::lef::load_cells(&macros, &mut technology).unwrap();
    technology
}

#[test]
fn a_buffer_output_cannot_touch_a_pin_no_net_connects() {
    // `CtsBuf/Z` reaches the right edge and the unused `CtsFF/Q` the left.
    let technology = redrawn(&[
        ("RECT 0.675 0.925 0.825 1.075", "RECT 0.675 0.925 1.0 1.075"),
        ("RECT 1.675 0.925 1.825 1.075", "RECT 0 0.925 0.1 1.075"),
    ]);
    let design = def::validate(&def::write(&hand_case()).unwrap(), &technology).unwrap();
    assert_eq!(
        insert(&design, &technology, &hand_request(UNIT)),
        Err(BufferError::NetShort {
            net: "clk_buf1_out".into(),
            other_net: "s1/Q".into(),
        })
    );
}

fn special_wire(width: i64, from: (i64, i64), to: (i64, i64)) -> Route {
    Route {
        status: RouteStatus::Routed,
        segments: vec![RouteSegment {
            layer: "M2".into(),
            width: Some(width),
            taper: None,
            shape: None,
            points: [from, to]
                .map(|location| RoutePoint {
                    location,
                    extension: None,
                    vias: vec![],
                    patches: vec![],
                })
                .to_vec(),
        }],
    }
}

/// The fixture library with the flip-flop's power pin named `VDD_FF`, so
/// that `( * VPWR )` leaves it out.
fn own_flip_flop_supply() -> ariadne_pnr::lef::Technology {
    let (head, tail) = MACROS.split_once("MACRO CtsFF\n").unwrap();
    let (flip_flop, rest) = tail.split_once("END CtsFF\n").unwrap();
    let flip_flop = flip_flop.replace("VPWR", "VDD_FF");
    let macros = format!("{head}MACRO CtsFF\n{flip_flop}END CtsFF\n{rest}");
    let mut technology = ariadne_pnr::lef::parse(TECHNOLOGY).unwrap();
    ariadne_pnr::lef::load_cells(&macros, &mut technology).unwrap();
    technology
}

#[test]
fn an_unassigned_rail_cannot_bridge_two_supply_domains() {
    let technology = own_flip_flop_supply();
    let mut design = hand_case();
    design.special_nets[0]
        .connections
        .extend(["s1", "s2", "s3"].map(|s| comp(s, "VDD_FF")));
    // Abutting the unassigned rail of `s0` within one domain is how a row is
    // built.
    let control = def::validate(&def::write(&design).unwrap(), &technology).unwrap();
    let control = insert(&control, &technology, &hand_request(UNIT)).unwrap();
    assert_eq!(at(&control.design, "clk_buf2"), (4500, 0));
    assert_eq!(at(&control.design, "s0"), (5500, 0));

    // `vdda` reaches that rail: the buffer would now join it to `vdd`.
    let mut port = input("vdda", (6000, 1925));
    let PinShape::Rect { corners, .. } = &mut port.ports[0].shapes[0] else {
        unreachable!("the test port is rectangular");
    };
    *corners = [(-50, -50), (50, 50)];
    design.pins.push(port);
    let mut other_supply = net("vdda", vec![pin("vdda")]);
    other_supply.purpose = Some(def::Use::Power);
    design.special_nets.push(other_supply);
    let design = def::validate(&def::write(&design).unwrap(), &technology).unwrap();
    assert_eq!(
        insert(&design, &technology, &hand_request(UNIT)),
        Err(BufferError::NetShort {
            net: "vdd".into(),
            other_net: "vdda".into(),
        })
    );
}

#[test]
fn a_new_buffer_must_join_a_connected_supply_grid() {
    let mut components = vec![fixed("u_clk", "CtsDrv", (1000, 0))];
    let mut clk = vec![comp("u_clk", "CK")];
    for (index, x) in [5000, 13000, 25000, 33000].into_iter().enumerate() {
        components.push(fixed(&format!("s{index}"), "CtsFF", (x, 0)));
        clk.push(comp(&format!("s{index}"), "CK"));
    }
    let taps: Vec<i64> = components
        .iter()
        .map(|component| match component.placement {
            Placement::Fixed(at) => at.location.0 + 500,
            _ => unreachable!("every cell is fixed"),
        })
        .collect();
    let mut design = design("grid", 1, components, vec![], vec![net("clk", clk)]);
    design.special_nets[1]
        .routes
        .push(special_wire(150, (0, 75), (40000, 75)));
    let request = request(
        "clk",
        UNIT,
        vec![
            buffer(6.0, 1.0, 1.0, 10.0),
            strong_buffer(20.0, 1.0, 1.0, 10.0),
        ],
        5.0,
    );
    let run = |trunk: i64| {
        let mut design = design.clone();
        let routes = &mut design.special_nets[0].routes;
        routes.push(special_wire(100, (taps[0], trunk), (taps[4], trunk)));
        if trunk != 1925 {
            routes.extend(
                taps.iter()
                    .map(|&x| special_wire(100, (x, trunk), (x, 1925))),
            );
        }
        let design = def::validate(&def::write(&design).unwrap(), &library()).unwrap();
        insert(&design, &library(), &request)
    };
    // A trunk along the rails reaches the buffers wherever they land.
    assert!(run(1925).unwrap().report.summary.buffers > 0);
    assert_eq!(run(1600), Err(BufferError::NetOpen { net: "vdd".into() }));

    // One routed terminal is as much a reference as several: the flip-flops
    // have a supply of their own, and a short wire feeds the driver alone.
    let technology = own_flip_flop_supply();
    let mut own = net("vdd_ff", vec![wildcard("VDD_FF")]);
    own.purpose = Some(def::Use::Power);
    own.routes.push(special_wire(100, (0, 1600), (40000, 1600)));
    own.routes.extend(
        taps[1..]
            .iter()
            .map(|&x| special_wire(100, (x, 1600), (x, 1925))),
    );
    design.special_nets.push(own);
    // Past the driver's pin, or lying exactly on it.
    for wire in [
        special_wire(100, (0, 1925), (1800, 1925)),
        special_wire(150, (1000, 1925), (2000, 1925)),
    ] {
        let mut design = design.clone();
        design.special_nets[0].routes.push(wire);
        let design = def::validate(&def::write(&design).unwrap(), &technology).unwrap();
        assert_eq!(
            insert(&design, &technology, &request),
            Err(BufferError::NetOpen { net: "vdd".into() })
        );
    }
}

/// The fixture library with one more cell.
fn with_cell(cell: &str) -> ariadne_pnr::lef::Technology {
    let mut technology = ariadne_pnr::lef::parse(TECHNOLOGY).unwrap();
    let macros = MACROS.replacen("MACRO CtsFF\n", &format!("{cell}\nMACRO CtsFF\n"), 1);
    ariadne_pnr::lef::load_cells(&macros, &mut technology).unwrap();
    technology
}

#[test]
fn a_supply_carried_by_an_unassigned_rail_cannot_be_cut() {
    // `s0` is a flip-flop with a rail of its own, which no net names.
    let (_, rest) = MACROS.split_once("MACRO CtsFF\n").unwrap();
    let (flip_flop, _) = rest.split_once("END CtsFF\n").unwrap();
    let flip_flop = flip_flop.replacen(
        "  PIN VPWR\n",
        "  PIN RAIL\n    DIRECTION INOUT ;\n    USE POWER ;\n    PORT\n      LAYER M2 ;\n        RECT 0 1.575 2.0 1.725 ;\n    END\n  END RAIL\n  PIN VPWR\n",
        1,
    );
    let technology = with_cell(&format!("MACRO CtsFFR\n{flip_flop}END CtsFFR\n"));
    let mut design = hand_case();
    design.components[1].model = "CtsFFR".into();
    for (supply, y) in [(0, 1925), (1, 75)] {
        design.special_nets[supply]
            .routes
            .push(special_wire(150, (0, y), (40000, y)));
    }
    // Two ports that only the rail of `s0` joins.
    let ports: Vec<_> = [("vdda_left", 5125), ("vdda_right", 6125)]
        .into_iter()
        .map(|(name, x)| {
            let mut port = input(name, (x, 1650));
            port.net = "vdda".into();
            let PinShape::Rect { corners, .. } = &mut port.ports[0].shapes[0] else {
                unreachable!("the test port is rectangular");
            };
            *corners = [(-50, -50), (50, 50)];
            port
        })
        .collect();
    design.pins.extend(ports);
    let mut other_supply = net("vdda", vec![pin("vdda_left"), pin("vdda_right")]);
    other_supply.purpose = Some(def::Use::Power);
    design.special_nets.push(other_supply);
    let design = def::validate(&def::write(&design).unwrap(), &technology).unwrap();
    let mut request = hand_request(UNIT);
    request
        .pin_capacitance_ff
        .insert(("CtsFFR".into(), "CK".into()), 5.0);
    assert_eq!(
        insert(&design, &technology, &request),
        Err(BufferError::NetOpen { net: "vdda".into() })
    );
}

#[test]
fn legalization_cannot_join_two_outputs_that_no_net_connects() {
    // A spare cell whose output is on its left edge, and `CtsFF/Q` reaching
    // the right edge of its cell: legalization moves `s0` against the spare.
    let mut technology = with_cell(
        "MACRO CtsSpare\n  CLASS CORE ;\n  ORIGIN 0 0 ;\n  SIZE 1.0 BY 2.0 ;\n  SITE CtsSite ;\n  PIN Z\n    DIRECTION OUTPUT ;\n    PORT\n      LAYER M1 ;\n        RECT 0 0.925 0.1 1.075 ;\n    END\n  END Z\nEND CtsSpare\n",
    );
    let flip_flop = technology
        .macros
        .iter_mut()
        .find(|macro_| macro_.name == "CtsFF")
        .unwrap();
    let q = flip_flop
        .pins
        .iter_mut()
        .find(|pin| pin.name == "Q")
        .unwrap();
    let ariadne_pnr::lef::Shape::Rect(_, high) = &mut q.ports[0].geometry[0].shapes[0] else {
        unreachable!("the fixture pin is rectangular");
    };
    high.0 = 2000;
    let mut design = hand_case();
    design
        .components
        .push(fixed("spare", "CtsSpare", (7500, 0)));
    let design = def::validate(&def::write(&design).unwrap(), &technology).unwrap();
    assert_eq!(
        insert(&design, &technology, &hand_request(UNIT)),
        Err(BufferError::NetShort {
            net: "s0/Q".into(),
            other_net: "spare/Z".into(),
        })
    );
}

#[test]
fn a_polygon_pin_is_judged_by_its_pieces_not_its_bounding_box() {
    let technology = redrawn(&[(
        "RECT 0.175 0.925 0.325 1.075",
        "POLYGON 0.175 0.925 0.325 0.925 0.325 0.950 0.200 0.950 0.200 1.075 0.175 1.075",
    )]);
    let run = |y: i64| {
        let mut design = hand_case();
        let mut port = on_m1(input("data", (8280, y)));
        let PinShape::Rect { corners, .. } = &mut port.ports[0].shapes[0] else {
            unreachable!("the test port is rectangular");
        };
        *corners = [(-10, -10), (10, 10)];
        design.pins.push(port);
        design.nets.push(net("data", vec![pin("data")]));
        let design = def::validate(&def::write(&design).unwrap(), &technology).unwrap();
        insert(&design, &technology, &hand_request(UNIT))
    };
    // In the empty corner of the L, then on its bottom arm.
    assert_eq!(at(&run(1030).unwrap().design, "clk_buf1"), (8000, 0));
    assert_eq!(
        run(937),
        Err(BufferError::RoutingShort {
            component: "clk_buf1".into()
        })
    );
}

/// Sinks at `at` on a 146.5 by 146 micron die, over met3-like wire and two
/// buffers whose delays are large against it, with limits far below the
/// load of one stage over the die: the values of a SKY130 pair.
fn slow_buffers(at: &[(i64, i64)]) -> (Design, Request) {
    let mut components = vec![cell("u_clk", "CtsDrv", (0, 0))];
    let mut clk = vec![comp("u_clk", "CK")];
    for (index, &at) in at.iter().enumerate() {
        components.push(cell(&format!("s{index}"), "CtsFF", at));
        clk.push(comp(&format!("s{index}"), "CK"));
    }
    let wire = Wire {
        resistance: 1.66281e-4,
        capacitance: 2.14962e-4,
    };
    let buffers = vec![
        buffer(36.906, 2.228, 2340.21, 135006.0),
        strong_buffer(104.741, 7.894, 807.31, 135250.0),
    ];
    let request = request("clk", wire, buffers, 1.877);
    let nets = vec![net("clk", clk)];
    (sized("slow", 73, 293, components, vec![], nets), request)
}

/// [`slow_buffers`] builds: legal, every sink once and behind as many buffers
/// as every other, the skew within the bound and every stage within its
/// limit.
fn slow_buffers_build(at: &[(i64, i64)]) {
    let (design, request) = slow_buffers(at);
    let buffered = insert(&design, &library(), &request).unwrap();
    verify(&buffered, &request, &vec![1.877; at.len()]);
    // One node numbering for the three phases, which the report relies on.
    let kinds = |phase: usize| -> Vec<Kind> {
        buffered.trees[phase].nodes.iter().map(|n| n.kind).collect()
    };
    assert_eq!(kinds(0), kinds(1));
    assert_eq!(kinds(0), kinds(2));
    assert!(legalize::verify(&buffered.design, &library())
        .unwrap()
        .is_legal());
    let found = depths(&buffered.trees[0]);
    assert!(
        found[0] > 0 && found.iter().all(|&d| d == found[0]),
        "{found:?}"
    );
    let reached = buffered.trees[2]
        .nodes
        .iter()
        .filter(|node| matches!(node.kind, Kind::Sink { .. }))
        .count();
    assert_eq!(reached, at.len());
    let again = insert(&design, &library(), &request).unwrap();
    assert_eq!(buffered.design, again.design);
    assert_eq!(buffered.report.to_json(), again.report.to_json());
}

#[test]
fn buffer_delay_large_against_wire_delay_is_balanced_by_equal_depths() {
    slow_buffers_build(&[
        (67000, 24000),
        (82000, 98000),
        (67000, 138000),
        (25000, 132000),
        (55000, 12000),
        (110500, 44000),
        (8500, 22000),
        (40000, 86000),
    ]);
}

#[test]
fn level_uses_a_later_common_delay_across_buffer_cells() {
    let components = vec![
        cell("u_clk", "CtsDrv", (0, 0)),
        cell("s0", "CtsFF", (5000, 0)),
        cell("s1", "CtsFF", (35000, 0)),
        cell("s2", "CtsFFL", (50000, 0)),
        cell("s3", "CtsFFL", (54000, 0)),
    ];
    let clk = components.iter().map(|c| comp(&c.name, "CK")).collect();
    let design = sized(
        "delay_ranges",
        1,
        120,
        components,
        vec![],
        vec![net("clk", clk)],
    );
    let wire = Wire {
        resistance: 0.1,
        capacitance: 0.0005,
    };
    let mut request = request(
        "clk",
        wire,
        vec![
            buffer(20.0, 1.0, 20.0, 20000.0),
            strong_buffer(35.0, 2.0, 100.0, 200000.0),
        ],
        2.0,
    );
    request
        .pin_capacitance_ff
        .insert(("CtsFFL".into(), "CK".into()), 10.0);

    // The heavy pair starts at 204300 fs, in the gap between the light
    // pair's two cells. Both can reach 210525 fs with CtsBufStrong.
    let library = library();
    let buffered = insert(&design, &library, &request).unwrap();
    verify(&buffered, &request, &[2.0, 2.0, 10.0, 10.0]);
    let designed = &buffered.trees[0];
    assert_eq!(depths(designed), [1, 1, 1, 1]);
    let buffers: Vec<_> = designed
        .nodes
        .iter()
        .filter_map(|node| match node.kind {
            Kind::Buffer { cell } => Some(cell),
            _ => None,
        })
        .collect();
    assert_eq!(buffers, [1, 1]);
    assert!(legalize::verify(&buffered.design, &library)
        .unwrap()
        .is_legal());

    // With only 1 fF of spare load, the heavy pair cannot bridge the gap.
    request.buffers[1].max_load_ff = 23.0;
    assert!(matches!(
        insert(&design, &library, &request),
        Err(BufferError::LoadExceeded { merge: 2 })
    ));
}

#[test]
fn many_scattered_sinks_build_within_tight_limits() {
    // A multiplicative scatter over distinct sites, the same every run.
    // At 24 and 32 sinks the slowest buffer of a level is not the same one
    // before and after placement.
    for (count, step) in [
        (24, 3571),
        (32, 15485863),
        (64, 7919),
        (163, 104729),
        (200, 15485863),
    ] {
        let at: Vec<(i64, i64)> = (1..=count)
            .map(|i: i64| {
                let site = i * step % (72 * 280);
                (500 * (8 + site % 280), 2000 * (site / 280))
            })
            .collect();
        slow_buffers_build(&at);
    }
}

/// The `( buffer pin )` entries a pass adds to a supply net, sorted.
fn of_buffers(design: &Design, net: &str) -> Vec<String> {
    let mut found = connections(design, net);
    found.retain(|connection| connection.starts_with("clk_buf"));
    found
}

#[test]
fn supplies_wired_by_the_power_stage_reach_every_buffer() {
    let technology = library();
    let mut design = hand_case();
    design.special_nets.clear();
    let power = power::Request::parse_json(
        r#"{
          "schema": "ariadne-pnr/power-request/1",
          "supplies": [
            { "net": "vdd", "use": "POWER" },
            { "net": "vss", "use": "GROUND" }
          ],
          "rails": { "layer": "M2", "width": 150 },
          "straps": [
            { "net": "vdd", "layer": "M1", "width": 140, "pitch": 80000, "offset": 38000 },
            { "net": "vss", "layer": "M1", "width": 140, "pitch": 80000, "offset": 39000 }
          ],
          "vias": ["M1_CUT1_M2"]
        }"#,
    )
    .unwrap();
    let wired = power::generate(&design, &technology, &power)
        .unwrap()
        .design;
    let buffered = insert(&wired, &technology, &hand_request(UNIT)).unwrap();
    let count = buffered.report.summary.buffers;
    assert!(count > 0);
    for (net, pin) in [("vdd", "VPWR"), ("vss", "VGND")] {
        let expected: Vec<String> = (1..=count).map(|k| format!("clk_buf{k}/{pin}")).collect();
        assert_eq!(of_buffers(&buffered.design, net), expected);
        let find = |design: &Design| {
            design
                .special_nets
                .iter()
                .find(|entry| entry.name == net)
                .unwrap()
                .clone()
        };
        let (before, after) = (find(&wired), find(&buffered.design));
        assert_eq!(
            after.connections[..before.connections.len()],
            before.connections[..]
        );
        assert_eq!(after.routes, before.routes);
    }
    let written = def::write(&buffered.design).unwrap();
    def::validate(&written, &technology).unwrap();
}

#[test]
fn a_new_supply_pin_takes_the_net_that_names_it_or_is_refused() {
    let technology = library();
    let request = hand_request(UNIT);
    let supply = |name: &str, use_, connections| {
        let mut net = net(name, connections);
        net.purpose = Some(use_);
        net
    };
    let mut design = hand_case();
    let every = |pin: &str| {
        ["u_clk", "s0", "s1", "s2", "s3"]
            .into_iter()
            .map(|component| comp(component, pin))
            .collect::<Vec<_>>()
    };
    design.special_nets = vec![
        supply("vdd", def::Use::Power, every("VPWR")),
        supply("vss", def::Use::Ground, every("VGND")),
        // A second power net that names no `VPWR` pin does not compete.
        supply("vaux", def::Use::Power, vec![]),
    ];
    let buffered = insert(&design, &technology, &request).unwrap();
    assert!(!of_buffers(&buffered.design, "vdd").is_empty());
    assert!(of_buffers(&buffered.design, "vaux").is_empty());

    // Two nets that both name `VPWR` leave the buffer's undetermined.
    design.special_nets[0].connections.pop();
    design.special_nets[2].connections.push(comp("s3", "VPWR"));
    assert_eq!(
        insert(&design, &technology, &request),
        Err(BufferError::UnconnectedSupply {
            cell: "CtsBuf".to_owned(),
            pin: "VPWR".to_owned()
        })
    );
}

#[test]
fn a_wildcard_of_the_other_supply_is_overridden_or_refused() {
    let technology = library();
    let request = hand_request(UNIT);
    let supply = |name: &str, use_, pin: &str| {
        let components = ["u_clk", "s0", "s1", "s2", "s3"];
        let mut net = net(name, components.map(|c| comp(c, pin)).to_vec());
        net.purpose = Some(use_);
        net
    };
    let mut design = hand_case();
    design.special_nets = vec![
        supply("vdd", def::Use::Power, "VPWR"),
        supply("vss", def::Use::Ground, "VGND"),
    ];
    // Every original `VPWR` is named outright, so this reaches only buffers.
    design.special_nets[1].connections.push(wildcard("VPWR"));
    let buffered = insert(&design, &technology, &request).unwrap();
    let count = buffered.report.summary.buffers;
    assert!(count > 0);
    let written = def::write(&buffered.design).unwrap();
    let read = def::validate(&written, &technology).unwrap();
    for (net, pin) in [("vdd", "VPWR"), ("vss", "VGND")] {
        let expected: Vec<String> = (1..=count).map(|k| format!("clk_buf{k}/{pin}")).collect();
        assert_eq!(of_buffers(&read, net), expected);
    }

    // With no power net to name the pin on, the wildcard does not serve it.
    design.special_nets[0].purpose = None;
    assert_eq!(
        insert(&design, &technology, &request),
        Err(BufferError::UnconnectedSupply {
            cell: "CtsBuf".to_owned(),
            pin: "VPWR".to_owned()
        })
    );
}

#[test]
fn an_untyped_wildcard_does_not_capture_a_supply_another_net_claims() {
    let technology = library();
    let request = hand_request(UNIT);
    let components = ["u_clk", "s0", "s1", "s2", "s3"];
    let mut design = hand_case();
    design.special_nets.clear();
    let power = power::Request::parse_json(
        r#"{
          "schema": "ariadne-pnr/power-request/1",
          "supplies": [
            { "net": "vdd", "use": "POWER" },
            { "net": "vss", "use": "GROUND" }
          ],
          "rails": { "layer": "M2", "width": 150 },
          "straps": [
            { "net": "vdd", "layer": "M1", "width": 140, "pitch": 80000, "offset": 38000 },
            { "net": "vss", "layer": "M1", "width": 140, "pitch": 80000, "offset": 39000 }
          ],
          "vias": ["M1_CUT1_M2"]
        }"#,
    )
    .unwrap();
    let mut wired = power::generate(&design, &technology, &power)
        .unwrap()
        .design;
    for (name, pin) in [("vdd", "VPWR"), ("vss", "VGND")] {
        let supply = wired
            .special_nets
            .iter_mut()
            .find(|entry| entry.name == name)
            .unwrap();
        supply.connections = components.map(|c| comp(c, pin)).to_vec();
    }
    // Every original `VPWR` is named outright, so this reaches only buffers.
    wired
        .special_nets
        .push(net("aux", vec![comp("s3", "Q"), wildcard("VPWR")]));

    // Alone, and then beside a wildcard of the power net itself.
    for both in [false, true] {
        if both {
            wired
                .special_nets
                .iter_mut()
                .find(|entry| entry.name == "vdd")
                .unwrap()
                .connections
                .push(wildcard("VPWR"));
        }
        let buffered = insert(&wired, &technology, &request).unwrap();
        let count = buffered.report.summary.buffers;
        assert!(count > 0);
        let written = def::write(&buffered.design).unwrap();
        let read = def::validate(&written, &technology).unwrap();
        let expected: Vec<String> = (1..=count).map(|k| format!("clk_buf{k}/VPWR")).collect();
        assert_eq!(of_buffers(&read, "vdd"), expected);
        assert!(of_buffers(&read, "aux").is_empty());
    }
}

#[test]
fn a_lone_untyped_wildcard_serves_the_buffers_with_no_competing_supply() {
    let technology = library();
    let mut design = hand_case();
    design.special_nets = vec![
        net("vdd", vec![wildcard("VPWR")]),
        net("vss", vec![wildcard("VGND")]),
    ];
    let buffered = insert(&design, &technology, &hand_request(UNIT)).unwrap();
    assert!(buffered.report.summary.buffers > 0);
    assert_eq!(buffered.design.special_nets, design.special_nets);
}

#[test]
fn a_routed_supply_is_bound_though_only_buffers_have_its_pin() {
    // The fixture's library with `VGND` on no cell but the buffers.
    let mut technology = library();
    for macro_ in &mut technology.macros {
        if !macro_.name.starts_with("CtsBuf") {
            macro_.pins.retain(|pin| pin.name != "VGND");
        }
    }
    let mut design = hand_case();
    design.special_nets.clear();
    let power = power::Request::parse_json(
        r#"{
          "schema": "ariadne-pnr/power-request/1",
          "supplies": [
            { "net": "vdd", "use": "POWER" },
            { "net": "vss", "use": "GROUND" }
          ],
          "rails": { "layer": "M2", "width": 150 },
          "straps": [
            { "net": "vdd", "layer": "M1", "width": 140, "pitch": 80000, "offset": 38000 },
            { "net": "vss", "layer": "M1", "width": 140, "pitch": 80000, "offset": 39000 }
          ],
          "vias": ["M1_CUT1_M2"]
        }"#,
    )
    .unwrap();
    let wired = power::generate(&design, &technology, &power)
        .unwrap()
        .design;
    let buffered = insert(&wired, &technology, &hand_request(UNIT)).unwrap();
    let count = buffered.report.summary.buffers;
    assert!(count > 0);
    let expected: Vec<String> = (1..=count).map(|k| format!("clk_buf{k}/VGND")).collect();
    assert_eq!(of_buffers(&buffered.design, "vss"), expected);
}

#[test]
fn two_unconnected_supply_pins_of_one_cell_may_part() {
    // Two supply pins of a flip-flop that no net names, joined only through
    // the one pin of a fixed cell above it, as a well pin and a rail are
    // through a well tap. Legalization moves `s0` out from under it.
    let (_, rest) = MACROS.split_once("MACRO CtsFF\n").unwrap();
    let (flip_flop, _) = rest.split_once("END CtsFF\n").unwrap();
    let pins = [("WELL", "0.0 1.9 0.1 2.0"), ("TAP", "0.2 1.9 0.3 2.0")]
        .map(|(name, at)| {
            format!(
                "  PIN {name}\n    DIRECTION INOUT ;\n    USE POWER ;\n    PORT\n      \
                 LAYER M1 ;\n        RECT {at} ;\n    END\n  END {name}\n"
            )
        })
        .concat();
    let flip_flop = flip_flop.replacen("  PIN VPWR\n", &format!("{pins}  PIN VPWR\n"), 1);
    let tie = "MACRO CtsTie\n  CLASS CORE ;\n  ORIGIN 0 0 ;\n  SIZE 0.5 BY 2.0 ;\n  \
               SITE CtsSite ;\n  PIN BOTH\n    DIRECTION INOUT ;\n    USE POWER ;\n    PORT\n      \
               LAYER M1 ;\n        RECT 0.0 0.0 0.3 0.1 ;\n    END\n  END BOTH\nEND CtsTie\n";
    let technology = with_cell(&format!("MACRO CtsFFR\n{flip_flop}END CtsFFR\n{tie}"));
    let mut design = hand_case();
    design.components[1].model = "CtsFFR".into();
    design.components.push(fixed("tie", "CtsTie", (5000, 2000)));
    let design = def::validate(&def::write(&design).unwrap(), &technology).unwrap();
    let mut request = hand_request(UNIT);
    request
        .pin_capacitance_ff
        .insert(("CtsFFR".into(), "CK".into()), 5.0);
    let buffered = insert(&design, &technology, &request).unwrap();
    // The cell did leave the metal that joined its two pins.
    assert!(at(&buffered.design, "s0").0 > 5300);
}
