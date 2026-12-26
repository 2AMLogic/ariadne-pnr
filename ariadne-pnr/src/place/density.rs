//! Electrostatic placement density on a cell-centred Cartesian grid.
//!
//! The Neumann boundary condition and local smoothing follow J. Lu et al.,
//! [ePlace (ACM TODAES, 2015)](https://doi.org/10.1145/2699873) and J. Lu,
//! [*Analytic VLSI Placement using Electrostatic Analogy*](https://escholarship.org/uc/item/8255z18z),
//! §§3.2.1 and 3.2.6.
//!
//! Each rectangle contributes its area as charge. Fixed rectangles deposit
//! their physical overlap at unit density. For movable cells and fillers, each
//! dimension smaller than a bin is widened to one bin about the cell centre.
//! The widened footprint slides just far enough to fit inside the region at a
//! wall. Its density is the original area divided by the footprint area.
//!
//! Let `rho` be the resulting bin densities minus their mean. In the cosine
//! basis sampled at bin centres, the solution of `-laplacian(psi) = rho`
//! divides each nonconstant mode (u,v) by `(pi*u/width)^2 + (pi*v/height)^2`.
//! The constant mode is zero. These modes have zero normal field on all walls.
//! For bin area A, the energy is `E = A/2 * sum(rho * psi)`. The solve is
//! symmetric and annihilates constants, so `dE = A * sum(psi * d(density))`.
//! We differentiate the deposited overlaps, giving the gradient of this grid
//! energy with respect to lower-left position. Descent moves along its negative.
//!
//! At a kink (a *footprint* edge touching a bin edge, or the onset of sliding
//! at a wall), each partial derivative is taken toward increasing coordinate.
//! At the last feasible position on an axis it is taken from the left. A cell
//! filling an axis has zero derivative on it.
//!
//! Overflow measures physical movable area over capacity. In each bin, let M
//! and F be the sums of the unsmoothed movable and fixed overlap areas. The
//! capacity is `max(0, target * max(0, A - F) - L)`, where L is what the capped
//! rectangles take from the bin ([`reduction`]) and zero without any, and
//! the excess is `max(0, M - capacity)`.
//! Divide total excess by total movable area, returning zero for an empty
//! movable slice. Overlapping fixed rectangles contribute additively, with
//! blocked capacity capped at A. Fillers affect the solve only. The target
//! is in (0, 1] and sets both the overflow capacity and the scale of the
//! fixed charge from caps.
//!
//! A [`Capped`] rectangle, one of a `PARTIAL` placement blockage, limits the
//! movable area inside it to its `density`: over the points it covers and no
//! fixed rectangle does, the capacity is `min(target, density)` per unit
//! area, the least density where capped rectangles overlap. What that takes
//! from the target is L. The same share carries a fixed charge
//! `(target - min(target, density)) / target` in the electrostatic field, so
//! that the cells and fillers spread as if it were blocked, and the energy
//! moves the cells out of a crowded rectangle; the charge deposits into the
//! density grid only, never into the physical overflow. Without a capped
//! rectangle every number is that of the plain kernel.
//!
//! Accumulation follows slice order and row-major bin order. For B bins and R
//! rectangles the uncapped time is O(B log B + B + R + K), where K counts
//! rectangle/bin intersections (O(R B) in the worst case). For a capped
//! bin, the capacity calculation also sweeps the edges of the local
//! cap and fixed rectangles. Storage including outputs is O(B + R).
//!
//! # Periphery potential
//!
//! [`periphery`] is the smooth bias of compact placement: a potential over
//! points, least at the walls of the region, that the placer applies to the
//! fillers only. A point's soft minimum distance to the four walls,
//! `-tau ln(sum exp(-d / tau))` for the softness `tau`, lies within
//! `tau ln 4` below its true minimum distance, equals it near a wall and
//! blends the directions to the nearest walls elsewhere. Its gradient has
//! magnitude at most one and points away from the nearest wall, so descent
//! moves a point to the periphery. The value is evaluated relative to the
//! nearest wall, so no exponential has a positive argument.

use std::f64::consts::PI;
use std::fmt;
use std::ops::Range;

/// A lower-left position and positive dimensions, in common length units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Electrostatic objective and physical overflow. Grid samples use index
/// `y * nx + x`, increasing from the lower-left bin.
#[derive(Clone, Debug, PartialEq)]
pub struct Density {
    /// Deposited area per bin area, before subtracting the mean.
    pub density: Vec<f64>,
    /// Zero-mean potential in the same layout.
    pub potential: Vec<f64>,
    /// Half the integral of mean-subtracted charge density times potential.
    pub energy: f64,
    /// Fraction of physical movable area in excess of bin capacity.
    pub overflow: f64,
    /// Derivatives of energy, in the order of the movable input slice.
    pub movable_gradient: Vec<(f64, f64)>,
    /// Derivatives of energy, in the order of the filler input slice.
    pub filler_gradient: Vec<(f64, f64)>,
}

