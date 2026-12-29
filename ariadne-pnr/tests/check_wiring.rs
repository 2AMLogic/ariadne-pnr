//! `def_geometry` on small designs of its own: what joins, what shorts and
//! what is left unverified. No external tool is run.
use ariadne_pnr::check::{self, Part, Report, Status};

const TECH: &str = "VERSION 5.8 ;
UNITS DATABASE MICRONS 1000 ; END UNITS
LAYER NW TYPE MASTERSLICE ; END NW
LAYER M1 TYPE ROUTING ; DIRECTION VERTICAL ; PITCH 0.5 ; WIDTH 0.1 ; END M1
LAYER V1 TYPE CUT ; END V1
LAYER M2 TYPE ROUTING ; DIRECTION HORIZONTAL ; PITCH 0.5 ; WIDTH 0.1 ; END M2
VIA V12 DEFAULT
  LAYER M1 ; RECT ( -0.05 -0.05 ) ( 0.05 0.05 ) ;
  LAYER V1 ; RECT ( -0.03 -0.03 ) ( 0.03 0.03 ) ;
  LAYER M2 ; RECT ( -0.05 -0.05 ) ( 0.05 0.05 ) ;
END V12
";

/// `OFF` has one pin off the centre of the cell. `TWO` has a pin of two
/// rectangles in one port and a pin of two ports. `TAP` has a supply pin on
/// a well.
const CELLS: &str = "
MACRO OFF SIZE 1.0 BY 2.0 ;
  PIN P PORT LAYER M1 ; RECT 0.1 0.2 0.2 0.3 ; END END P
END OFF
MACRO TWO SIZE 4.0 BY 1.0 ;
  PIN ONE
    PORT LAYER M1 ; RECT 0.0 0.0 0.1 0.1 ; RECT 1.0 0.0 1.1 0.1 ; END
  END ONE
  PIN SPLIT
    PORT LAYER M1 ; RECT 2.0 0.0 2.1 0.1 ; END
    PORT LAYER M1 ; RECT 3.0 0.0 3.1 0.1 ; END
  END SPLIT
  PIN L PORT LAYER M1 ;
    POLYGON 0.0 0.5 0.3 0.5 0.3 0.6 0.1 0.6 0.1 0.9 0.0 0.9 ;
  END END L
  PIN SLANT PORT LAYER M1 ; POLYGON 3.0 0.5 3.4 0.5 3.4 0.9 ; END END SLANT
END TWO
MACRO TAP SIZE 1.0 BY 1.0 ;
  PIN VPB USE POWER ; PORT LAYER NW ; RECT 0 0 1.0 1.0 ; END END VPB
END TAP
END LIBRARY
";

/// Runs the check on a DEF of these sections, with `library` ahead of the
/// cells and `extra` members in the request.
fn run_with(name: &str, library: &str, body: &str, extra: &str) -> Report {
    let dir = std::env::temp_dir().join(format!("ariadne-wiring-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a temporary directory");
    let lef = TECH.to_owned() + library + CELLS;
    std::fs::write(dir.join("cells.lef"), lef).expect("the LEF writes");
    let def =
        format!("VERSION 5.8 ;\nDESIGN t ;\nUNITS DISTANCE MICRONS 1000 ;\n{body}\nEND DESIGN\n");
    std::fs::write(dir.join("t.def"), def).expect("the DEF writes");
    let request = format!(
        r#"{{ "schema": "ariadne-pnr/check-request/1", "top": "t",
             "inputs": {{ "netlist": "none.v", "def": "none.def",
                         "lef": ["cells.lef"], "liberty": ["none.lib"] }},
             "submission": {{ "def": "t.def", "netlist": "none.v" }},
             "tools": {{ "yosys": {{ "binary": "ariadne-no-yosys" }},
                        "klt": {{ "binary": "ariadne-no-klt" }},
                        "openroad": {{ "binary": "ariadne-no-openroad" }} }}
             {extra} }}"#
    );
    check::run(&check::parse_request(&request, &dir).expect("the request reads"))
}

/// Top-level pins, each a square of 20 units about its point, and nets.
fn pins(list: &[(&str, &str, i64, i64)]) -> String {
    let mut out = format!("PINS {} ;\n", list.len());
    for (name, layer, x, y) in list {
        out += &format!(
            "- {name} + NET n + LAYER {layer} ( -10 -10 ) ( 10 10 ) + PLACED ( {x} {y} ) N ;\n"
        );
    }
    out + "END PINS\n"
}

