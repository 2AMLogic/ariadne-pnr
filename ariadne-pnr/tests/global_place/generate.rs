//! Original synthetic placement benchmarks, generated from a fixed seed: a
//! mesh, a systolic array and random logic cones, each with fixed I/O pins
//! on the die boundary and fixed macro obstacles.

use ariadne_pnr::def::{
    Component, Connection, Design, DieArea, Group, Net, Orientation, Pin, PinShape, Placement,
    Port, Position, Row, RowRepeat,
};
use ariadne_pnr::geometry::DbuScale;
use ariadne_pnr::lef::{self, Technology};

const SITE: i64 = 200;
const ROW: i64 = 2000;
/// The size of the `BLOCK` macro in DBU.
const BLOCK: (i64, i64) = (8000, 8000);
/// Cell width in sites of `G2`, `G3` and `G4`.
const WIDTHS: [i64; 3] = [2, 3, 4];

pub fn library() -> Technology {
    let mut lef = String::from(
        "UNITS DATABASE MICRONS 1000 ; END UNITS\n\
         SITE unit CLASS CORE ; SYMMETRY Y ; SIZE 0.2 BY 2 ; END unit\n",
    );
    for sites in WIDTHS {
        let width = sites as f64 * 0.2;
        lef += &format!(
            "MACRO G{sites} CLASS CORE ; SIZE {width:.1} BY 2 ; SYMMETRY X Y ; SITE unit ;\n"
        );
        for (pin, x, y) in [("A", 0.05, 0.5), ("B", 0.05, 1.3), ("Y", width - 0.15, 0.9)] {
            lef += &format!(
                "PIN {pin} DIRECTION INPUT ; PORT LAYER M1 ; RECT {x:.2} {y:.2} {:.2} {:.2} ; END END {pin}\n",
                x + 0.1,
                y + 0.1
            );
        }
        lef += &format!("END G{sites}\n");
    }
    lef += "MACRO BLOCK CLASS BLOCK ; SIZE 8 BY 8 ; END BLOCK\nEND LIBRARY\n";
    lef::parse(&lef).unwrap()
}

/// A splitmix64 generator.
pub struct Random(pub u64);

impl Random {
    pub fn below(&mut self, bound: u64) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        (z ^ (z >> 31)) % bound
    }
}