/// A smooth periphery potential and its gradient.
#[derive(Clone, Debug, PartialEq)]
pub struct Periphery {
    /// The sum over the points of their soft minimum distance to the walls.
    pub value: f64,
    /// The derivative of [`Periphery::value`] with respect to the `x` and
    /// the `y` coordinate of each point, in input order.
    pub gradient: Vec<(f64, f64)>,
}

/// A rectangle whose movable area is capped at a fraction of its own: a
/// rectangle of a `PARTIAL` placement blockage, in common length units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Capped {
    pub rect: Rect,
    /// The fraction of its area the movable cells may fill, in `[0, 1]`.
    pub density: f64,
}

/// Identifies the input slice in a rectangle diagnostic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RectKind {
    Movable,
    Fixed,
    Filler,
    Capped,
}

/// Why a density evaluation could not be completed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DensityError {
    InvalidRegion,
    InvalidGrid,
    InvalidTarget,
    InvalidRectangle {
        kind: RectKind,
        index: usize,
    },
    OutsideRegion {
        kind: RectKind,
        index: usize,
    },
    /// The density of the capped rectangle at this index is not a finite
    /// number in `[0, 1]`.
    InvalidCap {
        index: usize,
    },
    /// The softness of the periphery potential is not a positive finite
    /// number.
    InvalidSoftness,
    /// The point at this index has a coordinate that is NaN or infinite.
    NonFinitePoint {
        index: usize,
    },
    /// A derived quantity exceeds the numerical range of the kernel.
    NumericalRange,
}

impl fmt::Display for DensityError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidRegion => f.write_str("invalid region origin or dimensions"),
            Self::InvalidGrid => f.write_str("grid axes must be representable powers of two"),
            Self::InvalidTarget => f.write_str("target density must lie in (0, 1]"),
            Self::InvalidRectangle { kind, index } => {
                write!(f, "invalid {kind:?} rectangle {index}")
            }
            Self::OutsideRegion { kind, index } => {
                write!(f, "{kind:?} rectangle {index} lies outside the region")
            }
            Self::InvalidCap { index } => {
                write!(f, "capped rectangle {index} has a density outside [0, 1]")
            }
            Self::InvalidSoftness => f.write_str("softness must be a positive finite number"),
            Self::NonFinitePoint { index } => {
                write!(f, "point {index} has a coordinate that is not finite")
            }
            Self::NumericalRange => f.write_str("density evaluation exceeds floating-point range"),
        }
    }
}

impl std::error::Error for DensityError {}

fn positive(value: f64) -> bool {
    value.is_finite() && value > 0.0
}

impl Rect {
    fn valid(self) -> bool {
        self.x.is_finite() && self.y.is_finite() && positive(self.width) && positive(self.height)
    }
}

struct Grid {
    region: Rect,
    nx: usize,
    ny: usize,
    dx: f64,
    dy: f64,
}

impl Grid {
    fn new(region: Rect, (nx, ny): (usize, usize)) -> Result<Self, DensityError> {
        if !region.valid()
            || !(region.x + region.width).is_finite()
            || !(region.y + region.height).is_finite()
        {
            return Err(DensityError::InvalidRegion);
        }
        // Both a grid of f64 and the doubled complex FFT line must fit a Vec.
        if !nx.is_power_of_two()
            || !ny.is_power_of_two()
            || nx > (isize::MAX as usize / size_of::<f64>()) / ny
            || nx.max(ny) > isize::MAX as usize / (2 * size_of::<(f64, f64)>())
        {
            return Err(DensityError::InvalidGrid);
        }
        let dx = region.width / nx as f64;
        let dy = region.height / ny as f64;
        if !positive(dx * dy) {
            return Err(DensityError::NumericalRange);
        }
        Ok(Self {
            region,
            nx,
            ny,
            dx,
            dy,
        })
    }

    fn validate(&self, rect: Rect, kind: RectKind, index: usize) -> Result<(), DensityError> {
        if !rect.valid() {
            return Err(DensityError::InvalidRectangle { kind, index });
        }
        // Compare the exact endpoints in the input coordinate system. A
        // translation to the region origin can round an interior point all
        // the way to the far wall.
        let fits = |start, size, origin, extent| {
            start >= origin && sum_edge(start, size) <= sum_edge(origin, extent)
        };
        if !fits(rect.x, rect.width, self.region.x, self.region.width)
            || !fits(rect.y, rect.height, self.region.y, self.region.height)
        {
            return Err(DensityError::OutsideRegion { kind, index });
        }
        if !positive(rect.width * rect.height)
            || !positive((rect.width / self.dx).min(1.0) * (rect.height / self.dy).min(1.0))
        {
            return Err(DensityError::NumericalRange);
        }
        Ok(())
    }

