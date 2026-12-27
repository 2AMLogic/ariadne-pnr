//! Negotiated-congestion global routing on a capacity grid.
//!
//! The negotiation follows L. McMurchie and C. Ebeling, "PathFinder: a
//! negotiation-based performance-driven router for FPGAs", FPGA 1995. Every
//! iteration rips up and reroutes each net, and the cost of using an edge
//! combines a base cost, a penalty for present overuse and a penalty for past
//! overuse. The growing present-use factor follows V. Betz and J. Rose, "VPR:
//! a new packing, placement and routing tool for FPGA research", FPL 1997.
//! Shortest paths follow E. W. Dijkstra, "A note on two problems in connexion
//! with graphs", 1959. Only the wirelength-driven form is implemented: there
//! is no timing criticality term.
//!
//! # Model
//!
//! A [`Grid`] has `width` by `height` cells on a stack of layers. A wire edge
//! joins two neighbouring cells on one layer, along that layer's preferred
//! [`Direction`] only. A via edge joins the same cell on two adjacent layers.
//! Each edge has a capacity, in nets. Wire edges start at the capacity given
//! to [`Grid::new`] and via edges start at [`UNLIMITED`]. A capacity of zero
//! blocks an edge: no route ever uses it. A net uses an edge at most once.
//!
//! # Trees
//!
//! A net's tree starts at its first listed pin. A shortest-path search from
//! every cell of the tree built so far finds the cheapest unconnected pin, and
//! its path joins the tree, until every pin is connected. This is a heuristic:
//! the tree is not necessarily a minimum Steiner tree. A two-pin net gets a
//! cheapest path under the current costs.
//!
//! # Schedule
//!
//! The base cost `b` of an edge is 1 for a wire and the grid's via cost for a
//! via. With `h` the edge's history and `over` the overuse the edge would have
//! if this net used it, the cost of the edge is
//!
//! ```text
//! (b + h) * (1 + p * over)
//! ```
//!
//! The present-use factor `p` is [`Schedule::present_factor`] in the first
//! iteration. It is multiplied by [`Schedule::present_growth`] after each
//! iteration, up to [`Schedule::present_max`]. After each iteration, `h` grows
//! by [`Schedule::history_increment`] times the edge's overuse. An increment
//! of zero turns the history term off.
//!
//! Routing stops after the first iteration that ends with no overuse, or after
//! [`Schedule::max_iterations`]. In the second case the routes of the last
//! iteration are returned with [`Routing::converged`] false. Negotiation is a
//! heuristic: a non-converged result does not prove that no legal routing
//! exists. [`Routing::history`] holds the overuse at the end of the first
//! [`MAX_HISTORY`] iterations and [`Routing::history_dropped`] the rest.
//!
//! # Determinism
//!
//! Nets are routed in input order. Costs are exact integers. Cells are ordered
//! by layer, then `y`, then `x`: among equal costs the search settles the
//! first cell in that order, and a later path of equal cost never replaces an
//! earlier one. Nothing depends on hash order.

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::fmt;

/// The most cells, counted over all layers, that a grid may have.
pub const MAX_CELLS: usize = 1 << 20;
/// The most layers a grid may have.
pub const MAX_LAYERS: usize = 16;
/// The most nets one run accepts.
pub const MAX_NETS: usize = 100_000;
/// The most pins, counted over all nets, that one run accepts.
pub const MAX_PINS: usize = 1_000_000;
/// The largest [`Schedule::max_iterations`].
pub const MAX_ITERATIONS: u32 = 1_000;
/// The largest via cost, present-use factor and history increment.
pub const MAX_FACTOR: u32 = 1_000_000;
/// The largest [`Schedule::present_growth`].
pub const MAX_GROWTH: u32 = 16;
/// The most edges listed in [`Routing::worst_edges`].
pub const MAX_WORST_EDGES: usize = 100;
/// The most iterations listed in [`Routing::history`].
pub const MAX_HISTORY: usize = 100;
/// The capacity of a via edge until it is set: more than [`MAX_NETS`].
pub const UNLIMITED: u32 = u32::MAX;

