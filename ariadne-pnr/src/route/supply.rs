//! Coarse signal wire supply for the global routing kernel: the capacity of
//! every wire edge, from the routing tracks, the GCell grid, the layer
//! blockages and the fixed macros of a design.
//!
//! [`supply`] reads a DEF design with its LEF library and returns a
//! [`Supply`]: the [`Grid`] of [`super::global`] with the capacity of every
//! wire edge set, the GCell grid lines it was derived from and the layer
//! stack. Via edges keep the kernel's unlimited capacity. The result is
//! signal supply in tracks. Whether a via is legal at a cell, pin access,
//! the conversion of a net to cells, wire widths and spacing rules and
//! detailed routing are separate work; a caller gives the kernel its pins
//! as cells, by hand or with [`Supply::cell`] and [`Supply::layer`].
//!
//! # Sources
//!
//! *LEF/DEF 5.8 Language Reference*, DEF syntax: “Tracks”, “Gcell Grid”,
//! “Blockages” and “Components”; LEF syntax: “Layer (Routing)”, “Macro”
//! (`ORIGIN`, `SIZE` and `Obs`) and “Layer Geometries”. Macro geometry is
//! placed by the convention the metrics and the checker use, which OpenROAD
//! confirms as an oracle.
//!
//! # Geometry
//!
//! All geometry is exact, in DEF database units. A LEF value `v` becomes
//! `v * def / lef` for the DEF and LEF units per micron; a value with no
//! exact DEF value is [`SupplyError::InexactScale`]. The two scales need
//! not agree.
//!
//! # GCell grid and cells
//!
//! Each `GCELLGRID` contributes `DO` lines at `start + k * step` for
//! `0 <= k < DO` and must declare at least two lines. The lines of an axis
//! are sorted and deduplicated into [`Supply::x_lines`] and [`Supply::y_lines`]. Column
//! `c` is `[x_lines[c], x_lines[c + 1])` and row `r` is `[y_lines[r],
//! y_lines[r + 1])`: a point on a shared line lies in the cell above it or
//! to its right, and one on the last line lies in no cell. The cell `(c, r)`
//! is the kernel's `Node { x: c, y: r, layer }`.
//!
//! A design with a `DIEAREA` needs the whole GCell grid, from the first
//! line to the last on each axis, inside that outline. Otherwise an edge
//! could count track length off the die, so supply reports
//! [`SupplyError::GcellGridOutsideDie`]. A rectilinear outline is accepted
//! when the grid lies inside it. Without a `DIEAREA` no extent is checked.
//!
//! The layer stack is every LEF `ROUTING` layer in declaration order,
//! bottom first, whatever tracks it has, and [`Supply::layers`] names each.
//! A layer without tracks keeps capacity zero on every wire edge, so a
//! route crosses it only by via. A routing layer of a diagonal direction
//! is [`SupplyError::DiagonalLayer`].
//!
//! # Tracks and capacity
//!
//! Supply requires an explicit `LAYER` list on each `TRACKS` statement.
//! The axis is `Y` for a `HORIZONTAL` layer, whose tracks run along `x`,
//! and `X` for a `VERTICAL` one. Its `DO` count coordinates are
//! `start + k * step`, and a coordinate that several statements define is
//! one track. Every track spans the whole grid.
//!
//! A wire edge joins two neighbouring cells along its layer's direction.
//! Its capacity is the number of the layer's tracks that cross it and that
//! no obstacle removes:
//!
//! - A track crosses every edge that runs along the cell it lies in. A
//!   horizontal track at `y` crosses `wire(c, r, l)` for the one row `r`
//!   with `y_lines[r] <= y < y_lines[r + 1]` and every column `c`; a
//!   vertical track at `x` crosses `wire(c, r, l)` for its column and every
//!   row. A track outside the grid, including one on the last line, is
//!   rejected because it belongs to no cell.
//! - An obstacle on the layer removes a track from an edge when it shares
//!   a positive length with the track's *span*: the part of the track's
//!   centre line inside the two cells the edge joins, `[x_lines[c],
//!   x_lines[c + 2])` at `y` for a horizontal edge. An obstacle that ends
//!   where the span begins, in the next cell, removes nothing. One that
//!   touches the centre line at a point removes nothing; one whose edge
//!   runs along the centre line removes the track. A track that meets
//!   several obstacles is removed once.
//!
//! The capacity is the crossing tracks less the removed ones, so it is
//! never negative and never above the track count of the cell.
//!
//! # Obstacles
//!
//! An obstacle is a closed region on a routing layer: a DEF `RECT` or
//! `POLYGON` shape, or a LEF `RECT` or `POLYGON` shape after placement.
//!
//! - A `BLOCKAGES` `- LAYER` record contributes each of its shapes. A
//!   `+ SLOTS` or `+ FILLS` record describes slots or fill, which no
//!   signal wire avoids, and contributes nothing. `+ EXCEPTPGNET` exempts
//!   power and ground nets only, so signal nets are kept out and the record
//!   applies in full. `+ PUSHDOWN` identifies a blockage from a higher level
//!   of the hierarchy. `+ COMPONENT` associates it with an instance. Supply
//!   reports either modifier, as well as `+ SPACING`, `+ DESIGNRULEWIDTH`
//!   and `+ MASK`, as
//!   [`SupplyError::UnsupportedBlockageOption`]. A `- PLACEMENT` record
//!   keeps cells out, not wires, and contributes nothing.
//! - A `FIXED` or `COVER` component contributes every `OBS` shape of its
//!   macro. A LEF point `p` of a macro with `ORIGIN o` and `SIZE s`, at
//!   `location` with orientation `O`, lies at `O(p + o) + anchor_O(s) +
//!   location`: the turned `SIZE` box has its lower left corner at the
//!   location and `ORIGIN` moves the geometry inside it, as
//!   [`crate::geometry::Orientation::rotate`] and
//!   [`crate::geometry::Orientation::anchor`] define. The sum
//!   `p + o` is in LEF units, the rest in DEF units. A rectangle stays a
//!   rectangle and a polygon turns vertex by vertex. Supply reports
//!   `+ ROUTEHALO` on either placement status as
//!   [`SupplyError::UnsupportedRouteHalo`]. A `PLACED` component can move,
//!   so its `OBS` contributes nothing.
//! - A wire blockage or an `OBS` on a declared nonrouting layer, such as
//!   a cut layer, contributes nothing. An undeclared obstacle layer
//!   causes [`SupplyError::UnknownObstacleLayer`].
//! - Polygon edges are horizontal, vertical or at 45 degrees, as both
//!   readers require, and a polygon is taken as simple.
//!
//! # Errors
//!
//! Supply checks the inputs before setting capacities:
//!
//! - The design's and the library's units are conversion factors of their
//!   formats. LEF layer names are unique, as are component instance names,
//!   and the macro of each fixed or covered component is declared once.
//! - The design needs `UNITS` and a `GCELLGRID` on each axis. Each grid
//!   declaration needs at least two lines, a positive step and coordinates
//!   representable in signed 64-bit database units.
//! - A `DIEAREA`, when present, needs a valid outline that contains the
//!   GCell grid.
//! - Each `TRACKS` statement needs explicit routing layers of the matching
//!   direction, a positive count and step, and coordinates inside the grid.
//!   The total number of track coordinates is bounded by [`MAX_TRACKS`].
//! - Supply reports diagonal routing layers, undeclared obstacle layers,
//!   unsupported blockage options, routing halos on fixed or covered
//!   components, and fixed components whose macros are unknown or lack
//!   `SIZE` or declare a negative one. LEF coordinates must scale exactly to
//!   DEF units.
//! - Wire blockages and LEF obstruction layers need at least one shape.
//!   LEF obstruction shapes must have nonzero area. Obstruction polygons
//!   need at least three vertices and their edges must be horizontal,
//!   vertical or at 45 degrees.
//! - [`SupplyError::Route`] reports the kernel's size and parameter limits.
//!
//! # Determinism and complexity
//!
//! Lines and tracks are sorted integers, the stack is in declaration order
//! and every edge is set in index order, so the same design and library
//! give the same [`Supply`]. Inserting `G` declared grid coordinates with
//! `U` distinct values costs `O(G log U)` and stores `O(U)` boundaries.
//! Sorting the `T` track coordinates costs `O(T log T)`. With `O_l`
//! obstacles of a layer, `E_lr` the edges of a row or column, `T_lr` its
//! tracks, `O_lr` the obstacles whose extent meets it and `V_o` the vertices
//! of obstacle `o`, testing one track against `o` visits its vertices and
//! sorts its crossings, `O(V_o log V_o)`. Setting the capacities therefore
//! takes `O(sum over layers and rows of O_l + E_lr * T_lr * sum over the
//! O_lr obstacles of V_o log V_o)`. Checking a die outline of `D` points
//! takes `O(D)`. No step depends on a coordinate's magnitude beyond 128-bit
//! integer arithmetic.

