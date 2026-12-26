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
//! placed by the convention the metrics and the checker use
//! ([`crate::metrics::geometry`]), which OpenROAD confirms as an oracle.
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
//! Every `GCELLGRID` of an axis contributes exactly `DO` lines at
//! `start + k * step` for `0 <= k < DO`. The lines of an axis are sorted
//! and deduplicated into [`Supply::x_lines`] and [`Supply::y_lines`]. Column
//! `c` is `[x_lines[c], x_lines[c + 1])` and row `r` is `[y_lines[r],
//! y_lines[r + 1])`: a point on a shared line lies in the cell above it or
//! to its right, and one on the last line lies in no cell. The cell `(c, r)`
//! is the kernel's `Node { x: c, y: r, layer }`.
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
//!   row. A track outside the grid, or on its last line, crosses nothing.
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
//!   applies in full. `+ PUSHDOWN`, `+ COMPONENT`, `+ SPACING`,
//!   `+ DESIGNRULEWIDTH` and `+ MASK` each change which tracks a record
//!   removes, over the layers below, the nets it binds, a grown outline or
//!   one mask, and none is modelled: each is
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
//!   rectangle and a polygon turns vertex by vertex. A `PLACED` component
//!   can move, so its `OBS` contributes nothing.
//! - A wire blockage or an `OBS` on a declared nonrouting layer, such as
//!   a cut layer, contributes nothing. An undeclared obstacle layer
//!   causes [`SupplyError::UnknownObstacleLayer`].
//! - Polygon edges are horizontal, vertical or at 45 degrees, as both
//!   readers require, and a polygon is taken as simple.
//!
//! # Errors
//!
//! Input that would make the supply wrong is refused before any capacity
//! is set: a design without `UNITS`, a `GCELLGRID` missing along an axis
//! or with a nonpositive count or step, a `TRACKS` statement without
//! explicit layers, on a layer outside the stack or on the wrong axis,
//! with a nonpositive count or step or with more than [`MAX_TRACKS`]
//! coordinates in all, a diagonal routing layer, an undeclared obstacle
//! layer, an unsupported blockage option, a fixed component whose macro
//! is unknown or declares no `SIZE`, a LEF value with no exact DEF value,
//! a polygon with another edge, a grid line beyond the signed 64-bit
//! range, and whatever the kernel refuses, as [`SupplyError::Route`].
//! Records that cannot change any wire capacity are skipped, as listed
//! above.
//!
//! # Determinism and complexity
//!
//! Lines and tracks are sorted integers, the stack is in declaration order
//! and every edge is set in index order, so the same design and library
//! give the same [`Supply`]. Reading is linear in the records plus a sort
//! of the `T` track coordinates, `O(T log T)`. With `O_l` obstacles of a
//! layer, `E_lr` the edges of a row or column, `T_lr` its tracks and
//! `O_lr` the obstacles whose extent meets it, setting the capacities takes
//! `O(sum over layers and rows of O_l + E_lr * T_lr * O_lr)`. No step
//! depends on a coordinate's magnitude beyond 128-bit integer arithmetic.

use super::global::{Direction, Edge, EdgeKind, Grid, Node, RouteError, MAX_CELLS};
use crate::def::{
    Axis, Blockage, Design, GcellGrid, LayerBlockage, PinRule, Placement, Position, ViaGeometry,
};
use crate::geometry::{Dbu, DbuScale};
use crate::lef::{Direction as LayerDirection, Layer, LayerKind, Shape, Technology};
use std::fmt;

/// The most track coordinates, counted over every `TRACKS` statement and
/// each of its layer entries.
pub const MAX_TRACKS: usize = 1 << 20;

// A cell's free tracks are at most MAX_TRACKS, so they fit a capacity.
const _: () = assert!(MAX_TRACKS <= u32::MAX as usize);

/// An option of a `BLOCKAGES` `- LAYER` record that changes which tracks
/// it removes and is not modelled.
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
    /// No `GCELLGRID` runs along the axis.
    MissingGcellGrid {
        /// The axis.
        axis: Axis,
    },
    /// A `GCELLGRID` of the axis has a nonpositive count or step, or the
    /// lines of the axis bound no cell.
    InvalidGcellGrid {
        /// The axis.
        axis: Axis,
    },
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
    /// A LEF value of the macro has no exact value in DEF database units.
    InexactScale {
        /// The macro.
        model: String,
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
            Self::MissingGcellGrid { axis } => {
                write!(f, "the design has no GCELLGRID along {}", axis_name(*axis))
            }
            Self::InvalidGcellGrid { axis } => write!(
                f,
                "a GCELLGRID along {} has a nonpositive count or step, or bounds no cell",
                axis_name(*axis)
            ),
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
            Self::UnknownObstacleLayer { subject, layer } => {
                write!(f, "{subject} names unknown obstacle layer {layer}")
            }
            Self::UnknownMacro { component, model } => {
                write!(f, "component {component} uses unknown macro {model}")
            }
            Self::MissingSize { model } => write!(f, "macro {model} declares no SIZE"),
            Self::InexactScale { model } => write!(
                f,
                "a LEF value of macro {model} has no exact value in DEF database units"
            ),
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
    let x_lines = lines(&design.gcell_grids, Axis::X)?;
    let y_lines = lines(&design.gcell_grids, Axis::Y)?;
    let mut stack = stack_of(technology)?;
    read_tracks(design, &mut stack)?;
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
        x_lines: narrow(&x_lines, Axis::X)?,
        y_lines: narrow(&y_lines, Axis::Y)?,
        layers,
    })
}

