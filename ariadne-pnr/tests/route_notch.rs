//! Filling the notch between two shapes of one net (#315), on an original
//! library: two narrow `M2` pads of one net, 130 DBU apart.

use ariadne_pnr::def;
use ariadne_pnr::lef;
use ariadne_pnr::route::detailed::{self, Rect};
use ariadne_pnr::route::{flow, inputs};

/// `M2` spacing of 160 DBU, 280 beside metal 100 DBU wide or wider.
const WIDE_RULE: &str = "SPACINGTABLE PARALLELRUNLENGTH 0.0 WIDTH 0.0 0.16 WIDTH 0.10 0.28 ;";
const ONE_RULE: &str = "SPACING 0.16 ;";

fn library(m2: &str) -> String {
    format!(
        "VERSION 5.8 ;
UNITS DATABASE MICRONS 1000 ; END UNITS
LAYER M1 TYPE ROUTING ; DIRECTION HORIZONTAL ; PITCH 0.50 ; WIDTH 0.02 ; SPACING 0.02 ; END M1
LAYER C TYPE CUT ; SPACING 0.01 ; ENCLOSURE 0 0 ; END C
LAYER M2 TYPE ROUTING ; DIRECTION VERTICAL ; PITCH 0.15 ; WIDTH 0.02 ;
{m2} END M2
LAYER D TYPE CUT ; SPACING 0.01 ; ENCLOSURE 0 0 ; END D
LAYER M3 TYPE ROUTING ; DIRECTION HORIZONTAL ; PITCH 0.50 ; WIDTH 0.02 ; SPACING 0.005 ; END M3
VIA V DEFAULT
 LAYER M1 ; RECT -0.01 -0.01 0.01 0.01 ;
 LAYER C ; RECT -0.005 -0.005 0.005 0.005 ;
 LAYER M2 ; RECT -0.01 -0.2 0.01 0.2 ;
END V
VIA W DEFAULT
 LAYER M2 ; RECT -0.01 -0.2 0.01 0.2 ;
 LAYER D ; RECT -0.005 -0.005 0.005 0.005 ;
 LAYER M3 ; RECT -0.01 -0.01 0.01 0.01 ;
END W
END LIBRARY"
    )
}

fn lef(m2: &str) -> lef::Technology {
    lef::parse(&library(m2)).expect("the LEF reads")
}

/// The design, with or without an `M2` blockage 210 DBU beyond the notch.
fn design(blocked: bool) -> def::Design {
    let (count, blockage) = if blocked {
        (2, "- LAYER M2 RECT ( 1350 900 ) ( 1370 1100 ) ;")
    } else {
        (1, "")
    };
    let text = format!(
        "VERSION 5.8 ; DESIGN t ; UNITS DISTANCE MICRONS 1000 ;
DIEAREA ( 0 0 ) ( 3000 2500 ) ;
GCELLGRID X 0 DO 2 STEP 3000 ; GCELLGRID Y 0 DO 2 STEP 2500 ;
TRACKS Y 1000 DO 1 STEP 500 LAYER M1 M3 ;
TRACKS X 1000 DO 2 STEP 150 LAYER M2 ;
PINS 3 ;
- p + NET n + LAYER M3 ( -10 -10 ) ( 10 10 ) + PLACED ( 1000 1000 ) N ;
- q + NET n + LAYER M3 ( -10 -10 ) ( 10 10 ) + PLACED ( 1150 1000 ) N ;
- r + NET n + LAYER M1 ( -10 -10 ) ( 10 10 ) + PLACED ( 1000 1000 ) N ;
END PINS
BLOCKAGES {count} ; - LAYER M3 RECT ( 1060 900 ) ( 1090 1100 ) ; {blockage} END BLOCKAGES
NETS 1 ; - n ( PIN p ) ( PIN q ) ( PIN r ) ; END NETS
END DESIGN"
    );
    def::parse(&text).expect("the DEF reads")
}

const FILL: &str = "( 1010 800 0 ) RECT ( 0 0 130 400 )";