    /// Bin edges in the input coordinate system, retaining the residual
    /// when adding a bin offset to a large region origin.
    fn bin(&self, index: usize) -> Bounds {
        let span = |origin: f64, step: f64, bin: usize| {
            let edge = |index: usize| {
                let index = index as f64;
                let offset = index * step;
                let (at, rest) = sum_edge(origin, offset);
                // Cancellation with the origin can expose the bits lost in
                // the multiplication (e.g. at the third of four bins).
                sum_edge(at, rest + index.mul_add(step, -offset))
            };
            (edge(bin), edge(bin + 1))
        };
        Bounds {
            x: span(self.region.x, self.dx, index % self.nx),
            y: span(self.region.y, self.dy, index / self.nx),
        }
    }

    /// Adds the share of each bin that `r` covers, from the unrounded bin
    /// edges. The footprint names the bins near enough to look at.
    fn intersect(&self, r: Rect, into: &mut [f64]) {
        let near = self.footprint(r, false);
        let rect = bounds(r);
        let overlap = |a: (Edge, Edge), b: (Edge, Edge)| {
            let (low, high) = (within(a.0, b.0, b.1), within(a.1, b.0, b.1));
            length(low, high)
        };
        for j in near.y.bins.clone() {
            for i in near.x.bins.clone() {
                let index = j * self.nx + i;
                let bin = self.bin(index);
                into[index] +=
                    (overlap(rect.x, bin.x) / self.dx) * (overlap(rect.y, bin.y) / self.dy);
            }
        }
    }

    fn footprint(&self, r: Rect, smooth: bool) -> Footprint {
        let x = Span::new(
            r.x - self.region.x,
            r.width,
            self.region.width,
            self.nx,
            smooth,
        );
        let y = Span::new(
            r.y - self.region.y,
            r.height,
            self.region.height,
            self.ny,
            smooth,
        );
        Footprint { x, y }
    }
}

// Endpoints and overlaps in units of one bin. Scale preserves deposited area.
// motion chooses the half-open interval containing an endpoint at a kink.
struct Span {
    lo: f64,
    hi: f64,
    width: f64,
    scale: f64,
    motion: Motion,
    bins: Range<usize>,
}

#[derive(Clone, Copy)]
enum Motion {
    Left,
    Right,
    Stationary,
}

impl Span {
    fn new(pos: f64, size: f64, extent: f64, bins: usize, smooth: bool) -> Self {
        let at_wall = pos.min(size) == extent - pos.max(size);
        let pitch = extent / bins as f64;
        let (pos, size) = (pos / pitch, size / pitch);
        let width = if smooth { size.max(1.0) } else { size };
        let ideal = pos - (width - size) * 0.5;
        let limit = (bins as f64 - width).max(0.0);
        let lo = if at_wall {
            limit
        } else {
            ideal.clamp(0.0, limit)
        };
        let hi = (lo + width).min(bins as f64);
        let motion = if limit == 0.0 || (at_wall && width > size) {
            Motion::Stationary
        } else if at_wall {
            Motion::Left
        } else if ideal < 0.0 || ideal >= limit {
            Motion::Stationary
        } else {
            Motion::Right
        };
        // Include adjacent zero-overlap bins into which an endpoint moves.
        let start = (lo.floor() as usize).saturating_sub(1);
        let end = (hi.floor() as usize + 1).min(bins);
        Self {
            lo,
            hi,
            width,
            scale: size / width,
            motion,
            bins: start..end,
        }
    }

    fn overlap(&self, bin: usize) -> f64 {
        let a = bin as f64;
        // Work relative to the lower endpoint so that even a sub-ulp width
        // wholly inside a bin survives the intersection.
        self.width
            .min(1.0)
            .min((self.lo - a) + self.width)
            .min((a + 1.0) - self.lo)
            .max(0.0)
    }

    fn derivative(&self, bin: usize) -> f64 {
        let a = bin as f64;
        let contains = |z| match self.motion {
            Motion::Right => a <= z && z < a + 1.0,
            Motion::Left => a < z && z <= a + 1.0,
            Motion::Stationary => false,
        };
        f64::from(contains(self.hi)) - f64::from(contains(self.lo))
    }
}

struct Footprint {
    x: Span,
    y: Span,
}

impl Footprint {
    fn deposit(&self, nx: usize, density: &mut [f64]) {
        let scale = self.x.scale * self.y.scale;
        for j in self.y.bins.clone() {
            let row_weight = self.y.overlap(j) * scale;
            for i in self.x.bins.clone() {
                density[j * nx + i] += row_weight * self.x.overlap(i);
            }
        }
    }

    fn gradient(&self, grid: &Grid, psi: &[f64]) -> (f64, f64) {
        let (mut gx, mut gy) = (0.0, 0.0);
        for j in self.y.bins.clone() {
            let (oy, sy) = (self.y.overlap(j), self.y.derivative(j));
            for i in self.x.bins.clone() {
                let p = psi[j * grid.nx + i];
                gx += p * self.x.derivative(i) * oy;
                gy += p * self.x.overlap(i) * sy;
            }
        }
        let scale = self.x.scale * self.y.scale;
        (gx * scale * grid.dy, gy * scale * grid.dx)
    }
}

