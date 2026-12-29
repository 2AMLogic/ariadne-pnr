//! Detailed placement: local moves that shorten the wires of a legal
//! placement and keep it legal.
//!
//! [`improve`] takes a design that [`legalize::verify`] accepts and applies
//! two kinds of move, pass after pass, keeping a move only when it lowers the
//! total half-perimeter wirelength (HPWL):
//!
//! - **Global swap and shift.** For each movable cell, the bounding boxes of
//!   its nets without it, less the offsets of its pins on them, give by their
//!   median where its wirelength is least. Near that point, on the sites to
//!   either side of it in the three nearest rows, the
//!   cell is tried in the free gaps (which includes sliding it within the gap
//!   it is in) and exchanged with cells of its own width. The best of those
//!   candidates is kept.
//! - **Local reordering.** Every window of [`DetailOptions::window`]
//!   consecutive cells of a run of free sites is tried in every order. The
//!   gaps between the positions of the window stay where they are, so the
//!   window covers the same sites in every order.
//!
//! # Sources
//!
//! The global swap, the local reordering and their alternation follow M. Pan,
//! N. Viswanathan and C. Chu, “An Efficient and Effective Detailed Placement
//! Algorithm”, International Conference on Computer-Aided Design (ICCAD),
//! 2005. The median as the optimal position of one cell follows S. Goto, “An
//! Efficient Algorithm for the Two-Dimensional Placement Problem in
//! Electrical Circuit Layout”, IEEE Transactions on Circuits and Systems 28,
//! 1981.
//!
//! # What is kept
//!
//! The HPWL is the `wirelength.total_hpwl` of [`crate::metrics`]: every
//! regular net, over the centres of the LEF pin boxes, so the orientation of
//! a cell counts. It never rises. Rows, sites, fixed footprints, halos,
//! blockages, `PARTIAL` capacities, regions and allowed orientations hold as
//! [`legalize::verify`] reads them, and [`improve`] checks its result with it
//! before returning. A cell keeps its orientation while it moves between rows
//! of one orientation, and otherwise takes the one the row gives it.
//!
//! With [`DetailOptions::net_weights`], as a timing-driven placement gives
//! them, a move must also not raise the weighted HPWL. One critical net may
//! still grow when another of at least its weighted length shrinks. Cohesion,
//! periphery and `GUIDE` terms of the global placer are no part of HPWL, and
//! the moves may undo some of what they did.
//!
//! # Bounds and determinism
//!
//! A *move tried* is one candidate examined, legal or not. A run examines at
//! most [`DetailOptions::move_budget`] of them and makes at most
//! [`MAX_PASSES`] passes; a window of `k` cells has `k! - 1` candidates and
//! `k` is at most [`MAX_WINDOW`]. Cells, rows and candidates are taken in a
//! fixed order with no randomness, so equal inputs give identical results.

use crate::def::{Connection, Design, Orientation, Placement, Position};
use crate::geometry::Dbu;
use crate::lef::Technology;
use crate::legalize::{self, ClassRuns, LegalizeError, Regions, View, ViewCell, ViewRow};
use crate::metrics::geometry::{by_name, Library, Scale};
use crate::metrics::{pin_bounds, Code, Collector, HalfDbu, MetricsError};
use std::collections::HashMap;
use std::fmt;

/// The default of [`DetailOptions::move_budget`].
pub const DEFAULT_MOVE_BUDGET: u64 = 2_000_000;
/// The default of [`DetailOptions::window`].
pub const DEFAULT_WINDOW: usize = 3;
/// The widest window that [`improve`] takes.
pub const MAX_WINDOW: usize = 6;
/// The most passes over the design.
pub const MAX_PASSES: usize = 32;

/// Rows tried around the optimal position of a cell.
const NEAR_ROWS: usize = 3;
/// Cells and gaps tried on either side of the optimal position in a row.
const NEAR_CELLS: usize = 3;

/// The options of [`improve`].
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct DetailOptions {
    /// The most moves tried.
    pub move_budget: u64,
    /// Cells in a reordering window, 2 to [`MAX_WINDOW`].
    pub window: usize,
    /// Weights of nets by name; a net without one weighs one. A move must not
    /// raise the weighted HPWL.
    pub net_weights: Vec<(String, f64)>,
}

impl Default for DetailOptions {
    fn default() -> Self {
        Self {
            move_budget: DEFAULT_MOVE_BUDGET,
            window: DEFAULT_WINDOW,
            net_weights: Vec::new(),
        }
    }
}

