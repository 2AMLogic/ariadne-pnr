//! The power grid stage on a three-row fixture: two supplies, a flipped row
//! and a rail whose one via is all that feeds it. The output is judged by the
//! DEF checks of `ariadne-check` from the DEF and LEF alone; the OpenROAD
//! import runs only where `openroad` is installed.
use ariadne_pnr::check::{self, Part, Status};
use ariadne_pnr::def::{self, Connection, Design, NetKind, PinShape, Placement};
use ariadne_pnr::lef::{self, Technology};
use ariadne_pnr::power::{generate, Outcome, PowerError, Request, UNVERIFIED_LIMIT};
use ariadne_pnr::route::supply::{supply, PlacedObstructions};
use std::path::{Path, PathBuf};
use std::process::Command;

const TECH: &str = include_str!("fixtures/sky130_like/technology.lef");
const CELLS: &str = include_str!("fixtures/routed/macros.lef");
const DESIGN: &str = include_str!("fixtures/power/design.def");
const REQUEST: &str = include_str!("fixtures/power/request.json");

/// The via that alone feeds the top `VPWR` rail, as the output spells it.
const LONE_VIA: &str = "\n      NEW S2 170 + SHAPE STRIPE ( 2100 8400 ) S2_Cut2_S3";

fn library(cells: &str) -> Technology {
    let mut library = lef::parse(TECH).expect("the technology reads");
    lef::load_cells(cells, &mut library).expect("the cells read");
    library
}

fn design(text: &str) -> Design {
    def::validate(text, &library(CELLS)).expect("the design reads")
}

fn replaced(text: &str, from: &str, to: &str) -> String {
    assert!(text.contains(from), "the fixture spells {from}");
    text.replacen(from, to, 1)
}

fn run(design_text: &str, request: &str) -> Result<Outcome, PowerError> {
    run_with_cells(design_text, CELLS, request)
}

fn run_with_cells(design_text: &str, cells: &str, request: &str) -> Result<Outcome, PowerError> {
    let tech = library(cells);
    let input = def::validate(design_text, &tech).expect("the design reads");
    generate(&input, &tech, &Request::parse_json(request)?)
}

fn error(design_text: &str, request: &str) -> String {
    run(design_text, request)
        .expect_err("the stage refuses")
        .to_string()
}

fn output() -> String {
    def::write(&run(DESIGN, REQUEST).expect("the grid builds").design).expect("the DEF writes")
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ariadne-power-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a temporary directory");
    dir
}

fn write(dir: &Path, name: &str, text: &str) -> PathBuf {
    let path = dir.join(name);
    std::fs::write(&path, text).expect("the file writes");
    path
}

/// The `pins` and `def_geometry` parts of `power_connected` for a submission.
fn judged(name: &str, cells: &str, submission: &str) -> (Part, Part) {
    judged_with(name, TECH, cells, submission)
}

fn judged_with(name: &str, technology: &str, cells: &str, submission: &str) -> (Part, Part) {
    let dir = scratch(name);
    write(&dir, "technology.lef", technology);
    write(&dir, "cells.lef", cells);
    write(&dir, "out.def", submission);
    let request = r#"{ "schema": "ariadne-pnr/check-request/1", "top": "AriadnePower",
        "inputs": { "netlist": "none.v", "def": "none.def",
                    "lef": ["technology.lef", "cells.lef"], "liberty": ["none.lib"] },
        "submission": { "def": "out.def", "netlist": "none.v" },
        "tools": { "yosys": { "binary": "ariadne-no-yosys" },
                   "klt": { "binary": "ariadne-no-klt" },
                   "openroad": { "binary": "ariadne-no-openroad" } } }"#;
    let report = check::run(&check::parse_request(request, &dir).expect("the request reads"));
    let gate = report
        .gates
        .iter()
        .find(|gate| gate.name == "power_connected")
        .expect("the gate");
    let part = |name: &str| {
        gate.checks
            .iter()
            .find(|part| part.name == name)
            .expect("the check")
            .clone()
    };
    (part("pins"), part("def_geometry"))
}

#[test]
fn the_generated_grid_passes_the_def_checks_and_needs_its_lone_via() {
    let outcome = run(DESIGN, REQUEST).expect("the grid builds");
    assert!(outcome.report.contact_verified());
    let reached: Vec<_> = outcome
        .report
        .supplies
        .iter()
        .map(|s| (s.net.as_str(), s.rails, s.straps, s.vias, s.reached_pins))
        .collect();
    // Six cells, and the port: VPWR's from the input, VGND's generated.
    assert_eq!(reached, [("VPWR", 2, 1, 2, 7), ("VGND", 2, 1, 2, 7)]);
    let text = output();
    let (pins, geometry) = judged("whole", CELLS, &text);
    assert_eq!(pins.status(), Status::Pass, "{:?}", pins.findings);
    assert_eq!(geometry.status(), Status::Pass, "{:?}", geometry.findings);

    let (pins, geometry) = judged("cut", CELLS, &replaced(&text, LONE_VIA, ""));
    assert_eq!(pins.status(), Status::Pass, "{:?}", pins.findings);
    let found: Vec<_> = geometry
        .findings
        .iter()
        .map(|f| (f.status, f.code, f.subject.as_str()))
        .collect();
    assert_eq!(found, [(Status::Fail, "net_open", "VPWR")]);
}

#[test]
fn rails_alternate_with_the_rows_and_every_crossing_has_a_via() {
    let text = output();
    for wire in [
        // Ground at the bottom of the N rows and, flipped, atop the FS row.
        "FOLLOWPIN ( 0 0 ) ( 8400 0 )",
        "FOLLOWPIN ( 0 5600 ) ( 8400 5600 )",
        "FOLLOWPIN ( 0 2800 ) ( 8400 2800 )",
        "FOLLOWPIN ( 0 8400 ) ( 8400 8400 )",
        "STRIPE ( 2100 -1400 ) ( 2100 9800 )",
        "STRIPE ( 5460 -1400 ) ( 5460 9800 )",
        "( 2100 2800 ) S2_Cut2_S3",
        "( 2100 8400 ) S2_Cut2_S3",
        "( 5460 0 ) S2_Cut2_S3",
        "( 5460 5600 ) S2_Cut2_S3",
    ] {
        assert!(text.contains(wire), "{wire} in\n{text}");
    }
}

#[test]
fn rail_polarity_is_independent_of_how_pin_metal_is_partitioned() {
    let expected = run(DESIGN, REQUEST).unwrap();
    let upper_rail = "RECT 0 2.66 0.84 2.8 ;";
    for interior in [
        "RECT 0.35 0.42 0.49 2.66 ;",
        "RECT 0.35 0.42 0.49 1.40 ; RECT 0.35 1.40 0.49 2.66 ;",
    ] {
        let cells = replaced(CELLS, upper_rail, &format!("{upper_rail} {interior}"));
        let outcome = run_with_cells(DESIGN, &cells, REQUEST).unwrap();
        assert_eq!(outcome, expected);
        let (pins, geometry) = judged("partitioned", &cells, &def::write(&outcome.design).unwrap());
        assert_eq!(pins.status(), Status::Pass, "{:?}", pins.findings);
        assert_eq!(geometry.status(), Status::Pass, "{:?}", geometry.findings);
    }
}

#[test]
fn rail_polarity_uses_the_requested_width_and_lef_origin() {
    // In the placed cell the pin edges are 140 DBU in from both row edges.
    let cells = replaced(CELLS, "ORIGIN 0 0 ;", "ORIGIN 0 0.28 ;");
    let cells = replaced(&cells, "RECT 0 2.66 0.84 2.8", "RECT 0 2.24 0.84 2.38");
    let cells = replaced(&cells, "RECT 0 0 0.84 0.14", "RECT 0 -0.14 0.84 0");
    let expected = run(DESIGN, REQUEST).unwrap();
    assert_eq!(run_with_cells(DESIGN, &cells, REQUEST).unwrap(), expected);

    let narrow = replaced(REQUEST, "\"width\": 280", "\"width\": 140");
    let err = run_with_cells(DESIGN, &cells, &narrow).unwrap_err();
    assert!(
        matches!(err, PowerError::Unsupported(ref why) if why.contains("row edge rail on S2")),
        "{err}"
    );
}

#[test]
fn a_pin_polygon_must_meet_the_rail_with_its_actual_metal() {
    // The first triangle crosses the upper rail. The second one's bounding
    // box meets the lower rail, but its metal ends outside the cell there.
    let cells = replaced(
        CELLS,
        "RECT 0 2.66 0.84 2.8 ;",
        "POLYGON 0.21 2.52 0.21 2.8 0.49 2.8 ;
        POLYGON -0.28 0.14 -0.28 0.56 0.14 0.56 ;",
    );
    let cells = replaced(&cells, "RECT 0 0 0.84 0.14", "RECT 0 0.42 0.84 0.56");
    let input = floorplan(DESIGN);
    let request = Request::parse_json(REQUEST).unwrap();
    let expected = generate(&input, &library(CELLS), &request).unwrap();
    assert_eq!(
        generate(&input, &library(&cells), &request).unwrap(),
        expected
    );
}