/// Evaluate the discrete energy, movement gradients and physical overflow.
/// `bins` gives the (x, y) bin counts, each a power of two, including one.
/// Pass an empty slice for any absent rectangle class.
///
/// # Errors
///
/// Rejects invalid grid dimensions, invalid target, nonfinite coordinates,
/// nonpositive or nonfinite sizes, and rectangles outside the region.
/// [`DensityError::InvalidRectangle`] and [`DensityError::OutsideRegion`]
/// carry the input slice and the index of the offending rectangle in it.
///
/// [`DensityError::NumericalRange`] carries neither, even when one rectangle
/// causes it. It reports a quantity derived from the inputs that falls
/// outside the range `f64` can represent, for instance a bin or rectangle
/// area that rounds to zero or overflows, or an energy, overflow or gradient
/// that is not finite. Finite, positive inputs that pass every other check
/// can therefore still produce it:
///
/// ```
/// use ariadne_pnr::place::density::{evaluate, DensityError, Rect};
///
/// let region = Rect { x: 0.0, y: 0.0, width: 1.0, height: 1.0 };
/// // The cell fits inside the region, but its area of 1e-400 rounds to zero.
/// let cell = Rect { width: 1e-200, height: 1e-200, ..region };
/// assert_eq!(
///     evaluate(region, (2, 2), &[cell], &[], &[], 0.5),
///     Err(DensityError::NumericalRange)
/// );
/// ```
pub fn evaluate(
    region: Rect,
    bins: (usize, usize),
    movable: &[Rect],
    fixed: &[Rect],
    fillers: &[Rect],
    target: f64,
) -> Result<Density, DensityError> {
    evaluate_capped(region, bins, movable, fixed, fillers, &[], target)
}

/// [`evaluate`] with capped rectangles; see the module documentation. A
/// capped rectangle is validated like a fixed one, and its density must be
/// a finite number in `[0, 1]`, or the result is
/// [`DensityError::InvalidCap`].
pub fn evaluate_capped(
    region: Rect,
    bins: (usize, usize),
    movable: &[Rect],
    fixed: &[Rect],
    fillers: &[Rect],
    capped: &[Capped],
    target: f64,
) -> Result<Density, DensityError> {
    let grid = Grid::new(region, bins)?;
    if !(target > 0.0 && target <= 1.0) {
        return Err(DensityError::InvalidTarget);
    }
    let count = grid.nx * grid.ny;
    let mut physical = vec![0.0; count];
    let mut density = vec![0.0; count];
    // With a cap, footprints meet the same bin edges as the cap does.
    let has_caps = capped.iter().any(|cap| cap.density < target);
    let deposit = |r: Rect, into: &mut [f64]| {
        if has_caps {
            grid.intersect(r, into);
        } else {
            grid.footprint(r, false).deposit(grid.nx, into);
        }
    };
    for (index, &r) in fixed.iter().enumerate() {
        grid.validate(r, RectKind::Fixed, index)?;
        deposit(r, &mut density);
    }
    let fixed_density = density.clone();
    for (index, cap) in capped.iter().enumerate() {
        if !(cap.density.is_finite() && (0.0..=1.0).contains(&cap.density)) {
            return Err(DensityError::InvalidCap { index });
        }
        grid.validate(cap.rect, RectKind::Capped, index)?;
    }
    let mut movable_area = 0.0;
    for (index, &r) in movable.iter().enumerate() {
        grid.validate(r, RectKind::Movable, index)?;
        movable_area += r.width * r.height;
        deposit(r, &mut physical);
        grid.footprint(r, true).deposit(grid.nx, &mut density);
    }
    for (index, &r) in fillers.iter().enumerate() {
        grid.validate(r, RectKind::Filler, index)?;
        grid.footprint(r, true).deposit(grid.nx, &mut density);
    }
    let area = grid.dx * grid.dy;
    let mut excess = 0.0;
    for (bin, (&movable, &fixed_share)) in physical.iter().zip(&fixed_density).enumerate() {
        // The shares of the bin that caps cover, keep and take away. What
        // is kept is summed itself: one less the loss can round to zero.
        let (mut covered, mut kept, mut charge) = (0.0, 0.0, 0.0);
        if has_caps {
            sweep_caps(
                grid.bin(bin),
                fixed,
                capped,
                target,
                |least, width, height| {
                    let share = (width / grid.dx) * (height / grid.dy);
                    covered += share;
                    kept += least * share;
                    charge += ((target - least) / target) * share;
                },
            );
        }
        density[bin] += charge;
        let capacity = target * (1.0 - fixed_share - covered).max(0.0) + kept;
        excess += (movable - capacity).max(0.0);
    }
    let overflow = if movable.is_empty() {
        0.0
    } else {
        excess * area / movable_area
    };
    let (potential, energy) = solve(&grid, &density);
    let gradients = |rects: &[Rect]| -> Result<Vec<_>, DensityError> {
        rects
            .iter()
            .map(|&r| {
                let (gx, gy) = grid.footprint(r, true).gradient(&grid, &potential);
                if gx.is_finite() && gy.is_finite() {
                    Ok((gx, gy))
                } else {
                    Err(DensityError::NumericalRange)
                }
            })
            .collect()
    };
    if !energy.is_finite() || !overflow.is_finite() || !movable_area.is_finite() {
        return Err(DensityError::NumericalRange);
    }
    Ok(Density {
        movable_gradient: gradients(movable)?,
        filler_gradient: gradients(fillers)?,
        density,
        potential,
        energy,
        overflow,
    })
}

