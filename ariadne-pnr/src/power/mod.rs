//! Power and ground wiring: rails along the placement rows, straight straps
//! across the die and vias where they cross, written as DEF `SPECIALNETS`
//! before signal routing.
//!
//! [`generate`] takes a floorplanned or placed DEF design, its LEF library
//! and a [`Request`] and returns the design with the wiring added, or a typed
//! [`PowerError`] and nothing. The input is never modified.
//!
//! # Request
//!
//! The `ariadne-pnr/power-request/1` document ([`REQUEST_SCHEMA`]). Every
//! member is required and no other is allowed.
//!
//! ```json
//! { "schema": "ariadne-pnr/power-request/1",
//!   "supplies": [ { "net": "VPWR", "use": "POWER" },
//!                 { "net": "VGND", "use": "GROUND" } ],
//!   "rails":  { "layer": "met1", "width": 480 },
//!   "straps": [ { "net": "VPWR", "layer": "met2", "width": 400,
//!                 "pitch": 20000, "offset": 2000 } ],
//!   "vias": [ "M1M2" ] }
//! ```
//!
//! `supplies` names exactly one `POWER` and one `GROUND` net. Every length is
//! an integer number of **DEF database units** (`UNITS DISTANCE MICRONS`,
//! which must equal the LEF database). Widths are positive, even, and at
//! least the layer's LEF `WIDTH`.
//!
//! # Geometry
//!
//! - **Rails** run along the bottom and top edge of every `ROW`, centred on
//!   the edge, from the row's first site to its last. A row must be
//!   horizontal and oriented `N`, `FN`, `S` or `FS`. Which supply is on which
//!   edge is read from the `CORE` cells the design uses (every library
//!   `CORE` cell of the rows' sites when the design uses none). A supply
//!   pin identifies an edge when its metal shares area or an edge with the
//!   requested rail on that layer. The supplies turn over in an `S` or
//!   `FS` row. Rails that two rows share are one wire.
//! - **Straps** run the full die in their layer's preferred direction. A
//!   strap entry gives one strap at each `offset + k * pitch`, `k >= 0`, up
//!   to the far side of the rows. `offset` is measured from the **lower left
//!   corner of the bounding box of the rows** to the strap's centre line, in
//!   x for a vertical strap and in y for a horizontal one. `pitch` exceeds
//!   `width`. The die must be a rectangle that holds every strap across.
//! - **Vias** join two wires of one net that cross on different layers, when
//!   each wire's centre line lies within the other's extent. `vias` names LEF
//!   `VIA`s or `VIARULE ... GENERATE` rules, at most one for each pair of
//!   conductor layers; layers further apart are joined by the chain of them,
//!   stacked at the crossing. A name no chain uses is an error. At each
//!   crossing, the stack's pads and cuts must provide a continuous metal
//!   connection between those two wires. A name that is both is the `VIA`.
//! - **Generated vias.** A rule gives each crossing the most cut columns and
//!   rows that fit, with its enclosures, inside the vertical wire's width and
//!   the horizontal wire's width, and at least one of each (at most 64). The
//!   two `ENCLOSURE` values of a layer are read as x then y, so of a rule's
//!   orientations the request picks one by name. The via is written to the
//!   DEF `VIAS` section as `<rule>_<rows>x<columns>` with `+ VIARULE`. A rule
//!   with a `WIDTH` range is an error. An array as many cuts each way as the
//!   cut layer's `ARRAYSPACING` governs takes its wider spacing, and where
//!   that differs from the rule's the name ends in `_<x>x<y>`, the spacing
//!   in DBU.
//! - **Shared crossings.** Where wires of different widths ask for different
//!   arrays of one layer pair at one point, the array whose pads hold the
//!   other's is placed alone. Arrays where neither does are errors. So are
//!   arrays of one cut layer at nearby points whose cuts are closer than the
//!   widest spacing of any array of that layer in the grid, or than the
//!   widest `ARRAYSPACING` of the layer, since together they can make a
//!   larger array. Where any array of the layer has cuts closer than that
//!   `ARRAYSPACING`, the arrays keep twice it, as a DRC deck may group cuts
//!   further apart than the spacing. This refuses some placements the layer
//!   would allow.
//!
//! # Obstructions
//!
//! A `BLOCKAGES` layer shape (grown by its `SPACING`) and the footprint of a
//! placed macro that is neither `CORE` nor `ENDCAP` are obstructions. `SLOTS`,
//! `FILLS` and `EXCEPTPGNET` blockages do not apply to supply metal. A macro
//! footprint obstructs every layer. Supply metal may abut a macro footprint
//! and may touch exposed pins there only if they belong to that supply.
//! A rail is **cut** around an obstruction,
//! and every row edge must retain a rail. Each surviving piece must reach
//! its net. A strap or via that meets an obstruction is an error. Generated
//! metal must also keep clear of the other supply, routes and pins of other
//! nets, and the interior of cell `OBS` shapes. On routing layers the grid
//! checks simple `SPACING d RANGE lo hi` rules against those shapes and layer
//! blockages. Either width can trigger a rule, including both endpoints.
//! A polygon has the width of its bounding box's shorter side, and a
//! rectangle that wires or pins of several widths draw has each of them. The
//! `DESIGNRULEWIDTH` of a blockage or a top-level pin shape replaces its width.
//! A generated supply port is checked at its own width as well as its strap's.
//! The greatest applicable distance is sufficient on either axis.
//!
//! # Minimum area
//!
//! A via stack draws the layers between its two wires with pads alone, which
//! may cover less than the layer's LEF `AREA`. The grid's wires and pads are
//! measured piece by connected piece, as `def_geometry` measures them, and
//! each piece below the minimum gets one more `STRIPE` wire over it: along the
//! layer's direction first and across it otherwise, a wire or the piece wide
//! where that is legal and wider where not. It stays inside the die and passes
//! the obstruction and foreign-metal tests of all supply metal. Where no
//! candidate does, the result is [`PowerError::MinimumArea`]. Pin metal is not
//! counted. Layers without `AREA` get no such wire.
//!
//! # Connectivity
//!
//! All wires, pads and cuts of a supply net must form one connected piece
//! before any pin metal is considered. Each component supply pin is bound to
//! the net matching its LEF `USE`, as are existing top-level supply pins.
//! Each placed port with routing metal must reach that grid under the
//! `def_geometry` rules ([`crate::check`]). The report counts each pin once.
//! An unplaced pin or port, a port drawn on well layers alone, or a pin
//! without geometry puts the pin in the unverified count.
//!
//! # Supply ports
//!
//! A supply net with straps and no top-level pin in the input gets a `FIXED`,
//! `SPECIAL`, `INOUT` pin with the net's name and `USE`. The net's record
//! lists it as `( PIN name )`. Its shape spans the whole strap at the least
//! coordinate on the uppermost layer. An existing pin on the supply suffices
//! under any name, even if unplaced. If another net already has the pin name
//! needed for generation, the stage returns [`PowerError::Conflict`].
//!
//! # Existing supply records
//!
//! - A `NETS` or `SPECIALNETS` record of a requested net that has connections
//!   and no wiring is kept: its connections carry over, and a `NETS` record
//!   moves to `SPECIALNETS`. Its `USE` is set. A `( * pin )` connection
//!   applies to instances declaring that pin after excluding every instance
//!   pin explicitly connected in either net section.
//! - It is an error ([`PowerError::Conflict`]) when such a record has wiring
//!   (the stage does not add to a grid), a regular-net `NONDEFAULTRULE`
//!   that `SPECIALNETS` cannot represent, another `USE`, or a pin of another
//!   use; when another net names a supply pin; and when a top-level pin of a
//!   requested net has another `USE`, or a `POWER` or `GROUND` pin is on a
//!   net other than the requested one.
//! - Every other record is kept as it is.
//!
//! # Limits
//!
//! Spacing, enclosure and other DRC rules beyond the above are not checked,
//! nor are voltage drop, electromigration or well ties. Straps do not stop at
//! a macro to feed it: a macro supply pin that no rail abuts is
//! [`PowerError::UnreachedPin`].

