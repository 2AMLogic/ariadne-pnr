//! Timing guidance for placement: the net criticality a timing analysis
//! exports becomes the wirelength weight of the matching nets, read under
//! the compatibility contract of `ariadne_pnr::place::guidance`. The
//! guidance is the independently authored `fixtures/guidance/reg_to_reg.json`,
//! in the shape of the Chronos guidance export, naming the nets of a
//! register-to-register path; the placements run on that path, on the
//! smallest benchmark of `global_place/generate.rs` and on the multipath
//! fixture of this file. Reproduce the figures with
//!
//! ```text
//! cargo test -p ariadne-pnr --test timing_guidance -- --nocapture
//! ```

#[path = "global_place/generate.rs"]
#[allow(dead_code)]
mod generate;

use ariadne_pnr::def::{
    self, Connection, Design, DieArea, Net, Orientation, Pin, PinShape, Placement, Port, Position,
    Row, RowRepeat,
};
use ariadne_pnr::geometry::DbuScale;
use ariadne_pnr::lef::{self, Technology};
use ariadne_pnr::legalize::verify;
use ariadne_pnr::metrics::{self, MetricsOptions, MAX_DETAIL_LIMIT};
use ariadne_pnr::place::global::{
    global_place, place, GlobalPlaceError, GlobalPlaceOptions, GlobalPlacement, Placed, StopReason,
    DEFAULT_CRITICAL_NET_WEIGHT,
};
use ariadne_pnr::place::guidance::{
    Guidance, GuidanceCode, GuidanceDiagnostic, GuidanceError, MAX_DIAGNOSTICS,
};
use generate::{benchmark, library, Kind, Size};
use std::collections::HashMap;

/// The seed of the placements.
const SEED: u64 = 7;
/// The guidance export of the register-to-register path, in the shape of
/// the Chronos guidance export.
const REG_GUIDANCE: &str = include_str!("fixtures/guidance/reg_to_reg.json");
/// The criticality the export states per net of the path, in its order.
const REG_CRITICALITY: [(&str, Option<f64>); 8] = [
    ("clk", None),
    ("clk1", Some(0.9)),
    ("clk2", Some(0.6)),
    ("din", Some(0.3)),
    ("dout", Some(0.7)),
    ("n1", Some(0.95)),
    ("n2", Some(0.85)),
    ("q1", Some(0.4)),
];
/// The nets of the tight path of the multipath fixture, in path order.
const TIGHT_PATH: [&str; 5] = ["crit0", "crit1", "crit2", "crit3", "crit4"];
/// The criticality the tight path's nets are given.
const TIGHT: f64 = 1.0;
/// The criticality every other net of the multipath fixture is given.
const SLACK: f64 = 0.2;

/// A flip-flop, an inverter and a buffer, one row high, at 1000 DBU per
/// micron over the 200 by 2000 DBU site of the benchmarks.
const CELL_LIBRARY: &str = "\
    UNITS DATABASE MICRONS 1000 ; END UNITS
    SITE unit CLASS CORE ; SYMMETRY Y ; SIZE 0.2 BY 2 ; END unit
    MACRO DFF CLASS CORE ; SIZE 2.0 BY 2 ; SYMMETRY X Y ; SITE unit ;\n\
    PIN D DIRECTION INPUT ; PORT LAYER M1 ; RECT 0.10 0.50 0.20 0.60 ; END END D\n\
    PIN CK DIRECTION INPUT ; PORT LAYER M1 ; RECT 0.10 1.30 0.20 1.40 ; END END CK\n\
    PIN Q DIRECTION OUTPUT ; PORT LAYER M1 ; RECT 1.80 0.90 1.90 1.00 ; END END Q\n\
    END DFF\n\
    MACRO INV CLASS CORE ; SIZE 0.6 BY 2 ; SYMMETRY X Y ; SITE unit ;\n\
    PIN A DIRECTION INPUT ; PORT LAYER M1 ; RECT 0.05 0.50 0.15 0.60 ; END END A\n\
    PIN ZN DIRECTION OUTPUT ; PORT LAYER M1 ; RECT 0.45 0.90 0.55 1.00 ; END END ZN\n\
    END INV\n\
    MACRO BUF CLASS CORE ; SIZE 0.8 BY 2 ; SYMMETRY X Y ; SITE unit ;\n\
    PIN A DIRECTION INPUT ; PORT LAYER M1 ; RECT 0.05 0.50 0.15 0.60 ; END END A\n\
    PIN Z DIRECTION OUTPUT ; PORT LAYER M1 ; RECT 0.65 0.90 0.75 1.00 ; END END Z\n\
    END BUF\n\
    END LIBRARY";

