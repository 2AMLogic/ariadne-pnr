//! Analytical checks of the metrics evaluator against hand-computed values.
//!
//! Expected pin positions follow LEF/DEF 5.8: a `COMPONENTS` placement puts
//! the lower left corner of the oriented `SIZE` box at the location, the LEF
//! `ORIGIN` places the coordinate system inside that box, and a `PINS`
//! placement is the origin its port geometry rotates about. OpenROAD checks
//! the same conventions as a black-box oracle below.
use ariadne_pnr::def::{self, Orientation, Placement};
use ariadne_pnr::lef::{self, Technology};
use ariadne_pnr::legalize::{KeepOut, Rect};
use ariadne_pnr::metrics::steiner::Method;
use ariadne_pnr::metrics::{
    self, Code, Direction, EmptySites, Envelope, GroupSplit, HalfDbu, KeepOuts, MetricsError,
    MetricsOptions, NetClass, Reference, Tightness, HISTOGRAM_BUCKETS, MAX_DETAIL_LIMIT,
    MAX_KEEP_OUTS,
};
use std::path::PathBuf;
use std::process::Command;
use std::time::Instant;

const LIBRARY: &str = "
MACRO asym
  CLASS CORE ;
  ORIGIN 0.200 0.300 ;
  SIZE 1.000 BY 4.000 ;
  PIN P
    DIRECTION INPUT ;
    PORT
      LAYER m1 ;
        RECT 0.100 0.200 0.600 1.200 ;
    END
  END P
  PIN Q
    PORT
      LAYER m1 ;
        POLYGON 0.100 2.000 0.900 2.000 0.900 2.900 0.100 2.900 ;
    END
    PORT
      LAYER m2 ;
        RECT 0.000 2.500 1.000 2.600 ;
    END
  END Q
END asym
MACRO odd
  CLASS CORE ;
  SIZE 0.100 BY 0.050 ;
  PIN A
    PORT
      LAYER m1 ;
        RECT 0.000 0.000 0.101 0.050 ;
    END
  END A
END odd
MACRO even
  CLASS CORE ;
  SIZE 0.100 BY 0.050 ;
  PIN A
    PORT
      LAYER m1 ;
        RECT 0.000 0.000 0.100 0.100 ;
    END
  END A
END even
MACRO small
  CLASS CORE ;
  SIZE 0.010 BY 0.005 ;
END small
MACRO big
  CLASS CORE ;
  SIZE 0.010 BY 0.010 ;
END big
MACRO cross
  CLASS CORE ;
  SIZE 0.006 BY 0.004 ;
END cross
MACRO flat
  CLASS CORE ;
  SIZE 0.008 BY 0.003 ;
END flat
MACRO cell
  CLASS CORE ;
  SIZE 0.140 BY 1.400 ;
  PIN A
    PORT
      LAYER m2 ;
        RECT 0.010 0.100 0.050 0.200 ;
    END
  END A
  PIN B
    PORT
      LAYER m2 ;
        RECT 0.090 1.200 0.130 1.300 ;
    END
  END B
END cell
";

/// The technology of a library: two orthogonal routing layers, a diagonal
/// one and a cut, with its units and no macro.
fn technology_text(scale: i64) -> String {
    format!(
        "VERSION 5.8 ; UNITS DATABASE MICRONS {scale} ; END UNITS\n\
         LAYER m1 TYPE ROUTING ; DIRECTION HORIZONTAL ; PITCH 0.340 ; WIDTH 0.140 ; END m1\n\
         LAYER m2 TYPE ROUTING ; DIRECTION VERTICAL ; PITCH 0.460 ; WIDTH 0.140 ; END m2\n\
         LAYER m3 TYPE ROUTING ; DIRECTION DIAG45 ; PITCH 0.340 ; WIDTH 0.140 ; END m3\n\
         LAYER m4 TYPE ROUTING ; DIRECTION VERTICAL ; PITCH 0.460 ; WIDTH 0.140 ; END m4\n\
         LAYER cut1 TYPE CUT ; WIDTH 0.026 ; SPACING 0.040 ; END cut1\n"
    )
}

/// A technology with the macros appended.
fn technology(scale: i64, macros: &str) -> Technology {
    lef::parse(&format!(
        "{}{macros}\nEND LIBRARY\n",
        technology_text(scale)
    ))
    .unwrap()
}

fn parse_design(scale: i64, body: &str) -> def::Design {
    let source = format!(
        "VERSION 5.8 ; DESIGN test ; UNITS DISTANCE MICRONS {scale} ;\n{body}\nEND DESIGN\n"
    );
    def::parse(&source).unwrap()
}

/// A die of `width` by `height` DBU from the origin.
fn die(width: i64, height: i64) -> String {
    format!("DIEAREA ( 0 0 ) ( {width} {height} ) ;")
}

fn grid(columns: usize, rows: usize) -> MetricsOptions {
    MetricsOptions {
        columns,
        rows,
        ..MetricsOptions::default()
    }
}

fn evaluate(
    library: &Technology,
    design: &def::Design,
    options: &MetricsOptions,
    reference: Option<&Reference>,
) -> Result<metrics::Report, MetricsError> {
    metrics::evaluate(design, library, options, reference)
}

fn close(actual: f64, expected: f64) -> bool {
    (actual - expected).abs() <= 1e-9 * expected.abs().max(1.0)
}

/// A top-level pin whose one rectangle, relative to its placement as DEF
/// pins are, is centered on it, so the pin's representative point is `( x y )`.
fn point_pin(name: &str, net: &str, x: i64, y: i64) -> String {
    format!("- {name} + NET {net} + LAYER m1 ( -1 -1 ) ( 1 1 ) + PLACED ( {x} {y} ) N ;")
}

fn pins_section(count: usize, body: &str) -> String {
    format!("PINS {count} ;\n{body}\nEND PINS")
}

fn components_section(count: usize, body: &str) -> String {
    format!("COMPONENTS {count} ;\n{body}\nEND COMPONENTS")
}

fn nets_section(count: usize, body: &str) -> String {
    format!("NETS {count} ;\n{body}\nEND NETS")
}

fn code_of(error: &MetricsError) -> Vec<Code> {
    error.diagnostics.iter().map(|d| d.code).collect()
}

const ORIENTATIONS: [Orientation; 8] = [
    Orientation::N,
    Orientation::S,
    Orientation::W,
    Orientation::E,
    Orientation::FN,
    Orientation::FW,
    Orientation::FS,
    Orientation::FE,
];

fn spelled(orientation: Orientation) -> &'static str {
    match orientation {
        Orientation::N => "N",
        Orientation::S => "S",
        Orientation::W => "W",
        Orientation::E => "E",
        Orientation::FN => "FN",
        Orientation::FW => "FW",
        Orientation::FS => "FS",
        Orientation::FE => "FE",
    }
}

