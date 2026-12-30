//! Bottom-up buffer insertion into the zero-skew tree of a placed design's
//! clock net, with the legalization of the inserted cells and the split of
//! the net around them.
//!
//! [`insert`] takes a placed [`Design`], its LEF library and a [`Request`]:
//! the name of one clock net, the wire parasitics per DBU ([`Wire`], as the
//! kernel takes them), the capacitance of every sink pin and the buffer cells
//! that may be inserted, each with its pins, input capacitance, drive
//! resistance, intrinsic delay and largest load. It builds the kernel's tree
//! over the net's loads, inserts buffers bottom-up where a load exceeds a
//! limit, places each buffer on a legal site near its merging point, splits
//! the net so that the source and every buffer drive their own stage, and
//! returns the legalized and verified design with a [`Report`] of the schema
//! `ariadne-pnr/cts/1`. The input is never modified; an error returns no
//! design.
//!
//! # Units
//!
//! Lengths are DEF database units (DBU), capacitance femtofarads (fF),
//! resistance ohms and delay femtoseconds: an ohm times a femtofarad is a
//! femtosecond, so the wire's Elmore delay and a buffer's drive resistance
//! times its load are in one unit. [`Request::pin_capacitance_ff`] is keyed
//! by `(cell, pin)` of the cell's LEF `MACRO` and
//! [`Request::port_capacitance_ff`] by the name of a top-level pin, as the
//! electrical data of [`crate::repair`] is. Every value is a finite number
//! of at least zero.
//!
//! # Request document
//!
//! [`Request::parse_json`] reads a request from an
//! `ariadne-pnr/cts-request/1` document, its file form for the `ariadne-cts`
//! command; the [`request`](super::request) module documents the schema. A
//! document that does not read is a
//! [`RequestError`](super::request::RequestError), and one that reads is
//! judged exactly as a request built in code is.
//!
//! # Method
//!
//! The topology and the embedding are the kernel's: the recursive median
//! partition and the deferred-merge embedding of [`super`], which the
//! kernel's documentation cites. On top of them:
//!
//! - **Delay model.** Every edge adds Elmore's delay
//!   `r * l * (c * l / 2 + C)`, where `C` is the capacitance the edge drives:
//!   the wire below it and the pins below it down to the next buffer inputs,
//!   which count as their input capacitance and stop the sum. A buffer adds
//!   its intrinsic delay and its drive resistance times the load on its
//!   output to every sink below it, the linear delay model of logical effort
//!   (I. Sutherland, R. F. Sproull and D. Harris, *Logical Effort: Designing
//!   Fast CMOS Circuits*, Morgan Kaufmann, 1999). The source is an ideal
//!   driver without resistance.
//! - **Insertion.** Bottom-up over the merges, as van Ginneken's buffer
//!   placement proceeds (L. P. P. P. van Ginneken, "Buffer placement in
//!   distributed RC-tree networks for minimal Elmore delay", ISCAS, 1990),
//!   but keeping one solution per node. At a merge whose merged capacitance
//!   exceeds the smallest limit among the cells, the merge takes the cell
//!   with the smallest limit that holds it (ties in request order), and its
//!   input capacitance is what the merge's parent sees. When no cell holds
//!   the merged capacitance, the heavier of the two sides that has no buffer
//!   yet takes one at its own root, a sink pin included, with the buffer
//!   beside the pin, and the merge is balanced again. With both sides
//!   buffered and the merge still over every limit, that is
//!   [`BufferError::LoadExceeded`], unless the levels below serve the net.
//!   A sink whose own capacitance exceeds every limit is
//!   [`BufferError::SinkTooHeavy`] when a buffer is required beside it.
//! - **Levels.** Balancing a buffer's delay with wire in series takes far
//!   more wire than any buffer drives: on 1.66e-4 ohm/DBU and 2.15e-4
//!   fF/DBU, millimetres for one buffer of 135 ps. A net the insertion above
//!   refuses as `LoadExceeded` is therefore planned again level by level.
//!   Each level takes the zero-skew tree over the previous level's buffer
//!   inputs (the sinks at first), cuts it at the smallest depth whose
//!   subtrees have at least two leaves and can be given one delay within
//!   the limits, and buffers the root of each. It takes the earliest delay
//!   that lies in a cell's achievable delay range for every group. Levels
//!   end when the source can drive what is left within the smallest limit.
//!   Every sink then has the same number of buffers above it. A faster
//!   buffer of a level is slowed by *load wire*: detour on its own output,
//!   ahead of the wire it drives, whose capacitance the buffer's resistance
//!   turns into delay
//!   (`R * c * p + r * p * (c * p / 2 + C)` for `p` DBU ahead of `C`). It
//!   counts in the stage load. In the trees it is a junction at the
//!   buffer's output, one for every buffer of a level, of no length for the
//!   slowest; the report lists it as wire with `detour_dbu`. The rebalancing
//!   equalizes each level again the same way. The smallest depth is a
//!   greedy choice, not an optimum of buffers or wire. When no depth serves a
//!   level, the result is the `LoadExceeded` of the first insertion, as for
//!   two sinks farther apart than a buffer drives: wire longer than that
//!   needs a repeater chain, which is out of scope.
//! - **Balance.** Each merge balances the delays of its two sides by the
//!   wire to each, buffer delays included, as the kernel balances wire
//!   delays; the faster side takes detour wire where the merging segment
//!   cannot slide far enough. With zero wire resistance no wire adds delay,
//!   so the buffer delays stay as skew.
//! - **Legalization and the phases.** A buffer is targeted so that its input
//!   pin lands on its merging point, and [`legalize::legalize`] places it on
//!   a legal site near there with the other movable components where they
//!   are; [`legalize::verify`] then finds no violation or there is no
//!   result. The tree is measured three times, and the report names the
//!   phase of every figure. *Designed*: before legalization, every buffer at
//!   its merging point, both its pins there. *Legalized*: the designed wire
//!   with every pin where the final placement puts it, junctions where they
//!   were designed, and each edge lengthened to the Manhattan distance
//!   between its final ends. *Rebalanced*: the embedding run again with
//!   every buffer pinned at its final pins; at a pinned merge the output
//!   point is fixed and the faster side is lengthened. The report lists the
//!   rebalanced wire. With positive wire resistance, the designed and
//!   rebalanced skew is zero within [`SKEW_BOUND`] relative to the largest
//!   arrival. The pass returns [`CtsError::Unbalanceable`] if the wire cannot
//!   balance a merge, or [`BufferError::SkewExceeded`] if the measured skew
//!   exceeds the bound.
//! - **Detour.** An edge's electrical length is never shorter than the
//!   Manhattan distance between its ends; the excess is detour wire, which
//!   gets no shape, as in the kernel. Routing is out of scope.
//!
//! # Policies
//!
//! - **The net.** A physical net includes all of its `NETS` records and
//!   top-level `PINS` assignments. It must have no wiring, no `( * pin )`
//!   connection, no `SPECIALNETS` record, and
//!   at least one sink: [`BufferError::RoutedNet`],
//!   [`BufferError::WildcardConnection`], [`BufferError::SpecialNet`] and
//!   [`BufferError::NoSinks`] otherwise. An edit would leave wiring stale,
//!   and a wildcard may stand for sinks the tree cannot place. Every clock
//!   terminal belongs only to this physical net ([`BufferError::SharedTerminal`]).
//! - **Driver and sinks.** Exactly one connection drives the net by LEF
//!   direction, an `OUTPUT` pin of an instance or an `INPUT` top-level pin:
//!   [`BufferError::NoDriver`] and [`BufferError::TwoDrivers`] otherwise.
//!   Every other connection is a sink, an `INPUT` pin or an `OUTPUT`
//!   top-level pin; an `INOUT`, `FEEDTHRU` or `OUTPUT TRISTATE` pin or a port
//!   without a direction is [`BufferError::UndirectedPin`]. A sink whose
//!   capacitance is not declared is
//!   [`BufferError::UndeclaredCapacitance`].
//! - **Placement.** Every component is placed
//!   ([`BufferError::UnplacedComponent`]) and every connection names a placed
//!   pin with a shape ([`BufferError::UnknownConnection`],
//!   [`BufferError::UnknownPin`]).
//! - **Buffer cells.** Each is declared once in LEF
//!   ([`BufferError::UnknownCell`]), with the named pins
//!   ([`BufferError::UnknownPin`]), exactly one `INPUT` and one `OUTPUT`
//!   signal pin ([`BufferError::NotABuffer`]). Each master has one electrical
//!   model ([`BufferError::ConflictingBufferModel`]). The planners leave
//!   out cells wider than every free run of their LEF site when a narrower
//!   candidate fits. Free runs come from [`legalize::site_intervals`], so
//!   movable cells can make room during legalization.
//! - **Supply pins.** A supply pin of a buffer gets no connection of its own
//!   when exactly one net has a `( * pin )` connection for it and that net's
//!   `USE` is the pin's kind (power or ground). A lone such net of no `USE`
//!   serves it too, unless a net of the pin's kind names a pin of this name,
//!   or the design has a net of that `USE` while the wildcard reaches no
//!   supply pin of the design. It gets none either when no wildcard reaches
//!   it and the design has no supply of its kind: no net connects a component
//!   pin of the kind, and no net of that `USE` is routed or has a top-level
//!   pin. Any other is named, as `( buffer pin )`, which overrides a
//!   wildcard, on a net whose `USE` is that kind: the one such net that
//!   connects a pin of this name, or, if none does, the only such net of the
//!   design. With no such net or several, the result is
//!   [`BufferError::UnconnectedSupply`]. Existing connections are unchanged,
//!   so supplies may be wired before the tree is built.
//! - **Names.** The buffers are `net_buf1`, `net_buf2`, ... and drive
//!   `net_buf1_out`, `net_buf2_out`, ..., in the order of the tree. A name
//!   taken by a component or a net of the design or of this pass is skipped,
//!   and a net never takes an instance's name. The original net keeps its
//!   name, its driver and the sinks and buffer inputs the source drives; each
//!   new net keeps the `USE` and the `NONDEFAULTRULE` of the original, and
//!   carries no wiring.
//! - **Limits after placement.** Placement can make the rebalanced wire
//!   longer than the designed, so a buffer chosen at its limit may end above
//!   it. The tree is then planned again, at most eight times in all, with the
//!   largest excess reserved under every limit. An overload that remains, or
//!   a headroom no tree can keep, is [`BufferError::StageOverload`], without
//!   a design.
//! - **Existing metal.** As in [`crate::repair`], a `PLACED` instance with a
//!   signal pin on a wired net stays where it is. The legalizer also holds
//!   instances whose moves would lose supply contact or make a short to
//!   an existing route or top-level port. A new buffer that would touch
//!   another net's route or port returns [`BufferError::RoutingShort`].
//!   Comparing the original and final drawings also catches new shorts
//!   between nets and broken connections on unrelated nets, including ones
//!   without routes ([`BufferError::NetShort`], [`BufferError::NetOpen`]).
//!   A pin no net connects counts as metal of its own (reported as
//!   `instance/pin`). Such signal pins stay apart from each other too, since
//!   both may be drivers. An unconnected supply pin still conducts: two nets
//!   that newly meet through one are a [`BufferError::NetShort`], and parting
//!   what it alone joined is a [`BufferError::NetOpen`]; two unconnected pins
//!   of one instance are not thereby one net, and may part. A buffer
//!   supply pin must join the one group the supply's terminals formed, by
//!   route or abutment, or else one of its routes; otherwise it is a
//!   [`BufferError::NetOpen`].
//!   Metal the checker cannot draw returns [`BufferError::RoutingUnverified`].
//! - **Out of scope.** Liberty parsing, useful skew, clock gates, routing and
//!   the drive resistance of the source.
//!
//! # Transition limit
//!
//! With [`Request::max_transition_ps`] the pass also bounds the modeled
//! 10 % to 90 % transition at every clock sink and buffer input that a
//! modeled driver drives. Without it, the pass and its bytes are unchanged.
//!
//! - **Estimate.** `S = intrinsic_slew_ps + slew_ps_per_ff * C`, `C` the
//!   whole stage's pin and wire load in fF, and `hypot(S, ln(9) * T)` at a
//!   pin, `T` the Elmore delay in ps from the stage's driver, which restarts
//!   at each buffer. Stage wire, load wire and balancing detours are all in
//!   `C` and `T`. It is an estimate of the engine's own tree, not a timing
//!   analysis; an external timer builds its own wires from the placement.
//! - **Models.** Only a buffer cell with [`BufferCell::slew`] is inserted;
//!   the others are ignored, and no cell with one is
//!   [`BufferError::TransitionModelMissing`]. The source's stage is judged
//!   only with [`Request::source_slew`]; without it the report counts its
//!   receiving pins as unmodeled.
//! - **Planning.** A merge takes a buffer when its load is over the smallest
//!   limit, or when the cell of the smallest limit that can meet the
//!   transition limit at all would not keep the merge's slowest pin within
//!   it. The chosen cell holds both the load and the transition. With a
//!   source model, the planners check the unbuffered tree first and judge
//!   the root stage using the source's own wire and coefficients. Load wire
//!   is bounded by both limits. A wire that needs repeaters, or a stage no
//!   eligible cell can drive within the limit, returns
//!   [`BufferError::TransitionUnreachable`].
//! - **Limits after placement.** A rebalanced tree over the transition limit
//!   is planned again with a margin under the limit, within the same eight
//!   attempts as an overload; what remains is
//!   [`BufferError::TransitionExceeded`].
//!
//! # Report schema `ariadne-pnr/cts/1`
//!
//! [`Report::to_json`] writes one object: `schema`, `design`, `net`,
//! `units`, `phases` (the three names above, each with its sentence) and
//! `summary`, whose `wirelength_dbu`, `detour_dbu`, `latency_fs` and
//! `skew_fs` each hold the three phases and whose `largest_load_ff` names the
//! buffer with the largest load in the rebalanced tree or is `null` without
//! buffers. With a transition limit, and only then, `summary` also has
//! `transition`: `{ limit_ps, worst_ps: { designed, legalized, rebalanced },
//! root_stage, unmodeled_pins }`. A worst is the largest modeled transition
//! of a receiving pin of the whole tree, `null` when the phase models none;
//! `root_stage` is `modeled` or `unmodeled` by the source model, and
//! `unmodeled_pins` counts the source's receiving pins when it has none.
//! Then `stages`, `buffers`, `sinks` and `wire`, each `{ total,
//! returned, omitted, items }`, where at most [`MAX_ITEMS`] items are kept
//! in the order of the tree and `omitted` counts the rest, while every
//! figure of `summary` covers the whole tree. A stage is one driver's net:
//! `{ net, driver, component, cell, depth, load_ff, limit_ff, status, sinks,
//! buffers, wire_dbu }`, its status `pass` or `unverified` (the
//! source has no limit). A buffer is `{ component, cell, net, input_net,
//! location, orientation, target, displacement_dbu, load_ff, limit_ff,
//! status, delay_fs }` with `cell_index` naming the request's buffer. A
//! sink is `{ pin, net, arrival_fs: { designed,
//! legalized, rebalanced }, buffers }`. The edges of `wire` are the nodes
//! of the rebalanced tree in their order, the source left out, each `{
//! parent, from, to, pin, net, wire_dbu, detour_dbu }`, `parent` indexing
//! the nodes with the source at `0`. `legalization` holds the legalizer's
//! figures. Equal inputs give
//! byte-identical JSON.

