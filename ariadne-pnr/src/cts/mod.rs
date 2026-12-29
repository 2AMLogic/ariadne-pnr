//! Zero-skew clock-tree kernel: topology and deferred-merge embedding under
//! the Elmore delay model, and the buffer insertion built on it.
//!
//! The kernel ([`topology`], [`embed`], [`synthesize`]) works on plain data:
//! points, wire parasitics and pin capacitances. It inserts no buffers, reads
//! no Liberty limits, knows no blockages and writes no DEF. [`buffer`] adds
//! bottom-up buffer insertion against load limits, legalization of the
//! inserted cells and the split of a placed design's clock net.
//!
//! # Units
//!
//! Positions and lengths are in database units (DBU), held as `f64` until
//! [`ClockTree::snap`]. [`Wire`] gives resistance and capacitance per DBU of
//! wire; a per-micron value is divided by
//! [`DbuScale::dbu_per_micron`](crate::geometry::DbuScale::dbu_per_micron).
//! Any resistance and capacitance units may be used consistently, and delay is
//! their product: ohms and femtofarads give femtoseconds.
//!
//! # Delay model
//!
//! W. C. Elmore, "The transient response of damped linear networks with
//! particular regard to wideband amplifiers", Journal of Applied Physics
//! 19(1), 1948. An edge of electrical length `l` that drives the capacitance
//! `C` below it adds
//!
//! ```text
//! r * l * (c * l / 2 + C)
//! ```
//!
//! where `r` and `c` are the wire values per DBU, and `C` counts the pin
//! capacitance and wire capacitance of the whole subtree at the edge's lower
//! end. Delay is measured from the tree's root and no driver resistance is
//! implied. With a source position, the source is the root and the wire from it
//! to the first merge point is part of the tree, its wirelength and its delays;
//! it is common to every sink and adds no skew.
//!
//! # Topology
//!
//! [`topology`] partitions the sinks recursively at the median, after M. A. B.
//! Jackson, A. Srinivasan and E. S. Kuh, "Clock routing for high-performance
//! ICs" (DAC, 1990). Unlike that paper, which alternates the cut direction,
//! each cluster is cut across the longer side of its bounding box, with `x` on
//! a tie. Sinks are ordered along the cut axis by that coordinate, then the
//! other coordinate, then their index; the first half, which takes the odd
//! sink, becomes the first child.
//!
//! # Embedding
//!
//! Deferred-merge embedding: T.-H. Chao, Y.-C. Hsu and J.-M. Ho, "Zero skew
//! clock net routing" (DAC, 1992); K. D. Boese and A. B. Kahng, "Zero-skew
//! clock routing trees with minimum wirelength" (IEEE ASIC Conference, 1992).
//! Merge points are balanced as in R.-S. Tsay, "Exact zero skew" (ICCAD,
//! 1991). In the rotated coordinates `u = x + y`, `v = x - y`, Manhattan
//! distance is `max(|du|, |dv|)`, so every merging segment is an axis-aligned
//! rectangle of no width on at least one side.
//!
//! Bottom-up, two subtrees with delays `ta`, `tb`, capacitances `Ca`, `Cb` and
//! merging segments `D` apart get the edge lengths `ea` and `D - ea`, with
//!
//! ```text
//! ea = ((tb - ta) / r + D * (Cb + c * D / 2)) / (Ca + Cb + c * D)
//! ```
//!
//! If `ea` falls outside `[0, D]`, the side that is slower gets length zero and
//! the wire to the other side is lengthened to the `e >= D` that solves
//! `r * e * (c * e / 2 + C) = |ta - tb|`. Top-down, the root takes the point of
//! its segment nearest the source, or the segment's centre without a source,
//! and each child takes the point of its segment nearest its parent. An edge's
//! electrical length may exceed the distance between its ends; the excess is
//! detour wire, which is not given a shape here.
//!
//! If `r` is zero, each side gets `D / 2` and wire adds no delay. Equal
//! subtrees also split `D` in half when no split adds delay. With `r > 0`
//! and `c = 0`, a subtree without capacitance cannot be slowed to match a
//! slower sibling. That returns [`CtsError::Unbalanceable`].
//!
//! # Accuracy and determinism
//!
//! Edge lengths and delays are balanced in floating point, so the skew before
//! snapping is zero up to rounding, and an edge can be shorter than the
//! distance between its ends by rounding only. Equal inputs in the same order
//! give the same tree: every choice is ordered as stated above and there is no
//! shared state.