/// Every orientation's keyword and its maps on an asymmetric probe: `rotate`
/// of (2, 5), the `anchor` of a 3 by 7 box, and `place` of that point in
/// that box, from the box's lower left corner, as integers and as the floats
/// the workbench uses. These maps place the pins whose positions are pinned
/// below, where OpenROAD confirms them.
#[test]
fn every_orientation_has_its_keyword_and_maps_pinned() {
    type Row = (&'static str, bool, (i32, i32), (i32, i32), (i32, i32));
    let table: [Row; ORIENTATIONS.len()] = [
        ("N", false, (2, 5), (0, 0), (2, 5)),
        ("S", false, (-2, -5), (3, 7), (1, 2)),
        ("W", true, (-5, 2), (7, 0), (2, 2)),
        ("E", true, (5, -2), (0, 3), (5, 1)),
        ("FN", false, (-2, 5), (3, 0), (1, 5)),
        ("FW", true, (5, 2), (0, 0), (5, 2)),
        ("FS", false, (2, -5), (0, 7), (2, 2)),
        ("FE", true, (-5, -2), (7, 3), (2, 1)),
    ];
    for (orientation, (keyword, swaps, rotated, anchored, placed)) in
        ORIENTATIONS.into_iter().zip(table)
    {
        assert_eq!(orientation.keyword(), keyword);
        assert_eq!(spelled(orientation), keyword);
        assert_eq!(orientation.swaps_axes(), swaps, "{keyword}");
        assert_eq!(orientation.rotate(2, 5), rotated, "{keyword}");
        assert_eq!(orientation.anchor((3, 7)), anchored, "{keyword}");
        assert_eq!(orientation.place((3, 7), (2, 5)), placed, "{keyword}");
        let floats = |(x, y): (i32, i32)| (f64::from(x), f64::from(y));
        assert_eq!(orientation.rotate(2.0, 5.0), floats(rotated), "{keyword}");
        assert_eq!(
            orientation.anchor((3.0, 7.0)),
            floats(anchored),
            "{keyword}"
        );
        assert_eq!(
            orientation.place((3.0, 7.0), (2.0, 5.0)),
            floats(placed),
            "{keyword}"
        );
    }
}

/// A design with one instance of `asym` per orientation at (10000, 20000),
/// one top-level port per orientation at (30000, 30000), and the nets that
/// tie each of their pins to an anchor at (5000, 5000).
fn orientation_design(pin: &str) -> (Technology, def::Design) {
    let library = technology(1000, LIBRARY);
    let mut instances = String::new();
    let mut ports = String::new();
    let mut connections = Vec::new();
    let anchor = point_pin("anchor", "anchor_net", 5000, 5000);
    connections.push("- anchor_net ( PIN anchor ) ;".to_owned());
    for orientation in ORIENTATIONS {
        let name = spelled(orientation);
        instances.push_str(&format!(
            "    - c_{name} asym + PLACED ( 10000 20000 ) {name} ;\n"
        ));
        ports.push_str(&format!(
            "    - p_{name} + NET n_p_{name} + PORT\n      + LAYER m1 ( -100 -200 ) ( 400 800 )\n      + PLACED ( 30000 30000 ) {name} ;\n"
        ));
        connections.push(format!("- n_c_{name} ( PIN anchor ) ( c_{name} {pin} ) ;"));
        connections.push(format!("- n_p_{name} ( PIN anchor ) ( PIN p_{name} ) ;"));
    }
    let body = format!(
        "{}\n{}\n{}\n{}\n{}",
        die(40000, 40000),
        components_section(8, &instances),
        pins_section(9, &format!("{anchor}\n{ports}")),
        nets_section(connections.len(), &connections.join("\n")),
        ""
    );
    (library, parse_design(1000, &body))
}

/// The endpoint of the net `net` other than the anchor: its bbox corner.
fn endpoint(report: &metrics::Report, net: &str) -> (i128, i128) {
    let net = report
        .wirelength
        .nets
        .iter()
        .find(|n| n.name == net)
        .unwrap_or_else(|| panic!("net {net}"));
    let bbox = net.bbox.expect("an endpoint");
    assert_eq!(
        (bbox[0].0, bbox[1].0),
        (10000, 10000),
        "the anchor at (5000, 5000)"
    );
    (bbox[2].0, bbox[3].0)
}

/// The representative point of pin P of `asym` at (10000, 20000), in half DBU.
///
/// `P` spans (0.1, 0.2) to (0.6, 1.2) with `ORIGIN` (0.2, 0.3), so its center
/// lies at (0.55, 1.0) from the lower left of the 1.0 by 4.0 box. The box
/// starts at the location whichever way it is oriented; the center moves
/// within it as the orientation turns and mirrors the macro.
const PIN_P: [(Orientation, (i128, i128)); 8] = [
    (Orientation::N, (21100, 42000)),  // (10000 + 550, 20000 + 1000)
    (Orientation::S, (20900, 46000)),  // (11000 - 550, 24000 - 1000)
    (Orientation::W, (26000, 41100)),  // (14000 - 1000, 20000 + 550)
    (Orientation::E, (22000, 40900)),  // (10000 + 1000, 21000 - 550)
    (Orientation::FN, (20900, 42000)), // (11000 - 550, 20000 + 1000)
    (Orientation::FS, (21100, 46000)), // (10000 + 550, 24000 - 1000)
    (Orientation::FW, (22000, 41100)), // (10000 + 1000, 20000 + 550)
    (Orientation::FE, (26000, 40900)), // (14000 - 1000, 21000 - 550)
];

/// The same for the top-level port, whose rectangle spans (-0.1, -0.2) to
/// (0.4, 0.8) about its placement: its center (0.15, 0.3) only rotates.
const PORT: [(Orientation, (i128, i128)); 8] = [
    (Orientation::N, (60300, 60600)),  // (30000 + 150, 30000 + 300)
    (Orientation::S, (59700, 59400)),  // (30000 - 150, 30000 - 300)
    (Orientation::W, (59400, 60300)),  // (30000 - 300, 30000 + 150)
    (Orientation::E, (60600, 59700)),  // (30000 + 300, 30000 - 150)
    (Orientation::FN, (59700, 60600)), // (30000 - 150, 30000 + 300)
    (Orientation::FW, (60600, 60300)), // (30000 + 300, 30000 + 150)
    (Orientation::FS, (60300, 59400)), // (30000 + 150, 30000 - 300)
    (Orientation::FE, (59400, 59700)), // (30000 - 300, 30000 - 150)
];

#[test]
fn pin_p_moves_with_every_orientation() {
    let (library, design) = orientation_design("P");
    let report = evaluate(&library, &design, &grid(1, 1), None).unwrap();
    let mut total = 0;
    for (orientation, expected) in PIN_P {
        let name = spelled(orientation);
        let found = endpoint(&report, &format!("n_c_{name}"));
        assert_eq!(found, expected, "orientation {name}");
        let net = report
            .wirelength
            .nets
            .iter()
            .find(|n| n.name == format!("n_c_{name}"))
            .unwrap();
        assert_eq!(
            (net.pins, net.hpwl.0),
            (2, found.0 - 10000 + found.1 - 10000)
        );
        assert_eq!(
            net.bbox,
            Some([10000, 10000, found.0, found.1].map(metrics::HalfDbu))
        );
        total += net.hpwl.0;
        let port = endpoint(&report, &format!("n_p_{name}"));
        total += report
            .wirelength
            .nets
            .iter()
            .find(|n| n.name == format!("n_p_{name}"))
            .unwrap()
            .hpwl
            .0;
        let _ = port;
    }
    assert_eq!(total, report.total_hpwl().0);
    for (orientation, expected) in PORT {
        let found = endpoint(&report, &format!("n_p_{}", spelled(orientation)));
        assert_eq!(found, expected, "orientation {}", spelled(orientation));
    }
    let of_anchor = |net: &str| {
        report
            .wirelength
            .nets
            .iter()
            .find(|n| n.name == net)
            .unwrap()
            .hpwl
            .0
    };
    assert_eq!(
        of_anchor("anchor_net"),
        0,
        "a singleton net has no wirelength"
    );
    let expected_total: i128 = PIN_P
        .iter()
        .map(|(_, p)| p.0 - 10000 + p.1 - 10000)
        .chain(PORT.iter().map(|(_, p)| p.0 - 10000 + p.1 - 10000))
        .sum();
    assert_eq!(report.total_hpwl().0, expected_total);
}

/// `Q` joins a polygon port with (0.0 .. 0.9, 2.0 .. 2.9) and a rectangle port
/// with (0.0 .. 1.0, 2.5 .. 2.6): the region of both is (0.0, 2.0) to
/// (1.0, 2.9), centered at (0.5, 2.45), or (0.7, 2.75) from the box's lower
/// left after `ORIGIN` (0.2, 0.3).
#[test]
fn a_pin_joins_all_its_ports_and_shapes() {
    let (library, design) = orientation_design("Q");
    let report = evaluate(&library, &design, &grid(1, 1), None).unwrap();
    for (orientation, expected) in [
        (Orientation::N, (21400, 45500)),  // (10000 + 700, 20000 + 2750)
        (Orientation::E, (25500, 40600)),  // (10000 + 2750, 21000 - 700)
        (Orientation::FE, (22500, 40600)), // (14000 - 2750, 21000 - 700)
        (Orientation::FS, (21400, 42500)), // (10000 + 700, 24000 - 2750)
    ] {
        let found = endpoint(&report, &format!("n_c_{}", spelled(orientation)));
        assert_eq!(found, expected, "orientation {}", spelled(orientation));
    }
}

#[test]
fn half_dbu_centers_stay_exact() {
    let library = technology(1000, LIBRARY);
    let body = format!(
        "{}\n{}\n{}\n{}",
        die(4000, 4000),
        components_section(
            2,
            "- u1 odd + PLACED ( 1000 2000 ) N ;\n- u2 even + PLACED ( 2000 2000 ) N ;"
        ),
        pins_section(1, &point_pin("out", "n_out", 3000, 2025)),
        nets_section(
            2,
            "- n_half ( u1 A ) ( u2 A ) ;\n- n_out ( u1 A ) ( PIN out ) ;",
        )
    );
    let design = parse_design(1000, &body);
    let report = evaluate(&library, &design, &grid(1, 1), None).unwrap();
    // u1's center is (1050.5, 2025); u2's is (2050, 2050).
    let net = &report.wirelength.nets[0];
    assert_eq!(
        net.bbox,
        Some([2100 + 1, 4050, 4100, 4100].map(metrics::HalfDbu))
    );
    assert_eq!(net.hpwl.0, (4100 - 2101) + (4100 - 4050));
    assert_eq!(net.hpwl.to_string(), "1024.5");
    // The second net spans (1050.5, 2025) to (3000, 2025): a horizontal segment.
    let net = &report.wirelength.nets[1];
    assert_eq!(net.hpwl.0, 6000 - 2101);
    assert_eq!(net.hpwl.to_string(), "1949.5");
    assert_eq!(report.total_hpwl().0, 2049 + 3899);
    // Two points are joined by one edge, so the Steiner length is the HPWL.
    for net in &report.wirelength.nets {
        assert_eq!((net.steiner, net.steiner_method), (net.hpwl, Method::Exact));
    }
    assert_eq!(report.total_steiner(), report.total_hpwl());
    let json = report.to_json();
    assert!(
        json.contains("\"total_hpwl\":2974,\"total_steiner\":2974,"),
        "{json}"
    );
}

#[test]
fn a_negative_half_dbu_center_keeps_its_sign_in_json() {
    let library = technology(1000, LIBRARY);
    let design = parse_design(
        1000,
        "DIEAREA ( -10 0 ) ( 10 10 ) ;
         PINS 1 ;
         - p + NET n + LAYER m1 ( -1 0 ) ( 0 2 ) + FIXED ( 0 0 ) N ;
         END PINS
         NETS 1 ;
         - n ( PIN p ) ;
         END NETS",
    );
    let report = evaluate(&library, &design, &grid(1, 1), None).unwrap();
    assert_eq!(
        report.wirelength.nets[0].bbox,
        Some([-1, 2, -1, 2].map(metrics::HalfDbu))
    );
    let json = report.to_json();
    assert!(json.contains("\"bbox\":[-0.5,1,-0.5,1]"), "{json}");
}

#[test]
fn empty_singleton_and_invalid_endpoints() {
    let library = technology(1000, LIBRARY);
    let body = format!(
        "{}\n{}\n{}\n{}",
        die(4000, 4000),
        components_section(
            2,
            "- u1 odd + PLACED ( 1000 2000 ) N ;\n- u2 odd + UNPLACED ;"
        ),
        pins_section(
            2,
            &format!(
                "{}\n- dangling + NET n_dangling + LAYER m1 ( 0 0 ) ( 10 10 ) ;",
                point_pin("out", "n_out", 3000, 2025)
            )
        ),
        nets_section(2, "- n_single ( u1 A ) ;\n- n_out ( u1 A ) ( PIN out ) ;")
    );
    let mut design = parse_design(1000, &body);
    design.nets.push(def::Net {
        name: "n_empty".into(),
        connections: vec![],
        purpose: None,
        non_default_rule: None,
        routes: vec![],
    });
    let report = evaluate(&library, &design, &grid(1, 1), None).unwrap();
    let nets = &report.wirelength.nets;
    assert_eq!(
        (
            nets[0].name.as_str(),
            nets[0].hpwl.0,
            nets[0].bbox.is_some()
        ),
        ("n_single", 0, true)
    );
    assert_eq!(
        nets[0].bbox,
        Some([2101, 4050, 2101, 4050].map(metrics::HalfDbu))
    );
    assert_eq!(
        (
            nets[1].name.as_str(),
            nets[1].hpwl.0,
            nets[1].hpwl.to_string()
        ),
        ("n_out", 3899, "1949.5".to_string())
    );
    assert_eq!(
        (nets[2].name.as_str(), nets[2].hpwl.0, nets[2].bbox),
        ("n_empty", 0, None)
    );
    assert_eq!(
        report.total_hpwl().0,
        3899,
        "empty and singleton nets add nothing"
    );
    assert_eq!(
        nets.iter().map(|net| net.steiner.0).collect::<Vec<_>>(),
        [0, 3899, 0],
        "no point or one point is a tree of length zero"
    );
    assert_eq!(report.total_steiner().0, 3899);
    assert_eq!(report.population.regular_nets, 3);
    assert_eq!(report.population.unplaced, 1);
    let mut options = grid(1, 1);
    options.top_nets = 2;
    let report = evaluate(&library, &design, &options, None).unwrap();
    let json = report.to_json();
    assert!(json.contains("\"items\":[{\"name\":\"n_out\",\"pins\":2,\"hpwl\":1949.5,\"steiner\":1949.5,\"steiner_method\":\"exact\",\"class\":\"ungrouped\",\"bbox\":[1050.5,2025,3000,2025]},{\"name\":\"n_empty\",\"pins\":0,\"hpwl\":0,\"steiner\":0,\"steiner_method\":\"exact\",\"class\":\"ungrouped\",\"bbox\":null}]"), "{json}");

    // An unresolved endpoint is an error, never a point at zero.
    design.nets.push(def::Net {
        name: "n_dangling".into(),
        connections: vec![def::Connection::Pin("dangling".into())],
        purpose: None,
        non_default_rule: None,
        routes: vec![],
    });
    let error = evaluate(&library, &design, &grid(1, 1), None).unwrap_err();
    assert_eq!(code_of(&error), vec![Code::PinPortUnplaced]);
    assert_eq!(error.to_string(), "1 diagnostic(s)\nnet n_dangling [pin_port_unplaced]: (PIN dangling): a port of this pin is not placed");

    let body = format!(
        "{}\n{}\n{}\n{}",
        die(4000, 4000),
        components_section(4, "- u1 odd + PLACED ( 1000 2000 ) N ;\n- u2 odd + UNPLACED ;\n- u3 none + FIXED ( 0 0 ) N ;\n- u4 asym + PLACED ( 100 100 ) N ;"),
        pins_section(0, ""),
        nets_section(4, "- a ( u1 nope ) ;\n- b ( PIN nope ) ;\n- c ( nope A ) ;\n- d ( u2 A ) ;")
    );
    let design = parse_design(1000, &body);
    let error = evaluate(&library, &design, &grid(1, 1), None).unwrap_err();
    assert_eq!(
        code_of(&error),
        vec![
            Code::UnknownMacro,
            Code::UnknownPin,
            Code::UnknownTopLevelPin,
            Code::UnknownComponent,
            Code::UnplacedComponent
        ]
    );
    assert_eq!(error.diagnostics[0].subject, "none");
    assert_eq!(error.diagnostics[1].subject, "net a");
    assert!(
        error.diagnostics[4].message.contains("u2 A"),
        "{}",
        error.diagnostics[4]
    );

    // A macro without SIZE has no footprint to bin.
    let library = technology(
        1000,
        "MACRO nosize CLASS CORE ; PIN A PORT LAYER m1 ; RECT 0 0 0.1 0.1 ; END END A END nosize\n",
    );
    let design = parse_design(
        1000,
        &format!(
            "{}\n{}",
            die(4000, 4000),
            components_section(1, "- u nosize + PLACED ( 1000 2000 ) N ;")
        ),
    );
    let error = evaluate(&library, &design, &grid(1, 1), None).unwrap_err();
    assert_eq!(code_of(&error), vec![Code::MacroWithoutSize]);

    // Many defects are bounded: the rest are counted.
    let mut connections = String::new();
    for index in 0..300 {
        connections.push_str(&format!("- n{index} ( PIN nope{index} ) ;\n"));
    }
    let design = parse_design(
        1000,
        &format!("{}\n{}", die(4000, 4000), nets_section(300, &connections)),
    );
    let error = evaluate(&library, &design, &grid(1, 1), None).unwrap_err();
    assert_eq!(error.diagnostics.len(), metrics::MAX_DIAGNOSTICS);
    assert_eq!(error.omitted, 300 - metrics::MAX_DIAGNOSTICS);
    let json = error.to_json();
    assert!(json.ends_with("\"omitted\":200}}"), "{json}");
}

/// A design of four components for the `( * pin )` checks: `u1` and `u2`
/// declare `A`, whose center is (1050.5, 2025) on `u1` and (2050, 2050) on
/// `u2`; `u3` declares `P` and `Q` but not `A`; `u4` declares no pin. Each
/// other argument is the body of its section, or empty.
fn wildcard_design(pins: &str, nets: &str, special: &str) -> def::Design {
    let count = |body: &str| body.lines().filter(|line| !line.trim().is_empty()).count();
    let components = "- u1 odd + PLACED ( 1000 2000 ) N ;\n- u2 even + PLACED ( 2000 2000 ) N ;\n- u3 asym + PLACED ( 100 100 ) N ;\n- u4 small + PLACED ( 0 0 ) N ;";
    let body = [
        die(4000, 4000),
        components_section(4, components),
        pins_section(count(pins), pins),
        nets_section(count(nets), nets),
        format!(
            "SPECIALNETS {} ;\n{special}\nEND SPECIALNETS",
            count(special)
        ),
    ]
    .join("\n");
    parse_design(1000, &body)
}

#[test]
fn a_wildcard_joins_every_component_whose_cell_declares_the_pin() {
    let library = technology(1000, LIBRARY);
    let run = |nets: &str, special: &str| {
        evaluate(
            &library,
            &wildcard_design("", nets, special),
            &grid(1, 1),
            None,
        )
    };
    let of = |report: &metrics::Report, name: &str| {
        let net = report
            .wirelength
            .nets
            .iter()
            .find(|net| net.name == name)
            .unwrap_or_else(|| panic!("net {name}"));
        (net.pins, net.hpwl, net.bbox)
    };
    let half = |value: i128| metrics::HalfDbu(value);
    let u1 = Some([2101, 4050, 2101, 4050].map(half));
    let u2 = Some([4100, 4100, 4100, 4100].map(half));
    let both = Some([2101, 4050, 4100, 4100].map(half));
    let spanning = half((4100 - 2101) + (4100 - 4050));

    // The wildcard copy measures as the explicit one: u3 and u4, whose cells
    // declare no `A`, are not joined.
    let explicit = run("- n ( u1 A ) ( u2 A ) ;", "").unwrap();
    let wildcard = run("- n ( * A ) ;", "").unwrap();
    assert_eq!(wildcard.wirelength, explicit.wirelength);
    assert_eq!(of(&wildcard, "n"), (2, spanning, both));
    assert_eq!(wildcard.total_hpwl(), spanning);
    assert_eq!(wildcard.total_steiner(), explicit.total_steiner());

    // A pin the net names outright is not counted twice.
    let pin = point_pin("p", "n", 3000, 3000);
    let mixed = wildcard_design(&pin, "- n ( PIN p ) ( u1 A ) ( * A ) ;", "");
    let mixed = evaluate(&library, &mixed, &grid(1, 1), None).unwrap();
    let explicit = wildcard_design(&pin, "- n ( PIN p ) ( u1 A ) ( u2 A ) ;", "");
    let explicit = evaluate(&library, &explicit, &grid(1, 1), None).unwrap();
    assert_eq!(mixed.wirelength, explicit.wirelength);
    assert_eq!(
        of(&mixed, "n"),
        (3, half(5849), Some([2101, 4050, 6000, 6000].map(half)))
    );

    // A pin another net names outright is not added by the wildcard, whether
    // that net is regular or special.
    let split = run("- n ( * A ) ;\n- m ( u1 A ) ;", "").unwrap();
    assert_eq!(of(&split, "n"), (1, half(0), u2));
    assert_eq!(of(&split, "m"), (1, half(0), u1));
    let split = run("- n ( * A ) ;", "- v ( u1 A ) ;").unwrap();
    assert_eq!(of(&split, "n"), (1, half(0), u2));

    // A wildcard that adds nothing, every component that has the pin being
    // named outright, joins no endpoint and is no error.
    let redundant = run("- n ( * A ) ;\n- m ( u1 A ) ( u2 A ) ;", "").unwrap();
    assert_eq!(of(&redundant, "n"), (0, half(0), None));

    // A wildcard no component's cell declares is reported, never dropped.
    let error = run("- n ( * NOPE ) ;", "").unwrap_err();
    assert_eq!(code_of(&error), vec![Code::UnknownPin]);
    assert_eq!(error.diagnostics[0].subject, "net n");
    assert_eq!(
        error.diagnostics[0].message,
        "(* NOPE): no component of the design has this pin"
    );
}

/// The design of the density checks: a 20 by 10 DBU die in two 10 by 10 bins.
fn density_design(extra: &str) -> def::Design {
    let base = "- a small + PLACED ( 0 0 ) N ;\n- b big + PLACED ( 10 0 ) N ;";
    let body = format!(
        "{}\n{}",
        die(20, 10),
        components_section(2 + extra.lines().count(), &format!("{base}\n{extra}"))
    );
    parse_design(1000, &body)
}

fn utilization(report: &metrics::Report) -> Vec<f64> {
    report
        .density
        .bins
        .iter()
        .map(|b| b.utilization())
        .collect()
}

#[test]
fn two_equal_bins_report_half_and_full_utilization() {
    let library = technology(1000, LIBRARY);
    let design = density_design("");
    let report = evaluate(&library, &design, &grid(2, 1), None).unwrap();
    assert_eq!(utilization(&report), vec![0.5, 1.0]);
    let bins = &report.density.bins;
    assert_eq!(
        (bins[0].area, bins[0].movable, bins[0].immutable),
        (100, 50, 0)
    );
    assert_eq!(
        (bins[1].area, bins[1].movable, bins[1].immutable),
        (100, 100, 0)
    );
    let mut histogram = vec![0; HISTOGRAM_BUCKETS];
    histogram[5] = 1;
    histogram[10] = 1;
    assert_eq!(report.density.histogram, histogram);
    assert_eq!(
        (report.population.movable, report.population.components),
        (2, 2)
    );
    assert_eq!(
        (
            report.density.outside_movable,
            report.density.outside_immutable
        ),
        (0, 0)
    );
    let json = report.to_json();
    assert!(json.contains("\"utilization\":[0.5,1]"), "{json}");
    assert!(
        json.contains("\"bin_width\":[10,10],\"bin_height\":[10]"),
        "{json}"
    );
}

#[test]
fn large_area_histogram_keeps_exact_decile_boundaries() {
    let mut library = technology(
        1000,
        "MACRO wide SIZE 5000000000000000 BY 500000000000000 ; END wide",
    );
    let width = 5_000_000_000_000_000_000;
    let body = die(width, width);
    let empty = parse_design(1000, &body);
    let report = evaluate(&library, &empty, &grid(1, 1), None).unwrap();
    assert_eq!(report.density.bins[0].area, i128::from(width).pow(2));
    assert_eq!(report.density.histogram[0], 1);

    let design = parse_design(
        1000,
        &format!(
            "{body}\n{}",
            components_section(1, "- a wide + PLACED ( 0 0 ) N ;")
        ),
    );
    let report = evaluate(&library, &design, &grid(1, 1), None).unwrap();
    assert_eq!(report.density.histogram[1], 1);
    // A single DBU off the footprint height puts it just below 10%.
    library.macros[0].size = Some((width, width / 10 - 1));
    let report = evaluate(&library, &design, &grid(1, 1), None).unwrap();
    assert_eq!(report.density.histogram[0], 1);
    assert_eq!(report.density.histogram[1], 0);
}

#[test]
fn density_reports_footprint_and_combined_area_overflow() {
    let library = technology(
        1000,
        "MACRO huge SIZE 9223372036854775.807 BY 9223372036854775.807 ; END huge",
    );
    let design = parse_design(
        20_000,
        &format!(
            "{}\n{}",
            die(10, 10),
            components_section(1, "- a huge + PLACED ( 0 0 ) N ;")
        ),
    );
    let error = evaluate(&library, &design, &grid(1, 1), None).unwrap_err();
    assert_eq!(code_of(&error), vec![Code::Overflow]);

    // The bins and each population's total fit individually. Their combined
    // occupied area over both bins cannot be written as an i128.
    let design = parse_design(
        1000,
        "DIEAREA ( -9223372036854775807 0 ) ( 9223372036854775807 9223372036854775807 ) ;
         COMPONENTS 3 ;
         - a huge + PLACED ( -9223372036854775807 0 ) N ;
         - b huge + FIXED ( 0 0 ) N ;
         - c huge + FIXED ( 0 0 ) N ;
         END COMPONENTS",
    );
    let error = evaluate(&library, &design, &grid(2, 1), None).unwrap_err();
    assert_eq!(code_of(&error), vec![Code::Overflow]);
}

#[test]
fn density_counts_overlaps_clips_edges_and_separates_fixed() {
    let library = technology(1000, LIBRARY);
    let extra = "- x cross + PLACED ( 7 6 ) N ;\n- f big + FIXED ( 0 0 ) N ;\n- o small + PLACED ( 0 0 ) N ;\n- e big + PLACED ( 15 5 ) N ;\n- out small + PLACED ( 30 0 ) N ;\n- u small + UNPLACED ;";
    let design = density_design(extra);
    let report = evaluate(&library, &design, &grid(2, 1), None).unwrap();
    let bins = &report.density.bins;
    // a (50) + the left 3 by 4 of x (12) + o (50) in the left bin; b (100) +
    // the right 3 by 4 of x (12) + the inside 5 by 5 of e (25) in the right.
    assert_eq!((bins[0].movable, bins[0].immutable), (112, 100));
    assert_eq!((bins[1].movable, bins[1].immutable), (137, 0));
    assert_eq!(utilization(&report), vec![2.12, 1.37]);
    // e loses 75 of its 100 to the edge, and all 50 of out lies outside.
    assert_eq!(
        (
            report.density.outside_movable,
            report.density.outside_immutable
        ),
        (125, 0)
    );
    // Every footprint's area is in a bin or outside: 474 in all, of which
    // 374 is movable and 100 fixed.
    let inside: i128 = bins.iter().map(|b| b.occupied()).sum();
    assert_eq!(inside + 125, 474);
    let movable: i128 = bins.iter().map(|b| b.movable).sum();
    assert_eq!(movable + 125, 374);
    let mut histogram = vec![0; HISTOGRAM_BUCKETS];
    histogram[10] = 2;
    assert_eq!(report.density.histogram, histogram);
    assert_eq!(
        (
            report.population.movable,
            report.population.fixed,
            report.population.cover,
            report.population.unplaced
        ),
        (6, 1, 0, 1)
    );
    assert_eq!(
        report.operations.footprint_bin_visits,
        1 + 1 + 2 + 1 + 1 + 1
    );
}

#[test]
fn an_oriented_footprint_swaps_its_axes() {
    let library = technology(1000, LIBRARY);
    let body = format!(
        "{}\n{}",
        die(10, 10),
        components_section(
            2,
            "- n flat + PLACED ( 1 1 ) N ;\n- w flat + PLACED ( 5 5 ) W ;"
        )
    );
    let design = parse_design(1000, &body);
    let report = evaluate(&library, &design, &grid(10, 10), None).unwrap();
    let occupied = |x: usize, y: usize| report.density.bins[y * 10 + x].movable;
    // North: 8 wide and 3 tall from (1000, 1000). West: 3 wide and 8 tall.
    for y in 0..10 {
        for x in 0..10 {
            let north = (1..9).contains(&x) && (1..4).contains(&y);
            let west = (5..8).contains(&x) && (5..10).contains(&y);
            assert_eq!(
                occupied(x, y),
                i128::from(u8::from(north) + u8::from(west)),
                "bin {x},{y}"
            );
        }
    }
}

#[test]
fn the_envelope_is_the_die_or_an_option_and_never_a_polygon() {
    let library = technology(1000, LIBRARY);
    let design = parse_design(
        1000,
        &format!(
            "DIEAREA ( 0 0 ) ( 3000 0 ) ( 3000 2000 ) ( 0 2000 ) ;\n{}",
            components_section(1, "- a small + PLACED ( 0 0 ) N ;")
        ),
    );
    let report = evaluate(&library, &design, &grid(1, 1), None).unwrap();
    assert_eq!(report.envelope, Envelope::new(0, 0, 3000, 2000));
    assert_eq!(report.envelope_source, metrics::EnvelopeSource::Die);

    let polygon =
        "DIEAREA ( 0 0 ) ( 3000 0 ) ( 3000 1000 ) ( 1000 1000 ) ( 1000 2000 ) ( 0 2000 ) ;";
    let design = parse_design(
        1000,
        &format!(
            "{polygon}\n{}",
            components_section(1, "- a small + PLACED ( 0 0 ) N ;")
        ),
    );
    let error = evaluate(&library, &design, &grid(1, 1), None).unwrap_err();
    assert_eq!(code_of(&error), vec![Code::PolygonalDieUnsupported]);
    let mut options = grid(1, 1);
    options.envelope = Some(Envelope::new(0, 0, 3000, 2000));
    let report = evaluate(&library, &design, &options, None).unwrap();
    assert_eq!(report.envelope_source, metrics::EnvelopeSource::Option);

    let design = parse_design(
        1000,
        &components_section(1, "- a small + PLACED ( 0 0 ) N ;"),
    );
    let error = evaluate(&library, &design, &grid(1, 1), None).unwrap_err();
    assert_eq!(code_of(&error), vec![Code::MissingEnvelope]);
    let mut options = grid(1, 1);
    options.envelope = Some(Envelope::new(5, 0, 5, 5));
    let error = evaluate(&library, &design, &options, None).unwrap_err();
    assert_eq!(code_of(&error), vec![Code::InvalidEnvelope]);

    // An outline without area is an envelope without area, which the grid
    // refuses: at the origin when the outline has no point at all.
    for (points, subject) in [
        (vec![], "(0 0) (0 0)"),
        (vec![(5, 7)], "(5 7) (5 7)"),
        (vec![(5, 7), (5, 7)], "(5 7) (5 7)"),
    ] {
        let mut outline = design.clone();
        outline.die_area = Some(def::DieArea { points });
        let error = evaluate(&library, &outline, &grid(1, 1), None).unwrap_err();
        assert_eq!(code_of(&error), vec![Code::InvalidEnvelope], "{subject}");
        assert_eq!(error.diagnostics[0].subject, subject);
    }
}

#[test]
fn wide_rectangular_die_and_rudy_use_the_full_coordinate_range() {
    let library = technology(1000, LIBRARY);
    let die = "DIEAREA ( -5000000000000000000 0 ) ( -5000000000000000000 10 )
                       ( 0 10 ) ( 5000000000000000000 10 ) ( 5000000000000000000 0 ) ;";
    let design = parse_design(1000, die);
    let report = evaluate(&library, &design, &grid(1, 1), None).unwrap();
    assert_eq!(report.density.bins[0].area, 100_000_000_000_000_000_000);

    let (lo, hi) = (i64::MIN, i64::MAX);
    let die = format!("DIEAREA ( {lo} {lo} ) ( {hi} {lo} ) ( {hi} {hi} ) ( {lo} {hi} ) ;");
    let pins = [point_pin("a", "n", lo, lo), point_pin("b", "n", hi, hi)].join("\n");
    let body = format!(
        "{die}\n{}\n{}",
        pins_section(2, &pins),
        nets_section(1, "- n ( PIN a ) ( PIN b ) ;")
    );
    let design = parse_design(1000, &body);
    let error = evaluate(&library, &design, &grid(1, 1), None).unwrap_err();
    assert_eq!(code_of(&error), vec![Code::Overflow]);
    // Individual areas fit with two rows. The RUDY intersection area in
    // half-DBU units still exceeds i128, but both wire lengths are finite.
    let report = evaluate(&library, &design, &grid(1, 2), None).unwrap();
    let span = i128::from(hi) - i128::from(lo);
    assert_eq!(report.total_hpwl().0, 4 * span);
    assert!(close(report.rudy.horizontal_demand_total, span as f64));
    assert!(close(report.rudy.vertical_demand_total, span as f64));
}

/// `current` and `reference` share the component names; each line of a
/// body places `small` instances.
fn displaced(current: &str, reference: &str) -> Result<metrics::Report, MetricsError> {
    let library = technology(1000, LIBRARY);
    let count = |body: &str| body.lines().count();
    let make = |body: &str| {
        parse_design(
            1000,
            &format!(
                "{}\n{}",
                die(100000, 100000),
                components_section(count(body), body)
            ),
        )
    };
    let current = make(current);
    let reference = Reference::from_design(&make(reference)).unwrap();
    evaluate(&library, &current, &grid(1, 1), Some(&reference))
}

#[test]
fn displacement_reports_mean_p95_and_max() {
    let report = displaced(
        "- m1 small + PLACED ( 1 1 ) N ;\n- m2 small + PLACED ( 4 1 ) N ;\n- m3 small + PLACED ( 4 5 ) N ;\n- f small + FIXED ( 9 9 ) N ;",
        "- m1 small + PLACED ( 1 1 ) N ;\n- m2 small + PLACED ( 1 1 ) N ;\n- m3 small + PLACED ( 1 1 ) N ;",
    )
    .unwrap();
    let displacement = report.displacement.unwrap();
    assert_eq!(
        displacement.count, 3,
        "the fixed obstacle has no displacement"
    );
    assert_eq!(displacement.l1_sum, 10);
    assert!(close(displacement.mean.unwrap(), 10.0 / 3.0));
    assert_eq!((displacement.p95, displacement.max), (Some(7), Some(7)));
    assert!(report
        .to_json()
        .contains("\"mean\":3.3333333333333335,\"p95\":7,\"max\":7"));

    // Nearest rank: of twenty values, the 19th is the 95th percentile.
    let mut current = String::new();
    let mut reference = String::new();
    for index in 0..20 {
        current.push_str(&format!(
            "- m{index} small + PLACED ( {} 0 ) N ;\n",
            1 + index
        ));
        reference.push_str(&format!("- m{index} small + PLACED ( 1 0 ) N ;\n"));
    }
    let report = displaced(&current, &reference).unwrap();
    let displacement = report.displacement.unwrap();
    assert_eq!((displacement.count, displacement.l1_sum), (20, 190));
    assert_eq!((displacement.p95, displacement.max), (Some(18), Some(19)));
}

#[test]
fn displacement_without_a_reference_or_without_movable_components() {
    let library = technology(1000, LIBRARY);
    let design = parse_design(
        1000,
        &format!(
            "{}\n{}",
            die(10000, 10000),
            components_section(1, "- m1 small + PLACED ( 1000 1000 ) N ;")
        ),
    );
    let report = evaluate(&library, &design, &grid(1, 1), None).unwrap();
    assert_eq!(report.displacement, None);
    assert!(report.to_json().contains("\"displacement\":null"));

    let fixed = "- f small + FIXED ( 1000 1000 ) N ;";
    let reference = Reference::from_design(&design).unwrap();
    let design_fixed = parse_design(
        1000,
        &format!("{}\n{}", die(10000, 10000), components_section(1, fixed)),
    );
    let report = evaluate(&library, &design_fixed, &grid(1, 1), Some(&reference)).unwrap();
    assert_eq!(
        report.displacement,
        Some(metrics::Displacement {
            count: 0,
            l1_sum: 0,
            mean: None,
            p95: None,
            max: None,
        })
    );
    assert!(report
        .to_json()
        .contains("\"count\":0,\"l1_sum\":0,\"mean\":null,\"p95\":null,\"max\":null"));

    // A movable component the reference does not place is an error.
    let error = displaced(
        "- m1 small + PLACED ( 1 1 ) N ;\n- m2 small + PLACED ( 2 2 ) N ;",
        "- m1 small + PLACED ( 1 1 ) N ;\n- m2 small + UNPLACED ;",
    )
    .unwrap_err();
    assert_eq!(code_of(&error), vec![Code::MissingReference]);
    assert_eq!(error.diagnostics[0].subject, "m2");

    // A reference in other units is an error; a duplicate name too.
    let other = parse_design(
        2000,
        &format!(
            "{}\n{}",
            die(20000, 20000),
            components_section(1, "- m1 small + PLACED ( 1000 1000 ) N ;")
        ),
    );
    let error = evaluate(
        &library,
        &design,
        &grid(1, 1),
        Some(&Reference::from_design(&other).unwrap()),
    )
    .unwrap_err();
    assert_eq!(code_of(&error), vec![Code::ReferenceScaleMismatch]);
    let duplicate = parse_design(
        1000,
        &format!(
            "{}\n{}",
            die(10000, 10000),
            components_section(
                2,
                "- m1 small + PLACED ( 1000 1000 ) N ;\n- m1 small + PLACED ( 2000 2000 ) N ;"
            )
        ),
    );
    let error = Reference::from_design(&duplicate).unwrap_err();
    assert_eq!(code_of(&error), vec![Code::DuplicateComponent]);
    let error = evaluate(&library, &duplicate, &grid(1, 1), None).unwrap_err();
    assert_eq!(code_of(&error), vec![Code::DuplicateComponent]);
}

#[test]
fn evaluator_rejects_duplicate_macros_used_by_components() {
    let mut library = technology(1000, "MACRO B SIZE 0.005 BY 0.010 ; END B");
    let mut wider = library.macros[0].clone();
    wider.size = Some((10, 10));
    library.macros.push(wider);

    let mut design = parse_design(
        1000,
        "DIEAREA ( 0 0 ) ( 20 10 ) ;
         COMPONENTS 1 ; - a B + PLACED ( 0 0 ) N ; END COMPONENTS",
    );
    let options = grid(2, 1);
    for _ in 0..2 {
        let error = evaluate(&library, &design, &options, None).unwrap_err();
        assert_eq!(code_of(&error), [Code::DuplicateMacro]);
        assert_eq!(error.diagnostics[0].subject, "B");
        library.macros.reverse();
    }

    design.components.clear();
    evaluate(&library, &design, &options, None).unwrap();
}

#[test]
fn reference_coordinates_require_a_def_scale() {
    let mut design = parse_design(
        2000,
        &components_section(1, "- m small + PLACED ( 20 20 ) N ;"),
    );
    design.scale = None;
    let error = Reference::from_design(&design).unwrap_err();
    assert_eq!(code_of(&error), vec![Code::MissingDefScale]);
    assert_eq!(error.diagnostics[0].subject, "reference");

    design.components[0].placement = Placement::Unplaced;
    assert_eq!(
        Reference::from_design(&design).unwrap(),
        Reference::default()
    );
}

/// The RUDY design: a 10 by 20 die in columns of 4, 3 and 3 and two rows of
/// 10, with the nets of the demand checks.
fn rudy_design(tracks: &str) -> (Technology, def::Design) {
    let library = technology(1000, LIBRARY);
    let ports = [
        point_pin("a0", "box", 0, 0),
        point_pin("a1", "box", 10, 20),
        point_pin("b0", "row", 0, 5),
        point_pin("b1", "row", 10, 5),
        point_pin("c0", "column", 5, 0),
        point_pin("c1", "column", 5, 20),
        point_pin("d0", "point", 3, 3),
        point_pin("d1", "point", 3, 3),
        point_pin("e0", "clip_row", -5, 3),
        point_pin("e1", "clip_row", 5, 3),
        point_pin("f0", "clip_box", -4, -4),
        point_pin("f1", "clip_box", 4, 4),
    ]
    .join("\n");
    let nets = ["box", "row", "column", "point", "clip_row", "clip_box"]
        .into_iter()
        .enumerate()
        .map(|(index, name)| {
            let letter = (b'a' + index as u8) as char;
            format!("- {name} ( PIN {letter}0 ) ( PIN {letter}1 ) ;")
        })
        .collect::<Vec<_>>()
        .join("\n");
    let body = format!(
        "{}\n{}\n{}",
        die(10, 20),
        pins_section(12, &ports),
        nets_section(6, &nets)
    );
    let body = format!("{body}\n{tracks}");
    (library, parse_design(1000, &body))
}

fn demand(report: &metrics::Report) -> (Vec<f64>, Vec<f64>) {
    (
        report.rudy.horizontal_demand.clone(),
        report.rudy.vertical_demand.clone(),
    )
}

#[test]
fn rudy_integrates_to_the_box_extents_and_conserves() {
    let (library, design) = rudy_design("");
    let report = evaluate(&library, &design, &grid(3, 2), None).unwrap();
    // Index = y * 3 + x. The whole-die box spreads 10 horizontally and 20
    // vertically; `row` adds its 10 to the lower row; `column` its 20 to the
    // middle column; the clipped row keeps the 5 inside; the clipped box
    // keeps 2 in the lower left; the point box adds nothing.
    // half the column width horizontally, the column width vertically.
    let expected_horizontal = [
        2.0 + 4.0 + 4.0 + 2.0,
        1.5 + 3.0 + 1.0,
        1.5 + 3.0,
        2.0,
        1.5,
        1.5,
    ];
    let expected_vertical = [4.0 + 2.0, 3.0 + 10.0, 3.0, 4.0, 3.0 + 10.0, 3.0];
    let (horizontal, vertical) = demand(&report);
    for (bin, (h, v)) in horizontal.iter().zip(&vertical).enumerate() {
        assert!(
            close(*h, expected_horizontal[bin]),
            "horizontal bin {bin}: {h}"
        );
        assert!(close(*v, expected_vertical[bin]), "vertical bin {bin}: {v}");
    }
    let horizontal_total: f64 = horizontal.iter().sum();
    let vertical_total: f64 = vertical.iter().sum();
    assert!(close(horizontal_total, 10.0 + 10.0 + 5.0 + 2.0));
    assert!(close(vertical_total, 20.0 + 20.0 + 2.0));
    assert!(close(report.rudy.horizontal_demand_total, horizontal_total));
    assert!(close(report.rudy.vertical_demand_total, vertical_total));
    assert_eq!(report.rudy.horizontal_supply_total, 0);
    assert!(report.rudy.hotspots.iter().all(|h| h.ratio.is_none()));
    assert_eq!(report.rudy.hotspot_total, 12);

    // Finer, unequal bins conserve just the same: four columns of 2, 3, 2, 3.
    let report = evaluate(&library, &design, &grid(4, 3), None).unwrap();
    assert!(close(report.rudy.horizontal_demand_total, 27.0));
    assert!(close(report.rudy.vertical_demand_total, 42.0));
}

#[test]
fn track_supply_counts_coordinates_once_and_owns_boundaries() {
    let (library, design) = rudy_design("");
    let report = evaluate(&library, &design, &grid(1, 1), None).unwrap();
    assert_eq!(report.rudy.horizontal_supply, vec![0]);

    // Two horizontal tracks cross the 10 by 10 bin, one at 5 and one on its
    // upper boundary, which the last row keeps.
    let tracks = "TRACKS Y 5 DO 2 STEP 5 LAYER m1 ;";
    let library = technology(1000, LIBRARY);
    let design = parse_design(1000, &format!("{}\n{}", die(10, 10), tracks));
    let report = evaluate(&library, &design, &grid(1, 1), None).unwrap();
    assert_eq!(report.rudy.horizontal_supply, vec![20]);
    assert_eq!(report.rudy.vertical_supply, vec![0]);
    // In two rows of 5, the boundary track belongs to the upper row, so the
    // lower row has none and the upper row two, each as long as the bin.
    let report = evaluate(&library, &design, &grid(1, 2), None).unwrap();
    assert_eq!(report.rudy.horizontal_supply, vec![0, 20]);
    // The same statement in two columns of 5 changes nothing.
    let report = evaluate(&library, &design, &grid(2, 1), None).unwrap();
    assert_eq!(report.rudy.horizontal_supply, vec![10, 10]);

    let (library, design) = rudy_design(
        "TRACKS Y 5 DO 2 STEP 5 LAYER m1 ;\n\
         TRACKS X 1 DO 4 STEP 2 LAYER m2 ;\n\
         TRACKS X 1 DO 4 STEP 2 LAYER m2 ;\n\
         TRACKS X 2 DO 4 STEP 4 LAYER m2 ;\n\
         TRACKS X 1 DO 4 STEP 2 LAYER m4 ;\n\
         TRACKS Y 0 DO 2 STEP 5 LAYER nosuch ;\n\
         TRACKS Y 0 DO 2 STEP 5 LAYER m2 ;\n\
         TRACKS Y 0 DO 2 STEP 5 LAYER m3 ;\n\
         TRACKS X 0 DO 2 STEP 5 LAYER cut1 ;",
    );
    let report = evaluate(&library, &design, &grid(3, 2), None).unwrap();
    // One horizontal track per row (5, then 10 on the boundary), times width.
    assert_eq!(report.rudy.horizontal_supply, vec![4, 3, 3, 4, 3, 3]);
    // m2 holds {1, 2, 3, 5, 6, 7, 10} once each and m4 {1, 3, 5, 7}: columns
    // hold 3 + 2, 2 + 1 and 2 + 1 tracks, times height.
    assert_eq!(report.rudy.vertical_supply, vec![50, 30, 30, 50, 30, 30]);
    assert_eq!(report.rudy.track_statements, 9);
    assert_eq!(report.rudy.layer_entries, 9);
    let unsupported = &report.rudy.unsupported;
    assert_eq!(
        unsupported.iter().map(|u| u.statement).collect::<Vec<_>>(),
        vec![5, 6, 7, 8]
    );
    assert_eq!(
        unsupported[0].reason,
        "the LEF library declares no layer of this name"
    );
    assert_eq!(
        unsupported[1].reason,
        "the TRACKS axis contradicts the layer direction"
    );
    assert_eq!(
        unsupported[2].reason,
        "diagonal layer directions are not supported"
    );
    assert_eq!(unsupported[3].reason, "the layer is not a routing layer");
}

#[test]
fn track_supply_keeps_single_point_intersections() {
    let library = technology(1000, LIBRARY);
    let steps = [
        10007, 10009, 10037, 10039, 10061, 10067, 10069, 10079, 10091, 10093,
    ];
    let mut body = die(10, 20_000);
    for step in steps {
        body.push_str(&format!("\nTRACKS Y 0 DO 2 STEP {step} LAYER m1 ;"));
    }
    let design = parse_design(1000, &body);
    let report = evaluate(&library, &design, &grid(1, 1), None).unwrap();
    assert_eq!(report.rudy.horizontal_supply, vec![110]);
}

#[test]
fn disjoint_track_grids_do_not_exhaust_the_overlap_limit() {
    let library = technology(1000, LIBRARY);
    let mut body = die(10, 40);
    for start in (0..=36).step_by(3) {
        body.push_str(&format!("\nTRACKS Y {start} DO 2 STEP 1 LAYER m1 ;"));
    }
    let design = parse_design(1000, &body);
    let report = evaluate(&library, &design, &grid(1, 1), None).unwrap();
    assert_eq!(report.rudy.horizontal_supply, vec![260]);

    // Interleaved grids can also be disjoint. Each column gets 13 tracks.
    let mut body = die(26, 10);
    for start in 0..13 {
        body.push_str(&format!("\nTRACKS X {start} DO 2 STEP 13 LAYER m2 ;"));
    }
    // One grid shares 0 and 13 with the first grid and adds 26 on the die edge.
    body.push_str("\nTRACKS X 0 DO 3 STEP 13 LAYER m2 ;");
    let design = parse_design(1000, &body);
    let report = evaluate(&library, &design, &grid(2, 1), None).unwrap();
    assert_eq!(report.rudy.vertical_supply, vec![130, 140]);
}

#[test]
fn too_many_overlapping_track_grids_return_an_unsupported_diagnostic() {
    let library = technology(1000, LIBRARY);
    let mut body = die(10, 20_000);
    for step in 1..=13 {
        body.push_str(&format!("\nTRACKS Y 0 DO 2 STEP {step} LAYER m1 ;"));
    }
    let design = parse_design(1000, &body);
    let error = evaluate(&library, &design, &grid(1, 1), None).unwrap_err();
    assert_eq!(
        error.diagnostics[0].code.as_str(),
        "unsupported_track_overlap"
    );
    assert_eq!(error.diagnostics[0].subject, "m1");
    assert_eq!(error.diagnostics.len(), 1);
}

#[test]
fn total_track_length_overflow_is_reported() {
    let library = technology(1000, LIBRARY);
    let design = parse_design(
        1000,
        "DIEAREA ( -9223372036854775808 -9223372036854775808 )
                  ( 9223372036854775807 9223372036854775807 ) ;
         TRACKS Y -9223372036854775808 DO 9223372036854775807 STEP 1 LAYER m1 ;
         TRACKS Y 0 DO 9223372036854775807 STEP 1 LAYER m1 ;",
    );
    let error = evaluate(&library, &design, &grid(1, 2), None).unwrap_err();
    assert_eq!(code_of(&error), vec![Code::Overflow]);
    assert_eq!(error.diagnostics[0].subject, "horizontal track supply");
}

#[test]
fn hotspots_rank_zero_supply_first_then_ratio_then_place() {
    let library = technology(1000, LIBRARY);
    let ports = [
        point_pin("l0", "left", 0, 0),
        point_pin("l1", "left", 5, 10),
        point_pin("r0", "right", 5, 0),
        point_pin("r1", "right", 10, 10),
    ]
    .join("\n");
    let body = format!(
        "{}\n{}\n{}\n{}",
        die(10, 10),
        pins_section(4, &ports),
        nets_section(
            2,
            "- left ( PIN l0 ) ( PIN l1 ) ;\n- right ( PIN r0 ) ( PIN r1 ) ;"
        ),
        "TRACKS Y 5 DO 1 STEP 5 LAYER m1 ;"
    );
    let design = parse_design(1000, &body);
    let mut options = grid(2, 1);
    options.top_hotspots = 3;
    let report = evaluate(&library, &design, &options, None).unwrap();
    // Each half carries 5 horizontal and 10 vertical demand on 5 of supply
    // horizontally and none vertically.
    let places = |report: &metrics::Report| {
        report
            .rudy
            .hotspots
            .iter()
            .map(|h| (h.x, h.y, h.direction))
            .collect::<Vec<_>>()
    };
    assert_eq!(report.rudy.hotspot_total, 4);
    assert_eq!(report.rudy.hotspots.len(), 3);
    assert_eq!(
        places(&report),
        vec![
            (0, 0, Direction::Vertical),
            (1, 0, Direction::Vertical),
            (0, 0, Direction::Horizontal)
        ]
    );
    let options = grid(2, 1);
    let report = evaluate(&library, &design, &options, None).unwrap();
    assert_eq!(
        places(&report),
        vec![
            (0, 0, Direction::Vertical),
            (1, 0, Direction::Vertical),
            (0, 0, Direction::Horizontal),
            (1, 0, Direction::Horizontal)
        ]
    );
    assert_eq!(report.rudy.hotspots[2].ratio, Some(1.0));
    assert_eq!(report.rudy.hotspots[0].ratio, None);
    assert!(report.to_json().contains("\"ratio\":null"));
}

#[test]
fn limits_and_grid_bounds_are_enforced_and_only_bound_the_details() {
    let (library, design) = orientation_design("P");
    let baseline = evaluate(&library, &design, &grid(1, 1), None).unwrap();
    let mut options = grid(1, 1);
    for limit in [0, MAX_DETAIL_LIMIT] {
        options.top_hotspots = limit;
        options.top_nets = limit;
        let report = evaluate(&library, &design, &options, None).unwrap();
        assert_eq!(report.total_hpwl(), baseline.total_hpwl());
        let json = report.to_json();
        let nets = report.wirelength.nets.len().min(limit);
        assert!(
            json.contains(&format!(
                "\"nets\":{{\"total\":17,\"returned\":{nets},\"omitted\":{}",
                17 - nets
            )),
            "{json}"
        );
        assert_eq!(json.matches("\"name\":\"n_c_").count(), nets.min(8));
    }
    options.top_hotspots = MAX_DETAIL_LIMIT + 1;
    let error = evaluate(&library, &design, &options, None).unwrap_err();
    assert_eq!(code_of(&error), vec![Code::LimitOutOfRange]);
    options.top_hotspots = 1;
    options.top_nets = MAX_DETAIL_LIMIT + 1;
    let error = evaluate(&library, &design, &options, None).unwrap_err();
    assert_eq!(code_of(&error), vec![Code::LimitOutOfRange]);
    assert_eq!(error.diagnostics[0].subject, "--top_nets");
    for (columns, rows) in [(0, 1), (257, 1), (1, 0), (1, 257)] {
        let error = evaluate(&library, &design, &grid(columns, rows), None).unwrap_err();
        assert_eq!(
            code_of(&error),
            vec![Code::GridOutOfRange],
            "{columns}x{rows}"
        );
    }
    let fine = evaluate(&library, &design, &grid(256, 256), None).unwrap();
    assert_eq!(fine.density.bins.len(), 65536);
    let (library, design) = rudy_design("");
    let error = evaluate(&library, &design, &grid(2001, 1), None).unwrap_err();
    assert_eq!(code_of(&error), vec![Code::GridOutOfRange]);
    let error = evaluate(&library, &design, &grid(11, 1), None).unwrap_err();
    assert_eq!(code_of(&error), vec![Code::ZeroAreaBin]);
}

/// The top nets come in descending wirelength, ties by name.
#[test]
fn top_nets_are_ranked_by_wirelength_then_name() {
    let library = technology(1000, LIBRARY);
    let ports = [
        point_pin("p0", "zeta", 0, 0),
        point_pin("p1", "zeta", 1, 0),
        point_pin("q0", "alpha", 0, 5),
        point_pin("q1", "alpha", 1, 5),
        point_pin("r0", "mid", 0, 9),
        point_pin("r1", "mid", 3, 9),
    ]
    .join("\n");
    let body = format!(
        "{}\n{}\n{}",
        die(10, 10),
        pins_section(6, &ports),
        nets_section(3, "- zeta ( PIN p0 ) ( PIN p1 ) ;\n- alpha ( PIN q0 ) ( PIN q1 ) ;\n- mid ( PIN r0 ) ( PIN r1 ) ;")
    );
    let design = parse_design(1000, &body);
    let mut options = grid(1, 1);
    options.top_nets = 2;
    let report = evaluate(&library, &design, &options, None).unwrap();
    let json = report.to_json();
    assert!(
        json.contains("\"items\":[{\"name\":\"mid\",\"pins\":2,\"hpwl\":3,\"steiner\":3,\"steiner_method\":\"exact\",\"class\":\"ungrouped\",\"bbox\":[0,9,3,9]},{\"name\":\"alpha\""),
        "{json}"
    );
    assert!(
        json.contains("\"total\":3,\"returned\":2,\"omitted\":1"),
        "{json}"
    );
    options.top_nets = 0;
    let report = evaluate(&library, &design, &options, None).unwrap();
    assert!(report
        .to_json()
        .contains("\"total\":3,\"returned\":0,\"omitted\":3,\"items\":[]"));
}

/// The pin positions of a net of five: two half-DBU cell pins on the left,
/// two pins on the right and one between. Its minimum tree is both sides of
/// that box and a bar between them through the fifth pin.
#[test]
fn steiner_lengths_keep_half_dbu_and_join_the_report() {
    let library = technology(1000, LIBRARY);
    let ports = [
        point_pin("c", "n_h", 3000, 1025),
        point_pin("d", "n_h", 3000, 2025),
        point_pin("e", "n_h", 2000, 1525),
        point_pin("f", "n_pair", 3000, 3000),
        point_pin("g", "n_three", 2000, 1500),
    ]
    .join("\n");
    let body = format!(
        "{}\n{}\n{}\n{}",
        die(4000, 4000),
        components_section(
            2,
            "- u1 odd + PLACED ( 1000 1000 ) N ;\n- u2 odd + PLACED ( 1000 2000 ) N ;"
        ),
        pins_section(5, &ports),
        nets_section(
            4,
            "- n_h ( u1 A ) ( u2 A ) ( PIN c ) ( PIN d ) ( PIN e ) ;\n\
             - n_pair ( u1 A ) ( PIN f ) ;\n\
             - n_three ( u1 A ) ( u2 A ) ( PIN g ) ;\n\
             - n_twice ( u2 A ) ( u2 A ) ;"
        )
    );
    let design = parse_design(1000, &body);
    let report = evaluate(&library, &design, &grid(1, 1), None).unwrap();
    // u1's pin is at (1050.5, 1025) and u2's at (1050.5, 2025).
    let lengths: Vec<(&str, usize, String, String)> = report
        .wirelength
        .nets
        .iter()
        .map(|net| {
            assert_eq!(net.steiner_method, Method::Exact);
            (
                net.name.as_str(),
                net.pins,
                net.hpwl.to_string(),
                net.steiner.to_string(),
            )
        })
        .collect();
    assert_eq!(
        lengths,
        [
            // 1000 + 1000 + 1949.5 against a box of 1949.5 by 1000.
            ("n_h", 5, "2949.5".to_owned(), "3949.5".to_owned()),
            ("n_pair", 2, "3924.5".to_owned(), "3924.5".to_owned()),
            // Up to three distinct points meet at their median.
            ("n_three", 3, "1949.5".to_owned(), "1949.5".to_owned()),
            // A repeated connection is one point.
            ("n_twice", 2, "0".to_owned(), "0".to_owned()),
        ]
    );
    assert_eq!(report.total_hpwl().to_string(), "8823.5");
    assert_eq!(report.total_steiner().to_string(), "9823.5");
    let mut options = grid(1, 1);
    options.top_nets = 2;
    let json = evaluate(&library, &design, &options, None)
        .unwrap()
        .to_json();
    check_json(&json);
    // The list stays ranked by HPWL, and the totals cover the omitted nets.
    assert!(
        json.contains(
            "\"wirelength\":{\"total_hpwl\":8823.5,\"total_steiner\":9823.5,\
             \"steiner_methods\":{\"exact\":{\"point_limit\":9,\"nets\":4},\
             \"iterated_1_steiner\":{\"point_limit\":64,\"nets\":0},\
             \"spanning_tree\":{\"point_limit\":null,\"nets\":0}},\
             \"nets\":{\"total\":4,\"returned\":2,\"omitted\":2,\"items\":[\
             {\"name\":\"n_pair\",\"pins\":2,\"hpwl\":3924.5,\"steiner\":3924.5,\
             \"steiner_method\":\"exact\",\"class\":\"ungrouped\",\"bbox\":[1050.5,1025,3000,3000]},\
             {\"name\":\"n_h\",\"pins\":5,\"hpwl\":2949.5,\"steiner\":3949.5,\
             \"steiner_method\":\"exact\",\"class\":\"ungrouped\",\"bbox\":[1050.5,1025,3000,2025]}]}}"
        ),
        "{json}"
    );
}

/// Nets of 9, 12 and 70 distinct pins take the exact method, the heuristic
/// and the spanning tree fallback.
#[test]
fn larger_nets_report_their_method_and_omitted_nets_still_count() {
    let library = technology(1000, LIBRARY);
    let sizes = [("n_exact", 9), ("n_heuristic", 12), ("n_spanning", 70)];
    let (mut ports, mut nets) = (Vec::new(), String::new());
    for (name, count) in sizes {
        nets.push_str(&format!("- {name}"));
        for index in 0..count {
            // Distinct points, each net's a prefix of the next one's.
            let (x, y) = ((index * 37 % 101) * 10, (index * 53 % 103) * 10);
            ports.push(point_pin(&format!("{name}_{index}"), name, x, y));
            nets.push_str(&format!(" ( PIN {name}_{index} )"));
        }
        nets.push_str(" ;\n");
    }
    let body = format!(
        "{}\n{}\n{}",
        die(1100, 1100),
        pins_section(ports.len(), &ports.join("\n")),
        nets_section(3, &nets)
    );
    let design = parse_design(1000, &body);
    let mut options = grid(1, 1);
    options.top_nets = 1;
    let report = evaluate(&library, &design, &options, None).unwrap();
    let found = &report.wirelength.nets;
    assert_eq!(
        found
            .iter()
            .map(|net| (net.pins, net.steiner_method))
            .collect::<Vec<_>>(),
        [
            (9, Method::Exact),
            (12, Method::IteratedOneSteiner),
            (70, Method::SpanningTree)
        ]
    );
    for net in found {
        assert!(net.hpwl < net.steiner, "{net:?}");
    }
    assert!(found[0].steiner < found[1].steiner && found[1].steiner < found[2].steiner);
    let total: i128 = found.iter().map(|net| net.steiner.0).sum();
    assert_eq!(report.total_steiner().0, total);
    let steps = report.operations.steiner_steps;
    assert!(steps > 0);
    let json = report.to_json();
    check_json(&json);
    assert!(
        json.contains(&format!(
            "\"total_steiner\":{},\"steiner_methods\":{{\"exact\":{{\"point_limit\":9,\"nets\":1}},\
             \"iterated_1_steiner\":{{\"point_limit\":64,\"nets\":1}},\
             \"spanning_tree\":{{\"point_limit\":null,\"nets\":1}}}},\
             \"nets\":{{\"total\":3,\"returned\":1,\"omitted\":2,\"items\":[{{\"name\":\"n_spanning\",\"pins\":70,",
            report.total_steiner()
        )),
        "{json}"
    );
    assert!(
        json.contains("\"steiner_method\":\"spanning_tree\",\"class\":\"ungrouped\",\"bbox\":[")
    );
    assert!(!json.contains("\"steiner_method\":\"exact\""), "{json}");
    assert!(
        json.ends_with(&format!(
            "\"operations\":{{\"footprint_bin_visits\":0,\"net_box_bin_visits\":3,\"steiner_steps\":{steps}}}}}"
        )),
        "{json}"
    );
}

/// A minimal JSON reader, to prove a report is one finite JSON value.
fn check_json(text: &str) {
    struct Parser<'a> {
        text: &'a [u8],
        at: usize,
    }
    impl Parser<'_> {
        fn skip(&mut self) {
            while matches!(self.text.get(self.at), Some(b' ' | b'\n' | b'\t' | b'\r')) {
                self.at += 1;
            }
        }
        fn eat(&mut self, byte: u8) {
            assert_eq!(
                self.text[self.at],
                byte,
                "byte {} of {:?}",
                self.at,
                String::from_utf8_lossy(self.text)
            );
            self.at += 1;
        }
        fn value(&mut self) {
            self.skip();
            match self.text[self.at] {
                b'{' => {
                    self.eat(b'{');
                    loop {
                        self.skip();
                        if self.text[self.at] == b'}' {
                            break;
                        }
                        self.string();
                        self.skip();
                        self.eat(b':');
                        self.value();
                        self.skip();
                        if self.text[self.at] == b',' {
                            self.eat(b',');
                        } else {
                            break;
                        }
                    }
                    self.eat(b'}');
                }
                b'[' => {
                    self.eat(b'[');
                    loop {
                        self.skip();
                        if self.text[self.at] == b']' {
                            break;
                        }
                        self.value();
                        self.skip();
                        if self.text[self.at] == b',' {
                            self.eat(b',');
                        } else {
                            break;
                        }
                    }
                    self.eat(b']');
                }
                b'"' => self.string(),
                b't' => self.literal("true"),
                b'f' => self.literal("false"),
                b'n' => self.literal("null"),
                b'-' | b'0'..=b'9' => self.number(),
                other => panic!("unexpected byte {other} at {}", self.at),
            }
        }
        fn literal(&mut self, word: &str) {
            assert!(self.text[self.at..].starts_with(word.as_bytes()));
            self.at += word.len();
        }
        fn string(&mut self) {
            self.eat(b'"');
            while self.text[self.at] != b'"' {
                self.at += 1;
            }
            self.eat(b'"');
        }
        fn number(&mut self) {
            let start = self.at;
            while matches!(
                self.text.get(self.at),
                Some(b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9')
            ) {
                self.at += 1;
            }
            let number = std::str::from_utf8(&self.text[start..self.at]).unwrap();
            let parsed: f64 = number.parse().unwrap();
            assert!(parsed.is_finite(), "{number}");
        }
    }
    let mut parser = Parser {
        text: text.as_bytes(),
        at: 0,
    };
    parser.value();
    parser.skip();
    assert_eq!(parser.at, text.len(), "trailing bytes");
    for token in ["NaN", "Infinity", "-Infinity"] {
        assert!(!text.contains(token));
    }
}

