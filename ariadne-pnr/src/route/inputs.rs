//! Derives the inputs of the [`super::detailed`] kernel from a placed LEF/DEF
//! design: the track graph, its via definitions, the moves no net may use,
//! the pairs of moves too close for two nets, and the access candidates of
//! every terminal. Whatever the slice cannot enforce it reports as a
//! [`Finding`]; nothing it leaves out is silently treated as legal.
//!
//! # Sources
//!
//! Clauses cited are of the *LEF/DEF 5.8 Language Reference*: “Units”, “Layer
//! (Routing)”, “Layer (Cut)”, “Via”, “Via Rule Generate”, “Macro” (`PIN`, `OBS`) for the LEF
//! input; “Units (DEF)”, “Die Area”, “Tracks”, “Components”, “Pins”,
//! “Blockages”, “Vias”, “Nets” and “Special Nets” for the DEF input. The
//! placement convention of a macro's geometry is the one the metrics and the
//! checker use, which OpenROAD confirms as an oracle: a LEF point, moved by
//! the macro's `ORIGIN`, turned by the orientation about the origin and moved
//! to where the oriented box sits.
//!
//! # Units
//!
//! LEF and DEF must state the same database units per micron, else
//! [`Error::Units`]. Every shape is a closed rectangle in twice the database
//! units, so that half a wire width is an integer; the public records keep
//! that measure.
//!
//! # Tracks
//!
//! The graph holds the `TYPE ROUTING` layers whose `DIRECTION` is
//! `HORIZONTAL` or `VERTICAL` and that declare bare `SPACING`, a simple
//! `RANGE` covering `WIDTH` or a `SPACINGTABLE PARALLELRUNLENGTH`, in
//! declaration order. Diagonal layers
//! and layers with no supported spacing are left out and reported. Each kept
//! layer needs a positive `WIDTH`. Negative routing or cut spacing is invalid.
//! These layer errors return [`Error::Grid`].
//!
//! A layer's tracks are the `TRACKS` statements that name it and run across
//! its direction: `TRACKS Y` for a `HORIZONTAL` layer, giving the `y` of its
//! tracks, `TRACKS X` for a `VERTICAL` one. Positions are exact,
//! `start + i * step` for `i < DO`, the union of the statements, sorted and
//! without repeats. A nonpositive count or step, or a run beyond the
//! coordinate range, is [`Error::Grid`]. A missing layer assignment, a layer
//! unavailable to the graph, and tracks across the other axis are reported.
//! Other usable assignments in the same statement still supply tracks.
//!
//! A layer no statement names takes its grid from the LEF (“Layer
//! (Routing)”): `PITCH` and `OFFSET` in its across direction, the second
//! value of each when two are given, else the first; an absent `OFFSET` puts
//! the first track at zero. The tracks run over the bounding box of the
//! `DIEAREA`, from the first grid line at or after its low edge to the last
//! at or before its high edge. A layer with no `TRACKS` and no `DIEAREA` to
//! bound it is [`Error::Grid`]. Wires, vias, and access shapes must fit
//! inside the die's bounding box, including shapes on explicit DEF tracks.
//! For a nonrectangular die the builder reports the outline approximation as
//! [`Status::Unverified`].
//!
//! The stops of a layer, where its wires may end, are the tracks of every
//! layer of the other direction, so every crossing of two tracks is a node
//! and a via may stand at any crossing its layers share. A wire costs 1 per
//! database unit. A via costs the larger track step of its layers, capped
//! by the kernel's [`MAX_FACTOR`] for via costs.
//!
//! # Shapes
//!
//! Supported geometry is a `RECT` and a rectilinear `POLYGON`, cut into
//! horizontal slabs. A polygon with any other edge stands in by its bounding
//! box and is reported; as terminal metal it gives no access. A via is a
//! fixed LEF `VIA`, a fixed DEF `VIAS` entry or a DEF generated via without
//! `PATTERN` and with at most 4096 cuts. It joins two neighboring conductors
//! in LEF declaration order, both routing layers of the graph. An intervening
//! routing or masterslice layer requires a landing and separate transitions.
//! Each conductor needs a connected pad containing the grid crossing, and each
//! cut must lie between the conductors and overlap both pads. A separated pad
//! island or an off-grid landing yields a finding. Existing metal from a known
//! via remains an obstacle even if the via is unsuitable for new routing.
//!
//! # Rules
//!
//! The width of a wire is the layer's `WIDTH`; the width of existing wiring
//! is the one its `+ ROUTED` segment states, its rule states, else the
//! layer's. Two shapes on one routing layer are too close when the gap
//! between them is less than the required spacing on both axes. The router
//! takes the largest of the bare spacings, table entries applicable up to
//! the wider shape's width over all run lengths, and `RANGE` spacings whose
//! inclusive bounds contain either width. Polygons and compound via
//! pads use their bounding box's shorter side as a conservative width.
//! Exactly the required positive clearance is legal. Contact between different
//! nets is a short. Same-net metal can join. After the search, [`Inputs::route`] reports
//! potential same-net conductor spacing gaps left by selected shapes, on
//! each affected layer, after checking whether the net's other metal fills
//! the gap. A rectangle can bridge a new shape to a pin or another new shape
//! ([wiring](super::flow#wiring)). The gap clears only after the joined metal passes
//! its spacing check. [`super::flow::routed_wiring`] draws the accepted fill. These findings leave the result of the connectivity search intact.
//!
//! Two cuts on one cut layer are too close when their edge gap is less than
//! the layer's edge-to-edge `SPACING` on both axes, or their centre gap less
//! than its `CENTERTOCENTER` `SPACING` on both. In a via definition and in
//! placed pin and macro obstruction metal, outlines connected by area or
//! edge contact form one cut. Its pieces share the center of the connected
//! cut's bounding box. The same rules apply to distinct cuts within a via, between selected
//! moves of a net, and against that net's existing cuts. Where a cut layer
//! declares `SAMENET` spacing, those entries govern the same-net checks.
//! The enclosure of a cut by the metal of a via definition is checked against the
//! cut layer's unconditional `ENCLOSURE` entries, on the pad of the side each
//! names: the pad covers the cut by the first overhang on two opposite sides
//! and the second on the other two, in either assignment, at exactly the
//! overhang legal. Each side uses one assignment for the entire cut, including
//! all slabs of a polygon. Coverage uses the union of the pad rectangles. DEF
//! generated vias are also checked against the named LEF generator's
//! layers, cut size and spacing, conductor width range and enclosure after
//! pad offsets. An unavailable generator is reported as unverified.
//! A via definition that fails is [`Status::Illegal`] and
//! left out of the graph. Conditional entries, cut layers without an edge
//! spacing or an unconditional enclosure, and the spacing statements the
//! reader omits are [`Status::Unverified`].
//!
//! # Regions
//!
//! [`derive()`] builds every move of the die. The guided flow
//! ([`super::flow`]) instead builds them in two places alone: the union of
//! the nets' guides, each already one GCell wider than the coarse route and
//! widened by [`Options::expansion`], and the pin access regions, the metal
//! of each signal port grown by [`ACCESS_REACH`] track steps of its layer.
//! They are widened to the reach of the via pads and across the tracks to the
//! longest jog, so they hold every node an access candidate can use. For
//! off-track vias they also cover the reachable stops on the
//! layer above, within two track steps of a via origin that fits the pin.
//! A move is built if every node it occupies is in the union of the guides on
//! its layer, or any node is in an access region of its layer, or it is a via
//! the design already draws. The router still requires a net's metal to lie
//! in that net's own guide. Stubs stop at the access reach. Each layer's
//! tracks are cut to the bounding box of those regions, keeping the next track
//! on each side (and at least two), so node and move counts follow the
//! routes and not the die. What still grows with the die is the list of
//! track positions expanded before the cut, and two far-apart regions keep
//! the nodes, but not the moves, between them.
//!
//! The moves follow the guides, but their conflict pairs outnumber them about
//! fourteen to one, so a region build lists no pair (#316). Its graph derives
//! the conflicts of a move from the drawn shapes when a route first takes it
//! ([`detailed`](super::detailed#obstacles-conflicts-and-nodes)), and memory
//! follows the routes. [`Inputs::graph_split`] breaks the size of such a build
//! down by layer and cause.
//!
//! # Obstacles
//!
//! Obstacles include macro `OBS`, macro and top-level pin shapes on routing
//! and cut layers, routing blockages, and existing regular and special wiring.
//! The latter includes end extensions, square same-layer joins at bends and
//! reversals in special paths, via pads and cuts, and `RECT` patches. Two
//! coincident path points draw their width and end extensions; the points
//! give no direction, so extensions other than half the width are blocked on
//! both axes and reported as unverified. At a
//! right-angle bend with an arm shorter than half the width, the square
//! join is a conservative envelope and is reported as unverified.
//! An unavailable array pattern still supplies the conductor transition for
//! the following wire. Orientations N and FW can place macro metal without
//! a `SIZE`. Missing dimensions needed by other orientations are reported.
//! `SLOTS` and `FILLS` blockages specify other kinds of geometry.
//!
//! Ordinary moves must clear every obstacle, including existing metal of
//! their own net. During terminal access, a via meeting only the owner's
//! conductor metal can be reserved for that net if its cuts also clear
//! existing cuts. The search checks this reservation on every traversal.
//! An already drawn on-grid via with the same geometry as a search via
//! supplies a transition to its owner. Its own shapes are exempt from the
//! transition's clearance test, while distinct cuts still require
//! clearance. The transition costs zero and is omitted from the returned
//! new moves. Via shapes still act as obstacles when a missing cut or
//! failed enclosure excludes the transition from search.
//!
//! # Access
//!
//! Each signal net includes connections in `NETS` and `SPECIALNETS` and
//! the top-level pins assigned to it by `PINS`.
//! The last explicit `USE` in DEF record order governs the entire physical
//! net. Power and ground nets supply obstacles and are excluded from
//! signal routing.
//! Each `PORT` of a macro or DEF pin is a separate terminal. The shapes
//! within one port conduct together and supply alternative attachment sites.
//! The selected attachments are [`Move::Access`] entries in the route.
//! [`Inputs::access`] resolves each to its node and drawn rectangles. These
//! moves occupy their nodes and compete with other nets' wires, vias, and
//! attachments under the same clearance rules, including on a path made
//! entirely of access wires.
//!
//! - *Via*: at each crossing within reach, consider every legal via whose
//!   connected pad meets the port. If their corners form a narrow neck, add
//!   a landing that fits one wire width on both sides and clears obstacles.
//!   Retain the pad as an attachment and make the transition available to the
//!   owning net. The search chooses and pays for any new via it traverses.
//! - *Pin*: another terminal on the same net can meet existing pin metal
//!   within the width of a wire at a crossing, even if the center misses
//!   the pin or a blockage prevents any via. A shared edge conducts and a
//!   point contact does not. At an offset pin that can fit the wire width,
//!   a landing patch bridges from the existing pin to the stop.
//! - *On track*: draw a wire from the shape's edge to the first stop with
//!   an unblocked move, keeping earlier stops where a via can be reserved.
//!   The nearest clear stop also qualifies when another terminal can attach
//!   there on the same net. Farther stops qualify where the ordinary wire
//!   from the stop before is blocked but the access wire is clear, as past
//!   the net's own metal. A stop reachable by ordinary wire can still
//!   reserve a via for the net. The distance from the edge is the wire
//!   length and cost.
//! - *Off-track via*: only where the three kinds above give a port nothing,
//!   as on a pin narrower than its track's wire. Put a via from the pin's
//!   layer to the layer above on a track of that layer, move it along the
//!   track until its lower pad lies inside one rectangle of the port, and
//!   wire it on the upper layer to a stop at most two track intervals away.
//!   The via's cut and upper pad and the wire clear the same obstacle check
//!   as every other attachment. The node is on the upper layer; the length
//!   and cost are the wire's. A via that must leave the track of the upper
//!   layer, or the outline of one port rectangle, is not tried.
//! - *Jog*: also try the nearest noncrossing track on either side within
//!   one local track interval. Beyond the outermost track, use the adjacent
//!   interval, or the stated step for a single track. Each stop on that track
//!   whose full-width jog can reach the pin is a possible attachment. A jog
//!   runs from the track to the pin edge and can meet a wire, via or another
//!   port there. Its length and cost are the distance to the edge.
//!
//! A square at the jog's stop gives a right-angle join the full wire width.
//! A partially aligned stub or jog has a widened landing on the pin side
//! of its stroke. Every new rectangle of the landing or corner must clear
//! obstacles and other nets, and its metal participates in move conflicts.
//! Each landing rectangle keeps its own width. If it raises the clearance,
//! that applies even where the landing covers existing pin metal. A
//! centerline inside a landing is checked at the wire width too.
//! Only the length of the stroke is charged. A terminal with no
//! candidate is [`Status::Inaccessible`] and its net is not routed. At most
//! [`MAX_CANDIDATES`] candidates are kept, the cheapest first; the rest are
//! counted in [`Terminal::dropped`].
//!
//! # Not enforced
//!
//! Reported as [`Status::Unsupported`], and the routing over them is not
//! verified: a component's `+ ROUTEHALO`; the `+ SPACING` or
//! `+ DESIGNRULEWIDTH` of a layer blockage, and of a pin shape; a net under a
//! `+ NONDEFAULTRULE`, which is not routed, and a wire under `TAPERRULE`; a
//! wire that runs neither horizontally nor vertically; a special wire
//! without a width; placed pin or obstruction geometry on an undeclared
//! layer; a via that is unknown, has a `PATTERN` or an array
//! beyond the bound. Omitted routing restrictions such as `MINIMUMCUT`,
//! cut-to-cut rules, and qualified spacing are reported at the granularity kept
//! by the reader. Manufacturing-grid alignment and cut `WIDTH` are also
//! reported when present. A nonpositive existing-wire width is an error.
//! Mask assignments on LEF via shapes and DEF routing blockages are
//! reported as unverified. A mask-specific
//! blockage conservatively restricts every mask on its layer.
//!
//! # Determinism and bounds
//!
//! Records follow the order of the DEF and LEF; candidates are ordered by
//! cost, then node; blocked moves by graph order. No limit depends on time
//! or on hash order. Findings are at most [`MAX_FINDINGS`], the rest counted
//! in [`Inputs::dropped_findings`]; the graph is bounded by the kernel, whose
//! refusals come back as [`Error::Kernel`]. When the graph has no tracks or
//! stops, [`Error::IncompleteGrid`] preserves any findings. At most
//! [`detailed::MAX_NODES`] raw track positions can be expanded across all layers. Coordinate ranges
//! and track/stop products are checked before allocation. The geometry build
//! admits up to 2¹⁶ rectangles across all stored via definitions,
//! 2²⁰ placed obstacle rectangles, 2²³ graph wire/via rectangles,
//! 2²³ candidate access rectangles, 2²⁵ spatial index entries per index, and
//! 2²⁵ shape comparisons each for same-net cut exclusions, endpoint contacts
//! and, in each routing iteration, potential same-net spacing gaps.
//!
//! Conflicts are bounded by what holds them. The whole-die build lists every
//! pair: at most [`detailed::MAX_CONFLICTS`] per build, found with 2²⁶ index
//! probes, where a probe is one index entry of a later move met by a shape's
//! clearance box. A move's own entries and those of earlier moves are skipped,
//! so only the earlier move of a pair queries the later one; a shape indexed
//! in several of the queried cells costs a probe for each. A build limited to
//! regions lists none. Its graph derives a move's conflicts when a route first
//! takes the move, and the kernel bounds what one run holds:
//! [`detailed::MAX_HELD_CONFLICTS`] entries and
//! [`detailed::MAX_HELD_CONFLICT_PROBES`] comparisons, there counting every
//! index entry of another move.
//! Polygon decomposition has a cumulative budget of 4,000,000 slab-edge
//! visits. Cut grouping, pad connectivity and enclosure checks share a
//! 4,000,000-comparison budget. Exceeding a budget returns [`Error::WorkLimit`].

pub(super) mod notch;

use super::detailed::{
    self, wire_rect, AccessId, Candidate, ConflictSource, DetailedError, Direction, Graph, Landing,
    Layer, Move, Neighbours, Net, Node, Options, Routing, Via, MAX_CANDIDATES, MAX_FACTOR,
};
use super::{gap, rect_width};
use crate::check::wiring::effective_width;
use crate::def::{
    self, Axis, Blockage, BlockagePurpose, Component, Design, Net as DefNet, PhysicalNet, PinName,
    PinRule, PinShape, Position, RoutePoint, RouteSegment, Taper, ViaDefinition, ViaGeometry,
    ViaReference,
};
use crate::geometry::on_component;
use crate::lef::{
    self, AxisValues, LayerGeometry, LayerKind, OmissionContext, Shape, Side, Technology,
};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::ops::Range;
use std::sync::Arc;

/// The most findings in [`Inputs::findings`].
pub const MAX_FINDINGS: usize = 100;
/// The cost of a wire per database unit, on every layer.
const WIRE_COST: u32 = 1;
/// The most cuts a generated via is drawn with.
const MAX_CUTS: i64 = 4096;
/// Bound retained via geometry, including definitions usable only as obstacles.
const MAX_VIA_DEFINITION_SHAPES: usize = 1 << 16;
/// Bound the rectangles expanded from all placed obstacles.
const MAX_OBSTACLE_SHAPES: usize = 1 << 20;
/// Bound expansion of via arrays across all graph positions.
const MAX_MOVE_SHAPES: usize = 4 * detailed::MAX_MOVES;
/// Maximum total postings in a spatial index.
const MAX_BIN_ENTRIES: usize = 4 * MAX_MOVE_SHAPES;
/// Maximum broad-phase shape comparisons in one build of same-net cut
/// exclusions, endpoint contacts or same-net spacing gaps.
pub(super) const MAX_SHAPE_PROBES: usize = 8 * detailed::MAX_CONFLICTS;
/// Maximum index entries of later moves visited in one conflict build. A
/// 50-cell block on sky130 visits 47 million to find 3.6 million pairs (#255).
const MAX_CONFLICT_PROBES: usize = 16 * detailed::MAX_CONFLICTS;

/// `[x0, y0, x1, y1]` in twice the DEF database units, edges included.
type Rect = [i128; 4];
/// The reach of a pin access region beyond the pin, in track steps of the
/// pin's layer.
pub const ACCESS_REACH: u32 = 16;

/// The size of a built graph: what the kernel limits count.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GraphCounts {
    /// Track-by-stop positions of the built window, against
    /// [`detailed::MAX_NODES`].
    pub nodes: usize,
    /// Built wire, via and access moves, against [`detailed::MAX_MOVES`].
    pub moves: usize,
    /// The rectangles those moves draw.
    pub shapes: usize,
    /// Different-net conflict pairs of built moves. With
    /// [`Self::same_net_conflicts`] against [`detailed::MAX_CONFLICTS`].
    /// `None` for a build limited to regions, which lists no pair
    /// ([`Inputs::conflict_totals`] counts them).
    pub conflicts: Option<usize>,
    /// Same-net conflict pairs of built moves, `None` likewise.
    pub same_net_conflicts: Option<usize>,
}
/// Total slab-edge visits allowed when slicing rectilinear polygons in one derivation.
const MAX_POLYGON_WORK: usize = 4_000_000;
/// Total rectangle comparisons in via pad connectivity and enclosure checks.
const MAX_PAD_COMPARISONS: usize = 4_000_000;
/// The layer and rectangles occupied by one move.
type MoveShapes = Vec<LayerRect>;

/// What a finding says about the routing over what it names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// A construct outside the supported subset: the routing over it is
    /// not verified.
    Unsupported,
    /// A rule a check needs is not modelled: the check was not done.
    Unverified,
    /// A via definition fails a modelled rule and is left out of the graph.
    Illegal,
    /// A terminal no legal access reaches; its net is not routed.
    Inaccessible,
}

impl Status {
    /// The lowercase name of the status.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unsupported => "unsupported",
            Self::Unverified => "unverified",
            Self::Illegal => "illegal",
            Self::Inaccessible => "inaccessible",
        }
    }
}

/// Something the slice cannot enforce or a terminal it cannot reach.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub status: Status,
    /// A stable code for the kind of finding.
    pub code: &'static str,
    /// What it names: a layer, a via, a component, a net or a terminal.
    pub subject: String,
    pub message: String,
}

/// Why a design yields no inputs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The LEF and the DEF state different database units per micron.
    Units {
        /// The LEF's units per micron.
        lef: i64,
        /// The DEF's units per micron, `None` when it states none.
        def: Option<i64>,
    },
    /// A track or layer parameter is invalid, or the design supplies no grid.
    Grid {
        /// The layer.
        layer: String,
        /// What is wrong.
        reason: &'static str,
    },
    /// A placed wire has a nonpositive resolved width.
    WireWidth {
        net: String,
        layer: String,
        width: i64,
    },
    /// The graph has no layers, tracks or stops. Includes the bounded findings
    /// from derivation, such as the missing rules that excluded a layer.
    IncompleteGrid {
        cause: DetailedError,
        findings: Vec<Finding>,
        dropped_findings: usize,
    },
    /// The derived graph or nets break a bound of the kernel.
    Kernel(DetailedError),
    /// Expanding or comparing physical shapes exhausted a derivation budget.
    WorkLimit(&'static str),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Units { lef, def } => write!(
                f,
                "the LEF states {lef} database units per micron and the DEF {}",
                def.map_or("none".to_owned(), |def| def.to_string())
            ),
            Self::Grid { layer, reason } => {
                write!(f, "the track grid of layer {layer}: {reason}")
            }
            Self::WireWidth { net, layer, width } => {
                write!(
                    f,
                    "wire of net {net} on {layer} has nonpositive width {width}"
                )
            }
            Self::IncompleteGrid {
                cause,
                findings,
                dropped_findings,
            } => {
                cause.fmt(f)?;
                for finding in findings {
                    write!(f, ". {}", finding.message)?;
                }
                if *dropped_findings > 0 {
                    write!(f, ". {dropped_findings} more findings omitted")?;
                }
                Ok(())
            }
            Self::Kernel(error) => error.fmt(f),
            Self::WorkLimit(work) => {
                write!(f, "physical routing input exceeds the limit for {work}")
            }
        }
    }
}

impl std::error::Error for Error {}

/// Where an obstacle's metal comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// A macro `OBS` of a placed component.
    Observation,
    /// A routing `BLOCKAGES` shape.
    Blockage,
    /// A component or top-level pin.
    Pin,
    /// The wiring of a net.
    Wiring,
}

/// A shape the graph keeps its moves away from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Obstacle {
    /// The LEF layer.
    pub layer: String,
    /// The shape, in twice the DEF database units.
    pub rect: [i128; 4],
    /// Width used for spacing rules, in doubled DBU. A short wire or one
    /// slab of a polygon can be smaller than the feature that drew it.
    pub rule_width: i128,
    pub source: Source,
    /// The net the metal belongs to, whose own access wires it does not
    /// stop; `None` for metal that stops every net.
    pub net: Option<String>,
}

/// How a candidate reaches its terminal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum AccessKind {
    /// A via from the terminal's own metal, which the builder opens for
    /// the net at that node alone.
    Via,
    /// Along a track that crosses the terminal's metal, from beyond it.
    Track,
    /// Across the direction, from a track beside the metal.
    Jog,
    /// Existing pin metal at the crossing, with landing fill if needed.
    /// Adds no wire length.
    Pin,
    /// A via off the track of the terminal's metal, with its pad on that
    /// layer inside the pin, and a wire on the layer above from the via to
    /// the node. Generated only for a terminal shape set that no other kind
    /// reaches.
    Offset {
        /// The definition, an index into [`Inputs::vias`].
        via: usize,
        /// The via's origin in DEF database units.
        x: i64,
        /// The via's origin in DEF database units.
        y: i64,
    },
}

/// A node at which a terminal is reached and the physical shape of its attachment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Access {
    pub node: Node,
    /// Physical access cost in DBU, equal to the added wire length (zero for pad or pin contact).
    pub cost: u64,
    pub kind: AccessKind,
    /// Draw every rectangle on the node's layer, in twice the DEF database
    /// units. Strokes come first, followed by any corner or landing fill.
    /// A via landing can require several connected pad rectangles. An
    /// [`AccessKind::Offset`] holds its wire and then its via's pads on the
    /// node's layer; the via's other shapes are those of its definition.
    pub shapes: Vec<[i128; 4]>,
}

impl Access {
    /// Coordinate that changes along a track stub or a perpendicular jog.
    pub(super) fn stub_axis(&self, direction: Direction) -> Option<usize> {
        match (self.kind, direction) {
            (AccessKind::Track, Direction::Horizontal) | (AccessKind::Jog, Direction::Vertical) => {
                Some(0)
            }
            (AccessKind::Track, Direction::Vertical) | (AccessKind::Jog, Direction::Horizontal) => {
                Some(1)
            }
            _ => None,
        }
    }

    /// Points from a pad's crossing to a pin for readers that follow DEF
    /// centerlines. Every stroke must fit in the selected metal.
    fn pad_path(&self, grid: &Grid, port: &[Shape2<'_>]) -> Option<Vec<[i64; 2]>> {
        if !matches!(self.kind, AccessKind::Pin | AccessKind::Via) {
            return None;
        }
        let center = [2 * i128::from(self.node.x), 2 * i128::from(self.node.y)];
        let half = i128::from(grid.width);
        let pins = port
            .iter()
            .filter(|shape| shape.geometry.layer == grid.tech)
            .map(|shape| &shape.geometry.rect);
        if pins
            .clone()
            .any(|pin| contains_point(pin, (center[0], center[1])))
        {
            return None;
        }
        for pin in pins.clone() {
            // Project the crossing to the nearest point on this pin. A straight
            // centerline reaches it if the crossing is aligned on either axis.
            let end = [
                center[0].clamp(pin[0], pin[2]),
                center[1].clamp(pin[1], pin[3]),
            ];
            if end.iter().any(|v| v % 2 != 0) {
                continue;
            }
            let Some(cross) = (0..2).find(|&axis| end[axis] == center[axis]) else {
                continue;
            };
            let mut path = rect((center[0], center[1]), (end[0], end[1]));
            path[cross] -= half;
            path[cross + 2] += half;
            if self.shapes.iter().any(|pad| {
                contains_point(pad, (path[0], path[1])) && contains_point(pad, (path[2], path[3]))
            }) {
                return Some(vec![[
                    i64::try_from(end[0] / 2).ok()?,
                    i64::try_from(end[1] / 2).ok()?,
                ]]);
            }
        }
        for pin in pins {
            for pad in &self.shapes {
                if let Some(points) = bent_pad_path(pin, pad, center, half) {
                    return Some(points);
                }
            }
        }
        None
    }

    /// What DEF draws on the node layer. Pin and via landings are separate
    /// RECTs. A via reference draws its compound pad at the whole pad width.
    /// A centerline inside a landing still contributes the wire width.
    fn layer_rects<'a>(
        &'a self,
        layer: usize,
        wire_width: i64,
        path: &'a [[i64; 2]],
    ) -> impl Iterator<Item = LayerRect> + 'a {
        let half = i128::from(wire_width);
        let (first, rest) = match self.kind {
            AccessKind::Pin | AccessKind::Via => (0, 0),
            AccessKind::Track | AccessKind::Jog => (2 * half, 0),
            AccessKind::Offset { .. } => (
                2 * half,
                pad_width(self.shapes.get(1..).unwrap_or_default()),
            ),
        };
        let shapes = self.shapes.iter().enumerate().map(move |(i, &r)| {
            LayerRect::new(layer, r).with_width(if i == 0 { first } else { rest })
        });
        let mut from = doubled((self.node.x, self.node.y));
        let strokes = path.iter().map(move |&[x, y]| {
            let to = doubled((x, y));
            let mut stroke = rect(from, to);
            let cross = usize::from(from.1 == to.1);
            stroke[cross] -= half;
            stroke[cross + 2] += half;
            from = to;
            LayerRect::new(layer, stroke).with_width(2 * half)
        });
        shapes.chain(strokes)
    }
}