/// What the capped rectangles take from the movable capacity of `region`
/// under `target`, in area units: over every point of `region` that a
/// capped rectangle covers and no fixed rectangle does,
/// `target - min(target, density)`, the least density where capped
/// rectangles overlap. Overlapping capped rectangles therefore take once,
/// and no more than the strictest of them asks, and a capped rectangle over
/// a fixed one takes nothing. Zero without a capped rectangle that reaches
/// `region`.
///
/// The rectangles are taken as [`evaluate_capped`] validates them; none is
/// checked here.
pub fn reduction(region: Rect, fixed: &[Rect], capped: &[Capped], target: f64) -> f64 {
    let mut total = 0.0;
    sweep_caps(
        bounds(region),
        fixed,
        capped,
        target,
        |least, width, height| total += product([target - least, width, height]),
    );
    total
}

/// `target * free` less [`reduction`], summing what the caps keep instead
/// of subtracting what they take, which can round a small remainder away.
pub(super) fn capacity(
    region: Rect,
    fixed: &[Rect],
    capped: &[Capped],
    target: f64,
    free: f64,
) -> f64 {
    let (mut covered, mut kept) = (0.0, 0.0);
    sweep_caps(
        bounds(region),
        fixed,
        capped,
        target,
        |least, width, height| {
            covered += width * height;
            kept += product([least, width, height]);
        },
    );
    target * (free - covered).max(0.0) + kept
}

fn bounds(region: Rect) -> Bounds {
    Bounds {
        x: ends(region.x, region.width),
        y: ends(region.y, region.height),
    }
}

/// The product of three nonnegative factors, smallest by largest first so
/// that no intermediate leaves the range before the result does.
fn product(mut factors: [f64; 3]) -> f64 {
    factors.sort_by(f64::total_cmp);
    factors[0] * factors[2] * factors[1]
}

/// Visits each piece of `region` that a cap below `target` covers and no
/// fixed rectangle does, with its least density, width and height.
fn sweep_caps(
    region: Bounds,
    fixed: &[Rect],
    capped: &[Capped],
    target: f64,
    mut visit: impl FnMut(f64, f64, f64),
) {
    let (left, right) = region.x;
    let (bottom, top) = region.y;
    let reaches = |r: Rect| {
        let ((x0, x1), (y0, y1)) = (ends(r.x, r.width), ends(r.y, r.height));
        y0 < top && bottom < y1 && x0 < right && left < x1
    };
    let capped: Vec<Capped> = capped
        .iter()
        .copied()
        .filter(|cap| cap.density < target && reaches(cap.rect))
        .collect();
    if capped.is_empty() {
        return;
    }
    let fixed: Vec<Rect> = fixed.iter().copied().filter(|&r| reaches(r)).collect();
    // Slabs between the y edges the rectangles cut into the region.
    let mut edges = vec![bottom, top];
    for r in fixed
        .iter()
        .copied()
        .chain(capped.iter().map(|cap| cap.rect))
    {
        let (low, high) = ends(r.y, r.height);
        edges.extend([low, high].map(|edge| within(edge, bottom, top)));
    }
    sort_edges(&mut edges);
    // The x span of a rectangle that covers the slab, clipped to the region.
    let span = |r: Rect, low: Edge, high: Edge| {
        let (y0, y1) = ends(r.y, r.height);
        let (x0, x1) = ends(r.x, r.width);
        let (a, b) = (within(x0, left, right), within(x1, left, right));
        (y0 <= low && high <= y1 && a < b).then_some((a, b))
    };
    for slab in edges.windows(2) {
        let (low, high) = (slab[0], slab[1]);
        let caps: Vec<(Edge, Edge, f64)> = capped
            .iter()
            .filter_map(|cap| span(cap.rect, low, high).map(|(a, b)| (a, b, cap.density)))
            .collect();
        if caps.is_empty() {
            continue;
        }
        let blocked: Vec<(Edge, Edge)> = fixed.iter().filter_map(|&r| span(r, low, high)).collect();
        let mut points: Vec<Edge> = blocked
            .iter()
            .copied()
            .chain(caps.iter().map(|&(a, b, _)| (a, b)))
            .flat_map(|(a, b)| [a, b])
            .collect();
        sort_edges(&mut points);
        for pair in points.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            if blocked.iter().any(|&(x0, x1)| x0 <= a && b <= x1) {
                continue;
            }
            let least = caps
                .iter()
                .filter(|&&(x0, x1, _)| x0 <= a && b <= x1)
                .map(|&(_, _, density)| density)
                .fold(f64::INFINITY, f64::min);
            // A gap no cap covers takes nothing.
            if least.is_finite() {
                visit(least.min(target), length(a, b), length(low, high));
            }
        }
    }
}

