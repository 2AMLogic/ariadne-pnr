//! Track-assigned detailed routing: A* search over wire and via moves, with
//! bounded rip-up and reroute.
//!
//! The kernel works on plain data: a [`Graph`] of tracks and vias, the
//! [`Net`]s to join and an obstacle and conflict relation. It reads no LEF or
//! DEF, applies no spacing rule and writes no wiring. A builder derives the
//! graph from geometry, and whatever it cannot express as moves it must add
//! to the blocked moves or to the conflict pairs.
//!
//! # Sources
//!
//! Each connection is a cheapest path under A*: P. E. Hart, N. J. Nilsson and
//! B. Raphael, "A formal basis for the heuristic determination of minimum
//! cost paths", IEEE Transactions on Systems Science and Cybernetics 4(2),
//! 1968. The rip-up and reroute schedule follows L. McMurchie and C.
//! Ebeling, "PathFinder: a negotiation-based performance-driven router for
//! FPGAs", FPGA 1995, with the growing present-use factor of V. Betz and J.
//! Rose, "VPR: a new packing, placement and routing tool for FPGA
//! research", FPL 1997.
//!
//! # Graph
//!
//! A [`Layer`] has a preferred [`Direction`], strictly increasing `tracks`
//! across it and strictly increasing `stops` along it, in the caller's units:
//! database units for a LEF or DEF design. Its nodes are every track at every
//! stop, ordered by track, then stop. A [`Move::Wire`] joins consecutive
//! stops of one track and costs its length times the layer's `wire_cost`. A
//! [`Via`] names a stack from layer `bottom` to layer `top`; a [`Move::Via`]
//! of it exists wherever each of those layers has a node, joins its bottom
//! and top layers and costs the via's `cost`. The route occupies every
//! layer of the stack: a move of another net on a layer in between, at that
//! position, shares a node with it.
//!
//! # Terminals and guides
//!
//! A terminal of a net is one electrical node, reached at one or more
//! [`Candidate`] nodes: the places a route may attach to it. The route pays
//! a candidate's access cost when a branch first attaches there, so a
//! builder can model arbitrary attachment costs. The placed-design builder
//! also supplies physical [`Move::Access`] entries. Each occupies its node,
//! takes part in negotiation, and appears in the routed tree for every
//! attachment used at either end of a branch. A branch between coincident
//! candidates can therefore consist entirely of access moves. When a pad ends
//! at a corner, the search remembers which quadrant contains its metal. A
//! branch can join an incident move only through shared area or an edge of
//! positive length. This applies at via transitions and when starting a branch
//! from a previously routed tree. Each node needs at most four additional
//! search states for corner arrivals.
//!
//! An explicit guide covers the whole wire and every emitted access rectangle
//! on its layer. A via crosses only layers that contain its position and, where
//! the graph knows the via's physical pads, a new via's pads too. Each
//! candidate node must lie in the unexpanded guide. The search grows the
//! guide by [`Options::expansion`] on every side. Without an explicit guide,
//! the search uses the bounding box of the candidate nodes.
//!
//! # Obstacles, conflicts and nodes
//!
//! A blocked move is used by no net. Two moves that conflict may not be used
//! by two different nets: the relation is given as pairs, for moves whose
//! geometry is too close. A node belongs to one net, so two different nets
//! never use two moves that share a node, a crossing or a touching point.
//! The moves of one net may share nodes: that is how its branches meet.
//! The placed-design builder also supplies conflict pairs for moves that
//! cannot coexist within one net, such as vias with insufficient cut spacing.
//!
//! The pairs are either listed when the graph is made, or derived from the
//! moves' geometry, a move at a time. A search needs to know, for each move it
//! prices, how many routes of other nets are in conflict with it. The run
//! keeps that count per move, and raises it over the conflicts of each move a
//! route takes. So only the moves some route has used ever need their
//! conflicts, and a derived graph holds those alone: memory follows the
//! routes, not the area of the guides. The two forms give the same routing.
//!
//! # Trees
//!
//! A net's tree starts at its first terminal, so a branch may begin at any
//! candidate of that terminal. Every further terminal is joined by a search
//! to its cheapest candidate, as in [`super::global`]. The search starts
//! from every node of the tree and from every candidate of a terminal
//! already joined: the terminal conducts between them. A terminal whose
//! search fails is searched again while another one keeps joining, because
//! a branch added later can open a way to it. The tree is a heuristic: it
//! is not a minimum Steiner tree.
//!
//! # Search
//!
//! The cost of a move for a net is
//!
//! ```text
//! (b + h + n) * (1 + p * over)
//! ```
//!
//! where `b` is its wire or via cost, `h` its history, `n` the history of the
//! nodes it occupies and `over` a count of
//! the moves of other nets in its way: one for each node of this move that
//! a move of another net occupies, and one for each move of another net in
//! conflict with it. So a move that another net holds can be taken at a
//! price, and that net is rerouted afterwards. The heuristic is the
//! Manhattan distance to the cheapest candidate, times the least wire cost
//! of the graph, plus that candidate's access cost. It never overestimates,
//! so each connection is a cheapest path under the costs of its iteration.
//! Among equal costs the search settles the lowest node index, and a later
//! path of equal cost never replaces an earlier one.
//!
//! A physical attachment adds its drawn length to the candidate cost and
//! participates in the same cost and history updates.
//! A zero-cost pad still incurs a unit base penalty for contention.
//!
//! The LEF/DEF inputs router also checks each net's selected metal, with any
//! fixed metal of the net, for gaps narrower than the layer spacing that the
//! net does not fill. Such a gap depends on the whole tree and not on a pair of
//! moves alone, so it is found after each iteration. It counts as a same-net
//! violation of the moves that bound it, and a run that ends with one fails.
//! No present-use factor prices a gap, so its history is scaled by cost as
//! for any same-net violation.
//!
//! # Schedule
//!
//! Every iteration rips up every net and reroutes them in input order, each
//! under the routes of the others. The present-use factor `p` starts at
//! [`Options::present_factor`] and is multiplied by
//! [`Options::present_growth`] after each iteration, up to
//! [`Options::present_max`]. After each iteration with a violation, `h` of
//! each move in a different-net violation grows by [`Options::history_increment`]
//! times its cost (at least one). A via or a long wire can cost hundreds of
//! database units. A fixed unit of history lets it win the same contested
//! site for many passes before another route can compete. The history `n`
//! of each node of those moves (or the shared node) grows by
//! [`Options::node_history_increment`]. Many moves draw nearly the same metal
//! at one node, such as the variants of a via, so history on one move alone
//! lets a net step to a sibling move that conflicts in the same way.
//! For a same-net violation, alternate which of the two moves receives an
//! increment of [`Options::history_increment`] times that move's cost: no
//! present-use factor prices it, so its history must count on the scale of
//! costs. This lets one via change without also changing its equal-cost
//! neighbor. Zero turns a history term off. Routing stops after the first iteration
//! without a violation, or after [`Options::max_iterations`]. In the second
//! case the last routes are returned with [`Routing::success`] false. The
//! negotiation is a heuristic: a failed run does not prove that no legal
//! routing exists. [`Routing::history`] holds the unjoined terminals and the
//! violations at the end of the first [`MAX_FINDINGS`] iterations and
//! [`Routing::history_dropped`] the rest.
//!
//! # Work limits and findings
//!
//! Negotiated path costs use exact `u128` arithmetic. A cost outside that
//! range returns [`DetailedError::CostOverflow`].
//! No limit depends on time. [`Options::max_iterations`] bounds the
//! iterations, [`Options::max_expansions`] the nodes one search may settle
//! and [`Options::expansion`] the guide. A run succeeds when every terminal
//! is joined, no two nets share a node and no conflicting pair is used.
//! A graph that derives its conflicts holds them for every move any route of
//! the run has used, in any iteration: [`MAX_HELD_CONFLICTS`] bounds those
//! entries and [`MAX_HELD_CONFLICT_PROBES`] the shape comparisons spent on
//! them, over the whole run, each a typed error.
//! Otherwise it reports [`Finding`]s, at most [`MAX_FINDINGS`], that name
//! the nets: the terminals that failed come first, in net and terminal
//! order, then the violations, in move order. [`Routing::dropped_findings`]
//! counts the rest.
//!
//! # Determinism
//!
//! Nets are routed in input order, costs are exact integers and every choice
//! falls to the lowest index. Nothing depends on hash order or on time, so
//! the same graph, nets and options give the same routing.

use std::cmp::Reverse;
use std::collections::{BTreeSet, BinaryHeap, HashMap, HashSet};
use std::fmt;
use std::sync::{Arc, OnceLock};

pub use super::global::Direction;

/// The most layers a graph may have.
pub const MAX_LAYERS: usize = 16;
/// The most via definitions a graph may have.
pub const MAX_VIAS: usize = 256;
/// The largest magnitude of a coordinate.
pub const MAX_COORDINATE: i64 = 1 << 40;
/// The most nodes, counted over all layers, that a graph may have: every
/// track crossed with every stop of its layer, built moves or not. In the
/// guided flow the tracks are those of the built window
/// ([regions](super::inputs#regions)), not of the die.
pub const MAX_NODES: usize = 1 << 20;
/// The most moves a graph may have: the wire, via and access moves it holds.
/// The guided flow holds only those built in the guides and near pins.
pub const MAX_MOVES: usize = 1 << 21;
/// The most conflict pairs a graph may be given as a list, as [`Graph::new`]
/// and the whole-die [`super::inputs::derive()`] give them: different-net and
/// same-net pairs together, over every move of the graph.
pub const MAX_CONFLICTS: usize = 1 << 22;
/// The most conflict entries one run may hold for a graph that derives its
/// conflicts, as the guided flow's does ([work limits](self#work-limits-and-findings)).
/// An entry is one other move listed for a move that a route of the run has
/// used, so a pair of two used moves counts twice.
pub const MAX_HELD_CONFLICTS: usize = 1 << 24;
/// The most shape comparisons one run may spend deriving those entries.
pub const MAX_HELD_CONFLICT_PROBES: usize = 1 << 28;
/// Maximum rectangle comparisons for explicit wire and access guide coverage
/// per run. A net's guide does not change during a run, so a move's coverage
/// is compared once per net and the answer is reused by later searches and
/// negotiation iterations. The count therefore grows with the moves the nets'
/// searches reach and with the size of their guides, not with the number of
/// iterations. Only answers that cost a comparison are kept, so this also
/// bounds how many are held.
pub const MAX_GUIDE_CHECKS: usize = 1 << 28;
/// The most nets one run accepts.
pub const MAX_NETS: usize = 100_000;
/// The most terminals, counted over all nets, that one run accepts.
pub const MAX_TERMINALS: usize = 1_000_000;
/// The most access candidates one terminal may have.
pub const MAX_CANDIDATES: usize = 64;
/// The most findings in [`Routing::findings`].
pub const MAX_FINDINGS: usize = 100;
/// The largest [`Options::max_iterations`].
pub const MAX_ITERATIONS: u32 = 1_000;
/// The largest [`Options::max_expansions`]: enough to settle every node.
pub const MAX_EXPANSIONS: u32 = 1 << 20;
/// The largest wire cost, via cost, access cost, present-use factor and
/// history increment.
pub const MAX_FACTOR: u32 = 1_000_000;
/// The largest [`Options::present_growth`].
pub const MAX_GROWTH: u32 = 16;