/// Why a run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetailStop {
    /// A whole pass kept no move.
    Converged,
    /// [`DetailOptions::move_budget`] moves were tried.
    MoveBudget,
    /// [`MAX_PASSES`] passes were made.
    PassLimit,
}

impl DetailStop {
    /// The spelling in reports.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Converged => "converged",
            Self::MoveBudget => "move_budget",
            Self::PassLimit => "pass_limit",
        }
    }
}

/// What a run did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct DetailStats {
    pub move_budget: u64,
    pub window: usize,
    /// Passes begun.
    pub passes: usize,
    pub stop: DetailStop,
    pub moves_tried: u64,
    pub moves_kept: u64,
    pub hpwl_before: HalfDbu,
    pub hpwl_after: HalfDbu,
}

/// The improved design and what it took.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Improved {
    pub design: Design,
    pub stats: DetailStats,
    /// [`legalize::region_compliance`] of [`Self::design`]; `None` for a
    /// design without regions.
    pub regions: Option<Regions>,
}

/// Why a placement could not be improved.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum DetailError {
    /// The named option is out of its range.
    InvalidOption(&'static str),
    /// The design holds what the legalizer cannot read.
    Legalize(LegalizeError),
    /// A net or a macro cannot be measured.
    Metrics(MetricsError),
    /// The placement given has this many violations of [`legalize::verify`].
    Illegal(u64),
    /// The result failed [`legalize::verify`]: a defect of this module.
    Unverified(u64),
}

impl fmt::Display for DetailError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidOption(name) => write!(f, "option {name} is out of range"),
            Self::Legalize(error) => error.fmt(f),
            Self::Metrics(error) => error.fmt(f),
            Self::Illegal(count) => write!(
                f,
                "detailed placement needs a legal placement (violation count: {count})"
            ),
            Self::Unverified(count) => write!(
                f,
                "detailed placement verification failed (violation count: {count})"
            ),
        }
    }
}

impl std::error::Error for DetailError {}

impl From<LegalizeError> for DetailError {
    fn from(error: LegalizeError) -> Self {
        Self::Legalize(error)
    }
}

/// Shortens the wires of the legal placement of `design` with local moves,
/// as the module documentation describes. The input is not modified.
///
/// # Errors
///
/// Rejects options out of range, a design that [`legalize::verify`] cannot
/// read or does not accept, and a net or macro that [`crate::metrics`] cannot
/// measure.
pub fn improve(
    design: &Design,
    technology: &Technology,
    options: &DetailOptions,
) -> Result<Improved, DetailError> {
    if !(2..=MAX_WINDOW).contains(&options.window) {
        return Err(DetailError::InvalidOption("window"));
    }
    if options
        .net_weights
        .iter()
        .any(|(_, weight)| !(weight.is_finite() && *weight >= 0.0))
    {
        return Err(DetailError::InvalidOption("net_weights"));
    }
    let verification = legalize::verify(design, technology)?;
    if !verification.is_legal() {
        return Err(DetailError::Illegal(verification.violation_count));
    }
    let membership = design.region_membership().map_err(LegalizeError::from)?;
    let view = legalize::view(design, technology, &membership)?;
    let mut state = State::new(design, technology, view, options)?;
    let hpwl_before = HalfDbu(state.total());
    let (passes, stop) = state.run(options.window);

    let mut improved = design.clone();
    for cell in &state.cells {
        let component = &mut improved.components[cell.component];
        if let Placement::Placed(position) = &mut component.placement {
            // The location is that of the footprint's lower left corner for
            // the horizontal orientations a row takes.
            position.location = (cell.x, state.rows[cell.row].y);
            position.orientation = cell.orientation;
        }
    }
    let verification = legalize::verify(&improved, technology)?;
    if !verification.is_legal() {
        return Err(DetailError::Unverified(verification.violation_count));
    }
    let regions = if improved.regions.is_empty() {
        None
    } else {
        Some(legalize::region_compliance_with(
            &improved,
            technology,
            &membership,
        )?)
    };
    let stats = DetailStats {
        move_budget: options.move_budget,
        window: options.window,
        passes,
        stop,
        moves_tried: state.tried,
        moves_kept: state.kept,
        hpwl_before,
        hpwl_after: HalfDbu(state.total()),
    };
    Ok(Improved {
        design: improved,
        stats,
        regions,
    })
}

/// Twice the coordinates of a box: `[x_low, y_low, x_high, y_high]`.
type Bounds = [i128; 4];

const EMPTY: Bounds = [i128::MAX, i128::MAX, i128::MIN, i128::MIN];