/// One terminal of a routed net and its candidates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Terminal {
    /// `component/pin` or `PIN name`, with a 1-based port number for multi-port pins.
    pub label: String,
    /// The candidates, the cheapest first; at most [`MAX_CANDIDATES`].
    pub access: Vec<Access>,
    /// The candidates beyond [`MAX_CANDIDATES`].
    pub dropped: usize,
}

/// A net to route, with its terminals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetInput {
    pub name: String,
    pub terminals: Vec<Terminal>,
}

impl NetInput {
    /// The kernel's record of the net for [`Inputs::graph`], without a guide.
    /// The graph charges each physical access move its length.
    pub fn net(&self) -> Net {
        Net::new(
            self.terminals
                .iter()
                .map(|terminal| {
                    terminal
                        .access
                        .iter()
                        .map(|access| Candidate {
                            node: access.node,
                            cost: 0,
                        })
                        .collect()
                })
                .collect(),
        )
    }
}

/// Required signal nets left out by the terminal builder, and the physical
/// terminals that kept them from routing. Keep these samples independently
/// of the general findings, which can fill up before pin access is derived.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(super) struct Omissions {
    pub nets: Vec<String>,
    pub terminals: Vec<String>,
    pub dropped: usize,
}

impl Omissions {
    fn record(&mut self, net: &str, missing: impl Iterator<Item = String>) {
        if self.nets.len() < MAX_FINDINGS {
            self.nets.push(net.to_owned());
        } else {
            self.dropped += 1;
        }
        for label in missing {
            if self.terminals.len() < MAX_FINDINGS {
                self.terminals.push(format!("net {net}: {label}"));
            } else {
                self.dropped += 1;
            }
        }
    }
}

/// Why a build limited to regions holds a move.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Cause {
    /// Every node of the move is in the guide area.
    Guide,
    /// Every node is in a region, but not every one in the guide area: the
    /// move needs a layer opened beside a net's own.
    ExtraLayer,
    /// Not held by the regions: some node is in a pin access region, or the
    /// move is a terminal's attachment.
    PinAccess,
    /// None of these: a via the design already draws.
    DrawnVia,
}

/// The part of a built graph on one layer and held for one cause.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Split {
    /// Graph layer: of a wire or attachment, and of the bottom of a via.
    pub layer: usize,
    /// Why the moves are held. A move has one cause, the first of
    /// [`Cause`]'s order that applies.
    pub cause: Cause,
    /// Nodes of the built window on the layer, by the same order of cause;
    /// the nodes in no region are under [`Cause::DrawnVia`].
    pub nodes: usize,
    pub moves: usize,
    /// The moves of [`Cause::Guide`] or [`Cause::ExtraLayer`] that also have
    /// a node in a pin access region: the overlap.
    pub also_pin_access: usize,
    pub shapes: usize,
    /// Different-net pairs. A pair is counted once, with whichever of its two
    /// moves has the later cause, the lower in graph order on a tie.
    pub conflicts: usize,
    /// Same-net pairs, counted likewise.
    pub same_net_conflicts: usize,
}

/// The kernel's inputs derived from a design.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inputs {
    pub layers: Vec<Layer>,
    pub vias: Vec<Via>,
    contacts: ContactGeometry,
    /// The centerlines of pin and via attachments that need them.
    pad_paths: BTreeMap<AccessId, Vec<[i64; 2]>>,
    /// LEF layer names and width-dependent clearance, in graph order.
    routing_spacing: Vec<(String, RoutingSpacing)>,
    /// The moves no net may use, in graph order.
    pub blocked: Vec<Move>,
    /// What the moves draw and the rules between them.
    drawing: Drawing,
    /// The pairs of moves too close for two nets, in graph order. Empty for a
    /// build limited to regions, whose graph derives the pairs of a move when
    /// asked ([`Graph::conflicts_of`]).
    pub conflicts: Vec<[Move; 2]>,
    /// The pairs of moves whose cuts are too close for one net, in graph order;
    /// empty likewise.
    pub same_net_conflicts: Vec<[Move; 2]>,
    /// Otherwise clear vias excluded for the owners of nearby existing cuts.
    excluded: Vec<(Move, usize)>,
    /// Vias overlapping existing metal, usable only by the given net index.
    pub reserved: Vec<(Move, usize)>,
    /// Already drawn transitions, used by the search and omitted from its output.
    reused_vias: Vec<Move>,
    /// The moves of the graph when the build was limited to regions.
    built: Option<Built>,
    /// The size of the built graph.
    pub counts: GraphCounts,
    /// Every obstacle, in the order the design declares them.
    pub obstacles: Vec<Obstacle>,
    /// The nets to route, in first-declaration order across `NETS` then
    /// `SPECIALNETS`, then nets named only in `PINS`. A net with a finding
    /// that keeps it from routing is left out.
    pub nets: Vec<NetInput>,
    pub(super) omitted: Omissions,
    /// `(graph layer, position)` of the track that would cross each terminal
    /// reached only by an off-track via, two layers above its pin. The
    /// guided flow's second attempt adds them
    /// ([pin tracks](super::flow#second-attempt)).
    pub(super) pin_tracks: Vec<(usize, i64)>,
    /// Rejected via definitions, including those beyond the finding sample.
    pub(super) illegal_vias: BTreeMap<String, &'static str>,
    /// Unsupported or unverified checks before truncation.
    pub(super) unverified: usize,
    /// At most [`MAX_FINDINGS`], in declaration order.
    pub findings: Vec<Finding>,
    pub dropped_findings: usize,
}

impl Inputs {
    /// The shape selected by a [`Move::Access`] in a routing of these inputs.
    pub fn access(&self, id: AccessId) -> Option<&Access> {
        self.nets
            .get(id.net)?
            .terminals
            .get(id.terminal)?
            .access
            .get(id.candidate)
    }

    /// The flush centerline checked with the landing, excluding the node itself.
    pub(super) fn pad_path(&self, id: AccessId) -> &[[i64; 2]] {
        self.pad_paths.get(&id).map_or(&[], Vec::as_slice)
    }

    /// The kernel graph. Net, terminal and candidate indices refer to
    /// [`Self::nets`] in their original order. [`Self::route`] also checks
    /// the resulting metal for potential same-net routing spacing gaps.
    ///
    /// Inputs whose moves were built in regions alone, as the guided flow's
    /// are, give [`DetailedError::StaleGraph`] once the tracks, stops or
    /// direction of [`Self::layers`], or the name or layers of [`Self::vias`],
    /// no longer are the ones derived.
    pub fn graph(&self) -> Result<Graph, DetailedError> {
        if let Some(built) = &self.built {
            if !built.matches(&self.layers, &self.vias) {
                return Err(DetailedError::StaleGraph);
            }
        }
        let mut graph = Graph::with_access(
            &self.layers,
            &self.vias,
            &self.blocked,
            &self.conflicts,
            landings(&self.nets, &self.layers, &self.contacts.via_pads)?,
            &self.reserved,
            &|m| self.built.as_ref().is_none_or(|built| built.holds(m)),
        )?;
        graph.wire_widths.clone_from(&self.contacts.widths);
        graph.via_pads.clone_from(&self.contacts.via_pads);
        graph.set_same_net_conflicts(&self.same_net_conflicts)?;
        graph.exclude_moves(&self.excluded)?;
        graph.reuse_vias(&self.reused_vias)?;
        self.contacts.install(&mut graph, &self.nets)?;
        if self.built.is_some() {
            let nearby = self.nearby(&graph)?;
            graph.derive_conflicts(Arc::new(nearby));
        }
        Ok(graph)
    }

    /// The shapes of every move of `graph`, indexed for conflict derivation.
    fn nearby(&self, graph: &Graph) -> Result<Nearby, DetailedError> {
        let mut shapes = Vec::new();
        let mut at = vec![0];
        let mut owner = Vec::new();
        for m in 0..graph.move_count() {
            let id = graph.get(m).expect("a move of the graph");
            match id {
                Move::Access(id) => {
                    let access = self
                        .access(id)
                        .ok_or(DetailedError::NoSuchMove(Move::Access(id)))?;
                    shapes.extend(self.drawing.access(access, self.pad_path(id)));
                }
                _ => shapes.extend(self.drawing.drawn(id)),
            }
            if shapes.len() > MAX_MOVE_SHAPES {
                return Err(DetailedError::TooManyConflictProbes);
            }
            owner.resize(shapes.len(), u32::try_from(m).expect("within MAX_MOVES"));
            at.push(shapes.len());
        }
        // The shape and index budgets were met when these inputs were derived.
        let bins = Bins::new(shapes.iter().map(LayerRect::extent), &self.drawing.least)
            .map_err(|_| DetailedError::TooManyConflictProbes)?;
        Ok(Nearby {
            info: self.drawing.info.clone(),
            shapes,
            at,
            owner,
            bins,
        })
    }

    /// Count the conflict pairs of the graph, different-net then same-net,
    /// without holding them. It visits every move, so it costs what listing
    /// the pairs would in time, and not in memory.
    pub fn conflict_totals(&self) -> Result<(usize, usize), DetailedError> {
        let mut totals = (0, 0);
        self.for_each_conflict(|_, _, same| {
            if same {
                totals.1 += 1;
            } else {
                totals.0 += 1;
            }
        })?;
        Ok(totals)
    }

    /// Split the size of a build limited to regions by layer and cause, in
    /// that order, with a row for every layer and cause. `guide_area` is the
    /// regions without the layers opened beside a net's own, in DBU, as
    /// [`super::flow::Prepared::guide_area`] gives them. `None` for a
    /// whole-die build.
    pub fn graph_split(
        &self,
        guide_area: &[(usize, detailed::Rect)],
    ) -> Result<Option<Vec<Split>>, DetailedError> {
        let Some(built) = &self.built else {
            return Ok(None);
        };
        let graph = self.graph()?;
        let mut guide = Built::new(&built.layers, &built.vias);
        for &(layer, r) in guide_area {
            guide.mark(layer, doubled_rect(r), false);
        }
        const CAUSES: [Cause; 4] = [
            Cause::Guide,
            Cause::ExtraLayer,
            Cause::PinAccess,
            Cause::DrawnVia,
        ];
        let mut rows: Vec<Split> = (0..self.layers.len())
            .flat_map(|layer| {
                CAUSES.map(|cause| Split {
                    layer,
                    cause,
                    nodes: 0,
                    moves: 0,
                    also_pin_access: 0,
                    shapes: 0,
                    conflicts: 0,
                    same_net_conflicts: 0,
                })
            })
            .collect();
        let at = |layer: usize, cause: Cause| layer * CAUSES.len() + cause as usize;
        for node in 0..graph.node_count() {
            let layer = graph.place(node).expect("a node of the graph").layer;
            let cause = if guide.region[node] {
                Cause::Guide
            } else if built.region[node] {
                Cause::ExtraLayer
            } else if built.access[node] {
                Cause::PinAccess
            } else {
                Cause::DrawnVia
            };
            rows[at(layer, cause)].nodes += 1;
        }
        let mut row_of = Vec::with_capacity(graph.move_count());
        for m in 0..graph.move_count() {
            let nodes = graph.nodes_of(m);
            let near = nodes.iter().any(|&n| built.access[n]);
            let cause = if matches!(graph.get(m), Some(Move::Access(_))) {
                Cause::PinAccess
            } else if nodes.iter().all(|&n| guide.region[n]) {
                Cause::Guide
            } else if nodes.iter().all(|&n| built.region[n]) {
                Cause::ExtraLayer
            } else if near {
                Cause::PinAccess
            } else {
                Cause::DrawnVia
            };
            let layer = graph.place(nodes[0]).expect("a node of the graph").layer;
            let row = at(layer, cause);
            rows[row].moves += 1;
            rows[row].also_pin_access += usize::from(near && cause < Cause::PinAccess);
            row_of.push(row);
        }
        let nearby = self.nearby(&graph)?;
        for (m, &row) in row_of.iter().enumerate() {
            rows[row].shapes += nearby.at[m + 1] - nearby.at[m];
        }
        self.for_each_conflict(|a, b, same| {
            let cause = |m: usize| rows[row_of[m]].cause;
            let row = row_of[if cause(b) > cause(a) { b } else { a }];
            if same {
                rows[row].same_net_conflicts += 1;
            } else {
                rows[row].conflicts += 1;
            }
        })?;
        Ok(Some(rows))
    }

    /// Visit every conflict pair `(lower, higher, same_net)` of the graph once,
    /// without holding the pairs.
    fn for_each_conflict(
        &self,
        mut visit: impl FnMut(usize, usize, bool),
    ) -> Result<(), DetailedError> {
        let graph = self.graph()?;
        if self.built.is_none() {
            for m in 0..graph.move_count() {
                for (list, same) in [
                    (graph.conflicts_of(m), false),
                    (graph.same_net_conflicts_of(m), true),
                ] {
                    for &other in list.iter().filter(|&&other| other > m) {
                        visit(m, other, same);
                    }
                }
            }
            return Ok(());
        }
        let nearby = self.nearby(&graph)?;
        for m in 0..graph.move_count() {
            let found = nearby.neighbours(&graph, m);
            for (list, same) in [(found.different, false), (found.same, true)] {
                for other in list.into_iter().filter(|&other| other > m) {
                    visit(m, other, same);
                }
            }
        }
        Ok(())
    }

    /// Route every net. A potential same-net conductor gap in the selected
    /// geometry, including where it meets existing metal, is negotiated away
    /// or fails the run.
    pub fn route(&self, options: &Options) -> Result<Routing, DetailedError> {
        let nets: Vec<_> = self.nets.iter().map(NetInput::net).collect();
        self.route_nets(&nets, options)
    }

    pub(super) fn check_guide_count(&self, guides: usize) -> Result<(), DetailedError> {
        if guides != self.nets.len() {
            return Err(DetailedError::GuideCount {
                nets: self.nets.len(),
                guides,
            });
        }
        Ok(())
    }

    /// Route inside the supplied `(graph layer, rectangle)` pairs. Every net
    /// requires one nonempty list in input order. Use [`Self::route`] for an
    /// unguided run.
    pub fn route_guided(
        &self,
        guides: &[Vec<(usize, detailed::Rect)>],
        options: &Options,
    ) -> Result<Routing, DetailedError> {
        self.check_guide_count(guides.len())?;
        let mut nets = Vec::with_capacity(self.nets.len());
        for (index, (input, guide)) in self.nets.iter().zip(guides).enumerate() {
            if guide.is_empty() {
                return Err(DetailedError::EmptyGuide { net: index });
            }
            let mut net = input.net();
            net.layer_guide.clone_from(guide);
            nets.push(net);
        }
        self.route_nets(&nets, options)
    }

    fn route_nets(&self, nets: &[Net], options: &Options) -> Result<Routing, DetailedError> {
        let graph = self.graph()?;
        let mut obstacles = Vec::new();
        let mut fixed = HashMap::<&str, FixedMetal>::new();
        for (obstacle, shape) in self.obstacle_metal() {
            let owner = obstacle.net.as_deref();
            obstacles.push((owner, shape));
            if let Some(net) = owner {
                let metal = fixed.entry(net).or_default();
                if obstacle.source == Source::Pin {
                    metal.pins.push(shape);
                } else {
                    metal.wiring.push(shape);
                }
            }
        }
        let guides: Vec<_> = nets
            .iter()
            .map(|net| guide_planes(net, self.layers.len(), options.expansion))
            .collect();
        let mut routing = detailed::route_checked(&graph, nets, options, &mut |routes| {
            self.check_routes(&graph, routes, &fixed, &obstacles, &guides)
        })?;
        for route in &routing.routes {
            routing.vias += self.offset_vias(route).len() as u64;
        }
        Ok(routing)
    }

    /// Existing obstacles on routing layers, with their graph-layer indices.
    fn obstacle_metal(&self) -> impl Iterator<Item = (&Obstacle, LayerRect)> {
        let layers: HashMap<_, _> = self
            .routing_spacing
            .iter()
            .enumerate()
            .map(|(i, (name, _))| (name.as_str(), i))
            .collect();
        self.obstacles.iter().filter_map(move |obstacle| {
            let &layer = layers.get(obstacle.layer.as_str())?;
            Some((
                obstacle,
                LayerRect::new(layer, obstacle.rect).with_width(obstacle.rule_width),
            ))
        })
    }

    /// Append the routing metal the move `m` draws.
    fn move_metal(&self, m: Move, metal: &mut MoveShapes) -> Result<(), DetailedError> {
        match m {
            Move::Wire { from, to } => {
                let layer = from.layer;
                let shape = wire_rect(
                    from,
                    to,
                    self.layers[layer].direction,
                    self.contacts.widths[layer],
                );
                metal.push(
                    LayerRect::new(layer, shape)
                        .with_width(2 * i128::from(self.contacts.widths[layer])),
                );
            }
            Move::Via { via, x, y } => {
                metal.extend(self.pad_metal(via, 0, (x, y)));
                metal.extend(self.pad_metal(via, 1, (x, y)));
            }
            Move::Access(id) => {
                let access = self.access(id).ok_or(DetailedError::NoSuchMove(m))?;
                let layer = access.node.layer;
                metal.extend(access.layer_rects(
                    layer,
                    self.contacts.widths[layer],
                    self.pad_path(id),
                ));
                // The via reference also draws its pad on the pin's layer,
                // whose width can trigger a rule that the pin's does not.
                if let AccessKind::Offset { via, x, y } = access.kind {
                    metal.extend(self.pad_metal(via, 0, (x, y)));
                }
            }
        }
        Ok(())
    }

    /// The pads of via definition `via` placed at `at`, on its bottom layer
    /// (`side` 0) or its top one (1), each with the width of the whole pad.
    fn pad_metal(
        &self,
        via: usize,
        side: usize,
        at: (i64, i64),
    ) -> impl Iterator<Item = LayerRect> + '_ {
        let layer = [self.vias[via].bottom, self.vias[via].top][side];
        let pads = &self.contacts.via_pads[via][side];
        let width = pad_width(pads);
        let (x, y) = doubled(at);
        pads.iter().map(move |&[x0, y0, x1, y1]| {
            LayerRect::new(layer, [x + x0, y + y0, x + x1, y + y1]).with_width(width)
        })
    }

    /// Find the gaps in this iteration's selected geometry, then check the
    /// proposed fills together against all the metal that would be drawn.
    fn check_routes(
        &self,
        graph: &Graph,
        routes: &[Vec<usize>],
        fixed: &HashMap<&str, FixedMetal>,
        obstacles: &[(Option<&str>, LayerRect)],
        guides: &[Vec<Vec<Rect>>],
    ) -> Result<detailed::SpacingCheck, DetailedError> {
        let mut result = detailed::SpacingCheck::default();
        let mut candidates = BTreeMap::<detailed::NotchFill, Vec<detailed::Gap>>::new();
        let mut selected = Vec::new();
        let mut probes = MAX_SHAPE_PROBES;
        for (net, route) in routes
            .iter()
            .enumerate()
            .filter(|(_, route)| !route.is_empty())
        {
            let name = self.nets[net].name.as_str();
            let mut metal = MoveShapes::new();
            let mut first_pin = 0;
            if let Some(fixed) = fixed.get(name) {
                metal.extend_from_slice(&fixed.wiring);
                first_pin = metal.len();
                metal.extend_from_slice(&fixed.pins);
            }
            let old = metal.len();
            let mut owners = Vec::new();
            for &index in route {
                let m = graph.get(index).expect("a move of the graph");
                // A reused via is in the fixed metal already.
                if !matches!(m, Move::Via { .. } if graph.cost(index) == 0) {
                    self.move_metal(m, &mut metal)?;
                }
                owners.resize(metal.len() - old, index);
            }
            for (i, j, fill) in same_net_gaps(
                &metal,
                first_pin..old,
                &self.routing_spacing,
                &self.contacts.widths,
                &guides[net],
                &mut probes,
            )? {
                let layer = metal[i].layer;
                let a = owners[i - old];
                let b = j.checked_sub(old).map_or(a, |j| owners[j]);
                let gap = (net, layer, a.min(b), a.max(b));
                if let Some(rect) = fill {
                    candidates
                        .entry(detailed::NotchFill { net, layer, rect })
                        .or_default()
                        .push(gap);
                } else {
                    result.gaps.insert(gap);
                }
            }
            selected.extend(metal.into_iter().skip(old).map(|shape| (Some(name), shape)));
        }
        if !candidates.is_empty() {
            notch::check(
                self,
                obstacles,
                &selected,
                candidates,
                &mut result,
                &mut probes,
            )?;
        }
        Ok(result)
    }

    /// The off-track vias drawn for the moves of one net, as `(node layer, x,
    /// y, via)`. Attachments sharing a via count it once, as it is written.
    pub(super) fn offset_vias(&self, route: &[Move]) -> BTreeSet<(usize, i64, i64, usize)> {
        route
            .iter()
            .filter_map(|&m| {
                let Move::Access(id) = m else {
                    return None;
                };
                let access = self.access(id)?;
                match access.kind {
                    AccessKind::Offset { via, x, y } => Some((access.node.layer, x, y, via)),
                    _ => None,
                }
            })
            .collect()
    }

    /// The LEF name of routing layer `layer` of the graph.
    pub fn layer_name(&self, layer: usize) -> &str {
        self.routing_spacing[layer].0.as_str()
    }
}

/// What the moves of a graph draw, and the clearance rules between shapes.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Drawing {
    info: Vec<Info>,
    /// The LEF layer, direction and width of each graph layer.
    layers: Vec<(usize, Direction, i64)>,
    /// The shapes of each via definition about its origin.
    vias: Vec<Vec<LayerRect>>,
    /// The least bin size of each LEF layer.
    least: Vec<i128>,
}

impl Drawing {
    /// The shapes of a wire or via move; an access is drawn by
    /// [`Self::access`].
    fn drawn(&self, m: Move) -> MoveShapes {
        match m {
            Move::Access(_) => Vec::new(),
            Move::Wire { from, to } => {
                let (layer, direction, width) = self.layers[from.layer];
                let r = wire_rect(from, to, direction, width);
                vec![LayerRect::new(layer, r).with_width(2 * i128::from(width))]
            }
            Move::Via { via, x, y } => {
                let (x, y) = doubled((x, y));
                self.vias[via]
                    .iter()
                    .map(|s| s.placed(|(px, py)| (px + x, py + y)))
                    .collect()
            }
        }
    }

    fn access(&self, access: &Access, path: &[[i64; 2]]) -> MoveShapes {
        let (layer, _, width) = self.layers[access.node.layer];
        let mut shapes: MoveShapes = access.layer_rects(layer, width, path).collect();
        if let AccessKind::Offset { via, x, y } = access.kind {
            // The pads on the node's layer are among `access.shapes`.
            let (x, y) = doubled((x, y));
            shapes.extend(
                self.vias[via]
                    .iter()
                    .filter(|s| s.layer != layer)
                    .map(|s| s.placed(|(px, py)| (px + x, py + y))),
            );
        }
        shapes
    }
}

/// The shapes of a graph's moves, from which its conflicts are derived.
#[derive(Debug)]
struct Nearby {
    info: Vec<Info>,
    /// The shapes in move order: move `m` draws `shapes[at[m]..at[m + 1]]`.
    shapes: Vec<LayerRect>,
    at: Vec<usize>,
    /// The move of each shape.
    owner: Vec<u32>,
    bins: Bins,
}

impl ConflictSource for Nearby {
    fn neighbours(&self, graph: &Graph, m: usize) -> Neighbours {
        let (mut different, mut same) = (BTreeSet::new(), BTreeSet::new());
        let mut probes = 0;
        for shape in &self.shapes[self.at[m]..self.at[m + 1]] {
            let rule = &self.info[shape.layer];
            for i in self.bins.near(shape, rule.search_radius()) {
                let other = self.owner[i] as usize;
                if other == m {
                    continue;
                }
                probes += 1;
                let candidate = &self.shapes[i];
                if !different.contains(&other)
                    && rule.rule_broken(shape, candidate, false)
                    && !graph
                        .nodes_of(m)
                        .iter()
                        .any(|n| graph.nodes_of(other).contains(n))
                {
                    different.insert(other);
                }
                if !same.contains(&other) && rule.rule_broken(shape, candidate, true) {
                    same.insert(other);
                }
            }
        }
        Neighbours {
            different: different.into_iter().collect(),
            same: same.into_iter().collect(),
            probes,
        }
    }
}

#[derive(Default)]
struct FixedMetal {
    wiring: MoveShapes,
    pins: MoveShapes,
}

/// The kernel accepts a physical access as long as the span of its coordinate grid.
fn access_length(doubled: u128, layer: usize) -> Result<u64, DetailedError> {
    u64::try_from(doubled / 2)
        .ok()
        .filter(|&n| n <= 2 * detailed::MAX_COORDINATE as u64)
        .ok_or(DetailedError::CoordinateOutOfRange { layer })
}

/// Access moves follow the wire and via moves, in input order.
fn landings(
    nets: &[NetInput],
    layers: &[Layer],
    via_pads: &[[Vec<Rect>; 2]],
) -> Result<Vec<Landing>, DetailedError> {
    let mut out = Vec::new();
    for (net, input) in nets.iter().enumerate() {
        for (terminal, port) in input.terminals.iter().enumerate() {
            for (candidate, access) in port.access.iter().enumerate() {
                if out.len() == detailed::MAX_MOVES {
                    return Err(DetailedError::TooManyMoves);
                }
                let layer = layers
                    .get(access.node.layer)
                    .ok_or(DetailedError::NoSuchNode { net, terminal })?;
                let id = AccessId {
                    net,
                    terminal,
                    candidate,
                };
                let length = if let Some(axis) = access.stub_axis(layer.direction) {
                    let [wire, ..] = access.shapes.as_slice() else {
                        return Err(DetailedError::NoSuchMove(Move::Access(id)));
                    };
                    access_length(wire[axis + 2].abs_diff(wire[axis]), access.node.layer)?
                } else if matches!(access.kind, AccessKind::Offset { .. }) {
                    access.cost
                } else {
                    0
                };
                let below = match access.kind {
                    AccessKind::Offset { via, x, y } => {
                        let (x, y) = doubled((x, y));
                        via_pads[via][0]
                            .iter()
                            .map(|&[x0, y0, x1, y1]| [x + x0, y + y0, x + x1, y + y1])
                            .collect()
                    }
                    _ => Vec::new(),
                };
                out.push(Landing {
                    id,
                    below,
                    node: access.node,
                    length,
                    shapes: access.shapes.clone(),
                });
            }
        }
    }
    Ok(out)
}

fn rect(a: (i128, i128), b: (i128, i128)) -> Rect {
    [a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)]
}

fn has_area(r: &Rect) -> bool {
    r[0] < r[2] && r[1] < r[3]
}

/// Whether two shapes share an area, an edge alone not counting.
fn overlaps(a: &Rect, b: &Rect) -> bool {
    let (x, y) = gap(a, b);
    x < 0 && y < 0
}

/// Whether two cut shapes violate a centre-to-center spacing, in doubled
/// units.
fn centres_close(a: &LayerRect, b: &LayerRect, spacing: i128) -> bool {
    let (a, b) = (a.center(), b.center());
    (a.0 - b.0).abs() < 2 * spacing && (a.1 - b.1).abs() < 2 * spacing
}