fn options() -> GlobalPlaceOptions {
    GlobalPlaceOptions {
        seed: SEED,
        ..GlobalPlaceOptions::default()
    }
}

fn guided(guidance: Guidance) -> GlobalPlaceOptions {
    GlobalPlaceOptions {
        guidance: Some(guidance),
        ..options()
    }
}

fn cell(name: &str, model: &str) -> def::Component {
    def::Component {
        name: name.into(),
        model: model.into(),
        placement: Placement::Unplaced,
        options: Default::default(),
    }
}

/// A top-level pin `name` of the net `name`: one 100 by 100 DBU rectangle
/// centred at `at`, fixed there; the rectangle is written relative to the
/// placement, as the benchmarks write it.
fn pin(name: &str, at: (i64, i64)) -> Pin {
    Pin {
        name: name.into(),
        net: name.into(),
        special: false,
        direction: None,
        purpose: None,
        ports: vec![Port {
            shapes: vec![PinShape::Rect {
                layer: "M2".into(),
                rule: None,
                corners: [(-50, -50), (50, 50)],
            }],
            placement: Placement::Fixed(Position {
                location: at,
                orientation: Orientation::N,
            }),
        }],
    }
}

fn net(name: &str, connections: Vec<Connection>) -> Net {
    Net {
        name: name.into(),
        connections,
        purpose: None,
        non_default_rule: None,
        routes: vec![],
    }
}

fn component(name: &str, pin: &str) -> Connection {
    Connection::Component {
        component: name.into(),
        pin: pin.into(),
    }
}

/// The register-to-register path of the guidance export: `din` into `ff1`,
/// `ff1/Q` through the inverter `u1` and the buffer `ubuf` into `ff2`, whose
/// `Q` leaves at `dout`; the port `clk` through `ckbuf1` and `ckbuf2` to the
/// two clock pins. The eight nets carry the names of the export. The die is
/// 9600 by 8000 DBU, four rows.
fn reg_to_reg() -> Design {
    let components = [
        cell("ff1", "DFF"),
        cell("ff2", "DFF"),
        cell("u1", "INV"),
        cell("ubuf", "BUF"),
        cell("ckbuf1", "BUF"),
        cell("ckbuf2", "BUF"),
    ]
    .to_vec();
    let pins = vec![
        pin("clk", (0, 4000)),
        pin("din", (0, 1000)),
        pin("dout", (9600, 6000)),
    ];
    let nets = vec![
        net(
            "clk",
            vec![
                Connection::Pin("clk".into()),
                component("ckbuf1", "A"),
                component("ckbuf2", "A"),
            ],
        ),
        net(
            "clk1",
            vec![component("ckbuf1", "Z"), component("ff1", "CK")],
        ),
        net(
            "clk2",
            vec![component("ckbuf2", "Z"), component("ff2", "CK")],
        ),
        net(
            "din",
            vec![Connection::Pin("din".into()), component("ff1", "D")],
        ),
        net(
            "dout",
            vec![component("ff2", "Q"), Connection::Pin("dout".into())],
        ),
        net("n1", vec![component("ff1", "Q"), component("u1", "A")]),
        net("n2", vec![component("u1", "ZN"), component("ubuf", "A")]),
        net("q1", vec![component("ubuf", "Z"), component("ff2", "D")]),
    ];
    let rows = 4;
    Design {
        divider_char: '/',
        busbit_chars: ('[', ']'),
        name: "reg_to_reg".into(),
        scale: Some(DbuScale::new(1000).unwrap()),
        die_area: Some(DieArea {
            points: vec![(0, 0), (9600, rows * 2000)],
        }),
        rows: (0..rows)
            .map(|i| Row {
                name: format!("row{i}"),
                site: "unit".into(),
                origin: (0, i * 2000),
                orientation: if i % 2 == 0 {
                    Orientation::N
                } else {
                    Orientation::FS
                },
                repeat: Some(RowRepeat {
                    count: (48, 1),
                    step: Some((200, 0)),
                }),
            })
            .collect(),
        tracks: vec![],
        gcell_grids: vec![],
        regions: vec![],
        components,
        pins,
        blockages: vec![],
        groups: vec![],
        vias: vec![],
        non_default_rules: vec![],
        nets,
        special_nets: vec![],
        net_order: vec![],
    }
}

