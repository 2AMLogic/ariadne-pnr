//! The floorplan of a design that has none: from a LEF library and a mapped,
//! flat Verilog netlist to a DEF with `DIEAREA`, `ROW`, `TRACKS`, unplaced
//! `COMPONENTS`, `PINS` and `NETS`. `ariadne-init-floorplan` is the command
//! over [`init_floorplan`]. [`crate::floorplan`] is a different stage: it
//! places macros in a floorplan that exists.
//!
//! # Netlist
//!
//! The netlist is read by the engine's own reader of flat structural Verilog
//! (IEEE Std 1364-2005): one module of `input`, `output`, `inout` and `wire`
//! declarations, scalar or vector, instances with named connections to a
//! scalar or a bit select, and `assign` statements that tie nets together.
//! An escaped identifier is taken when it holds only letters, digits, `_`,
//! `$` and `.`. Constants, expressions, implicit nets, positional
//! connections, parameters and behavioural code are refused
//! ([`InitError::Unsupported`]). Supply pins are left to [`crate::power`],
//! so a netlist that connects one is refused.
//!
//! A vector port gives one DEF pin per bit, `name[i]`, and each connected bit
//! gives a net of its own name. A port with no connection keeps its net.
//! An `assign` of nets alone is read as one net under one of its names: the
//! smallest of its port bits, else its smallest bit name. One that is not the
//! only driver of its left side is refused, since one DEF net cannot keep the
//! drivers apart.
//!
//! # Die, core and rows
//!
//! The die and core are either given, or derived from a target utilization:
//! the core holds the area of the cells divided by the utilization, is
//! `height / width = aspect ratio`, each side rounded up to the manufacturing
//! grid, and lies `core margin` inside a die at the origin.
//!
//! The rows' lower left corner is the core's, rounded up to a multiple of the
//! site's width and height. Rows hold the whole sites and the whole rows that
//! then fit in the core, alternate `N` and `FS` from the bottom, and are
//! named `ROW_<i>`. The *achieved* utilization is the area of the cells over
//! the area of the row sites. Snapping only removes area, so it is at least
//! the requested one.
//!
//! # Tracks
//!
//! Each routing layer of the LEF gives a `TRACKS X` and a `TRACKS Y`, from
//! the x and y members of its `PITCH` and `OFFSET`. Tracks are at
//! `offset + k * pitch` from the design origin (LEF/DEF 5.8, “Layer
//! (Routing)”), wherever a wire of the layer's `WIDTH` on the track lies
//! inside the die, so a track whose wire would cross an edge is left out. An omitted `OFFSET` is
//! half the pitch of the axis, rounded down to a DBU. A direction with no
//! such position in the die has no statement.

mod verilog;

use crate::def::{
    Axis, Component, ComponentOptions, Connection, Design, DieArea, Net, Orientation, Pin, Row,
    RowRepeat, Tracks, Use, DEF_CONVERSION_FACTORS,
};
use crate::geometry::Dbu;
use crate::lef::{AxisValues, LayerKind, Macro, PinDirection, PinUse, Technology};
use crate::metrics::json::Writer;
use std::collections::{HashMap, HashSet};
use std::fmt;

/// The schema of [`Report::to_json`].
pub const SCHEMA: &str = "ariadne-pnr/init-floorplan/1";
/// The largest die coordinate, in DBU.
const MAX_COORDINATE: i64 = 1 << 40;
/// The most rows a floorplan may have.
const MAX_ROWS: i64 = 1 << 20;

