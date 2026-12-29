//! `floorplan`: the grid, the straps, the halos and the fences of a
//! floorplan; the optimum of tiny fixtures against an independent
//! enumeration; the typed errors; and the CLI's DEF through `validate`,
//! `place` and `verify`. Clauses cited are of the *LEF/DEF 5.8 Language
//! Reference*.

use ariadne_pnr::def::{
    self, Component, Connection, Design, DieArea, Net, Orientation, Pin, PinShape, Placement, Port,
    Position, Region, RegionKind, Row, RowRepeat,
};
use ariadne_pnr::floorplan::{
    floorplan, Axis, BlockReport, FloorplanError, Infeasible, InputError, Report, Request, Search,
    SCHEMA,
};
use ariadne_pnr::geometry::DbuScale;
use ariadne_pnr::lef::{self, Shape, Technology};
use ariadne_pnr::legalize::{verify, ViolationKind};
use ariadne_pnr::place::global::{place, GlobalPlaceOptions};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

const SITE: i64 = 200;
const ROW: i64 = 2000;
/// The nonzero grid origin of every design here.
const GRID: (i64, i64) = (1600, 4000);
const LIBRARY: &str = include_str!("fixtures/floorplan/technology.lef");
const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/floorplan");

fn library() -> Technology {
    lef::parse(LIBRARY).unwrap()
}

fn size(technology: &Technology, model: &str) -> (i64, i64) {
    let size = technology
        .macros
        .iter()
        .find(|m| m.name == model)
        .unwrap()
        .size
        .unwrap();
    (size.0, size.1)
}

/// Twice the center of the one rectangle of pin `pin` of macro `model`,
/// in DEF DBU, judged without the crate's geometry.
fn pin_center(technology: &Technology, model: &str, pin: &str) -> (i128, i128) {
    let macro_ = technology.macros.iter().find(|m| m.name == model).unwrap();
    let pin = macro_.pins.iter().find(|p| p.name == pin).unwrap();
    let [low, high] = match &pin.ports[0].geometry[0].shapes[0] {
        Shape::Rect(a, b) => [*a, *b],
        _ => panic!("a rectangle"),
    };
    (i128::from(low.0 + high.0), i128::from(low.1 + high.1))
}

/// Twice the center of a pin whose twice-center in the macro frame is
/// `pin`, on a macro of `size` at `location` with `orientation`: mirrored
/// and turned about the origin, then moved by the anchor that puts the
/// oriented box's lower left corner at the location.
fn placed_pin(
    orientation: Orientation,
    size: (i64, i64),
    pin: (i128, i128),
    location: (i64, i64),
) -> (i128, i128) {
    let (px, py) = pin;
    let (x, y) = (2 * i128::from(location.0), 2 * i128::from(location.1));
    let (w, h) = (2 * i128::from(size.0), 2 * i128::from(size.1));
    match orientation {
        Orientation::N => (x + px, y + py),
        Orientation::FN => (x + w - px, y + py),
        Orientation::S => (x + w - px, y + h - py),
        Orientation::FS => (x + px, y + h - py),
        Orientation::W => (x + h - py, y + px),
        Orientation::E => (x + py, y + w - px),
        Orientation::FW => (x + py, y + px),
        Orientation::FE => (x + h - py, y + w - px),
    }
}

fn extent(orientation: Orientation, size: (i64, i64)) -> (i64, i64) {
    if orientation.swaps_axes() {
        (size.1, size.0)
    } else {
        size
    }
}

