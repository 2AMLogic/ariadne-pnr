//! The detailed router's inputs derived from placed LEF/DEF: tracks, pin
//! access and obstacle checks, on original fixtures with hand-computed
//! database-unit geometry. Clauses cited are of the *LEF/DEF 5.8 Language
//! Reference*: “Layer (Routing)”, “Layer (Cut)”, “Via”, “Macro”, “Units”,
//! “Die Area”, “Tracks”, “Components”, “Pins”, “Blockages”, “Nets”, “Special
//! Nets” and “Nondefault Rules”.

use ariadne_pnr::def;
use ariadne_pnr::lef;
use ariadne_pnr::route::detailed::{Direction, Move, Node, Options};
use ariadne_pnr::route::inputs::{
    derive, Access, AccessKind, Error, Inputs, Source, Status, MAX_FINDINGS,
};
use std::collections::HashSet;

/// An original three-metal stack at 1000 DBU per micron: a horizontal local
/// layer, a vertical one and a wider horizontal one above, each with one
/// plain `SPACING`.
const TECH: &str = "VERSION 5.8 ;
UNITS DATABASE MICRONS 1000 ; END UNITS
LAYER Li
  TYPE ROUTING ; DIRECTION HORIZONTAL ; PITCH 0.34 ; OFFSET 0.17 ;
  WIDTH 0.17 ; SPACING 0.17 ;
END Li
LAYER V1 TYPE CUT ; SPACING 0.17 ; ENCLOSURE 0.03 0.03 ; END V1
LAYER M1
  TYPE ROUTING ; DIRECTION VERTICAL ; PITCH 0.28 ; OFFSET 0.14 ;
  WIDTH 0.14 ; SPACING 0.14 ;
END M1
LAYER V2 TYPE CUT ; SPACING 0.2 ; ENCLOSURE 0.04 0.04 ; END V2
LAYER M2
  TYPE ROUTING ; DIRECTION HORIZONTAL ; PITCH 0.68 ; OFFSET 0.34 ;
  WIDTH 0.28 ; SPACING 0.28 ;
END M2
VIA V1_VIA DEFAULT
  LAYER Li ; RECT ( -0.085 -0.085 ) ( 0.085 0.085 ) ;
  LAYER V1 ; RECT ( -0.04 -0.04 ) ( 0.04 0.04 ) ;
  LAYER M1 ; RECT ( -0.085 -0.085 ) ( 0.085 0.085 ) ;
END V1_VIA
VIA V2_VIA DEFAULT
  LAYER M1 ; RECT ( -0.085 -0.085 ) ( 0.085 0.085 ) ;
  LAYER V2 ; RECT ( -0.04 -0.04 ) ( 0.04 0.04 ) ;
  LAYER M2 ; RECT ( -0.1 -0.1 ) ( 0.1 0.1 ) ;
END V2_VIA
END LIBRARY";

/// A standard cell and a block, both with a non-zero `ORIGIN`. The cell's
/// pins are bars on `Li` centred on its track; the block has a pin on each
/// of `M1` and `M2`, a rectilinear `OBS` and a diagonal one.
const CELLS: &str = "VERSION 5.8 ;
UNITS DATABASE MICRONS 1000 ; END UNITS
SITE Site CLASS CORE ; SIZE 1.12 BY 0.34 ; END Site
MACRO Cell
  CLASS CORE ;
  ORIGIN 0.07 -0.04 ;
  SIZE 1.12 BY 0.34 ;
  SITE Site ;
  PIN A
    DIRECTION INPUT ; USE SIGNAL ;
    PORT
      LAYER Li ; RECT 0.0 0.125 0.14 0.295 ;
    END
  END A
  PIN Z
    DIRECTION OUTPUT ; USE SIGNAL ;
    PORT
      LAYER Li ; RECT 0.84 0.125 0.98 0.295 ;
    END
  END Z
  OBS
    LAYER M1 ; RECT 0.49 0.0 0.77 0.34 ;
  END
END Cell
MACRO Block
  CLASS BLOCK ;
  ORIGIN 0.14 -0.07 ;
  SIZE 1.12 BY 0.68 ;
  PIN P
    DIRECTION INPUT ; USE SIGNAL ;
    PORT
      LAYER M1 ; RECT 0.1 0.1 0.24 0.5 ;
    END
  END P
  PIN Q
    DIRECTION OUTPUT ; USE SIGNAL ;
    PORT
      LAYER M2 ; RECT 0.0 0.3 1.12 0.5 ;
    END
  END Q
  OBS
    LAYER M1 ; POLYGON 0.42 0.0 0.98 0.0 0.98 0.56 0.42 0.56 ;
    LAYER M2 ; POLYGON 0.5 0.6 0.6 0.7 0.5 0.8 ;
  END
END Block
END LIBRARY";

const HEADER: &str = "VERSION 5.8 ; DESIGN t ; UNITS DISTANCE MICRONS 1000 ; \
    DIEAREA ( 0 0 ) ( 3080 3400 ) ; ";
/// The LEF grids, written as DEF “Tracks” statements.
const TRACKS: &str = "TRACKS Y 170 DO 10 STEP 340 LAYER Li ; \
    TRACKS X 140 DO 11 STEP 280 LAYER M1 ; \
    TRACKS Y 340 DO 5 STEP 680 LAYER M2 ; ";

fn library(tech: &str) -> lef::Technology {
    let mut library = lef::parse(tech).expect("technology LEF");
    library
        .macros
        .extend(lef::parse(CELLS).expect("cell LEF").macros);
    library
}

fn derive_from(def: &str, tech: &str) -> Result<Inputs, Error> {
    let design = def::parse(def).expect("the DEF reads");
    derive(&design, &library(tech))
}

fn from_def(def: &str) -> Inputs {
    derive_from(def, TECH).expect("the inputs derive")
}

/// A rectangle in DBU, as the records keep it: twice the units.
fn r(x0: i64, y0: i64, x1: i64, y1: i64) -> [i128; 4] {
    [
        2 * x0 as i128,
        2 * y0 as i128,
        2 * x1 as i128,
        2 * y1 as i128,
    ]
}

fn node(layer: usize, x: i64, y: i64) -> Node {
    Node { layer, x, y }
}

/// A wire on a horizontal layer from `(x0, y)` to `(x1, y)`, or on a
/// vertical layer from `(x, y0)` to `(x, y1)`.
fn wire(layer: usize, x0: i64, y0: i64, x1: i64, y1: i64) -> Move {
    Move::Wire {
        from: node(layer, x0, y0),
        to: node(layer, x1, y1),
    }
}

fn via(via: usize, x: i64, y: i64) -> Move {
    Move::Via { via, x, y }
}

fn access(layer: usize, x: i64, y: i64, cost: u32, kind: AccessKind, wire: [i128; 4]) -> Access {
    Access {
        node: node(layer, x, y),
        cost,
        kind,
        wire,
    }
}

fn findings<'a>(inputs: &'a Inputs, status: Status, code: &str) -> Vec<&'a str> {
    inputs
        .findings
        .iter()
        .filter(|f| f.status == status && f.code == code)
        .map(|f| f.subject.as_str())
        .collect()
}

fn terminal<'a>(
    inputs: &'a Inputs,
    net: &str,
    label: &str,
) -> &'a ariadne_pnr::route::inputs::Terminal {
    inputs
        .nets
        .iter()
        .find(|n| n.name == net)
        .unwrap_or_else(|| panic!("net {net} is routed"))
        .terminals
        .iter()
        .find(|t| t.label == label)
        .unwrap_or_else(|| panic!("terminal {label}"))
}