/// How the die and the core are chosen. Lengths are DBUs of the LEF.
#[derive(Debug, Clone, PartialEq)]
pub enum Outline {
    /// Both boxes, as lower left and upper right corners.
    Boxes { die: [Dbu; 4], core: [Dbu; 4] },
    Utilization {
        /// Percent of the core the cells are to fill, over 0 and at most 100.
        utilization_pct: f64,
        /// Core height over core width.
        aspect_ratio: f64,
        core_margin: Dbu,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Options {
    /// The module of the netlist, and the name of the design.
    pub top: String,
    /// The LEF `SITE` of the rows.
    pub site: String,
    pub outline: Outline,
}

/// Why no floorplan was made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InitError {
    /// The netlist is not Verilog.
    Syntax { line: usize, message: String },
    /// The netlist uses something the reader does not take.
    Unsupported { line: usize, what: String },
    /// The netlist has no module of the top name.
    MissingTop(String),
    /// An instance is of another module of the netlist.
    Hierarchical { instance: String, module: String },
    /// An instance is of a cell the LEF does not declare.
    UnknownCell { instance: String, cell: String },
    /// The LEF declares the cell of an instance more than once, or without a
    /// `SIZE`.
    UnusableCell { cell: String, reason: &'static str },
    /// An instance connects a pin its cell does not have.
    UnknownPin {
        instance: String,
        cell: String,
        pin: String,
    },
    /// The netlist connects a power or ground pin.
    SupplyConnection { instance: String, pin: String },
    /// A signal input of a cell has no net.
    UnconnectedInput {
        instance: String,
        cell: String,
        pin: String,
    },
    /// The LEF has no site of this name.
    UnknownSite(String),
    /// An option is out of its range.
    Option(String),
    /// The LEF cannot give a floorplan.
    Library(String),
    /// The rows of the core do not hold the cells.
    CoreTooSmall {
        /// The sites the cells cover, and those the rows have.
        needed_sites: i128,
        row_sites: i128,
        /// The sites of a row and the number of rows.
        sites_per_row: i64,
        rows: i64,
    },
}

impl fmt::Display for InitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Syntax { line, message } => write!(f, "netlist line {line}: {message}"),
            Self::Unsupported { line, what } => {
                write!(f, "netlist line {line}: {what} is not supported")
            }
            Self::MissingTop(top) => write!(f, "the netlist has no module {top}"),
            Self::Hierarchical { instance, module } => write!(
                f,
                "instance {instance} is of module {module}: a hierarchical netlist is not supported"
            ),
            Self::UnknownCell { instance, cell } => {
                write!(f, "instance {instance} is of {cell}, which the LEF does not declare")
            }
            Self::UnusableCell { cell, reason } => write!(f, "cell {cell} {reason}"),
            Self::UnknownPin {
                instance,
                cell,
                pin,
            } => write!(f, "instance {instance} connects {pin}, which {cell} does not have"),
            Self::SupplyConnection { instance, pin } => write!(
                f,
                "instance {instance} connects its supply pin {pin}: supply nets are not read from the netlist"
            ),
            Self::UnconnectedInput {
                instance,
                cell,
                pin,
            } => write!(f, "input {pin} of instance {instance} ({cell}) is not connected"),
            Self::UnknownSite(site) => write!(f, "the LEF has no SITE {site}"),
            Self::Option(message) | Self::Library(message) => f.write_str(message),
            Self::CoreTooSmall {
                needed_sites,
                row_sites,
                sites_per_row,
                rows,
            } => write!(
                f,
                "the core is too small for the cells: they cover {needed_sites} sites and {rows} rows of {sites_per_row} sites hold {row_sites}"
            ),
        }
    }
}

impl std::error::Error for InitError {}

/// The counts and areas of a floorplan.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub design: String,
    pub dbu_per_micron: i64,
    pub die: [Dbu; 4],
    pub core: [Dbu; 4],
    pub site: String,
    pub rows: usize,
    pub sites_per_row: i64,
    pub tracks: usize,
    pub components: usize,
    pub pins: usize,
    pub nets: usize,
    /// DBU², the sum of the `SIZE` areas of the components.
    pub cell_area: i128,
    /// DBU², the area of the row sites.
    pub row_area: i128,
    /// `None` when the boxes were given.
    pub requested_utilization_pct: Option<f64>,
    pub achieved_utilization_pct: f64,
}

impl Report {
    /// The report as JSON of the schema [`SCHEMA`].
    pub fn to_json(&self) -> String {
        let mut out = String::new();
        let mut w = Writer::new(&mut out);
        w.begin_object();
        w.key("schema");
        w.string(SCHEMA);
        w.key("design");
        w.string(&self.design);
        w.key("dbu_per_micron");
        w.int(self.dbu_per_micron);
        for (key, corners) in [("die", self.die), ("core", self.core)] {
            w.key(key);
            w.int_array(corners.map(i128::from));
        }
        w.key("site");
        w.string(&self.site);
        w.key("rows");
        w.usize(self.rows);
        w.key("sites_per_row");
        w.int(self.sites_per_row);
        for (key, value) in [
            ("tracks", self.tracks),
            ("components", self.components),
            ("pins", self.pins),
            ("nets", self.nets),
        ] {
            w.key(key);
            w.usize(value);
        }
        w.key("cell_area_dbu2");
        w.int(self.cell_area);
        w.key("row_area_dbu2");
        w.int(self.row_area);
        w.key("requested_utilization_pct");
        w.optional_float(self.requested_utilization_pct);
        w.key("achieved_utilization_pct");
        w.float(self.achieved_utilization_pct);
        w.end_object();
        out
    }
}

