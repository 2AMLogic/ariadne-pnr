//! The fixtures of the repair tests: an original cell library, the designs
//! built from it on one die, and what the tests compute by hand from them.
//! The cell library is written for these tests; no cell comes from a PDK.
//! The guidance documents under `fixtures/repair` are written in the shape
//! of the Chronos guidance export and name the nets of the designs here.
//! Each test target uses its own part of them.
#![allow(dead_code)]
use ariadne_pnr::def::{
    Component, Connection, Design, DieArea, Net, Orientation, Pin, PinDirection, PinShape,
    Placement, Port, Position, Row, RowRepeat,
};
use ariadne_pnr::geometry::DbuScale;
use ariadne_pnr::lef::{self, Technology};
use ariadne_pnr::repair::RepairOptions;
use std::collections::HashMap;

/// The database units per micron of every fixture.
pub const DBU: i64 = 1000;
/// The width of a site, and the height of a row, in DBU.
pub const SITE: i64 = 200;
pub const ROW: i64 = 2000;
/// The sites of each of the five rows.
pub const SITES: i64 = 200;
/// The capacitance of a wire per DBU, in fF.
pub const WIRE: f64 = 0.0001;
/// The longest branch a net may have, in DBU.
pub const MAX_WIRE: f64 = 10_000.0;

/// A cell of [`CELLS`]: name, width in microns and signal pins.
pub type CellSpec = (
    &'static str,
    f64,
    &'static [(&'static str, &'static str, f64, f64)],
);

/// One cell of the fixture: its signal pins by name, direction and the
/// centre of their rectangle, in microns, oriented `N`.
pub const CELLS: &[CellSpec] = &[
    (
        "RBUF_1",
        1.0,
        &[("A", "INPUT", 0.175, 0.975), ("Z", "OUTPUT", 0.825, 0.975)],
    ),
    (
        "RBUF_2",
        1.0,
        &[("A", "INPUT", 0.175, 0.975), ("Z", "OUTPUT", 0.825, 0.975)],
    ),
    (
        "RBUF_4",
        1.0,
        &[("A", "INPUT", 0.175, 0.975), ("Z", "OUTPUT", 0.825, 0.975)],
    ),
    (
        "RBUF_W",
        1.4,
        &[("A", "INPUT", 0.175, 0.975), ("Z", "OUTPUT", 0.825, 0.975)],
    ),
    (
        "RBUF_T",
        1.0,
        &[
            ("A", "INPUT", 0.175, 0.975),
            ("Z", "OUTPUT TRISTATE", 0.825, 0.975),
            ("EN", "INPUT", 0.475, 0.975),
        ],
    ),
    (
        "RMIX_1",
        1.0,
        &[("A", "OUTPUT", 0.175, 0.975), ("Z", "INPUT", 0.825, 0.975)],
    ),
    // A buffer's footprint without its output: not a stand-in.
    ("RHALF_1", 1.0, &[("A", "INPUT", 0.175, 0.975)]),
    (
        "RINV_1",
        1.0,
        &[("A", "INPUT", 0.175, 0.975), ("ZN", "OUTPUT", 0.825, 0.975)],
    ),
    (
        "RNAND2_1",
        1.4,
        &[
            ("A", "INPUT", 0.175, 0.975),
            ("B", "INPUT", 0.375, 0.975),
            ("Y", "OUTPUT", 1.225, 0.975),
        ],
    ),
    (
        "RDFF_1",
        2.0,
        &[
            ("D", "INPUT", 0.175, 0.975),
            ("CK", "INPUT", 0.475, 0.975),
            ("Q", "OUTPUT", 1.825, 0.975),
        ],
    ),
];

