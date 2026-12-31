//! The routing flow of a placed design: coarse routes on the GCell grid,
//! their guides in database units, detailed routes inside the guides and the
//! `+ ROUTED` wiring of the result in the DEF.
//!
//! # Stages
//!
//! [`route`] runs five stages on a placed DEF design and its LEF library and
//! returns the design with the wiring of every signal net added, and a
//! bounded report of each stage.
//!
//! 1. [`super::inputs`] names the signal nets to route, their terminals and
//!    the access candidates of each terminal on the track graph, building
//!    moves near pins alone.
//! 2. A DEF without a `GCELLGRID` on either axis gets the one of
//!    [`super::supply::derived_gcell_grids`], of the size
//!    [`Options::gcell_size`] sets, and the routed design keeps it. A grid
//!    the DEF declares is used unchanged, and one on a single axis is
//!    refused. [`super::supply::supply`] gives the GCell grid of the
//!    `GCELLGRID` statements, the layer stack and the capacity of each of
//!    its edges: its tracks less the blockages, the `OBS` of every placed
//!    component and the wiring of `SPECIALNETS`, which the detailed route
//!    keeps clear of as well.
//! 3. Each terminal of a net is one cell of the grid: the cell of its
//!    cheapest access candidate, on that candidate's layer.
//!    [`super::global::route`] routes the cells. A run that does not
//!    converge is [`Error::NotConverged`] and nothing is written.
//! 4. [`guides`] turns each net's tree of grid edges into closed
//!    rectangles in database units, and the cell of every access candidate
//!    joins them. The inputs are derived again with moves built in the guides
//!    and near pins alone ([regions](super::inputs#regions)), and
//!    [`Inputs::route_guided`] routes each net inside its guide. A terminal
//!    left unjoined or a conflict left starts one
//!    [second attempt](#second-attempt). What that leaves is
//!    [`Error::Unrouted`]; no net is dropped.
//! 5. [`routed_wiring`] writes the moves of each net as regular-net `+ ROUTED`
//!    wires, which [`crate::def::write`] emits.
//!
//! The flow refuses a signal net left out of routing when its physical
//! terminals cannot be resolved or two or more ports must be joined.
//! Existing signal wiring acts as an obstacle to the new routes. The flow
//! preserves it without extending a partly routed net. Retained wiring
//! that places a known-illegal via is [`Error::IllegalViaPlacement`].
//!
//! # Guides
//!
//! A wire edge of the coarse grid joins two neighbouring cells on one layer
//! and contributes both cells to the guide on that layer. A via edge
//! contributes its cell on both layers. The guide of a net contains each
//! distinct cell of its tree and its candidates, on its own layer.
//!
//! The detailed router holds each layer to its own rectangles, each grown by
//! one GCell on every side ([`Guides::layered`]): a layer the coarse route
//! and the pins do not use is closed to the net. The full wire and every
//! access patch must fit inside the union on their layer. A via needs an
//! open position on every layer of its stack. The margin lets pins reach
//! vias in the next cell when placed-cell obstructions prevent access in
//! the cell chosen by the coarse route.
//!
//! A net whose cells all lie on one layer, as two pins on different tracks
//! of a horizontal layer with every candidate on that layer, cannot change
//! track while every other layer is closed. Its cells open that layer's
//! via neighbours as well: every other layer a via from it occupies, over
//! the same grown rectangles, so a track change stays within the net's own
//! cells. A neighbour is a layer of the detailed graph, whose tracks come
//! from the LEF pitch when no DEF `TRACKS` statement names it
//! ([`inputs`](super::inputs#tracks)), so the detour may run on a layer the
//! coarse grid gives no wire capacity.
//!
//! # Second attempt
//!
//! Stages 3 and 4 run once more, from new inputs, with two additions. A
//! design the first attempt routes is not touched by either.
//!
//! - *Wider guides.* Each net a finding names (of the first
//!   [`detailed::MAX_FINDINGS`] findings) opens, over each of its cells, the
//!   via-neighbour layers. In a mixed guide a second hop can reach a parallel
//!   layer where the cell holds a track crossing. This keeps a long access
//!   stub from spanning a gap with no crossing. A coarse route may use only
//!   a layer on which the cells' own metal blocks every turn, as `li1` does
//!   in SKY130, so that no path inside the guide joins two pins.
//! - *Pin tracks* ([`Inputs::pin_tracks`]). A pin that only an off-track via
//!   reaches gets a track through its middle on the second layer above it.
//!   The layer between runs across, so a via up from it can stand over the
//!   pin. Without one, neighbouring narrow pins that share one track of the
//!   layer between can be left with no legal combination of vias.
//!
//! The report is of the second attempt.
//!
//! # Wiring
//!
//! The wires and vias of a net form a graph whose nodes are the track
//! crossings the route visits. Each maximal chain of the graph, extended
//! while an end node has one remaining edge, is one wire of the DEF: its
//! runs on each layer state extension 0 at both ends. A via ends its run.
//! A following run starts with `NEW` and an explicit, flush point on the
//! destination layer. This draws the rectangle the detailed router checked.
//! A pad reaching an aligned pin past a track stop also gets a flush path
//! to the pin edge when the path fits within the pad metal.
//! Paths and vias precede the one-point terminal patches so OpenRCX can
//! start ordering a net on its connected wiring.
//! Track stubs and perpendicular jogs are flush-ended paths from their node
//! to the pin edge. The remaining landing and corner rectangles at a node are one
//! `+ ROUTED` record on the node's layer. Each rectangle is the one `RECT`
//! patch of its own one-point wire, and each wire after the first starts with
//! `NEW` at the same point. OpenROAD's detailed-route DRC checks only the last
//! `RECT` of a wire, so a wire never carries two. A net declared only in
//! `SPECIALNETS` or `PINS` gets a `NETS` record for its wiring.
//! An off-track via attachment also adds a one-point wire naming the via at
//! its origin, off the tracks, on the node's layer.
//! A square-ended path joins the node to the off-track via, whose reference
//! draws its pads. Attachments sharing a via write and count it once. Its
//! guides also take the cell of the via's origin on the pin's layer.
//!
//! A notch between a new shape and a pin or another new shape of the same net,
//! closer than the layer's spacing
//! and facing each other over at least a wire width, is filled by one more
//! `RECT` across the gap, in a wire of its own, if the fill lies in the net's
//! layer guide. The search checks the joined conductor at the spacing tier
//! of its bounding box's short side (or declared width, if larger) against
//! existing metal, other routed nets and the other proposed fills. This can
//! overestimate the width of a bent conductor. A failed clearance check
//! leaves the gap as [`detailed::Finding::SameNetSpacingUnverified`].
//! [`routed_wiring`] emits the accepted rectangles for the last iteration.
//!
//! # Minimum area
//!
//! The detailed router knows nothing of a routing layer's `AREA`, so a
//! layer of a via stack or a short stub can fall below it. After the wiring
//! is written each net's metal is measured piece by connected piece: the
//! union of its wires, patches and via pads. A piece the route drew that is
//! too small gets one `RECT` patch, in a wire of its own, inside the die and the net's guides,
//! clear of obstacles and of other nets' metal and patches by the layer's
//! spacing and leaving no gap below it beside metal of its own net. Pin
//! metal is not counted, so the piece also passes in a stream of the route
//! alone. A patch a wire or the piece wide is preferred; a wider one is
//! tried where none of those is legal. When no candidate is legal, a piece the pins it touches bring up
//! to the minimum stays as routed, as `ariadne-check` counts them, and
//! otherwise the result is [`Error::MinimumArea`] and nothing is
//! written; no net is rerouted to make room. A design whose layers declare
//! no `AREA` is wired as before. Retained wiring is not patched.
//!
//! # Report
//!
//! [`Report::to_json`] is the schema `ariadne-pnr/route/1`: the grid, the
//! iterations and overuse of the coarse route, the guide cells by layer, the
//! iterations, expansions and findings of the detailed route, and per net
//! its wirelength by layer, its vias by name and its wires, with the totals.
//! The per-iteration histories hold at most the kernels' bounds and name
//! what they omit; the nets listed hold at most [`MAX_REPORT_NETS`], with the
//! rest counted and every net in the totals.
//!
//! # Determinism
//!
//! Cells, guides and chains follow the kernels' order and sorted maps, so
//! the same design, library and options give the same `+ ROUTED` records and
//! the same JSON byte for byte.

