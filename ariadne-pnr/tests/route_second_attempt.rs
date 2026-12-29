//! The second attempt of the routing flow (#315), on an original library with
//! the pitches of a SKY130 standard-cell row. Its cell has three narrow `li1`
//! pins side by side that no `li1` track crosses, between obstructions that
//! leave `li1` no way out of the cell: the pins share one `met1` track, and a
//! net can change row only on `met2`.

#[path = "route/guide_containment.rs"]
mod guide_containment;

use ariadne_pnr::def;
use ariadne_pnr::lef;
use ariadne_pnr::route::flow::{self, Options};

const LEF: &str = "VERSION 5.8 ;
UNITS DATABASE MICRONS 1000 ; END UNITS
MANUFACTURINGGRID 0.005 ;
LAYER li1 TYPE ROUTING ; DIRECTION VERTICAL ; PITCH 0.46 ; OFFSET 0.23 ; WIDTH 0.17 ; SPACING 0.17 ; END li1
LAYER mcon TYPE CUT ; SPACING 0.19 ; ENCLOSURE 0 0 ; END mcon
LAYER met1 TYPE ROUTING ; DIRECTION HORIZONTAL ; PITCH 0.34 ; OFFSET 0.17 ; WIDTH 0.14 ; SPACING 0.14 ; END met1
LAYER via TYPE CUT ; SPACING 0.17 ; ENCLOSURE 0.055 0.055 ; END via
LAYER met2 TYPE ROUTING ; DIRECTION VERTICAL ; PITCH 0.46 ; OFFSET 0.23 ; WIDTH 0.14 ; SPACING 0.14 ; END met2
VIA L1M1 DEFAULT
  LAYER li1 ; RECT -0.085 -0.085 0.085 0.085 ;
  LAYER mcon ; RECT -0.085 -0.085 0.085 0.085 ;
  LAYER met1 ; RECT -0.145 -0.115 0.145 0.115 ;
END L1M1
VIA M1M2 DEFAULT
  LAYER met1 ; RECT -0.16 -0.13 0.16 0.13 ;
  LAYER via ; RECT -0.075 -0.075 0.075 0.075 ;
  LAYER met2 ; RECT -0.13 -0.16 0.13 0.16 ;
END M1M2
SITE unit CLASS CORE ; SIZE 0.46 BY 2.72 ; END unit
MACRO three
  CLASS CORE ; ORIGIN 0 0 ; SIZE 3.68 BY 2.72 ; SITE unit ;
  PIN a DIRECTION INPUT ; USE SIGNAL ; PORT LAYER li1 ; RECT 1.655 1.000 1.965 1.330 ; END END a
  PIN b DIRECTION INPUT ; USE SIGNAL ; PORT LAYER li1 ; RECT 2.135 1.000 2.445 1.330 ; END END b
  PIN c DIRECTION INPUT ; USE SIGNAL ; PORT LAYER li1 ; RECT 2.615 1.000 2.925 1.330 ; END END c
  OBS
    LAYER li1 ;
      RECT 0.000 0.000 1.485 2.720 ;
      RECT 3.095 0.000 3.680 2.720 ;
      RECT 1.485 0.000 3.095 0.830 ;
      RECT 1.485 1.500 3.095 2.720 ;
  END
END three
END LIBRARY";

const DEF: &str = "VERSION 5.8 ; DESIGN t ; UNITS DISTANCE MICRONS 1000 ;
DIEAREA ( 0 0 ) ( 14720 16320 ) ;
GCELLGRID X 0 DO 9 STEP 1840 ; GCELLGRID Y 0 DO 7 STEP 2720 ;
TRACKS X 230 DO 32 STEP 460 LAYER li1 ; TRACKS Y 170 DO 48 STEP 340 LAYER met1 ;
TRACKS X 230 DO 32 STEP 460 LAYER met2 ;
COMPONENTS 2 ;
- u1 three + PLACED ( 1840 2720 ) N ;
- u2 three + PLACED ( 8280 10880 ) N ;
END COMPONENTS
NETS 3 ;
- x ( u1 a ) ( u2 a ) ;
- y ( u1 b ) ( u2 b ) ;
- z ( u1 c ) ( u2 c ) ;
END NETS
END DESIGN";

#[test]
fn narrow_neighbouring_pins_in_a_closed_row_are_routed_by_the_second_attempt() {
    let library = lef::parse(LEF).expect("the LEF reads");
    let design = def::parse(DEF).expect("the DEF reads");
    let route = || flow::route(&design, &library, &Options::default()).expect("the design routes");
    let (first, second) = (route(), route());
    let text = def::write(&first.design).expect("the DEF writes");
    assert_eq!(text, def::write(&second.design).expect("the DEF writes"));
    assert_eq!(first.report.to_json(), second.report.to_json());
    assert!(first.design.nets.iter().all(|net| !net.routes.is_empty()));
    guide_containment::check(&first, &design, &library);
    // Only `met2` changes row here.
    assert!(text.contains("met2"), "{text}");
}

/// The second attempt's pin tracks can take away the only access of a pin:
/// the net must not be left out of a successful result.
#[test]
fn a_net_the_second_attempt_cannot_reach_is_not_dropped() {
    let text = DEF
        .replace(
            "COMPONENTS 2 ;",
            "TRACKS X 3660 DO 1 STEP 460 LAYER met2 ;\nCOMPONENTS 2 ;",
        )
        .replace(
            "NETS 3 ;",
            "PINS 2 ;
- p + NET zz + LAYER met1 ( -160 -130 ) ( 160 130 ) + PLACED ( 3660 8500 ) N ;
- q + NET zz + LAYER met2 ( -70 -70 ) ( 70 70 ) + PLACED ( 3660 6630 ) N ;
END PINS
BLOCKAGES 2 ;
- LAYER met1 RECT ( 3100 8080 ) ( 4200 8210 ) ;
- LAYER met1 RECT ( 3100 8790 ) ( 4200 8920 ) ;
END BLOCKAGES
NETS 4 ;",
        )
        .replace("END NETS", "- zz ( PIN p ) ( PIN q ) ;\nEND NETS");
    let library = lef::parse(LEF).expect("the LEF reads");
    let design = def::parse(&text).expect("the DEF reads");
    match flow::route(&design, &library, &Options::default()) {
        Ok(routed) => assert!(routed.design.nets.iter().all(|net| !net.routes.is_empty())),
        Err(flow::Error::Unrouted { left_out, .. }) => assert_eq!(left_out, ["zz"]),
        Err(other) => panic!("{other:?}"),
    }
}