/// A design on the grid with `rows`, each `(row index, first site, sites)`
/// relative to the grid origin; the die is the core grown by 1000 DBU.
fn design(
    core: (i64, i64, i64, i64),
    rows: &[(i64, i64, i64)],
    components: Vec<Component>,
    pins: Vec<(&str, &str, i64, i64)>,
    mut nets: Vec<(&str, Vec<Connection>)>,
) -> Design {
    let margin = 1000;
    let mut design = Design {
        divider_char: '/',
        busbit_chars: ('[', ']'),
        name: "tiny".into(),
        scale: Some(DbuScale::new(1000).unwrap()),
        die_area: Some(DieArea {
            points: vec![
                (core.0 - margin, core.1 - margin),
                (core.2 + margin, core.3 + margin),
            ],
        }),
        rows: rows
            .iter()
            .map(|&(sy, first, sites)| Row {
                name: format!("row{sy}_{first}"),
                site: "unit".into(),
                origin: (GRID.0 + first * SITE, GRID.1 + sy * ROW),
                orientation: if sy % 2 == 0 {
                    Orientation::N
                } else {
                    Orientation::FS
                },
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
        pins: pins
            .iter()
            .map(|&(name, net, x, y)| Pin {
                name: name.into(),
                net: net.into(),
                special: false,
                direction: None,
                purpose: None,
                ports: vec![Port {
                    shapes: vec![PinShape::Rect {
                        layer: "M2".into(),
                        rule: None,
                        corners: [(-100, -100), (100, 100)],
                    }],
                    placement: Placement::Fixed(Position {
                        location: (x, y),
                        orientation: Orientation::N,
                    }),
                }],
            })
            .collect(),
        blockages: vec![],
        groups: vec![],
        vias: vec![],
        non_default_rules: vec![],
        nets: Vec::new(),
        special_nets: vec![],
        net_order: vec![],
    };
    for pin in &design.pins {
        let net = nets.iter_mut().find(|(name, _)| *name == pin.net).unwrap();
        net.1.push(Connection::Pin(pin.name.clone()));
    }
    design.nets = nets
        .into_iter()
        .map(|(name, connections)| Net {
            name: name.into(),
            connections,
            purpose: None,
            non_default_rule: None,
            routes: vec![],
        })
        .collect();
    design
}

fn unplaced(name: &str, model: &str) -> Component {
    Component {
        name: name.into(),
        model: model.into(),
        placement: Placement::Unplaced,
        options: Default::default(),
    }
}

fn pin(component: &str, pin: &str) -> Connection {
    Connection::Component {
        component: component.into(),
        pin: pin.into(),
    }
}

/// A core of `sites` by `rows` from the grid origin.
fn core(sites: i64, rows: i64) -> (i64, i64, i64, i64) {
    (GRID.0, GRID.1, GRID.0 + sites * SITE, GRID.1 + rows * ROW)
}

fn full_rows(rows: i64, sites: i64) -> Vec<(i64, i64, i64)> {
    (0..rows).map(|sy| (sy, 0, sites)).collect()
}

fn request_text(core: (i64, i64, i64, i64), blocks: &str, weights: &str, budget: u64) -> String {
    format!(
        "{{\"schema\":\"ariadne-pnr/floorplan-request/1\",
          \"core\":{{\"x0\":{},\"y0\":{},\"x1\":{},\"y1\":{}}},
          {},\"weights\":{},\"budget\":{},\"seed\":3}}",
        core.0, core.1, core.2, core.3, blocks, weights, budget
    )
}

fn request(core: (i64, i64, i64, i64), blocks: &str, weights: &str, budget: u64) -> Request {
    Request::parse_json(&request_text(core, blocks, weights, budget)).unwrap()
}

fn hard(component: &str, orientations: &[&str], extra: &str) -> String {
    let orientations = orientations
        .iter()
        .map(|o| format!("\"{o}\""))
        .collect::<Vec<_>>()
        .join(",");
    format!("{{\"component\":\"{component}\",\"orientations\":[{orientations}]{extra}}}")
}

/// A module of `members` with one shape per `(sites, rows)`.
fn soft(name: &str, members: &[&str], density: &str, shapes: &[(i64, i64)], extra: &str) -> String {
    let members = members
        .iter()
        .map(|m| format!("\"{m}\""))
        .collect::<Vec<_>>()
        .join(",");
    let shapes = shapes
        .iter()
        .map(|(s, r)| format!("{{\"sites\":{s},\"rows\":{r}}}"))
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "{{\"name\":\"{name}\",\"members\":[{members}],\"density\":{density},\"shapes\":[{shapes}]{extra}}}"
    )
}

fn blocks(hard: &[String], soft: &[String]) -> String {
    let list = |items: &[String]| items.join(",");
    format!("\"hard\":[{}],\"soft\":[{}]", list(hard), list(soft))
}

type Cell = (usize, i64, i64);

#[derive(Clone, Copy)]
enum End {
    Pin(usize, &'static str),
    Soft(usize),
    Io(usize),
}

/// One choice as the independent enumeration sees it: the extent in sites
/// and rows, and per pin its center, twice, relative to twice the location.
struct EnumChoice {
    sites: i64,
    rows: i64,
    pins: HashMap<&'static str, (i128, i128)>,
}

struct EnumBlock {
    choices: Vec<EnumChoice>,
}

impl EnumBlock {
    fn hard(technology: &Technology, model: &str, orientations: &[Orientation]) -> Self {
        let size = size(technology, model);
        let names: Vec<&'static str> = technology
            .macros
            .iter()
            .find(|m| m.name == model)
            .unwrap()
            .pins
            .iter()
            .map(|pin| &*Box::leak(pin.name.clone().into_boxed_str()))
            .collect();
        Self {
            choices: orientations
                .iter()
                .map(|&orientation| {
                    let extent = extent(orientation, size);
                    EnumChoice {
                        sites: extent.0 / SITE,
                        rows: extent.1 / ROW,
                        pins: names
                            .iter()
                            .map(|&name| {
                                let center = pin_center(technology, model, name);
                                (name, placed_pin(orientation, size, center, (0, 0)))
                            })
                            .collect(),
                    }
                })
                .collect(),
        }
    }

    fn soft(shapes: &[(i64, i64)]) -> Self {
        Self {
            choices: shapes
                .iter()
                .map(|&(sites, rows)| EnumChoice {
                    sites,
                    rows,
                    pins: HashMap::new(),
                })
                .collect(),
        }
    }
}

/// The optimum over every placement of every block in every grid cell, by
/// the rules of the module documentation and without the crate.
struct Enumerator<'a> {
    cols: i64,
    rows: i64,
    blocks: &'a [EnumBlock],
    io: &'a [(i128, i128)],
    nets: &'a [(bool, Vec<End>)],
    weights: (i64, i64, i64),
    /// Whether a hard block's endpoints sit at its centre, the way a
    /// centre-based score would place them.
    center: bool,
    current: Vec<Cell>,
    best: Option<(i128, Vec<Cell>)>,
}

impl Enumerator<'_> {
    fn run(&mut self, depth: usize) {
        if depth == self.blocks.len() {
            self.score();
            return;
        }
        for (choice, candidate) in self.blocks[depth].choices.iter().enumerate() {
            for sx in 0..=self.cols - candidate.sites {
                for sy in 0..=self.rows - candidate.rows {
                    self.current[depth] = (choice, sx, sy);
                    let rect = self.rect(depth);
                    if (0..depth).any(|other| overlaps(&rect, &self.rect(other))) {
                        continue;
                    }
                    self.run(depth + 1);
                }
            }
        }
    }

    /// `[x0, y0, x1, y1]` of block `block` at its current cell.
    fn rect(&self, block: usize) -> [i128; 4] {
        let (choice, sx, sy) = self.current[block];
        let candidate = &self.blocks[block].choices[choice];
        let x = i128::from(GRID.0 + sx * SITE);
        let y = i128::from(GRID.1 + sy * ROW);
        [
            x,
            y,
            x + i128::from(candidate.sites * SITE),
            y + i128::from(candidate.rows * ROW),
        ]
    }

    fn score(&mut self) {
        let rects: Vec<[i128; 4]> = (0..self.blocks.len()).map(|b| self.rect(b)).collect();
        let x0 = rects.iter().map(|r| r[0]).min().unwrap();
        let y0 = rects.iter().map(|r| r[1]).min().unwrap();
        let x1 = rects.iter().map(|r| r[2]).max().unwrap();
        let y1 = rects.iter().map(|r| r[3]).max().unwrap();
        let area = (x1 - x0) * (y1 - y0);
        let (mut inter, mut io) = (0, 0);
        for &(is_io, ref ends) in self.nets {
            let points: Vec<(i128, i128)> = ends
                .iter()
                .map(|end| match *end {
                    End::Pin(block, name) => {
                        let (choice, sx, sy) = self.current[block];
                        let candidate = &self.blocks[block].choices[choice];
                        let origin = (
                            2 * i128::from(GRID.0 + sx * SITE),
                            2 * i128::from(GRID.1 + sy * ROW),
                        );
                        if self.center {
                            (
                                origin.0 + i128::from(candidate.sites * SITE),
                                origin.1 + i128::from(candidate.rows * ROW),
                            )
                        } else {
                            let (dx, dy) = candidate.pins[name];
                            (origin.0 + dx, origin.1 + dy)
                        }
                    }
                    End::Soft(block) => {
                        let r = rects[block];
                        (r[0] + r[2], r[1] + r[3])
                    }
                    End::Io(index) => self.io[index],
                })
                .collect();
            let span = |axis: usize| {
                let at = |p: &(i128, i128)| if axis == 0 { p.0 } else { p.1 };
                points.iter().map(at).max().unwrap() - points.iter().map(at).min().unwrap()
            };
            if is_io {
                io += span(0) + span(1);
            } else {
                inter += span(0) + span(1);
            }
        }
        let total = i128::from(self.weights.0) * area
            + i128::from(self.weights.1) * inter
            + i128::from(self.weights.2) * io;
        let better = match &self.best {
            None => true,
            Some((best, cells)) => total < *best || (total == *best && self.current < *cells),
        };
        if better {
            self.best = Some((total, self.current.clone()));
        }
    }
}

fn overlaps(a: &[i128; 4], b: &[i128; 4]) -> bool {
    a[0].max(b[0]) < a[2].min(b[2]) && a[1].max(b[1]) < a[3].min(b[3])
}

/// The enumerated optimum: the objective and `(choice, site from the
/// core's left edge, row from its bottom)` per block.
fn enumerate(
    cols: i64,
    rows: i64,
    blocks: &[EnumBlock],
    io: &[(i128, i128)],
    nets: &[(bool, Vec<End>)],
    weights: (i64, i64, i64),
    center: bool,
) -> (i128, Vec<Cell>) {
    let mut enumerator = Enumerator {
        cols,
        rows,
        blocks,
        io,
        nets,
        weights,
        center,
        current: vec![(0, 0, 0); blocks.len()],
        best: None,
    };
    enumerator.run(0);
    enumerator.best.expect("a feasible placement")
}

/// Twice the centers of the top-level pins at `locations`: their locations.
fn io(locations: &[i64]) -> Vec<(i128, i128)> {
    locations
        .chunks(2)
        .map(|pair| (2 * i128::from(pair[0]), 2 * i128::from(pair[1])))
        .collect()
}

/// The blocks of `report` as `(choice, site, row)`: the index of the
/// reported orientation or shape in the request's list.
fn cells(report: &Report, request: &Request, core: (i64, i64, i64, i64)) -> Vec<Cell> {
    report
        .blocks
        .iter()
        .enumerate()
        .map(|(index, block)| {
            let (x, y) = block.location;
            let choice = match block.orientation {
                Some(orientation) => request.hard[index]
                    .orientations
                    .iter()
                    .position(|&o| o == orientation)
                    .unwrap(),
                None => request.soft[index - request.hard.len()]
                    .shapes
                    .iter()
                    .position(|s| Some(*s) == block.shape)
                    .unwrap(),
            };
            (choice, (x - core.0) / SITE, (y - core.1) / ROW)
        })
        .collect()
}

/// The report's block of `name`.
fn block<'a>(report: &'a Report, name: &str) -> &'a BlockReport {
    report.blocks.iter().find(|b| b.name == name).unwrap()
}

/// The envelope area and the two HPWL terms, recomputed from the
/// reported blocks and the output design's nets with the pins of
/// `technology`, as `(area, inter, io)`, the wirelength in half DBU.
/// A reported hard block as the recomputation reads it.
#[derive(Clone, Copy)]
struct Fixed {
    orientation: Orientation,
    location: (i64, i64),
    size: (i64, i64),
}