#[test]
fn json_is_stable_valid_and_bounded() {
    let (library, design) =
        rudy_design("TRACKS Y 5 DO 2 STEP 5 LAYER m1 ;\nTRACKS X 1 DO 4 STEP 2 LAYER m2 ;");
    let options = grid(3, 2);
    let first = evaluate(&library, &design, &options, None)
        .unwrap()
        .to_json();
    for _ in 0..3 {
        let again = evaluate(&library, &design, &options, None)
            .unwrap()
            .to_json();
        assert_eq!(first, again, "repeated input, byte for byte");
    }
    check_json(&first);
    assert!(first.starts_with("{\"schema\":\"ariadne-pnr/metrics/4\",\"design\":\"test\""));
    assert!(first.contains("\"keep_outs\":{\"removed_area\":0,\"blockage_area\":0,\"halo_area\":0,\"overlapping_cells\":0,\"detail\":{\"total\":0,\"returned\":0,\"omitted\":0,\"items\":[]}}"), "{first}");
    assert!(first.contains("\"units\":{\"distance\":\"DEF DBU\",\"area\":\"DEF DBU^2\""));
    assert!(first.contains("\"bin_width\":[4,3,3],\"bin_height\":[10,10]"));
    assert!(first.contains("\"population\":{\"components\":{\"total\":0,\"movable\":0,\"fixed\":0,\"cover\":0,\"unplaced\":0}"));
    assert!(first.contains("\"special_nets\":0,\"top_level_pins\":12}"));
    assert!(first.contains("\"deduplication\":\"exact\""));
    assert!(first.contains("\"hotspots\":{\"total\":12,\"returned\":12,\"omitted\":0"));
    let report = evaluate(&library, &design, &grid(1, 1), None).unwrap();
    check_json(&report.to_json());
}

