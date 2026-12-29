//! The fixtures of the clock-tree tests: the cell library under
//! `fixtures/cts`, designs built from it in memory, and the electrical data
//! of a request. The cell library is written for these tests; no cell comes
//! from a PDK. Every signal pin is a 0.15 micron square on M1 whose centre
//! is a round number of DBU at 1000 DBU per micron, so a pin centre is easy
//! to state by hand.
#![allow(dead_code)]
use ariadne_pnr::cts::buffer::{BufferCell, Request};
use ariadne_pnr::cts::Wire;
use ariadne_pnr::def::{
    Component, Connection, Design, DieArea, Net, Orientation, Pin, PinDirection, PinShape,
    Placement, Port, Position, Row, RowRepeat,
};
use ariadne_pnr::geometry::DbuScale;
use ariadne_pnr::lef::{self, Technology};
use std::collections::HashMap;

/// The database units per micron of the fixture.
pub const DBU: i64 = 1000;
/// The width of a site and the height of a row, in DBU.
pub const SITE: i64 = 500;
pub const ROW: i64 = 2000;
/// The sites of each row of the die.
pub const SITES: i64 = 80;

pub const TECHNOLOGY: &str = include_str!("../fixtures/cts/technology.lef");
pub const MACROS: &str = include_str!("../fixtures/cts/macros.lef");
pub const DESIGN: &str = include_str!("../fixtures/cts/design.def");

/// The technology with the cell library loaded.
pub fn library() -> Technology {
    let mut library = lef::parse(TECHNOLOGY).unwrap();
    lef::load_cells(MACROS, &mut library).unwrap();
    library
}

/// The committed design, validated against the library.
pub fn fixture() -> Design {
    ariadne_pnr::def::validate(DESIGN, &library()).unwrap()
}

/// The centre of `pin` of `cell` placed with `N` at `at`, in DBU, by hand
/// from the rectangles of the library.
pub fn pin_center(cell: &str, pin: &str, at: (i64, i64)) -> (i64, i64) {
    let (x, y) = match (cell, pin) {
        ("CtsBuf" | "CtsBufStrong", "A") | ("CtsFF", "CK") | ("CtsFFL", "CK") | ("CtsDrv", "A") => {
            (250, 1000)
        }
        ("CtsBuf" | "CtsBufStrong", "Z") | ("CtsDrv", "CK") => (750, 1000),
        ("CtsFF", "D") => (1000, 1500),
        ("CtsFFL", "D") => (1500, 1500),
        ("CtsFF", "Q") => (1750, 1000),
        ("CtsFFL", "Q") => (2750, 1000),
        _ => panic!("no such pin"),
    };
    (at.0 + x, at.1 + y)
}

/// A `CtsBuf` that may be inserted, with its limit, input capacitance, drive
/// resistance and intrinsic delay.
pub fn buffer(limit: f64, capacitance: f64, resistance: f64, delay: f64) -> BufferCell {
    BufferCell {
        cell: "CtsBuf".to_owned(),
        input: "A".to_owned(),
        output: "Z".to_owned(),
        input_capacitance_ff: capacitance,
        drive_resistance_ohm: resistance,
        intrinsic_delay_fs: delay,
        max_load_ff: limit,
        slew: None,
    }
}

/// A separate LEF master for the stronger drive model.
pub fn strong_buffer(limit: f64, capacitance: f64, resistance: f64, delay: f64) -> BufferCell {
    BufferCell {
        cell: "CtsBufStrong".to_owned(),
        ..buffer(limit, capacitance, resistance, delay)
    }
}

/// A request for `net` over `buffers`, every clock pin of a `CtsFF` having
/// the capacitance `sink` in fF.
pub fn request(net: &str, wire: Wire, buffers: Vec<BufferCell>, sink: f64) -> Request {
    Request {
        net: net.to_owned(),
        wire,
        buffers,
        pin_capacitance_ff: [(("CtsFF".to_owned(), "CK".to_owned()), sink)]
            .into_iter()
            .collect(),
        port_capacitance_ff: HashMap::new(),
        max_transition_ps: None,
        source_slew: None,
    }
}

/// A `PLACED` cell of the fixture, oriented `N`.
pub fn cell(name: &str, model: &str, at: (i64, i64)) -> Component {
    Component {
        name: name.into(),
        model: model.into(),
        placement: Placement::Placed(Position {
            location: at,
            orientation: Orientation::N,
        }),
        options: Default::default(),
    }
}