/// A node: a track at a stop, on a layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Node {
    /// Layer, from 0 at the bottom of the stack.
    pub layer: usize,
    pub x: i64,
    pub y: i64,
}

/// A selected physical attachment, indexed into the input net, terminal and candidate.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AccessId {
    pub net: usize,
    pub terminal: usize,
    pub candidate: usize,
}

#[derive(Debug, Clone)]
pub(super) struct Landing {
    pub id: AccessId,
    pub node: Node,
    pub length: u64,
    /// The rectangles emitted for this access, in doubled database units.
    pub shapes: Vec<[i128; 4]>,
    /// The pad of an off-track via on the layer below `node`'s, which a layer
    /// guide must cover too. Empty for every other access.
    pub below: Vec<[i128; 4]>,
}

/// A wire segment, via stack or physical terminal attachment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Move {
    /// The pad or wire of a selected terminal candidate. Occupies its node
    /// and participates in geometric conflicts, even for a zero-move path.
    Access(AccessId),
    /// Consecutive stops of one track, on `from`'s layer, in either order.
    Wire {
        /// One end.
        from: Node,
        /// The other end.
        to: Node,
    },
    /// Via definition `via` at `(x, y)`: the stack from its bottom layer
    /// to its top layer.
    Via {
        /// Index of the via definition.
        via: usize,
        /// The position of the stack.
        x: i64,
        /// The position of the stack.
        y: i64,
    },
}

/// The zero-extension stroke of a wire in graph order, in doubled DBU.
pub(super) fn wire_rect(from: Node, to: Node, direction: Direction, width: i64) -> [i128; 4] {
    let half = i128::from(width);
    let (x, y) = (2 * i128::from(from.x), 2 * i128::from(from.y));
    match direction {
        Direction::Horizontal => [x, y - half, 2 * i128::from(to.x), y + half],
        Direction::Vertical => [x - half, y, x + half, 2 * i128::from(to.y)],
    }
}

/// One routing layer and its tracks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layer {
    /// The direction of its wires.
    pub direction: Direction,
    /// Where its tracks are, across the direction: `y` for
    /// [`Direction::Horizontal`], `x` for [`Direction::Vertical`].
    pub tracks: Vec<i64>,
    /// Where a wire may end, along the direction: `x` for
    /// [`Direction::Horizontal`], `y` for [`Direction::Vertical`].
    pub stops: Vec<i64>,
    /// The cost of a wire per unit of length, from 1 to [`MAX_FACTOR`].
    pub wire_cost: u32,
}

/// A via definition: the stack of layers it joins and its cost.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Via {
    /// A non-empty name, for reports.
    pub name: String,
    /// The lowest layer the via occupies.
    pub bottom: usize,
    /// The highest layer the via occupies, above `bottom`.
    pub top: usize,
    /// The cost of the via, from 1 to [`MAX_FACTOR`].
    pub cost: u32,
}

impl Via {
    /// Whether `bottom` is below `top` and both index one of `layers` layers.
    pub(super) fn spans_layers(&self, layers: usize) -> bool {
        self.bottom < self.top && self.top < layers
    }
}

/// An axis-aligned rectangle in coordinate units, edges included.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Rect {
    /// The least `x`.
    pub x0: i64,
    /// The least `y`.
    pub y0: i64,
    /// The largest `x`.
    pub x1: i64,
    /// The largest `y`.
    pub y1: i64,
}

impl Rect {
    /// The smallest rectangle holding every point.
    pub fn bounding(points: impl IntoIterator<Item = (i64, i64)>) -> Option<Self> {
        let mut points = points.into_iter();
        let (x, y) = points.next()?;
        let mut rect = Self {
            x0: x,
            y0: y,
            x1: x,
            y1: y,
        };
        for (x, y) in points {
            rect.x0 = rect.x0.min(x);
            rect.y0 = rect.y0.min(y);
            rect.x1 = rect.x1.max(x);
            rect.y1 = rect.y1.max(y);
        }
        Some(rect)
    }

    /// The rectangle grown by `by` on every side.
    pub fn grown(&self, by: i64) -> Self {
        Self {
            x0: self.x0 - by,
            y0: self.y0 - by,
            x1: self.x1 + by,
            y1: self.y1 + by,
        }
    }

    /// Whether `(x, y)` lies in the rectangle.
    pub fn contains(&self, x: i64, y: i64) -> bool {
        self.x0 <= x && x <= self.x1 && self.y0 <= y && y <= self.y1
    }
}

/// A node at which a terminal is reached, and what reaching it costs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Candidate {
    /// A node of the graph.
    pub node: Node,
    /// Added to the route when it reaches the node, from 0 to [`MAX_FACTOR`].
    pub cost: u32,
}

/// A net to join: its terminals, each with its access candidates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Net {
    /// At least one. Each terminal is joined or reported in a
    /// [`Finding::Inaccessible`] or a [`Finding::SearchExhausted`].
    pub terminals: Vec<Vec<Candidate>>,
    /// Where the net may route; empty for the bounding box of the candidates.
    pub guide: Vec<Rect>,
    /// Where the net may route on each layer, as `(graph layer, rectangle)`.
    /// When nonempty it replaces `guide`. Each wire and access patch must
    /// fit in the union of its layer's rectangles, and each layer of a via
    /// stack must contain the via position.
    pub layer_guide: Vec<(usize, Rect)>,
}

impl Net {
    /// A net without a guide.
    pub fn new(terminals: Vec<Vec<Candidate>>) -> Self {
        Self {
            terminals,
            guide: Vec::new(),
            layer_guide: Vec::new(),
        }
    }
}

/// Why a graph or a run was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DetailedError {
    /// No layer was given.
    EmptyGraph,
    /// More than [`MAX_LAYERS`] layers.
    TooManyLayers,
    /// The layer has no track or no stop.
    EmptyLayer {
        /// Index of the layer.
        layer: usize,
    },
    /// The layer's tracks or stops repeat or decrease.
    UnsortedLayer {
        /// Index of the layer.
        layer: usize,
    },
    /// A track or stop of the layer exceeds [`MAX_COORDINATE`] in magnitude.
    CoordinateOutOfRange {
        /// Index of the layer.
        layer: usize,
    },
    /// The layer's wire cost is zero or above [`MAX_FACTOR`].
    WireCostOutOfRange {
        /// Index of the layer.
        layer: usize,
    },
    /// More than [`MAX_VIAS`] via definitions.
    TooManyVias,
    /// The via's name is empty.
    EmptyViaName {
        /// Index of the via.
        via: usize,
    },
    /// The via's layers are not `bottom < top < layers`.
    ViaLayers {
        /// Index of the via.
        via: usize,
    },
    /// The via's cost is zero or above [`MAX_FACTOR`].
    ViaCostOutOfRange {
        /// Index of the via.
        via: usize,
    },
    /// More than [`MAX_NODES`] nodes.
    TooManyNodes,
    /// More than [`MAX_MOVES`] moves.
    TooManyMoves,
    /// More than [`MAX_CONFLICTS`] conflict pairs.
    TooManyConflicts,
    /// The moves the routes of a run used have more than
    /// [`MAX_HELD_CONFLICTS`] conflict entries.
    TooManyHeldConflicts,
    /// Deriving those entries took more than [`MAX_HELD_CONFLICT_PROBES`]
    /// shape comparisons.
    TooManyConflictProbes,
    /// The physical endpoints exceeded the contact comparison budget.
    TooManyContactChecks,
    /// Checking the resulting same-net metal exceeded a geometry budget.
    TooManySpacingChecks,
    /// Checking explicit route guides exceeded the rectangle comparison budget.
    TooManyGuideChecks,
    /// The layers or vias of inputs built in regions alone were changed
    /// after they were derived.
    StaleGraph,
    /// A blocked move or a move of a conflict pair is not in the graph.
    NoSuchMove(Move),
    /// A conflict pair names the same move twice.
    SelfConflict(Move),
    /// More than [`MAX_NETS`] nets.
    TooManyNets,
    /// The guided handoff did not supply one list per net.
    GuideCount {
        /// Number of input nets.
        nets: usize,
        /// Number of per-net guides supplied.
        guides: usize,
    },
    /// A net in the guided handoff has no guide rectangles.
    EmptyGuide {
        /// Index of the net.
        net: usize,
    },
    /// The net lists no terminal.
    EmptyNet {
        /// Index of the net.
        net: usize,
    },
    /// More than [`MAX_TERMINALS`] terminals over all nets.
    TooManyTerminals,
    /// The terminal lists no candidate.
    EmptyTerminal {
        /// Index of the net.
        net: usize,
        /// Index of the terminal in the net.
        terminal: usize,
    },
    /// The terminal lists more than [`MAX_CANDIDATES`] candidates.
    TooManyCandidates {
        /// Index of the net.
        net: usize,
        /// Index of the terminal in the net.
        terminal: usize,
    },
    /// The candidate's access cost is above [`MAX_FACTOR`].
    CandidateCostOutOfRange {
        /// Index of the net.
        net: usize,
        /// Index of the terminal in the net.
        terminal: usize,
    },
    /// The candidate's node is not in the graph.
    NoSuchNode {
        /// Index of the net.
        net: usize,
        /// Index of the terminal in the net.
        terminal: usize,
    },
    /// The rectangle has `x0 > x1` or `y0 > y1`, or a coordinate beyond
    /// [`MAX_COORDINATE`], or it names an invalid layer or GCell in a guide.
    BadRect {
        /// Index of the net.
        net: usize,
        /// Index of the rectangle in the net's guide.
        rect: usize,
    },
    /// The candidate's node is outside the net's guide.
    CandidateOutsideGuide {
        /// Index of the net.
        net: usize,
        /// Index of the terminal in the net.
        terminal: usize,
    },
    /// The negotiated cost of a move or path exceeds the search cost range.
    CostOverflow,
    /// An option is outside its stated range.
    ParameterOutOfRange(&'static str),
}