#[test]
fn the_output_keeps_the_design_round_trips_and_repeats() {
    let input = design(DESIGN);
    let outcome = run(DESIGN, REQUEST).expect("the grid builds");
    let text = output();
    assert_eq!(text, output());
    let read = design(&text);
    assert_eq!(read, outcome.design);
    assert_eq!(read.components, input.components);
    assert_eq!(read.nets, input.nets);
    assert_eq!(read.rows, input.rows);
    assert_eq!(read.tracks, input.tracks);
    assert_eq!(read.blockages, input.blockages);
    assert_eq!(read.die_area, input.die_area);
    // The input's pins are unchanged, and only VGND lacked one.
    assert_eq!(read.pins[..input.pins.len()], input.pins);
    assert_eq!(read.pins.len(), input.pins.len() + 1);
    // The router reads the result as supply wiring that takes tracks away.
    let gcells = replaced(
        &text,
        "TRACKS X 210 DO 20 STEP 420 LAYER S1 ;",
        "TRACKS X 210 DO 20 STEP 420 LAYER S1 ;\nTRACKS Y 140 DO 30 STEP 280 LAYER S2 ;\n\
         GCELLGRID X 0 DO 13 STEP 700 ;\nGCELLGRID Y 0 DO 13 STEP 700 ;",
    );
    supply(
        &design(&gcells),
        &library(CELLS),
        1,
        PlacedObstructions::Excluded,
    )
    .expect("the router's supply reads the wiring");
}

#[test]
fn unplaced_cells_get_a_grid_and_unverified_contact() {
    let unplaced = replaced(DESIGN, "u5 CellA + PLACED ( 2520 5600 ) N", "u5 CellA");
    let outcome = run(&unplaced, REQUEST).expect("the grid builds");
    assert!(!outcome.report.contact_verified());
    assert_eq!(
        outcome.report.unverified,
        [
            ("u5/VPWR".to_owned(), "unplaced"),
            ("u5/VGND".to_owned(), "unplaced")
        ]
    );
    assert!(outcome
        .report
        .to_json()
        .contains("\"contact\":\"unverified\""));
}

#[test]
fn a_blocked_strap_or_via_is_an_error() {
    let blocked = replaced(
        DESIGN,
        "BLOCKAGES 1 ;",
        "BLOCKAGES 2 ;\n    - LAYER S3 RECT ( 2000 3500 ) ( 2200 3600 ) ;",
    );
    assert_eq!(
        error(&blocked, REQUEST),
        "obstructed: net VPWR, the S3 strap at x 2100 meets blockage 0 on S3"
    );
    let at_via = replaced(
        DESIGN,
        "BLOCKAGES 1 ;",
        "BLOCKAGES 2 ;\n    - LAYER Cut2 RECT ( 2000 2700 ) ( 2200 2900 ) ;",
    );
    assert_eq!(
        error(&at_via, REQUEST),
        "obstructed: net VPWR, via S2_Cut2_S3 at 2100 2800 meets blockage 0 on Cut2"
    );
    // Power blockages do not apply to supply metal.
    let exempt = replaced(&blocked, "LAYER S3 RECT", "LAYER S3 + EXCEPTPGNET RECT");
    run(&exempt, REQUEST).expect("the blockage is for signals");
    // A macro in the strap's path.
    let macro_ = replaced(
        &replaced(DESIGN, "COMPONENTS 6 ;", "COMPONENTS 7 ;"),
        "END COMPONENTS",
        "    - m BlockA + FIXED ( 4620 2800 ) N ;\nEND COMPONENTS",
    );
    assert_eq!(
        error(&macro_, REQUEST),
        "obstructed: net VGND, the S3 strap at x 5460 meets macro m"
    );
}

#[test]
fn a_strap_must_clear_an_exposed_macro_signal_pin() {
    let cells = replaced(
        CELLS,
        "END LIBRARY",
        "MACRO Pad CLASS BLOCK ; SIZE 0.84 BY 0.70 ;
           PIN PAD DIRECTION INOUT ; USE SIGNAL ;
             PORT LAYER S3 ; RECT 0 0.2 0.3 0.5 ; END
           END PAD
         END Pad
         END LIBRARY",
    );
    let input = replaced(
        DESIGN,
        "COMPONENTS 6 ;",
        "COMPONENTS 7 ;\n    - m Pad + FIXED ( 2250 8950 ) N ;",
    );
    let touching = replaced(&input, "- n2 ( u0 Y )", "- n2 ( m PAD ) ( u0 Y )");
    let clear = replaced(&touching, "2250 8950", "2255 8950");
    let outcome = run_with_cells(&clear, &cells, REQUEST).unwrap();
    let grid = def::write(&outcome.design).unwrap();
    let (_, geometry) = judged("macro-gap", &cells, &grid);
    assert_eq!(geometry.status(), Status::Pass, "{:?}", geometry.findings);
    let (_, geometry) = judged(
        "macro-touch",
        &cells,
        &replaced(&grid, "2255 8950", "2250 8950"),
    );
    assert!(geometry
        .findings
        .iter()
        .any(|f| f.code == "power_net_short" && f.subject == "VPWR" && f.message.contains("n2")));

    let err =
        run_with_cells(&touching, &cells, REQUEST).expect_err("the strap would short the pin");
    assert_eq!(
        err.to_string(),
        "obstructed: net VPWR, the S3 strap at x 2100 meets pin m/PAD"
    );

    let supply_pad = replaced(
        &cells,
        "PIN PAD DIRECTION INOUT ; USE SIGNAL",
        "PIN PAD DIRECTION INOUT ; USE POWER",
    );
    let abutting = run_with_cells(&input, &supply_pad, REQUEST).unwrap();
    assert_eq!(abutting.report.supplies[0].reached_pins, 8);
}

#[test]
fn an_unconnected_rail_is_an_error() {
    let one_strap = replaced(
        REQUEST,
        r#"{ "net": "VPWR", "layer": "S3", "width": 300, "pitch": 8400, "offset": 2100 },"#,
        "",
    );
    assert_eq!(
        error(DESIGN, &one_strap),
        "unconnected: net VPWR, the rail of row ROW_2 at y 8400 does not reach \
         the rest of the grid"
    );
    // A blockage that cuts a rail leaves the far piece without a strap.
    let cut = replaced(
        DESIGN,
        "BLOCKAGES 1 ;",
        "BLOCKAGES 2 ;\n    - LAYER S2 RECT ( 7000 8300 ) ( 7100 8500 ) ;",
    );
    assert!(error(&cut, REQUEST).starts_with("unconnected: net VPWR, the rail of row ROW_2"));
}

#[test]
fn a_pin_the_rails_miss_is_an_error_that_names_its_row() {
    // Off the row grid, so no rail passes under its pins.
    let moved = replaced(DESIGN, "( 2520 5600 ) N", "( 2520 5950 ) N");
    assert_eq!(
        error(&moved, REQUEST),
        "unreached pin: net VPWR does not reach u5/VPWR in row ROW_2"
    );
    let port = replaced(DESIGN, "( 2100 9600 ) N", "( 3000 9600 ) N");
    assert_eq!(
        error(&port, REQUEST),
        "unreached pin: net VPWR does not reach PIN VPWR"
    );
}

#[test]
fn metal_of_another_net_is_kept_off() {
    let routed = replaced(
        DESIGN,
        "- n2 ( u0 Y ) ( u1 A ) ;",
        "- n2 ( u0 Y ) ( u1 A ) + ROUTED S3 ( 1900 4000 ) ( 2300 4000 ) ;",
    );
    assert_eq!(
        error(&routed, REQUEST),
        "obstructed: net VPWR, the S3 strap at x 2100 meets the metal of net n2"
    );
    // The two supplies' straps on top of one another.
    let shorted = replaced(REQUEST, "\"offset\": 5460", "\"offset\": 2300");
    assert!(error(DESIGN, &shorted).contains("of net V"));
}

#[test]
fn a_supply_port_can_touch_only_its_own_grid() {
    let short = replaced(DESIGN, "( 150 150 )", "( 3400 150 )");
    assert_eq!(
        error(&short, REQUEST),
        "obstructed: net VGND, the S3 strap at x 5460 meets the metal of net VPWR"
    );
}

fn floorplan(text: &str) -> Design {
    let mut input = design(text);
    for component in &mut input.components {
        component.placement = def::Placement::Unplaced;
    }
    input
}

/// Shift the fixture via's rectangles on the indicated layers in DEF DBU.
fn shifted_via(dx: i64, layers: &[&str]) -> Technology {
    let mut tech = library(CELLS);
    let via = tech
        .vias
        .iter_mut()
        .find(|v| v.name == "S2_Cut2_S3")
        .unwrap();
    for layer in &mut via.layers {
        if layers.contains(&layer.name.as_str()) {
            for shape in &mut layer.shapes {
                let lef::ViaShape::Rect { corners, .. } = shape else {
                    panic!("the fixture via is rectangular")
                };
                for (x, _) in corners {
                    *x += dx;
                }
            }
        }
    }
    tech
}

#[test]
fn a_via_must_physically_join_both_wires_at_each_crossing() {
    let request = Request::parse_json(REQUEST).unwrap();
    for tech in [
        shifted_via(500, &["S2", "Cut2", "S3"]),
        shifted_via(500, &["Cut2"]),
    ] {
        for input in [design(DESIGN), floorplan(DESIGN)] {
            let err = generate(&input, &tech, &request).unwrap_err();
            assert!(
                matches!(err, PowerError::Unconnected { ref net, ref wire }
                if net == "VGND" && wire.contains("via S2_Cut2_S3")),
                "{err}"
            );
        }
    }
}

#[test]
fn an_alternate_feed_cannot_hide_a_missed_crossing() {
    // The eccentric pads still join a vertical strap to a full-width rail.
    let tech = shifted_via(200, &["S2", "Cut2", "S3"]);
    let mut request = Request::parse_json(REQUEST).unwrap();
    let mut second = request.straps[0].clone();
    second.offset = 840;
    request.straps.push(second);
    generate(&floorplan(DESIGN), &tech, &request).unwrap();

    // Shorten the top row to end at the x=2100 crossing. There the lower
    // pad misses the rail. The second strap at x=840 still feeds the rail.
    let shortened = replaced(
        DESIGN,
        "ROW ROW_2 LokRow 0 5600 N DO 20",
        "ROW ROW_2 LokRow 0 5600 N DO 5",
    );
    let err = generate(&floorplan(&shortened), &tech, &request).unwrap_err();
    assert!(
        matches!(err, PowerError::Unconnected { ref net, ref wire }
        if net == "VPWR" && wire.contains("via S2_Cut2_S3 at 2100 8400")),
        "{err}"
    );
}

