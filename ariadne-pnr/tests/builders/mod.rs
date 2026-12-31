//! The DEF object builders shared by the fixtures of the clock-tree and
//! repair tests. A test target that loads either fixture declares this module
//! at its root.
use ariadne_pnr::def::{
    Component, Connection, Net, Orientation, Pin, PinDirection, PinShape, Placement, Port, Position,
};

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