impl fmt::Display for DetailedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CostOverflow => f.write_str("negotiated routing cost exceeds the u128 range"),
            Self::EmptyGraph => f.write_str("the graph has no layer"),
            Self::TooManyLayers => write!(f, "more than {MAX_LAYERS} layers"),
            Self::EmptyLayer { layer } => write!(f, "layer {layer} has no track or no stop"),
            Self::UnsortedLayer { layer } => {
                write!(f, "the tracks or stops of layer {layer} repeat or decrease")
            }
            Self::CoordinateOutOfRange { layer } => write!(
                f,
                "a track or stop of layer {layer} exceeds {MAX_COORDINATE} in magnitude"
            ),
            Self::WireCostOutOfRange { layer } => {
                write!(
                    f,
                    "the wire cost of layer {layer} is zero or above {MAX_FACTOR}"
                )
            }
            Self::TooManyVias => write!(f, "more than {MAX_VIAS} vias"),
            Self::EmptyViaName { via } => write!(f, "via {via} has an empty name"),
            Self::ViaLayers { via } => write!(f, "the layers of via {via} are not in range"),
            Self::ViaCostOutOfRange { via } => {
                write!(f, "the cost of via {via} is zero or above {MAX_FACTOR}")
            }
            Self::TooManyNodes => write!(f, "more than {MAX_NODES} nodes"),
            Self::TooManyMoves => write!(f, "more than {MAX_MOVES} moves"),
            Self::TooManyConflicts => write!(f, "more than {MAX_CONFLICTS} conflict pairs"),
            Self::TooManyHeldConflicts => write!(
                f,
                "more than {MAX_HELD_CONFLICTS} conflict entries of used moves"
            ),
            Self::TooManyConflictProbes => write!(
                f,
                "more than {MAX_HELD_CONFLICT_PROBES} conflict comparisons of used moves"
            ),
            Self::TooManyContactChecks => {
                write!(f, "physical endpoint contact comparison limit exceeded")
            }
            Self::TooManySpacingChecks => f.write_str("same-net spacing comparison limit exceeded"),
            Self::TooManyGuideChecks => f.write_str("route guide comparison limit exceeded"),
            Self::StaleGraph => {
                f.write_str("the layers or vias changed after the inputs were derived")
            }
            Self::NoSuchMove(m) => write!(f, "the graph has no move {m:?}"),
            Self::SelfConflict(m) => write!(f, "move {m:?} conflicts with itself"),
            Self::TooManyNets => write!(f, "more than {MAX_NETS} nets"),
            Self::GuideCount { nets, guides } => {
                write!(f, "received {guides} guides for {nets} nets")
            }
            Self::EmptyGuide { net } => write!(f, "net {net} has no guide rectangles"),
            Self::EmptyNet { net } => write!(f, "net {net} has no terminal"),
            Self::TooManyTerminals => write!(f, "more than {MAX_TERMINALS} terminals"),
            Self::EmptyTerminal { net, terminal } => {
                write!(f, "terminal {terminal} of net {net} has no candidate")
            }
            Self::TooManyCandidates { net, terminal } => write!(
                f,
                "terminal {terminal} of net {net} has more than {MAX_CANDIDATES} candidates"
            ),
            Self::CandidateCostOutOfRange { net, terminal } => write!(
                f,
                "a candidate of terminal {terminal} of net {net} costs above {MAX_FACTOR}"
            ),
            Self::NoSuchNode { net, terminal } => write!(
                f,
                "a candidate of terminal {terminal} of net {net} is not a node of the graph"
            ),
            Self::BadRect { net, rect } => {
                write!(f, "rectangle {rect} of net {net} is empty or out of range")
            }
            Self::CandidateOutsideGuide { net, terminal } => write!(
                f,
                "a candidate of terminal {terminal} of net {net} is outside its guide"
            ),
            Self::ParameterOutOfRange(name) => write!(f, "`{name}` is out of range"),
        }
    }
}

impl std::error::Error for DetailedError {}

/// A flat adjacency: `at[i]..at[i + 1]` of `entries` holds the neighbours of
/// `i`, in the order the pairs were added.
#[derive(Debug, Clone)]
struct Adjacency {
    at: Vec<usize>,
    entries: Vec<usize>,
}

impl Adjacency {
    /// The neighbours of each `from`, in the order its pairs were given.
    fn new(len: usize, pairs: &[(usize, usize)]) -> Self {
        let mut at = vec![0; len + 1];
        for &(from, _) in pairs {
            at[from + 1] += 1;
        }
        for i in 1..at.len() {
            at[i] += at[i - 1];
        }
        let mut fill = at[..len].to_vec();
        let mut entries = vec![0; pairs.len()];
        for &(from, to) in pairs {
            entries[fill[from]] = to;
            fill[from] += 1;
        }
        Self { at, entries }
    }

    fn slice(&self, from: usize) -> &[usize] {
        &self.entries[self.at[from]..self.at[from + 1]]
    }
}

/// The moves one move conflicts with, each list ascending and without
/// repeats.
#[derive(Debug, Clone, Default)]
pub(super) struct Neighbours {
    /// For two different nets.
    pub different: Vec<usize>,
    /// For one net.
    pub same: Vec<usize>,
    /// The shape comparisons it took to find them.
    pub probes: usize,
}

/// Derives the conflicts of a graph's moves from what they draw. The relation
/// must be symmetric.
pub(super) trait ConflictSource: fmt::Debug + Send + Sync {
    fn neighbours(&self, graph: &Graph, m: usize) -> Neighbours;
}

/// Where a graph's conflicts come from.
#[derive(Debug, Clone)]
enum Conflicts {
    /// Listed when the graph was made.
    Listed {
        /// The moves each move conflicts with, ascending and without repeats.
        different: Adjacency,
        /// Conflict pairs that apply between moves of one net.
        same: Option<Adjacency>,
    },
    /// Derived a move at a time, when first asked for.
    Derived {
        source: Arc<dyn ConflictSource>,
        found: Vec<OnceLock<Neighbours>>,
    },
}

/// What one run has been charged for the conflicts of a derived graph, against
/// its two limits. A listed graph was bounded when it was made.
struct Held {
    charged: Vec<bool>,
    entries: usize,
    probes: usize,
    max_entries: usize,
    max_probes: usize,
}

impl Held {
    fn new(graph: &Graph, max_entries: usize, max_probes: usize) -> Self {
        let derived = matches!(graph.conflicts, Conflicts::Derived { .. });
        Self {
            charged: vec![false; if derived { graph.move_count() } else { 0 }],
            entries: 0,
            probes: 0,
            max_entries,
            max_probes,
        }
    }

    /// Charge move `m`, which a route has taken, once per run.
    fn charge(&mut self, graph: &Graph, m: usize) -> Result<(), DetailedError> {
        let Conflicts::Derived { source, found } = &graph.conflicts else {
            return Ok(());
        };
        if std::mem::replace(&mut self.charged[m], true) {
            return Ok(());
        }
        let found = found[m].get_or_init(|| source.neighbours(graph, m));
        self.entries += found.different.len() + found.same.len();
        self.probes = self.probes.saturating_add(found.probes);
        if self.probes > self.max_probes {
            return Err(DetailedError::TooManyConflictProbes);
        }
        if self.entries > self.max_entries {
            return Err(DetailedError::TooManyHeldConflicts);
        }
        Ok(())
    }
}

/// A track graph: its layers, vias and moves, the blocked moves and the
/// conflict pairs.
#[derive(Debug, Clone)]
pub struct Graph {
    layers: Vec<Layer>,
    vias: Vec<Via>,
    /// Node indices by layer: `node_base[l]..node_base[l + 1]`.
    node_base: Vec<usize>,
    /// The lower end of each wire move, ascending; a wire's move index is
    /// its position here.
    wires: Vec<usize>,
    /// Via positions by via: `via_base[v]..via_base[v + 1]`, ascending.
    via_base: Vec<usize>,
    via_positions: Vec<(i64, i64)>,
    /// `(x, y)` of each node.
    coords: Vec<(i64, i64)>,
    move_count: usize,
    landings: Vec<Landing>,
    /// Physical widths in DBU, or zero for an abstract track graph.
    pub(super) wire_widths: Vec<i64>,
    /// Physical pads of each via about its origin, bottom then top layer, in
    /// doubled units. Empty for an abstract graph.
    pub(super) via_pads: Vec<[Vec<[i128; 4]>; 2]>,
    contacts: ContactStates,
    /// Owner-only moves overlapping pre-existing terminal metal.
    owners: HashMap<usize, usize>,
    /// Moves excluded for particular nets by existing cuts.
    excluded: HashSet<(usize, usize)>,
    /// The nodes of each move: `move_at[m]..move_at[m + 1]` of `move_nodes`.
    move_nodes: Vec<usize>,
    move_at: Vec<usize>,
    /// The ends of each move: both nodes of a wire, the bottom and top
    /// nodes of a via.
    ends: Vec<[usize; 2]>,
    /// The base cost of each move.
    cost: Vec<u64>,
    blocked: Vec<bool>,
    /// The moves at each node, ascending.
    node_moves: Adjacency,
    conflicts: Conflicts,
}

/// Each node is one resource for different nets. Within a net, endpoints
/// at a node that need geometric contact checks receive separate search
/// states, joined only where their shapes conduct.
#[derive(Debug, Clone, Default)]
struct ContactStates {
    nodes: usize,
    by_move: HashMap<(usize, usize), usize>,
    extra: Vec<usize>,
    neighbors: Vec<Vec<usize>>,
}

impl ContactStates {
    fn len(&self) -> usize {
        self.nodes + self.extra.len()
    }

    fn physical_node(&self, state: usize) -> usize {
        state
            .checked_sub(self.nodes)
            .map_or(state, |i| self.extra[i])
    }

    fn at(&self, m: usize, node: usize) -> usize {
        self.by_move.get(&(m, node)).copied().unwrap_or(node)
    }

    fn neighbors(&self, state: usize) -> &[usize] {
        state
            .checked_sub(self.nodes)
            .map_or(&[], |i| &self.neighbors[i])
    }

    fn joined(&self, state: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::once(state).chain(self.neighbors(state).iter().copied())
    }

    fn join(&self, a: usize, b: usize) -> bool {
        a == b || self.neighbors(a).binary_search(&b).is_ok()
    }
}

fn find(sorted: &[i64], value: i64) -> Option<usize> {
    sorted.binary_search(&value).ok()
}

fn node_index(layers: &[Layer], node_base: &[usize], node: Node) -> Option<usize> {
    let layer = layers.get(node.layer)?;
    let (track, stop) = match layer.direction {
        Direction::Horizontal => (find(&layer.tracks, node.y)?, find(&layer.stops, node.x)?),
        Direction::Vertical => (find(&layer.tracks, node.x)?, find(&layer.stops, node.y)?),
    };
    Some(node_base[node.layer] + track * layer.stops.len() + stop)
}

fn place(layers: &[Layer], node_base: &[usize], index: usize) -> Option<Node> {
    let l = (0..layers.len()).find(|&l| index < node_base[l + 1])?;
    let spec = &layers[l];
    let local = index - node_base[l];
    let stops = spec.stops.len();
    let (track, stop) = (local / stops, local % stops);
    if track >= spec.tracks.len() {
        return None;
    }
    Some(match spec.direction {
        Direction::Horizontal => Node {
            layer: l,
            x: spec.stops[stop],
            y: spec.tracks[track],
        },
        Direction::Vertical => Node {
            layer: l,
            x: spec.tracks[track],
            y: spec.stops[stop],
        },
    })
}

/// Count the nets that use the moves, other than `net`, with repeats.
fn other_users(users: &[Vec<usize>], moves: impl IntoIterator<Item = usize>, net: usize) -> u128 {
    moves
        .into_iter()
        .map(|m| users[m].iter().filter(|&&other| other != net).count() as u128)
        .sum()
}

impl Graph {
    /// A graph of `layers` and `vias`. No net may use a move of `blocked`,
    /// and two different nets may not use both moves of a pair of
    /// `conflicts`.
    pub fn new(
        layers: &[Layer],
        vias: &[Via],
        blocked: &[Move],
        conflicts: &[[Move; 2]],
    ) -> Result<Self, DetailedError> {
        Self::with_access(layers, vias, blocked, conflicts, Vec::new(), &[], &|_| true)
    }