use super::area;
use super::detailed::{self, Finding, Move, Options as DetailedOptions, Rect, Routing as Detailed};
use super::global::{self, Edge, Node as Cell, RouteError, Routing as Coarse, Schedule};
use super::inputs::{self, AccessKind, Inputs};
use super::supply::{self, Supply, SupplyError};
use crate::def::{
    self, Design, NetKind, Route, RoutePoint, RouteSegment, RouteStatus, ViaReference,
};
use crate::geometry::Dbu;
use crate::lef::Technology;
use crate::metrics::json::Writer;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// The schema of [`Report::to_json`].
pub const SCHEMA: &str = "ariadne-pnr/route/1";
/// The most nets a report lists.
pub const MAX_REPORT_NETS: usize = 1000;
/// The most edges, nets and findings an error names.
pub const MAX_ERROR_ITEMS: usize = 20;

/// The settings of the GCell grid and the two routers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    /// The cost of a via edge of the coarse grid, in wire edges.
    pub via_cost: u32,
    /// The GCell size `(x, y)` in DEF database units of the grid derived for
    /// a design without one, or `None` for the rule of
    /// [`supply::derived_gcell_grids`]. A nonpositive size is refused even
    /// when the design has a grid, which is used unchanged.
    pub gcell_size: Option<(Dbu, Dbu)>,
    /// The negotiation schedule of the coarse router.
    pub global: Schedule,
    /// Settings for each detailed attempt. The flow defaults to 100 iterations.
    pub detailed: DetailedOptions,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            via_cost: 1,
            gcell_size: None,
            global: Schedule::default(),
            detailed: DetailedOptions {
                max_iterations: 100,
                ..DetailedOptions::default()
            },
        }
    }
}

/// Why a design yields no routed DEF.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The detailed inputs do not derive.
    Inputs(inputs::Error),
    /// Retained regular or special wiring places a via that failed a modelled rule.
    IllegalViaPlacement {
        /// The net containing the reference.
        net: String,
        /// The referenced via definition.
        via: String,
        /// The DEF placement in database units.
        location: (i64, i64),
        /// The failed input check, as in [`inputs::Finding::code`].
        code: &'static str,
    },
    /// The GCell grid, tracks or obstacles do not yield a capacity grid.
    Supply(SupplyError),
    /// A terminal's candidate lies outside the GCell grid, or its layer is
    /// not in the grid's stack.
    PinOffGrid {
        /// The net.
        net: String,
        /// The terminal.
        terminal: String,
    },
    /// The coarse router refused the grid, a schedule or a pin.
    Global(RouteError),
    /// The guide handoff needs one candidate-cell set per coarse tree.
    CandidateSetCount {
        /// Number of coarse trees.
        routes: usize,
        /// Number of per-net candidate sets supplied.
        candidate_sets: usize,
    },
    /// A guide candidate is outside the supplied GCell grid.
    GuideCandidateOutsideGrid { net: usize, cell: Cell },
    /// A coarse tree edge has no such pair of endpoints on the supplied grid.
    GuideEdgeOutsideGrid { net: usize, edge: Edge },
    /// The coarse route still exceeds a capacity after its last iteration.
    NotConverged {
        /// The iterations run.
        iterations: u32,
        /// The edges still overused.
        overused_edges: usize,
        /// The sum of their overuse.
        total_overuse: u64,
        /// At most [`MAX_ERROR_ITEMS`] of them, largest overuse first.
        worst_edges: Vec<(Edge, u32, u32)>,
    },
    /// The detailed router refused the graph, a net or an option.
    Detailed(detailed::DetailedError),
    /// A signal net is not routed: one the inputs left out, or a terminal
    /// or conflict the detailed route did not settle.
    Unrouted {
        /// The iterations run.
        iterations: u32,
        /// At most [`MAX_ERROR_ITEMS`] nets the inputs left out.
        left_out: Vec<String>,
        /// At most [`MAX_ERROR_ITEMS`] omitted terminals or detailed findings.
        findings: Vec<String>,
        /// Omitted net names and findings beyond the reporting bounds.
        dropped_findings: usize,
    },
    /// No legal `RECT` patch brings a piece of a net's routed metal up to
    /// the minimum `AREA` of its layer.
    MinimumArea {
        /// The net.
        net: String,
        /// The LEF layer.
        layer: String,
        /// The piece's bounding box in DBU.
        bbox: [i64; 4],
    },
    /// The routed metal of a net cannot be drawn to measure its area.
    Undrawable {
        /// The net.
        net: String,
        /// Why.
        reason: String,
    },
    /// A terminal attachment has an edge on half a database unit.
    HalfDbu {
        /// The net.
        net: String,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Inputs(error) => write!(f, "the routing inputs do not derive: {error}"),
            Self::IllegalViaPlacement {
                net,
                via,
                location: (x, y),
                code,
            } => write!(
                f,
                "net {net} places illegal via {via} at ({x}, {y}) ({code})"
            ),
            Self::Supply(error) => write!(f, "the GCell grid yields no capacity grid: {error}"),
            Self::PinOffGrid { net, terminal } => write!(
                f,
                "a candidate of terminal {terminal} of net {net} lies outside the GCell grid"
            ),
            Self::Global(error) => write!(f, "the coarse router refused the design: {error}"),
            Self::CandidateSetCount {
                routes,
                candidate_sets,
            } => write!(
                f,
                "received {candidate_sets} candidate-cell sets for {routes} coarse routes"
            ),
            Self::GuideCandidateOutsideGrid { net, cell } => write!(
                f,
                "guide candidate {cell:?} of net {net} is outside the GCell grid"
            ),
            Self::GuideEdgeOutsideGrid { net, edge } => write!(
                f,
                "guide edge {edge:?} of net {net} is outside the GCell grid"
            ),
            Self::NotConverged {
                iterations,
                overused_edges,
                total_overuse,
                worst_edges,
            } => {
                write!(
                    f,
                    "the coarse route did not converge in {iterations} iterations: \
                     {overused_edges} edges overused, total overuse {total_overuse}"
                )?;
                for (edge, usage, capacity) in worst_edges {
                    write!(f, "; {edge:?} used {usage} of {capacity}")?;
                }
                Ok(())
            }
            Self::Detailed(error) => write!(f, "the detailed router refused the design: {error}"),
            Self::Unrouted {
                iterations,
                left_out,
                findings,
                dropped_findings,
            } => {
                write!(
                    f,
                    "the detailed route did not join every terminal in {iterations} iterations"
                )?;
                for net in left_out {
                    write!(f, "; net {net} was left out of routing")?;
                }
                for finding in findings {
                    write!(f, "; {finding}")?;
                }
                write!(f, "; {dropped_findings} more findings omitted")
            }
            Self::MinimumArea {
                net,
                layer,
                bbox: [x0, y0, x1, y1],
            } => write!(
                f,
                "no legal patch brings the metal of net {net} on {layer} in ( {x0} {y0} ) \
                 ( {x1} {y1} ) up to the layer's minimum AREA"
            ),
            Self::Undrawable { net, reason } => {
                write!(f, "the metal of net {net} cannot be measured: {reason}")
            }
            Self::HalfDbu { net } => write!(
                f,
                "an attachment of net {net} has an edge on half a database unit"
            ),
        }
    }
}

impl std::error::Error for Error {}

/// One GCell of a guide, on a layer used by the coarse route or opened on retry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct GuideCell {
    /// The layer in the grid's stack.
    pub layer: usize,
    /// The cell, a closed rectangle in database units.
    pub rect: Rect,
}