/// A `FIXED` cell of the fixture, oriented `N`.
pub fn fixed(name: &str, model: &str, at: (i64, i64)) -> Component {
    Component {
        placement: Placement::Fixed(Position {
            location: at,
            orientation: Orientation::N,
        }),
        ..cell(name, model, at)
    }
}

/// An `INPUT` top-level pin `name` of the net `name`: a 100 by 100 DBU
/// square whose offset from its fixed placement `at` centres it there.
pub fn input(name: &str, at: (i64, i64)) -> Pin {
    port(name, at, PinDirection::Input)
}

/// An `OUTPUT` top-level pin, as [`input`].
pub fn output(name: &str, at: (i64, i64)) -> Pin {
    port(name, at, PinDirection::Output)
}

fn port(name: &str, at: (i64, i64), direction: PinDirection) -> Pin {
    Pin {
        name: name.into(),
        net: name.into(),
        special: false,
        direction: Some(direction),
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

pub fn comp(component: &str, pin: &str) -> Connection {
    Connection::Component {
        component: component.into(),
        pin: pin.into(),
    }
}

/// The `( * pin )` connection that reaches `pin` on every instance whose
/// cell declares it.
pub fn wildcard(pin: &str) -> Connection {
    comp("*", pin)
}

pub fn pin(name: &str) -> Connection {
    Connection::Pin(name.into())
}

pub fn net(name: &str, connections: Vec<Connection>) -> Net {
    Net {
        name: name.into(),
        connections,
        purpose: None,
        non_default_rule: None,
        routes: vec![],
    }
}

/// The two wildcard supply nets of a design whose instances a new buffer
/// joins.
pub fn supplies() -> Vec<Net> {
    vec![
        net("vdd", vec![wildcard("VPWR")]),
        net("vss", vec![wildcard("VGND")]),
    ]
}

/// A design on a die `rows` rows of [`SITES`] sites, with alternating row
/// orientations so each boundary carries the same supply on both sides.
pub fn design(
    name: &str,
    rows: usize,
    components: Vec<Component>,
    pins: Vec<Pin>,
    nets: Vec<Net>,
) -> Design {
    sized(name, rows, SITES, components, pins, nets)
}

/// [`design`] on a die of `sites` sites per row.
pub fn sized(
    name: &str,
    rows: usize,
    sites: i64,
    mut components: Vec<Component>,
    pins: Vec<Pin>,
    nets: Vec<Net>,
) -> Design {
    let row_orientation = |row| {
        if row % 2 == 0 {
            Orientation::N
        } else {
            Orientation::FS
        }
    };
    for component in &mut components {
        if let Placement::Placed(at) | Placement::Fixed(at) = &mut component.placement {
            at.orientation = row_orientation(at.location.1.div_euclid(ROW));
        }
    }
    Design {
        divider_char: '/',
        busbit_chars: ('[', ']'),
        name: name.into(),
        scale: Some(DbuScale::new(DBU).unwrap()),
        die_area: Some(DieArea {
            points: vec![(0, 0), (sites * SITE, rows as i64 * ROW)],
        }),
        rows: (0..rows)
            .map(|row| Row {
                name: format!("row{row}"),
                site: "CtsSite".into(),
                origin: (0, row as i64 * ROW),
                orientation: row_orientation(row as i64),
                repeat: Some(RowRepeat {
                    count: (sites, 1),
                    step: Some((SITE, 0)),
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
        special_nets: supplies(),
        net_order: vec![],
    }
}

/// Where a component is placed, in DBU.
pub fn at(design: &Design, name: &str) -> (i64, i64) {
    let component = design
        .components
        .iter()
        .find(|entry| entry.name == name)
        .unwrap_or_else(|| panic!("{name} is a component"));
    match component.placement {
        Placement::Placed(at) | Placement::Fixed(at) | Placement::Cover(at) => at.location,
        Placement::Unplaced => panic!("{name} is not placed"),
    }
}

/// The spellings of the connections of `net`, sorted.
pub fn connections(design: &Design, net: &str) -> Vec<String> {
    let mut found: Vec<String> = design
        .nets
        .iter()
        .chain(&design.special_nets)
        .find(|entry| entry.name == net)
        .unwrap_or_else(|| panic!("{net} is a net"))
        .connections
        .iter()
        .map(|connection| match connection {
            Connection::Component { component, pin } => format!("{component}/{pin}"),
            Connection::Pin(name) => name.clone(),
        })
        .collect();
    found.sort();
    found
}