/// A coordinate as an unevaluated sum: the nearest `f64` and what rounding
/// left over. Such pairs order like the exact values they stand for.
type Edge = (f64, f64);

struct Bounds {
    x: (Edge, Edge),
    y: (Edge, Edge),
}

/// Both ends of the span of `size` from `start`. The far end is exact, so
/// that a width below the spacing of `f64` there is neither lost nor grown.
fn ends(start: f64, size: f64) -> (Edge, Edge) {
    ((start, 0.0), sum_edge(start, size))
}

fn sum_edge(a: f64, b: f64) -> Edge {
    let sum = a + b;
    let rounded = sum - a;
    let rest = (a - (sum - rounded)) + (b - rounded);
    (sum, rest)
}

fn within(edge: Edge, low: Edge, high: Edge) -> Edge {
    if edge < low {
        low
    } else if edge > high {
        high
    } else {
        edge
    }
}

fn length(a: Edge, b: Edge) -> f64 {
    (b.0 - a.0) + (b.1 - a.1)
}

fn sort_edges(edges: &mut Vec<Edge>) {
    edges.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    edges.dedup();
}

/// The smooth periphery potential of `points` in `region`, and its
/// gradient; see the module documentation. An empty slice gives a value of
/// zero. Points need not lie inside the region: the potential is smooth
/// everywhere, and a point outside it is drawn to the wall it lies beyond.
///
/// # Errors
///
/// [`DensityError::InvalidRegion`] for a region like the density kernel
/// rejects, [`DensityError::InvalidSoftness`] for a softness that is not a
/// positive finite number, [`DensityError::NonFinitePoint`] for the first
/// point without finite coordinates, and [`DensityError::NumericalRange`]
/// for a value or gradient that is not finite.
pub fn periphery(
    region: Rect,
    points: &[(f64, f64)],
    softness: f64,
) -> Result<Periphery, DensityError> {
    if !region.valid()
        || !(region.x + region.width).is_finite()
        || !(region.y + region.height).is_finite()
    {
        return Err(DensityError::InvalidRegion);
    }
    if !(softness.is_finite() && softness > 0.0) {
        return Err(DensityError::InvalidSoftness);
    }
    let mut value = 0.0;
    let mut gradient = Vec::with_capacity(points.len());
    for (index, &(x, y)) in points.iter().enumerate() {
        if !(x.is_finite() && y.is_finite()) {
            return Err(DensityError::NonFinitePoint { index });
        }
        let (x, y) = (x - region.x, y - region.y);
        // Left, right, bottom and top, relative to the nearest wall.
        let distances = [x, region.width - x, y, region.height - y];
        let nearest = distances.iter().copied().fold(f64::INFINITY, f64::min);
        let weights: [f64; 4] = distances.map(|d| (-(d - nearest) / softness).exp());
        // The nearest wall weighs one, so the sum is at least one.
        let sum: f64 = weights.iter().sum();
        let [left, right, bottom, top] = weights.map(|w| w / sum);
        value += nearest - softness * sum.ln();
        gradient.push((left - right, bottom - top));
    }
    if !value.is_finite()
        || gradient
            .iter()
            .any(|g| !g.0.is_finite() || !g.1.is_finite())
    {
        return Err(DensityError::NumericalRange);
    }
    Ok(Periphery { value, gradient })
}

fn solve(grid: &Grid, density: &[f64]) -> (Vec<f64>, f64) {
    // Subtract a reference before averaging. A uniform charge then has
    // identically zero residual even if its mean would round differently.
    let reference = density[0];
    let offset = density.iter().map(|v| v - reference).sum::<f64>() / density.len() as f64;
    let charge = |d: f64| (d - reference) - offset;
    let mut psi: Vec<_> = density.iter().copied().map(charge).collect();
    let mut x = Dct::new(grid.nx);
    let mut y = Dct::new(grid.ny);
    transform_grid(&mut psi, &mut x, &mut y, false);
    for (v, row) in psi.chunks_exact_mut(grid.nx).enumerate() {
        let wy = PI * v as f64 / grid.region.height;
        for (u, coefficient) in row.iter_mut().enumerate() {
            if (u, v) == (0, 0) {
                *coefficient = 0.0;
            } else {
                let wx = PI * u as f64 / grid.region.width;
                let frequency = wx.hypot(wy);
                *coefficient = (*coefficient / frequency) / frequency;
            }
        }
    }
    transform_grid(&mut psi, &mut x, &mut y, true);
    let dot: f64 = density.iter().zip(&psi).map(|(&d, p)| charge(d) * p).sum();
    (psi, 0.5 * dot * (grid.dx * grid.dy))
}