fn nets(list: &[&str]) -> String {
    format!("NETS {} ;\n{}\nEND NETS\n", list.len(), list.join("\n"))
}

fn part<'a>(report: &'a Report, gate: &str) -> &'a Part {
    report
        .gates
        .iter()
        .find(|known| known.name == gate)
        .and_then(|gate| gate.checks.iter().find(|part| part.name == "def_geometry"))
        .expect("the check")
}

fn found(part: &Part) -> Vec<(Status, &str, &str)> {
    part.findings
        .iter()
        .map(|f| (f.status, f.code, f.subject.as_str()))
        .collect()
}

const OPEN: (Status, &str, &str) = (Status::Fail, "net_open", "n");

/// Net `n` between pins `a` at (0, 0) and `b` at (1000, 0) on `M1`, with
/// this wiring.
fn two_pins(name: &str, wiring: &str) -> Report {
    let body = pins(&[("a", "M1", 0, 0), ("b", "M1", 1000, 0)])
        + &nets(&[&format!("- n ( PIN a ) ( PIN b ) {wiring} ;")]);
    run_with(name, "", &body, "")
}

fn passes(report: &Report) {
    let part = part(report, "nets_routed");
    assert_eq!(part.status(), Status::Pass, "{:?}", part.findings);
}

fn opens(report: &Report) {
    assert_eq!(found(part(report, "nets_routed")), [OPEN]);
}

#[test]
fn a_wire_reaches_a_pin_by_its_extension_or_edge_and_not_one_unit_short() {
    // A regular wire ends 60 short of the pin's centre: its edge is 10 short
    // and its half width of extension makes up 50.
    passes(&two_pins("extension", "+ ROUTED M1 ( 0 0 ) ( 940 0 )"));
    opens(&two_pins("short-one", "+ ROUTED M1 ( 0 0 ) ( 939 0 )"));
    // A stated extension replaces the default.
    passes(&two_pins("stated", "+ ROUTED M1 ( 0 0 ) ( 890 0 100 )"));
    opens(&two_pins("stated-short", "+ ROUTED M1 ( 0 0 ) ( 940 0 0 )"));
    // A special wire has none: it must abut the pin's edge at 990.
    let special = |name: &str, end: i64| {
        let body = pins(&[("a", "M1", 0, 0), ("b", "M1", 1000, 0)])
            + &format!(
                "SPECIALNETS 1 ;\n- n ( PIN a ) ( PIN b ) + ROUTED M1 100 ( 0 0 ) ( {end} 0 ) ;\nEND SPECIALNETS\n"
            );
        run_with(name, "", &body, "")
    };
    passes(&special("abut", 990));
    opens(&special("abut-short", 989));
}

#[test]
fn one_point_of_contact_joins_nothing_and_shorts_two_nets() {
    // Pin b spans y -10..10 and x 990..1010; the wire meets its corner only.
    let body = pins(&[("a", "M1", 0, 0), ("b", "M1", 1000, 60)])
        + &nets(&["- n ( PIN a ) ( PIN b ) + ROUTED M1 ( 0 0 ) ( 990 0 0 ) ;"]);
    opens(&run_with("corner", "", &body, ""));
    let other = "- m ( PIN c ) + ROUTED M1 ( 1010 60 0 ) ( 2000 60 ) ;";
    let body = pins(&[
        ("a", "M1", 0, 0),
        ("b", "M1", 1000, 0),
        ("c", "M1", 2000, 110),
    ])
    .replace("- c + NET n ", "- c + NET m ")
        + &nets(&[
            "- n ( PIN a ) ( PIN b ) + ROUTED M1 ( 0 0 ) ( 1000 0 ) ;",
            other,
        ]);
    let report = run_with("corner-short", "", &body, "");
    assert_eq!(
        found(part(&report, "nets_routed")),
        [
            (Status::Fail, "net_short", "n"),
            (Status::Fail, "net_short", "m")
        ]
    );
}

#[test]
fn layers_join_only_through_a_via() {
    // Wrong layer: the wire crosses both pins on M2.
    opens(&two_pins("wrong-layer", "+ ROUTED M2 ( 0 0 ) ( 1000 0 )"));
    passes(&two_pins("vias", "+ ROUTED M1 ( 0 0 ) V12 ( 1000 0 ) V12"));
    opens(&two_pins(
        "via-removed",
        "+ ROUTED M1 ( 0 0 ) V12 ( 1000 0 )",
    ));
}

