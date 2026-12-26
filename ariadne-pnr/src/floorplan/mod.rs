//! Pre-placement floorplanning: where each hard macro goes, and which
//! rectangle each soft module gets, before any standard cell is placed.
//!
//! [`floorplan`] reads a DEF design, its LEF library and a [`Request`], and
//! returns the design with every named hard macro `FIXED` at a chosen
//! location and orientation, with a hard `HALO` where the request asks for
//! one, and one rectangular `+ TYPE FENCE` region per soft module with the
//! `GROUPS` entry that binds its members to it. Every other record of the
//! input is kept: the components, the connectivity, the rows, the pins, the
//! blockages and the groups without a `REGION`. The result is the input the
//! placement of [`crate::place`] and the legalization of [`crate::legalize`]
//! take; `tests/floorplan.rs` runs it through both.
//!
//! # Sources
//!
//! Rows, sites, orientations, component `HALO`, `REGIONS` and `GROUPS`
//! follow the *LEF/DEF 5.8 Language Reference*: DEF “Rows”, “Components”,
//! “Regions” and “Groups”; LEF “Site” and “Macro” (`SIZE`, `SYMMETRY`,
//! `SITE`). The halo of an oriented macro follows the table of
//! [`legalize`](crate::legalize), which `tests/legalize.rs` checks against
//! OpenROAD. The placement of a block is an absolute grid cell, and the
//! objective is a packing's envelope and wirelength as K. Fujiyoshi, C. J.
//! Alpert and M. A. B. Jackson survey in “Module Placement”, in *Handbook
//! of Algorithms for Physical Design Automation* (CRC Press, 2008); the
//! exhaustive search is a depth-first branch-and-bound and the heuristic one
//! a simulated annealing with an overlap penalty, in the tradition of
//! C. Sechen and A. Sangiovanni-Vincentelli, “The TimberWolf Placement and
//! Routing Package”, *IEEE Journal of Solid-State Circuits*, 18(4), 1983.
//! No code of any of these was consulted.
//!
//! # Grid
//!
//! The rows of the design define one site/row grid: every row must be
//! horizontal, name the same site, and start on that site's grid, whose
//! origin is the first row's origin. The core is a rectangle of the request
//! whose four corners lie on the grid, inside the die. A block's lower left
//! corner lies on the grid. A row that is missing or shortened inside the
//! core simply has no sites there; nothing is assumed about the rows
//! beyond what the design says.
//!
//! # Blocks
//!
//! A hard block is a movable component of the design. Its footprint is its
//! macro's `SIZE` box turned by the chosen orientation, as
//! [`legalize`](crate::legalize) places it. An optional `halo` is a hard
//! placement keep-out around it whose four margins are the macro's own and
//! follow its orientation; it is written as `+ HALO` and kept inside the
//! core. An optional `strap` per axis pins the block's origin to
//! `origin = phase + k * pitch` on that axis, the way a power strap does.
//!
//! A soft module is a set of movable standard cells, all of the grid's
//! site, with a target density and a finite list of shapes, each a width in
//! sites and a height in rows. Its footprint is the fence of the chosen
//! shape, whose corners lie on the grid. The fence must offer, in the rows
//! it spans that every member's `SYMMETRY` allows and that no pre-existing
//! footprint or keep-out touches, at least the number of whole sites
//! `n` for which `n * site area * density >= member cell area`. The cell
//! area is the sum of the members' `SIZE` areas, or must equal a declared
//! `area`. A shape narrower than the widest member is not a choice.
//!
//! Two blocks never share area, no block shares area with another block's
//! halo, and no block shares area with a component that is `FIXED` or
//! `COVER` in the input or with a placement blockage of the input. A fence
//! shares area with no keep-out of the input, the halo of a fixed
//! component included.
//!
//! # Objective
//!
//! Everything is an exact integer. The objective is
//! `area * envelope area + inter_block * inter-block HPWL + io * block-to-IO
//! HPWL` with the three weights of the request, in DBU, squared DBU and
//! half DBU:
//!
//! - The envelope is the bounding box of the blocks' footprints, halos
//!   excluded; its area is in squared DEF DBU.
//! - An endpoint of a net is a hard block's pin, at the center of the
//!   bounding box of every shape of that pin as the chosen orientation and
//!   location place it (the representative point of [`crate::metrics`]); a
//!   soft module, at the center of its fence for every pin of every member;
//!   or a top-level pin, at the center of its box. A connection to any
//!   other component, to `( * pin )` or to a pin without geometry has no
//!   endpoint. Only `NETS` count, not `SPECIALNETS`.
//! - A net with a top-level pin endpoint and a block endpoint weighs
//!   `io`; a net with two or more block endpoints and no top-level pin
//!   weighs `inter_block`. Its HPWL is the half-perimeter of the bounding
//!   box of its endpoints, in half DBU, since a pin center may lie on a
//!   half DBU. A net of any other shape does not count.
//!
//! Among the feasible placements of least objective, the winner is the one
//! whose vector of `(choice, site, row)` per block, in request order with
//! the hard blocks first and the choices in request order, is smallest. A
//! choice is an orientation or a shape.
//!
//! # Search
//!
//! The budget is a number of candidate evaluations: a full or partial
//! placement checked and scored. Each block has, per choice, the grid cells
//! of the core that keep it, halo included, inside and meet its straps. When
//! the whole tree of prefixes of these cells fits in the budget, the search
//! is exhaustive: a depth-first branch-and-bound over the prefixes in the
//! order above, pruned where a prefix is infeasible or already costs as
//! much as the best complete placement, since every block added to a
//! prefix only widens the envelope and the bounding box of a net. The
//! result is then proven optimal, and the report says so. Otherwise each
//! block in turn, the largest first, takes the cell of least partial cost
//! with the blocks placed before it, and simulated annealing improves that
//! construction for the rest of the budget, seeded by `seed`: half the
//! moves shift one block by up to four cells, the others relocate a block,
//! swap two blocks' cells or change a block's choice in place; a worsening
//! move is accepted with probability `T / (T + delta)`, `T` starting at a
//! hundredth of the construction's objective and halving twelve times, with
//! a return to the incumbent every fourth halving. No transcendental
//! function is evaluated, so every platform accepts the same moves. Once
//! the current placement is feasible it stays feasible; the overlap and
//! capacity penalty only repairs a construction that failed. The best
//! feasible placement met is returned, not proven optimal.
//!
//! # Errors
//!
//! An invalid request or a design the model cannot read is
//! [`FloorplanError::Input`], a constraint that the model proves no
//! placement satisfies is [`FloorplanError::Infeasible`], which names the
//! blocks and the limiting axis, and a search that spends its budget
//! without a feasible placement, where infeasibility was not established,
//! is [`FloorplanError::BudgetExhausted`]. An exhaustive search that
//! completes without a placement establishes it
//! ([`Infeasible::NoPlacement`]). A failure returns no design.
//! [`FloorplanError::to_json`] writes the error in the report's schema.