use super::transition::{self, Bound};
use super::{balance, lengthened, topology, Cluster, CtsError, Region, Sink, Wire};
use crate::check::{verify_placement_connectivity, PlacementError};
use crate::def::{
    effective_net_uses, Component, Connection, Design, Net, NetKind, Orientation, PhysicalNet,
    PinName, Placement, Position, Use,
};
use crate::geometry::DbuScale;
use crate::lef::{Macro, PinDirection, PinUse, Technology};
use crate::legalize::{self, LegalizeError, Stats, Verification};
use crate::metrics::geometry::{Library, Scale};
use crate::metrics::{macro_library, pin_bounds, MetricsError};
use crate::repair::electrical::{buffer_pins, Geometry};
use crate::repair::{RepairError, RepairOptions, SlewDriver};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fmt;
use std::ops::RangeInclusive;

/// The compatibility contract of the reports, as the JSON spells it.
pub const SCHEMA: &str = "ariadne-pnr/cts/1";
/// The most items each list of a report keeps; the counts stay exact.
pub const MAX_ITEMS: usize = 256;
/// The relative bound on skew in the designed and rebalanced trees with
/// positive wire resistance, measured against the largest arrival.
pub const SKEW_BOUND: f64 = 1e-9;
/// How many times a tree is planned before an overload after placement is
/// the result.
const PLAN_ATTEMPTS: usize = 8;

/// A cell that may be inserted as a clock buffer.
#[derive(Debug, Clone, PartialEq)]
pub struct BufferCell {
    /// The cell's LEF `MACRO` name.
    pub cell: String,
    /// The input pin and the output pin, as the macro declares them.
    pub input: String,
    pub output: String,
    /// The input capacitance, in fF: finite, at least zero.
    pub input_capacitance_ff: f64,
    /// The drive resistance, in ohms: finite, at least zero.
    pub drive_resistance_ohm: f64,
    /// The intrinsic delay without a load, in fs: finite, at least zero.
    pub intrinsic_delay_fs: f64,
    /// The largest load the output drives, in fF: finite, above zero.
    pub max_load_ff: f64,
    /// The output transition of the cell: finite coefficients of at least
    /// zero, not `-0.0`. A cell without it is not inserted under a
    /// transition limit.
    pub slew: Option<SlewDriver>,
}

/// What [`insert`] needs beyond the design and its library.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    /// The name of the physical clock net.
    pub net: String,
    /// The wire's resistance and capacitance per DBU.
    pub wire: Wire,
    /// The cells that may be inserted: at least one.
    pub buffers: Vec<BufferCell>,
    /// The capacitance of a sink pin, in fF, by `(cell, pin)`.
    pub pin_capacitance_ff: HashMap<(String, String), f64>,
    /// The capacitance of a top-level sink pin, in fF, by name.
    pub port_capacitance_ff: HashMap<String, f64>,
    /// The largest modeled transition at a receiving pin, in ps: finite,
    /// above zero. `None` judges no transition.
    pub max_transition_ps: Option<f64>,
    /// The output transition of whatever drives the clock net, as
    /// [`BufferCell::slew`].
    pub source_slew: Option<SlewDriver>,
}

/// A list of a report: the first [`MAX_ITEMS`] items, and how many more
/// were made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Items<T> {
    /// The items kept, in the order made.
    pub kept: Vec<T>,
    /// The items beyond [`MAX_ITEMS`].
    pub omitted: usize,
}

impl<T> Default for Items<T> {
    fn default() -> Self {
        Self {
            kept: Vec::new(),
            omitted: 0,
        }
    }
}

impl<T> Items<T> {
    fn push(&mut self, item: T) {
        if self.kept.len() < MAX_ITEMS {
            self.kept.push(item);
        } else {
            self.omitted += 1;
        }
    }

    /// The items made, kept or not.
    pub fn total(&self) -> usize {
        self.kept.len() + self.omitted
    }
}

/// What a node of the buffered tree is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The pin that drives the clock net.
    Source,
    /// An inserted buffer, of the cell indexed into [`Request::buffers`].
    Buffer { cell: usize },
    /// A merging point without a buffer: a junction of the wire.
    Junction,
    /// A sink pin, indexed into the sinks of the net.
    Sink { sink: usize },
}

/// One node of a [`Tree`].
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    /// The index of the parent, always smaller than this node's; `None` at
    /// the source.
    pub parent: Option<usize>,
    pub kind: Kind,
    /// Where the edge from the parent ends: the buffer's input pin, the
    /// sink pin or the junction, in DBU.
    pub input: (f64, f64),
    /// Where the edges to the children start: the buffer's output pin;
    /// elsewhere [`Node::input`].
    pub output: (f64, f64),
    /// The electrical length of the edge from the parent's output to
    /// [`Node::input`], in DBU; zero at the source.
    pub edge_length: f64,
}

/// The buffered tree as one phase measures it.
#[derive(Debug, Clone, PartialEq)]
pub struct Tree {
    /// Parents precede children and the source is first.
    pub nodes: Vec<Node>,
    /// For each node, the cluster of the kernel's topology it is: a sink's
    /// index or `sinks + merge`, and `None` for the source.
    pub clusters: Vec<Option<usize>>,
    /// The arrival time at each sink pin, in fs, in the order of the sinks.
    pub arrivals: Vec<f64>,
    /// The capacitance the edge into each node drives, in fF: the sink, the
    /// buffer's input, or the whole subtree down to the buffer inputs below
    /// a junction.
    pub seen: Vec<f64>,
    /// The load on the output of each node, in fF: the wire and the pins
    /// down to the next buffer inputs; a buffer's stage load.
    pub load: Vec<f64>,
    /// The sum of the electrical edge lengths, in DBU.
    pub wirelength: f64,
    /// The part of [`Tree::wirelength`] beyond the Manhattan distances
    /// between the ends of the edges.
    pub detour: f64,
    /// The largest arrival time, in fs.
    pub latency: f64,
    /// Largest minus smallest arrival time, in fs.
    pub skew: f64,
}

/// The figures of one phase.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Phase {
    pub wirelength: f64,
    pub detour: f64,
    pub latency: f64,
    pub skew: f64,
}

/// Whether a limit holds in the rebalanced tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// The load is stated, the limit too, and the load holds.
    Pass,
    /// No limit is stated: the source's stage.
    Unverified,
}

impl Status {
    /// The spelling in the report.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Unverified => "unverified",
        }
    }
}

/// One driver's net: the stage it drives.
#[derive(Debug, Clone, PartialEq)]
pub struct Stage {
    /// The net's name in the returned design.
    pub net: String,
    /// The driving pin, as `instance/pin` or a top-level pin's name.
    pub driver: String,
    /// The inserted buffer that drives the stage, if one does.
    pub component: Option<String>,
    pub cell: Option<String>,
    /// The buffers on the path from the source up to this driver, it
    /// included.
    pub depth: usize,
    /// The load on the driver's output in the rebalanced tree, in fF, and
    /// the limit it is judged against.
    pub load_ff: f64,
    pub limit_ff: Option<f64>,
    pub status: Status,
    /// The sink pins and the buffer inputs the net drives.
    pub sinks: usize,
    pub buffers: usize,
    /// The electrical length of the net's edges, in DBU.
    pub wire_dbu: f64,
}

/// An inserted buffer in the returned design.
#[derive(Debug, Clone, PartialEq)]
pub struct BufferReport {
    pub component: String,
    /// The cell's LEF `MACRO` name, and its index into the request's buffers.
    pub cell: String,
    pub cell_index: usize,
    /// The net it drives and the net its input is on.
    pub net: String,
    pub input_net: String,
    /// The lower left corner of its footprint in the returned design, in
    /// DBU, and its orientation.
    pub location: (i64, i64),
    pub orientation: Orientation,
    /// The lower left corner its input pin was targeted at, in DBU.
    pub target: (f64, f64),
    /// The Manhattan distance from the target to the location, in DBU.
    pub displacement: f64,
    /// The load on its output in the rebalanced tree, in fF, and its limit.
    pub load_ff: f64,
    pub limit_ff: f64,
    pub status: Status,
    /// The intrinsic delay and the drive resistance times the load, in fs.
    pub delay_fs: f64,
}

/// A sink of the net in the returned design.
#[derive(Debug, Clone, PartialEq)]
pub struct SinkReport {
    /// The pin, as `instance/pin` or a top-level pin's name.
    pub pin: String,
    /// The net that drives it in the returned design.
    pub net: String,
    /// The arrival time in the designed, the legalized and the rebalanced
    /// tree, in fs.
    pub arrival_fs: [f64; 3],
    /// The buffers on its path from the source.
    pub buffers: usize,
}

/// An edge of the rebalanced tree. The edges are the nodes of the tree in
/// their order, the source left out: the item at index `i` ends at node
/// `i + 1`, and [`EdgeReport::parent`] indexes that list of nodes, `0`
/// being the source.
#[derive(Debug, Clone, PartialEq)]
pub struct EdgeReport {
    /// The node the edge starts from.
    pub parent: usize,
    /// Where the edge starts, the parent's output, and where it ends, the
    /// node's input; in DBU.
    pub from: (f64, f64),
    pub to: (f64, f64),
    /// The pin at the end of the edge, for a buffer's input or a sink;
    /// `None` for a junction.
    pub pin: Option<String>,
    pub net: String,
    /// The electrical length of the edge and its detour part, in DBU.
    pub wire_dbu: f64,
    pub detour_dbu: f64,
}

/// The figures that cover the whole tree.
#[derive(Debug, Clone, PartialEq)]
pub struct Summary {
    pub sinks: usize,
    pub buffers: usize,
    /// The drivers of the tree: the source and the buffers.
    pub stages: usize,
    pub designed: Phase,
    pub legalized: Phase,
    pub rebalanced: Phase,
    /// The largest load on a buffer in the rebalanced tree, in fF, with the
    /// buffer and its limit; `None` without buffers.
    pub largest_load: Option<(f64, String, f64)>,
    /// `None` without a transition limit.
    pub transition: Option<TransitionSummary>,
}

/// The modeled transitions under [`Request::max_transition_ps`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransitionSummary {
    pub limit_ps: f64,
    /// The largest modeled transition of a receiving pin in the designed, the
    /// legalized and the rebalanced tree, in ps; `None` without a modeled pin.
    pub worst_ps: [Option<f64>; 3],
    /// Whether the source has a model, and so its stage is judged.
    pub source_modeled: bool,
    /// The receiving pins of the source's stage when it has none.
    pub unmodeled_pins: usize,
}

/// What the pass did and what the three phases of its tree measure.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub design: String,
    pub net: String,
    pub summary: Summary,
    /// The stages in the order of the tree: the source first.
    pub stages: Items<Stage>,
    /// The buffers in the order of the tree.
    pub buffers: Items<BufferReport>,
    /// The sinks in the order of the net's connections.
    pub sinks: Items<SinkReport>,
    /// The edges of the rebalanced tree in the order of its nodes, the
    /// source left out.
    pub wire: Items<EdgeReport>,
    /// The figures of the legalization.
    pub legalization: Stats,
}

/// A design with its buffered clock tree, its three trees and the report.
#[derive(Debug, Clone, PartialEq)]
pub struct Buffered {
    /// The design with the buffers placed and the net split, legalized and
    /// verified.
    pub design: Design,
    /// The designed, the legalized and the rebalanced tree, in that order;
    /// the report summarizes them.
    pub trees: [Tree; 3],
    pub report: Report,
}