// The separable transforms commute. Each plan reads a contiguous row or a
// strided column into its own reusable FFT buffer before writing back.
fn transform_grid(data: &mut [f64], x: &mut Dct, y: &mut Dct, inverse: bool) {
    let nx = x.phase.len();
    for row in data.chunks_exact_mut(nx) {
        x.transform(row, 1, inverse);
    }
    for i in 0..nx {
        y.transform(&mut data[i..], nx, inverse);
    }
}

type Complex = (f64, f64);

fn unit(angle: f64) -> Complex {
    let (sin, cos) = angle.sin_cos();
    (cos, sin)
}

/// Unnormalized DCT-II via the DFT of a length-2n even extension:
/// `F[k] = 2 exp(i pi k / 2n) sum_j x[j] cos(pi k (j + 1/2) / n)`.
struct Dct {
    phase: Vec<Complex>,
    roots: Vec<Complex>,
    work: Vec<Complex>,
}

impl Dct {
    fn new(n: usize) -> Self {
        let angle = PI / n as f64;
        Self {
            phase: (0..n).map(|k| unit(0.5 * angle * k as f64)).collect(),
            roots: (0..n).map(|k| unit(angle * k as f64)).collect(),
            work: vec![(0.0, 0.0); 2 * n],
        }
    }

    fn transform(&mut self, data: &mut [f64], stride: usize, inverse: bool) {
        let n = self.phase.len();
        if n == 1 {
            return;
        }
        if inverse {
            self.work[0] = (2.0 * data[0], 0.0);
            self.work[n] = (0.0, 0.0);
            for (k, &(c, s)) in self.phase.iter().enumerate().skip(1) {
                let value = 2.0 * data[k * stride];
                self.work[k] = (c * value, s * value);
                self.work[2 * n - k] = (c * value, -s * value);
            }
            fft(&mut self.work, &self.roots, true);
            for (j, &(re, _)) in self.work[..n].iter().enumerate() {
                data[j * stride] = re / (2 * n) as f64;
            }
        } else {
            for j in 0..n {
                let sample = (data[j * stride], 0.0);
                self.work[j] = sample;
                self.work[2 * n - 1 - j] = sample;
            }
            fft(&mut self.work, &self.roots, false);
            for (k, &(c, s)) in self.phase.iter().enumerate() {
                let (re, im) = self.work[k];
                data[k * stride] = 0.5 * (c * re + s * im);
            }
        }
    }
}