/// The preferred direction of a layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// Wires join cells that differ in `x`.
    Horizontal,
    /// Wires join cells that differ in `y`.
    Vertical,
}

/// A cell on a layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Node {
    /// Column, from 0.
    pub x: usize,
    /// Row, from 0.
    pub y: usize,
    /// Layer, from 0 at the bottom of the stack.
    pub layer: usize,
}

/// The kind of an edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EdgeKind {
    /// To the next cell along the layer's preferred direction.
    Wire,
    /// To the same cell on the layer above.
    Via,
}

/// An edge, named by its lower end: the smaller `x`, `y` or layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Edge {
    /// The lower end of the edge.
    pub from: Node,
    /// Whether the edge is a wire or a via.
    pub kind: EdgeKind,
}

/// Why a grid or a run was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RouteError {
    /// A dimension or the layer count is zero.
    EmptyGrid,
    /// The grid exceeds [`MAX_LAYERS`] or [`MAX_CELLS`].
    GridTooLarge,
    /// A grid or schedule parameter is outside its stated range.
    ParameterOutOfRange(&'static str),
    /// The grid has no such edge.
    NoSuchEdge(Edge),
    /// The run exceeds [`MAX_NETS`].
    TooManyNets,
    /// The run exceeds [`MAX_PINS`].
    TooManyPins,
    /// A net lists no pin.
    EmptyNet {
        /// Index of the net.
        net: usize,
    },
    /// A pin lies outside the grid.
    PinOutsideGrid {
        /// Index of the net.
        net: usize,
        /// Index of the pin in the net.
        pin: usize,
    },
    /// No path of positive-capacity edges joins the pin to the net's first.
    UnreachablePin {
        /// Index of the net.
        net: usize,
        /// Index of the pin in the net.
        pin: usize,
    },
}

impl fmt::Display for RouteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyGrid => write!(f, "the grid has a zero dimension or no layer"),
            Self::GridTooLarge => write!(
                f,
                "the grid exceeds {MAX_LAYERS} layers or {MAX_CELLS} cells"
            ),
            Self::ParameterOutOfRange(name) => write!(f, "`{name}` is out of range"),
            Self::NoSuchEdge(edge) => write!(f, "the grid has no edge {edge:?}"),
            Self::TooManyNets => write!(f, "more than {MAX_NETS} nets"),
            Self::TooManyPins => write!(f, "more than {MAX_PINS} pins"),
            Self::EmptyNet { net } => write!(f, "net {net} has no pin"),
            Self::PinOutsideGrid { net, pin } => {
                write!(f, "pin {pin} of net {net} is outside the grid")
            }
            Self::UnreachablePin { net, pin } => {
                write!(f, "pin {pin} of net {net} is unreachable")
            }
        }
    }
}

impl std::error::Error for RouteError {}

/// A routing grid and the capacity of each of its edges.
#[derive(Debug, Clone, PartialEq)]
pub struct Grid {
    width: usize,
    height: usize,
    layers: Vec<Direction>,
    via_cost: u32,
    /// Indexed by [`Grid::edge_index`]; slots with no edge are never read.
    capacity: Vec<u32>,
}

impl Grid {
    /// A grid with one layer per entry of `layers`, bottom first. Every wire
    /// edge gets `wire_capacity` and every via edge [`UNLIMITED`]. `via_cost`
    /// is the base cost of a via, in wire edges, from 1 to [`MAX_FACTOR`].
    pub fn new(
        width: usize,
        height: usize,
        layers: &[Direction],
        via_cost: u32,
        wire_capacity: u32,
    ) -> Result<Self, RouteError> {
        if width == 0 || height == 0 || layers.is_empty() {
            return Err(RouteError::EmptyGrid);
        }
        let cells = width
            .checked_mul(height)
            .and_then(|area| area.checked_mul(layers.len()))
            .filter(|&cells| cells <= MAX_CELLS && layers.len() <= MAX_LAYERS)
            .ok_or(RouteError::GridTooLarge)?;
        if !(1..=MAX_FACTOR).contains(&via_cost) {
            return Err(RouteError::ParameterOutOfRange("via_cost"));
        }
        let capacity = [wire_capacity, UNLIMITED].repeat(cells);
        Ok(Self {
            width,
            height,
            layers: layers.to_vec(),
            via_cost,
            capacity,
        })
    }