/// A multipath fixture: the mesh benchmark of [`Size::Hundreds`] as the
/// logic around a tight path, `in` through `t0` to `t3` to `out` along the
/// middle of the 34,000 DBU die, and at `t0`, `t1` and `t2` a fan-out to
/// one alternative each: the gates `s1` to `s3`, whose outputs drive the
/// fixed cells `f1` to `f3`, 6000 DBU below the north edge. A path through
/// an alternative shares `crit0` to `crit2` with the tight path and leaves
/// at its gate. Each gate is the one pin of its fan-out net off the path,
/// so the net pulls it toward the path with its whole weight while the
/// output net pulls it to its fixed cell: without guidance it sits between
/// the two, and the more the fan-out net weighs the nearer it sits to the
/// path. The mesh fills the die as in the benchmark, so the placer spreads
/// every cell.
const SLACKS: usize = 3;

fn multipath() -> Design {
    let mut design = benchmark(Kind::Grid, Size::Hundreds, SEED);
    let side = design.die_area.as_ref().unwrap().points[1].0;
    assert_eq!(side, 34_000);
    design
        .components
        .extend((0..4).map(|k| cell(&format!("t{k}"), "G2")));
    design
        .components
        .extend((1..=SLACKS).map(|k| cell(&format!("s{k}"), "G2")));
    design.pins.push(pin("in", (0, side / 2)));
    design.pins.push(pin("out", (side, side / 2)));
    for k in 1..=SLACKS as i64 {
        design.components.push(def::Component {
            placement: Placement::Fixed(Position {
                location: (k * side / (SLACKS as i64 + 1), side - 6000),
                orientation: Orientation::N,
            }),
            ..cell(&format!("f{k}"), "G2")
        });
        design.nets.push(net(
            &format!("slack{k}"),
            vec![
                component(&format!("s{k}"), "Y"),
                component(&format!("f{k}"), "A"),
            ],
        ));
    }
    // `crit1` to `crit3` fan out to the alternatives `s1` to `s3`.
    let stage = |k: usize| -> Vec<Connection> {
        let mut pins = vec![
            component(&format!("t{k}"), "Y"),
            component(&format!("t{}", k + 1), "A"),
        ];
        if k < SLACKS {
            pins.push(component(&format!("s{}", k + 1), "A"));
        }
        pins
    };
    for (name, connections) in [
        (
            "crit0",
            vec![Connection::Pin("in".into()), component("t0", "A")],
        ),
        ("crit1", stage(0)),
        ("crit2", stage(1)),
        ("crit3", stage(2)),
        (
            "crit4",
            vec![component("t3", "Y"), Connection::Pin("out".into())],
        ),
    ] {
        design.nets.push(net(name, connections));
    }
    design
}

/// A guidance document of the contract's shape listing `records`, each a
/// net name and its criticality, `None` for `null`.
fn export(records: &[(String, Option<f64>)], truncated: bool) -> String {
    let mut text = format!(
        "{{\"design\":\"bench\",\"summary\":{{\"net_count\":{},\"nets_truncated\":{truncated},\
         \"reference_slack_ps\":100.0}},\"nets\":[",
        records.len()
    );
    let records: Vec<String> = records
        .iter()
        .map(|(name, criticality)| {
            let criticality = criticality.map_or("null".to_owned(), |c| c.to_string());
            format!("{{\"net_name\":\"{name}\",\"criticality\":{criticality}}}")
        })
        .collect();
    text.push_str(&records.join(","));
    text.push_str("],\"violations\":[]}");
    text
}

fn parsed(records: &[(String, Option<f64>)], truncated: bool) -> Guidance {
    Guidance::parse(&export(records, truncated)).unwrap()
}

/// The guidance of the multipath fixture: the tight path's nets at the
/// criticality `TIGHT`, every other net of the design at `SLACK`, as a
/// timing analysis states it for a design whose only tight path is the
/// tight one.
fn multipath_guidance(design: &Design) -> Guidance {
    let records: Vec<(String, Option<f64>)> = design
        .nets
        .iter()
        .map(|net| {
            let criticality = if TIGHT_PATH.contains(&net.name.as_str()) {
                TIGHT
            } else {
                SLACK
            };
            (net.name.clone(), Some(criticality))
        })
        .collect();
    parsed(&records, false)
}