/// The guide of each net, in the order of `candidates`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Guides {
    /// Per net, its cells without repeats, sorted by layer, then rectangle.
    pub nets: Vec<Vec<GuideCell>>,
}

impl Guides {
    /// The unexpanded cells of net `net` projected onto the layout plane.
    pub fn region(&self, net: usize) -> Vec<Rect> {
        self.nets[net].iter().map(|cell| cell.rect).collect()
    }

    /// Each net's cells on the layers of the graph of `inputs`, the guide of
    /// [`Inputs::route_guided`]: each rectangle grown to the next line of the
    /// GCell grid of `supply` on every side, on its own layer. A layer with no
    /// cell of a net is closed to it, except for a net whose cells all lie on
    /// one layer: it cannot change track there, so its cells also open every
    /// other layer a via from that one occupies. See the
    /// [module documentation](super::flow#guides).
    pub fn layered(
        &self,
        inputs: &Inputs,
        supply: &Supply,
    ) -> Result<Vec<Vec<(usize, Rect)>>, detailed::DetailedError> {
        self.layered_beside(inputs, supply)
            .map(|(regions, _)| regions)
    }

    /// [`Self::layered`], with the graph layers it opened beside each net's
    /// own when its coarse cells all lie on one layer.
    #[allow(clippy::type_complexity)]
    fn layered_beside(
        &self,
        inputs: &Inputs,
        supply: &Supply,
    ) -> Result<(Vec<Vec<(usize, Rect)>>, Vec<BTreeSet<usize>>), detailed::DetailedError> {
        inputs.check_guide_count(self.nets.len())?;
        // The via spans choose the layers to open below, and a caller may
        // have changed them since `inputs` was derived.
        if let Some(via) = inputs
            .vias
            .iter()
            .position(|via| !via.spans_layers(inputs.layers.len()))
        {
            return Err(detailed::DetailedError::ViaLayers { via });
        }
        let (xs, ys, layers) = (supply.x_lines(), supply.y_lines(), supply.layers());
        // Each unexpanded interval is one cell of this grid. Find its
        // immediate neighbours, clipping the expansion at the die boundary.
        let grow = |lines: &[i64], lo, hi| {
            let i = lines.binary_search(&lo).ok()?;
            (lines.get(i + 1) == Some(&hi)).then(|| {
                (
                    lines[i.saturating_sub(1)],
                    lines[(i + 2).min(lines.len() - 1)],
                )
            })
        };
        let graph: BTreeMap<&str, usize> = (0..inputs.layers.len())
            .map(|layer| (inputs.layer_name(layer), layer))
            .collect();
        let mut regions = Vec::with_capacity(self.nets.len());
        let mut extra = Vec::with_capacity(self.nets.len());
        for (net, cells) in self.nets.iter().enumerate() {
            // A net whose cells all lie on one layer cannot change track
            // there. The other graph layers a via from that layer occupies
            // open over the same cells.
            let beside: BTreeSet<usize> = cells
                .first()
                .map(|cell| cell.layer)
                .filter(|alone| cells.iter().all(|cell| cell.layer == *alone))
                .and_then(|alone| layers.get(alone))
                .and_then(|layer| graph.get(layer.as_str()))
                .map(|&alone| via_neighbours(inputs, alone))
                .unwrap_or_default();
            let mut region = Vec::with_capacity(cells.len() * (1 + beside.len()));
            for (rect, cell) in cells.iter().enumerate() {
                let invalid = || detailed::DetailedError::BadRect { net, rect };
                let layer = layers.get(cell.layer).ok_or_else(invalid)?;
                let Rect { x0, y0, x1, y1 } = cell.rect;
                let (x0, x1) = grow(xs, x0, x1).ok_or_else(invalid)?;
                let (y0, y1) = grow(ys, y0, y1).ok_or_else(invalid)?;
                if let Some(&layer) = graph.get(layer.as_str()) {
                    let grown = Rect { x0, y0, x1, y1 };
                    region.push((layer, grown));
                    for &other in &beside {
                        region.push((other, grown));
                    }
                }
            }
            regions.push(region);
            extra.push(beside);
        }
        Ok((regions, extra))
    }

    /// Materialize the retry's extra cells in supply-layer coordinates so
    /// both the search and consumers of the result use the same guide.
    fn widen(&mut self, inputs: &Inputs, supply: &Supply, unfinished: &BTreeSet<usize>) {
        if unfinished.is_empty() {
            return;
        }
        let mut neighbours = vec![Vec::new(); supply.layers().len()];
        for layer in 0..inputs.layers.len() {
            if let Some(coarse) = supply.layer(inputs.layer_name(layer)) {
                neighbours[coarse] = via_neighbours(inputs, layer)
                    .into_iter()
                    .filter_map(|other| {
                        supply.layer(inputs.layer_name(other)).map(|id| (id, other))
                    })
                    .collect();
            }
        }
        for &net in unfinished {
            let cells = &mut self.nets[net];
            // A single-layer guide already opens its first neighbours. For
            // mixed guides, add a second hop only where a via can turn onto
            // that layer without spanning a gap in the guide.
            let single = cells
                .first()
                .is_some_and(|first| cells.iter().all(|c| c.layer == first.layer));
            for hop in 0..2 {
                let extra: Vec<_> = cells
                    .iter()
                    .flat_map(|cell| {
                        neighbours[cell.layer].iter().filter_map(|&(layer, graph)| {
                            (hop == 0
                                || single
                                || cell_has_crossing(&inputs.layers[graph], cell.rect))
                            .then_some(GuideCell {
                                layer,
                                rect: cell.rect,
                            })
                        })
                    })
                    .collect();
                cells.extend(extra);
                cells.sort_unstable();
                cells.dedup();
            }
        }
    }

    /// The number of cells by layer name over every net, in stack order.
    pub fn cells_by_layer(&self, layers: &[String]) -> Vec<(String, usize)> {
        let mut counts: BTreeMap<usize, usize> = BTreeMap::new();
        for cell in self.nets.iter().flatten() {
            *counts.entry(cell.layer).or_default() += 1;
        }
        counts
            .into_iter()
            .map(|(layer, count)| (layers[layer].clone(), count))
            .collect()
    }
}

/// Whether a track and a stop of the requested layer meet inside this GCell.
fn cell_has_crossing(layer: &detailed::Layer, rect: Rect) -> bool {
    let in_cell = |positions: &[i64], low, high| {
        positions
            .get(positions.partition_point(|&p| p < low))
            .is_some_and(|&p| p <= high)
    };
    let (xs, ys) = match layer.direction {
        detailed::Direction::Horizontal => (&layer.stops, &layer.tracks),
        detailed::Direction::Vertical => (&layer.tracks, &layer.stops),
    };
    in_cell(xs, rect.x0, rect.x1) && in_cell(ys, rect.y0, rect.y1)
}

/// The other graph layers a via from graph layer `from` occupies.
fn via_neighbours(inputs: &Inputs, from: usize) -> BTreeSet<usize> {
    inputs
        .vias
        .iter()
        .filter(|via| via.bottom <= from && from <= via.top)
        .flat_map(|via| via.bottom..=via.top)
        .filter(|layer| *layer != from)
        .collect()
}