/// Why a clock net could not be buffered.
#[derive(Debug, Clone, PartialEq)]
pub enum BufferError {
    /// The named option is out of its range.
    InvalidOption(&'static str),
    /// This field of the buffer cell is out of its range.
    InvalidBuffer { cell: String, field: &'static str },
    /// No net of the design has this name.
    UnknownNet { net: String },
    /// The net has no sink.
    NoSinks { net: String },
    /// The LEF library does not declare the macro once.
    UnknownCell { cell: String },
    /// The macro does not declare the pin with a shape.
    UnknownPin { cell: String, pin: String },
    /// The cell lacks the requested pair of signal pins or has extra signal pins.
    NotABuffer { cell: String },
    /// Entries for this LEF master disagree on its pins or electrical values.
    ConflictingBufferModel { cell: String },
    /// A new instance of the cell would leave this supply pin unconnected:
    /// the design connects supplies of its kind, and no one net of them is
    /// the pin's.
    UnconnectedSupply { cell: String, pin: String },
    /// The net has a `( * pin )` connection.
    WildcardConnection { net: String },
    /// The net carries wiring.
    RoutedNet { net: String },
    /// A `SPECIALNETS` record repeats the net's name.
    SpecialNet { net: String },
    /// The pin may drive the net or load it, or its direction is not stated.
    UndirectedPin { pin: String },
    /// The net has no output pin to drive the tree.
    NoDriver { net: String },
    /// The net has several output pins.
    TwoDrivers { net: String },
    /// A clock terminal also belongs to another physical net.
    SharedTerminal { pin: String, net: String },
    /// The connection names no placed pin with a shape.
    UnknownConnection { pin: String },
    /// The component has no location.
    UnplacedComponent { component: String },
    /// The capacitance of this sink pin is not declared.
    UndeclaredCapacitance { pin: String },
    /// This sink's own capacitance exceeds every buffer limit, and a buffer
    /// is required beside it.
    SinkTooHeavy { pin: String },
    /// No buffer drives the capacitance below this merge, its sides
    /// buffered.
    LoadExceeded { merge: usize },
    /// After placement and rebalancing, a buffer drives more than its
    /// limit. No design comes back.
    StageOverload {
        component: String,
        net: String,
        load_ff: f64,
        limit_ff: f64,
    },
    /// A transition limit is set and no buffer cell has a transition model.
    TransitionModelMissing,
    /// No plan keeps every modeled transition within the limit.
    TransitionUnreachable { limit_ps: f64 },
    /// After placement and rebalancing, a receiving pin is over the
    /// transition limit. No design comes back.
    TransitionExceeded {
        pin: String,
        transition_ps: f64,
        limit_ps: f64,
    },
    /// An inserted buffer would touch existing metal of another net.
    RoutingShort { component: String },
    /// The edit brought metal on two different nets into contact.
    NetShort { net: String, other_net: String },
    /// The edit separated an existing connected group on an unrelated net.
    NetOpen { net: String },
    /// Existing metal could not be drawn to check the placement safely.
    RoutingUnverified { net: String, reason: String },
    /// The measured skew of a balanced phase exceeded [`SKEW_BOUND`].
    SkewExceeded { skew_fs: f64, latency_fs: f64 },
    /// The zero-skew tree could not be built.
    Tree(CtsError),
    /// A macro the pins come from could not be converted.
    Library(MetricsError),
    /// The input cannot be read, or the edited design could not be
    /// legalized. No design comes back.
    Legalize(LegalizeError),
    /// The legalized design is not legal. No design comes back.
    Verify(Verification),
}

impl fmt::Display for BufferError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidOption(name) => write!(f, "option {name} is out of range"),
            Self::InvalidBuffer { cell, field } => {
                write!(f, "the {field} of buffer cell {cell} is out of range")
            }
            Self::UnknownNet { net } => write!(f, "no net of the design is named {net}"),
            Self::NoSinks { net } => write!(f, "net {net} has no sink"),
            Self::UnknownCell { cell } => {
                write!(f, "the LEF library does not declare the macro {cell} once")
            }
            Self::UnknownPin { cell, pin } => {
                write!(
                    f,
                    "the macro {cell} does not declare the pin {pin} with a shape"
                )
            }
            Self::NotABuffer { cell } => write!(
                f,
                "{cell} must have exactly the requested INPUT and OUTPUT signal pins"
            ),
            Self::ConflictingBufferModel { cell } => {
                write!(f, "more than one buffer model was supplied for {cell}")
            }
            Self::UnconnectedSupply { cell, pin } => write!(
                f,
                "a new instance of {cell} would leave its supply pin {pin} unconnected: no \
                 single net of its USE is determined"
            ),
            Self::WildcardConnection { net } => write!(
                f,
                "net {net} has a ( * pin ) connection, which may stand for sinks the tree \
                 cannot place"
            ),
            Self::RoutedNet { net } => {
                write!(
                    f,
                    "net {net} carries wiring, which the split would leave stale"
                )
            }
            Self::SpecialNet { net } => {
                write!(f, "a SPECIALNETS record repeats the name of net {net}")
            }
            Self::UndirectedPin { pin } => write!(
                f,
                "pin {pin} may drive the net or load it, so the tree cannot take it as a sink \
                 or a source"
            ),
            Self::NoDriver { net } => write!(f, "net {net} has no output pin"),
            Self::TwoDrivers { net } => write!(f, "net {net} has several output pins"),
            Self::SharedTerminal { pin, net } => {
                write!(f, "clock terminal {pin} also belongs to net {net}")
            }
            Self::UnknownConnection { pin } => {
                write!(f, "connection {pin} names no placed pin with a shape")
            }
            Self::UnplacedComponent { component } => {
                write!(f, "component {component} is not placed")
            }
            Self::UndeclaredCapacitance { pin } => {
                write!(f, "the capacitance of sink pin {pin} is not declared")
            }
            Self::SinkTooHeavy { pin } => write!(
                f,
                "the capacitance of sink {pin} alone exceeds every buffer limit, and a buffer \
                 is required beside it"
            ),
            Self::LoadExceeded { merge } => write!(
                f,
                "no buffer drives the capacitance below merge {merge} with its sides buffered"
            ),
            Self::StageOverload {
                component,
                net,
                load_ff,
                limit_ff,
            } => write!(
                f,
                "the placed stage {net} of buffer {component} loads {load_ff:.3} fF, over its \
                 limit of {limit_ff:.3} fF"
            ),
            Self::TransitionModelMissing => write!(
                f,
                "a transition limit is set, but no buffer cell has a transition model"
            ),
            Self::TransitionUnreachable { limit_ps } => write!(
                f,
                "no buffer tree keeps every modeled transition within {limit_ps} ps"
            ),
            Self::TransitionExceeded {
                pin,
                transition_ps,
                limit_ps,
            } => write!(
                f,
                "the placed tree has a modeled transition of {transition_ps:.3} ps at {pin}, \
                 over the limit of {limit_ps} ps"
            ),
            Self::RoutingShort { component } => write!(
                f,
                "buffer {component} would touch existing metal of another net"
            ),
            Self::NetShort { net, other_net } => {
                write!(f, "the clock edit would short nets {net} and {other_net}")
            }
            Self::NetOpen { net } => {
                write!(
                    f,
                    "the clock edit would break a metal connection on net {net}"
                )
            }
            Self::RoutingUnverified { net, reason } => {
                write!(f, "cannot check placement against net {net}: {reason}")
            }
            Self::SkewExceeded {
                skew_fs,
                latency_fs,
            } => {
                write!(
                    f,
                    "skew {skew_fs} fs exceeds the bound at latency {latency_fs} fs"
                )
            }
            Self::Tree(error) => error.fmt(f),
            Self::Library(error) => error.fmt(f),
            Self::Legalize(error) => error.fmt(f),
            Self::Verify(found) => write!(
                f,
                "the legalized design has {} placement violation(s), {} listed",
                found.violation_count,
                found.violations.len()
            ),
        }
    }
}

impl std::error::Error for BufferError {}

impl From<CtsError> for BufferError {
    fn from(error: CtsError) -> Self {
        Self::Tree(error)
    }
}

impl From<LegalizeError> for BufferError {
    fn from(error: LegalizeError) -> Self {
        Self::Legalize(error)
    }
}

/// A buffer cell as the pass may use it.
#[derive(Debug, Clone)]
struct Cell<'a> {
    /// The index into [`Request::buffers`].
    index: usize,
    cell: &'a str,
    input: &'a str,
    output: &'a str,
    capacitance: f64,
    resistance: f64,
    delay: f64,
    limit: f64,
    slew: Option<SlewDriver>,
    /// Twice the centre of the input pin, the cell at the origin oriented
    /// `N`, in DEF database units.
    input_offset: (i128, i128),
    /// The supply pins a new instance names on a net, as `(pin, net)`.
    supplies: Vec<(String, String)>,
}

/// The buffer cells of a request, validated against the design and its
/// library.
#[derive(Debug, Clone)]
struct Cells<'a> {
    /// In request order.
    all: Vec<Cell<'a>>,
    /// Indices into `all` by ascending limit, then request order, so the
    /// weakest cell that holds a load is found first. Under a transition
    /// limit, only the cells with a transition model.
    by_limit: Vec<usize>,
}

impl<'a> Cells<'a> {
    fn build(
        design: &Design,
        technology: &'a Technology,
        request: &'a Request,
        scale: DbuScale,
    ) -> Result<Self, BufferError> {
        let macros = technology.macro_index();
        let scale = Scale::new(scale, technology.scale);
        let mut widest_run = HashMap::new();
        for run in legalize::site_intervals(design, technology)? {
            let site = design.rows[run.row].site.as_str();
            let width = i128::from(run.sites) * i128::from(run.site_width);
            let widest = widest_run.entry(site).or_insert(0);
            *widest = width.max(*widest);
        }
        let mut all = Vec::with_capacity(request.buffers.len());
        let mut by_limit = Vec::new();
        let mut fitting = Vec::new();
        let mut models = HashMap::new();
        for (index, candidate) in request.buffers.iter().enumerate() {
            let cell = candidate.cell.as_str();
            for (field, value, above_zero) in [
                (
                    "input_capacitance_ff",
                    candidate.input_capacitance_ff,
                    false,
                ),
                (
                    "drive_resistance_ohm",
                    candidate.drive_resistance_ohm,
                    false,
                ),
                ("intrinsic_delay_fs", candidate.intrinsic_delay_fs, false),
                ("max_load_ff", candidate.max_load_ff, true),
            ] {
                let holds = value.is_finite()
                    && if above_zero {
                        value > 0.0
                    } else {
                        value >= 0.0
                    };
                if !holds {
                    return Err(BufferError::InvalidBuffer {
                        cell: cell.to_owned(),
                        field,
                    });
                }
            }
            if let Some(field) = candidate.slew.and_then(invalid_slew) {
                return Err(BufferError::InvalidBuffer {
                    cell: cell.to_owned(),
                    field,
                });
            }
            let macro_ = match macros.get(cell) {
                Some(Some(macro_)) => macro_,
                _ => {
                    return Err(BufferError::UnknownCell {
                        cell: cell.to_owned(),
                    })
                }
            };
            if models
                .insert(cell, candidate)
                .is_some_and(|model| model != candidate)
            {
                return Err(BufferError::ConflictingBufferModel {
                    cell: cell.to_owned(),
                });
            }
            for name in [&candidate.input, &candidate.output] {
                if !macro_.pins.iter().any(|declared| declared.name == *name) {
                    return Err(BufferError::UnknownPin {
                        cell: cell.to_owned(),
                        pin: name.clone(),
                    });
                }
            }
            if buffer_pins(macro_) != Some((&candidate.input, &candidate.output)) {
                return Err(BufferError::NotABuffer {
                    cell: cell.to_owned(),
                });
            }
            let supplies =
                supply_connections(design, &macros, macro_, &request.net).map_err(|pin| {
                    BufferError::UnconnectedSupply {
                        cell: cell.to_owned(),
                        pin,
                    }
                })?;
            let geometry = scale.macro_geometry(macro_).map_err(|diagnostic| {
                BufferError::Library(MetricsError::single(
                    diagnostic.code,
                    diagnostic.subject,
                    diagnostic.message,
                ))
            })?;
            let offset = |name: &String| {
                geometry
                    .pin_center(
                        name,
                        Position {
                            location: (0, 0),
                            orientation: Orientation::N,
                        },
                    )
                    .map_err(|_| BufferError::UnknownPin {
                        cell: cell.to_owned(),
                        pin: name.clone(),
                    })
            };
            let input_offset = offset(&candidate.input)?;
            offset(&candidate.output)?;
            if request.max_transition_ps.is_none() || candidate.slew.is_some() {
                by_limit.push(index);
                if macro_
                    .site
                    .as_deref()
                    .and_then(|site| widest_run.get(site))
                    .is_some_and(|&width| geometry.size.0 <= width)
                {
                    fitting.push(index);
                }
            }
            all.push(Cell {
                index,
                cell,
                input: candidate.input.as_str(),
                output: candidate.output.as_str(),
                capacitance: candidate.input_capacitance_ff,
                resistance: candidate.drive_resistance_ohm,
                delay: candidate.intrinsic_delay_fs,
                limit: candidate.max_load_ff,
                slew: candidate.slew,
                input_offset,
                supplies,
            });
        }
        // With no fitting candidate, keep the original electrical limits.
        // A direct tree can still succeed, and the legalizer reports the
        // placement failure if the tree actually requires a buffer.
        if !fitting.is_empty() {
            by_limit = fitting;
        }
        if by_limit.is_empty() {
            return Err(BufferError::TransitionModelMissing);
        }
        by_limit.sort_by(|&a, &b| {
            all[a]
                .limit
                .total_cmp(&all[b].limit)
                .then(all[a].index.cmp(&all[b].index))
        });
        Ok(Self { all, by_limit })
    }

    fn get(&self, index: usize) -> &Cell<'a> {
        &self.all[index]
    }

    /// The smallest limit among the cells.
    fn threshold(&self) -> f64 {
        self.all[self.by_limit[0]].limit
    }

    /// Whether the cell `index` keeps a pin `reach` fs behind it within the
    /// transition bound, its stage loaded with `load`.
    fn meets(&self, index: usize, load: f64, reach: f64, bound: Option<&Bound>) -> bool {
        bound.is_none_or(|bound| {
            self.all[index]
                .slew
                .is_some_and(|model| bound.holds(model, load, reach))
        })
    }

    /// The cell with the smallest limit that holds `load` with `headroom` to
    /// spare and keeps the slowest pin, `reach` fs behind it, within the
    /// transition bound: its index into the request, or `None`.
    fn holding(
        &self,
        load: f64,
        reach: f64,
        headroom: f64,
        bound: Option<&Bound>,
    ) -> Option<usize> {
        self.by_limit.iter().copied().find(|&index| {
            self.all[index].limit >= load + headroom && self.meets(index, load, reach, bound)
        })
    }

    /// Whether a stage must be buffered before it grows: it is over the
    /// smallest limit, or the weakest cell that meets the transition bound at
    /// all would not keep it.
    fn needs_buffer(&self, load: f64, reach: f64, headroom: f64, bound: Option<&Bound>) -> bool {
        load + headroom > self.threshold()
            || self
                .by_limit
                .iter()
                .copied()
                .find(|&index| self.meets(index, 0.0, 0.0, bound))
                .is_some_and(|index| !self.meets(index, load, reach, bound))
    }
}

/// The first field of a transition model that is out of its range.
fn invalid_slew(model: SlewDriver) -> Option<&'static str> {
    let bad = |value: f64| !value.is_finite() || value.is_sign_negative();
    if bad(model.intrinsic_slew_ps) {
        Some("intrinsic_slew_ps")
    } else if bad(model.slew_ps_per_ff) {
        Some("slew_ps_per_ff")
    } else {
        None
    }
}