/// The sum of the Steiner estimates of `nets` over the metrics report of
/// the legalized `design`, in half DBU.
fn steiner_sum(design: &Design, technology: &Technology, nets: &[&str]) -> i128 {
    let report = metrics::evaluate(
        design,
        technology,
        &MetricsOptions {
            top_nets: MAX_DETAIL_LIMIT,
            ..MetricsOptions::default()
        },
        None,
    )
    .unwrap();
    assert_eq!(
        report.wirelength.nets.len(),
        design.nets.len(),
        "the report lists every net"
    );
    let listed: Vec<&str> = report
        .wirelength
        .nets
        .iter()
        .map(|n| n.name.as_str())
        .collect();
    for net in nets {
        assert!(listed.contains(net), "{net} is not in the metrics report");
    }
    report
        .wirelength
        .nets
        .iter()
        .filter(|n| nets.contains(&n.name.as_str()))
        .map(|n| n.steiner.0)
        .sum()
}

fn weights_of(placed: &GlobalPlacement) -> HashMap<&str, f64> {
    placed
        .net_weights
        .iter()
        .map(|(name, weight)| (name.as_str(), *weight))
        .collect()
}

/// The weight the mapping gives a criticality.
fn weight_of(criticality: Option<f64>, critical_net_weight: f64) -> f64 {
    criticality.map_or(1.0, |c| 1.0 + (critical_net_weight - 1.0) * c)
}

/// The legalized DEF and the telemetry of a placement, as bytes.
fn bytes(placed: &Placed) -> (String, String) {
    (
        def::write(&placed.legalized.design).unwrap(),
        placed.global.telemetry.to_json(),
    )
}

/// The smallest benchmark, with a net of one pin the placer drops between
/// the kept `n1` and `n2` of `NETS`.
fn with_dropped_net() -> Design {
    let mut design = benchmark(Kind::Grid, Size::Hundreds, SEED);
    let at = design.nets.iter().position(|n| n.name == "n2").unwrap();
    assert_eq!(design.nets[at - 1].name, "n1");
    design
        .nets
        .insert(at, net("dropped", vec![Connection::Pin("io0".into())]));
    design
}

#[test]
fn the_full_export_weights_the_nets_it_names() {
    let design = reg_to_reg();
    let technology = lef::parse(CELL_LIBRARY).unwrap();
    let guidance = Guidance::parse(REG_GUIDANCE).unwrap();
    assert_eq!(guidance.design(), Some("reg_to_reg"));
    assert!(!guidance.truncated());
    let stated: Vec<(String, Option<f64>)> = guidance
        .nets()
        .iter()
        .map(|(name, c)| (name.clone(), *c))
        .collect();
    assert_eq!(
        stated,
        REG_CRITICALITY
            .iter()
            .map(|(name, c)| (name.to_string(), *c))
            .collect::<Vec<_>>()
    );
    for critical_net_weight in [DEFAULT_CRITICAL_NET_WEIGHT, 1.0, 5.0] {
        let placed = place(
            &design,
            &technology,
            &GlobalPlaceOptions {
                guidance: Some(guidance.clone()),
                critical_net_weight,
                ..options()
            },
        )
        .unwrap();
        // Every net of the path is kept, in NETS order, at the weight of
        // its criticality; the null one weighs one.
        let weights = weights_of(&placed.global);
        assert_eq!(weights.len(), REG_CRITICALITY.len());
        for (name, criticality) in REG_CRITICALITY {
            assert_eq!(
                weights[name],
                weight_of(criticality, critical_net_weight),
                "{name} at weight {critical_net_weight}"
            );
        }
        assert_eq!(
            placed
                .global
                .net_weights
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>(),
            design
                .nets
                .iter()
                .map(|n| n.name.as_str())
                .collect::<Vec<_>>()
        );
        assert!(verify(&placed.legalized.design, &technology)
            .unwrap()
            .is_legal());
        if critical_net_weight > 1.0 {
            // A more critical net weighs more, and only null guidance weighs
            // one.
            assert!(weights["n1"] > weights["clk1"] && weights["clk1"] > weights["n2"]);
            assert_eq!(weights["clk"], 1.0);
            assert!(weights["din"] > 1.0 && weights["din"] < weights["q1"]);
        } else {
            assert!(weights.values().all(|&w| w == 1.0));
        }
    }
    // The endpoints: a criticality of one weighs the critical net weight,
    // one of zero weighs one, and so does a net the export leaves out.
    let placed = place(
        &design,
        &technology,
        &guided(parsed(
            &[("q1".to_owned(), Some(1.0)), ("n1".to_owned(), Some(0.0))],
            false,
        )),
    )
    .unwrap();
    let weights = weights_of(&placed.global);
    assert_eq!(weights["q1"], DEFAULT_CRITICAL_NET_WEIGHT);
    assert_eq!(weights["n1"], 1.0);
    assert_eq!(weights["clk2"], 1.0);
}