/// What one net joins: cell output or input pins, and I/O ports.
#[derive(Clone, Copy)]
enum End {
    Cell(usize, &'static str),
    Io(usize),
}

struct Netlist {
    cells: usize,
    ios: usize,
    nets: Vec<Vec<End>>,
}

impl Netlist {
    fn io(&mut self) -> End {
        self.ios += 1;
        End::Io(self.ios - 1)
    }
}

/// A `side` by `side` mesh: each cell drives its right and upper neighbours.
fn grid(side: usize) -> Netlist {
    let mut netlist = Netlist {
        cells: side * side,
        ios: 0,
        nets: Vec::new(),
    };
    for y in 0..side {
        for x in 0..side {
            let cell = y * side + x;
            let mut net = vec![End::Cell(cell, "Y")];
            if x + 1 < side {
                net.push(End::Cell(cell + 1, "A"));
            }
            if y + 1 < side {
                net.push(End::Cell(cell + side, "B"));
            }
            if net.len() == 1 {
                net.push(netlist.io());
            }
            netlist.nets.push(net);
        }
    }
    for k in 0..side {
        let west = netlist.io();
        netlist.nets.push(vec![west, End::Cell(k * side, "A")]);
        let south = netlist.io();
        netlist.nets.push(vec![south, End::Cell(k, "B")]);
    }
    netlist
}

/// A `side` by `side` array of processing elements of `depth` chained gates.
/// Data flows east from element to element and results flow north.
fn systolic(side: usize, depth: usize) -> Netlist {
    let mut netlist = Netlist {
        cells: side * side * depth,
        ios: 0,
        nets: Vec::new(),
    };
    let first = |x: usize, y: usize| (y * side + x) * depth;
    for y in 0..side {
        for x in 0..side {
            let base = first(x, y);
            for k in 0..depth - 1 {
                let mut net = vec![End::Cell(base + k, "Y"), End::Cell(base + k + 1, "A")];
                if k + 2 < depth {
                    net.push(End::Cell(base + k + 2, "B"));
                }
                netlist.nets.push(net);
            }
            let mut out = vec![End::Cell(base + depth - 1, "Y")];
            out.push(if x + 1 < side {
                End::Cell(first(x + 1, y), "A")
            } else {
                netlist.io()
            });
            netlist.nets.push(out);
            let up = if y + 1 < side {
                End::Cell(first(x, y + 1), "B")
            } else {
                netlist.io()
            };
            netlist
                .nets
                .push(vec![End::Cell(base + depth / 2, "Y"), up]);
        }
    }
    for k in 0..side {
        let west = netlist.io();
        netlist.nets.push(vec![west, End::Cell(first(0, k), "A")]);
        let south = netlist.io();
        netlist.nets.push(vec![south, End::Cell(first(k, 0), "B")]);
    }
    netlist
}

/// Independent cones of two-input gates, each reducing its inputs to one
/// output, with the inputs of a gate drawn from the level below.
fn cones(count: usize, width: usize, random: &mut Random) -> Netlist {
    let mut netlist = Netlist {
        cells: 0,
        ios: 0,
        nets: Vec::new(),
    };
    for _ in 0..count {
        // The nets of the signals of the level below, by index.
        let mut level: Vec<usize> = (0..width)
            .map(|_| {
                let io = netlist.io();
                netlist.nets.push(vec![io]);
                netlist.nets.len() - 1
            })
            .collect();
        while level.len() > 1 {
            let next = level.len().div_ceil(2);
            let mut above = Vec::with_capacity(next);
            for k in 0..next {
                let cell = netlist.cells;
                netlist.cells += 1;
                let other = level[random.below(level.len() as u64) as usize];
                let a = level[2 * k];
                let b = level.get(2 * k + 1).copied().unwrap_or(other);
                netlist.nets[a].push(End::Cell(cell, "A"));
                netlist.nets[b].push(End::Cell(cell, "B"));
                netlist.nets.push(vec![End::Cell(cell, "Y")]);
                above.push(netlist.nets.len() - 1);
            }
            level = above;
        }
        let out = netlist.io();
        netlist.nets[level[0]].push(out);
    }
    netlist
}

#[derive(Debug, Clone, Copy)]
pub enum Kind {
    Grid,
    Systolic,
    Cones,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Size {
    Hundreds,
    Thousands,
}

/// The benchmark of `kind` and `size`: unplaced cells, four fixed macros,
/// I/O pins around the die and rows at about 60% utilization. Cell order is
/// shuffled so that declaration order carries no locality.
pub fn benchmark(kind: Kind, size: Size, seed: u64) -> Design {
    let mut random = Random(seed);
    let large = size == Size::Thousands;
    let netlist = match kind {
        Kind::Grid => grid(if large { 48 } else { 20 }),
        Kind::Systolic => systolic(if large { 16 } else { 6 }, 12),
        Kind::Cones => cones(if large { 32 } else { 6 }, 96, &mut random),
    };
    let widths: Vec<i64> = (0..netlist.cells)
        .map(|_| WIDTHS[random.below(3) as usize])
        .collect();
    let cell_area: i64 = widths.iter().map(|w| w * SITE * ROW).sum();
    let macro_area = 4 * BLOCK.0 * BLOCK.1;
    // A square die on the row grid.
    let side = ((cell_area as f64 / 0.6 + macro_area as f64).sqrt() as i64 / ROW + 1) * ROW;
    let rows = (0..side / ROW)
        .map(|i| Row {
            name: format!("row{i}"),
            site: "unit".into(),
            origin: (0, i * ROW),
            orientation: if i % 2 == 0 {
                Orientation::N
            } else {
                Orientation::FS
            },
            repeat: Some(RowRepeat {
                count: (side / SITE, 1),
                step: Some((SITE, 0)),
            }),
        })
        .collect();

    let mut order: Vec<usize> = (0..netlist.cells).collect();
    for i in (1..order.len()).rev() {
        order.swap(i, random.below(i as u64 + 1) as usize);
    }
    let mut components: Vec<Component> = order
        .iter()
        .map(|&cell| Component {
            name: format!("c{cell}"),
            model: format!("G{}", widths[cell]),
            placement: Placement::Unplaced,
            options: Default::default(),
        })
        .collect();
    // Macros at the quarter points, on the site and row grid.
    for (i, (fx, fy)) in [(1, 1), (3, 1), (1, 3), (3, 3)].into_iter().enumerate() {
        let x = (side * fx / 4 - BLOCK.0 / 2) / SITE * SITE;
        let y = (side * fy / 4 - BLOCK.1 / 2) / ROW * ROW;
        components.push(Component {
            name: format!("m{i}"),
            model: "BLOCK".into(),
            placement: Placement::Fixed(Position {
                location: (x, y),
                orientation: Orientation::N,
            }),
            options: Default::default(),
        });
    }

    // I/O pins evenly around the boundary, in order of creation.
    let pins = (0..netlist.ios)
        .map(|i| {
            let along = 4 * side * i as i64 / netlist.ios as i64;
            let (edge, at) = (along / side, along % side);
            let location = match edge {
                0 => (at, 0),
                1 => (side, at),
                2 => (side - at, side),
                _ => (0, side - at),
            };
            Pin {
                name: format!("io{i}"),
                net: String::new(),
                special: false,
                direction: None,
                purpose: None,
                ports: vec![Port {
                    shapes: vec![PinShape::Rect {
                        layer: "M2".into(),
                        rule: None,
                        corners: [(-50, -50), (50, 50)],
                    }],
                    placement: Placement::Fixed(Position {
                        location,
                        orientation: Orientation::N,
                    }),
                }],
            }
        })
        .collect::<Vec<_>>();

    let mut design = Design {
        divider_char: '/',
        busbit_chars: ('[', ']'),
        name: "bench".into(),
        scale: Some(DbuScale::new(1000).unwrap()),
        die_area: Some(DieArea {
            points: vec![(0, 0), (side, side)],
        }),
        rows,
        tracks: vec![],
        gcell_grids: vec![],
        regions: vec![],
        blockages: vec![],
        groups: vec![],
        components,
        pins,
        vias: vec![],
        non_default_rules: vec![],
        nets: vec![],
        special_nets: vec![],
        net_order: vec![],
    };
    for (i, ends) in netlist.nets.iter().enumerate() {
        let name = format!("n{i}");
        let connections = ends
            .iter()
            .map(|end| match *end {
                End::Cell(cell, pin) => Connection::Component {
                    component: format!("c{cell}"),
                    pin: pin.into(),
                },
                End::Io(io) => {
                    design.pins[io].net = name.clone();
                    Connection::Pin(format!("io{io}"))
                }
            })
            .collect();
        design.nets.push(Net {
            name,
            connections,
            purpose: None,
            non_default_rule: None,
            routes: vec![],
        });
    }
    design
}

/// The side of the under-utilized die, in DBU.
const ROOMY: i64 = 56_000;
/// The cells per group of the under-utilized die.
const GROUP: usize = 96;

/// The `Hundreds` benchmark of `kind` with room to spare: the same cells,
/// nets, macros and I/O pins on a die of `ROOMY` by `ROOMY` DBU, its rows
/// extended and continued in the same alternation, so that the cells fill
/// about a quarter of the free row area. Groups of `GROUP` consecutive
/// cells, without regions, cover the cells up to the last whole group.
pub fn under_utilized_of(kind: Kind, seed: u64) -> Design {
    let mut design = benchmark(kind, Size::Hundreds, seed);
    design.die_area = Some(DieArea {
        points: vec![(0, 0), (ROOMY, ROOMY)],
    });
    for row in &mut design.rows {
        row.repeat = Some(RowRepeat {
            count: (ROOMY / SITE, 1),
            step: Some((SITE, 0)),
        });
    }
    for i in design.rows.len()..(ROOMY / ROW) as usize {
        design.rows.push(Row {
            name: format!("row{i}"),
            site: "unit".into(),
            origin: (0, i as i64 * ROW),
            orientation: if i % 2 == 0 {
                Orientation::N
            } else {
                Orientation::FS
            },
            repeat: Some(RowRepeat {
                count: (ROOMY / SITE, 1),
                step: Some((SITE, 0)),
            }),
        });
    }
    for g in 0..design.components.len() / GROUP {
        design.groups.push(Group {
            name: format!("g{g}"),
            members: (g * GROUP..(g + 1) * GROUP)
                .map(|cell| format!("c{cell}"))
                .collect(),
            region: None,
        });
    }
    design
}