fn include(bounds: &mut Bounds, x: i128, y: i128) {
    *bounds = [
        bounds[0].min(x),
        bounds[1].min(y),
        bounds[2].max(x),
        bounds[3].max(y),
    ];
}

fn half_perimeter(bounds: Bounds) -> i128 {
    if bounds[0] > bounds[2] {
        0
    } else {
        bounds[2] - bounds[0] + bounds[3] - bounds[1]
    }
}

struct Net {
    /// The box of the endpoints that never move.
    fixed: Bounds,
    /// Cell and pin of the others.
    moving: Vec<(usize, usize)>,
    weight: f64,
    hpwl: i128,
}

/// The box of the other endpoints of a net, and the box of the pin offsets of
/// one cell on it in one orientation, both in twice the DBU.
type Span = (Bounds, usize);

/// The middle of the medians of the positions at which a box of pins reaches
/// the low and the high side of the box of the other endpoints: the sum of the
/// two medians, so four times a DBU coordinate. The HPWL of one cell is least
/// there, along one axis.
fn median_sum(mut reach: Vec<i128>) -> i128 {
    reach.sort_unstable();
    reach[(reach.len() - 1) / 2] + reach[reach.len() / 2]
}

/// The DBU coordinates at or next to `sum / 4`, below and above.
fn around(sum: i128) -> (Dbu, Dbu) {
    let clamp = |v: i128| v.clamp(Dbu::MIN.into(), Dbu::MAX.into()) as Dbu;
    (clamp(sum.div_euclid(4)), clamp(-(-sum).div_euclid(4)))
}

/// Where a cell goes.
#[derive(Debug, Clone, Copy)]
struct Place {
    cell: usize,
    row: usize,
    x: Dbu,
    orientation: Orientation,
}

/// The limbs of an [`Exact`]: a finite weight reaches 2^2098 of its units,
/// which leaves 2^206 for the changes and the number of nets.
const LIMBS: usize = 36;

/// A sum of weights times changes of length without rounding or overflow: a
/// whole number of the smallest positive `f64`, lowest limb first.
struct Exact([u64; LIMBS]);

impl Exact {
    const ZERO: Self = Self([0; LIMBS]);

    /// Adds `weight * times`, for a finite `weight` that is not negative.
    fn add(&mut self, weight: f64, times: u128) {
        let bits = weight.to_bits();
        let exponent = ((bits >> 52) & 0x7ff) as usize;
        let fraction = bits & ((1 << 52) - 1);
        let mantissa = fraction | (u64::from(exponent != 0) << 52);
        let shift = exponent.saturating_sub(1);
        for (half, at) in [(times as u64, shift), ((times >> 64) as u64, shift + 64)] {
            let product = u128::from(mantissa) * u128::from(half);
            self.add_at(product as u64, at);
            self.add_at((product >> 64) as u64, at + 64);
        }
    }

    /// Adds `value * 2^at`.
    fn add_at(&mut self, value: u64, at: usize) {
        let wide = u128::from(value) << (at % 64);
        for (mut limb, mut part) in [(at / 64, wide as u64), (at / 64 + 1, (wide >> 64) as u64)] {
            while part != 0 {
                let (sum, carry) = self.0[limb].overflowing_add(part);
                self.0[limb] = sum;
                part = u64::from(carry);
                limb += 1;
            }
        }
    }

    fn at_least(&self, other: &Self) -> bool {
        self.0.iter().rev().ge(other.0.iter().rev())
    }
}

struct State {
    rows: Vec<ViewRow>,
    cells: Vec<ViewCell>,
    segments: Vec<Vec<(Dbu, Dbu)>>,
    runs: ClassRuns,
    /// Per row and segment of it, its cells by increasing x.
    lists: Vec<Vec<Vec<usize>>>,
    /// Per site, the rows of it by increasing y.
    site_rows: HashMap<usize, Vec<usize>>,
    nets: Vec<Net>,
    /// Per cell, the nets on it, each once.
    cell_nets: Vec<Vec<usize>>,
    /// Per cell and pin, twice the offset of the pin's centre from the cell's
    /// location, in the orientations `N`, `FN`, `S` and `FS`.
    offsets: Vec<Vec<[(i128, i128); 4]>>,
    caps: Vec<(legalize::Rect, i128)>,
    occupied: Vec<i128>,
    budget: u64,
    tried: u64,
    kept: u64,
}

const ORIENTATIONS: [Orientation; 4] = [
    Orientation::N,
    Orientation::FN,
    Orientation::S,
    Orientation::FS,
];