#[test]
fn a_legal_notch_is_drawn_as_a_rectangle() {
    let routed = flow::route(&design(false), &lef(ONE_RULE), &flow::Options::default())
        .expect("the design routes");
    let text = def::write(&routed.design).expect("the DEF writes");
    assert!(text.contains(FILL), "{text}");
}

#[test]
fn a_fill_too_wide_for_the_clearance_beside_it_is_not_drawn() {
    match flow::route(&design(true), &lef(WIDE_RULE), &flow::Options::default()) {
        Ok(routed) => {
            let text = def::write(&routed.design).expect("the DEF writes");
            assert!(!text.contains(FILL), "{text}");
        }
        Err(flow::Error::Unrouted { .. }) => {}
        Err(other) => panic!("{other:?}"),
    }
}

#[test]
fn joined_pads_take_the_spacing_tier_of_the_whole_conductor() {
    let lib = lef(&WIDE_RULE.replace("WIDTH 0.10", "WIDTH 0.15"));
    let route = |shield_x| {
        let text = def::write(&design(false)).unwrap().replace(
            "END DESIGN",
            &format!("SPECIALNETS 1 ; - shield + FIXED M2 20 ( {shield_x} 900 0 ) ( {shield_x} 1100 0 ) ; END SPECIALNETS\nEND DESIGN"),
        );
        flow::route(&def::parse(&text).unwrap(), &lib, &flow::Options::default())
    };
    // The 130-wide fill and two 20-wide pads form 170-wide metal ending at
    // x=1160. The shield's left edge must be at least 280 DBU beyond it.
    for x in [1360, 1449] {
        assert!(
            matches!(route(x), Err(flow::Error::Unrouted { .. })),
            "shield at {x}"
        );
    }
    let clear = route(1450).expect("exactly 280 DBU of clearance");
    assert!(def::write(&clear.design).unwrap().contains(FILL));
}

#[test]
fn spacing_includes_the_other_nets_selected_wire() {
    let lib = lef(&WIDE_RULE.replace("WIDTH 0.10", "WIDTH 0.15"));
    let search = |x: i64| {
        let text = def::write(&design(false))
            .unwrap()
            .replace(
                "PINS 3 ;",
                &format!(
                    "TRACKS Y 400 DO 2 STEP 1200 LAYER M1 M3 ;\n\
                 TRACKS X {x} DO 1 STEP 150 LAYER M2 ;\nPINS 5 ;\n\
                 - lo + NET s + LAYER M2 ( -10 -10 ) ( 10 10 ) + PLACED ( {x} 400 ) N ;\n\
                 - hi + NET s + LAYER M2 ( -10 -10 ) ( 10 10 ) + PLACED ( {x} 1600 ) N ;"
                ),
            )
            .replace("NETS 1 ;", "NETS 2 ;")
            .replace("END NETS", "- s ( PIN lo ) ( PIN hi ) ;\nEND NETS");
        let inputs = inputs::derive(&def::parse(&text).unwrap(), &lib).unwrap();
        let row = Rect {
            x0: 0,
            x1: 1160,
            y0: 800,
            y1: 1200,
        };
        let column = Rect {
            x0: x - 10,
            x1: x + 10,
            y0: 390,
            y1: 1610,
        };
        let mut guides = [vec![(0, row), (1, row), (2, row)], vec![(1, column)]];
        for (net, guide) in inputs.nets.iter().zip(&mut guides) {
            // A guide must include every access node. A point outside the
            // row or column admits the node without opening a wire to it.
            for access in net.terminals.iter().flat_map(|terminal| &terminal.access) {
                let node = access.node;
                guide.push((
                    node.layer,
                    Rect {
                        x0: node.x,
                        x1: node.x,
                        y0: node.y,
                        y1: node.y,
                    },
                ));
            }
        }
        inputs
            .route_guided(
                &guides,
                &detailed::Options {
                    max_iterations: 1,
                    ..Default::default()
                },
            )
            .unwrap()
    };
    // Both pins of s clear the notch even at the wide tier. Its M2 wire
    // passes the pads between the pins.
    let close = search(1360);
    assert!(
        close
            .findings
            .contains(&detailed::Finding::SameNetSpacingUnverified { net: 0, layer: 1 }),
        "{:?}",
        close.findings
    );
    assert!(close.notch_fills.is_empty());
    let clear = search(1450);
    assert!(clear.success, "{:?}", clear.findings);
    assert_eq!(clear.notch_fills.len(), 1);
}