/// The guides in database units of a coarse route on the GCell grid of
/// `supply`: one per net, from the tree of each net in `coarse` and its
/// cells in `candidates`. A wire edge gives its two cells on its layer, a
/// via edge its cell on both layers. A count mismatch returns
/// [`Error::CandidateSetCount`]. An out-of-grid candidate or tree edge
/// returns the net index and the offending cell or edge.
pub fn guides(
    supply: &Supply,
    candidates: &[BTreeSet<Cell>],
    coarse: &Coarse,
) -> Result<Guides, Error> {
    if candidates.len() != coarse.routes.len() {
        return Err(Error::CandidateSetCount {
            routes: coarse.routes.len(),
            candidate_sets: candidates.len(),
        });
    }
    let (xs, ys) = (supply.x_lines(), supply.y_lines());
    let mut nets = Vec::with_capacity(coarse.routes.len());
    let grid = supply.grid();
    for (net, (edges, cells)) in coarse.routes.iter().zip(candidates).enumerate() {
        let cell_box = |Cell { x, y, layer }| GuideCell {
            layer,
            rect: Rect {
                x0: xs[x],
                y0: ys[y],
                x1: xs[x + 1],
                y1: ys[y + 1],
            },
        };
        let mut found = BTreeSet::new();
        for &cell in cells {
            if !grid.contains(cell) {
                return Err(Error::GuideCandidateOutsideGrid { net, cell });
            }
            found.insert(cell_box(cell));
        }
        for &edge in edges {
            let end = grid
                .edge_end(edge)
                .ok_or(Error::GuideEdgeOutsideGrid { net, edge })?;
            found.insert(cell_box(edge.from));
            found.insert(cell_box(end));
        }
        nets.push(found.into_iter().collect());
    }
    Ok(Guides { nets })
}

/// A routed design and the report of its routing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Routed {
    /// The input design with the `+ ROUTED` wiring of every signal net
    /// added, and the derived `GCELLGRID` statements if it had none;
    /// everything else is as read.
    pub design: Design,
    /// The coarse route the guides came from, per net in the inputs' order.
    pub coarse: Coarse,
    /// The guide of each net, in database units.
    pub guides: Guides,
    /// What each stage did.
    pub report: Report,
}

/// The guided detailed inputs of a placed design, before any detailed
/// search.
#[derive(Debug, Clone)]
pub struct Prepared {
    /// The input design, with the derived `GCELLGRID` if it had none.
    pub design: Design,
    /// Whether the `GCELLGRID` was derived.
    derived: bool,
    /// The capacity grid.
    pub supply: Supply,
    /// The coarse route, per net of [`Self::inputs`].
    pub coarse: Coarse,
    /// The guide of each net.
    pub guides: Guides,
    /// [`Guides::layered`], what each net is routed inside.
    pub regions: Vec<Vec<(usize, Rect)>>,
    /// The union of the regions without the layers opened beside a net's own
    /// (the `regions` of a net whose candidates lie on one layer), grown as
    /// the build grows them: what [`Inputs::graph_split`] counts as the guide.
    pub guide_area: Vec<(usize, Rect)>,
    /// The inputs, with moves built in the regions and near pins alone.
    pub inputs: Inputs,
}

/// Run the stages of [`route`] up to the detailed search. A net the inputs
/// leave out, which [`route`] refuses, is left out here too: this measures
/// the graph of the others.
pub fn guided_inputs(
    design: &Design,
    technology: &Technology,
    options: &Options,
) -> Result<Prepared, Error> {
    let access = inputs::derive_access(design, technology, &[]).map_err(Error::Inputs)?;
    prepare(design, technology, options, &access, &Widening::default())
}

/// What the second attempt of [`route`] adds to the first.
#[derive(Debug, Default)]
struct Widening {
    /// [`Inputs::pin_tracks`] of the first attempt.
    pin_tracks: Vec<(usize, i64)>,
    /// The nets whose guides open their via-neighbour layers.
    open: BTreeSet<usize>,
}

fn prepare(
    design: &Design,
    technology: &Technology,
    options: &Options,
    near: &Inputs,
    widening: &Widening,
) -> Result<Prepared, Error> {
    let mut design = design.clone();
    let derived = design.gcell_grids.is_empty();
    if derived {
        design.gcell_grids =
            supply::derived_gcell_grids(&design, options.gcell_size).map_err(Error::Supply)?;
    }
    let supply = supply::supply(
        &design,
        technology,
        options.via_cost,
        supply::PlacedObstructions::Included,
    )
    .map_err(Error::Supply)?;
    let mut pins = Vec::with_capacity(near.nets.len());
    let mut candidates = Vec::with_capacity(near.nets.len());
    for net in &near.nets {
        let mut cells = BTreeSet::new();
        let mut terminals = Vec::with_capacity(net.terminals.len());
        for terminal in &net.terminals {
            let off_grid = || Error::PinOffGrid {
                net: net.name.clone(),
                terminal: terminal.label.clone(),
            };
            let place = |x, y, layer| {
                let (x, y) = supply.cell(x, y).ok_or_else(off_grid)?;
                let layer = supply.layer(near.layer_name(layer)).ok_or_else(off_grid)?;
                Ok(Cell { x, y, layer })
            };
            let mut places = terminal
                .access
                .iter()
                .map(|access| place(access.node.x, access.node.y, access.node.layer));
            let first = places.next().ok_or_else(off_grid)?;
            terminals.push(first?);
            for cell in places {
                cells.insert(cell?);
            }
            // An off-track via also needs the guide on its pin's layer.
            for access in &terminal.access {
                if let AccessKind::Offset { x, y, .. } = access.kind {
                    cells.insert(place(x, y, access.node.layer - 1)?);
                }
            }
            cells.insert(terminals.last().copied().expect("a terminal"));
        }
        pins.push(terminals);
        candidates.push(cells);
    }
    let coarse = global::route(supply.grid(), &pins, &options.global).map_err(Error::Global)?;
    if !coarse.converged {
        return Err(Error::NotConverged {
            iterations: coarse.iterations,
            overused_edges: coarse.overused_edges,
            total_overuse: coarse.total_overuse,
            worst_edges: coarse
                .worst_edges
                .iter()
                .take(MAX_ERROR_ITEMS)
                .map(|edge| (edge.edge, edge.usage, edge.capacity))
                .collect(),
        });
    }
    let mut guides = guides(&supply, &candidates, &coarse)?;
    guides.widen(near, &supply, &widening.open);
    let (regions, beside) = guides
        .layered_beside(near, &supply)
        .map_err(Error::Detailed)?;
    // The union of the guides, each distinct rectangle once, with the margin
    // the detailed search adds. An out-of-range margin is its error to give.
    let margin = options
        .detailed
        .expansion
        .clamp(0, detailed::MAX_COORDINATE);
    let grown_union = |skip: &[BTreeSet<usize>]| -> Vec<(usize, Rect)> {
        let union: BTreeSet<(usize, [i64; 4])> = regions
            .iter()
            .enumerate()
            .flat_map(|(net, region)| {
                region
                    .iter()
                    .filter(move |(layer, _)| !skip.get(net).is_some_and(|s| s.contains(layer)))
            })
            .map(|&(layer, r)| (layer, [r.x0, r.y0, r.x1, r.y1]))
            .collect();
        union
            .into_iter()
            .map(|(layer, [x0, y0, x1, y1])| (layer, Rect { x0, y0, x1, y1 }.grown(margin)))
            .collect()
    };
    let union = grown_union(&[]);
    let guide_area = grown_union(&beside);
    let inputs = inputs::derive_within(&design, technology, &union, &widening.pin_tracks)
        .map_err(Error::Inputs)?;
    // The guides are per net of `near`, and hold its candidates. Both hold in
    // the second build because the first has every move at each node a
    // candidate can use.
    debug_assert_eq!(near.nets, inputs.nets);
    Ok(Prepared {
        design,
        derived,
        supply,
        coarse,
        guides,
        regions,
        guide_area,
        inputs,
    })
}

