//! Filling the notch between two shapes of one net (#315), on an original
//! library: two narrow `M2` pads of one net, 130 DBU apart.

use ariadne_pnr::def;
use ariadne_pnr::lef;
use ariadne_pnr::route::detailed::{self, Rect};
use ariadne_pnr::route::{flow, inputs};

/// `M2` spacing of 160 DBU, 280 beside metal 100 DBU wide or wider.
const WIDE_RULE: &str = "SPACINGTABLE PARALLELRUNLENGTH 0.0 WIDTH 0.0 0.16 WIDTH 0.10 0.28 ;";
const ONE_RULE: &str = "SPACING 0.16 ;";

fn lef(m2: &str) -> lef::Technology {
    let text = format!(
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
    );
    lef::parse(&text).expect("the LEF reads")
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
    let wires = flow::wiring(&inputs, &whole.routes).expect("whole units");
    assert!(
        format!("{wires:?}").contains("[0, 0, 130, 400]"),
        "{wires:?}"
    );
    // The two strips leave the gap between the pads outside the guide.
    let split = route(&[rect(990, 1010), rect(1140, 1160)]);
    assert!(!split.success);
}