#[test]
fn a_fill_outside_the_layer_guide_is_not_accepted() {
    let inputs = inputs::derive(&design(false), &lef(ONE_RULE)).expect("inputs derive");
    let rect = |x0, x1| Rect {
        x0,
        y0: 0,
        x1,
        y1: 2500,
    };
    let route = |strips: &[Rect]| {
        let mut guide = vec![(0, rect(0, 3000)), (2, rect(0, 3000))];
        guide.extend(strips.iter().map(|&strip| (1, strip)));
        let options = detailed::Options {
            expansion: 0,
            ..detailed::Options::default()
        };
        inputs
            .route_guided(&[guide], &options)
            .expect("the search runs")
    };
    let whole = route(&[rect(990, 1160)]);
    assert!(whole.success, "{:?}", whole.findings);
    let written = |mut wires: Vec<Vec<def::Route>>| {
        let mut output = design(false);
        output.nets[0].routes = wires.remove(0);
        def::write(&output).unwrap()
    };
    let wires = flow::routed_wiring(&inputs, &whole).unwrap();
    assert!(written(wires).contains(FILL));
    // The two strips leave the gap between the pads outside the guide.
    let split = route(&[rect(990, 1010), rect(1140, 1160)]);
    assert!(split
        .findings
        .contains(&detailed::Finding::SameNetSpacingUnverified { net: 0, layer: 1 }));
    assert_eq!(
        whole.routes, split.routes,
        "the guides differ only across the notch"
    );
    let wires = flow::routed_wiring(&inputs, &split).unwrap();
    assert!(!written(wires).contains(FILL));
    // The moves-only interface has no accepted fills to draw.
    assert!(!written(flow::wiring(&inputs, &split.routes).unwrap()).contains(FILL));
}

#[test]
fn a_wire_continuing_past_a_filled_pad_does_not_make_a_second_notch() {
    // The fourth layer supplies stops on the outgoing M2 wire. Its narrow
    // tiles meet the pad around the corner of the proposed 90-DBU fill.
    let fourth_layer = "LAYER M4 TYPE ROUTING ; DIRECTION HORIZONTAL ; PITCH 0.15 ;
        WIDTH 0.02 ; SPACING 0.02 ; END M4";
    let source = library("SPACING 0.10 ;")
        .replace("VIA V DEFAULT", &format!("{fourth_layer}\nVIA V DEFAULT"))
        .replace("-0.01 -0.2 0.01 0.2", "-0.03 -0.2 0.03 0.2");
    let lib = lef::parse(&source).unwrap();
    let pin = "- s + NET n + LAYER M2 ( -10 -10 ) ( 10 10 ) + PLACED ( 1000 1550 ) N ;";
    let source = def::write(&design(false))
        .unwrap()
        .replace(
            "PINS 3 ;",
            &format!("TRACKS Y 1250 DO 3 STEP 150 LAYER M4 ;\nPINS 4 ;\n{pin}"),
        )
        .replace("( PIN r )", "( PIN r ) ( PIN s )");
    let routed = flow::route(
        &def::parse(&source).unwrap(),
        &lib,
        &flow::Options::default(),
    )
    .unwrap();
    assert_eq!(routed.report.nets[0].terminals, 4);
    let text = def::write(&routed.design).unwrap();
    assert!(
        text.contains("( 1030 800 0 ) RECT ( 0 0 90 400 )"),
        "{text}"
    );
}