/// Route every signal net of a placed design, or say why none of it is
/// written. See the [module documentation](self) for the stages.
pub fn route(design: &Design, technology: &Technology, options: &Options) -> Result<Routed, Error> {
    if let Some(size) = options.gcell_size {
        supply::check_gcell_size(size).map_err(Error::Supply)?;
    }
    let access = whole_access(design, technology, &[])?;
    let mut prepared = prepare(design, technology, options, &access, &Widening::default())?;
    let mut routing = prepared
        .inputs
        .route_guided(&prepared.regions, &options.detailed)
        .map_err(Error::Detailed)?;
    if !routing.success {
        let widening = Widening {
            pin_tracks: access.pin_tracks.clone(),
            open: unfinished(&routing),
        };
        let access = whole_access(design, technology, &widening.pin_tracks)?;
        prepared = prepare(design, technology, options, &access, &widening)?;
        routing = prepared
            .inputs
            .route_guided(&prepared.regions, &options.detailed)
            .map_err(Error::Detailed)?;
    }
    let Prepared {
        mut design,
        derived,
        supply,
        coarse,
        guides,
        regions,
        inputs,
        ..
    } = prepared;
    if !routing.success {
        return Err(unrouted(&routing));
    }
    let mut wiring = routed_wiring(&inputs, &routing)?;
    // The metal before routing, which no patch is owed to.
    let unrouted_design = design.clone();
    for (net, routes) in inputs.nets.iter().zip(&wiring) {
        if !design.nets.iter().any(|known| known.name == net.name) {
            add_regular(&mut design, &net.name);
        }
        if let Some(record) = design.nets.iter_mut().find(|known| known.name == net.name) {
            record.routes.extend(routes.iter().cloned());
        }
    }
    let patches = area::patches(
        &unrouted_design,
        &design,
        technology,
        &inputs,
        &regions,
        &routing.notch_fills,
    )
    .map_err(|failure| match failure {
        area::Failure::Undrawable { net, reason } => Error::Undrawable { net, reason },
        area::Failure::NoPatch { net, layer, bbox } => Error::MinimumArea { net, layer, bbox },
    })?;
    for patch in patches {
        let wire = Route {
            status: RouteStatus::Routed,
            segments: vec![segment(
                &patch.layer,
                vec![point(patch.at.0, patch.at.1, &[patch.rect])],
            )],
        };
        let name = &inputs.nets[patch.net].name;
        if let Some(record) = design.nets.iter_mut().find(|known| known.name == *name) {
            record.routes.push(wire.clone());
        }
        wiring[patch.net].push(wire);
    }
    let mut report = Report::new(
        &design, &supply, &coarse, &guides, &inputs, &routing, &wiring,
    );
    if derived {
        report.grid.source = GridSource::derived(&supply);
    }
    Ok(Routed {
        design,
        coarse,
        guides,
        report,
    })
}

/// The access candidates of every signal net, with `pin_tracks` added to the
/// grids; an error where a net is left out or a retained via is illegal.
fn whole_access(
    design: &Design,
    technology: &Technology,
    pin_tracks: &[(usize, i64)],
) -> Result<Inputs, Error> {
    let access = inputs::derive_access(design, technology, pin_tracks).map_err(Error::Inputs)?;
    check_retained_vias(design, &access.illegal_vias)?;
    if !access.omitted.nets.is_empty() {
        let missing = access.omitted;
        return Err(Error::Unrouted {
            iterations: 0,
            dropped_findings: missing.dropped
                + missing.nets.len().saturating_sub(MAX_ERROR_ITEMS)
                + missing.terminals.len().saturating_sub(MAX_ERROR_ITEMS),
            left_out: bounded(missing.nets),
            findings: bounded(missing.terminals),
        });
    }
    Ok(access)
}

/// A rejected definition is unavailable for new routing. If the input
/// already uses it, the output would retain that violation. Report the first
/// placement even when its definition's diagnostic fell outside the sample.
fn check_retained_vias(
    design: &Design,
    illegal: &BTreeMap<String, &'static str>,
) -> Result<(), Error> {
    if illegal.is_empty() {
        return Ok(());
    }
    for net in design.nets.iter().chain(&design.special_nets) {
        for point in net
            .routes
            .iter()
            .flat_map(|r| &r.segments)
            .flat_map(|s| &s.points)
        {
            for via in &point.vias {
                if let Some(&code) = illegal.get(&via.name) {
                    return Err(Error::IllegalViaPlacement {
                        net: net.name.clone(),
                        via: via.name.clone(),
                        location: point.location,
                        code,
                    });
                }
            }
        }
    }
    Ok(())
}

/// Append an empty `NETS` record named `name`, and its place in the section
/// order: after the last regular record, so no `NETS` section is added. The
/// record states no `USE`, so the place leaves every effective use as it was.
fn add_regular(design: &mut Design, name: &str) {
    design.nets.push(def::Net {
        name: name.to_owned(),
        connections: Vec::new(),
        purpose: None,
        non_default_rule: None,
        routes: Vec::new(),
    });
    if !design.net_order.is_empty() {
        let at = design
            .net_order
            .iter()
            .rposition(|kind| *kind == NetKind::Regular)
            .map_or(design.net_order.len(), |last| last + 1);
        design.net_order.insert(at, NetKind::Regular);
    }
}

/// The error of a detailed route that did not succeed: its first findings and
/// the number of all the others.
fn unrouted(routing: &Detailed) -> Error {
    let omitted = routing.findings.len().saturating_sub(MAX_ERROR_ITEMS);
    Error::Unrouted {
        iterations: routing.iterations,
        left_out: Vec::new(),
        findings: bounded(routing.findings.iter().map(|f| format!("{f:?}")).collect()),
        dropped_findings: routing.dropped_findings + omitted,
    }
}

/// The nets a finding of `routing` names.
fn unfinished(routing: &Detailed) -> BTreeSet<usize> {
    let mut nets = BTreeSet::new();
    for finding in &routing.findings {
        match finding {
            Finding::Inaccessible { net, .. }
            | Finding::SearchExhausted { net, .. }
            | Finding::SameNetSpacingUnverified { net, .. } => {
                nets.insert(*net);
            }
            Finding::Contested { nets: pair, .. }
            | Finding::SharedNode { nets: pair, .. }
            | Finding::Conflict { nets: pair, .. } => nets.extend(pair),
        }
    }
    nets
}

/// The first `MAX_ERROR_ITEMS` items.
fn bounded<T>(mut items: Vec<T>) -> Vec<T> {
    items.truncate(MAX_ERROR_ITEMS);
    items
}

/// The points of a wire without those a straight run can do without: a point
/// stays when it is an end, carries a via, or turns the run.
fn straightened(points: Vec<RoutePoint>) -> Vec<RoutePoint> {
    let mut kept: Vec<RoutePoint> = Vec::with_capacity(points.len());
    for point in points {
        let turn = match (
            kept.last(),
            kept.len().checked_sub(2).and_then(|i| kept.get(i)),
        ) {
            (Some(before), Some(first)) => {
                let (a, b, c) = (first.location, before.location, point.location);
                before.vias.is_empty()
                    && a.0.cmp(&b.0) == b.0.cmp(&c.0)
                    && a.1.cmp(&b.1) == b.1.cmp(&c.1)
            }
            _ => false,
        };
        if turn {
            kept.pop();
        }
        kept.push(point);
    }
    kept
}

/// A graph node as a sorted key: its layer and position.
type Key = (usize, i64, i64);

/// An edge of a route between two nodes: a wire, or via `usize` bottom to top.
#[derive(Debug, Clone, Copy)]
enum Link {
    Wire,
    Via(usize),
}

fn key(node: detailed::Node) -> Key {
    (node.layer, node.x, node.y)
}

fn other(link: (Key, Key), from: Key) -> Key {
    if link.0 == from {
        link.1
    } else {
        link.0
    }
}

/// The one edge of `remaining` at `node`, when there is exactly one.
fn sole(remaining: &BTreeSet<(Key, Key)>, at: &[(Key, Key)]) -> Option<(Key, Key)> {
    let mut found = at.iter().filter(|link| remaining.contains(link));
    let first = found.next().copied();
    first.filter(|_| found.next().is_none())
}

fn point(x: i64, y: i64, patches: &[[i64; 4]]) -> RoutePoint {
    RoutePoint {
        location: (x, y),
        extension: Some(0),
        vias: Vec::new(),
        patches: patches.to_vec(),
    }
}