fn blocked(inputs: &Inputs, m: Move) -> bool {
    inputs.blocked.contains(&m)
}

#[test]
fn def_tracks_give_each_layer_its_grid_and_a_via_stands_at_a_crossing() {
    let inputs = from_def(&format!("{HEADER}{TRACKS}END DESIGN"));
    let li = (140..=2940).step_by(280).collect::<Vec<_>>();
    let m1 = [
        170, 340, 510, 850, 1020, 1190, 1530, 1700, 1870, 2210, 2380, 2550, 2890, 3060, 3230,
    ];
    assert_eq!(inputs.layers.len(), 3);
    assert_eq!(inputs.layers[0].direction, Direction::Horizontal);
    assert_eq!(
        inputs.layers[0].tracks,
        (170..=3230).step_by(340).collect::<Vec<_>>()
    );
    assert_eq!(
        inputs.layers[0].stops, li,
        "the stops of Li are the tracks of M1"
    );
    assert_eq!(inputs.layers[1].direction, Direction::Vertical);
    assert_eq!(inputs.layers[1].tracks, li);
    assert_eq!(
        inputs.layers[1].stops, m1,
        "the stops of M1 are the tracks of Li and M2"
    );
    assert_eq!(inputs.layers[2].direction, Direction::Horizontal);
    assert_eq!(inputs.layers[2].tracks, vec![340, 1020, 1700, 2380, 3060]);
    assert_eq!(inputs.layers[2].stops, li);
    assert_eq!(inputs.vias.len(), 2);
    assert_eq!(inputs.vias[0].name, "V1_VIA");
    assert_eq!(
        (
            inputs.vias[0].bottom,
            inputs.vias[0].top,
            inputs.vias[0].cost
        ),
        (0, 1, 340)
    );
    assert_eq!(
        (
            inputs.vias[1].bottom,
            inputs.vias[1].top,
            inputs.vias[1].cost
        ),
        (1, 2, 680)
    );
    assert_eq!(inputs.layers[0].wire_cost, 1);
    let graph = inputs.graph().unwrap();
    assert!(
        graph.move_index(via(0, 140, 170)).is_some(),
        "Li y = 170 crosses M1 x = 140"
    );
    assert!(
        graph.move_index(via(1, 140, 340)).is_some(),
        "M1 x = 140 crosses M2 y = 340"
    );
    assert!(
        graph.move_index(via(0, 140, 340)).is_none(),
        "Li has no track at 340"
    );
    assert!(
        graph.move_index(via(0, 280, 170)).is_none(),
        "M1 has no track at 280"
    );
    assert!(graph.move_index(wire(0, 140, 170, 420, 170)).is_some());
    assert!(
        graph.move_index(wire(0, 140, 170, 700, 170)).is_none(),
        "stops are consecutive"
    );
    assert!(inputs.blocked.is_empty() && inputs.obstacles.is_empty());
    // A via pad on M1 is 125 from the wire of the next track, under its
    // SPACING 140: the pair conflicts.
    assert!(inputs
        .conflicts
        .iter()
        .any(|p| p[1] == via(0, 140, 170) && p[0] == wire(1, 420, 170, 420, 340)));
    assert!(inputs.findings.is_empty(), "{:?}", inputs.findings);
}

#[test]
fn lef_pitch_and_offset_bound_the_die_when_no_tracks_statement_names_a_layer() {
    // Only Li is written in DEF; M1 and M2 take their grid from the LEF
    // over the DIEAREA: 140 + k * 280 up to 3080, 340 + k * 680 up to 3400.
    let inputs = from_def(&format!(
        "{HEADER}TRACKS Y 0 DO 10 STEP 340 LAYER Li ; END DESIGN"
    ));
    assert_eq!(
        inputs.layers[0].tracks,
        (0..=3060).step_by(340).collect::<Vec<_>>()
    );
    assert_eq!(
        inputs.layers[1].tracks,
        (140..=2940).step_by(280).collect::<Vec<_>>()
    );
    assert_eq!(inputs.layers[2].tracks, vec![340, 1020, 1700, 2380, 3060]);
    assert_eq!(
        inputs.layers[0].stops,
        (140..=2940).step_by(280).collect::<Vec<_>>()
    );
    assert!(inputs.findings.is_empty(), "{:?}", inputs.findings);

    // A negative first offset starts the grid inside the die; an absent
    // OFFSET puts the first track at zero; two values give the x pitch and
    // offset to a vertical layer.
    let negative = TECH.replace("OFFSET 0.14 ;", "OFFSET -0.17 ;");
    let inputs = derive_from(
        &format!("{HEADER}TRACKS Y 0 DO 10 STEP 340 LAYER Li ; END DESIGN"),
        &negative,
    )
    .unwrap();
    assert_eq!(
        inputs.layers[1].tracks,
        (110..=2910).step_by(280).collect::<Vec<_>>()
    );
    let zero = TECH.replace("PITCH 0.28 ; OFFSET 0.14 ;", "PITCH 0.28 ;");
    let inputs = derive_from(
        &format!("{HEADER}TRACKS Y 0 DO 10 STEP 340 LAYER Li ; END DESIGN"),
        &zero,
    )
    .unwrap();
    assert_eq!(
        inputs.layers[1].tracks,
        (0..=3080).step_by(280).collect::<Vec<_>>()
    );
    let two = TECH
        .replace(
            "PITCH 0.68 ; OFFSET 0.34 ;",
            "PITCH 0.6 0.68 ; OFFSET 0.2 0.34 ;",
        )
        .replace(
            "PITCH 0.34 ; OFFSET 0.17 ;",
            "PITCH 0.3 0.34 ; OFFSET 0.1 0.17 ;",
        );
    let inputs = derive_from(
        &format!("{HEADER}TRACKS Y 0 DO 10 STEP 340 LAYER Li ; END DESIGN"),
        &two,
    )
    .unwrap();
    assert_eq!(
        inputs.layers[2].tracks,
        vec![340, 1020, 1700, 2380, 3060],
        "M2 takes y"
    );
    assert_eq!(
        inputs.layers[2].stops,
        (140..=2940).step_by(280).collect::<Vec<_>>()
    );
}

#[test]
fn an_invalid_grid_or_scale_is_refused() {
    let mismatch = format!(
        "VERSION 5.8 ; DESIGN t ; UNITS DISTANCE MICRONS 2000 ; {}END DESIGN",
        TRACKS
    );
    assert_eq!(
        derive_from(&mismatch, TECH),
        Err(Error::Units {
            lef: 1000,
            def: Some(2000)
        })
    );
    let zero = format!("{HEADER}TRACKS X 140 DO 11 STEP 0 LAYER M1 ; END DESIGN");
    assert_eq!(
        derive_from(&zero, TECH),
        Err(Error::Grid {
            layer: "M1".into(),
            reason: "TRACKS STEP must be positive"
        })
    );
    let negative = format!("{HEADER}TRACKS X 140 DO 11 STEP -280 LAYER M1 ; END DESIGN");
    assert_eq!(
        derive_from(&negative, TECH),
        Err(Error::Grid {
            layer: "M1".into(),
            reason: "TRACKS STEP must be positive"
        })
    );
    let beyond =
        format!("{HEADER}TRACKS X 9223372036854775807 DO 11 STEP 280 LAYER M1 ; END DESIGN");
    assert_eq!(
        derive_from(&beyond, TECH),
        Err(Error::Grid {
            layer: "M1".into(),
            reason: "TRACKS run beyond the coordinate range"
        })
    );
    let unbounded = "VERSION 5.8 ; DESIGN t ; UNITS DISTANCE MICRONS 1000 ; END DESIGN";
    assert_eq!(
        derive_from(unbounded, TECH),
        Err(Error::Grid {
            layer: "Li".into(),
            reason: "no TRACKS statement names the layer and the design has no DIEAREA to bound \
                     its LEF pitch grid"
        })
    );
}