use std::fmt;

use crate::geometry::Dbu;

pub mod buffer;
mod report;
pub mod request;
mod transition;

/// A clock sink: a pin position and its capacitance.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sink {
    /// Position in DBU. Both coordinates must be finite.
    pub position: (f64, f64),
    /// Finite pin capacitance of at least zero.
    pub capacitance: f64,
}

/// Wire parasitics per DBU of length; both finite and at least zero.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Wire {
    pub resistance: f64,
    pub capacitance: f64,
}

/// One node of a [`ClockTree`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Node {
    /// Index of the parent, always smaller than this node's; `None` at the root.
    pub parent: Option<usize>,
    /// Position in DBU.
    pub position: (f64, f64),
    /// Electrical length of the wire from the parent; zero at the root.
    pub edge_length: f64,
    /// The index of the sink this leaf is.
    pub sink: Option<usize>,
}

/// An embedded clock tree and its figures.
#[derive(Debug, Clone, PartialEq)]
pub struct ClockTree {
    /// Parents precede children and the root is first. Empty without sinks.
    pub nodes: Vec<Node>,
    /// Elmore delay from the root to each sink, in the order of the sinks.
    pub sink_delays: Vec<f64>,
    /// The sum of the electrical edge lengths.
    pub wirelength: f64,
    /// The part of [`ClockTree::wirelength`] beyond the Manhattan distances
    /// between the ends of the edges.
    pub detour_length: f64,
    /// Largest minus smallest sink delay.
    pub skew: f64,
    wire: Wire,
    sink_capacitances: Vec<f64>,
}

/// One node of a [`SnappedTree`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SnappedNode {
    /// As [`Node::parent`].
    pub parent: Option<usize>,
    pub position: (Dbu, Dbu),
    /// The electrical length rounded to a whole DBU, and never less than the
    /// Manhattan distance between the snapped ends.
    pub edge_length: Dbu,
    /// As [`Node::sink`].
    pub sink: Option<usize>,
}

/// A [`ClockTree`] on integer database units.
#[derive(Debug, Clone, PartialEq)]
pub struct SnappedTree {
    /// In the order of [`ClockTree::nodes`].
    pub nodes: Vec<SnappedNode>,
    pub sink_delays: Vec<f64>,
    pub wirelength: Dbu,
    pub detour_length: Dbu,
    pub skew: f64,
    /// [`SnappedTree::skew`] minus the skew before snapping.
    pub added_skew: f64,
}

/// Why no tree could be built.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CtsError {
    /// The wire resistance is negative or not finite.
    InvalidWireResistance,
    /// The wire capacitance is negative or not finite.
    InvalidWireCapacitance,
    /// This sink has a coordinate that is not finite.
    NonFiniteSink { sink: usize },
    /// This sink has a capacitance that is negative or not finite.
    InvalidSinkCapacitance { sink: usize },
    /// The source has a coordinate that is not finite.
    NonFiniteSource,
    /// The merges do not join all the sinks into one tree. The index is that
    /// of the first bad merge, or the number of merges if the count is wrong.
    InvalidTopology { merge: usize },
    /// The merge at this index cannot be balanced by lengthening wire.
    Unbalanceable { merge: usize },
    /// A computed value exceeds the floating-point range, or the DBU range
    /// when snapping.
    Overflow,
}