fn segment(layer: &str, points: Vec<RoutePoint>) -> RouteSegment {
    RouteSegment {
        layer: layer.to_owned(),
        width: None,
        taper: None,
        shape: None,
        points,
    }
}

/// DEF path coordinates, end extensions and patch edges use whole DBU.
fn whole_dbu(doubled: i128, net: &str) -> Result<i64, Error> {
    i64::try_from(doubled / 2)
        .ok()
        .filter(|_| doubled % 2 == 0)
        .ok_or_else(|| Error::HalfDbu {
            net: net.to_owned(),
        })
}

/// Draw the moves and the exact notch fills accepted by the detailed
/// search. This also applies to the joined portions of a partial route.
pub fn routed_wiring(inputs: &Inputs, routing: &Detailed) -> Result<Vec<Vec<Route>>, Error> {
    let mut wires = wiring(inputs, &routing.routes)?;
    for fill in &routing.notch_fills {
        let [x0, y0, x1, y1] = fill.rect;
        let dbu = |edge| whole_dbu(edge, &inputs.nets[fill.net].name);
        let patch = [0, 0, dbu(x1 - x0)?, dbu(y1 - y0)?];
        wires[fill.net].push(Route {
            status: RouteStatus::Routed,
            segments: vec![segment(
                inputs.layer_name(fill.layer),
                vec![point(dbu(x0)?, dbu(y0)?, &[patch])],
            )],
        });
    }
    Ok(wires)
}

/// Write the centerline of a terminal stub and keep the rectangles needed
/// for its landing. An extractor follows path points to find terminals.
fn access_wiring(
    inputs: &Inputs,
    id: detailed::AccessId,
    stubs: &mut Vec<Route>,
    patches: &mut BTreeMap<Key, Vec<[i64; 4]>>,
) -> Result<(), Error> {
    let access = inputs.access(id).expect("a move of the graph");
    let (layer, x, y) = key(access.node);
    let dbu = |edge| whole_dbu(edge, &inputs.nets[id.net].name);
    let mut fills = access.shapes.as_slice();
    let mut end = [x, y];
    let mut extension = 0;
    let mut path = Vec::new();
    if let Some(axis) = access.stub_axis(inputs.layers[layer].direction) {
        let (stroke, landing) = fills.split_first().expect("a stub has a stroke");
        let near = 2 * i128::from(end[axis]);
        end[axis] = dbu(if near == stroke[axis] {
            stroke[axis + 2]
        } else {
            stroke[axis]
        })?;
        fills = landing;
    } else if let AccessKind::Offset { x: vx, y: vy, .. } = access.kind {
        end = [vx, vy];
        // The stroke has a square cap at both ends. At a coincident via
        // keep that square as a patch. The via reference draws its own pads.
        let stroke = &fills[0];
        fills = if end == [x, y] { &fills[..1] } else { &[] };
        extension = dbu(2 * i128::from(x.min(vx)) - stroke[0])?;
    } else if let Some(contact) = inputs.pad_path(id) {
        path = contact;
    }
    if end != [x, y] {
        path.push(end);
    }
    if !path.is_empty() {
        let points = std::iter::once([x, y]).chain(path).map(|[x, y]| {
            let mut p = point(x, y, &[]);
            p.extension = Some(extension);
            p
        });
        stubs.push(Route {
            status: RouteStatus::Routed,
            segments: vec![segment(inputs.layer_name(layer), points.collect())],
        });
    }
    if !fills.is_empty() || access.shapes.is_empty() {
        let at = patches.entry(key(access.node)).or_default();
        for &[x0, y0, x1, y1] in fills {
            at.push([dbu(x0)? - x, dbu(y0)? - y, dbu(x1)? - x, dbu(y1)? - y]);
        }
    }
    Ok(())
}

/// The `+ ROUTED` wiring of the moves of each net, in the order of
/// [`Inputs::nets`]. To draw a search result including its accepted notch
/// fills, use [`routed_wiring`].
pub fn wiring(inputs: &Inputs, routes: &[Vec<Move>]) -> Result<Vec<Vec<Route>>, Error> {
    let mut out = Vec::with_capacity(routes.len());
    for route in routes {
        let mut links: BTreeMap<(Key, Key), Link> = BTreeMap::new();
        let mut stubs = Vec::new();
        let mut patches_at = BTreeMap::new();
        for &m in route {
            match m {
                Move::Wire { from, to } => {
                    let (a, b) = (key(from), key(to));
                    links.insert((a.min(b), a.max(b)), Link::Wire);
                }
                Move::Via { via, x, y } => {
                    let bottom = key(detailed::Node {
                        layer: inputs.vias[via].bottom,
                        x,
                        y,
                    });
                    let top = key(detailed::Node {
                        layer: inputs.vias[via].top,
                        x,
                        y,
                    });
                    links.insert((bottom, top), Link::Via(via));
                }
                Move::Access(id) => access_wiring(inputs, id, &mut stubs, &mut patches_at)?,
            }
        }
        let mut at: BTreeMap<Key, Vec<(Key, Key)>> = BTreeMap::new();
        for &link in links.keys() {
            at.entry(link.0).or_default().push(link);
            at.entry(link.1).or_default().push(link);
        }
        let mut wires = Vec::new();
        for (layer, x, y, via) in inputs.offset_vias(route) {
            let at = key(detailed::Node { layer, x, y });
            let mut origin = point(at.1, at.2, &[]);
            origin.vias.push(ViaReference {
                name: inputs.vias[via].name.clone(),
                orientation: None,
            });
            wires.push(Route {
                status: RouteStatus::Routed,
                segments: vec![segment(inputs.layer_name(at.0), vec![origin])],
            });
        }
        let mut remaining: BTreeSet<(Key, Key)> = links.keys().copied().collect();
        while let Some(first) = remaining.pop_first() {
            let mut chain = vec![first];
            let mut back = Vec::new();
            let mut node = first.1;
            while let Some(next) = sole(&remaining, &at[&node]) {
                remaining.remove(&next);
                chain.push(next);
                node = other(next, node);
            }
            let mut node = first.0;
            while let Some(next) = sole(&remaining, &at[&node]) {
                remaining.remove(&next);
                let far = other(next, node);
                back.push((next, far));
                node = far;
            }
            let start = back.last().map_or(first.0, |(_, far)| *far);
            let ordered = back.iter().rev().map(|(link, _)| *link).chain(chain);
            let mut points = vec![point(start.1, start.2, &[])];
            let mut current = start;
            let mut segments = Vec::new();
            for link in ordered {
                let next = other(link, current);
                if let Link::Via(via) = links[&link] {
                    points.last_mut().expect("a point").vias.push(ViaReference {
                        name: inputs.vias[via].name.clone(),
                        orientation: None,
                    });
                    segments.push(segment(inputs.layer_name(current.0), straightened(points)));
                    points = vec![point(next.1, next.2, &[])];
                } else {
                    points.push(point(next.1, next.2, &[]));
                }
                current = next;
            }
            if points.len() > 1 {
                segments.push(segment(inputs.layer_name(current.0), straightened(points)));
            }
            wires.push(Route {
                status: RouteStatus::Routed,
                segments,
            });
        }
        wires.extend(stubs);
        // OpenRCX orders a net starting from its first path. Write its
        // connected wires and vias before the one-point terminal patches.
        for (node, patches) in &patches_at {
            // One segment per patch: see the module's `# Wiring`. A node with
            // no patch keeps its bare point.
            let layer = inputs.layer_name(node.0);
            let at_node = |patches| segment(layer, vec![point(node.1, node.2, patches)]);
            let segments = if patches.is_empty() {
                vec![at_node(&[])]
            } else {
                patches.chunks(1).map(at_node).collect()
            };
            wires.push(Route {
                status: RouteStatus::Routed,
                segments,
            });
        }
        out.push(wires);
    }
    Ok(out)
}