use super::global::{Direction, Edge, EdgeKind, Grid, Node, RouteError, MAX_CELLS};
use crate::def::{
    self, Axis, Blockage, Design, DieArea, GcellGrid, LayerBlockage, PinRule, Placement, Position,
    ViaGeometry,
};
use crate::geometry::{Dbu, DbuScale};
use crate::lef::{self, Direction as LayerDirection, Layer, LayerKind, Macro, Shape, Technology};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt;

/// The most track coordinates, counted over every `TRACKS` statement and
/// each of its layer entries.
pub const MAX_TRACKS: usize = 1 << 20;

// A cell's free tracks are at most MAX_TRACKS, so they fit a capacity.
const _: () = assert!(MAX_TRACKS <= u32::MAX as usize);

/// An unsupported option of a `BLOCKAGES` `- LAYER` record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockageOption {
    /// `+ PUSHDOWN`.
    Pushdown,
    /// `+ COMPONENT`.
    Component,
    /// `+ SPACING`.
    Spacing,
    /// `+ DESIGNRULEWIDTH`.
    DesignRuleWidth,
    /// `+ MASK`.
    Mask,
}

impl BlockageOption {
    /// The uppercase keyword of the option.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pushdown => "PUSHDOWN",
            Self::Component => "COMPONENT",
            Self::Spacing => "SPACING",
            Self::DesignRuleWidth => "DESIGNRULEWIDTH",
            Self::Mask => "MASK",
        }
    }
}