fn orientation_index(orientation: Orientation) -> usize {
    ORIENTATIONS
        .iter()
        .position(|&o| o == orientation)
        .expect("rows take only horizontal orientations")
}

fn shared_area(a: &legalize::Rect, b: &legalize::Rect) -> i128 {
    (i128::from(a.x1.min(b.x1)) - i128::from(a.x0.max(b.x0))).max(0)
        * (i128::from(a.y1.min(b.y1)) - i128::from(a.y0.max(b.y0))).max(0)
}

impl State {
    fn new(
        design: &Design,
        technology: &Technology,
        view: View,
        options: &DetailOptions,
    ) -> Result<Self, DetailError> {
        let View {
            rows,
            cells,
            segments,
            runs,
            caps,
        } = view;
        let (nets, offsets) = build_nets(design, technology, &cells, &options.net_weights)?;
        let mut cell_nets = vec![Vec::new(); cells.len()];
        for (index, net) in nets.iter().enumerate() {
            for &(cell, _) in &net.moving {
                if cell_nets[cell].last() != Some(&index) {
                    cell_nets[cell].push(index);
                }
            }
        }
        let mut site_rows: HashMap<usize, Vec<usize>> = HashMap::new();
        for (index, row) in rows.iter().enumerate() {
            site_rows.entry(row.site).or_default().push(index);
        }
        for list in site_rows.values_mut() {
            list.sort_unstable_by_key(|&row| (rows[row].y, rows[row].x));
        }
        let lists = segments
            .iter()
            .map(|row| vec![Vec::new(); row.len()])
            .collect();
        let occupied = vec![0; caps.len()];
        let mut state = Self {
            rows,
            cells,
            segments,
            runs,
            lists,
            site_rows,
            nets,
            cell_nets,
            offsets,
            caps,
            occupied,
            budget: options.move_budget,
            tried: 0,
            kept: 0,
        };
        for cell in 0..state.cells.len() {
            state.enlist(cell);
            let footprint = state.footprint(state.current(cell));
            for (occupied, (rect, _)) in state.occupied.iter_mut().zip(&state.caps) {
                *occupied += shared_area(rect, &footprint);
            }
        }
        for net in 0..state.nets.len() {
            state.nets[net].hpwl = state.net_hpwl(net, &[]);
        }
        Ok(state)
    }

    fn total(&self) -> i128 {
        self.nets.iter().map(|net| net.hpwl).sum()
    }

    fn current(&self, cell: usize) -> Place {
        let at = &self.cells[cell];
        Place {
            cell,
            row: at.row,
            x: at.x,
            orientation: at.orientation,
        }
    }

    fn footprint(&self, place: Place) -> legalize::Rect {
        let row = &self.rows[place.row];
        legalize::Rect {
            x0: place.x,
            y0: row.y,
            x1: place.x + self.cells[place.cell].width,
            y1: row.y + row.site_height,
        }
    }

    /// The runs of `row` that `cell` may take.
    fn runs_of(&self, cell: usize, row: usize) -> &[(Dbu, Dbu)] {
        self.runs
            .get(&self.cells[cell].class)
            .and_then(|rows| rows.get(&row))
            .map_or(&[], Vec::as_slice)
    }

    /// The segment of `row` that holds `x`.
    fn segment(&self, row: usize, x: Dbu) -> Option<usize> {
        let segments = &self.segments[row];
        let after = segments.partition_point(|&(from, _)| from <= x);
        after.checked_sub(1).filter(|&s| x < segments[s].1)
    }

    fn enlist(&mut self, cell: usize) {
        let (row, x) = (self.cells[cell].row, self.cells[cell].x);
        let segment = self.segment(row, x).expect("a legal cell is in a segment");
        let at = self.lists[row][segment].partition_point(|&other| self.cells[other].x < x);
        self.lists[row][segment].insert(at, cell);
    }

    fn delist(&mut self, cell: usize) {
        let (row, x) = (self.cells[cell].row, self.cells[cell].x);
        let segment = self.segment(row, x).expect("a legal cell is in a segment");
        self.lists[row][segment].retain(|&other| other != cell);
    }

    /// The HPWL of net `net`, twice, with the cells of `moves` moved.
    fn net_hpwl(&self, net: usize, moves: &[Place]) -> i128 {
        let net = &self.nets[net];
        let mut bounds = net.fixed;
        for &(cell, pin) in &net.moving {
            let place = moves
                .iter()
                .find(|place| place.cell == cell)
                .copied()
                .unwrap_or_else(|| self.current(cell));
            let (dx, dy) = self.offsets[cell][pin][orientation_index(place.orientation)];
            include(
                &mut bounds,
                2 * i128::from(place.x) + dx,
                2 * i128::from(self.rows[place.row].y) + dy,
            );
        }
        half_perimeter(bounds)
    }