/// A count by name, sorted as the report says.
pub type ByName = Vec<(String, u64)>;

/// Where the GCell grid came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GridSource {
    /// The `GCELLGRID` statements of the input DEF.
    Read,
    /// [`supply::derived_gcell_grids`], with its steps `(x, y)` in database
    /// units.
    Derived {
        /// The step of every cell but the last of each axis.
        step: (Dbu, Dbu),
        /// The step of the last cell of each axis.
        last_step: (Dbu, Dbu),
    },
}

impl GridSource {
    /// The steps of the derived grid of `supply`.
    fn derived(supply: &Supply) -> Self {
        // A derived grid has two lines or more, inside the die on each axis.
        let steps = |lines: &[Dbu]| {
            (
                lines[1] - lines[0],
                lines[lines.len() - 1] - lines[lines.len() - 2],
            )
        };
        let ((x, x_last), (y, y_last)) = (steps(supply.x_lines()), steps(supply.y_lines()));
        Self::Derived {
            step: (x, y),
            last_step: (x_last, y_last),
        }
    }
}

/// The GCell grid the coarse route ran on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GridReport {
    /// The columns of the grid.
    pub columns: usize,
    /// The rows of the grid.
    pub rows: usize,
    /// The layers of the stack, and their names from the bottom.
    pub layers: (usize, Vec<String>),
    /// Whether the grid was read or derived.
    pub source: GridSource,
}

/// The coarse route and how its negotiation went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoarseReport {
    /// The iterations run.
    pub iterations: u32,
    /// The wire edges of every tree.
    pub wire_edges: u64,
    /// The via edges of every tree.
    pub via_edges: u64,
    /// The overuse at the end of the first iterations, at most
    /// [`MAX_HISTORY`] of them, and the iterations beyond.
    pub history: (Vec<global::Iteration>, usize),
}

/// The detailed route and how its negotiation went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetailedReport {
    /// The iterations run.
    pub iterations: u32,
    /// The nodes settled by all searches.
    pub expansions: u64,
    /// The findings at the end of the first iterations, at most
    /// [`detailed::MAX_FINDINGS`] of them, and the iterations beyond.
    pub history: (Vec<detailed::Iteration>, usize),
}

/// What a net's route cost, in database units and by layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetReport {
    /// The net.
    pub name: String,
    /// Its terminals.
    pub terminals: usize,
    /// Distinct (layer, column, row) cells before expanding the guide.
    pub guide_cells: usize,
    /// The length of its wires and attachment strokes.
    pub wirelength: u64,
    /// The wirelength by layer name, in stack order.
    pub by_layer: ByName,
    /// Its vias.
    pub vias: u64,
    /// The vias by name, sorted.
    pub by_via: ByName,
    /// The terminal attachments drawn.
    pub attachments: usize,
    /// The `+ ROUTED` wires written.
    pub wires: usize,
}

/// The report of a routing, as [`Report::to_json`] writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    /// The design.
    pub design: String,
    /// The GCell grid.
    pub grid: GridReport,
    /// The coarse route.
    pub coarse: CoarseReport,
    /// The sum of per-net distinct cell counts on each layer, before expansion.
    pub guides: Vec<(String, usize)>,
    /// The detailed route.
    pub detailed: DetailedReport,
    /// Input diagnostics as `status subject: message`, followed by what the
    /// detailed stage could not verify.
    pub findings: Vec<String>,
    /// The findings beyond the bounds of the inputs and the detailed route.
    pub dropped_findings: usize,
    /// The violations the detailed route left: always zero in a report,
    /// since a route with one is [`Error::Unrouted`].
    pub violations: usize,
    /// Unsupported and unverified findings, including omitted diagnostics.
    pub unverified: usize,
    /// Illegal via definitions excluded from the graph and unused by the design.
    pub unused_illegal_vias: usize,
    /// Each routed net. [`Report::to_json`] lists at most
    /// [`MAX_REPORT_NETS`] of them and counts the rest as omitted.
    pub nets: Vec<NetReport>,
    /// Routed nets that are not in `nets`.
    pub nets_omitted: usize,
}

impl Report {
    fn new(
        design: &Design,
        supply: &Supply,
        coarse: &Coarse,
        guides: &Guides,
        inputs: &Inputs,
        routing: &Detailed,
        wiring: &[Vec<Route>],
    ) -> Self {
        let mut nets = Vec::with_capacity(routing.routes.len());
        for (((net, guide), route), wires) in inputs
            .nets
            .iter()
            .zip(&guides.nets)
            .zip(&routing.routes)
            .zip(wiring)
        {
            let mut by_layer: BTreeMap<usize, u64> = BTreeMap::new();
            let mut by_via: BTreeMap<String, u64> = BTreeMap::new();
            let (mut wirelength, mut vias, mut attachments) = (0u64, 0u64, 0usize);
            for &m in route {
                match m {
                    Move::Wire { from, to } => {
                        let length =
                            (from.x - to.x).unsigned_abs() + (from.y - to.y).unsigned_abs();
                        wirelength += length;
                        *by_layer.entry(from.layer).or_default() += length;
                    }
                    Move::Via { via, .. } => {
                        vias += 1;
                        *by_via.entry(inputs.vias[via].name.clone()).or_default() += 1;
                    }
                    Move::Access(id) => {
                        attachments += 1;
                        let access = inputs.access(id).expect("a move of the graph");
                        wirelength += access.cost;
                        *by_layer.entry(access.node.layer).or_default() += access.cost;
                    }
                }
            }
            for (.., via) in inputs.offset_vias(route) {
                vias += 1;
                *by_via.entry(inputs.vias[via].name.clone()).or_default() += 1;
            }
            nets.push(NetReport {
                name: net.name.clone(),
                terminals: net.terminals.len(),
                guide_cells: guide.len(),
                wirelength,
                by_layer: by_layer
                    .into_iter()
                    .map(|(layer, length)| (inputs.layer_name(layer).to_owned(), length))
                    .collect(),
                vias,
                by_via: by_via.into_iter().collect(),
                attachments,
                wires: wires.len(),
            });
        }
        Report {
            design: design.name.clone(),
            grid: GridReport {
                columns: supply.x_lines().len() - 1,
                rows: supply.y_lines().len() - 1,
                layers: (supply.grid().layer_count(), supply.layers().to_vec()),
                source: GridSource::Read,
            },
            coarse: CoarseReport {
                iterations: coarse.iterations,
                wire_edges: coarse.wirelength,
                via_edges: coarse.vias,
                history: (coarse.history.clone(), coarse.history_dropped),
            },
            guides: guides.cells_by_layer(supply.layers()),
            detailed: DetailedReport {
                iterations: routing.iterations,
                expansions: routing.expansions,
                history: (routing.history.clone(), routing.history_dropped),
            },
            findings: inputs
                .findings
                .iter()
                .map(|f| format!("{} {}: {}", f.status.as_str(), f.subject, f.message))
                .collect(),
            // A successful detailed route carries no finding of its own.
            dropped_findings: inputs.dropped_findings,
            violations: 0,
            unverified: inputs.unverified,
            unused_illegal_vias: inputs.illegal_vias.len(),
            nets,
            nets_omitted: 0,
        }
    }

    /// The wirelength by layer, in stack order, and the vias by name over
    /// every net, sorted.
    pub fn totals(&self) -> (u64, ByName, u64, ByName) {
        let mut by_layer: BTreeMap<String, u64> = BTreeMap::new();
        let mut by_via: BTreeMap<String, u64> = BTreeMap::new();
        let (mut wirelength, mut vias) = (0u64, 0u64);
        for net in &self.nets {
            wirelength += net.wirelength;
            vias += net.vias;
            for (layer, length) in &net.by_layer {
                *by_layer.entry(layer.clone()).or_default() += length;
            }
            for (via, count) in &net.by_via {
                *by_via.entry(via.clone()).or_default() += count;
            }
        }
        let mut layers: Vec<(String, u64)> = by_layer.into_iter().collect();
        layers.sort_by_key(|(layer, _)| {
            self.grid
                .layers
                .1
                .iter()
                .position(|known| known == layer)
                .unwrap_or(usize::MAX)
        });
        (wirelength, layers, vias, by_via.into_iter().collect())
    }