fn recomputed(report: &Report, design: &Design, technology: &Technology) -> (i128, i128, i128) {
    let footprints: Vec<[i128; 4]> = report
        .blocks
        .iter()
        .map(|b| {
            b.footprint
                .iter()
                .map(|&v| i128::from(v))
                .collect::<Vec<_>>()
                .try_into()
                .unwrap()
        })
        .collect();
    let area = {
        let x0 = footprints.iter().map(|r| r[0]).min().unwrap();
        let y0 = footprints.iter().map(|r| r[1]).min().unwrap();
        let x1 = footprints.iter().map(|r| r[2]).max().unwrap();
        let y1 = footprints.iter().map(|r| r[3]).max().unwrap();
        (x1 - x0) * (y1 - y0)
    };
    let hard: HashMap<&str, Fixed> = report
        .blocks
        .iter()
        .filter(|b| b.kind == "hard")
        .map(|b| {
            let component = design.components.iter().find(|c| c.name == b.name).unwrap();
            (
                b.name.as_str(),
                Fixed {
                    orientation: b.orientation.unwrap(),
                    location: b.location,
                    size: size(technology, &component.model),
                },
            )
        })
        .collect();
    let centers: HashMap<&str, (i128, i128)> = report
        .blocks
        .iter()
        .map(|b| {
            (
                b.name.as_str(),
                (
                    i128::from(b.footprint[0] + b.footprint[2]),
                    i128::from(b.footprint[1] + b.footprint[3]),
                ),
            )
        })
        .collect();
    let members: HashMap<&str, &str> = design
        .groups
        .iter()
        .flat_map(|g| g.members.iter().map(move |m| (m.as_str(), g.name.as_str())))
        .collect();
    let ios: HashMap<&str, (i128, i128)> = design
        .pins
        .iter()
        .map(|pin| {
            let Placement::Fixed(position) = pin.ports[0].placement else {
                panic!("a fixed pin")
            };
            let PinShape::Rect { corners, .. } = pin.ports[0].shapes[0] else {
                panic!("a rectangle")
            };
            let (x, y) = position.location;
            (
                pin.name.as_str(),
                (
                    i128::from(2 * x + corners[0].0 + corners[1].0),
                    i128::from(2 * y + corners[0].1 + corners[1].1),
                ),
            )
        })
        .collect();
    let (mut inter, mut io) = (0, 0);
    for net in &design.nets {
        let mut points = Vec::new();
        let mut blocks = 0;
        for connection in &net.connections {
            match connection {
                Connection::Component { component, pin } => {
                    if let Some(&Fixed {
                        orientation,
                        location,
                        size,
                    }) = hard.get(component.as_str())
                    {
                        let component_ = design
                            .components
                            .iter()
                            .find(|c| c.name == *component)
                            .unwrap();
                        points.push(placed_pin(
                            orientation,
                            size,
                            pin_center(technology, &component_.model, pin),
                            location,
                        ));
                        blocks += 1;
                    } else if let Some(&module) = members.get(component.as_str()) {
                        points.push(centers[module]);
                        blocks += 1;
                    }
                }
                Connection::Pin(name) => {
                    if let Some(&center) = ios.get(name.as_str()) {
                        points.push(center);
                    }
                }
            }
        }
        if blocks == 0 || points.len() < 2 {
            continue;
        }
        let span = |axis: usize| {
            let at = |p: &(i128, i128)| if axis == 0 { p.0 } else { p.1 };
            points.iter().map(at).max().unwrap() - points.iter().map(at).min().unwrap()
        };
        if points.len() > blocks {
            io += span(0) + span(1);
        } else {
            inter += span(0) + span(1);
        }
    }
    (area, inter, io)
}

fn read(name: &str) -> String {
    std::fs::read_to_string(Path::new(FIXTURE).join(name)).unwrap()
}

fn fixture() -> (Design, Technology, Request) {
    let technology = lef::parse(&read("technology.lef")).unwrap();
    let design = def::validate(&read("design.def"), &technology).unwrap();
    let request = Request::parse_json(&read("request.json")).unwrap();
    (design, technology, request)
}

/// Runs the command on the fixture into `dir`, and returns the DEF and
/// report paths.
fn cli(dir: &Path, budget: u64) -> (PathBuf, PathBuf) {
    cli_on(dir, &Path::new(FIXTURE).join("design.def"), budget)
}