/// Whether the source keeps the stage it drives into `top` within the bound:
/// `top` sits at its nearest point from the source and its slowest pin is
/// `reach` fs behind it. True without a bound or a source model.
fn source_holds(
    top: Cluster,
    reach: f64,
    origin: (f64, f64),
    wire: Wire,
    bound: Option<&Bound>,
) -> Result<bool, BufferError> {
    let Some((bound, model)) = bound.and_then(|bound| Some((bound, bound.source?))) else {
        return Ok(true);
    };
    let source = bound.source_position;
    let from = Region::point((source.0 - origin.0, source.1 - origin.1))?.centre();
    let at = top.region.nearest(from);
    let length = finite((at.0 - from.0).abs().max((at.1 - from.1).abs()))?;
    let load = finite(top.capacitance + wire.capacitance * length)?;
    let delay = finite(reach + wire_delay(wire, length, top.capacitance)?)?;
    Ok(bound.holds(model, load, delay))
}

/// The Elmore delay from the root of a merge to its slowest pin in the stage,
/// its sides `reach` behind their own roots.
fn merged_reach(
    a: (Cluster, f64),
    b: (Cluster, f64),
    (ea, eb): (f64, f64),
    wire: Wire,
) -> Result<f64, BufferError> {
    finite(
        (a.1 + wire_delay(wire, ea, a.0.capacitance)?)
            .max(b.1 + wire_delay(wire, eb, b.0.capacitance)?),
    )
}

/// The supply connections a new instance of `macro_` needs, as `(pin, net)`,
/// by the module's supply pin policy, or the first pin for which no one net
/// is determined.
fn supply_connections(
    design: &Design,
    macros: &HashMap<&str, Option<&Macro>>,
    macro_: &Macro,
    clock: &str,
) -> Result<Vec<(String, String)>, String> {
    let models: HashMap<&str, &str> = design
        .components
        .iter()
        .map(|component| (component.name.as_str(), component.model.as_str()))
        .collect();
    let uses = effective_net_uses(&design.nets, &design.special_nets, &design.net_order);
    let is_supply = |model: &str, pin: &str, kind: PinUse| {
        macros.get(model).copied().flatten().is_some_and(|macro_| {
            macro_
                .pins
                .iter()
                .any(|declared| declared.name == pin && declared.purpose == kind)
        })
    };
    let mut found = Vec::new();
    for declared in &macro_.pins {
        let kind = declared.purpose;
        let purpose = match kind {
            PinUse::Power => Use::Power,
            PinUse::Ground => Use::Ground,
            _ => continue,
        };
        // Whether the design has a supply of this kind, the nets whose
        // wildcard reaches the pin, and the nets of its use that name a pin
        // of this name.
        let mut present = design.physical_nets().iter().any(|net| {
            uses.get(net.name) == Some(&purpose)
                && (net
                    .records
                    .iter()
                    .any(|(record, _)| !record.routes.is_empty())
                    || net.connections().any(|pin| matches!(pin, PinName::Top(_))))
        });
        let mut naming = BTreeSet::new();
        let mut wildcards = BTreeSet::new();
        for net in design.nets.iter().chain(&design.special_nets) {
            for connection in &net.connections {
                let Connection::Component { component, pin } = connection else {
                    continue;
                };
                // A wildcard on the clock net is refused when it is resolved.
                if net.name != clock && connection.wildcard_pin() == Some(declared.name.as_str()) {
                    wildcards.insert(net.name.as_str());
                }
                present = present
                    || if component == crate::def::EVERY_COMPONENT {
                        models.values().any(|model| is_supply(model, pin, kind))
                    } else {
                        models
                            .get(component.as_str())
                            .is_some_and(|model| is_supply(model, pin, kind))
                    };
                if *pin == declared.name && uses.get(net.name.as_str()) == Some(&purpose) {
                    naming.insert(net.name.as_str());
                }
            }
        }
        // Every owner counts, with or without a `USE`. A lone wildcard of no
        // `USE` is taken at its word unless a supply competes with it: one
        // that names the pin, or any when it reaches no pin of the design.
        let mut owners = wildcards.iter();
        let served = match (owners.next(), owners.next()) {
            (None, _) => !present,
            (Some(&owner), None) => match uses.get(owner) {
                Some(&use_) => use_ == purpose,
                None => {
                    naming.is_empty()
                        && (!uses.values().any(|&use_| use_ == purpose)
                            || design
                                .wildcard_components(&declared.name, |component, pin| {
                                    is_supply(&component.model, pin, kind)
                                })
                                .is_some_and(|reached| !reached.is_empty()))
                }
            },
            _ => false,
        };
        if served {
            continue;
        }
        if naming.is_empty() {
            naming = uses
                .iter()
                .filter(|(_, use_)| **use_ == purpose)
                .map(|(&net, _)| net)
                .collect();
        }
        match (naming.pop_first(), naming.is_empty()) {
            (Some(net), true) => found.push((declared.name.clone(), net.to_owned())),
            _ => return Err(declared.name.clone()),
        }
    }
    Ok(found)
}

/// One connection of the clock net, placed.
#[derive(Debug, Clone, PartialEq)]
struct Terminal {
    connection: Connection,
    spelling: String,
    /// The representative point of the pin, in DBU.
    position: (f64, f64),
    /// The pin capacitance of a sink, in fF; zero for the driver.
    capacitance: f64,
}

/// The resolved clock net.
struct Resolved {
    name: String,
    purpose: Option<Use>,
    non_default_rule: Option<String>,
    driver: Terminal,
    driver_index: usize,
    /// The sinks, in the order of the net's connections.
    sinks: Vec<Terminal>,
}

/// The placed pins of a design with the directions of LEF.
struct Pins<'a> {
    design: &'a Design,
    library: Library<'a>,
    macros: HashMap<&'a str, Option<&'a Macro>>,
    components: HashMap<&'a str, usize>,
    ports: HashMap<&'a str, usize>,
    pin_capacitance: HashMap<&'a str, HashMap<&'a str, f64>>,
    port_capacitance: HashMap<&'a str, f64>,
}

impl<'a> Pins<'a> {
    fn new(
        design: &'a Design,
        technology: &'a Technology,
        request: &'a Request,
        library: Library<'a>,
    ) -> Self {
        let mut components = HashMap::with_capacity(design.components.len());
        for (index, component) in design.components.iter().enumerate() {
            components.entry(component.name.as_str()).or_insert(index);
        }
        let mut ports = HashMap::with_capacity(design.pins.len());
        for (index, pin) in design.pins.iter().enumerate() {
            ports.entry(pin.name.as_str()).or_insert(index);
        }
        let mut pin_capacitance: HashMap<&str, HashMap<&str, f64>> = HashMap::new();
        for ((cell, pin), value) in &request.pin_capacitance_ff {
            pin_capacitance
                .entry(cell.as_str())
                .or_default()
                .insert(pin.as_str(), *value);
        }
        let port_capacitance = request
            .port_capacitance_ff
            .iter()
            .map(|(name, value)| (name.as_str(), *value))
            .collect();
        Self {
            design,
            library,
            macros: technology.macro_index(),
            components,
            ports,
            pin_capacitance,
            port_capacitance,
        }
    }

    /// How the report spells a connection: `instance/pin`, or the name of
    /// a top-level pin.
    fn spelling(connection: &Connection) -> String {
        match connection {
            Connection::Component { component, pin } => format!("{component}/{pin}"),
            Connection::Pin(name) => name.clone(),
        }
    }

    /// The placed pin of a connection: its representative point in DBU and
    /// whether it drives the net by LEF direction, `None` where LEF gives
    /// no one-way direction. `None` altogether when the connection names no
    /// placed pin with a shape.
    fn terminal(&self, connection: &Connection) -> Option<((f64, f64), Option<bool>)> {
        match connection {
            Connection::Component { component, pin } => {
                let index = *self.components.get(component.as_str())?;
                let component = &self.design.components[index];
                let macro_ = self
                    .macros
                    .get(component.model.as_str())
                    .copied()
                    .flatten()?;
                let declared = macro_.pins.iter().find(|declared| declared.name == *pin)?;
                let drives = match (declared.purpose, declared.direction) {
                    (PinUse::Power | PinUse::Ground, _) => None,
                    (_, PinDirection::Input) => Some(false),
                    (_, PinDirection::Output) => Some(true),
                    (
                        _,
                        PinDirection::OutputTristate | PinDirection::Inout | PinDirection::Feedthru,
                    ) => None,
                };
                Some((self.component_pin(component, pin)?, drives))
            }
            Connection::Pin(name) => {
                let index = *self.ports.get(name.as_str())?;
                let [x0, y0, x1, y1] = pin_bounds(&self.design.pins[index]).ok()?;
                let drives = match self.design.pins[index].direction {
                    Some(crate::def::PinDirection::Input) => Some(true),
                    Some(crate::def::PinDirection::Output) => Some(false),
                    _ => None,
                };
                Some((((x0 + x1) as f64 / 2.0, (y0 + y1) as f64 / 2.0), drives))
            }
        }
    }

    /// The representative point of the placed pin `pin` of `component`, in
    /// DBU.
    fn component_pin(&self, component: &Component, pin: &str) -> Option<(f64, f64)> {
        let index = *self.components.get(component.name.as_str())?;
        let position = self.design.components[index].placement.position()?;
        let geometry = self.library.macros.get(component.model.as_str())?;
        let (x, y) = geometry.pin_center(pin, position).ok()?;
        Some((x as f64 / 2.0, y as f64 / 2.0))
    }

    /// The representative point of the placed pin `pin` of the component
    /// named `component`, in DBU.
    fn named_pin(&self, component: &str, pin: &str) -> Option<(f64, f64)> {
        let index = *self.components.get(component)?;
        self.component_pin(&self.design.components[index], pin)
    }

    /// The capacitance declared for a load, in fF.
    fn capacitance(&self, connection: &Connection) -> Option<f64> {
        match connection {
            Connection::Component { component, pin } => {
                let index = *self.components.get(component.as_str())?;
                let model = self.design.components[index].model.as_str();
                self.pin_capacitance.get(model)?.get(pin.as_str()).copied()
            }
            Connection::Pin(name) => self.port_capacitance.get(name.as_str()).copied(),
        }
    }
}

/// Finds the net of the request and resolves its driver and sinks.
fn resolve(
    physical_nets: &[PhysicalNet<'_>],
    pins: &Pins<'_>,
    request: &Request,
) -> Result<Resolved, BufferError> {
    let named = |error: fn(String) -> BufferError| error(request.net.clone());
    let net = physical_nets
        .iter()
        .find(|net| net.name == request.net)
        .ok_or_else(|| named(|net| BufferError::UnknownNet { net }))?;
    if net
        .records
        .iter()
        .any(|(_, kind)| *kind == NetKind::Special)
    {
        return Err(named(|net| BufferError::SpecialNet { net }));
    }
    if net
        .records
        .iter()
        .any(|(record, _)| !record.routes.is_empty())
    {
        return Err(named(|net| BufferError::RoutedNet { net }));
    }
    if net
        .records
        .iter()
        .any(|(record, _)| record.names_every_component())
    {
        return Err(named(|net| BufferError::WildcardConnection { net }));
    }
    let identity: HashSet<_> = net.connections().collect();
    for other in physical_nets.iter().filter(|other| other.name != net.name) {
        if let Some(shared) = other.connections().find(|pin| identity.contains(pin)) {
            return Err(BufferError::SharedTerminal {
                pin: Pins::spelling(&connection(shared)),
                net: other.name.to_owned(),
            });
        }
    }
    let mut driver = None;
    let mut sinks = Vec::new();
    for (index, endpoint) in net.connections().enumerate() {
        let connection = connection(endpoint);
        let spelling = Pins::spelling(&connection);
        let Some((position, drives)) = pins.terminal(&connection) else {
            return Err(BufferError::UnknownConnection { pin: spelling });
        };
        let Some(drives) = drives else {
            return Err(BufferError::UndirectedPin { pin: spelling });
        };
        if drives {
            if driver.is_some() {
                return Err(named(|net| BufferError::TwoDrivers { net }));
            }
            driver = Some((
                index,
                Terminal {
                    connection,
                    spelling,
                    position,
                    capacitance: 0.0,
                },
            ));
        } else {
            let capacitance = pins.capacitance(&connection).ok_or_else(|| {
                BufferError::UndeclaredCapacitance {
                    pin: spelling.clone(),
                }
            })?;
            sinks.push(Terminal {
                connection,
                spelling,
                position,
                capacitance,
            });
        }
    }
    let (driver_index, driver) =
        driver.ok_or_else(|| named(|net| BufferError::NoDriver { net }))?;
    if sinks.is_empty() {
        return Err(named(|net| BufferError::NoSinks { net }));
    }
    Ok(Resolved {
        name: net.name.to_owned(),
        purpose: net
            .records
            .iter()
            .rev()
            .find_map(|(record, _)| record.purpose),
        non_default_rule: net
            .records
            .iter()
            .rev()
            .find_map(|(record, _)| record.non_default_rule.clone()),
        driver,
        driver_index,
        sinks,
    })
}

fn connection(pin: PinName<'_>) -> Connection {
    match pin {
        PinName::Top(name) => Connection::Pin(name.to_owned()),
        PinName::Component(component, pin) => Connection::Component {
            component: component.to_owned(),
            pin: pin.to_owned(),
        },
    }
}

/// The sinks of a resolved net as the kernel takes them.
fn kernel_sinks(sinks: &[Terminal]) -> Vec<Sink> {
    sinks
        .iter()
        .map(|sink| Sink {
            position: sink.position,
            capacitance: sink.capacitance,
        })
        .collect()
}

fn finite(value: f64) -> Result<f64, BufferError> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(BufferError::Tree(CtsError::Overflow))
    }
}

/// Elmore's delay of an edge of electrical length `length` that drives
/// `load`: `r * l * (c * l / 2 + load)`, and zero without resistance
/// whatever the rest is.
fn wire_delay(wire: Wire, length: f64, load: f64) -> Result<f64, BufferError> {
    finite(if wire.resistance == 0.0 {
        0.0
    } else {
        wire.resistance * (length * (wire.capacitance * length / 2.0 + load))
    })
}

/// The Manhattan distance between two points.
fn distance(a: (f64, f64), b: (f64, f64)) -> f64 {
    (a.0 - b.0).abs() + (a.1 - b.1).abs()
}