/// The LEF of the fixture: the site, and every cell of [`CELLS`] with its
/// signal pins and a power and a ground pin.
pub fn lef_text() -> String {
    let mut text = String::from(
        "UNITS DATABASE MICRONS 1000 ; END UNITS\n\
         SITE RCSite CLASS CORE ; SYMMETRY Y ; SIZE 0.2 BY 2 ; END RCSite\n",
    );
    for (name, width, pins) in CELLS {
        text += &format!(
            "MACRO {name} CLASS CORE ; ORIGIN 0 0 ; SIZE {width} BY 2.0 ; SYMMETRY X Y ; SITE RCSite ;\n"
        );
        for (pin, direction, x, y) in pins
            .iter()
            .map(|(pin, direction, x, y)| (*pin, *direction, *x, *y))
        {
            text += &format!(
                "PIN {pin} DIRECTION {direction} ; USE SIGNAL ; PORT LAYER M1 ; RECT {:.3} {:.3} {:.3} {:.3} ; END END {pin}\n",
                x - 0.075,
                y - 0.075,
                x + 0.075,
                y + 0.075
            );
        }
        text += &format!(
            "PIN VPWR DIRECTION INOUT ; USE POWER ; PORT LAYER M2 ; RECT 0 0.15 {width} 0.30 ; END END VPWR\n\
             PIN VGND DIRECTION INOUT ; USE GROUND ; PORT LAYER M2 ; RECT 0 1.70 {width} 1.85 ; END END VGND\n\
             END {name}\n"
        );
    }
    text + "END LIBRARY\n"
}

pub fn library() -> Technology {
    lef::parse(&lef_text()).unwrap()
}

/// The representative point of `pin` of `cell` placed with `N` at `at`, in
/// DBU: the centre of the pin's rectangle, by hand.
pub fn pin_center(cell: &str, pin: &str, at: (i64, i64)) -> (f64, f64) {
    let (_, _, pins) = CELLS
        .iter()
        .find(|(name, _, _)| *name == cell)
        .expect("a fixture cell");
    let (_, _, x, y) = pins
        .iter()
        .find(|(name, _, _, _)| *name == pin)
        .expect("a fixture pin");
    (at.0 as f64 + x * DBU as f64, at.1 as f64 + y * DBU as f64)
}

/// The electrical data of the fixture: every pin's capacitance in fF, every
/// cell's limit in fF, the wire's capacitance and the wire limit.
pub fn options() -> RepairOptions {
    let mut pin_capacitance_ff = HashMap::new();
    for (cell, _, pins) in CELLS {
        for (pin, direction, _, _) in pins.iter() {
            let capacitance = match (*cell, *pin) {
                ("RDFF_1", "D") => 3.0,
                (_, _) if *direction == "INPUT" => 2.0,
                _ => continue,
            };
            pin_capacitance_ff.insert(((*cell).to_owned(), (*pin).to_owned()), capacitance);
        }
    }
    RepairOptions {
        wire_capacitance_ff_per_dbu: WIRE,
        pin_capacitance_ff,
        port_capacitance_ff: HashMap::new(),
        max_capacitance_ff: [
            ("RBUF_1".to_owned(), 6.0),
            ("RBUF_2".to_owned(), 10.0),
            ("RBUF_4".to_owned(), 16.0),
        ]
        .into_iter()
        .collect(),
        max_wire_length_dbu: Some(MAX_WIRE),
        max_fanout: None,
        slew: None,
    }
}

/// A placed `PLACED` cell of the fixture, oriented `N`.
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

/// A `COVER` cell of the fixture, oriented `N`.
pub fn cover(name: &str, model: &str, at: (i64, i64)) -> Component {
    Component {
        placement: Placement::Cover(Position {
            location: at,
            orientation: Orientation::N,
        }),
        ..cell(name, model, at)
    }
}

/// An `INPUT` top-level pin `name` of the net `name`: a 100 by 100 DBU
/// rectangle centred at `at`, fixed there.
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

