//! The detailed router's inputs derived from placed LEF/DEF: tracks, pin
//! access and obstacle checks, on original fixtures with hand-computed
//! database-unit geometry. Clauses cited are of the *LEF/DEF 5.8 Language
//! Reference*: “Layer (Routing)”, “Layer (Cut)”, “Via”, “Macro”, “Units”,
//! “Die Area”, “Tracks”, “Components”, “Pins”, “Blockages”, “Nets”, “Special
//! Nets” and “Nondefault Rules”.

use ariadne_pnr::check;
use ariadne_pnr::def;
use ariadne_pnr::gds::{self, LayerMap};
use ariadne_pnr::lef;
use ariadne_pnr::route::detailed::{AccessId, DetailedError, Direction, Move, Node, Options, Rect};
use ariadne_pnr::route::flow;
use ariadne_pnr::route::inputs::{
    derive, Access, AccessKind, Error, Inputs, Source, Status, MAX_FINDINGS,
};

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
MACRO Narrow
  CLASS CORE ;
  SIZE 2.24 BY 1.36 ;
  PIN A
    DIRECTION INOUT ; USE SIGNAL ;
    PORT
      LAYER Li ; RECT 0.42 0.48 1.12 0.70 ;
    END
  END A
  OBS
    LAYER Li ; RECT 0.0 0.0 1.96 0.31 ;
    LAYER Li ; RECT 0.0 0.87 1.96 1.04 ;
  END
END Narrow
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

fn access(layer: usize, x: i64, y: i64, cost: u64, kind: AccessKind, wire: [i128; 4]) -> Access {
    Access {
        node: node(layer, x, y),
        cost,
        kind,
        shapes: vec![wire],
    }
}

fn with_landing(mut a: Access, landing: [i128; 4]) -> Access {
    a.shapes.push(landing);
    a
}