/// A floorplan and its report.
#[derive(Debug, Clone, PartialEq)]
pub struct Floorplan {
    pub design: Design,
    pub report: Report,
}

/// Makes the floorplan of the module `options.top` of `netlist` in `library`.
pub fn init_floorplan(
    netlist: &str,
    library: &Technology,
    options: &Options,
) -> Result<Floorplan, InitError> {
    let scale = library.scale.dbu_per_micron();
    if !DEF_CONVERSION_FACTORS.contains(&scale) {
        return Err(InitError::Library(format!(
            "DEF has no UNITS DISTANCE MICRONS {scale}, the LEF database"
        )));
    }
    let site = library
        .sites
        .iter()
        .find(|site| site.name == options.site)
        .ok_or_else(|| InitError::UnknownSite(options.site.clone()))?;
    let (site_width, site_height) = site.size;
    if site_width <= 0 || site_height <= 0 {
        return Err(InitError::Library(format!(
            "SITE {} has no area",
            site.name
        )));
    }

    let module = verilog::read(netlist, &options.top)?;
    let connected = connect(&module, library)?;
    let cell_area: i128 = connected
        .sizes
        .iter()
        .map(|&(w, h)| i128::from(w) * i128::from(h))
        .sum();

    let (die, core, requested) = outline(&options.outline, cell_area, library.manufacturing_grid)?;

    let x = round_up(core[0], site_width);
    let y = round_up(core[1], site_height);
    let sites_per_row = ((core[2] - x) / site_width).max(0);
    let row_count = ((core[3] - y) / site_height).max(0);
    if row_count > MAX_ROWS {
        return Err(InitError::Option(format!(
            "the core holds {row_count} rows, over the limit of {MAX_ROWS}"
        )));
    }
    let row_sites = i128::from(sites_per_row) * i128::from(row_count);
    let mut needed_sites = 0_i128;
    let mut fits = row_sites > 0;
    for &(width, height) in &connected.sizes {
        // The sites a cell covers, rounded up: sizes are not negative.
        let covered =
            |size: Dbu, site: Dbu| (i128::from(size) + i128::from(site) - 1) / i128::from(site);
        let across = covered(width, site_width);
        let up = covered(height, site_height);
        needed_sites += across * up;
        fits &= across <= i128::from(sites_per_row) && up <= i128::from(row_count);
    }
    if !fits || needed_sites > row_sites {
        return Err(InitError::CoreTooSmall {
            needed_sites,
            row_sites,
            sites_per_row,
            rows: row_count,
        });
    }

    let rows: Vec<Row> = (0..row_count)
        .map(|index| Row {
            name: format!("ROW_{index}"),
            site: site.name.clone(),
            origin: (x, y + index * site_height),
            orientation: if index % 2 == 0 {
                Orientation::N
            } else {
                Orientation::FS
            },
            repeat: Some(RowRepeat {
                count: (sites_per_row, 1),
                step: Some((site_width, 0)),
            }),
        })
        .collect();
    let tracks = tracks(library, die)?;
    let row_area = row_sites * i128::from(site_width) * i128::from(site_height);

    let report = Report {
        design: options.top.clone(),
        dbu_per_micron: scale,
        die,
        core,
        site: site.name.clone(),
        rows: rows.len(),
        sites_per_row,
        tracks: tracks.len(),
        components: connected.components.len(),
        pins: connected.pins.len(),
        nets: connected.nets.len(),
        cell_area,
        row_area,
        requested_utilization_pct: requested,
        achieved_utilization_pct: cell_area as f64 * 100.0 / row_area as f64,
    };
    let design = Design {
        divider_char: '/',
        busbit_chars: ('[', ']'),
        name: options.top.clone(),
        scale: Some(library.scale),
        die_area: Some(DieArea {
            points: vec![(die[0], die[1]), (die[2], die[3])],
        }),
        rows,
        tracks,
        gcell_grids: Vec::new(),
        regions: Vec::new(),
        components: connected.components,
        pins: connected.pins,
        blockages: Vec::new(),
        groups: Vec::new(),
        vias: Vec::new(),
        non_default_rules: Vec::new(),
        nets: connected.nets,
        special_nets: Vec::new(),
        net_order: Vec::new(),
    };
    Ok(Floorplan { design, report })
}