#[test]
fn a_ports_shapes_are_one_terminal_and_separate_ports_are_not() {
    let body = |pin: &str, x: i64| {
        "COMPONENTS 1 ;\n- u TWO + PLACED ( 0 0 ) N ;\nEND COMPONENTS\n".to_owned()
            + &pins(&[("a", "M1", x, 50)])
            + &nets(&[&format!("- n ( PIN a ) ( u {pin} ) ;")])
    };
    // The pin touches the first rectangle of ONE alone, and the port joins
    // the second to it.
    passes(&run_with("one-port", "", &body("ONE", 0), ""));
    // It touches the first port of SPLIT alone.
    let report = run_with("two-ports", "", &body("SPLIT", 2000), "");
    opens(&report);
    assert!(part(&report, "nets_routed").findings[0]
        .message
        .contains("u/SPLIT"));
}

#[test]
fn every_orientation_places_an_off_centre_pin() {
    // The centre of the pin (150, 250) of a 1000 x 2000 cell placed at the
    // origin, per orientation.
    for (orientation, x, y) in [
        ("N", 150, 250),
        ("S", 850, 1750),
        ("W", 1750, 150),
        ("E", 250, 850),
        ("FN", 850, 250),
        ("FS", 150, 1750),
        ("FW", 250, 150),
        ("FE", 1750, 850),
    ] {
        let run = |x: i64, y: i64| {
            let body = format!(
                "COMPONENTS 1 ;\n- u OFF + PLACED ( 0 0 ) {orientation} ;\nEND COMPONENTS\n"
            ) + &pins(&[("a", "M1", x, y)])
                + &nets(&["- n ( PIN a ) ( u P ) ;"]);
            run_with(&format!("orient-{orientation}"), "", &body, "")
        };
        passes(&run(x, y));
        // Twice as far as the two squares still touch.
        opens(&run(x + 121, y));
        opens(&run(x, y + 121));
    }
}

#[test]
fn a_rectilinear_polygon_is_its_area_alone() {
    let body = |x: i64, y: i64| {
        "COMPONENTS 1 ;\n- u TWO + PLACED ( 0 0 ) N ;\nEND COMPONENTS\n".to_owned()
            + &pins(&[("a", "M1", x, y)])
            + &nets(&["- n ( PIN a ) ( u L ) ;"])
    };
    passes(&run_with("polygon", "", &body(50, 880), ""));
    opens(&run_with("polygon-notch", "", &body(250, 800), ""));
}

#[test]
fn what_cannot_be_drawn_is_unverified_never_a_pass() {
    let body = "COMPONENTS 1 ;\n- u TWO + PLACED ( 0 0 ) N ;\nEND COMPONENTS\n".to_owned()
        + &pins(&[("a", "M1", 3000, 500)])
        + &nets(&["- n ( PIN a ) ( u SLANT ) ;"]);
    let report = run_with("slant", "", &body, "");
    assert_eq!(
        found(part(&report, "nets_routed")),
        [(Status::Unverified, "shape_unsupported", "u/SLANT")]
    );
    for (name, wiring, code) in [
        (
            "diagonal",
            "+ ROUTED M1 ( 0 0 ) ( 1000 1000 )",
            "shape_unsupported",
        ),
        (
            "rule",
            "+ ROUTED M1 TAPERRULE none ( 0 0 ) ( 1000 0 )",
            "rule_unknown",
        ),
    ] {
        let report = two_pins(name, wiring);
        assert_eq!(
            found(part(&report, "nets_routed")),
            [(Status::Unverified, code, "n")],
            "{name}"
        );
    }
}