    /// Set the capacity of one edge.
    pub fn set_capacity(&mut self, edge: Edge, capacity: u32) -> Result<(), RouteError> {
        let index = self.find_edge(edge).ok_or(RouteError::NoSuchEdge(edge))?;
        self.capacity[index] = capacity;
        Ok(())
    }

    /// The capacity of an edge, or `None` if the grid has no such edge.
    pub fn capacity(&self, edge: Edge) -> Option<u32> {
        self.find_edge(edge).map(|index| self.capacity[index])
    }

    /// The preferred direction of a layer, or `None` outside the stack.
    pub fn direction(&self, layer: usize) -> Option<Direction> {
        self.layers.get(layer).copied()
    }

    /// The number of layers.
    pub fn layer_count(&self) -> usize {
        self.layers.len()
    }

    pub(super) fn contains(&self, node: Node) -> bool {
        node.x < self.width && node.y < self.height && node.layer < self.layers.len()
    }

    fn cells(&self) -> usize {
        self.capacity.len() / 2
    }

    fn index(&self, node: Node) -> usize {
        (node.layer * self.height + node.y) * self.width + node.x
    }

    fn node(&self, index: usize) -> Node {
        let area = self.width * self.height;
        Node {
            x: index % self.width,
            y: index % area / self.width,
            layer: index / area,
        }
    }

    fn edge_index(lower: usize, kind: EdgeKind) -> usize {
        2 * lower + usize::from(kind == EdgeKind::Via)
    }

    fn edge(&self, index: usize) -> Edge {
        Edge {
            from: self.node(index / 2),
            kind: if index.is_multiple_of(2) {
                EdgeKind::Wire
            } else {
                EdgeKind::Via
            },
        }
    }

    /// The far endpoint when both cells of this edge belong to the grid.
    pub(super) fn edge_end(&self, edge: Edge) -> Option<Node> {
        let mut end = edge.from;
        if !self.contains(end) {
            return None;
        }
        match edge.kind {
            EdgeKind::Via => end.layer += 1,
            EdgeKind::Wire => match self.layers[end.layer] {
                Direction::Horizontal => end.x += 1,
                Direction::Vertical => end.y += 1,
            },
        }
        self.contains(end).then_some(end)
    }

    fn find_edge(&self, edge: Edge) -> Option<usize> {
        self.edge_end(edge)?;
        Some(Self::edge_index(self.index(edge.from), edge.kind))
    }

    /// The neighbours of a cell, each with the index of the joining edge.
    fn neighbours(&self, index: usize) -> impl Iterator<Item = (usize, usize)> {
        let node = self.node(index);
        let (position, length, stride) = match self.layers[node.layer] {
            Direction::Horizontal => (node.x, self.width, 1),
            Direction::Vertical => (node.y, self.height, self.width),
        };
        let area = self.width * self.height;
        let wire = EdgeKind::Wire;
        let via = EdgeKind::Via;
        [
            (position > 0).then(|| (index - stride, Self::edge_index(index - stride, wire))),
            (position + 1 < length).then(|| (index + stride, Self::edge_index(index, wire))),
            (node.layer > 0).then(|| (index - area, Self::edge_index(index - area, via))),
            (node.layer + 1 < self.layers.len())
                .then(|| (index + area, Self::edge_index(index, via))),
        ]
        .into_iter()
        .flatten()
    }
}