//! # Errors
//!
//! An invalid request or a design the model cannot read is
//! [`FloorplanError::Input`], a constraint that the model proves no
//! placement satisfies is [`FloorplanError::Infeasible`], which names the
//! blocks and the limiting axis, and a search that spends its budget
//! without a feasible placement, where infeasibility was not established,
//! is [`FloorplanError::BudgetExhausted`]. An exhaustive search that
//! completes without a placement establishes it
//! ([`Infeasible::NoPlacement`]). A failure returns no design.

mod model;
mod report;
mod request;
mod search;

use crate::def::{Design, Orientation};
use crate::lef::Technology;
pub use report::{
    BlockReport, EnvelopeReport, GridReport, HpwlReport, MetricsReport, NetReport, Report, Search,
};
use std::fmt;

/// The report schema spelling.
pub const SCHEMA: &str = "ariadne-pnr/floorplan/1";
/// The request schema spelling.
pub const REQUEST_SCHEMA: &str = "ariadne-pnr/floorplan-request/1";
/// The most blocks one request may name.
pub const MAX_BLOCKS: usize = 4096;
/// The most blocks the report lists. The count stays exact.
pub const MAX_LISTED_BLOCKS: usize = 256;
/// The most nets the report lists, those of greatest weighted HPWL first.
pub const MAX_LISTED_NETS: usize = 64;
/// The most blocks the report names at each envelope limit.
pub const MAX_CONTRIBUTORS: usize = 16;