/// Why the supply of a design was refused. Each names what it is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SupplyError {
    /// The design has no `UNITS` statement.
    MissingUnits,
    /// The design's units are not a DEF conversion factor.
    InvalidDefScale {
        /// The database units per micron.
        scale: i64,
    },
    /// The library's units are not a LEF conversion factor.
    InvalidLefScale {
        /// The database units per micron.
        scale: i64,
    },
    /// The library declares a layer name more than once.
    DuplicateLayer {
        /// The layer.
        layer: String,
    },
    /// The macro of a fixed component is declared more than once.
    DuplicateMacro {
        /// The macro.
        model: String,
    },
    /// The design declares a component instance more than once.
    DuplicateComponent {
        /// The instance.
        component: String,
    },
    /// No `GCELLGRID` runs along the axis.
    MissingGcellGrid {
        /// The axis.
        axis: Axis,
    },
    /// A `GCELLGRID` declares fewer than two lines or a nonpositive step.
    InvalidGcellGrid {
        /// The axis.
        axis: Axis,
    },
    /// The `DIEAREA` outline fails the DEF geometry checks.
    InvalidDieArea {
        /// The DEF geometry error.
        error: def::WriteError,
    },
    /// Part of the GCell grid lies outside the `DIEAREA` outline.
    GcellGridOutsideDie,
    /// A `TRACKS` statement has a nonpositive `DO` count.
    TrackCount {
        /// Index of the statement.
        statement: usize,
    },
    /// The `TRACKS` statement at `statement`, zero-based, has a nonpositive
    /// step.
    TrackStep {
        /// Index of the statement.
        statement: usize,
    },
    /// A `TRACKS` statement omits the layer list required by supply.
    MissingTrackLayers {
        /// Index of the statement.
        statement: usize,
    },
    /// The `TRACKS` statement names a layer that is not in the stack.
    TrackLayer {
        /// Index of the statement.
        statement: usize,
        /// The layer as written.
        layer: String,
    },
    /// The `TRACKS` axis contradicts the direction of the layer it names.
    TrackAxis {
        /// Index of the statement.
        statement: usize,
        /// The layer as written.
        layer: String,
    },
    /// A track lies outside the GCell grid on its declared axis.
    TrackOutsideGrid {
        /// Index of the statement.
        statement: usize,
        /// The track axis.
        axis: Axis,
        /// An out-of-grid coordinate from the statement.
        coordinate: i128,
    },
    /// The `TRACKS` statements declare more than [`MAX_TRACKS`]
    /// coordinates in all.
    TooManyTracks {
        /// Index of the statement that exceeded it.
        statement: usize,
    },
    /// A LEF routing layer has a diagonal direction.
    DiagonalLayer {
        /// The layer.
        layer: String,
    },
    /// The layer blockage at `blockage`, zero-based in `BLOCKAGES`, carries
    /// an option that is not modelled.
    UnsupportedBlockageOption {
        /// Index of the blockage.
        blockage: usize,
        /// The option.
        option: BlockageOption,
    },
    /// A fixed or covered component has a routing halo.
    UnsupportedRouteHalo {
        /// The component name.
        component: String,
    },
    /// A wire blockage fails the DEF geometry checks.
    InvalidBlockageGeometry {
        /// Index of the blockage.
        blockage: usize,
        /// The DEF geometry error.
        error: def::WriteError,
    },
    /// A macro obstruction fails the LEF geometry checks.
    InvalidObstructionGeometry {
        /// The component name.
        component: String,
        /// The LEF geometry error.
        error: lef::WriteError,
    },
    /// A blockage or fixed component obstruction names an undeclared layer.
    UnknownObstacleLayer {
        /// The blockage index or component name, with its kind.
        subject: String,
        /// The layer as written.
        layer: String,
    },
    /// A fixed component names a macro the library does not declare.
    UnknownMacro {
        /// The component.
        component: String,
        /// The macro.
        model: String,
    },
    /// The macro declares no `SIZE`.
    MissingSize {
        /// The macro.
        model: String,
    },
    /// The macro of a fixed component has a `SIZE` that fails the LEF
    /// dimension check.
    InvalidMacroSize {
        /// The component name.
        component: String,
        /// The LEF dimension error.
        error: lef::WriteError,
    },
    /// A LEF value of the macro has no exact value in DEF database units.
    InexactScale {
        /// The macro.
        model: String,
    },
    /// A polygon has fewer than three vertices.
    TooFewPolygonPoints {
        /// What holds the polygon.
        subject: String,
    },
    /// A polygon edge is not horizontal, vertical or at 45 degrees.
    InvalidPolygon {
        /// What holds the polygon.
        subject: String,
    },
    /// A grid line of the subject leaves the signed 64-bit range.
    Overflow {
        /// What the line belongs to.
        subject: String,
    },
    /// The kernel refused the grid or `via_cost`.
    Route(RouteError),
}