impl fmt::Display for CtsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidWireResistance => f.write_str("wire resistance is negative or not finite"),
            Self::InvalidWireCapacitance => {
                f.write_str("wire capacitance is negative or not finite")
            }
            Self::NonFiniteSink { sink } => {
                write!(f, "sink {sink} has a coordinate that is not finite")
            }
            Self::InvalidSinkCapacitance { sink } => write!(
                f,
                "sink {sink} has a capacitance that is negative or not finite"
            ),
            Self::NonFiniteSource => f.write_str("the source has a coordinate that is not finite"),
            Self::InvalidTopology { merge } => write!(
                f,
                "the topology is not one tree over the sinks at merge {merge}"
            ),
            Self::Unbalanceable { merge } => write!(
                f,
                "merge {merge} cannot be balanced: a side without capacitance cannot be slowed"
            ),
            Self::Overflow => f.write_str("the clock tree exceeds the numeric range"),
        }
    }
}

impl std::error::Error for CtsError {}

/// Builds a zero-skew tree over `sinks`: [`topology`], then [`embed`].
pub fn synthesize(
    sinks: &[Sink],
    wire: Wire,
    source: Option<(f64, f64)>,
) -> Result<ClockTree, CtsError> {
    embed(sinks, &topology(sinks)?, wire, source)
}

/// The merge order of the recursive median partition.
///
/// Clusters `0..sinks.len()` are the sinks, and the merge at index `k` joins
/// two earlier clusters into cluster `sinks.len() + k`.
pub fn topology(sinks: &[Sink]) -> Result<Vec<(usize, usize)>, CtsError> {
    check_sinks(sinks)?;
    let mut merges = Vec::with_capacity(sinks.len().saturating_sub(1));
    if !sinks.is_empty() {
        let mut order: Vec<usize> = (0..sinks.len()).collect();
        partition(sinks, &mut order, &mut merges);
    }
    Ok(merges)
}

/// Appends the merges of the non-empty cluster `order` and returns its id.
fn partition(sinks: &[Sink], order: &mut [usize], merges: &mut Vec<(usize, usize)>) -> usize {
    if let [sink] = *order {
        return sink;
    }
    let extent = |axis: fn((f64, f64)) -> f64| {
        let values = order.iter().map(|&i| axis(sinks[i].position));
        values.clone().fold(f64::NEG_INFINITY, f64::max) - values.fold(f64::INFINITY, f64::min)
    };
    let cut_x = extent(|p| p.0) >= extent(|p| p.1);
    let key = |i: usize| {
        let (x, y) = sinks[i].position;
        if cut_x {
            (x, y)
        } else {
            (y, x)
        }
    };
    order.sort_unstable_by(|&a, &b| {
        let (p, q) = (key(a), key(b));
        p.0.total_cmp(&q.0)
            .then(p.1.total_cmp(&q.1))
            .then(a.cmp(&b))
    });
    let (first, second) = order.split_at_mut(order.len().div_ceil(2));
    let a = partition(sinks, first, merges);
    let b = partition(sinks, second, merges);
    merges.push((a, b));
    sinks.len() + merges.len() - 1
}

fn check_sinks(sinks: &[Sink]) -> Result<(), CtsError> {
    for (sink, s) in sinks.iter().enumerate() {
        if !(s.position.0.is_finite() && s.position.1.is_finite()) {
            return Err(CtsError::NonFiniteSink { sink });
        }
        if !is_magnitude(s.capacitance) {
            return Err(CtsError::InvalidSinkCapacitance { sink });
        }
    }
    Ok(())
}

fn is_magnitude(value: f64) -> bool {
    value.is_finite() && value >= 0.0
}

fn finite(value: f64) -> Result<f64, CtsError> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(CtsError::Overflow)
    }
}

/// An axis-aligned rectangle in the rotated `(u, v)` plane.
#[derive(Debug, Clone, Copy)]
struct Region {
    u: (f64, f64),
    v: (f64, f64),
}

impl Region {
    fn point((x, y): (f64, f64)) -> Result<Self, CtsError> {
        let (u, v) = (finite(x + y)?, finite(x - y)?);
        Ok(Self {
            u: (u, u),
            v: (v, v),
        })
    }

    fn distance(self, other: Self) -> f64 {
        let gap = |a: (f64, f64), b: (f64, f64)| (b.0 - a.1).max(a.0 - b.1).max(0.0);
        gap(self.u, other.u).max(gap(self.v, other.v))
    }