    pub(super) fn with_access(
        layers: &[Layer],
        vias: &[Via],
        blocked: &[Move],
        conflicts: &[[Move; 2]],
        landings: Vec<Landing>,
        reserved: &[(Move, usize)],
        built: &dyn Fn(Move) -> bool,
    ) -> Result<Self, DetailedError> {
        use DetailedError::*;
        if layers.is_empty() {
            return Err(EmptyGraph);
        }
        if layers.len() > MAX_LAYERS {
            return Err(TooManyLayers);
        }
        for (l, layer) in layers.iter().enumerate() {
            if layer.tracks.is_empty() || layer.stops.is_empty() {
                return Err(EmptyLayer { layer: l });
            }
            let increasing = [&layer.tracks, &layer.stops]
                .iter()
                .all(|list| list.windows(2).all(|w| w[0] < w[1]));
            if !increasing {
                return Err(UnsortedLayer { layer: l });
            }
            let bound = MAX_COORDINATE.unsigned_abs();
            if layer
                .tracks
                .iter()
                .chain(&layer.stops)
                .any(|&c| c.unsigned_abs() > bound)
            {
                return Err(CoordinateOutOfRange { layer: l });
            }
            if !(1..=MAX_FACTOR).contains(&layer.wire_cost) {
                return Err(WireCostOutOfRange { layer: l });
            }
        }
        if vias.len() > MAX_VIAS {
            return Err(TooManyVias);
        }
        for (v, via) in vias.iter().enumerate() {
            if via.name.is_empty() {
                return Err(EmptyViaName { via: v });
            }
            if !via.spans_layers(layers.len()) {
                return Err(ViaLayers { via: v });
            }
            if !(1..=MAX_FACTOR).contains(&via.cost) {
                return Err(ViaCostOutOfRange { via: v });
            }
        }
        let mut node_base = vec![0usize];
        for layer in layers {
            let nodes = layer
                .tracks
                .len()
                .checked_mul(layer.stops.len())
                .and_then(|count| node_base.last().and_then(|&t| t.checked_add(count)))
                .ok_or(TooManyNodes)?;
            node_base.push(nodes);
        }
        let nodes = node_base[layers.len()];
        if nodes > MAX_NODES {
            return Err(TooManyNodes);
        }
        let move_limit = MAX_MOVES.checked_sub(landings.len()).ok_or(TooManyMoves)?;
        let mut wires = Vec::new();
        for (l, layer) in layers.iter().enumerate() {
            let stops = layer.stops.len();
            for track in 0..layer.tracks.len() {
                for stop in 0..stops - 1 {
                    let at = node_base[l] + track * stops + stop;
                    let from = place(layers, &node_base, at).expect("a node");
                    let to = place(layers, &node_base, at + 1).expect("a node");
                    if built(Move::Wire { from, to }) {
                        if wires.len() == move_limit {
                            return Err(TooManyMoves);
                        }
                        wires.push(at);
                    }
                }
            }
        }
        let wire_count = wires.len();
        let via_limit = move_limit - wire_count;
        let mut via_positions = Vec::new();
        let mut via_base = vec![0];
        for (v, via) in vias.iter().enumerate() {
            let start = via_positions.len();
            let range = node_base[via.bottom]..node_base[via.bottom + 1];
            for placed in range.map(|index| place(layers, &node_base, index).expect("a node")) {
                let Node { x, y, .. } = placed;
                let everywhere = (via.bottom + 1..=via.top)
                    .all(|layer| node_index(layers, &node_base, Node { layer, x, y }).is_some());
                if everywhere && built(Move::Via { via: v, x, y }) {
                    if via_positions.len() == via_limit {
                        return Err(TooManyMoves);
                    }
                    via_positions.push((x, y));
                }
            }
            via_positions[start..].sort_unstable();
            via_base.push(via_positions.len());
        }
        let move_count = wire_count + via_positions.len() + landings.len();
        let mut move_nodes = Vec::with_capacity(2 * wire_count);
        let mut move_at = vec![0];
        let mut ends = Vec::with_capacity(move_count);
        let mut cost = Vec::with_capacity(move_count);
        for &at in &wires {
            move_nodes.extend([at, at + 1]);
            move_at.push(move_nodes.len());
            ends.push([at, at + 1]);
            let Node { layer: l, x, y } = place(layers, &node_base, at).expect("a node");
            let next = place(layers, &node_base, at + 1).expect("a node");
            let length = x.abs_diff(next.x) + y.abs_diff(next.y);
            cost.push(length * u64::from(layers[l].wire_cost));
        }
        for (v, via) in vias.iter().enumerate() {
            let range = via_base[v]..via_base[v + 1];
            for &(x, y) in &via_positions[range.clone()] {
                let mut stack = Vec::with_capacity(via.top - via.bottom + 1);
                for layer in via.bottom..=via.top {
                    let node = node_index(layers, &node_base, Node { layer, x, y })
                        .expect("a via position is a node on every layer of its stack");
                    move_nodes.push(node);
                    stack.push(node);
                }
                let [bottom, .., top] = stack[..] else {
                    unreachable!("a via stack has a bottom and a top layer")
                };
                ends.push([bottom, top]);
                move_at.push(move_nodes.len());
                cost.push(u64::from(via.cost));
            }
        }
        for landing in &landings {
            let at = node_index(layers, &node_base, landing.node).ok_or(NoSuchNode {
                net: landing.id.net,
                terminal: landing.id.terminal,
            })?;
            ends.push([at, at]);
            move_nodes.push(at);
            move_at.push(move_nodes.len());
            cost.push(landing.length);
        }
        let pairs = (0..move_count)
            .flat_map(|m| {
                move_nodes[move_at[m]..move_at[m + 1]]
                    .iter()
                    .map(move |&u| (u, m))
            })
            .collect::<Vec<_>>();
        let coords = (0..nodes)
            .map(|index| {
                let placed = place(layers, &node_base, index).expect("a node of the graph");
                (placed.x, placed.y)
            })
            .collect();
        let mut graph = Self {
            layers: layers.to_vec(),
            vias: vias.to_vec(),
            node_base,
            wires,
            via_base,
            via_positions,
            coords,
            move_count,
            landings,
            wire_widths: vec![0; layers.len()],
            via_pads: Vec::new(),
            contacts: ContactStates {
                nodes,
                ..ContactStates::default()
            },
            owners: Default::default(),
            excluded: Default::default(),
            move_nodes,
            move_at,
            ends,
            cost,
            blocked: vec![false; move_count],
            node_moves: Adjacency::new(nodes, &pairs),
            conflicts: Conflicts::Listed {
                different: Adjacency::new(move_count, &[]),
                same: None,
            },
        };
        for &(m, net) in reserved {
            let index = graph.move_index(m).ok_or(NoSuchMove(m))?;
            graph.owners.insert(index, net);
        }
        for m in blocked {
            let index = graph.move_index(*m).ok_or(NoSuchMove(*m))?;
            graph.blocked[index] = true;
        }
        graph.conflicts = Conflicts::Listed {
            different: graph.conflict_adjacency(conflicts, MAX_CONFLICTS)?,
            same: None,
        };
        Ok(graph)
    }

    pub(super) fn set_same_net_conflicts(
        &mut self,
        conflicts: &[[Move; 2]],
    ) -> Result<(), DetailedError> {
        if !conflicts.is_empty() {
            let listed = match &self.conflicts {
                Conflicts::Listed { different, .. } => different.entries.len() / 2,
                Conflicts::Derived { .. } => 0,
            };
            let found = self.conflict_adjacency(conflicts, MAX_CONFLICTS - listed)?;
            if let Conflicts::Listed { same, .. } = &mut self.conflicts {
                *same = Some(found);
            }
        }
        Ok(())
    }

    /// Derive the conflicts of this graph from `source`, in place of any list.
    pub(super) fn derive_conflicts(&mut self, source: Arc<dyn ConflictSource>) {
        self.conflicts = Conflicts::Derived {
            source,
            found: vec![OnceLock::new(); self.move_count],
        };
    }

    pub(super) fn exclude_moves(
        &mut self,
        exclusions: &[(Move, usize)],
    ) -> Result<(), DetailedError> {
        for &(m, net) in exclusions {
            let index = self.move_index(m).ok_or(DetailedError::NoSuchMove(m))?;
            self.excluded.insert((index, net));
        }
        Ok(())
    }

    fn conflict_adjacency(
        &self,
        conflicts: &[[Move; 2]],
        limit: usize,
    ) -> Result<Adjacency, DetailedError> {
        use DetailedError::*;
        if conflicts.len() > limit {
            return Err(TooManyConflicts);
        }
        let mut pairs = Vec::with_capacity(2 * conflicts.len());
        for pair in conflicts {
            let (a, b) = (
                self.move_index(pair[0]).ok_or(NoSuchMove(pair[0]))?,
                self.move_index(pair[1]).ok_or(NoSuchMove(pair[1]))?,
            );
            if a == b {
                return Err(SelfConflict(pair[0]));
            }
            pairs.push((a, b));
            pairs.push((b, a));
        }
        pairs.sort_unstable();
        pairs.dedup();
        Ok(Adjacency::new(self.move_count, &pairs))
    }

    /// The layers.
    pub fn layers(&self) -> &[Layer] {
        &self.layers
    }

    /// The via definitions.
    pub fn vias(&self) -> &[Via] {
        &self.vias
    }

    /// The number of nodes.
    pub fn node_count(&self) -> usize {
        self.coords.len()
    }

    /// The number of moves.
    pub fn move_count(&self) -> usize {
        self.move_count
    }

    /// The node at `index`, in graph order: by layer, then track, then stop.
    pub fn place(&self, index: usize) -> Option<Node> {
        place(&self.layers, &self.node_base, index)
    }

    /// The index of `node`, or `None` if the graph has no such node.
    pub fn index(&self, node: Node) -> Option<usize> {
        node_index(&self.layers, &self.node_base, node)
    }

    fn landing(&self, index: usize) -> Option<&Landing> {
        let first = self.move_count - self.landings.len();
        self.landings.get(index.checked_sub(first)?)
    }

    /// Move at `index` in graph order. Wires are ordered by layer, track
    /// and stop, vias by definition and position, then accesses by [`AccessId`].
    pub fn get(&self, index: usize) -> Option<Move> {
        let wires = self.wires.len();
        if let Some(landing) = self.landing(index) {
            return Some(Move::Access(landing.id));
        }
        if let Some(&at) = self.wires.get(index) {
            Some(Move::Wire {
                from: place(&self.layers, &self.node_base, at)?,
                to: place(&self.layers, &self.node_base, at + 1)?,
            })
        } else {
            let index = index.checked_sub(wires)?;
            let &(x, y) = self.via_positions.get(index)?;
            let via = (0..self.vias.len())
                .rev()
                .find(|&v| self.via_base[v] <= index)?;
            Some(Move::Via { via, x, y })
        }
    }

    /// The index of `m`, or `None` if the graph has no such move.
    pub fn move_index(&self, m: Move) -> Option<usize> {
        match m {
            Move::Access(id) => self
                .landings
                .binary_search_by_key(&id, |a| a.id)
                .ok()
                .map(|index| self.move_count - self.landings.len() + index),
            Move::Wire { from, to } => {
                if from.layer != to.layer {
                    return None;
                }
                let stops = self.layers.get(from.layer)?.stops.len();
                let (a, b) = (self.index(from)?, self.index(to)?);
                if a.abs_diff(b) != 1 {
                    return None;
                }
                let local = a.min(b) - self.node_base[from.layer];
                // The last stop of a track neighbours the first of the next.
                if local % stops == stops - 1 {
                    return None;
                }
                self.wires.binary_search(&a.min(b)).ok()
            }
            Move::Via { via, x, y } => {
                if via >= self.vias.len() {
                    return None;
                }
                let range = self.via_base[via]..self.via_base[via + 1];
                let rank = self.via_positions[range.clone()]
                    .binary_search(&(x, y))
                    .ok()?;
                Some(self.wires.len() + range.start + rank)
            }
        }
    }