impl fmt::Display for SupplyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingUnits => f.write_str("the design has no UNITS statement"),
            Self::InvalidDefScale { scale } => {
                write!(f, "{scale} is not a DEF database unit conversion factor")
            }
            Self::InvalidLefScale { scale } => {
                write!(f, "{scale} is not a LEF database unit conversion factor")
            }
            Self::DuplicateLayer { layer } => {
                write!(f, "the library declares layer {layer} more than once")
            }
            Self::DuplicateMacro { model } => {
                write!(f, "the library declares macro {model} more than once")
            }
            Self::DuplicateComponent { component } => {
                write!(f, "the design declares component {component} more than once")
            }
            Self::MissingGcellGrid { axis } => {
                write!(f, "the design has no GCELLGRID along {}", axis_name(*axis))
            }
            Self::InvalidGcellGrid { axis } => write!(
                f,
                "a GCELLGRID along {} declares fewer than two lines or a nonpositive step",
                axis_name(*axis)
            ),
            Self::InvalidDieArea { error } => write!(f, "invalid DIEAREA ({error})"),
            Self::GcellGridOutsideDie => {
                f.write_str("the GCell grid extends outside the DIEAREA outline")
            }
            Self::TrackCount { statement } => {
                write!(f, "TRACKS statement {statement} has a nonpositive DO count")
            }
            Self::TrackStep { statement } => {
                write!(f, "TRACKS statement {statement} has a nonpositive step")
            }
            Self::MissingTrackLayers { statement } => write!(
                f,
                "TRACKS statement {statement} requires an explicit LAYER list"
            ),
            Self::TrackLayer { statement, layer } => write!(
                f,
                "TRACKS statement {statement} names layer {layer}, which is not a routing layer of the stack"
            ),
            Self::TrackAxis { statement, layer } => write!(
                f,
                "TRACKS statement {statement} runs across the direction of layer {layer}"
            ),
            Self::TrackOutsideGrid { statement, axis, coordinate } => write!(
                f,
                "TRACKS statement {statement} has coordinate {coordinate} outside the GCell grid along {}",
                axis_name(*axis)
            ),
            Self::TooManyTracks { statement } => write!(
                f,
                "TRACKS statement {statement} raises the track coordinates above {MAX_TRACKS}"
            ),
            Self::DiagonalLayer { layer } => write!(
                f,
                "routing layer {layer} has a diagonal direction, which is not supported"
            ),
            Self::UnsupportedBlockageOption { blockage, option } => write!(
                f,
                "layer blockage {blockage} has + {}, which is not supported",
                option.as_str()
            ),
            Self::UnsupportedRouteHalo { component } => {
                write!(f, "component {component} has + ROUTEHALO, which is not supported")
            }
            Self::InvalidBlockageGeometry { blockage, error } => {
                write!(f, "blockage {blockage} has invalid geometry ({error})")
            }
            Self::InvalidObstructionGeometry { component, error } => {
                write!(f, "component {component} has invalid obstruction geometry ({error})")
            }
            Self::UnknownObstacleLayer { subject, layer } => {
                write!(f, "{subject} names unknown obstacle layer {layer}")
            }
            Self::UnknownMacro { component, model } => {
                write!(f, "component {component} uses unknown macro {model}")
            }
            Self::MissingSize { model } => write!(f, "macro {model} declares no SIZE"),
            Self::InvalidMacroSize { component, error } => write!(
                f,
                "component {component} has a macro with an invalid SIZE ({error})"
            ),
            Self::InexactScale { model } => write!(
                f,
                "a LEF value of macro {model} has no exact value in DEF database units"
            ),
            Self::TooFewPolygonPoints { subject } => {
                write!(f, "a polygon of {subject} has fewer than three vertices")
            }
            Self::InvalidPolygon { subject } => write!(
                f,
                "a polygon of {subject} has an edge that is not horizontal, vertical or at 45 degrees"
            ),
            Self::Overflow { subject } => {
                write!(f, "a grid line of {subject} leaves the signed 64-bit range")
            }
            Self::Route(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for SupplyError {}

fn axis_name(axis: Axis) -> &'static str {
    match axis {
        Axis::X => "X",
        Axis::Y => "Y",
    }
}

/// The coarse signal wire supply of a design: the capacity grid, the GCell
/// grid lines and the layer stack it was derived from.
#[derive(Debug, Clone, PartialEq)]
pub struct Supply {
    grid: Grid,
    x_lines: Vec<Dbu>,
    y_lines: Vec<Dbu>,
    layers: Vec<String>,
}

impl Supply {
    /// The capacity grid, ready for [`super::global::route`].
    pub fn grid(&self) -> &Grid {
        &self.grid
    }

    /// The capacity grid, owned.
    pub fn into_grid(self) -> Grid {
        self.grid
    }

    /// The GCell grid lines along `x`, ascending; column `c` lies between
    /// entries `c` and `c + 1`.
    pub fn x_lines(&self) -> &[Dbu] {
        &self.x_lines
    }

    /// The GCell grid lines along `y`, ascending; row `r` lies between
    /// entries `r` and `r + 1`.
    pub fn y_lines(&self) -> &[Dbu] {
        &self.y_lines
    }

    /// The LEF name of each layer of the grid, bottom first.
    pub fn layers(&self) -> &[String] {
        &self.layers
    }

    /// The column and row of the cell that holds the DEF point `(x, y)`,
    /// or `None` outside the grid. A point on a shared line lies in the
    /// cell above it or to its right.
    pub fn cell(&self, x: Dbu, y: Dbu) -> Option<(usize, usize)> {
        Some((cell_of(&self.x_lines, x)?, cell_of(&self.y_lines, y)?))
    }

    /// The index of the routing layer `name` in the grid.
    pub fn layer(&self, name: &str) -> Option<usize> {
        self.layers.iter().position(|known| known == name)
    }
}

/// The cell of the sorted grid `lines` that holds `value`.
fn cell_of(lines: &[Dbu], value: Dbu) -> Option<usize> {
    let above = lines.partition_point(|&line| line <= value);
    (above > 0 && above < lines.len()).then(|| above - 1)
}