/// Whether allowed metal fills the opening or forms a single inside corner
/// between two diagonally separated tiles of the same conductor.
fn gap_covered(
    a: &LayerRect,
    b: &Rect,
    bins: &Bins,
    allowed: impl Fn(usize) -> Option<Rect>,
    remaining: &mut usize,
) -> Result<bool, DetailedError> {
    let [x0, y0, x1, y1] = a.rect;
    let opening = rect((x0.max(b[0]), y0.max(b[1])), (x1.min(b[2]), y1.min(b[3])));
    let (dx, dy) = gap(&a.rect, b);
    let diagonal = dx > 0 && dy > 0;
    let mut pads = BTreeSet::new();
    for i in bins.near(&LayerRect::new(a.layer, opening), i128::from(diagonal)) {
        *remaining = remaining
            .checked_sub(1)
            .ok_or(DetailedError::TooManySpacingChecks)?;
        if let Some(pad) = allowed(i) {
            pads.insert(pad);
        }
    }
    let pads: Vec<_> = pads.into_iter().collect();
    let mut covered = |rect| {
        super::coverage::covers(&pads, rect, remaining).ok_or(DetailedError::TooManySpacingChecks)
    };
    if covered(opening)? {
        return Ok(true);
    }
    if !diagonal {
        return Ok(false);
    }
    // Around an inside corner, the nearest corners of the two rectangles
    // can be joined around the opening by solid metal. Prove both arms and
    // the outside quadrant of the turn have positive area (one half DBU).
    let [left, bottom, right, top] = opening;
    let west = [left - 1, bottom - 1, left, top + 1];
    let east = [right, bottom - 1, right + 1, top + 1];
    let south = [left - 1, bottom - 1, right + 1, bottom];
    let north = [left - 1, top, right + 1, top + 1];
    let rising = (a.rect[2] < b[0]) == (a.rect[3] < b[1]);
    let corners = if rising {
        [(west, north), (east, south)]
    } else {
        [(west, south), (east, north)]
    };
    for (vertical, horizontal) in corners {
        if covered(horizontal)? && covered(vertical)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// An uncovered pair of shapes and its candidate fill, if the guide allows one.
type Opening = (usize, usize, Option<Rect>);

/// Find pairs of a selected rectangle and an earlier one with a gap.
/// A rectangle pair alone cannot establish a notch: other pieces of the
/// same net can fill its gap, including a continuation of either shape.
fn same_net_gaps(
    metal: &[LayerRect],
    pins: Range<usize>,
    layers: &[(String, RoutingSpacing)],
    widths: &[i64],
    guide: &[Vec<Rect>],
    remaining: &mut usize,
) -> Result<Vec<Opening>, DetailedError> {
    let old = pins.end;
    let bins = Bins::new(metal.iter().map(LayerRect::extent), &[])
        .map_err(|_| DetailedError::TooManySpacingChecks)?;
    let mut gaps = Vec::new();
    let mut seen = BTreeSet::new();
    for (i, shape) in metal.iter().enumerate().skip(old) {
        let rule = &layers[shape.layer].1;
        if rule.radius() == 0 {
            continue;
        }
        seen.clear();
        for j in bins.near(shape, rule.radius()) {
            *remaining = remaining
                .checked_sub(1)
                .ok_or(DetailedError::TooManySpacingChecks)?;
            if j >= i || !seen.insert(j) {
                continue;
            }
            let spacing = rule.between(shape, &metal[j]);
            let other = &metal[j].rect;
            let (dx, dy) = gap(&shape.rect, other);
            if (dx <= 0 && dy <= 0) || dx >= spacing || dy >= spacing {
                continue;
            }
            // Between two new shapes, only wiring present in a stream can
            // close the gap. An existing pin can close a gap against itself.
            let allowed = |k: usize| (j < old || k >= old).then(|| metal[k].rect);
            if !gap_covered(shape, other, &bins, allowed, remaining)? {
                // A selected shape can close a notch against a pin or
                // another selected shape. Existing wiring stays fixed.
                let mut fill = (j >= pins.start)
                    .then(|| notch_fill(&shape.rect, other, widths[shape.layer]))
                    .flatten();
                if let (Some(rect), Some(plane)) = (fill, guide.get(shape.layer)) {
                    if !covered(plane, rect, remaining)
                        .map_err(|_| DetailedError::TooManySpacingChecks)?
                    {
                        fill = None;
                    }
                }
                gaps.push((i, j, fill));
            }
        }
    }
    Ok(gaps)
}

/// The layer guide of `net` per graph layer, grown by `expansion` as the search
/// grows it, in doubled DBU. Empty for a net without one.
fn guide_planes(net: &Net, layers: usize, expansion: i64) -> Vec<Vec<Rect>> {
    if net.layer_guide.is_empty() {
        return Vec::new();
    }
    let margin = 2 * i128::from(expansion);
    let mut planes = vec![Vec::new(); layers];
    for &(layer, r) in &net.layer_guide {
        if let Some(plane) = planes.get_mut(layer) {
            let [x0, y0, x1, y1] = doubled_rect(r);
            plane.push([x0 - margin, y0 - margin, x1 + margin, y1 + margin]);
        }
    }
    planes
}

/// The rectangle that joins two shapes facing each other across a gap on one
/// axis: the span they share on the other axis, at least a `width` wire wide,
/// by the gap. `None` for shapes that meet only diagonally, share
/// less than a wire, or would give a corner off the database grid.
fn notch_fill(a: &Rect, b: &Rect, width: i64) -> Option<Rect> {
    let shared = [0, 1].map(|axis| (a[axis].max(b[axis]), a[axis + 2].min(b[axis + 2])));
    let axis = (0..2).find(|&axis| {
        let (lo, hi) = shared[axis];
        hi - lo >= 2 * i128::from(width)
    })?;
    let (lo, hi) = shared[axis];
    let (top, bottom) = shared[1 - axis];
    // Apart on the other axis: the low end of the overlap passes the high one.
    if top <= bottom {
        return None;
    }
    let mut fill = [0; 4];
    (fill[axis], fill[axis + 2]) = (lo, hi);
    (fill[1 - axis], fill[3 - axis]) = (bottom, top);
    fill.iter().all(|edge| edge % 2 == 0).then_some(fill)
}

fn doubled_rect(r: detailed::Rect) -> Rect {
    rect(doubled((r.x0, r.y0)), doubled((r.x1, r.y1)))
}

fn doubled((x, y): (i64, i64)) -> (i128, i128) {
    (2 * i128::from(x), 2 * i128::from(y))
}

fn union_bounds(a: Rect, b: Rect) -> Rect {
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[2].max(b[2]),
        a[3].max(b[3]),
    ]
}

/// The most rectangles [`maximal_rects`] works on before it stops joining.
const MAX_JOINED_RECTS: usize = 256;

/// The largest rectangles inside the union of `shapes`, so that a width
/// test sees the metal and not how it was cut into rectangles. Past
/// [`MAX_JOINED_RECTS`] some pieces stay apart, which only understates it.
fn maximal_rects(shapes: &[Rect]) -> Vec<Rect> {
    let inside = |a: &Rect, b: &Rect| a[0] >= b[0] && a[1] >= b[1] && a[2] <= b[2] && a[3] <= b[3];
    let mut out: Vec<Rect> = Vec::new();
    let mut queue = shapes.to_vec();
    while let Some(next) = queue.pop() {
        if out.iter().any(|r| inside(&next, r)) {
            continue;
        }
        out.retain(|r| !inside(r, &next));
        if out.len() < MAX_JOINED_RECTS {
            for other in &out {
                // The rectangle spanning both on one axis, over the range
                // they share on the other.
                for along in 0..2 {
                    let cross = 1 - along;
                    let mut joined = next;
                    joined[along] = next[along].min(other[along]);
                    joined[along + 2] = next[along + 2].max(other[along + 2]);
                    joined[cross] = next[cross].max(other[cross]);
                    joined[cross + 2] = next[cross + 2].min(other[cross + 2]);
                    let (dx, dy) = gap(&next, other);
                    if [dx, dy][along] <= 0 && has_area(&joined) {
                        queue.push(joined);
                    }
                }
            }
        }
        out.push(next);
    }
    out.sort_unstable();
    out
}

/// Grow a shape in doubled units so that its edges fall on whole database
/// units, as DEF writes them. An odd wire width puts them on halves.
fn whole_units([x0, y0, x1, y1]: Rect) -> Rect {
    [
        x0 - x0.rem_euclid(2),
        y0 - y0.rem_euclid(2),
        x1 + x1.rem_euclid(2),
        y1 + y1.rem_euclid(2),
    ]
}

fn pad_width(pads: &[Rect]) -> i128 {
    pads.iter()
        .copied()
        .reduce(union_bounds)
        .map_or(0, rect_width)
}

fn bound(points: &[(i128, i128)]) -> Rect {
    let mut out = [points[0].0, points[0].1, points[0].0, points[0].1];
    for &(x, y) in points {
        out = [out[0].min(x), out[1].min(y), out[2].max(x), out[3].max(y)];
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LayerRect {
    layer: usize,
    rect: Rect,
    rule_width: i128,
    /// Center of the cut's bounding box, shared by its pieces.
    cut_center: Option<(i128, i128)>,
}

impl LayerRect {
    fn new(layer: usize, rect: Rect) -> Self {
        Self {
            layer,
            rect,
            rule_width: rect_width(rect),
            cut_center: None,
        }
    }

    fn with_width(mut self, width: i128) -> Self {
        self.rule_width = self.rule_width.max(width);
        self
    }

    fn placed(self, place: impl Fn((i128, i128)) -> (i128, i128)) -> Self {
        let [x0, y0, x1, y1] = self.rect;
        Self {
            rect: rect(place((x0, y0)), place((x1, y1))),
            cut_center: self.cut_center.map(place),
            ..self
        }
    }

    /// Index the actual shape and its cut center, which may lie outside this slab.
    fn extent(&self) -> (usize, Rect) {
        let [x0, y0, x1, y1] = self.rect;
        let r = self.cut_center.map_or(self.rect, |(x, y)| {
            [x0.min(x), y0.min(y), x1.max(x), y1.max(y)]
        });
        (self.layer, r)
    }

    fn center(&self) -> (i128, i128) {
        // Keep the extra factor of two for sub-DBU centers.
        self.cut_center.map_or(
            (self.rect[0] + self.rect[2], self.rect[1] + self.rect[3]),
            |(x, y)| (2 * x, 2 * y),
        )
    }
}

/// Emit the rectangles of a rectilinear polygon an interval at a time.
fn draw_slabs(
    points: &[(i128, i128)],
    budget: &mut usize,
    mut emit: impl FnMut(Rect) -> Result<(), Error>,
) -> Result<bool, Error> {
    let edges = || points.iter().zip(points.iter().cycle().skip(1));
    if points.len() < 4 || edges().any(|(a, b)| a.0 != b.0 && a.1 != b.1) {
        return Ok(false);
    }
    let ys: BTreeSet<i128> = points.iter().map(|point| point.1).collect();
    let visits = points.len().saturating_mul(ys.len().saturating_sub(1));
    *budget = budget
        .checked_sub(visits)
        .ok_or(Error::WorkLimit("polygon decomposition"))?;
    let ys: Vec<i128> = ys.into_iter().collect();
    for slab in ys.windows(2) {
        let mut xs: Vec<i128> = edges()
            .filter(|(a, b)| a.0 == b.0 && a.1.min(b.1) <= slab[0] && a.1.max(b.1) >= slab[1])
            .map(|(a, _)| a.0)
            .collect();
        xs.sort_unstable();
        for pair in xs.chunks(2) {
            if let [left, right] = *pair {
                emit([left, slab[0], right, slab[1]])?;
            }
        }
    }
    Ok(true)
}

/// Geometry on routing and cut layers, drawn exactly or through
/// the bounding box of a polygon that is not rectilinear.
#[derive(Default)]
struct Geometry {
    exact: Vec<LayerRect>,
    boxed: Vec<LayerRect>,
}

/// A uniform grid of cells over each layer, for the shapes that meet a
/// given one.
#[derive(Debug)]
struct Bins {
    /// The cell size of each layer, in doubled DBU.
    sizes: Vec<i128>,
    origin: (i128, i128),
    cells: BTreeMap<(usize, i64, i64), Vec<usize>>,
}

impl Bins {
    /// Cells per layer covering the extent of that layer's items in about
    /// sixty-four cells an axis, and at least `least[layer]`. Each layer is
    /// sized alone: a coarse layer's track step does not enlarge the cells
    /// of a fine one, which would put every shape of the fine layer beside
    /// hundreds of others.
    fn new(
        items: impl Iterator<Item = (usize, Rect)> + Clone,
        least: &[i128],
    ) -> Result<Self, Error> {
        let origin = items
            .clone()
            .map(|(_, r)| (r[0], r[1]))
            .reduce(|a, b| (a.0.min(b.0), a.1.min(b.1)))
            .unwrap_or((0, 0));
        let mut extents: Vec<i128> = Vec::new();
        for (layer, r) in items.clone() {
            if extents.len() <= layer {
                extents.resize(layer + 1, 0);
            }
            extents[layer] = extents[layer].max((r[2] - origin.0).max(r[3] - origin.1));
        }
        let sizes: Vec<i128> = extents
            .iter()
            .enumerate()
            .map(|(layer, &extent)| {
                ((extent + 63) / 64)
                    .max(least.get(layer).copied().unwrap_or(0))
                    .max(2)
            })
            .collect();
        let size = |layer: usize| sizes.get(layer).copied().unwrap_or(2);
        let mut remaining = MAX_BIN_ENTRIES;
        let cell = |layer: usize, c: i128, origin: i128| ((c - origin).max(0) / size(layer)) as i64;
        let mut cells: BTreeMap<(usize, i64, i64), Vec<usize>> = BTreeMap::new();
        for (i, (layer, r)) in items.enumerate() {
            let xs = cell(layer, r[0], origin.0)..=cell(layer, r[2], origin.0);
            let ys = cell(layer, r[1], origin.1)..=cell(layer, r[3], origin.1);
            let entries = (xs.end() - xs.start() + 1) * (ys.end() - ys.start() + 1);
            remaining = remaining
                .checked_sub(entries as usize)
                .ok_or(Error::WorkLimit("spatial index entries"))?;
            for x in xs {
                for y in ys.clone() {
                    // `i` only rises, so each list is sorted; `near_from`
                    // relies on that.
                    cells.entry((layer, x, y)).or_default().push(i);
                }
            }
        }
        Ok(Self {
            sizes,
            origin,
            cells,
        })
    }

    fn cell(&self, layer: usize, c: i128, origin: i128) -> i64 {
        let size = self.sizes.get(layer).copied().unwrap_or(2);
        ((c - origin) / size).clamp(0, 64) as i64
    }

    /// Visit spatial-index entries touched by the clearance box. A shape may
    /// appear in several bins. Callers either stop at the first obstruction
    /// or deduplicate the resulting move pairs.
    fn near(&self, shape: &LayerRect, spacing: i128) -> impl Iterator<Item = usize> + '_ {
        self.near_from(shape, spacing, 0)
    }

    /// [`Self::near`] for the items at index `first` and after. Each cell
    /// lists its items in ascending order, so the earlier ones are passed
    /// over without being visited.
    fn near_from(
        &self,
        shape: &LayerRect,
        spacing: i128,
        first: usize,
    ) -> impl Iterator<Item = usize> + '_ {
        let (layer, r) = shape.extent();
        let xs = self.cell(layer, r[0] - spacing, self.origin.0)
            ..=self.cell(layer, r[2] + spacing, self.origin.0);
        let ys = self.cell(layer, r[1] - spacing, self.origin.1)
            ..=self.cell(layer, r[3] + spacing, self.origin.1);
        xs.flat_map(move |x| {
            ys.clone()
                .filter_map(move |y| self.cells.get(&(layer, x, y)))
                .flat_map(move |cell| &cell[cell.partition_point(|&i| i < first)..])
                .copied()
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CutSpacing {
    edge: Option<i64>,
    center: Option<i64>,
}

impl CutSpacing {
    fn radius(self) -> i128 {
        2 * i128::from(self.edge.max(self.center).unwrap_or(0))
    }

    fn violated(self, a: &LayerRect, b: &LayerRect) -> bool {
        let (dx, dy) = gap(&a.rect, &b.rect);
        self.edge.is_some_and(|s| {
            let s = 2 * i128::from(s);
            dx < s && dy < s
        }) || self
            .center
            .is_some_and(|s| centres_close(a, b, 2 * i128::from(s)))
    }
}

/// Routing clearance in doubled DBU. Table thresholds raise the baseline
/// for all wider metal. A RANGE applies only between its two bounds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RoutingSpacing {
    baseline: i128,
    increases: Vec<(i128, i128)>,
    ranges: Vec<lef::SpacingRange>,
}

impl RoutingSpacing {
    /// The power stage checks width ranges independently of table and bare rules.
    pub(crate) fn ranges_only(layer: &lef::RoutingLayer) -> Self {
        Self {
            ranges: layer.spacing_ranges.clone(),
            ..Self::default()
        }
    }

    pub(crate) fn from_layer(layer: &lef::RoutingLayer) -> Option<Self> {
        let mut rows = layer.spacing_table.iter().flat_map(|table| &table.rows);
        let largest = |row: &lef::SpacingRow| row.spacings.iter().copied().max();
        let first = rows.next().and_then(largest);
        let baseline = layer.spacing.iter().copied().max().max(first);
        if baseline.is_none()
            && !layer
                .spacing_ranges
                .iter()
                .any(|r| (r.min_width..=r.max_width).contains(&layer.width))
        {
            return None;
        }
        let baseline = 2 * i128::from(baseline.unwrap_or(0));
        let mut rule = Self {
            baseline,
            ..Self::ranges_only(layer)
        };
        // Only earlier table rows and bare rules can subsume a later row.
        let mut previous = baseline;
        for row in rows {
            let distance = 2 * i128::from(largest(row).expect("validated spacing table"));
            if distance > previous {
                rule.increases
                    .push((2 * i128::from(row.min_width), distance));
                previous = distance;
            }
        }
        Some(rule)
    }

    /// Search far enough even when the largest spacing has an upper width bound.
    pub(crate) fn radius(&self) -> i128 {
        let widest = self
            .increases
            .last()
            .map_or(self.baseline, |&(_, distance)| distance);
        self.ranges
            .iter()
            .fold(widest, |s, r| s.max(2 * i128::from(r.distance)))
    }

    pub(super) fn width_dependent(&self) -> bool {
        self.radius() > self.baseline
    }

    fn between(&self, a: &LayerRect, b: &LayerRect) -> i128 {
        self.between_widths(a.rule_width, b.rule_width)
    }

    /// The clearance, in doubled DBU, beside metal of doubled `width`.
    pub(crate) fn for_width(&self, width: i128) -> i128 {
        self.between_widths(width, width)
    }

    /// Only the table is monotone. A width above a range's upper bound
    /// must not hide a match on the other side of the gap.
    pub(crate) fn between_widths(&self, a: i128, b: i128) -> i128 {
        let width = a.max(b);
        let end = self
            .increases
            .partition_point(|&(threshold, _)| threshold <= width);
        let spacing = self.increases[..end]
            .last()
            .map_or(self.baseline, |&(_, distance)| distance);
        self.ranges
            .iter()
            .filter(|r| {
                let range = 2 * i128::from(r.min_width)..=2 * i128::from(r.max_width);
                range.contains(&a) || range.contains(&b)
            })
            .fold(spacing, |s, r| s.max(2 * i128::from(r.distance)))
    }
}

/// What the slice knows of one LEF layer.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Info {
    /// A routing layer of the graph: its index there, and its width and
    /// spacing in database units.
    Routing {
        index: usize,
        direction: Direction,
        width: i64,
        spacing: RoutingSpacing,
    },
    Cut {
        spacing: CutSpacing,
        same_net_spacing: CutSpacing,
        /// The unconditional enclosure entries, with the side each names.
        enclosures: Vec<(Option<Side>, i64, i64)>,
        /// The enclosure entries with a condition, which are not checked.
        conditional: usize,
    },
    /// A masterslice or overlap layer, or a routing layer left out.
    Other,
}

impl Info {
    fn uses_cut_center(&self) -> bool {
        matches!(self, Info::Cut { spacing, same_net_spacing, .. }
            if spacing.center.is_some() || same_net_spacing.center.is_some())
    }

    /// Broad-phase search distance in doubled DBU, covering both cut rules.
    fn search_radius(&self) -> i128 {
        match self {
            Info::Routing { spacing, .. } => spacing.radius(),
            Info::Cut {
                spacing,
                same_net_spacing,
                ..
            } => spacing.radius().max(same_net_spacing.radius()),
            Info::Other => 0,
        }
    }

    /// Whether the layer applies a spacing rule to these two shapes.
    fn rule_broken(&self, a: &LayerRect, b: &LayerRect, same_net: bool) -> bool {
        if same_net {
            return matches!(self, Info::Cut { same_net_spacing, .. }
                if same_net_spacing.violated(a, b));
        }
        let (dx, dy) = gap(&a.rect, &b.rect);
        // Distinct nets may never touch.
        if dx <= 0 && dy <= 0 {
            return true;
        }
        match self {
            Info::Cut { spacing, .. } => spacing.violated(a, b),
            Info::Routing { spacing, .. } => {
                let clearance = spacing.between(a, b);
                dx < clearance && dy < clearance
            }
            Info::Other => false,
        }
    }
}

/// Shapes available for drawing an existing via. A conservative bounding
/// box or a missing layer cannot establish a new electrical connection.
#[derive(Default)]
struct ViaDrawing {
    shapes: Vec<LayerRect>,
    /// Ranges of the original outlines, needed only while admitting the via.
    outlines: Vec<Range<usize>>,
    /// Declared conductors of a generated via, including arrays we cannot draw.
    conductors: Vec<usize>,
    obstacle_only: bool,
}

impl ViaDrawing {
    fn add_outline(&mut self, pieces: impl IntoIterator<Item = LayerRect>) {
        let start = self.shapes.len();
        self.shapes.extend(pieces);
        if self.shapes.len() > start {
            self.outlines.push(start..self.shapes.len());
        }
    }
}

/// One via definition with its shapes about the origin, and the routing
/// layers it joins when both are in the graph.
struct ViaDef {
    name: String,
    stack: Option<(usize, usize)>,
    conductors: Vec<usize>,
    shapes: Vec<LayerRect>,
}

impl ViaDef {
    fn pad_bounds(&self, layer: usize) -> Option<Rect> {
        self.shapes
            .iter()
            .filter(|s| s.layer == layer && has_area(&s.rect))
            .map(|s| s.rect)
            .reduce(union_bounds)
    }
}

struct ExistingVia<'a> {
    name: &'a str,
    location: (i64, i64),
    owner: &'a str,
    shapes: Range<usize>,
}

struct Shape2<'a> {
    geometry: LayerRect,
    source: Source,
    net: Option<&'a str>,
}

/// A routing layer's grid, before the stops are known.
struct Grid {
    tech: usize,
    direction: Direction,
    width: i64,
    tracks: Vec<i64>,
    step: i64,
    /// The original local spacing of the first retained track.
    first_track_step: u64,
}

impl Grid {
    /// Track interval straddling a pin edge. Outside the grid, extend the
    /// nearest interval. A lone track retains its declared DEF step or LEF pitch.
    fn local_step(&self, split: usize) -> u64 {
        if self.tracks.len() < 2 {
            return self.step.unsigned_abs();
        }
        let upper = split.clamp(1, self.tracks.len() - 1);
        self.tracks[upper].abs_diff(self.tracks[upper - 1])
    }

    fn offset_step(&self, track: usize) -> u64 {
        if track == 0 {
            self.first_track_step
        } else {
            self.tracks[track].abs_diff(self.tracks[track - 1])
        }
    }

    /// Two local track steps, in doubled DBU.
    fn offset_reach(&self, track: usize) -> i128 {
        4 * i128::from(self.offset_step(track))
    }
}

/// Exact metal per port as ranges in the obstacle list. A top pin with
/// any unplaced port is inaccessible, even if its other ports are drawn.
struct PlacedPin<'a> {
    ports: Vec<Option<Range<usize>>>,
    /// The independent `PINS + NET` assignment of a top-level pin.
    assigned_net: Option<&'a str>,
}

type PlacedPins<'a> = BTreeMap<PinName<'a>, PlacedPin<'a>>;

struct InputProblem {
    code: &'static str,
    message: String,
}

/// A failed pin lookup can still establish the physical terminal count if
/// the library declares the pin but its geometry cannot be placed.
struct MissingPorts {
    problem: InputProblem,
    count: Option<usize>,
}

/// Where [`Derive::run`] builds moves.
#[derive(Clone, Copy)]
enum Extent<'r> {
    /// Over the whole die.
    Die,
    /// In the pin access regions, without conflict pairs.
    Access,
    /// In these regions and the pin access regions.
    Regions(&'r [(usize, detailed::Rect)]),
}

/// The moves a build limited to regions holds. A node is marked by its
/// index in graph order.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Built {
    layers: Vec<Layer>,
    node_base: Vec<usize>,
    /// The nodes inside the union of the regions of their layer.
    region: Vec<bool>,
    /// The nodes inside a pin access region of their layer.
    access: Vec<bool>,
    /// The vias the marks were made for.
    vias: Vec<Via>,
    /// The positions of already drawn vias, by via definition.
    drawn: BTreeSet<(usize, i64, i64)>,
}

impl Built {
    fn new(layers: &[Layer], vias: &[Via]) -> Self {
        let mut node_base = vec![0];
        for layer in layers {
            node_base.push(node_base[node_base.len() - 1] + layer.tracks.len() * layer.stops.len());
        }
        let nodes = node_base[layers.len()];
        Self {
            layers: layers.to_vec(),
            node_base,
            region: vec![false; nodes],
            access: vec![false; nodes],
            vias: vias.to_vec(),
            drawn: BTreeSet::new(),
        }
    }

    /// Mark the nodes of `layer` inside a rectangle in doubled DBU.
    fn mark(&mut self, layer: usize, [x0, y0, x1, y1]: Rect, access: bool) {
        let grid = &self.layers[layer];
        let (across, along) = match grid.direction {
            Direction::Horizontal => ((y0, y1), (x0, x1)),
            Direction::Vertical => ((x0, x1), (y0, y1)),
        };
        let stops = coordinate_range(&grid.stops, along.0, along.1);
        let marks = if access {
            &mut self.access
        } else {
            &mut self.region
        };
        for track in coordinate_range(&grid.tracks, across.0, across.1) {
            let first = self.node_base[layer] + track * grid.stops.len();
            marks[first + stops.start..first + stops.end.max(stops.start)].fill(true);
        }
    }

    /// Whether the marks still describe these layers and vias. Costs are free
    /// to differ: they do not change which moves there are.
    fn matches(&self, layers: &[Layer], vias: &[Via]) -> bool {
        let layer = |a: &Layer, b: &Layer| {
            a.direction == b.direction && a.tracks == b.tracks && a.stops == b.stops
        };
        let via = |a: &Via, b: &Via| a.name == b.name && a.bottom == b.bottom && a.top == b.top;
        self.layers.len() == layers.len()
            && self.layers.iter().zip(layers).all(|(a, b)| layer(a, b))
            && self.vias.len() == vias.len()
            && self.vias.iter().zip(vias).all(|(a, b)| via(a, b))
    }