    /// The points within `a` of `self` and within `b` of `other`.
    fn merge(self, a: f64, other: Self, b: f64) -> Result<Self, CtsError> {
        let side = |p: (f64, f64), q: (f64, f64)| {
            let low = finite((p.0 - a).max(q.0 - b))?;
            let high = finite((p.1 + a).min(q.1 + b))?;
            if low <= high {
                Ok((low, high))
            } else {
                // The two only touch, and rounding has parted them.
                let middle = low / 2.0 + high / 2.0;
                Ok((middle, middle))
            }
        };
        Ok(Self {
            u: side(self.u, other.u)?,
            v: side(self.v, other.v)?,
        })
    }

    fn nearest(self, (u, v): (f64, f64)) -> (f64, f64) {
        (u.clamp(self.u.0, self.u.1), v.clamp(self.v.0, self.v.1))
    }

    fn centre(self) -> (f64, f64) {
        (
            self.u.0 / 2.0 + self.u.1 / 2.0,
            self.v.0 / 2.0 + self.v.1 / 2.0,
        )
    }
}

/// A subtree during the bottom-up pass.
#[derive(Debug, Clone, Copy)]
struct Cluster {
    region: Region,
    capacitance: f64,
    /// Delay from the subtree's root to every sink below it, buffers of
    /// [`super::buffer`] included, so the balance works on actual delays.
    delay: f64,
}

/// The `e` that solves `r * e * (c * e / 2 + load) = delay`, written to lose
/// no precision to cancellation, for wire resistance `r` above zero. `None`
/// if no length adds any delay.
fn lengthened(delay: f64, resistance: f64, c: f64, load: f64) -> Option<f64> {
    let delay = delay / resistance;
    let denominator = load + load.hypot((2.0 * c).sqrt() * delay.sqrt());
    (denominator > 0.0).then_some(2.0 * (delay / denominator))
}

/// The edge lengths from a merge point to the subtrees `a` and `b`, whose
/// delays are actual delays as [`Cluster::delay`] states them.
fn balance(a: Cluster, b: Cluster, wire: Wire, merge: usize) -> Result<(f64, f64), CtsError> {
    let distance = finite(a.region.distance(b.region))?;
    let half = (distance / 2.0, distance / 2.0);
    if wire.resistance == 0.0 {
        return Ok(half);
    }
    let r = wire.resistance;
    let c = wire.capacitance;
    let total = finite(a.capacitance + b.capacitance + c * distance)?;
    let detour = |delay: f64, load: f64| {
        let length = lengthened(delay, r, c, load).ok_or(CtsError::Unbalanceable { merge })?;
        Ok::<_, CtsError>(finite(length)?.max(distance))
    };
    if total == 0.0 {
        return if a.delay > b.delay {
            Ok((0.0, detour(a.delay - b.delay, b.capacitance)?))
        } else if b.delay > a.delay {
            Ok((detour(b.delay - a.delay, a.capacitance)?, 0.0))
        } else {
            Ok(half)
        };
    }
    let delay_gap = (b.delay - a.delay) / r;
    let half_wire_load = c * distance / 2.0;
    let first = finite(distance.mul_add(b.capacitance + half_wire_load, delay_gap) / total)?;
    let second = finite(distance.mul_add(a.capacitance + half_wire_load, -delay_gap) / total)?;
    // Compute the shorter branch directly. Subtracting a length near
    // distance can erase most of the significant digits of that branch.
    if first < 0.0 && a.delay > b.delay {
        Ok((0.0, detour(a.delay - b.delay, b.capacitance)?))
    } else if second < 0.0 && b.delay > a.delay {
        Ok((detour(b.delay - a.delay, a.capacitance)?, 0.0))
    } else if first <= second {
        let first = first.clamp(0.0, distance);
        Ok((first, distance - first))
    } else {
        let second = second.clamp(0.0, distance);
        Ok((distance - second, second))
    }
}