/// A mixed-scale library states the same geometry at 2000 DBU per micron as
/// `LIBRARY` does at 1000; the DEF stays at 1000.
const DOUBLE_LIBRARY: &str = "
MACRO asym
  CLASS CORE ;
  ORIGIN 0.200 0.300 ;
  SIZE 1.000 BY 4.000 ;
  PIN P
    PORT
      LAYER m1 ;
        RECT 0.100 0.200 0.600 1.200 ;
    END
  END P
END asym
MACRO big
  CLASS CORE ;
  SIZE 0.010 BY 0.010 ;
END big
";

#[test]
fn a_lef_at_another_scale_gives_the_same_def_units() {
    let at_1000 = technology(1000, DOUBLE_LIBRARY);
    let at_2000 = technology(2000, DOUBLE_LIBRARY);
    assert_eq!(at_2000.macros[0].size, Some((2000, 8000)));
    let design = parse_design(
        1000,
        &format!(
            "{}\n{}\n{}\n{}",
            die(40000, 40000),
            components_section(
                2,
                "- c asym + PLACED ( 10000 2000 ) E ;\n- b big + FIXED ( 10000 0 ) N ;"
            ),
            pins_section(1, &point_pin("c_pin", "n", 30000, 20000)),
            nets_section(1, "- n ( c P ) ( PIN c_pin ) ;")
        ),
    );
    let a = evaluate(&at_1000, &design, &grid(2, 1), None).unwrap();
    let b = evaluate(&at_2000, &design, &grid(2, 1), None).unwrap();
    assert_eq!(a.envelope, b.envelope);
    assert_eq!((a.lef_dbu_per_micron, b.lef_dbu_per_micron), (1000, 2000));
    // Pin P of the east-facing instance is at (11000, 2450) in both: the
    // box turns 270 degrees about its lower left corner (10000, 2000), which
    // puts the box's origin at (11000, 3000), 1000 up and 550 back.
    let expected = Some([22000, 4900, 60000, 40000].map(metrics::HalfDbu));
    assert_eq!(a.wirelength.nets[0].bbox, expected);
    assert_eq!(b.wirelength.nets[0].bbox, expected);
    assert_eq!(a.wirelength, b.wirelength);
    assert_eq!(a.density, b.density);
    assert_eq!(
        a.to_json()
            .replace("\"lef_dbu_per_micron\":1000", "\"lef_dbu_per_micron\":2000"),
        b.to_json()
    );

    // A geometry that is not a whole DEF DBU is refused, naming its macro:
    // 0.0015 micron is 3 DBU at 2000 per micron and 1.5 at 1000.
    let odd = technology(
        2000,
        "MACRO odd CLASS CORE ; SIZE 0.0015 BY 0.002 ; END odd\n",
    );
    let design = parse_design(
        1000,
        &format!(
            "{}\n{}",
            die(40000, 40000),
            components_section(1, "- o odd + PLACED ( 1000 1000 ) N ;")
        ),
    );
    let error = evaluate(&odd, &design, &grid(2, 1), None).unwrap_err();
    assert_eq!(code_of(&error), vec![Code::InexactScaleConversion]);
    assert_eq!(error.diagnostics[0].subject, "odd");
    assert!(
        error.diagnostics[0].message.contains("3 LEF DBU"),
        "{}",
        error.diagnostics[0]
    );

    // The origin converts on its own: one half a DEF DBU off the grid is
    // refused, where supply adds it to the obstruction vertices first.
    let half = technology(
        2000,
        "MACRO half CLASS CORE ; ORIGIN 0.1005 0.2 ; SIZE 2 BY 1 ; END half\n",
    );
    let design = parse_design(
        1000,
        &format!(
            "{}\n{}",
            die(40000, 40000),
            components_section(1, "- h half + PLACED ( 1000 1000 ) N ;")
        ),
    );
    let error = evaluate(&half, &design, &grid(2, 1), None).unwrap_err();
    assert_eq!(code_of(&error), vec![Code::InexactScaleConversion]);
    assert_eq!(error.diagnostics[0].subject, "half");
    assert!(
        error.diagnostics[0].message.contains("201 LEF DBU"),
        "{}",
        error.diagnostics[0]
    );

    // A DEF without UNITS has no DEF DBU to report in.
    let mut unitless = parse_design(1000, "");
    unitless.scale = None;
    unitless.die_area = Some(def::DieArea {
        points: vec![(0, 0), (40000, 40000)],
    });
    unitless.components = vec![def::Component {
        name: "c".into(),
        model: "asym".into(),
        placement: Placement::Placed(def::Position {
            location: (10000, 2000),
            orientation: Orientation::E,
        }),
        options: Default::default(),
    }];
    let error = evaluate(&at_2000, &unitless, &grid(2, 1), None).unwrap_err();
    assert_eq!(code_of(&error), vec![Code::MissingDefScale]);
    let error = evaluate(&at_1000, &unitless, &grid(2, 1), None).unwrap_err();
    assert_eq!(code_of(&error), vec![Code::MissingDefScale]);
}