#[test]
fn a_truncated_report_is_read_and_its_left_out_nets_weigh_one() {
    let design = reg_to_reg();
    let technology = lef::parse(CELL_LIBRARY).unwrap();
    let cut = parsed(&[("n1".to_owned(), Some(0.95))], true);
    assert!(cut.truncated());
    let cut = place(&design, &technology, &guided(cut)).unwrap();
    let weights = weights_of(&cut.global);
    assert_eq!(
        weights["n1"],
        weight_of(Some(0.95), DEFAULT_CRITICAL_NET_WEIGHT)
    );
    for (name, _) in REG_CRITICALITY {
        if name != "n1" {
            assert_eq!(weights[name], 1.0, "{name}");
        }
    }
    // The flag is read and weights nothing: the untruncated report of the
    // same net places the same bytes.
    let whole = place(
        &design,
        &technology,
        &guided(parsed(&[("n1".to_owned(), Some(0.95))], false)),
    )
    .unwrap();
    assert_eq!(bytes(&whole), bytes(&cut));
}

#[test]
fn a_dropped_net_between_kept_nets_does_not_shift_the_matching() {
    let design = with_dropped_net();
    assert_eq!(design.nets.len(), 441);
    let technology = library();
    let uniform = place(&design, &technology, &options()).unwrap();
    let uniform_weights = weights_of(&uniform.global);
    assert_eq!(uniform_weights.len(), 440);
    assert!(!uniform_weights.contains_key("dropped"));
    assert!(uniform_weights.values().all(|&w| w == 1.0));

    // `dropped` sits between the kept `n1` and `n2` in the records, at a
    // criticality of its own.
    let all = [
        ("n1".to_owned(), Some(0.9)),
        ("dropped".to_owned(), Some(0.5)),
        ("n2".to_owned(), Some(0.2)),
    ];
    let first = place(&design, &technology, &guided(parsed(&all, false))).unwrap();
    let weights = weights_of(&first.global);
    assert_eq!(
        weights["n1"],
        weight_of(Some(0.9), DEFAULT_CRITICAL_NET_WEIGHT)
    );
    assert_eq!(
        weights["n2"],
        weight_of(Some(0.2), DEFAULT_CRITICAL_NET_WEIGHT)
    );
    assert!(!weights.contains_key("dropped"));
    assert_eq!(weights["n3"], 1.0);
    // The guidance changes the placement.
    assert_ne!(bytes(&first), bytes(&uniform));
    // Reordered records: the same weights and the same bytes.
    for order in [[2, 1, 0], [1, 2, 0], [2, 0, 1], [1, 0, 2]] {
        let records: Vec<_> = order.iter().map(|&i| all[i].clone()).collect();
        let other = place(&design, &technology, &guided(parsed(&records, false))).unwrap();
        assert_eq!(other.global.net_weights, first.global.net_weights);
        assert_eq!(bytes(&other), bytes(&first), "order {order:?}");
    }
    // Null guidance for every net, and guidance of criticality zero, weigh
    // one everywhere and place the uniform bytes: without a critical net
    // no byte of a placement changes.
    for criticality in [None, Some(0.0)] {
        let records: Vec<_> = design
            .nets
            .iter()
            .map(|net| (net.name.clone(), criticality))
            .collect();
        let unweighted = place(&design, &technology, &guided(parsed(&records, false))).unwrap();
        assert!(unweighted.global.net_weights.iter().all(|(_, w)| *w == 1.0));
        assert_eq!(bytes(&unweighted), bytes(&uniform), "{criticality:?}");
    }
}