/// One of the two axes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    X,
    Y,
}

impl Axis {
    /// The spelling in reports and errors.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::X => "x",
            Self::Y => "y",
        }
    }
}

/// A half-open rectangle of two corners, in DEF database units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Core {
    pub x0: i64,
    pub y0: i64,
    pub x1: i64,
    pub y1: i64,
}

/// A strap: block origins on the axis lie at `phase + k * pitch`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Strap {
    pub pitch: i64,
    pub phase: i64,
}

/// The straps of a block, per axis; `None` frees the axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Straps {
    pub x: Option<Strap>,
    pub y: Option<Strap>,
}

/// The `left bottom right top` margins of a hard block's `HALO`, the
/// macro's own for an `N` instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Margins {
    pub left: i64,
    pub bottom: i64,
    pub right: i64,
    pub top: i64,
}

/// A hard block: a movable component to fix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HardBlock {
    /// The `COMPONENTS` name.
    pub component: String,
    /// The orientations it may take, at least one.
    pub orientations: Vec<Orientation>,
    /// The hard `HALO` to write, if any.
    pub halo: Option<Margins>,
    pub strap: Straps,
}

/// A soft module's shape: a fence `sites` wide and `rows` high.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shape {
    pub sites: i64,
    pub rows: i64,
}

/// A soft module: standard cells to fence.
#[derive(Debug, Clone, PartialEq)]
pub struct SoftModule {
    /// The name of its `REGIONS` and `GROUPS` entries.
    pub name: String,
    /// The `COMPONENTS` names of its members, at least one.
    pub members: Vec<String>,
    /// The target density of the fence, in `(0, 1]`.
    pub density: f64,
    /// The shapes to choose from, at least one, each at least the minimum.
    pub shapes: Vec<Shape>,
    pub min_sites: i64,
    pub min_rows: i64,
    /// The member cell area the request declares, in squared DEF DBU,
    /// checked against the members when present.
    pub area: Option<i128>,
}

/// The weights of the objective; see the module documentation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Weights {
    pub area: i64,
    pub inter_block: i64,
    pub io: i64,
}

/// What to floorplan.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub schema: String,
    pub core: Core,
    pub hard: Vec<HardBlock>,
    pub soft: Vec<SoftModule>,
    pub weights: Weights,
    /// The candidate evaluations the search may make, at least one.
    pub budget: u64,
    pub seed: u64,
}