    /// Whether no net may use the move.
    pub fn is_blocked(&self, m: usize) -> bool {
        self.blocked[m]
    }

    /// Install the electrical contacts between specific move ends at a node.
    /// Pairs are indices into `moves`, sorted by first and then second index.
    pub(super) fn set_contact_node(&mut self, node: usize, moves: &[usize], pairs: &[[usize; 2]]) {
        let start = self.contacts.len();
        let offset = self.contacts.extra.len();
        for &m in moves {
            let state = self.contacts.len();
            self.contacts.by_move.insert((m, node), state);
            self.contacts.extra.push(node);
            self.contacts.neighbors.push(Vec::new());
        }
        for &[a, b] in pairs {
            self.contacts.neighbors[offset + a].push(start + b);
            self.contacts.neighbors[offset + b].push(start + a);
        }
    }

    /// Whether this net is excluded by an obstacle or a reservation.
    pub fn is_blocked_for(&self, m: usize, net: usize) -> bool {
        self.blocked[m]
            || self.owners.get(&m).is_some_and(|&owner| owner != net)
            || (!self.excluded.is_empty() && self.excluded.contains(&(m, net)))
            || m.checked_sub(self.move_count - self.landings.len())
                .is_some_and(|i| self.landings[i].id.net != net)
    }

    /// Charge and emit only new vias. Already drawn vias remain traversable
    /// by their owner and continue to take part in conflict checks.
    pub(super) fn reuse_vias(&mut self, vias: &[Move]) -> Result<(), DetailedError> {
        for &via in vias {
            let m = self.move_index(via).ok_or(DetailedError::NoSuchMove(via))?;
            self.cost[m] = 0;
        }
        Ok(())
    }

    /// The base wire or via cost, or the drawn length for a physical access.
    pub fn cost(&self, m: usize) -> u64 {
        self.cost[m]
    }

    /// The nodes the move occupies, ascending: its two ends for a wire, one
    /// per layer of its stack for a via, and one for an access.
    pub fn nodes_of(&self, m: usize) -> &[usize] {
        &self.move_nodes[self.move_at[m]..self.move_at[m + 1]]
    }

    /// The ends of the move, ascending: both nodes of a wire, the bottom and
    /// top nodes of a via. For an access, both entries name its attachment node.
    pub fn ends_of(&self, m: usize) -> [usize; 2] {
        self.ends[m]
    }

    /// The end of the move across from `node`, or `None` if `node` is not
    /// an end.
    fn across(&self, m: usize, node: usize) -> Option<usize> {
        let ends = self.ends[m];
        (ends[0] != ends[1] && ends.contains(&node)).then(|| ends[0] ^ ends[1] ^ node)
    }

    /// The moves at a node, ascending.
    pub fn moves_at(&self, node: usize) -> &[usize] {
        self.node_moves.slice(node)
    }

    /// The moves a move conflicts with, ascending. A graph that derives its
    /// conflicts finds them on the first call and keeps them.
    pub fn conflicts_of(&self, m: usize) -> &[usize] {
        match &self.conflicts {
            Conflicts::Listed { different, .. } => different.slice(m),
            Conflicts::Derived { source, found } => {
                &found[m]
                    .get_or_init(|| source.neighbours(self, m))
                    .different
            }
        }
    }

    /// Moves that conflict with this move when used by the same net.
    pub fn same_net_conflicts_of(&self, m: usize) -> &[usize] {
        match &self.conflicts {
            Conflicts::Listed { same, .. } => same.as_ref().map_or(&[], |c| c.slice(m)),
            Conflicts::Derived { source, found } => {
                &found[m].get_or_init(|| source.neighbours(self, m)).same
            }
        }
    }
}

/// Settings of one run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    /// The iteration limit, from 1 to [`MAX_ITERATIONS`].
    pub max_iterations: u32,
    /// The most nodes one search may settle, from 1 to [`MAX_EXPANSIONS`].
    pub max_expansions: u32,
    /// How far each net may route beyond its guide, in coordinate units,
    /// from 0 to [`MAX_COORDINATE`].
    pub expansion: i64,
    /// The first present-use factor, from 0 to [`Options::present_max`].
    pub present_factor: u32,
    /// The factor's multiplier per iteration, from 1 to [`MAX_GROWTH`].
    pub present_growth: u32,
    /// The largest present-use factor, at most [`MAX_FACTOR`].
    pub present_max: u32,
    /// Move-history increment in multiples of the move cost (at least one),
    /// per violation and iteration, at most [`MAX_FACTOR`].
    pub history_increment: u32,
    /// History added to each node of a different-net violation per iteration,
    /// in cost units (database units for the LEF/DEF inputs router), at most
    /// [`MAX_FACTOR`].
    pub node_history_increment: u32,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            max_iterations: 50,
            max_expansions: MAX_EXPANSIONS,
            expansion: 0,
            present_factor: 1,
            present_growth: 2,
            present_max: 1_000,
            history_increment: 1,
            node_history_increment: 30,
        }
    }
}

impl Options {
    fn validate(&self) -> Result<(), DetailedError> {
        let checks = [
            (
                "max_iterations",
                (1..=MAX_ITERATIONS).contains(&self.max_iterations),
            ),
            (
                "max_expansions",
                (1..=MAX_EXPANSIONS).contains(&self.max_expansions),
            ),
            ("expansion", (0..=MAX_COORDINATE).contains(&self.expansion)),
            ("present_factor", self.present_factor <= self.present_max),
            (
                "present_growth",
                (1..=MAX_GROWTH).contains(&self.present_growth),
            ),
            ("present_max", self.present_max <= MAX_FACTOR),
            ("history_increment", self.history_increment <= MAX_FACTOR),
            (
                "node_history_increment",
                self.node_history_increment <= MAX_FACTOR,
            ),
        ];
        match checks.iter().find(|(_, valid)| !valid) {
            Some((name, _)) => Err(DetailedError::ParameterOutOfRange(name)),
            None => Ok(()),
        }
    }
}

/// A problem or an unverified rule in a routing, naming the nets it concerns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Finding {
    /// No path inside the guide joins the terminal to its net's tree, and
    /// the search settled every node it could reach.
    Inaccessible {
        /// Index of the net.
        net: usize,
        /// Index of the terminal in the net.
        terminal: usize,
    },
    /// The search settled [`Options::max_expansions`] nodes before it
    /// reached the terminal.
    SearchExhausted {
        /// Index of the net.
        net: usize,
        /// Index of the terminal in the net.
        terminal: usize,
    },
    /// Both nets use the move.
    Contested {
        /// The nets, ascending.
        nets: [usize; 2],
        /// The move.
        m: Move,
    },
    /// Moves of the two nets share the node.
    SharedNode {
        /// The nets, ascending.
        nets: [usize; 2],
        /// The node.
        node: Node,
        /// The moves, in graph order.
        moves: [Move; 2],
    },
    /// Selected metal leaves a potential plain spacing gap in its own net
    /// that the negotiation could not remove, so the run failed. Emitted by
    /// the LEF/DEF inputs router, once per net and layer.
    SameNetSpacingUnverified {
        /// Index of the net.
        net: usize,
        /// Index of the routing layer.
        layer: usize,
    },
    /// The moves conflict for the nets using them.
    Conflict {
        /// The nets, ascending. When one net uses both moves, its index
        /// appears twice.
        nets: [usize; 2],
        /// The moves, in graph order.
        moves: [Move; 2],
    },
}

/// The findings at the end of one iteration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Iteration {
    /// The iteration, from 1.
    pub iteration: u32,
    /// The terminals no search joined in this iteration.
    pub unjoined: usize,
    /// The pairs of moves of different nets that share a node or conflict.
    pub violations: usize,
}

/// A rectangle accepted by the LEF/DEF spacing check and drawn alongside
/// the selected moves. Edges are in twice the DEF database units.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct NotchFill {
    /// Net index in the input order.
    pub net: usize,
    /// Routing layer in graph order.
    pub layer: usize,
    /// Absolute `[x0, y0, x1, y1]` edges in doubled DBU, all even.
    pub rect: [i128; 4],
}

/// The result of a run. Each route is ascending in graph order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Routing {
    /// Whether every terminal is joined, no two nets share a node, no
    /// conflicting pair is used and, from the LEF/DEF inputs router, no net
    /// has a same-net spacing gap. If false, [`Routing::findings`] or
    /// [`Routing::dropped_findings`] says what is wrong. An unverified rule
    /// does not change the search result.
    pub success: bool,
    /// The iterations run.
    pub iterations: u32,
    /// The nodes settled by all searches, summed: the work of the run.
    pub expansions: u64,
    /// The findings at the end of the first iterations, at most
    /// [`MAX_FINDINGS`] of them.
    pub history: Vec<Iteration>,
    /// The iterations beyond [`MAX_FINDINGS`].
    pub history_dropped: usize,
    /// The new moves of each net, in input order. A net whose terminal
    /// failed keeps the moves that join its other terminals.
    pub routes: Vec<Vec<Move>>,
    /// Fills accepted for these moves in the last iteration, in net order.
    pub notch_fills: Vec<NotchFill>,
    /// At most [`MAX_FINDINGS`]: first every terminal that failed, in net
    /// and terminal order, then every conflict, in move order, then, from
    /// the LEF/DEF inputs router, every same-net spacing gap, in net order.
    pub findings: Vec<Finding>,
    /// The findings beyond [`MAX_FINDINGS`].
    pub dropped_findings: usize,
    /// Sum of the wire and selected access-wire lengths, in coordinate units.
    pub wirelength: u64,
    /// The new vias of all nets: the via moves, and, from the LEF/DEF inputs
    /// router, the vias of its off-track attachments.
    pub vias: u64,
}

/// A net resolved for the search: candidate nodes by index, and its guide
/// grown by the expansion.
struct NetData {
    terminals: Vec<Vec<Tip>>,
    guide: Region,
}

/// Which moves one net's explicit guide admits, for the moves whose check
/// cost a comparison. Only looked up, so its order never reaches the output.
type Admitted = HashMap<usize, bool>;

/// The implicit guide bounds track nodes. An explicit guide constrains the
/// whole wire and each emitted terminal patch on its layer.
enum Region {
    Bounds(Rect),
    Layers(Vec<Vec<[i128; 4]>>),
}

impl Region {
    fn for_net(
        net: usize,
        spec: &Net,
        layer_count: usize,
        expansion: i64,
    ) -> Result<Self, DetailedError> {
        if spec.layer_guide.is_empty() && spec.guide.is_empty() {
            let points = spec
                .terminals
                .iter()
                .flatten()
                .map(|c| (c.node.x, c.node.y));
            let bounds = Rect::bounding(points).expect("a validated net has a candidate");
            return Ok(Self::Bounds(bounds.grown(expansion)));
        }

        let mut layers = vec![Vec::new(); layer_count];
        let add = |index, r: Rect, planes: &mut [Vec<[i128; 4]>]| {
            let edges = [r.x0, r.y0, r.x1, r.y1];
            if r.x0 > r.x1
                || r.y0 > r.y1
                || edges
                    .iter()
                    .any(|v| v.unsigned_abs() > MAX_COORDINATE as u64)
            {
                return Err(DetailedError::BadRect { net, rect: index });
            }
            let rect = edges.map(|edge| 2 * i128::from(edge));
            for plane in planes {
                plane.push(rect);
            }
            Ok(())
        };
        if spec.layer_guide.is_empty() {
            for (i, &r) in spec.guide.iter().enumerate() {
                add(i, r, &mut layers)?;
            }
        } else {
            for (i, &(layer, r)) in spec.layer_guide.iter().enumerate() {
                let plane = layers
                    .get_mut(layer)
                    .ok_or(DetailedError::BadRect { net, rect: i })?;
                add(i, r, std::slice::from_mut(plane))?;
            }
        }
        for (terminal, candidates) in spec.terminals.iter().enumerate() {
            if candidates
                .iter()
                .any(|c| !Self::contains_node(&layers, c.node))
            {
                return Err(DetailedError::CandidateOutsideGuide { net, terminal });
            }
        }
        let margin = i128::from(expansion) * 2;
        for [x0, y0, x1, y1] in layers.iter_mut().flatten() {
            *x0 -= margin;
            *y0 -= margin;
            *x1 += margin;
            *y1 += margin;
        }
        Ok(Self::Layers(layers))
    }