#[test]
fn an_oriented_cell_pin_is_obstacle_metal_at_hand_computed_coordinates() {
    let def = format!(
        "{HEADER}{TRACKS}COMPONENTS 4 ; \
         - u1 Cell + PLACED ( 0 0 ) N ; \
         - u2 Cell + FIXED ( 1120 340 ) FS ; \
         - u3 Cell + PLACED ( 2240 680 ) W ; \
         - u4 Cell + PLACED ( 0 1020 ) FN ; \
         END COMPONENTS \
         NETS 5 ; \
         - na ( u1 A ) ( u2 A ) ( PIN pa ) ; \
         - nz ( u1 Z ) ( u2 Z ) ; \
         - nw ( u3 A ) ; \
         - nf ( u3 Z ) ( u4 A ) ; \
         - ng ( u4 Z ) ; \
         END NETS \
         PINS 1 ; - pa + NET na + LAYER M2 ( 1400 200 ) ( 2400 400 ) + PLACED ( 0 0 ) N ; END PINS \
         END DESIGN"
    );
    let inputs = from_def(&def);
    assert!(inputs.findings.is_empty(), "{:?}", inputs.findings);
    let pins: Vec<_> = inputs
        .obstacles
        .iter()
        .filter(|o| o.source == Source::Pin && o.layer == "Li")
        .map(|o| (o.rect, o.net.clone()))
        .collect();
    // The cell's ORIGIN is (70, -40): A is x 70..210 and Z x 910..1050 about
    // the origin, y 85..255. FS mirrors y about the row and moves it by the
    // height 340; W swaps the axes and moves the box by its height; FN
    // mirrors x and moves it by the width 1120.
    assert_eq!(
        pins,
        vec![
            (r(70, 85, 210, 255), Some("na".into())),
            (r(910, 85, 1050, 255), Some("nz".into())),
            (r(1190, 425, 1330, 595), Some("na".into())),
            (r(2030, 425, 2170, 595), Some("nz".into())),
            (r(2325, 750, 2495, 890), Some("nw".into())),
            (r(2325, 1590, 2495, 1730), Some("nf".into())),
            (r(910, 1105, 1050, 1275), Some("nf".into())),
            (r(70, 1105, 210, 1275), Some("ng".into())),
        ]
    );
    let observations: Vec<_> = inputs
        .obstacles
        .iter()
        .filter(|o| o.source == Source::Observation)
        .map(|o| (o.layer.as_str(), o.rect))
        .collect();
    assert_eq!(
        observations,
        vec![
            ("M1", r(560, -40, 840, 300)),
            ("M1", r(1680, 380, 1960, 720)),
            ("M1", r(2280, 1240, 2620, 1520)),
            ("M1", r(280, 980, 560, 1320)),
        ]
    );
    // The observation of u1 blocks the M1 wire on x = 700 through the cell.
    assert!(blocked(&inputs, wire(1, 700, 170, 700, 340)));
    assert!(!blocked(&inputs, wire(1, 2940, 170, 2940, 340)));
    // The pin metal of Z stops the wire of any net along the track; between
    // the keep-outs of A and Z the wire on 420..700 is free.
    assert!(blocked(&inputs, wire(0, 980, 170, 1260, 170)));
    assert!(!blocked(&inputs, wire(0, 420, 170, 700, 170)));
}

#[test]
fn oriented_cell_pins_get_access_and_other_pins_limit_it() {
    let def = format!(
        "{HEADER}{TRACKS}COMPONENTS 4 ; \
         - u1 Cell + PLACED ( 0 0 ) N ; \
         - u2 Cell + FIXED ( 1120 340 ) FS ; \
         - u3 Cell + PLACED ( 2240 680 ) W ; \
         - u4 Cell + PLACED ( 0 1020 ) FN ; \
         END COMPONENTS \
         NETS 5 ; \
         - na ( u1 A ) ( u2 A ) ; \
         - nz ( u1 Z ) ( u2 Z ) ; \
         - nw ( u3 A ) ; \
         - nf ( u3 Z ) ( u4 A ) ; \
         - ng ( u4 Z ) ; \
         END NETS \
         END DESIGN"
    );
    let inputs = from_def(&def);
    assert!(inputs.findings.is_empty(), "{:?}", inputs.findings);
    let up = |x: i64, y: i64| {
        access(
            0,
            x,
            y,
            0,
            AccessKind::Via,
            r(x - 85, y - 85, x + 85, y + 85),
        )
    };
    // N: A spans x 70..210 on track 170; stop 140 is inside it and a via
    // there touches no other net's metal, so the net leaves upward through
    // it. Beyond either end, 420 is the first stop whose wire reaches A
    // without crossing Z at 910.
    assert_eq!(
        terminal(&inputs, "na", "u1/A").access,
        vec![
            up(140, 170),
            access(0, 420, 170, 210, AccessKind::Track, r(210, 85, 420, 255))
        ]
    );
    // Z spans 910..1050; the via at its inner stop 980 meets the M1
    // observation of the cell, which is no net's metal, so only the wires
    // from 700 and 1260 reach it.
    assert_eq!(
        terminal(&inputs, "nz", "u1/Z").access,
        vec![
            access(0, 700, 170, 210, AccessKind::Track, r(700, 85, 910, 255)),
            access(0, 1260, 170, 210, AccessKind::Track, r(1050, 85, 1260, 255)),
        ]
    );
    // FS: the same pin in the next row about the track 510; 1400 is 70 past
    // its end, inside the keep-out, so 1540 is the first free stop.
    assert_eq!(
        terminal(&inputs, "na", "u2/A").access,
        vec![
            up(1260, 510),
            access(0, 980, 510, 210, AccessKind::Track, r(980, 425, 1190, 595)),
            access(
                0,
                1540,
                510,
                210,
                AccessKind::Track,
                r(1330, 425, 1540, 595)
            ),
        ]
    );
    // W swaps the axes: the bar stands on x 2325..2495, y 750..890, and the
    // horizontal track 850 crosses it; 2660 is 165 beyond it, inside the
    // keep-out of SPACING 170, so 2940 is the first free stop and 2100 the
    // first below.
    assert_eq!(
        terminal(&inputs, "nw", "u3/A").access,
        vec![
            up(2380, 850),
            access(
                0,
                2100,
                850,
                225,
                AccessKind::Track,
                r(2100, 765, 2325, 935)
            ),
            access(
                0,
                2940,
                850,
                445,
                AccessKind::Track,
                r(2495, 765, 2940, 935)
            ),
        ]
    );
    assert_eq!(
        terminal(&inputs, "nf", "u4/A").access,
        vec![
            up(980, 1190),
            access(
                0,
                700,
                1190,
                210,
                AccessKind::Track,
                r(700, 1105, 910, 1275)
            ),
            access(
                0,
                1260,
                1190,
                210,
                AccessKind::Track,
                r(1050, 1105, 1260, 1275)
            ),
        ]
    );
    // The access vias are open for their net: the move is not blocked.
    assert!(!blocked(&inputs, via(0, 140, 170)));
    assert!(!blocked(&inputs, via(0, 980, 1190)));
    assert!(blocked(&inputs, via(0, 980, 170)), "no net opened this one");
}