/// A design on a die `rows` rows of 200 sites high, 40 microns wide, every
/// row `N`.
pub fn design(
    name: &str,
    rows: usize,
    components: Vec<Component>,
    pins: Vec<Pin>,
    nets: Vec<Net>,
) -> Design {
    Design {
        divider_char: '/',
        busbit_chars: ('[', ']'),
        name: name.into(),
        scale: Some(DbuScale::new(DBU).unwrap()),
        die_area: Some(DieArea {
            points: vec![(0, 0), (SITES * SITE, rows as i64 * ROW)],
        }),
        rows: (0..rows)
            .map(|row| Row {
                name: format!("row{row}"),
                site: "RCSite".into(),
                origin: (0, row as i64 * ROW),
                orientation: Orientation::N,
                repeat: Some(RowRepeat {
                    count: (SITES, 1),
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
        special_nets: vec![],
        net_order: vec![],
    }
}

/// The upsizing fixture: `u1`, a buffer of the weakest drive, drives `n1`
/// into an inverter, a NAND gate and a fixed flip-flop one row up: a load
/// of 7 fF and 7,350 DBU of wire, the half perimeter of its four points,
/// 7.735 fF in all against a limit of 6 fF, and no long branch. The
/// flip-flop is `FIXED` and a `COVER` buffer sits in the third row.
pub fn upsizing_design() -> Design {
    let components = vec![
        cell("u1", "RBUF_1", (1000, 0)),
        cell("u2", "RINV_1", (3000, 0)),
        cell("u3", "RNAND2_1", (5000, 0)),
        fixed("u4", "RDFF_1", (7000, 2000)),
        cover("cap", "RBUF_1", (30_000, 4000)),
    ];
    let pins = vec![
        input("in", (1175, 975)),
        output("out1", (3825, 975)),
        input("b", (5375, 975)),
        output("out2", (6225, 975)),
        input("clk", (7475, 2975)),
        output("out3", (8825, 2975)),
    ];
    let nets = vec![
        net("in", vec![pin("in"), comp("u1", "A")]),
        net(
            "n1",
            vec![
                comp("u1", "Z"),
                comp("u2", "A"),
                comp("u3", "A"),
                comp("u4", "D"),
            ],
        ),
        net("n2", vec![comp("u2", "ZN"), pin("out1")]),
        net("b", vec![pin("b"), comp("u3", "B")]),
        net("n3", vec![comp("u3", "Y"), pin("out2")]),
        net("clk", vec![pin("clk"), comp("u4", "CK")]),
        net("n4", vec![comp("u4", "Q"), pin("out3")]),
    ];
    design("upsizing", 3, components, pins, nets)
}

/// The wire of `n1` of the upsizing fixture: the half perimeter of its
/// four points, in DBU.
pub const N1_WIRE: f64 = 7350.0;
/// The load of `n1`, by hand: its three pin capacitances and its wire.
pub const N1_LOAD: f64 = 7.0 + WIRE * N1_WIRE;

/// The repeater fixture, on a die of one row: `drv` drives `long` into
/// eight inverters 4,000 DBU apart, each driving a port, with 3,000 DBU
/// free after each. The longest branch is 34,350 DBU; no load breaks a
/// limit.
pub fn chain_design() -> Design {
    let mut components = vec![cell("drv", "RBUF_1", (1000, 0))];
    let mut pins = vec![input("in", (1175, 975))];
    let mut nets = vec![net("in", vec![pin("in"), comp("drv", "A")])];
    let mut long = vec![comp("drv", "Z")];
    for k in 1..=8 {
        let x = 4000 * k;
        components.push(cell(&format!("s{k}"), "RINV_1", (x, 0)));
        pins.push(output(&format!("o{k}"), (x + 825, 975)));
        long.push(comp(&format!("s{k}"), "A"));
        nets.push(net(
            &format!("o{k}"),
            vec![comp(&format!("s{k}"), "ZN"), pin(&format!("o{k}"))],
        ));
    }
    nets.push(net("long", long));
    design("chain", 1, components, pins, nets)
}

/// The guidance of the upsizing fixture, in the shape of the Chronos
/// export: `n1` over its limit, a capacitance violation on `u1/Z` and a
/// slew violation on `u4/D`.
pub const UPSIZING: &str = include_str!("../fixtures/repair/upsizing.json");
/// The guidance of the repeater fixture: no violation, the buffer cells.
pub const CHAIN: &str = include_str!("../fixtures/repair/chain.json");