/// The least multiple of `step` that is not below `value`.
fn round_up(value: Dbu, step: Dbu) -> Dbu {
    value + (-value).rem_euclid(step)
}

/// The components, pins and nets of a netlist, and each component's size.
struct Connected {
    components: Vec<Component>,
    sizes: Vec<(Dbu, Dbu)>,
    pins: Vec<Pin>,
    nets: Vec<Net>,
}

/// The nets in the order they are first named.
#[derive(Default)]
struct Nets {
    nets: Vec<Net>,
    index: HashMap<String, usize>,
}

impl Nets {
    fn join(&mut self, name: &str, connection: Connection) {
        let index = *self.index.entry(name.to_owned()).or_insert_with(|| {
            self.nets.push(Net {
                name: name.to_owned(),
                connections: Vec::new(),
                purpose: Some(Use::Signal),
                non_default_rule: None,
                routes: Vec::new(),
            });
            self.nets.len() - 1
        });
        self.nets[index].connections.push(connection);
    }
}

fn connect(module: &verilog::Module, library: &Technology) -> Result<Connected, InitError> {
    let macros = library.macro_index();
    let mut nets = Nets::default();
    let mut pins = Vec::new();
    for port in &module.ports {
        for name in verilog::bit_names(&port.name, port.range) {
            let net = module.aliases.net(&name).to_owned();
            nets.join(&net, Connection::Pin(name.clone()));
            pins.push(Pin {
                name: name.clone(),
                net,
                special: false,
                direction: Some(port.direction),
                purpose: Some(Use::Signal),
                ports: Vec::new(),
            });
        }
    }
    let mut components = Vec::new();
    let mut sizes = Vec::new();
    for instance in &module.instances {
        let (cell, size) = cell(&macros, module, instance)?;
        sizes.push(size);
        let declared: HashMap<&str, _> = cell
            .pins
            .iter()
            .map(|pin| (pin.name.as_str(), pin))
            .collect();
        let mut joined = HashSet::new();
        for (pin, net) in &instance.connections {
            let found = declared
                .get(pin.as_str())
                .ok_or_else(|| InitError::UnknownPin {
                    instance: instance.name.clone(),
                    cell: cell.name.clone(),
                    pin: pin.clone(),
                })?;
            let Some(net) = net else { continue };
            if matches!(found.purpose, PinUse::Power | PinUse::Ground) {
                return Err(InitError::SupplyConnection {
                    instance: instance.name.clone(),
                    pin: pin.clone(),
                });
            }
            // Only an input leaves an `assign` the sole driver of its bit.
            if found.direction != PinDirection::Input {
                if let Some(line) = module.aliases.assigned(net) {
                    return Err(InitError::Unsupported {
                        line,
                        what: format!(
                            "an assign to {net}, which pin {pin} of instance {} also drives,",
                            instance.name
                        ),
                    });
                }
            }
            joined.insert(pin.as_str());
            nets.join(
                module.aliases.net(net),
                Connection::Component {
                    component: instance.name.clone(),
                    pin: pin.clone(),
                },
            );
        }
        if let Some(open) = cell.pins.iter().find(|pin| {
            pin.direction == PinDirection::Input
                && !matches!(pin.purpose, PinUse::Power | PinUse::Ground)
                && !joined.contains(pin.name.as_str())
        }) {
            return Err(InitError::UnconnectedInput {
                instance: instance.name.clone(),
                cell: cell.name.clone(),
                pin: open.name.clone(),
            });
        }
        components.push(Component {
            name: instance.name.clone(),
            model: cell.name.clone(),
            placement: crate::def::Placement::Unplaced,
            options: ComponentOptions::default(),
        });
    }
    Ok(Connected {
        components,
        sizes,
        pins,
        nets: nets.nets,
    })
}

/// The one LEF macro of an instance, and its size.
fn cell<'a>(
    macros: &HashMap<&str, Option<&'a Macro>>,
    module: &verilog::Module,
    instance: &verilog::Instance,
) -> Result<(&'a Macro, (Dbu, Dbu)), InitError> {
    let unusable = |reason| InitError::UnusableCell {
        cell: instance.cell.clone(),
        reason,
    };
    let cell = match macros.get(instance.cell.as_str()) {
        Some(Some(cell)) => *cell,
        Some(None) => return Err(unusable("is declared twice in the LEF")),
        None if module.others.contains(&instance.cell) => {
            return Err(InitError::Hierarchical {
                instance: instance.name.clone(),
                module: instance.cell.clone(),
            })
        }
        None => {
            return Err(InitError::UnknownCell {
                instance: instance.name.clone(),
                cell: instance.cell.clone(),
            })
        }
    };
    let size = cell
        .size
        .ok_or_else(|| unusable("has no SIZE in the LEF"))?;
    Ok((cell, size))
}