/// A polygon port converts its vertices in file order: the first that is not
/// a whole DEF DBU is the one reported, against its pin.
#[test]
fn an_off_grid_polygon_vertex_is_reported_first_and_against_its_pin() {
    // At 2000 per micron the vertices are (7, 400), (400, 400), (400, 0),
    // (0, 0) and (0, 393) LEF DBU: 7 and 393 are 3.5 and 196.5 DEF DBU.
    let library = technology(
        2000,
        "MACRO poly CLASS CORE ; SIZE 1 BY 1 ;\n\
         PIN P PORT LAYER m1 ; POLYGON 0.0035 0.2 0.2 0.2 0.2 0 0 0 0 0.1965 ; END END P\n\
         END poly\n",
    );
    let design = parse_design(
        1000,
        &format!(
            "{}\n{}",
            die(40000, 40000),
            components_section(1, "- p poly + PLACED ( 1000 1000 ) N ;")
        ),
    );
    let error = evaluate(&library, &design, &grid(2, 1), None).unwrap_err();
    assert_eq!(code_of(&error), vec![Code::InexactScaleConversion]);
    assert_eq!(error.diagnostics[0].subject, "poly.P");
    let message = &error.diagnostics[0].message;
    assert!(message.contains("7 LEF DBU"), "{message}");
    assert!(!message.contains("393"), "{message}");
}