#[test]
fn a_nondefault_width_and_extension_and_a_patch_are_drawn() {
    let rule =
        "NONDEFAULTRULES 1 ;\n- wide + LAYER M1 WIDTH 100 WIREEXT 300 ;\nEND NONDEFAULTRULES\n";
    let ends = pins(&[("a", "M1", 0, 0), ("b", "M1", 1000, 0)]);
    let run = |name: &str, wiring: &str| {
        let net = nets(&[&format!("- n ( PIN a ) ( PIN b ) {wiring} ;")]);
        run_with(name, "", &(rule.to_owned() + &ends + &net), "")
    };
    passes(&run(
        "rule-ext",
        "+ NONDEFAULTRULE wide + ROUTED M1 ( 0 0 ) ( 690 0 )",
    ));
    opens(&run(
        "rule-ext-short",
        "+ NONDEFAULTRULE wide + ROUTED M1 ( 0 0 ) ( 689 0 )",
    ));
    passes(&run(
        "patch",
        "+ ROUTED M1 ( 0 0 ) ( 800 0 ) RECT ( 0 -10 190 10 )",
    ));
}

#[test]
fn a_generated_via_is_drawn_from_its_parameters() {
    let vias = "VIAS 1 ;\n- g + VIARULE r + CUTSIZE 60 60 + LAYERS M1 V1 M2 + CUTSPACING 40 40 + ENCLOSURE 10 10 10 10 + ROWCOL 1 2 ;\nEND VIAS\n";
    let rule = "VIARULE r GENERATE
  LAYER M1 ; ENCLOSURE 0.01 0.01 ;
  LAYER M2 ; ENCLOSURE 0.01 0.01 ;
  LAYER V1 ; RECT -0.03 -0.03 0.03 0.03 ; SPACING 0.1 BY 0.1 ;
END r
";
    let rule = rule.replace(
        "RECT -0.03 -0.03 0.03 0.03",
        "RECT ( -0.03 -0.03 ) ( 0.03 0.03 )",
    );
    // The metal is 180 wide, so it ends 90 from the via's centre.
    let run = |name: &str, x: i64| {
        let body = vias.to_owned()
            + &pins(&[("a", "M1", 0, 0), ("b", "M2", x, 0)])
            + &nets(&["- n ( PIN a ) ( PIN b ) + ROUTED M1 ( 0 0 ) g ;"]);
        run_with(name, &rule, &body, "")
    };
    passes(&run("generated", 100));
    opens(&run("generated-short", 101));
}

#[test]
fn no_wire_extension_at_pin_leaves_a_dependent_net_unverified() {
    let library = "NOWIREEXTENSIONATPIN ON ;\n";
    let ends = pins(&[("a", "M1", 0, 0), ("b", "M1", 1000, 0)]);
    let run = |name: &str, end: i64| {
        let net = nets(&[&format!(
            "- n ( PIN a ) ( PIN b ) + ROUTED M1 ( 0 0 ) ( {end} 0 ) ;"
        )]);
        run_with(name, library, &(ends.clone() + &net), "")
    };
    passes(&run("nowire-centre", 1000));
    assert_eq!(
        found(part(&run("nowire-extension", 940), "nets_routed")),
        [(Status::Unverified, "wire_extension_at_pin", "n")]
    );
}

#[test]
fn a_well_pin_is_unverified_unless_the_stack_names_the_well() {
    let body = "COMPONENTS 1 ;\n- u TAP + PLACED ( 0 0 ) N ;\nEND COMPONENTS\n".to_owned()
        + &pins(&[("a", "M1", 5000, 0)])
        + "SPECIALNETS 1 ;\n- n ( PIN a ) ( u VPB ) + USE POWER ;\nEND SPECIALNETS\n";
    let report = run_with("well", "", &body, "");
    assert_eq!(
        found(part(&report, "power_connected")),
        [(Status::Unverified, "well_unjudged", "n")]
    );
    let stack =
        r#", "stack": { "conductors": [{"name": "M1", "layer": [1, 0]}], "wells": ["NW"] }"#;
    let report = run_with("well-named", "", &body, stack);
    let part = part(&report, "power_connected");
    assert_eq!(part.status(), Status::Pass, "{:?}", part.findings);
    assert!(part.counts.contains(&("well_pins_set_aside", 1)));
}