/// The negotiation schedule. See the [module documentation](self).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Schedule {
    /// The iteration limit, from 1 to [`MAX_ITERATIONS`].
    pub max_iterations: u32,
    /// The first present-use factor, from 0 to [`Schedule::present_max`].
    pub present_factor: u32,
    /// The factor's multiplier per iteration, from 1 to [`MAX_GROWTH`].
    pub present_growth: u32,
    /// The largest present-use factor, at most [`MAX_FACTOR`].
    pub present_max: u32,
    /// History added per unit of overuse and iteration, at most
    /// [`MAX_FACTOR`].
    pub history_increment: u32,
}

impl Default for Schedule {
    fn default() -> Self {
        Self {
            max_iterations: 50,
            present_factor: 1,
            present_growth: 2,
            present_max: 1_000,
            history_increment: 1,
        }
    }
}

impl Schedule {
    fn validate(&self) -> Result<(), RouteError> {
        let checks = [
            (
                "max_iterations",
                (1..=MAX_ITERATIONS).contains(&self.max_iterations),
            ),
            ("present_factor", self.present_factor <= self.present_max),
            (
                "present_growth",
                (1..=MAX_GROWTH).contains(&self.present_growth),
            ),
            ("present_max", self.present_max <= MAX_FACTOR),
            ("history_increment", self.history_increment <= MAX_FACTOR),
        ];
        match checks.iter().find(|(_, valid)| !valid) {
            Some((name, _)) => Err(RouteError::ParameterOutOfRange(name)),
            None => Ok(()),
        }
    }
}

/// The number of nets on an edge, with the edge's capacity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EdgeUse {
    /// The edge.
    pub edge: Edge,
    /// The number of nets that use it.
    pub usage: u32,
    /// Its capacity.
    pub capacity: u32,
}

impl EdgeUse {
    /// The nets in excess of the capacity.
    pub fn overuse(&self) -> u32 {
        self.usage.saturating_sub(self.capacity)
    }
}

/// The overuse at the end of one iteration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Iteration {
    /// The iteration, from 1.
    pub iteration: u32,
    /// The number of overused edges.
    pub overused_edges: usize,
    /// The sum of the overuse of all edges.
    pub total_overuse: u64,
}

/// The result of a run. Edge lists are ordered by the lower end's layer, `y`
/// and `x`, a wire before a via, except [`Routing::worst_edges`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Routing {
    /// Whether the last iteration ended with no overuse. If false, the routes
    /// exceed some capacity and the nets are not legally routed.
    pub converged: bool,
    /// The iterations run.
    pub iterations: u32,
    /// The tree of each net, in input order.
    pub routes: Vec<Vec<Edge>>,
    /// Every edge that some net uses.
    pub edge_use: Vec<EdgeUse>,
    /// The sum of the overuse of all edges.
    pub total_overuse: u64,
    /// The number of overused edges.
    pub overused_edges: usize,
    /// At most [`MAX_WORST_EDGES`] overused edges, largest overuse first and
    /// then in edge order.
    pub worst_edges: Vec<EdgeUse>,
    /// The overuse at the end of the first iterations, at most
    /// [`MAX_HISTORY`] of them.
    pub history: Vec<Iteration>,
    /// The iterations beyond [`MAX_HISTORY`].
    pub history_dropped: usize,
    /// Wire edges summed over all nets, in grid steps.
    pub wirelength: u64,
    /// Via edges summed over all nets.
    pub vias: u64,
}

