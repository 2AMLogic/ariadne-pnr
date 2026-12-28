//! Coarse signal wire supply for the global routing kernel: the capacity of
//! every wire edge, from the routing tracks, the GCell grid, the layer
//! blockages, the fixed macros and the special-net wiring of a design.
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
//! not agree. Obstacles are held in twice the database unit, so that half
//! the width of a wire is exact.
//!
//! # GCell grid and cells
//!
//! [`supply`] reads the grid the design declares. For a design that declares
//! none, [`derived_gcell_grids`] gives one; [`super::flow::route`] applies
//! it.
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
//! never negative and never above the track count of the cell. A via edge
//! keeps the kernel's unlimited capacity: cut metal removes no track.
//!
//! # Obstacles
//!
//! An obstacle is a closed region on a routing layer: a DEF `RECT` or
//! `POLYGON` shape, or a LEF `RECT` or `POLYGON` shape after placement.
//! Blockages, macro obstructions and special-net wiring all remove tracks
//! by the rule above, each blocked track once however many shapes cover it.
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
//!   [`crate::geometry::Orientation::place`] defines. The sum
//!   `p + o` is in LEF units, the rest in DEF units. A rectangle stays a
//!   rectangle and a polygon turns vertex by vertex. Supply reports
//!   `+ ROUTEHALO` on either placement status as
//!   [`SupplyError::UnsupportedRouteHalo`]. A `PLACED` component can move,
//!   so by default ([`PlacedObstructions::Excluded`]) its `OBS` contributes
//!   nothing and is not checked. A caller who routes the design as placed
//!   passes [`PlacedObstructions::Included`], and a `PLACED` component then
//!   contributes its `OBS` and is checked like a `FIXED` one.
//! - The `+ ROUTED`, `+ FIXED` and `+ COVER` wiring of `SPECIALNETS`, power
//!   straps and their vias included, is metal a signal wire keeps clear of,
//!   whatever the net's `USE`. Supply draws it as [`super::inputs`] blocks
//!   it for the detailed route, which is the metal [`crate::gds`] streams
//!   where the path is determined: a special wire takes the width it states
//!   and ends at its points unless they state an extension; a bend without
//!   an extension covers its point with a square of the width, also when an
//!   arm is shorter than that; two coincident points block the longer reach
//!   of their ends on both axes, or their width square when both reach half
//!   the width. A via contributes the metal of its definition on every
//!   routing layer, a DEF `VIAS` entry before a LEF `VIA` of the same name,
//!   turned by its orientation; its cut shapes contribute nothing. The wire
//!   goes on from the via's other conductor when the via joins exactly two
//!   and the wire is on one of them, and stays on its layer otherwise.
//!   A `+ SHAPE` name is a label and changes nothing. The wiring of regular
//!   `NETS` and `RECT` patches are not read.
//! - Pins contribute nothing, so a pin alone removes no track and the
//!   terminals of a signal net stay reachable where tracks remain.
//! - A blockage or an `OBS` on a declared nonrouting layer, such as a cut
//!   layer, contributes nothing. An undeclared layer of any obstacle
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
//!   and the macro of each counted component is declared once.
//! - The design needs `UNITS` and a `GCELLGRID` on each axis. Each grid
//!   declaration needs at least two lines, a positive step and coordinates
//!   representable in signed 64-bit database units.
//! - A `DIEAREA`, when present, needs a valid outline that contains the
//!   GCell grid.
//! - Each `TRACKS` statement needs explicit routing layers of the matching
//!   direction, a positive count and step, and coordinates inside the grid.
//!   The total number of track coordinates is bounded by [`MAX_TRACKS`].
//! - Supply reports diagonal routing layers, undeclared obstacle layers,
//!   unsupported blockage options, routing halos on counted components,
//!   and counted components whose macros are unknown or lack `SIZE` or
//!   declare a negative one. LEF coordinates must scale exactly to DEF
//!   units.
//! - A special wire states a positive width and runs horizontally or
//!   vertically; a via it names is defined, on declared layers, with a
//!   positive `ROWCOL` count when it is generated, and its LEF values
//!   scale exactly to DEF units.
//! - Wire blockages and LEF obstruction layers need at least one shape.
//!   LEF obstruction shapes must have nonzero area. Obstruction and via
//!   polygons need at least three vertices and their edges must be
//!   horizontal, vertical or at 45 degrees.
//! - [`SupplyError::Route`] reports the kernel's size and parameter limits.
//!
//! # Determinism and complexity
//!
//! Lines and tracks are sorted integers, the stack is in declaration order
//! and every edge is set in index order, so the same design and library
//! give the same [`Supply`]. Inserting `G` declared grid coordinates with
//! `U` distinct values costs `O(G log U)` and stores `O(U)` boundaries.
//! Sorting the `T` track coordinates costs `O(T log T)`. Reading the `P`
//! points of special wiring against `V` via definitions costs
//! `O(P V)`. With `O_l` obstacles of a layer, `E_lr` the edges of a row or
//! column, `T_lr` its tracks, `O_lr` the obstacles whose extent meets it
//! and `V_o` the vertices of obstacle `o`, testing one track against `o`
//! visits its vertices and sorts its crossings, `O(V_o log V_o)`. Setting
//! the capacities therefore takes `O(sum over layers and rows of O_l +
//! E_lr * T_lr * sum over the O_lr obstacles of V_o log V_o)`. Checking a
//! die outline of `D` points takes `O(D)`. No step depends on a
//! coordinate's magnitude beyond 128-bit integer arithmetic.