#[test]
fn the_entire_grid_must_be_one_component_even_before_placement() {
    // Each crossing still has a working pad/cut/pad path, but each via also
    // carries an isolated island of S3. Pin reachability cannot detect it.
    let tech = replaced(
        TECH,
        "END S2_Cut2_S3",
        "RECT ( 0.6 0.3 ) ( 0.7 0.4 ) ;\nEND S2_Cut2_S3",
    );
    let mut library = lef::parse(&tech).unwrap();
    lef::load_cells(CELLS, &mut library).unwrap();
    let err = generate(
        &floorplan(DESIGN),
        &library,
        &Request::parse_json(REQUEST).unwrap(),
    )
    .unwrap_err();
    assert!(
        matches!(err, PowerError::Unconnected { ref net, ref wire }
        if net == "VPWR" && wire.contains("via metal on S3")),
        "{err}"
    );
}

#[test]
fn every_row_edge_needs_a_surviving_rail() {
    // The neighbour's extension of a rail cannot stand in for a wholly
    // obstructed edge, even when the two ranges meet on a common row line.
    let neighbour = replaced(
        DESIGN,
        "ROW ROW_2 LokRow 0 5600 N DO 20",
        "ROW ROW_2a LokRow 0 5600 N DO 10 BY 1 STEP 420 0 ;\nROW ROW_2 LokRow 4200 5600 N DO 10",
    );
    for (input, start) in [(DESIGN, 0), (neighbour.as_str(), 4200)] {
        let blocked = replaced(
            input,
            "BLOCKAGES 1 ;",
            &format!("BLOCKAGES 2 ;\n    - LAYER S2 RECT ( {start} 8200 ) ( 8400 8600 ) ;"),
        );
        let message = generate(
            &floorplan(&blocked),
            &library(CELLS),
            &Request::parse_json(REQUEST).unwrap(),
        )
        .unwrap_err()
        .to_string();
        assert!(
            message.contains("VPWR") && message.contains("row ROW_2 at y 8400"),
            "{message}"
        );
    }
}

#[test]
fn migration_refuses_a_regular_supply_with_a_nondefault_rule() {
    let text = replaced(
        DESIGN,
        "NETS 2 ;",
        "NONDEFAULTRULES 1 ;\n- wide + LAYER S2 WIDTH 280 ;\nEND NONDEFAULTRULES\n\
         NETS 3 ;\n- VPWR ( PIN VPWR ) + NONDEFAULTRULE wide ;",
    );
    let input = design(&text);
    assert_eq!(design(&def::write(&input).unwrap()), input);
    let err = run(&text, REQUEST).unwrap_err();
    assert!(
        matches!(err, PowerError::Conflict(ref why) if why.contains("VPWR") && why.contains("NONDEFAULTRULE wide")),
        "{err}"
    );
}

#[test]
fn every_routed_port_must_be_reached_but_each_pin_counts_once() {
    let shape = "+ LAYER S3 ( -150 -150 ) ( 150 150 )";
    let first = format!("+ PORT {shape} + PLACED ( 2100 9000 ) N");
    let second = format!("+ PORT {shape}");
    let input = replaced(DESIGN, shape, &format!("{first} {second}"));
    let outcome = run(&input, REQUEST).unwrap();
    assert_eq!(outcome.report.supplies[0].reached_pins, 7);
    let missed = replaced(&input, "( 2100 9600 )", "( 3100 9600 )");
    assert_eq!(
        error(&missed, REQUEST),
        "unreached pin: net VPWR does not reach PIN VPWR"
    );

    // An unplaced port can occur before a placed port in the same pin.
    let mixed = replaced(&input, " + PLACED ( 2100 9000 ) N", "");
    let outcome = run(&mixed, REQUEST).unwrap();
    assert_eq!(outcome.report.supplies[0].reached_pins, 6);
    assert_eq!(
        outcome.report.unverified,
        [("PIN VPWR".to_owned(), "unplaced")]
    );
    assert_eq!(
        error(&replaced(&mixed, "( 2100 9600 )", "( 3100 9600 )"), REQUEST),
        "unreached pin: net VPWR does not reach PIN VPWR"
    );
}

#[test]
fn well_only_ports_are_reported_by_distinct_pin_before_truncation() {
    let tech = replaced(
        TECH,
        "LAYER Lok\n",
        "LAYER Well TYPE MASTERSLICE ; END Well\nLAYER Lok\n",
    );
    let mut library = lef::parse(&tech).unwrap();
    let mut wells = String::new();
    // Four well pins per cell, two ports apiece, on six instances.
    for name in ["BP0", "BP1", "BP2", "BP3"] {
        wells.push_str(&format!(
            "PIN {name} DIRECTION INOUT ; USE POWER ;\n\
            PORT LAYER Well ; RECT 0 0 0.1 0.1 ; END\n\
            PORT LAYER Well ; RECT 0.2 0.2 0.3 0.3 ; END\nEND {name}\n"
        ));
    }
    lef::load_cells(
        &replaced(CELLS, "  PIN A", &format!("{wells}  PIN A")),
        &mut library,
    )
    .unwrap();
    let outcome = generate(
        &design(DESIGN),
        &library,
        &Request::parse_json(REQUEST).unwrap(),
    )
    .unwrap();
    assert_eq!(outcome.report.supplies[0].reached_pins, 7);
    assert_eq!(outcome.report.unverified.len(), UNVERIFIED_LIMIT);
    assert_eq!(outcome.report.unverified_omitted, 24 - UNVERIFIED_LIMIT);
    let mut seen = std::collections::BTreeSet::new();
    for (pin, reason) in &outcome.report.unverified {
        assert!(seen.insert(pin));
        let (instance, name) = pin.split_once('/').unwrap();
        assert!(["u0", "u1", "u2", "u3", "u4", "u5"].contains(&instance));
        assert!(["BP0", "BP1", "BP2", "BP3"].contains(&name));
        assert_eq!(*reason, "well_only");
    }
}