/// Route every net, given as a list of pin cells. Pins that share a cell are
/// joined without any edge.
pub fn route(grid: &Grid, nets: &[Vec<Node>], schedule: &Schedule) -> Result<Routing, RouteError> {
    schedule.validate()?;
    let pins = validate_nets(grid, nets)?;
    let mut usage = vec![0u32; grid.capacity.len()];
    let mut history = vec![0u64; grid.capacity.len()];
    let mut routes: Vec<Vec<usize>> = vec![Vec::new(); nets.len()];
    let mut search = Search::new(grid.cells());
    let mut present = schedule.present_factor;
    let mut iterations = 0;
    let mut trace: Vec<Iteration> = Vec::new();
    let mut history_dropped = 0;
    loop {
        iterations += 1;
        for (net, route) in routes.iter_mut().enumerate() {
            for &edge in route.iter() {
                usage[edge] -= 1;
            }
            let costs = Costs {
                usage: &usage,
                history: &history,
                present,
            };
            *route = search
                .tree(grid, &pins[net], &costs)
                .map_err(|pin| RouteError::UnreachablePin { net, pin })?;
            for &edge in route.iter() {
                usage[edge] += 1;
            }
        }
        let mut overused = false;
        let (mut edges, mut total) = (0usize, 0u64);
        for (edge, (&used, &capacity)) in usage.iter().zip(&grid.capacity).enumerate() {
            if used > capacity {
                overused = true;
                edges += 1;
                total += u64::from(used - capacity);
                history[edge] += u64::from(schedule.history_increment) * u64::from(used - capacity);
            }
        }
        if trace.len() == MAX_HISTORY {
            history_dropped += 1;
        } else {
            trace.push(Iteration {
                iteration: iterations,
                overused_edges: edges,
                total_overuse: total,
            });
        }
        if !overused || iterations == schedule.max_iterations {
            break;
        }
        present = present
            .saturating_mul(schedule.present_growth)
            .min(schedule.present_max);
    }
    Ok(report(
        grid,
        &routes,
        &usage,
        iterations,
        trace,
        history_dropped,
    ))
}

/// Check the nets and return the cell index of every pin.
fn validate_nets(grid: &Grid, nets: &[Vec<Node>]) -> Result<Vec<Vec<usize>>, RouteError> {
    if nets.len() > MAX_NETS {
        return Err(RouteError::TooManyNets);
    }
    let mut total = 0usize;
    for pins in nets {
        total = total.saturating_add(pins.len());
    }
    if total > MAX_PINS {
        return Err(RouteError::TooManyPins);
    }
    nets.iter()
        .enumerate()
        .map(|(net, pins)| {
            if pins.is_empty() {
                return Err(RouteError::EmptyNet { net });
            }
            pins.iter()
                .enumerate()
                .map(|(pin, &node)| {
                    if grid.contains(node) {
                        Ok(grid.index(node))
                    } else {
                        Err(RouteError::PinOutsideGrid { net, pin })
                    }
                })
                .collect()
        })
        .collect()
}

fn report(
    grid: &Grid,
    routes: &[Vec<usize>],
    usage: &[u32],
    iterations: u32,
    history: Vec<Iteration>,
    history_dropped: usize,
) -> Routing {
    let edge_use: Vec<EdgeUse> = usage
        .iter()
        .enumerate()
        .filter(|(_, &used)| used > 0)
        .map(|(index, &used)| EdgeUse {
            edge: grid.edge(index),
            usage: used,
            capacity: grid.capacity[index],
        })
        .collect();
    let mut worst_edges: Vec<EdgeUse> = edge_use
        .iter()
        .filter(|edge| edge.overuse() > 0)
        .copied()
        .collect();
    let overused_edges = worst_edges.len();
    let total_overuse = worst_edges
        .iter()
        .map(|edge| u64::from(edge.overuse()))
        .sum();
    // A stable sort keeps equal overuse in edge order.
    worst_edges.sort_by_key(|edge| Reverse(edge.overuse()));
    worst_edges.truncate(MAX_WORST_EDGES);
    let count = |parity| {
        routes
            .iter()
            .flatten()
            .filter(|&&edge| edge % 2 == parity)
            .count() as u64
    };
    Routing {
        converged: overused_edges == 0,
        iterations,
        routes: routes
            .iter()
            .map(|route| route.iter().map(|&index| grid.edge(index)).collect())
            .collect(),
        edge_use,
        total_overuse,
        overused_edges,
        worst_edges,
        history,
        history_dropped,
        wirelength: count(0),
        vias: count(1),
    }
}