mod generate;
mod report;
mod request;

use crate::def::{Design, Use};
use std::fmt;

pub use generate::generate;
pub use report::{Report, SupplyReport, REPORT_SCHEMA, UNVERIFIED_LIMIT};
pub use request::REQUEST_SCHEMA;

/// The most wires, and the most wire crossings, one request may ask for.
pub const MAX_WIRES: usize = 100_000;

/// What to build. [`Request::parse_json`] reads one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub supplies: Vec<Supply>,
    pub rails: Rails,
    pub straps: Vec<Strap>,
    /// LEF `VIA` or `VIARULE ... GENERATE` names.
    pub vias: Vec<String>,
}

/// One supply net and its `USE`: [`Use::Power`] or [`Use::Ground`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Supply {
    pub net: String,
    pub purpose: Use,
}

/// The row rails, in DEF database units.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rails {
    pub layer: String,
    pub width: i64,
}

/// One set of parallel straps of a supply net, in DEF database units.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Strap {
    pub net: String,
    pub layer: String,
    pub width: i64,
    pub pitch: i64,
    pub offset: i64,
}

/// The wired design and what was done.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub design: Design,
    pub report: Report,
}

/// Why a design gets no power grid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PowerError {
    /// The request document does not read, or its members contradict.
    Request(String),
    /// A layer the request names is not in the LEF.
    UnknownLayer(String),
    /// A layer that cannot carry what the request puts on it.
    IncompatibleLayer { layer: String, reason: &'static str },
    /// A via the request names is not a LEF `VIA` or generate rule.
    UnknownVia(String),
    /// Vias that do not join the layers the request needs joined.
    IncompatibleVia(String),
    /// A width, pitch or offset that cannot be built.
    InvalidDimension(String),
    /// A design or library the stage does not handle.
    Unsupported(String),
    /// An existing record that contradicts the requested supplies.
    Conflict(String),
    /// An obstruction cuts a strap or via, or leaves a row edge without a rail.
    Obstructed {
        net: String,
        wire: String,
        obstacle: String,
    },
    /// Wires of a net that the rest of its grid does not reach.
    Unconnected { net: String, wire: String },
    /// A piece of a net's metal below its layer's minimum `AREA` that no
    /// patch can legally enlarge.
    MinimumArea {
        net: String,
        layer: String,
        /// The piece's bounding box in DEF database units, rounded outward.
        bbox: [i128; 4],
    },
    /// A supply pin that the wiring of its net does not reach.
    UnreachedPin {
        net: String,
        pin: String,
        row: Option<String>,
    },
}