/// Why the request or the design cannot be floorplanned. Each names what it
/// is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputError {
    /// The request is not the JSON the schema describes.
    Format(String),
    /// `schema` is not [`REQUEST_SCHEMA`].
    Schema(String),
    /// More than [`MAX_BLOCKS`] blocks.
    TooManyBlocks,
    /// Neither a hard block nor a soft module is named.
    NoBlocks,
    /// The design has no `UNITS` statement.
    MissingUnits,
    /// The design has no `DIEAREA`, or one that is not a rectangle.
    UnsupportedDie,
    /// The core is not inside the die.
    CoreOutsideDie,
    /// A core edge encloses no area.
    CoreEmpty,
    /// The core coordinate on `axis` does not lie on the site/row grid.
    CoreOffGrid { axis: Axis, coordinate: i64 },
    /// No component of the name.
    UnknownComponent { component: String },
    /// Two components share the name.
    DuplicateComponent { component: String },
    /// Two blocks, or a block and a module, name the component.
    DuplicateBlock { component: String },
    /// Two modules name the component.
    MemberTwice {
        component: String,
        first: String,
        second: String,
    },
    /// The component is `FIXED` or `COVER`, so the floorplan cannot move it.
    ComponentNotMovable { component: String },
    /// The hard block allows no orientation.
    NoOrientations { component: String },
    /// A `HALO` margin is negative.
    NegativeHalo { component: String },
    /// A strap pitch is not positive.
    StrapPitch {
        block: String,
        axis: Axis,
        pitch: i64,
    },
    /// No macro of the model.
    UnknownMacro { component: String, model: String },
    /// The library declares the macro more than once.
    DuplicateMacro { model: String },
    /// The macro declares no `SIZE`.
    MacroWithoutSize { model: String },
    /// A LEF dimension has no exact value in DEF database units.
    InexactScale { subject: String },
    /// Geometry leaves the signed 64-bit range.
    Overflow { subject: String },
    /// The rows do not all name one site.
    MixedRowSites,
    /// The row is vertical, stepped or turned; see [`crate::legalize`].
    RowUnsupported { row: String },
    /// The row does not start on the grid of the first row.
    RowOffGrid { row: String },
    /// The rows name a site the library does not declare.
    UnknownSite { site: String },
    /// The library declares the site more than once.
    DuplicateSite { site: String },
    /// The site has no area.
    EmptySite { site: String },
    /// A movable component that is not a hard block carries a `HALO`, which
    /// only the floorplan may attach to a hard block.
    MovableHalo { component: String },
    /// The design already has `REGIONS` or a group bound to one.
    ExistingRegions,
    /// A module's name is already a group's name.
    NameCollision { name: String },
    /// Two modules share the name.
    DuplicateModule { module: String },
    /// A module names no member.
    NoMembers { module: String },
    /// A member's macro names no site or another site than the grid's.
    MemberSite { module: String, component: String },
    /// A member is taller than its site.
    MemberTooTall { component: String, model: String },
    /// A member is shorter than its site, or not a whole number of sites
    /// wide.
    MemberSize { component: String, model: String },
    /// A member's name holds `*` or `%`, so the `GROUPS` entry would read it
    /// as a pattern that also binds `also`, which the module does not name.
    MemberPattern { component: String, also: String },
    /// The density is not a finite number in `(0, 1]`.
    Density { module: String },
    /// A module offers no shape.
    NoShapes { module: String },
    /// A shape has no width or no height.
    ShapeNotPositive { module: String },
    /// A shape is below the module's declared minimum.
    ShapeBelowMinimum { module: String, shape: Shape },
    /// The declared area differs from the members' cell area.
    AreaMismatch {
        module: String,
        declared: i128,
        members: i128,
    },
    /// The named weight is negative.
    Weight { name: &'static str },
    /// The budget is zero.
    Budget,
    /// A placement blockage carries `+ PARTIAL`, `+ PUSHDOWN` or
    /// `+ COMPONENT`; see [`crate::legalize`].
    BlockageOption { blockage: usize },
}