/// Derive the coarse signal wire supply of `design` under `technology`.
/// `via_cost` is the kernel's via cost, in wire edges.
pub fn supply(
    design: &Design,
    technology: &Technology,
    via_cost: u32,
) -> Result<Supply, SupplyError> {
    let def_scale = design.scale.ok_or(SupplyError::MissingUnits)?;
    check_scales(def_scale, technology.scale)?;
    let x_lines = lines(&design.gcell_grids, Axis::X)?;
    let y_lines = lines(&design.gcell_grids, Axis::Y)?;
    if let Some(die) = &design.die_area {
        check_die(die, &x_lines, &y_lines)?;
    }
    let mut stack = stack_of(technology)?;
    read_tracks(design, &mut stack, &x_lines, &y_lines)?;
    read_obstacles(design, technology, def_scale, &mut stack)?;
    let directions: Vec<Direction> = stack.iter().map(|layer| layer.direction).collect();
    let mut grid = Grid::new(
        x_lines.len() - 1,
        y_lines.len() - 1,
        &directions,
        via_cost,
        0,
    )
    .map_err(SupplyError::Route)?;
    set_capacities(&mut grid, &stack, &x_lines, &y_lines)?;
    let layers = stack.into_iter().map(|layer| layer.name).collect();
    Ok(Supply {
        grid,
        x_lines,
        y_lines,
        layers,
    })
}

/// Require the conversion factors the formats allow, which also bounds every
/// unit conversion and placement transform well inside 128 bits.
fn check_scales(def: DbuScale, lef: DbuScale) -> Result<(), SupplyError> {
    let scale = def.dbu_per_micron();
    if !def::DEF_CONVERSION_FACTORS.contains(&scale) {
        return Err(SupplyError::InvalidDefScale { scale });
    }
    let scale = lef.dbu_per_micron();
    if !lef::valid_lef_scale(scale) {
        return Err(SupplyError::InvalidLefScale { scale });
    }
    Ok(())
}

/// A routing layer of the stack with its tracks and obstacles.
struct StackLayer {
    name: String,
    direction: Direction,
    /// Track coordinates across the layer's direction, ascending and distinct.
    tracks: Vec<i128>,
    /// Obstacles, as closed polygons in DEF database units.
    obstacles: Vec<Polygon>,
}

/// The routing layers of the library in declaration order, bottom first.
fn stack_of(technology: &Technology) -> Result<Vec<StackLayer>, SupplyError> {
    let mut names = HashSet::with_capacity(technology.layers.len());
    if let Some(layer) = technology
        .layers
        .iter()
        .find(|layer| !names.insert(layer.name.as_str()))
    {
        return Err(SupplyError::DuplicateLayer {
            layer: layer.name.clone(),
        });
    }
    technology
        .layers
        .iter()
        .filter_map(|layer| match &layer.kind {
            LayerKind::Routing(routing) => Some(StackLayer::named(layer, routing.direction)),
            _ => None,
        })
        .collect()
}

/// The index of the stack layer `name`, if it is in the stack.
fn index_of(stack: &[StackLayer], name: &str) -> Option<usize> {
    stack.iter().position(|layer| layer.name == name)
}

impl StackLayer {
    fn named(layer: &Layer, direction: LayerDirection) -> Result<Self, SupplyError> {
        let direction = match direction {
            LayerDirection::Horizontal => Direction::Horizontal,
            LayerDirection::Vertical => Direction::Vertical,
            LayerDirection::Diag45 | LayerDirection::Diag135 => {
                return Err(SupplyError::DiagonalLayer {
                    layer: layer.name.clone(),
                });
            }
        };
        Ok(Self {
            name: layer.name.clone(),
            direction,
            tracks: Vec::new(),
            obstacles: Vec::new(),
        })
    }
}

/// The GCell grid lines of `axis`, ascending and distinct.
fn lines(grids: &[GcellGrid], axis: Axis) -> Result<Vec<Dbu>, SupplyError> {
    let mut lines = BTreeSet::new();
    for grid in grids.iter().filter(|grid| grid.axis == axis) {
        if grid.count < 2 || grid.step <= 0 {
            return Err(SupplyError::InvalidGcellGrid { axis });
        }
        // Positive steps make every line of one pattern distinct. N cells
        // need N + 1 boundaries, including the final edge of the grid.
        if grid.count > MAX_CELLS as i64 + 1 {
            return Err(SupplyError::Route(RouteError::GridTooLarge));
        }
        for k in 0..grid.count {
            let line = i128::from(grid.start) + i128::from(k) * i128::from(grid.step);
            lines.insert(Dbu::try_from(line).map_err(|_| SupplyError::Overflow {
                subject: format!("the GCELLGRID along {}", axis_name(axis)),
            })?);
            if lines.len() > MAX_CELLS + 1 {
                return Err(SupplyError::Route(RouteError::GridTooLarge));
            }
        }
    }
    if lines.is_empty() {
        return Err(SupplyError::MissingGcellGrid { axis });
    }
    Ok(lines.into_iter().collect())
}