/// Embeds the tree that `merges` describes, in the form [`topology`] returns.
pub fn embed(
    sinks: &[Sink],
    merges: &[(usize, usize)],
    wire: Wire,
    source: Option<(f64, f64)>,
) -> Result<ClockTree, CtsError> {
    if !is_magnitude(wire.resistance) {
        return Err(CtsError::InvalidWireResistance);
    }
    if !is_magnitude(wire.capacitance) {
        return Err(CtsError::InvalidWireCapacitance);
    }
    check_sinks(sinks)?;
    if source.is_some_and(|(x, y)| !(x.is_finite() && y.is_finite())) {
        return Err(CtsError::NonFiniteSource);
    }
    let count = sinks.len();
    if merges.len() != count.saturating_sub(1) {
        return Err(CtsError::InvalidTopology {
            merge: merges.len(),
        });
    }
    let mut tree = ClockTree {
        nodes: Vec::new(),
        sink_delays: vec![0.0; count],
        wirelength: 0.0,
        detour_length: 0.0,
        skew: 0.0,
        wire,
        sink_capacitances: sinks.iter().map(|s| s.capacitance).collect(),
    };
    if count == 0 {
        return Ok(tree);
    }

    // Coordinates are taken from the first sink to keep precision far from zero.
    let origin = sinks[0].position;
    let local = |p: (f64, f64)| (p.0 - origin.0, p.1 - origin.1);

    let mut clusters = Vec::with_capacity(count + merges.len());
    for sink in sinks {
        clusters.push(Cluster {
            region: Region::point(local(sink.position))?,
            capacitance: sink.capacitance,
            delay: 0.0,
        });
    }
    let mut used = vec![false; count + merges.len()];
    let mut lengths = vec![0.0; count + merges.len()];
    for (merge, &(a, b)) in merges.iter().enumerate() {
        let made = count + merge;
        if a >= made || b >= made || a == b || used[a] || used[b] {
            return Err(CtsError::InvalidTopology { merge });
        }
        (used[a], used[b]) = (true, true);
        let (first, second) = (clusters[a], clusters[b]);
        let (ea, eb) = balance(first, second, wire, merge)?;
        (lengths[a], lengths[b]) = (ea, eb);
        let c = wire.capacitance;
        let through =
            |s: Cluster, e: f64| s.delay + wire.resistance * e * (c * e / 2.0 + s.capacitance);
        clusters.push(Cluster {
            region: first.region.merge(ea, second.region, eb)?,
            capacitance: finite(first.capacitance + c * ea + second.capacitance + c * eb)?,
            delay: if wire.resistance == 0.0 {
                0.0
            } else {
                finite(through(first, ea).max(through(second, eb)))?
            },
        });
    }

    // Top-down, depth first with the first child first.
    let top = clusters.len() - 1;
    let mut pending = Vec::new();
    match source {
        Some(position) => {
            let from = Region::point(local(position))?.centre();
            let at = clusters[top].region.nearest(from);
            lengths[top] = finite((at.0 - from.0).abs().max((at.1 - from.1).abs()))?;
            tree.nodes.push(Node {
                parent: None,
                position,
                edge_length: 0.0,
                sink: None,
            });
            pending.push((top, Some(0), at));
        }
        None => pending.push((top, None, clusters[top].region.centre())),
    }
    while let Some((id, parent, at)) = pending.pop() {
        let index = tree.nodes.len();
        let position = if id < count {
            sinks[id].position
        } else {
            (
                finite(origin.0 + (at.0 / 2.0 + at.1 / 2.0))?,
                finite(origin.1 + (at.0 / 2.0 - at.1 / 2.0))?,
            )
        };
        tree.nodes.push(Node {
            parent,
            position,
            edge_length: lengths[id],
            sink: (id < count).then_some(id),
        });
        if id >= count {
            let (a, b) = merges[id - count];
            for child in [b, a] {
                pending.push((child, Some(index), clusters[child].region.nearest(at)));
            }
        }
    }

    for node in &tree.nodes {
        let Some(parent) = node.parent else { continue };
        let from = tree.nodes[parent].position;
        let distance = (node.position.0 - from.0).abs() + (node.position.1 - from.1).abs();
        tree.wirelength += node.edge_length;
        tree.detour_length += (node.edge_length - finite(distance)?).max(0.0);
    }
    finite(tree.wirelength)?;
    let edges = tree.nodes.iter().map(|n| (n.parent, n.edge_length, n.sink));
    (tree.sink_delays, tree.skew) = elmore(edges, &tree.sink_capacitances, wire)?;
    Ok(tree)
}