/// What the cost of an edge depends on, besides the grid.
struct Costs<'a> {
    usage: &'a [u32],
    history: &'a [u64],
    present: u32,
}

impl Costs<'_> {
    /// The cost of adding one net to an edge of positive capacity. Within the
    /// stated limits a term is below 2^64 and a path far below 2^128.
    fn of(&self, grid: &Grid, edge: usize) -> u128 {
        let base = if edge.is_multiple_of(2) {
            1
        } else {
            grid.via_cost
        };
        let over = (u64::from(self.usage[edge]) + 1).saturating_sub(grid.capacity[edge].into());
        (u128::from(base) + u128::from(self.history[edge]))
            * (1 + u128::from(self.present) * u128::from(over))
    }
}

/// Scratch space for the searches, reused between them. A per-cell entry is
/// current only if its stamp matches, so that nothing is cleared per search.
struct Search {
    cost: Vec<u128>,
    /// The previous cell and the edge from it; `None` on the tree.
    from: Vec<Option<(usize, usize)>>,
    seen: Vec<u64>,
    /// Matches `net` for a pin of the current net not yet on its tree.
    wanted: Vec<u64>,
    queue: BinaryHeap<Reverse<(u128, usize)>>,
    search: u64,
    net: u64,
}

impl Search {
    fn new(cells: usize) -> Self {
        Self {
            cost: vec![0; cells],
            from: vec![None; cells],
            seen: vec![0; cells],
            wanted: vec![0; cells],
            queue: BinaryHeap::new(),
            search: 0,
            net: 0,
        }
    }

    /// The edges of a tree joining the pins, in edge order, or the index of a
    /// pin that cannot be reached.
    fn tree(
        &mut self,
        grid: &Grid,
        pins: &[usize],
        costs: &Costs<'_>,
    ) -> Result<Vec<usize>, usize> {
        self.net += 1;
        let mut remaining = 0usize;
        for &pin in &pins[1..] {
            if pin != pins[0] && self.wanted[pin] != self.net {
                self.wanted[pin] = self.net;
                remaining += 1;
            }
        }
        let mut cells = vec![pins[0]];
        let mut edges = Vec::new();
        while remaining > 0 {
            let Some(mut cell) = self.nearest_pin(grid, &cells, costs) else {
                let unreached = pins[1..]
                    .iter()
                    .position(|&pin| self.wanted[pin] == self.net);
                return Err(1 + unreached.expect("a pin remains"));
            };
            // Walk back to the tree. Any other pin on the path would have
            // been settled first, so the path holds exactly one new pin.
            self.wanted[cell] = 0;
            remaining -= 1;
            while let Some((previous, edge)) = self.from[cell] {
                cells.push(cell);
                edges.push(edge);
                cell = previous;
            }
        }
        edges.sort_unstable();
        Ok(edges)
    }

    /// Search from every cell of the tree for the cheapest wanted pin.
    fn nearest_pin(&mut self, grid: &Grid, tree: &[usize], costs: &Costs<'_>) -> Option<usize> {
        self.search += 1;
        self.queue.clear();
        for &cell in tree {
            self.seen[cell] = self.search;
            self.cost[cell] = 0;
            self.from[cell] = None;
            self.queue.push(Reverse((0, cell)));
        }
        while let Some(Reverse((cost, cell))) = self.queue.pop() {
            if cost > self.cost[cell] {
                continue;
            }
            if self.wanted[cell] == self.net {
                return Some(cell);
            }
            for (next, edge) in grid.neighbours(cell) {
                if grid.capacity[edge] == 0 {
                    continue;
                }
                let through = cost + costs.of(grid, edge);
                if self.seen[next] != self.search || through < self.cost[next] {
                    self.seen[next] = self.search;
                    self.cost[next] = through;
                    self.from[next] = Some((cell, edge));
                    self.queue.push(Reverse((through, next)));
                }
            }
        }
        None
    }
}