/// The edge lengths from a merge to the subtrees `a` and `b`. Without
/// `from`, the merge point slides along the merging segment as the kernel
/// balances the two sides. With `from`, the output of the merge is pinned
/// there: both edges keep their Manhattan distance and the faster side takes
/// detour wire.
fn edges(
    a: Cluster,
    b: Cluster,
    from: Option<Region>,
    wire: Wire,
    merge: usize,
) -> Result<(f64, f64), BufferError> {
    let Some(from) = from else {
        return balance(a, b, wire, merge).map_err(BufferError::Tree);
    };
    let (da, db) = (
        finite(from.distance(a.region))?,
        finite(from.distance(b.region))?,
    );
    if wire.resistance == 0.0 {
        return Ok((da, db));
    }
    let (ta, tb) = (
        wire_delay(wire, da, a.capacitance)?,
        wire_delay(wire, db, b.capacitance)?,
    );
    let lengthen = |delay: f64, load: f64, least: f64| -> Result<f64, BufferError> {
        let length = lengthened(delay, wire.resistance, wire.capacitance, load)
            .ok_or(BufferError::Tree(CtsError::Unbalanceable { merge }))?;
        Ok(finite(length)?.max(least))
    };
    let first = finite(a.delay + ta)?;
    let second = finite(b.delay + tb)?;
    if first == second {
        Ok((da, db))
    } else if first < second {
        Ok((lengthen(second - a.delay, a.capacitance, da)?, db))
    } else {
        Ok((da, lengthen(first - b.delay, b.capacitance, db)?))
    }
}

/// The cluster of a merge of `a` and `b` over the edges `ea` and `eb`,
/// rooted at `region`, with the buffer `cell` at its root or without one.
fn merged(
    a: Cluster,
    b: Cluster,
    (ea, eb): (f64, f64),
    region: Region,
    wire: Wire,
    cell: Option<&Cell<'_>>,
) -> Result<Cluster, BufferError> {
    let c = wire.capacitance;
    let load = finite(a.capacitance + c * ea + b.capacitance + c * eb)?;
    let delay = finite(
        (a.delay + wire_delay(wire, ea, a.capacitance)?)
            .max(b.delay + wire_delay(wire, eb, b.capacitance)?),
    )?;
    Ok(match cell {
        Some(cell) => Cluster {
            region,
            capacitance: cell.capacitance,
            delay: finite(delay + cell.delay + cell.resistance * load)?,
        },
        None => Cluster {
            region,
            capacitance: load,
            delay,
        },
    })
}

/// Which clusters take a buffer at their root: the sinks first, then the
/// merges in the order of `merges`, each the index of its cell into the
/// request, by the bottom-up rule of the module documentation.
fn assign(
    sinks: &[Sink],
    spellings: &[String],
    merges: &[(usize, usize)],
    wire: Wire,
    cells: &Cells<'_>,
    headroom: f64,
    bound: Option<&Bound>,
) -> Result<Vec<Option<usize>>, BufferError> {
    let count = sinks.len();
    let origin = sinks[0].position;
    let mut clusters: Vec<Cluster> = sinks
        .iter()
        .map(|sink| {
            Ok(Cluster {
                region: Region::point((sink.position.0 - origin.0, sink.position.1 - origin.1))?,
                capacitance: sink.capacitance,
                delay: 0.0,
            })
        })
        .collect::<Result<_, BufferError>>()?;
    let mut assignment = vec![None; count + merges.len()];
    // The Elmore delay from each cluster to the slowest pin of its stage.
    let mut reach = vec![0.0; count];
    // Whether only the transition keeps a load from every cell.
    let transition = |load: f64| {
        bound
            .filter(|_| cells.holding(load, 0.0, headroom, None).is_some())
            .map(|bound| BufferError::TransitionUnreachable {
                limit_ps: bound.limit_ps,
            })
    };
    for (merge, &(a, b)) in merges.iter().enumerate() {
        let (ea, eb, slowest) = loop {
            let (ea, eb) = edges(clusters[a], clusters[b], None, wire, merge)?;
            let load = finite(
                clusters[a].capacitance
                    + wire.capacitance * ea
                    + clusters[b].capacitance
                    + wire.capacitance * eb,
            )?;
            let slowest = merged_reach(
                (clusters[a], reach[a]),
                (clusters[b], reach[b]),
                (ea, eb),
                wire,
            )?;
            let mut needed = cells.needs_buffer(load, slowest, headroom, bound);
            if needed
                && merge + 1 == merges.len()
                && load + headroom <= cells.threshold()
                && bound.is_some_and(|bound| bound.source.is_some())
            {
                let region = clusters[a].region.merge(ea, clusters[b].region, eb)?;
                let top = merged(clusters[a], clusters[b], (ea, eb), region, wire, None)?;
                // The source can still try a lighter buffered stage if
                // evaluating this load overflows.
                needed = !source_holds(top, slowest, origin, wire, bound).unwrap_or(false);
            }
            match cells.holding(load, slowest, headroom, bound) {
                Some(cell) if needed => {
                    assignment[count + merge] = Some(cell);
                    break (ea, eb, slowest);
                }
                _ if !needed => break (ea, eb, slowest),
                _ => {
                    // No cell drives the merge: the heavier side without a
                    // buffer takes one at its own root, and the merge is
                    // balanced again.
                    let side = [b, a]
                        .into_iter()
                        .filter(|&side| assignment[side].is_none())
                        .max_by(|&x, &y| {
                            clusters[x].capacitance.total_cmp(&clusters[y].capacitance)
                        });
                    let Some(side) = side else {
                        return Err(transition(load).unwrap_or(BufferError::LoadExceeded { merge }));
                    };
                    let load = clusters[side].capacitance;
                    let holder = cells.holding(load, reach[side], headroom, bound);
                    let cell = holder.ok_or_else(|| {
                        if let Some(error) = transition(load) {
                            error
                        } else if side < count {
                            BufferError::SinkTooHeavy {
                                pin: spellings[side].clone(),
                            }
                        } else {
                            BufferError::LoadExceeded {
                                merge: side - count,
                            }
                        }
                    })?;
                    let cell = cells.get(cell);
                    assignment[side] = Some(cell.index);
                    clusters[side].capacitance = cell.capacitance;
                    clusters[side].delay =
                        finite(clusters[side].delay + cell.delay + cell.resistance * load)?;
                    reach[side] = 0.0;
                }
            }
        };
        let region = clusters[a].region.merge(ea, clusters[b].region, eb)?;
        clusters.push(merged(
            clusters[a],
            clusters[b],
            (ea, eb),
            region,
            wire,
            assignment[count + merge].map(|cell| cells.get(cell)),
        )?);
        reach.push(match assignment[count + merge] {
            Some(_) => 0.0,
            None => slowest,
        });
    }
    // The source's own wire: a buffer at the root takes it off the tree.
    let top = clusters.len() - 1;
    if !source_holds(clusters[top], reach[top], origin, wire, bound)? {
        let unreachable = BufferError::TransitionUnreachable {
            limit_ps: bound.expect("only a bound fails").limit_ps,
        };
        if assignment[top].is_some() {
            return Err(unreachable);
        }
        let load = clusters[top].capacitance;
        let Some(cell) = cells.holding(load, reach[top], headroom, bound) else {
            return Err(unreachable);
        };
        assignment[top] = Some(cell);
        clusters[top].capacitance = cells.get(cell).capacitance;
        if !source_holds(clusters[top], 0.0, origin, wire, bound)? {
            return Err(unreachable);
        }
    }
    Ok(assignment)
}

/// Where the buffers are pinned, by cluster: the input and the output pin
/// of each buffered cluster in its final placement.
struct Pinned {
    input: Vec<(f64, f64)>,
    output: Vec<(f64, f64)>,
}

/// Where buffers go on which tree.
struct Plan {
    /// The merges of the tree, as [`topology`] returns them.
    merges: Vec<(usize, usize)>,
    /// For each cluster, the cell of the buffer at its root, if any.
    assignment: Vec<Option<usize>>,
    /// The buffered clusters of each level of a level-by-level plan, in
    /// ascending order: the buffers of a level are equalized in delay. Empty
    /// for the plan of [`assign`].
    levels: Vec<Vec<usize>>,
}

/// Tries the unbuffered tree before the greedy pass splits any subtrees for
/// slew. The source drives the entire tree when it meets the transition limit
/// and the tree below the source wire fits the usual capacitance threshold.
fn source_plan(
    sinks: &[Sink],
    merges: &[(usize, usize)],
    wire: Wire,
    cells: &Cells<'_>,
    headroom: f64,
    bound: &Bound,
) -> Option<(Plan, Tree)> {
    let model = bound.source?;
    let plan = Plan {
        merges: merges.to_vec(),
        assignment: vec![None; sinks.len() + merges.len()],
        levels: Vec::new(),
    };
    // The ordinary planners can still try buffered trees if the direct
    // embedding cannot be built.
    let tree = embed(sinks, &plan, bound.source_position, wire, cells, None).ok()?;
    // The root cluster's capacitance excludes the wire from the source.
    if tree.seen[1] + headroom <= cells.threshold()
        && bound.holds(model, tree.load[0], tree.latency)
    {
        Some((plan, tree))
    } else {
        None
    }
}

/// A buffered cluster before its buffer: the delay from the merging point to
/// every sink below it, and the load there.
#[derive(Debug, Clone, Copy)]
struct Unpadded {
    below: f64,
    load: f64,
    /// The Elmore delay to the slowest pin of the stage.
    reach: f64,
}

/// The delay through the buffer `cell` and `pad` DBU of load wire on its
/// output to every sink below `stage`.
fn driven_delay(
    stage: Unpadded,
    cell: &Cell<'_>,
    wire: Wire,
    pad: f64,
) -> Result<f64, BufferError> {
    finite(
        stage.below
            + cell.delay
            + cell.resistance * (stage.load + wire.capacitance * pad)
            + wire_delay(wire, pad, stage.load)?,
    )
}

/// The load wire on the output of `cell` that slows `stage` to `target`:
/// the `p` with `r * p * (c * p / 2 + load) + R * c * p` equal to the gap.
fn pad_to(
    stage: Unpadded,
    cell: &Cell<'_>,
    wire: Wire,
    target: f64,
    merge: usize,
) -> Result<f64, BufferError> {
    let gap = target - driven_delay(stage, cell, wire, 0.0)?;
    if wire.resistance == 0.0 || gap <= 0.0 {
        return Ok(0.0);
    }
    let load = stage.load + cell.resistance * wire.capacitance / wire.resistance;
    let pad = lengthened(gap, wire.resistance, wire.capacitance, load)
        .ok_or(BufferError::Tree(CtsError::Unbalanceable { merge }))?;
    finite(pad)
}