    /// The orientation `cell` takes in `row`, if its macro allows one.
    fn orientation_in(&self, cell: usize, row: usize) -> Option<Orientation> {
        let cell = &self.cells[cell];
        let to = &self.rows[row];
        if self.rows[cell.row].orientation == to.orientation {
            return Some(cell.orientation);
        }
        legalize::orientation_in_row(to.orientation, cell.symmetry, to.symmetric_y)
    }

    /// Whether the cells of `moves` may all go where it says.
    fn legal(&self, moves: &[Place]) -> bool {
        for (nth, &place) in moves.iter().enumerate() {
            let cell = &self.cells[place.cell];
            let row = &self.rows[place.row];
            if row.site != cell.site || (place.x - row.x) % row.site_width != 0 {
                return false;
            }
            let end = place.x + cell.width;
            let runs = self.runs_of(place.cell, place.row);
            let after = runs.partition_point(|&(from, _)| from <= place.x);
            if !after.checked_sub(1).is_some_and(|run| end <= runs[run].1) {
                return false;
            }
            let meets = |x: Dbu, width: Dbu| x < end && place.x < x + width;
            if moves[..nth]
                .iter()
                .any(|other| other.row == place.row && meets(other.x, self.cells[other.cell].width))
            {
                return false;
            }
            let Some(segment) = self.segment(place.row, place.x) else {
                return false;
            };
            let list = &self.lists[place.row][segment];
            // The cells of a list do not overlap, so their ends increase too.
            let first = list
                .partition_point(|&other| self.cells[other].x + self.cells[other].width <= place.x);
            for &other in &list[first..] {
                if self.cells[other].x >= end {
                    break;
                }
                if moves.iter().all(|moved| moved.cell != other) {
                    return false;
                }
            }
        }
        (0..self.caps.len()).all(|cap| {
            self.occupancy_after(cap, moves)
                .is_some_and(|after| after <= self.occupied[cap] || after <= self.caps[cap].1)
        })
    }

    /// The occupied area of `PARTIAL` rectangle `cap` once all of `moves` are
    /// made, unless it is too large to hold. The cells leave before any
    /// arrives, so no step exceeds the occupancy before or after.
    fn occupancy_after(&self, cap: usize, moves: &[Place]) -> Option<i128> {
        let rect = &self.caps[cap].0;
        let area = |place| shared_area(rect, &self.footprint(place));
        let left = moves.iter().fold(self.occupied[cap], |total, place| {
            total - area(self.current(place.cell))
        });
        moves
            .iter()
            .try_fold(left, |total, &place| total.checked_add(area(place)))
    }

    /// The nets on the cells of `moves`, each once.
    fn nets_of(&self, moves: &[Place]) -> Vec<usize> {
        let mut nets: Vec<usize> = moves
            .iter()
            .flat_map(|place| self.cell_nets[place.cell].iter().copied())
            .collect();
        nets.sort_unstable();
        nets.dedup();
        nets
    }

    /// Tries one move, which counts against the budget, and gives its gain
    /// when it is legal and to be kept.
    fn try_move(&mut self, moves: &[Place]) -> Option<i128> {
        if self.tried >= self.budget {
            return None;
        }
        self.tried += 1;
        if !self.legal(moves) {
            return None;
        }
        let mut gain = 0;
        let (mut shorter, mut longer) = (Exact::ZERO, Exact::ZERO);
        for net in self.nets_of(moves) {
            let change = self.nets[net].hpwl - self.net_hpwl(net, moves);
            gain += change;
            let side = if change > 0 {
                &mut shorter
            } else {
                &mut longer
            };
            side.add(self.nets[net].weight, change.unsigned_abs());
        }
        (gain > 0 && shorter.at_least(&longer)).then_some(gain)
    }

    fn apply(&mut self, moves: &[Place]) {
        let nets = self.nets_of(moves);
        for cap in 0..self.caps.len() {
            self.occupied[cap] = self
                .occupancy_after(cap, moves)
                .expect("a kept move is legal");
        }
        for &place in moves {
            self.delist(place.cell);
        }
        for &place in moves {
            let cell = &mut self.cells[place.cell];
            cell.row = place.row;
            cell.x = place.x;
            cell.orientation = place.orientation;
            self.enlist(place.cell);
        }
        for net in nets {
            self.nets[net].hpwl = self.net_hpwl(net, &[]);
        }
        self.kept += 1;
    }