#[test]
fn findings_are_bounded_and_repeat_byte_for_byte() {
    let mut body = String::from("PINS 10 ;\n");
    let mut records = Vec::new();
    for at in 0..5 {
        for (pin, x) in [("a", 0), ("b", 1000)] {
            body += &format!(
                "- {pin}{at} + NET n{at} + LAYER M1 ( -10 -10 ) ( 10 10 ) + PLACED ( {x} 0 ) N ;\n"
            );
        }
        records.push(format!("- n{at} ( PIN a{at} ) ( PIN b{at} ) ;"));
    }
    body += "END PINS\n";
    body += &nets(&records.iter().map(String::as_str).collect::<Vec<_>>());
    let run = || run_with("bounded", "", &body, r#", "max_findings": 2"#);
    let report = run();
    let part = part(&report, "nets_routed");
    assert_eq!(part.findings.len(), 2);
    // Each of the five nets is open and its pin metal shorts it to the other four.
    assert_eq!(part.omitted, 8);
    assert_eq!(report.to_json(), run().to_json());
}

/// `MID` and `TOP` above `M1`, `MID` alone with a minimum area, of 40 000
/// square units, and vias that stack through it.
const AREA_LAYERS: &str = "
LAYER MID TYPE ROUTING ; DIRECTION HORIZONTAL ; PITCH 0.5 ; WIDTH 0.1 ; AREA 0.04 ; END MID
LAYER V2 TYPE CUT ; END V2
LAYER TOP TYPE ROUTING ; DIRECTION VERTICAL ; PITCH 0.5 ; WIDTH 0.1 ; END TOP
VIA LOW DEFAULT
  LAYER M1 ; RECT ( -0.05 -0.05 ) ( 0.05 0.05 ) ;
  LAYER V1 ; RECT ( -0.03 -0.03 ) ( 0.03 0.03 ) ;
  LAYER MID ; RECT ( -0.05 -0.05 ) ( 0.05 0.05 ) ;
END LOW
VIA HIGH DEFAULT
  LAYER MID ; RECT ( -0.05 -0.05 ) ( 0.05 0.05 ) ;
  LAYER V2 ; RECT ( -0.03 -0.03 ) ( 0.03 0.03 ) ;
  LAYER TOP ; RECT ( -0.05 -0.05 ) ( 0.05 0.05 ) ;
END HIGH
";

/// The `min_area` findings of net `n` with this wiring from its pin on `M1`.
fn small(name: &str, wiring: &str) -> Vec<String> {
    let body = pins(&[("a", "M1", 0, 0)]) + &nets(&[&format!("- n ( PIN a ) {wiring} ;")]);
    let report = run_with(name, AREA_LAYERS, &body, "");
    let part = part(&report, "nets_routed");
    part.findings
        .iter()
        .filter(|finding| finding.code == "min_area")
        .map(|finding| {
            assert_eq!(
                (finding.status, finding.subject.as_str()),
                (Status::Fail, "n")
            );
            finding.message.clone()
        })
        .collect()
}

#[test]
fn a_stacked_via_landing_below_the_minimum_area_is_named() {
    assert_eq!(
        small("stack", "+ ROUTED M1 ( 0 0 ) LOW NEW MID ( 0 0 ) HIGH"),
        [
            "metal on MID in ( -0.05 -0.05 ) ( 0.05 0.05 ) covers 0.01 um2, below the \
          minimum of 0.04 um2"
        ]
    );
}

#[test]
fn a_piece_is_measured_as_the_union_of_its_shapes() {
    // Two patches of 24 000 that share 18 000: 30 000 together.
    let found = small(
        "union",
        "+ ROUTED M1 ( 0 0 ) LOW
         NEW MID ( 0 0 0 ) RECT ( -50 -50 150 70 ) NEW MID ( 0 0 0 ) RECT ( 0 -50 200 70 )",
    );
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("covers 0.03 um2"), "{found:?}");
    // Exactly the minimum passes, one unit of length less does not.
    let exact = "+ ROUTED M1 ( 0 0 ) LOW NEW MID ( 0 0 0 ) RECT ( -50 -50 150 150 )";
    assert!(small("exact", exact).is_empty());
    let short = exact.replace("150 150", "150 149");
    assert_eq!(small("unit-short", &short).len(), 1);
}

#[test]
fn a_layer_without_an_area_and_a_pin_alone_are_not_judged() {
    assert!(small("no-area", "+ ROUTED M1 ( 0 0 0 ) RECT ( -20 -20 20 20 )").is_empty());
    let body = pins(&[("a", "MID", 0, 0)]) + &nets(&["- n ( PIN a ) ;"]);
    let report = run_with("pin-alone", AREA_LAYERS, &body, "");
    passes(&report);
    // Wiring on the pin makes the two one piece, pin included.
    let body = pins(&[("a", "MID", 0, 0)])
        + &nets(&["- n ( PIN a ) + ROUTED MID ( 0 0 0 ) RECT ( -10 -10 190 190 ) ;"]);
    passes(&run_with("pin-touched", AREA_LAYERS, &body, ""));
}