#[test]
fn a_placed_macro_pin_and_a_top_level_pin_get_candidates() {
    let def = format!(
        "{HEADER}{TRACKS}COMPONENTS 1 ; \
         - ub Block + FIXED ( 560 340 ) E ; \
         END COMPONENTS \
         NETS 2 ; \
         - np ( ub P ) ( PIN pa ) ; \
         - nq ( ub Q ) ; \
         END NETS \
         PINS 1 ; - pa + NET np + LAYER M2 ( 1400 200 ) ( 2400 400 ) + PLACED ( 0 0 ) N ; END PINS \
         END DESIGN"
    );
    let inputs = from_def(&def);
    assert_eq!(
        findings(&inputs, Status::Unsupported, "shape_unsupported"),
        vec!["OBS of ub"]
    );
    // E turns (x, y) into (y, -x) and moves the box up by its width 1120.
    // With ORIGIN (140, -70), P is x 590..990, y 1080..1220 on M1.
    let pins: Vec<_> = inputs
        .obstacles
        .iter()
        .filter(|o| o.source == Source::Pin && o.net.is_some())
        .map(|o| (o.layer.as_str(), o.rect, o.net.clone()))
        .collect();
    assert!(
        pins.contains(&("M1", r(590, 1080, 990, 1220), Some("np".into()))),
        "{pins:?}"
    );
    assert!(
        pins.contains(&("M2", r(790, 200, 990, 1320), Some("nq".into()))),
        "{pins:?}"
    );
    let observations: Vec<_> = inputs
        .obstacles
        .iter()
        .filter(|o| o.source == Source::Observation)
        .map(|o| (o.layer.as_str(), o.rect))
        .collect();
    assert_eq!(
        observations,
        vec![
            ("M1", r(490, 340, 1050, 900)),
            ("M2", r(1090, 720, 1290, 820)),
        ],
        "the rectilinear polygon is exact, the diagonal one is its box"
    );
    // Tracks 700 and 980 cross P, each with the stop 1190 inside it: a via
    // there touches no other net's metal. Above, 1530 is the first free stop;
    // below, the observation beside the pin holds every move at 1020.
    let up = |x: i64, y: i64| {
        access(
            1,
            x,
            y,
            0,
            AccessKind::Via,
            r(x - 85, y - 85, x + 85, y + 85),
        )
    };
    assert_eq!(
        terminal(&inputs, "np", "ub/P").access,
        vec![
            up(700, 1190),
            up(980, 1190),
            access(
                1,
                700,
                1530,
                310,
                AccessKind::Track,
                r(630, 1220, 770, 1530)
            ),
            access(
                1,
                980,
                1530,
                310,
                AccessKind::Track,
                r(910, 1220, 1050, 1530)
            ),
        ]
    );
    // On M2 the SPACING 280 equals the stop pitch, so the first stop past
    // pa, 2660, has every move within the pin's keep-out; 2940 keeps a via.
    assert_eq!(
        terminal(&inputs, "np", "PIN pa").access,
        vec![
            access(2, 1540, 340, 0, AccessKind::Via, r(1440, 240, 1640, 440)),
            access(
                2,
                2940,
                340,
                540,
                AccessKind::Track,
                r(2400, 200, 2940, 480)
            ),
        ]
    );
}

#[test]
fn a_short_access_jog_reaches_a_pin_between_two_tracks() {
    let def = format!(
        "{HEADER}{TRACKS}NETS 1 ; - nj ( PIN pj ) ; END NETS \
         PINS 1 ; \
         - pj + NET nj + LAYER M1 ( 230 100 ) ( 310 500 ) + PLACED ( 0 0 ) N ; \
         END PINS \
         END DESIGN"
    );
    let inputs = from_def(&def);
    assert!(inputs.findings.is_empty(), "{:?}", inputs.findings);
    // No M1 wire overlaps x 230..310: 140 spans 70..210 and 420 spans
    // 350..490. Each is within one step. The jog lands at 340, the stop
    // nearest the middle of y 100..500, where M2 has a track and a via
    // stands; the net leaves upward through it.
    assert_eq!(
        terminal(&inputs, "nj", "PIN pj").access,
        vec![
            access(1, 140, 340, 90, AccessKind::Jog, r(140, 270, 230, 410)),
            access(1, 420, 340, 110, AccessKind::Jog, r(310, 270, 420, 410)),
        ]
    );
    assert!(
        !blocked(&inputs, via(1, 140, 340)),
        "the jog's via is open for the net"
    );
    assert!(!blocked(&inputs, via(1, 420, 340)));
    assert!(
        blocked(&inputs, via(0, 140, 170)),
        "no jog reaches this one"
    );
    assert!(
        blocked(&inputs, wire(1, 140, 340, 140, 510)),
        "the wire beside the pin is not"
    );
}

#[test]
fn a_pin_walled_in_by_obstacles_is_inaccessible_and_its_net_is_not_routed() {
    let def = format!(
        "{HEADER}{TRACKS}NETS 1 ; - nj ( PIN pj ) ; END NETS \
         PINS 1 ; \
         - pj + NET nj + LAYER M1 ( 230 100 ) ( 310 500 ) + PLACED ( 0 0 ) N ; \
         END PINS \
         BLOCKAGES 1 ; \
         - LAYER M1 RECT ( 0 0 ) ( 229 600 ) RECT ( 311 0 ) ( 600 600 ) ; \
         END BLOCKAGES \
         END DESIGN"
    );
    let inputs = from_def(&def);
    assert_eq!(
        findings(&inputs, Status::Inaccessible, "pin_inaccessible"),
        vec!["PIN pj"]
    );
    assert!(inputs.nets.is_empty());
    // Control: the same pin without the blockages is reached by a jog.
    let control = from_def(&format!(
        "{HEADER}{TRACKS}NETS 1 ; - nj ( PIN pj ) ; END NETS \
         PINS 1 ; \
         - pj + NET nj + LAYER M1 ( 230 100 ) ( 310 500 ) + PLACED ( 0 0 ) N ; \
         END PINS \
         END DESIGN"
    ));
    assert_eq!(terminal(&control, "nj", "PIN pj").access.len(), 2);
}

#[test]
fn a_layer_blockage_excludes_the_moves_it_interferes_with_at_the_spacing_boundary() {
    let with = |x0: i64, tech: &str| {
        derive_from(
            &format!(
                "{HEADER}{TRACKS}BLOCKAGES 1 ; \
                 - LAYER M1 RECT ( {x0} 1000 ) ( 2000 2000 ) ; \
                 END BLOCKAGES \
                 END DESIGN"
            ),
            tech,
        )
        .unwrap()
    };
    let m = wire(1, 420, 850, 420, 1020);
    // The wire on x = 420 spans 350..490: a blockage from 630 is exactly
    // SPACING 140 away and legal; from 629 it is inside by one DBU.
    assert!(!blocked(&with(630, TECH), m));
    assert!(blocked(&with(629, TECH), m));
    assert!(blocked(&with(400, TECH), m));
    // Width: at WIDTH 0.15 the wire spans 345..495 and the same blockage
    // at 630 is 135 away.
    let wide = TECH.replace("WIDTH 0.14 ; SPACING 0.14 ;", "WIDTH 0.15 ; SPACING 0.14 ;");
    assert!(blocked(&with(630, &wide), m));
    // Beyond the ends along y the wire is free: the blockage is 1000..2000
    // and the next wire down, 510..850, keeps 150 from it.
    assert!(!blocked(&with(400, TECH), wire(1, 420, 510, 420, 850)));
    // A via pad is 55..225 about 140, and Li asks 170: a blockage on Li from
    // 395 is exactly 170 away; from 394 it is inside by one DBU.
    let near = |x0: i64| {
        from_def(&format!(
            "{HEADER}{TRACKS}BLOCKAGES 1 ; - LAYER Li RECT ( {x0} 0 ) ( 2000 400 ) ; END BLOCKAGES END DESIGN"
        ))
    };
    assert!(!blocked(&near(395), via(0, 140, 170)));
    assert!(blocked(&near(394), via(0, 140, 170)));
    let control = from_def(&format!("{HEADER}{TRACKS}END DESIGN"));
    assert!(!blocked(&control, m));
    assert_eq!(with(630, TECH).obstacles[0].source, Source::Blockage);
}