impl fmt::Display for PowerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Request(message) => write!(f, "invalid request: {message}"),
            Self::UnknownLayer(layer) => write!(f, "unknown layer: the LEF declares no {layer}"),
            Self::IncompatibleLayer { layer, reason } => {
                write!(f, "incompatible layer {layer}: {reason}")
            }
            Self::UnknownVia(via) => write!(
                f,
                "unknown via: the LEF declares no VIA or VIARULE GENERATE {via}"
            ),
            Self::IncompatibleVia(message) => write!(f, "incompatible via layers: {message}"),
            Self::InvalidDimension(message) => write!(f, "invalid dimension: {message}"),
            Self::Unsupported(message) => write!(f, "unsupported design: {message}"),
            Self::Conflict(message) => write!(f, "conflicting supply record: {message}"),
            Self::Obstructed {
                net,
                wire,
                obstacle,
            } => write!(f, "obstructed: net {net}, {wire} meets {obstacle}"),
            Self::Unconnected { net, wire } => write!(
                f,
                "unconnected: net {net}, {wire} does not reach the rest of the grid"
            ),
            Self::MinimumArea {
                net,
                layer,
                bbox: [x0, y0, x1, y1],
            } => write!(
                f,
                "minimum area: net {net}, no legal patch on {layer} for the metal in \
                 ( {x0} {y0} ) ( {x1} {y1} )"
            ),
            Self::UnreachedPin { net, pin, row } => {
                write!(f, "unreached pin: net {net} does not reach {pin}")?;
                match row {
                    Some(row) => write!(f, " in row {row}"),
                    None => Ok(()),
                }
            }
        }
    }
}

impl std::error::Error for PowerError {}