    fn node(&self, layer: usize, x: i64, y: i64) -> Option<usize> {
        let grid = &self.layers[layer];
        let (track, stop) = match grid.direction {
            Direction::Horizontal => (y, x),
            Direction::Vertical => (x, y),
        };
        let track = grid.tracks.binary_search(&track).ok()?;
        let stop = grid.stops.binary_search(&stop).ok()?;
        Some(self.node_base[layer] + track * grid.stops.len() + stop)
    }

    /// Whether every node of the move is in a region, or any node in a pin
    /// access region, or the move is an already drawn via.
    fn holds(&self, m: Move) -> bool {
        let inside = |nodes: &mut dyn Iterator<Item = Option<usize>>| {
            let (mut all, mut any) = (true, false);
            for node in nodes.flatten() {
                all &= self.region[node];
                any |= self.access[node];
            }
            all || any
        };
        match m {
            Move::Access(_) => true,
            Move::Wire { from, to } => {
                inside(&mut [from, to].into_iter().map(|n| self.node(n.layer, n.x, n.y)))
            }
            Move::Via { via, x, y } => {
                let Via { bottom, top, .. } = self.vias[via];
                self.drawn.contains(&(via, x, y))
                    || inside(&mut (bottom..=top).map(|layer| self.node(layer, x, y)))
            }
        }
    }
}

/// Keep the tracks of each grid inside `bounds`, in doubled DBU, and the next
/// one on each side, so no move leaving a node inside is lost and every track
/// interval a pin there straddles is kept. A grid of two or more tracks keeps
/// at least two.
fn crop(grids: &mut [Grid], [x0, y0, x1, y1]: Rect) {
    for grid in grids {
        let (lo, hi) = match grid.direction {
            Direction::Horizontal => (y0, y1),
            Direction::Vertical => (x0, x1),
        };
        let inside = coordinate_range(&grid.tracks, lo, hi);
        let len = grid.tracks.len();
        let mut start = inside.start.saturating_sub(1);
        let mut end = (inside.end.max(inside.start) + 1).min(len);
        // Beyond the first or last track, one neighbour is not an interval.
        if end - start < 2 {
            start = start.min(len.saturating_sub(2));
            end = (start + 2).min(len);
        }
        if start < end {
            grid.first_track_step = grid.offset_step(start);
        }
        grid.tracks = grid.tracks[start..end].to_vec();
    }
}

/// What the access of a terminal is computed against.
struct Ctx<'c> {
    graph: &'c Graph,
    grids: &'c [Grid],
    /// Bounding box of usable via pads about the origin, by routing layer.
    pad_bounds: &'c [Rect],
    blocked: &'c [bool],
    excluded: &'c BTreeSet<(usize, &'c str)>,
    reusable_vias: &'c BTreeMap<usize, &'c str>,
    bins: &'c Bins,
    /// The via definitions of the graph, in graph order.
    defs: &'c [&'c ViaDef],
    /// The shapes of each move, in graph order.
    shapes: &'c [MoveShapes],
    /// Whether moves are built near pins alone, which bounds a stub.
    bounded: bool,
}

impl Ctx<'_> {
    fn free_for(&self, m: usize, net: &str) -> bool {
        !self.blocked[m] && !self.excluded.contains(&(m, net))
    }

    /// An intermediate node occupied by a via stack has no landing there.
    fn exits_at(&self, node: Node) -> impl Iterator<Item = usize> + '_ {
        self.graph.index(node).into_iter().flat_map(move |at| {
            self.graph
                .moves_at(at)
                .iter()
                .copied()
                .filter(move |&m| self.graph.ends_of(m).contains(&at))
        })
    }
}

struct Derive<'a> {
    design: &'a Design,
    tech: &'a Technology,
    info: Vec<Info>,
    by_name: HashMap<&'a str, usize>,
    macros: HashMap<&'a str, &'a lef::Macro>,
    components: HashMap<&'a str, &'a Component>,
    signal_nets: Vec<PhysicalNet<'a>>,
    signal_names: BTreeSet<&'a str>,
    /// The net each component pin belongs to: `None` for a supply.
    pin_nets: BTreeMap<(&'a str, &'a str), Option<&'a str>>,
    /// Every via a route may name: DEF entries, then the library's.
    vias: Vec<ViaDef>,
    existing_vias: Vec<ExistingVia<'a>>,
    shapes: Vec<Shape2<'a>>,
    obstacle_limit: usize,
    /// Whether a `DESIGNRULEWIDTH` replaces the drawn width of its shape.
    /// Routing reports that rule as not enforced instead.
    declared_widths: bool,
    die: Option<Rect>,
    findings: Findings,
    via_definition_budget: usize,
    polygon_budget: usize,
    pad_budget: usize,
    omitted: Omissions,
    /// Tracks to add to the grids before anything is built on them.
    added_tracks: Vec<(usize, i64)>,
    /// See [`Inputs::pin_tracks`].
    pin_tracks: RefCell<BTreeSet<(usize, i64)>>,
    /// The regular nets under a `+ NONDEFAULTRULE`, which are not routed.
    unrouted: BTreeSet<&'a str>,
}

#[derive(Default)]
struct Findings {
    items: Vec<Finding>,
    dropped: usize,
    illegal_vias: BTreeMap<String, &'static str>,
    unverified: usize,
    /// The first finding about metal that is left out, kept past the bound
    /// on `items`.
    undrawn: Option<Finding>,
}

impl Findings {
    fn push(&mut self, finding: Finding) {
        const UNDRAWN: [&str; 6] = [
            "via_array_unsupported",
            "via_unknown",
            "wire_width_unknown",
            "rule_unknown",
            "wire_not_manhattan",
            "macro_geometry_unplaced",
        ];
        if self.undrawn.is_none() && UNDRAWN.contains(&finding.code) {
            self.undrawn = Some(finding.clone());
        }
        match finding.status {
            Status::Illegal => {
                self.illegal_vias
                    .entry(finding.subject.clone())
                    .or_insert(finding.code);
            }
            Status::Unsupported | Status::Unverified => self.unverified += 1,
            Status::Inaccessible => {}
        }
        if self.items.len() < MAX_FINDINGS {
            self.items.push(finding);
        } else {
            self.dropped += 1;
        }
    }
}

fn pin_names<'a>(
    design: &'a Design,
    macros: &HashMap<&str, &lef::Macro>,
    connection: PinName<'a>,
) -> Result<Vec<PinName<'a>>, &'a str> {
    match connection {
        PinName::Component(def::EVERY_COMPONENT, pin) => design
            .wildcard_components(pin, |component, pin| {
                macros
                    .get(component.model.as_str())
                    .is_some_and(|m| m.pins.iter().any(|p| p.name == pin))
            })
            .map(|list| {
                list.into_iter()
                    .map(|c| PinName::Component(&c.name, pin))
                    .collect()
            })
            .ok_or(pin),
        target => Ok(vec![target]),
    }
}

/// Derive the kernel's inputs from `design` placed under `technology`.
pub fn derive(design: &Design, technology: &Technology) -> Result<Inputs, Error> {
    derive_with_obstacle_limit(design, technology, MAX_OBSTACLE_SHAPES)
}

/// [`derive`] with moves built in the pin access regions alone, and no
/// listed conflict pairs: the terminals and access candidates a global route needs.
/// The result does not route.
pub(super) fn derive_access(
    design: &Design,
    technology: &Technology,
    pin_tracks: &[(usize, i64)],
) -> Result<Inputs, Error> {
    let mut derive = prepare(design, technology, MAX_OBSTACLE_SHAPES)?;
    derive.added_tracks = pin_tracks.to_vec();
    derive.run(Extent::Access)
}

/// [`derive`] with moves built in `regions`, closed `(graph layer,
/// rectangle)` pairs in DBU, and in the pin access regions. See
/// [Regions](self#regions).
pub(super) fn derive_within(
    design: &Design,
    technology: &Technology,
    regions: &[(usize, detailed::Rect)],
    pin_tracks: &[(usize, i64)],
) -> Result<Inputs, Error> {
    let mut derive = prepare(design, technology, MAX_OBSTACLE_SHAPES)?;
    derive.added_tracks = pin_tracks.to_vec();
    derive.run(Extent::Regions(regions))
}

fn derive_with_obstacle_limit(
    design: &Design,
    technology: &Technology,
    obstacle_limit: usize,
) -> Result<Inputs, Error> {
    prepare(design, technology, obstacle_limit)?.run(Extent::Die)
}

/// One rectangle of placed metal, in doubled DBU.
pub(crate) struct PlacedMetal {
    /// Index into [`Technology::layers`].
    pub layer: usize,
    pub rect: [i128; 4],
    /// The width spacing rules apply to it.
    pub rule_width: i128,
    pub source: Source,
}

/// The metal a placed design already holds, as [`derive`] draws its
/// obstacles: macro pins and `OBS` of placed components, placed top-level
/// pins, routing blockages, and regular and special wiring with its vias.
/// A shape's `DESIGNRULEWIDTH` replaces its drawn width, unlike in [`derive`].
/// The second value is the first finding that says some of that metal could
/// not be drawn.
pub(crate) fn placed_metal(
    design: &Design,
    technology: &Technology,
) -> Result<(Vec<PlacedMetal>, Option<Finding>), Error> {
    let mut derive = prepare(design, technology, MAX_OBSTACLE_SHAPES)?;
    derive.declared_widths = true;
    derive.via_defs()?;
    derive.pins()?;
    derive.blockages()?;
    derive.wiring()?;
    let metal = derive
        .shapes
        .iter()
        .map(|shape| PlacedMetal {
            layer: shape.geometry.layer,
            rect: shape.geometry.rect,
            rule_width: shape.geometry.rule_width,
            source: shape.source,
        })
        .collect();
    Ok((metal, derive.findings.undrawn))
}

fn prepare<'a>(
    design: &'a Design,
    technology: &'a Technology,
    obstacle_limit: usize,
) -> Result<Derive<'a>, Error> {
    let (lef, def) = (
        technology.scale.dbu_per_micron(),
        design.scale.map(|scale| scale.dbu_per_micron()),
    );
    if def != Some(lef) {
        return Err(Error::Units { lef, def });
    }
    for layer in &technology.layers {
        let result = match &layer.kind {
            LayerKind::Routing(r) if r.spacing.iter().any(|&s| s < 0) => {
                Err("SPACING must be nonnegative")
            }
            LayerKind::Cut(c) if c.spacing.iter().any(|s| s.distance < 0) => {
                Err("SPACING must be nonnegative")
            }
            LayerKind::Routing(r) => r
                .spacing_ranges
                .iter()
                .try_for_each(lef::SpacingRange::validate)
                .and_then(|()| {
                    r.spacing_table
                        .as_ref()
                        .map_or(Ok(()), lef::SpacingTable::validate)
                }),
            _ => Ok(()),
        };
        result.map_err(|reason| Error::Grid {
            layer: layer.name.clone(),
            reason,
        })?;
    }
    let mut findings = Findings::default();
    let info = layer_info(technology, &mut findings);
    let macros: HashMap<_, _> = technology
        .macros
        .iter()
        .map(|m| (m.name.as_str(), m))
        .collect();
    let signal_nets: Vec<_> = design
        .physical_nets()
        .into_iter()
        .filter(|net| !net.is_supply())
        .collect();
    let signal_names: BTreeSet<_> = signal_nets.iter().map(|net| net.name).collect();
    let mut pin_nets = BTreeMap::new();
    for net in design.special_nets.iter().chain(&design.nets) {
        let owner = signal_names
            .contains(net.name.as_str())
            .then_some(net.name.as_str());
        for connection in &net.connections {
            for pin in pin_names(design, &macros, connection.into())
                .into_iter()
                .flatten()
            {
                if let PinName::Component(c, p) = pin {
                    pin_nets.entry((c, p)).or_insert(owner);
                }
            }
        }
    }
    Ok(Derive {
        design,
        tech: technology,
        info,
        by_name: technology
            .layers
            .iter()
            .enumerate()
            .map(|(at, layer)| (layer.name.as_str(), at))
            .collect(),
        macros,
        components: design
            .components
            .iter()
            .map(|c| (c.name.as_str(), c))
            .collect(),
        signal_nets,
        signal_names,
        pin_nets,
        vias: Vec::new(),
        existing_vias: Vec::new(),
        shapes: Vec::new(),
        obstacle_limit,
        declared_widths: false,
        die: None,
        findings,
        via_definition_budget: MAX_VIA_DEFINITION_SHAPES,
        polygon_budget: MAX_POLYGON_WORK,
        pad_budget: MAX_PAD_COMPARISONS,
        omitted: Omissions::default(),
        added_tracks: Vec::new(),
        pin_tracks: RefCell::new(BTreeSet::new()),
        unrouted: BTreeSet::new(),
    })
}

/// What each layer of the library is to the slice, with a finding for each
/// routing layer left out.
fn layer_info(tech: &Technology, findings: &mut Findings) -> Vec<Info> {
    let mut index = 0;
    tech.layers
        .iter()
        .map(|layer| match &layer.kind {
            LayerKind::Routing(r) => {
                let direction = match r.direction {
                    lef::Direction::Horizontal => Some(Direction::Horizontal),
                    lef::Direction::Vertical => Some(Direction::Vertical),
                    lef::Direction::Diag45 | lef::Direction::Diag135 => None,
                };
                let Some(direction) = direction else {
                    findings.push(Finding {
                        status: Status::Unsupported,
                        code: "layer_direction_unsupported",
                        subject: layer.name.clone(),
                        message: format!(
                            "layer {} has a DIAG direction; a diagonal layer is not in the graph",
                            layer.name
                        ),
                    });
                    return Info::Other;
                };
                let Some(spacing) = RoutingSpacing::from_layer(r) else {
                    findings.push(Finding {
                        status: Status::Unverified,
                        code: "spacing_unverified",
                        subject: layer.name.clone(),
                        message: format!(
                            "layer {} has no bare SPACING, RANGE covering WIDTH or \
                             SPACINGTABLE PARALLELRUNLENGTH and is left out of the graph",
                            layer.name
                        ),
                    });
                    return Info::Other;
                };
                index += 1;
                Info::Routing {
                    index: index - 1,
                    direction,
                    width: r.width,
                    spacing,
                }
            }
            LayerKind::Cut(c) => {
                let largest = |same_net, center| {
                    c.spacing
                        .iter()
                        .filter(|s| s.same_net == same_net && s.center_to_center == center)
                        .map(|s| s.distance)
                        .max()
                };
                let spacing = |same_net| CutSpacing {
                    edge: largest(same_net, false),
                    center: largest(same_net, true),
                };
                Info::Cut {
                    spacing: spacing(false),
                    same_net_spacing: spacing(c.spacing.iter().any(|s| s.same_net)),
                    enclosures: c
                        .enclosures
                        .iter()
                        .filter(|e| e.condition.is_none())
                        .map(|e| (e.side, e.overhang.0, e.overhang.1))
                        .collect(),
                    conditional: c
                        .enclosures
                        .iter()
                        .filter(|e| e.condition.is_some())
                        .count(),
                }
            }
            LayerKind::Masterslice | LayerKind::Overlap => Info::Other,
        })
        .collect()
}

/// The pitch and offset of a routing layer across its direction.
fn across(routing: &lef::RoutingLayer, direction: Direction) -> (i64, i64) {
    let pick = |first: i64, second: Option<i64>| match direction {
        Direction::Horizontal => second.unwrap_or(first),
        Direction::Vertical => first,
    };
    match (&routing.pitch, &routing.offset) {
        (AxisValues::One(p), None) => (*p, 0),
        (AxisValues::One(p), Some(AxisValues::One(o))) => (*p, *o),
        (AxisValues::One(p), Some(AxisValues::Two(a, b))) => (*p, pick(*a, Some(*b))),
        (AxisValues::Two(a, b), None) => (pick(*a, Some(*b)), 0),
        (AxisValues::Two(a, b), Some(AxisValues::One(o))) => (pick(*a, Some(*b)), *o),
        (AxisValues::Two(a, b), Some(AxisValues::Two(c, d))) => {
            (pick(*a, Some(*b)), pick(*c, Some(*d)))
        }
    }
}

/// Validate a stated run even if none of its positions can be assigned to a layer.
fn validate_track_run(first: i128, count: i128, step: i64) -> Result<(), &'static str> {
    if step <= 0 {
        return Err("TRACKS STEP must be positive");
    }
    if count <= 0 {
        return Err("TRACKS DO count must be positive");
    }
    let last = first + (count - 1) * i128::from(step);
    let limit = i128::from(detailed::MAX_COORDINATE);
    if first < -limit || last > limit {
        return Err("TRACKS run beyond the coordinate range");
    }
    Ok(())
}

/// Append an arithmetic progression only after checking its full extent and work budget.
fn append_tracks(
    positions: &mut Vec<i64>,
    layer: &str,
    first: i128,
    count: i128,
    step: i64,
    remaining: &mut usize,
) -> Result<(), Error> {
    if count <= 0 {
        return Ok(());
    }
    validate_track_run(first, count, step).map_err(|reason| Error::Grid {
        layer: layer.to_owned(),
        reason,
    })?;
    let count = usize::try_from(count)
        .ok()
        .filter(|n| n <= remaining)
        .ok_or(Error::Kernel(DetailedError::TooManyNodes))?;
    *remaining -= count;
    positions.extend((0..count).map(|i| (first + i as i128 * i128::from(step)) as i64));
    Ok(())
}

/// Positive area or a shared edge conducts on the same metal layer.
fn conducts(a: &Rect, b: &Rect) -> bool {
    let (dx, dy) = gap(a, b);
    dx <= 0 && dy <= 0 && (dx < 0 || dy < 0)
}

fn cut_root(parents: &mut [usize], mut cut: usize) -> usize {
    while parents[cut] != cut {
        parents[cut] = parents[parents[cut]];
        cut = parents[cut];
    }
    cut
}

fn contains_point(r: &Rect, (x, y): (i128, i128)) -> bool {
    has_area(r) && r[0] <= x && x <= r[2] && r[1] <= y && y <= r[3]
}