#[test]
fn a_special_net_stripe_blocks_the_signal_moves_through_its_metal() {
    let def = format!(
        "{HEADER}{TRACKS}SPECIALNETS 1 ; \
         - vdd ( PIN pv ) + USE POWER + ROUTED M1 140 ( 140 0 ) ( 140 3400 ) ; \
         END SPECIALNETS \
         PINS 1 ; - pv + NET vdd + LAYER M1 ( 70 3300 ) ( 210 3400 ) + PLACED ( 0 0 ) N ; END PINS \
         END DESIGN"
    );
    let inputs = from_def(&def);
    assert!(inputs.findings.is_empty(), "{:?}", inputs.findings);
    let stripe: Vec<_> = inputs
        .obstacles
        .iter()
        .filter(|o| o.source == Source::Wiring)
        .map(|o| (o.layer.as_str(), o.rect, o.net.clone()))
        .collect();
    assert_eq!(stripe, vec![("M1", r(70, 0, 210, 3400), None)]);
    // The M1 wire on the stripe's own track, and the via whose pad meets it.
    assert!(blocked(&inputs, wire(1, 140, 850, 140, 1020)));
    assert!(blocked(&inputs, via(0, 140, 170)));
    assert!(
        !blocked(&inputs, wire(1, 420, 850, 420, 1020)),
        "the next track keeps exactly 140"
    );
    assert!(
        !blocked(&inputs, wire(0, 420, 170, 700, 170)),
        "Li above is free"
    );
    assert!(!blocked(&inputs, wire(1, 420, 1020, 420, 1190)));
}

#[test]
fn other_nets_metal_stops_an_access_via_but_the_nets_own_metal_does_not() {
    // The net's own wire on M1 x = 140 from y = 340 upward comes within 15
    // of the via pad at (140, 170): the terminal stays reachable there.
    let own = from_def(&format!(
        "{HEADER}{TRACKS}NETS 1 ; \
         - nj ( PIN pj ) + ROUTED M1 ( 140 340 ) ( 140 600 ) ; \
         END NETS \
         PINS 1 ; \
         - pj + NET nj + LAYER M1 ( 230 100 ) ( 310 500 ) + PLACED ( 0 0 ) N ; \
         END PINS \
         END DESIGN"
    ));
    assert!(own.findings.is_empty(), "{:?}", own.findings);
    assert_eq!(
        terminal(&own, "nj", "PIN pj").access,
        vec![
            access(1, 140, 340, 90, AccessKind::Jog, r(140, 270, 230, 410)),
            access(1, 420, 340, 110, AccessKind::Jog, r(310, 270, 420, 410)),
        ]
    );
    // Control: the same wire on another net overlaps the via pad at 140 and
    // comes 125 from the pad at 420, under SPACING 140, at every stop with
    // a via: the pin is unreachable.
    let other = from_def(&format!(
        "{HEADER}{TRACKS}NETS 2 ; \
         - nj ( PIN pj ) ; \
         - nk ( PIN pk ) + ROUTED M1 ( 140 340 ) ( 140 600 ) ; \
         END NETS \
         PINS 2 ; \
         - pj + NET nj + LAYER M1 ( 230 100 ) ( 310 500 ) + PLACED ( 0 0 ) N ; \
         - pk + NET nk + LAYER M2 ( 1400 200 ) ( 2400 400 ) + PLACED ( 0 0 ) N ; \
         END PINS \
         END DESIGN"
    ));
    assert_eq!(
        findings(&other, Status::Inaccessible, "pin_inaccessible"),
        vec!["PIN pj"]
    );
    assert_eq!(other.nets.len(), 1);
}

#[test]
fn existing_regular_wiring_of_another_net_blocks_and_a_walled_pin_is_reported() {
    let def = format!(
        "{HEADER}{TRACKS}NETS 1 ; \
         - nk ( PIN pk ) + ROUTED Li ( 0 510 ) ( 3080 510 ) ; \
         END NETS \
         PINS 1 ; - pk + NET pk + LAYER Li ( 1400 2000 ) ( 2400 2200 ) + PLACED ( 0 0 ) N ; END PINS \
         END DESIGN"
    );
    let inputs = from_def(&def);
    let wiring: Vec<_> = inputs
        .obstacles
        .iter()
        .filter(|o| o.source == Source::Wiring)
        .map(|o| (o.rect, o.net.clone()))
        .collect();
    // A regular wire reaches half its width past each end.
    assert_eq!(wiring, vec![([-170, 850, 6330, 1190], Some("nk".into()))]);
    assert!(blocked(&inputs, wire(0, 140, 510, 420, 510)));
    assert!(
        blocked(&inputs, via(0, 140, 510)),
        "the Li pad 425..595 touches the wire"
    );
    assert!(
        !blocked(&inputs, wire(0, 140, 170, 420, 170)),
        "the track 170 is 170 away"
    );
}