    /// The JSON of the [`SCHEMA`].
    pub fn to_json(&self) -> String {
        let mut out = String::new();
        let mut w = Writer::new(&mut out);
        w.begin_object();
        w.key("schema");
        w.string(SCHEMA);
        w.key("design");
        w.string(&self.design);
        w.key("grid");
        w.begin_object();
        w.key("columns");
        w.usize(self.grid.columns);
        w.key("rows");
        w.usize(self.grid.rows);
        w.key("layers");
        w.usize(self.grid.layers.0);
        w.key("layer_names");
        w.begin_array();
        for layer in &self.grid.layers.1 {
            w.string(layer);
        }
        w.end_array();
        w.key("source");
        match self.grid.source {
            GridSource::Read => w.string("read"),
            GridSource::Derived { step, last_step } => {
                w.string("derived");
                for (key, (x, y)) in [("step", step), ("last_step", last_step)] {
                    w.key(key);
                    w.begin_object();
                    w.key("x");
                    w.int(i128::from(x));
                    w.key("y");
                    w.int(i128::from(y));
                    w.end_object();
                }
            }
        }
        w.end_object();
        w.key("coarse");
        w.begin_object();
        w.key("iterations");
        w.int(i128::from(self.coarse.iterations));
        w.key("wire_edges");
        w.int(i128::from(self.coarse.wire_edges));
        w.key("via_edges");
        w.int(i128::from(self.coarse.via_edges));
        w.key("history");
        w.begin_array();
        for iteration in &self.coarse.history.0 {
            w.begin_object();
            w.key("iteration");
            w.int(i128::from(iteration.iteration));
            w.key("overused_edges");
            w.usize(iteration.overused_edges);
            w.key("total_overuse");
            w.int(i128::from(iteration.total_overuse));
            w.end_object();
        }
        w.end_array();
        w.key("history_omitted");
        w.usize(self.coarse.history.1);
        w.end_object();
        w.key("guides");
        w.begin_object();
        for (layer, count) in &self.guides {
            w.key(layer);
            w.usize(*count);
        }
        w.end_object();
        w.key("detailed");
        w.begin_object();
        w.key("iterations");
        w.int(i128::from(self.detailed.iterations));
        w.key("expansions");
        w.int(i128::from(self.detailed.expansions));
        w.key("history");
        w.begin_array();
        for iteration in &self.detailed.history.0 {
            w.begin_object();
            w.key("iteration");
            w.int(i128::from(iteration.iteration));
            w.key("unjoined");
            w.usize(iteration.unjoined);
            w.key("violations");
            w.usize(iteration.violations);
            w.end_object();
        }
        w.end_array();
        w.key("history_omitted");
        w.usize(self.detailed.history.1);
        w.end_object();
        w.key("findings");
        w.begin_array();
        for finding in &self.findings {
            w.string(finding);
        }
        w.end_array();
        w.key("dropped_findings");
        w.usize(self.dropped_findings);
        w.key("nets");
        w.begin_array();
        for net in self.nets.iter().take(MAX_REPORT_NETS) {
            w.begin_object();
            w.key("name");
            w.string(&net.name);
            w.key("terminals");
            w.usize(net.terminals);
            w.key("guide_cells");
            w.usize(net.guide_cells);
            w.key("wirelength");
            w.int(i128::from(net.wirelength));
            w.key("by_layer");
            w.begin_object();
            for (layer, length) in &net.by_layer {
                w.key(layer);
                w.int(i128::from(*length));
            }
            w.end_object();
            w.key("vias");
            w.int(i128::from(net.vias));
            w.key("by_via");
            w.begin_object();
            for (via, count) in &net.by_via {
                w.key(via);
                w.int(i128::from(*count));
            }
            w.end_object();
            w.key("attachments");
            w.usize(net.attachments);
            w.key("wires");
            w.usize(net.wires);
            w.end_object();
        }
        w.end_array();
        let omitted = self.nets_omitted + self.nets.len().saturating_sub(MAX_REPORT_NETS);
        w.key("nets_omitted");
        w.usize(omitted);
        let (wirelength, by_layer, vias, by_via) = self.totals();
        w.key("totals");
        w.begin_object();
        w.key("nets");
        w.usize(self.nets.len() + self.nets_omitted);
        w.key("wirelength");
        w.int(i128::from(wirelength));
        w.key("by_layer");
        w.begin_object();
        for (layer, length) in &by_layer {
            w.key(layer);
            w.int(i128::from(*length));
        }
        w.end_object();
        w.key("vias");
        w.int(i128::from(vias));
        w.key("by_via");
        w.begin_object();
        for (via, count) in &by_via {
            w.key(via);
            w.int(i128::from(*count));
        }
        w.end_object();
        w.key("violations");
        w.usize(self.violations);
        w.key("unrouted");
        w.int(0);
        w.key("unverified");
        w.usize(self.unverified);
        w.key("unused_illegal_vias");
        w.usize(self.unused_illegal_vias);
        w.end_object();
        w.end_object();
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_retry_reaches_a_parallel_layer_along_a_mixed_guide() {
        let tech = crate::lef::parse(include_str!(
            "../../tests/fixtures/sky130_like/technology.lef"
        ))
        .unwrap();
        let design = def::parse(
            "VERSION 5.8 ; DESIGN t ; UNITS DISTANCE MICRONS 1000 ;
            DIEAREA ( 0 0 ) ( 2800 2800 ) ;
            GCELLGRID X 0 DO 3 STEP 1400 ; GCELLGRID Y 0 DO 3 STEP 1400 ; END DESIGN",
        )
        .unwrap();
        let inputs = inputs::derive(&design, &tech).unwrap();
        let supply =
            supply::supply(&design, &tech, 1, supply::PlacedObstructions::Included).unwrap();
        let cell = |name, x| GuideCell {
            layer: supply.layer(name).unwrap(),
            rect: Rect {
                x0: x,
                y0: 0,
                x1: x + 1400,
                y1: 1400,
            },
        };
        let guide = vec![cell("Lok", 0), cell("S1", 1400)];
        let mut guides = Guides {
            nets: vec![guide.clone(), guide.clone()],
        };
        guides.widen(&inputs, &supply, &BTreeSet::from([0]));
        assert!(guides.nets[0].contains(&cell("S2", 0)));
        assert_eq!(guides.nets[1], guide);
    }

    #[test]
    fn the_json_counts_the_nets_it_does_not_list_and_totals_them() {
        let net = NetReport {
            name: "n".to_owned(),
            terminals: 2,
            guide_cells: 1,
            wirelength: 1,
            by_layer: Vec::new(),
            vias: 0,
            by_via: Vec::new(),
            attachments: 0,
            wires: 1,
        };
        let report = Report {
            design: "d".to_owned(),
            grid: GridReport {
                columns: 1,
                rows: 1,
                layers: (0, Vec::new()),
                source: GridSource::Read,
            },
            coarse: CoarseReport {
                iterations: 1,
                wire_edges: 0,
                via_edges: 0,
                history: (Vec::new(), 0),
            },
            guides: Vec::new(),
            detailed: DetailedReport {
                iterations: 1,
                expansions: 0,
                history: (Vec::new(), 0),
            },
            findings: Vec::new(),
            dropped_findings: 0,
            violations: 0,
            unverified: 0,
            unused_illegal_vias: 0,
            nets: vec![net; MAX_REPORT_NETS + 1],
            nets_omitted: 0,
        };
        let json = report.to_json();
        assert!(json.contains("\"nets_omitted\":1,"), "{json}");
        assert!(json.contains("\"totals\":{\"nets\":1001,\"wirelength\":1001,"));
    }
}