/// A constraint that no placement satisfies, as the model proves before it
/// searches. Each names the blocks and the axis at fault.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Infeasible {
    /// No grid coordinate on `axis` is both a site of the grid and a strap
    /// position: `phase` is not reachable from the grid origin in steps of
    /// the site pitch and the strap pitch together.
    StrapPhase {
        block: String,
        axis: Axis,
        site_pitch: i64,
        grid_origin: i64,
        strap_pitch: i64,
        strap_phase: i64,
    },
    /// The narrowest span of the block on `axis`, halo included, exceeds
    /// the core's.
    SpanExceedsCore {
        block: String,
        axis: Axis,
        span: i64,
        core_span: i64,
    },
    /// No grid cell of the core keeps the block, halo and straps honoured,
    /// on `axis`.
    NoGridPosition { block: String, axis: Axis },
    /// The search visited every placement and none is feasible: the blocks
    /// have no feasible cell even alone, or conflict together.
    NoPlacement { blocks: Vec<String> },
    /// Every shape of the module is narrower than its widest member.
    RegionTooNarrow {
        module: String,
        required_sites: i64,
        widest_shape_sites: i64,
    },
    /// Even a fence of the module's largest shape over full rows offers too
    /// few sites for its members at the target density.
    InsufficientCapacity {
        module: String,
        required_sites: u128,
        largest_shape_sites: i64,
    },
}

/// Why there is no floorplan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FloorplanError {
    /// The request or the design is invalid.
    Input(InputError),
    /// The request is proven to admit no placement.
    Infeasible(Infeasible),
    /// The search spent `budget` evaluations, met no feasible placement,
    /// and infeasibility is not established.
    BudgetExhausted { budget: u64, used: u64 },
}

impl fmt::Display for InputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Format(message) => write!(f, "the request does not read: {message}"),
            Self::Schema(found) => {
                write!(f, "the request schema is {found}, not {REQUEST_SCHEMA}")
            }
            Self::TooManyBlocks => write!(f, "the request names more than {MAX_BLOCKS} blocks"),
            Self::NoBlocks => f.write_str("the request names no block"),
            Self::MissingUnits => f.write_str("the design has no UNITS statement"),
            Self::UnsupportedDie => f.write_str("the design has no rectangular DIEAREA"),
            Self::CoreOutsideDie => f.write_str("the core is not inside the die"),
            Self::CoreEmpty => f.write_str("the core encloses no area"),
            Self::CoreOffGrid { axis, coordinate } => write!(
                f,
                "core {coordinate} on {} does not lie on the site/row grid",
                axis.as_str()
            ),
            Self::UnknownComponent { component } => {
                write!(f, "no component is named {component}")
            }
            Self::DuplicateComponent { component } => {
                write!(f, "two components are named {component}")
            }
            Self::DuplicateBlock { component } => {
                write!(f, "two blocks name component {component}")
            }
            Self::MemberTwice {
                component,
                first,
                second,
            } => write!(
                f,
                "component {component} is a member of {first} and {second}"
            ),
            Self::ComponentNotMovable { component } => write!(
                f,
                "component {component} is FIXED or COVER and cannot be moved"
            ),
            Self::NoOrientations { component } => {
                write!(f, "hard block {component} allows no orientation")
            }
            Self::NegativeHalo { component } => {
                write!(f, "the halo of {component} has a negative margin")
            }
            Self::StrapPitch { block, axis, pitch } => write!(
                f,
                "the {} strap of {block} has pitch {pitch}, which is not positive",
                axis.as_str()
            ),
            Self::UnknownMacro { component, model } => {
                write!(f, "component {component} uses unknown macro {model}")
            }
            Self::DuplicateMacro { model } => {
                write!(f, "the library declares macro {model} more than once")
            }
            Self::MacroWithoutSize { model } => write!(f, "macro {model} declares no SIZE"),
            Self::InexactScale { subject } => write!(
                f,
                "a LEF dimension of {subject} has no exact value in DEF database units"
            ),
            Self::Overflow { subject } => {
                write!(f, "geometry of {subject} leaves the signed 64-bit range")
            }
            Self::MixedRowSites => f.write_str("the rows do not all name one site"),
            Self::RowUnsupported { row } => write!(
                f,
                "row {row} is vertical, stepped or turned, which is not supported"
            ),
            Self::RowOffGrid { row } => write!(f, "row {row} does not start on the grid"),
            Self::UnknownSite { site } => write!(f, "the rows name unknown site {site}"),
            Self::DuplicateSite { site } => {
                write!(f, "the library declares site {site} more than once")
            }
            Self::EmptySite { site } => write!(f, "site {site} has no area"),
            Self::MovableHalo { component } => write!(
                f,
                "movable component {component} carries a HALO; name it a hard block to place one"
            ),
            Self::ExistingRegions => f.write_str(
                "the design already has REGIONS or a group bound to one; floorplan first",
            ),
            Self::NameCollision { name } => {
                write!(f, "a group is already named {name}")
            }
            Self::DuplicateModule { module } => write!(f, "two modules are named {module}"),
            Self::NoMembers { module } => write!(f, "module {module} names no member"),
            Self::MemberSite { module, component } => write!(
                f,
                "member {component} of {module} names no site or another site than the rows"
            ),
            Self::MemberSize { component, model } => write!(
                f,
                "member {component} of macro {model} does not fill whole sites of one row"
            ),
            Self::MemberPattern { component, also } => write!(
                f,
                "member {component} reads as a GROUPS pattern that also binds {also}"
            ),
            Self::MemberTooTall { component, model } => write!(
                f,
                "member {component} of macro {model} is taller than its site"
            ),
            Self::Density { module } => {
                write!(
                    f,
                    "the density of {module} is not a finite number in (0, 1]"
                )
            }
            Self::NoShapes { module } => write!(f, "module {module} offers no shape"),
            Self::ShapeNotPositive { module } => {
                write!(f, "a shape of {module} has no width or no height")
            }
            Self::ShapeBelowMinimum { module, shape } => write!(
                f,
                "shape {} by {} of {module} is below its declared minimum",
                shape.sites, shape.rows
            ),
            Self::AreaMismatch {
                module,
                declared,
                members,
            } => write!(
                f,
                "module {module} declares area {declared} but its members fill {members}"
            ),
            Self::Weight { name } => write!(f, "weight {name} is negative"),
            Self::Budget => f.write_str("the budget is zero"),
            Self::BlockageOption { blockage } => write!(
                f,
                "placement blockage {blockage} carries + PARTIAL, + PUSHDOWN or + COMPONENT"
            ),
        }
    }
}