fn scratch(name: &str) -> PathBuf {
    let directory = std::env::temp_dir().join(format!(
        "ariadne-metrics-test-{}-{name}",
        std::process::id()
    ));
    std::fs::create_dir_all(&directory).unwrap();
    directory
}

fn cli() -> Command {
    Command::new(env!("CARGO_BIN_EXE_ariadne-metrics"))
}

#[cfg(unix)]
#[test]
fn cli_preserves_non_utf8_file_arguments() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let directory = scratch("non-utf8");
    let lef = directory.join(OsStr::from_bytes(b"tech-\xff.lef"));
    let def = directory.join(OsStr::from_bytes(b"design-\xff.def"));
    let reference = directory.join(OsStr::from_bytes(b"reference-\xff.def"));
    let output = directory.join(OsStr::from_bytes(b"report-\xff.json"));
    std::fs::write(&lef, lef::write(&technology(1000, "")).unwrap()).unwrap();
    let design = "DESIGN d ; UNITS DISTANCE MICRONS 1000 ; DIEAREA ( 0 0 ) ( 32 32 ) ; END DESIGN";
    std::fs::write(&def, design).unwrap();
    std::fs::write(&reference, design).unwrap();
    let run = cli()
        .arg("--lef")
        .arg(&lef)
        .arg("--def")
        .arg(&def)
        .arg("--reference")
        .arg(&reference)
        .arg("--output")
        .arg(&output)
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    check_json(&std::fs::read_to_string(output).unwrap());
    std::fs::remove_dir_all(directory).unwrap();
}

#[test]
fn the_cli_prints_what_the_library_prints() {
    let directory = scratch("cli");
    let lef = directory.join("tech.lef");
    let def = directory.join("design.def");
    let reference_path = directory.join("reference.def");
    let library = technology(1000, DOUBLE_LIBRARY);
    let design_text = format!(
        "VERSION 5.8 ; DESIGN cli ; UNITS DISTANCE MICRONS 1000 ;\n{}\n{}\n{}\n{}\nTRACKS Y 5 DO 2 STEP 5 LAYER m1 ;\nEND DESIGN\n",
        die(20000, 10000),
        components_section(2, "- c asym + PLACED ( 10000 2000 ) E ;\n- b big + FIXED ( 10000 0 ) N ;"),
        pins_section(1, &point_pin("c_pin", "n", 30000, 20000)),
        nets_section(1, "- n ( c P ) ( PIN c_pin ) ;")
    );
    std::fs::write(&lef, lef::write(&library).unwrap()).unwrap();
    std::fs::write(&def, &design_text).unwrap();
    let reference_text = format!(
        "VERSION 5.8 ; DESIGN ref ; UNITS DISTANCE MICRONS 1000 ;\n{}\n{}\nEND DESIGN\n",
        die(20000, 10000),
        components_section(1, "- c asym + PLACED ( 11000 2000 ) E ;")
    );
    std::fs::write(&reference_path, &reference_text).unwrap();

    let library = lef::parse(&std::fs::read_to_string(&lef).unwrap()).unwrap();
    let design = def::parse(&design_text).unwrap();
    let placement = Reference::from_design(&def::parse(&reference_text).unwrap()).unwrap();
    let mut options = grid(4, 2);
    options.top_hotspots = 7;
    options.top_nets = 1;
    let report = evaluate(&library, &design, &options, Some(&placement)).unwrap();

    let run = cli()
        .args([
            "--lef",
            lef.to_str().unwrap(),
            "--def",
            def.to_str().unwrap(),
        ])
        .args([
            "--reference",
            reference_path.to_str().unwrap(),
            "--grid",
            "4x2",
        ])
        .args(["--top-hotspots", "7", "--top-nets", "1"])
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let stdout = String::from_utf8(run.stdout).unwrap();
    assert_eq!(stdout.trim_end(), report.to_json());
    assert_eq!(report.displacement.unwrap().l1_sum, 1000);

    let output = directory.join("report.json");
    let run = cli()
        .args([
            "--lef",
            lef.to_str().unwrap(),
            "--def",
            def.to_str().unwrap(),
        ])
        .args([
            "--envelope",
            "0",
            "0",
            "20000",
            "10000",
            "--output",
            output.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(run.status.success());
    let written = std::fs::read_to_string(&output).unwrap();
    check_json(&written);
    assert!(written.contains("\"source\":\"option\""));

    let failures: [(Vec<&str>, &str); 5] = [
        (
            vec![
                "--lef",
                lef.to_str().unwrap(),
                "--def",
                def.to_str().unwrap(),
                "--top-hotspots",
                "1001",
            ],
            "limit_out_of_range",
        ),
        (
            vec![
                "--lef",
                lef.to_str().unwrap(),
                "--def",
                def.to_str().unwrap(),
                "--top-nets",
                "-1",
            ],
            "a limit takes",
        ),
        (
            vec![
                "--lef",
                lef.to_str().unwrap(),
                "--def",
                def.to_str().unwrap(),
                "--grid",
                "300x1",
            ],
            "grid_out_of_range",
        ),
        (
            vec![
                "--lef",
                lef.to_str().unwrap(),
                "--def",
                def.to_str().unwrap(),
                "--grid",
                "4",
            ],
            "COLSxROWS",
        ),
        (
            vec!["--lef", lef.to_str().unwrap(), "--def", "missing.def"],
            "invalid_input",
        ),
    ];
    for (arguments, expected) in failures {
        let run = cli().args(arguments).output().unwrap();
        let stderr = String::from_utf8_lossy(&run.stderr);
        assert_eq!(
            run.status.code(),
            Some(if expected.contains("take") || expected == "COLSxROWS" {
                2
            } else {
                1
            }),
            "{stderr}"
        );
        assert!(stderr.contains(expected), "{stderr}");
        assert!(!stderr.contains("panicked"), "{stderr}");
    }
    let run = cli().args(["--def", "x"]).output().unwrap();
    assert_eq!(run.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&run.stderr).contains("--lef is required"));
    let run = cli().args(["--help"]).output().unwrap();
    assert_eq!(run.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&run.stderr).contains("--top-hotspots"));
    let _ = std::fs::remove_dir_all(&directory);
}