    fn run(&mut self, window: usize) -> (usize, DetailStop) {
        let orders = permutations(window);
        for pass in 1..=MAX_PASSES {
            let kept = self.kept;
            for cell in 0..self.cells.len() {
                self.swap_or_shift(cell);
            }
            for row in 0..self.rows.len() {
                for segment in 0..self.segments[row].len() {
                    self.reorder(row, segment, window, &orders);
                }
            }
            if self.tried >= self.budget {
                return (pass, DetailStop::MoveBudget);
            }
            if self.kept == kept {
                return (pass, DetailStop::Converged);
            }
        }
        (MAX_PASSES, DetailStop::PassLimit)
    }

    /// The box of the other endpoints of each net of `cell` that has any.
    fn spans(&self, cell: usize) -> Vec<Span> {
        let mut spans = Vec::new();
        for &net in &self.cell_nets[cell] {
            let mut bounds = self.nets[net].fixed;
            for &(other, pin) in &self.nets[net].moving {
                if other != cell {
                    let at = &self.cells[other];
                    let (dx, dy) = self.offsets[other][pin][orientation_index(at.orientation)];
                    include(
                        &mut bounds,
                        2 * i128::from(at.x) + dx,
                        2 * i128::from(self.rows[at.row].y) + dy,
                    );
                }
            }
            if bounds[0] <= bounds[2] {
                spans.push((bounds, net));
            }
        }
        spans
    }

    /// Where the lower left corner of `cell`, in `orientation`, has its nets
    /// shortest: `x` and `y`, each as [`median_sum`] gives it.
    fn optimal(&self, cell: usize, spans: &[Span], orientation: Orientation) -> (i128, i128) {
        let (mut xs, mut ys) = (Vec::new(), Vec::new());
        for &(others, net) in spans {
            let mut pins = EMPTY;
            for &(moving, pin) in &self.nets[net].moving {
                if moving == cell {
                    let (dx, dy) = self.offsets[cell][pin][orientation_index(orientation)];
                    include(&mut pins, dx, dy);
                }
            }
            xs.extend([others[0] - pins[0], others[2] - pins[2]]);
            ys.extend([others[1] - pins[1], others[3] - pins[3]]);
        }
        (median_sum(xs), median_sum(ys))
    }

    fn swap_or_shift(&mut self, cell: usize) {
        if self.tried >= self.budget {
            return;
        }
        let spans = self.spans(cell);
        if spans.is_empty() {
            return;
        }
        let (y, _) = around(self.optimal(cell, &spans, self.cells[cell].orientation).1);
        let rows = &self.site_rows[&self.cells[cell].site];
        let distance = |row: usize| self.rows[row].y.abs_diff(y);
        let above = rows.partition_point(|&row| self.rows[row].y < y);
        let mut near: Vec<usize> =
            rows[above.saturating_sub(NEAR_ROWS)..(above + NEAR_ROWS).min(rows.len())].to_vec();
        near.sort_by_key(|&row| distance(row));
        near.truncate(NEAR_ROWS);
        if !near.contains(&self.cells[cell].row) {
            near.push(self.cells[cell].row);
        }

        let mut candidates: Vec<Vec<Place>> = Vec::new();
        for row in near {
            // The offsets of the pins, so the best x, differ by orientation.
            if let Some(orientation) = self.orientation_in(cell, row) {
                let x = around(self.optimal(cell, &spans, orientation).0);
                self.candidates(cell, row, orientation, x, &mut candidates);
            }
        }
        let mut best: Option<(i128, &[Place])> = None;
        for moves in &candidates {
            if let Some(gain) = self.try_move(moves) {
                if best.is_none_or(|(held, _)| gain > held) {
                    best = Some((gain, moves));
                }
            }
        }
        if let Some((_, moves)) = best {
            self.apply(moves);
        }
    }