impl std::error::Error for InputError {}

impl InputError {
    /// The spelling of the variant in the error report.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Format(_) => "format",
            Self::Schema(_) => "schema",
            Self::TooManyBlocks => "too_many_blocks",
            Self::NoBlocks => "no_blocks",
            Self::MissingUnits => "missing_units",
            Self::UnsupportedDie => "unsupported_die",
            Self::CoreOutsideDie => "core_outside_die",
            Self::CoreEmpty => "core_empty",
            Self::CoreOffGrid { .. } => "core_off_grid",
            Self::UnknownComponent { .. } => "unknown_component",
            Self::DuplicateComponent { .. } => "duplicate_component",
            Self::DuplicateBlock { .. } => "duplicate_block",
            Self::MemberTwice { .. } => "member_twice",
            Self::ComponentNotMovable { .. } => "component_not_movable",
            Self::NoOrientations { .. } => "no_orientations",
            Self::NegativeHalo { .. } => "negative_halo",
            Self::StrapPitch { .. } => "strap_pitch",
            Self::UnknownMacro { .. } => "unknown_macro",
            Self::DuplicateMacro { .. } => "duplicate_macro",
            Self::MacroWithoutSize { .. } => "macro_without_size",
            Self::InexactScale { .. } => "inexact_scale",
            Self::Overflow { .. } => "overflow",
            Self::MixedRowSites => "mixed_row_sites",
            Self::RowUnsupported { .. } => "row_unsupported",
            Self::RowOffGrid { .. } => "row_off_grid",
            Self::UnknownSite { .. } => "unknown_site",
            Self::DuplicateSite { .. } => "duplicate_site",
            Self::EmptySite { .. } => "empty_site",
            Self::MovableHalo { .. } => "movable_halo",
            Self::ExistingRegions => "existing_regions",
            Self::NameCollision { .. } => "name_collision",
            Self::DuplicateModule { .. } => "duplicate_module",
            Self::NoMembers { .. } => "no_members",
            Self::MemberSite { .. } => "member_site",
            Self::MemberTooTall { .. } => "member_too_tall",
            Self::MemberSize { .. } => "member_size",
            Self::MemberPattern { .. } => "member_pattern",
            Self::Density { .. } => "density",
            Self::NoShapes { .. } => "no_shapes",
            Self::ShapeNotPositive { .. } => "shape_not_positive",
            Self::ShapeBelowMinimum { .. } => "shape_below_minimum",
            Self::AreaMismatch { .. } => "area_mismatch",
            Self::Weight { .. } => "weight",
            Self::Budget => "budget",
            Self::BlockageOption { .. } => "blockage_option",
        }
    }
}