/// Require the rectangle of the GCell grid lines to lie inside the die.
fn check_die(die: &DieArea, x_lines: &[Dbu], y_lines: &[Dbu]) -> Result<(), SupplyError> {
    die.validate()
        .map_err(|error| SupplyError::InvalidDieArea { error })?;
    let (left, bottom) = widen((x_lines[0], y_lines[0]));
    let (right, top) = widen((x_lines[x_lines.len() - 1], y_lines[y_lines.len() - 1]));
    let mut points: Vec<(i128, i128)> = die.points.iter().map(|&p| widen(p)).collect();
    if let [first, second] = points[..] {
        points = Polygon::of_rect([first, second]).points;
    }
    // Whether a boundary edge enters the open grid rectangle, and whether a
    // ray from just inside its lower left corner leaves an odd number of
    // times. With no entering edge, that corner speaks for the whole grid.
    let mut entered = false;
    let mut inside = false;
    for (&(ax, ay), &(bx, by)) in points.iter().zip(points.iter().cycle().skip(1)) {
        let (x_low, x_high) = (ax.min(bx), ax.max(bx));
        let (y_low, y_high) = (ay.min(by), ay.max(by));
        if ax == bx {
            entered |= left < ax && ax < right && y_low.max(bottom) < y_high.min(top);
            // The ray runs towards +x at `y` just above `bottom`.
            inside ^= ax > left && y_low <= bottom && bottom < y_high;
        } else {
            entered |= bottom < ay && ay < top && x_low.max(left) < x_high.min(right);
        }
    }
    if entered || !inside {
        return Err(SupplyError::GcellGridOutsideDie);
    }
    Ok(())
}

/// Read the `TRACKS` statements into the tracks of their layers.
fn read_tracks(
    design: &Design,
    stack: &mut [StackLayer],
    x_lines: &[Dbu],
    y_lines: &[Dbu],
) -> Result<(), SupplyError> {
    let mut total: i64 = 0;
    for (statement, tracks) in design.tracks.iter().enumerate() {
        if tracks.count <= 0 {
            return Err(SupplyError::TrackCount { statement });
        }
        if tracks.step <= 0 {
            return Err(SupplyError::TrackStep { statement });
        }
        if tracks.layers.is_empty() {
            return Err(SupplyError::MissingTrackLayers { statement });
        }
        total = total.saturating_add(tracks.count.saturating_mul(tracks.layers.len() as i64));
        if total > MAX_TRACKS as i64 {
            return Err(SupplyError::TooManyTracks { statement });
        }
        let lines = match tracks.axis {
            Axis::X => x_lines,
            Axis::Y => y_lines,
        };
        // With a positive step, the endpoints bound every track in the run.
        let start = i128::from(tracks.start);
        let step = i128::from(tracks.step);
        let end = start + i128::from(tracks.count - 1) * step;
        let bounds = i128::from(lines[0])..i128::from(lines[lines.len() - 1]);
        for coordinate in [start, end] {
            if !bounds.contains(&coordinate) {
                return Err(SupplyError::TrackOutsideGrid {
                    statement,
                    axis: tracks.axis,
                    coordinate,
                });
            }
        }
        for name in &tracks.layers {
            let layer = index_of(stack, name).ok_or_else(|| SupplyError::TrackLayer {
                statement,
                layer: name.clone(),
            })?;
            let expected = match stack[layer].direction {
                Direction::Horizontal => Axis::Y,
                Direction::Vertical => Axis::X,
            };
            if tracks.axis != expected {
                return Err(SupplyError::TrackAxis {
                    statement,
                    layer: name.clone(),
                });
            }
            let layer = &mut stack[layer];
            for k in 0..tracks.count {
                layer.tracks.push(start + i128::from(k) * step);
            }
        }
    }
    for layer in stack {
        layer.tracks.sort_unstable();
        layer.tracks.dedup();
    }
    Ok(())
}

/// Resolve a declared obstacle layer to its routing stack index, if any.
fn obstacle_layer(
    technology: &Technology,
    stack: &[StackLayer],
    layer: &str,
    subject: &str,
) -> Result<Option<usize>, SupplyError> {
    if technology.layers.iter().any(|known| known.name == layer) {
        Ok(index_of(stack, layer))
    } else {
        Err(SupplyError::UnknownObstacleLayer {
            subject: subject.to_owned(),
            layer: layer.to_owned(),
        })
    }
}