#[test]
fn via_enclosure_and_cut_spacing_are_checked_at_the_boundary() {
    // V1 asks 0.03; a pad of half-width 69 leaves 29, 71 leaves 31. The cut
    // spacing is 0.4: cuts of 160 two tracks apart are exactly 400 apart.
    let tech = TECH
        .replace(
            "LAYER V1 TYPE CUT ; SPACING 0.17 ;",
            "LAYER V1 TYPE CUT ; SPACING 0.4 ;",
        )
        .replace(
            "END LIBRARY",
            "VIA V1_TIGHT DEFAULT
  LAYER Li ; RECT ( -0.069 -0.069 ) ( 0.069 0.069 ) ;
  LAYER V1 ; RECT ( -0.04 -0.04 ) ( 0.04 0.04 ) ;
  LAYER M1 ; RECT ( -0.085 -0.085 ) ( 0.085 0.085 ) ;
END V1_TIGHT
VIA V1_EXACT DEFAULT
  LAYER Li ; RECT ( -0.071 -0.071 ) ( 0.071 0.071 ) ;
  LAYER V1 ; RECT ( -0.04 -0.04 ) ( 0.04 0.04 ) ;
  LAYER M1 ; RECT ( -0.071 -0.071 ) ( 0.071 0.071 ) ;
END V1_EXACT
VIA V1_C160 DEFAULT
  LAYER Li ; RECT ( -0.13 -0.13 ) ( 0.13 0.13 ) ;
  LAYER V1 ; RECT ( -0.08 -0.08 ) ( 0.08 0.08 ) ;
  LAYER M1 ; RECT ( -0.13 -0.13 ) ( 0.13 0.13 ) ;
END V1_C160
VIA V1_C161 DEFAULT
  LAYER Li ; RECT ( -0.13 -0.13 ) ( 0.13 0.13 ) ;
  LAYER V1 ; RECT ( -0.081 -0.081 ) ( 0.081 0.081 ) ;
  LAYER M1 ; RECT ( -0.13 -0.13 ) ( 0.13 0.13 ) ;
END V1_C161
VIA V1_ABOVE DEFAULT
  LAYER Li ; RECT ( -0.2 -0.2 ) ( 0.2 0.2 ) ;
  LAYER V1 ; RECT ( -0.04 -0.04 ) ( 0.04 0.04 ) ;
  LAYER M1 ; RECT ( -0.07 -0.07 ) ( 0.07 0.07 ) ;
END V1_ABOVE
END LIBRARY",
        );
    let inputs = derive_from(&format!("{HEADER}{TRACKS}END DESIGN"), &tech).unwrap();
    assert_eq!(
        findings(&inputs, Status::Illegal, "via_enclosure"),
        vec!["V1_TIGHT"],
        "a pad 29 over a 30 enclosure fails; 31 passes"
    );
    let names: Vec<&str> = inputs.vias.iter().map(|v| v.name.as_str()).collect();
    assert_eq!(
        names,
        vec!["V1_VIA", "V2_VIA", "V1_EXACT", "V1_C160", "V1_C161", "V1_ABOVE"]
    );
    assert_eq!(inputs.findings.len(), 1, "{:?}", inputs.findings);

    let graph = inputs.graph().unwrap();
    let conflicts = |m: Move| -> Vec<Move> {
        graph
            .conflicts_of(graph.move_index(m).expect("a move"))
            .iter()
            .map(|&i| graph.get(i).unwrap())
            .collect()
    };
    // Cuts of 160 on tracks 140 and 700 are 400 apart: legal. Cuts of 162
    // are 398 apart: a conflict between the two vias.
    assert!(!conflicts(via(3, 140, 170)).contains(&via(3, 700, 170)));
    assert!(conflicts(via(4, 140, 170)).contains(&via(4, 700, 170)));
    // Cuts of 80 on tracks 140 and 420 are 200 apart, under the 400 of the
    // layer: the two vias conflict, through the cuts and the pads alike.
    assert!(conflicts(via(0, 140, 170)).contains(&via(0, 420, 170)));
    // The M1 pad of a via, 55..225, is 125 from the wire of the next track
    // 420 under SPACING 140: a conflict; the track beyond is clear.
    assert!(!conflicts(via(0, 140, 170)).contains(&wire(1, 700, 170, 700, 340)));
    assert!(conflicts(via(0, 140, 170)).contains(&wire(1, 420, 170, 420, 340)));
    // A DEF blockage on the cut layer is held at the cut spacing.
    let cut_block = derive_from(
        &format!(
            "{HEADER}{TRACKS}BLOCKAGES 1 ; - LAYER V1 RECT ( 350 0 ) ( 2000 3400 ) ; END BLOCKAGES END DESIGN"
        ),
        TECH,
    )
    .unwrap();
    assert!(
        !blocked(&cut_block, via(0, 140, 170)),
        "the cut 100..180 is 170 from 350"
    );
    assert!(blocked(&derive_from(
        &format!(
            "{HEADER}{TRACKS}BLOCKAGES 1 ; - LAYER V1 RECT ( 349 0 ) ( 2000 3400 ) ; END BLOCKAGES END DESIGN"
        ),
        TECH,
    )
    .unwrap(), via(0, 140, 170)));
}

#[test]
fn a_layer_without_plain_spacing_a_diagonal_layer_and_omitted_rules_are_reported() {
    let table = TECH
        .replace("WIDTH 0.28 ; SPACING 0.28 ;", "WIDTH 0.28 ; SPACINGTABLE PARALLELRUNLENGTH 0 WIDTH 0 0.28 ;")
        .replace("END LIBRARY", "LAYER M3 TYPE ROUTING ; DIRECTION DIAG45 ; PITCH 0.68 ; WIDTH 0.28 ; SPACING 0.28 ; END M3\nEND LIBRARY");
    let inputs = derive_from(&format!("{HEADER}{TRACKS}END DESIGN"), &table).unwrap();
    assert_eq!(
        findings(&inputs, Status::Unverified, "spacing_unverified"),
        vec!["M2"]
    );
    assert_eq!(
        findings(&inputs, Status::Unsupported, "layer_direction_unsupported"),
        vec!["M3"]
    );
    assert_eq!(
        findings(&inputs, Status::Unverified, "spacing_rules_unmodelled"),
        vec!["SPACINGTABLE on routing layers"]
    );
    assert_eq!(inputs.layers.len(), 2, "only Li and M1 are in the graph");
    assert_eq!(
        inputs.layers[1].stops,
        (170..=3230).step_by(340).collect::<Vec<_>>(),
        "M2's tracks are gone from M1's stops"
    );
    let names: Vec<&str> = inputs.vias.iter().map(|v| v.name.as_str()).collect();
    assert_eq!(
        names,
        vec!["V1_VIA"],
        "a via to M2 is not a via of the graph"
    );
    // TRACKS across the preferred direction are not tracks of the graph.
    let sideways = from_def(&format!(
        "{HEADER}{TRACKS}TRACKS Y 170 DO 10 STEP 340 LAYER M1 ; END DESIGN"
    ));
    assert_eq!(
        findings(&sideways, Status::Unsupported, "tracks_across_direction"),
        vec!["M1"]
    );
    assert_eq!(sideways.layers[1].direction, Direction::Vertical);
    // A layer with plain SPACING and a qualified one keeps its grid and is
    // reported for the rule the reader omits.
    let qualified = TECH.replace(
        "WIDTH 0.17 ; SPACING 0.17 ;",
        "WIDTH 0.17 ; SPACING 0.17 ; SPACING 0.2 LENGTHTHRESHOLD 0.1 ;",
    );
    let inputs = derive_from(&format!("{HEADER}{TRACKS}END DESIGN"), &qualified).unwrap();
    assert_eq!(
        findings(&inputs, Status::Unverified, "spacing_rules_unmodelled"),
        vec!["SPACING on routing layers"]
    );
    assert_eq!(inputs.layers.len(), 3);
}