#[test]
fn guidance_the_placer_cannot_match_is_a_typed_error() {
    let design = with_dropped_net();
    let technology = library();
    // A record naming no net of the design.
    let unknown = parsed(&[("nope".to_owned(), Some(0.5))], false);
    assert_eq!(
        global_place(&design, &technology, &guided(unknown)),
        Err(GlobalPlaceError::Guidance(GuidanceError {
            diagnostics: vec![GuidanceDiagnostic {
                code: GuidanceCode::UnknownNet,
                subject: "nope".into(),
                message: "no net of the design has this name".into(),
            }],
            omitted: 0,
        }))
    );
    // Many: listed up to the bound, in document order, the rest counted,
    // and the same on every run.
    let unknown: Vec<(String, Option<f64>)> =
        (0..100).map(|i| (format!("x{i}"), Some(0.5))).collect();
    let run = || global_place(&design, &technology, &guided(parsed(&unknown, false))).unwrap_err();
    let error = run();
    let GlobalPlaceError::Guidance(guidance) = &error else {
        panic!("not a guidance error: {error}")
    };
    assert_eq!(guidance.diagnostics.len(), MAX_DIAGNOSTICS);
    assert_eq!(guidance.omitted, 100 - MAX_DIAGNOSTICS);
    assert_eq!(guidance.diagnostics[0].subject, "x0");
    assert_eq!(guidance.diagnostics[MAX_DIAGNOSTICS - 1].subject, "x15");
    assert_eq!(run().to_string(), error.to_string());
    assert!(error
        .to_string()
        .starts_with("100 diagnostic(s)\nx0 [unknown_net]: no net of the design has this name"));
    // A special net is known and weighs nothing: SPECIALNETS are never
    // placed.
    let mut design = design;
    design.special_nets.push(net("VDD", vec![]));
    let placed = global_place(
        &design,
        &technology,
        &guided(parsed(&[("VDD".to_owned(), Some(1.0))], false)),
    )
    .unwrap();
    assert!(!placed.net_weights.iter().any(|(name, _)| name == "VDD"));
    // The option is checked: a critical net weight below one would make a
    // more critical net weigh less.
    for critical_net_weight in [0.5, 0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert_eq!(
            global_place(
                &design,
                &technology,
                &GlobalPlaceOptions {
                    critical_net_weight,
                    ..options()
                }
            )
            .unwrap_err(),
            GlobalPlaceError::InvalidOption("critical_net_weight")
        );
    }
}

#[test]
fn the_export_file_is_judged_by_the_contract() {
    // The file as shipped reads, and so does the same export stating the
    // contract it was written for.
    Guidance::parse(REG_GUIDANCE).unwrap();
    Guidance::parse(&format!("{{\"version\":1,{}", &REG_GUIDANCE[1..])).unwrap();
    let code = |text: &str| Guidance::parse(text).unwrap_err().diagnostics[0].code;
    assert_eq!(
        code(&format!("{{\"version\":2,{}", &REG_GUIDANCE[1..])),
        GuidanceCode::UnsupportedVersion
    );
    // Not JSON.
    assert_eq!(
        code(&REG_GUIDANCE.replacen("\"design\": \"reg_to_reg\"", "\"design\": \"", 1)),
        GuidanceCode::MalformedJson
    );
    // A criticality of another type, not finite, or out of range; a net bit
    // listed twice.
    let defect = |text: &str| {
        let error = Guidance::parse(text).unwrap_err();
        assert_eq!(error.omitted, 0);
        assert_eq!(error.diagnostics.len(), 1, "{error}");
        (
            error.diagnostics[0].subject.clone(),
            error.diagnostics[0].code,
        )
    };
    assert_eq!(
        defect(&REG_GUIDANCE.replacen("\"criticality\": 0.9", "\"criticality\": \"0.9\"", 1)),
        ("clk1".to_owned(), GuidanceCode::MalformedCriticality)
    );
    assert_eq!(
        defect(&REG_GUIDANCE.replacen("\"criticality\": null", "\"criticality\": 1e999", 1)),
        ("clk".to_owned(), GuidanceCode::NonFiniteCriticality)
    );
    assert_eq!(
        defect(&REG_GUIDANCE.replacen("\"criticality\": 0.6", "\"criticality\": 1.6", 1)),
        ("clk2".to_owned(), GuidanceCode::CriticalityOutOfRange)
    );
    let start = REG_GUIDANCE
        .find("    {\n      \"net_name\": \"q1\"")
        .unwrap();
    let end = start + REG_GUIDANCE[start..].find("\n    }\n").unwrap() + "\n    }\n".len();
    let twice = format!(
        "{}{},\n{}{}",
        &REG_GUIDANCE[..start],
        &REG_GUIDANCE[start..end],
        &REG_GUIDANCE[start..end],
        &REG_GUIDANCE[end..]
    );
    assert_eq!(
        defect(&twice),
        ("q1".to_owned(), GuidanceCode::DuplicateNet)
    );
}