/// Read the layer blockages and the obstructions of fixed components into
/// the obstacles of their layers.
fn read_obstacles(
    design: &Design,
    technology: &Technology,
    def_scale: DbuScale,
    stack: &mut [StackLayer],
) -> Result<(), SupplyError> {
    for (index, blockage) in design.blockages.iter().enumerate() {
        let Blockage::Layer(blockage) = blockage else {
            continue; // A placement blockage keeps cells out, not wires.
        };
        if blockage.purpose.is_some() {
            continue; // Slots and fill keep no signal wire out.
        }
        let subject = format!("blockage {index}");
        let Some(layer) = obstacle_layer(technology, stack, &blockage.layer, &subject)? else {
            continue;
        };
        if let Some(option) = unmodelled(blockage) {
            return Err(SupplyError::UnsupportedBlockageOption {
                blockage: index,
                option,
            });
        }
        blockage.validate_geometry().map_err(|error| match error {
            def::WriteError::TooFewPolygonPoints => SupplyError::TooFewPolygonPoints { subject },
            def::WriteError::InvalidPolygonEdge { .. } => SupplyError::InvalidPolygon { subject },
            error => SupplyError::InvalidBlockageGeometry {
                blockage: index,
                error,
            },
        })?;
        for shape in &blockage.shapes {
            let polygon = match shape {
                ViaGeometry::Rect(corners) => Polygon::of_rect(corners.map(widen)),
                ViaGeometry::Polygon(points) => {
                    Polygon::new(points.iter().map(|&p| widen(p)).collect())
                }
            };
            stack[layer].obstacles.push(polygon);
        }
    }
    let mut instances = HashSet::with_capacity(design.components.len());
    if let Some(component) = design
        .components
        .iter()
        .find(|component| !instances.insert(component.name.as_str()))
    {
        return Err(SupplyError::DuplicateComponent {
            component: component.name.clone(),
        });
    }
    // The one macro of each name, or `None` for a name declared again.
    let mut macros: HashMap<&str, Option<&Macro>> = HashMap::with_capacity(technology.macros.len());
    for macro_ in &technology.macros {
        macros
            .entry(macro_.name.as_str())
            .and_modify(|unique| *unique = None)
            .or_insert(Some(macro_));
    }
    for component in &design.components {
        let (Placement::Fixed(position) | Placement::Cover(position)) = component.placement else {
            continue; // A placed component can move.
        };
        if component.options.route_halo.is_some() {
            return Err(SupplyError::UnsupportedRouteHalo {
                component: component.name.clone(),
            });
        }
        let macro_ = macros
            .get(component.model.as_str())
            .ok_or_else(|| SupplyError::UnknownMacro {
                component: component.name.clone(),
                model: component.model.clone(),
            })?
            .ok_or_else(|| SupplyError::DuplicateMacro {
                model: component.model.clone(),
            })?;
        let size = macro_.size.ok_or_else(|| SupplyError::MissingSize {
            model: macro_.name.clone(),
        })?;
        for (value, dimension) in [(size.0, "width"), (size.1, "height")] {
            lef::check_macro_dimension(value, dimension).map_err(|error| {
                SupplyError::InvalidMacroSize {
                    component: component.name.clone(),
                    error,
                }
            })?;
        }
        let scale = LefToDef::new(def_scale, technology.scale, &macro_.name);
        let size = (
            scale.convert(i128::from(size.0))?,
            scale.convert(i128::from(size.1))?,
        );
        let origin = widen(macro_.origin);
        let subject = format!("component {}", component.name);
        let shape_error = |error| match error {
            lef::WriteError::DegeneratePolygon => SupplyError::TooFewPolygonPoints {
                subject: subject.clone(),
            },
            lef::WriteError::InvalidPolygonEdge => SupplyError::InvalidPolygon {
                subject: subject.clone(),
            },
            error => SupplyError::InvalidObstructionGeometry {
                component: component.name.clone(),
                error,
            },
        };
        let place = |corner| {
            let (x, y) = widen(corner);
            let point = (scale.convert(x + origin.0)?, scale.convert(y + origin.1)?);
            Ok(on_component(position, size, point))
        };
        for geometry in &macro_.obstructions {
            let Some(layer) = obstacle_layer(technology, stack, &geometry.layer, &subject)? else {
                continue;
            };
            geometry.validate_nonempty().map_err(shape_error)?;
            for shape in &geometry.shapes {
                shape.validate_geometry().map_err(shape_error)?;
                let polygon = match shape {
                    Shape::Rect(first, second) => {
                        Polygon::of_rect([place(*first)?, place(*second)?])
                    }
                    Shape::Polygon(points) => Polygon::new(
                        points
                            .iter()
                            .copied()
                            .map(place)
                            .collect::<Result<_, SupplyError>>()?,
                    ),
                };
                stack[layer].obstacles.push(polygon);
            }
        }
    }
    Ok(())
}

/// The first unsupported option of a layer blockage, if any.
fn unmodelled(blockage: &LayerBlockage) -> Option<BlockageOption> {
    if blockage.pushdown {
        Some(BlockageOption::Pushdown)
    } else if blockage.component.is_some() {
        Some(BlockageOption::Component)
    } else {
        match (blockage.rule, blockage.mask) {
            (Some(PinRule::Spacing(_)), _) => Some(BlockageOption::Spacing),
            (Some(PinRule::DesignRuleWidth(_)), _) => Some(BlockageOption::DesignRuleWidth),
            (None, Some(_)) => Some(BlockageOption::Mask),
            (None, None) => None,
        }
    }
}

fn widen((x, y): (Dbu, Dbu)) -> (i128, i128) {
    (i128::from(x), i128::from(y))
}

/// Converts LEF database units into DEF database units, exactly.
struct LefToDef {
    lef_per_micron: i128,
    def_per_micron: i128,
    model: String,
}

impl LefToDef {
    fn new(def: DbuScale, lef: DbuScale, model: &str) -> Self {
        Self {
            lef_per_micron: i128::from(lef.dbu_per_micron()),
            def_per_micron: i128::from(def.dbu_per_micron()),
            model: model.to_owned(),
        }
    }

    fn convert(&self, value: i128) -> Result<i128, SupplyError> {
        let scaled = value * self.def_per_micron;
        if scaled % self.lef_per_micron != 0 {
            return Err(SupplyError::InexactScale {
                model: self.model.clone(),
            });
        }
        Ok(scaled / self.lef_per_micron)
    }
}

/// A LEF point of a macro in DEF database units, in the layout: turned by
/// the orientation about the macro's origin, then moved to where the
/// component's `SIZE` box sits. This is the placement convention the
/// metrics use.
fn on_component(position: Position, size: (i128, i128), point: (i128, i128)) -> (i128, i128) {
    let (x, y) = position.orientation.rotate(point.0, point.1);
    let (ax, ay) = position.orientation.anchor(size);
    (
        x + i128::from(position.location.0) + ax,
        y + i128::from(position.location.1) + ay,
    )
}