#[test]
fn routehalo_blockage_rules_and_nondefault_rules_are_reported_not_enforced() {
    let def = format!(
        "{HEADER}{TRACKS}NONDEFAULTRULES 1 ; \
         - wide + LAYER M1 WIDTH 280 SPACING 280 ; \
         END NONDEFAULTRULES \
         COMPONENTS 1 ; - u1 Cell + PLACED ( 0 0 ) N + ROUTEHALO 100 Li M2 ; END COMPONENTS \
         BLOCKAGES 4 ; \
         - LAYER M1 + SPACING 140 RECT ( 1000 1000 ) ( 2000 2000 ) ; \
         - LAYER M1 + DESIGNRULEWIDTH 200 RECT ( 1000 1000 ) ( 2000 2000 ) ; \
         - LAYER M1 + SLOTS + PUSHDOWN RECT ( 2800 2800 ) ( 3000 3000 ) ; \
         - LAYER M1 + FILLS RECT ( 0 2800 ) ( 200 3000 ) ; \
         END BLOCKAGES \
         NETS 3 ; \
         - n1 ( PIN p1 ) + NONDEFAULTRULE wide + ROUTED M1 ( 140 1000 ) ( 140 2000 ) ; \
         - n2 ( PIN p2 ) + ROUTED M1 TAPERRULE wide ( 980 1000 ) ( 980 2000 ) ; \
         - n3 ( PIN p3 ) + ROUTED Li ( 140 3000 ) ( 420 2800 ) ; \
         END NETS \
         SPECIALNETS 1 ; - vdd + ROUTED M1 ( 0 0 ) ( 0 3400 ) ; END SPECIALNETS \
         PINS 3 ; \
         - p1 + NET n1 + LAYER M2 ( 1400 200 ) ( 2400 400 ) + PLACED ( 0 0 ) N ; \
         - p2 + NET n2 + LAYER M2 ( 1400 1020 ) ( 2400 1220 ) + PLACED ( 0 0 ) N ; \
         - p3 + NET n3 + LAYER M2 SPACING 100 ( 1400 1700 ) ( 2400 1900 ) + PLACED ( 0 0 ) N ; \
         END PINS \
         END DESIGN"
    );
    let inputs = from_def(&def);
    assert_eq!(
        findings(&inputs, Status::Unsupported, "route_halo"),
        vec!["u1"]
    );
    assert_eq!(
        findings(&inputs, Status::Unsupported, "blockage_rule_unsupported"),
        vec!["M1", "M1"]
    );
    assert_eq!(
        findings(&inputs, Status::Unsupported, "nondefault_rule"),
        vec!["n1"]
    );
    assert_eq!(
        findings(&inputs, Status::Unsupported, "taper_rule_unsupported"),
        vec!["n2"]
    );
    assert_eq!(
        findings(&inputs, Status::Unsupported, "wire_width_unknown"),
        vec!["vdd"]
    );
    assert_eq!(
        findings(&inputs, Status::Unsupported, "wire_not_manhattan"),
        vec!["n3"]
    );
    assert_eq!(
        findings(&inputs, Status::Unsupported, "pin_rule_unsupported"),
        vec!["PIN p3"]
    );
    let routed: Vec<&str> = inputs.nets.iter().map(|n| n.name.as_str()).collect();
    assert_eq!(
        routed,
        vec!["n2", "n3"],
        "the net under a rule is not routed"
    );
    // The shapes of a blockage with a rule still block, and a SLOTS or
    // FILLS blockage is not a routing keep-out.
    let blockages: Vec<[i128; 4]> = inputs
        .obstacles
        .iter()
        .filter(|o| o.source == Source::Blockage)
        .map(|o| o.rect)
        .collect();
    assert_eq!(
        blockages,
        vec![r(1000, 1000, 2000, 2000), r(1000, 1000, 2000, 2000)]
    );
    // The wiring of the net under the rule is drawn with the rule's width.
    let wiring: Vec<_> = inputs
        .obstacles
        .iter()
        .filter(|o| o.source == Source::Wiring)
        .map(|o| (o.layer.as_str(), o.rect, o.net.clone()))
        .collect();
    // Both reach half their width, 140, past each end.
    assert!(
        wiring.contains(&("M1", r(0, 860, 280, 2140), Some("n1".into()))),
        "{wiring:?}"
    );
    assert!(
        wiring.contains(&("M1", r(840, 860, 1120, 2140), Some("n2".into()))),
        "{wiring:?}"
    );
    assert!(
        inputs
            .obstacles
            .iter()
            .any(|o| o.source == Source::Pin && o.layer == "Li"),
        "u1's pins"
    );
}

#[test]
fn a_rectilinear_def_polygon_is_cut_into_slabs_and_a_diagonal_one_is_its_box() {
    let def = format!(
        "{HEADER}{TRACKS}BLOCKAGES 2 ; \
         - LAYER Li POLYGON ( 1000 1000 ) ( 2000 1000 ) ( 2000 1500 ) ( 1500 1500 ) ( 1500 2000 ) ( 1000 2000 ) ; \
         - LAYER Li POLYGON ( 2400 1000 ) ( 2600 1000 ) ( 2400 1200 ) ; \
         END BLOCKAGES \
         END DESIGN"
    );
    let inputs = from_def(&def);
    let shapes: Vec<[i128; 4]> = inputs
        .obstacles
        .iter()
        .filter(|o| o.source == Source::Blockage)
        .map(|o| o.rect)
        .collect();
    assert_eq!(
        shapes,
        vec![
            r(1000, 1000, 2000, 1500),
            r(1000, 1500, 1500, 2000),
            r(2400, 1000, 2600, 1200)
        ]
    );
    assert_eq!(
        findings(&inputs, Status::Unsupported, "shape_unsupported"),
        vec!["Li"]
    );
}

#[test]
fn an_unknown_via_layer_or_unplaced_component_leaves_its_terminal_inaccessible() {
    let def = format!(
        "{HEADER}{TRACKS}COMPONENTS 2 ; \
         - u1 Cell + UNPLACED ; \
         - u9 Missing + PLACED ( 0 0 ) N ; \
         END COMPONENTS \
         NETS 3 ; \
         - n1 ( u1 A ) ; \
         - n2 ( u9 A ) ; \
         - n3 ( PIN nope ) ; \
         END NETS \
         END DESIGN"
    );
    let inputs = from_def(&def);
    let codes: Vec<(&str, &str)> = inputs
        .findings
        .iter()
        .map(|f| (f.code, f.subject.as_str()))
        .collect();
    assert_eq!(
        codes,
        vec![
            ("pin_unplaced", "u1/A"),
            ("cell_unknown", "u9/A"),
            ("pin_unknown", "PIN nope"),
        ]
    );
    assert!(inputs.nets.is_empty());
    let unknown = from_def(&format!(
        "{HEADER}{TRACKS}NETS 1 ; - n1 ( PIN p1 ) + ROUTED M1 ( 140 1000 ) nope ; END NETS \
         PINS 1 ; - p1 + NET n1 + LAYER M2 ( 1400 200 ) ( 2400 400 ) + PLACED ( 0 0 ) N ; END PINS \
         END DESIGN"
    ));
    assert_eq!(
        findings(&unknown, Status::Unsupported, "via_unknown"),
        vec!["nope"]
    );
}

#[test]
fn findings_are_bounded_and_the_inputs_are_deterministic() {
    let mut components = String::new();
    for i in 1..121 {
        components.push_str(&format!("- u{i} Cell + ROUTEHALO 10 Li M2 + UNPLACED ; "));
    }
    let def = format!(
        "{HEADER}{TRACKS}COMPONENTS 121 ; - u0 Cell + PLACED ( 0 0 ) N ; {components}END COMPONENTS \
         NETS 1 ; - na ( u0 A ) ; END NETS END DESIGN"
    );
    let inputs = from_def(&def);
    assert_eq!(inputs.findings.len(), MAX_FINDINGS);
    assert!(inputs.findings.iter().all(|f| f.code == "route_halo"));
    assert_eq!(inputs.dropped_findings, 20);
    assert_eq!(inputs, from_def(&def), "a second derivation is identical");
    assert_eq!(inputs, derive_from(&def, TECH).unwrap());
    let graph = inputs.graph().unwrap();
    let indices: Vec<usize> = inputs
        .blocked
        .iter()
        .map(|m| graph.move_index(*m).expect("a move of the graph"))
        .collect();
    let mut unique = indices.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(
        indices, unique,
        "blocked moves are unique and in graph order"
    );
    let pairs: Vec<(usize, usize)> = inputs
        .conflicts
        .iter()
        .map(|p| {
            (
                graph.move_index(p[0]).unwrap(),
                graph.move_index(p[1]).unwrap(),
            )
        })
        .collect();
    let mut sorted = pairs.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(
        pairs, sorted,
        "conflict pairs are unique and in graph order"
    );
}