/// A PDK ships its technology and its cells as two LEF files, and the check
/// request lists them in that order. The command reads the same list: the
/// report is the one the library gives once the cells are loaded, and a cell
/// LEF at another scale is refused by name.
#[test]
fn the_cli_reads_a_technology_lef_followed_by_a_cell_lef() {
    let directory = scratch("split-lef");
    let technology = directory.join("tech.lef");
    let cells = directory.join("cells.lef");
    let def = directory.join("design.def");
    std::fs::write(
        &technology,
        format!("{}END LIBRARY\n", technology_text(1000)),
    )
    .unwrap();
    std::fs::write(
        &cells,
        format!("VERSION 5.8 ; UNITS DATABASE MICRONS 1000 ; END UNITS\n{LIBRARY}\nEND LIBRARY\n"),
    )
    .unwrap();
    let design_text = format!(
        "VERSION 5.8 ; DESIGN split ; UNITS DISTANCE MICRONS 1000 ;\n{}\n{}\n{}\nEND DESIGN\n",
        die(20000, 10000),
        components_section(
            2,
            "- c asym + PLACED ( 10000 2000 ) N ;\n- e cell + PLACED ( 12000 2000 ) FS ;\n"
        ),
        nets_section(1, "- n ( c P ) ( e A ) ;")
    );
    std::fs::write(&def, &design_text).unwrap();

    let mut library = lef::parse(&std::fs::read_to_string(&technology).unwrap()).unwrap();
    lef::load_cells(&std::fs::read_to_string(&cells).unwrap(), &mut library).unwrap();
    assert_eq!(library.macros.len(), 8);
    let design = def::parse(&design_text).unwrap();
    let report = evaluate(&library, &design, &grid(4, 2), None).unwrap();
    assert_eq!(report.population.movable, 2);

    let run = cli()
        .args([
            "--lef",
            technology.to_str().unwrap(),
            "--lef",
            cells.to_str().unwrap(),
        ])
        .args(["--def", def.to_str().unwrap(), "--grid", "4x2"])
        .output()
        .unwrap();
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let stdout = String::from_utf8(run.stdout).unwrap();
    assert_eq!(stdout.trim_end(), report.to_json());

    let other = directory.join("other.lef");
    std::fs::write(
        &other,
        "VERSION 5.8 ; UNITS DATABASE MICRONS 2000 ; END UNITS\nMACRO small\n  CLASS CORE ;\n  SIZE 0.010 BY 0.005 ;\nEND small\nEND LIBRARY\n",
    )
    .unwrap();
    let run = cli()
        .args([
            "--lef",
            technology.to_str().unwrap(),
            "--lef",
            other.to_str().unwrap(),
            "--def",
            def.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(run.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(stderr.contains("invalid_input"), "{stderr}");
    assert!(stderr.contains(&other.display().to_string()), "{stderr}");
    assert!(
        stderr.contains("conflicts with technology scale"),
        "{stderr}"
    );
    let _ = std::fs::remove_dir_all(&directory);
}

/// Writes the orientation probe for OpenROAD and compares its pin boxes with
/// the evaluator's representative points.
#[test]
fn openroad_agrees_on_pin_geometry() {
    if Command::new("openroad").arg("-version").output().is_err() {
        eprintln!("openroad is not installed; the oracle check is skipped");
        return;
    }
    let directory = scratch("oracle");
    let lef_text = "VERSION 5.8 ; UNITS DATABASE MICRONS 1000 ; END UNITS\n\
         LAYER m1 TYPE ROUTING ; DIRECTION HORIZONTAL ; PITCH 0.340 ; WIDTH 0.140 ; END m1\n\
         MACRO asym CLASS CORE ; ORIGIN 0.200 0.300 ; SIZE 1.000 BY 4.000 ;\n\
         PIN P PORT LAYER m1 ; RECT 0.100 0.200 0.600 1.200 ; END END P\n\
         END asym\nEND LIBRARY\n";
    std::fs::write(directory.join("probe.lef"), lef_text).unwrap();
    let mut instances = String::new();
    let mut ports = String::new();
    let mut connections = String::new();
    let anchor = |name: &str, net: &str| {
        format!(
            "    - {name} + NET {net} + LAYER m1 ( -1 -1 ) ( 1 1 ) + PLACED ( 5000 5000 ) N ;\n"
        )
    };
    for orientation in ORIENTATIONS {
        let name = spelled(orientation);
        instances.push_str(&format!(
            "    - c_{name} asym + PLACED ( 10000 20000 ) {name} ;\n"
        ));
        ports.push_str(&format!(
            "    - p_{name} + NET np_{name} + PORT\n      + LAYER m1 ( -100 -200 ) ( 400 800 )\n      + PLACED ( 30000 30000 ) {name} ;\n"
        ));
        ports.push_str(&anchor(&format!("ac_{name}"), &format!("nc_{name}")));
        ports.push_str(&anchor(&format!("ap_{name}"), &format!("np_{name}")));
        connections.push_str(&format!(
            "    - nc_{name} ( PIN ac_{name} ) ( c_{name} P ) ;\n    - np_{name} ( PIN ap_{name} ) ( PIN p_{name} ) ;\n"
        ));
    }
    let probe = format!(
        "VERSION 5.8 ; DIVIDERCHAR \"/\" ; BUSBITCHARS \"[]\" ; DESIGN probe ; UNITS DISTANCE MICRONS 1000 ;\n\
         DIEAREA ( 0 0 ) ( 50000 50000 ) ;\nCOMPONENTS 8 ;\n{instances}END COMPONENTS\n\
         PINS 24 ;\n{ports}END PINS\nNETS 16 ;\n{connections}END NETS\nEND DESIGN\n"
    );
    std::fs::write(directory.join("probe.def"), &probe).unwrap();
    let script = "read_lef probe.lef\nread_def probe.def\n\
        set block [ord::get_db_block]\n\
        foreach inst [$block getInsts] { foreach iterm [$inst getITerms] { set b [$iterm getBBox]; puts \"ARIADNE IT [$inst getName] [$b xMin] [$b yMin] [$b xMax] [$b yMax]\" } }\n\
        foreach bterm [$block getBTerms] { set b [$bterm getBBox]; puts \"ARIADNE BT [$bterm getName] [$b xMin] [$b yMin] [$b xMax] [$b yMax]\" }\n";
    std::fs::write(directory.join("probe.tcl"), script).unwrap();
    let run = Command::new("openroad")
        .args(["-no_init", "-exit", "probe.tcl"])
        .current_dir(&directory)
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
    let _ = std::fs::remove_dir_all(&directory);
    assert!(run.status.success(), "{text}");
    assert!(
        !text.contains("[WARNING") && !text.contains("[ERROR"),
        "{text}"
    );

    let library = lef::parse(lef_text).unwrap();
    let design = def::parse(&probe).unwrap();
    let report = evaluate(&library, &design, &grid(1, 1), None).unwrap();
    let net = |name: &str| {
        report
            .wirelength
            .nets
            .iter()
            .find(|n| n.name == name)
            .unwrap_or_else(|| panic!("net {name}"))
    };
    let mut checked = 0;
    for line in text.lines().filter(|line| line.starts_with("ARIADNE ")) {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let numbers: Vec<i128> = fields[3..].iter().map(|f| f.parse().unwrap()).collect();
        // Twice OpenROAD's box center is the evaluator's far bbox corner.
        let center = (numbers[0] + numbers[2], numbers[1] + numbers[3]);
        if fields[2].starts_with('a') {
            continue; // The anchors of the probe's nets.
        }
        let bbox = if fields[1] == "IT" {
            net(&format!("nc_{}", fields[2].trim_start_matches("c_"))).bbox
        } else {
            net(&format!("np_{}", fields[2].trim_start_matches("p_"))).bbox
        };
        let [x0, y0, x1, y1] = bbox.unwrap();
        assert_eq!((x0.0, y0.0), (10000, 10000), "{line}");
        assert_eq!((x1.0, y1.0), center, "{line}");
        checked += 1;
    }
    assert_eq!(checked, 16, "{text}");
}

/// A repeatable design of `count` components and `count` two-pin nets.
fn synthetic(count: usize) -> (Technology, def::Design) {
    let library = technology(1000, LIBRARY);
    let (columns, rows) = (100_usize, count / 100);
    let mut body = format!(
        "{}\nCOMPONENTS {count} ;\n",
        die((columns * 140 + 20) as i64, (rows * 1400 + 20) as i64)
    );
    for index in 0..count {
        let (x, y) = ((index % columns) * 140, (index / columns) * 1400);
        let orientation = spelled(ORIENTATIONS[index % 8]);
        body.push_str(&format!(
            "    - u{index} cell + PLACED ( {x} {y} ) {orientation} ;\n"
        ));
    }
    body.push_str(&format!("END COMPONENTS\nNETS {count} ;\n"));
    for index in 0..count {
        let next = (index + 1) % count;
        body.push_str(&format!("    - n{index} ( u{index} A ) ( u{next} B ) ;\n"));
    }
    body.push_str("END NETS\nTRACKS X 70 DO 2000 STEP 140 LAYER m2 ;\nTRACKS Y 700 DO 5000 STEP 1400 LAYER m1 ;\n");
    (library, parse_design(1000, &body))
}

#[test]
fn five_thousand_components_and_nets_evaluate_in_bounded_output() {
    const COUNT: usize = 5000;
    let (library, design) = synthetic(COUNT);
    let started = Instant::now();
    let report = evaluate(&library, &design, &grid(16, 16), None).unwrap();
    let evaluation = started.elapsed();
    assert_eq!(report.population.components, COUNT);
    assert_eq!(report.population.regular_nets, COUNT);
    assert!(report.total_hpwl().0 > 0);
    assert_eq!(report.total_steiner(), report.total_hpwl(), "two-pin nets");
    assert_eq!(report.wirelength.nets.len(), COUNT);
    assert!(report.rudy.hotspots.len() <= 100);
    assert!(report.rudy.horizontal_supply_total > 0);
    let visits = report.operations.footprint_bin_visits + report.operations.net_box_bin_visits;
    assert!(
        visits < 8 * COUNT as u128,
        "{visits} bin visits for {COUNT} rectangles in 256 bins"
    );
    let started = Instant::now();
    let json = report.to_json();
    let serialization = started.elapsed();
    check_json(&json);
    assert!(json.contains("\"nets\":{\"total\":5000,\"returned\":100,\"omitted\":4900"));
    assert!(
        json.contains("\"returned\":100,\"omitted\":4900"),
        "{}",
        &json[json.find("\"nets\":{\"total\"").unwrap()
            ..json.find("\"nets\":{\"total\"").unwrap() + 60]
    );
    let total = report.rudy.hotspot_total;
    assert!((100..=512).contains(&total), "{total}");
    assert!(json.contains(&format!(
        "\"hotspots\":{{\"total\":{total},\"returned\":100,\"omitted\":{}",
        total - 100
    )));
    eprintln!(
        "ariadne metrics: {COUNT} components, {COUNT} nets, 16x16 bins: evaluate {evaluation:?}, serialize {serialization:?}, {} bytes of JSON, {visits} bin visits",
        json.len()
    );
}

/// The components of `synthetic`, joined by nets of two to nine pins and by
/// a few of 30 and of 150, each over components a fixed stride apart.
fn mixed_fanout(count: usize) -> (Technology, def::Design) {
    let (library, mut design) = synthetic(count);
    for (index, net) in design.nets.iter_mut().enumerate() {
        let pins = match index % 10 {
            0..=4 => 2,
            5 | 6 => 3,
            7 => 4,
            8 => 5 + index / 10 % 5,
            _ if index % 500 == 499 => 150,
            _ if index % 100 == 99 => 30,
            _ => 2,
        };
        net.connections = (0..pins)
            .map(|pin| def::Connection::Component {
                component: format!("u{}", (index + pin * 17) % count),
                pin: if pin % 2 == 0 { "A" } else { "B" }.to_owned(),
            })
            .collect();
    }
    (library, design)
}

#[test]
fn five_thousand_mixed_nets_record_their_steiner_steps() {
    const COUNT: usize = 5000;
    let (library, design) = mixed_fanout(COUNT);
    let started = Instant::now();
    let report = evaluate(&library, &design, &grid(16, 16), None).unwrap();
    let evaluation = started.elapsed();
    let nets = &report.wirelength.nets;
    assert_eq!(nets.len(), COUNT);
    let by_method = |method| {
        nets.iter()
            .filter(|net| net.steiner_method == method)
            .count()
    };
    assert_eq!(
        [
            by_method(Method::Exact),
            by_method(Method::IteratedOneSteiner),
            by_method(Method::SpanningTree)
        ],
        [4950, 40, 10]
    );
    for net in nets {
        assert!(net.hpwl <= net.steiner, "{net:?}");
        if net.pins <= 3 {
            assert_eq!(net.hpwl, net.steiner, "{net:?}");
        }
    }
    let total: i128 = nets.iter().map(|net| net.steiner.0).sum();
    assert_eq!(report.total_steiner().0, total);
    assert!(report.total_steiner() > report.total_hpwl());
    let steps = report.operations.steiner_steps;
    assert!(steps > 0);
    let json = report.to_json();
    check_json(&json);
    assert!(json.contains("\"nets\":{\"total\":5000,\"returned\":100,\"omitted\":4900"));
    assert!(json.contains(
        "\"steiner_methods\":{\"exact\":{\"point_limit\":9,\"nets\":4950},\
         \"iterated_1_steiner\":{\"point_limit\":64,\"nets\":40},\
         \"spanning_tree\":{\"point_limit\":null,\"nets\":10}}"
    ));
    assert!(json.contains(&format!("\"steiner_steps\":{steps}}}")));
    let again = evaluate(&library, &design, &grid(16, 16), None)
        .unwrap()
        .to_json();
    assert_eq!(json, again, "repeated input, byte for byte");
    eprintln!(
        "ariadne metrics: {COUNT} components, {COUNT} nets of 2 to 150 pins, 16x16 bins: evaluate {evaluation:?}, {steps} Steiner steps, total Steiner {} against HPWL {}",
        report.total_steiner(),
        report.total_hpwl()
    );
}

#[test]
fn debug_supply() {
    let library = technology(1000, LIBRARY);
    let design = parse_design(
        1000,
        &format!(
            "{}\n{}",
            die(10000, 10000),
            "TRACKS Y 5 DO 2 STEP 5 LAYER m1 ;"
        ),
    );
    let report = evaluate(&library, &design, &grid(1, 1), None).unwrap();
    eprintln!("{}", report.to_json());
}

/// A technology of one site and two macros: `cell`, one site with pin `A`
/// at its centre, and `block`, one site wide and two high.
fn site_library() -> Technology {
    lef::parse(
        "UNITS DATABASE MICRONS 1000 ; END UNITS\n\
         SITE s CLASS CORE ; SIZE 1 BY 1 ; END s\n\
         MACRO cell CLASS CORE ; SIZE 1 BY 1 ; SITE s ;\n\
           PIN A PORT LAYER m1 ; RECT 0 0 1 1 ; END END A\n\
         END cell\n\
         MACRO block CLASS BLOCK ; SIZE 1 BY 2 ; END block\n\
         END LIBRARY\n",
    )
    .unwrap()
}

/// Two rows of six sites. A fixed block of two sites takes column 2 of
/// both; cells sit at row 0 columns 0, 1, 3 and 5 and at row 1 column 0:
///
/// ```text
/// row 1: d  .  #  .  .  .     `.` vacant, `#` the block
/// row 0: a  b  #  c  .  e
/// ```
///
/// The vacant sites are row 0 column 4 and row 1 columns 1, 3, 4 and 5.
/// Column 4 joins the rows, so row 0 column 4 and row 1 columns 3, 4 and 5
/// form one area of four sites; row 1 column 1 is shut in by `d`, `b` and
/// the block and is an area of one site.
fn grouped_design(groups: &str) -> def::Design {
    let pins = pins_section(
        2,
        &format!(
            "{}\n{}",
            point_pin("io1", "n3", 5500, 1500),
            point_pin("io2", "n5", 0, 2500)
        ),
    );
    let nets = nets_section(
        6,
        "- n1 ( a A ) ( b A ) ;\n\
         - n2 ( b A ) ( c A ) ;\n\
         - n3 ( d A ) ( PIN io1 ) ;\n\
         - n4 ( a A ) ( d A ) ;\n\
         - n5 ( e A ) ( PIN io2 ) ;\n\
         - n6 ( b A ) ( d A ) ;",
    );
    parse_design(
        1000,
        &format!(
            "DIEAREA ( 0 0 ) ( 6000 2000 ) ;\n\
             ROW r0 s 0 0 N DO 6 BY 1 STEP 1000 0 ;\n\
             ROW r1 s 0 1000 N DO 6 BY 1 STEP 1000 0 ;\n\
             REGIONS 1 ; - r ( 0 0 ) ( 6000 2000 ) ; END REGIONS\n\
             {}\n{}\n{}\n{}",
            components_section(
                6,
                "- a cell + PLACED ( 0 0 ) N ;\n\
                 - b cell + PLACED ( 1000 0 ) N ;\n\
                 - c cell + PLACED ( 3000 0 ) N ;\n\
                 - d cell + PLACED ( 0 1000 ) N ;\n\
                 - e cell + PLACED ( 5000 0 ) N ;\n\
                 - m block + FIXED ( 2000 0 ) N ;"
            ),
            pins,
            nets,
            groups
        ),
    )
}

#[test]
fn tightness_empty_sites_and_groups_are_hand_computable() {
    let library = site_library();
    let design = grouped_design(
        "GROUPS 7 ;\n\
         - ga a b ;\n\
         - gb a d c ;\n\
         - gc c* ;\n\
         - gd a a c* c ;\n\
         - ge ;\n\
         - gf d ;\n\
         - gr a b + REGION r ;\n\
         END GROUPS",
    );
    let report = evaluate(&library, &design, &grid(1, 1), None).unwrap();

    // Five cells of 1e6 DBU^2 in the box (0, 0) to (6000, 2000).
    assert_eq!(report.tightness.footprint_area, 5_000_000);
    assert_eq!(
        report.tightness.bbox.map(|b| b.map(|v| v.0)),
        Some([0, 0, 12_000, 4_000])
    );
    assert!(close(report.tightness.fill.unwrap(), 5.0 / 12.0));

    assert_eq!(
        report.empty_sites,
        Some(EmptySites {
            vacant_area: 5_000_000,
            largest_area: 4_000_000
        })
    );

    // n1 and n4 join members that share a group; n2 and n6 join members of
    // different groups and n3 a member and a pin; n5 is on no member.
    let classes: Vec<_> = report
        .wirelength
        .nets
        .iter()
        .map(|net| (net.name.as_str(), net.class))
        .collect();
    assert_eq!(
        classes,
        [
            ("n1", NetClass::IntraGroup),
            ("n2", NetClass::CrossBoundary),
            ("n3", NetClass::CrossBoundary),
            ("n4", NetClass::IntraGroup),
            ("n5", NetClass::Ungrouped),
            ("n6", NetClass::CrossBoundary),
        ]
    );
    assert_eq!(
        report.groups.split,
        GroupSplit {
            hpwl: [HalfDbu(4000), HalfDbu(18_000), HalfDbu(15_000)],
            nets: [2, 3, 1]
        }
    );
    let split: i128 = report.groups.split.hpwl.iter().map(|hpwl| hpwl.0).sum();
    assert_eq!(split, report.total_hpwl().0);
    assert_eq!(
        split, 37_000,
        "1000 + 2000 + 5000 + 1000 + 7500 + 2000, doubled"
    );
    assert_eq!(
        report.groups.split.nets.iter().sum::<usize>(),
        report.population.regular_nets
    );

    // ga: a and b fill their box; gb spans a, d and c; gc and gf are singletons;
    // gd names a twice and c twice; ge names nothing; gr is bound to a region.
    assert_eq!(report.groups.total, 6);
    assert!(close(report.groups.mean_fill.unwrap(), 3.875 / 5.0));
    let items: Vec<_> = report
        .groups
        .items
        .iter()
        .map(|g| {
            (
                g.name.as_str(),
                g.members,
                g.movable,
                g.footprint_area,
                g.fill,
            )
        })
        .collect();
    assert_eq!(
        items,
        [
            ("gb", 3, 3, 3_000_000, Some(0.375)),
            ("gd", 2, 2, 2_000_000, Some(0.5)),
            ("ga", 2, 2, 2_000_000, Some(1.0)),
            ("gc", 1, 1, 1_000_000, Some(1.0)),
            ("gf", 1, 1, 1_000_000, Some(1.0)),
            ("ge", 0, 0, 0, None),
        ]
    );
    assert_eq!(
        report.groups.items[0].bbox.map(|b| b.map(|v| v.0)),
        Some([0, 0, 8000, 4000])
    );

    // The limit bounds the detail only; the aggregates take every group.
    let mut bounded = grid(1, 1);
    bounded.top_groups = 2;
    let bounded = evaluate(&library, &design, &bounded, None).unwrap();
    assert_eq!(bounded.groups.total, 6);
    assert_eq!(bounded.groups.split, report.groups.split);
    assert_eq!(bounded.groups.mean_fill, report.groups.mean_fill);
    let names: Vec<_> = bounded
        .groups
        .items
        .iter()
        .map(|g| g.name.as_str())
        .collect();
    assert_eq!(names, ["gb", "gd"]);
    let json = bounded.to_json();
    assert!(json.contains("\"total\":6,\"mean_fill\":0.775,\"hpwl\":{\"intra_group\":2000,\"cross_boundary\":9000,\"ungrouped\":7500},\"nets\":{\"intra_group\":2,\"cross_boundary\":3,\"ungrouped\":1},\"detail\":{\"total\":6,\"returned\":2,\"omitted\":4,\"items\":[{\"name\":\"gb\",\"members\":3,\"movable\":3,\"footprint_area\":3000000,\"bbox\":[0,0,4000,2000],\"fill\":0.375},{\"name\":\"gd\",\"members\":2,\"movable\":2,\"footprint_area\":2000000,\"bbox\":[0,0,4000,1000],\"fill\":0.5}]}"), "{json}");
    assert!(json.contains("\"tightness\":{\"footprint_area\":5000000,\"bbox\":[0,0,6000,2000],\"fill\":0.4166666666666667}"), "{json}");
    assert!(
        json.contains("\"empty_sites\":{\"vacant_area\":5000000,\"largest_area\":4000000}"),
        "{json}"
    );
    assert!(
        json.contains("\"limits\":{\"top_hotspots\":100,\"top_nets\":100,\"top_groups\":2}"),
        "{json}"
    );
    assert!(json.contains("\"name\":\"n1\",\"pins\":2,\"hpwl\":1000,\"steiner\":1000,\"steiner_method\":\"exact\",\"class\":\"intra_group\""), "{json}");

    let full = report.to_json();
    for _ in 0..3 {
        assert_eq!(
            full,
            evaluate(&library, &design, &grid(1, 1), None)
                .unwrap()
                .to_json()
        );
    }
    check_json(&full);
}

#[test]
fn splitting_a_row_preserves_vacant_site_connectivity() {
    let library = site_library();
    let die = "DIEAREA ( 0 0 ) ( 4000 1000 ) ;";
    for rows in [
        "ROW full s 0 0 N DO 4 BY 1 STEP 1000 0 ;",
        "ROW left s 0 0 N DO 2 BY 1 STEP 1000 0 ;
         ROW right s 2000 0 N DO 2 BY 1 STEP 1000 0 ;",
    ] {
        let design = parse_design(1000, &format!("{die}\n{rows}"));
        let report = evaluate(&library, &design, &grid(1, 1), None).unwrap();
        assert_eq!(
            report.empty_sites,
            Some(EmptySites {
                vacant_area: 4_000_000,
                largest_area: 4_000_000,
            }),
            "{rows}"
        );
    }
}

#[test]
fn vacant_sites_join_along_staggered_edges_and_stay_separate_at_corners() {
    let mut library = site_library();
    let mut tall = library.sites[0].clone();
    tall.name = "tall".into();
    tall.size = (1000, 2000);
    library.sites.push(tall);
    let design = parse_design(
        1000,
        "DIEAREA ( 0 0 ) ( 5000 4000 ) ;
         ROW tall_row tall 0 500 N DO 2 BY 1 STEP 1000 0 ;
         ROW lower s 2000 0 N DO 2 BY 1 STEP 1000 0 ;
         ROW upper s 2000 2000 N DO 2 BY 1 STEP 1000 0 ;
         ROW cap s 500 2500 N ;
         ROW corner s 4000 3000 N ;",
    );
    let report = evaluate(&library, &design, &grid(1, 1), None).unwrap();
    // Both short runs and the cap meet the tall run along edges. The corner
    // site meets the upper run only at (4000, 3000).
    assert_eq!(
        report.empty_sites,
        Some(EmptySites {
            vacant_area: 10_000_000,
            largest_area: 9_000_000,
        })
    );
}

#[test]
fn placement_blockages_take_vacant_sites_and_partial_ones_cap_them() {
    let library = site_library();
    let mut design = grouped_design("GROUPS 1 ; - ga a b ; END GROUPS");
    let options = grid(1, 1);
    let baseline = evaluate(&library, &design, &options, None).unwrap();
    let blockage = |spelling: &str| {
        parse_design(
            1000,
            &format!("BLOCKAGES 1 ; - {spelling} RECT ( 0 0 ) ( 6000 2000 ) ; END BLOCKAGES"),
        )
        .blockages
    };
    // A hard or soft blockage over the whole die takes every one of the
    // ten sites that are free, hits every placed cell and leaves no
    // vacant site; nothing else changes.
    for spelling in ["PLACEMENT", "PLACEMENT + SOFT"] {
        design.blockages = blockage(spelling);
        let report = evaluate(&library, &design, &options, None).unwrap();
        assert_eq!(
            report.empty_sites,
            Some(EmptySites::default()),
            "{spelling}"
        );
        assert_eq!(report.tightness, baseline.tightness);
        assert_eq!(report.wirelength, baseline.wirelength);
        assert_eq!(report.groups, baseline.groups);
        let keep_outs = report.keep_outs.as_ref().unwrap();
        assert_eq!((keep_outs.total, keep_outs.overlapping_cells), (1, 5));
        assert_eq!(keep_outs.removed_area, 10_000_000);
        assert_eq!(keep_outs.blockage_area, 10_000_000);
        assert_eq!(keep_outs.halo_area, 0);
        assert_eq!(
            keep_outs.items[0],
            KeepOut {
                soft: spelling.contains("SOFT"),
                halo: None,
                rect: rect(0, 0, 6000, 2000),
            }
        );
        let json = report.to_json();
        assert!(
            json.contains("\"empty_sites\":{\"vacant_area\":0,\"largest_area\":0}"),
            "{json}"
        );
        check_json(&json);
    }

    // A partial blockage caps the movable area inside it and removes no
    // site: the ten sites are as vacant as without it, it is no keep-out,
    // and the schema is unchanged.
    design.blockages = blockage("PLACEMENT + PARTIAL 50");
    let report = evaluate(&library, &design, &options, None).unwrap();
    assert_eq!(report.empty_sites, baseline.empty_sites);
    assert_eq!(report.keep_outs, baseline.keep_outs);
    assert!(report
        .to_json()
        .contains("\"schema\":\"ariadne-pnr/metrics/4\""));
    let mut cap = blockage("PLACEMENT + PARTIAL 50 + PUSHDOWN");
    if let [def::Blockage::Placement(blockage)] = cap.as_mut_slice() {
        assert!(blockage.pushdown);
    }
    // The option the legalizer cannot honour still leaves them undefined.
    design.blockages = cap;
    let report = evaluate(&library, &design, &options, None).unwrap();
    assert_eq!(report.empty_sites, None);
    assert_eq!(report.keep_outs, None);
    assert!(report
        .to_json()
        .contains("\"empty_sites\":null,\"keep_outs\":null"));

    // A layer blockage keeps no cell out.
    design.blockages = blockage("LAYER m1");
    let report = evaluate(&library, &design, &options, None).unwrap();
    assert_eq!(report.empty_sites, baseline.empty_sites);
    assert_eq!(report.keep_outs, baseline.keep_outs);
}

#[test]
fn fill_is_finite_when_the_enclosing_area_exceeds_i128() {
    let library = site_library();
    let design = parse_design(
        1000,
        "DIEAREA ( -9000000000000000000 -9000000000000000000 )
                  (  9000000000000001000  9000000000000001000 ) ;
         COMPONENTS 2 ;
         - a cell + PLACED ( -9000000000000000000 -9000000000000000000 ) N ;
         - b cell + PLACED (  9000000000000000000  9000000000000000000 ) N ;
         END COMPONENTS
         GROUPS 1 ; - wide a b ; END GROUPS",
    );
    let report = evaluate(&library, &design, &grid(2, 2), None).unwrap();
    // Two 1000-by-1000 footprints in a square of side 18e18 + 1000 DBU.
    let fill = Some(6.172_839_506_172_839e-33);
    assert_eq!(report.tightness.footprint_area, 2_000_000);
    assert_eq!(report.tightness.fill, fill);
    assert_eq!(report.groups.items[0].fill, fill);
    assert_eq!(report.groups.mean_fill, fill);
    check_json(&report.to_json());
}

#[test]
fn empty_group_and_site_inputs_stay_defined() {
    let library = site_library();
    // Without groups every net is ungrouped and there is no mean fill.
    let design = grouped_design("GROUPS 0 ; END GROUPS");
    let report = evaluate(&library, &design, &grid(1, 1), None).unwrap();
    assert_eq!(report.groups.total, 0);
    assert_eq!(report.groups.mean_fill, None);
    assert_eq!(report.groups.split.nets, [0, 0, 6]);
    assert_eq!(
        report.groups.split.hpwl,
        [HalfDbu(0), HalfDbu(0), report.total_hpwl()]
    );

    // An unmatched literal and a pattern that matches nothing are no members.
    let design = grouped_design("GROUPS 2 ; - gx nosuch ; - gy z* ; END GROUPS");
    let report = evaluate(&library, &design, &grid(1, 1), None).unwrap();
    assert_eq!(report.groups.total, 2);
    assert!(report
        .groups
        .items
        .iter()
        .all(|g| g.members == 0 && g.fill.is_none()));

    // Nothing placed: no tightness, no group fill, every legal site vacant;
    // the block splits them into two areas, the larger one six sites.
    let mut unplaced = grouped_design("GROUPS 1 ; - ga a b ; END GROUPS");
    unplaced.nets.clear();
    unplaced.pins.clear();
    for component in &mut unplaced.components {
        if component.model == "cell" {
            component.placement = def::Placement::Unplaced;
        }
    }
    let report = evaluate(&library, &unplaced, &grid(1, 1), None).unwrap();
    assert_eq!(report.tightness, Tightness::EMPTY);
    assert_eq!(report.groups.mean_fill, None);
    assert_eq!(report.groups.items[0].movable, 0);
    assert_eq!(report.groups.items[0].fill, None);
    assert_eq!(
        report.empty_sites,
        Some(EmptySites {
            vacant_area: 10_000_000,
            largest_area: 6_000_000
        })
    );
    let json = report.to_json();
    assert!(
        json.contains("\"tightness\":{\"footprint_area\":0,\"bbox\":null,\"fill\":null}"),
        "{json}"
    );
    check_json(&json);

    // No die, an envelope instead: the legalizer cannot read the rows.
    let mut dieless = grouped_design("GROUPS 0 ; END GROUPS");
    dieless.die_area = None;
    let mut options = grid(1, 1);
    options.envelope = Some(Envelope::new(0, 0, 6000, 2000));
    let report = evaluate(&library, &dieless, &options, None).unwrap();
    assert_eq!(report.empty_sites, None);
    assert!(report
        .to_json()
        .contains("\"empty_sites\":null,\"keep_outs\":null,\"displacement\":null"));

    // Without rows there is no vacant site at all.
    let mut rowless = grouped_design("GROUPS 0 ; END GROUPS");
    rowless.rows.clear();
    let report = evaluate(&library, &rowless, &grid(1, 1), None).unwrap();
    assert_eq!(report.empty_sites, Some(EmptySites::default()));

    // A row the legalizer refuses, here a vertical one, leaves the sites
    // undefined while the rest still evaluates.
    let mut vertical = grouped_design("GROUPS 0 ; END GROUPS");
    vertical.die_area = Some(def::DieArea {
        points: vec![(0, 0), (6000, 5000)],
    });
    vertical.rows.push(def::Row {
        name: "rv".into(),
        site: "s".into(),
        origin: (0, 3000),
        orientation: Orientation::N,
        repeat: Some(def::RowRepeat {
            count: (1, 2),
            step: Some((0, 1000)),
        }),
    });
    let report = evaluate(&library, &vertical, &grid(1, 1), None).unwrap();
    assert_eq!(report.empty_sites, None);
    assert_eq!(report.population.regular_nets, 6);

    let mut over = grid(1, 1);
    over.top_groups = MAX_DETAIL_LIMIT + 1;
    let error = evaluate(&library, &design, &over, None).unwrap_err();
    assert_eq!(code_of(&error), [Code::LimitOutOfRange]);
    assert_eq!(error.diagnostics[0].subject, "--top_groups");
}

fn rect(x0: i64, y0: i64, x1: i64, y1: i64) -> Rect {
    Rect { x0, y0, x1, y1 }
}

/// The `keep_outs` object of the grouped design with a hard blockage over
/// `d`, a soft one over column 5 and a soft halo around the block.
fn design_with_keep_outs() -> def::Design {
    let mut design = grouped_design("GROUPS 1 ; - ga a b ; END GROUPS");
    design.blockages = parse_design(
        1000,
        "BLOCKAGES 2 ;\n\
         - PLACEMENT RECT ( 0 1000 ) ( 1000 2000 ) ;\n\
         - PLACEMENT + SOFT RECT ( 5000 0 ) ( 6000 2000 ) ;\n\
         END BLOCKAGES",
    )
    .blockages;
    design.components[5].options.halo = Some(def::Halo {
        soft: true,
        left: 500,
        bottom: 1000,
        right: 1500,
        top: 500,
    });
    design
}

#[test]
fn keep_outs_are_hand_computable_stable_and_bounded() {
    let library = site_library();
    let options = grid(1, 1);
    let design = design_with_keep_outs();
    let report = evaluate(&library, &design, &options, None).unwrap();

    // The sites free of the block are the ten others, placed or not. The
    // halo of the block, [1500, -1000] to [4500, 2500], takes columns 1
    // to 4 of both rows, six free sites: 6,000,000 DBU^2. The hard
    // blockage takes the site of `d` and the soft one column 5 of both
    // rows: 3,000,000. Together they leave free only the site of `a`,
    // which is placed, so no site is vacant: 9,000,000. Four placed cells
    // are in a keep-out: `b` and `c` in the halo, `d` and `e` in the
    // blockages.
    let keep_outs = KeepOuts {
        removed_area: 9_000_000,
        blockage_area: 3_000_000,
        halo_area: 6_000_000,
        overlapping_cells: 4,
        total: 3,
        items: vec![
            KeepOut {
                rect: rect(0, 1000, 1000, 2000),
                soft: false,
                halo: None,
            },
            KeepOut {
                rect: rect(5000, 0, 6000, 2000),
                soft: true,
                halo: None,
            },
            KeepOut {
                rect: rect(1500, -1000, 4500, 2500),
                soft: true,
                halo: Some("m".into()),
            },
        ],
    };
    assert_eq!(report.keep_outs, Some(keep_outs.clone()));
    assert_eq!(report.empty_sites, Some(EmptySites::default()));
    let json = report.to_json();
    assert!(
        json.contains("\"keep_outs\":{\"removed_area\":9000000,\"blockage_area\":3000000,\"halo_area\":6000000,\"overlapping_cells\":4,\"detail\":{\"total\":3,\"returned\":3,\"omitted\":0,\"items\":[{\"soft\":false,\"component\":null,\"rect\":[0,1000,1000,2000]},{\"soft\":true,\"component\":null,\"rect\":[5000,0,6000,2000]},{\"soft\":true,\"component\":\"m\",\"rect\":[1500,-1000,4500,2500]}]}}"),
        "{json}"
    );
    check_json(&json);
    for _ in 0..3 {
        assert_eq!(
            json,
            evaluate(&library, &design, &options, None)
                .unwrap()
                .to_json()
        );
    }

    // The count describes the placement the design holds: after a
    // legalization that moves three cells out of a blockage it is 0, and
    // the rectangles are the same.
    let mut repair = grouped_design("GROUPS 0 ; END GROUPS");
    repair.blockages = parse_design(
        1000,
        "BLOCKAGES 1 ; - PLACEMENT RECT ( 0 0 ) ( 2000 2000 ) ; END BLOCKAGES",
    )
    .blockages;
    let before = evaluate(&library, &repair, &options, None).unwrap();
    assert_eq!(
        (
            before.keep_outs.as_ref().unwrap().overlapping_cells,
            before.keep_outs.as_ref().unwrap().removed_area
        ),
        (3, 4_000_000)
    );
    let legal =
        ariadne_pnr::legalize::legalize(&repair, &library, &std::collections::HashMap::new())
            .unwrap()
            .design;
    let report = evaluate(&library, &legal, &options, None).unwrap();
    let after = report.keep_outs.as_ref().unwrap();
    assert_eq!(
        (after.overlapping_cells, after.removed_area),
        (0, 4_000_000)
    );
    assert_eq!(
        report.empty_sites,
        Some(EmptySites {
            vacant_area: 1_000_000,
            largest_area: 1_000_000
        })
    );

    // The detail is bounded; the counts and the areas take every keep-out.
    let mut many = grouped_design("GROUPS 0 ; END GROUPS");
    many.blockages = parse_design(
        1000,
        &format!(
            "BLOCKAGES {} ;{}END BLOCKAGES",
            MAX_KEEP_OUTS + 10,
            (0..MAX_KEEP_OUTS + 10)
                .map(|i| format!("- PLACEMENT RECT ( {i} 3000 ) ( {} 3001 ) ;", i + 1))
                .collect::<String>()
        ),
    )
    .blockages;
    let report = evaluate(&library, &many, &options, None).unwrap();
    let found = report.keep_outs.as_ref().unwrap();
    assert_eq!(
        (found.total, found.items.len()),
        (MAX_KEEP_OUTS + 10, MAX_KEEP_OUTS)
    );
    assert_eq!(
        found.removed_area, 0,
        "a blockage above the rows takes no site"
    );
    let json = report.to_json();
    assert!(json.contains(&format!(
        "\"detail\":{{\"total\":{},\"returned\":{MAX_KEEP_OUTS},\"omitted\":10,\"items\":[",
        MAX_KEEP_OUTS + 10
    )));
    check_json(&json);
}

#[test]
fn an_empty_footprint_overlaps_no_keep_out() {
    for (size, hits) in [("0 BY 1", 0), ("1 BY 0", 0), ("1 BY 1", 1)] {
        let library = technology(
            1000,
            &format!(
                "SITE core SIZE 1 BY 1 ; CLASS CORE ; END core\n\
                 MACRO cell CLASS CORE ; ORIGIN 0 0 ; SIZE {size} ; SITE core ; END cell"
            ),
        );
        let design = parse_design(
            1000,
            &format!(
                "{}\nROW r core 0 0 N DO 10 BY 1 STEP 1000 0 ;\n{}\n\
                 BLOCKAGES 1 ; - PLACEMENT RECT ( 1000 0 ) ( 3000 1000 ) ; END BLOCKAGES",
                die(10_000, 1000),
                components_section(1, "- c cell + PLACED ( 2000 500 ) N ;")
            ),
        );
        let report = evaluate(&library, &design, &grid(1, 1), None).unwrap();
        let keep_outs = report.keep_outs.unwrap();
        assert_eq!(keep_outs.overlapping_cells, hits, "SIZE {size}");
    }
}
