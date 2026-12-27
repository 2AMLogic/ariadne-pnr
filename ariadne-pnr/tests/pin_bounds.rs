//! The top-level pin box that the metrics and the workbench share.

use ariadne_pnr::def::{self, Pin, Placement};
use ariadne_pnr::metrics::pin_bounds;

/// A pin with two ports: a rectangle turned a quarter turn (`W`) and a
/// triangle mirrored (`FN`), each about its own location.
fn two_port_pin() -> Pin {
    let design = def::parse(
        "VERSION 5.8 ;
DESIGN t ;
UNITS DISTANCE MICRONS 1000 ;
PINS 1 ;
- p + NET n
  + PORT + LAYER M1 ( -10 -20 ) ( 30 40 ) + PLACED ( 1000 2000 ) W
  + PORT + POLYGON M1 ( 0 0 ) ( 7 0 ) ( 7 7 ) + FIXED ( 500 2500 ) FN ;
END PINS
END DESIGN
",
    )
    .unwrap();
    design.pins[0].clone()
}

#[test]
fn the_box_unites_ports_in_different_orientations() {
    // W maps (x, y) to (-y, x): the rectangle is (960, 1990) to (1020, 2030).
    // FN maps (x, y) to (-x, y): the triangle is (493, 2500) to (500, 2507).
    assert_eq!(pin_bounds(&two_port_pin()), Ok([493, 1990, 1020, 2507]));
}

#[test]
fn a_pin_with_an_unplaced_port_has_no_box() {
    let mut pin = two_port_pin();
    pin.ports[1].placement = Placement::Unplaced;
    assert_eq!(pin_bounds(&pin), Err("a port of this pin is not placed"));
}

#[test]
fn a_pin_with_a_shapeless_port_has_no_box() {
    let mut pin = two_port_pin();
    pin.ports[1].shapes.clear();
    assert_eq!(pin_bounds(&pin), Err("a port of this pin has no shape"));
}

#[test]
fn a_pin_without_ports_has_no_box() {
    let mut pin = two_port_pin();
    pin.ports.clear();
    assert_eq!(pin_bounds(&pin), Err("the pin has no port geometry"));
}

#[test]
fn a_port_of_only_an_empty_polygon_has_no_box() {
    // DEF reads no polygon of fewer than three points: built by hand.
    let mut pin = two_port_pin();
    pin.ports[0].shapes = vec![def::PinShape::Polygon {
        layer: "M1".into(),
        rule: None,
        points: vec![],
    }];
    assert_eq!(pin_bounds(&pin), Err("a port of this pin has no shape"));
}