/// The die, the core and the requested utilization.
#[allow(clippy::type_complexity)]
fn outline(
    outline: &Outline,
    cell_area: i128,
    grid: Option<Dbu>,
) -> Result<([Dbu; 4], [Dbu; 4], Option<f64>), InitError> {
    let option = |message: &str| Err(InitError::Option(message.to_owned()));
    let bounded = |value: Dbu| (-MAX_COORDINATE..=MAX_COORDINATE).contains(&value);
    match *outline {
        Outline::Boxes { die, core } => {
            if !die.into_iter().chain(core).all(bounded) {
                return option("a die or core coordinate is out of range");
            }
            if die[0] >= die[2] || die[1] >= die[3] || core[0] >= core[2] || core[1] >= core[3] {
                return option("a die or core box is empty or its corners are reversed");
            }
            if core[0] < die[0] || core[1] < die[1] || core[2] > die[2] || core[3] > die[3] {
                return option("the core box is not inside the die box");
            }
            Ok((die, core, None))
        }
        Outline::Utilization {
            utilization_pct,
            aspect_ratio,
            core_margin,
        } => {
            if !(utilization_pct > 0.0 && utilization_pct <= 100.0) {
                return option("the utilization must be over 0 and at most 100 percent");
            }
            if !(aspect_ratio > 0.0 && aspect_ratio.is_finite()) {
                return option("the aspect ratio must be positive");
            }
            if !(0..=MAX_COORDINATE).contains(&core_margin) {
                return option("the core margin is negative or out of range");
            }
            if cell_area == 0 {
                return option("the netlist has no cell area to size a core from");
            }
            let area = cell_area as f64 * 100.0 / utilization_pct;
            let width = (area / aspect_ratio).sqrt();
            let grid = grid.filter(|&grid| grid > 0).unwrap_or(1);
            let side = |length: f64| {
                if length <= MAX_COORDINATE as f64 {
                    Ok(round_up(length.ceil() as Dbu, grid))
                } else {
                    Err(InitError::Option("the core is out of range".to_owned()))
                }
            };
            let (width, height) = (side(width)?, side(width * aspect_ratio)?);
            let core = [
                core_margin,
                core_margin,
                core_margin + width,
                core_margin + height,
            ];
            let die = [0, 0, core[2] + core_margin, core[3] + core_margin];
            Ok((die, core, Some(utilization_pct)))
        }
    }
}

/// The `TRACKS` of every routing layer over the die.
fn tracks(library: &Technology, die: [Dbu; 4]) -> Result<Vec<Tracks>, InitError> {
    let mut tracks = Vec::new();
    for layer in &library.layers {
        let LayerKind::Routing(routing) = &layer.kind else {
            continue;
        };
        let pair = |values: AxisValues| match values {
            AxisValues::One(both) => (both, both),
            AxisValues::Two(x, y) => (x, y),
        };
        let pitch = pair(routing.pitch);
        let offset = routing.offset.map_or((pitch.0 / 2, pitch.1 / 2), pair);
        for (axis, pitch, offset, low, high) in [
            (Axis::X, pitch.0, offset.0, die[0], die[2]),
            (Axis::Y, pitch.1, offset.1, die[1], die[3]),
        ] {
            if pitch <= 0 || !(-MAX_COORDINATE..=MAX_COORDINATE).contains(&offset) {
                return Err(InitError::Library(format!(
                    "layer {} has no usable PITCH and OFFSET",
                    layer.name
                )));
            }
            // Half the wire, rounded up, stays inside each edge.
            let half = routing.width.max(0) / 2 + routing.width.max(0) % 2;
            let (low, high) = (low + half, high - half);
            let start = low + (offset - low).rem_euclid(pitch);
            if start <= high {
                tracks.push(Tracks {
                    axis,
                    start,
                    count: (high - start) / pitch + 1,
                    step: pitch,
                    layers: vec![layer.name.clone()],
                });
            }
        }
    }
    Ok(tracks)
}