/// An endpoint that spans an axis through the center can join any other
/// endpoint that does the same. Corner-only and off-center contacts require
/// checking the actual shapes on both incident moves.
fn spans_center(shapes: &[Rect], (x, y): (i128, i128)) -> bool {
    shapes
        .iter()
        .any(|r| contains_point(r, (x, y)) && ((r[0] < x && x < r[2]) || (r[1] < y && y < r[3])))
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ContactGeometry {
    widths: Vec<i64>,
    /// Rectangles centered on the via origin, on its bottom and top layers.
    via_pads: Vec<[Vec<Rect>; 2]>,
}

impl ContactGeometry {
    /// Center-spanning endpoints share the base node state. Only nodes with
    /// a restricted endpoint need separate states and physical join checks.
    fn install(&self, graph: &mut Graph, nets: &[NetInput]) -> Result<(), DetailedError> {
        let access = |id: AccessId| &nets[id.net].terminals[id.terminal].access[id.candidate];
        let via_spans: Vec<_> = self
            .via_pads
            .iter()
            .map(|pads| {
                [
                    spans_center(&pads[0], (0, 0)),
                    spans_center(&pads[1], (0, 0)),
                ]
            })
            .collect();
        let mut exact = BTreeSet::new();
        for m in 0..graph.move_count() {
            if graph.is_blocked(m) {
                continue;
            }
            let ends = graph.ends_of(m);
            match graph.get(m).expect("a move of the graph") {
                Move::Wire { .. } => {}
                Move::Via { via, .. } => {
                    exact.extend(
                        ends.into_iter()
                            .zip(via_spans[via])
                            .filter_map(|(node, spans)| (!spans).then_some(node)),
                    );
                }
                Move::Access(id) => {
                    let a = access(id);
                    if !spans_center(&a.shapes, doubled((a.node.x, a.node.y))) {
                        exact.insert(ends[0]);
                    }
                }
            }
        }
        let mut remaining = MAX_SHAPE_PROBES;
        for node in exact {
            let moves: Vec<_> = graph
                .moves_at(node)
                .iter()
                .copied()
                .filter(|&m| !graph.is_blocked(m) && graph.ends_of(m).contains(&node))
                .collect();
            let shapes: Vec<_> = moves
                .iter()
                .map(|&m| match graph.get(m).expect("a move of the graph") {
                    Move::Wire { from, to } => vec![wire_rect(
                        from,
                        to,
                        graph.layers()[from.layer].direction,
                        self.widths[from.layer],
                    )],
                    Move::Via { via, x, y } => {
                        let (x, y) = doubled((x, y));
                        let side = usize::from(graph.ends_of(m)[1] == node);
                        self.via_pads[via][side]
                            .iter()
                            .map(|&[x0, y0, x1, y1]| [x + x0, y + y0, x + x1, y + y1])
                            .collect()
                    }
                    Move::Access(id) => access(id).shapes.clone(),
                })
                .collect();
            let mut pairs = Vec::new();
            for (a, left) in shapes.iter().enumerate() {
                for (b, right) in shapes.iter().enumerate().skip(a + 1) {
                    let probes = left.len().max(1).saturating_mul(right.len().max(1));
                    remaining = remaining
                        .checked_sub(probes)
                        .ok_or(DetailedError::TooManyContactChecks)?;
                    if left.iter().any(|l| right.iter().any(|r| conducts(l, r))) {
                        pairs.push([a, b]);
                    }
                }
            }
            graph.set_contact_node(node, &moves, &pairs);
        }
        Ok(())
    }
}

/// An admitted conductor has a single connected pad reaching the track crossing.
/// Checking the pieces avoids attaching a wire to an isolated island at the origin.
fn connected_landing(pads: &[Rect], budget: &mut usize) -> Result<bool, Error> {
    let Some(start) = pads.iter().position(|r| contains_point(r, (0, 0))) else {
        return Ok(false);
    };
    if pads.len() == 1 {
        return Ok(true);
    }
    let mut seen = vec![false; pads.len()];
    seen[start] = true;
    let mut pending = vec![start];
    while let Some(i) = pending.pop() {
        *budget = budget
            .checked_sub(pads.len())
            .ok_or(Error::WorkLimit("via pad comparisons"))?;
        for (j, p) in pads.iter().enumerate() {
            if !seen[j] && conducts(&pads[i], p) {
                seen[j] = true;
                pending.push(j);
            }
        }
    }
    Ok(seen.iter().all(|&reached| reached))
}

fn covered(pads: &[Rect], target: Rect, budget: &mut usize) -> Result<bool, Error> {
    super::coverage::covers(pads, target, budget).ok_or(Error::WorkLimit("via pad comparisons"))
}

fn enclosure_ok(
    pads: &[Rect],
    cut: &[LayerRect],
    first: i64,
    second: i64,
    budget: &mut usize,
) -> Result<bool, Error> {
    // Expanding a union is the union of the expanded pieces. The assignment
    // of X/Y overhangs must be the same for every slab of the original cut.
    let mut encloses = |x, y| {
        let (x, y) = doubled((x, y));
        for piece in cut {
            let [x0, y0, x1, y1] = piece.rect;
            if !covered(pads, [x0 - x, y0 - y, x1 + x, y1 + y], budget)? {
                return Ok(false);
            }
        }
        Ok(true)
    };
    Ok(encloses(first, second)? || (first != second && encloses(second, first)?))
}

/// N and FW anchor at (0, 0) independently of the macro dimensions.
fn placement_size(macro_: &lef::Macro, position: Position) -> Option<(i64, i64)> {
    macro_.size.or_else(|| {
        matches!(
            position.orientation,
            def::Orientation::N | def::Orientation::FW
        )
        .then_some((0, 0))
    })
}

impl<'a> Derive<'a> {
    fn add(
        &mut self,
        status: Status,
        code: &'static str,
        subject: impl Into<String>,
        message: impl Into<String>,
    ) {
        self.findings.push(Finding {
            status,
            code,
            subject: subject.into(),
            message: message.into(),
        });
    }

    fn layer(&self, name: &str) -> Option<usize> {
        self.by_name.get(name).copied()
    }

    fn routing(&self, layer: usize) -> Option<usize> {
        match &self.info[layer] {
            Info::Routing { index, .. } => Some(*index),
            _ => None,
        }
    }

    fn is_conductor(&self, layer: usize) -> bool {
        matches!(
            self.tech.layers[layer].kind,
            LayerKind::Routing(_) | LayerKind::Masterslice
        )
    }

    fn check_obstacle_room(&self, count: usize) -> Result<(), Error> {
        if count > self.obstacle_limit - self.shapes.len() {
            return Err(Error::WorkLimit("obstacle shapes"));
        }
        Ok(())
    }

    fn push(
        &mut self,
        geometry: LayerRect,
        source: Source,
        net: Option<&'a str>,
    ) -> Result<(), Error> {
        if has_area(&geometry.rect) {
            self.check_obstacle_room(1)?;
            self.shapes.push(Shape2 {
                geometry,
                source,
                net,
            });
        }
        Ok(())
    }

    /// Store metal once for both obstacles and access. A conservative box is
    /// an obstacle only, so the returned range ends before the boxed shapes.
    fn push_geometry(
        &mut self,
        geometry: Geometry,
        source: Source,
        net: Option<&'a str>,
    ) -> Result<Range<usize>, Error> {
        let start = self.shapes.len();
        for r in geometry.exact {
            self.push(r, source, net)?;
        }
        let end = self.shapes.len();
        for r in geometry.boxed {
            self.push(r, source, net)?;
        }
        Ok(start..end)
    }

    /// Report a polygon that stood in by its bounding box.
    fn boxed(&mut self, label: &str, layer: usize) {
        self.add(
            Status::Unsupported,
            "shape_unsupported",
            label.to_owned(),
            format!(
                "a polygon of {label} on {} has an edge that is neither horizontal nor \
                 vertical; its bounding box stands in and gives no access",
                self.tech.layers[layer].name
            ),
        );
    }

    fn polygon_shapes(
        &mut self,
        label: &str,
        layer: usize,
        points: &[(i128, i128)],
        room: usize,
        resource: &'static str,
    ) -> Result<(Vec<LayerRect>, bool), Error> {
        let bounds = bound(points);
        let rule_width = rect_width(bounds);
        let cut_center = self.info[layer].uses_cut_center().then(|| {
            let [x0, y0, x1, y1] = bounds;
            ((x0 + x1) / 2, (y0 + y1) / 2)
        });
        let mut parts = Vec::new();
        let mut emit = |rect| {
            if parts.len() == room {
                return Err(Error::WorkLimit(resource));
            }
            parts.push(LayerRect {
                layer,
                rect,
                rule_width,
                cut_center,
            });
            Ok(())
        };
        let exact = draw_slabs(points, &mut self.polygon_budget, &mut emit)?;
        if !exact {
            emit(bounds)?;
            self.boxed(label, layer);
        }
        Ok((parts, !exact))
    }

    /// Placed macro geometry on routing and cut layers.
    fn macro_geometry(
        &mut self,
        label: &str,
        geometry: &[LayerGeometry],
        place: impl Fn((i128, i128)) -> (i128, i128),
    ) -> Result<Geometry, Error> {
        let mut out = Geometry::default();
        for entry in geometry {
            let Some(layer) = self.layer(&entry.layer) else {
                self.add(
                    Status::Unsupported,
                    "layer_unknown",
                    label,
                    format!("{label} has geometry on undeclared layer {}", entry.layer),
                );
                continue;
            };
            if matches!(self.info[layer], Info::Other) {
                continue;
            }
            for shape in &entry.shapes {
                match shape {
                    Shape::Rect(a, b) => out.exact.push(LayerRect::new(
                        layer,
                        rect(place(doubled(*a)), place(doubled(*b))),
                    )),
                    Shape::Polygon(points) => {
                        let placed: Vec<_> = points.iter().map(|p| place(doubled(*p))).collect();
                        let room = self.obstacle_limit
                            - self.shapes.len()
                            - out.exact.len()
                            - out.boxed.len();
                        let (parts, boxed) =
                            self.polygon_shapes(label, layer, &placed, room, "obstacle shapes")?;
                        if boxed {
                            out.boxed.extend(parts);
                        } else {
                            out.exact.extend(parts);
                        }
                    }
                }
                self.check_obstacle_room(out.exact.len() + out.boxed.len())?;
            }
        }
        Ok(out)
    }

    /// Placed DEF port geometry on routing and cut layers.
    fn def_geometry(
        &mut self,
        label: &str,
        shapes: &[PinShape],
        place: impl Fn((i128, i128)) -> (i128, i128),
    ) -> Result<Geometry, Error> {
        let mut out = Geometry::default();
        for shape in shapes {
            let (layer, drawn) = match shape {
                PinShape::Rect { layer, corners, .. } => {
                    (layer, Shape::Rect(corners[0], corners[1]))
                }
                PinShape::Polygon { layer, points, .. } => (layer, Shape::Polygon(points.clone())),
            };
            let entry = LayerGeometry {
                layer: layer.clone(),
                shapes: vec![drawn],
            };
            let mut parts = self.macro_geometry(label, &[entry], &place)?;
            self.declare_width(shape.rule(), &mut parts.exact);
            self.declare_width(shape.rule(), &mut parts.boxed);
            out.exact.extend(parts.exact);
            out.boxed.extend(parts.boxed);
            self.check_obstacle_room(out.exact.len() + out.boxed.len())?;
        }
        Ok(out)
    }

    /// Gives the parts of one pin or blockage shape the width it declares.
    fn declare_width(&self, rule: Option<&PinRule>, parts: &mut [LayerRect]) {
        if self.declared_widths {
            for part in parts {
                part.rule_width = effective_width(rule, part.rule_width);
            }
        }
    }

    /// The pin-side stub regions and upper-layer off-track via exits, in
    /// doubled DBU.
    fn access_regions(&self, grids: &[Grid], pins: &PlacedPins<'a>) -> Vec<(usize, Rect)> {
        let mut lower_pads = vec![BTreeSet::new(); grids.len()];
        for via in &self.vias {
            if let Some((bottom, _)) = via.stack.filter(|&(bottom, top)| bottom + 1 == top) {
                lower_pads[bottom].extend(via.pad_bounds(grids[bottom].tech));
            }
        }
        // How far the pads of any via reach from its origin, per layer and
        // axis: a via can attach to a pin from a stop that far outside it.
        let mut pad_reach = vec![[0; 2]; grids.len()];
        for via in self.vias.iter().filter(|via| via.stack.is_some()) {
            for shape in &via.shapes {
                if let Some(layer) = self.routing(shape.layer) {
                    let [x0, y0, x1, y1] = shape.rect;
                    let [x, y] = &mut pad_reach[layer];
                    *x = (*x).max(-x0).max(x1);
                    *y = (*y).max(-y0).max(y1);
                }
            }
        }
        let mut found = Vec::new();
        let mut done = BTreeSet::new();
        for net in &self.signal_nets {
            for connection in net.connections() {
                let targets = pin_names(self.design, &self.macros, connection).unwrap_or_default();
                for target in targets.into_iter().filter(|target| done.insert(*target)) {
                    let Ok(ports) = self.ports(pins, target, net.name) else {
                        continue;
                    };
                    for shape in ports.iter().flatten().cloned().flatten() {
                        let shape = &self.shapes[shape].geometry;
                        let Some(layer) = self.routing(shape.layer) else {
                            continue;
                        };
                        found.push((
                            layer,
                            access_region(&grids[layer], shape.rect, pad_reach[layer]),
                        ));
                        if let Some(window) = grids.get(layer + 1).and_then(|upper| {
                            offset_exit_region(upper, shape.rect, &lower_pads[layer])
                        }) {
                            found.push((layer + 1, window));
                        }
                    }
                }
            }
        }
        found
    }

    fn run(mut self, extent: Extent) -> Result<Inputs, Error> {
        self.omitted_rules();
        let die = self.die_box();
        self.die = die.map(|(lo, hi)| rect(doubled(lo), doubled(hi)));
        let mut grids = self.grids(die)?;
        for &(layer, at) in &self.added_tracks {
            if let Some(grid) = grids.get_mut(layer) {
                if let Err(index) = grid.tracks.binary_search(&at) {
                    grid.tracks.insert(index, at);
                }
            }
        }
        self.via_defs()?;
        let pins = self.pins()?;
        self.group_placed_cuts()?;
        self.blockages()?;
        self.wiring()?;
        let access = match extent {
            Extent::Die => Vec::new(),
            _ => self.access_regions(&grids, &pins),
        };
        let regions: Vec<(usize, Rect)> = match extent {
            Extent::Regions(regions) => regions
                .iter()
                .map(|&(layer, r)| (layer, doubled_rect(r)))
                .collect(),
            _ => Vec::new(),
        };
        if !matches!(extent, Extent::Die) {
            let drawn = self.existing_vias.iter().map(|via| {
                let at = doubled(via.location);
                rect(at, at)
            });
            let bounds = access
                .iter()
                .chain(&regions)
                .map(|&(_, r)| r)
                .chain(drawn)
                .reduce(union_bounds);
            crop(&mut grids, bounds.unwrap_or_default());
        }
        let layers = track_layers(&grids)?;
        // A cell of each layer is at least that layer's own track step.
        let mut least = vec![0; self.info.len()];
        for grid in &grids {
            least[grid.tech] = 2 * i128::from(grid.step);
        }
        let bins = Bins::new(self.shapes.iter().map(|s| s.geometry.extent()), &least)?;
        // Taken out of `self`, which the terminals below borrow mutably.
        let via_defs = std::mem::take(&mut self.vias);
        let defs: Vec<&ViaDef> = via_defs.iter().filter(|def| def.stack.is_some()).collect();
        // Every admitted pad contains the origin. Expand that point to the
        // greatest reach of any pad on the layer to bound the crossing search.
        let mut pad_bounds = vec![[0; 4]; grids.len()];
        for shape in defs.iter().flat_map(|def| &def.shapes) {
            if let Some(layer) = self.routing(shape.layer) {
                let b = &mut pad_bounds[layer];
                *b = union_bounds(*b, shape.rect);
            }
        }
        let contacts = ContactGeometry {
            widths: grids.iter().map(|grid| grid.width).collect(),
            via_pads: defs
                .iter()
                .map(|def| {
                    [def.conductors[0], def.conductors[1]].map(|layer| {
                        def.shapes
                            .iter()
                            .filter(|s| s.layer == layer && has_area(&s.rect))
                            .map(|s| s.rect)
                            .collect()
                    })
                })
                .collect(),
        };
        let vias: Vec<Via> = defs
            .iter()
            .map(|def| Via {
                name: def.name.clone(),
                bottom: def.stack.map_or(0, |s| s.0),
                top: def.stack.map_or(0, |s| s.1),
                cost: via_cost(def, &grids),
            })
            .collect();
        let built = (!matches!(extent, Extent::Die)).then(|| {
            let mut built = Built::new(&layers, &vias);
            for &(layer, r) in &regions {
                built.mark(layer, r, false);
            }
            for &(layer, r) in &access {
                built.mark(layer, r, true);
            }
            let by_name: HashMap<_, _> = vias
                .iter()
                .enumerate()
                .map(|(index, via)| (via.name.as_str(), index))
                .collect();
            built.drawn = self
                .existing_vias
                .iter()
                .filter_map(|via| {
                    let (x, y) = via.location;
                    Some((*by_name.get(via.name)?, x, y))
                })
                .collect();
            built
        });
        let holds = |m| built.as_ref().is_none_or(|built| built.holds(m));
        let graph = match Graph::with_access(&layers, &vias, &[], &[], Vec::new(), &[], &holds) {
            Ok(graph) => graph,
            Err(cause @ (DetailedError::EmptyGraph | DetailedError::EmptyLayer { .. }))
                if !self.findings.items.is_empty() =>
            {
                return Err(Error::IncompleteGrid {
                    cause,
                    findings: self.findings.items,
                    dropped_findings: self.findings.dropped,
                });
            }
            Err(cause) => return Err(Error::Kernel(cause)),
        };
        let drawing = Drawing {
            info: self.info.clone(),
            layers: grids
                .iter()
                .map(|grid| (grid.tech, grid.direction, grid.width))
                .collect(),
            vias: defs
                .iter()
                .map(|def| {
                    def.shapes
                        .iter()
                        .filter(|s| has_area(&s.rect))
                        .copied()
                        .collect()
                })
                .collect(),
            least: least.clone(),
        };
        let (mut move_shapes, flags) = self.moves(&graph, &drawing, &defs, &bins)?;
        let excluded = self.existing_cut_exclusions(&move_shapes, &flags, &bins)?;
        let reusable_vias = self.reusable_vias(&graph, &move_shapes, &bins);
        let ctx = Ctx {
            graph: &graph,
            grids: &grids,
            pad_bounds: &pad_bounds,
            blocked: &flags,
            excluded: &excluded,
            reusable_vias: &reusable_vias,
            bins: &bins,
            defs: &defs,
            shapes: &move_shapes,
            bounded: built.is_some(),
        };
        let mut port_shapes = Vec::new();
        let (nets, opened) = self.terminals(&ctx, &pins, &mut port_shapes)?;
        let indices: BTreeMap<_, _> = nets
            .iter()
            .enumerate()
            .map(|(i, net)| (net.name.as_str(), i))
            .collect();
        let excluded = excluded
            .into_iter()
            .filter_map(|(m, net)| {
                let &net = indices.get(net)?;
                Some((graph.get(m).expect("a move of the graph"), net))
            })
            .collect();
        let blocked: Vec<Move> = (0..graph.move_count())
            .filter(|&m| flags[m] && !opened.contains_key(&m))
            .map(|m| graph.get(m).expect("a move of the graph"))
            .collect();
        let reused_vias = reusable_vias
            .keys()
            .filter(|m| opened.contains_key(m))
            .map(|&m| graph.get(m).expect("an existing via move"))
            .collect();
        let reserved: Vec<_> = opened
            .into_iter()
            .map(|(m, net)| (graph.get(m).expect("a move of the graph"), net))
            .collect();
        let landings = landings(&nets, &layers, &contacts.via_pads).map_err(Error::Kernel)?;
        drop(graph);
        let mut pad_paths = BTreeMap::new();
        for landing in &landings {
            let AccessId {
                net,
                terminal,
                candidate,
            } = landing.id;
            let access = &nets[net].terminals[terminal].access[candidate];
            let port = &self.shapes[port_shapes[net][terminal].clone()];
            let path = access.pad_path(&grids[access.node.layer], port);
            move_shapes.push(drawing.access(access, path.as_deref().unwrap_or_default()));
            if let Some(path) = path {
                pad_paths.insert(landing.id, path);
            }
        }
        let mut graph =
            Graph::with_access(&layers, &vias, &blocked, &[], landings, &reserved, &holds)
                .map_err(Error::Kernel)?;
        contacts.install(&mut graph, &nets).map_err(Error::Kernel)?;
        // A build limited to regions lists no pair: its graph derives those of
        // a move when a route takes it.
        let conflicts = if built.is_some() {
            MoveConflicts::default()
        } else {
            conflicts(
                &self.info,
                &graph,
                &move_shapes,
                &least,
                detailed::MAX_CONFLICTS,
                MAX_CONFLICT_PROBES,
            )?
        };
        let counts = GraphCounts {
            nodes: graph.node_count(),
            moves: graph.move_count(),
            shapes: move_shapes.iter().map(Vec::len).sum(),
            conflicts: built.is_none().then_some(conflicts.different_net.len()),
            same_net_conflicts: built.is_none().then_some(conflicts.same_net.len()),
        };
        Ok(Inputs {
            obstacles: self
                .shapes
                .iter()
                .map(|shape| Obstacle {
                    layer: self.tech.layers[shape.geometry.layer].name.clone(),
                    rect: shape.geometry.rect,
                    rule_width: shape.geometry.rule_width,
                    source: shape.source,
                    net: shape.net.map(str::to_owned),
                })
                .collect(),
            layers,
            vias,
            contacts,
            pad_paths,
            drawing,
            routing_spacing: grids
                .iter()
                .map(|grid| {
                    let Info::Routing { spacing, .. } = &self.info[grid.tech] else {
                        unreachable!("grids contain routing layers")
                    };
                    (self.tech.layers[grid.tech].name.clone(), spacing.clone())
                })
                .collect(),
            blocked,
            conflicts: conflicts.different_net,
            same_net_conflicts: conflicts.same_net,
            excluded,
            reserved,
            reused_vias,
            built,
            counts,
            nets,
            omitted: self.omitted,
            pin_tracks: self.pin_tracks.into_inner().into_iter().collect(),
            illegal_vias: self.findings.illegal_vias,
            unverified: self.findings.unverified,
            findings: self.findings.items,
            dropped_findings: self.findings.dropped,
        })
    }

    /// Routing restrictions which the input model or the geometry checks omit.
    fn omitted_rules(&mut self) {
        if self.tech.manufacturing_grid.is_some() {
            self.add(
                Status::Unverified,
                "manufacturing_grid_unverified",
                "MANUFACTURINGGRID",
                "wire, access and via vertices are not checked against the manufacturing grid",
            );
        }
        for layer in &self.tech.layers {
            if let LayerKind::Cut(cut) = &layer.kind {
                if !cut.array_spacing.is_empty() {
                    self.add(
                        Status::Unverified,
                        "spacing_rules_unmodelled",
                        &layer.name,
                        "via cuts are not checked against the cut layer ARRAYSPACING",
                    );
                }
                if cut.width.is_some() {
                    self.add(
                        Status::Unverified,
                        "cut_width_unverified",
                        &layer.name,
                        "drawn via cuts are not checked against the cut layer WIDTH",
                    );
                }
            }
        }
        for kind in self.tech.omitted.kinds() {
            // Electrical extraction parameters do not constrain move geometry.
            if matches!(
                kind.keyword,
                "HEIGHT" | "THICKNESS" | "RESISTANCE" | "CAPACITANCE" | "EDGECAPACITANCE"
            ) {
                continue;
            }
            let location = match kind.context {
                OmissionContext::RoutingLayer => "routing layers",
                OmissionContext::CutLayer => "cut layers",
                OmissionContext::MacroPin
                    if kind.keyword.starts_with("ANTENNA") || kind.keyword == "SHAPE" =>
                {
                    "macro pins"
                }
                OmissionContext::Via if kind.keyword == "PROPERTY" => "via definitions",
                OmissionContext::Library
                    if matches!(
                        kind.keyword,
                        "CLEARANCEMEASURE" | "NOWIREEXTENSIONATPIN" | "USEMINSPACING" | "SPACING"
                    ) =>
                {
                    "the library"
                }
                _ => continue,
            };
            let keyword = kind.keyword;
            let code = if matches!(keyword, "SPACING" | "SPACINGTABLE" | "ARRAYSPACING") {
                "spacing_rules_unmodelled"
            } else {
                "routing_rule_unmodelled"
            };
            self.add(
                Status::Unverified,
                code,
                format!("{keyword} on {location}"),
                format!(
                    "{} {keyword} statements on {location} were omitted by the LEF reader",
                    kind.count
                ),
            );
        }
    }

    fn die_box(&mut self) -> Option<((i64, i64), (i64, i64))> {
        let die = self.design.die_area.as_ref()?;
        let bounds @ [lo, hi] = die.bounds()?;
        if !die.is_rectangle(bounds) {
            self.add(Status::Unverified, "die_outline_unverified", "DIEAREA",
                "the grid uses the die bounding box and does not clip moves to its polygonal outline");
        }
        Some((lo, hi))
    }

    /// Resolve every DEF statement before deriving any per-layer grid. A statement
    /// can supply tracks to several layers even if another name is unusable.
    fn track_statements(&mut self, layers: usize) -> Result<Vec<Vec<usize>>, Error> {
        let mut groups = vec![Vec::new(); layers];
        for (i, tracks) in self.design.tracks.iter().enumerate() {
            let subject = || format!("TRACKS {}", i + 1);
            validate_track_run(
                i128::from(tracks.start),
                i128::from(tracks.count),
                tracks.step,
            )
            .map_err(|reason| Error::Grid {
                layer: tracks.layers.first().cloned().unwrap_or_else(subject),
                reason,
            })?;
            if tracks.layers.is_empty() {
                self.add(
                    Status::Unsupported,
                    "track_layer_unsupported",
                    subject(),
                    "this TRACKS statement has no layer assignment",
                );
            }
            for name in &tracks.layers {
                if let Some(index) = self.layer(name).and_then(|at| self.routing(at)) {
                    let group = &mut groups[index];
                    if group.last() != Some(&i) {
                        group.push(i);
                    }
                } else {
                    self.add(
                        Status::Unsupported,
                        "track_layer_unsupported",
                        subject(),
                        format!("TRACKS names {name}, which is not a routing layer of the graph"),
                    );
                }
            }
        }
        Ok(groups)
    }

    fn grids(&mut self, die: Option<((i64, i64), (i64, i64))>) -> Result<Vec<Grid>, Error> {
        let mut grids = Vec::new();
        let kept: Vec<(usize, Direction, i64)> = self
            .info
            .iter()
            .enumerate()
            .filter_map(|(at, info)| match info {
                Info::Routing {
                    direction, width, ..
                } => Some((at, *direction, *width)),
                _ => None,
            })
            .collect();
        if kept.len() > detailed::MAX_LAYERS {
            return Err(Error::Kernel(DetailedError::TooManyLayers));
        }
        let statements = self.track_statements(kept.len())?;
        let mut remaining = detailed::MAX_NODES;
        for ((at, direction, width), statements) in kept.into_iter().zip(statements) {
            let name = self.tech.layers[at].name.clone();
            if width <= 0 {
                return Err(Error::Grid {
                    layer: name,
                    reason: "routing WIDTH must be positive",
                });
            }
            let wants = match direction {
                Direction::Horizontal => Axis::Y,
                Direction::Vertical => Axis::X,
            };
            let mut positions = Vec::new();
            let mut stated = None;
            let mut sideways = false;
            for i in statements {
                let tracks = &self.design.tracks[i];
                if tracks.axis != wants {
                    sideways = true;
                    continue;
                }
                append_tracks(
                    &mut positions,
                    &name,
                    i128::from(tracks.start),
                    i128::from(tracks.count),
                    tracks.step,
                    &mut remaining,
                )?;
                stated = Some(tracks.step);
            }
            if sideways {
                self.add(
                    Status::Unsupported,
                    "tracks_across_direction",
                    name.clone(),
                    format!(
                        "layer {name} has TRACKS across its preferred direction; they are not \
                         tracks of the graph"
                    ),
                );
            }
            let mut step = stated;
            if positions.is_empty() {
                let Some(((lo_x, lo_y), (hi_x, hi_y))) = die else {
                    return Err(Error::Grid {
                        layer: name.clone(),
                        reason: "no TRACKS statement names the layer and the design has no \
                                 DIEAREA to bound its LEF pitch grid",
                    });
                };
                let LayerKind::Routing(routing) = &self.tech.layers[at].kind else {
                    unreachable!("a routing layer of the graph")
                };
                let (pitch, offset) = across(routing, direction);
                if pitch <= 0 {
                    return Err(Error::Grid {
                        layer: name.clone(),
                        reason: "PITCH must be positive",
                    });
                }
                let (lo, hi) = match direction {
                    Direction::Horizontal => (lo_y, hi_y),
                    Direction::Vertical => (lo_x, hi_x),
                };
                let pitch2 = i128::from(pitch);
                let first =
                    i128::from(lo) + (i128::from(offset) - i128::from(lo)).rem_euclid(pitch2);
                let count = (i128::from(hi) - first).div_euclid(pitch2) + 1;
                append_tracks(&mut positions, &name, first, count, pitch, &mut remaining)?;
                step = Some(pitch);
            }
            positions.sort_unstable();
            positions.dedup();
            // Both endpoints passed the kernel coordinate limit before expansion.
            let step = positions
                .windows(2)
                .map(|w| w[1].abs_diff(w[0]) as i64)
                .min()
                .or(step)
                .unwrap_or(1);
            grids.push(Grid {
                tech: at,
                direction,
                width,
                first_track_step: positions
                    .get(1)
                    .map_or(step.unsigned_abs(), |&next| next.abs_diff(positions[0])),
                tracks: positions,
                step,
            });
        }
        Ok(grids)
    }

    fn via_layer(&mut self, via: &str, name: &str) -> Option<usize> {
        let layer = self.layer(name);
        if layer.is_none() {
            self.add(
                Status::Unsupported,
                "layer_unknown",
                via.to_owned(),
                format!("via {via} has a shape on undeclared layer {name}"),
            );
        }
        layer
    }

    fn charge_via_shapes(&mut self, count: usize) -> Result<(), Error> {
        self.via_definition_budget = self
            .via_definition_budget
            .checked_sub(count)
            .ok_or(Error::WorkLimit("via definition shapes"))?;
        Ok(())
    }

    fn via_rect(
        &mut self,
        drawing: &mut ViaDrawing,
        layer: usize,
        corners: [(i64, i64); 2],
    ) -> Result<(), Error> {
        self.charge_via_shapes(1)?;
        drawing.add_outline([LayerRect::new(
            layer,
            rect(doubled(corners[0]), doubled(corners[1])),
        )]);
        Ok(())
    }

    fn via_polygon(
        &mut self,
        drawing: &mut ViaDrawing,
        name: &str,
        layer: usize,
        points: &[(i64, i64)],
    ) -> Result<(), Error> {
        let points: Vec<_> = points.iter().copied().map(doubled).collect();
        let (parts, boxed) = self.polygon_shapes(
            name,
            layer,
            &points,
            self.via_definition_budget,
            "via definition shapes",
        )?;
        drawing.obstacle_only |= boxed;
        self.charge_via_shapes(parts.len())?;
        drawing.add_outline(parts);
        Ok(())
    }

    /// The shapes of a DEF via, about its origin.
    fn def_via(&mut self, via: &def::Via) -> Result<ViaDrawing, Error> {
        let mut drawing = ViaDrawing::default();
        match &via.definition {
            ViaDefinition::Fixed(list) => {
                for shape in list {
                    let Some(layer) = self.via_layer(&via.name, &shape.layer) else {
                        drawing.obstacle_only = true;
                        continue;
                    };
                    match &shape.geometry {
                        ViaGeometry::Rect(corners) => {
                            self.via_rect(&mut drawing, layer, *corners)?
                        }
                        ViaGeometry::Polygon(points) => {
                            self.via_polygon(&mut drawing, &via.name, layer, points)?;
                        }
                    }
                }
            }
            ViaDefinition::Generated(rule) => {
                let mut layers = [None; 3];
                for (slot, name) in layers.iter_mut().zip(&rule.layers) {
                    *slot = self.via_layer(&via.name, name);
                }
                drawing.conductors.extend(
                    [layers[0], layers[2]]
                        .into_iter()
                        .flatten()
                        .filter(|&layer| self.is_conductor(layer)),
                );
                let [Some(bottom), Some(cut), Some(top)] = layers else {
                    drawing.obstacle_only = true;
                    return Ok(drawing);
                };
                let (rows, columns) = rule.row_col.unwrap_or((1, 1));
                if rule.pattern.is_some()
                    || rows < 1
                    || columns < 1
                    || rows.saturating_mul(columns) > MAX_CUTS
                {
                    self.add(
                        Status::Unsupported,
                        "via_array_unsupported",
                        via.name.clone(),
                        format!(
                            "via {} has a PATTERN or a cut array beyond {MAX_CUTS} cuts; it is \
                             not drawn",
                            via.name
                        ),
                    );
                    drawing.obstacle_only = true;
                    return Ok(drawing);
                }
                self.charge_via_shapes((rows * columns) as usize + 2)?;
                drawing.obstacle_only = !self.generator_allows(&via.name, rule);
                let (pads, cuts) = rule.rectangles(rows, columns);
                for rect in cuts {
                    drawing.add_outline([LayerRect::new(cut, rect)]);
                }
                for (pad, layer) in pads.into_iter().zip([bottom, top]) {
                    drawing.add_outline([LayerRect::new(layer, pad)]);
                }
            }
        }
        Ok(drawing)
    }

    /// Compare the DEF array parameters with the named LEF generator. Offsets
    /// reduce the available enclosure on the nearer of each pair of sides.
    fn generator_allows(&mut self, name: &str, via: &def::GeneratedVia) -> bool {
        let Some(rule) = self.tech.via_rules.iter().find(|r| r.name == via.rule) else {
            self.add(
                Status::Unverified,
                "via_rule_unverified",
                name,
                format!("the LEF generator {} is unavailable", via.rule),
            );
            return true;
        };
        let [bottom, cut, top] = &via.layers;
        let (rows, columns) = via.row_col.unwrap_or((1, 1));
        let [lo, hi] = rule.cut.rect;
        let sizes = (hi.0.abs_diff(lo.0), hi.1.abs_diff(lo.1));
        let (cx, cy) = via.cut_size;
        let (sx, sy) = via.cut_spacing;
        let mut fits = rule.cut.name == *cut
            && cx > 0
            && cy > 0
            && sizes == (cx as u64, cy as u64)
            && (columns == 1 || i128::from(cx) + i128::from(sx) >= i128::from(rule.cut.spacing.0))
            && (rows == 1 || i128::from(cy) + i128::from(sy) >= i128::from(rule.cut.spacing.1));
        for (side, layer) in [bottom, top].into_iter().enumerate() {
            let Some(pad) = rule.routing.iter().find(|r| r.name == *layer) else {
                fits = false;
                break;
            };
            let (x, y) = via.enclosure[side];
            let (dx, dy) = via.offset.unwrap_or_default()[side];
            let (x, y) = (
                i128::from(x) - i128::from(dx).abs(),
                i128::from(y) - i128::from(dy).abs(),
            );
            let (a, b) = (i128::from(pad.enclosure.0), i128::from(pad.enclosure.1));
            fits &= (x >= a && y >= b) || (x >= b && y >= a);
            if let Some((min, max)) = pad.width {
                if let Some(Info::Routing { width, .. }) = self.layer(layer).map(|i| &self.info[i])
                {
                    fits &= (min..=max).contains(width);
                }
            }
        }
        if !fits {
            self.add(Status::Illegal, "via_generator_mismatch", name,
                format!("via {name} does not satisfy the layers, cut geometry, width or enclosure of generator {}", via.rule));
        }
        fits
    }

    /// Every via a route may name, and the via definitions of the graph.
    fn via_defs(&mut self) -> Result<(), Error> {
        let mut reported = BTreeSet::new();
        let mut names = BTreeSet::new();
        for via in &self.design.vias {
            if !names.insert(via.name.as_str()) {
                continue;
            }
            let drawing = self.def_via(via)?;
            let def = self.finish_via(&via.name, drawing, &mut reported)?;
            self.vias.push(def);
        }
        let tech = self.tech;
        for via in &tech.vias {
            if !names.insert(via.name.as_str()) {
                continue;
            }
            let drawing = self.lef_via(via)?;
            let def = self.finish_via(&via.name, drawing, &mut reported)?;
            self.vias.push(def);
        }
        Ok(())
    }

    /// The shapes of a fixed LEF via, about its origin.
    fn lef_via(&mut self, via: &lef::Via) -> Result<ViaDrawing, Error> {
        let mut drawing = ViaDrawing::default();
        for entry in &via.layers {
            let Some(layer) = self.via_layer(&via.name, &entry.name) else {
                drawing.obstacle_only = true;
                continue;
            };
            if entry.shapes.iter().any(|shape| match shape {
                lef::ViaShape::Rect { mask, .. } | lef::ViaShape::Polygon { mask, .. } => {
                    mask.is_some()
                }
            }) {
                self.add(
                    Status::Unverified,
                    "via_mask_unverified",
                    &via.name,
                    format!(
                        "via geometry on {} is checked without its mask assignment",
                        entry.name
                    ),
                );
            }
            for shape in &entry.shapes {
                match shape {
                    lef::ViaShape::Rect { corners, .. } => {
                        self.via_rect(&mut drawing, layer, *corners)?
                    }
                    lef::ViaShape::Polygon { points, .. } => {
                        self.via_polygon(&mut drawing, &via.name, layer, points)?;
                    }
                }
            }
        }
        Ok(drawing)
    }

    /// The routing layers a via joins, once its enclosure is checked.
    fn finish_via(
        &mut self,
        name: &str,
        drawing: ViaDrawing,
        reported: &mut BTreeSet<usize>,
    ) -> Result<ViaDef, Error> {
        let ViaDrawing {
            shapes,
            outlines,
            obstacle_only,
            mut conductors,
        } = drawing;
        conductors.extend(
            shapes
                .iter()
                .filter(|s| self.is_conductor(s.layer))
                .map(|s| s.layer),
        );
        conductors.sort_unstable();
        conductors.dedup();
        let stack = match conductors.as_slice() {
            [a, b] if !obstacle_only => {
                if let Some(skipped) = (*a + 1..*b).find(|&layer| self.is_conductor(layer)) {
                    self.add(
                        Status::Unsupported,
                        "via_stack_unsupported",
                        name,
                        format!(
                            "via {name} has no landing on intervening conductor {}",
                            self.tech.layers[skipped].name
                        ),
                    );
                    None
                } else {
                    self.routing(*a).zip(self.routing(*b))
                }
            }
            [_, _] => None,
            _ => {
                self.add(
                    Status::Unsupported,
                    "via_layers_unsupported",
                    name,
                    format!("via {name} does not join exactly two conductor layers"),
                );
                None
            }
        };
        let mut def = ViaDef {
            name: name.to_owned(),
            stack,
            conductors,
            shapes,
        };
        // A wide landing may be drawn as several narrow rectangles. Give
        // every piece the width bound of the complete pad on its layer.
        let mut pad_bounds = BTreeMap::new();
        for s in &def.shapes {
            if self.is_conductor(s.layer) {
                pad_bounds
                    .entry(s.layer)
                    .and_modify(|b| *b = union_bounds(*b, s.rect))
                    .or_insert(s.rect);
            }
        }
        for s in &mut def.shapes {
            if let Some(&bounds) = pad_bounds.get(&s.layer) {
                s.rule_width = rect_width(bounds);
            }
        }
        let cuts = self.group_cuts(&mut def.shapes, &outlines)?;
        if def.stack.is_some() {
            let pads = [def.conductors[0], def.conductors[1]].map(|layer| {
                def.shapes
                    .iter()
                    .filter(|s| s.layer == layer && has_area(&s.rect))
                    .map(|s| s.rect)
                    .collect::<Vec<_>>()
            });
            if cuts.is_empty() {
                self.add(
                    Status::Illegal,
                    "via_without_cut",
                    name,
                    format!("via {name} has no cut with positive area"),
                );
                def.stack = None;
            } else if let Some(problem) = self.check_enclosure(&def, &cuts, &pads, reported)? {
                self.add(Status::Illegal, "via_enclosure", name, problem);
                def.stack = None;
            } else if let Some(problem) = self.check_cut_spacing(name, &cuts)? {
                self.add(Status::Illegal, "via_cut_spacing", name, problem);
                def.stack = None;
            } else {
                for (&layer, pad) in def.conductors.iter().zip(&pads) {
                    if !connected_landing(pad, &mut self.pad_budget)? {
                        self.add(
                            Status::Unsupported,
                            "via_landing_unsupported",
                            name,
                            format!(
                                "on {} the pad must be connected and reach the track crossing",
                                self.tech.layers[layer].name
                            ),
                        );
                        def.stack = None;
                        break;
                    }
                }
            }
        }
        Ok(def)
    }

    /// Whether the metal of `def` encloses each of its cuts as its cut
    /// layer requires; the first failure, as a message.
    fn check_enclosure(
        &mut self,
        def: &ViaDef,
        cuts: &[Vec<LayerRect>],
        pads: &[Vec<Rect>; 2],
        reported: &mut BTreeSet<usize>,
    ) -> Result<Option<String>, Error> {
        let [below, above] = pads;
        for cut in cuts {
            let cut_layer = cut[0].layer;
            let Info::Cut {
                spacing,
                enclosures,
                conditional,
                ..
            } = &self.info[cut_layer]
            else {
                continue;
            };
            let name = self.tech.layers[cut_layer].name.clone();
            if !(def.conductors[0] < cut_layer && cut_layer < def.conductors[1]) {
                return Ok(Some(format!(
                    "a cut of via {} on {name} is outside its conductor stack",
                    def.name
                )));
            }
            let (missing_spacing, conditional) = (spacing.edge.is_none(), *conditional);
            let enclosures: Vec<(Option<Side>, i64, i64)> = enclosures.clone();
            if reported.insert(cut_layer) {
                if missing_spacing {
                    self.add(
                        Status::Unverified,
                        "cut_spacing_unverified",
                        name.clone(),
                        format!(
                            "cut layer {name} declares no edge-to-edge SPACING between cuts of \
                             different nets; edge clearance between cuts of different nets is unverified"
                        ),
                    );
                }
                if enclosures.is_empty() || conditional > 0 {
                    self.add(
                        Status::Unverified,
                        "enclosure_unverified",
                        name.clone(),
                        format!(
                            "cut layer {name} gives {} unconditional ENCLOSURE entries to check \
                             and {} with a condition, which are not checked",
                            enclosures.len(),
                            conditional
                        ),
                    );
                }
            }
            for (pads, which) in [(below, "below"), (above, "above")] {
                self.pad_budget = self
                    .pad_budget
                    .checked_sub(pads.len().saturating_mul(cut.len()))
                    .ok_or(Error::WorkLimit("via pad comparisons"))?;
                if !pads
                    .iter()
                    .any(|pad| cut.iter().any(|s| overlaps(pad, &s.rect)))
                {
                    return Ok(Some(format!(
                        "a cut of via {} on {} touches no metal {which} it",
                        def.name, self.tech.layers[cut_layer].name
                    )));
                }
            }
            for (named, first, second) in enclosures {
                let mut check =
                    |pads: &[Rect]| enclosure_ok(pads, cut, first, second, &mut self.pad_budget);
                let (ok, sides) = match named {
                    None => (check(below)? && check(above)?, "on either side of"),
                    Some(Side::Below) => (check(below)?, "below"),
                    Some(Side::Above) => (check(above)?, "above"),
                };
                if !ok {
                    return Ok(Some(format!(
                        "the metal {sides} a cut of via {} on {} covers it by less than {first} \
                         and {second} database units",
                        def.name, self.tech.layers[cut_layer].name
                    )));
                }
            }
        }
        Ok(None)
    }

    /// Group the connected outlines before checking enclosure or spacing.
    /// An outline starts as one cut, even when decomposed into slabs.
    fn group_cuts(
        &mut self,
        shapes: &mut [LayerRect],
        outlines: &[Range<usize>],
    ) -> Result<Vec<Vec<LayerRect>>, Error> {
        let pieces: Vec<(usize, usize)> = outlines
            .iter()
            .enumerate()
            .flat_map(|(cut, range)| range.clone().map(move |i| (cut, i)))
            .filter(|&(_, i)| {
                matches!(self.info[shapes[i].layer], Info::Cut { .. }) && has_area(&shapes[i].rect)
            })
            .collect();
        let bins = Bins::new(
            pieces
                .iter()
                .map(|&(_, i)| (shapes[i].layer, shapes[i].rect)),
            &[],
        )?;
        let mut parents: Vec<_> = (0..outlines.len()).collect();
        for (p, &(cut, i)) in pieces.iter().enumerate() {
            let shape = &shapes[i];
            for found in bins.near(&LayerRect::new(shape.layer, shape.rect), 0) {
                self.pad_budget = self
                    .pad_budget
                    .checked_sub(1)
                    .ok_or(Error::WorkLimit("via pad comparisons"))?;
                let (other_cut, j) = pieces[found];
                if found > p && cut != other_cut && conducts(&shape.rect, &shapes[j].rect) {
                    let a = cut_root(&mut parents, cut);
                    let b = cut_root(&mut parents, other_cut);
                    parents[a.max(b)] = a.min(b);
                }
            }
        }
        let mut groups = vec![Vec::new(); outlines.len()];
        for (cut, i) in pieces {
            groups[cut_root(&mut parents, cut)].push(i);
        }
        let mut cuts = Vec::new();
        for group in groups.into_iter().filter(|g| !g.is_empty()) {
            let center = self.info[shapes[group[0]].layer]
                .uses_cut_center()
                .then(|| {
                    let bounds = group
                        .iter()
                        .map(|&i| shapes[i].rect)
                        .reduce(|a, b| {
                            [
                                a[0].min(b[0]),
                                a[1].min(b[1]),
                                a[2].max(b[2]),
                                a[3].max(b[3]),
                            ]
                        })
                        .expect("a cut contains at least one rectangle");
                    ((bounds[0] + bounds[2]) / 2, (bounds[1] + bounds[3]) / 2)
                });
            cuts.push(
                group
                    .into_iter()
                    .map(|i| {
                        shapes[i].cut_center = center;
                        shapes[i]
                    })
                    .collect(),
            );
        }
        Ok(cuts)
    }

    /// Find the first pair of distinct cuts that breaks the same-net spacing.
    fn check_cut_spacing(
        &mut self,
        name: &str,
        cuts: &[Vec<LayerRect>],
    ) -> Result<Option<String>, Error> {
        let pieces: Vec<_> = cuts
            .iter()
            .enumerate()
            .flat_map(|(cut, shapes)| shapes.iter().map(move |s| (cut, s)))
            .collect();
        let bins = Bins::new(pieces.iter().map(|(_, s)| s.extent()), &[])?;
        for (i, &(cut, shape)) in pieces.iter().enumerate() {
            let Info::Cut {
                same_net_spacing, ..
            } = self.info[shape.layer]
            else {
                continue;
            };
            for found in bins.near(shape, same_net_spacing.radius()) {
                self.pad_budget = self
                    .pad_budget
                    .checked_sub(1)
                    .ok_or(Error::WorkLimit("via pad comparisons"))?;
                let (other_cut, other) = pieces[found];
                if found > i && cut != other_cut && same_net_spacing.violated(shape, other) {
                    let layer = &self.tech.layers[shape.layer];
                    return Ok(Some(format!(
                        "two cuts of via {name} on {} are closer than its SPACING",
                        layer.name
                    )));
                }
            }
        }
        Ok(None)
    }

    /// Resolve a terminal to the port shapes already drawn during placement.
    fn ports<'p>(
        &self,
        pins: &'p PlacedPins<'a>,
        name: PinName<'a>,
        net: &str,
    ) -> Result<&'p [Option<Range<usize>>], MissingPorts> {
        let problem = |code, message| MissingPorts {
            problem: InputProblem { code, message },
            count: None,
        };
        if let Some(pin) = pins.get(&name) {
            if let Some(owner) = pin.assigned_net.filter(|owner| *owner != net) {
                return Err(problem(
                    "pin_net_mismatch",
                    format!(
                        "{} is assigned to {owner} in PINS and named on {net}",
                        name.label()
                    ),
                ));
            }
            if pin.ports.is_empty() {
                return Err(problem(
                    "pin_off_stack",
                    format!("{} has no ports", name.label()),
                ));
            }
            return Ok(&pin.ports);
        }
        let PinName::Component(component, pin) = name else {
            return Err(problem(
                "pin_unknown",
                format!("the DEF has no {}", name.label()),
            ));
        };
        let Some(c) = self.components.get(component) else {
            return Err(problem(
                "component_unknown",
                format!("the DEF has no component {component}"),
            ));
        };
        let Some(m) = self.macros.get(c.model.as_str()) else {
            return Err(problem(
                "cell_unknown",
                format!("the LEF files do not describe {}", c.model),
            ));
        };
        let Some(pin_def) = m.pins.iter().find(|p| p.name == pin) else {
            return Err(problem(
                "pin_unknown",
                format!("the LEF cell {} has no pin {pin}", m.name),
            ));
        };
        let (code, message) = if c.placement.position().is_none() {
            ("pin_unplaced", format!("{component} is not placed"))
        } else {
            (
                "macro_without_size",
                format!(
                    "the LEF cell {} declares no SIZE for this orientation",
                    m.name
                ),
            )
        };
        Err(MissingPorts {
            problem: InputProblem { code, message },
            count: Some(pin_def.ports.len()),
        })
    }

    fn top_port(&mut self, name: &str, port: &def::Port) -> Result<Option<Geometry>, Error> {
        let Some(position) = port.placement.position() else {
            return Ok(None);
        };
        Ok(Some(self.def_geometry(
            &format!("PIN {name}"),
            &port.shapes,
            |(x, y)| {
                let (x, y) = position.orientation.rotate(x, y);
                (
                    x + 2 * i128::from(position.location.0),
                    y + 2 * i128::from(position.location.1),
                )
            },
        )?))
    }

    /// The pin metal and the observations of every component, and the
    /// top-level pins.
    fn pins(&mut self) -> Result<PlacedPins<'a>, Error> {
        let mut pins = BTreeMap::new();
        let design = self.design;
        for component in &design.components {
            if let Some(halo) = &component.options.route_halo {
                self.add(
                    Status::Unsupported,
                    "route_halo",
                    component.name.clone(),
                    format!(
                        "component {} has + ROUTEHALO {} {} {}; routing halos are not enforced",
                        component.name, halo.distance, halo.min_layer, halo.max_layer
                    ),
                );
            }
            let Some(position) = component.placement.position() else {
                continue;
            };
            let Some(&macro_) = self.macros.get(component.model.as_str()) else {
                continue;
            };
            let Some(size) = placement_size(macro_, position) else {
                self.add(
                    Status::Unverified,
                    "macro_geometry_unplaced",
                    &component.name,
                    format!(
                        "macro {} has no SIZE to locate its pin metal and OBS in this orientation",
                        macro_.name
                    ),
                );
                continue;
            };
            let place = |point| {
                on_component(
                    position.orientation,
                    position.location,
                    size,
                    macro_.origin,
                    point,
                )
            };
            for pin in &macro_.pins {
                let name = PinName::Component(&component.name, &pin.name);
                let net = self
                    .pin_nets
                    .get(&(component.name.as_str(), pin.name.as_str()))
                    .copied()
                    .flatten();
                let mut ports = Vec::new();
                let label = name.label();
                for port in &pin.ports {
                    let geometry = self.macro_geometry(&label, &port.geometry, place)?;
                    ports.push(Some(self.push_geometry(geometry, Source::Pin, net)?));
                }
                pins.insert(
                    name,
                    PlacedPin {
                        ports,
                        assigned_net: None,
                    },
                );
            }
            let obs = self.macro_geometry(
                &format!("OBS of {}", component.name),
                &macro_.obstructions,
                place,
            )?;
            self.push_geometry(obs, Source::Observation, None)?;
        }
        for pin in &design.pins {
            let net = self
                .signal_names
                .contains(pin.net.as_str())
                .then_some(pin.net.as_str());
            if pin
                .ports
                .iter()
                .flat_map(|port| &port.shapes)
                .any(|shape| match shape {
                    PinShape::Rect { rule, .. } | PinShape::Polygon { rule, .. } => rule.is_some(),
                })
            {
                self.add(
                    Status::Unsupported,
                    "pin_rule_unsupported",
                    format!("PIN {}", pin.name),
                    format!(
                        "a shape of top-level pin {} states + SPACING or + DESIGNRULEWIDTH, \
                         which is not enforced",
                        pin.name
                    ),
                );
            }
            let mut ports = Vec::new();
            for port in &pin.ports {
                let shapes = self
                    .top_port(&pin.name, port)?
                    .map(|geometry| self.push_geometry(geometry, Source::Pin, net))
                    .transpose()?;
                ports.push(shapes);
            }
            pins.insert(
                PinName::Top(&pin.name),
                PlacedPin {
                    ports,
                    assigned_net: Some(&pin.net),
                },
            );
        }
        Ok(pins)
    }

    /// Cut pieces in pins and OBS share a center when they form one outline,
    /// including pieces supplied by separate shape and layer statements.
    fn group_placed_cuts(&mut self) -> Result<(), Error> {
        let (indices, mut shapes): (Vec<_>, Vec<_>) = self
            .shapes
            .iter()
            .enumerate()
            .filter(|(_, shape)| self.info[shape.geometry.layer].uses_cut_center())
            .map(|(i, shape)| (i, shape.geometry))
            .unzip();
        let outlines: Vec<_> = (0..shapes.len()).map(|i| i..i + 1).collect();
        self.group_cuts(&mut shapes, &outlines)?;
        for (i, shape) in indices.into_iter().zip(shapes) {
            self.shapes[i].geometry.cut_center = shape.cut_center;
        }
        Ok(())
    }

    fn blockages(&mut self) -> Result<(), Error> {
        for blockage in &self.design.blockages {
            let Blockage::Layer(layer) = blockage else {
                continue;
            };
            if matches!(
                layer.purpose,
                Some(BlockagePurpose::Slots) | Some(BlockagePurpose::Fills)
            ) {
                continue;
            }
            if let Some(mask) = layer.mask {
                self.add(
                    Status::Unverified,
                    "blockage_mask_unverified",
                    &layer.layer,
                    format!("the MASK {mask} blockage is applied to every mask on this layer"),
                );
            }
            if let Some(rule) = &layer.rule {
                let what = match rule {
                    PinRule::Spacing(_) => "SPACING",
                    PinRule::DesignRuleWidth(_) => "DESIGNRULEWIDTH",
                };
                self.add(
                    Status::Unsupported,
                    "blockage_rule_unsupported",
                    layer.layer.clone(),
                    format!(
                        "a blockage on {} states + {what}, which is not enforced; only its \
                         shapes block",
                        layer.layer
                    ),
                );
            }
            let Some(at) = self.layer(&layer.layer) else {
                self.add(
                    Status::Unsupported,
                    "layer_unknown",
                    layer.layer.clone(),
                    format!("a blockage names undeclared layer {}", layer.layer),
                );
                continue;
            };
            for shape in &layer.shapes {
                match shape {
                    ViaGeometry::Rect([a, b]) => {
                        let mut part = [LayerRect::new(at, rect(doubled(*a), doubled(*b)))];
                        self.declare_width(layer.rule.as_ref(), &mut part);
                        self.push(part[0], Source::Blockage, None)?;
                    }
                    ViaGeometry::Polygon(points) => {
                        let points: Vec<_> = points.iter().map(|p| doubled(*p)).collect();
                        let room = self.obstacle_limit - self.shapes.len();
                        let (mut parts, _) = self.polygon_shapes(
                            &layer.layer,
                            at,
                            &points,
                            room,
                            "obstacle shapes",
                        )?;
                        self.declare_width(layer.rule.as_ref(), &mut parts);
                        for part in parts {
                            self.push(part, Source::Blockage, None)?;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// The width of a wire and, on a regular net, the extension of its ends
    /// that state none; else a code and a message.
    fn wire_size(
        &mut self,
        record: &DefNet,
        special: bool,
        segment: &RouteSegment,
        layer: usize,
    ) -> Result<(i64, Option<i64>), InputProblem> {
        let name = &self.tech.layers[layer].name;
        let unknown = || InputProblem {
            code: "wire_width_unknown",
            message: format!(
                "a wire of net {} on {name} has no width; it is not drawn",
                record.name
            ),
        };
        if special {
            return segment.width.map(|width| (width, None)).ok_or_else(unknown);
        }
        let rule = match &segment.taper {
            Some(Taper::Default) => None,
            Some(Taper::Rule(rule)) => Some(rule),
            None => record.non_default_rule.as_ref(),
        };
        let Some(rule) = rule else {
            return match &self.tech.layers[layer].kind {
                LayerKind::Routing(routing) => Ok((routing.width, None)),
                _ => Err(unknown()),
            };
        };
        if segment.taper.is_some() {
            self.add(
                Status::Unsupported,
                "taper_rule_unsupported",
                record.name.clone(),
                format!(
                    "a wire of net {} on {name} is under TAPERRULE {rule}; its width is read \
                     from the rule and its spacing is not checked",
                    record.name
                ),
            );
        }
        let found = self
            .design
            .non_default_rules
            .iter()
            .find(|known| known.name == *rule)
            .and_then(|known| known.layers.iter().find(|l| l.layer == *name));
        match found {
            Some(found) => Ok((found.width, found.wire_extension)),
            None => Err(InputProblem {
                code: "rule_unknown",
                message: format!(
                    "the DEF gives no width on {name} for the rule {rule} of net {}; the wire \
                     is not drawn",
                    record.name
                ),
            }),
        }
    }

    /// Place a via's obstacles and return the conductor after the transition.
    fn place_via(
        &mut self,
        via: &'a ViaReference,
        location: (i64, i64),
        from: usize,
        record: &str,
        net: Option<&'a str>,
    ) -> Result<usize, Error> {
        let Some(def) = self.vias.iter().find(|def| def.name == via.name) else {
            self.add(
                Status::Unsupported,
                "via_unknown",
                via.name.clone(),
                format!("no via is named {}", via.name),
            );
            return Ok(from);
        };
        let at = doubled(location);
        let start = self.shapes.len();
        let shapes = def.shapes.iter().filter(|shape| has_area(&shape.rect));
        self.check_obstacle_room(shapes.clone().count())?;
        let turn = |(x, y): (i128, i128)| {
            let (x, y) = via.orientation.map_or((x, y), |o| o.rotate(x, y));
            (x + at.0, y + at.1)
        };
        self.shapes.extend(shapes.map(|s| Shape2 {
            geometry: s.placed(turn),
            source: Source::Wiring,
            net,
        }));
        if let Some(owner) = net.filter(|_| def.stack.is_some() && def.conductors.contains(&from)) {
            // The graph represents the library drawing. A rotated reference
            // can use it too if its actual rectangles are identical.
            let unchanged = via.orientation.is_none_or(|o| o == lef::Orientation::N) || {
                let mut original: Vec<_> = def
                    .shapes
                    .iter()
                    .filter(|shape| has_area(&shape.rect))
                    .map(|shape| (shape.layer, shape.rect))
                    .collect();
                let mut placed: Vec<_> = self.shapes[start..]
                    .iter()
                    .map(|shape| {
                        let [x0, y0, x1, y1] = shape.geometry.rect;
                        (
                            shape.geometry.layer,
                            [x0 - at.0, y0 - at.1, x1 - at.0, y1 - at.1],
                        )
                    })
                    .collect();
                original.sort_unstable();
                placed.sort_unstable();
                original == placed
            };
            if unchanged {
                self.existing_vias.push(ExistingVia {
                    name: &via.name,
                    location,
                    owner,
                    shapes: start..self.shapes.len(),
                });
            }
        }
        Ok(match def.conductors.as_slice() {
            [a, b] if *a == from => *b,
            [a, b] if *b == from => *a,
            _ => {
                self.add(
                    Status::Unverified,
                    "via_layer_mismatch",
                    record,
                    format!(
                        "via {} at ({}, {}) has no transition from layer {}. The continuation uses that layer",
                        via.name, at.0 / 2, at.1 / 2, self.tech.layers[from].name,
                    ),
                );
                from
            }
        })
    }

    fn segment(
        &mut self,
        record: &'a DefNet,
        special: bool,
        segment: &'a RouteSegment,
    ) -> Result<(), Error> {
        if let Some(width) = segment.width.filter(|&width| width <= 0) {
            return Err(Error::WireWidth {
                net: record.name.clone(),
                layer: segment.layer.clone(),
                width,
            });
        }
        let net = self
            .signal_names
            .contains(record.name.as_str())
            .then_some(record.name.as_str());
        let Some(mut layer) = self.layer(&segment.layer) else {
            self.add(
                Status::Unsupported,
                "layer_unknown",
                record.name.clone(),
                format!(
                    "a wire of net {} runs on undeclared layer {}",
                    record.name, segment.layer
                ),
            );
            return Ok(());
        };
        let mut previous: Option<&RoutePoint> = None;
        let mut incoming = None;
        for point in &segment.points {
            let here = doubled(point.location);
            if let Some(from) = previous {
                match self.wire_size(record, special, segment, layer) {
                    Ok((width, _)) if width <= 0 => {
                        return Err(Error::WireWidth {
                            net: record.name.clone(),
                            layer: self.tech.layers[layer].name.clone(),
                            width,
                        });
                    }
                    Ok(size) if from.location == point.location => {
                        self.zero_length_wire(record, special, size, layer, [from, point], net)?;
                    }
                    Ok(size) => {
                        incoming = self.draw_wire(
                            record,
                            special,
                            size,
                            layer,
                            [from, point],
                            net,
                            incoming,
                        )?;
                    }
                    Err(problem) => {
                        self.add(
                            Status::Unsupported,
                            problem.code,
                            &record.name,
                            problem.message,
                        );
                        if from.location != point.location {
                            incoming = None;
                        }
                    }
                }
            }
            for via in &point.vias {
                incoming = None;
                layer = self.place_via(via, point.location, layer, &record.name, net)?;
            }
            for [x1, y1, x2, y2] in &point.patches {
                let patch = rect(
                    (here.0 + 2 * i128::from(*x1), here.1 + 2 * i128::from(*y1)),
                    (here.0 + 2 * i128::from(*x2), here.1 + 2 * i128::from(*y2)),
                );
                self.push(LayerRect::new(layer, patch), Source::Wiring, net)?;
            }
            previous = Some(point);
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_wire(
        &mut self,
        record: &DefNet,
        special: bool,
        size: (i64, Option<i64>),
        layer: usize,
        [from, to]: [&RoutePoint; 2],
        net: Option<&'a str>,
        previous_delta: Option<(i128, i128)>,
    ) -> Result<Option<(i128, i128)>, Error> {
        let Some(stroke) = existing_wire(from, to, size, special, previous_delta) else {
            self.add(
                Status::Unsupported,
                "wire_not_manhattan",
                &record.name,
                format!(
                    "a wire of net {} on {} is diagonal and cannot be drawn",
                    record.name, self.tech.layers[layer].name
                ),
            );
            return Ok(None);
        };
        if let Some((bounds, short_arm)) = stroke.bend {
            if short_arm {
                self.add(
                    Status::Unverified,
                    "short_bend_unverified",
                    &record.name,
                    format!(
                        "on {} the bend at {:?} has an arm shorter than half the wire width. Its square envelope is blocked",
                        self.tech.layers[layer].name, from.location
                    ),
                );
            }
            self.push(
                LayerRect::new(layer, bounds).with_width(2 * i128::from(size.0)),
                Source::Wiring,
                net,
            )?;
        }
        self.push(
            LayerRect::new(layer, stroke.body).with_width(2 * i128::from(size.0)),
            Source::Wiring,
            net,
        )?;
        Ok(Some(stroke.delta))
    }

    /// The metal of two coincident path points. They give the extensions
    /// no direction, so the longer one is blocked both ways along both axes.
    fn zero_length_wire(
        &mut self,
        record: &'a DefNet,
        special: bool,
        size: (i64, Option<i64>),
        layer: usize,
        ends: [&RoutePoint; 2],
        net: Option<&'a str>,
    ) -> Result<(), Error> {
        let (rects, undirected) = coincident_metal(ends[0], ends[1], size, special);
        for rect in rects {
            self.push(
                LayerRect::new(layer, rect).with_width(2 * i128::from(size.0)),
                Source::Wiring,
                net,
            )?;
        }
        if undirected {
            self.add(
                Status::Unverified,
                "zero_length_wire_unverified",
                &record.name,
                format!(
                    "a zero-length wire on {} has no direction; its extensions are blocked on \
                     both axes",
                    self.tech.layers[layer].name
                ),
            );
        }
        Ok(())
    }

    fn wiring(&mut self) -> Result<(), Error> {
        let design = self.design;
        for (records, special) in [(&design.nets, false), (&design.special_nets, true)] {
            for record in records {
                if let Some(rule) = &record.non_default_rule {
                    self.add(
                        Status::Unsupported,
                        "nondefault_rule",
                        record.name.clone(),
                        format!(
                            "net {} is under + NONDEFAULTRULE {rule}; it is not routed, and the \
                             spacing of its wiring is not checked",
                            record.name
                        ),
                    );
                    self.unrouted.insert(record.name.as_str());
                }
                for segment in record.routes.iter().flat_map(|route| &route.segments) {
                    self.segment(record, special, segment)?;
                }
            }
        }
        Ok(())
    }

    /// The shapes of every move, and whether an obstacle blocks it.
    fn moves(
        &self,
        graph: &Graph,
        drawing: &Drawing,
        defs: &[&ViaDef],
        bins: &Bins,
    ) -> Result<(Vec<MoveShapes>, Vec<bool>), Error> {
        let mut remaining = MAX_MOVE_SHAPES;
        let mut shapes = Vec::with_capacity(graph.move_count());
        let mut blocked = Vec::with_capacity(graph.move_count());
        for m in 0..graph.move_count() {
            let id = graph.get(m).expect("a move of the graph");
            let charge = match id {
                Move::Access(_) => unreachable!("physical moves are drawn before terminals"),
                Move::Wire { .. } => 1,
                Move::Via { via, .. } => defs[via].shapes.len(),
            };
            remaining = remaining
                .checked_sub(charge)
                .ok_or(Error::WorkLimit("move shapes"))?;
            let shape = drawing.drawn(id);
            let hit = shape.iter().any(|s| self.shape_blocked(bins, s, None));
            shapes.push(shape);
            blocked.push(hit);
        }
        Ok((shapes, blocked))
    }

    /// A via that clears the ordinary spacing may still be too close to an
    /// existing cut for that cut's net. Preserve its use by other nets.
    fn existing_cut_exclusions(
        &self,
        moves: &[MoveShapes],
        blocked: &[bool],
        bins: &Bins,
    ) -> Result<BTreeSet<(usize, &'a str)>, Error> {
        let mut excluded = BTreeSet::new();
        let mut probes = MAX_SHAPE_PROBES;
        for (m, shapes) in moves.iter().enumerate().filter(|&(m, _)| !blocked[m]) {
            for shape in shapes {
                let Info::Cut {
                    spacing,
                    same_net_spacing,
                    ..
                } = self.info[shape.layer]
                else {
                    continue;
                };
                if same_net_spacing.edge <= spacing.edge
                    && same_net_spacing.center <= spacing.center
                {
                    continue;
                }
                for i in bins.near(shape, same_net_spacing.radius()) {
                    probes = probes
                        .checked_sub(1)
                        .ok_or(Error::WorkLimit("same-net cut comparisons"))?;
                    let obstacle = &self.shapes[i];
                    if let Some(net) = obstacle.net {
                        if same_net_spacing.violated(shape, &obstacle.geometry) {
                            excluded.insert((m, net));
                            if excluded.len() > detailed::MAX_CONFLICTS {
                                return Err(Error::WorkLimit("same-net cut exclusions"));
                            }
                        }
                    }
                }
            }
        }
        Ok(excluded)
    }

    /// A valid on-grid via already drawn by a signal net is a transition
    /// for that net. Ignore only the shapes of that exact placed instance
    /// when checking it against the surrounding design.
    fn reusable_vias(
        &self,
        graph: &Graph,
        shapes: &[MoveShapes],
        bins: &Bins,
    ) -> BTreeMap<usize, &'a str> {
        let by_name: HashMap<_, _> = graph
            .vias()
            .iter()
            .enumerate()
            .map(|(index, via)| (via.name.as_str(), index))
            .collect();
        let mut instances = BTreeMap::<_, Vec<Range<usize>>>::new();
        for existing in &self.existing_vias {
            let Some(&via) = by_name.get(existing.name) else {
                continue;
            };
            let (x, y) = existing.location;
            if let Some(m) = graph.move_index(Move::Via { via, x, y }) {
                instances
                    .entry((m, existing.owner))
                    .or_default()
                    .push(existing.shapes.clone());
            }
        }
        instances
            .into_iter()
            .filter_map(|((m, owner), ranges)| {
                let already_drawn = |i| {
                    let at = ranges.partition_point(|range| range.end <= i);
                    ranges.get(at).is_some_and(|range| range.contains(&i))
                };
                (!shapes[m].iter().any(|shape| {
                    self.shape_blocked_except(bins, shape, Some(owner), already_drawn)
                }))
                .then_some((m, owner))
            })
            .collect()
    }

    /// Check the die and all obstacles. Access can touch its own conductor
    /// metal. Distinct cuts still require the layer's same-net clearance.
    fn shape_blocked(&self, bins: &Bins, shape: &LayerRect, net: Option<&str>) -> bool {
        self.shape_blocked_except(bins, shape, net, |_| false)
    }

    fn shape_blocked_except(
        &self,
        bins: &Bins,
        shape: &LayerRect,
        net: Option<&str>,
        ignore: impl Fn(usize) -> bool,
    ) -> bool {
        if !has_area(&shape.rect) {
            return false;
        }
        let [x0, y0, x1, y1] = shape.rect;
        if self
            .die
            .is_some_and(|d| x0 < d[0] || y0 < d[1] || x1 > d[2] || y1 > d[3])
        {
            return true;
        }
        let info = &self.info[shape.layer];
        bins.near(shape, info.search_radius())
            .filter(|&i| !ignore(i))
            .any(|i| {
                let obstacle = &self.shapes[i];
                let same_net = net.is_some() && net == obstacle.net;
                info.rule_broken(shape, &obstacle.geometry, same_net)
            })
    }

    /// The connected pad of an admitted via on one node's layer.
    fn pads<'s>(ctx: &Ctx<'s>, m: usize, layer: usize) -> impl Iterator<Item = Rect> + 's {
        ctx.shapes[m]
            .iter()
            .filter(move |s| s.layer == layer && has_area(&s.rect))
            .map(|s| s.rect)
    }

    fn via_clears_access(
        &self,
        ctx: &Ctx,
        net: &str,
        m: usize,
        layer: usize,
        contact: &[Rect],
    ) -> bool {
        matches!(ctx.graph.get(m), Some(Move::Via { .. }))
            && Self::pads(ctx, m, layer).any(|pad| contact.iter().any(|r| conducts(&pad, r)))
            && (ctx.reusable_vias.get(&m) == Some(&net)
                || !ctx.shapes[m]
                    .iter()
                    .any(|s| self.shape_blocked(ctx.bins, s, Some(net))))
    }

    /// Reserve the vias that meet a stub and clear every other net.
    fn reserve_stub_vias(
        &self,
        ctx: &Ctx,
        net: &str,
        node: Node,
        stub: &[Rect],
        opened: &mut BTreeSet<usize>,
    ) -> bool {
        let layer = ctx.grids[node.layer].tech;
        let mut vias = ctx
            .exits_at(node)
            .filter(|&m| ctx.blocked[m] && self.via_clears_access(ctx, net, m, layer, stub))
            .peekable();
        let has_via = vias.peek().is_some();
        opened.extend(vias);
        has_via
    }

    /// The candidates that reach one terminal shape; the access vias are
    /// added to `opened`.
    #[allow(clippy::too_many_arguments)]
    fn access(
        &self,
        ctx: &Ctx,
        net: &str,
        routing: usize,
        pin: &LayerRect,
        pins: &[Rect],
        port: &[Shape2<'_>],
        out: &mut Vec<Access>,
        opened: &mut BTreeSet<usize>,
        remaining: &mut usize,
    ) -> Result<(), Error> {
        let grid = &ctx.grids[routing];
        let rect = &pin.rect;
        let half = i128::from(grid.width);
        let tech = grid.tech;
        let horizontal = grid.direction == Direction::Horizontal;
        let (along, across) = if horizontal { (0, 1) } else { (1, 0) };
        let (a0, a1) = (rect[along], rect[along + 2]);
        let (c0, c1) = (rect[across], rect[across + 2]);
        let node = |track: i64, stop: i64| {
            if horizontal {
                Node {
                    layer: routing,
                    x: stop,
                    y: track,
                }
            } else {
                Node {
                    layer: routing,
                    x: track,
                    y: stop,
                }
            }
        };
        let wire = |across: [i128; 2], along: [i128; 2]| {
            if horizontal {
                [along[0], across[0], along[1], across[1]]
            } else {
                [across[0], along[0], across[1], along[1]]
            }
        };
        let free = |at| ctx.exits_at(at).any(|m| ctx.free_for(m, net));
        // Whether an ordinary wire of this track can run between two nodes.
        let joined = |a: Node, b: Node| {
            ctx.exits_at(b).any(|m| {
                !ctx.blocked[m]
                    && matches!(ctx.graph.get(m), Some(Move::Wire { from, to })
                        if (from, to) == (a, b) || (from, to) == (b, a))
            })
        };
        let blocked = |shape: LayerRect| self.shape_blocked(ctx.bins, &shape, Some(net));
        let crosses = |r| blocked(LayerRect::new(tech, r).with_width(2 * half));
        let Info::Routing { spacing, .. } = &self.info[tech] else {
            unreachable!("access is on a routing grid")
        };
        let pin_clearance = spacing.for_width(pin.rule_width);
        let blocked_fill = |shape: LayerRect| {
            // A stricter rule can reach another net at the shared corner.
            // Otherwise only the metal beyond the pin needs clearance.
            if spacing.for_width(shape.rule_width) > pin_clearance {
                blocked(shape)
            } else {
                added_metal(shape, rect).any(blocked)
            }
        };
        let stops = &ctx.graph.layers()[routing].stops;
        // Wires that share an edge with the pin may make contact at the stop.
        // Extending a stub from the pin's end needs positive overlap across the track.
        let crossing = coordinate_range(&grid.tracks, c0 - half + 1, c1 + half - 1);
        let pad = ctx.pad_bounds[routing];
        let tracks = coordinate_range(
            &grid.tracks,
            c0 - pad[across + 2].max(half),
            c1 - pad[across].min(-half),
        );
        let candidates = &stops[coordinate_range(
            stops,
            a0 - pad[along + 2].max(half),
            a1 - pad[along].min(-half),
        )];
        for i in tracks {
            let track = grid.tracks[i];
            for &stop in candidates {
                let node = node(track, stop);
                let center = doubled((node.x, node.y));
                let mut land = |kind, shapes, bridge: bool| -> Result<bool, Error> {
                    let access = Access {
                        node,
                        cost: 0,
                        kind,
                        shapes,
                    };
                    let path = access.pad_path(grid, port).unwrap_or_default();
                    if access.layer_rects(tech, grid.width, &path).any(|shape| {
                        if bridge {
                            blocked_fill(shape)
                        } else {
                            blocked(shape)
                        }
                    }) {
                        return Ok(false);
                    }
                    charge_access(remaining, access.shapes.len() + path.len())?;
                    out.push(access);
                    Ok(true)
                };
                if let Some(contact) = pin_contact(rect, center, half) {
                    let bridge = pin_bridge(rect, center, half);
                    land(
                        AccessKind::Pin,
                        vec![bridge.unwrap_or(contact)],
                        bridge.is_some(),
                    )?;
                }
                for m in ctx.exits_at(node).filter(|&m| {
                    self.via_clears_access(ctx, net, m, tech, std::slice::from_ref(rect))
                }) {
                    let pads: Vec<_> = Self::pads(ctx, m, tech).collect();
                    let mut shapes = maximal_rects(&pads);
                    // A corner can conduct while leaving a neck narrower than
                    // the pin or pad. Land a full wire width on both sides.
                    let needs_bridge = !pins.iter().any(|pin| {
                        shapes
                            .iter()
                            .any(|pad| full_width_contact(pin, pad, 2 * half))
                    });
                    if needs_bridge {
                        let Some(bridge) =
                            pins.iter().find_map(|pin| pin_bridge(pin, center, half))
                        else {
                            continue;
                        };
                        shapes.push(whole_units(bridge));
                    }
                    if land(AccessKind::Via, shapes, needs_bridge)? {
                        opened.insert(m);
                    }
                }
            }
        }
        let inside = coordinate_range(stops, a0, a1);
        let sides = [
            (a1, &stops[inside.end..], false),
            (a0, &stops[..inside.start], true),
        ];
        for &track in &grid.tracks[crossing.clone()] {
            let across = [2 * i128::from(track) - half, 2 * i128::from(track) + half];
            for (edge, stops, reverse) in sides {
                let landing = access_landing(rect, &wire(across, [edge, edge]), along, edge);
                if landing.is_some_and(|fill| blocked_fill(LayerRect::new(tech, fill))) {
                    continue;
                }
                // How far the stub is known to be clear, the last node passed,
                // and whether any node so far has an unblocked move.
                let (mut clear, mut previous, mut left) = (edge, None, false);
                for i in 0..stops.len() {
                    let stop = stops[if reverse { stops.len() - 1 - i } else { i }];
                    let s = 2 * i128::from(stop);
                    // Moves beyond the pin access region may not be built.
                    if ctx.bounded && s.abs_diff(edge) > access_reach(grid).unsigned_abs() {
                        break;
                    }
                    let node = node(track, stop);
                    let walked = previous.replace(node).is_some_and(|p| joined(p, node));
                    let redundant = walked && left;
                    if !redundant && crosses(wire(across, [clear.min(s), clear.max(s)])) {
                        break;
                    }
                    clear = s;
                    let stroke = wire(across, [edge.min(s), edge.max(s)]);
                    let mut shapes = vec![stroke];
                    shapes.extend(landing);
                    let has_via = self.reserve_stub_vias(ctx, net, node, &shapes, opened);
                    // The wire can reach this stop. It still needs any
                    // owner-only vias reserved before we prune the stub.
                    if redundant {
                        continue;
                    }
                    let free = free(node);
                    left |= free;
                    // The nearest stub can also join a second attachment at this node.
                    if i == 0 || has_via || free {
                        charge_access(remaining, shapes.len())?;
                        out.push(Access {
                            node,
                            cost: access_length(s.abs_diff(edge), routing)
                                .map_err(Error::Kernel)?,
                            kind: AccessKind::Track,
                            shapes,
                        });
                    }
                }
            }
        }
        let below = grid.tracks[..crossing.start].last();
        let above = grid.tracks[crossing.end..].first();
        let inside = &stops[coordinate_range(stops, a0 - half + 1, a1 + half - 1)];
        for (track, edge, split) in [(below, c0, crossing.start), (above, c1, crossing.end)] {
            let Some(&track) = track else {
                continue;
            };
            let t = 2 * i128::from(track);
            let length = edge.abs_diff(t);
            if length > 2 * u128::from(grid.local_step(split)) {
                continue;
            }
            for &stop in inside {
                let s = 2 * i128::from(stop);
                let stroke = wire([t.min(edge), t.max(edge)], [s - half, s + half]);
                // The stop doubles as a corner when a jog meets a track
                // wire or stub. A butt end there leaves a diagonal neck.
                let cap = wire([t - half, t + half], [s - half, s + half]);
                let landing = access_landing(rect, &stroke, across, edge);
                if [stroke, cap].into_iter().any(crosses)
                    || landing.is_some_and(|fill| blocked_fill(LayerRect::new(tech, fill)))
                {
                    continue;
                }
                let mut shapes = vec![stroke, cap];
                shapes.extend(landing);
                let node = node(track, stop);
                self.reserve_stub_vias(ctx, net, node, &shapes, opened);
                charge_access(remaining, shapes.len())?;
                out.push(Access {
                    node,
                    cost: access_length(length, routing).map_err(Error::Kernel)?,
                    kind: AccessKind::Jog,
                    shapes,
                });
            }
        }
        Ok(())
    }

    /// Collect a port's candidates before testing which stubs can join other ports.
    fn terminal(
        &self,
        ctx: &Ctx,
        net: &str,
        label: String,
        shapes: Range<usize>,
        opened: &mut BTreeSet<usize>,
        remaining: &mut usize,
    ) -> Result<Terminal, Error> {
        let mut access = Vec::new();
        let mut metal = BTreeMap::<usize, Vec<Rect>>::new();
        for shape in &self.shapes[shapes.clone()] {
            let shape = &shape.geometry;
            metal.entry(shape.layer).or_default().push(shape.rect);
        }
        for rects in metal.values_mut() {
            *rects = maximal_rects(rects);
        }
        for shape in &self.shapes[shapes.clone()] {
            let shape = &shape.geometry;
            if let Some(routing) = self.routing(shape.layer) {
                // The joined pin metal that holds this shape.
                let [x0, y0, x1, y1] = shape.rect;
                let pins: Vec<_> = metal[&shape.layer]
                    .iter()
                    .copied()
                    .filter(|p| p[0] <= x0 && p[1] <= y0 && p[2] >= x1 && p[3] >= y1)
                    .collect();
                self.access(
                    ctx,
                    net,
                    routing,
                    shape,
                    &pins,
                    &self.shapes[shapes.clone()],
                    &mut access,
                    opened,
                    remaining,
                )?;
            }
        }
        if access.is_empty() {
            for shape in &self.shapes[shapes.clone()] {
                let shape = &shape.geometry;
                if let Some(routing) = self.routing(shape.layer) {
                    self.offset_access(
                        ctx,
                        net,
                        routing,
                        &shape.rect,
                        &mut access,
                        opened,
                        remaining,
                    )?;
                }
            }
        }
        if !access.is_empty()
            && access
                .iter()
                .all(|a| matches!(a.kind, AccessKind::Offset { .. }))
        {
            for shape in &self.shapes[shapes] {
                self.note_pin_track(ctx, &shape.geometry);
            }
        }
        Ok(Terminal {
            label,
            access,
            dropped: 0,
        })
    }

    /// The track two layers above `shape` that crosses its middle, on the
    /// manufacturing grid at or below it
    /// ([`Inputs::pin_tracks`]). The layer between runs across, so a via on
    /// it can then stand over the pin.
    fn note_pin_track(&self, ctx: &Ctx, shape: &LayerRect) {
        let Some(routing) = self.routing(shape.layer) else {
            return;
        };
        let (Some(pin), Some(across), Some(above)) = (
            ctx.grids.get(routing),
            ctx.grids.get(routing + 1),
            ctx.grids.get(routing + 2),
        ) else {
            return;
        };
        if pin.direction != above.direction || pin.direction == across.direction {
            return;
        }
        let side = usize::from(above.direction == Direction::Horizontal);
        let middle = (shape.rect[side] + shape.rect[side + 2]).div_euclid(4);
        let step = self
            .tech
            .manufacturing_grid
            .map_or(1, |grid| i128::from(grid).max(1));
        if let Ok(at) = i64::try_from(middle - middle.rem_euclid(step)) {
            self.pin_tracks.borrow_mut().insert((routing + 2, at));
        }
    }

    /// Candidates through a via up from the terminal's layer whose origin is
    /// off that layer's track: on a track of the layer above, moved along it
    /// until the lower pad lies inside the pin, and wired back to a stop at
    /// most two track steps away. The lower pad adds no metal there. Per
    /// node, the first definition in graph order that is clear is taken.
    #[allow(clippy::too_many_arguments)]
    fn offset_access(
        &self,
        ctx: &Ctx,
        net: &str,
        routing: usize,
        rect: &Rect,
        out: &mut Vec<Access>,
        opened: &mut BTreeSet<usize>,
        remaining: &mut usize,
    ) -> Result<(), Error> {
        let above = routing + 1;
        let Some(grid) = ctx.grids.get(above) else {
            return Ok(());
        };
        let (pin_layer, layer) = (ctx.grids[routing].tech, grid.tech);
        let horizontal = grid.direction == Direction::Horizontal;
        let (along, across) = if horizontal { (0, 1) } else { (1, 0) };
        let half = i128::from(grid.width);
        let stops = &ctx.graph.layers()[above].stops;
        let mut taken = BTreeSet::new();
        for (via, def) in ctx.defs.iter().enumerate() {
            if def.stack != Some((routing, above)) {
                continue;
            }
            let Some(origins) = def
                .pad_bounds(pin_layer)
                .and_then(|pad| offset_origins(*rect, pad))
            else {
                continue;
            };
            let (lo, hi) = (origins[along], origins[along + 2]);
            for i in coordinate_range(&grid.tracks, origins[across], origins[across + 2]) {
                let track = grid.tracks[i];
                let reach = grid.offset_reach(i);
                for &stop in &stops[coordinate_range(stops, lo - reach, hi + reach)] {
                    if taken.contains(&(track, stop)) {
                        continue;
                    }
                    let s = 2 * i128::from(stop);
                    // Toward the stop as far as the pin allows, on a whole
                    // database unit. A tight fit may hold none.
                    let (min, max) = (lo + (lo & 1), hi - (hi & 1));
                    if min > max {
                        continue;
                    }
                    let v = s.clamp(min, max);
                    if s.abs_diff(v) > reach.unsigned_abs() {
                        continue;
                    }
                    let t = 2 * i128::from(track);
                    let mut origin = [0; 2];
                    origin[along] = v;
                    origin[across] = t;
                    let placed: Vec<LayerRect> = def
                        .shapes
                        .iter()
                        .filter(|s| has_area(&s.rect))
                        .map(|s| s.placed(|(x, y)| (x + origin[0], y + origin[1])))
                        .collect();
                    let mut wire = [0; 4];
                    wire[along] = s.min(v) - half;
                    wire[along + 2] = s.max(v) + half;
                    wire[across] = t - half;
                    wire[across + 2] = t + half;
                    if placed
                        .iter()
                        .copied()
                        .chain([LayerRect::new(layer, wire).with_width(2 * half)])
                        .any(|s| self.shape_blocked(ctx.bins, &s, Some(net)))
                    {
                        continue;
                    }
                    let node = if horizontal {
                        Node {
                            layer: above,
                            x: stop,
                            y: track,
                        }
                    } else {
                        Node {
                            layer: above,
                            x: track,
                            y: stop,
                        }
                    };
                    let (Ok(x), Ok(y)) =
                        (i64::try_from(origin[0] / 2), i64::try_from(origin[1] / 2))
                    else {
                        continue;
                    };
                    let shapes: Vec<Rect> = std::iter::once(wire)
                        .chain(placed.iter().filter(|s| s.layer == layer).map(|s| s.rect))
                        .collect();
                    self.reserve_stub_vias(ctx, net, node, &shapes, opened);
                    charge_access(remaining, placed.len() + 1)?;
                    taken.insert((track, stop));
                    out.push(Access {
                        node,
                        cost: access_length(s.abs_diff(v), above).map_err(Error::Kernel)?,
                        kind: AccessKind::Offset { via, x, y },
                        shapes,
                    });
                }
            }
        }
        Ok(())
    }

    fn finish_terminals(
        &mut self,
        ctx: &Ctx,
        net: &str,
        terminals: &mut [Terminal],
        opened: &BTreeSet<usize>,
    ) -> bool {
        let mut at_node = HashMap::new();
        for (port, terminal) in terminals.iter().enumerate() {
            for access in &terminal.access {
                at_node
                    .entry(access.node)
                    .and_modify(|first: &mut Option<usize>| {
                        if *first != Some(port) {
                            *first = None; // More than one port can reach the node.
                        }
                    })
                    .or_insert(Some(port));
            }
        }
        let mut ok = true;
        for terminal in terminals {
            terminal.access.retain(|a| {
                // Via attachments already carry the pad needed to leave a
                // covered stop by via. Keep a bare pin contact when another
                // terminal can join it there without drawing that pad.
                a.kind == AccessKind::Via
                    || at_node[&a.node].is_none()
                    || (a.kind != AccessKind::Pin
                        && ctx
                            .exits_at(a.node)
                            .any(|m| ctx.free_for(m, net) || opened.contains(&m)))
            });
            terminal.access.sort_by(|a, b| {
                let order = |a: &Access| (a.cost, a.node.layer, a.node.x, a.node.y, a.kind);
                order(a)
                    .cmp(&order(b))
                    .then_with(|| a.shapes.cmp(&b.shapes))
            });
            terminal.access.dedup();
            terminal.dropped = terminal.access.len().saturating_sub(MAX_CANDIDATES);
            terminal.access.truncate(MAX_CANDIDATES);
            if terminal.access.is_empty() {
                self.add(
                    Status::Inaccessible,
                    "pin_inaccessible",
                    &terminal.label,
                    "no track, via or jog reaches the pin without crossing other metal or an obstacle",
                );
                ok = false;
            }
        }
        ok
    }

    /// The nets to route, with their terminals.
    fn terminals(
        &mut self,
        ctx: &Ctx,
        pins: &PlacedPins<'a>,
        port_shapes: &mut Vec<Vec<Range<usize>>>,
    ) -> Result<(Vec<NetInput>, BTreeMap<usize, usize>), Error> {
        let design = self.design;
        let mut reserved = BTreeMap::new();
        let mut routed = Vec::new();
        let mut remaining = MAX_MOVE_SHAPES;
        let mut existing = BTreeMap::<&str, BTreeSet<usize>>::new();
        for (&m, &name) in ctx.reusable_vias {
            existing.entry(name).or_default().insert(m);
        }
        for net in std::mem::take(&mut self.signal_nets) {
            let name = net.name;
            let excluded = self.unrouted.contains(name);
            let mut opened = existing.remove(name).unwrap_or_default();
            let mut terminals = Vec::new();
            let mut shapes = Vec::new();
            let mut missing = Vec::new();
            let mut unresolved = false;
            let mut done = BTreeSet::new();
            for connection in net.connections() {
                let targets = match pin_names(design, &self.macros, connection) {
                    Ok(targets) => targets,
                    Err(pin) => {
                        let label = format!("( * {pin} )");
                        self.add(
                            Status::Inaccessible,
                            "wildcard_matches_nothing",
                            &label,
                            format!("no component's cell declares the pin {pin}"),
                        );
                        missing.push(label);
                        unresolved = true;
                        continue;
                    }
                };
                for target in targets.into_iter().filter(|target| done.insert(*target)) {
                    let label = target.label();
                    let port_label = |i: usize, count: usize| {
                        if count > 1 {
                            format!("{label} PORT {}", i + 1)
                        } else {
                            label.clone()
                        }
                    };
                    let ports = match self.ports(pins, target, name) {
                        Ok(ports) => ports,
                        Err(MissingPorts { problem, count }) => {
                            self.add(Status::Inaccessible, problem.code, &label, problem.message);
                            if let Some(count) = count.filter(|&n| n > 0) {
                                missing.extend((0..count).map(|i| port_label(i, count)));
                            } else {
                                missing.push(label);
                                unresolved = true;
                            }
                            continue;
                        }
                    };
                    for (i, port) in ports.iter().enumerate() {
                        let label = port_label(i, ports.len());
                        let Some(port) = port else {
                            self.add(
                                Status::Inaccessible,
                                "pin_unplaced",
                                &label,
                                format!("{label} is not placed"),
                            );
                            missing.push(label);
                            continue;
                        };
                        if excluded {
                            missing.push(label);
                            continue;
                        }
                        shapes.push(port.clone());
                        terminals.push(self.terminal(
                            ctx,
                            name,
                            label,
                            port.clone(),
                            &mut opened,
                            &mut remaining,
                        )?);
                    }
                }
            }
            if self.finish_terminals(ctx, name, &mut terminals, &opened)
                && missing.is_empty()
                && !terminals.is_empty()
            {
                reserved.extend(
                    opened
                        .into_iter()
                        .filter(|&m| ctx.blocked[m])
                        .map(|m| (m, routed.len())),
                );
                port_shapes.push(shapes);
                routed.push(NetInput {
                    name: name.to_owned(),
                    terminals,
                });
            } else if unresolved || terminals.len() + missing.len() > 1 {
                let inaccessible = terminals
                    .into_iter()
                    .filter(|terminal| terminal.access.is_empty())
                    .map(|terminal| terminal.label);
                self.omitted
                    .record(name, missing.into_iter().chain(inaccessible));
            }
        }
        Ok((routed, reserved))
    }
}

/// Clip a feature to new metal without changing its spacing width.
fn added_metal(shape: LayerRect, pin: &Rect) -> impl Iterator<Item = LayerRect> {
    let [x0, y0, x1, y1] = shape.rect;
    let [px0, py0, px1, py1] = *pin;
    [
        [x0, y0, x1.min(px0), y1],
        [x0.max(px1), y0, x1, y1],
        [x0.max(px0), y0, x1.min(px1), y1.min(py0)],
        [x0.max(px0), y0.max(py1), x1.min(px1), y1],
    ]
    .into_iter()
    .filter(has_area)
    .map(move |rect| LayerRect { rect, ..shape })
}

/// Reach a diagonally offset pin with two flush strokes inside the same
/// selected pad. The endpoint lies on the pin, preferably a half width in
/// from its sides. Both centerlines use integral DEF coordinates.
fn bent_pad_path(pin: &Rect, pad: &Rect, start: [i128; 2], half: i128) -> Option<Vec<[i64; 2]>> {
    if !contains_point(pad, (start[0], start[1])) {
        return None;
    }
    for along in 0..2 {
        let cross = 1 - along;
        let mut end = start;
        let mut bend = start;
        // Leave room for the first stroke's width across its centerline.
        if start[along] - half < pad[along] || start[along] + half > pad[along + 2] {
            continue;
        }
        let nearest = |axis: usize, pad_inset: i128, pin_inset: i128| {
            let lo = (pad[axis] + pad_inset).max(pin[axis] + pin_inset);
            let hi = (pad[axis + 2] - pad_inset).min(pin[axis + 2] - pin_inset);
            let (lo, hi) = (lo + lo.rem_euclid(2), hi - hi.rem_euclid(2));
            (lo <= hi).then(|| start[axis].clamp(lo, hi))
        };
        let landing = nearest(cross, half, half).or_else(|| nearest(cross, half, 0));
        let (Some(x), Some(y)) = (landing, nearest(along, 0, 0)) else {
            continue;
        };
        end[cross] = x;
        bend[cross] = x;
        end[along] = y;
        let mut points = Vec::new();
        for (from, to) in [(start, bend), (bend, end)] {
            if to != from {
                points.push([
                    i64::try_from(to[0] / 2).ok()?,
                    i64::try_from(to[1] / 2).ok()?,
                ]);
            }
        }
        if !points.is_empty() {
            return Some(points);
        }
    }
    None
}

/// For two rectangles joined at their corners, the narrowest cross section
/// runs diagonally between the two reentrant corners. A shared edge is the
/// same test with zero overlap on one axis.
fn full_width_contact(pin: &Rect, pad: &Rect, width: i128) -> bool {
    let width = width.min(rect_width(*pin)).min(rect_width(*pad)) as u128;
    let (dx, dy) = gap(pin, pad);
    dx <= 0
        && dy <= 0
        && dx
            .unsigned_abs()
            .saturating_pow(2)
            .saturating_add(dy.unsigned_abs().saturating_pow(2))
            >= width * width
}

/// Join an offset pin that can itself fit a width square to the square
/// at the stop. At least an edge contact must already exist at the stop.
fn pin_bridge(pin: &Rect, (x, y): (i128, i128), half: i128) -> Option<Rect> {
    let width = 2 * half;
    if pin[2] - pin[0] < width || pin[3] - pin[1] < width {
        return None;
    }
    let (x0, y0) = (x - half, y - half);
    let px = x0.clamp(pin[0], pin[2] - width);
    let py = y0.clamp(pin[1], pin[3] - width);
    (px != x0 || py != y0).then_some([
        x0.min(px),
        y0.min(py),
        x0.max(px) + width,
        y0.max(py) + width,
    ])
}

/// Widen a partially aligned pin join on the pin side of the edge. The
/// landing covers the full end of the stroke and overlaps the pin itself.
fn access_landing(pin: &Rect, stroke: &Rect, axis: usize, edge: i128) -> Option<Rect> {
    let cross = 1 - axis;
    let (lo, hi) = (stroke[cross], stroke[cross + 2]);
    let (pin_lo, pin_hi) = (pin[cross], pin[cross + 2]);
    if pin_lo <= lo && hi <= pin_hi {
        return None;
    }
    let width = hi - lo;
    let reach = lo.clamp(pin_lo, (pin_hi - width).max(pin_lo));
    let mut landing = *stroke;
    landing[cross] = lo.min(reach);
    landing[cross + 2] = hi.max(reach + width);
    // If the pin is short, keep the patch one width long by extending
    // toward the stroke instead of overshooting the far edge of the pin.
    let inside = width.min(pin[axis + 2] - pin[axis]);
    if edge == pin[axis] {
        landing[axis] = edge + inside - width;
        landing[axis + 2] = edge + inside;
    } else {
        landing[axis] = edge - inside;
        landing[axis + 2] = edge - inside + width;
    }
    Some(landing)
}

/// The portion of the pin a full-width wire at a stop can meet. Keep
/// actual pin metal at an edge-only contact so it remains a physical shape.
fn pin_contact(pin: &Rect, (x, y): (i128, i128), half: i128) -> Option<Rect> {
    let reach = [x - half, y - half, x + half, y + half];
    if !conducts(pin, &reach) {
        return None;
    }
    let mut contact = [
        pin[0].max(reach[0]),
        pin[1].max(reach[1]),
        pin[2].min(reach[2]),
        pin[3].min(reach[3]),
    ];
    for axis in 0..2 {
        if contact[axis] == contact[axis + 2] {
            contact[axis] = pin[axis];
            contact[axis + 2] = pin[axis + 2];
        }
    }
    Some(contact)
}

/// The metal of one DEF stroke, in doubled DBU, as [`existing_wire`] draws
/// it: the shared model of the detailed inputs and the coarse supply.
pub(super) struct Stroke {
    pub(super) body: Rect,
    /// Bounds of a right-angle bend and whether an arm is shorter than half the width.
    pub(super) bend: Option<(Rect, bool)>,
    /// Signed displacement in doubled DBU, used at the next vertex.
    pub(super) delta: (i128, i128),
}

/// How far wire metal reaches beyond a path point, in doubled DBU: the
/// stated extension, else none on a special wire, else the rule's extension
/// or half the width.
pub(crate) fn end_reach(
    extension: Option<i64>,
    width: i64,
    special: bool,
    rule_extension: Option<i64>,
) -> i128 {
    let default = if special {
        0
    } else {
        rule_extension.map_or(i128::from(width), |v| 2 * i128::from(v))
    };
    extension.map_or(default, |v| 2 * i128::from(v))
}

/// The metal of two coincident path points, in doubled DBU. They give the
/// extensions no direction, so the longer reach of the two ends is blocked
/// both ways along both axes; with both ends at half the width, the metal
/// is that square alone. The flag says the points gave no direction.
pub(super) fn coincident_metal(
    from: &RoutePoint,
    to: &RoutePoint,
    (width, rule_extension): (i64, Option<i64>),
    special: bool,
) -> (Vec<Rect>, bool) {
    let half = i128::from(width);
    let [a, b] = [from.outgoing_extension(), to.extension]
        .map(|extension| end_reach(extension, width, special, rule_extension));
    let reach = a.max(b);
    if reach <= 0 {
        return (Vec::new(), false);
    }
    let (x, y) = doubled(from.location);
    let mut rects = vec![[x - reach, y - half, x + reach, y + half]];
    let undirected = a != half || b != half;
    if undirected {
        rects.push([x - half, y - reach, x + half, y + reach]);
    }
    (rects, undirected)
}

/// Rectangles for one nonzero Manhattan stroke, including its path join.
pub(super) fn existing_wire(
    from: &RoutePoint,
    to: &RoutePoint,
    (width, rule_extension): (i64, Option<i64>),
    special: bool,
    incoming: Option<(i128, i128)>,
) -> Option<Stroke> {
    let ((x0, y0), (x1, y1)) = (doubled(from.location), doubled(to.location));
    let (axis, start, end, cross) = if y0 == y1 {
        (Axis::X, x0, x1, y0)
    } else if x0 == x1 {
        (Axis::Y, y0, y1, x0)
    } else {
        return None;
    };
    let half = i128::from(width);
    let reach = |extension| end_reach(extension, width, special, rule_extension);
    let forward = start < end;
    // Resolve the previous stroke onto the current axes. No join is needed
    // at a path end, an explicit extension, or an ordinary regular wire.
    let (dx, dy) = incoming
        .filter(|_| special && from.extension.is_none())
        .unwrap_or_default();
    let (along, across) = match axis {
        Axis::X => (dx, dy),
        Axis::Y => (dy, dx),
    };
    // At a reversal only the outside of the shared end grows. A full
    // square would reach behind the flush ends of two short retraced wires.
    let before = if along != 0 && (along > 0) != forward {
        half
    } else {
        reach(from.outgoing_extension())
    };
    let (lo, hi) = if forward {
        (start - before, end + reach(to.extension))
    } else {
        (end - reach(to.extension), start + before)
    };
    let body = match axis {
        Axis::X => [lo, cross - half, hi, cross + half],
        Axis::Y => [cross - half, lo, cross + half, hi],
    };
    let bend = (across != 0).then(|| {
        let bounds = [x0 - half, y0 - half, x0 + half, y0 + half];
        (bounds, across.abs() < half || (end - start).abs() < half)
    });
    Some(Stroke {
        body,
        bend,
        delta: (x1 - x0, y1 - y0),
    })
}

/// The reach of a pin access region beyond the pin, in doubled DBU.
fn access_reach(grid: &Grid) -> i128 {
    2 * i128::from(ACCESS_REACH) * i128::from(grid.step)
}

/// The region holding every node an access candidate of `pin` can use: the
/// pin grown by [`access_reach`], by the reach of the via pads, and across the
/// tracks by the longest jog.
fn access_region(grid: &Grid, pin: Rect, pads: [i128; 2]) -> Rect {
    let half = i128::from(grid.width);
    let reach = access_reach(grid).max(half);
    let mut grow = pads.map(|pad| reach.max(pad));
    let across = match grid.direction {
        Direction::Horizontal => 1,
        Direction::Vertical => 0,
    };
    let crossing = coordinate_range(
        &grid.tracks,
        pin[across] - half + 1,
        pin[across + 2] + half - 1,
    );
    let jog = |split| 2 * i128::from(grid.local_step(split));
    grow[across] = grow[across].max(jog(crossing.start)).max(jog(crossing.end));
    let [x, y] = grow;
    [pin[0] - x, pin[1] - y, pin[2] + x, pin[3] + y]
}

/// Via origins whose translated lower pad fits inside the pin.
fn offset_origins(pin: Rect, pad: Rect) -> Option<Rect> {
    let origins: Rect = std::array::from_fn(|i| pin[i] - pad[i]);
    (origins[0] <= origins[2] && origins[1] <= origins[3]).then_some(origins)
}

/// Bound the upper-layer stops of all geometrically possible offset attachments.
fn offset_exit_region(grid: &Grid, pin: Rect, pads: &BTreeSet<Rect>) -> Option<Rect> {
    let (along, across) = match grid.direction {
        Direction::Horizontal => (0, 1),
        Direction::Vertical => (1, 0),
    };
    pads.iter()
        .filter_map(|&pad| {
            let mut window = offset_origins(pin, pad)?;
            let tracks = coordinate_range(&grid.tracks, window[across], window[across + 2]);
            let reach = tracks.map(|i| grid.offset_reach(i)).max()?;
            window[along] -= reach;
            window[along + 2] += reach;
            Some(window)
        })
        .reduce(union_bounds)
}

/// Sorted DBU coordinates in a closed interval given in doubled DBU.
fn coordinate_range(positions: &[i64], lo: i128, hi: i128) -> Range<usize> {
    let first = positions.partition_point(|&p| 2 * i128::from(p) < lo);
    let end = positions.partition_point(|&p| 2 * i128::from(p) <= hi);
    first..end
}

fn charge_access(remaining: &mut usize, shapes: usize) -> Result<(), Error> {
    *remaining = remaining
        .checked_sub(shapes)
        .ok_or(Error::WorkLimit("access shapes"))?;
    Ok(())
}

#[derive(Debug, Default, PartialEq, Eq)]
struct MoveConflicts {
    different_net: Vec<[Move; 2]>,
    same_net: Vec<[Move; 2]>,
}

fn conflicts(
    info: &[Info],
    graph: &Graph,
    move_shapes: &[MoveShapes],
    least: &[i128],
    max_pairs: usize,
    mut probes: usize,
) -> Result<MoveConflicts, Error> {
    let items: Vec<_> = move_shapes
        .iter()
        .enumerate()
        .flat_map(|(m, shapes)| shapes.iter().map(move |s| (m, s)))
        .collect();
    let bins = Bins::new(items.iter().map(|(_, s)| s.extent()), least)?;
    let mut pairs = MoveConflicts::default();
    // The items are in move order: those of later moves start here.
    let mut later = 0;
    for (m, shapes) in move_shapes.iter().enumerate() {
        later += shapes.len();
        let (mut different_net, mut same_net) = (BTreeSet::new(), BTreeSet::new());
        for shape in shapes {
            let rule = &info[shape.layer];
            for i in bins.near_from(shape, rule.search_radius(), later) {
                probes = probes
                    .checked_sub(1)
                    .ok_or(Error::WorkLimit("conflict comparisons"))?;
                let (other, candidate) = items[i];
                if !different_net.contains(&other)
                    && rule.rule_broken(shape, candidate, false)
                    && !graph
                        .nodes_of(m)
                        .iter()
                        .any(|n| graph.nodes_of(other).contains(n))
                {
                    different_net.insert(other);
                }
                if !same_net.contains(&other) && rule.rule_broken(shape, candidate, true) {
                    same_net.insert(other);
                }
                if pairs.different_net.len()
                    + pairs.same_net.len()
                    + different_net.len()
                    + same_net.len()
                    > max_pairs
                {
                    return Err(Error::Kernel(DetailedError::TooManyConflicts));
                }
            }
        }
        let first = graph.get(m).expect("a move of the graph");
        let pair = |other| [first, graph.get(other).expect("a move of the graph")];
        pairs
            .different_net
            .extend(different_net.into_iter().map(pair));
        pairs.same_net.extend(same_net.into_iter().map(pair));
    }
    Ok(pairs)
}

/// Nodes are the product of a layer's tracks and the distinct perpendicular
/// tracks. Check that product before copying the stop lists for each layer.
fn track_layers(grids: &[Grid]) -> Result<Vec<Layer>, Error> {
    let stops = |direction| {
        let mut lines: Vec<_> = grids
            .iter()
            .filter(|g| g.direction == direction)
            .flat_map(|g| g.tracks.iter().copied())
            .collect();
        lines.sort_unstable();
        lines.dedup();
        lines
    };
    let xs = stops(Direction::Vertical);
    let ys = stops(Direction::Horizontal);
    let mut remaining = detailed::MAX_NODES;
    let mut layers = Vec::new();
    for grid in grids {
        let stops = match grid.direction {
            Direction::Horizontal => &xs,
            Direction::Vertical => &ys,
        };
        let count = grid
            .tracks
            .len()
            .checked_mul(stops.len())
            .ok_or(Error::Kernel(DetailedError::TooManyNodes))?;
        remaining = remaining
            .checked_sub(count)
            .ok_or(Error::Kernel(DetailedError::TooManyNodes))?;
        layers.push(Layer {
            direction: grid.direction,
            tracks: grid.tracks.clone(),
            stops: stops.clone(),
            wire_cost: WIRE_COST,
        });
    }
    Ok(layers)
}

fn via_cost(def: &ViaDef, grids: &[Grid]) -> u32 {
    let step = |index: usize| grids.get(index).map_or(1, |grid| grid.step);
    let Some((bottom, top)) = def.stack else {
        return 1;
    };
    u32::try_from(step(bottom).max(step(top)))
        .unwrap_or(MAX_FACTOR)
        .clamp(1, MAX_FACTOR)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_single_inside_corner_requires_continuous_metal_around_the_turn() {
        let covered = |pads: [Rect; 2], arms: &[Rect]| {
            let metal: Vec<_> = pads
                .iter()
                .chain(arms)
                .map(|r| LayerRect::new(0, *r))
                .collect();
            let bins = Bins::new(metal.iter().map(LayerRect::extent), &[]).unwrap();
            let mut budget = MAX_SHAPE_PROBES;
            gap_covered(
                &metal[0],
                &pads[1],
                &bins,
                |k| Some(metal[k].rect),
                &mut budget,
            )
            .unwrap()
        };
        let rising = [[0, 0, 4, 4], [8, 8, 12, 12]];
        assert!(!covered(rising, &[]));
        // Metal to the left and above the diagonal opening. An edge at
        // the elbow conducts, a point contact or a break in either leg does not.
        assert!(covered(rising, &[[2, 3, 4, 9], [4, 8, 9, 10]]));
        assert!(!covered(rising, &[[2, 3, 4, 8], [4, 8, 9, 10]]));
        assert!(!covered(
            rising,
            &[[2, 3, 4, 6], [2, 7, 4, 9], [3, 8, 9, 10]]
        ));
        // The other elbow and the reflected pair of pads.
        assert!(covered(rising, &[[3, 2, 9, 4], [8, 3, 10, 9]]));
        let falling = [[0, 8, 4, 12], [8, 0, 12, 4]];
        assert!(covered(falling, &[[2, 3, 4, 9], [3, 2, 9, 4]]));
        assert!(!covered(falling, &[[2, 4, 4, 9], [4, 2, 9, 4]]));
    }

    /// A coarse layer's step floors the cells of that layer alone. With one
    /// floor for every layer, as sky130's met5 at a 3.4 um step beside met1
    /// at 0.34 um, each shape of the fine layer probes hundreds of its
    /// neighbours (#252).
    #[test]
    fn bins_floor_the_cells_of_each_layer_by_its_own_step() {
        let fine: Vec<(usize, Rect)> = (0..40)
            .flat_map(|y| {
                (0..40).map(move |x| (0, [200 * x, 200 * y, 200 * x + 100, 200 * y + 100]))
            })
            .collect();
        let coarse = [(1, [0, 0, 7900, 7900])];
        let items = || fine.iter().copied().chain(coarse);
        let per_layer = Bins::new(items(), &[0, 16_000]).unwrap();
        let every_layer = Bins::new(items(), &[16_000, 16_000]).unwrap();
        // The extent of 7,900 in sixty-four cells is 124; the coarse layer's
        // step of 16,000 is its floor and the fine layer's is not.
        assert_eq!((per_layer.sizes[0], per_layer.sizes[1]), (124, 16_000));
        assert_eq!(every_layer.sizes, [16_000, 16_000]);
        let probe = LayerRect::new(0, [4000, 4000, 4100, 4100]);
        let (few, many) = (
            per_layer.near(&probe, 200).count(),
            every_layer.near(&probe, 200).count(),
        );
        assert!(few > 0 && many > 4 * few, "({few}, {many})");
        // A layer with no item has a cell of the least size, and no entry.
        assert_eq!(
            per_layer
                .near(&LayerRect::new(2, [0, 0, 10, 10]), 0)
                .count(),
            0
        );
    }

    #[test]
    fn conflict_collection_stops_at_the_work_and_pair_limits() {
        let layers = [Layer {
            direction: Direction::Horizontal,
            tracks: vec![0, 5, 10],
            stops: vec![0, 10],
            wire_cost: 1,
        }];
        let graph = Graph::new(&layers, &[], &[], &[]).unwrap();
        let info = [Info::Routing {
            index: 0,
            direction: Direction::Horizontal,
            width: 4,
            spacing: RoutingSpacing {
                baseline: 4,
                ..RoutingSpacing::default()
            },
        }];
        let shapes = [0, 10, 20].map(|y| vec![LayerRect::new(0, [0, y - 4, 20, y + 4])]);
        let pairs = |budget, limit| conflicts(&info, &graph, &shapes, &[10], limit, budget);
        // Adjacent wires are exactly two doubled DBU apart, under SPACING 2 DBU.
        assert_eq!(pairs(100, 2).unwrap().different_net.len(), 2);
        assert_eq!(
            pairs(100, 1),
            Err(Error::Kernel(DetailedError::TooManyConflicts))
        );
        assert_eq!(pairs(0, 2), Err(Error::WorkLimit("conflict comparisons")));
    }

    /// Three wires in one cell: each is looked up against the wires after
    /// it alone, three probes in all. Charging a move's own entries and
    /// those of earlier moves would take nine (#255).
    #[test]
    fn conflict_probes_are_charged_for_later_moves_alone() {
        let layers = [Layer {
            direction: Direction::Horizontal,
            tracks: vec![0, 5, 10],
            stops: vec![0, 10],
            wire_cost: 1,
        }];
        let graph = Graph::new(&layers, &[], &[], &[]).unwrap();
        let (_, info) = one_layer(1);
        let shapes = [0, 10, 20].map(|y| vec![LayerRect::new(0, [0, y - 4, 20, y + 4])]);
        let pairs = |budget| conflicts(&info, &graph, &shapes, &[1_000], 3, budget);
        assert_eq!(pairs(3).unwrap().different_net.len(), 2);
        assert_eq!(pairs(2), Err(Error::WorkLimit("conflict comparisons")));
    }

    /// A build denser than [`MAX_SHAPE_PROBES`] admits, as a real stack's
    /// via and wire moves are, stays within the conflict budget (#255).
    #[test]
    fn a_dense_conflict_build_exceeds_the_shape_budget_and_completes() {
        const MOVES: usize = 8_400;
        const { assert!(MOVES * (MOVES - 1) / 2 > MAX_SHAPE_PROBES) };
        let (graph, info) = one_layer(MOVES);
        // Clear of each other, and all in one cell of the index.
        let shapes: Vec<MoveShapes> = (0..MOVES as i128)
            .map(|i| vec![LayerRect::new(0, [20 * i, 0, 20 * i + 8, 8])])
            .collect();
        let found = conflicts(
            &info,
            &graph,
            &shapes,
            &[1_000_000],
            detailed::MAX_CONFLICTS,
            MAX_CONFLICT_PROBES,
        )
        .unwrap();
        assert!(found.different_net.is_empty() && found.same_net.is_empty());
    }

    /// A graph of `moves` wires on one track, and its layer's rules.
    fn one_layer(moves: usize) -> (Graph, [Info; 1]) {
        let layers = [Layer {
            direction: Direction::Horizontal,
            tracks: vec![0],
            stops: (0..=moves as i64).map(|x| 10 * x).collect(),
            wire_cost: 1,
        }];
        let info = [Info::Routing {
            index: 0,
            direction: Direction::Horizontal,
            width: 4,
            spacing: RoutingSpacing {
                baseline: 4,
                ..RoutingSpacing::default()
            },
        }];
        (Graph::new(&layers, &[], &[], &[]).unwrap(), info)
    }

    #[test]
    fn placed_via_arrays_share_the_obstacle_budget() {
        let technology = lef::parse(
            "VERSION 5.8 ; UNITS DATABASE MICRONS 1000 ; END UNITS
             LAYER H TYPE ROUTING ; DIRECTION HORIZONTAL ; PITCH 1 ; WIDTH 0.01 ; SPACING 0.01 ; END H
             LAYER C TYPE CUT ; SPACING 0.01 ; ENCLOSURE 0.005 0.005 ; END C
             LAYER V TYPE ROUTING ; DIRECTION VERTICAL ; PITCH 1 ; WIDTH 0.01 ; SPACING 0.01 ; END V
             END LIBRARY",
        )
        .unwrap();
        let design = def::parse(
            "VERSION 5.8 ; DESIGN t ; UNITS DISTANCE MICRONS 1000 ;
             DIEAREA ( 0 0 ) ( 500 500 ) ;
             TRACKS X 100 DO 1 STEP 100 LAYER V ;
             TRACKS Y 100 DO 1 STEP 100 LAYER H ;
             VIAS 1 ;
             - array + VIARULE G + CUTSIZE 10 10 + LAYERS H C V
               + CUTSPACING 10 10 + ENCLOSURE 5 5 5 5 + ROWCOL 1 3 ;
             END VIAS
             SPECIALNETS 1 ;
             - pwr + USE POWER + ROUTED H 10 ( 100 100 ) array NEW H 10 ( 200 200 ) array ;
             END SPECIALNETS END DESIGN",
        )
        .unwrap();
        // Each placement adds three cuts and two pads.
        assert_eq!(
            derive_with_obstacle_limit(&design, &technology, 9),
            Err(Error::WorkLimit("obstacle shapes"))
        );
        let inputs = derive_with_obstacle_limit(&design, &technology, 10).unwrap();
        assert_eq!(inputs.obstacles.len(), 10);
        assert_eq!(
            inputs.obstacles.iter().filter(|o| o.layer == "C").count(),
            6
        );
    }
}

#[cfg(test)]
mod notch_tests {
    use super::notch_fill;

    #[test]
    fn a_new_pad_can_bridge_a_pin_inside_its_guide() {
        use super::{same_net_gaps, LayerRect, RoutingSpacing, MAX_SHAPE_PROBES};
        let metal = [
            LayerRect::new(0, [0, 0, 200, 80]),
            LayerRect::new(0, [40, 90, 120, 170]),
        ];
        let layers = [(
            "M1".into(),
            RoutingSpacing {
                baseline: 40,
                ..RoutingSpacing::default()
            },
        )];
        let gaps = |guide| {
            let mut probes = MAX_SHAPE_PROBES;
            same_net_gaps(&metal, 0..1, &layers, &[30], &[vec![guide]], &mut probes).unwrap()
        };
        assert_eq!(
            gaps([0, 0, 200, 170]),
            vec![(1, 0, Some([40, 80, 120, 90]))]
        );
        assert_eq!(gaps([0, 90, 200, 170]), vec![(1, 0, None)]);
    }

    #[test]
    fn a_notch_is_filled_over_the_shared_span_alone() {
        let below = [0, 0, 320, 260];
        // Facing across a gap of 80 in `y`, and the same turned into `x`.
        assert_eq!(
            notch_fill(&below, &[0, 340, 320, 600], 140),
            Some([0, 260, 320, 340])
        );
        assert_eq!(
            notch_fill(&[0, 0, 260, 320], &[340, 0, 600, 320], 140),
            Some([260, 0, 340, 320])
        );
        // Sharing exactly a wire, less than a wire, and only diagonally.
        assert!(notch_fill(&below, &[40, 340, 360, 600], 140).is_some());
        assert_eq!(notch_fill(&below, &[42, 340, 360, 600], 140), None);
        assert_eq!(notch_fill(&below, &[330, 340, 600, 600], 140), None);
        // A corner off the database grid.
        assert_eq!(notch_fill(&below, &[0, 341, 320, 600], 140), None);
    }
}