impl fmt::Display for Infeasible {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::StrapPhase {
                block,
                axis,
                site_pitch,
                grid_origin,
                strap_pitch,
                strap_phase,
            } => write!(
                f,
                "no {} of {block} is on both the site grid (origin {grid_origin}, pitch \
                 {site_pitch}) and the strap (phase {strap_phase}, pitch {strap_pitch})",
                axis.as_str()
            ),
            Self::SpanExceedsCore {
                block,
                axis,
                span,
                core_span,
            } => write!(
                f,
                "{block} needs {span} DBU along {}, more than the core's {core_span}",
                axis.as_str()
            ),
            Self::NoGridPosition { block, axis } => write!(
                f,
                "no grid cell of the core holds {block} on {} with its halo and straps",
                axis.as_str()
            ),
            Self::NoPlacement { blocks } => {
                write!(f, "no placement holds {}", blocks.join(", "))
            }
            Self::RegionTooNarrow {
                module,
                required_sites,
                widest_shape_sites,
            } => write!(
                f,
                "the widest member of {module} needs {required_sites} sites and its widest \
                 shape is {widest_shape_sites}"
            ),
            Self::InsufficientCapacity {
                module,
                required_sites,
                largest_shape_sites,
            } => write!(
                f,
                "the members of {module} need {required_sites} sites at the target density \
                 and its largest shape has {largest_shape_sites}"
            ),
        }
    }
}

impl std::error::Error for Infeasible {}

impl fmt::Display for FloorplanError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Input(error) => error.fmt(f),
            Self::Infeasible(error) => write!(f, "infeasible: {error}"),
            Self::BudgetExhausted { budget, used } => write!(
                f,
                "the search made {used} of {budget} evaluations without a feasible placement"
            ),
        }
    }
}

impl std::error::Error for FloorplanError {}

impl From<InputError> for FloorplanError {
    fn from(error: InputError) -> Self {
        Self::Input(error)
    }
}

impl From<Infeasible> for FloorplanError {
    fn from(error: Infeasible) -> Self {
        Self::Infeasible(error)
    }
}

/// A floorplan: the design to place, and its report.
#[derive(Debug, Clone, PartialEq)]
pub struct Floorplan {
    pub design: Design,
    pub report: Report,
}

/// Floorplans `design` as `request` says; see the module documentation.
///
/// The input is not modified. A failure returns no design.
pub fn floorplan(
    design: &Design,
    technology: &Technology,
    request: &Request,
) -> Result<Floorplan, FloorplanError> {
    let model = model::Model::build(design, technology, request)?;
    let solution = search::search(&model, request.budget, request.seed)?;
    let report = Report::of(&model, &solution, design);
    Ok(Floorplan {
        design: model.apply(&solution.state),
        report,
    })
}

impl FloorplanError {
    /// The error as JSON of the report's schema: `{"schema", "error":
    /// {"class", "code", "message", ...}}`.
    pub fn to_json(&self) -> String {
        report::error_json(self)
    }
}