/// The lines of `axis` in signed database units, or [`SupplyError::Overflow`].
fn narrow(lines: &[i128], axis: Axis) -> Result<Vec<Dbu>, SupplyError> {
    let subject = || SupplyError::Overflow {
        subject: format!("the GCELLGRID along {}", axis_name(axis)),
    };
    lines
        .iter()
        .map(|&line| Dbu::try_from(line).map_err(|_| subject()))
        .collect()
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
fn lines(grids: &[GcellGrid], axis: Axis) -> Result<Vec<i128>, SupplyError> {
    let mut lines = Vec::new();
    let mut found = false;
    for grid in grids.iter().filter(|grid| grid.axis == axis) {
        found = true;
        if grid.count <= 0 || grid.step <= 0 {
            return Err(SupplyError::InvalidGcellGrid { axis });
        }
        for k in 0..grid.count {
            lines.push(i128::from(grid.start) + i128::from(k) * i128::from(grid.step));
            if lines.len() > MAX_CELLS {
                return Err(SupplyError::Route(RouteError::GridTooLarge));
            }
        }
    }
    if !found {
        return Err(SupplyError::MissingGcellGrid { axis });
    }
    lines.sort_unstable();
    lines.dedup();
    if lines.len() < 2 {
        return Err(SupplyError::InvalidGcellGrid { axis });
    }
    Ok(lines)
}

/// Read the `TRACKS` statements into the tracks of their layers.
fn read_tracks(design: &Design, stack: &mut [StackLayer]) -> Result<(), SupplyError> {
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
            let (start, step) = (i128::from(tracks.start), i128::from(tracks.step));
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
        for shape in &blockage.shapes {
            let polygon = match shape {
                ViaGeometry::Rect(corners) => Polygon::of_rect(corners.map(widen)),
                ViaGeometry::Polygon(points) => {
                    Polygon::new(points.iter().map(|&p| widen(p)).collect()).ok_or_else(|| {
                        SupplyError::InvalidPolygon {
                            subject: subject.clone(),
                        }
                    })?
                }
            };
            stack[layer].obstacles.push(polygon);
        }
    }
    for component in &design.components {
        let (Placement::Fixed(position) | Placement::Cover(position)) = component.placement else {
            continue; // A placed component can move.
        };
        let macro_ = technology.macro_by_name(&component.model).ok_or_else(|| {
            SupplyError::UnknownMacro {
                component: component.name.clone(),
                model: component.model.clone(),
            }
        })?;
        let size = macro_.size.ok_or_else(|| SupplyError::MissingSize {
            model: macro_.name.clone(),
        })?;
        let scale = LefToDef::new(def_scale, technology.scale, &macro_.name);
        let size = (
            scale.convert(i128::from(size.0))?,
            scale.convert(i128::from(size.1))?,
        );
        let origin = widen(macro_.origin);
        let subject = format!("component {}", component.name);
        for geometry in &macro_.obstructions {
            let Some(layer) = obstacle_layer(technology, stack, &geometry.layer, &subject)? else {
                continue;
            };
            for shape in &geometry.shapes {
                let corners: Vec<(Dbu, Dbu)> = match shape {
                    Shape::Rect(first, second) => vec![*first, *second],
                    Shape::Polygon(points) => points.clone(),
                };
                let placed = corners
                    .into_iter()
                    .map(|corner| {
                        let (x, y) = widen(corner);
                        let point = (scale.convert(x + origin.0)?, scale.convert(y + origin.1)?);
                        Ok(on_component(position, size, point))
                    })
                    .collect::<Result<Vec<_>, SupplyError>>()?;
                let polygon = match shape {
                    Shape::Rect(..) => Polygon::of_rect([placed[0], placed[1]]),
                    Shape::Polygon(..) => {
                        Polygon::new(placed).ok_or_else(|| SupplyError::InvalidPolygon {
                            subject: subject.clone(),
                        })?
                    }
                };
                stack[layer].obstacles.push(polygon);
            }
        }
    }
    Ok(())
}

/// The option of a layer blockage that changes which tracks it removes,
/// when it carries one.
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
    x_lines: &[i128],
    y_lines: &[i128],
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
            let (low, high) = (across[cell], across[cell + 1]);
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
                let (a, b) = (along[step], along[step + 2]);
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
    /// The polygon of `points`, or `None` when an edge is not horizontal,
    /// vertical or at 45 degrees.
    fn new(points: Vec<(i128, i128)>) -> Option<Self> {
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
        let straight =
            points
                .iter()
                .zip(points.iter().cycle().skip(1))
                .all(|(&(ax, ay), &(bx, by))| {
                    ax == bx || ay == by || (ax - bx).abs() == (ay - by).abs()
                });
        straight.then_some(Self {
            points,
            x_low,
            x_high,
            y_low,
            y_high,
        })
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