#[test]
fn the_under_area_findings_are_bounded_and_counted() {
    let stubs: String = (0..5)
        .map(|k| format!(" NEW MID ( {} 0 0 ) RECT ( -10 -10 10 10 )", k * 1000))
        .collect();
    let wiring = format!("+ ROUTED MID ( 9000 0 0 ) RECT ( -10 -10 10 10 ){stubs}");
    let body = pins(&[("a", "M1", 0, 0)]) + &nets(&[&format!("- n ( PIN a ) {wiring} ;")]);
    let report = run_with("bounded-area", AREA_LAYERS, &body, r#", "max_findings": 2"#);
    let part = part(&report, "nets_routed");
    assert_eq!((part.findings.len(), part.omitted), (2, 4));
    assert_eq!(
        part.counts.iter().find(|count| count.0 == "under_area"),
        Some(&("under_area", 6))
    );
    // Left to right, whatever order the DEF draws them in.
    assert!(part.findings[0].message.contains("( -0.01 -0.01 )"));
    assert!(part.findings[1].message.contains("( 0.99 -0.01 )"));
}

/// Runs the check with a minimum `AREA` of `area` um2 on `M1`.
fn run_area(name: &str, area: &str, library: &str, body: &str) -> Report {
    let dir = std::env::temp_dir().join(format!("ariadne-wiring-{name}-{}", std::process::id()));
    let report = run_with(name, library, body, "");
    let lef = std::fs::read_to_string(dir.join("cells.lef"))
        .expect("the LEF reads")
        .replace("END M1", &format!("AREA {area} ; END M1"));
    drop(report);
    std::fs::write(dir.join("cells.lef"), lef).expect("the LEF writes");
    let request = r#"{ "schema": "ariadne-pnr/check-request/1", "top": "t",
         "inputs": { "netlist": "none.v", "def": "none.def",
                     "lef": ["cells.lef"], "liberty": ["none.lib"] },
         "submission": { "def": "t.def", "netlist": "none.v" },
         "tools": { "yosys": { "binary": "ariadne-no-yosys" },
                    "klt": { "binary": "ariadne-no-klt" },
                    "openroad": { "binary": "ariadne-no-openroad" } } }"#;
    check::run(&check::parse_request(request, &dir).expect("the request reads"))
}

fn codes(report: &Report) -> Vec<(Status, &str, &str)> {
    found(part(report, "nets_routed"))
}

#[test]
fn the_minimum_area_measures_coincident_points_and_special_bends() {
    let body = pins(&[("a", "M1", 0, 0)])
        + &nets(&["- n ( PIN a ) + ROUTED M1 ( 0 0 ) ( 0 0 )"]).replace("\nEND", " ;\nEND");
    assert_eq!(
        codes(&run_area("coincident", "0.04", "", &body)),
        [(Status::Fail, "min_area", "n")]
    );
    // The arms and the joining square cover exactly 0.04 um2.
    let bend =
        "SPECIALNETS 1 ;\n- n + ROUTED M1 100 ( 0 0 ) ( 200 0 ) ( 200 200 ) ;\nEND SPECIALNETS\n";
    passes(&run_area("bend", "0.04", "", bend));
    assert_eq!(
        codes(&run_area("bend-short", "0.041", "", bend)),
        [(Status::Fail, "min_area", "n")]
    );
}

#[test]
fn an_area_that_depends_on_a_wire_extension_at_a_pin_is_unverified() {
    let library = "NOWIREEXTENSIONATPIN ON ;\n";
    let run = |name: &str, wire: &str| {
        let body = pins(&[("a", "M1", 0, 0), ("b", "M1", 200, 0)])
            + &nets(&[&format!("- n ( PIN a ) ( PIN b ) + ROUTED M1 {wire} ;")]);
        run_area(name, "0.025", library, &body)
    };
    assert_eq!(
        codes(&run("area-omitted", "( 0 0 ) ( 200 0 )")),
        [(Status::Unverified, "wire_extension_at_pin", "n")]
    );
    assert_eq!(
        codes(&run("area-stated", "( 0 0 0 ) ( 200 0 0 )")),
        [(Status::Fail, "min_area", "n")]
    );
}