// Iterative radix-2 Cooley-Tukey butterflies after a bit-reversal permutation.
// The inverse changes the sign of the angle; its caller applies normalization.
fn fft(line: &mut [Complex], roots: &[Complex], inverse: bool) {
    let n = line.len();
    let stages = n.trailing_zeros();
    for i in 0..n {
        let j = i.reverse_bits() >> (usize::BITS - stages);
        if i < j {
            line.swap(i, j);
        }
    }
    for stage in 1..=stages {
        let size = 1 << stage;
        for chunk in line.chunks_exact_mut(size) {
            let (even, odd) = chunk.split_at_mut(size / 2);
            for (k, (a, b)) in even.iter_mut().zip(odd).enumerate() {
                let (c, s) = roots[k * (n / size)];
                let s = if inverse { s } else { -s };
                let (re, im) = (c * b.0 - s * b.1, s * b.0 + c * b.1);
                *b = (a.0 - re, a.1 - im);
                *a = (a.0 + re, a.1 + im);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cosine(position: usize, mode: usize, bins: usize) -> f64 {
        (PI * (position as f64 + 0.5) * mode as f64 / bins as f64).cos()
    }

    #[test]
    fn fast_cosines_match_direct_sums_and_invert() {
        let mut seed = 0x84a2_b761_u32;
        for nx in [1, 2, 4, 8, 16, 32, 64] {
            for ny in [1, 2, 4, 8, 16, 32, 64] {
                let input: Vec<f64> = (0..nx * ny)
                    .map(|_| {
                        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                        2.0 * (f64::from(seed) / f64::from(u32::MAX)) - 1.0
                    })
                    .collect();
                let mut actual = input.clone();
                let (mut x, mut y) = (Dct::new(nx), Dct::new(ny));
                transform_grid(&mut actual, &mut x, &mut y, false);

                for u in 0..nx {
                    let row_sums: Vec<f64> = input
                        .chunks_exact(nx)
                        .map(|row| {
                            row.iter()
                                .enumerate()
                                .map(|(i, d)| d * cosine(i, u, nx))
                                .sum()
                        })
                        .collect();
                    for v in 0..ny {
                        let direct: f64 = row_sums
                            .iter()
                            .enumerate()
                            .map(|(j, d)| d * cosine(j, v, ny))
                            .sum();
                        let error = (actual[v * nx + u] - direct).abs();
                        assert!(error < 3e-12, "{nx}x{ny} mode ({u},{v}) error {error}");
                    }
                }
                transform_grid(&mut actual, &mut x, &mut y, true);
                for (a, b) in actual.iter().zip(input) {
                    assert!((a - b).abs() < 3e-14, "{nx}x{ny} inverse: {a} vs {b}");
                }
            }
        }
    }

    #[test]
    fn poisson_eigenmodes_on_unequal_physical_axes() {
        let region = Rect {
            x: 1.0,
            y: -1.0,
            width: 21.0,
            height: 10.0,
        };
        let grid = Grid::new(region, (16, 8)).unwrap();
        for (u, v) in [(0, 1), (5, 0), (2, 3), (15, 7)] {
            let mut charge = Vec::new();
            for j in 0..grid.ny {
                for i in 0..grid.nx {
                    charge.push(cosine(i, u, grid.nx) * cosine(j, v, grid.ny));
                }
            }
            let eigenvalue =
                (PI * u as f64 / region.width).powi(2) + (PI * v as f64 / region.height).powi(2);
            let (psi, energy) = solve(&grid, &charge);
            for (p, d) in psi.iter().zip(&charge) {
                assert!((p - d / eigenvalue).abs() < 2e-13);
            }
            let expected =
                0.5 * grid.dx * grid.dy * charge.iter().map(|d| d * d / eigenvalue).sum::<f64>();
            assert!((energy - expected).abs() < 2e-12);
        }
        let (psi, energy) = solve(&grid, &vec![0.7; grid.nx * grid.ny]);
        assert!(psi.iter().all(|&p| p == 0.0));
        assert_eq!(energy, 0.0);
    }

    #[test]
    fn periphery_gradient_matches_central_differences() {
        let region = Rect {
            x: -3.0,
            y: 1.5,
            width: 20.0,
            height: 12.0,
        };
        // Interior points off the medial axes, at x = 7 and y = 7.5: near
        // a wall, near a corner and in the blend between two walls; then
        // one beyond the region.
        let points = [(2.5, 3.25), (15.0, 11.0), (7.1, 7.3), (-1.0, 20.0)];
        for softness in [0.25, 2.0, 50.0] {
            let periphery = super::periphery(region, &points, softness).unwrap();
            let h = 1e-5;
            for (index, _) in points.iter().enumerate() {
                for axis in [0, 1] {
                    let mut plus = points;
                    let mut minus = points;
                    if axis == 0 {
                        plus[index].0 += h;
                        minus[index].0 -= h;
                    } else {
                        plus[index].1 += h;
                        minus[index].1 -= h;
                    }
                    let difference = (super::periphery(region, &plus, softness).unwrap().value
                        - super::periphery(region, &minus, softness).unwrap().value)
                        / (2.0 * h);
                    let actual = if axis == 0 {
                        periphery.gradient[index].0
                    } else {
                        periphery.gradient[index].1
                    };
                    assert!(
                        (actual - difference).abs() < 1e-7 * difference.abs().max(1.0),
                        "softness {softness}, point {index}, axis {axis}: {actual} vs {difference}"
                    );
                }
            }
            for &(gx, gy) in &periphery.gradient {
                assert!(gx.hypot(gy) <= 1.0 + 1e-12);
            }
            // Within tau ln 4 of the true minimum distance, and not above it.
            for (index, &(x, y)) in points.iter().enumerate() {
                let nearest = [
                    x - region.x,
                    region.x + region.width - x,
                    y - region.y,
                    region.y + region.height - y,
                ]
                .into_iter()
                .fold(f64::INFINITY, f64::min);
                let point_value = super::periphery(region, &[points[index]], softness)
                    .unwrap()
                    .value;
                assert!(point_value <= nearest + 1e-12);
                assert!(point_value >= nearest - softness * 4.0f64.ln() - 1e-12);
            }
        }
        let empty = super::periphery(region, &[], 1.0).unwrap();
        assert_eq!((empty.value, empty.gradient.len()), (0.0, 0));
    }

    #[test]
    fn periphery_rejects_defects_in_order() {
        let region = Rect {
            x: 0.0,
            y: 0.0,
            width: 8.0,
            height: 8.0,
        };
        assert_eq!(
            super::periphery(
                Rect {
                    width: 0.0,
                    ..region
                },
                &[],
                1.0
            ),
            Err(DensityError::InvalidRegion)
        );
        for softness in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(
                super::periphery(region, &[], softness),
                Err(DensityError::InvalidSoftness)
            );
        }
        assert_eq!(
            super::periphery(region, &[(0.0, 0.0), (f64::NAN, 1.0)], 1.0),
            Err(DensityError::NonFinitePoint { index: 1 })
        );
        // A point whose distance to a wall is not representable.
        assert_eq!(
            super::periphery(
                Rect {
                    x: -f64::MAX,
                    y: 0.0,
                    width: f64::MAX,
                    height: 8.0,
                },
                &[(f64::MAX, 4.0)],
                1.0,
            ),
            Err(DensityError::NumericalRange)
        );
        // A point far outside is drawn to the wall it lies beyond, with a
        // gradient of unit length.
        let outside = super::periphery(region, &[(30.0, 4.0)], 1.0).unwrap();
        assert!((outside.gradient[0].0 + 1.0).abs() < 1e-9);
        assert_eq!(outside.gradient[0].1, 0.0);
    }
}