fn jog(
    layer: usize,
    x: i64,
    y: i64,
    cost: u64,
    half: i64,
    wire: [i128; 4],
    landing: Option<[i128; 4]>,
) -> Access {
    Access {
        node: node(layer, x, y),
        cost,
        kind: AccessKind::Jog,
        shapes: [wire, r(x - half, y - half, x + half, y + half)]
            .into_iter()
            .chain(landing)
            .collect(),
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
            access(0, 420, 170, 210, AccessKind::Track, r(210, 85, 420, 255)),
            jog(
                0,
                140,
                510,
                255,
                85,
                r(55, 255, 225, 510),
                Some(r(55, 85, 240, 255))
            )
        ]
    );
    // Z spans 910..1050. The via at its inner stop 980 meets the M1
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
            jog(
                0,
                1260,
                850,
                255,
                85,
                r(1175, 595, 1345, 850),
                Some(r(1175, 425, 1360, 595))
            ),
        ]
    );
    // W swaps the axes: the bar stands on x 2325..2495, y 750..890, and the
    // horizontal track 850 crosses it; 2660 is 165 beyond it, inside the
    // keep-out of SPACING 170. A via at 2660 can still be reserved by the
    // owner, and 2940 is the first free stop (2100 on the other side).
    // The jog's widened pin landing enters u2/Z's keep-out.
    assert_eq!(
        terminal(&inputs, "nw", "u3/A").access,
        vec![
            up(2380, 850),
            with_landing(
                access(
                    0,
                    2660,
                    850,
                    165,
                    AccessKind::Track,
                    r(2495, 765, 2660, 935)
                ),
                r(2325, 750, 2495, 935)
            ),
            with_landing(
                access(
                    0,
                    2100,
                    850,
                    225,
                    AccessKind::Track,
                    r(2100, 765, 2325, 935)
                ),
                r(2325, 750, 2495, 935)
            ),
            with_landing(
                access(
                    0,
                    2940,
                    850,
                    445,
                    AccessKind::Track,
                    r(2495, 765, 2940, 935)
                ),
                r(2325, 750, 2495, 935)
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
            jog(
                0,
                980,
                850,
                255,
                85,
                r(895, 850, 1065, 1105),
                Some(r(895, 1105, 1080, 1275))
            ),
            jog(
                0,
                980,
                1530,
                255,
                85,
                r(895, 1275, 1065, 1530),
                Some(r(895, 1105, 1080, 1275))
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
            jog(
                1,
                420,
                1190,
                170,
                70,
                r(420, 1120, 590, 1260),
                Some(r(590, 1080, 730, 1260))
            ),
            jog(
                1,
                1260,
                1190,
                270,
                70,
                r(990, 1120, 1260, 1260),
                Some(r(850, 1080, 990, 1260))
            ),
            access(
                1,
                700,
                1530,
                310,
                AccessKind::Track,
                r(630, 1220, 770, 1530)
            ),
            with_landing(
                access(
                    1,
                    980,
                    1530,
                    310,
                    AccessKind::Track,
                    r(910, 1220, 1050, 1530)
                ),
                r(850, 1080, 1050, 1220)
            ),
        ]
    );
    // On M2 the first stop past pa, 2660, has every move within the pin's
    // keep-out. The stub can reserve its via and also reach the free stop 2940.
    assert_eq!(
        terminal(&inputs, "np", "PIN pa").access,
        vec![
            access(2, 1540, 340, 0, AccessKind::Via, r(1440, 240, 1640, 440)),
            access(2, 1820, 340, 0, AccessKind::Via, r(1720, 240, 1920, 440)),
            access(2, 2100, 340, 0, AccessKind::Via, r(2000, 240, 2200, 440)),
            access(2, 2380, 340, 0, AccessKind::Via, r(2280, 240, 2480, 440)),
            with_landing(
                access(
                    2,
                    2660,
                    340,
                    260,
                    AccessKind::Track,
                    r(2400, 200, 2660, 480)
                ),
                r(2120, 200, 2400, 480)
            ),
            with_landing(
                access(
                    2,
                    2940,
                    340,
                    540,
                    AccessKind::Track,
                    r(2400, 200, 2940, 480)
                ),
                r(2120, 200, 2400, 480)
            ),
            jog(2, 1820, 1020, 620, 140, r(1680, 400, 1960, 1020), None),
            jog(2, 2100, 1020, 620, 140, r(1960, 400, 2240, 1020), None),
            jog(
                2,
                2380,
                1020,
                620,
                140,
                r(2240, 400, 2520, 1020),
                Some(r(2120, 200, 2520, 480))
            ),
        ]
    );
}

// For the M1 pin spanning (230,100) to (310,500). Each jog is 140 DBU wide.
fn jogs_to_m1_pin() -> Vec<Access> {
    let mut jogs = Vec::new();
    for (x, lo, hi, length) in [(140, 140, 230, 90), (420, 310, 420, 110)] {
        for y in [170, 340, 510] {
            let landing = (y == 510).then(|| {
                if x == 140 {
                    r(170, 360, 310, 580)
                } else {
                    r(230, 360, 370, 580)
                }
            });
            jogs.push(jog(1, x, y, length, 70, r(lo, y - 70, hi, y + 70), landing));
        }
    }
    jogs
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
    // 350..490. Each is within one step. Full-width jogs can reach the
    // pin at stops 170, 340 and 510. The via at 340 leads up to M2.
    assert_eq!(terminal(&inputs, "nj", "PIN pj").access, jogs_to_m1_pin());
    assert!(
        !blocked(&inputs, via(1, 140, 340)),
        "the jog's via is open for the net"
    );
    assert!(!blocked(&inputs, via(1, 420, 340)));
    assert!(
        !blocked(&inputs, via(0, 140, 170)),
        "the jog at 170 can descend to Li"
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
    assert_eq!(terminal(&control, "nj", "PIN pj").access, jogs_to_m1_pin());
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
fn a_wide_power_stripe_blocks_a_signal_wire_at_its_table_spacing() {
    let table = "SPACINGTABLE PARALLELRUNLENGTH 0 WIDTH 0 0.14 WIDTH 0.3 0.28 ;";
    // Plain and table rules both apply. The signal move spans x = 350..490.
    let tech = TECH.replace(
        "WIDTH 0.14 ; SPACING 0.14 ;",
        &format!("WIDTH 0.14 ; SPACING 0.14 ; {table}"),
    );
    let signal = wire(1, 420, 850, 420, 1020);
    let stripe = |width: i64, gap: i64, y1: i64| {
        let x = 490 + gap + width / 2;
        let design = format!("{HEADER}{TRACKS}SPECIALNETS 1 ; - vdd + USE POWER + ROUTED M1 {width} ( {x} 850 ) ( {x} {y1} ) ; END SPECIALNETS END DESIGN");
        blocked(&derive_from(&design, &tech).unwrap(), signal)
    };
    assert!(!stripe(140, 200, 2000), "two narrow wires clear");
    assert!(stripe(500, 200, 2000), "the wider stripe requires 280 DBU");
    assert!(
        stripe(500, 279, 860),
        "a short stripe still has its declared width"
    );
    assert!(!stripe(500, 280, 2000), "exact clearance is legal");
    // Coincident points with 5 DBU extensions draw two short bars.
    // One reaches x=690, 200 DBU from the signal, at the stated width 500.
    let coincident = format!(
        "{HEADER}{TRACKS}SPECIALNETS 1 ; - vdd + USE POWER + ROUTED M1 500 \
         ( 940 850 5 ) ( 940 850 5 ) ; END SPECIALNETS END DESIGN"
    );
    assert!(blocked(&derive_from(&coincident, &tech).unwrap(), signal));
}

#[test]
fn spacing_ranges_test_both_widths_and_allow_a_signal_to_detour() {
    let tech = TECH.replace(
        "SPACING 0.14 ;",
        "SPACING 0.14 ; SPACING 0.28 RANGE 0.30 0.60 ;",
    );
    let signal = wire(1, 420, 850, 420, 1020);
    // The signal's right edge is x=490. Odd stripes leave an extra half DBU.
    let design = |width: i64, gap: i64| {
        let x = 490 + gap + (width + 1) / 2;
        format!(
            "{HEADER}{TRACKS}
            SPECIALNETS 1 ; - vdd + USE POWER + ROUTED M1 {width} ( {x} 850 ) ( {x} 2000 ) ;
            END SPECIALNETS
            PINS 2 ;
            - a + NET n + LAYER Li ( -85 -85 ) ( 85 85 ) + PLACED ( 420 170 ) N ;
            - b + NET n + LAYER Li ( -85 -85 ) ( 85 85 ) + PLACED ( 420 3230 ) N ;
            END PINS
            NETS 1 ; - n ( PIN a ) ( PIN b ) ; END NETS END DESIGN"
        )
    };
    let beside = |width, gap, tech: &str| derive_from(&design(width, gap), tech).unwrap();
    for width in [300, 600] {
        assert!(blocked(&beside(width, 279, &tech), signal));
        assert!(!blocked(&beside(width, 280, &tech), signal));
    }
    for width in [299, 601] {
        assert!(!blocked(&beside(width, 200, &tech), signal));
        assert!(blocked(&beside(width, 139, &tech), signal));
    }
    for (rules, detour) in [(TECH, false), (tech.as_str(), true)] {
        let inputs = beside(500, 200, rules);
        assert_eq!(blocked(&inputs, signal), detour);
        let routed = inputs
            .route(&Options {
                expansion: 1200,
                ..Options::default()
            })
            .unwrap();
        assert!(routed.success, "{:?}", routed.findings);
        let route = &routed.routes[0];
        assert_eq!(route.contains(&signal), !detour, "{route:?}");
        assert_eq!(
            route.contains(&wire(1, 140, 850, 140, 1020)),
            detour,
            "{route:?}"
        );
        let geometry = physical_connectivity(
            rules,
            &design(500, 200),
            &["Li", "M1", "M2"],
            &inputs,
            &routed.routes,
        );
        assert_eq!(
            geometry.status(),
            check::Status::Pass,
            "{:?}",
            geometry.findings
        );
    }
}

#[test]
fn a_range_alone_can_supply_the_nominal_wire_spacing() {
    let design = format!(
        "{HEADER}{TRACKS}SPECIALNETS 1 ;
        - vdd + USE POWER + ROUTED M1 700 ( 1040 850 ) ( 1040 2000 ) ;
        END SPECIALNETS END DESIGN"
    );
    let tech = TECH.replace("SPACING 0.14 ;", "SPACING 0.28 RANGE 0.14 0.14 ;");
    let inputs = derive_from(&design, &tech).unwrap();
    assert!(inputs.layers[1].tracks.contains(&420));
    assert!(blocked(&inputs, wire(1, 420, 850, 420, 1020)));
    assert!(findings(&inputs, Status::Unverified, "spacing_unverified").is_empty());
    assert!(findings(&inputs, Status::Unverified, "spacing_rules_unmodelled").is_empty());
    let qualified = tech.replace(
        "END M1",
        "SPACING 0.31 RANGE 0.14 0.3 USELENGTHTHRESHOLD ; END M1",
    );
    let inputs = derive_from(&design, &qualified).unwrap();
    assert_eq!(
        findings(&inputs, Status::Unverified, "spacing_rules_unmodelled"),
        ["SPACING on routing layers"]
    );
}

#[test]
fn a_wide_via_pad_uses_its_spacing_row_against_a_wire_move() {
    let tech = TECH.replace(
        "WIDTH 0.14 ; SPACING 0.14 ;",
        "WIDTH 0.14 ; SPACINGTABLE PARALLELRUNLENGTH 0 WIDTH 0 0.14 WIDTH 0.3 0.28 ;",
    );
    // The M1 tracks at x=140 and x=700 are 560 DBU apart. A 500 DBU square pad at x=700
    // leaves 240 DBU to the 140 DBU wire on x=140. The original pad clears.
    let design = format!("{HEADER}{TRACKS}END DESIGN");
    let conflict = |tech: &str| {
        let inputs = derive_from(&design, tech).unwrap();
        let pair = [wire(1, 140, 850, 140, 1020), via(0, 700, 850)];
        inputs.conflicts.contains(&pair)
    };
    assert!(!conflict(&tech));
    let big_pad = tech.replace(
        "LAYER M1 ; RECT ( -0.085 -0.085 ) ( 0.085 0.085 )",
        "LAYER M1 ; RECT ( -0.25 -0.25 ) ( 0.25 0.25 )",
    );
    assert!(conflict(&big_pad));
    let split_pad = big_pad.replace(
        "RECT ( -0.25 -0.25 ) ( 0.25 0.25 )",
        "RECT ( -0.25 -0.25 ) ( 0 0.25 ) ; RECT ( 0 -0.25 ) ( 0.25 0.25 )",
    );
    assert!(conflict(&split_pad), "the two rectangles form one wide pad");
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
    assert_eq!(terminal(&own, "nj", "PIN pj").access, jogs_to_m1_pin());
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
fn a_layer_without_any_spacing_a_diagonal_layer_and_omitted_rules_are_reported() {
    let table = TECH
        .replace("WIDTH 0.28 ; SPACING 0.28 ;", "WIDTH 0.28 ;")
        .replace("END LIBRARY", "LAYER M3 TYPE ROUTING ; DIRECTION DIAG45 ; PITCH 0.68 ; WIDTH 0.28 ; SPACING 0.28 ; SPACINGTABLE INFLUENCE WIDTH 0.5 WITHIN 0.1 SPACING 0.1 ; END M3\nEND LIBRARY");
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

/// A routing layer whose spacing is a `SPACINGTABLE` of parallel run
/// lengths is in the graph, as on every SKY130 routing layer (#252). The table holds two run
/// lengths and two widths: the layer's width of 0.01 takes the first row
/// and its longest run, 0.03, and a wire of 0.05 takes the second, 0.04.
#[test]
fn a_spacingtable_of_parallel_run_lengths_is_the_layer_spacing() {
    let design = format!("{HEADER}{ONE_CROSSING}{HV_PINS}");
    for layer in ["H", "V"] {
        let tech = SPARSE.replace(
            &format!("SPACING 0.010 ; END {layer}"),
            &format!("SPACINGTABLE PARALLELRUNLENGTH 0.1 0.4 WIDTH 0.01 0.02 0.03 WIDTH 0.05 0.03 0.04 ; END {layer}"),
        );
        let library = lef::parse(&tech).unwrap();
        let inputs = derive(&def::validate(&design, &library).unwrap(), &library).unwrap();
        assert_eq!(inputs.layers.len(), 2, "{layer} is in the graph");
        assert!(findings(&inputs, Status::Unverified, "spacing_unverified").is_empty());
        let names: Vec<&str> = inputs.vias.iter().map(|v| v.name.as_str()).collect();
        assert_eq!(names, vec!["HV"]);
        let routing = library
            .layers
            .iter()
            .find(|l| l.name == layer)
            .expect("the layer");
        let lef::LayerKind::Routing(routing) = &routing.kind else {
            panic!("a routing layer");
        };
        let table = routing.spacing_table.as_ref().expect("the table");
        assert_eq!(table.spacing(routing.width), Some(30));
        assert_eq!(table.spacing(50), Some(40));
    }
}

#[test]
fn a_layer_without_spacing_is_named_when_the_grid_loses_its_stops() {
    let design = format!("{HEADER}{ONE_CROSSING}END DESIGN");
    for layer in ["H", "V"] {
        let tech = SPARSE.replace(
            &format!("SPACING 0.010 ; END {layer}"),
            &format!("END {layer}"),
        );
        let library = lef::parse(&tech).unwrap();
        let error = derive(&def::validate(&design, &library).unwrap(), &library).unwrap_err();
        let message = error.to_string();
        assert!(message.contains(&format!("layer {layer}")), "{message}");
        assert!(message.contains("SPACINGTABLE"), "{message}");
        let Error::IncompleteGrid {
            findings,
            dropped_findings,
            ..
        } = error
        else {
            panic!("expected an incomplete grid with its derivation findings");
        };
        assert_eq!(dropped_findings, 0);
        assert!(findings.iter().any(|f| f.status == Status::Unverified
            && f.code == "spacing_unverified"
            && f.subject == layer));
    }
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

/// Draw selected moves in a DEF and use the independent physical connectivity
/// checker. Wires have exactly the search segment's end reach (zero); a via
/// uses the original LEF/DEF definition; an attachment is its returned patch.
fn physical_connectivity(
    tech: &str,
    design: &str,
    layers: &[&str],
    inputs: &Inputs,
    routes: &[Vec<Move>],
) -> check::Part {
    let mut design = def::parse(design).unwrap();
    let point = |x, y| def::RoutePoint {
        location: (x, y),
        extension: Some(0),
        vias: Vec::new(),
        patches: Vec::new(),
    };
    assert_eq!(inputs.nets.len(), routes.len());
    for (net, moves) in inputs.nets.iter().zip(routes) {
        // RECT patches use regular wiring syntax. A special-only net keeps
        // all its terminals in SPECIALNETS and gains a wiring-only NETS entry.
        let record = if let Some(existing) = design.nets.iter_mut().find(|n| n.name == net.name) {
            existing
        } else {
            assert!(design.special_nets.iter().any(|n| n.name == net.name));
            design.nets.push(def::Net {
                name: net.name.clone(),
                connections: Vec::new(),
                purpose: None,
                non_default_rule: None,
                routes: Vec::new(),
            });
            design.nets.last_mut().unwrap()
        };
        for &m in moves {
            let (layer, points) = match m {
                Move::Wire { from, to } => {
                    (from.layer, vec![point(from.x, from.y), point(to.x, to.y)])
                }
                Move::Via { via, x, y } => {
                    let mut at = point(x, y);
                    at.vias.push(def::ViaReference {
                        name: inputs.vias[via].name.clone(),
                        orientation: None,
                    });
                    (inputs.vias[via].bottom, vec![at])
                }
                Move::Access(id) => {
                    let a = inputs.access(id).unwrap();
                    let mut at = point(0, 0);
                    at.patches.extend(a.shapes.iter().map(|r| {
                        r.map(|edge| {
                            assert_eq!(edge % 2, 0, "this fixture has integer DBU patch edges");
                            i64::try_from(edge / 2).unwrap()
                        })
                    }));
                    (a.node.layer, vec![at])
                }
            };
            record.routes.push(def::Route {
                status: def::RouteStatus::Routed,
                segments: vec![def::RouteSegment {
                    layer: layers[layer].to_owned(),
                    width: None,
                    shape: None,
                    taper: None,
                    points,
                }],
            });
        }
    }
    def_geometry(tech, None, &design)
}

/// The physical connectivity verdict of a routed design.
fn def_geometry(tech: &str, cells: Option<&str>, design: &def::Design) -> check::Part {
    static CASE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let case = CASE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "ariadne-detailed-inputs-{}-{case}",
        std::process::id()
    ));
    std::fs::create_dir(&dir).unwrap();
    std::fs::write(dir.join("tech.lef"), tech).unwrap();
    if let Some(cells) = cells {
        std::fs::write(dir.join("cells.lef"), cells).unwrap();
    }
    std::fs::write(dir.join("route.def"), def::write(design).unwrap()).unwrap();
    let request = r#"{ "schema":"ariadne-pnr/check-request/1", "top":"t",
        "inputs":{"netlist":"none.v","def":"route.def","lef":["tech.lef"],"liberty":["none.lib"]},
        "submission":{"def":"route.def","netlist":"none.v"},
        "tools":{"yosys":{"binary":"ariadne-no-yosys"}, "klt":{"binary":"ariadne-no-klt"},
                 "openroad":{"binary":"ariadne-no-openroad"}} }"#;
    let request = match cells {
        Some(_) => request.replace(r#"["tech.lef"]"#, r#"["tech.lef","cells.lef"]"#),
        None => request.to_owned(),
    };
    let report = check::run(&check::parse_request(&request, &dir).unwrap());
    std::fs::remove_dir_all(dir).unwrap();
    report
        .gates
        .into_iter()
        .find(|g| g.name == "nets_routed")
        .unwrap()
        .checks
        .into_iter()
        .find(|c| c.name == "def_geometry")
        .unwrap()
}

/// Independently check the fixture widths, obstacle clearance and pin contact.
fn judge(inputs: &Inputs, routes: &[Vec<Move>]) -> Result<(), &'static str> {
    let graph = inputs.graph().unwrap();
    let layers = ["Li", "V1", "M1", "V2", "M2"];
    let mut all = Vec::new();
    for (index, (net, route)) in inputs.nets.iter().zip(routes).enumerate() {
        let mut drawn = Vec::new();
        let mut ports = vec![false; net.terminals.len()];
        for &m in route {
            graph.move_index(m).ok_or("a move is not in the graph")?;
            if inputs.blocked.contains(&m) {
                return Err("a blocked move is used");
            }
            let mut shapes = Vec::new();
            match m {
                Move::Access(id) => {
                    if id.net != index {
                        return Err("another net's access");
                    }
                    let a = inputs.access(id).ok_or("unknown attachment")?;
                    let target = match net.terminals[id.terminal].label.as_str() {
                        "PIN pa" => r(1400, 200, 2400, 400),
                        "PIN pb" => r(230, 100, 310, 500),
                        "PIN pc" => r(1300, 2000, 1700, 2200),
                        "PIN pd" => r(100, 2000, 500, 2200),
                        _ => return Err("unknown port"),
                    };
                    if !a.shapes.iter().any(|r| {
                        let dx = r[2].min(target[2]) - r[0].max(target[0]);
                        let dy = r[3].min(target[3]) - r[1].max(target[1]);
                        dx >= 0 && dy >= 0 && (dx > 0 || dy > 0)
                    }) {
                        return Err("an attachment misses its pin");
                    }
                    ports[id.terminal] = true;
                    shapes.extend(a.shapes.iter().map(|&r| (2 * a.node.layer, r)));
                }
                Move::Wire { from, to } => {
                    let half = [170, 140, 280][from.layer];
                    let mut rect = r(
                        from.x.min(to.x),
                        from.y.min(to.y),
                        from.x.max(to.x),
                        from.y.max(to.y),
                    );
                    let across = usize::from(from.layer != 1);
                    rect[across] -= half;
                    rect[across + 2] += half;
                    shapes.push((2 * from.layer, rect));
                }
                Move::Via { via, x, y } => {
                    for (delta, half) in [85, 40, if via == 0 { 85 } else { 100 }]
                        .into_iter()
                        .enumerate()
                    {
                        shapes.push((2 * via + delta, r(x - half, y - half, x + half, y + half)));
                    }
                }
            }
            for (layer, shape) in shapes {
                if inputs.obstacles.iter().any(|o| {
                    o.layer == layers[layer]
                        && o.net.as_deref() != Some(net.name.as_str())
                        && meets(layer, &shape, &o.rect)
                }) {
                    return Err("a move meets an obstacle");
                }
                drawn.push((layer, shape));
            }
        }
        if net.terminals.len() > 1 && ports.contains(&false) {
            return Err("a terminal has no selected access");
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
/// in twice the database units, using the fixture layer spacings.
fn meets(layer: usize, a: &[i128; 4], b: &[i128; 4]) -> bool {
    let spacing = [340, 340, 280, 400, 560].get(layer).copied().unwrap_or(0);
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
    assert!(
        matches!(
            tight.findings[0],
            ariadne_pnr::route::detailed::Finding::Inaccessible {
                net: 1,
                terminal: 1
            }
        ),
        "{:?}",
        tight.findings
    );
    let options = Options {
        expansion: 1200,
        ..Options::default()
    };
    let routing = inputs.route(&options).unwrap();
    assert!(routing.success, "{:?}", routing.findings);
    assert_eq!(routing.routes.len(), 2);
    judge(&inputs, &routing.routes).unwrap();
    let geometry = |routes: &[Vec<Move>]| {
        physical_connectivity(TECH, &def, &["Li", "M1", "M2"], &inputs, routes)
    };
    let part = geometry(&routing.routes);
    assert_eq!(part.status(), check::Status::Pass, "{:?}", part.findings);
    let mut open = routing.routes.clone();
    open[0].retain(|m| !matches!(m, Move::Via { .. }));
    assert!(geometry(&open)
        .findings
        .iter()
        .any(|f| f.code == "net_open"));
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
    assert!(geometry(&joined)
        .findings
        .iter()
        .any(|f| f.code == "net_open"));
    let mut missing_access = routing.routes.clone();
    missing_access[0].retain(|m| !matches!(m, Move::Access(_)));
    assert_eq!(
        judge(&inputs, &missing_access),
        Err("a terminal has no selected access")
    );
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
            Move::Access(_) => usize::MAX,
            Move::Wire { from, .. } => from.layer,
            Move::Via { via, .. } => via,
        }
    }
}

/// Sparse tracks separate access metal from the wire and via core of a path.
const SPARSE: &str = "VERSION 5.8 ;
UNITS DATABASE MICRONS 1000 ; END UNITS
LAYER H TYPE ROUTING ; DIRECTION HORIZONTAL ; PITCH 1 ; WIDTH 0.010 ; SPACING 0.010 ; END H
LAYER C TYPE CUT ; SPACING 0.010 ; ENCLOSURE 0.005 0.005 ; END C
LAYER V TYPE ROUTING ; DIRECTION VERTICAL ; PITCH 1 ; WIDTH 0.010 ; SPACING 0.010 ; END V
VIA HV DEFAULT
 LAYER H ; RECT ( -0.030 -0.030 ) ( 0.030 0.030 ) ;
 LAYER C ; RECT ( -0.005 -0.005 ) ( 0.005 0.005 ) ;
 LAYER V ; RECT ( -0.010 -0.010 ) ( 0.010 0.010 ) ;
END HV
END LIBRARY";

#[test]
fn selected_access_wires_at_a_shared_node_are_routed_metal() {
    let design = format!(
        "{HEADER}
        TRACKS X 1100 DO 1 STEP 1000 LAYER V ;
        TRACKS Y 100 DO 1 STEP 1000 LAYER H ;
        PINS 4 ;
        - left + NET a + LAYER H ( -5 -5 ) ( 5 5 ) + PLACED ( 955 100 ) N ;
        - right + NET a + LAYER H ( -5 -5 ) ( 5 5 ) + PLACED ( 1245 100 ) N ;
        - bottom + NET b + LAYER H ( -5 -5 ) ( 5 5 ) + PLACED ( 1100 45 ) N ;
        - top + NET b + LAYER H ( -5 -5 ) ( 5 5 ) + PLACED ( 1100 155 ) N ;
        END PINS
        NETS 2 ; - a ( PIN left ) ( PIN right ) ; - b ( PIN bottom ) ( PIN top ) ; END NETS
        END DESIGN"
    );
    let both = derive_from(&design, SPARSE).unwrap();
    assert!(both.findings.is_empty());
    let routing = both.route(&Options::default()).unwrap();
    assert!(!routing.success);
    assert!(routing.findings.iter().any(|f| matches!(f,
        ariadne_pnr::route::detailed::Finding::SharedNode { nets: [0,1], node: n, .. }
        if *n == node(0, 1100, 100)
    )));
    assert_eq!(routing.wirelength, 380); // 140 + 140 + 50 + 50, all in the stubs
    for route in &routing.routes {
        assert_eq!(route.len(), 2);
        assert!(route.iter().all(|m| matches!(m, Move::Access(_))));
    }
    // Keep b's pins as supply obstacles. Only a needs routing, and its
    // selected stubs join the pins with no ordinary wire or via.
    let single = design.replace(
        "- b ( PIN bottom ) ( PIN top ) ;",
        "- b ( PIN bottom ) ( PIN top ) + USE POWER ;",
    );
    let routed = derive_from(&single, SPARSE)
        .unwrap()
        .route(&Options::default())
        .unwrap();
    assert!(routed.success);
    assert_eq!(routed.wirelength, 280);
}

#[test]
fn a_reserved_via_stays_with_its_owner_when_the_owner_selects_another_access() {
    let design = format!(
        "{HEADER}
        TRACKS X 100 DO 2 STEP 1000 LAYER V ;
        TRACKS Y -900 DO 4 STEP 1000 LAYER H ;
        PINS 4 ;
        - p + NET owner + LAYER H ( 1090 125 ) ( 1110 135 ) + PLACED ( 0 0 ) N ;
        - q + NET owner + LAYER H ( 1090 1115 ) ( 1110 1125 ) + PLACED ( 0 0 ) N ;
        - l + NET signal + LAYER H ( 75 95 ) ( 85 105 ) + PLACED ( 0 0 ) N ;
        - u + NET signal + LAYER V ( 1095 585 ) ( 1105 595 ) + PLACED ( 0 0 ) N ;
        END PINS
        NETS 2 ; - owner ( PIN p ) ( PIN q ) ; - signal ( PIN l ) ( PIN u ) ; END NETS
        END DESIGN"
    );
    let inputs = derive_from(&design, SPARSE).unwrap();
    assert!(inputs.findings.is_empty(), "{:?}", inputs.findings);
    let crossing = via(0, 1100, 100);
    assert!(inputs.reserved.contains(&(crossing, 0)));
    let graph = inputs.graph().unwrap();
    let m = graph.move_index(crossing).unwrap();
    assert!(!graph.is_blocked_for(m, 0));
    assert!(graph.is_blocked_for(m, 1));
    let route = inputs.route(&Options::default()).unwrap();
    let owner_stubs: Vec<_> = route.routes[0]
        .iter()
        .filter_map(|m| match m {
            Move::Access(id) => inputs.access(*id),
            _ => None,
        })
        .collect();
    assert_eq!(owner_stubs.len(), 2);
    assert!(owner_stubs.iter().all(|a| a.node == node(0, 1100, 1100)));
    assert!(!route.routes[1].contains(&crossing));
    // Without the reservation the shortest path for signal uses that via.
    let clear = design
        .replace("1090 125", "1090 150")
        .replace("1110 135", "1110 160");
    let control = derive_from(&clear, SPARSE)
        .unwrap()
        .route(&Options::default())
        .unwrap();
    assert!(control.success, "{:?}", control.findings);
    assert!(control.routes[1].contains(&crossing));
}

#[test]
fn separate_def_and_macro_ports_need_separate_connections() {
    let top_pin = "- p + NET n + PORT + LAYER H ( -10 -10 ) ( 10 10 ) + PLACED ( 100 100 ) N
                    + PORT + LAYER H ( -10 -10 ) ( 10 10 ) + PLACED ( 2100 2100 ) N ;";
    let sections = format!(
        "TRACKS X 100 DO 3 STEP 1000 LAYER V ;
        TRACKS Y 100 DO 3 STEP 1000 LAYER H ;
        PINS 2 ;
        {top_pin}
        - q + NET n + LAYER H ( -10 -10 ) ( 10 10 ) + PLACED ( 100 100 ) N ;
        END PINS
        NETS 1 ; - n ( PIN p ) ( PIN q ) ; END NETS END DESIGN"
    );
    let design = format!("{HEADER}{sections}");
    let inputs = derive_from(&design, SPARSE).unwrap();
    assert!(inputs.findings.is_empty());
    assert_eq!(inputs.nets[0].terminals.len(), 3);
    let routing = inputs.route(&Options::default()).unwrap();
    assert!(routing.success);
    // The remote port must be reached, either with track moves or with stubs.
    assert!(routing.wirelength >= 3960);
    let tech = SPARSE.replace(
        "END LIBRARY",
        "MACRO Split SIZE 3 BY 3 ;
        PIN p PORT LAYER H ; RECT 0.09 0.09 0.11 0.11 ; END
              PORT LAYER H ; RECT 2.09 2.09 2.11 2.11 ; END END p
        END Split END LIBRARY",
    );
    let design = design
        .replace(
            "PINS 2 ;",
            "COMPONENTS 1 ; - c Split + PLACED ( 0 0 ) N ; END COMPONENTS PINS 1 ;",
        )
        .replace(top_pin, "")
        .replace("n ( PIN p )", "n ( c p )");
    let macro_inputs = derive_from(&design, &tech).unwrap();
    assert_eq!(macro_inputs.nets[0].terminals.len(), 3);
    assert_eq!(macro_inputs.route(&Options::default()).unwrap(), routing);
}

#[test]
fn via_access_requires_a_landing_pad_in_contact_with_the_pin() {
    let design = format!(
        "{HEADER}{TRACKS}PINS 1 ;
        - p + NET n + LAYER M2 ( 130 450 ) ( 150 460 ) + PLACED ( 0 0 ) N ; END PINS
        NETS 1 ; - n ( PIN p ) ; END NETS END DESIGN"
    );
    let misses = from_def(&design);
    let has_via = |i: &Inputs| {
        terminal(i, "n", "PIN p")
            .access
            .iter()
            .any(|a| a.kind == AccessKind::Via && a.node == node(2, 140, 340))
    };
    assert!(!has_via(&misses));
    let contact = from_def(&design.replace("130 450", "130 439"));
    assert!(has_via(&contact));
    // A full-width (280 DBU) centerline would protrude beyond the 200 DBU
    // pad. Keep the pad alone for this contact.
    let candidate = terminal(&contact, "n", "PIN p")
        .access
        .iter()
        .position(|a| a.kind == AccessKind::Via && a.node == node(2, 140, 340))
        .unwrap();
    let selected = Move::Access(AccessId {
        net: 0,
        terminal: 0,
        candidate,
    });
    let wires = flow::wiring(&contact, &[vec![selected]]).unwrap();
    assert_eq!(wires[0].len(), 1);
    assert!(wires[0]
        .iter()
        .flat_map(|r| &r.segments)
        .all(|s| s.points.len() == 1));
}

/// A large via pad and a port may overlap at their corners without
/// providing a wire-width connection on that layer.
#[test]
fn a_via_attachment_requires_a_full_width_join_to_the_pin() {
    let design = format!(
        "{HEADER}{TRACKS}PINS 1 ; - p + NET n + LAYER M1 ( 200 240 ) ( 360 390 )
         + PLACED ( 0 0 ) N ; END PINS NETS 1 ; - n ( PIN p ) ; END NETS END DESIGN"
    );
    let tech = TECH.replace("SPACING 0.14 ;", "SPACING 0.01 ;");
    let inputs = derive_from(&design, &tech).unwrap();
    let choices = &terminal(&inputs, "n", "PIN p").access;
    let at_pad = |a: &Access| a.kind == AccessKind::Via && a.node == node(1, 140, 170);
    let candidate = choices.iter().position(at_pad).unwrap();
    // The pad spans (55,85) to (225,255). The 25 by 15 DBU overlap needs
    // a landing that holds the full 140 DBU wire on both sides of the join.
    assert!(choices[candidate].shapes.contains(&[140, 200, 680, 760]));
    let selected = Move::Access(AccessId {
        net: 0,
        terminal: 0,
        candidate,
    });
    let wires = flow::wiring(&inputs, &[vec![selected]]).unwrap();
    let path = &wires[0][0].segments[0].points;
    assert_eq!(
        path.iter().map(|p| p.location).collect::<Vec<_>>(),
        [(140, 170), (140, 310), (200, 310)]
    );
    // Metal in the added corner blocks this candidate, even though it
    // leaves the original pad and pin unobstructed.
    let blocked = design.replace(
        "NETS 1 ;",
        "BLOCKAGES 1 ; - LAYER M1 RECT ( 260 135 ) ( 270 145 ) ; END BLOCKAGES NETS 1 ;",
    );
    let blocked = derive_from(&blocked, &tech).unwrap();
    assert!(!blocked
        .nets
        .iter()
        .flat_map(|net| &net.terminals)
        .flat_map(|pin| &pin.access)
        .any(at_pad));
}

/// The M1 corner contact above, routed to a second pin on `Li`.
fn corner_contact(m1_pin: &str) -> String {
    format!(
        "{HEADER}{TRACKS}PINS 2 ;
         - p + NET n {m1_pin} + PLACED ( 0 0 ) N ;
         - q + NET n + LAYER Li ( 100 135 ) ( 180 205 ) + PLACED ( 0 0 ) N ; END PINS
         NETS 1 ; - n ( PIN p ) ( PIN q ) ; END NETS END DESIGN"
    )
}

/// The technology of the corner contact: the one via, 10 DBU M1 spacing.
fn corner_tech() -> String {
    let (before, v2) = TECH.split_once("VIA V2_VIA").unwrap();
    let (_, after) = v2.split_once("END V2_VIA").unwrap();
    format!("{before}{after}").replace("SPACING 0.14 ;", "SPACING 0.01 ;")
}

fn route_def(design: &str, tech: &str) -> String {
    let routed = flow::route(
        &def::parse(design).unwrap(),
        &library(tech),
        &flow::Options::default(),
    )
    .expect("the design routes");
    def::write(&routed.design).expect("the DEF writes")
}

/// Re-read the written DEF and measure each signal feature against the
/// stripe. Return (width, gap) in doubled DBU, or no metal on refusal.
fn access_gaps(tech: &str, pins: &str, layer: &str, stripe: &str) -> Vec<(i128, i128)> {
    let design = format!(
        "{HEADER}{TRACKS}SPECIALNETS 1 ; - vdd + USE POWER + ROUTED {layer} {stripe} ;
         END SPECIALNETS PINS 2 ; {pins} END PINS
         NETS 1 ; - n ( PIN a ) ( PIN b ) ; END NETS END DESIGN"
    );
    let out = match flow::route(
        &def::parse(&design).unwrap(),
        &library(tech),
        &flow::Options::default(),
    ) {
        Ok(out) => out,
        Err(flow::Error::Unrouted { .. }) => return Vec::new(),
        Err(error) => panic!("{error}"),
    };
    let reread = derive_from(&def::write(&out.design).unwrap(), tech).unwrap();
    let metal = reread
        .obstacles
        .iter()
        .filter(|o| o.source == Source::Wiring && o.layer == layer);
    let stripe = metal.clone().find(|o| o.net.is_none()).unwrap().rect;
    metal
        .filter(|o| o.net.as_deref() == Some("n"))
        .map(|o| {
            let gap = |i: usize| (stripe[i] - o.rect[i + 2]).max(o.rect[i] - stripe[i + 2]);
            (o.rule_width, gap(0).max(gap(1)))
        })
        .collect()
}

#[test]
fn pin_access_checks_the_entire_landing_at_its_own_width() {
    let tech = TECH.replace("END Li", "SPACING 0.28 RANGE 0.30 0.60 ; END Li");
    // The landing starts at y=765. Its two strips outside pin a are only
    // 130 DBU across, but the RECT written at (700, 850) is 300 square.
    for (x, gap) in [(830, 200), (830, 279), (830, 280), (829, 200)] {
        let pins = format!(
            "- a + NET n + LAYER Li ( -85 -85 ) ( 85 85 ) + PLACED ( {x} 980 ) N ;
             - b + NET n + LAYER Li ( -85 -85 ) ( 85 85 ) + PLACED ( 420 850 ) N ;"
        );
        // Probe below the new metal and diagonally across the corner
        // shared with the old pin. The two strips both miss that corner.
        for (left, y) in [(100, 765 - gap - 85), (x + 85 + gap, 1065 + gap + 85)] {
            let stripe = format!("170 ( {left} {y} ) ( 1600 {y} )");
            let metal = access_gaps(&tech, &pins, "Li", &stripe);
            assert!(
                metal
                    .iter()
                    .all(|&(w, g)| !(2 * 300..=2 * 600).contains(&w) || g >= 2 * 280),
                "{stripe}: {metal:?}"
            );
            if gap == 280 || x == 829 {
                let width = 170 + (x - 700);
                assert!(metal.contains(&(2 * width, 2 * gap)), "{metal:?}");
            }
        }
    }
}

#[test]
fn a_landing_clipped_against_an_equally_wide_pin_keeps_its_width() {
    let tech = TECH.replace("END Li", "SPACING 0.28 RANGE 0.30 0.60 ; END Li");
    // Enlarge pin a away from the landing. They now require the same
    // clearance, so only the two 130-wide strips need checking.
    for gap in [279, 280] {
        let y = 765 - gap - 85;
        let design = format!(
            "{HEADER}{TRACKS}SPECIALNETS 1 ;
             - vdd + USE POWER + ROUTED Li 170 ( 800 {y} ) ( 1600 {y} ) ; END SPECIALNETS
             PINS 2 ;
             - a + NET n + LAYER Li ( -85 -85 ) ( 215 215 ) + PLACED ( 830 980 ) N ;
             - b + NET n + LAYER Li ( -85 -85 ) ( 85 85 ) + PLACED ( 420 850 ) N ;
             END PINS NETS 1 ; - n ( PIN a ) ( PIN b ) ; END NETS END DESIGN"
        );
        let inputs = derive_from(&design, &tech).unwrap();
        let candidate = terminal(&inputs, "n", "PIN a")
            .access
            .iter()
            .position(|a| a.kind == AccessKind::Pin && a.node == node(0, 700, 850));
        assert_eq!(candidate.is_some(), gap == 280);
        if let Some(candidate) = candidate {
            // The wire ends 195 left of the landing and 325 left of the pin.
            let other = wire(0, 140, 510, 420, 510);
            assert!(!blocked(&inputs, other));
            let landing = Move::Access(AccessId {
                net: 0,
                terminal: 0,
                candidate,
            });
            assert!(inputs.conflicts.contains(&[other, landing]));
        }
    }
}

const VIA_PINS: &str = "- a + NET n + LAYER M1 ( -80 -80 ) ( 80 80 ) + PLACED ( 800 950 ) N ;
                       - b + NET n + LAYER Li ( -85 -85 ) ( 85 85 ) + PLACED ( 700 850 ) N ;";

#[test]
fn via_access_checks_the_bridge_and_the_path_at_their_own_widths() {
    // The 230-wide bridge and the first 140-wide stroke start at x=630.
    // The 170-wide pad reaches x=615. Their combined width of 245 is
    // neither a patch width nor a stroke width.
    for width in [230, 140, 245] {
        let tech = TECH.replace(
            "END M1",
            &format!("SPACING 0.28 RANGE 0.{width} 0.{width} ; END M1"),
        );
        for gap in [200, 279, 280] {
            let x = 630 - gap - 80;
            let stripe = format!("160 ( {x} 400 ) ( {x} 1600 )");
            let metal = access_gaps(&tech, VIA_PINS, "M1", &stripe);
            assert!(
                metal.iter().all(|&(w, g)| w != 2 * width || g >= 2 * 280),
                "{width} at {gap}: {metal:?}"
            );
            if gap == 280 || width == 245 {
                for w in [230, 140] {
                    assert!(
                        metal.contains(&(2 * w, 2 * gap)),
                        "{width} at {gap}: {metal:?}"
                    );
                }
            }
        }
    }
}

#[test]
fn via_access_conflicts_use_the_pad_bridge_and_path_widths_separately() {
    let design = format!(
        "{HEADER}{TRACKS}PINS 2 ; {VIA_PINS} END PINS
         NETS 1 ; - n ( PIN a ) ( PIN b ) ; END NETS END DESIGN"
    );
    let design = def::parse(&design).unwrap();
    // Use a neighbour outside the window. The via ends at x=225, 405
    // from the bridge and path. The wire ends at x=210, 405 from the pad.
    for (width, other, gap) in [
        (230, via(0, 140, 850), 405),
        (140, via(0, 140, 850), 405),
        (170, wire(1, 140, 850, 140, 1020), 405),
        (245, via(0, 140, 850), 390),
    ] {
        for distance in [gap, gap + 1] {
            let tech = library(&TECH.replace(
                "END M1",
                &format!("SPACING 0.{distance} RANGE 0.{width} 0.{width} ; END M1"),
            ));
            let guided = flow::guided_inputs(&design, &tech, &flow::Options::default()).unwrap();
            // The whole graph lists conflicts. The guided graph derives them on demand.
            for inputs in [derive(&design, &tech).unwrap(), guided.inputs] {
                let candidate = terminal(&inputs, "n", "PIN a")
                    .access
                    .iter()
                    .position(|a| a.kind == AccessKind::Via && a.node == node(1, 700, 850))
                    .unwrap();
                let landing = Move::Access(AccessId {
                    net: 0,
                    terminal: 0,
                    candidate,
                });
                let graph = inputs.graph().unwrap();
                let conflicts = graph.conflicts_of(graph.move_index(landing).unwrap());
                assert_eq!(
                    conflicts.contains(&graph.move_index(other).unwrap()),
                    width != 245 && distance > gap,
                    "width {width}, clearance {distance}"
                );
            }
        }
    }
}

#[test]
fn off_track_via_pads_close_or_clear_the_notch_between_their_pins() {
    // Both pins are 174 DBU across and take off-track vias alone, whose
    // 170-wide `Li` pads lie inside them. Only the pads match the range.
    for (width, gap, start, step) in [
        (170, 200, 330, 370),
        (170, 279, 251, 449),
        (170, 280, 250, 450),
        (171, 200, 330, 370),
        (171, 279, 251, 449),
        (171, 280, 250, 450),
    ] {
        let tech = TECH.replace(
            "END Li",
            &format!("SPACING 0.28 RANGE 0.{width} 0.{width} ; END Li"),
        );
        let design = format!(
            "{HEADER}TRACKS Y 20 DO 9 STEP 400 LAYER Li ;
             TRACKS X {start} DO 6 STEP {step} LAYER M1 ;
             TRACKS Y 340 DO 5 STEP 680 LAYER M2 ;
             PINS 2 ;
             - a + NET n + LAYER Li ( -89 -87 ) ( 85 87 ) + FIXED ( 700 1020 ) N ;
             - b + NET n + LAYER Li ( -85 -87 ) ( 89 87 ) + FIXED ( {} 1020 ) N ;
             END PINS
             BLOCKAGES 2 ;
             - LAYER Li RECT ( 0 400 ) ( 3000 650 ) ;
             - LAYER Li RECT ( 0 1390 ) ( 3000 1650 ) ;
             END BLOCKAGES
             NETS 1 ; - n ( PIN a ) ( PIN b ) ; END NETS END DESIGN",
            700 + 85 + gap + 85
        );
        let inputs = derive_from(&design, &tech).unwrap();
        for pin in ["PIN a", "PIN b"] {
            let access = &terminal(&inputs, "n", pin).access;
            assert!(!access.is_empty());
            assert!(access
                .iter()
                .all(|a| matches!(a.kind, AccessKind::Offset { .. })));
        }
        // Re-read the written DEF. Its `Li` wiring beside the pins is the two
        // pads, and whatever closes the notch from x=785. The net may also
        // cross on a track above.
        let reread = derive_from(&route_def(&design, &tech), &tech).unwrap();
        let wiring: Vec<_> = reread
            .obstacles
            .iter()
            .filter(|o| o.source == Source::Wiring && o.layer == "Li")
            .map(|o| o.rect)
            .filter(|r| r[1] < 2 * 1107 && r[3] > 2 * 933)
            .collect();
        let (left, right) = (2 * 785, 2 * (785 + gap));
        for pad in [[2 * 615, left], [right, right + 2 * 170]] {
            assert!(wiring.iter().any(|r| [r[0], r[2]] == pad), "{wiring:?}");
        }
        let closed = wiring.iter().any(|r| r[0] <= left && r[2] >= right);
        assert_eq!(
            closed,
            width == 170 && gap < 280,
            "width {width}, gap {gap}: {wiring:?}"
        );
    }
}

#[test]
fn a_notch_fill_never_touches_another_net_on_a_layer_with_only_ranges() {
    // The pins are 150 apart where 280 is required. Neither the 150-wide
    // fill, the 360-wide metal it joins nor the 200-wide stripe is in a
    // range, so no spacing applies between them. Contact is still a short.
    let tech = TECH.replacen(
        "WIDTH 0.17 ; SPACING 0.17 ;",
        "WIDTH 0.17 ; SPACING 0.10 RANGE 0.17 0.18 ; SPACING 0.28 RANGE 0.30 0.32 ;",
        1,
    );
    assert_ne!(tech, TECH);
    for (y, drawn) in [(1204, false), (1205, false), (1206, true)] {
        let design = format!(
            "{HEADER}TRACKS Y 20 DO 9 STEP 400 LAYER Li ;
             TRACKS X 140 DO 7 STEP 440 LAYER M1 ;
             TRACKS Y 340 DO 5 STEP 680 LAYER M2 ;
             PINS 2 ;
             - a + NET n + LAYER Li ( -150 -180 ) ( 150 180 ) + FIXED ( 635 1020 ) N ;
             - b + NET n + LAYER Li ( -85 -85 ) ( 85 85 ) + FIXED ( 1020 1020 ) N ;
             END PINS
             BLOCKAGES 2 ;
             - LAYER Li RECT ( 0 400 ) ( 3000 650 ) ;
             - LAYER Li RECT ( 0 1390 ) ( 3000 1650 ) ;
             END BLOCKAGES
             SPECIALNETS 1 ;
             - vdd + USE POWER + ROUTED Li 200 ( 800 {y} ) ( 830 {y} ) ;
             END SPECIALNETS
             NETS 1 ; - n ( PIN a ) ( PIN b ) ; END NETS END DESIGN"
        );
        // The fill tops out at y=1105 and the stripe starts at y - 100.
        let fill = "RECT ( 0 0 150 170 )";
        match flow::route(
            &def::parse(&design).unwrap(),
            &library(&tech),
            &flow::Options::default(),
        ) {
            Ok(out) => {
                let text = def::write(&out.design).unwrap();
                assert_eq!(text.contains(fill), drawn, "stripe at {y}: {text}");
                let part = def_geometry(&tech, None, &out.design);
                assert_eq!(
                    part.status(),
                    check::Status::Pass,
                    "stripe at {y}: {:?}",
                    part.findings
                );
            }
            Err(flow::Error::Unrouted { .. }) => assert!(!drawn, "stripe at {y} is refused"),
            Err(error) => panic!("stripe at {y}: {error}"),
        }
    }
}

/// How a pad or a pin is cut into rectangles does not change its metal, so
/// it must not change the join.
#[test]
fn a_split_pad_or_pin_is_joined_like_a_single_rectangle() {
    let tech = corner_tech();
    let whole = corner_contact("+ LAYER M1 ( 200 240 ) ( 360 390 )");
    let expected = route_def(&whole, &tech);
    let layer = "LAYER M1 ; RECT ( -0.085 -0.085 ) ( 0.085 0.085 ) ;";
    let split = tech.replace(
        layer,
        "LAYER M1 ; RECT ( -0.085 -0.085 ) ( 0.085 0.074 ) ;
         RECT ( -0.085 0.074 ) ( 0.085 0.085 ) ;",
    );
    assert_ne!(split, tech);
    assert_eq!(route_def(&whole, &split), expected);
    let split_pin =
        corner_contact("+ LAYER M1 ( 200 240 ) ( 360 251 ) + LAYER M1 ( 200 251 ) ( 360 390 )");
    // The split pin takes the same full-width landing.
    let landing = "NEW M1 ( 140 170 0 ) RECT ( -70 -70 200 210 )";
    assert!(expected.contains(landing), "{expected}");
    let routed = route_def(&split_pin, &tech);
    assert!(routed.contains(landing), "{routed}");
}

/// A 141 DBU wire is 70.5 DBU either side of its centre. The landing still
/// has to fall on whole database units for DEF to hold it.
#[test]
fn an_odd_width_landing_is_written_in_whole_database_units() {
    let tech = corner_tech().replace("WIDTH 0.14 ;", "WIDTH 0.141 ;");
    let design = corner_contact("+ LAYER M1 ( 200 240 ) ( 360 390 )");
    route_def(&design, &tech);
}

/// A pad reaches beyond its track stop. Keep its checked rectangle, but
/// give an extractor a path endpoint on the pin even when no via is taken.
#[test]
fn a_pad_contact_writes_a_flush_path_to_the_pin_within_its_metal() {
    let design = format!(
        "{HEADER}{TRACKS}PINS 1 ; - p + NET n + LAYER M1 ( 100 240 ) ( 180 270 )
         + PLACED ( 0 0 ) N ; END PINS NETS 1 ; - n ( PIN p ) ; END NETS END DESIGN"
    );
    let inputs = from_def(&design);
    let candidate = terminal(&inputs, "n", "PIN p")
        .access
        .iter()
        .position(|a| a.kind == AccessKind::Via && a.node == node(1, 140, 170))
        .unwrap();
    let access = Move::Access(AccessId {
        net: 0,
        terminal: 0,
        candidate,
    });
    let nets = flow::wiring(&inputs, &[vec![access]]).unwrap();
    let points: Vec<_> = nets[0]
        .iter()
        .flat_map(|r| &r.segments)
        .map(|s| &s.points)
        .collect();
    assert_eq!(points.len(), 2);
    assert_eq!(
        points[0]
            .iter()
            .map(|p| (p.location, p.extension))
            .collect::<Vec<_>>(),
        [((140, 170), Some(0)), ((140, 240), Some(0))]
    );
    assert_eq!(points[1][0].patches, [[-85, -85, 85, 85]]);
}

#[test]
fn cut_center_spacing_applies_to_move_pairs_existing_cuts_and_pin_access() {
    let design = format!(
        "{HEADER}{TRACKS}SPECIALNETS 1 ;
        - power + ROUTED Li 170 ( 140 170 ) V1_VIA ; END SPECIALNETS
        PINS 1 ; - p + NET n + LAYER Li ( 695 165 ) ( 705 175 ) + PLACED ( 0 0 ) N ; END PINS
        NETS 1 ; - n ( PIN p ) ; END NETS END DESIGN"
    );
    for (spacing, conflict) in [("0.560", false), ("0.561", true)] {
        let tech = TECH.replace(
            "SPACING 0.17 ; ENCLOSURE",
            &format!("SPACING 0.17 ; SPACING {spacing} CENTERTOCENTER ; ENCLOSURE"),
        );
        let inputs = derive_from(&design, &tech).unwrap();
        assert_eq!(
            inputs
                .conflicts
                .contains(&[via(0, 140, 170), via(0, 700, 170)]),
            conflict
        );
        assert_eq!(blocked(&inputs, via(0, 700, 170)), conflict);
        let access = &terminal(&inputs, "n", "PIN p").access;
        assert_eq!(
            access
                .iter()
                .any(|a| a.kind == AccessKind::Via && a.node == node(0, 700, 170)),
            !conflict
        );
    }
}

#[test]
fn a_transformed_cut_obstruction_blocks_the_cut_of_a_via() {
    let tech = TECH.replace("END LIBRARY",
        "MACRO CutBlock SIZE 0.4 BY 0.4 ; OBS LAYER V1 ; RECT 0.21 0.12 0.23 0.14 ; END END CutBlock END LIBRARY");
    let design = format!(
        "{HEADER}{TRACKS}COMPONENTS 1 ;
        - c CutBlock + FIXED ( 0 0 ) W ; END COMPONENTS END DESIGN"
    );
    let inputs = derive_from(&design, &tech).unwrap();
    assert_eq!(inputs.obstacles.len(), 1);
    let o = &inputs.obstacles[0];
    assert_eq!(
        (&*o.layer, o.rect, o.source),
        ("V1", r(260, 210, 280, 230), Source::Observation)
    );
    assert!(blocked(&inputs, via(0, 140, 170)));
    assert!(!blocked(&inputs, via(0, 700, 170)));
}

#[test]
fn invalid_vias_are_excluded_but_their_placed_metal_and_transition_survive() {
    let design = format!("{HEADER}{TRACKS}VIAS 1 ;
        - nocut + RECT Li ( -90 -90 ) ( 90 90 ) + RECT M1 ( -90 -90 ) ( 90 90 ) ; END VIAS
        SPECIALNETS 1 ; - supply + ROUTED Li 170 ( 140 170 ) V1_VIA ( 140 850 ) ; END SPECIALNETS END DESIGN");
    let tech = TECH.replace(
        "LAYER Li ; RECT ( -0.085 -0.085 ) ( 0.085 0.085 )",
        "LAYER Li ; RECT ( -0.069 -0.069 ) ( 0.069 0.069 )",
    );
    let inputs = derive_from(&design, &tech).unwrap();
    assert_eq!(
        findings(&inputs, Status::Illegal, "via_without_cut"),
        ["nocut"]
    );
    assert_eq!(
        findings(&inputs, Status::Illegal, "via_enclosure"),
        ["V1_VIA"]
    );
    assert!(inputs
        .vias
        .iter()
        .all(|v| v.name != "nocut" && v.name != "V1_VIA"));
    let metal: Vec<_> = inputs
        .obstacles
        .iter()
        .map(|o| (o.layer.as_str(), o.rect))
        .collect();
    assert_eq!(
        metal,
        [
            ("Li", r(71, 101, 209, 239)),
            ("V1", r(100, 130, 180, 210)),
            ("M1", r(55, 85, 225, 255)),
            ("M1", r(55, 170, 225, 850))
        ]
    );
    assert!(blocked(&inputs, wire(1, 140, 510, 140, 850)));
}

#[test]
fn wildcard_access_uses_the_same_owners_and_explicit_pin_precedence() {
    let design = format!(
        "{HEADER}{TRACKS}COMPONENTS 2 ;
        - c Cell + PLACED ( 0 0 ) N ; - d Cell + PLACED ( 1120 1020 ) N ; END COMPONENTS
        NETS 2 ; - n ( c A ) ; - other ( d A ) ; END NETS END DESIGN"
    );
    let explicit = from_def(&design);
    assert!(explicit.findings.is_empty());
    assert_eq!(
        from_def(&design.replace("n ( c A )", "n ( * A )")),
        explicit
    );
}

#[test]
fn omitted_minimum_cut_and_other_geometric_restrictions_are_reported() {
    let tech = TECH.replace("END Li", "MINIMUMCUT 2 WIDTH 0.1 ; AREA 0.1 ; END Li");
    let inputs = derive_from(&format!("{HEADER}{TRACKS}END DESIGN"), &tech).unwrap();
    assert_eq!(
        findings(&inputs, Status::Unverified, "routing_rule_unmodelled"),
        ["MINIMUMCUT on routing layers"]
    );
}

#[test]
fn track_extents_counts_and_early_layer_diagnostics_are_bounded() {
    let cases = [
        format!(
            "{HEADER}TRACKS Y -9223372036854775808 DO 1 STEP 1 LAYER Li ;
                         TRACKS Y 9223372036854775807 DO 1 STEP 1 LAYER Li ; END DESIGN"
        ),
        format!("{HEADER}TRACKS Y 0 DO 1000000000 STEP 1 LAYER Li ; END DESIGN"),
        HEADER.replace("3080 3400", "3080 1000000000000") + "END DESIGN",
    ];
    for design in cases {
        assert!(matches!(
            derive_from(&design, TECH),
            Err(Error::Grid { .. } | Error::Kernel(_))
        ));
    }
    let extra: String = (0..101).map(|i| format!(
        "LAYER X{i} TYPE ROUTING ; DIRECTION DIAG45 ; PITCH 1 ; WIDTH 0.1 ; SPACING 0.1 ; END X{i}\n")).collect();
    let tech = TECH.replace("END LIBRARY", &(extra + "END LIBRARY"));
    let inputs = derive_from(&format!("{HEADER}{TRACKS}END DESIGN"), &tech).unwrap();
    assert_eq!(inputs.findings.len(), 100);
    assert_eq!(inputs.dropped_findings, 1);
    assert!(inputs
        .findings
        .iter()
        .all(|f| f.code == "layer_direction_unsupported"));
}

#[test]
fn access_shapes_conflict_across_distinct_nodes_at_the_spacing_boundary() {
    // Each net's thin pins sit on the outside edge of its track. The pins
    // clear the adjacent track, but the drawn access wires can be too close.
    for (pitch, legal) in [(19, false), (20, true)] {
        let y = 100 + pitch;
        let design = format!(
            "{HEADER}
            TRACKS X 1100 DO 1 STEP 1000 LAYER V ;
            TRACKS Y 100 DO 2 STEP {pitch} LAYER H ;
            PINS 4 ;
            - l + NET a + LAYER H ( -5 -6 ) ( 5 -4 ) + PLACED ( 955 100 ) N ;
            - r + NET a + LAYER H ( -5 -6 ) ( 5 -4 ) + PLACED ( 1245 100 ) N ;
            - s + NET b + LAYER H ( -5 4 ) ( 5 6 ) + PLACED ( 955 {y} ) N ;
            - t + NET b + LAYER H ( -5 4 ) ( 5 6 ) + PLACED ( 1245 {y} ) N ;
            END PINS
            NETS 2 ; - a ( PIN l ) ( PIN r ) ; - b ( PIN s ) ( PIN t ) ; END NETS END DESIGN"
        );
        let inputs = derive_from(&design, SPARSE).unwrap();
        assert!(inputs.findings.is_empty());
        let routing = inputs.route(&Options::default()).unwrap();
        assert_eq!(routing.success, legal);
        assert_eq!(routing.wirelength, 560);
        if !legal {
            assert!(routing.findings.iter().any(|f| matches!(
                f,
                ariadne_pnr::route::detailed::Finding::Conflict {
                    nets: [0, 1],
                    moves: [Move::Access(_), Move::Access(_)]
                }
            )));
        }
        if !legal {
            // Give each upper pin another shape in the same port on a distant
            // track. The negotiation can select those two stubs instead.
            let alternative = design.replace("Y 100 DO 2", "Y 100 DO 6").replace(
                "( -5 4 ) ( 5 6 )",
                "( -5 4 ) ( 5 6 ) + LAYER H ( -5 80 ) ( 5 82 )",
            );
            let inputs = derive_from(&alternative, SPARSE).unwrap();
            let routed = inputs.route(&Options::default()).unwrap();
            assert!(routed.success, "{:?}", routed.findings);
            assert!(routed.routes[1].iter().all(|m| matches!(m,
                Move::Access(id) if inputs.access(*id).unwrap().node.y == 195
            )));
        }
        // With a second stop, a regular track move also occupies the metal
        // alongside the upper net's access wire. The two share no node.
        let longer = design.replace("X 1100 DO 1", "X 100 DO 2");
        let inputs = derive_from(&longer, SPARSE).unwrap();
        let b = &inputs.nets[1].terminals[0].access;
        let candidate = b.iter().position(|a| a.node == node(0, 1100, y)).unwrap();
        let stub = Move::Access(ariadne_pnr::route::detailed::AccessId {
            net: 1,
            terminal: 0,
            candidate,
        });
        assert_eq!(
            inputs
                .conflicts
                .contains(&[wire(0, 100, 100, 1100, 100), stub]),
            !legal
        );
    }
}

#[test]
fn a_boxed_via_pad_is_only_an_existing_obstacle() {
    // The pin and the origin sit in the pad's bounding box, but the
    // diagonal edge removes the upper right corner of the drawn metal.
    let tech = SPARSE.replace(
        "RECT ( -0.030 -0.030 ) ( 0.030 0.030 )",
        "POLYGON ( -0.030 -0.030 ) ( 0.030 -0.030 ) ( -0.030 0.030 )",
    );
    let design = format!(
        "{HEADER}
        TRACKS X 100 DO 2 STEP 1000 LAYER V ; TRACKS Y 100 DO 2 STEP 1000 LAYER H ;
        SPECIALNETS 1 ; - supply + ROUTED H 10 ( 100 100 ) HV ( 100 1100 ) ; END SPECIALNETS
        END DESIGN"
    );
    let inputs = derive_from(&design, &tech).unwrap();
    assert_eq!(
        findings(&inputs, Status::Unsupported, "shape_unsupported"),
        ["HV"]
    );
    assert!(inputs.vias.is_empty());
    assert!(inputs
        .obstacles
        .iter()
        .any(|o| o.layer == "H" && o.rect == r(70, 70, 130, 130)));
    assert!(blocked(&inputs, wire(1, 100, 100, 100, 1100)));
}

const ONE_CROSSING: &str = "TRACKS X 100 DO 1 STEP 1000 LAYER V ;
    TRACKS Y 100 DO 1 STEP 1000 LAYER H ; ";
const HV_PINS: &str = "PINS 2 ;
    - a + NET n + LAYER H ( -5 -5 ) ( 5 5 ) + FIXED ( 50 100 ) N ;
    - b + NET n + LAYER V ( -5 -5 ) ( 5 5 ) + FIXED ( 100 50 ) N ; END PINS
    NETS 1 ; - n ( PIN a ) ( PIN b ) ; END NETS END DESIGN";
const GENERATOR: &str = "VIARULE G GENERATE
    LAYER V ; ENCLOSURE 0.005 0.005 ; LAYER H ; ENCLOSURE 0.005 0.005 ;
    LAYER C ; RECT ( -0.005 -0.005 ) ( 0.005 0.005 ) ; SPACING 0.02 BY 0.02 ;
    END G";
const GENERATED: &str = "+ VIARULE G + CUTSIZE 10 10 + LAYERS H C V
    + CUTSPACING 10 10 + ENCLOSURE 5 5 5 5";

fn sparse_without_via() -> String {
    SPARSE.split_once("VIA HV DEFAULT").unwrap().0.to_string() + GENERATOR + "\nEND LIBRARY"
}

#[test]
fn a_via_must_connect_both_track_endpoints_through_its_drawn_cuts() {
    let tech = sparse_without_via();
    let fixed = "+ RECT H ( -10 -10 ) ( 10 10 ) + RECT C ( -5 -5 ) ( 5 5 )
                 + RECT V ( -10 -10 ) ( 10 10 )";
    let shifted = "+ RECT H ( 190 190 ) ( 210 210 ) + RECT C ( 195 195 ) ( 205 205 )
                   + RECT V ( 190 190 ) ( 210 210 )";
    // Even an extra island at the nominal origin of each conductor cannot
    // carry current across the gap to the shifted cut.
    let islands = format!("{shifted} + RECT H ( -5 -5 ) ( 5 5 ) + RECT V ( -5 -5 ) ( 5 5 )");
    for (description, legal) in [
        (fixed, true),
        (shifted, false),
        (&islands, false),
        (GENERATED, true),
        (&format!("{GENERATED} + ORIGIN 200 200"), false),
    ] {
        let design =
            format!("{HEADER}{ONE_CROSSING}VIAS 1 ; - v {description} ; END VIAS {HV_PINS}");
        let inputs = derive_from(&design, &tech).unwrap();
        if legal {
            assert!(inputs.findings.is_empty(), "{:?}", inputs.findings);
            let routed = inputs.route(&Options::default()).unwrap();
            assert!(routed.success);
            assert_eq!(routed.vias, 1);
            let part = physical_connectivity(&tech, &design, &["H", "V"], &inputs, &routed.routes);
            assert_eq!(part.status(), check::Status::Pass, "{:?}", part.findings);
        } else {
            assert_eq!(
                findings(&inputs, Status::Unsupported, "via_landing_unsupported"),
                ["v"]
            );
            assert!(inputs.vias.is_empty());
            assert!(inputs.nets.is_empty());
            assert_eq!(
                findings(&inputs, Status::Inaccessible, "pin_inaccessible").len(),
                2
            );
        }
    }
}

#[test]
fn opposite_pad_corners_need_a_drawn_bridge_or_positive_length_contact() {
    // Each 10 DBU cut is enclosed by the pads of its own via. The two
    // definitions share an origin; initially their pads meet only at a point.
    let design = format!("{HEADER}{ONE_CROSSING}VIAS 2 ;
        - ne + RECT H ( 0 0 ) ( 30 30 ) + RECT C ( 10 10 ) ( 20 20 ) + RECT V ( 0 0 ) ( 30 30 ) ;
        - sw + RECT H ( -30 -30 ) ( 0 0 ) + RECT C ( -20 -20 ) ( -10 -10 ) + RECT V ( -30 -30 ) ( 0 0 ) ;
        END VIAS PINS 2 ;
        - a + NET n + LAYER H ( -2 3 ) ( 2 7 ) + FIXED ( 100 100 ) N ;
        - b + NET n + LAYER H ( -2 -7 ) ( 2 -3 ) + FIXED ( 100 100 ) N ; END PINS
        NETS 1 ; - n ( PIN a ) ( PIN b ) ; END NETS END DESIGN");
    // The pins stand 2 DBU off the pads. A wider rule would make that a
    // same-net gap, which fails the run whatever the corners conduct.
    let tech = sparse_without_via().replace("SPACING 0.010 ; END H", "SPACING 0.002 ; END H");
    for (design, vias) in [
        (design.clone(), None),
        (
            design.replace("RECT H ( -30 -30 ) ( 0 0 )", "RECT H ( -30 -30 ) ( 0 1 )"),
            Some(0),
        ),
        (
            design.replace("RECT V ( -30 -30 ) ( 0 0 )", "RECT V ( -30 -30 ) ( 0 1 )"),
            Some(2),
        ),
    ] {
        let inputs = derive_from(&design, &tech).unwrap();
        assert!(inputs.findings.is_empty(), "{:?}", inputs.findings);
        assert_eq!(inputs.nets[0].terminals.len(), 2);
        let routed = inputs.route(&Options::default()).unwrap();
        assert_eq!(routed.success, vias.is_some());
        if let Some(n) = vias {
            assert_eq!(routed.vias, n);
        }
        let drawn = physical_connectivity(&tech, &design, &["H", "V"], &inputs, &routed.routes);
        if vias.is_some() {
            assert_eq!(drawn.status(), check::Status::Pass, "{:?}", drawn.findings);
        } else {
            assert!(drawn.findings.iter().any(|f| f.code == "net_open"));
            // Force both patches into the DEF: they still only touch at (100,100).
            let patches = vec![(0..2)
                .map(|terminal| {
                    Move::Access(ariadne_pnr::route::detailed::AccessId {
                        net: 0,
                        terminal,
                        candidate: 0,
                    })
                })
                .collect()];
            assert!(
                physical_connectivity(&tech, &design, &["H", "V"], &inputs, &patches)
                    .findings
                    .iter()
                    .any(|f| f.code == "net_open")
            );
        }
    }
    // After a second terminal attaches to the NE patch, a new branch
    // starting at that tree still cannot leave through the opposite corner.
    let tree = design
        .replace("PINS 2 ;", "PINS 3 ;")
        .replace(
            "END PINS",
            "- c + NET n + LAYER H ( -1 3 ) ( 1 6 ) + FIXED ( 100 100 ) N ; END PINS",
        )
        .replace("( PIN a ) ( PIN b )", "( PIN a ) ( PIN c ) ( PIN b )");
    let inputs = derive_from(&tree, &tech).unwrap();
    let routed = inputs.route(&Options::default()).unwrap();
    assert!(!routed.success);
    assert_eq!(routed.routes[0].len(), 2);
    assert!(routed.findings.iter().any(|f| matches!(
        f,
        ariadne_pnr::route::detailed::Finding::Inaccessible {
            net: 0,
            terminal: 2
        }
    )));
}

#[test]
fn signal_terminals_and_ownership_span_both_def_net_sections() {
    let regular = format!("{HEADER}{ONE_CROSSING}{HV_PINS}");
    let split = regular.replace(
        "n ( PIN a ) ( PIN b ) ; END NETS",
        "n ( PIN a ) ; END NETS SPECIALNETS 1 ; - n ( PIN b ) ( PIN a ) ; END SPECIALNETS",
    );
    let reference = derive_from(&regular, SPARSE).unwrap();
    let inputs = derive_from(&split, SPARSE).unwrap();
    assert_eq!(inputs, reference); // duplicate PIN a occurs in both sections
    let routes = inputs.route(&Options::default()).unwrap();
    assert!(routes.success);
    let drawn = physical_connectivity(SPARSE, &split, &["H", "V"], &inputs, &routes.routes);
    assert_eq!(drawn.status(), check::Status::Pass, "{:?}", drawn.findings);
    let tech = SPARSE.replace("END LIBRARY",
        "MACRO One SIZE 0.1 BY 0.1 ; PIN b PORT LAYER V ; RECT -0.005 -0.005 0.005 0.005 ; END END b END One END LIBRARY");
    let component = split
        .replace(
            "PINS 2 ;",
            "COMPONENTS 1 ; - c One + FIXED ( 100 50 ) N ; END COMPONENTS PINS 2 ;",
        )
        .replace(
            "n ( PIN b ) ( PIN a )",
            "n ( * b ) ( PIN a ) + ROUTED V 10 ( 100 45 ) ( 100 55 )",
        );
    let inputs = derive_from(&component, &tech).unwrap();
    assert_eq!(inputs.nets[0].terminals[1].label, "c/b");
    assert!(inputs
        .obstacles
        .iter()
        .all(|o| o.net.as_deref() == Some("n")));
    assert!(inputs.route(&Options::default()).unwrap().success);
}

#[test]
fn nonpositive_routing_width_is_rejected_before_any_attachment() {
    let design = format!("{HEADER}{ONE_CROSSING}{HV_PINS}");
    for width in ["0", "-0.001"] {
        let tech = SPARSE.replacen("WIDTH 0.010", &format!("WIDTH {width}"), 1);
        assert_eq!(
            derive_from(&design, &tech),
            Err(Error::Grid {
                layer: "H".into(),
                reason: "routing WIDTH must be positive",
            })
        );
    }
}

#[test]
fn a_placed_via_reports_a_wire_entering_from_an_unrelated_conductor() {
    let tech = sparse_three_metal();
    let library = lef::parse(&tech).unwrap();
    for (entry, continuation) in [("H", "V"), ("V", "H"), ("H2", "H2")] {
        let design = format!("{HEADER}{ONE_CROSSING}{HV_PINS}").replace(
            "( PIN b ) ;",
            &format!("( PIN b ) + ROUTED {entry} ( 1200 1200 ) HV ( 1200 1300 ) ;"),
        );
        let inputs = derive(&def::validate(&design, &library).unwrap(), &library).unwrap();
        let mismatches = findings(&inputs, Status::Unverified, "via_layer_mismatch");
        if entry == "H2" {
            assert_eq!(mismatches, ["n"]);
            let message = &inputs
                .findings
                .iter()
                .find(|f| f.code == "via_layer_mismatch")
                .unwrap()
                .message;
            assert!(message.contains("HV") && message.contains("H2"));
        } else {
            assert!(mismatches.is_empty());
        }
        assert!(inputs
            .obstacles
            .iter()
            .any(|o| o.layer == "C" && o.rect == r(1195, 1195, 1205, 1205)));
        assert!(inputs
            .obstacles
            .iter()
            .any(|o| o.layer == continuation && o.rect == r(1195, 1195, 1205, 1305)));
    }
}

#[test]
fn an_undrawn_cut_array_keeps_the_layer_of_the_following_stripe() {
    let tech = sparse_without_via();
    for pattern in ["", " + PATTERN 2_F_1_D", " + ROWCOL 4097 1"] {
        let design = format!("{HEADER}
            TRACKS X 100 DO 2 STEP 1000 LAYER V ; TRACKS Y 100 DO 3 STEP 1000 LAYER H ;
            VIAS 1 ; - v {GENERATED}{pattern} ; END VIAS
            SPECIALNETS 1 ; - supply + ROUTED H 10 ( 100 100 ) v ( 100 1100 ) ; END SPECIALNETS END DESIGN");
        let inputs = derive_from(&design, &tech).unwrap();
        assert_eq!(inputs.vias.is_empty(), !pattern.is_empty());
        assert_eq!(
            findings(&inputs, Status::Unsupported, "via_array_unsupported").len(),
            usize::from(!pattern.is_empty())
        );
        assert!(inputs
            .obstacles
            .iter()
            .any(|o| o.layer == "V" && o.rect == r(95, 100, 105, 1100)));
        assert!(blocked(&inputs, wire(1, 100, 100, 100, 1100)));
    }
}

#[test]
fn missing_macro_size_only_prevents_placement_for_size_dependent_anchors() {
    let tech = SPARSE.replace(
        "END LIBRARY",
        "MACRO Guard OBS LAYER C ;
        RECT 0.095 0.085 0.105 0.115 ; END END Guard END LIBRARY",
    );
    for (orientation, expected) in [
        ("N", Some(r(95, 85, 105, 115))),
        ("FW", Some(r(85, 95, 115, 105))),
        ("FS", None),
    ] {
        let design = format!(
            "{HEADER}{ONE_CROSSING}COMPONENTS 1 ; - inst Guard + FIXED ( 0 0 ) {orientation} ;
                             END COMPONENTS END DESIGN"
        );
        let inputs = derive_from(&design, &tech).unwrap();
        if let Some(expected) = expected {
            assert!(inputs.findings.is_empty());
            assert_eq!(inputs.obstacles[0].rect, expected);
            assert!(blocked(&inputs, via(0, 100, 100)));
        } else {
            assert_eq!(
                findings(&inputs, Status::Unverified, "macro_geometry_unplaced"),
                ["inst"]
            );
        }
    }
}

#[test]
fn generated_enclosure_accounts_for_the_named_rule_and_pad_offsets() {
    let tech = sparse_without_via().replace(
        "LAYER H ; ENCLOSURE 0.005 0.005",
        "LAYER H ; ENCLOSURE 0.020 0.020",
    );
    for (enclosure, offset, legal) in [
        ("5 5", "", false),
        ("20 20", "", true),
        ("20 20", "+ OFFSET 1 0 0 0", false),
    ] {
        let generated =
            GENERATED.replace("ENCLOSURE 5 5 5 5", &format!("ENCLOSURE {enclosure} 5 5"));
        let design = format!(
            "{HEADER}{ONE_CROSSING}VIAS 1 ; - v {generated} {offset} ; END VIAS END DESIGN"
        );
        let inputs = derive_from(&design, &tech).unwrap();
        assert_eq!(inputs.vias.len(), usize::from(legal));
        assert_eq!(
            findings(&inputs, Status::Illegal, "via_generator_mismatch").len(),
            usize::from(!legal)
        );
    }
}

#[test]
fn generator_width_and_array_spacing_apply_at_their_dbu_boundaries() {
    let tech = sparse_without_via().replace(
        "LAYER V ; ENCLOSURE 0.005 0.005 ;",
        "LAYER V ; ENCLOSURE 0.005 0.005 ; WIDTH 0.010 TO 0.020 ;",
    );
    let design = format!(
        "{HEADER}{ONE_CROSSING}VIAS 1 ; - v {GENERATED} + ROWCOL 1 2 ; END VIAS END DESIGN"
    );
    assert!(derive_from(&design, &tech).unwrap().findings.is_empty());
    for (design, tech) in [
        (
            design.replace("CUTSPACING 10 10", "CUTSPACING 9 10"),
            tech.clone(),
        ),
        (
            design.clone(),
            tech.replace("WIDTH 0.010 TO", "WIDTH 0.011 TO"),
        ),
        (
            design.replace("CUTSIZE 10 10", "CUTSIZE 11 10"),
            tech.clone(),
        ),
    ] {
        let inputs = derive_from(&design, &tech).unwrap();
        assert!(inputs.vias.is_empty());
        assert_eq!(
            findings(&inputs, Status::Illegal, "via_generator_mismatch"),
            ["v"]
        );
    }
    let unknown = derive_from(&design.replace("VIARULE G", "VIARULE absent"), &tech).unwrap();
    assert_eq!(
        findings(&unknown, Status::Unverified, "via_rule_unverified"),
        ["v"]
    );
}

#[test]
fn enclosure_is_measured_against_the_union_of_drawn_pad_rectangles() {
    // The lower slab is 60 DBU wide, the upper slab only 20 DBU.
    // Together they enclose the cut by exactly 5 DBU on its tight sides.
    let tech = SPARSE.replace(
        "RECT ( -0.030 -0.030 ) ( 0.030 0.030 )",
        "POLYGON ( -0.030 -0.020 ) ( 0.030 -0.020 ) ( 0.030 0 ) ( 0.010 0 )
                 ( 0.010 0.020 ) ( -0.010 0.020 ) ( -0.010 0 ) ( -0.030 0 )",
    );
    let design = format!("{HEADER}{ONE_CROSSING}{HV_PINS}");
    let inputs = derive_from(&design, &tech).unwrap();
    assert!(inputs.findings.is_empty(), "{:?}", inputs.findings);
    assert_eq!(inputs.vias.len(), 1);
    let routed = inputs.route(&Options::default()).unwrap();
    assert!(routed.success);
    let physical = physical_connectivity(&tech, &design, &["H", "V"], &inputs, &routed.routes);
    assert_eq!(
        physical.status(),
        check::Status::Pass,
        "{:?}",
        physical.findings
    );
    let gap = tech
        .replace("( 0.010 0 )", "( 0.009 0 )")
        .replace("( 0.010 0.020 )", "( 0.009 0.020 )");
    let inputs = derive_from(&design, &gap).unwrap();
    assert!(inputs.vias.is_empty());
    assert_eq!(findings(&inputs, Status::Illegal, "via_enclosure"), ["HV"]);
}

#[test]
fn a_blocked_first_cut_leaves_the_next_interior_crossing_available() {
    let design = format!(
        "{HEADER}TRACKS X 100 DO 3 STEP 1000 LAYER V ;
        TRACKS Y 100 DO 1 STEP 1000 LAYER H ;
        BLOCKAGES 1 ; - LAYER C RECT ( 95 95 ) ( 105 105 ) ; END BLOCKAGES
        PINS 2 ; - a + NET n + LAYER H ( 75 95 ) ( 2125 105 ) + FIXED ( 0 0 ) N ;
        - b + NET n + LAYER V ( -5 -5 ) ( 5 5 ) + FIXED ( 1100 100 ) N ; END PINS
        NETS 1 ; - n ( PIN a ) ( PIN b ) ; END NETS END DESIGN"
    );
    let inputs = derive_from(&design, SPARSE).unwrap();
    assert!(inputs.findings.is_empty(), "{:?}", inputs.findings);
    let candidates = &inputs.nets[0].terminals[0].access;
    assert_eq!(
        candidates.iter().map(|a| a.node).collect::<Vec<_>>(),
        [node(0, 1100, 100), node(0, 2100, 100)]
    );
    let routed = inputs.route(&Options::default()).unwrap();
    assert!(routed.success);
    let drawn = physical_connectivity(SPARSE, &design, &["H", "V"], &inputs, &routed.routes);
    assert_eq!(drawn.status(), check::Status::Pass, "{:?}", drawn.findings);
}

#[test]
fn a_die_with_a_notch_reports_the_grid_approximation() {
    let design = format!("{HEADER}END DESIGN");
    for (outline, rectangular) in [
        ("( 0 0 ) ( 2000 0 ) ( 2000 2000 ) ( 0 2000 )", true),
        ("( 0 0 ) ( 2000 0 ) ( 2000 2000 ) ( 1700 2000 ) ( 1700 400 ) ( 300 400 ) ( 300 2000 ) ( 0 2000 )", false)
    ] {
        let with_outline = design.replace("( 0 0 ) ( 3080 3400 )", outline);
        let inputs = derive_from(&with_outline, SPARSE).unwrap();
        assert_eq!(findings(&inputs, Status::Unverified, "die_outline_unverified").len(), usize::from(!rectangular));
    }
}

#[test]
fn polygon_decomposition_refuses_excessive_work_before_drawing_slabs() {
    // A staircase of n steps makes 2n+2 edges and n+1 distinct Y coordinates.
    let staircase = |n| {
        let mut points = "( 0 0 ) ".to_owned();
        for y in 0..n {
            points += &format!("( {} {y} ) ( {} {} ) ", n - y, n - y, y + 1);
        }
        points + &format!("( 0 {n} )")
    };
    let design = |n| {
        format!(
            "{HEADER}{ONE_CROSSING}BLOCKAGES 1 ; - LAYER H POLYGON {} ; END BLOCKAGES END DESIGN",
            staircase(n)
        )
    };
    assert_eq!(
        derive_from(&design(1500), SPARSE),
        Err(Error::WorkLimit("polygon decomposition"))
    );
    let inputs = derive_from(&design(3), SPARSE).unwrap();
    assert_eq!(inputs.obstacles.len(), 3);
}

#[test]
fn a_cut_polygon_keeps_its_center_for_existing_and_candidate_vias() {
    let tech = SPARSE
        .replace(
            "SPACING 0.010 ; ENCLOSURE",
            "SPACING 0.010 ; SPACING 0.045 CENTERTOCENTER ; ENCLOSURE",
        )
        .replace(
            "RECT ( -0.030 -0.030 ) ( 0.030 0.030 )",
            "RECT ( -0.010 -0.010 ) ( 0.010 0.010 )",
        );
    let technology = library(&tech);
    for cut in [
        "RECT C ( -5 -100 ) ( 5 100 )",
        "POLYGON C ( -5 -100 ) ( 5 -100 ) ( 5 0 ) ( 5 100 ) ( -5 100 ) ( -5 0 )",
    ] {
        for (step, illegal) in [(40, true), (45, false)] {
            let x = 100 + step;
            let design = format!(
                "{HEADER}
                TRACKS X 100 DO 2 STEP {step} LAYER V ;
                TRACKS Y 200 DO 1 STEP 100 LAYER H ;
                VIAS 1 ; - tall + RECT H ( -10 -105 ) ( 10 105 )
                    + {cut} + RECT V ( -10 -105 ) ( 10 105 ) ; END VIAS
                BLOCKAGES 1 ; - LAYER C RECT ( {x} 280 ) ( {} 285 ) ; END BLOCKAGES
                SPECIALNETS 1 ; - pwr + USE POWER + ROUTED H 10 ( 100 200 ) tall ; END SPECIALNETS
                PINS 2 ;
                - a + NET n + LAYER H ( -5 -5 ) ( 5 5 ) + FIXED ( {x} 200 ) N ;
                - b + NET n + LAYER V ( -5 -5 ) ( 5 5 ) + FIXED ( {x} 150 ) N ; END PINS
                NETS 1 ; - n ( PIN a ) ( PIN b ) ; END NETS END DESIGN",
                x + 1
            );
            let parsed = def::validate(&design, &technology).unwrap();
            let inputs = derive(&parsed, &technology).unwrap();
            let small = via(1, x, 200);
            assert_eq!(
                inputs.conflicts.contains(&[via(0, 100, 200), small]),
                illegal
            );
            assert_eq!(blocked(&inputs, small), illegal, "{cut} at {step} DBU");
            if illegal {
                assert!(inputs.nets.is_empty());
                assert_eq!(
                    findings(&inputs, Status::Inaccessible, "pin_inaccessible"),
                    ["PIN a", "PIN b"]
                );
            } else {
                assert!(inputs.findings.is_empty(), "{:?}", inputs.findings);
                let routed = inputs.route(&Options::default()).unwrap();
                assert!(routed.success && routed.routes[0].contains(&small));
                let drawn =
                    physical_connectivity(&tech, &design, &["H", "V"], &inputs, &routed.routes);
                assert_eq!(drawn.status(), check::Status::Pass, "{:?}", drawn.findings);
            }
        }
    }
}

#[test]
fn a_supply_in_either_net_section_only_contributes_obstacles() {
    let reference = format!(
        "{HEADER}{ONE_CROSSING}
        PINS 4 ;
        - a + NET n + LAYER H ( -5 -5 ) ( 5 5 ) + FIXED ( 50 100 ) N ;
        - b + NET n + LAYER V ( -5 -5 ) ( 5 5 ) + FIXED ( 100 50 ) N ;
        - pa + NET pwr + LAYER H ( -5 -5 ) ( 5 5 ) + FIXED ( 150 100 ) N ;
        - pb + NET pwr + LAYER V ( -5 -5 ) ( 5 5 ) + FIXED ( 100 150 ) N ; END PINS
        NETS 1 ; - n ( PIN a ) ( PIN b ) ; END NETS
        SPECIALNETS 1 ; - pwr ( PIN pa ) ( PIN pb ) + USE POWER
            + ROUTED H 10 ( 200 200 ) ( 300 200 ) ; END SPECIALNETS END DESIGN"
    );
    let expected = derive_from(&reference, SPARSE).unwrap();
    assert!(expected
        .obstacles
        .iter()
        .any(|o| o.source == Source::Wiring));
    for (regular, special) in [
        ("", "+ USE POWER"),
        ("+ USE GROUND", ""),
        ("+ USE POWER", "+ USE POWER"),
    ] {
        let design = reference
            .replace(
                "NETS 1 ; - n ( PIN a ) ( PIN b ) ; END NETS",
                &format!("NETS 2 ; - n ( PIN a ) ( PIN b ) ; - pwr {regular} ; END NETS"),
            )
            .replace(
                "+ USE POWER\n            + ROUTED",
                &format!("{special} + ROUTED"),
            );
        let inputs = derive_from(&design, SPARSE).unwrap();
        assert_eq!(inputs, expected);
        let routed = inputs.route(&Options::default()).unwrap();
        assert!(routed.success);
        assert_eq!(routed.routes.len(), 1);
        let drawn = physical_connectivity(SPARSE, &design, &["H", "V"], &inputs, &routed.routes);
        assert_eq!(drawn.status(), check::Status::Pass, "{:?}", drawn.findings);
    }
}

#[test]
fn the_last_explicit_use_controls_routing_and_existing_metal_ownership() {
    let library = lef::parse(SPARSE).unwrap();
    let pins = HV_PINS.split_once("NETS 1").unwrap().0;
    for (special_first, special_use, regular_use, signal) in [
        (true, "+ USE POWER", "+ USE SIGNAL", true),
        (false, "+ USE POWER", "+ USE SIGNAL", false),
        (false, "+ USE SIGNAL", "+ USE GROUND", true),
        (true, "+ USE SIGNAL", "+ USE GROUND", false),
        (true, "+ USE GROUND", "", false),
        (false, "", "+ USE SIGNAL", true),
    ] {
        let special = format!(
            "SPECIALNETS 1 ; - n ( PIN a ) {special_use}
            + ROUTED H 10 ( 50 100 ) ( 55 100 ) ; END SPECIALNETS"
        );
        let regular = format!("NETS 1 ; - n ( PIN b ) {regular_use} ; END NETS");
        let sections = if special_first {
            format!("{special} {regular}")
        } else {
            format!("{regular} {special}")
        };
        let design = format!("{HEADER}{ONE_CROSSING}{pins}{sections} END DESIGN");
        let inputs = derive(&def::validate(&design, &library).unwrap(), &library).unwrap();
        assert!(inputs.findings.is_empty(), "{:?}", inputs.findings);
        assert_eq!(inputs.nets.len(), usize::from(signal), "{sections}");
        assert_eq!(inputs.obstacles.len(), 3);
        assert!(inputs
            .obstacles
            .iter()
            .all(|o| o.net.as_deref() == signal.then_some("n")));
        if signal {
            assert_eq!(inputs.nets[0].terminals.len(), 2);
            let routed = inputs.route(&Options::default()).unwrap();
            assert!(routed.success);
            assert_eq!((routed.vias, routed.wirelength), (1, 90));
        }
    }
}

#[test]
fn a_stop_on_the_pin_edge_can_land_on_its_pad() {
    let design = format!("{HEADER}{ONE_CROSSING}{HV_PINS}").replace(
        "( -5 -5 ) ( 5 5 ) + FIXED ( 50 100 )",
        "( 0 -5 ) ( 10 5 ) + FIXED ( 100 100 )",
    );
    let inputs = derive_from(&design, SPARSE).unwrap();
    assert!(inputs.findings.is_empty(), "{:?}", inputs.findings);
    let routed = inputs.route(&Options::default()).unwrap();
    assert!(routed.success && routed.routes[0].contains(&via(0, 100, 100)));
    let drawn = physical_connectivity(SPARSE, &design, &["H", "V"], &inputs, &routed.routes);
    assert_eq!(drawn.status(), check::Status::Pass, "{:?}", drawn.findings);
}

#[test]
fn a_split_pad_draws_the_rectangles_from_pin_to_stop() {
    let tech = SPARSE.replace(
        "RECT ( -0.030 -0.030 ) ( 0.030 0.030 )",
        "RECT ( -0.030 -0.030 ) ( 0.030 0.002 ) ; RECT ( -0.030 0.002 ) ( 0.030 0.030 )",
    );
    let design = format!(
        "{HEADER}{ONE_CROSSING}
        PINS 2 ;
        - a + NET n + LAYER H ( 98 110 ) ( 102 111 ) + FIXED ( 0 0 ) N ;
        - b + NET n + LAYER H ( 95 45 ) ( 105 55 ) + FIXED ( 0 0 ) N ; END PINS
        NETS 1 ; - n ( PIN a ) ( PIN b ) ; END NETS END DESIGN"
    );
    let mut inputs = derive_from(&design, &tech).unwrap();
    assert!(inputs.findings.is_empty(), "{:?}", inputs.findings);
    let routed = inputs.route(&Options::default()).unwrap();
    assert!(routed.success);
    assert_eq!(routed.vias, 0);
    assert_eq!(routed.routes[0].len(), 2);
    // The two pieces are one pad, drawn as one rectangle.
    assert_eq!(
        inputs.nets[0].terminals[0].access[0].shapes,
        [r(70, 70, 130, 130)]
    );
    let drawn = physical_connectivity(&tech, &design, &["H", "V"], &inputs, &routed.routes);
    assert_eq!(drawn.status(), check::Status::Pass, "{:?}", drawn.findings);
    inputs.nets[0].terminals[0].access[0].shapes.pop();
    let open = physical_connectivity(&tech, &design, &["H", "V"], &inputs, &routed.routes);
    assert_eq!(open.status(), check::Status::Fail, "{:?}", open.findings);
}

#[test]
fn two_stubs_can_join_at_a_node_with_no_usable_via_or_wire() {
    let design = format!(
        "{HEADER}{ONE_CROSSING}
        BLOCKAGES 1 ; - LAYER C RECT ( 95 95 ) ( 105 105 ) ; END BLOCKAGES
        PINS 2 ;
        - a + NET n + LAYER H ( 45 95 ) ( 55 105 ) + FIXED ( 0 0 ) N ;
        - b + NET n + LAYER H ( 145 95 ) ( 155 105 ) + FIXED ( 0 0 ) N ; END PINS
        NETS 1 ; - n ( PIN a ) ( PIN b ) ; END NETS END DESIGN"
    );
    let inputs = derive_from(&design, SPARSE).unwrap();
    assert!(inputs.findings.is_empty(), "{:?}", inputs.findings);
    assert!(blocked(&inputs, via(0, 100, 100)));
    let routed = inputs.route(&Options::default()).unwrap();
    assert!(routed.success);
    assert_eq!(routed.wirelength, 90);
    assert_eq!(routed.routes[0].len(), 2);
    assert!(routed.routes[0]
        .iter()
        .all(|m| matches!(m, Move::Access(_))));
    let drawn = physical_connectivity(SPARSE, &design, &["H", "V"], &inputs, &routed.routes);
    assert_eq!(drawn.status(), check::Status::Pass, "{:?}", drawn.findings);
}

#[test]
fn drawn_moves_and_pin_access_stay_inside_a_rectangular_die() {
    let header = HEADER.replace("( 3080 3400 )", "( 60 60 )");
    let edge_pins = "PINS 2 ;
        - a + NET n + LAYER H ( 1 3 ) ( 5 5 ) + FIXED ( 0 0 ) N ;
        - b + NET n + LAYER V ( 3 1 ) ( 5 5 ) + FIXED ( 0 0 ) N ; END PINS
        NETS 1 ; - n ( PIN a ) ( PIN b ) ; END NETS END DESIGN";
    for (track, grid) in [
        (
            -1,
            "TRACKS X -1 DO 1 STEP 60 LAYER V ; TRACKS Y -1 DO 1 STEP 60 LAYER H ;",
        ),
        (0, ""),
    ] {
        let design = format!("{header} {grid} {edge_pins}");
        let inputs = derive_from(&design, SPARSE).unwrap();
        assert!(blocked(&inputs, via(0, track, track)));
        assert!(inputs.reserved.is_empty());
        assert!(inputs.nets.is_empty());
        assert_eq!(
            findings(&inputs, Status::Inaccessible, "pin_inaccessible"),
            ["PIN a", "PIN b"]
        );
    }
    let inside = format!(
        "{header}
        TRACKS X 30 DO 1 STEP 60 LAYER V ; TRACKS Y 30 DO 1 STEP 60 LAYER H ;
        PINS 2 ;
        - a + NET n + LAYER H ( 30 28 ) ( 32 32 ) + FIXED ( 0 0 ) N ;
        - b + NET n + LAYER V ( 28 20 ) ( 32 24 ) + FIXED ( 0 0 ) N ; END PINS
        NETS 1 ; - n ( PIN a ) ( PIN b ) ; END NETS END DESIGN"
    );
    let inputs = derive_from(&inside, SPARSE).unwrap();
    assert!(inputs.findings.is_empty(), "{:?}", inputs.findings);
    let routed = inputs.route(&Options::default()).unwrap();
    assert!(routed.success && routed.routes[0].contains(&via(0, 30, 30)));
    let drawn = physical_connectivity(SPARSE, &inside, &["H", "V"], &inputs, &routed.routes);
    assert_eq!(drawn.status(), check::Status::Pass, "{:?}", drawn.findings);

    let wires = format!(
        "{header}
        TRACKS X 10 DO 2 STEP 40 LAYER V ; TRACKS Y 4 DO 2 STEP 1 LAYER H ; END DESIGN"
    );
    let inputs = derive_from(&wires, SPARSE).unwrap();
    assert!(blocked(&inputs, wire(0, 10, 4, 50, 4)));
    assert!(!blocked(&inputs, wire(0, 10, 5, 50, 5)));
}

#[test]
fn one_enclosure_orientation_must_cover_the_entire_cut_on_each_pad() {
    let tech =
        sparse_without_via().replace("ENCLOSURE 0.005 0.005 ; END C", "ENCLOSURE 0.010 0 ; END C");
    let technology = lef::parse(&tech).unwrap();
    for (cut, separate) in [
        ("RECT C ( -5 -20 ) ( 5 20 )", false),
        (
            "POLYGON C ( -5 -20 ) ( 5 -20 ) ( 5 0 ) ( 5 20 ) ( -5 20 ) ( -5 0 )",
            false,
        ),
        // Two different cuts, separated by 10 DBU, can choose different orientations.
        (
            "RECT C ( -5 -20 ) ( 5 -5 ) + RECT C ( -5 5 ) ( 5 20 )",
            true,
        ),
    ] {
        for lower_top in [0, 20] {
            let legal = separate || lower_top == 20;
            // Horizontal overhang ends at lower_top, vertical overhang is missing below.
            // The upper conductor independently encloses the cut in the vertical orientation.
            let design = format!(
                "{HEADER}{ONE_CROSSING}VIAS 1 ; - split
                + RECT H ( -15 -20 ) ( 15 {lower_top} ) + RECT H ( -5 -20 ) ( 5 30 )
                + {cut} + RECT V ( -5 -30 ) ( 5 30 ) ; END VIAS {HV_PINS}"
            );
            let inputs =
                derive(&def::validate(&design, &technology).unwrap(), &technology).unwrap();
            assert_eq!(
                inputs.vias.len(),
                usize::from(legal),
                "{cut}, top {lower_top}"
            );
            assert_eq!(
                findings(&inputs, Status::Illegal, "via_enclosure").len(),
                usize::from(!legal)
            );
            if legal {
                let routed = inputs.route(&Options::default()).unwrap();
                assert!(routed.success && routed.routes[0].contains(&via(0, 100, 100)));
            }
        }
    }
}

#[test]
fn special_only_signal_routes_through_its_declared_terminals() {
    let regular = format!("{HEADER}{ONE_CROSSING}{HV_PINS}");
    let technology = lef::parse(SPARSE).unwrap();
    let expected = derive_from(&regular, SPARSE).unwrap();
    for purpose in ["", "+ USE SIGNAL"] {
        let design = regular.replace("NETS 1", "SPECIALNETS 1").replace(
            "( PIN b ) ; END NETS",
            &format!("( PIN b ) {purpose} ; END SPECIALNETS"),
        );
        let inputs = derive(&def::validate(&design, &technology).unwrap(), &technology).unwrap();
        assert_eq!(inputs, expected);
        let routed = inputs.route(&Options::default()).unwrap();
        assert!(routed.success && routed.routes[0].contains(&via(0, 100, 100)));
        let open = physical_connectivity(SPARSE, &design, &["H", "V"], &inputs, &[Vec::new()]);
        assert!(open.findings.iter().any(|f| f.code == "net_open"));
        let drawn = physical_connectivity(SPARSE, &design, &["H", "V"], &inputs, &routed.routes);
        assert_eq!(drawn.status(), check::Status::Pass, "{:?}", drawn.findings);
    }
}

#[test]
fn via_pad_can_land_away_from_both_track_and_stop() {
    for (center, reaches) in [(125, true), (135, false)] {
        let design = format!("{HEADER}{ONE_CROSSING}{HV_PINS}")
            .replace("( 50 100 )", &format!("( {center} {center} )"));
        let technology = lef::parse(SPARSE).unwrap();
        let inputs = derive(&def::validate(&design, &technology).unwrap(), &technology).unwrap();
        if reaches {
            let a = &terminal(&inputs, "n", "PIN a").access;
            assert_eq!(
                a,
                &[access(0, 100, 100, 0, AccessKind::Via, r(70, 70, 130, 130))]
            );
            let routed = inputs.route(&Options::default()).unwrap();
            assert!(routed.success && routed.routes[0].contains(&via(0, 100, 100)));
            let drawn =
                physical_connectivity(SPARSE, &design, &["H", "V"], &inputs, &routed.routes);
            assert_eq!(drawn.status(), check::Status::Pass, "{:?}", drawn.findings);
        } else {
            // The pin touches the pad at one corner only.
            assert!(inputs.nets.is_empty());
            assert!(findings(&inputs, Status::Inaccessible, "pin_inaccessible").contains(&"PIN a"));
        }
    }
}

#[test]
fn two_jogs_join_on_metal_even_when_the_cut_is_blocked() {
    let design = format!(
        "{HEADER}{ONE_CROSSING}
        BLOCKAGES 1 ; - LAYER C RECT ( 95 95 ) ( 105 105 ) ; END BLOCKAGES {HV_PINS}"
    )
    .replace("( 50 100 )", "( 100 150 )")
    .replace("+ LAYER V", "+ LAYER H");
    let technology = lef::parse(SPARSE).unwrap();
    let inputs = derive(&def::validate(&design, &technology).unwrap(), &technology).unwrap();
    assert!(inputs.findings.is_empty(), "{:?}", inputs.findings);
    assert!(blocked(&inputs, via(0, 100, 100)));
    let routed = inputs.route(&Options::default()).unwrap();
    assert!(routed.success);
    assert_eq!((routed.vias, routed.wirelength), (0, 90));
    for m in &routed.routes[0] {
        let Move::Access(id) = m else {
            panic!("expected only jogs")
        };
        assert_eq!(inputs.access(*id).unwrap().kind, AccessKind::Jog);
    }
    let drawn = physical_connectivity(SPARSE, &design, &["H", "V"], &inputs, &routed.routes);
    assert_eq!(drawn.status(), check::Status::Pass, "{:?}", drawn.findings);
}

#[test]
fn a_jog_cannot_exit_on_an_intermediate_layer_of_a_via() {
    let tech = SPARSE.replace("VIA HV DEFAULT",
        "LAYER H2 TYPE ROUTING ; DIRECTION HORIZONTAL ; PITCH 1 ; WIDTH 0.010 ; SPACING 0.010 ; END H2
         VIA HV DEFAULT")
        .replace("LAYER V ; RECT", "LAYER H2 ; RECT");
    let tracks = ONE_CROSSING.replace("LAYER H ;", "LAYER H H2 ;");
    let design = format!(
        "{HEADER}{tracks}
        PINS 1 ; - p + NET n + LAYER V ( -5 -5 ) ( 5 5 ) + FIXED ( 150 100 ) N ; END PINS
        NETS 1 ; - n ( PIN p ) ; END NETS END DESIGN"
    );
    let technology = lef::parse(&tech).unwrap();
    let inputs = derive(&def::validate(&design, &technology).unwrap(), &technology).unwrap();
    assert!(inputs.vias.is_empty());
    assert_eq!(
        findings(&inputs, Status::Unsupported, "via_stack_unsupported"),
        ["HV"]
    );
    assert!(inputs.nets.is_empty());
    assert_eq!(
        findings(&inputs, Status::Inaccessible, "pin_inaccessible"),
        ["PIN p"]
    );
}

#[test]
fn long_stubs_are_ranked_and_routed_at_their_physical_length() {
    // The nearer stop is on the right for both pins. Both choices exceed MAX_FACTOR.
    for scale in [1_i64, 4000] {
        let right = 100 + 4_000_000 * scale;
        let a = 100 + 2_500_000 * scale;
        let b = 100 + 2_600_000 * scale;
        let design = format!(
            "VERSION 5.8 ; DESIGN t ; UNITS DISTANCE MICRONS 1000 ;
            DIEAREA ( 0 0 ) ( {} 200 ) ;
            TRACKS X 100 DO 2 STEP {} LAYER V ; TRACKS Y 100 DO 1 STEP 100 LAYER H ;
            PINS 2 ; - a + NET n + LAYER H ( -5 -5 ) ( 5 5 ) + FIXED ( {a} 100 ) N ;
            - b + NET n + LAYER H ( -5 -5 ) ( 5 5 ) + FIXED ( {b} 100 ) N ; END PINS
            NETS 1 ; - n ( PIN a ) ( PIN b ) ; END NETS END DESIGN",
            right + 100,
            right - 100
        );
        let technology = lef::parse(SPARSE).unwrap();
        let inputs = derive(&def::validate(&design, &technology).unwrap(), &technology).unwrap();
        for (term, x) in [("PIN a", a), ("PIN b", b)] {
            let stubs = &terminal(&inputs, "n", term).access;
            assert_eq!(stubs.len(), 2);
            assert_eq!(stubs[0].node, node(0, right, 100));
            assert_eq!(stubs[0].cost, (right - x - 5) as u64);
        }
        let routed = inputs.route(&Options::default()).unwrap();
        assert!(routed.success);
        assert_eq!(routed.wirelength, (2_900_000 * scale - 10) as u64);
        let drawn = physical_connectivity(SPARSE, &design, &["H", "V"], &inputs, &routed.routes);
        assert_eq!(drawn.status(), check::Status::Pass, "{:?}", drawn.findings);
    }
}

#[test]
fn rejected_unused_via_arrays_still_consume_the_definition_budget() {
    // Fifteen 64 x 64 arrays plus their pads leave 4,066 of the 65,536
    // rectangles available. The generator rejects each array's 9 x 10 cuts.
    let technology = lef::parse(&sparse_without_via()).unwrap();
    let generated = GENERATED.replace("CUTSIZE 10 10", "CUTSIZE 9 10");
    let arrays: String = (0..15)
        .map(|i| format!("- a{i} {generated} + ROWCOL 64 64 ; "))
        .collect();
    for columns in [4064, 4065] {
        let design = format!(
            "{HEADER}{ONE_CROSSING}VIAS 16 ; {arrays}
            - last {generated} + ROWCOL 1 {columns} ; END VIAS END DESIGN"
        );
        let result = derive(&def::validate(&design, &technology).unwrap(), &technology);
        if columns == 4064 {
            let inputs = result.unwrap();
            assert!(inputs.vias.is_empty() && inputs.obstacles.is_empty());
            assert_eq!(
                findings(&inputs, Status::Illegal, "via_generator_mismatch").len(),
                16
            );
        } else {
            assert_eq!(result, Err(Error::WorkLimit("via definition shapes")));
        }
    }
}

/// The only crossing has two independent cuts on either side of the V landing.
fn sparse_three_metal() -> String {
    SPARSE.replace(
        "VIA HV DEFAULT",
        "LAYER C2 TYPE CUT ; SPACING 0.010 ; ENCLOSURE 0.005 0.005 ; END C2
         LAYER H2 TYPE ROUTING ; DIRECTION HORIZONTAL ; PITCH 1 ; WIDTH 0.010 ; SPACING 0.010 ; END H2
         VIA VH2 DEFAULT
           LAYER V ; RECT ( -0.010 -0.010 ) ( 0.010 0.010 ) ;
           LAYER C2 ; RECT ( -0.005 -0.005 ) ( 0.005 0.005 ) ;
           LAYER H2 ; RECT ( -0.010 -0.010 ) ( 0.010 0.010 ) ;
         END VH2
         VIA HV DEFAULT",
    )
}

#[test]
fn a_via_cannot_skip_the_landing_between_two_cut_layers() {
    let tech = sparse_three_metal();
    let library = lef::parse(&tech).unwrap();
    let tracks = ONE_CROSSING.replace("LAYER H ;", "LAYER H H2 ;");
    let pins = HV_PINS
        .replace("+ LAYER V", "+ LAYER H2")
        .replace("( 100 50 )", "( 150 100 )");
    for extra in ["", "+ RECT C2 ( -5 -5 ) ( 5 5 )"] {
        let design = format!(
            "{HEADER}{tracks}VIAS 1 ;
            - skip + RECT H ( -10 -10 ) ( 10 10 ) + RECT C ( -5 -5 ) ( 5 5 )
                   {extra} + RECT H2 ( -10 -10 ) ( 10 10 ) ; END VIAS {pins}"
        );
        let inputs = derive(&def::validate(&design, &library).unwrap(), &library).unwrap();
        assert_eq!(
            findings(&inputs, Status::Unsupported, "via_stack_unsupported"),
            ["skip"]
        );
        assert_eq!(inputs.vias.len(), 2);
        assert!(inputs.vias.iter().all(|v| v.top == v.bottom + 1));
        let routed = inputs.route(&Options::default()).unwrap();
        assert!(routed.success);
        assert_eq!(routed.vias, 2);
        let drawn =
            physical_connectivity(&tech, &design, &["H", "V", "H2"], &inputs, &routed.routes);
        assert_eq!(drawn.status(), check::Status::Pass, "{:?}", drawn.findings);
    }
}

#[test]
fn existing_pin_metal_can_meet_a_stub_at_a_cut_blocked_crossing() {
    let library = lef::parse(SPARSE).unwrap();
    let pins = HV_PINS
        .replace("+ LAYER V", "+ LAYER H")
        .replace("( 100 50 )", "( 150 100 )");
    // The approaching stub gets a full-width landing even when it
    // initially meets only a sliver or the edge of the pin at the stop.
    for (center, landing) in [
        ("( 100 100 )", r(95, 95, 105, 105)),
        ("( 95 100 )", r(90, 95, 105, 105)),
        ("( 95 105 )", r(90, 95, 105, 110)),
        ("( 100 107 )", r(95, 95, 105, 112)),
        ("( 100 110 )", r(95, 95, 105, 115)),
    ] {
        let pins = pins.replace("( 50 100 )", center);
        let design = format!(
            "{HEADER}{ONE_CROSSING}BLOCKAGES 1 ;
            - LAYER C RECT ( 95 95 ) ( 105 105 ) ; END BLOCKAGES {pins}"
        );
        let inputs = derive(&def::validate(&design, &library).unwrap(), &library).unwrap();
        assert!(inputs.findings.is_empty(), "{:?}", inputs.findings);
        assert!(blocked(&inputs, via(0, 100, 100)));
        assert_eq!(inputs.nets.len(), 1);
        let routed = inputs.route(&Options::default()).unwrap();
        assert!(routed.success);
        assert_eq!((routed.vias, routed.wirelength), (0, 45));
        assert!(routed.routes[0].iter().any(|m| match m {
            Move::Access(id) if id.terminal == 0 => {
                inputs.access(*id).unwrap().shapes == [landing]
            }
            _ => false,
        }));
        let drawn = physical_connectivity(SPARSE, &design, &["H", "V"], &inputs, &routed.routes);
        assert_eq!(drawn.status(), check::Status::Pass, "{:?}", drawn.findings);
    }
}

#[test]
fn point_contact_between_two_pins_at_a_stop_stays_open() {
    let pins = "PINS 2 ;
        - a + NET n + LAYER H ( 95 95 ) ( 100 100 ) + FIXED ( 0 0 ) N ;
        - b + NET n + LAYER H ( 100 100 ) ( 105 105 ) + FIXED ( 0 0 ) N ; END PINS
        NETS 1 ; - n ( PIN a ) ( PIN b ) ; END NETS END DESIGN";
    let design = format!(
        "{HEADER}{ONE_CROSSING}BLOCKAGES 1 ;
        - LAYER C RECT ( 95 95 ) ( 105 105 ) ; END BLOCKAGES {pins}"
    );
    let inputs = derive_from(&design, SPARSE).unwrap();
    assert_eq!(inputs.nets.len(), 1);
    let routed = inputs.route(&Options::default()).unwrap();
    assert!(!routed.success);
    let drawn = physical_connectivity(SPARSE, &design, &["H", "V"], &inputs, &routed.routes);
    assert!(drawn.findings.iter().any(|f| f.code == "net_open"));
}

#[test]
fn a_wide_pin_can_use_a_via_at_a_later_crossing_on_the_same_track() {
    let tracks = ONE_CROSSING.replace("X 100 DO 1", "X 100 DO 2");
    let design = format!(
        "{HEADER}{tracks}PINS 2 ;
        - a + NET n + LAYER H ( 95 95 ) ( 1105 105 ) + FIXED ( 0 0 ) N ;
        - b + NET n + LAYER V ( -5 -5 ) ( 5 5 ) + FIXED ( 1100 150 ) N ; END PINS
        NETS 1 ; - n ( PIN a ) ( PIN b ) ; END NETS END DESIGN"
    );
    let inputs = derive_from(&design, SPARSE).unwrap();
    assert_eq!(inputs.nets.len(), 1);
    let routed = inputs.route(&Options::default()).unwrap();
    assert!(routed.success);
    assert!(routed.routes[0].contains(&via(0, 1100, 100)));
    assert_eq!((routed.vias, routed.wirelength), (1, 45));
    let drawn = physical_connectivity(SPARSE, &design, &["H", "V"], &inputs, &routed.routes);
    assert_eq!(drawn.status(), check::Status::Pass, "{:?}", drawn.findings);
}

#[test]
fn the_middle_pin_keeps_both_owner_only_via_exits() {
    let tech = sparse_three_metal();
    let library = lef::parse(&tech).unwrap();
    let tracks = ONE_CROSSING.replace("LAYER H ;", "LAYER H H2 ;");
    // The unused via must remain owner-only for either destination.
    for layer in ["H", "H2"] {
        let pins = format!(
            "PINS 2 ;
            - a + NET n + LAYER V ( -5 -5 ) ( 5 5 ) + FIXED ( 100 100 ) N ;
            - b + NET n + LAYER {layer} ( -5 -5 ) ( 5 5 ) + FIXED ( 150 100 ) N ; END PINS
            NETS 1 ; - n ( PIN a ) ( PIN b ) ; END NETS END DESIGN"
        );
        let design = format!("{HEADER}{tracks}{pins}");
        let inputs = derive(&def::validate(&design, &library).unwrap(), &library).unwrap();
        assert!(inputs.findings.is_empty(), "{:?}", inputs.findings);
        assert_eq!(inputs.nets.len(), 1);
        let graph = inputs.graph().unwrap();
        for v in 0..2 {
            let m = graph.move_index(via(v, 100, 100)).unwrap();
            assert!(!graph.is_blocked_for(m, 0));
            assert!(graph.is_blocked_for(m, 1));
        }
        let routed = inputs.route(&Options::default()).unwrap();
        assert!(routed.success);
        assert_eq!((routed.vias, routed.wirelength), (1, 45));
        let drawn =
            physical_connectivity(&tech, &design, &["H", "V", "H2"], &inputs, &routed.routes);
        assert_eq!(drawn.status(), check::Status::Pass, "{:?}", drawn.findings);
    }
}

#[test]
fn a_mask_specific_blockage_reports_its_whole_layer_keepout() {
    for cut in [
        "RECT MASK 2 ( -0.005 -0.005 ) ( 0.005 0.005 )",
        "POLYGON MASK 2 ( -0.005 -0.005 ) ( 0.005 -0.005 ) ( 0.005 0.005 ) ( -0.005 0.005 )",
    ] {
        let tech = SPARSE.replace("RECT ( -0.005 -0.005 ) ( 0.005 0.005 )", cut);
        for mask in [1, 2] {
            let design = format!(
                "{HEADER}{ONE_CROSSING}BLOCKAGES 1 ;
                - LAYER C + MASK {mask} RECT ( 95 95 ) ( 105 105 ) ; END BLOCKAGES END DESIGN"
            );
            let inputs = derive_from(&design, &tech).unwrap();
            assert!(blocked(&inputs, via(0, 100, 100)));
            assert_eq!(
                findings(&inputs, Status::Unverified, "blockage_mask_unverified"),
                ["C"]
            );
            assert_eq!(
                findings(&inputs, Status::Unverified, "via_mask_unverified"),
                ["HV"]
            );
        }
    }
}

#[test]
fn unassigned_tracks_are_reported_and_valid_layer_assignments_survive() {
    for (assignment, expected) in [
        ("", vec![0, 1000, 2000, 3000]),
        (" LAYER undeclared", vec![0, 1000, 2000, 3000]),
        (" LAYER C", vec![0, 1000, 2000, 3000]),
        (" LAYER H undeclared", vec![100]),
    ] {
        let tracks = ONE_CROSSING.replace(" LAYER H ;", &format!("{assignment} ;"));
        let inputs = derive_from(&format!("{HEADER}{tracks}END DESIGN"), SPARSE).unwrap();
        assert_eq!(inputs.layers[0].tracks, expected);
        assert_eq!(inputs.layers[1].tracks, [100]);
        let reports = findings(&inputs, Status::Unsupported, "track_layer_unsupported");
        assert_eq!(reports, ["TRACKS 2"]);
    }
}

#[test]
fn invalid_track_runs_are_refused_even_without_an_assignable_layer() {
    for (statement, reason) in [
        ("TRACKS Y 0 DO 1 STEP 0 ;", "TRACKS STEP must be positive"),
        (
            "TRACKS X 9223372036854775807 DO 2 STEP 1 LAYER C ;",
            "TRACKS run beyond the coordinate range",
        ),
    ] {
        let result = derive_from(&format!("{HEADER}{statement} END DESIGN"), SPARSE);
        assert!(matches!(result, Err(Error::Grid {reason: got, ..}) if got == reason));
    }
}

#[test]
fn a_special_wire_turn_covers_the_join_unless_its_extension_is_explicit() {
    let tech = SPARSE.replace(
        "RECT ( -0.030 -0.030 ) ( 0.030 0.030 )",
        "RECT ( -0.010 -0.010 ) ( 0.010 0.010 )",
    );
    let tracks = ONE_CROSSING
        .replace("X 100", "X 230")
        .replace("Y 100", "Y 120");
    let pins = HV_PINS
        .replace("( 50 100 )", "( 300 120 )")
        .replace("( 100 50 )", "( 230 70 )");
    let library = lef::parse(&tech).unwrap();
    for (turn, covers_corner) in [
        ("( 200 150 )", false),
        ("( 200 150 0 ) ( 200 250 )", false),
        ("( 200 150 ) ( 200 250 )", true),
        ("( 200 150 0 ) ( 120 150 )", false),
        ("( 200 150 ) ( 120 150 )", true),
    ] {
        let design = format!(
            "{HEADER}{tracks} SPECIALNETS 1 ;
            - power + USE POWER + ROUTED H 100 ( 100 150 ) {turn} ;
            END SPECIALNETS {pins}"
        );
        let inputs = derive(&def::validate(&design, &library).unwrap(), &library).unwrap();
        // The H pad sits wholly past the flush end. Both a bend and a reversal
        // with default end reach cover these 400 DBU² before spacing is applied.
        let pad = r(220, 110, 240, 130);
        let covers_pad = inputs.obstacles.iter().any(|obstacle| {
            let shape = obstacle.rect;
            obstacle.layer == "H"
                && obstacle.source == Source::Wiring
                && shape[0] <= pad[0]
                && shape[1] <= pad[1]
                && shape[2] >= pad[2]
                && shape[3] >= pad[3]
        });
        assert_eq!(covers_pad, covers_corner);
        assert_eq!(blocked(&inputs, via(0, 230, 120)), covers_corner);
        if covers_corner {
            assert!(inputs.nets.is_empty());
        } else {
            let routed = inputs.route(&Options::default()).unwrap();
            assert!(routed.success);
            assert_eq!((routed.vias, routed.wirelength), (1, 110));
        }
    }
}

#[test]
fn reversal_extends_only_the_outside_end_of_a_short_special_wire() {
    let library = lef::parse(SPARSE).unwrap();
    // Each path doubles back over itself before a half width has elapsed.
    // The mid-point adds 50 DBU outward while the two external ends are flush.
    for (points, expected) in [
        ("( 190 150 ) ( 200 150 ) ( 180 150 )", r(180, 100, 250, 200)),
        ("( 210 150 ) ( 200 150 ) ( 220 150 )", r(150, 100, 220, 200)),
        ("( 200 140 ) ( 200 150 ) ( 200 130 )", r(150, 130, 250, 200)),
        ("( 200 160 ) ( 200 150 ) ( 200 170 )", r(150, 100, 250, 170)),
        (
            "( 190 150 ) ( 200 150 10 ) ( 180 150 )",
            r(180, 100, 210, 200),
        ),
    ] {
        let design = format!(
            "{HEADER}{ONE_CROSSING}SPECIALNETS 1 ;
            - p + USE POWER + ROUTED H 100 {points} ; END SPECIALNETS END DESIGN"
        );
        let inputs = derive(&def::validate(&design, &library).unwrap(), &library).unwrap();
        let mut metal = inputs
            .obstacles
            .iter()
            .filter(|o| o.source == Source::Wiring);
        let first = metal.next().unwrap().rect;
        let extent = metal.fold(first, |[x0, y0, x1, y1], o| {
            [
                x0.min(o.rect[0]),
                y0.min(o.rect[1]),
                x1.max(o.rect[2]),
                y1.max(o.rect[3]),
            ]
        });
        assert_eq!(extent, expected, "{points}");
    }
}

#[test]
fn a_right_angle_bend_with_a_short_arm_reports_its_conservative_extent() {
    let library = lef::parse(SPARSE).unwrap();
    for (start_x, end_y, approximate) in [
        (150, 200, false),
        (151, 200, true),
        (150, 199, true),
        (190, 160, true),
    ] {
        let design = format!(
            "{HEADER}{ONE_CROSSING}SPECIALNETS 1 ;
            - p + USE POWER + ROUTED H 100 ( {start_x} 150 ) ( 200 150 ) ( 200 {end_y} ) ;
            END SPECIALNETS END DESIGN"
        );
        let inputs = derive(&def::validate(&design, &library).unwrap(), &library).unwrap();
        assert!(inputs
            .obstacles
            .iter()
            .any(|o| o.rect == r(150, 100, 250, 200)));
        let warnings = findings(&inputs, Status::Unverified, "short_bend_unverified");
        if approximate {
            assert_eq!(warnings, ["p"]);
        } else {
            assert!(warnings.is_empty());
        }
    }
}

#[test]
fn negative_layer_spacing_is_rejected_before_checking_foreign_metal() {
    let pins = HV_PINS.replace(
        "END DESIGN",
        "SPECIALNETS 1 ; - power + USE POWER + ROUTED H 10 ( 65 100 ) ( 70 100 ) ;
         END SPECIALNETS END DESIGN",
    );
    let design = format!("{HEADER}{ONE_CROSSING}{pins}");
    for (from, to, layer) in [
        ("SPACING 0.010 ; END H", "SPACING -2 ; END H", "H"),
        ("SPACING 0.010 ; ENCLOSURE", "SPACING -2 ; ENCLOSURE", "C"),
        (
            "SPACING 0.010 ; ENCLOSURE",
            "SPACING 0.010 ; SPACING -2 CENTERTOCENTER ; ENCLOSURE",
            "C",
        ),
    ] {
        let library = lef::parse(&SPARSE.replace(from, to)).unwrap();
        let design = def::validate(&design, &library).unwrap();
        assert_eq!(
            derive(&design, &library),
            Err(Error::Grid {
                layer: layer.to_owned(),
                reason: "SPACING must be nonnegative",
            })
        );
    }
    // Model callers bypass the parser. Even an unused negative entry beside
    // a valid plain rule must be rejected before querying the crossing stripe.
    let mut library = lef::parse(SPARSE).unwrap();
    let validated = def::validate(&design, &library).unwrap();
    let h = library
        .layers
        .iter_mut()
        .find(|layer| layer.name == "H")
        .unwrap();
    let lef::LayerKind::Routing(routing) = &mut h.kind else {
        panic!("routing layer")
    };
    routing.spacing_table = Some(lef::SpacingTable {
        run_lengths: vec![0, 100],
        rows: vec![lef::SpacingRow {
            min_width: 0,
            max_width: None,
            spacings: vec![10, -2],
        }],
    });
    assert_eq!(
        derive(&validated, &library),
        Err(Error::Grid {
            layer: "H".into(),
            reason: "SPACINGTABLE spacings must be nonnegative",
        })
    );

    for spacing in ["0", "0.010"] {
        let tech = SPARSE.replace(
            "SPACING 0.010 ; END H",
            &format!("SPACING {spacing} ; END H"),
        );
        let inputs = derive_from(&design, &tech).unwrap();
        assert!(inputs.nets.is_empty(), "the power stripe blocks the stub");
    }
}

#[test]
fn a_track_stub_opens_a_via_over_its_own_existing_patch() {
    let design = format!("{HEADER}{ONE_CROSSING}{HV_PINS}").replace(
        "( PIN b ) ;",
        "( PIN b ) + ROUTED H ( 100 100 ) RECT ( -2 -2 2 2 ) ;",
    );
    let library = lef::parse(SPARSE).unwrap();
    let inputs = derive(&def::validate(&design, &library).unwrap(), &library).unwrap();
    assert!(inputs.findings.is_empty(), "{:?}", inputs.findings);
    assert_eq!(inputs.reserved, [(via(0, 100, 100), 0)]);
    let routed = inputs.route(&Options::default()).unwrap();
    assert!(routed.success);
    assert_eq!((routed.vias, routed.wirelength), (1, 90));
    let drawn = physical_connectivity(SPARSE, &design, &["H", "V"], &inputs, &routed.routes);
    assert_eq!(drawn.status(), check::Status::Pass, "{:?}", drawn.findings);

    let design = design
        .replace("NETS 1", "NETS 2")
        .replace(" + ROUTED H", " ; - other + ROUTED H");
    let inputs = derive_from(&design, SPARSE).unwrap();
    assert!(blocked(&inputs, via(0, 100, 100)));
    assert!(inputs.nets.is_empty());
}

#[test]
fn a_crossing_with_no_exit_keeps_a_jog_to_the_adjacent_track() {
    let pins = HV_PINS
        .replace("+ LAYER V", "+ LAYER H")
        .replace("( 50 100 )", "( 100 250 )")
        .replace("( 100 50 )", "( 180 100 )");
    let library = lef::parse(SPARSE).unwrap();
    for tracks in [
        ONE_CROSSING.to_owned(),
        ONE_CROSSING.replace("Y 100 DO 1 STEP 1000", "Y 100 DO 2 STEP 150"),
    ] {
        let design = format!(
            "{HEADER}{tracks} BLOCKAGES 1 ;
             - LAYER C RECT ( 95 245 ) ( 105 255 ) ; END BLOCKAGES {pins}"
        );
        let inputs = derive(&def::validate(&design, &library).unwrap(), &library).unwrap();
        assert!(inputs.findings.is_empty(), "{:?}", inputs.findings);
        let routed = inputs.route(&Options::default()).unwrap();
        assert!(routed.success);
        assert_eq!((routed.vias, routed.wirelength), (0, 220));
        let drawn = physical_connectivity(SPARSE, &design, &["H", "V"], &inputs, &routed.routes);
        assert_eq!(drawn.status(), check::Status::Pass, "{:?}", drawn.findings);
    }
}

#[test]
fn two_jogs_to_one_track_can_reach_disconnected_parts_of_it() {
    let tracks = ONE_CROSSING.replace("X 100 DO 1 STEP 1000", "X 100 DO 2 STEP 200");
    let pins = "PINS 2 ;
        - a + NET n + LAYER H ( 95 145 ) ( 305 155 ) + FIXED ( 0 0 ) N ;
        - b + NET n + LAYER H ( 375 95 ) ( 385 105 ) + FIXED ( 0 0 ) N ; END PINS
        NETS 1 ; - n ( PIN a ) ( PIN b ) ; END NETS END DESIGN";
    let design = format!(
        "{HEADER}{tracks} BLOCKAGES 1 ;
        - LAYER H RECT ( 190 95 ) ( 210 105 ) ; END BLOCKAGES {pins}"
    );
    let library = lef::parse(SPARSE).unwrap();
    let inputs = derive(&def::validate(&design, &library).unwrap(), &library).unwrap();
    let routed = inputs.route(&Options::default()).unwrap();
    assert!(routed.success, "{:?}", routed.findings);
    assert_eq!((routed.vias, routed.wirelength), (0, 120));
    let drawn = physical_connectivity(SPARSE, &design, &["H", "V"], &inputs, &routed.routes);
    assert_eq!(drawn.status(), check::Status::Pass, "{:?}", drawn.findings);
}

#[test]
fn a_dead_end_via_leaves_the_adjacent_track_jog_available() {
    let tracks = ONE_CROSSING.replace("Y 100 DO 1 STEP 1000", "Y 100 DO 2 STEP 150");
    let pins = HV_PINS
        .replace("+ LAYER V", "+ LAYER H")
        .replace("( 50 100 )", "( 100 250 )")
        .replace("( 100 50 )", "( 180 100 )");
    let design = format!(
        "{HEADER}{tracks} BLOCKAGES 1 ;
        - LAYER V RECT ( 95 170 ) ( 105 180 ) ; END BLOCKAGES {pins}"
    );
    let library = lef::parse(SPARSE).unwrap();
    let inputs = derive(&def::validate(&design, &library).unwrap(), &library).unwrap();
    let candidates = &terminal(&inputs, "n", "PIN a").access;
    assert!(candidates
        .iter()
        .any(|a| a.kind == AccessKind::Via && a.node == node(0, 100, 250)));
    let route = inputs.route(&Options::default()).unwrap();
    assert!(route.success, "{:?}", route.findings);
    assert_eq!((route.vias, route.wirelength), (0, 220));
    let drawn = physical_connectivity(SPARSE, &design, &["H", "V"], &inputs, &route.routes);
    assert_eq!(drawn.status(), check::Status::Pass, "{:?}", drawn.findings);
}

#[test]
fn remote_dense_tracks_do_not_shorten_a_local_access_jog() {
    let tracks = ONE_CROSSING.replace("Y 100 DO 1", "Y 100 DO 2");
    let library = lef::parse(SPARSE).unwrap();
    // At y = 600 each jog is longer than the access reach of the guided flow
    // beside the remote tracks, 16 steps of 30. One GCell lets it lie in the
    // net's guide, which holds the cells of its candidates' nodes alone.
    let one_cell = "GCELLGRID X 0 DO 2 STEP 3080 ; GCELLGRID Y 0 DO 2 STEP 3400 ; ";
    for (y, grid, length) in [(150, "", 120), (600, one_cell, 570)] {
        let pins = HV_PINS
            .replace("+ LAYER V", "+ LAYER H")
            .replace("( 50 100 )", &format!("( 100 {y} )"))
            .replace("( 100 50 )", "( 180 100 )");
        for remote in ["", "TRACKS Y 3000 DO 2 STEP 30 LAYER H ;"] {
            let text = format!("{HEADER}{grid}{tracks}{remote} {pins}");
            let design = def::validate(&text, &library).unwrap();
            let inputs = derive(&design, &library).unwrap();
            assert!(inputs.findings.is_empty(), "{:?}", inputs.findings);
            let routed = inputs.route(&Options::default()).unwrap();
            assert!(routed.success);
            assert_eq!((routed.vias, routed.wirelength), (0, length));
            let drawn = physical_connectivity(SPARSE, &text, &["H", "V"], &inputs, &routed.routes);
            assert_eq!(drawn.status(), check::Status::Pass, "{:?}", drawn.findings);

            let guided = flow::route(&design, &library, &flow::Options::default()).unwrap();
            let net = &guided.report.nets[0];
            assert_eq!((net.vias, net.wirelength), (0, length));
        }
    }
}

/// A net left out by the first build of the guided flow, for want of a track
/// cut from its grid, would be one net more than it has guides in the second.
#[test]
fn the_guided_flow_guides_every_net_it_routes() {
    let tech = &SPARSE[..SPARSE.find("VIA HV").unwrap()];
    let library = lef::parse(&format!("{tech}END LIBRARY")).unwrap();
    let design = format!(
        "{HEADER}GCELLGRID X 0 DO 5 STEP 770 ; GCELLGRID Y 0 DO 6 STEP 680 ;
         TRACKS Y 100 DO 1 STEP 10 LAYER H ; TRACKS Y 150 DO 1 STEP 10 LAYER H ;
         TRACKS X 100 DO 1 STEP 10 LAYER V ; TRACKS X 1100 DO 1 STEP 10 LAYER V ;
         PINS 3 ;
         - a + NET n + LAYER H ( -5 -5 ) ( 5 5 ) + FIXED ( 70 150 ) N ;
         - b + NET n + LAYER H ( -5 -5 ) ( 5 5 ) + FIXED ( 130 150 ) N ;
         - c + NET m + LAYER H ( -5 -5 ) ( 5 5 ) + FIXED ( 100 75 ) N ; END PINS
         NETS 2 ; - n ( PIN a ) ( PIN b ) ; - m ( PIN c ) ; END NETS END DESIGN"
    );
    let design = def::validate(&design, &library).unwrap();
    let options = flow::Options::default();
    let prepared = flow::guided_inputs(&design, &library, &options).unwrap();
    assert_eq!(prepared.guides.nets.len(), prepared.inputs.nets.len());
    flow::route(&design, &library, &options).unwrap();
}

#[test]
fn guided_inputs_whose_layers_or_vias_changed_are_refused() {
    let library = lef::parse(SPARSE).unwrap();
    let design = format!("{HEADER}{ONE_CROSSING}{HV_PINS}");
    let design = def::validate(&design, &library).unwrap();
    let prepared = flow::guided_inputs(&design, &library, &flow::Options::default()).unwrap();
    let inputs = prepared.inputs;
    inputs.graph().unwrap();

    let mut track = inputs.clone();
    track.layers[0].tracks.push(3200);
    let mut stop = inputs.clone();
    stop.layers[0].stops.push(3200);
    let mut direction = inputs.clone();
    direction.layers[0].direction = Direction::Vertical;
    let mut via = inputs.clone();
    let mut copy = via.vias[0].clone();
    copy.name.push('2');
    via.vias.push(copy);
    for changed in [track, stop, direction, via] {
        assert_eq!(changed.graph().unwrap_err(), DetailedError::StaleGraph);
    }

    // A cost changes no move.
    let mut cost = inputs;
    cost.layers[0].wire_cost += 1;
    cost.vias[0].cost += 1;
    cost.graph().unwrap();
}

#[test]
fn a_jog_outside_the_grid_is_limited_by_its_last_interval() {
    let tech = SPARSE.replace("0.030", "0.010");
    let library = lef::parse(&tech).unwrap();
    for (y, reachable) in [(3065, true), (3066, false)] {
        let design = format!(
            "{HEADER}{ONE_CROSSING}TRACKS Y 3000 DO 2 STEP 30 LAYER H ;
            PINS 1 ; - p + NET n + LAYER H ( -5 -5 ) ( 5 5 ) + FIXED ( 100 {y} ) N ; END PINS
            NETS 1 ; - n ( PIN p ) ; END NETS END DESIGN"
        );
        let inputs = derive(&def::validate(&design, &library).unwrap(), &library).unwrap();
        if reachable {
            assert_eq!(
                terminal(&inputs, "n", "PIN p").access,
                [jog(0, 100, 3030, 30, 5, r(95, 3030, 105, 3060), None)]
            );
        } else {
            assert_eq!(
                findings(&inputs, Status::Inaccessible, "pin_inaccessible"),
                ["PIN p"]
            );
        }
    }
}

#[test]
fn off_center_pins_with_only_point_contact_do_not_join() {
    let pins = "PINS 2 ;
        - a + NET n + LAYER H ( 95 101 ) ( 100 103 ) + FIXED ( 0 0 ) N ;
        - b + NET n + LAYER H ( 100 103 ) ( 105 105 ) + FIXED ( 0 0 ) N ; END PINS
        NETS 1 ; - n ( PIN a ) ( PIN b ) ; END NETS END DESIGN";
    let design = format!(
        "{HEADER}{ONE_CROSSING}BLOCKAGES 1 ;
         - LAYER C RECT ( 95 95 ) ( 105 105 ) ; END BLOCKAGES {pins}"
    );
    let inputs = derive_from(&design, SPARSE).unwrap();
    assert_eq!(inputs.nets.len(), 1);
    let routed = inputs.route(&Options::default()).unwrap();
    assert!(!routed.success);
    let drawn = physical_connectivity(SPARSE, &design, &["H", "V"], &inputs, &routed.routes);
    assert!(drawn.findings.iter().any(|f| f.code == "net_open"));
}

#[test]
fn a_placed_macro_reports_an_unresolved_obstruction_layer() {
    let tech = SPARSE.replace(
        "END LIBRARY",
        "MACRO M CLASS BLOCK ; ORIGIN 0 0 ; SIZE 0.5 BY 0.5 ;
          OBS LAYER typo ; RECT ( 0 0 ) ( 0.5 0.5 ) ; END
         END M END LIBRARY",
    );
    let design = format!(
        "{HEADER}{ONE_CROSSING}COMPONENTS 1 ;
         - inst M + FIXED ( 90 90 ) N ; END COMPONENTS {HV_PINS}"
    );
    for layer in ["typo", "H"] {
        let library = lef::parse(&tech.replace("LAYER typo", &format!("LAYER {layer}"))).unwrap();
        let inputs = derive(&def::validate(&design, &library).unwrap(), &library).unwrap();
        let messages = findings(&inputs, Status::Unsupported, "layer_unknown");
        if layer == "typo" {
            assert_eq!(messages, ["OBS of inst"]);
            assert!(inputs.findings[0].message.contains("typo"));
            assert!(!inputs
                .obstacles
                .iter()
                .any(|o| o.source == Source::Observation));
            assert!(inputs.route(&Options::default()).unwrap().success);
        } else {
            assert!(messages.is_empty());
            assert!(inputs
                .obstacles
                .iter()
                .any(|o| o.source == Source::Observation));
            assert!(inputs.nets.is_empty());
        }
    }
}

#[test]
fn coincident_path_points_draw_their_width_and_extensions() {
    let base = format!("{HEADER}{ONE_CROSSING}{HV_PINS}");
    let regular = |path: &str| {
        base.replace("NETS 1", "NETS 2").replace(
            " ; END NETS",
            &format!(" ; - pwr + USE POWER + ROUTED H {path} ; END NETS"),
        )
    };
    let special = |path: &str| {
        base.replace(
            "END DESIGN",
            &format!(
                "SPECIALNETS 1 ; - pwr + USE POWER + ROUTED H 10 {path} ;
                 END SPECIALNETS END DESIGN"
            ),
        )
    };
    let ends = "( 100 100 4 ) ( 100 100 7 )";
    for (design, drawn, approximate) in [
        (
            regular("( 100 100 ) ( 100 100 )"),
            Some(r(95, 95, 105, 105)),
            false,
        ),
        (regular(ends), Some(r(93, 95, 107, 105)), true),
        (special(ends), Some(r(93, 95, 107, 105)), true),
        (regular("( 100 100 0 ) ( 100 100 0 )"), None, false),
        (special("( 100 100 ) ( 100 100 )"), None, false),
    ] {
        let inputs = derive_from(&design, SPARSE).unwrap();
        let wiring = inputs.obstacles.iter().find(|o| o.source == Source::Wiring);
        assert_eq!(wiring.map(|o| o.rect), drawn, "{design}");
        assert_eq!(blocked(&inputs, via(0, 100, 100)), drawn.is_some());
        assert_eq!(inputs.nets.is_empty(), drawn.is_some(), "{design}");
        assert_eq!(
            !findings(&inputs, Status::Unverified, "zero_length_wire_unverified").is_empty(),
            approximate
        );
    }
}

#[test]
fn the_cuts_of_one_via_keep_their_spacing() {
    let fixed = |x: i64| {
        format!(
            "+ RECT H ( -10 -10 ) ( 40 10 ) + RECT C ( -5 -5 ) ( 5 5 )
             + RECT C ( {x} -5 ) ( {} 5 ) + RECT V ( -10 -10 ) ( 40 10 )",
            x + 10
        )
    };
    // A 9 DBU edge gap breaks the 10 DBU rule; 10 DBU and abutting cuts do not.
    for (x, same_net, legal) in [
        (14, "", false),
        (15, "", true),
        (5, "", true),
        (14, "SPACING 0.009 SAMENET ;", true),
        (15, "SPACING 0.011 SAMENET ;", false),
    ] {
        let tech = SPARSE.replace("ENCLOSURE", &format!("{same_net} ENCLOSURE"));
        let design = format!(
            "{HEADER}{ONE_CROSSING}VIAS 1 ; - two {} ; END VIAS {HV_PINS}",
            fixed(x)
        );
        let inputs = derive_from(&design, &tech).unwrap();
        let reported = findings(&inputs, Status::Illegal, "via_cut_spacing");
        assert_eq!(reported.is_empty(), legal, "{x} {same_net}: {reported:?}");
    }
}

#[test]
fn an_on_track_stub_continues_past_a_dead_end_on_the_nets_own_wire() {
    let tracks = ONE_CROSSING.replace("X 100 DO 1 STEP 1000", "X 100 DO 2 STEP 200");
    let pins = HV_PINS.replace("( 100 50 )", "( 300 50 )").replace(
        "( PIN b ) ;",
        "( PIN b ) + ROUTED H ( 190 100 ) ( 210 100 ) ;",
    );
    let design = format!("{HEADER}{tracks} {pins}");
    let inputs = derive_from(&design, SPARSE).unwrap();
    let routed = inputs.route(&Options::default()).unwrap();
    assert!(routed.success, "{:?}", routed.findings);
    assert_eq!((routed.vias, routed.wirelength), (1, 290));
    let drawn = physical_connectivity(SPARSE, &design, &["H", "V"], &inputs, &routed.routes);
    assert_eq!(drawn.status(), check::Status::Pass, "{:?}", drawn.findings);
}

#[test]
fn a_single_net_cannot_select_two_vias_that_break_cut_spacing() {
    let tracks = ONE_CROSSING.replace("X 100 DO 1 STEP 1000", "X 100 DO 2 STEP 100");
    let pins = HV_PINS
        .replace("+ LAYER H", "+ LAYER V")
        .replace("( 50 100 )", "( 200 50 )");
    let design = format!("{HEADER}{tracks} {pins}");
    // The selected 10-DBU cuts have a 90-DBU edge gap and are 100 DBU apart.
    for (spacing, legal) in [
        ("SPACING 0.090 ;", true),
        ("SPACING 0.091 ;", false),
        ("SPACING 0.091 ; SPACING 0.090 SAMENET ;", true),
        ("SPACING 0.090 ; SPACING 0.091 SAMENET ;", false),
        ("SPACING 0.100 CENTERTOCENTER ;", true),
        ("SPACING 0.101 CENTERTOCENTER ;", false),
    ] {
        let tech = SPARSE.replace(
            "TYPE CUT ; SPACING 0.010 ;",
            &format!("TYPE CUT ; {spacing}"),
        );
        let library = lef::parse(&tech).unwrap();
        let inputs = derive(&def::validate(&design, &library).unwrap(), &library).unwrap();
        let routed = inputs.route(&Options::default()).unwrap();
        assert_eq!(routed.success, legal, "{spacing}: {:?}", routed.findings);
        let moves = [via(0, 100, 100), via(0, 200, 100)];
        assert_eq!(inputs.same_net_conflicts.contains(&moves), !legal);
        if legal {
            assert_eq!(routed.vias, 2);
        } else {
            assert_eq!(
                routed.findings,
                [ariadne_pnr::route::detailed::Finding::Conflict {
                    nets: [0, 0],
                    moves,
                }]
            );
        }
    }
}

#[test]
fn a_net_can_change_vias_to_resolve_its_own_cut_conflict() {
    let tech = SPARSE
        .replace("TYPE CUT ; SPACING 0.010", "TYPE CUT ; SPACING 0.091")
        .replace(
            "END LIBRARY",
            "VIA shifted
             LAYER H ; RECT ( -0.030 -0.030 ) ( 0.030 0.030 ) ;
             LAYER C ; RECT ( -0.003 -0.005 ) ( 0.007 0.005 ) ;
             LAYER V ; RECT ( -0.010 -0.010 ) ( 0.012 0.010 ) ;
             END shifted END LIBRARY",
        );
    let tracks = ONE_CROSSING.replace("X 100 DO 1 STEP 1000", "X 100 DO 2 STEP 100");
    let pins = HV_PINS
        .replace("+ LAYER H", "+ LAYER V")
        .replace("( 50 100 )", "( 200 50 )");
    let design = format!("{HEADER}{tracks} {pins}");
    let inputs = derive_from(&design, &tech).unwrap();
    let routed = inputs.route(&Options::default()).unwrap();
    assert!(routed.success, "{:?}", routed.findings);
    assert_eq!(routed.vias, 2);
    assert!(routed.routes[0].contains(&via(0, 100, 100)));
    assert!(routed.routes[0].contains(&via(1, 200, 100)));
}

#[test]
fn a_reserved_via_must_clear_its_own_nets_existing_cut() {
    let library = lef::parse(SPARSE).unwrap();
    for (x, legal) in [(119, false), (120, true)] {
        let pins = HV_PINS.replace(
            "( PIN b ) ;",
            &format!("( PIN b ) + ROUTED H ( {x} 100 ) HV ;"),
        );
        let design = format!("{HEADER}{ONE_CROSSING}{pins}");
        let inputs = derive(&def::validate(&design, &library).unwrap(), &library).unwrap();
        assert_eq!(blocked(&inputs, via(0, 100, 100)), !legal);
        assert_eq!(
            inputs.reserved,
            if legal {
                vec![(via(0, 100, 100), 0)]
            } else {
                vec![]
            }
        );
        if legal {
            let routed = inputs.route(&Options::default()).unwrap();
            assert!(routed.success, "{:?}", routed.findings);
            assert_eq!(routed.vias, 1);
        }
    }
}

#[test]
fn a_stricter_same_net_cut_rule_applies_at_an_otherwise_clear_crossing() {
    let tech = SPARSE.replace(
        "LAYER H ; RECT ( -0.030 -0.030 ) ( 0.030 0.030 )",
        "LAYER H ; RECT ( -0.010 -0.010 ) ( 0.010 0.010 )",
    );
    let tech = tech.replace("ENCLOSURE", "SPACING 0.021 SAMENET ; ENCLOSURE");
    let tracks = ONE_CROSSING
        .replace("X 100 DO 1 STEP 1000", "X 100 DO 2 STEP 200")
        .replace("Y 100 DO 1 STEP 1000", "Y 100 DO 2 STEP 300");
    for (x, owner, legal) in [(130, "n", false), (131, "n", true), (130, "other", true)] {
        let pins = if owner == "n" {
            HV_PINS.replace(
                "( PIN b ) ;",
                &format!("( PIN b ) + ROUTED H ( {x} 130 ) HV ;"),
            )
        } else {
            HV_PINS.replace(
                "END DESIGN",
                &format!(
                    "SPECIALNETS 1 ; - other + USE POWER + ROUTED H 10 ( {x} 130 ) HV ;
                 END SPECIALNETS END DESIGN"
                ),
            )
        };
        let design = format!("{HEADER}{tracks}{pins}");
        let inputs = derive_from(&design, &tech).unwrap();
        assert!(!blocked(&inputs, via(0, 100, 100)));
        assert_eq!(inputs.nets.len(), 1);
        let graph = inputs.graph().unwrap();
        let m = graph.move_index(via(0, 100, 100)).unwrap();
        assert_eq!(graph.is_blocked_for(m, 0), !legal);
        let routed = inputs.route(&Options::default()).unwrap();
        assert_eq!(
            routed.success && routed.vias == 1,
            legal,
            "{x} {owner}: {routed:?}"
        );
    }
}

#[test]
fn an_existing_power_wire_requires_positive_width() {
    let library = lef::parse(SPARSE).unwrap();
    for path in ["( 80 120 ) ( 120 120 )", "( 100 100 4 ) ( 100 100 7 )"] {
        for width in [-10, 0, 10] {
            let special = HV_PINS.replace(
                "END DESIGN",
                &format!(
                    "SPECIALNETS 1 ; - pwr + USE POWER + ROUTED H {width} {path} ;
                     END SPECIALNETS END DESIGN"
                ),
            );
            let regular = HV_PINS.replace("NETS 1", "NETS 2").replace(
                "; END NETS",
                &format!(
                    "; - pwr + USE POWER + NONDEFAULTRULE power_width + ROUTED H {path} ;
                     END NETS"
                ),
            );
            let rule = format!(
                "NONDEFAULTRULES 1 ; - power_width + LAYER H WIDTH {width} SPACING 10 ;
                 END NONDEFAULTRULES"
            );
            for body in [special, format!("{rule} {regular}")] {
                let design = format!("{HEADER}{ONE_CROSSING}{body}");
                let result = derive(&def::validate(&design, &library).unwrap(), &library);
                if width > 0 {
                    assert!(blocked(&result.unwrap(), via(0, 100, 100)));
                } else {
                    assert_eq!(
                        result,
                        Err(Error::WireWidth {
                            net: "pwr".to_owned(),
                            layer: "H".to_owned(),
                            width,
                        }),
                        "{body}"
                    );
                }
            }
        }
    }
}

#[test]
fn abutting_strips_form_one_cut_for_spacing() {
    let tech = sparse_without_via();
    let library = lef::parse(&tech).unwrap();
    for cuts in [
        "+ RECT C ( -5 -5 ) ( 24 5 )",
        "+ RECT C ( -5 -5 ) ( 5 5 ) + RECT C ( 5 -5 ) ( 14 5 ) + RECT C ( 14 -5 ) ( 24 5 )",
    ] {
        let design = format!(
            "{HEADER}{ONE_CROSSING} VIAS 1 ;
             - joined + RECT H ( -10 -10 ) ( 29 10 ) {cuts}
             + RECT V ( -10 -10 ) ( 29 10 ) ; END VIAS {HV_PINS}"
        );
        let inputs = derive(&def::validate(&design, &library).unwrap(), &library).unwrap();
        assert!(inputs.findings.is_empty(), "{cuts}: {:?}", inputs.findings);
        let routed = inputs.route(&Options::default()).unwrap();
        assert!(routed.success, "{cuts}: {:?}", routed.findings);
        assert_eq!(routed.vias, 1);
        let drawn = physical_connectivity(&tech, &design, &["H", "V"], &inputs, &routed.routes);
        assert_eq!(drawn.status(), check::Status::Pass, "{:?}", drawn.findings);

        let design = design
            .replace(
                "+ RECT V ( -10 -10 ) ( 29 10 )",
                "+ RECT C ( 34 -5 ) ( 44 5 ) + RECT V ( -10 -10 ) ( 49 10 )",
            )
            .replace(
                "+ RECT H ( -10 -10 ) ( 29 10 )",
                "+ RECT H ( -10 -10 ) ( 49 10 )",
            );
        // The edge gap is 10 DBU. The cut centers at x=9.5 and x=39
        // are 29.5 DBU apart, regardless of the strip boundaries.
        for (spacing, legal) in [("0.029", true), ("0.030", false)] {
            let tech = tech.replacen(
                "ENCLOSURE",
                &format!("SPACING {spacing} CENTERTOCENTER ; ENCLOSURE"),
                1,
            );
            let inputs = derive_from(&design, &tech).unwrap();
            assert_eq!(
                findings(&inputs, Status::Illegal, "via_cut_spacing").is_empty(),
                legal,
                "{cuts}, center spacing {spacing}: {:?}",
                inputs.findings
            );
        }
    }
}

#[test]
fn a_reachable_crossing_reserves_its_owner_only_via() {
    let tech = SPARSE.replace(
        "LAYER V ; RECT ( -0.010 -0.010 ) ( 0.010 0.010 )",
        "LAYER V ; RECT ( -0.030 -0.030 ) ( 0.030 0.030 )",
    );
    let library = lef::parse(&tech).unwrap();
    let tracks = ONE_CROSSING
        .replace("X 100 DO 1 STEP 1000", "X 100 DO 2 STEP 200")
        .replace("Y 100 DO 1 STEP 1000", "Y 100 DO 2 STEP 300");
    let pins = HV_PINS
        .replace("+ LAYER V", "+ LAYER H")
        .replace("( 100 50 )", "( 350 400 )")
        .replace(
            "( PIN b ) ;",
            "( PIN b ) + ROUTED V ( 318 98 ) RECT ( 0 0 2 4 ) ;",
        );
    let design = format!(
        "{HEADER}{tracks} BLOCKAGES 1 ;
         - LAYER C RECT ( 95 95 ) ( 105 105 ) ; END BLOCKAGES {pins}"
    );
    let inputs = derive(&def::validate(&design, &library).unwrap(), &library).unwrap();
    assert_eq!(inputs.reserved, [(via(0, 300, 100), 0)]);
    let routed = inputs.route(&Options::default()).unwrap();
    assert!(routed.success, "{:?}", routed.findings);
    assert_eq!((routed.vias, routed.wirelength), (2, 590));
    let drawn = physical_connectivity(&tech, &design, &["H", "V"], &inputs, &routed.routes);
    assert_eq!(drawn.status(), check::Status::Pass, "{:?}", drawn.findings);
}

#[test]
fn connected_pin_and_obs_cut_pieces_share_one_center() {
    for gap in [40, 45] {
        for split in [false, true] {
            let x = 100 + gap;
            let (left, right) = (x - 5, x + 5);
            let pin_shapes = if split {
                format!(
                    "+ LAYER C ( {left} 0 ) ( {right} 100 )
                         + LAYER C ( {left} 100 ) ( {right} 200 )"
                )
            } else {
                format!("+ LAYER C ( {left} 0 ) ( {right} 200 )")
            };
            let pins = HV_PINS
                .replace("PINS 2", "PINS 3")
                .replace(
                    "; END PINS",
                    &format!("; - power + NET pwr {pin_shapes} + FIXED ( 0 0 ) N ; END PINS"),
                )
                .replace(
                    "END DESIGN",
                    "SPECIALNETS 1 ; - pwr ( PIN power ) + USE POWER ; END SPECIALNETS END DESIGN",
                );
            let cut_tech = SPARSE.replace("ENCLOSURE", "SPACING 0.045 CENTERTOCENTER ; ENCLOSURE");
            let obs_shapes = if split {
                format!(
                    "RECT 0.{left:03} 0 0.{right:03} 0.100 ;
                         RECT 0.{left:03} 0.100 0.{right:03} 0.200 ;"
                )
            } else {
                format!("RECT 0.{left:03} 0 0.{right:03} 0.200 ;")
            };
            let obs_tech = cut_tech.replace(
                "END LIBRARY",
                &format!(
                    "MACRO guard CLASS BLOCK ; SIZE 1 BY 1 ;
                         OBS LAYER C ; {obs_shapes} END END guard END LIBRARY"
                ),
            );
            let obs_design = format!(
                "{HEADER}{ONE_CROSSING} COMPONENTS 1 ; - guard1 guard + FIXED ( 0 0 ) N ;
                 END COMPONENTS {HV_PINS}"
            );
            for (tech, design) in [
                (cut_tech, format!("{HEADER}{ONE_CROSSING}{pins}")),
                (obs_tech, obs_design),
            ] {
                let library = lef::parse(&tech).unwrap();
                let inputs = derive(&def::validate(&design, &library).unwrap(), &library).unwrap();
                assert_eq!(
                    blocked(&inputs, via(0, 100, 100)),
                    gap < 45,
                    "gap={gap}, split={split}, design={design}"
                );
                if gap == 45 {
                    let routed = inputs.route(&Options::default()).unwrap();
                    assert!(routed.success && routed.vias == 1);
                }
            }
        }
    }
}

#[test]
fn an_existing_via_can_join_its_owners_stubs_without_drawing_another_cut() {
    let library = lef::parse(SPARSE).unwrap();
    for vias in [
        "( 100 100 ) HV",
        "( 100 100 ) HV FN",
        "( 100 100 ) HV NEW H ( 100 100 ) HV",
    ] {
        let pins = HV_PINS.replace("( PIN b ) ;", &format!("( PIN b ) + ROUTED H {vias} ;"));
        let design = format!("{HEADER}{ONE_CROSSING}{pins}");
        let inputs = derive(&def::validate(&design, &library).unwrap(), &library).unwrap();
        assert_eq!(inputs.nets.len(), 1, "{:?}", inputs.findings);
        let graph = inputs.graph().unwrap();
        let crossing = graph.move_index(via(0, 100, 100)).unwrap();
        assert!(!graph.is_blocked_for(crossing, 0));
        assert!(graph.is_blocked_for(crossing, 1));
        let routed = inputs.route(&Options::default()).unwrap();
        assert!(routed.success, "{:?}", routed.findings);
        assert_eq!((routed.vias, routed.wirelength), (0, 90));
        assert!(routed.routes[0]
            .iter()
            .all(|m| matches!(m, Move::Access(_))));
        let drawn = physical_connectivity(SPARSE, &design, &["H", "V"], &inputs, &routed.routes);
        assert_eq!(drawn.status(), check::Status::Pass, "{:?}", drawn.findings);
    }

    // The same transition is an obstacle if it belongs to a different net.
    let other = format!("{HEADER}{ONE_CROSSING}{HV_PINS}")
        .replace("NETS 1", "NETS 2")
        .replace("END NETS", "- other + ROUTED H ( 100 100 ) HV ; END NETS");
    let inputs = derive(&def::validate(&other, &library).unwrap(), &library).unwrap();
    assert!(blocked(&inputs, via(0, 100, 100)));
    assert!(inputs.nets.is_empty());
}

#[test]
fn a_right_angle_access_join_needs_clearance_for_its_full_width_corner() {
    let pins = HV_PINS
        .replace("+ LAYER V", "+ LAYER H")
        .replace("( 100 50 )", "( 100 150 )");
    let library = lef::parse(SPARSE).unwrap();
    // The obstacle clears both butt-ended arms. Only the square at the
    // corner meets it at x=114, and x=115 is exactly at SPACING.
    for (x, legal) in [(114, false), (115, true)] {
        let design = format!(
            "{HEADER}{ONE_CROSSING} BLOCKAGES 2 ;
             - LAYER C RECT ( 95 95 ) ( 105 105 ) ;
             - LAYER H RECT ( {x} 85 ) ( 120 90 ) ; END BLOCKAGES {pins}"
        );
        let inputs = derive(&def::validate(&design, &library).unwrap(), &library).unwrap();
        let routed = inputs.route(&Options::default()).unwrap();
        let shapes: Vec<_> = routed
            .routes
            .iter()
            .flatten()
            .filter_map(|m| match m {
                Move::Access(id) => inputs.access(*id),
                _ => None,
            })
            .flat_map(|a| a.shapes.iter().copied())
            .collect();
        if legal {
            assert_eq!((routed.success, routed.wirelength), (true, 90));
            assert!(shapes.contains(&r(95, 95, 105, 105)), "{shapes:?}");
            let drawn =
                physical_connectivity(SPARSE, &design, &["H", "V"], &inputs, &routed.routes);
            assert_eq!(drawn.status(), check::Status::Pass, "{:?}", drawn.findings);
        } else {
            assert!(inputs.nets.is_empty() || !routed.success);
        }
    }
}

#[test]
fn an_offset_pin_gets_a_full_width_landing_at_the_end_of_its_track_stub() {
    let library = lef::parse(SPARSE).unwrap();
    for center in [100, 109] {
        let pins = HV_PINS
            .replace("+ LAYER V", "+ LAYER H")
            .replace("( 100 50 )", "( 150 100 )")
            .replace("( 50 100 )", &format!("( 50 {center} )"));
        let design = format!(
            "{HEADER}{ONE_CROSSING} BLOCKAGES 1 ;
             - LAYER C RECT ( 95 95 ) ( 105 105 ) ; END BLOCKAGES {pins}"
        );
        let inputs = derive(&def::validate(&design, &library).unwrap(), &library).unwrap();
        let routed = inputs.route(&Options::default()).unwrap();
        assert_eq!((routed.success, routed.wirelength), (true, 90));
        let first = routed.routes[0]
            .iter()
            .find_map(|m| match m {
                Move::Access(id) if id.terminal == 0 => inputs.access(*id),
                _ => None,
            })
            .unwrap();
        let mut expected = vec![r(55, 95, 100, 105)];
        if center == 109 {
            // The stem meets the old pin through 1 DBU. This landing
            // widens the joining edge to the full 10 DBU of the stem.
            expected.push(r(45, 95, 55, 114));
        }
        assert_eq!(first.shapes, expected);
        let drawn = physical_connectivity(SPARSE, &design, &["H", "V"], &inputs, &routed.routes);
        assert_eq!(drawn.status(), check::Status::Pass, "{:?}", drawn.findings);
    }
}

/// `GCELLGRID` statements of square cells covering at least 1100 units.
fn gcells(step: i64) -> String {
    let lines = 1100 / step + 1;
    format!("GCELLGRID X 0 DO {lines} STEP {step} ; GCELLGRID Y 0 DO {lines} STEP {step} ; ")
}

#[test]
fn the_flow_holds_via_pads_to_the_layer_guide() {
    // The H pad spans X = 200 to 800 about the only crossing, (500, 500).
    let tech = SPARSE.replace(
        "RECT ( -0.030 -0.030 ) ( 0.030 0.030 )",
        "RECT ( -0.300 -0.030 ) ( 0.300 0.030 )",
    );
    let library = lef::parse(&tech).unwrap();
    let route = |step| {
        let design = format!(
            "{HEADER}{}TRACKS X 500 DO 1 STEP 1000 LAYER V ;
            TRACKS Y 500 DO 1 STEP 1000 LAYER H ;
            PINS 2 ;
            - a + NET n + LAYER H ( -5 -5 ) ( 5 5 ) + FIXED ( 450 500 ) N ;
            - b + NET n + LAYER V ( -5 -5 ) ( 5 5 ) + FIXED ( 500 450 ) N ; END PINS
            NETS 1 ; - n ( PIN a ) ( PIN b ) ; END NETS END DESIGN",
            gcells(step)
        );
        let design = def::validate(&design, &library).unwrap();
        flow::route(&design, &library, &flow::Options::default())
    };
    // The guides grown by one cell are [400, 700]: the pad leaves them.
    assert!(matches!(route(100), Err(flow::Error::Unrouted { .. })));
    // Cells of 300 units open [0, 900], which holds the pad.
    let routed = route(300).expect("the pad fits");
    assert_eq!(routed.report.totals().2, 1);
}

#[test]
fn the_flow_fails_a_net_whose_same_net_gap_it_cannot_avoid() {
    let tech = SPARSE.replace(
        "RECT ( -0.030 -0.030 ) ( 0.030 0.030 )",
        "RECT ( -0.010 -0.010 ) ( 0.010 0.010 )",
    );
    let library = lef::parse(&tech).unwrap();
    let pins = HV_PINS.replace(
        "( PIN b ) ;",
        "( PIN b ) + ROUTED H ( 70 119 0 ) ( 90 119 ) ( 90 100 0 ) ;",
    );
    let design = format!("{HEADER}{}{ONE_CROSSING}{pins}", gcells(100));
    let design = def::validate(&design, &library).unwrap();
    let error = flow::route(&design, &library, &flow::Options::default()).unwrap_err();
    let flow::Error::Unrouted { findings, .. } = error else {
        panic!("not unrouted: {error:?}");
    };
    assert_eq!(findings, ["SameNetSpacingUnverified { net: 0, layer: 0 }"]);
}

#[test]
fn a_gap_against_own_wiring_that_cannot_be_avoided_fails_the_run() {
    let tech = SPARSE.replace(
        "RECT ( -0.030 -0.030 ) ( 0.030 0.030 )",
        "RECT ( -0.010 -0.010 ) ( 0.010 0.010 )",
    );
    let library = lef::parse(&tech).unwrap();
    for (y, gap) in [(119, true), (120, false)] {
        let pins = HV_PINS.replace(
            "( PIN b ) ;",
            &format!("( PIN b ) + ROUTED H ( 70 {y} 0 ) ( 90 {y} ) ( 90 100 0 ) ;"),
        );
        let design = format!("{HEADER}{ONE_CROSSING}{pins}");
        let inputs = derive(&def::validate(&design, &library).unwrap(), &library).unwrap();
        let routed = inputs.route(&Options::default()).unwrap();
        // The one track of each layer offers no way round the wiring.
        assert_eq!(routed.success, !gap, "{:?}", routed.findings);
        use ariadne_pnr::route::detailed::Finding::SameNetSpacingUnverified;
        if gap {
            assert_eq!(
                routed.findings,
                [SameNetSpacingUnverified { net: 0, layer: 0 }]
            );
        } else {
            assert!(routed.findings.is_empty(), "{:?}", routed.findings);
        }
        let drawn = physical_connectivity(&tech, &design, &["H", "V"], &inputs, &routed.routes);
        assert_eq!(drawn.status(), check::Status::Pass, "{:?}", drawn.findings);
    }
}

/// Two cells whose `Li` pin, y = 480..700, the wire of the only track beside
/// it (425..595) overhangs by 55 DBU, leaving 115 of the 170 spacing to the
/// obstruction below. Every other track is obstructed too, so no via, stub,
/// jog or pin contact on a track exists (#267).
const NARROW: &str = "COMPONENTS 2 ; \
    - u1 Narrow + PLACED ( 0 0 ) N ; - u2 Narrow + PLACED ( 0 1360 ) N ; \
    END COMPONENTS NETS 1 ; - n ( u1 A ) ( u2 A ) ; END NETS ";

/// The `Narrow` cell of [`CELLS`] alone, as the checker reads a cell LEF.
fn narrow_cells() -> String {
    let start = CELLS.find("MACRO Narrow").unwrap();
    format!("VERSION 5.8 ;\n{}", &CELLS[start..])
}

#[test]
fn a_pin_narrower_than_its_track_wire_is_reached_by_a_via_off_the_track() {
    let text = format!("{HEADER}{TRACKS}{NARROW}END DESIGN");
    let inputs = from_def(&text);
    assert!(findings(&inputs, Status::Inaccessible, "pin_inaccessible").is_empty());

    // The via's `Li` pad, 170 square, stays inside the pin for an origin of
    // y = 565..615; the `M1` tracks x = 700 and 980 keep it inside in x.
    let pin = terminal(&inputs, "n", "u1/A");
    assert_eq!(
        pin.access[0],
        Access {
            node: node(1, 700, 510),
            cost: 55,
            kind: AccessKind::Offset {
                via: 0,
                x: 700,
                y: 565
            },
            // The wire back to the node, then the `M1` pad of the via.
            shapes: vec![r(630, 440, 770, 635), r(615, 480, 785, 650)],
        }
    );
    for access in &pin.access {
        let AccessKind::Offset { via, x, y } = access.kind else {
            panic!("only off-track vias reach the pin: {access:?}");
        };
        assert_eq!(inputs.vias[via].name, "V1_VIA");
        assert!(x == 700 || x == 980, "{access:?}");
        assert!((565..=615).contains(&y), "{access:?}");
        assert_eq!(access.node.x, x, "the wire runs along the `M1` track");
        assert_eq!(access.cost, access.node.y.abs_diff(y));
    }

    let routing = inputs.route(&Options::default()).unwrap();
    assert!(routing.success, "{:?}", routing.findings);
    let mut design = def::parse(&text).unwrap();
    let mut wiring = flow::wiring(&inputs, &routing.routes).unwrap();
    design.nets[0].routes = wiring.remove(0);
    let segments: Vec<_> = design.nets[0]
        .routes
        .iter()
        .flat_map(|r| &r.segments)
        .collect();
    let off_track: Vec<_> = segments
        .iter()
        .flat_map(|s| &s.points)
        .filter(|p| !p.vias.is_empty() && (565..=615).contains(&(p.location.1 % 1360)))
        .collect();
    assert_eq!(off_track.len(), 2, "one via in each pin");
    for via in off_track {
        assert!(
            segments.iter().any(|s| s.layer == "M1"
                && s.points.len() == 2
                && s.points[1].location == via.location
                && s.points[0].location != via.location),
            "the access path must reach the via at {:?}",
            via.location
        );
    }
    let drawn = def_geometry(TECH, Some(&narrow_cells()), &design);
    assert_eq!(drawn.status(), check::Status::Pass, "{:?}", drawn.findings);

    let design = def::parse(&text).unwrap();
    let library = library(TECH);
    let routed = flow::route(&design, &library, &Default::default()).unwrap();
    let net = &routed.report.nets[0];
    assert!(net.vias >= 2, "{net:?}");

    let written = def::write(&routed.design).unwrap();
    let read_back = def::validate(&written, &library).unwrap();
    let map = LayerMap::parse_json(r#"{"Li":[1,0],"V1":[2,0],"M1":[3,0],"V2":[4,0],"M2":[5,0]}"#)
        .unwrap();
    let stream = gds::route_geometry(&read_back, &library, &map).unwrap();
    let report = gds::Report::new(&read_back, &stream, &stream.gdsii().unwrap());
    assert_eq!(report.vias as u64, net.vias);
    assert!(report.layers.contains(&((2, 0), 2)), "one V1 cut per pin");
}

#[test]
fn the_sparse_guided_flow_keeps_off_track_via_access() {
    // The same pins on a larger grid leave room to prune moves far from them.
    let header = HEADER.replace("( 3080 3400 )", "( 12000 13600 )");
    let tracks = TRACKS
        .replace("DO 10 STEP", "DO 40 STEP")
        .replace("DO 11 STEP", "DO 43 STEP")
        .replace("DO 5 STEP", "DO 20 STEP");
    let design = def::parse(&format!("{header}{tracks}{NARROW}END DESIGN")).unwrap();
    let library = library(TECH);
    let options = flow::Options::default();
    let whole = derive(&design, &library).unwrap();
    let guided = flow::guided_inputs(&design, &library, &options).unwrap();
    assert!(guided.inputs.counts.moves < whole.counts.moves);

    let routed = flow::route(&design, &library, &options).expect("both pin-layer pads are guided");
    assert_eq!(routed.report.nets[0].vias, 2, "one via in each pin");
    let drawn = def_geometry(TECH, Some(&narrow_cells()), &routed.design);
    assert_eq!(drawn.status(), check::Status::Pass, "{:?}", drawn.findings);
}

#[test]
fn an_off_track_via_clears_metal_above_and_stays_inside_the_pin() {
    // A blockage over the `M1` track x = 700 leaves the track x = 980.
    let blocked = from_def(&format!(
        "{HEADER}{TRACKS}{NARROW}BLOCKAGES 1 ; \
         - LAYER M1 RECT ( 650 0 ) ( 750 3400 ) ; END BLOCKAGES END DESIGN"
    ));
    let pin = terminal(&blocked, "n", "u1/A");
    assert!(!pin.access.is_empty());
    assert!(pin
        .access
        .iter()
        .all(|a| matches!(a.kind, AccessKind::Offset { x: 980, .. })));

    // A pin lower than the via's pad holds none.
    let design = def::parse(&format!("{HEADER}{TRACKS}{NARROW}END DESIGN")).unwrap();
    let mut short = library(TECH);
    let cells = CELLS.replace("RECT 0.42 0.48 1.12 0.70", "RECT 0.42 0.51 1.12 0.67");
    short.macros = lef::parse(&cells).unwrap().macros;
    let inputs = derive(&design, &short).unwrap();
    assert_eq!(
        findings(&inputs, Status::Inaccessible, "pin_inaccessible"),
        ["u1/A", "u2/A"]
    );
}

#[test]
fn a_split_pad_of_an_off_track_via_keeps_the_whole_pad_width() {
    let tech = TECH.replace(
        "WIDTH 0.14 ; SPACING 0.14 ;",
        "WIDTH 0.14 ; SPACINGTABLE PARALLELRUNLENGTH 0 WIDTH 0 0.14 WIDTH 0.3 0.28 ;",
    );
    let big = "RECT ( -0.25 -0.25 ) ( 0.25 0.25 )";
    let split = "RECT ( -0.25 -0.25 ) ( 0 0.25 ) ; LAYER M1 ; RECT ( 0 -0.25 ) ( 0.25 0.25 )";
    // The pad of the via at x = 700 ends at x = 450, 240 from the wire on
    // the track x = 140; the wider row asks for 280.
    for pad in [big, split] {
        let tech = tech.replace(
            "LAYER M1 ; RECT ( -0.085 -0.085 ) ( 0.085 0.085 )",
            &format!("LAYER M1 ; {pad}"),
        );
        let inputs = derive_from(&format!("{HEADER}{TRACKS}{NARROW}END DESIGN"), &tech).unwrap();
        let access = &terminal(&inputs, "n", "u1/A").access;
        let candidate = access
            .iter()
            .position(|a| matches!(a.kind, AccessKind::Offset { x: 700, .. }))
            .expect("a via on the track x = 700");
        let id = AccessId {
            net: 0,
            terminal: 0,
            candidate,
        };
        let pair = [wire(1, 140, 510, 140, 850), Move::Access(id)];
        assert!(inputs.conflicts.contains(&pair), "{pad}");
    }
}

/// [`TECH`] with a generator for vias from `Li` to `M1`, and a DEF via of it
/// whose pads are 170 by 171, so their edges fall between database units.
fn generated_narrow(pin: &str) -> (String, lef::Technology) {
    let tech = TECH.replace(
        "END LIBRARY",
        "VIARULE G GENERATE LAYER Li ; ENCLOSURE 0.03 0.03 ; LAYER M1 ; ENCLOSURE 0.03 0.03 ; \
         LAYER V1 ; RECT ( -0.04 -0.04 ) ( 0.04 0.041 ) ; SPACING 0.25 BY 0.25 ; END G\n\
         END LIBRARY",
    );
    let mut library = library(&tech);
    let cells = CELLS.replace("RECT 0.42 0.48 1.12 0.70", pin);
    library.macros = lef::parse(&cells).unwrap().macros;
    let design = format!(
        "{HEADER}{TRACKS}VIAS 1 ; - g + VIARULE G + CUTSIZE 80 81 + LAYERS Li V1 M1 \
         + CUTSPACING 170 170 + ENCLOSURE 45 45 45 45 ; END VIAS {NARROW}END DESIGN"
    );
    (design, library)
}

#[test]
fn a_pad_with_no_whole_unit_origin_inside_the_pin_is_skipped() {
    // Height 171 holds the pad only at y = 565.5: the next definition serves.
    let (design, library) = generated_narrow("RECT 0.42 0.48 1.12 0.651");
    let inputs = derive(&def::parse(&design).unwrap(), &library).unwrap();
    assert!(inputs.findings.is_empty(), "{:?}", inputs.findings);
    assert!(inputs.vias.iter().any(|via| via.name == "g"));
    let access = &terminal(&inputs, "n", "u1/A").access;
    assert!(!access.is_empty());
    for a in access {
        let AccessKind::Offset { via, .. } = a.kind else {
            panic!("only off-track vias reach the pin: {a:?}");
        };
        assert_eq!(inputs.vias[via].name, "V1_VIA");
    }
}

#[test]
fn an_off_track_via_with_half_unit_pads_is_written_by_reference() {
    let (text, mut library) = generated_narrow("RECT 0.42 0.48 1.12 0.70");
    // Leave the generated via as the only one from `Li`.
    library.vias.retain(|via| via.name != "V1_VIA");
    let inputs = derive(&def::parse(&text).unwrap(), &library).unwrap();
    let routing = inputs.route(&Options::default()).unwrap();
    assert!(routing.success, "{:?}", routing.findings);
    assert_eq!(routing.vias, 2, "one via in each pin");
    for m in routing.routes.iter().flatten() {
        if let Move::Access(id) = *m {
            let kind = inputs.access(id).unwrap().kind;
            let AccessKind::Offset { via, .. } = kind else {
                panic!("an off-track via: {kind:?}");
            };
            assert_eq!(inputs.vias[via].name, "g");
        }
    }
    flow::wiring(&inputs, &routing.routes).expect("the stubs are on whole units");
}

#[test]
fn a_layer_guide_must_admit_the_pin_layer_pad_of_an_off_track_via() {
    let inputs = from_def(&format!("{HEADER}{TRACKS}{NARROW}END DESIGN"));
    let die = Rect {
        x0: 0,
        y0: 0,
        x1: 3080,
        y1: 3400,
    };
    let upper = inputs
        .route_guided(&[vec![(1, die)]], &Options::default())
        .unwrap();
    assert!(!upper.success);
    assert_eq!(upper.vias, 0);
    let both = inputs
        .route_guided(&[vec![(0, die), (1, die)]], &Options::default())
        .unwrap();
    assert!(both.success, "{:?}", both.findings);
    assert_eq!(both.vias, 2);
}