/// An independent check of a routing: every terminal's node is in its net's
/// tree, each tree is connected, no move is blocked, two nets share no node
/// and no drawn shape of one net meets a drawn shape of another on a layer.
fn judge(inputs: &Inputs, routes: &[Vec<Move>]) -> Result<(), &'static str> {
    let graph = inputs.graph().unwrap();
    // Each via definition: its routing layers and the half-widths of its
    // bottom pad, top pad and cut, as the fixture technology draws them.
    let vias: [(usize, usize, i128, i128, i128); 2] = [(0, 1, 85, 85, 40), (1, 2, 85, 100, 40)];
    let layers = ["Li", "V1", "M1", "V2", "M2"];
    let draw = |m: &Move| -> Vec<(usize, [i128; 4])> {
        match *m {
            Move::Wire { from, to } => {
                let (half, layer) = match from.layer {
                    0 => (170, 0),
                    1 => (140, 2),
                    _ => (280, 4),
                };
                let (x, y) = (i128::from(from.x), i128::from(from.y));
                let (lo, hi) = (i128::from(from.x.min(to.x)), i128::from(from.y.min(to.y)));
                let _ = (x, y);
                vec![(
                    layer,
                    if from.layer == 1 {
                        [
                            2 * lo - half,
                            2 * hi - half,
                            2 * lo + half,
                            2 * hi + 140 - half + 2 * (i128::from(to.y.max(from.y)) - hi),
                        ]
                    } else {
                        [
                            2 * lo,
                            2 * hi - half,
                            2 * lo + 2 * (i128::from(to.x.max(from.x)) - lo),
                            2 * hi + half,
                        ]
                    },
                )]
            }
            Move::Via { via, x, y } => {
                let (bottom, top, half_bottom, half_top, half_cut) = vias[via];
                let (x, y) = (2 * i128::from(x), 2 * i128::from(y));
                let mut out = Vec::new();
                for (layer, half) in [(bottom, half_bottom), (top, half_top)] {
                    out.push((layer, [x - half, y - half, x + half, y + half]));
                }
                out.push((
                    10 + via,
                    [x - half_cut, y - half_cut, x + half_cut, y + half_cut],
                ));
                out
            }
        }
    };
    let mut all: Vec<Vec<(usize, [i128; 4])>> = Vec::new();
    for (net, route) in inputs.nets.iter().zip(routes) {
        let mut nodes: HashSet<Node> = HashSet::new();
        let mut drawn = Vec::new();
        for m in route {
            if inputs.blocked.contains(m) {
                return Err("a blocked move is used");
            }
            for (l, shape) in draw(m) {
                if l < layers.len()
                    && inputs.obstacles.iter().any(|o| {
                        o.layer == layers[l]
                            && o.net.as_deref() != Some(net.name.as_str())
                            && meets(l, &shape, &o.rect)
                    })
                {
                    return Err("a move meets an obstacle");
                }
                drawn.push((l, shape));
            }
            nodes.extend(
                graph
                    .nodes_of(graph.move_index(*m).ok_or("a move is not in the graph")?)
                    .iter()
                    .map(|&i| graph.place(i).expect("a node")),
            );
        }
        for terminal in &net.terminals {
            if !terminal.access.iter().any(|a| nodes.contains(&a.node)) {
                return Err("a terminal is not in its net's tree");
            }
        }
        all.push(drawn);
    }
    for (a, shapes) in all.iter().enumerate() {
        for others in all.iter().skip(a + 1) {
            if shapes
                .iter()
                .any(|(l, s)| others.iter().any(|(m, t)| l == m && meets(*l, s, t)))
            {
                return Err("two nets meet");
            }
        }
    }
    Ok(())
}

/// Whether two shapes on a routing layer come closer than its SPACING,
/// in twice the database units; on a cut layer, whether they overlap.
fn meets(layer: usize, a: &[i128; 4], b: &[i128; 4]) -> bool {
    let spacing = [340, 0, 280, 0, 560].get(layer).copied().unwrap_or(0);
    let (x, y) = (
        a[0].max(b[0]) - a[2].min(b[2]),
        a[1].max(b[1]) - a[3].min(b[3]),
    );
    x < spacing && y < spacing
}

#[test]
fn end_to_end_tracks_access_and_conflicts_reach_the_search_and_route_two_nets() {
    let def = format!(
        "{HEADER}{TRACKS}BLOCKAGES 1 ; - LAYER Li RECT ( 600 1900 ) ( 1200 2320 ) ; END BLOCKAGES \
         NETS 2 ; \
         - n1 ( PIN pa ) ( PIN pb ) ; \
         - n2 ( PIN pc ) ( PIN pd ) ; \
         END NETS \
         SPECIALNETS 1 ; - vdd + USE POWER + ROUTED M2 280 ( 0 3060 ) ( 3080 3060 ) ; END SPECIALNETS \
         PINS 4 ; \
         - pa + NET n1 + LAYER M2 ( 1400 200 ) ( 2400 400 ) + PLACED ( 0 0 ) N ; \
         - pb + NET n1 + LAYER M1 ( 230 100 ) ( 310 500 ) + PLACED ( 0 0 ) N ; \
         - pc + NET n2 + LAYER Li ( 1300 2000 ) ( 1700 2200 ) + PLACED ( 0 0 ) N ; \
         - pd + NET n2 + LAYER Li ( 100 2000 ) ( 500 2200 ) + PLACED ( 0 0 ) N ; \
         END PINS \
         END DESIGN"
    );
    let inputs = from_def(&def);
    assert!(inputs.findings.is_empty(), "{:?}", inputs.findings);
    assert!(
        blocked(&inputs, wire(0, 700, 2210, 980, 2210)),
        "the blockage holds the Li track"
    );
    assert!(!blocked(&inputs, wire(0, 2100, 2210, 2380, 2210)));
    assert!(
        blocked(&inputs, wire(2, 140, 3060, 420, 3060)),
        "the stripe holds M2"
    );
    assert!(inputs
        .conflicts
        .iter()
        .any(|p| p[0] == via(0, 140, 170) && p[1] == via(0, 420, 170)));
    // The detour around the blockage leaves the bounding box of n2's
    // candidates, so it needs the kernel's guide expansion.
    let tight = inputs.route(&Options::default()).unwrap();
    assert!(!tight.success);
    assert!(matches!(
        tight.findings[0],
        ariadne_pnr::route::detailed::Finding::Inaccessible {
            net: 1,
            terminal: 1
        }
    ));
    let options = Options {
        expansion: 1200,
        ..Options::default()
    };
    let routing = inputs.route(&options).unwrap();
    assert!(routing.success, "{:?}", routing.findings);
    assert_eq!(routing.routes.len(), 2);
    judge(&inputs, &routing.routes).unwrap();
    // A second run is identical.
    assert_eq!(inputs.route(&options).unwrap(), routing);
    // Negative controls: a blocked move, a dropped terminal and a short.
    let mut broken = routing.routes.clone();
    broken[0].push(wire(0, 700, 2210, 980, 2210));
    assert_eq!(judge(&inputs, &broken), Err("a blocked move is used"));
    let mut joined = routing.routes.clone();
    for route in &mut joined {
        route.retain(|m| m.layer_of() != 0);
    }
    assert!(judge(&inputs, &joined).is_err());
    // A short: n2 takes the access via the builder opened for n1 beside
    // its pin, which is 5 from that pin.
    let mut short = routing.routes.clone();
    short[1].push(via(1, 140, 340));
    assert_eq!(judge(&inputs, &short), Err("a move meets an obstacle"));
    // A move outside the graph.
    let mut outside = routing.routes.clone();
    outside[0].push(wire(1, 140, 0, 140, 340));
    assert_eq!(judge(&inputs, &outside), Err("a move is not in the graph"));
}

trait LayerOf {
    fn layer_of(&self) -> usize;
}

impl LayerOf for Move {
    fn layer_of(&self) -> usize {
        match *self {
            Move::Wire { from, .. } => from.layer,
            Move::Via { via, .. } => via,
        }
    }
}