    /// The moves of `cell` into `row` near the best x, which lies between
    /// `below` and `above`.
    fn candidates(
        &self,
        cell: usize,
        row: usize,
        orientation: Orientation,
        (below, above): (Dbu, Dbu),
        out: &mut Vec<Vec<Place>>,
    ) {
        let x = below;
        let own = self.current(cell);
        let width = self.cells[cell].width;
        let (origin, pitch) = (self.rows[row].x, self.rows[row].site_width);
        let segments = &self.segments[row];
        let after = segments.partition_point(|&(from, _)| from <= x);
        // The segment at or left of `x` and the next one.
        for segment in after.saturating_sub(1)..(after + 1).min(segments.len()) {
            let list = &self.lists[row][segment];
            let at = list.partition_point(|&other| self.cells[other].x < x);
            let near = at.saturating_sub(NEAR_CELLS)..(at + NEAR_CELLS).min(list.len());
            for &other in &list[near.clone()] {
                let theirs = self.current(other);
                if other == cell || self.cells[other].width != width {
                    continue;
                }
                let Some(back) = self.orientation_in(other, own.row) else {
                    continue;
                };
                out.push(vec![
                    Place {
                        x: theirs.x,
                        row,
                        orientation,
                        cell,
                    },
                    Place {
                        x: own.x,
                        row: own.row,
                        orientation: back,
                        cell: other,
                    },
                ]);
            }
            // The gaps before, between and after those cells.
            let mut left = near
                .start
                .checked_sub(1)
                .map_or(segments[segment].0, |before| {
                    let before = &self.cells[list[before]];
                    before.x + before.width
                });
            let end = list
                .get(near.end)
                .map_or(segments[segment].1, |&next| self.cells[next].x);
            let bounds = list[near]
                .iter()
                .filter(|&&other| other != cell)
                .map(|&other| {
                    let other = &self.cells[other];
                    (other.x, other.x + other.width)
                })
                .chain([(end, end)]);
            for (next, resume) in bounds {
                for &(from, until) in self.runs_of(cell, row) {
                    let (from, until) = (from.max(left), until.min(next));
                    if until - from < width {
                        continue;
                    }
                    // The sites on either side of the best x: the HPWL is
                    // convex in x, so no other site of the gap beats both.
                    let last = until - width;
                    let down = |at: Dbu| origin + (at - origin).div_euclid(pitch) * pitch;
                    let low = down(below.clamp(from, last));
                    let low = if low < from { low + pitch } else { low };
                    let high = down(above.clamp(from, last) + (pitch - 1));
                    let high = if high > last { high - pitch } else { high };
                    for target in std::iter::once(low).chain((high != low).then_some(high)) {
                        if (from..=last).contains(&target) && (row != own.row || target != own.x) {
                            out.push(vec![Place {
                                x: target,
                                row,
                                orientation,
                                cell,
                            }]);
                        }
                    }
                }
                left = resume;
            }
        }
    }

    fn reorder(&mut self, row: usize, segment: usize, window: usize, orders: &[Vec<usize>]) {
        let length = self.lists[row][segment].len();
        let size = window.min(length);
        if size < 2 {
            return;
        }
        let fewer;
        let orders = if size == window {
            orders
        } else {
            fewer = permutations(size);
            &fewer
        };
        for start in 0..=length - size {
            if self.tried >= self.budget {
                return;
            }
            let cells = self.lists[row][segment][start..start + size].to_vec();
            let x = self.cells[cells[0]].x;
            let gaps: Vec<Dbu> = cells
                .windows(2)
                .map(|pair| {
                    let left = &self.cells[pair[0]];
                    self.cells[pair[1]].x - left.x - left.width
                })
                .collect();
            let mut best: Option<(i128, Vec<Place>)> = None;
            // The first order is the one the window is in.
            for order in &orders[1..] {
                let mut at = x;
                let moves: Vec<Place> = order
                    .iter()
                    .enumerate()
                    .map(|(position, &from)| {
                        let cell = cells[from];
                        let place = Place {
                            x: at,
                            ..self.current(cell)
                        };
                        at += self.cells[cell].width + gaps.get(position).copied().unwrap_or(0);
                        place
                    })
                    .collect();
                if let Some(gain) = self.try_move(&moves) {
                    if best.as_ref().is_none_or(|(held, _)| gain > *held) {
                        best = Some((gain, moves));
                    }
                }
            }
            if let Some((_, moves)) = best {
                self.apply(&moves);
            }
        }
    }
}

/// The orders of `0..n`, lexicographically, so the identity is first.
fn permutations(n: usize) -> Vec<Vec<usize>> {
    if n == 0 {
        return vec![Vec::new()];
    }
    let shorter = permutations(n - 1);
    (0..n)
        .flat_map(|first| {
            shorter.iter().map(move |rest| {
                std::iter::once(first)
                    .chain(rest.iter().map(|&v| v + usize::from(v >= first)))
                    .collect()
            })
        })
        .collect()
}