    fn contains_node(layers: &[Vec<[i128; 4]>], node: Node) -> bool {
        let (x, y) = (2 * i128::from(node.x), 2 * i128::from(node.y));
        layers[node.layer]
            .iter()
            .any(|r| r[0] <= x && x <= r[2] && r[1] <= y && y <= r[3])
    }

    fn contains_landing(
        &self,
        landing: &Landing,
        budget: &mut usize,
    ) -> Result<bool, DetailedError> {
        if let Self::Layers(layers) = self {
            let layer = landing.node.layer;
            let below = landing.below.iter().map(|&patch| (layer - 1, patch));
            for (layer, patch) in landing
                .shapes
                .iter()
                .map(|&patch| (layer, patch))
                .chain(below)
            {
                if !super::coverage::covers(&layers[layer], patch, budget)
                    .ok_or(DetailedError::TooManyGuideChecks)?
                {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    fn contains_move(
        &self,
        graph: &Graph,
        m: usize,
        next: usize,
        budget: &mut usize,
    ) -> Result<bool, DetailedError> {
        let layers = match self {
            Self::Layers(layers) => layers,
            Self::Bounds(bounds) => {
                let (x, y) = graph.coords[next];
                return Ok(bounds.contains(x, y));
            }
        };
        let [a, b] = graph.ends_of(m);
        let from = graph.place(a).expect("a move endpoint");
        let to = graph.place(b).expect("a move endpoint");
        if from.layer != to.layer {
            if !graph.nodes_of(m).iter().all(|&node| {
                Self::contains_node(layers, graph.place(node).expect("a via stack node"))
            }) {
                return Ok(false);
            }
            // A reused via (cost zero) emits no metal; an abstract graph
            // knows only where a via is, not what it draws.
            let Some(Move::Via { via, x, y }) = graph.get(m) else {
                return Ok(true);
            };
            let Some(pads) = graph.via_pads.get(via).filter(|_| graph.cost[m] > 0) else {
                return Ok(true);
            };
            let (x, y) = (2 * i128::from(x), 2 * i128::from(y));
            for (layer, pads) in [from.layer, to.layer].into_iter().zip(pads) {
                for &[x0, y0, x1, y1] in pads {
                    let pad = [x + x0, y + y0, x + x1, y + y1];
                    if !super::coverage::covers(&layers[layer], pad, budget)
                        .ok_or(DetailedError::TooManyGuideChecks)?
                    {
                        return Ok(false);
                    }
                }
            }
            return Ok(true);
        }
        let wire = wire_rect(
            from,
            to,
            graph.layers[from.layer].direction,
            graph.wire_widths[from.layer],
        );
        super::coverage::covers(&layers[from.layer], wire, budget)
            .ok_or(DetailedError::TooManyGuideChecks)
    }
}

#[derive(Clone, Copy)]
struct Tip {
    node: usize,
    state: usize,
    cost: u64,
    /// Index of the physical access move, when the builder supplied one.
    attachment: Option<usize>,
}

/// Moves with a shared resource or a spacing conflict.
struct Violation {
    moves: [usize; 2],
    /// The lowest shared node, or `None` for a conflict pair.
    node: Option<usize>,
    /// The nets, ascending.
    nets: [usize; 2],
    /// The routing layer of a same-net spacing gap, `None` for a conflict.
    gap: Option<usize>,
}

/// Route every net. A bad graph, net or option is an error; a net that
/// cannot be joined is a [`Finding`] in the result.
pub fn route(graph: &Graph, nets: &[Net], options: &Options) -> Result<Routing, DetailedError> {
    route_checked(graph, nets, options, &mut |_| Ok(SpacingCheck::default()))
}

/// A same-net gap: net, routing layer and the two graph moves that bound
/// it. A gap against fixed metal repeats the move on its routed side.
pub(super) type Gap = (usize, usize, usize, usize);

#[derive(Default)]
pub(super) struct SpacingCheck {
    pub gaps: BTreeSet<Gap>,
    pub fills: Vec<NotchFill>,
}

/// Check all selected routes together, once per iteration. A fill can
/// change the spacing required beside another net's selected metal.
type GapCheck<'a> = dyn FnMut(&[Vec<usize>]) -> Result<SpacingCheck, DetailedError> + 'a;

/// [`route`], with the gaps `gaps` finds counted as violations: they are
/// negotiated away like conflicts, and a run that ends with one fails.
pub(super) fn route_checked(
    graph: &Graph,
    nets: &[Net],
    options: &Options,
    gaps: &mut GapCheck<'_>,
) -> Result<Routing, DetailedError> {
    let limits = (MAX_HELD_CONFLICTS, MAX_HELD_CONFLICT_PROBES);
    route_within(graph, nets, options, limits, gaps)
}

/// [`route_checked`] with the limits on derived conflict entries and probes.
fn route_within(
    graph: &Graph,
    nets: &[Net],
    options: &Options,
    limits: (usize, usize),
    gaps: &mut GapCheck<'_>,
) -> Result<Routing, DetailedError> {
    options.validate()?;
    let mut guide_budget = MAX_GUIDE_CHECKS;
    let nets = prepare(graph, nets, options.expansion, &mut guide_budget)?;
    // Per net, the moves its explicit guide has already been compared with.
    let mut admitted: Vec<Admitted> = nets.iter().map(|_| Admitted::new()).collect();
    let moves = graph.move_count();
    let mut users: Vec<Vec<usize>> = vec![Vec::new(); moves];
    // For each move, the uses that routes make of the moves it conflicts with.
    let mut pressure = vec![0u32; moves];
    let mut held = Held::new(graph, limits.0, limits.1);
    let mut history = vec![0u128; moves];
    let mut node_history = vec![0u128; graph.node_count()];
    let mut routes: Vec<Vec<usize>> = vec![Vec::new(); nets.len()];
    let mut failures: Vec<Finding> = Vec::new();
    let mut search = Search::new(graph.contacts.len());
    let min_wire = graph
        .layers
        .iter()
        .map(|layer| u64::from(layer.wire_cost))
        .min()
        .expect("a graph has a layer");
    let mut expansions = 0u64;
    let mut iterations = 0u32;
    let mut present = u128::from(options.present_factor);
    let mut trace: Vec<Iteration> = Vec::new();
    let mut history_dropped = 0;
    let (violations, notch_fills) = loop {
        iterations += 1;
        failures.clear();
        for net in 0..nets.len() {
            let route = &mut routes[net];
            for &m in route.iter() {
                let at = users[m]
                    .iter()
                    .position(|&other| other == net)
                    .expect("the net uses the move");
                users[m].swap_remove(at);
                for &other in graph.conflicts_of(m) {
                    pressure[other] -= 1;
                }
            }
            route.clear();
            let mut ctx = Ctx {
                users: &users,
                pressure: &pressure,
                history: &history,
                node_history: &node_history,
                present,
                guide: &nets[net].guide,
                guide_budget: &mut guide_budget,
                admitted: &mut admitted[net],
                net,
                min_wire,
                max_expansions: options.max_expansions,
            };
            search.connect(
                graph,
                &nets[net],
                &mut ctx,
                route,
                &mut failures,
                &mut expansions,
            )?;
            for &m in route.iter() {
                held.charge(graph, m)?;
                users[m].push(net);
                for &other in graph.conflicts_of(m) {
                    pressure[other] += 1;
                }
            }
        }
        let mut violations = find_violations(graph, &users);
        let spacing = gaps(&routes)?;
        violations.extend(
            spacing
                .gaps
                .into_iter()
                .map(|(net, layer, a, b)| Violation {
                    moves: [a, b],
                    node: None,
                    nets: [net, net],
                    gap: Some(layer),
                }),
        );
        if trace.len() == MAX_FINDINGS {
            history_dropped += 1;
        } else {
            trace.push(Iteration {
                iteration: iterations,
                unjoined: failures.len(),
                violations: violations.len(),
            });
        }
        if violations.is_empty() || iterations == options.max_iterations {
            break (violations, spacing.fills);
        }
        let increment = u128::from(options.history_increment);
        let node_increment = u128::from(options.node_history_increment);
        for violation in &violations {
            if violation.nets[0] == violation.nets[1] {
                let side = (iterations % 2) as usize;
                let m = violation.moves[side];
                history[m] += increment * u128::from(graph.cost(m)).max(1);
            } else {
                for m in violation.moves {
                    history[m] += increment * u128::from(graph.cost(m)).max(1);
                }
                let mut touched: Vec<usize> = match violation.node {
                    Some(node) => vec![node],
                    None => violation
                        .moves
                        .iter()
                        .flat_map(|&m| graph.nodes_of(m).iter().copied())
                        .collect(),
                };
                touched.sort_unstable();
                touched.dedup();
                for node in touched {
                    node_history[node] += node_increment;
                }
            }
        }
        present = present
            .saturating_mul(u128::from(options.present_growth))
            .min(u128::from(options.present_max));
    };
    // Many pairs of moves can bound gaps of one net on one layer.
    let mut gapped = HashSet::new();
    let findings: Vec<Finding> = failures
        .into_iter()
        .chain(
            violations
                .iter()
                .filter(|v| v.gap.is_none_or(|layer| gapped.insert((v.nets[0], layer))))
                .map(|violation| finding_of(graph, violation)),
        )
        .collect();
    let mut routing = report(
        graph,
        routes,
        findings,
        iterations,
        expansions,
        trace,
        history_dropped,
    );
    routing.notch_fills = notch_fills;
    Ok(routing)
}

/// Check the nets, resolve their candidates to node indices and grow their
/// guides.
fn prepare(
    graph: &Graph,
    nets: &[Net],
    expansion: i64,
    guide_budget: &mut usize,
) -> Result<Vec<NetData>, DetailedError> {
    use DetailedError::*;
    if nets.len() > MAX_NETS {
        return Err(TooManyNets);
    }
    let mut total = 0usize;
    let mut prepared = Vec::with_capacity(nets.len());
    for (net, spec) in nets.iter().enumerate() {
        if spec.terminals.is_empty() {
            return Err(EmptyNet { net });
        }
        total += spec.terminals.len();
        if total > MAX_TERMINALS {
            return Err(TooManyTerminals);
        }
        let mut terminals = Vec::with_capacity(spec.terminals.len());
        for (terminal, candidates) in spec.terminals.iter().enumerate() {
            if candidates.is_empty() {
                return Err(EmptyTerminal { net, terminal });
            }
            if candidates.len() > MAX_CANDIDATES {
                return Err(TooManyCandidates { net, terminal });
            }
            let list = candidates
                .iter()
                .enumerate()
                .map(|(index, candidate)| {
                    if candidate.cost > MAX_FACTOR {
                        return Err(CandidateCostOutOfRange { net, terminal });
                    }
                    let node = graph
                        .index(candidate.node)
                        .ok_or(NoSuchNode { net, terminal })?;
                    let attachment = if graph.landings.is_empty() {
                        None
                    } else {
                        let m = Move::Access(AccessId {
                            net,
                            terminal,
                            candidate: index,
                        });
                        let index = graph
                            .move_index(m)
                            .filter(|&m| graph.nodes_of(m) == [node])
                            .ok_or(NoSuchMove(m))?;
                        Some(index)
                    };
                    Ok(Tip {
                        node,
                        state: attachment.map_or(node, |m| graph.contacts.at(m, node)),
                        cost: u64::from(candidate.cost) + attachment.map_or(0, |m| graph.cost(m)),
                        attachment,
                    })
                })
                .collect::<Result<Vec<_>, DetailedError>>()?;
            terminals.push(list);
        }
        let guide = Region::for_net(net, spec, graph.layers.len(), expansion)?;
        for list in &mut terminals {
            let mut kept = Vec::with_capacity(list.len());
            for tip in list.drain(..) {
                if let Some(m) = tip.attachment {
                    let landing = graph.landing(m).expect("a physical access move");
                    if graph.is_blocked_for(m, net)
                        || !guide.contains_landing(landing, guide_budget)?
                    {
                        continue;
                    }
                }
                kept.push(tip);
            }
            *list = kept;
        }
        prepared.push(NetData { terminals, guide });
    }
    Ok(prepared)
}

/// Whether some net of `a` differs from some net of `b`.
fn contend(a: &[usize], b: &[usize]) -> bool {
    a.iter().any(|&x| b.iter().any(|&y| x != y))
}

/// Two nets that differ, one from each list: the lowest of `a` that has a
/// different net in `b`, and the lowest such net of `b`. Ascending.
fn nets_of(a: &[usize], b: &[usize]) -> [usize; 2] {
    let (x, y) = a
        .iter()
        .flat_map(|&x| b.iter().map(move |&y| (x, y)))
        .find(|&(x, y)| x != y)
        .expect("the lists contend");
    let mut nets = [x, y];
    nets.sort_unstable();
    nets
}

/// Pairs of moves with shared resources or spacing violations. A
/// different-net pair sharing a node takes precedence over its spacing
/// conflict. A same-net pair is checked independently.
fn find_violations(graph: &Graph, users: &[Vec<usize>]) -> Vec<Violation> {
    let mut out = Vec::new();
    for m in 0..graph.move_count() {
        let a = &users[m];
        if a.is_empty() {
            continue;
        }
        if a.len() >= 2 {
            let mut sorted = a.clone();
            sorted.sort_unstable();
            let [low, next, ..] = sorted.as_slice() else {
                unreachable!("two users or more")
            };
            out.push(Violation {
                moves: [m, m],
                node: Some(graph.nodes_of(m)[0]),
                nets: [*low, *next],
                gap: None,
            });
        }
        let mut pairs: Vec<(usize, u8, usize)> = Vec::new();
        for &node in graph.nodes_of(m) {
            for &other in graph.moves_at(node) {
                if other > m && contend(a, &users[other]) {
                    pairs.push((other, 0, node));
                }
            }
        }
        for &other in graph.conflicts_of(m) {
            if other > m && contend(a, &users[other]) {
                pairs.push((other, 1, 0));
            }
        }
        pairs.sort_unstable();
        pairs.dedup_by_key(|pair| pair.0);
        for (other, kind, node) in pairs {
            out.push(Violation {
                moves: [m, other],
                node: (kind == 0).then_some(node),
                nets: nets_of(a, &users[other]),
                gap: None,
            });
        }
        for &other in graph.same_net_conflicts_of(m) {
            if other > m {
                // At the end of a pass, users are in ascending net order.
                if let Some(&net) = a.iter().find(|net| users[other].binary_search(net).is_ok()) {
                    out.push(Violation {
                        moves: [m, other],
                        node: None,
                        nets: [net, net],
                        gap: None,
                    });
                }
            }
        }
    }
    out
}

fn report(
    graph: &Graph,
    routes: Vec<Vec<usize>>,
    mut findings: Vec<Finding>,
    iterations: u32,
    expansions: u64,
    history: Vec<Iteration>,
    history_dropped: usize,
) -> Routing {
    let dropped = findings.len().saturating_sub(MAX_FINDINGS);
    findings.truncate(MAX_FINDINGS);
    let (mut wirelength, mut vias) = (0u64, 0u64);
    let routes = routes
        .into_iter()
        .map(|route| {
            route
                .into_iter()
                .filter_map(|index| {
                    let m = graph.get(index).expect("a move of the graph");
                    match m {
                        Move::Wire { from, to } => {
                            wirelength +=
                                (from.x - to.x).unsigned_abs() + (from.y - to.y).unsigned_abs();
                        }
                        Move::Via { .. } if graph.cost(index) == 0 => return None,
                        Move::Via { .. } => vias += 1,
                        Move::Access(_) => wirelength += graph.cost(index),
                    }
                    Some(m)
                })
                .collect()
        })
        .collect();
    Routing {
        success: findings.is_empty() && dropped == 0,
        iterations,
        expansions,
        history,
        history_dropped,
        routes,
        findings,
        notch_fills: Vec::new(),
        dropped_findings: dropped,
        wirelength,
        vias,
    }
}

/// The finding for a violation.
fn finding_of(graph: &Graph, violation: &Violation) -> Finding {
    if let Some(layer) = violation.gap {
        let net = violation.nets[0];
        return Finding::SameNetSpacingUnverified { net, layer };
    }
    let [a, b] = violation
        .moves
        .map(|m| graph.get(m).expect("a move of the graph"));
    let nets = violation.nets;
    match violation.node {
        Some(_) if a == b => Finding::Contested { nets, m: a },
        Some(node) => Finding::SharedNode {
            nets,
            node: graph.place(node).expect("a node of the graph"),
            moves: [a, b],
        },
        None => Finding::Conflict {
            nets,
            moves: [a, b],
        },
    }
}

/// What a search runs against: the routes of the other nets, the history
/// and the limits of one net.
struct Ctx<'a> {
    users: &'a [Vec<usize>],
    pressure: &'a [u32],
    history: &'a [u128],
    node_history: &'a [u128],
    present: u128,
    guide: &'a Region,
    guide_budget: &'a mut usize,
    admitted: &'a mut Admitted,
    net: usize,
    min_wire: u64,
    max_expansions: u32,
}

impl Ctx<'_> {
    /// Whether the guide admits the move `m` towards the node `next`.
    fn admits(&mut self, graph: &Graph, m: usize, next: usize) -> Result<bool, DetailedError> {
        // Under explicit guides the answer is the same towards either end.
        // Under bounds it depends on `next`, and costs no comparison.
        if let Some(&answer) = self.admitted.get(&m) {
            return Ok(answer);
        }
        let before = *self.guide_budget;
        let answer = self
            .guide
            .contains_move(graph, m, next, self.guide_budget)?;
        if *self.guide_budget < before {
            self.admitted.insert(m, answer);
        }
        Ok(answer)
    }

    /// The moves of other nets at the nodes of `m` and in conflict with it.
    /// The net being routed holds no move yet, so every use counted in
    /// `pressure` is another net's.
    fn contention(&self, graph: &Graph, m: usize) -> u128 {
        let at_nodes = graph
            .nodes_of(m)
            .iter()
            .flat_map(|&node| graph.moves_at(node).iter().copied());
        other_users(self.users, at_nodes, self.net) + u128::from(self.pressure[m])
    }

    fn move_cost(&self, graph: &Graph, m: usize, cost: u128) -> Result<u128, DetailedError> {
        let nodes = graph.nodes_of(m);
        let base =
            cost + self.history[m] + nodes.iter().map(|&n| self.node_history[n]).sum::<u128>();
        let pressure = self.present * self.contention(graph, m);
        base.max(1)
            .checked_mul(pressure)
            .and_then(|penalty| base.checked_add(penalty))
            .ok_or(DetailedError::CostOverflow)
    }

    fn attachment_cost(&self, graph: &Graph, tip: Tip) -> Result<u128, DetailedError> {
        let base = u128::from(tip.cost);
        tip.attachment
            .map_or(Ok(base), |m| self.move_cost(graph, m, base))
    }
}

/// The tree of a net while its terminals are joined.
struct Tree {
    /// The contact states at the ends of routed moves, where a branch may leave at no
    /// cost.
    nodes: Vec<usize>,
    /// Whether each terminal is joined.
    joined: Vec<bool>,
}

enum Outcome {
    /// The moves of the path and the node it starts from.
    Found(Vec<usize>, usize),
    Inaccessible,
    Exhausted,
}

/// Where a reached node came from, including the access move at either
/// end of a path when the builder supplied physical terminal geometry.
#[derive(Clone, Copy)]
enum Previous {
    Source(Option<usize>),
    Step(usize, Option<usize>),
}

/// Scratch space per contact state, reused between searches using stamps.
/// The final index is the sink; reaching it means reaching a wanted contact.
struct Search {
    cost: Vec<u128>,
    from: Vec<Previous>,
    seen: Vec<u64>,
    closed: Vec<u64>,
    /// Matches the stamp for a candidate of the wanted terminal.
    wanted: Vec<u64>,
    /// The access cost that goes with `wanted`.
    access: Vec<u128>,
    attachment: Vec<Option<usize>>,
    queue: BinaryHeap<Reverse<(u128, usize)>>,
    stamp: u64,
}

impl Search {
    fn new(states: usize) -> Self {
        let size = states + 1;
        Self {
            cost: vec![0; size],
            from: vec![Previous::Source(None); size],
            seen: vec![0; size],
            closed: vec![0; size],
            wanted: vec![0; size],
            access: vec![0; size],
            attachment: vec![None; size],
            queue: BinaryHeap::new(),
            stamp: 0,
        }
    }

    /// Join every further terminal of the net to its tree, or report it.
    /// The search for a terminal starts at the tree and at the candidates
    /// of the joined terminals; a failed terminal is tried again while
    /// another one keeps joining.
    fn connect(
        &mut self,
        graph: &Graph,
        net: &NetData,
        ctx: &mut Ctx<'_>,
        route: &mut Vec<usize>,
        failures: &mut Vec<Finding>,
        expansions: &mut u64,
    ) -> Result<(), DetailedError> {
        let mut tree = Tree {
            nodes: Vec::new(),
            joined: vec![false; net.terminals.len()],
        };
        tree.joined[0] = true;
        let mut pending: Vec<usize> = (1..net.terminals.len()).collect();
        // Each failed terminal, with whether its last search was cut short.
        let mut failed: Vec<(usize, bool)> = Vec::new();
        loop {
            let mut progress = false;
            failed.clear();
            for terminal in pending.drain(..) {
                match self.search(graph, &tree, net, terminal, ctx, expansions)? {
                    Outcome::Found(path, start) => {
                        if path.is_empty() {
                            tree.nodes.push(start);
                        }
                        tree.nodes.extend(
                            path.iter()
                                .flat_map(|&m| graph.ends_of(m).map(|n| graph.contacts.at(m, n))),
                        );
                        route.extend_from_slice(&path);
                        tree.joined[terminal] = true;
                        progress = true;
                    }
                    Outcome::Inaccessible => failed.push((terminal, false)),
                    Outcome::Exhausted => failed.push((terminal, true)),
                }
            }
            if !progress || failed.is_empty() {
                break;
            }
            pending = failed.iter().map(|&(terminal, _)| terminal).collect();
        }
        for &(terminal, exhausted) in &failed {
            failures.push(if exhausted {
                Finding::SearchExhausted {
                    net: ctx.net,
                    terminal,
                }
            } else {
                Finding::Inaccessible {
                    net: ctx.net,
                    terminal,
                }
            });
        }
        route.sort_unstable();
        route.dedup();
        Ok(())
    }

    /// Search to the cheapest wanted node, or until the queue empties or
    /// the expansion budget is spent.
    fn search(
        &mut self,
        graph: &Graph,
        tree: &Tree,
        net: &NetData,
        terminal: usize,
        ctx: &mut Ctx<'_>,
        expansions: &mut u64,
    ) -> Result<Outcome, DetailedError> {
        self.stamp += 1;
        let stamp = self.stamp;
        let sink = graph.contacts.len();
        self.queue.clear();
        let targets = &net.terminals[terminal];
        if targets.is_empty() {
            return Ok(Outcome::Inaccessible);
        }
        for &tip in targets {
            let access = ctx.attachment_cost(graph, tip)?;
            for state in graph.contacts.joined(tip.state) {
                if self.wanted[state] != stamp || access < self.access[state] {
                    self.wanted[state] = stamp;
                    self.access[state] = access;
                    self.attachment[state] = tip.attachment;
                }
            }
        }
        for &node in &tree.nodes {
            self.enter(graph, node, 0, Previous::Source(None), targets, ctx)?;
        }
        for (list, joined) in net.terminals.iter().zip(&tree.joined) {
            if *joined {
                for &tip in list {
                    self.enter(
                        graph,
                        tip.state,
                        ctx.attachment_cost(graph, tip)?,
                        Previous::Source(tip.attachment),
                        targets,
                        ctx,
                    )?;
                }
            }
        }
        let mut settled = 0u32;
        let outcome = loop {
            let Some(Reverse((_, at))) = self.queue.pop() else {
                break Outcome::Inaccessible;
            };
            if self.closed[at] == stamp {
                continue;
            }
            if at == sink {
                break self.walk(sink);
            }
            if settled == ctx.max_expansions {
                break Outcome::Exhausted;
            }
            self.closed[at] = stamp;
            settled += 1;
            let from = self.cost[at];
            if self.wanted[at] == stamp {
                let reach = from
                    .checked_add(self.access[at])
                    .ok_or(DetailedError::CostOverflow)?;
                self.enter(
                    graph,
                    sink,
                    reach,
                    Previous::Step(at, self.attachment[at]),
                    targets,
                    ctx,
                )?;
            }
            let node = graph.contacts.physical_node(at);
            for &m in graph.moves_at(node) {
                if graph.is_blocked_for(m, ctx.net) {
                    continue;
                }
                let Some(next) = graph.across(m, node) else {
                    continue;
                };
                if graph.contacts.join(at, graph.contacts.at(m, node))
                    && ctx.admits(graph, m, next)?
                {
                    let through = ctx.move_cost(graph, m, u128::from(graph.cost[m]))?;
                    self.enter(
                        graph,
                        graph.contacts.at(m, next),
                        from.checked_add(through)
                            .ok_or(DetailedError::CostOverflow)?,
                        Previous::Step(at, Some(m)),
                        targets,
                        ctx,
                    )?;
                }
            }
        };
        *expansions += u64::from(settled);
        Ok(outcome)
    }

    /// Offer `node` the cost `cost` from `from`, if that is an improvement.
    fn enter(
        &mut self,
        graph: &Graph,
        node: usize,
        cost: u128,
        from: Previous,
        targets: &[Tip],
        ctx: &Ctx<'_>,
    ) -> Result<(), DetailedError> {
        let stamp = self.stamp;
        if self.seen[node] != stamp || cost < self.cost[node] {
            self.seen[node] = stamp;
            self.cost[node] = cost;
            self.from[node] = from;
            let h = if node == graph.contacts.len() {
                0
            } else {
                let physical = graph.contacts.physical_node(node);
                heuristic(graph, physical, targets, ctx.min_wire)
            };
            let priority = cost.checked_add(h).ok_or(DetailedError::CostOverflow)?;
            self.queue.push(Reverse((priority, node)));
        }
        Ok(())
    }

    /// Walk back from the sink to the node the path starts from.
    fn walk(&mut self, sink: usize) -> Outcome {
        let mut path = Vec::new();
        let mut at = sink;
        loop {
            match self.from[at] {
                Previous::Source(access) => {
                    path.extend(access);
                    return Outcome::Found(path, at);
                }
                Previous::Step(previous, m) => {
                    path.extend(m);
                    at = previous;
                }
            }
        }
    }
}

/// The Manhattan distance to the cheapest wanted node, in the least wire
/// cost of the graph, plus that node's access cost. It never overestimates.
fn heuristic(graph: &Graph, node: usize, targets: &[Tip], min_wire: u64) -> u128 {
    let (x, y) = graph.coords[node];
    targets
        .iter()
        .map(|tip| {
            let (tx, ty) = graph.coords[tip.node];
            let distance = x.abs_diff(tx) + y.abs_diff(ty);
            u128::from(distance) * u128::from(min_wire) + u128::from(tip.cost)
        })
        .min()
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Wires on neighbouring tracks that share more than an end are too close.
    #[derive(Debug)]
    struct Adjacent;

    impl ConflictSource for Adjacent {
        fn neighbours(&self, graph: &Graph, m: usize) -> Neighbours {
            let wire = |m: usize| {
                graph
                    .ends_of(m)
                    .map(|n| graph.place(n).expect("a move endpoint"))
            };
            let [from, to] = wire(m);
            let different: Vec<usize> = (0..graph.move_count())
                .filter(|&other| {
                    let [a, b] = wire(other);
                    a.y.abs_diff(from.y) == 1 && a.x < to.x && from.x < b.x
                })
                .collect();
            Neighbours {
                probes: graph.move_count(),
                different,
                same: Vec::new(),
            }
        }
    }

    /// Two nets, each in its own guide, on neighbouring tracks: the guides
    /// share no node, so only a clearance conflict relates them. The second
    /// net has a further track to move to.
    fn neighbouring_nets() -> (Graph, Vec<Net>) {
        let layer = |direction, tracks: &[i64], stops: &[i64]| Layer {
            direction,
            tracks: tracks.to_vec(),
            stops: stops.to_vec(),
            wire_cost: 1,
        };
        let layers = [
            layer(Direction::Horizontal, &[0, 1, 2], &[0, 1, 2, 3]),
            layer(Direction::Vertical, &[0, 3], &[0, 1, 2]),
        ];
        let via = Via {
            name: "v".into(),
            bottom: 0,
            top: 1,
            cost: 1,
        };
        let graph = Graph::new(&layers, &[via], &[], &[]).unwrap();
        let net = |y, y1| {
            let tip = |x| {
                vec![Candidate {
                    node: Node { layer: 0, x, y },
                    cost: 0,
                }]
            };
            let mut net = Net::new(vec![tip(0), tip(3)]);
            net.guide = vec![Rect {
                x0: 0,
                y0: y,
                x1: 3,
                y1,
            }];
            net
        };
        (graph, vec![net(0, 0), net(1, 2)])
    }

    /// The graph with its conflicts listed, and with them derived.
    fn both_forms() -> (Graph, Graph, Vec<Net>) {
        let (graph, nets) = neighbouring_nets();
        let mut derived = graph.clone();
        // Vias draw nothing here: the source is asked of wires alone.
        let wires = graph.wires.len();
        derived.derive_conflicts(Arc::new(Wires(wires)));
        let pairs: Vec<_> = (0..wires)
            .flat_map(|m| {
                let found = derived.conflicts_of(m).to_vec();
                found
                    .into_iter()
                    .filter(move |&other| other > m)
                    .map(move |other| (m, other))
            })
            .map(|(a, b)| [graph.get(a).unwrap(), graph.get(b).unwrap()])
            .collect();
        let listed = Graph::new(graph.layers(), graph.vias(), &[], &pairs).unwrap();
        derived.derive_conflicts(Arc::new(Wires(wires)));
        (listed, derived, nets)
    }

    /// [`Adjacent`] over the first `.0` moves, the wires.
    #[derive(Debug)]
    struct Wires(usize);

    impl ConflictSource for Wires {
        fn neighbours(&self, graph: &Graph, m: usize) -> Neighbours {
            if m >= self.0 {
                return Neighbours::default();
            }
            let wires = Graph {
                move_count: self.0,
                ..graph.clone()
            };
            Adjacent.neighbours(&wires, m)
        }
    }

    #[test]
    fn a_derived_conflict_between_two_guides_is_negotiated_as_a_listed_one() {
        let (listed, derived, nets) = both_forms();
        let options = Options::default();
        let routing = route(&derived, &nets, &options).unwrap();
        assert!(routing.success);
        assert!(routing.history[0].violations > 0);
        // The second net left the track beside the first.
        assert!(routing.routes[1]
            .iter()
            .any(|m| matches!(m, Move::Wire { from, .. } if from.y == 2)));
        assert_eq!(routing, route(&listed, &nets, &options).unwrap());
        assert_eq!(routing, route(&derived, &nets, &options).unwrap());
    }

    /// One net whose cheap track holds two wires too close for its own cuts,
    /// and a second track that costs far more to reach than one unit of
    /// history per iteration makes up.
    #[test]
    fn a_same_net_conflict_is_priced_on_the_scale_of_move_costs() {
        let layers = [Layer {
            direction: Direction::Horizontal,
            tracks: vec![0, 1],
            stops: vec![0, 1, 2],
            wire_cost: 100,
        }];
        let at = |x, y| Node { layer: 0, x, y };
        let pair = [[0, 1], [1, 2]].map(|[a, b]| Move::Wire {
            from: at(a, 0),
            to: at(b, 0),
        });
        let mut graph = Graph::new(&layers, &[], &[], &[]).unwrap();
        graph.set_same_net_conflicts(&[pair]).unwrap();
        let tip = |x| {
            [(0, 0), (1, 1_000)]
                .map(|(y, cost)| Candidate {
                    node: at(x, y),
                    cost,
                })
                .to_vec()
        };
        let nets = [Net::new(vec![tip(0), tip(2)])];
        let routing = route(&graph, &nets, &Options::default()).unwrap();
        assert!(routing.success, "{:?}", routing.findings);
        assert!(routing.history[0].violations > 0);
    }

    #[test]
    fn the_limits_on_derived_conflicts_are_typed_errors() {
        let (listed, derived, nets) = both_forms();
        let run = |graph: &Graph, limits| {
            route_within(graph, &nets, &Options::default(), limits, &mut |_| {
                Ok(SpacingCheck::default())
            })
        };
        assert_eq!(
            run(&derived, (0, usize::MAX)).unwrap_err(),
            DetailedError::TooManyHeldConflicts
        );
        assert_eq!(
            run(&derived, (usize::MAX, 0)).unwrap_err(),
            DetailedError::TooManyConflictProbes
        );
        // A listed graph was bounded when it was made.
        assert!(run(&listed, (0, 0)).unwrap().success);
    }
}