#[test]
fn guidance_shortens_the_tight_path_of_the_multipath_fixture() {
    let design = multipath();
    let technology = library();
    assert_eq!(design.nets.len(), 440 + SLACKS + TIGHT_PATH.len());
    // Every net of the tight path is in the design, chosen before either
    // placement runs.
    for net in TIGHT_PATH {
        assert!(design.nets.iter().any(|n| n.name == net), "{net}");
    }
    // Each of `crit1` to `crit3` reaches its alternative.
    for k in 1..=SLACKS {
        let stage = design.nets.iter().find(|n| n.name == format!("crit{k}"));
        assert!(
            stage
                .unwrap()
                .connections
                .contains(&component(&format!("s{k}"), "A")),
            "crit{k} does not drive s{k}"
        );
    }
    let guidance = multipath_guidance(&design);
    let uniform = place(&design, &technology, &options()).unwrap();
    let weighted = place(&design, &technology, &guided(guidance)).unwrap();
    for run in [&uniform, &weighted] {
        assert_eq!(
            run.global.telemetry.stop,
            StopReason::OverflowReached,
            "{:?}",
            run.global.telemetry
        );
        assert!(verify(&run.legalized.design, &technology)
            .unwrap()
            .is_legal());
    }
    let uniform_sum = steiner_sum(&uniform.legalized.design, &technology, &TIGHT_PATH);
    let guided_sum = steiner_sum(&weighted.legalized.design, &technology, &TIGHT_PATH);
    let weights = weights_of(&weighted.global);
    for net in TIGHT_PATH {
        assert_eq!(
            weights[net],
            weight_of(Some(TIGHT), DEFAULT_CRITICAL_NET_WEIGHT)
        );
    }
    for net in &design.nets {
        if !TIGHT_PATH.contains(&net.name.as_str()) {
            assert_eq!(
                weights[net.name.as_str()],
                weight_of(Some(SLACK), DEFAULT_CRITICAL_NET_WEIGHT)
            );
        }
    }
    println!(
        "multipath fixture: the tight path's Steiner sum is {uniform_sum} with uniform weights \
         and {guided_sum} half-DBU with the guidance, at the critical net weight \
         {DEFAULT_CRITICAL_NET_WEIGHT}"
    );
    assert!(
        guided_sum < uniform_sum,
        "guided {guided_sum} against uniform {uniform_sum} half-DBU"
    );
    // The sweep, for the record.
    for critical_net_weight in [1.25, 1.5, 3.0, 4.0, 8.0] {
        let run = place(
            &design,
            &technology,
            &GlobalPlaceOptions {
                critical_net_weight,
                ..guided(multipath_guidance(&design))
            },
        )
        .unwrap();
        println!(
            "sweep critical net weight {critical_net_weight}: tight path Steiner sum {} half-DBU",
            steiner_sum(&run.legalized.design, &technology, &TIGHT_PATH)
        );
    }
    // Repeated guided runs give the same bytes: the legalized DEF, the
    // telemetry, the weights and the global targets in name order.
    let again = place(&design, &technology, &guided(multipath_guidance(&design))).unwrap();
    assert_eq!(bytes(&again), bytes(&weighted));
    assert_eq!(again.global.net_weights, weighted.global.net_weights);
    let serialize = |placed: &Placed| {
        let mut lines: Vec<String> = placed
            .global
            .targets
            .iter()
            .map(|(name, (x, y))| format!("{name} {x} {y}"))
            .collect();
        lines.sort();
        lines.join("\n")
    };
    assert_eq!(serialize(&again), serialize(&weighted));
    assert_ne!(serialize(&again), serialize(&uniform));
}