type PinOffsets = Vec<Vec<[(i128, i128); 4]>>;

/// The regular nets as [`crate::metrics`] measures them, with the endpoints
/// on movable cells kept apart from the fixed ones.
fn build_nets(
    design: &Design,
    technology: &Technology,
    cells: &[ViewCell],
    weights: &[(String, f64)],
) -> Result<(Vec<Net>, PinOffsets), DetailError> {
    let measure = |code: Code, subject: &str, message: &str| {
        DetailError::Metrics(MetricsError::single(code, subject, message))
    };
    let scale = design.scale.ok_or(LegalizeError::MissingUnits)?;
    let mut collector = Collector::default();
    let library = Library::build(
        design,
        technology,
        &Scale::new(scale, technology.scale),
        &mut collector,
    );
    let components = by_name(
        design.components.iter().map(|c| c.name.as_str()),
        Code::DuplicateComponent,
        &mut collector,
    );
    let pins = by_name(
        design.pins.iter().map(|p| p.name.as_str()),
        Code::DuplicateTopLevelPin,
        &mut collector,
    );
    if let Some(error) = collector.finish() {
        return Err(DetailError::Metrics(error));
    }
    let movable: HashMap<usize, usize> = cells
        .iter()
        .enumerate()
        .map(|(cell, view)| (view.component, cell))
        .collect();
    let weights: HashMap<&str, f64> = weights
        .iter()
        .map(|(name, weight)| (name.as_str(), *weight))
        .collect();

    let mut offsets: PinOffsets = vec![Vec::new(); cells.len()];
    let mut known: HashMap<(usize, &str), usize> = HashMap::new();
    let mut nets = Vec::with_capacity(design.nets.len());
    for net in &design.nets {
        let name = net.name.as_str();
        let mut fixed = EMPTY;
        let mut moving = Vec::new();
        let mut on_component = |index: usize, pin| -> Result<(), DetailError> {
            let component = &design.components[index];
            let macro_ = &library.macros[component.model.as_str()];
            let center = |position: Position| {
                macro_
                    .pin_center(pin, position)
                    .map_err(|code| measure(code, name, "a pin of the net cannot be measured"))
            };
            let Some(&cell) = movable.get(&index) else {
                let position = component.placement.position().ok_or_else(|| {
                    measure(Code::UnplacedComponent, name, "a component is not placed")
                })?;
                let (x, y) = center(position)?;
                include(&mut fixed, x, y);
                return Ok(());
            };
            let found = match known.get(&(cell, pin)) {
                Some(&found) => found,
                None => {
                    let mut offset = [(0, 0); 4];
                    for (slot, orientation) in offset.iter_mut().zip(ORIENTATIONS) {
                        *slot = center(Position {
                            location: (0, 0),
                            orientation,
                        })?;
                    }
                    offsets[cell].push(offset);
                    known.insert((cell, pin), offsets[cell].len() - 1);
                    offsets[cell].len() - 1
                }
            };
            moving.push((cell, found));
            Ok(())
        };
        let mut boxes = Vec::new();
        for connection in &net.connections {
            if let Some(pin) = connection.wildcard_pin() {
                let found = design
                    .wildcard_components(pin, |component, pin| {
                        library
                            .macros
                            .get(component.model.as_str())
                            .is_some_and(|macro_| macro_.declares(pin))
                    })
                    .ok_or_else(|| measure(Code::UnknownPin, name, "no component has the pin"))?;
                for component in found {
                    on_component(components[component.name.as_str()], pin)?;
                }
                continue;
            }
            match connection {
                Connection::Component { component, pin } => {
                    let &index = components.get(component.as_str()).ok_or_else(|| {
                        measure(Code::UnknownComponent, name, "no component of this name")
                    })?;
                    on_component(index, pin.as_str())?;
                }
                Connection::Pin(pin) => {
                    let &index = pins.get(pin.as_str()).ok_or_else(|| {
                        measure(
                            Code::UnknownTopLevelPin,
                            name,
                            "no top-level pin of this name",
                        )
                    })?;
                    let bounds = pin_bounds(&design.pins[index])
                        .map_err(|reason| measure(Code::PinPortUnplaced, name, reason))?;
                    boxes.push(bounds);
                }
            }
        }
        for [x0, y0, x1, y1] in boxes {
            include(&mut fixed, x0 + x1, y0 + y1);
        }
        nets.push(Net {
            fixed,
            moving,
            weight: weights.get(name).copied().unwrap_or(1.0),
            hpwl: 0,
        });
    }
    Ok((nets, offsets))
}