/// The longest representable load wire up to `longest` DBU that keeps an
/// already compliant stage within the transition bound.
fn bounded_pad(stage: Unpadded, cell: &Cell<'_>, wire: Wire, bound: &Bound, longest: f64) -> f64 {
    let model = cell.slew.expect("the bounded cell has a slew model");
    // The bits of nonnegative floats increase in numerical order. Bisect
    // those bits to narrow the exponent as well as the significand, even
    // when the capacitance limit gives a very loose upper bound.
    let mut low = 0;
    let mut high = longest.min(f64::MAX).to_bits();
    while low < high {
        let middle = low + (high - low).div_ceil(2);
        let pad = f64::from_bits(middle);
        // An overflowing trial is too long. A shorter pad can still hold.
        if wire_delay(wire, pad, stage.load).is_ok_and(|delay| {
            bound.holds(
                model,
                stage.load + wire.capacitance * pad,
                stage.reach + delay,
            )
        }) {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    f64::from_bits(low)
}

/// The merges at `depth` below the root of a tree over `count` leaves, or
/// `None` when one of them would be a leaf.
fn subtrees(count: usize, merges: &[(usize, usize)], depth: usize) -> Option<Vec<usize>> {
    let mut tops = vec![count + merges.len() - 1];
    for _ in 0..depth {
        tops = tops
            .iter()
            .flat_map(|&top| {
                let (a, b) = merges[top - count];
                [a, b]
            })
            .collect();
        if tops.iter().any(|&top| top < count) {
            return None;
        }
    }
    Some(tops)
}

/// The merges of the subtree `top`, children first.
fn below(count: usize, merges: &[(usize, usize)], top: usize, found: &mut Vec<usize>) {
    if top >= count {
        let (a, b) = merges[top - count];
        below(count, merges, a, found);
        below(count, merges, b, found);
        found.push(top - count);
    }
}

/// The zero-skew subtrees `tops` of the tree `local` over `nodes`, their
/// merges appended to `merges` in the numbering of the `count` sinks: the
/// root cluster of each, with its id.
fn build_groups(
    count: usize,
    nodes: &[(usize, Cluster, f64)],
    local: &[(usize, usize)],
    tops: &[usize],
    merges: &mut Vec<(usize, usize)>,
    wire: Wire,
) -> Result<Vec<(usize, Cluster, f64)>, BufferError> {
    let mut made: Vec<Option<(usize, Cluster, f64)>> = nodes.iter().copied().map(Some).collect();
    made.resize(nodes.len() + local.len(), None);
    let mut roots = Vec::with_capacity(tops.len());
    for &top in tops {
        let mut order = Vec::new();
        below(nodes.len(), local, top, &mut order);
        for k in order {
            let (a, b) = local[k];
            let (ida, a, reach_a) = made[a].expect("children come first");
            let (idb, b, reach_b) = made[b].expect("children come first");
            let lengths = edges(a, b, None, wire, merges.len())?;
            let region = a.region.merge(lengths.0, b.region, lengths.1)?;
            let cluster = merged(a, b, lengths, region, wire, None)?;
            let reach = merged_reach((a, reach_a), (b, reach_b), lengths, wire)?;
            made[nodes.len() + k] = Some((count + merges.len(), cluster, reach));
            merges.push((ida, idb));
        }
        roots.push(made[top].expect("a root is made"));
    }
    Ok(roots)
}

/// The delays achievable with a cell that can drive the unpadded stage
/// while reserving `headroom` for legalization.
fn delay_range(
    stage: Unpadded,
    cell: &Cell<'_>,
    wire: Wire,
    headroom: f64,
    bound: Option<&Bound>,
) -> Result<RangeInclusive<f64>, BufferError> {
    if wire.resistance == 0.0 {
        // The zero-resistance policy keeps the skew, so every cell can
        // satisfy the same placeholder target without padding.
        return Ok(0.0..=0.0);
    }
    let earliest = driven_delay(stage, cell, wire, 0.0)?;
    let latest = if wire.capacitance > 0.0 {
        let extra_load = (cell.limit - headroom - stage.load).max(0.0);
        let mut pad = extra_load / wire.capacitance;
        if let Some(bound) = bound {
            pad = bounded_pad(stage, cell, wire, bound, pad);
        }
        // An overflowing upper bound does not rule out a finite target.
        // The concrete pad and its delay are checked when selected.
        driven_delay(stage, cell, wire, pad).unwrap_or(f64::INFINITY)
    } else if stage.load > 0.0 {
        // A resistive wire with no capacitance can be added without limit,
        // but for the transition.
        match bound {
            Some(bound) => {
                let pad = bounded_pad(stage, cell, wire, bound, f64::INFINITY);
                driven_delay(stage, cell, wire, pad).unwrap_or(f64::INFINITY)
            }
            None => f64::INFINITY,
        }
    } else {
        earliest
    };
    Ok(earliest..=latest)
}

/// The first delay covered by at least one cell's range in every group.
fn common_delay(groups: &[Vec<(usize, RangeInclusive<f64>)>]) -> Option<f64> {
    let mut events = Vec::new();
    for (group, ranges) in groups.iter().enumerate() {
        for (_, range) in ranges {
            events.push((*range.start(), false, group));
            events.push((*range.end(), true, group));
        }
    }
    // Process starts before ends at the same delay: a stage may
    // reach a shared endpoint exactly at its load limit.
    events.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let mut active = vec![0; groups.len()];
    let mut covered = 0;
    for (delay, is_end, group) in events {
        if is_end {
            active[group] -= 1;
            if active[group] == 0 {
                covered -= 1;
            }
        } else {
            if active[group] == 0 {
                covered += 1;
                if covered == groups.len() {
                    return Some(delay);
                }
            }
            active[group] += 1;
        }
    }
    None
}

/// The cell of each group of a level and the group as its parent level sees
/// it, all with one delay to their sinks; `None` when no cells give the
/// groups a common delay within their limits.
fn choose(
    groups: &[(usize, Cluster, f64)],
    wire: Wire,
    cells: &Cells<'_>,
    headroom: f64,
    bound: Option<&Bound>,
) -> Result<Option<Vec<(usize, Cluster)>>, BufferError> {
    let stage = |cluster: Cluster, reach: f64| Unpadded {
        below: cluster.delay,
        load: cluster.capacitance,
        reach,
    };
    let mut ranges = Vec::with_capacity(groups.len());
    for &(_, cluster, reach) in groups {
        let unpadded = stage(cluster, reach);
        let mut group_ranges = Vec::new();
        for &index in &cells.by_limit {
            let cell = cells.get(index);
            if unpadded.load + headroom <= cell.limit
                && cells.meets(index, unpadded.load, unpadded.reach, bound)
            {
                let range = delay_range(unpadded, cell, wire, headroom, bound)?;
                group_ranges.push((index, range));
            }
        }
        if group_ranges.is_empty() {
            return Ok(None);
        }
        ranges.push(group_ranges);
    }
    let Some(target) = common_delay(&ranges) else {
        return Ok(None);
    };
    let mut chosen = Vec::with_capacity(groups.len());
    for (&(id, cluster, reach), group_ranges) in groups.iter().zip(ranges) {
        // Ranges are in ascending load limit, with ties in request order.
        let (index, _) = group_ranges
            .into_iter()
            .find(|(_, range)| range.contains(&target))
            .expect("every group can reach the common delay");
        let cell = cells.get(index);
        let unpadded = stage(cluster, reach);
        let pad = pad_to(unpadded, cell, wire, target, id)?;
        chosen.push((
            index,
            Cluster {
                region: cluster.region,
                capacitance: cell.capacitance,
                delay: driven_delay(unpadded, cell, wire, pad)?,
            },
        ));
    }
    Ok(Some(chosen))
}

/// A level-by-level plan, for a net [`assign`] cannot buffer. Every level
/// cuts the zero-skew tree over the previous level's buffer inputs (the
/// sinks at first) at the smallest depth whose subtrees the cells can drive
/// with one delay, and buffers the root of each. Every sink then has the same
/// number of buffers above it. `None` when no depth of a level serves.
fn assign_levels(
    sinks: &[Sink],
    wire: Wire,
    cells: &Cells<'_>,
    headroom: f64,
    bound: Option<&Bound>,
) -> Result<Option<Plan>, BufferError> {
    let count = sinks.len();
    let origin = sinks[0].position;
    let mut nodes: Vec<(usize, Cluster, f64)> = sinks
        .iter()
        .enumerate()
        .map(|(id, sink)| {
            Ok((
                id,
                Cluster {
                    region: Region::point((
                        sink.position.0 - origin.0,
                        sink.position.1 - origin.1,
                    ))?,
                    capacitance: sink.capacitance,
                    delay: 0.0,
                },
                0.0,
            ))
        })
        .collect::<Result<_, BufferError>>()?;
    let mut merges = Vec::with_capacity(count - 1);
    let mut buffered = Vec::new();
    let mut levels = Vec::new();
    while nodes.len() > 1 {
        let points: Vec<Sink> = nodes
            .iter()
            .map(|(_, cluster, _)| {
                let (u, v) = cluster.region.centre();
                Sink {
                    position: (u / 2.0 + v / 2.0, u / 2.0 - v / 2.0),
                    capacitance: cluster.capacitance,
                }
            })
            .collect();
        let local = topology(&points)?;
        // The source drives what is left when the smallest limit holds it.
        let top = [points.len() + local.len() - 1];
        let start = merges.len();
        let whole = build_groups(count, &nodes, &local, &top, &mut merges, wire)?;
        let (_, rest, reach) = whole[0];
        let root_holds = if bound.is_some_and(|bound| bound.source.is_some()) {
            rest.capacitance + headroom <= cells.threshold()
                && source_holds(rest, reach, origin, wire, bound).unwrap_or(false)
        } else {
            !cells.needs_buffer(rest.capacitance, reach, headroom, bound)
        };
        if root_holds {
            break;
        }
        let mut depth = 0;
        loop {
            merges.truncate(start);
            let Some(tops) = subtrees(points.len(), &local, depth) else {
                return Ok(None);
            };
            let groups = build_groups(count, &nodes, &local, &tops, &mut merges, wire)?;
            if let Some(chosen) = choose(&groups, wire, cells, headroom, bound)? {
                let mut level: Vec<usize> = groups.iter().map(|&(id, ..)| id).collect();
                level.sort_unstable();
                levels.push(level);
                nodes = groups
                    .iter()
                    .zip(chosen)
                    .map(|(&(id, ..), (cell, cluster))| {
                        buffered.push((id, cell));
                        (id, cluster, 0.0)
                    })
                    .collect();
                break;
            }
            depth += 1;
        }
    }
    if let [(_, last, reach)] = nodes[..] {
        // One cluster left: no further level can shorten the source's wire.
        if !source_holds(last, reach, origin, wire, bound)? {
            return Ok(None);
        }
    }
    let mut assignment = vec![None; count + merges.len()];
    for (id, cell) in buffered {
        assignment[id] = Some(cell);
    }
    Ok(Some(Plan {
        merges,
        assignment,
        levels,
    }))
}

/// Embeds the buffered tree: the clusters and their edge lengths bottom-up,
/// then the positions top-down, depth first with the first child first, and
/// the figures from the resulting nodes. Without `pinned`, every buffer sits
/// at its merging point with both pins there; with it, each buffer is at
/// `pinned` and the merge above it balances around the fixed output.
fn embed(
    sinks: &[Sink],
    plan: &Plan,
    source: (f64, f64),
    wire: Wire,
    cells: &Cells<'_>,
    pinned: Option<&Pinned>,
) -> Result<Tree, BufferError> {
    let count = sinks.len();
    let (merges, assignment) = (&plan.merges, &plan.assignment);
    let clusters_total = count + merges.len();
    let origin = sinks[0].position;
    let local = |point: (f64, f64)| (point.0 - origin.0, point.1 - origin.1);
    let c = wire.capacitance;
    let mut clusters = Vec::with_capacity(clusters_total);
    let mut lengths = vec![0.0; clusters_total];
    // The wire from a buffer beside a sink pin to the pin.
    let mut leaf = vec![0.0; count];
    for (sink, s) in sinks.iter().enumerate() {
        let region = Region::point(local(s.position))?;
        let Some(cell) = assignment[sink].map(|cell| cells.get(cell)) else {
            clusters.push(Cluster {
                region,
                capacitance: s.capacitance,
                delay: 0.0,
            });
            continue;
        };
        let cluster = match pinned {
            None => Cluster {
                region,
                capacitance: cell.capacitance,
                delay: finite(cell.delay + cell.resistance * s.capacitance)?,
            },
            Some(pinned) => {
                let output = pinned.output[sink];
                leaf[sink] = finite(distance(output, s.position))?;
                let load = finite(s.capacitance + c * leaf[sink])?;
                Cluster {
                    region: Region::point(local(pinned.input[sink]))?,
                    capacitance: cell.capacitance,
                    delay: finite(
                        wire_delay(wire, leaf[sink], s.capacitance)?
                            + cell.delay
                            + cell.resistance * load,
                    )?,
                }
            }
        };
        clusters.push(cluster);
    }
    // The load wire on each buffer's output, and the levels still to equalize.
    let mut pads = vec![0.0; clusters_total];
    let mut levels = plan.levels.iter().peekable();
    for (merge, &(a, b)) in merges.iter().enumerate() {
        let cell = assignment[count + merge].map(|cell| cells.get(cell));
        let from = match (pinned, cell) {
            (Some(pinned), Some(_)) => Some(Region::point(local(pinned.output[count + merge]))?),
            _ => None,
        };
        let (ea, eb) = edges(clusters[a], clusters[b], from, wire, merge)?;
        let region = match (pinned, cell) {
            (Some(pinned), Some(_)) => Region::point(local(pinned.input[count + merge]))?,
            _ => clusters[a].region.merge(ea, clusters[b].region, eb)?,
        };
        (lengths[a], lengths[b]) = (ea, eb);
        clusters.push(merged(
            clusters[a],
            clusters[b],
            (ea, eb),
            region,
            wire,
            // A level's buffers are applied together, once all are made.
            cell.filter(|_| plan.levels.is_empty()),
        )?);
        let Some(level) = levels.next_if(|level| level.last() == Some(&(count + merge))) else {
            continue;
        };
        let stages: Vec<(usize, Unpadded, &Cell<'_>)> = level
            .iter()
            .map(|&id| {
                let stage = Unpadded {
                    below: clusters[id].delay,
                    load: clusters[id].capacitance,
                    reach: 0.0,
                };
                let cell = assignment[id].expect("a level's cluster is buffered");
                (id, stage, cells.get(cell))
            })
            .collect();
        let mut target = 0.0f64;
        for &(_, stage, cell) in &stages {
            target = target.max(driven_delay(stage, cell, wire, 0.0)?);
        }
        for (id, stage, cell) in stages {
            pads[id] = pad_to(stage, cell, wire, target, id - count)?;
            clusters[id].capacitance = cell.capacitance;
            clusters[id].delay = driven_delay(stage, cell, wire, pads[id])?;
        }
    }

    let top = clusters_total - 1;
    let point = |at: (f64, f64)| {
        Ok::<_, BufferError>((
            finite(origin.0 + (at.0 / 2.0 + at.1 / 2.0))?,
            finite(origin.1 + (at.0 / 2.0 - at.1 / 2.0))?,
        ))
    };
    let mut nodes: Vec<Node> = Vec::with_capacity(clusters_total + 1);
    let mut clusters_of: Vec<Option<usize>> = Vec::with_capacity(clusters_total + 1);
    let from = Region::point(local(source))?.centre();
    let at = clusters[top].region.nearest(from);
    lengths[top] = finite((at.0 - from.0).abs().max((at.1 - from.1).abs()))?;
    nodes.push(Node {
        parent: None,
        kind: Kind::Source,
        input: source,
        output: source,
        edge_length: 0.0,
    });
    clusters_of.push(None);
    let mut pending = vec![(top, 0, at)];
    while let Some((id, parent, at)) = pending.pop() {
        let buffered = assignment[id].is_some();
        let pinned_here = pinned.filter(|_| buffered);
        let input = match pinned_here {
            Some(pinned) => pinned.input[id],
            None if id < count => sinks[id].position,
            None => point(at)?,
        };
        // The children of the cluster hang from its buffer, or from the
        // junction when it has none; the sink pin of a leaf buffer hangs
        // from the buffer.
        let (mut below, from) = match assignment[id].map(|cell| cells.get(cell)) {
            Some(cell) => {
                let output = pinned_here.map_or(input, |pinned| pinned.output[id]);
                nodes.push(Node {
                    parent: Some(parent),
                    kind: Kind::Buffer { cell: cell.index },
                    input,
                    output,
                    edge_length: lengths[id],
                });
                clusters_of.push(Some(id));
                // The load wire is a detour from the output to itself. Every
                // buffer of a level has its junction, of no length for the
                // slowest: the phases then number their nodes alike.
                if !plan.levels.is_empty() {
                    nodes.push(Node {
                        parent: Some(nodes.len() - 1),
                        kind: Kind::Junction,
                        input: output,
                        output,
                        edge_length: pads[id],
                    });
                    clusters_of.push(Some(id));
                }
                (nodes.len() - 1, output)
            }
            None => (parent, input),
        };
        if id < count {
            nodes.push(Node {
                parent: Some(below),
                kind: Kind::Sink { sink: id },
                input: sinks[id].position,
                output: sinks[id].position,
                edge_length: if buffered { leaf[id] } else { lengths[id] },
            });
            clusters_of.push(Some(id));
            continue;
        }
        if !buffered {
            nodes.push(Node {
                parent: Some(below),
                kind: Kind::Junction,
                input,
                output: input,
                edge_length: lengths[id],
            });
            clusters_of.push(Some(id));
            below = nodes.len() - 1;
        }
        // `Region::nearest` takes rotated coordinates.
        let to_children = Region::point(local(from))?.centre();
        let (a, b) = merges[id - count];
        for child in [b, a] {
            pending.push((child, below, clusters[child].region.nearest(to_children)));
        }
    }
    let tree = evaluate(nodes, clusters_of, sinks, wire, cells)?;
    if wire.resistance > 0.0 && tree.latency > 0.0 && tree.skew / tree.latency > SKEW_BOUND {
        return Err(BufferError::SkewExceeded {
            skew_fs: tree.skew,
            latency_fs: tree.latency,
        });
    }
    Ok(tree)
}

/// The delays, loads and figures of a tree given as its nodes, by the
/// module's delay model.
fn evaluate(
    nodes: Vec<Node>,
    clusters_of: Vec<Option<usize>>,
    sinks: &[Sink],
    wire: Wire,
    cells: &Cells<'_>,
) -> Result<Tree, BufferError> {
    let c = wire.capacitance;
    let count = nodes.len();
    let mut load = vec![0.0; count];
    let mut seen = vec![0.0; count];
    for index in (0..count).rev() {
        seen[index] = match nodes[index].kind {
            Kind::Sink { sink } => sinks[sink].capacitance,
            Kind::Buffer { cell } => cells.get(cell).capacitance,
            Kind::Source | Kind::Junction => load[index],
        };
        if let Some(parent) = nodes[index].parent {
            load[parent] = finite(load[parent] + seen[index] + c * nodes[index].edge_length)?;
        }
    }
    let mut arrival = vec![0.0; count];
    let mut arrivals = vec![0.0; sinks.len()];
    let (mut wirelength, mut detour) = (0.0, 0.0);
    for index in 0..count {
        let node = &nodes[index];
        let mut at = 0.0;
        if let Some(parent) = node.parent {
            at = finite(arrival[parent] + wire_delay(wire, node.edge_length, seen[index])?)?;
            wirelength = finite(wirelength + node.edge_length)?;
            let least = finite(distance(node.input, nodes[parent].output))?;
            detour = finite(detour + (node.edge_length - least).max(0.0))?;
        }
        if let Kind::Buffer { cell } = node.kind {
            let cell = cells.get(cell);
            at = finite(at + cell.delay + cell.resistance * load[index])?;
        }
        arrival[index] = at;
        if let Kind::Sink { sink } = node.kind {
            arrivals[sink] = at;
        }
    }
    let latency = arrivals.iter().copied().fold(0.0, f64::max);
    let skew = match arrivals.iter().copied().reduce(f64::min) {
        Some(smallest) => finite(latency - smallest)?,
        None => 0.0,
    };
    Ok(Tree {
        nodes,
        clusters: clusters_of,
        arrivals,
        seen,
        load,
        wirelength,
        detour,
        latency,
        skew,
    })
}

/// The designed tree with every pin where the final placement puts it:
/// junctions stay where they were designed and each edge is lengthened to
/// the Manhattan distance between its final ends.
fn displace(
    designed: &Tree,
    source: (f64, f64),
    sinks: &[Sink],
    pinned: &Pinned,
    wire: Wire,
    cells: &Cells<'_>,
) -> Result<Tree, BufferError> {
    let mut nodes = designed.nodes.clone();
    nodes[0].input = source;
    nodes[0].output = source;
    for index in 1..nodes.len() {
        match nodes[index].kind {
            Kind::Sink { sink } => {
                nodes[index].input = sinks[sink].position;
                nodes[index].output = sinks[sink].position;
            }
            Kind::Buffer { .. } => {
                let cluster = designed.clusters[index].expect("a buffer is a cluster");
                nodes[index].input = pinned.input[cluster];
                nodes[index].output = pinned.output[cluster];
            }
            Kind::Source | Kind::Junction => {}
        }
        let parent = nodes[index].parent.expect("not the source");
        let from = nodes[parent].output;
        nodes[index].edge_length = finite(
            nodes[index]
                .edge_length
                .max(distance(from, nodes[index].input)),
        )?;
    }
    evaluate(nodes, designed.clusters.clone(), sinks, wire, cells)
}

/// The fresh names of a buffer and of the net it drives: `net_buf1` and
/// `net_buf1_out`, `net_buf2` and `net_buf2_out`, ... which no component and
/// no net of the design or of this pass has. A net never takes an instance's
/// name, which a netlist reader refuses.
fn fresh(
    base: &str,
    component_names: &HashSet<&str>,
    net_names: &HashSet<&str>,
    taken: &mut HashSet<String>,
) -> (String, String) {
    let free = |name: &str| {
        !component_names.contains(name) && !net_names.contains(name) && !taken.contains(name)
    };
    let mut count = 1;
    loop {
        let (name, net) = (
            format!("{base}_buf{count}"),
            format!("{base}_buf{count}_out"),
        );
        if free(&name) && free(&net) {
            taken.insert(name.clone());
            taken.insert(net.clone());
            return (name, net);
        }
        count += 1;
    }
}

/// An inserted buffer, from its planning to its final placement.
#[derive(Debug, Clone, PartialEq)]
struct Inserted {
    /// The buffer's node in every tree of the pass.
    node: usize,
    cluster: usize,
    name: String,
    /// The cell, by index into the request.
    cell: usize,
    /// The net it drives.
    net: String,
    /// The lower left corner its input pin is targeted at, in DBU.
    target: (f64, f64),
    location: (i64, i64),
    orientation: Orientation,
}

/// Splits the clock net around the buffers of the designed tree and appends
/// the buffers as unplaced components: the original net keeps its driver and
/// the sinks and buffer inputs the source drives, and each buffer drives a
/// new net. Returns the edited design and the buffers in the order of the
/// tree, unplaced.
fn edit(
    design: &Design,
    net: &Resolved,
    designed: &Tree,
    cells: &Cells<'_>,
    net_names: &HashSet<&str>,
) -> (Design, Vec<Inserted>) {
    let mut edited = design.clone();
    let component_names: HashSet<&str> = design
        .components
        .iter()
        .map(|component| component.name.as_str())
        .collect();
    let mut taken = HashSet::new();
    let mut inserted: Vec<Inserted> = Vec::new();
    // The inserted buffer each node is, by its index into `inserted`.
    let mut buffer_of = vec![None; designed.nodes.len()];
    for (index, node) in designed.nodes.iter().enumerate() {
        let Kind::Buffer { cell } = node.kind else {
            continue;
        };
        let (name, out) = fresh(&net.name, &component_names, net_names, &mut taken);
        let offset = cells.get(cell).input_offset;
        buffer_of[index] = Some(inserted.len());
        inserted.push(Inserted {
            node: index,
            cluster: designed.clusters[index].expect("a buffer is a cluster"),
            name,
            cell,
            net: out,
            target: (
                node.input.0 - offset.0 as f64 / 2.0,
                node.input.1 - offset.1 as f64 / 2.0,
            ),
            location: (0, 0),
            orientation: Orientation::N,
        });
    }
    // The stage each node's output drives: its own for a buffer, else the
    // one its input edge is on; `None` is the source's. The loads of each
    // net are gathered on the way.
    let mut driven: Vec<Option<usize>> = vec![None; designed.nodes.len()];
    let mut original_sinks = vec![false; net.sinks.len()];
    let mut original_inputs = Vec::new();
    let mut buffer_loads = vec![Vec::new(); inserted.len()];
    for index in 1..designed.nodes.len() {
        let node = &designed.nodes[index];
        let parent = node.parent.expect("not the source");
        let above: Option<usize> = driven[parent];
        driven[index] = above;
        match node.kind {
            Kind::Buffer { .. } => {
                let k = buffer_of[index].expect("a buffer node has its buffer");
                driven[index] = Some(k);
                let input = Connection::Component {
                    component: inserted[k].name.clone(),
                    pin: cells.get(inserted[k].cell).input.to_owned(),
                };
                match above {
                    Some(stage) => buffer_loads[stage].push(input),
                    None => original_inputs.push(input),
                }
            }
            Kind::Sink { sink } => match above {
                Some(stage) => buffer_loads[stage].push(net.sinks[sink].connection.clone()),
                None => original_sinks[sink] = true,
            },
            Kind::Source | Kind::Junction => {}
        }
    }
    // The original net keeps its driver and its remaining loads in their
    // order, then takes the inputs of the buffers the source drives.
    let driver_index = original_sinks[..net.driver_index]
        .iter()
        .filter(|&&stays| stays)
        .count();
    let mut connections: Vec<Connection> = net
        .sinks
        .iter()
        .zip(original_sinks)
        .filter(|(_, stays)| *stays)
        .map(|(sink, _)| sink.connection.clone())
        .collect();
    connections.insert(driver_index, net.driver.connection.clone());
    connections.extend(original_inputs);
    let source = Net {
        name: net.name.clone(),
        connections,
        purpose: net.purpose,
        non_default_rule: net.non_default_rule.clone(),
        routes: Vec::new(),
    };
    // Consolidate the source records while retaining the order of other nets.
    let mut source = Some(source);
    let mut regular = design.nets.iter();
    let mut seen_source = false;
    edited.net_order.retain(|&kind| {
        if kind == NetKind::Special || regular.next().is_none_or(|record| record.name != net.name) {
            return true;
        }
        !std::mem::replace(&mut seen_source, true)
    });
    edited.nets.retain_mut(|record| {
        if record.name != net.name {
            return true;
        }
        if let Some(source) = source.take() {
            *record = source;
            true
        } else {
            false
        }
    });
    if let Some(source) = source {
        push_net(&mut edited, source);
    }
    let mut port_nets = HashMap::new();
    for (buffer, loads) in inserted.iter().zip(buffer_loads) {
        let cell = cells.get(buffer.cell);
        let mut wires = vec![Connection::Component {
            component: buffer.name.clone(),
            pin: cell.output.to_owned(),
        }];
        for load in loads {
            if let Connection::Pin(name) = &load {
                port_nets.insert(name.clone(), buffer.net.as_str());
            }
            wires.push(load);
        }
        push_net(
            &mut edited,
            Net {
                name: buffer.net.clone(),
                connections: wires,
                purpose: net.purpose,
                non_default_rule: net.non_default_rule.clone(),
                routes: Vec::new(),
            },
        );
        edited.components.push(Component {
            name: buffer.name.clone(),
            model: cell.cell.to_owned(),
            placement: Placement::Unplaced,
            options: Default::default(),
        });
        for (pin, supply) in &cell.supplies {
            edited
                .special_nets
                .iter_mut()
                .chain(&mut edited.nets)
                .find(|record| record.name == *supply)
                .expect("a supply connection names a net of the design")
                .connections
                .push(Connection::Component {
                    component: buffer.name.clone(),
                    pin: pin.clone(),
                });
        }
    }
    for port in &mut edited.pins {
        if let Some(&net) = port_nets.get(port.name.as_str()) {
            port.net = net.to_owned();
        }
    }
    (edited, inserted)
}

fn push_net(design: &mut Design, net: Net) {
    if !design.net_order.is_empty() {
        design.net_order.push(NetKind::Regular);
    }
    design.nets.push(net);
}

impl Report {
    /// The report of a pass, from its three trees in the order designed,
    /// legalized and rebalanced, and the final placement of its buffers.
    fn new(
        design: &Design,
        net: &Resolved,
        trees: [&Tree; 3],
        inserted: &[Inserted],
        cells: &Cells<'_>,
        legalization: Stats,
        transition: Option<TransitionSummary>,
    ) -> Self {
        let (designed, rebalanced) = (trees[0], trees[2]);
        let name = &net.name;
        let count = rebalanced.nodes.len();
        let mut buffer_of = vec![None; count];
        let mut node_of_sink = vec![None; net.sinks.len()];
        for (index, node) in rebalanced.nodes.iter().enumerate() {
            match node.kind {
                Kind::Buffer { .. } => {
                    buffer_of[index] = inserted.iter().position(|b| b.node == index)
                }
                Kind::Sink { sink } => node_of_sink[sink] = Some(index),
                Kind::Source | Kind::Junction => {}
            }
        }
        // The stage each node's input edge belongs to: the buffer driving
        // it, or the source's stage, which is `inserted.len()`.
        let original = inserted.len();
        let mut edge_stage = vec![original; count];
        // The stage each node's output drives: its own for a buffer, else
        // the one its input edge is on.
        let mut driven = vec![original; count];
        let mut depth = vec![0usize; count];
        let mut stage_wire = vec![0.0; original + 1];
        let mut stage_sinks = vec![0usize; original + 1];
        let mut stage_buffers = vec![0usize; original + 1];
        for index in 1..count {
            let node = &rebalanced.nodes[index];
            let parent = node.parent.expect("not the source");
            edge_stage[index] = driven[parent];
            depth[index] = depth[parent]
                + usize::from(matches!(rebalanced.nodes[parent].kind, Kind::Buffer { .. }));
            stage_wire[edge_stage[index]] += node.edge_length;
            match node.kind {
                Kind::Buffer { .. } => {
                    stage_buffers[edge_stage[index]] += 1;
                    driven[index] = buffer_of[index].expect("a buffer node has its buffer");
                }
                Kind::Sink { .. } => stage_sinks[edge_stage[index]] += 1,
                // A junction's output stays on the net its input is on.
                Kind::Junction => driven[index] = edge_stage[index],
                Kind::Source => {}
            }
        }
        let stage_net = |stage: usize| {
            if stage == original {
                name.clone()
            } else {
                inserted[stage].net.clone()
            }
        };
        let mut stages = Items::default();
        let mut buffers = Items::default();
        let mut largest: Option<(f64, String, f64)> = None;
        for index in 0..count {
            let load = rebalanced.load[index];
            match rebalanced.nodes[index].kind {
                Kind::Source => stages.push(Stage {
                    net: name.clone(),
                    driver: net.driver.spelling.clone(),
                    component: None,
                    cell: None,
                    depth: 0,
                    load_ff: load,
                    limit_ff: None,
                    status: Status::Unverified,
                    sinks: stage_sinks[original],
                    buffers: stage_buffers[original],
                    wire_dbu: stage_wire[original],
                }),
                Kind::Buffer { cell } => {
                    let k = buffer_of[index].expect("a buffer node has its buffer");
                    let buffer = &inserted[k];
                    let cell = cells.get(cell);
                    if largest.as_ref().is_none_or(|(value, _, _)| load > *value) {
                        largest = Some((load, buffer.name.clone(), cell.limit));
                    }
                    buffers.push(BufferReport {
                        component: buffer.name.clone(),
                        cell: cell.cell.to_owned(),
                        cell_index: cell.index,
                        net: buffer.net.clone(),
                        input_net: stage_net(edge_stage[index]),
                        location: buffer.location,
                        orientation: buffer.orientation,
                        target: buffer.target,
                        displacement: distance(
                            buffer.target,
                            (buffer.location.0 as f64, buffer.location.1 as f64),
                        ),
                        load_ff: load,
                        limit_ff: cell.limit,
                        status: Status::Pass,
                        delay_fs: cell.delay + cell.resistance * load,
                    });
                    stages.push(Stage {
                        net: buffer.net.clone(),
                        driver: format!("{}/{}", buffer.name, cell.output),
                        component: Some(buffer.name.clone()),
                        cell: Some(cell.cell.to_owned()),
                        depth: depth[index] + 1,
                        load_ff: load,
                        limit_ff: Some(cell.limit),
                        status: Status::Pass,
                        sinks: stage_sinks[k],
                        buffers: stage_buffers[k],
                        wire_dbu: stage_wire[k],
                    });
                }
                Kind::Sink { .. } | Kind::Junction => {}
            }
        }
        let mut sink_reports = Items::default();
        for (sink, terminal) in net.sinks.iter().enumerate() {
            let node = node_of_sink[sink].expect("every sink is a node");
            sink_reports.push(SinkReport {
                pin: terminal.spelling.clone(),
                net: stage_net(edge_stage[node]),
                arrival_fs: [
                    designed.arrivals[sink],
                    trees[1].arrivals[sink],
                    rebalanced.arrivals[sink],
                ],
                buffers: depth[node],
            });
        }
        let mut wire = Items::default();
        for index in 1..count {
            let node = &rebalanced.nodes[index];
            let parent = node.parent.expect("not the source");
            let from = rebalanced.nodes[parent].output;
            let pin = match node.kind {
                Kind::Sink { sink } => Some(net.sinks[sink].spelling.clone()),
                Kind::Buffer { cell } => {
                    let k = buffer_of[index].expect("a buffer node has its buffer");
                    Some(format!("{}/{}", inserted[k].name, cells.get(cell).input))
                }
                Kind::Source | Kind::Junction => None,
            };
            wire.push(EdgeReport {
                parent,
                from,
                to: node.input,
                pin,
                net: stage_net(edge_stage[index]),
                wire_dbu: node.edge_length,
                detour_dbu: (node.edge_length - distance(from, node.input)).max(0.0),
            });
        }
        let phase = |tree: &Tree| Phase {
            wirelength: tree.wirelength,
            detour: tree.detour,
            latency: tree.latency,
            skew: tree.skew,
        };
        Report {
            design: design.name.clone(),
            net: name.clone(),
            summary: Summary {
                sinks: net.sinks.len(),
                buffers: inserted.len(),
                stages: original + 1,
                designed: phase(designed),
                legalized: phase(trees[1]),
                rebalanced: phase(rebalanced),
                largest_load: largest,
                transition,
            },
            stages,
            buffers,
            sinks: sink_reports,
            wire,
            legalization,
        }
    }
}

/// Inserts clock buffers into the zero-skew tree of the clock net that
/// `request` names, as the module documentation describes, and returns the
/// legalized and verified design with the report of the tree.
///
/// # Errors
///
/// Every [`BufferError`] returns no design: an option or a buffer cell out
/// of range, a net or a pin the design or the library does not state, a net
/// the policies keep as it is, a sink no buffer can drive, a merge no buffer
/// drives, a tree the kernel cannot balance, a design the legalizer cannot
/// read or legalize and a legalized design that is not legal.
pub fn insert(
    design: &Design,
    technology: &Technology,
    request: &Request,
) -> Result<Buffered, BufferError> {
    validate(request)?;
    legalize::verify(design, technology).map_err(BufferError::Legalize)?;
    if let Some(component) = design
        .components
        .iter()
        .find(|component| component.placement == Placement::Unplaced)
    {
        return Err(BufferError::UnplacedComponent {
            component: component.name.clone(),
        });
    }
    let scale = design
        .scale
        .ok_or(BufferError::Legalize(LegalizeError::MissingUnits))?;
    let cells = Cells::build(design, technology, request, scale)?;
    let library = macro_library(design, technology, scale).map_err(BufferError::Library)?;
    let pins = Pins::new(design, technology, request, library);
    let physical_nets = design.physical_nets();
    let net = resolve(&physical_nets, &pins, request)?;
    let net_names = physical_nets.iter().map(|net| net.name).collect();
    let spellings: Vec<String> = net.sinks.iter().map(|sink| sink.spelling.clone()).collect();
    let sinks = kernel_sinks(&net.sinks);
    let merges = topology(&sinks)?;
    // Placement can lengthen wire past what a buffer was chosen for. The
    // tree is then planned again with the excess reserved under every limit.
    let mut headroom = 0.0;
    let mut margin = 0.0;
    let mut overload = None;
    let mut attempts = 0;
    let options = RepairOptions::default();
    let routing = routing_geometry(design, technology, &options)?;
    let (inserted, legalized, designed, legalized_tree, rebalanced) = loop {
        let bound = request.max_transition_ps.map(|limit_ps| Bound {
            limit_ps,
            margin_ps: margin,
            source: request.source_slew,
            source_position: net.driver.position,
        });
        let bound = bound.as_ref();
        let direct = bound
            .and_then(|bound| source_plan(&sinks, &merges, request.wire, &cells, headroom, bound));
        let (plan, designed) = if let Some(direct) = direct {
            direct
        } else {
            let plan = match assign(
                &sinks,
                &spellings,
                &merges,
                request.wire,
                &cells,
                headroom,
                bound,
            ) {
                Ok(assignment) => Plan {
                    merges: merges.clone(),
                    assignment,
                    levels: Vec::new(),
                },
                Err(error) => {
                    let levelled = match error {
                        BufferError::LoadExceeded { .. }
                        | BufferError::TransitionUnreachable { .. } => {
                            assign_levels(&sinks, request.wire, &cells, headroom, bound)?
                        }
                        _ => None,
                    };
                    // No tree keeps that headroom: the overload that asked
                    // for it stands.
                    match levelled {
                        Some(plan) => plan,
                        None => return Err(overload.unwrap_or(error)),
                    }
                }
            };
            let designed = embed(
                &sinks,
                &plan,
                net.driver.position,
                request.wire,
                &cells,
                None,
            )?;
            (plan, designed)
        };
        let (edited, mut inserted) = edit(design, &net, &designed, &cells, &net_names);
        let targets: HashMap<String, (f64, f64)> = inserted
            .iter()
            .map(|buffer| (buffer.name.clone(), buffer.target))
            .collect();
        let legalized = routing.legalize_holding(design, edited, &HashMap::new(), |edited| {
            legalize::legalize(edited, technology, &targets)
        })?;
        let verification = legalize::verify(&legalized.design, technology)?;
        if !verification.is_legal() {
            return Err(BufferError::Verify(verification));
        }
        // The geometry of the edited design also knows the buffer cells.
        let placed_routing = routing_geometry(&legalized.design, technology, &options)?;
        for buffer in &mut inserted {
            let component = legalized
                .design
                .components
                .iter()
                .find(|component| component.name == buffer.name)
                .expect("the legalizer keeps every component");
            let Some(at) = component.placement.position() else {
                return Err(BufferError::UnplacedComponent {
                    component: buffer.name.clone(),
                });
            };
            if placed_routing.shorts(&buffer.name, &component.model, at) {
                return Err(BufferError::RoutingShort {
                    component: buffer.name.clone(),
                });
            }
            (buffer.location, buffer.orientation) = (at.location, at.orientation);
        }
        // Every pin where the final placement puts it.
        let library =
            macro_library(&legalized.design, technology, scale).map_err(BufferError::Library)?;
        let pins = Pins::new(&legalized.design, technology, request, library);
        let placed = |connection: &Connection, spelling: &str| {
            pins.terminal(connection)
                .map(|(position, _)| position)
                .ok_or_else(|| BufferError::UnknownConnection {
                    pin: spelling.to_owned(),
                })
        };
        let source = placed(&net.driver.connection, &net.driver.spelling)?;
        let final_sinks: Vec<Sink> = net
            .sinks
            .iter()
            .map(|sink| {
                Ok(Sink {
                    position: placed(&sink.connection, &sink.spelling)?,
                    capacitance: sink.capacitance,
                })
            })
            .collect::<Result<_, BufferError>>()?;
        let mut pinned = Pinned {
            input: vec![(0.0, 0.0); sinks.len() + merges.len()],
            output: vec![(0.0, 0.0); sinks.len() + merges.len()],
        };
        for buffer in &inserted {
            let cell = cells.get(buffer.cell);
            let unknown = || BufferError::UnknownConnection {
                pin: format!("{}/{}", buffer.name, cell.input),
            };
            let input = pins
                .named_pin(&buffer.name, cell.input)
                .ok_or_else(unknown)?;
            let output = pins
                .named_pin(&buffer.name, cell.output)
                .ok_or_else(unknown)?;
            pinned.input[buffer.cluster] = input;
            pinned.output[buffer.cluster] = output;
        }
        let legalized_tree = displace(
            &designed,
            source,
            &final_sinks,
            &pinned,
            request.wire,
            &cells,
        )?;
        let rebalanced = embed(
            &final_sinks,
            &plan,
            source,
            request.wire,
            &cells,
            Some(&pinned),
        )?;
        let heavy = inserted
            .iter()
            .map(|buffer| {
                let load = rebalanced.load[buffer.node];
                (load - cells.get(buffer.cell).limit, load, buffer)
            })
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .filter(|&(excess, ..)| excess > 0.0);
        let slow = match request.max_transition_ps {
            Some(limit) => measure(&rebalanced, request, &cells)?
                .worst
                .filter(|worst| worst.transition_ps > limit)
                .map(|worst| (worst, limit)),
            None => None,
        };
        let error = match (heavy, slow) {
            (None, None) => break (inserted, legalized, designed, legalized_tree, rebalanced),
            (Some((_, load, buffer)), _) => BufferError::StageOverload {
                component: buffer.name.clone(),
                net: buffer.net.clone(),
                load_ff: load,
                limit_ff: cells.get(buffer.cell).limit,
            },
            (None, Some((worst, limit_ps))) => BufferError::TransitionExceeded {
                pin: match rebalanced.nodes[worst.node].kind {
                    Kind::Sink { sink } => net.sinks[sink].spelling.clone(),
                    _ => inserted
                        .iter()
                        .find(|buffer| buffer.node == worst.node)
                        .map(|buffer| format!("{}/{}", buffer.name, cells.get(buffer.cell).input))
                        .expect("a receiving pin is a sink or a buffer"),
                },
                transition_ps: worst.transition_ps,
                limit_ps,
            },
        };
        attempts += 1;
        if attempts == PLAN_ATTEMPTS {
            return Err(error);
        }
        if let Some((excess, ..)) = heavy {
            headroom += excess;
        }
        if let Some((worst, limit)) = slow {
            // At least doubling, from a hundredth of the limit: a smaller step
            // may leave the plan as it was.
            margin += (worst.transition_ps - limit).max(margin).max(limit / 100.0);
        }
        overload = Some(error);
    };
    verify_placement_connectivity(design, &legalized.design, technology, &request.net).map_err(
        |why| match why {
            PlacementError::Unverified { net, reason } => {
                BufferError::RoutingUnverified { net, reason }
            }
            PlacementError::Short { net, other_net } => BufferError::NetShort { net, other_net },
            PlacementError::Open { net } => BufferError::NetOpen { net },
        },
    )?;
    let transition = match request.max_transition_ps {
        Some(limit_ps) => {
            let mut measured = [transition::Measured::default(); 3];
            for (found, tree) in measured
                .iter_mut()
                .zip([&designed, &legalized_tree, &rebalanced])
            {
                *found = measure(tree, request, &cells)?;
            }
            Some(TransitionSummary {
                limit_ps,
                worst_ps: measured.map(|found| found.worst.map(|worst| worst.transition_ps)),
                source_modeled: request.source_slew.is_some(),
                unmodeled_pins: measured[2].unmodeled,
            })
        }
        None => None,
    };
    let report = Report::new(
        design,
        &net,
        [&designed, &legalized_tree, &rebalanced],
        &inserted,
        &cells,
        legalized.stats,
        transition,
    );
    Ok(Buffered {
        design: legalized.design,
        trees: [designed, legalized_tree, rebalanced],
        report,
    })
}

/// The transitions of every receiving pin of `tree`.
fn measure(
    tree: &Tree,
    request: &Request,
    cells: &Cells<'_>,
) -> Result<transition::Measured, BufferError> {
    transition::measure(
        tree,
        request.source_slew,
        |cell| cells.get(cell).slew,
        |length, load| wire_delay(request.wire, length, load),
    )
}

fn routing_geometry<'a>(
    design: &'a Design,
    technology: &'a Technology,
    options: &'a RepairOptions,
) -> Result<Geometry<'a>, BufferError> {
    let geometry =
        Geometry::build_pins(design, technology, options).map_err(|error| match error {
            RepairError::Legalize(error) => BufferError::Legalize(error),
            RepairError::Library(error) => BufferError::Library(error),
            other => unreachable!("reading macro geometry cannot fail with {other}"),
        })?;
    geometry
        .with_def_metal(technology)
        .map_err(|(net, reason)| BufferError::RoutingUnverified { net, reason })
}

/// The range checks on a request that the pass does not repeat on the way.
fn validate(request: &Request) -> Result<(), BufferError> {
    let invalid = BufferError::InvalidOption;
    if !(request.wire.resistance.is_finite() && request.wire.resistance >= 0.0) {
        return Err(invalid("wire.resistance"));
    }
    if !(request.wire.capacitance.is_finite() && request.wire.capacitance >= 0.0) {
        return Err(invalid("wire.capacitance"));
    }
    if request
        .pin_capacitance_ff
        .values()
        .chain(request.port_capacitance_ff.values())
        .any(|value| !(value.is_finite() && *value >= 0.0))
    {
        return Err(invalid("pin_capacitance_ff"));
    }
    if request.buffers.is_empty() {
        return Err(invalid("buffers"));
    }
    if request
        .max_transition_ps
        .is_some_and(|limit| !(limit.is_finite() && limit > 0.0))
    {
        return Err(invalid("max_transition_ps"));
    }
    if request.source_slew.and_then(invalid_slew).is_some() {
        return Err(invalid("source_driver"));
    }
    Ok(())
}