#[test]
fn malformed_numbers_and_inexact_versions_are_refused() {
    let document = |version: &str, criticality: &str| {
        format!(
            "{{\"version\":{version},\"nets\":[{{\"net_name\":\"clk\",\
             \"criticality\":{criticality}}}],\"summary\":{{\"nets_truncated\":false}}}}"
        )
    };
    let code = |text: String| Guidance::parse(&text).unwrap_err().diagnostics[0].code;
    for (version, criticality) in [("1.", "0"), ("1", "-.0"), ("1", "1.e-1"), ("1e", "0")] {
        assert_eq!(
            code(document(version, criticality)),
            GuidanceCode::MalformedJson,
            "version {version}, criticality {criticality}"
        );
    }
    for version in [
        "1.0000000000000001",
        "0.99999999999999999",
        "10000000000000000001e-19",
        "-1",
        "10",
        "0",
        "\"1\"",
    ] {
        assert_eq!(
            code(document(version, "0")),
            GuidanceCode::UnsupportedVersion,
            "version {version}"
        );
    }
    for version in ["1", "1.0", "1.000", "1e0", "1E+0", "0.1e1", "10e-1"] {
        assert!(
            Guidance::parse(&document(version, "0")).is_ok(),
            "version {version}"
        );
    }
}

#[test]
fn criticality_range_version_conflicts_and_unicode_follow_the_contract() {
    let document = |head: &str, criticality: &str, tail: &str| {
        format!(
            "{{{head}\"nets\":[{{\"net_name\":\"clk\",\"criticality\":{criticality}}}],\
             \"summary\":{{\"nets_truncated\":false}}{tail}}}"
        )
    };
    // The range is judged on the number as written, not as `f64` rounds it.
    for criticality in [
        "1.0000000000000001",
        "-1e-400",
        "-0.0000001e-400",
        "10000000000000000001e-19",
        "0.10000000000000000001e1",
    ] {
        let error = Guidance::parse(&document("", criticality, "")).unwrap_err();
        assert_eq!(
            error.to_string(),
            format!(
                "1 diagnostic(s)\nclk [criticality_out_of_range]: criticality {criticality} \
                 is outside [0, 1]"
            )
        );
    }
    for (criticality, read) in [
        ("0", 0.0),
        ("-0", 0.0),
        ("-0.0e9", 0.0),
        ("0e99999999999999999999999999999999999999999", 0.0),
        ("1e-99999999999999999999999999999999999999999", 0.0),
        ("1", 1.0),
        ("1.000", 1.0),
        ("100e-2", 1.0),
        ("0.99999999999999999999", 1.0),
    ] {
        let guidance = Guidance::parse(&document("", criticality, "")).unwrap();
        assert_eq!(guidance.nets()[0].1, Some(read), "{criticality}");
    }

    // Conflicting versions are refused in either order.
    for (head, tail) in [
        ("\"version\":1,\"version\":2,", ""),
        ("\"version\":2,\"version\":1,", ""),
        ("\"version\":1,", ",\"version\":2"),
    ] {
        let error = Guidance::parse(&document(head, "0", tail)).unwrap_err();
        assert_eq!(
            error.to_string(),
            "1 diagnostic(s)\nversion [unsupported_version]: the guidance states version 2; \
             this crate reads version 1",
            "{head}{tail}"
        );
    }

    // U+0085 needs no escape in a JSON string (RFC 8259 section 7).
    for note in ["\"note\":\"\u{85}\",", "\"note\":\"\\u0085\","] {
        assert!(
            Guidance::parse(&document(note, "0", "")).is_ok(),
            "{note:?}"
        );
    }
}

#[test]
fn the_critical_net_weight_is_checked_at_both_entry_points() {
    let design = reg_to_reg();
    let technology = lef::parse(CELL_LIBRARY).unwrap();
    let guidance = Guidance::parse(REG_GUIDANCE).unwrap();
    for weight in [0.5, 0.0, -1.0, f64::NAN, f64::INFINITY] {
        let error = guidance.weights(&design, weight).unwrap_err();
        assert_eq!(
            error.diagnostics[0].code,
            GuidanceCode::InvalidWeight,
            "{weight}"
        );
    }
    // Finite, but past what the objective can hold.
    for critical_net_weight in [1e306, f64::MAX] {
        let options = GlobalPlaceOptions {
            guidance: Some(guidance.clone()),
            critical_net_weight,
            ..options()
        };
        assert_eq!(
            global_place(&design, &technology, &options).map(|placed| placed.telemetry),
            Err(GlobalPlaceError::ObjectiveOverflow),
            "{critical_net_weight}"
        );
        assert_eq!(
            place(&design, &technology, &options).map(|placed| placed.global.telemetry),
            Err(GlobalPlaceError::ObjectiveOverflow),
            "{critical_net_weight}"
        );
    }
}