use super::global::{Direction, Edge, EdgeKind, Grid, Node, RouteError, MAX_CELLS};
use super::inputs::{coincident_metal, existing_wire};
use crate::def::{
    self, validate_polygon, Axis, Blockage, Design, DieArea, GcellGrid, LayerBlockage, PinRule,
    Placement, RoutePoint, RouteSegment, ViaDefinition, ViaGeometry, ViaReference,
};
use crate::geometry::{Dbu, DbuScale};
use crate::lef::{
    self, Direction as LayerDirection, Layer, LayerKind, Shape, Technology, ViaShape,
};
use std::collections::{BTreeSet, HashSet};
use std::fmt;

/// The most track coordinates, counted over every `TRACKS` statement and
/// each of its layer entries.
pub const MAX_TRACKS: usize = 1 << 20;

// A cell's free tracks are at most MAX_TRACKS, so they fit a capacity.
const _: () = assert!(MAX_TRACKS <= u32::MAX as usize);

/// The track steps a derived GCell spans on each axis.
pub const DERIVED_GCELL_TRACKS: Dbu = 3;

/// Whether the `OBS` of a `PLACED` component removes tracks.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PlacedObstructions {
    /// A placed component can still move, so its `OBS` removes nothing.
    #[default]
    Excluded,
    /// A placed component's `OBS` removes tracks where the component sits
    /// now, placed like a `FIXED` or `COVER` one's.
    Included,
}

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
    /// A grid is to be derived and the design has no `DIEAREA`.
    MissingDieArea,
    /// A grid is to be derived and the bounds of the `DIEAREA` have no
    /// extent along the axis.
    EmptyDie {
        /// The axis.
        axis: Axis,
    },
    /// A grid is to be derived, no GCell size is given and neither the rows
    /// nor the track steps give one along the axis.
    MissingGcellPitch {
        /// The axis.
        axis: Axis,
    },
    /// The GCell size the caller gave is not positive.
    InvalidGcellSize {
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
    /// A counted component, fixed, covered or placed by option, has a
    /// routing halo.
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
    /// A counted component names a macro the library does not declare.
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
    /// The macro of a counted component has a `SIZE` that fails the LEF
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
    /// A wire of a special net states no width.
    WireWithoutWidth {
        /// The net.
        net: String,
        /// The wire's layer as written.
        layer: String,
    },
    /// A wire of a special net states a nonpositive width.
    WireWidth {
        /// The net.
        net: String,
        /// The wire's layer as written.
        layer: String,
        /// The width.
        width: Dbu,
    },
    /// A wire of a special net runs neither horizontally nor vertically.
    DiagonalWire {
        /// The net.
        net: String,
    },
    /// A special net places a via that neither the DEF nor the LEF
    /// declares.
    UnknownVia {
        /// The net.
        net: String,
        /// The via as written.
        via: String,
    },
    /// A generated via has a nonpositive `ROWCOL` count.
    InvalidViaArray {
        /// The via.
        via: String,
    },
    /// A via polygon fails the DEF geometry checks.
    InvalidViaGeometry {
        /// The via.
        via: String,
        /// The DEF geometry error.
        error: def::WriteError,
    },
    /// A LEF value of a via has no exact value in DEF database units.
    InexactViaScale {
        /// The via.
        via: String,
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
            Self::MissingDieArea => {
                f.write_str("the design has no GCELLGRID and no DIEAREA to derive one from")
            }
            Self::EmptyDie { axis } => write!(
                f,
                "the DIEAREA has no extent along {} to derive a GCELLGRID in",
                axis_name(*axis)
            ),
            Self::MissingGcellPitch { axis } => write!(
                f,
                "the design has no GCELLGRID, and no rows or TRACKS give a GCell size along {}",
                axis_name(*axis)
            ),
            Self::InvalidGcellSize { axis } => write!(
                f,
                "the GCell size along {} is not positive",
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
            Self::WireWithoutWidth { net, layer } => {
                write!(f, "a wire of special net {net} on {layer} states no width")
            }
            Self::WireWidth { net, layer, width } => write!(
                f,
                "a wire of special net {net} on {layer} has nonpositive width {width}"
            ),
            Self::DiagonalWire { net } => write!(
                f,
                "a wire of special net {net} runs neither horizontally nor vertically"
            ),
            Self::UnknownVia { net, via } => {
                write!(f, "special net {net} places unknown via {via}")
            }
            Self::InvalidViaArray { via } => {
                write!(f, "generated via {via} has a nonpositive ROWCOL count")
            }
            Self::InvalidViaGeometry { via, error } => {
                write!(f, "via {via} has invalid geometry ({error})")
            }
            Self::InexactViaScale { via } => write!(
                f,
                "a LEF value of via {via} has no exact value in DEF database units"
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
/// `via_cost` is the kernel's via cost, in wire edges, and `placed` says
/// whether the `OBS` of `PLACED` components count.
pub fn supply(
    design: &Design,
    technology: &Technology,
    via_cost: u32,
    placed: PlacedObstructions,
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
    read_obstacles(design, technology, def_scale, placed, &mut stack)?;
    read_wiring(design, technology, def_scale, &mut stack)?;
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
    /// Obstacles, as closed polygons in twice the DEF database unit, so
    /// that half a wire width is exact.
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

/// Require a GCell size the caller gave, `(x, y)`, to be positive.
pub(super) fn check_gcell_size((x, y): (Dbu, Dbu)) -> Result<(), SupplyError> {
    for (axis, size) in [(Axis::X, x), (Axis::Y, y)] {
        if size <= 0 {
            return Err(SupplyError::InvalidGcellSize { axis });
        }
    }
    Ok(())
}

/// The `GCELLGRID` statements of a design that declares none, those of `X`
/// before those of `Y`. `size` is the GCell size `(x, y)` in DEF database
/// units.
///
/// Without a `size`, the GCell width is [`DERIVED_GCELL_TRACKS`] times the
/// smallest positive step of the `TRACKS` along `X`, and the height as many
/// times the smallest positive step of those along `Y`, but no more than the
/// row pitch: the smallest distance between two distinct `ROW` origins along
/// `y`. A design with no track step along `Y` takes the row pitch as the
/// height. The cells are small on purpose: a net whose terminals fall in one
/// cell has a guide on its pin layers alone.
///
/// On each axis the lines start at the lower edge of the bounds of the
/// `DIEAREA`, one step apart, and end on its upper edge. A die that is not a
/// whole number of steps widens the last cell by the remainder, so that cell
/// is shorter than two steps; a die shorter than one step is one cell. The
/// uniform lines are one statement and a widened last cell is a second one.
///
/// Cells are half open, so a track or a point on the upper or right edge of
/// the die stays outside the grid. An outline that does not contain the
/// rectangle of the lines is refused as
/// [`SupplyError::GcellGridOutsideDie`].
pub fn derived_gcell_grids(
    design: &Design,
    size: Option<(Dbu, Dbu)>,
) -> Result<Vec<GcellGrid>, SupplyError> {
    if let Some(size) = size {
        check_gcell_size(size)?;
    }
    let die = design
        .die_area
        .as_ref()
        .ok_or(SupplyError::MissingDieArea)?;
    die.validate()
        .map_err(|error| SupplyError::InvalidDieArea { error })?;
    let [low, high] = die.bounds().ok_or(SupplyError::MissingDieArea)?;
    let step = |axis| match (size, axis) {
        (Some((x, _)), Axis::X) => Ok(x),
        (Some((_, y)), Axis::Y) => Ok(y),
        (None, _) => default_step(design, axis).ok_or(SupplyError::MissingGcellPitch { axis }),
    };
    let mut grids = Vec::new();
    for (axis, start, end) in [(Axis::X, low.0, high.0), (Axis::Y, low.1, high.1)] {
        span_grids(axis, start, end, step(axis)?, &mut grids)?;
    }
    let x_lines = lines(&grids, Axis::X)?;
    let y_lines = lines(&grids, Axis::Y)?;
    check_die(die, &x_lines, &y_lines)?;
    Ok(grids)
}

/// The GCell size along `axis` the rows and tracks give, as
/// [`derived_gcell_grids`] documents it.
fn default_step(design: &Design, axis: Axis) -> Option<Dbu> {
    let tracks = design
        .tracks
        .iter()
        .filter(|tracks| tracks.axis == axis && tracks.step > 0)
        .map(|tracks| tracks.step)
        .min()
        .map(|step| step.saturating_mul(DERIVED_GCELL_TRACKS));
    if axis == Axis::X {
        return tracks;
    }
    let origins: BTreeSet<Dbu> = design.rows.iter().map(|row| row.origin.1).collect();
    let pitch = origins
        .iter()
        .zip(origins.iter().skip(1))
        .map(|(&below, &above)| above.saturating_sub(below))
        .min();
    tracks.into_iter().chain(pitch).min()
}

/// Append the statements whose lines run from `start` to `end`, `step`
/// apart, the last cell taking the remainder.
fn span_grids(
    axis: Axis,
    start: Dbu,
    end: Dbu,
    step: Dbu,
    grids: &mut Vec<GcellGrid>,
) -> Result<(), SupplyError> {
    let extent = i128::from(end) - i128::from(start);
    if extent <= 0 {
        return Err(SupplyError::EmptyDie { axis });
    }
    let cells = (extent / i128::from(step)).max(1);
    if cells > MAX_CELLS as i128 {
        return Err(SupplyError::Route(RouteError::GridTooLarge));
    }
    let mut push = |start: i128, count: i128, step: i128| {
        let narrow = |value: i128| {
            Dbu::try_from(value).map_err(|_| SupplyError::Overflow {
                subject: format!("the GCELLGRID along {}", axis_name(axis)),
            })
        };
        grids.push(GcellGrid {
            axis,
            start: narrow(start)?,
            count: narrow(count)?,
            step: narrow(step)?,
        });
        Ok(())
    };
    let (start, step) = (i128::from(start), i128::from(step));
    if extent == cells * step {
        return push(start, cells + 1, step);
    }
    // The line where the widened last cell begins.
    let last = start + (cells - 1) * step;
    if cells > 1 {
        push(start, cells, step)?;
    }
    push(last, 2, i128::from(end) - last)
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
/// the obstacles of their layers. With `placed`, a `PLACED` component's
/// obstructions count where it sits.
fn read_obstacles(
    design: &Design,
    technology: &Technology,
    def_scale: DbuScale,
    placed: PlacedObstructions,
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
                ViaGeometry::Rect(corners) => Polygon::of_rect(corners.map(twice_dbu)),
                ViaGeometry::Polygon(points) => {
                    Polygon::new(points.iter().map(|&p| twice_dbu(p)).collect())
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
    let macros = technology.macro_index();
    for component in &design.components {
        let position = match component.placement {
            Placement::Fixed(position) | Placement::Cover(position) => Some(position),
            Placement::Placed(position) if placed == PlacedObstructions::Included => Some(position),
            Placement::Placed(_) | Placement::Unplaced => None, // Can still move.
        };
        let Some(position) = position else {
            continue;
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
        let convert = |value: i128| {
            technology
                .scale
                .convert_to(def_scale, value)
                .ok_or_else(|| SupplyError::InexactScale {
                    model: macro_.name.clone(),
                })
        };
        let size = (convert(i128::from(size.0))?, convert(i128::from(size.1))?);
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
            let point = (convert(x + origin.0)?, convert(y + origin.1)?);
            let (x, y) = position.orientation.place(size, point);
            Ok(twice((
                x + i128::from(position.location.0),
                y + i128::from(position.location.1),
            )))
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

/// Read the wiring of `SPECIALNETS` into the obstacles of its layers. See
/// the [module documentation](super::supply#obstacles) for the metal it draws.
fn read_wiring(
    design: &Design,
    technology: &Technology,
    def_scale: DbuScale,
    stack: &mut [StackLayer],
) -> Result<(), SupplyError> {
    let definitions = Definitions {
        design,
        technology,
        def_scale,
    };
    for net in &design.special_nets {
        let subject = format!("special net {}", net.name);
        for segment in net.routes.iter().flat_map(|route| &route.segments) {
            let mut layer = segment.layer.as_str();
            let mut previous: Option<&RoutePoint> = None;
            // The direction of the preceding stroke in the same run.
            let mut incoming = None;
            for point in &segment.points {
                if let Some(from) = previous {
                    let width = wire_width(&net.name, layer, segment)?;
                    let size = (width, None);
                    let rects: Vec<[i128; 4]> = if from.location == point.location {
                        coincident_metal(from, point, size, true).0
                    } else if let Some(stroke) = existing_wire(from, point, size, true, incoming) {
                        incoming = Some(stroke.delta);
                        stroke
                            .bend
                            .iter()
                            .map(|(join, _)| join)
                            .chain(std::iter::once(&stroke.body))
                            .copied()
                            .collect()
                    } else {
                        return Err(SupplyError::DiagonalWire {
                            net: net.name.clone(),
                        });
                    };
                    if let Some(at) = definitions.obstacle_layer(stack, layer, &subject)? {
                        stack[at]
                            .obstacles
                            .extend(rects.into_iter().map(Polygon::of_doubled_rect));
                    }
                }
                for via in &point.vias {
                    incoming = None;
                    layer = definitions.place_via(stack, via, point.location, layer, &net.name)?;
                }
                previous = Some(point);
            }
        }
    }
    Ok(())
}

/// The width a special wire states, which must be positive.
fn wire_width(net: &str, layer: &str, segment: &RouteSegment) -> Result<Dbu, SupplyError> {
    match segment.width {
        Some(width) if width > 0 => Ok(width),
        Some(width) => Err(SupplyError::WireWidth {
            net: net.to_owned(),
            layer: layer.to_owned(),
            width,
        }),
        None => Err(SupplyError::WireWithoutWidth {
            net: net.to_owned(),
            layer: layer.to_owned(),
        }),
    }
}

/// The metal of a via definition about its origin.
struct ViaMetal<'a> {
    /// Shapes on routing layers of the stack, in twice the DEF database unit.
    shapes: Vec<(usize, Polygon)>,
    /// The routing or masterslice layers it has metal on, each once.
    conductors: Vec<&'a str>,
}

/// What a via reference of a design's wiring resolves against.
struct Definitions<'a> {
    design: &'a Design,
    technology: &'a Technology,
    def_scale: DbuScale,
}

impl<'a> Definitions<'a> {
    /// The metal of via `name`, placed for `net`. A DEF `VIAS` entry comes
    /// before a LEF `VIA` of the same name; the cut shapes of either
    /// contribute nothing.
    fn via_metal(
        &self,
        stack: &[StackLayer],
        net: &str,
        name: &str,
    ) -> Result<ViaMetal<'a>, SupplyError> {
        let subject = format!("via {name}");
        let mut metal = ViaMetal {
            shapes: Vec::new(),
            conductors: Vec::new(),
        };
        // A shape on a routing layer is an obstacle; one on any conductor
        // names a layer the via joins.
        let mut land = |layer: &'a str, polygon: Polygon| -> Result<(), SupplyError> {
            if let Some(at) = self.obstacle_layer(stack, layer, &subject)? {
                metal.shapes.push((at, polygon));
            }
            if is_conductor(self.technology, layer) && !metal.conductors.contains(&layer) {
                metal.conductors.push(layer);
            }
            Ok(())
        };
        let polygon_of = |points: &[(Dbu, Dbu)]| {
            validate_polygon(points).map_err(|error| match error {
                def::WriteError::TooFewPolygonPoints => SupplyError::TooFewPolygonPoints {
                    subject: subject.clone(),
                },
                def::WriteError::InvalidPolygonEdge { .. } => SupplyError::InvalidPolygon {
                    subject: subject.clone(),
                },
                error => SupplyError::InvalidViaGeometry {
                    via: name.to_owned(),
                    error,
                },
            })
        };
        if let Some(via) = self.design.vias.iter().find(|via| via.name == name) {
            match &via.definition {
                ViaDefinition::Fixed(list) => {
                    for shape in list {
                        match &shape.geometry {
                            ViaGeometry::Rect(corners) => {
                                let polygon = Polygon::of_rect(corners.map(twice_dbu));
                                if polygon.has_area() {
                                    land(&shape.layer, polygon)?;
                                }
                            }
                            ViaGeometry::Polygon(points) => {
                                polygon_of(points)?;
                                land(
                                    &shape.layer,
                                    Polygon::new(points.iter().map(|&p| twice_dbu(p)).collect()),
                                )?;
                            }
                        }
                    }
                }
                ViaDefinition::Generated(rule) => {
                    let [bottom, cut, top] = &rule.layers;
                    // Every layer must be declared; only the conductors carry metal.
                    for layer in [bottom, cut, top] {
                        self.obstacle_layer(stack, layer, &subject)?;
                    }
                    let (rows, columns) = rule.row_col.unwrap_or((1, 1));
                    if rows < 1 || columns < 1 {
                        return Err(SupplyError::InvalidViaArray {
                            via: name.to_owned(),
                        });
                    }
                    // The array of cuts in doubled units, centred on the origin.
                    let (cx, cy) = twice_dbu(rule.cut_size);
                    let (sx, sy) = twice_dbu(rule.cut_spacing);
                    let (ox, oy) = twice_dbu(rule.origin.unwrap_or((0, 0)));
                    let offset = rule.offset.unwrap_or([(0, 0); 2]);
                    let width = i128::from(columns) * cx + i128::from(columns - 1) * sx;
                    let height = i128::from(rows) * cy + i128::from(rows - 1) * sy;
                    // `cx` and `sx` are even, so half the array is exact.
                    let (left, low) = (ox - width / 2, oy - height / 2);
                    for (side, layer) in [bottom, top].into_iter().enumerate() {
                        let (ex, ey) = twice_dbu(rule.enclosure[side]);
                        let (dx, dy) = twice_dbu(offset[side]);
                        land(
                            layer,
                            Polygon::of_rect([
                                (left - ex + dx, low - ey + dy),
                                (left + width + ex + dx, low + height + ey + dy),
                            ]),
                        )?;
                    }
                }
            }
        } else if let Some(via) = self.technology.vias.iter().find(|via| via.name == name) {
            let scale = self.technology.scale;
            let convert = |value: Dbu| -> Result<i128, SupplyError> {
                scale
                    .convert_to(self.def_scale, i128::from(value))
                    .ok_or_else(|| SupplyError::InexactViaScale {
                        via: name.to_owned(),
                    })
            };
            for entry in &via.layers {
                for shape in &entry.shapes {
                    match shape {
                        ViaShape::Rect { corners, .. } => {
                            let [(ax, ay), (bx, by)] = *corners;
                            let polygon = Polygon::of_rect([
                                (2 * convert(ax)?, 2 * convert(ay)?),
                                (2 * convert(bx)?, 2 * convert(by)?),
                            ]);
                            if polygon.has_area() {
                                land(&entry.name, polygon)?;
                            }
                        }
                        ViaShape::Polygon { points, .. } => {
                            polygon_of(points)?;
                            let converted: Vec<_> = points
                                .iter()
                                .map(|&(x, y)| Ok((2 * convert(x)?, 2 * convert(y)?)))
                                .collect::<Result<_, SupplyError>>()?;
                            land(&entry.name, Polygon::new(converted))?;
                        }
                    }
                }
            }
        } else {
            return Err(SupplyError::UnknownVia {
                net: net.to_owned(),
                via: name.to_owned(),
            });
        }
        Ok(metal)
    }

    /// The stack layer of the declared routing layer `layer` of `subject`,
    /// `None` for a declared nonrouting one.
    fn obstacle_layer(
        &self,
        stack: &[StackLayer],
        layer: &str,
        subject: &str,
    ) -> Result<Option<usize>, SupplyError> {
        obstacle_layer(self.technology, stack, layer, subject)
    }

    /// Place the metal of `via` at `location` for `net`, and name the layer
    /// the wire goes on from: the via's other conductor when it joins
    /// exactly two and the wire arrives on one of them, else the layer it
    /// arrived on.
    fn place_via(
        &self,
        stack: &mut [StackLayer],
        via: &ViaReference,
        location: (Dbu, Dbu),
        from: &'a str,
        net: &str,
    ) -> Result<&'a str, SupplyError> {
        let metal = self.via_metal(stack, net, &via.name)?;
        let (x, y) = twice_dbu(location);
        let turn = |(px, py): (i128, i128)| {
            let (px, py) = via.orientation.map_or((px, py), |o| o.rotate(px, py));
            (px + x, py + y)
        };
        for (layer, polygon) in metal.shapes {
            stack[layer].obstacles.push(Polygon::new(
                polygon.points.iter().map(|&p| turn(p)).collect(),
            ));
        }
        Ok(match metal.conductors.as_slice() {
            [a, b] if *a == from => b,
            [a, b] if *b == from => a,
            _ => from,
        })
    }
}

/// Whether `layer` is a routing or masterslice layer of the library: a
/// layer a via can join.
fn is_conductor(technology: &Technology, layer: &str) -> bool {
    technology.layers.iter().any(|known| {
        known.name == layer && matches!(known.kind, LayerKind::Routing(_) | LayerKind::Masterslice)
    })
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

/// A DEF point in twice the database unit.
fn twice_dbu((x, y): (Dbu, Dbu)) -> (i128, i128) {
    (2 * i128::from(x), 2 * i128::from(y))
}

/// A widened point in twice the database unit.
fn twice((x, y): (i128, i128)) -> (i128, i128) {
    (2 * x, 2 * y)
}

/// Set the capacity of every wire edge of `grid` from the tracks and
/// obstacles of the stack, over the GCell grid lines. The obstacles are in
/// twice the database unit, so the track and its span are doubled to meet
/// them.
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
            let (low, high) = twice((low, high));
            let obstacles: Vec<&Polygon> = stack_layer
                .obstacles
                .iter()
                .filter(|obstacle| obstacle.meets_range(low, high - 2, vertical))
                .collect();
            for step in 0..along.len() - 2 {
                let (a, b) = twice(widen((along[step], along[step + 2])));
                let free = tracks
                    .iter()
                    .filter(|&&t| {
                        !obstacles
                            .iter()
                            .any(|o| meets(&o.points, 2 * t, a, b, vertical))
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

    /// The rectangle `[x0, y0, x1, y1]` in twice the database unit, as the
    /// wire geometry gives it.
    fn of_doubled_rect([x0, y0, x1, y1]: [i128; 4]) -> Self {
        Self::of_rect([(x0, y0), (x1, y1)])
    }

    /// Whether the polygon's extent has positive area.
    fn has_area(&self) -> bool {
        self.x_low < self.x_high && self.y_low < self.y_high
    }

    /// Whether the polygon's extent meets the closed range `[low, high]`
    /// across the direction of `vertical` tracks, in the polygon's units.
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
/// The polygon, `t` and the span share one unit, here twice the database
/// unit.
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
            // A diagonal moves one unit along the track per unit across it.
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