/// Runs the command on the fixture's library and `def` into `dir`, and
/// returns the DEF and report paths.
fn cli_on(dir: &Path, def: &Path, budget: u64) -> (PathBuf, PathBuf) {
    let def_out = dir.join("out.def");
    let report = dir.join("report.json");
    let mut request: String = read("request.json");
    if budget != 0 {
        request = request.replace("\"budget\": 200000", &format!("\"budget\": {budget}"));
    }
    let request_path = dir.join("request.json");
    std::fs::write(&request_path, request).unwrap();
    let status = Command::new(env!("CARGO_BIN_EXE_ariadne-floorplan"))
        .arg("--lef")
        .arg(Path::new(FIXTURE).join("technology.lef"))
        .arg("--def")
        .arg(def)
        .arg("--request")
        .arg(&request_path)
        .arg("--def-out")
        .arg(&def_out)
        .arg("--output")
        .arg(&report)
        .status()
        .unwrap();
    assert!(status.success());
    (def_out, report)
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ariadne-floorplan-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The tiny hard-block fixture: `u_ram` and `u_soc` talk to each other,
/// `u_soc` to `u_ram2`, `u_ram2` to the clock pin and `u_ram` to the data
/// pin, on a core of 24 by 7.
fn tiny() -> (Design, Technology, Request, (i64, i64, i64, i64)) {
    let technology = library();
    let core = core(24, 7);
    let design = design(
        core,
        &full_rows(7, 24),
        vec![
            unplaced("u_ram", "RAM"),
            unplaced("u_soc", "SOC"),
            unplaced("u_ram2", "RAM"),
        ],
        vec![
            ("clk", "n2", GRID.0 + 10 * SITE, core.3 + 500),
            ("din", "n3", core.0 - 500, GRID.1 + 2 * ROW),
        ],
        vec![
            ("n0", vec![pin("u_ram", "Q"), pin("u_soc", "IN")]),
            ("n1", vec![pin("u_soc", "OUT"), pin("u_ram2", "D")]),
            ("n2", vec![pin("u_ram2", "CLK")]),
            ("n3", vec![pin("u_ram", "D")]),
        ],
    );
    let request = request(
        core,
        &blocks(
            &[
                hard("u_ram", &["N", "FN"], ""),
                hard("u_soc", &["N"], ""),
                hard("u_ram2", &["FS"], ""),
            ],
            &[],
        ),
        "{\"area\":1,\"inter_block\":2000,\"io\":1000}",
        500_000,
    );
    (design, technology, request, core)
}

#[test]
fn tiny_fixture_matches_the_enumerated_optimum() {
    let (design, technology, request, core) = tiny();
    let result = floorplan(&design, &technology, &request).unwrap();
    assert_eq!(result.report.search, Search::Exhaustive);
    assert!(result.report.optimal);
    let enum_blocks = [
        EnumBlock::hard(&technology, "RAM", &[Orientation::N, Orientation::FN]),
        EnumBlock::hard(&technology, "SOC", &[Orientation::N]),
        EnumBlock::hard(&technology, "RAM", &[Orientation::FS]),
    ];
    let io = io(&[
        GRID.0 + 10 * SITE,
        core.3 + 500,
        core.0 - 500,
        GRID.1 + 2 * ROW,
    ]);
    let nets = [
        (false, vec![End::Pin(0, "Q"), End::Pin(1, "IN")]),
        (false, vec![End::Pin(1, "OUT"), End::Pin(2, "D")]),
        (true, vec![End::Pin(2, "CLK"), End::Io(0)]),
        (true, vec![End::Pin(0, "D"), End::Io(1)]),
    ];
    let (objective, best) = enumerate(24, 7, &enum_blocks, &io, &nets, (1, 2000, 1000), false);
    assert_eq!(result.report.objective, objective);
    assert_eq!(cells(&result.report, &request, core), best);
    let (area, inter, io_hpwl) = recomputed(&result.report, &result.design, &technology);
    assert_eq!(area, result.report.envelope.as_ref().unwrap().area);
    assert_eq!(inter, result.report.hpwl.inter_block);
    assert_eq!(io_hpwl, result.report.hpwl.io);
    assert_eq!(
        result.report.objective,
        area + 2000 * inter + 1000 * io_hpwl
    );
}

#[test]
fn shape_choices_match_the_enumerated_optimum() {
    let technology = library();
    let core = core(32, 6);
    let design = design(
        core,
        &full_rows(6, 32),
        vec![
            unplaced("u_soc", "SOC"),
            unplaced("m0", "G3"),
            unplaced("m1", "G2"),
            unplaced("m2", "G2"),
        ],
        vec![("out", "n1", core.2 + 500, GRID.1 + 5 * ROW)],
        vec![
            ("n0", vec![pin("u_soc", "OUT"), pin("m0", "A")]),
            ("n1", vec![pin("m1", "Y")]),
        ],
    );
    let shapes = [(4, 2), (2, 4), (8, 1), (1, 8)];
    let request = request(
        core,
        &blocks(
            &[hard("u_soc", &["N", "W"], "")],
            &[soft("mod_m", &["m0", "m1", "m2"], "1.0", &shapes, "")],
        ),
        "{\"area\":3,\"inter_block\":50,\"io\":20}",
        100_000,
    );
    let result = floorplan(&design, &technology, &request).unwrap();
    assert_eq!(result.report.search, Search::Exhaustive);
    let enum_blocks = [
        EnumBlock::hard(&technology, "SOC", &[Orientation::N, Orientation::W]),
        EnumBlock::soft(&shapes),
    ];
    let io = io(&[core.2 + 500, GRID.1 + 5 * ROW]);
    let nets = [
        (false, vec![End::Pin(0, "OUT"), End::Soft(1)]),
        (true, vec![End::Soft(1), End::Io(0)]),
    ];
    let (objective, best) = enumerate(32, 6, &enum_blocks, &io, &nets, (3, 50, 20), false);
    assert_eq!(result.report.objective, objective);
    assert_eq!(cells(&result.report, &request, core), best);
    let module = block(&result.report, "mod_m");
    assert_eq!(module.available_sites, Some(8));
    assert_eq!(module.required_sites, Some(7));
}

#[test]
fn asymmetric_pins_beat_centre_scoring() {
    let technology = library();
    let core = core(24, 4);
    let design = design(
        core,
        &full_rows(4, 24),
        vec![unplaced("u_ram", "RAM")],
        vec![("q", "n0", core.0 - 500, GRID.1 + ROW)],
        vec![("n0", vec![pin("u_ram", "Q")])],
    );
    // `FN` comes first, so a tie on the centre would keep `FN`.
    let request = request(
        core,
        &blocks(&[hard("u_ram", &["FN", "N"], "")], &[]),
        "{\"area\":0,\"inter_block\":1,\"io\":1}",
        50_000,
    );
    let result = floorplan(&design, &technology, &request).unwrap();
    assert_eq!(
        block(&result.report, "u_ram").orientation,
        Some(Orientation::N)
    );
    let enum_blocks = [EnumBlock::hard(
        &technology,
        "RAM",
        &[Orientation::FN, Orientation::N],
    )];
    let io = io(&[core.0 - 500, GRID.1 + ROW]);
    let nets = [(true, vec![End::Pin(0, "Q"), End::Io(0)])];
    let (_, by_pin) = enumerate(24, 4, &enum_blocks, &io, &nets, (0, 1, 1), false);
    let (_, by_center) = enumerate(24, 4, &enum_blocks, &io, &nets, (0, 1, 1), true);
    assert_eq!(cells(&result.report, &request, core), by_pin);
    assert_ne!(by_pin, by_center);
    assert_eq!(by_pin[0].0, 1);
    assert_eq!(by_center[0].0, 0);
}

#[test]
fn fixture_is_on_the_grid_with_straps_and_keep_outs() {
    let (design, technology, request) = fixture();
    let result = floorplan(&design, &technology, &request).unwrap();
    let report = &result.report;
    let core = request.core;
    let (site_width, row_height, (gx, gy)) = (
        report.grid.site_width,
        report.grid.row_height,
        (report.grid.x0, report.grid.y0),
    );
    let inside =
        |r: [i64; 4]| r[0] >= core.x0 && r[1] >= core.y0 && r[2] <= core.x1 && r[3] <= core.y1;
    // Every block is on the grid and inside the core.
    for b in &report.blocks {
        let (x, y) = b.location;
        assert_eq!((x - gx) % site_width, 0, "{}", b.name);
        assert_eq!((y - gy) % row_height, 0, "{}", b.name);
        assert!(inside(b.footprint), "{}", b.name);
        if let Some(halo) = b.halo {
            assert!(inside(halo), "{} halo", b.name);
        }
    }
    // The straps.
    for hard in &request.hard {
        let b = block(report, &hard.component);
        if let Some(strap) = hard.strap.x {
            assert_eq!((b.location.0 - strap.phase) % strap.pitch, 0);
        }
        if let Some(strap) = hard.strap.y {
            assert_eq!((b.location.1 - strap.phase) % strap.pitch, 0);
        }
    }
    // The asymmetric halo of `u_ram` follows its orientation.
    let ram = block(report, "u_ram");
    let halo = ram.halo.unwrap();
    let margins = match ram.orientation {
        Some(Orientation::N) => [400, 800, 200, 0],
        Some(Orientation::FN) => [200, 800, 400, 0],
        other => panic!("unexpected orientation {other:?}"),
    };
    assert_eq!(
        [
            ram.footprint[0] - halo[0],
            ram.footprint[1] - halo[1],
            halo[2] - ram.footprint[2],
            halo[3] - ram.footprint[3]
        ],
        margins
    );
    // No two footprints, and no footprint and another block's halo, share area.
    let rects: Vec<[i64; 4]> = report.blocks.iter().map(|b| b.footprint).collect();
    for (i, a) in rects.iter().enumerate() {
        for (j, b) in rects.iter().enumerate() {
            if i != j {
                assert!(
                    !overlaps_i64(a, b),
                    "{} and {}",
                    report.blocks[i].name,
                    report.blocks[j].name
                );
            }
            if let Some(halo) = report.blocks[j].halo.filter(|_| i != j) {
                assert!(
                    !overlaps_i64(a, &halo),
                    "{} in the halo of {}",
                    report.blocks[i].name,
                    report.blocks[j].name
                );
            }
        }
    }
    // Fences: both corners on the grid, with room for their members.
    for module in &request.soft {
        let b = block(report, &module.name);
        let [x0, y0, x1, y1] = b.footprint;
        for x in [x0, x1] {
            assert_eq!((x - gx) % site_width, 0);
        }
        for y in [y0, y1] {
            assert_eq!((y - gy) % row_height, 0);
        }
        assert!(b.available_sites.unwrap() >= b.required_sites.unwrap() as i128);
        assert!(module.shapes.contains(&b.shape.unwrap()));
    }
    // The DEF keeps the macros and their halos, the fences and the groups.
    let out = &result.design;
    for hard in &request.hard {
        let component = out
            .components
            .iter()
            .find(|c| c.name == hard.component)
            .unwrap();
        let b = block(report, &hard.component);
        let Placement::Fixed(position) = component.placement else {
            panic!("{} is not FIXED", hard.component);
        };
        assert_eq!(position.location, b.location);
        assert_eq!(Some(position.orientation), b.orientation);
        assert_eq!(
            component.options.halo,
            hard.halo.map(|m| ariadne_pnr::def::Halo {
                soft: false,
                left: m.left,
                bottom: m.bottom,
                right: m.right,
                top: m.top,
            })
        );
    }
    assert_eq!(out.regions.len(), request.soft.len());
    for module in &request.soft {
        let region = out.regions.iter().find(|r| r.name == module.name).unwrap();
        assert_eq!(region.kind, Some(RegionKind::Fence));
        let group = out.groups.iter().find(|g| g.name == module.name).unwrap();
        assert_eq!(group.region.as_deref(), Some(module.name.as_str()));
        assert_eq!(group.members, module.members);
    }
    // Everything else is kept.
    assert_eq!(out.rows, design.rows);
    assert_eq!(out.pins, design.pins);
    assert_eq!(out.nets, design.nets);
    assert_eq!(out.components.len(), design.components.len());
    // The report's lists and counts.
    assert_eq!(report.blocks.len(), 5);
    assert_eq!(report.hpwl.nets, 10);
    assert_eq!(
        report.metrics.packing_efficiency.unwrap(),
        report.metrics.block_area as f64 / report.metrics.envelope_area as f64
    );
    assert_eq!(
        report.metrics.dead_space_fraction,
        (report.metrics.core_area - report.metrics.block_area) as f64
            / report.metrics.core_area as f64
    );
    // The written DEF reads back unchanged.
    let text = def::write(out).unwrap();
    assert_eq!(def::parse(&text).unwrap(), *out);
}

fn overlaps_i64(a: &[i64; 4], b: &[i64; 4]) -> bool {
    a[0].max(b[0]) < a[2].min(b[2]) && a[1].max(b[1]) < a[3].min(b[3])
}

#[test]
fn fence_capacity_counts_the_rows_that_exist() {
    let technology = library();
    // A core of 8 by 4 whose row 1 holds only its first 6 sites and whose
    // rows 2 and 3 are missing.
    let core = core(8, 4);
    let rows = [(0, 0, 8), (1, 0, 6)];
    let members = ["m0", "m1", "m2", "m3"];
    let input = design(
        core,
        &rows,
        members.iter().map(|m| unplaced(m, "G2")).collect(),
        vec![("out", "n0", core.2 + 500, GRID.1 + ROW)],
        vec![("n0", vec![pin("m0", "Y")])],
    );
    // Four cells need 8 sites at density 1; the only shape has 8 raw sites,
    // but it has 8 available sites only where row 1 exists.
    let req = request(
        core,
        &blocks(
            &[],
            &[soft("mod_m", members.as_slice(), "1.0", &[(4, 2)], "")],
        ),
        "{\"area\":0,\"inter_block\":1,\"io\":1000}",
        10_000,
    );
    let result = floorplan(&input, &technology, &req).unwrap();
    let module = block(&result.report, "mod_m");
    // Pulled to the right, it stops two sites short of the raw optimum.
    assert_eq!(module.location, (core.0 + 2 * SITE, GRID.1));
    assert_eq!(module.available_sites, Some(8));
    // A fence across the missing rows has raw room and no actual room:
    // infeasible, which the completed search proves.
    let members8: Vec<String> = (0..8).map(|i| format!("c{i}")).collect();
    let input8 = design(
        core,
        &rows,
        members8.iter().map(|m| unplaced(m, "G2")).collect(),
        vec![],
        vec![],
    );
    let request8 = request(
        core,
        &blocks(
            &[],
            &[soft(
                "mod_8",
                &members8.iter().map(String::as_str).collect::<Vec<_>>(),
                "1.0",
                &[(4, 4)],
                "",
            )],
        ),
        "{\"area\":1,\"inter_block\":1,\"io\":1}",
        10_000,
    );
    let error = floorplan(&input8, &technology, &request8).unwrap_err();
    assert_eq!(
        error,
        FloorplanError::Infeasible(Infeasible::NoPlacement {
            blocks: vec!["mod_8".into()]
        })
    );
}

#[test]
fn invalid_inputs_are_typed_input_errors() {
    let (design, technology, _) = fixture();
    let base = read("request.json");
    let cases: Vec<(&str, InputError)> = vec![
        (
            "\"component\": \"u_ram\"",
            InputError::UnknownComponent {
                component: "nope".into(),
            },
        ),
        (
            "\"orientations\": [\"N\", \"FN\"]",
            InputError::NoOrientations {
                component: "u_ram".into(),
            },
        ),
        (
            "\"halo\": { \"left\": 400",
            InputError::NegativeHalo {
                component: "u_ram".into(),
            },
        ),
        (
            "\"density\": 0.8",
            InputError::Density {
                module: "mod_a".into(),
            },
        ),
        (
            "\"sites\": 8, \"rows\": 3",
            InputError::ShapeBelowMinimum {
                module: "mod_a".into(),
                shape: ariadne_pnr::floorplan::Shape { sites: 3, rows: 3 },
            },
        ),
        (
            "\"pitch\": 1600",
            InputError::StrapPitch {
                block: "u_ram".into(),
                axis: Axis::X,
                pitch: 0,
            },
        ),
        (
            "\"x0\": 1600",
            InputError::CoreOffGrid {
                axis: Axis::X,
                coordinate: 1650,
            },
        ),
        (
            "\"area\": 2800000",
            InputError::AreaMismatch {
                module: "mod_b".into(),
                declared: 1,
                members: 2_800_000,
            },
        ),
        (
            "\"inter_block\": 2000",
            InputError::Weight {
                name: "inter_block",
            },
        ),
        ("\"budget\": 200000", InputError::Budget),
    ];
    let replacements = [
        "\"component\": \"nope\"",
        "\"orientations\": []",
        "\"halo\": { \"left\": -400",
        "\"density\": 1.5",
        "\"sites\": 3, \"rows\": 3",
        "\"pitch\": 0, \"phase\": 1600",
        "\"x0\": 1650",
        "\"area\": 1",
        "\"inter_block\": -1",
        "\"budget\": 0",
    ];
    for ((find, expected), replacement) in cases.into_iter().zip(replacements) {
        let text = base.replace(find, replacement);
        assert_ne!(text, base, "the fixture must contain {find}");
        let request = Request::parse_json(&text).unwrap();
        assert_eq!(
            floorplan(&design, &technology, &request).unwrap_err(),
            FloorplanError::Input(expected),
            "{replacement}"
        );
    }
    // Malformed requests do not read at all.
    assert!(matches!(
        Request::parse_json("{\"schema\":\"ariadne-pnr/floorplan-request/2\"}"),
        Err(InputError::Schema(_))
    ));
    assert!(matches!(
        Request::parse_json("{\"schema\": 1}"),
        Err(InputError::Format(_))
    ));
    assert!(
        Request::parse_json(&base.replace("\"budget\": 200000", "\"budget\": 200000.5")).is_err()
    );
    // A design that already has regions, or a block that is fixed.
    let request = Request::parse_json(&base).unwrap();
    let mut with_region = design.clone();
    with_region.regions.push(Region {
        name: "old".into(),
        rects: vec![[(0, 0), (200, 2000)]],
        kind: None,
    });
    assert_eq!(
        floorplan(&with_region, &technology, &request).unwrap_err(),
        FloorplanError::Input(InputError::ExistingRegions)
    );
    let mut fixed = design.clone();
    let ram = fixed
        .components
        .iter_mut()
        .find(|c| c.name == "u_ram")
        .unwrap();
    ram.placement = Placement::Fixed(Position {
        location: (1600, 4000),
        orientation: Orientation::N,
    });
    assert_eq!(
        floorplan(&fixed, &technology, &request).unwrap_err(),
        FloorplanError::Input(InputError::ComponentNotMovable {
            component: "u_ram".into()
        })
    );
}

#[test]
fn proven_infeasibility_is_typed_and_names_the_axis() {
    let (design, technology, _) = fixture();
    let base = read("request.json");
    let run = |text: &str| floorplan(&design, &technology, &Request::parse_json(text).unwrap());
    // A strap phase no site of the grid reaches: sites at 1600 + 200k,
    // straps at 1700 + 1600k.
    let clash = base.replace("\"phase\": 1600", "\"phase\": 1700");
    assert_eq!(
        run(&clash).unwrap_err(),
        FloorplanError::Infeasible(Infeasible::StrapPhase {
            block: "u_ram".into(),
            axis: Axis::X,
            site_pitch: 200,
            grid_origin: 1600,
            strap_pitch: 1600,
            strap_phase: 1700,
        })
    );
    // A macro taller than the core along y, and wider along x.
    let tall = base.replace("\"y1\": 28000", "\"y1\": 8000");
    assert_eq!(
        run(&tall).unwrap_err(),
        FloorplanError::Infeasible(Infeasible::SpanExceedsCore {
            block: "u_ram".into(),
            axis: Axis::Y,
            span: 4800,
            core_span: 4000,
        })
    );
    let narrow = base.replace("\"x1\": 13600", "\"x1\": 5000");
    assert_eq!(
        run(&narrow).unwrap_err(),
        FloorplanError::Infeasible(Infeasible::SpanExceedsCore {
            block: "u_ram".into(),
            axis: Axis::X,
            span: 3800,
            core_span: 3400,
        })
    );
    // A strap that fits the grid but has no position inside the core:
    // 20000 apart from 0, and the macro with its halo fits 2000 to 10200.
    let far = base.replace(
        "\"pitch\": 1600, \"phase\": 1600",
        "\"pitch\": 20000, \"phase\": 0",
    );
    assert_eq!(
        run(&far).unwrap_err(),
        FloorplanError::Infeasible(Infeasible::NoGridPosition {
            block: "u_ram".into(),
            axis: Axis::X,
        })
    );
    // Every shape too small for the members at the density, and every
    // shape narrower than the widest member.
    // 1/1024 is a binary fraction, so the site count is exact.
    let dense = base.replace("\"density\": 0.8", "\"density\": 0.0009765625");
    assert_eq!(
        run(&dense).unwrap_err(),
        FloorplanError::Infeasible(Infeasible::InsufficientCapacity {
            module: "mod_a".into(),
            required_sites: 15_360,
            largest_shape_sites: 24,
        })
    );
    let thin = base
        .replace(
            "\"shapes\": [ { \"sites\": 8, \"rows\": 3 }, { \"sites\": 4, \"rows\": 6 }, { \"sites\": 6, \"rows\": 4 } ]",
            "\"shapes\": [ { \"sites\": 2, \"rows\": 12 }, { \"sites\": 1, \"rows\": 12 } ]",
        )
        .replace("\"min_sites\": 4", "\"min_sites\": 1");
    assert_eq!(
        run(&thin).unwrap_err(),
        FloorplanError::Infeasible(Infeasible::RegionTooNarrow {
            module: "mod_a".into(),
            required_sites: 3,
            widest_shape_sites: 2,
        })
    );
}

#[test]
fn the_error_report_names_the_class() {
    let (design, technology, _) = fixture();
    let base = read("request.json");
    let request =
        Request::parse_json(&base.replace("\"budget\": 200000", "\"budget\": 1")).unwrap();
    let error = floorplan(&design, &technology, &request).unwrap_err();
    assert_eq!(
        error,
        FloorplanError::BudgetExhausted { budget: 1, used: 1 }
    );
    let json = error.to_json();
    assert!(json.starts_with(&format!(
        "{{\"schema\":\"{SCHEMA}\",\"error\":{{\"class\":\"budget_exhausted\""
    )));
    assert!(json.contains("\"budget\":1,\"used\":1}"));
    let json = FloorplanError::Infeasible(Infeasible::SpanExceedsCore {
        block: "u_ram".into(),
        axis: Axis::Y,
        span: 4800,
        core_span: 6000,
    })
    .to_json();
    assert!(json.contains("\"class\":\"infeasible\",\"code\":\"span_exceeds_core\""));
    assert!(json.contains("\"block\":\"u_ram\",\"axis\":\"y\",\"span\":4800,\"core_span\":6000"));
    let json = FloorplanError::Input(InputError::Density {
        module: "mod_a".into(),
    })
    .to_json();
    assert!(json.contains("\"class\":\"input\",\"code\":\"density\""));
}

#[test]
fn cli_def_passes_validate_place_and_verify() {
    let dir = scratch("place");
    let (def_out, report_path) = cli(&dir, 0);
    let technology = lef::parse(&read("technology.lef")).unwrap();
    let (input, _, _) = fixture();
    let out = def::validate(&std::fs::read_to_string(&def_out).unwrap(), &technology).unwrap();
    let report = std::fs::read_to_string(&report_path).unwrap();
    assert!(report.contains("\"schema\":\"ariadne-pnr/floorplan/1\""));
    // The fixed macros and their halos survive unchanged.
    for name in ["u_ram", "u_soc", "u_ram2"] {
        let before = input.components.iter().find(|c| c.name == name).unwrap();
        let after = out.components.iter().find(|c| c.name == name).unwrap();
        assert!(matches!(after.placement, Placement::Fixed(_)), "{name}");
        assert_eq!(after.model, before.model);
    }
    let ram = out.components.iter().find(|c| c.name == "u_ram").unwrap();
    assert_eq!(
        ram.options.halo,
        Some(ariadne_pnr::def::Halo {
            soft: false,
            left: 400,
            bottom: 800,
            right: 200,
            top: 0
        })
    );
    // Every member is placed inside its own fence, no other cell inside
    // any fence, and the verifier reports nothing.
    let placed = place(&out, &technology, &GlobalPlaceOptions::default()).unwrap();
    let design = &placed.legalized.design;
    let verification = verify(design, &technology).unwrap();
    assert!(verification.is_legal(), "{:?}", verification.violations);
    assert_eq!(verification.violation_count, 0);
    let membership = design.region_membership().unwrap();
    for (index, component) in design.components.iter().enumerate() {
        let Placement::Placed(position) = component.placement else {
            continue;
        };
        let (w, h) = size(&technology, &component.model);
        let footprint = [
            position.location.0,
            position.location.1,
            position.location.0 + w,
            position.location.1 + h,
        ];
        for (region, rects) in design.regions.iter().enumerate() {
            let inside = rects.rects.iter().any(|&[a, b]| {
                a.0 <= footprint[0]
                    && a.1 <= footprint[1]
                    && footprint[2] <= b.0
                    && footprint[3] <= b.1
            });
            let is_member = membership.region_of[index] == Some(region);
            assert_eq!(inside, is_member, "{} in {}", component.name, rects.name);
        }
    }
    assert!(!verification
        .violations
        .iter()
        .any(|v| v.kind == ViolationKind::KeepOut));
    assert_eq!(placed.legalized.stats.cells, design.components.len() - 3);
}

#[test]
fn cli_output_is_deterministic_and_matches_the_expected_bytes() {
    let first = scratch("first");
    let second = scratch("second");
    let (def_a, report_a) = cli(&first, 0);
    let (def_b, report_b) = cli(&second, 0);
    let def_a = std::fs::read(def_a).unwrap();
    let report_a = std::fs::read(report_a).unwrap();
    assert_eq!(def_a, std::fs::read(def_b).unwrap());
    assert_eq!(report_a, std::fs::read(report_b).unwrap());
    assert_eq!(def_a, read("expected.def").as_bytes());
    assert_eq!(report_a, read("expected.json").as_bytes());
    // A failure writes no DEF and prints the error as JSON.
    let third = scratch("failure");
    let def_out = third.join("out.def");
    let request = read("request.json").replace("\"budget\": 200000", "\"budget\": 1");
    let request_path = third.join("request.json");
    std::fs::write(&request_path, request).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_ariadne-floorplan"))
        .arg("--lef")
        .arg(Path::new(FIXTURE).join("technology.lef"))
        .arg("--def")
        .arg(Path::new(FIXTURE).join("design.def"))
        .arg("--request")
        .arg(&request_path)
        .arg("--def-out")
        .arg(&def_out)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(!def_out.exists());
    assert!(String::from_utf8_lossy(&output.stderr).contains("\"class\":\"budget_exhausted\""));
}

#[test]
fn the_die_is_read_from_two_corners_in_either_order_or_a_closed_ring() {
    let (design, technology, request) = fixture();
    let expected = floorplan(&design, &technology, &request)
        .unwrap()
        .report
        .to_json();
    let def = read("design.def");
    let corners = "DIEAREA ( 0 0 ) ( 14000 30000 ) ;";
    assert!(def.contains(corners));
    // The upper right corner comes first.
    let reversed = def.replace(corners, "DIEAREA ( 14000 30000 ) ( 0 0 ) ;");
    let design = def::validate(&reversed, &technology).unwrap();
    let report = floorplan(&design, &technology, &request).unwrap().report;
    assert_eq!(report.to_json(), expected);
    // The command writes the same bytes for a closed ring, apart from the
    // outline it was given.
    let ring = "DIEAREA ( 0 0 ) ( 14000 0 ) ( 14000 30000 ) ( 0 30000 ) ( 0 0 ) ;";
    let dir = scratch("ring");
    let input = dir.join("ring.def");
    std::fs::write(&input, def.replace(corners, ring)).unwrap();
    let (def_out, report) = cli_on(&dir, &input, 0);
    assert_eq!(
        std::fs::read(def_out).unwrap(),
        read("expected.def").replace(corners, ring).as_bytes()
    );
    assert_eq!(
        std::fs::read(report).unwrap(),
        read("expected.json").as_bytes()
    );

    // Without a point, or taken across the diagonal, an outline is no
    // rectangle; of one point, it is one without area, which holds no core.
    let (mut design, _, _) = fixture();
    for (points, error) in [
        (vec![], FloorplanError::Input(InputError::UnsupportedDie)),
        (
            vec![(0, 0), (14000, 30000), (14000, 0), (0, 30000)],
            FloorplanError::Input(InputError::UnsupportedDie),
        ),
        (
            vec![(0, 0)],
            FloorplanError::Input(InputError::CoreOutsideDie),
        ),
    ] {
        design.die_area = Some(DieArea { points });
        assert_eq!(
            floorplan(&design, &technology, &request).unwrap_err(),
            error
        );
    }
}

#[test]
fn a_blockage_holds_a_hard_block_in_both_searches() {
    let technology = library();
    let core = core(16, 2);
    let mut input = design(
        core,
        &full_rows(2, 16),
        vec![unplaced("u_ram", "RAM")],
        vec![],
        vec![],
    );
    input.blockages = vec![def::Blockage::Placement(def::PlacementBlockage {
        limit: None,
        pushdown: false,
        component: None,
        rects: vec![[(core.0, core.1), (core.2, core.3)]],
    })];
    for budget in [1, 10_000] {
        let req = request(
            core,
            &blocks(&[hard("u_ram", &["N"], "")], &[]),
            "{\"area\":1,\"inter_block\":1,\"io\":1}",
            budget,
        );
        let error = floorplan(&input, &technology, &req).unwrap_err();
        let expected = if budget == 1 {
            FloorplanError::BudgetExhausted { budget, used: 1 }
        } else {
            FloorplanError::Infeasible(Infeasible::NoPlacement {
                blocks: vec!["u_ram".into()],
            })
        };
        assert_eq!(error, expected);
    }
}

#[test]
fn a_member_name_read_as_a_pattern_must_bind_only_members() {
    let technology = library();
    let core = core(16, 2);
    let input = design(
        core,
        &full_rows(2, 16),
        vec![unplaced("a%0", "G2"), unplaced("ab0", "G2")],
        vec![],
        vec![],
    );
    let req = request(
        core,
        &blocks(&[], &[soft("m", &["a%0"], "1.0", &[(4, 1)], "")]),
        "{\"area\":1,\"inter_block\":1,\"io\":1}",
        100,
    );
    assert_eq!(
        floorplan(&input, &technology, &req).unwrap_err(),
        FloorplanError::Input(InputError::MemberPattern {
            component: "a%0".into(),
            also: "ab0".into(),
        })
    );
}

#[test]
fn rows_and_shapes_the_fence_cannot_use_are_typed_errors() {
    let technology = library();
    let core = core(8, 1);
    let members = || vec![unplaced("m0", "G2")];
    let run = |rows: &[(i64, i64, i64)], sites: i64| {
        let input = design(core, rows, members(), vec![], vec![]);
        let req = request(
            core,
            &blocks(&[], &[soft("m", &["m0"], "1.0", &[(sites, 1)], "")]),
            "{\"area\":1,\"inter_block\":1,\"io\":1}",
            100,
        );
        floorplan(&input, &technology, &req).map(|_| ())
    };
    assert!(matches!(
        run(&[(0, 0, 3), (0, 0, 3)], 4),
        Err(FloorplanError::Input(InputError::RowUnsupported { .. }))
    ));
    assert!(matches!(
        run(&[(0, 0, 8)], (1 << 61) + 2),
        Err(FloorplanError::Input(InputError::Overflow { .. }))
    ));
}

#[test]
fn a_hard_block_without_a_cell_on_both_axes_is_infeasible() {
    let technology = library();
    // 4000 by 4000 DBU: SOC fits each axis in a different orientation.
    let core = core(20, 2);
    let input = design(
        core,
        &full_rows(2, 20),
        vec![unplaced("u_soc", "SOC")],
        vec![],
        vec![],
    );
    let req = request(
        core,
        &blocks(&[hard("u_soc", &["N", "W"], "")], &[]),
        "{\"area\":1,\"inter_block\":1,\"io\":1}",
        1,
    );
    assert!(matches!(
        floorplan(&input, &technology, &req),
        Err(FloorplanError::Infeasible(_))
    ));
}

#[test]
fn a_budget_ending_mid_block_keeps_the_best_placement() {
    let technology = library();
    let core = core(60, 6);
    let input = design(
        core,
        &full_rows(6, 60),
        vec![unplaced("u_ram2", "RAM")],
        vec![("clk", "n0", 6800, 0)],
        vec![("n0", vec![pin("u_ram2", "Q")])],
    );
    let objective = |budget| {
        let req = request(
            core,
            &blocks(&[hard("u_ram2", &["N"], "")], &[]),
            "{\"area\":0,\"inter_block\":0,\"io\":1}",
            budget,
        );
        floorplan(&input, &technology, &req)
            .unwrap()
            .report
            .objective
    };
    let costs: Vec<i128> = (1..40).map(objective).collect();
    assert!(costs.windows(2).all(|w| w[1] <= w[0]), "{costs:?}");
}

#[test]
fn the_library_scale_does_not_change_the_floorplan() {
    let (design, technology, request) = fixture();
    let fine =
        lef::parse(&LIBRARY.replace("DATABASE MICRONS 1000", "DATABASE MICRONS 2000")).unwrap();
    assert_ne!(technology.scale, fine.scale);
    assert_eq!(
        floorplan(&design, &fine, &request).unwrap().design,
        floorplan(&design, &technology, &request).unwrap().design
    );
}

const AREA_ONLY: &str = r#"{"area":1,"inter_block":0,"io":0}"#;

#[test]
fn fence_needs_a_contiguous_run_for_its_widest_member() {
    let core = core(3, 3);
    let input = design(
        core,
        &[(0, 0, 2), (1, 0, 1), (2, 0, 3)],
        vec![unplaced("g", "G3")],
        vec![],
        vec![],
    );
    let technology = library();
    // The lower two rows offer three sites in total, but no run of three.
    for budget in [2, 100] {
        let req = request(
            core,
            &blocks(&[], &[soft("m", &["g"], "1", &[(3, 2)], "")]),
            AREA_ONLY,
            budget,
        );
        let result = floorplan(&input, &technology, &req).unwrap();
        assert_eq!(block(&result.report, "m").location, (GRID.0, GRID.1 + ROW));
        place(&result.design, &technology, &GlobalPlaceOptions::default()).unwrap();
    }
}

#[test]
fn fence_members_can_use_different_row_orientations() {
    let core = core(3, 2);
    let input = design(
        core,
        &[(0, 0, 2), (1, 0, 3)],
        vec![unplaced("a", "G2"), unplaced("b", "G3")],
        vec![],
        vec![],
    );
    let mut technology = library();
    technology
        .macros
        .iter_mut()
        .find(|m| m.name == "G2")
        .unwrap()
        .symmetry = vec![lef::Symmetry::Y];
    for budget in [1, 100] {
        let req = request(
            core,
            &blocks(&[], &[soft("m", &["a", "b"], "1", &[(3, 2)], "")]),
            AREA_ONLY,
            budget,
        );
        let result = floorplan(&input, &technology, &req).unwrap();
        assert_eq!(block(&result.report, "m").available_sites, Some(5));
        place(&result.design, &technology, &GlobalPlaceOptions::default()).unwrap();
    }
}

#[test]
fn total_fence_capacity_cannot_hide_a_shortfall_on_compatible_rows() {
    // Seven sites for seven sites of demand. The two G2 cells can use only
    // the three N sites, while the G3 can use either row orientation.
    let core = core(4, 2);
    let input = design(
        core,
        &[(0, 0, 3), (1, 0, 4)],
        vec![
            unplaced("a", "G2"),
            unplaced("b", "G2"),
            unplaced("c", "G3"),
        ],
        vec![],
        vec![],
    );
    let mut technology = library();
    technology
        .macros
        .iter_mut()
        .find(|m| m.name == "G2")
        .unwrap()
        .symmetry = vec![lef::Symmetry::Y];
    for budget in [1, 100] {
        let req = request(
            core,
            &blocks(&[], &[soft("m", &["a", "b", "c"], "1", &[(4, 2)], "")]),
            AREA_ONLY,
            budget,
        );
        let error = floorplan(&input, &technology, &req).unwrap_err();
        assert!(matches!(
            (budget, error),
            (1, FloorplanError::BudgetExhausted { .. }) | (100, FloorplanError::Infeasible(_))
        ));
    }
}

#[test]
fn annealing_keeps_a_feasible_repair_even_when_it_costs_more() {
    let core = core(4, 1);
    let input = design(
        core,
        &full_rows(1, 4),
        vec![unplaced("a", "G2"), unplaced("b", "G2")],
        vec![],
        vec![],
    );
    let req_blocks = blocks(
        &[
            hard("a", &["N"], ""),
            hard("b", &["N"], r#","strap":{"x":{"pitch":1000,"phase":600}}"#),
        ],
        &[],
    );
    for weight in [1, 1_000_000] {
        let mut req = request(core, &req_blocks, AREA_ONLY, 5);
        req.seed = 15;
        req.weights.area = weight;
        let result = floorplan(&input, &library(), &req).unwrap();
        assert_eq!(
            block(&result.report, "a").location,
            (GRID.0 + 2 * SITE, GRID.1)
        );
        assert_eq!(block(&result.report, "b").location, GRID);
    }
}

#[test]
fn input_halo_survives_fixing_and_must_fit_the_core() {
    let halo = def::Halo {
        soft: true,
        left: SITE,
        bottom: 0,
        right: 0,
        top: 0,
    };
    let mut ram = unplaced("ram", "RAM");
    ram.options.halo = Some(halo);
    for sites in [16, 17] {
        let core = core(sites, 2);
        let input = design(
            core,
            &full_rows(2, sites),
            vec![ram.clone()],
            vec![],
            vec![],
        );
        let req = request(
            core,
            &blocks(&[hard("ram", &["FN"], "")], &[]),
            AREA_ONLY,
            100,
        );
        let result = floorplan(&input, &library(), &req);
        if sites == 16 {
            assert!(matches!(
                result,
                Err(FloorplanError::Infeasible(Infeasible::SpanExceedsCore {
                    axis: Axis::X,
                    ..
                }))
            ));
        } else {
            let result = result.unwrap();
            assert_eq!(result.design.components[0].options.halo, Some(halo));
            assert_eq!(
                block(&result.report, "ram").halo,
                Some([core.0, core.1, core.2, core.3])
            );
        }
    }
}

#[test]
fn requested_halo_and_input_halo_both_constrain_the_placement() {
    let core = core(18, 2);
    let mut ram = unplaced("ram", "RAM");
    ram.options.halo = Some(def::Halo {
        soft: true,
        left: SITE,
        bottom: 0,
        right: 0,
        top: 0,
    });
    let input = design(core, &full_rows(2, 18), vec![ram], vec![], vec![]);
    let req = request(
        core,
        &blocks(
            &[hard(
                "ram",
                &["N"],
                r#","halo":{"left":0,"bottom":0,"right":200,"top":0}"#,
            )],
            &[],
        ),
        AREA_ONLY,
        100,
    );
    let result = floorplan(&input, &library(), &req).unwrap();
    assert_eq!(
        block(&result.report, "ram").location,
        (core.0 + SITE, core.1)
    );
    assert_eq!(
        result.design.components[0].options.halo,
        Some(def::Halo {
            soft: false,
            left: SITE,
            bottom: 0,
            right: SITE,
            top: 0
        })
    );
}

#[test]
fn a_proposed_halo_cannot_cover_an_existing_fixed_macro() {
    let core = core(32, 2);
    let mut fixed = unplaced("fixed", "RAM");
    fixed.placement = Placement::Fixed(Position {
        location: GRID,
        orientation: Orientation::N,
    });
    let input = design(
        core,
        &full_rows(2, 32),
        vec![fixed, unplaced("ram", "RAM")],
        vec![],
        vec![],
    );
    for budget in [1, 100] {
        let req = request(
            core,
            &blocks(
                &[hard(
                    "ram",
                    &["N"],
                    r#","halo":{"left":3200,"bottom":0,"right":0,"top":0}"#,
                )],
                &[],
            ),
            AREA_ONLY,
            budget,
        );
        let error = floorplan(&input, &library(), &req).unwrap_err();
        assert!(matches!(
            (budget, error),
            (1, FloorplanError::BudgetExhausted { .. }) | (100, FloorplanError::Infeasible(_))
        ));
    }
}

#[test]
fn objective_overflow_is_a_typed_error_in_both_searches() {
    let core = core(100_000_000, 1_000_000);
    let mut technology = library();
    technology
        .macros
        .iter_mut()
        .find(|m| m.name == "RAM")
        .unwrap()
        .size = Some((20_000_000_000, 2_000_000_000));
    let input = design(
        core,
        &[(0, 0, 1)],
        vec![unplaced("ram", "RAM")],
        vec![],
        vec![],
    );
    for budget in [1, 100] {
        let mut req = request(
            core,
            &blocks(&[hard("ram", &["N"], "")], &[]),
            AREA_ONLY,
            budget,
        );
        req.weights.area = 9_000_000_000_000_000_000;
        assert!(matches!(
            floorplan(&input, &technology, &req),
            Err(FloorplanError::Input(InputError::Overflow { .. }))
        ));
    }
}

#[test]
fn weighted_hpwl_overflow_is_reported_before_writing_the_report() {
    let core = core(16, 2);
    let edge = 6_000_000_000_000_000_000;
    let mut input = design(
        core,
        &full_rows(2, 16),
        vec![unplaced("ram", "RAM")],
        vec![("west", "n", -edge, core.1), ("east", "n", edge, core.1)],
        vec![("n", vec![pin("ram", "Q")])],
    );
    input.die_area.as_mut().unwrap().points = vec![(-edge - 1000, 0), (edge + 1000, core.3 + 1000)];
    let mut req = request(
        core,
        &blocks(&[hard("ram", &["N"], "")], &[]),
        AREA_ONLY,
        100,
    );
    req.weights.io = 1;
    let report = floorplan(&input, &library(), &req).unwrap().report;
    assert!(report.hpwl.io >= i128::from(edge) * 4);
    req.weights.io = i64::MAX;
    assert!(matches!(
        floorplan(&input, &library(), &req),
        Err(FloorplanError::Input(InputError::Overflow { .. }))
    ));
}

#[test]
fn invalid_generated_identifiers_are_library_input_errors() {
    let (design, technology, mut req) = fixture();
    for name in ["my module", "", ")", "#comment"] {
        req.soft[0].name = name.into();
        let error = floorplan(&design, &technology, &req).unwrap_err();
        assert!(matches!(error, FloorplanError::Input(_)));
        assert!(error.to_json().contains(r#""code":"invalid_identifier""#));
    }
}

#[test]
fn a_choice_with_an_empty_axis_skips_the_entire_grid() {
    let sites = 10_000_000_000;
    let core = core(sites, 1);
    let mut technology = library();
    technology
        .macros
        .iter_mut()
        .find(|m| m.name == "RAM")
        .unwrap()
        .size = Some((sites * SITE, ROW));
    let mut input = design(
        core,
        &[(0, 0, 1)],
        vec![unplaced("ram", "RAM")],
        vec![],
        vec![],
    );
    // The first orientation has billions of X positions and zero Y
    // positions. The second has just one cell.
    for budget in [1, 2] {
        let req = request(
            core,
            &blocks(&[hard("ram", &["W", "N"], "")], &[]),
            AREA_ONLY,
            budget,
        );
        let result = floorplan(&input, &technology, &req).unwrap();
        assert_eq!(result.report.evaluations, 1);
        assert_eq!(
            block(&result.report, "ram").orientation,
            Some(Orientation::N)
        );
    }
    input.blockages = vec![def::Blockage::Placement(def::PlacementBlockage {
        limit: None,
        pushdown: false,
        component: None,
        rects: vec![[GRID, (GRID.0 + SITE, GRID.1 + ROW)]],
    })];
    let req = request(
        core,
        &blocks(&[hard("ram", &["W", "N"], "")], &[]),
        AREA_ONLY,
        2,
    );
    assert_eq!(
        floorplan(&input, &technology, &req).unwrap_err(),
        FloorplanError::Infeasible(Infeasible::NoPlacement {
            blocks: vec!["ram".into()]
        })
    );
}

#[test]
fn cli_reports_an_invalid_module_name_as_json_without_emitting_def() {
    let dir = scratch("name");
    let request = dir.join("request.json");
    std::fs::write(&request, read("request.json").replace("mod_a", "my module")).unwrap();
    let def_out = dir.join("out.def");
    let output = Command::new(env!("CARGO_BIN_EXE_ariadne-floorplan"))
        .arg("--lef")
        .arg(Path::new(FIXTURE).join("technology.lef"))
        .arg("--def")
        .arg(Path::new(FIXTURE).join("design.def"))
        .arg("--request")
        .arg(request)
        .arg("--def-out")
        .arg(&def_out)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8(output.stderr)
        .unwrap()
        .contains(r#""class":"input","code":"invalid_identifier""#));
    assert!(!def_out.exists());
}

#[test]
fn a_repeated_known_key_reads_as_its_first_value() {
    let read = |text: &str| Request::parse_json(text);
    let request = read(
        "{\"schema\": \"ariadne-pnr/floorplan-request/1\", \
         \"core\": {\"x0\": 0, \"y0\": 0, \"x1\": 7, \"y1\": 9, \"x1\": 8}, \
         \"budget\": 5, \"budget\": \"x\", \"hard\": null}",
    )
    .unwrap();
    assert_eq!((request.core.x1, request.budget), (7, 5));
    assert!(request.hard.is_empty() && request.soft.is_empty());
}