/// Sink delays and skew of a tree given as `(parent, edge length, sink)` with
/// parents preceding their children.
fn elmore(
    edges: impl Iterator<Item = (Option<usize>, f64, Option<usize>)>,
    sink_capacitances: &[f64],
    wire: Wire,
) -> Result<(Vec<f64>, f64), CtsError> {
    let edges: Vec<_> = edges.collect();
    let mut load: Vec<f64> = edges
        .iter()
        .map(|&(_, _, sink)| sink.map_or(0.0, |s| sink_capacitances[s]))
        .collect();
    for (index, &(parent, length, _)) in edges.iter().enumerate().rev() {
        if let Some(parent) = parent {
            load[parent] = finite(load[parent] + load[index] + wire.capacitance * length)?;
        }
    }
    let mut delay = vec![0.0; edges.len()];
    let mut sinks = vec![0.0; sink_capacitances.len()];
    for (index, &(parent, length, sink)) in edges.iter().enumerate() {
        if let Some(parent) = parent {
            // With no resistance the product is zero whatever the rest is.
            let added = if wire.resistance == 0.0 {
                0.0
            } else {
                wire.resistance * (length * (wire.capacitance * length / 2.0 + load[index]))
            };
            delay[index] = finite(delay[parent] + added)?;
        }
        if let Some(sink) = sink {
            sinks[sink] = delay[index];
        }
    }
    let largest = sinks.iter().copied().fold(0.0, f64::max);
    let smallest = sinks.iter().copied().fold(largest, f64::min);
    Ok((sinks, largest - smallest))
}

fn to_dbu(value: f64) -> Result<Dbu, CtsError> {
    let rounded = value.round();
    // `Dbu::MIN` is a power of two and so exact; its negation is out of range.
    if rounded >= Dbu::MIN as f64 && rounded < -(Dbu::MIN as f64) {
        Ok(rounded as Dbu)
    } else {
        Err(CtsError::Overflow)
    }
}

impl ClockTree {
    /// Rounds positions to the nearest DBU, halves away from zero, and edge
    /// lengths likewise, lengthening any edge that would be shorter than the
    /// distance between its ends. Delays and skew are evaluated again.
    pub fn snap(&self) -> Result<SnappedTree, CtsError> {
        let mut nodes: Vec<SnappedNode> = Vec::with_capacity(self.nodes.len());
        let (mut wirelength, mut detour_length): (Dbu, Dbu) = (0, 0);
        for node in &self.nodes {
            let position = (to_dbu(node.position.0)?, to_dbu(node.position.1)?);
            let mut edge_length = 0;
            if let Some(parent) = node.parent {
                let from = nodes[parent].position;
                let distance = from
                    .0
                    .abs_diff(position.0)
                    .checked_add(from.1.abs_diff(position.1))
                    .and_then(|d| Dbu::try_from(d).ok())
                    .ok_or(CtsError::Overflow)?;
                edge_length = to_dbu(node.edge_length)?.max(distance);
                wirelength = wirelength
                    .checked_add(edge_length)
                    .ok_or(CtsError::Overflow)?;
                detour_length += edge_length - distance;
            }
            nodes.push(SnappedNode {
                parent: node.parent,
                position,
                edge_length,
                sink: node.sink,
            });
        }
        let edges = nodes
            .iter()
            .map(|n| (n.parent, n.edge_length as f64, n.sink));
        let (sink_delays, skew) = elmore(edges, &self.sink_capacitances, self.wire)?;
        Ok(SnappedTree {
            nodes,
            sink_delays,
            wirelength,
            detour_length,
            skew,
            added_skew: skew - self.skew,
        })
    }
}