#[test]
fn bad_requests_are_named() {
    let cases = [
        (
            r#""layer": "S2", "width": 280"#,
            r#""layer": "M9", "width": 280"#,
            "unknown layer",
        ),
        (
            r#""layer": "S2", "width": 280"#,
            r#""layer": "Cut1", "width": 280"#,
            "incompatible layer",
        ),
        (
            r#""net": "VPWR", "layer": "S3""#,
            r#""net": "VPWR", "layer": "S2""#,
            "incompatible layer",
        ),
        (r#"["S2_Cut2_S3"]"#, r#"["nope"]"#, "unknown via"),
        (
            r#"["S2_Cut2_S3"]"#,
            r#"["S1_Cut1_S2"]"#,
            "incompatible via layers",
        ),
        (
            r#"["S2_Cut2_S3"]"#,
            r#"["S2_Cut2_S3", "S1_Cut1_S2"]"#,
            "incompatible via layers",
        ),
        (r#""width": 280"#, r#""width": 281"#, "invalid dimension"),
        (r#""width": 280"#, r#""width": 0"#, "invalid dimension"),
        (
            r#""width": 300, "pitch": 8400"#,
            r#""width": 200, "pitch": 8400"#,
            "invalid dimension",
        ),
        (r#""pitch": 8400"#, r#""pitch": 300"#, "invalid dimension"),
        (r#""offset": 2100"#, r#""offset": -1"#, "invalid dimension"),
        (
            r#""offset": 2100"#,
            r#""offset": 9000"#,
            "invalid dimension",
        ),
        (r#""use": "GROUND""#, r#""use": "POWER""#, "invalid request"),
        (
            r#""net": "VPWR", "layer""#,
            r#""net": "VDD", "layer""#,
            "invalid request",
        ),
        (r#""rails""#, r#""extra": 1, "rails""#, "invalid request"),
        ("power-request/1", "power-request/2", "invalid request"),
    ];
    for (from, to, expected) in cases {
        let message = error(DESIGN, &replaced(REQUEST, from, to));
        assert!(message.starts_with(expected), "{to}: {message}");
    }
}

#[test]
fn existing_supply_records_are_taken_in_or_refused() {
    // Connections without wiring carry over, from NETS too, listed once.
    let listed = replaced(
        DESIGN,
        "NETS 2 ;",
        "SPECIALNETS 1 ;\n    - VGND ( * VGND ) + USE GROUND ;\nEND SPECIALNETS\n\
         NETS 3 ;\n    - VPWR ( u0 VPWR ) ( PIN VPWR ) ;",
    );
    let outcome = run(&listed, REQUEST).expect("the records are taken in");
    assert_eq!(outcome.design.nets, design(DESIGN).nets);
    assert!(
        outcome
            .design
            .net_order
            .iter()
            .all(|k| *k == NetKind::Special)
            || outcome.design.net_order.is_empty()
    );
    let text = def::write(&outcome.design).expect("the DEF writes");
    assert!(
        text.contains("- VGND ( * VGND ) ( PIN VGND ) + USE GROUND"),
        "{text}"
    );
    assert_eq!(text.matches("( u0 VPWR )").count(), 1);
    assert_eq!(design(&text), outcome.design);
    let (_, geometry) = judged("listed", CELLS, &text);
    assert_eq!(geometry.status(), Status::Pass, "{:?}", geometry.findings);

    let special = |record: &str| {
        replaced(
            DESIGN,
            "NETS 2 ;",
            &format!("SPECIALNETS 1 ;\n    {record} ;\nEND SPECIALNETS\nNETS 2 ;"),
        )
    };
    let conflicts = [
        special("- VPWR + USE POWER + ROUTED S2 280 ( 0 0 ) ( 100 0 )"),
        special("- VPWR + USE GROUND"),
        special("- VPWR ( u0 VGND )"),
        special("- VPWR ( u0 A )"),
        special("- other ( u0 VPWR )"),
        special("- other ( * VGND )"),
        special("- other ( PIN VPWR )"),
        replaced(DESIGN, "+ USE POWER\n", "+ USE GROUND\n"),
        replaced(DESIGN, "+ NET VPWR", "+ NET VDD"),
    ];
    for input in conflicts {
        let message = error(&input, REQUEST);
        assert!(
            message.starts_with("conflicting supply record"),
            "{message}"
        );
    }
    // A second run does not add to the grid.
    assert!(error(&output(), REQUEST).starts_with("conflicting supply record"));
}

#[test]
fn wildcard_ownership_excludes_explicitly_connected_pins() {
    let cells = replaced(
        CELLS,
        "END LIBRARY",
        "MACRO PowerPad CLASS PAD ; SIZE 0.84 BY 0.70 ;
            PIN PAD DIRECTION INOUT ; USE POWER ;
              PORT LAYER S3 ; RECT 0 0 0.3 0.3 ; END
            END PAD
        END PowerPad
        MACRO SignalPad CLASS PAD ; SIZE 0.84 BY 0.70 ;
            PIN PAD DIRECTION INOUT ; USE SIGNAL ;
              PORT LAYER S3 ; RECT 0 0 0.3 0.3 ; END
            END PAD
        END SignalPad
        END LIBRARY",
    );
    let input = replaced(
        DESIGN,
        "COMPONENTS 6 ;",
        "COMPONENTS 8 ;\n    - p PowerPad ;\n    - s SignalPad ;",
    );
    let input = replaced(&input, "- n2 ( u0 Y )", "- n2 ( s PAD ) ( u0 Y )");
    let explicit = replaced(
        &input,
        "NETS 2 ;",
        "SPECIALNETS 1 ;\n    - VPWR ( p PAD ) + USE POWER ;\nEND SPECIALNETS\nNETS 2 ;",
    );
    let expected = run_with_cells(&explicit, &cells, REQUEST).unwrap();
    assert_eq!(
        expected.report.unverified,
        [("p/PAD".to_owned(), "unplaced")]
    );

    // A wildcard on either the supply or the signal binds the remaining pad.
    for pin in ["( p PAD )", "( s PAD )"] {
        let wildcard = replaced(&explicit, pin, "( * PAD )");
        let outcome = run_with_cells(&wildcard, &cells, REQUEST).unwrap();
        assert_eq!(outcome.report, expected.report);
        let written = def::write(&outcome.design).unwrap();
        assert_eq!(
            written,
            replaced(&def::write(&expected.design).unwrap(), pin, "( * PAD )")
        );
    }
    let unbound = replaced(
        &replaced(&explicit, "( p PAD )", "( * PAD )"),
        "( s PAD )",
        "",
    );
    assert!(matches!(
        run_with_cells(&unbound, &cells, REQUEST),
        Err(PowerError::Conflict(_))
    ));
}

#[test]
fn the_command_writes_the_library_result_or_nothing() {
    let dir = scratch("command");
    let lefs = [
        write(&dir, "technology.lef", TECH),
        write(&dir, "cells.lef", CELLS),
    ];
    let def_in = write(&dir, "design.def", DESIGN);
    let good = write(&dir, "good.json", REQUEST);
    let bad = write(&dir, "bad.json", &replaced(REQUEST, "S2_Cut2_S3", "nope"));
    let command = |request: &Path, out: &str| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_ariadne-power"));
        command
            .args(["--lef".as_ref(), lefs[0].as_os_str()])
            .args(["--lef".as_ref(), lefs[1].as_os_str()])
            .args(["--def".as_ref(), def_in.as_os_str()])
            .args(["--request".as_ref(), request.as_os_str()])
            .args(["--def-out".as_ref(), dir.join(out).as_os_str()]);
        command
    };
    let done = command(&good, "out.def").output().unwrap();
    assert_eq!(done.status.code(), Some(0), "{done:?}");
    let written = std::fs::read_to_string(dir.join("out.def")).expect("the DEF");
    assert_eq!(written, format!("{}\n", output()));
    let report = run(DESIGN, REQUEST).expect("the grid builds").report;
    assert_eq!(
        String::from_utf8_lossy(&done.stdout),
        format!("{}\n", report.to_json())
    );
    let report_path = dir.join("report.json");
    let to_file = command(&good, "file.def")
        .arg("--output")
        .arg(&report_path)
        .output()
        .unwrap();
    assert!(to_file.status.success(), "{to_file:?}");
    assert!(to_file.stdout.is_empty());
    assert_eq!(std::fs::read(&report_path).unwrap(), done.stdout);
    assert_eq!(
        std::fs::read_to_string(dir.join("file.def")).unwrap(),
        written
    );

    let alias = command(&good, "out.def")
        .arg("--output")
        .arg(dir.join("out.def"))
        .output()
        .unwrap();
    assert_eq!(alias.status.code(), Some(2), "{alias:?}");
    assert_eq!(
        std::fs::read_to_string(dir.join("out.def")).unwrap(),
        written
    );

    let refused = command(&bad, "none.def").output().unwrap();
    assert_eq!(refused.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&refused.stderr).contains("unknown via"));
    assert!(!dir.join("none.def").exists());
}

#[test]
fn openroad_reads_the_generated_def_without_warnings() {
    let present = Command::new("openroad")
        .arg("-version")
        .output()
        .is_ok_and(|output| output.status.success());
    if !present {
        eprintln!("SKIPPED: this test needs openroad on PATH and it is not installed");
        return;
    }
    // The second grid has minimum-area wires.
    let stacked = run(DESIGN, &stacked_request()).expect("the grid builds");
    let stacked = def::write(&stacked.design).expect("the DEF writes");
    for (name, text) in [("openroad", output()), ("openroad-stacked", stacked)] {
        let dir = scratch(name);
        write(&dir, "technology.lef", TECH);
        write(&dir, "cells.lef", CELLS);
        write(&dir, "out.def", &text);
        write(
            &dir,
            "import.tcl",
            "read_lef technology.lef\nread_lef cells.lef\nread_def out.def\n\
         puts \"ARIADNE IMPORT OK [llength [[ord::get_db_block] getNets]]\"\nexit 0\n",
        );
        let run = Command::new("openroad")
            .args(["-no_init", "-exit", "import.tcl"])
            .current_dir(&dir)
            .output()
            .expect("openroad runs");
        let log = String::from_utf8_lossy(&run.stdout).into_owned()
            + &String::from_utf8_lossy(&run.stderr);
        assert!(run.status.success(), "{log}");
        assert!(log.contains("ARIADNE IMPORT OK 4"), "{log}");
        assert!(
            !log.contains("[WARNING") && !log.contains("[ERROR"),
            "{log}"
        );
    }
}

/// The request with a `Lok` strap, so that `S1` and `S2` carry via pads
/// alone where it crosses the `VPWR` strap.
fn stacked_request() -> String {
    replaced(
        &replaced(
            REQUEST,
            r#"["S2_Cut2_S3"]"#,
            r#"["Lok_Kontakt_S1", "S1_Cut1_S2", "S2_Cut2_S3"]"#,
        ),
        r#""straps": ["#,
        r#""straps": [
    { "net": "VPWR", "layer": "Lok", "width": 170, "pitch": 9000, "offset": 4000 },"#,
    )
}

#[test]
fn layers_further_apart_are_joined_by_a_stack_of_vias() {
    let stacked = stacked_request();
    let outcome = run(DESIGN, &stacked).expect("the grid builds");
    // Two rail crossings, and three vias where the two straps cross.
    assert_eq!(outcome.report.supplies[0].vias, 5);
    let text = def::write(&outcome.design).expect("the DEF writes");
    assert_eq!(
        text,
        def::write(&run(DESIGN, &stacked).unwrap().design).unwrap()
    );
    // The pads are 0.0289 um2, under the 0.06 um2 of `S1` and `S2`. One wire
    // on each, along the layer's direction, brings the stack up to it.
    for wire in [
        "S1 170 + SHAPE STRIPE ( 2100 3825 ) ( 2100 4180 )",
        "S2 170 + SHAPE STRIPE ( 1925 4000 ) ( 2280 4000 )",
    ] {
        assert_eq!(text.matches(wire).count(), 1, "{wire} in\n{text}");
    }
    let (_, geometry) = judged("stacked", CELLS, &text);
    assert_eq!(geometry.status(), Status::Pass, "{:?}", geometry.findings);

    // Without `AREA` the grid is the wires and vias alone.
    let mut tech = library(CELLS);
    for layer in &mut tech.layers {
        if let lef::LayerKind::Routing(routing) = &mut layer.kind {
            routing.min_area = None;
        }
    }
    let request = Request::parse_json(&stacked).unwrap();
    let plain = generate(&design(DESIGN), &tech, &request).unwrap();
    assert_eq!(plain.report, outcome.report);
    let segments = |design: &Design| design.special_nets[0].routes[0].segments.clone();
    let (plain, patched) = (segments(&plain.design), segments(&outcome.design));
    assert_eq!(patched.len(), plain.len() + 2);
    assert_eq!(patched[..plain.len()], plain);
}

fn range_grid(
    layer: &str,
    min: &str,
    input: &str,
    request: &Request,
) -> Result<Outcome, PowerError> {
    let source = replaced(
        TECH,
        &format!("END {layer}\n"),
        &format!("  SPACING 0.28 RANGE {min} 0.60 ;\nEND {layer}\n"),
    );
    let mut tech = lef::parse(&source).unwrap();
    lef::load_cells(CELLS, &mut tech).unwrap();
    generate(&design(input), &tech, request)
}

#[test]
fn spacing_ranges_separate_opposite_straps() {
    let mut request = Request::parse_json(REQUEST).unwrap();
    // S3 straps are 300 wide. VPWR is centred at x=2100.
    for gap in [200, 279, 280] {
        request.straps[1].offset = 2400 + gap;
        let out = range_grid("S3", "0.30", DESIGN, &request);
        if gap < 280 {
            assert!(
                matches!(out, Err(PowerError::Obstructed { ref obstacle, .. })
                if obstacle.contains("VGND") && obstacle.contains("280 DBU")),
                "{out:?}"
            );
        } else {
            out.unwrap();
        }
        range_grid("S3", "0.301", DESIGN, &request).unwrap();
    }
}

#[test]
fn spacing_ranges_keep_rails_clear_of_foreign_wires() {
    let mut request = Request::parse_json(REQUEST).unwrap();
    // A ten-DBU stroke still has its stated width of 300. Its lower edge
    // is 200 DBU above the 280-wide rail, which does not trigger the rule.
    let short = replaced(
        DESIGN,
        "NETS 2 ;",
        "SPECIALNETS 1 ;
        - aux + ROUTED S2 300 ( 5000 490 ) ( 5010 490 ) ;
        END SPECIALNETS NETS 2 ;",
    );
    let out = range_grid("S2", "0.30", &short, &request);
    assert!(
        matches!(out, Err(PowerError::Obstructed { ref obstacle, .. })
        if obstacle.contains("aux")),
        "{out:?}"
    );
    range_grid("S2", "0.301", &short, &request).unwrap();

    // The bottom S2 rail ends at y=150. A 140-wide signal runs above it.
    request.rails.width = 300;
    for gap in [200, 280] {
        let y = 150 + gap + 70;
        let routed = replaced(
            DESIGN,
            "- n2 ( u0 Y ) ( u1 A ) ;",
            &format!("- n2 ( u0 Y ) ( u1 A ) + ROUTED S2 ( 5000 {y} ) ( 6000 {y} ) ;"),
        );
        let out = range_grid("S2", "0.30", &routed, &request);
        if gap < 280 {
            assert!(
                matches!(out, Err(PowerError::Obstructed { ref wire, ref obstacle, .. })
                if wire.contains("rail") && obstacle.contains("n2")),
                "{out:?}"
            );
        } else {
            out.unwrap();
        }
        range_grid("S2", "0.301", &routed, &request).unwrap();
    }
}

/// The design with the metal of its pin `in_a` replaced by a polygon.
fn polygon_pin(layer: &str, outline: &str, x: i64, y: i64) -> String {
    shaped_pin(&format!("POLYGON {layer} {outline}"), x, y)
}

#[test]
fn a_polygon_pin_keeps_its_width_however_its_outline_is_split() {
    let request = Request::parse_json(REQUEST).unwrap();
    // The bottom S2 rail ends at y=140. A vertex on a straight side cuts the
    // pin into slabs narrower than the pin.
    let refused = |outline: &str, gap: i64| {
        let pin = polygon_pin("S2", outline, 5000, 140 + gap);
        match range_grid("S2", "0.30", &pin, &request) {
            Ok(_) => false,
            Err(PowerError::Obstructed { obstacle, .. }) => {
                assert!(obstacle.contains("280 DBU") && obstacle.contains("n1"));
                true
            }
            Err(other) => panic!("{other}"),
        }
    };
    // 400 wide, inside the range. Its slabs are 200 high.
    for outline in [
        "( 0 0 ) ( 400 0 ) ( 400 400 ) ( 0 400 )",
        "( 0 0 ) ( 400 0 ) ( 400 200 ) ( 400 400 ) ( 0 400 )",
    ] {
        for (gap, expected) in [(200, true), (279, true), (280, false)] {
            assert_eq!(refused(outline, gap), expected, "{outline} at {gap}");
        }
    }
    // 700 wide, above the range. Its slabs are 350 high, inside the range.
    for outline in [
        "( 0 0 ) ( 700 0 ) ( 700 700 ) ( 0 700 )",
        "( 0 0 ) ( 700 0 ) ( 700 350 ) ( 700 700 ) ( 0 700 )",
    ] {
        assert!(!refused(outline, 200), "{outline}");
    }
}

#[test]
fn coincident_strokes_each_keep_their_width() {
    let request = Request::parse_json(REQUEST).unwrap();
    // Both draw the same 700 by 300 rectangle, whose lower edge is `gap`
    // above the rail. Only the first is as wide as the range allows.
    let refused = |strokes: &[i64], gap: i64| {
        let low = 140 + gap;
        let strokes: Vec<String> = strokes
            .iter()
            .map(|width| match width {
                300 => format!("S2 300 ( 5000 {0} ) ( 5700 {0} )", low + 150),
                _ => format!("S2 {width} ( 5350 {low} ) ( 5350 {} )", low + 300),
            })
            .collect();
        let routed = replaced(
            DESIGN,
            "NETS 2 ;",
            &format!(
                "SPECIALNETS 1 ; - aux + ROUTED {} ; END SPECIALNETS NETS 2 ;",
                strokes.join(" NEW ")
            ),
        );
        match range_grid("S2", "0.30", &routed, &request) {
            Ok(_) => false,
            Err(PowerError::Obstructed { obstacle, .. }) => {
                assert!(obstacle.contains("280 DBU") && obstacle.contains("aux"));
                true
            }
            Err(other) => panic!("{other}"),
        }
    };
    for strokes in [&[300][..], &[300, 700], &[700, 300], &[700, 300, 700]] {
        for (gap, expected) in [(200, true), (279, true), (280, false)] {
            assert_eq!(refused(strokes, gap), expected, "{strokes:?} at {gap}");
        }
    }
    assert!(!refused(&[700], 200));
}

#[test]
fn power_patches_clear_the_spacing_range_of_a_split_polygon_pin() {
    let request = Request::parse_json(&stacked_request()).unwrap();
    let gap = |outline: &str| {
        let pin = polygon_pin("S1", outline, 1600, 4380);
        let out = range_grid("S1", "0.30", &pin, &request).unwrap();
        let patch = out.design.special_nets[0].routes[0]
            .segments
            .iter()
            .find(|s| s.layer == "S1" && s.points.len() == 2)
            .expect("S1 patch");
        4380 - patch.points[1].location.1
    };
    let whole = gap("( 0 0 ) ( 1000 0 ) ( 1000 400 ) ( 0 400 )");
    assert!(whole >= 280);
    let split = gap("( 0 0 ) ( 1000 0 ) ( 1000 200 ) ( 1000 400 ) ( 0 400 )");
    assert_eq!(split, whole);
    // 700 wide in 350-high slabs leaves the patch where it was.
    let wide = gap("( 0 0 ) ( 1000 0 ) ( 1000 350 ) ( 1000 700 ) ( 0 700 )");
    assert_eq!(wide, 200);
}

/// The design with the metal of its pin `in_a` replaced by `shape`.
fn shaped_pin(shape: &str, x: i64, y: i64) -> String {
    replaced(
        DESIGN,
        "+ LAYER S1 ( -70 -70 ) ( 70 70 )
      + PLACED ( 210 -1330 ) N ;",
        &format!("+ {shape} + PLACED ( {x} {y} ) N ;"),
    )
}

/// The design with the layer blockage `shape` added.
fn with_blockage(shape: &str) -> String {
    replaced(
        DESIGN,
        "BLOCKAGES 1 ;",
        &format!("BLOCKAGES 2 ;\n    - {shape} ;"),
    )
}

#[test]
fn a_declared_width_replaces_the_drawn_one_beside_rails() {
    let request = Request::parse_json(REQUEST).unwrap();
    // The top of the bottom S2 rail is at y=140. A blockage cuts off the
    // right end of the rail, past its only strap. A pin refuses the run.
    let keeps_whole_rail = |input: &str| match range_grid("S2", "0.30", input, &request) {
        Ok(out) => out
            .design
            .special_nets
            .iter()
            .filter(|net| net.name == "VGND")
            .flat_map(|net| &net.routes[0].segments)
            .filter(|s| s.layer == "S2" && s.points.len() == 2)
            .any(|s| {
                let (from, to) = (s.points[0].location, s.points[1].location);
                from.1 == 0 && to.0 == 8400
            }),
        Err(PowerError::Obstructed { obstacle, .. }) => {
            assert!(
                obstacle.contains("280 DBU") && obstacle.contains("n1"),
                "{obstacle}:\n{input}"
            );
            false
        }
        Err(other) => panic!("{other}"),
    };
    // The drawn width, the declared one, and whether the range applies.
    for (size, declared, in_range) in [
        (140, None, false),
        (140, Some(299), false),
        (140, Some(300), true),
        (140, Some(600), true),
        (140, Some(601), false),
        (400, None, true),
        (400, Some(601), false),
    ] {
        let rule = declared.map_or(String::new(), |w| format!("DESIGNRULEWIDTH {w}"));
        let plus = if declared.is_some() { "+" } else { "" };
        for gap in [200, 279, 280] {
            let low = 140 + gap;
            let (right, top) = (8000 + size, low + size);
            let middle = low + size / 2;
            for input in [
                shaped_pin(
                    &format!("LAYER S2 {rule} ( 0 0 ) ( {size} {size} )"),
                    8000,
                    low,
                ),
                shaped_pin(
                    &format!(
                        "POLYGON S2 {rule} ( 0 0 ) ( {size} 0 ) ( {size} {} )
                         ( {size} {size} ) ( 0 {size} )",
                        size / 2
                    ),
                    8000,
                    low,
                ),
                with_blockage(&format!(
                    "LAYER S2 {plus} {rule} RECT ( 8000 {low} ) ( {right} {top} )"
                )),
                with_blockage(&format!(
                    "LAYER S2 {plus} {rule} POLYGON ( 8000 {low} ) ( {right} {low} )
                     ( {right} {middle} ) ( {right} {top} ) ( 8000 {top} )"
                )),
            ] {
                assert_eq!(
                    keeps_whole_rail(&input),
                    !in_range || gap == 280,
                    "{size} wide, {rule}, at {gap}:\n{input}"
                );
            }
        }
    }
}

#[test]
fn power_patches_clear_the_spacing_range_of_a_declared_width() {
    let request = Request::parse_json(&stacked_request()).unwrap();
    // The centred patch reaches y=4180.
    for (declared, in_range) in [(299, false), (300, true), (600, true), (601, false)] {
        let rule = format!("DESIGNRULEWIDTH {declared}");
        for input in [
            shaped_pin(&format!("LAYER S1 {rule} ( 0 0 ) ( 1000 140 )"), 1600, 4380),
            with_blockage(&format!(
                "LAYER S1 + {rule} RECT ( 1600 4380 ) ( 2600 4520 )"
            )),
        ] {
            let out = range_grid("S1", "0.30", &input, &request).unwrap();
            let patch = out.design.special_nets[0].routes[0]
                .segments
                .iter()
                .find(|s| s.layer == "S1" && s.points.len() == 2)
                .expect("S1 patch");
            let gap = 4380 - patch.points[1].location.1;
            if in_range {
                assert!(gap >= 280, "{declared}: {gap}");
            } else {
                assert_eq!(gap, 200, "{declared}");
            }
        }
    }
}

#[test]
fn power_patches_clear_the_spacing_range_of_nearby_metal() {
    let request = Request::parse_json(&stacked_request()).unwrap();
    // The centred patch reaches y=4180, above pads ending at 4085.
    let gap = |width: i64, bottom: i64| {
        let routed = replaced(DESIGN, "- n2 ( u0 Y ) ( u1 A ) ;",
            &format!("- n2 ( u0 Y ) ( u1 A ) + ROUTED S1 ( 1600 {bottom} 0 ) RECT ( 0 0 1000 {width} ) ;"));
        let out = range_grid("S1", "0.30", &routed, &request).unwrap();
        let patch = out.design.special_nets[0].routes[0]
            .segments
            .iter()
            .find(|s| s.layer == "S1" && s.points.len() == 2)
            .expect("S1 patch");
        bottom - patch.points[1].location.1
    };
    assert_eq!(gap(299, 4380), 200);
    assert!(gap(300, 4380) >= 280);
    assert_eq!(gap(600, 4460), 280);
    assert_eq!(gap(601, 4380), 200);
}

/// The grid of `request` over `input`, with a one-site cell whose supply pins
/// lie on `rail`, `height` apart, and `SPACING 0.28 RANGE 0.30 0.60` on
/// `ranged`, if any.
fn tiny_grid(
    (rail, height): (&str, f64),
    ranged: Option<&str>,
    input: &str,
    request: &Request,
    existing: &[def::Pin],
) -> Result<Outcome, PowerError> {
    let edge = height - 0.07;
    let mut source = replaced(
        TECH,
        "END LIBRARY",
        &format!(
            "SITE TinyRow CLASS CORE ; SIZE 0.42 BY {height:.2} ; END TinyRow
             MACRO Tiny
               CLASS CORE ; SIZE 0.42 BY {height:.2} ; SITE TinyRow ;
               PIN VGND DIRECTION INOUT ; USE GROUND ;
                 PORT LAYER {rail} ; RECT 0 0 0.42 0.07 ; END
               END VGND
               PIN VPWR DIRECTION INOUT ; USE POWER ;
                 PORT LAYER {rail} ; RECT 0 {edge:.2} 0.42 {height:.2} ; END
               END VPWR
             END Tiny
             END LIBRARY"
        ),
    );
    if let Some(layer) = ranged {
        source = replaced(
            &source,
            &format!("END {layer}\n"),
            &format!("  SPACING 0.28 RANGE 0.30 0.60 ;\nEND {layer}\n"),
        );
    }
    let tech = lef::parse(&source).unwrap();
    let mut input = def::validate(input, &tech).unwrap();
    input.pins.extend_from_slice(existing);
    generate(&input, &tech, request)
}

/// The top-level pin of `net` in the output.
fn port_of(out: &Outcome, net: &str) -> def::Pin {
    let pin = out.design.pins.iter().find(|pin| pin.net == net);
    pin.expect("the supply has a port").clone()
}

#[test]
fn a_supply_port_keeps_the_spacing_range_of_its_own_width() {
    let mut request = Request::parse_json(REQUEST).unwrap();
    request.rails.width = 140;
    for strap in &mut request.straps {
        strap.width = 700;
    }
    request.straps[0].offset = 500;
    let cell = ("S2", 0.3);
    // The S3 straps are 700 wide and as long as the die is high, so a port
    // over one has the height as its width, and the range holds up to 600.
    for (height, in_range) in [(600, true), (601, false)] {
        let input = format!(
            "VERSION 5.8 ; DESIGN port ; UNITS DISTANCE MICRONS 1000 ;
             DIEAREA ( 0 0 ) ( 2100 {height} ) ;
             ROW R TinyRow 0 150 N DO 5 BY 1 STEP 420 0 ;
             COMPONENTS 1 ; - U Tiny + PLACED ( 0 150 ) N ; END COMPONENTS
             END DESIGN"
        );
        for gap in [200, 279, 280] {
            request.straps[1].offset = 1200 + gap;
            let free = tiny_grid(cell, None, &input, &request, &[]).unwrap();
            let (vpwr, vgnd) = (port_of(&free, "VPWR"), port_of(&free, "VGND"));
            // Generated ports, then one or both given in the input.
            for existing in [
                vec![],
                vec![vgnd.clone()],
                vec![vpwr.clone()],
                vec![vpwr, vgnd],
            ] {
                let out = tiny_grid(cell, Some("S3"), &input, &request, &existing);
                if in_range && gap < 280 {
                    assert!(
                        matches!(out, Err(PowerError::Obstructed { ref obstacle, .. })
                        if obstacle.contains("280 DBU")),
                        "{height} high at {gap}, {} given: {out:?}",
                        existing.len()
                    );
                } else {
                    let out = out.unwrap();
                    assert_eq!(out.design.special_nets, free.design.special_nets);
                }
            }
        }
    }
}

#[test]
fn a_power_patch_keeps_the_spacing_range_of_a_supply_port() {
    let request = Request::parse_json(
        r#"{ "schema": "ariadne-pnr/power-request/1",
          "supplies": [ { "net": "VPWR", "use": "POWER" },
                        { "net": "VGND", "use": "GROUND" } ],
          "rails": { "layer": "Lok", "width": 170 },
          "straps": [
            { "net": "VPWR", "layer": "S3", "width": 300, "pitch": 9000, "offset": 340 },
            { "net": "VGND", "layer": "S1", "width": 140, "pitch": 9000, "offset": 10 },
            { "net": "VGND", "layer": "S2", "width": 700, "pitch": 9000, "offset": 265 } ],
          "vias": [ "Lok_Kontakt_S1", "S1_Cut1_S2", "S2_Cut2_S3" ] }"#,
    )
    .unwrap();
    let cell = ("Lok", 1.0);
    // The VGND port over the S2 strap is as wide as the die and ends at
    // y=915. The VPWR stack has an S2 pad from y=1215, and the blockages
    // beside it leave its patch only the y direction.
    for (width, in_range) in [(600, true), (601, false)] {
        let input = format!(
            "VERSION 5.8 ; DESIGN port ; UNITS DISTANCE MICRONS 1000 ;
             DIEAREA ( 0 0 ) ( {width} 1700 ) ;
             ROW R TinyRow 90 300 N DO 1 BY 1 STEP 420 0 ;
             COMPONENTS 1 ; - U Tiny + PLACED ( 90 300 ) N ; END COMPONENTS
             BLOCKAGES 1 ;
             - LAYER S2 RECT ( 310 1200 ) ( 330 1400 ) RECT ( 530 1200 ) ( 550 1400 ) ;
             END BLOCKAGES
             END DESIGN"
        );
        let free = tiny_grid(cell, None, &input, &request, &[]).unwrap();
        for existing in [vec![], vec![port_of(&free, "VGND")]] {
            let out = tiny_grid(cell, Some("S2"), &input, &request, &existing).unwrap();
            let patch = out.design.special_nets[0].routes[0]
                .segments
                .iter()
                .find(|s| s.layer == "S2" && s.points.len() == 2)
                .expect("the S2 patch");
            let (from, to) = (patch.points[0].location, patch.points[1].location);
            assert_eq!(from.0, to.0, "the patch runs along y");
            let gap = from.1.min(to.1) - 915;
            assert_eq!(gap >= 280, in_range, "{width} wide: {gap}");
        }
    }
}

#[test]
fn a_negative_declared_width_is_refused() {
    let request = Request::parse_json(REQUEST).unwrap();
    for text in [
        shaped_pin("LAYER S2 DESIGNRULEWIDTH 1 ( 0 0 ) ( 400 400 )", 5000, 340),
        with_blockage("LAYER S2 + DESIGNRULEWIDTH 1 RECT ( 5000 340 ) ( 5400 740 )"),
    ] {
        let error = def::parse(&text.replace("DESIGNRULEWIDTH 1", "DESIGNRULEWIDTH -1"))
            .expect_err("the DEF does not read");
        assert!(error.message.contains("DESIGNRULEWIDTH"), "{error}");
        // A design built in memory has no reader to refuse it.
        let mut design = design(&text);
        for shape in design
            .pins
            .iter_mut()
            .flat_map(|pin| &mut pin.ports)
            .flat_map(|port| &mut port.shapes)
        {
            let (PinShape::Rect { rule, .. } | PinShape::Polygon { rule, .. }) = shape;
            *rule = rule.map(|_| def::PinRule::DesignRuleWidth(-1));
        }
        for blockage in &mut design.blockages {
            if let def::Blockage::Layer(blockage) = blockage {
                blockage.rule = Some(def::PinRule::DesignRuleWidth(-1));
            }
        }
        assert_eq!(def::write(&design), Err(def::WriteError::NegativeRuleWidth));
        let error = generate(&design, &library(CELLS), &request).unwrap_err();
        assert!(
            matches!(&error, PowerError::Unsupported(why) if why.contains("DESIGNRULEWIDTH")),
            "{error}"
        );
    }
}

#[test]
fn a_minimum_area_patch_keeps_clear_of_other_metal() {
    let stacked = stacked_request();
    // A signal on `S1` across the upper end of the centred patch.
    let routed = replaced(
        DESIGN,
        "- n2 ( u0 Y ) ( u1 A ) ;",
        "- n2 ( u0 Y ) ( u1 A ) + ROUTED S1 ( 1900 4200 ) ( 2300 4200 ) ;",
    );
    let text = def::write(&run(&routed, &stacked).unwrap().design).unwrap();
    assert!(
        !text.contains("( 2100 3825 ) ( 2100 4180 )")
            && text.contains("S1 170 + SHAPE STRIPE ( 2100 "),
        "{text}"
    );
    let (_, geometry) = judged("patch-clear", CELLS, &text);
    assert!(
        geometry
            .findings
            .iter()
            .all(|f| !matches!(f.code, "min_area" | "power_net_short")),
        "{:?}",
        geometry.findings
    );

    // Blockages on all four sides of the `S1` pads leave no patch.
    let walled = replaced(
        DESIGN,
        "BLOCKAGES 1 ;",
        "BLOCKAGES 2 ;\n    - LAYER S1 RECT ( 1000 3000 ) ( 2015 5000 ) \
         RECT ( 2185 3000 ) ( 3000 5000 ) RECT ( 2015 3000 ) ( 2185 3915 ) \
         RECT ( 2015 4085 ) ( 2185 5000 ) ;",
    );
    let expected = "minimum area: net VPWR, no legal patch on S1 for the metal in \
                    ( 2015 3915 ) ( 2185 4085 )";
    assert_eq!(error(&walled, &stacked), expected);
    assert_eq!(error(&walled, &stacked), expected);
}

#[test]
fn a_repeated_missing_or_null_field_has_its_own_diagnostic() {
    let start = "{\"schema\": \"ariadne-pnr/power-request/1\"";
    for (rest, expected) in [
        (
            ", \"vias\": [], \"vias\": 1, \"zz\": 1}",
            "the request: key vias is repeated",
        ),
        (
            ", \"zz\": 1, \"vias\": [], \"vias\": 1}",
            "the request: unknown key zz",
        ),
        ("}", "the request: supplies is required"),
        (
            ", \"supplies\": null}",
            "the request: supplies must be an array",
        ),
        (
            ", \"supplies\": [{\"net\": \"a\"}]}",
            "a supply: use is required",
        ),
        (
            ", \"supplies\": [{\"use\": null}]}",
            "a supply: use must be a string",
        ),
    ] {
        let text = format!("{start}{rest}");
        assert_eq!(
            Request::parse_json(&text).map(|_| ()),
            Err(PowerError::Request(expected.to_owned())),
            "{text}"
        );
    }
}

/// The fixture without its one supply port.
fn portless() -> String {
    replaced(
        &replaced(
            DESIGN,
            "    - VPWR + NET VPWR + SPECIAL + DIRECTION INOUT + USE POWER\n      \
             + LAYER S3 ( -150 -150 ) ( 150 150 )\n      + PLACED ( 2100 9600 ) N ;\n",
            "",
        ),
        "PINS 2 ;",
        "PINS 1 ;",
    )
}

#[test]
fn each_supply_without_a_port_gets_one_on_its_own_strap() {
    let input = portless();
    let outcome = run(&input, REQUEST).expect("the grid builds");
    let text = def::write(&outcome.design).unwrap();
    assert_eq!(
        text,
        def::write(&run(&input, REQUEST).unwrap().design).unwrap()
    );
    let read = design(&text);
    assert_eq!(read, outcome.design);
    assert_eq!(read.pins[0], design(&input).pins[0]);
    assert_eq!(read.pins.len(), 3);
    for (net, purpose, x) in [("VPWR", "POWER", 2100), ("VGND", "GROUND", 5460)] {
        let pin = format!("- {net} + NET {net} + SPECIAL + DIRECTION INOUT + USE {purpose}");
        assert!(text.contains(&pin), "{pin} in\n{text}");
        // The strap is 300 wide and runs from y -1400 to 9800.
        for part in [
            "+ LAYER S3 ( -150 0 ) ( 150 11200 )".to_owned(),
            format!("+ FIXED ( {x} -1400 ) N"),
            format!("( PIN {net} )"),
        ] {
            assert!(text.contains(&part), "{part} in\n{text}");
        }
    }
    assert!(outcome.report.contact_verified());
    assert!(outcome.report.supplies.iter().all(|s| s.reached_pins == 7));
    let (pins, geometry) = judged("portless", CELLS, &text);
    assert_eq!(pins.status(), Status::Pass, "{:?}", pins.findings);
    assert_eq!(geometry.status(), Status::Pass, "{:?}", geometry.findings);
    // The checks see the ports: one moved off its strap is an open.
    for (net, at, off) in [
        ("VPWR", "( 2100 -1400 )", "( 3000 -1400 )"),
        ("VGND", "( 5460 -1400 )", "( 6300 -1400 )"),
    ] {
        let moved = replaced(&text, &format!("+ FIXED {at}"), &format!("+ FIXED {off}"));
        let (_, geometry) = judged("port-off", CELLS, &moved);
        assert!(
            geometry
                .findings
                .iter()
                .any(|f| f.code == "net_open" && f.subject == net),
            "{:?}",
            geometry.findings
        );
    }
}

#[test]
fn a_generated_port_spans_the_signed_coordinate_range() {
    let (low, high) = (i64::MIN, i64::MAX);
    let input = replaced(
        DESIGN,
        "DIEAREA ( -1400 -1400 ) ( 9800 9800 ) ;",
        &format!("DIEAREA ( -1400 {low} ) ( 9800 {high} ) ;"),
    );
    let outcome = run(&input, REQUEST).expect("the grid builds");
    let read = design(&def::write(&outcome.design).unwrap());
    assert_eq!(read, outcome.design);

    let pin = read.pins.iter().find(|pin| pin.name == "VGND").unwrap();
    let [port] = pin.ports.as_slice() else {
        panic!("expected one generated port");
    };
    let (Placement::Fixed(position), [PinShape::Rect { layer, corners, .. }]) =
        (port.placement, port.shapes.as_slice())
    else {
        panic!("expected a fixed rectangular port");
    };
    let pin_bounds = corners.map(|(x, y)| {
        let (x, y) = position.orientation.rotate(i128::from(x), i128::from(y));
        (
            i128::from(position.location.0) + x,
            i128::from(position.location.1) + y,
        )
    });

    let ground = read
        .special_nets
        .iter()
        .find(|net| net.name == "VGND")
        .unwrap();
    let strap = ground.routes[0]
        .segments
        .iter()
        .find(|segment| segment.shape.as_deref() == Some("STRIPE") && segment.points.len() == 2)
        .expect("the ground strap");
    assert_eq!(layer, &strap.layer);
    let (x0, y0) = strap.points[0].location;
    let (x1, y1) = strap.points[1].location;
    let half = i128::from(strap.width.unwrap() / 2);
    assert_eq!((y0, y1), (low, high));
    assert_eq!(
        pin_bounds,
        [
            (i128::from(x0) - half, i128::from(y0)),
            (i128::from(x1) + half, i128::from(y1)),
        ]
    );
}

#[test]
fn a_horizontal_uppermost_strap_carries_the_port() {
    let tech = replaced(
        TECH,
        "LAYER PadOverlap",
        "LAYER Cut3 TYPE CUT ; WIDTH 0.026 ; SPACING 0.04 ; END Cut3\n\
         LAYER S4 TYPE ROUTING ; DIRECTION HORIZONTAL ; PITCH 0.28 ; WIDTH 0.30 ; END S4\n\
         LAYER PadOverlap",
    );
    let tech = replaced(
        &tech,
        "SITE LokRow",
        "VIA S3_Cut3_S4\n  LAYER S3 ;\n    RECT ( -0.15 -0.15 ) ( 0.15 0.15 ) ;\n  \
         LAYER Cut3 ;\n    RECT ( -0.013 -0.013 ) ( 0.013 0.013 ) ;\n  \
         LAYER S4 ;\n    RECT ( -0.15 -0.15 ) ( 0.15 0.15 ) ;\nEND S3_Cut3_S4\nSITE LokRow",
    );
    let mut library = lef::parse(&tech).unwrap();
    lef::load_cells(CELLS, &mut library).unwrap();
    let request = replaced(
        &replaced(
            REQUEST,
            r#"["S2_Cut2_S3"]"#,
            r#"["S2_Cut2_S3", "S3_Cut3_S4"]"#,
        ),
        r#""straps": ["#,
        r#""straps": [
    { "net": "VPWR", "layer": "S4", "width": 300, "pitch": 8400, "offset": 1400 },
    { "net": "VGND", "layer": "S4", "width": 300, "pitch": 8400, "offset": 4200 },"#,
    );
    let request = Request::parse_json(&request).unwrap();
    let outcome = generate(&design(&portless()), &library, &request).unwrap();
    let text = def::write(&outcome.design).unwrap();
    // Of each net's straps on S4, the one at the least y; all span the die.
    for part in [
        "( 0 -150 ) ( 11200 150 )",
        "( -1400 1400 ) N",
        "( -1400 4200 ) N",
    ] {
        assert!(text.contains(part), "{part} in\n{text}");
    }
    assert!(outcome.report.contact_verified());
    assert!(outcome.report.supplies.iter().all(|s| s.reached_pins == 7));
}

#[test]
fn a_supply_without_a_strap_gets_no_port() {
    let one_row = replaced(
        &portless(),
        "ROW ROW_1 LokRow 0 2800 FS DO 20 BY 1 STEP 420 0 ;\nROW ROW_2 LokRow 0 5600 N DO 20 BY 1 STEP 420 0 ;\n",
        "",
    );
    let mut request = Request::parse_json(REQUEST).unwrap();
    request.straps.clear();
    request.vias.clear();
    let input = floorplan(&one_row);
    let outcome = generate(&input, &library(CELLS), &request).unwrap();
    assert_eq!(outcome.design.pins, input.pins);
}

#[test]
fn a_supply_port_name_taken_by_another_net_is_an_error() {
    // VGND has no port, and a signal port has its name.
    let taken = replaced(DESIGN, "- in_a + NET n1", "- VGND + NET n1");
    let taken = replaced(&taken, "( PIN in_a )", "( PIN VGND )");
    let err = run(&taken, REQUEST).unwrap_err();
    assert!(
        matches!(err, PowerError::Conflict(ref why) if why.contains("pin VGND is on net n1")),
        "{err}"
    );
}

#[test]
fn an_aliased_supply_port_allows_its_net_name_on_a_signal_pin() {
    let aliased = replaced(DESIGN, "- VPWR + NET VPWR", "- VDD_PAD + NET VPWR");
    let aliased = replaced(&aliased, "- in_a + NET n1", "- VPWR + NET n1");
    let aliased = replaced(&aliased, "( PIN in_a )", "( PIN VPWR )");
    let input = design(&aliased);
    let outcome = run(&aliased, REQUEST).unwrap();
    let read = design(&def::write(&outcome.design).unwrap());

    assert_eq!(read.pins[..input.pins.len()], input.pins);
    let [added] = &read.pins[input.pins.len()..] else {
        panic!("expected one new supply pin");
    };
    assert_eq!((added.name.as_str(), added.net.as_str()), ("VGND", "VGND"));
    assert_eq!(read.nets, input.nets);
    let power = read
        .special_nets
        .iter()
        .find(|net| net.name == "VPWR")
        .unwrap();
    assert!(power
        .connections
        .contains(&Connection::Pin("VDD_PAD".into())));
}

/// [`TECH`] with a generate rule between the rail and strap layers, and
/// `extra` inside the rule's first layer.
fn generating(extra: &str) -> String {
    let rule = format!(
        "VIARULE Gen23 GENERATE\n  LAYER S3 ;\n    ENCLOSURE 0.02 0.004 ;\n{extra}\
         \x20 LAYER S2 ;\n    ENCLOSURE 0.01 0.005 ;\n  LAYER Cut2 ;\n\
         \x20   RECT ( -0.013 -0.013 ) ( 0.013 0.013 ) ;\n    SPACING 0.07 BY 0.08 ;\n\
         END Gen23\nEND LIBRARY"
    );
    replaced(TECH, "END LIBRARY", &rule)
}

fn run_generating(technology: &str) -> Result<Outcome, PowerError> {
    let mut tech = lef::parse(technology).expect("the technology reads");
    lef::load_cells(CELLS, &mut tech).expect("the cells read");
    let request = replaced(REQUEST, "S2_Cut2_S3", "Gen23");
    let input = def::validate(DESIGN, &tech).expect("the design reads");
    generate(&input, &tech, &Request::parse_json(&request)?)
}

#[test]
fn a_via_rule_gives_each_crossing_the_cut_array_that_fits_it() {
    let technology = generating("");
    let outcome = run_generating(&technology).expect("the grid builds");
    let text = def::write(&outcome.design).expect("the DEF writes");
    // Straps 300 wide over rails 280 wide: with the larger enclosure of each
    // axis, four columns and four rows of 26 DBU cuts fit. The layers are
    // written bottom up whatever the rule's order.
    for part in [
        "VIAS 1 ;",
        "- Gen23_4x4",
        "+ VIARULE Gen23",
        "+ CUTSIZE 26 26",
        "+ LAYERS S2 Cut2 S3",
        "+ CUTSPACING 44 54",
        "+ ENCLOSURE 10 5 20 4",
        "+ ROWCOL 4 4",
        "( 2100 2800 ) Gen23_4x4",
    ] {
        assert!(text.contains(part), "{part} in\n{text}");
    }
    let (pins, geometry) = judged_with("generated", &technology, CELLS, &text);
    assert_eq!(pins.status(), Status::Pass, "{:?}", pins.findings);
    assert_eq!(geometry.status(), Status::Pass, "{:?}", geometry.findings);
}

#[test]
fn a_via_rule_with_a_width_range_is_refused() {
    let technology = generating("    WIDTH 0.14 TO 1.2 ;\n");
    let error = run_generating(&technology)
        .expect_err("the stage refuses")
        .to_string();
    assert!(error.contains("WIDTH range"), "{error}");
}

#[test]
fn an_array_the_cut_layer_governs_takes_the_array_spacing() {
    let spaced = |cuts: u32| {
        let rule =
            format!("LAYER Cut2\n  TYPE CUT ;\n  ARRAYSPACING CUTSPACING 0.08 ARRAYCUTS {cuts} SPACING 0.08 ;");
        replaced(
            &generating(""),
            "LAYER Cut2\n  TYPE CUT ;\n",
            &format!("{rule}\n"),
        )
    };
    let written = |technology: &str| {
        let outcome = run_generating(technology).expect("the grid builds");
        def::write(&outcome.design).expect("the DEF writes")
    };
    // 4x4 at the rule's spacing is governed; at 0.08 um three fit each way.
    let text = written(&spaced(4));
    for part in ["- Gen23_3x3_80x80", "+ CUTSPACING 80 80", "+ ROWCOL 3 3"] {
        assert!(text.contains(part), "{part} in\n{text}");
    }
    assert!(written(&spaced(5)).contains("- Gen23_4x4"));
}

/// The generating request with a second `VPWR` strap `shift` right of the
/// first and `width` wide, on a new layer above it.
fn two_straps(width: i64, shift: i64) -> Result<String, PowerError> {
    two_straps_over(&generating(""), width, shift)
}

/// [`two_straps`] over a technology [`generating`] made.
fn two_straps_over(technology: &str, width: i64, shift: i64) -> Result<String, PowerError> {
    let technology = replaced(
        technology,
        "END LIBRARY",
        "LAYER Cut3 TYPE CUT ; SPACING 0.04 ; END Cut3\n\
         LAYER S4 TYPE ROUTING ; DIRECTION VERTICAL ; PITCH 0.4 ; WIDTH 0.14 ; END S4\n\
         VIARULE Gen34 GENERATE\n LAYER S3 ; ENCLOSURE 0.02 0.004 ;\n\
         LAYER S4 ; ENCLOSURE 0.01 0.005 ;\n\
         LAYER Cut3 ; RECT ( -0.013 -0.013 ) ( 0.013 0.013 ) ; SPACING 0.07 BY 0.08 ;\n\
         END Gen34\nEND LIBRARY",
    );
    let mut tech = lef::parse(&technology).expect("the technology reads");
    lef::load_cells(CELLS, &mut tech).expect("the cells read");
    let mut request = Request::parse_json(&replaced(REQUEST, "S2_Cut2_S3", "Gen23"))?;
    request.vias.push("Gen34".into());
    let mut strap = request.straps[0].clone();
    strap.layer = "S4".into();
    strap.width = width;
    strap.offset += shift;
    request.straps.push(strap);
    let input = def::validate(DESIGN, &tech).expect("the design reads");
    let outcome = generate(&input, &tech, &request)?;
    Ok(def::write(&outcome.design).expect("the DEF writes"))
}

#[test]
fn straps_of_different_widths_share_one_array_at_a_point() {
    let text = two_straps(380, 0).expect("the grid builds");
    assert!(text.contains("( 2100 2800 ) Gen23_4x5"), "{text}");
    assert!(!text.contains("( 2100 2800 ) Gen23_4x4"), "{text}");
}

#[test]
fn arrays_at_points_too_close_for_their_cuts_are_refused() {
    let error = two_straps(300, 10)
        .expect_err("the stage refuses")
        .to_string();
    assert!(error.contains("too close"), "{error}");
}

#[test]
fn neighbouring_arrays_keep_the_spacing_of_the_array_they_would_make() {
    // Two 4x4 arrays 80 DBU apart: more than their own 44, and neither is
    // governed by an ARRAYSPACING that starts at 5 cuts.
    two_straps(300, 316).expect("no rule asks for more");
    let technology = replaced(
        &generating(""),
        "LAYER Cut2\n  TYPE CUT ;\n",
        "LAYER Cut2\n  TYPE CUT ;\n  ARRAYSPACING CUTSPACING 0.08 ARRAYCUTS 5 SPACING 0.12 ;\n",
    );
    let error = two_straps_over(&technology, 300, 316)
        .expect_err("together they are 4x8")
        .to_string();
    assert!(error.contains("too close"), "{error}");
}

#[test]
fn arrays_too_narrow_to_join_a_larger_one_keep_twice_the_array_spacing() {
    // 4x4 arrays with cuts 44 and 54 apart, not governed below 5 cuts. A gap
    // of 80 meets the ARRAYSPACING, yet a deck may still read the two as one
    // array, whose inner cuts would then be too close.
    let technology = replaced(
        &generating(""),
        "LAYER Cut2\n  TYPE CUT ;\n",
        "LAYER Cut2\n  TYPE CUT ;\n  ARRAYSPACING CUTSPACING 0.08 ARRAYCUTS 5 SPACING 0.08 ;\n",
    );
    let error = two_straps_over(&technology, 300, 316)
        .expect_err("80 apart")
        .to_string();
    assert!(error.contains("too close"), "{error}");
    two_straps_over(&technology, 300, 396).expect("160 apart");
}