/// Set the capacity of every wire edge of `grid` from the tracks and
/// obstacles of the stack, over the GCell grid lines.
fn set_capacities(
    grid: &mut Grid,
    stack: &[StackLayer],
    x_lines: &[Dbu],
    y_lines: &[Dbu],
) -> Result<(), SupplyError> {
    for (layer, stack_layer) in stack.iter().enumerate() {
        let vertical = stack_layer.direction == Direction::Vertical;
        // A horizontal layer's tracks are rows of constant `y`; a vertical
        // layer's are columns of constant `x`.
        let (across, along) = if vertical {
            (x_lines, y_lines)
        } else {
            (y_lines, x_lines)
        };
        for cell in 0..across.len() - 1 {
            let (low, high) = widen((across[cell], across[cell + 1]));
            let first = stack_layer.tracks.partition_point(|&t| t < low);
            let last = stack_layer.tracks.partition_point(|&t| t < high);
            let tracks = &stack_layer.tracks[first..last];
            // The obstacles whose extent meets any track the cell can hold:
            // tracks are whole units, so the largest is one below `high`.
            let obstacles: Vec<&Polygon> = stack_layer
                .obstacles
                .iter()
                .filter(|obstacle| obstacle.meets_range(low, high - 1, vertical))
                .collect();
            for step in 0..along.len() - 2 {
                let (a, b) = widen((along[step], along[step + 2]));
                let free = tracks
                    .iter()
                    .filter(|&&t| {
                        !obstacles
                            .iter()
                            .any(|o| meets(&o.points, t, a, b, vertical))
                    })
                    .count();
                let from = if vertical {
                    Node {
                        x: cell,
                        y: step,
                        layer,
                    }
                } else {
                    Node {
                        x: step,
                        y: cell,
                        layer,
                    }
                };
                grid.set_capacity(
                    Edge {
                        from,
                        kind: EdgeKind::Wire,
                    },
                    free as u32,
                )
                .map_err(SupplyError::Route)?;
            }
        }
    }
    Ok(())
}

/// A closed polygon with the extent of its coordinates.
struct Polygon {
    points: Vec<(i128, i128)>,
    x_low: i128,
    x_high: i128,
    y_low: i128,
    y_high: i128,
}

impl Polygon {
    /// Build the extent of a polygon whose geometry has already been checked.
    fn new(points: Vec<(i128, i128)>) -> Self {
        let mut x_low = i128::MAX;
        let mut x_high = i128::MIN;
        let mut y_low = i128::MAX;
        let mut y_high = i128::MIN;
        for &(x, y) in &points {
            x_low = x_low.min(x);
            x_high = x_high.max(x);
            y_low = y_low.min(y);
            y_high = y_high.max(y);
        }
        Self {
            points,
            x_low,
            x_high,
            y_low,
            y_high,
        }
    }

    /// The rectangle of two opposite corners, whichever comes first.
    fn of_rect([(ax, ay), (bx, by)]: [(i128, i128); 2]) -> Self {
        let (x_low, x_high) = (ax.min(bx), ax.max(bx));
        let (y_low, y_high) = (ay.min(by), ay.max(by));
        Self {
            points: vec![
                (x_low, y_low),
                (x_high, y_low),
                (x_high, y_high),
                (x_low, y_high),
            ],
            x_low,
            x_high,
            y_low,
            y_high,
        }
    }

    /// Whether the polygon's extent meets the closed range `[low, high]`
    /// across the direction of `vertical` tracks.
    fn meets_range(&self, low: i128, high: i128, vertical: bool) -> bool {
        let (lo, hi) = if vertical {
            (self.x_low, self.x_high)
        } else {
            (self.y_low, self.y_high)
        };
        lo <= high && hi >= low
    }
}

/// Whether the closed polygon meets the horizontal line `y = t` over a
/// positive length of `[a, b)`: the question for a horizontal track at `t`
/// over the cells `a <= x < b`. For `vertical`, the line is `x = t` and the
/// span `a <= y < b`, which is the same question after swapping the axes.
fn meets(points: &[(i128, i128)], t: i128, a: i128, b: i128, vertical: bool) -> bool {
    let mut crossings: Vec<i128> = Vec::new();
    let mut along: Vec<(i128, i128)> = Vec::new();
    for (&p, &q) in points.iter().zip(points.iter().cycle().skip(1)) {
        let ((ax, ay), (bx, by)) = if vertical {
            ((p.1, p.0), (q.1, q.0))
        } else {
            (p, q)
        };
        if ay == by {
            if ay == t {
                along.push((ax.min(bx), ax.max(bx)));
            }
        } else if ay.min(by) <= t && t < ay.max(by) {
            // A diagonal moves one DBU along the track per DBU across it.
            let x = if ax == bx {
                ax
            } else if (ax < bx) == (ay < by) {
                ax + (t - ay)
            } else {
                ax - (t - ay)
            };
            crossings.push(x);
        }
    }
    crossings.sort_unstable();
    let overlaps = |low: i128, high: i128| low.max(a) < high.min(b);
    along.iter().any(|&(low, high)| overlaps(low, high))
        || crossings
            .as_chunks::<2>()
            .0
            .iter()
            .any(|&[low, high]| overlaps(low, high))
}
