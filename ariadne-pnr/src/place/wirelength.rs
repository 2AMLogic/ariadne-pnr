//! The weighted-average smooth wirelength and its exact gradient.
//!
//! # Model
//!
//! The weighted-average model of M.-K. Hsu, Y.-W. Chang and V. Balabanov,
//! "TSV-aware analytical placement for 3D IC designs based on a novel
//! weighted-average wirelength model" (DAC, 2011), replaces the maximum and
//! the minimum in a net's half-perimeter wirelength by weighted averages of
//! its pin coordinates. Along one axis the `m` pins of a net sit at
//! `z_1, ..., z_m`: the coordinate of a movable cell plus the pin's offset,
//! or the position of a fixed pin. With the smoothing parameter `gamma`,
//!
//! ```text
//! max_gamma(z) = sum_k z_k exp(z_k / gamma)  / sum_k exp(z_k / gamma)
//! min_gamma(z) = sum_k z_k exp(-z_k / gamma) / sum_k exp(-z_k / gamma)
//! W_z           = max_gamma(z) - min_gamma(z)
//! ```
//!
//! and the objective is `sum_n weight_n * (W_x(n) + W_y(n))`. A weighted
//! average of the `z_k` lies between `z_min` and `z_max`, so `W_z` never
//! exceeds the exact extent `z_max - z_min` and rises to it as `gamma`
//! falls. [`evaluate`] returns the objective and its derivative with respect
//! to the `x` and the `y` coordinate of every movable cell; a fixed pin
//! moves the value and receives no gradient, and the pins one cell carries
//! all accumulate into that cell's gradient.
//!
//! # Evaluation
//!
//! With `t_k = (z_max - z_k) / gamma` and `s_k = (z_k - z_min) / gamma`, both
//! at least zero, and with `M(t) = sum_k t_k exp(-t_k) / sum_k exp(-t_k)`:
//!
//! ```text
//! max_gamma(z)    = z_max - gamma * M(t)
//! min_gamma(z)    = z_min + gamma * M(s)
//! W_z             = (z_max - z_min) - gamma * (M(t) + M(s))
//! dW_z / dz_k     = [exp(-t_k) (1 + M(t)) - t_k exp(-t_k)] / sum_j exp(-t_j)
//!                 - [exp(-s_k) (1 + M(s)) - s_k exp(-s_k)] / sum_j exp(-s_j)
//! ```
//!
//! Where the extent is no larger than `gamma`, `W_z` is the small difference
//! of two nearly equal terms in that form, so it is evaluated about the mean
//! pin coordinate instead. With `d_k = z_k - mean(z)`, `v_k = d_k / gamma`,
//! `S_+ = sum_k exp(v_k)`, `S_- = sum_k exp(-v_k)`, `p_k = exp(v_k) / S_+`
//! and `q_k = exp(-v_k) / S_-`:
//!
//! ```text
//! a           = sum_k d_k (exp(v_k) - 1) / S_+
//! b           = sum_k d_k (exp(-v_k) - 1) / S_-
//! W_z         = a - b
//! dW_z / dz_k = (p_k - q_k) + p_k (v_k - a / gamma) + q_k (v_k - b / gamma)
//! p_k - q_k   = (exp(v_k) - 1) / S_+ - (exp(-v_k) - 1) / S_-
//!             - sum_j 2 sinh(v_j) / (S_+ S_-)
//! ```
//!
//! Both terms of `a - b` are at least zero, and `exp(x) - 1` is computed
//! without cancellation, so a large `gamma` does not erase the value or the
//! gradient.
//!
//! In the first form every exponential has a non-positive argument, so no span,
//! however many times larger than `gamma`, overflows; a `t` beyond the floating-point
//! range is capped and gives a zero weight. The value depends on the
//! coordinates only through their differences from the extreme pins, so
//! translating every pin leaves it unchanged up to the rounding of the
//! translated sums. Since `gamma * (M(t) + M(s))` is never negative, and the
//! second form stays near or below half the extent, the evaluated `W_z` is at most `z_max - z_min` rounding included, and the
//! objective is at most the exact weighted HPWL accumulated in the same
//! order. In the first form `W_z` carries the absolute rounding error of its
//! extent, so a gap below HPWL smaller than that reads as zero.
//!
//! A weight is applied before anything can exceed the floating-point range: a
//! representable weighted wirelength is returned even where an extent, or the
//! sum of the two extents of a net, is not representable.
//!
//! # Determinism
//!
//! Nets are visited in slice order and pins in vector order, and every sum
//! is a sequence of additions in that order. There is no shared or global
//! state, so repeated or concurrent evaluations of one input give
//! bit-identical results.
//!
//! # Complexity
//!
//! Evaluation takes time linear in the cell count and the pin count, with
//! a fixed number of exponential evaluations per pin, and storage linear in the cell count
//! beyond the returned gradient plus one record per pin of the largest net.

use std::fmt;

/// One pin of a net: on a movable cell, or fixed in place.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pin {
    /// A pin at `offset` from the origin of the movable cell at index `cell`
    /// of the `cells` slice given to [`evaluate`].
    Movable { cell: usize, offset: (f64, f64) },
    /// A pin at the absolute `position`.
    Fixed { position: (f64, f64) },
}

impl Pin {
    /// The pin's position when the movable cells are at `cells`.
    fn position(self, cells: &[(f64, f64)]) -> (f64, f64) {
        match self {
            Self::Movable { cell, offset } => (cells[cell].0 + offset.0, cells[cell].1 + offset.1),
            Self::Fixed { position } => position,
        }
    }
}

/// A net and the weight of its wirelength in the objective.
#[derive(Debug, Clone, PartialEq)]
pub struct Net {
    /// A finite weight of at least zero. A zero weight removes the net.
    pub weight: f64,
    /// At least one pin.
    pub pins: Vec<Pin>,
}

/// A smooth wirelength objective and its gradient.
#[derive(Debug, Clone, PartialEq)]
pub struct Objective {
    /// The objective: the sum of `weight * (W_x + W_y)` over the nets.
    pub value: f64,
    /// The derivative of [`Objective::value`] with respect to the `x` and the
    /// `y` coordinate of each movable cell, in the order of `cells`.
    pub gradient: Vec<(f64, f64)>,
}

/// Why no objective could be evaluated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WirelengthError {
    /// `gamma` is NaN or infinite.
    NonFiniteGamma,
    /// `gamma` is zero or negative.
    NonPositiveGamma,
    /// The cell at this index has a coordinate that is NaN or infinite.
    NonFiniteCell { cell: usize },
    /// The net at this index has a weight that is negative, NaN or infinite.
    InvalidWeight { net: usize },
    /// The net at this index has no pins.
    EmptyNet { net: usize },
    /// The pin at `pin` of the net at `net` has an offset or a position that
    /// is NaN or infinite. A movable pin's position is its cell plus its
    /// offset, which can overflow although both are finite.
    NonFinitePin { net: usize, pin: usize },
    /// The pin at `pin` of the net at `net` names a cell that does not exist.
    UnknownCell { net: usize, pin: usize, cell: usize },
}

impl fmt::Display for WirelengthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NonFiniteGamma => f.write_str("gamma must be finite"),
            Self::NonPositiveGamma => f.write_str("gamma must be positive"),
            Self::NonFiniteCell { cell } => {
                write!(f, "cell {cell} has a coordinate that is not finite")
            }
            Self::InvalidWeight { net } => {
                write!(f, "net {net} has a weight that is negative or not finite")
            }
            Self::EmptyNet { net } => write!(f, "net {net} has no pins"),
            Self::NonFinitePin { net, pin } => {
                write!(
                    f,
                    "pin {pin} of net {net} has a coordinate that is not finite"
                )
            }
            Self::UnknownCell { net, pin, cell } => {
                write!(
                    f,
                    "pin {pin} of net {net} names cell {cell}, which does not exist"
                )
            }
        }
    }
}

impl std::error::Error for WirelengthError {}

/// An `x` or a `y` coordinate of a position.
#[derive(Clone, Copy)]
enum Axis {
    X,
    Y,
}

impl Axis {
    /// The coordinate of `position` on this axis.
    fn of(self, position: (f64, f64)) -> f64 {
        match self {
            Self::X => position.0,
            Self::Y => position.1,
        }
    }

    /// Increase the coordinate on this axis of one cell's gradient.
    fn add(self, gradient: &mut (f64, f64), delta: f64) {
        match self {
            Self::X => gradient.0 += delta,
            Self::Y => gradient.1 += delta,
        }
    }
}

/// The weighted-average wirelength of `nets` over the movable `cells`, and
/// its gradient, smoothed by `gamma`.
///
/// # Errors
///
/// [`WirelengthError::NonFiniteGamma`] or [`WirelengthError::NonPositiveGamma`]
/// when `gamma` is not a positive finite number. Otherwise the first defect
/// in input order: a cell or a pin whose coordinate is not finite, a weight
/// that is negative or not finite, a net without pins, or a pin naming a
/// cell outside `cells`. An invalid input evaluates nothing.
///
/// # Examples
///
/// ```
/// use ariadne_pnr::place::wirelength::{evaluate, Net, Pin};
///
/// // Two cells 10 apart on x, joined by one net.
/// let cells = [(0.0, 0.0), (10.0, 0.0)];
/// let nets = [Net {
///     weight: 1.0,
///     pins: vec![
///         Pin::Movable { cell: 0, offset: (0.0, 0.0) },
///         Pin::Movable { cell: 1, offset: (0.0, 0.0) },
///     ],
/// }];
/// let objective = evaluate(&cells, &nets, 1.0).unwrap();
///
/// // Two pins a distance L apart give L * tanh(L / (2 * gamma)), whose
/// // slope is tanh(u) + u * (1 - tanh(u)^2) at u = L / (2 * gamma).
/// let u = 5.0f64;
/// let slope = u.tanh() + u * (1.0 - u.tanh() * u.tanh());
/// assert!((objective.value - 10.0 * u.tanh()).abs() < 1e-12);
/// assert!((objective.gradient[0].0 + slope).abs() < 1e-12);
/// assert!((objective.gradient[1].0 - slope).abs() < 1e-12);
/// assert_eq!(objective.gradient[0].1, 0.0);
/// ```
pub fn evaluate(
    cells: &[(f64, f64)],
    nets: &[Net],
    gamma: f64,
) -> Result<Objective, WirelengthError> {
    validate(cells, nets, gamma)?;
    let mut objective = Objective {
        value: 0.0,
        gradient: vec![(0.0, 0.0); cells.len()],
    };
    // The soft weights of one net's pins, reused across nets and axes.
    let mut weights = Vec::new();
    // A zero weight removes the net, whatever its extent.
    for net in nets.iter().filter(|net| net.weight > 0.0) {
        weights.resize(net.pins.len(), [(0.0, 0.0); 2]);
        let (pins, weight) = (net.pins.as_slice(), net.weight);
        let x = smooth_extent(
            pins,
            cells,
            gamma,
            Axis::X,
            weight,
            &mut weights,
            &mut objective.gradient,
        );
        let y = smooth_extent(
            pins,
            cells,
            gamma,
            Axis::Y,
            weight,
            &mut weights,
            &mut objective.gradient,
        );
        let sum = x.length + y.length;
        objective.value += if x.unit == 1.0 && y.unit == 1.0 && sum.is_finite() {
            weight * sum
        } else {
            weight * x.length * x.unit + weight * y.length * y.unit
        };
    }
    Ok(objective)
}

/// The first defect in `gamma`, then `cells`, then `nets` in order.
fn validate(cells: &[(f64, f64)], nets: &[Net], gamma: f64) -> Result<(), WirelengthError> {
    if !gamma.is_finite() {
        return Err(WirelengthError::NonFiniteGamma);
    }
    if gamma <= 0.0 {
        return Err(WirelengthError::NonPositiveGamma);
    }
    for (cell, &(x, y)) in cells.iter().enumerate() {
        if !(x.is_finite() && y.is_finite()) {
            return Err(WirelengthError::NonFiniteCell { cell });
        }
    }
    for (net_index, net) in nets.iter().enumerate() {
        if !(net.weight.is_finite() && net.weight >= 0.0) {
            return Err(WirelengthError::InvalidWeight { net: net_index });
        }
        if net.pins.is_empty() {
            return Err(WirelengthError::EmptyNet { net: net_index });
        }
        for (pin_index, pin) in net.pins.iter().enumerate() {
            if let Pin::Movable { cell, .. } = *pin {
                if cell >= cells.len() {
                    return Err(WirelengthError::UnknownCell {
                        net: net_index,
                        pin: pin_index,
                        cell,
                    });
                }
            }
            // Cells are finite, so this covers the offset and the sum too.
            let (x, y) = pin.position(cells);
            if !(x.is_finite() && y.is_finite()) {
                return Err(WirelengthError::NonFinitePin {
                    net: net_index,
                    pin: pin_index,
                });
            }
        }
    }
    Ok(())
}

/// `(exp(-t), t * exp(-t))` for a `t` of at least zero. A `t` beyond the
/// floating-point range is capped: it weighs nothing, as any `t` beyond
/// about 746 already does, instead of turning the product into a NaN.
fn soft(t: f64) -> (f64, f64) {
    let t = t.min(f64::MAX);
    let w = (-t).exp();
    (w, w * t)
}

/// A smooth extent of `length * unit`. The `unit` is 2 for an extent that may
/// not be representable, and 1 otherwise.
struct Extent {
    length: f64,
    unit: f64,
}

/// The smooth extent of one net's pins along `axis`, after adding `weight`
/// times each pin's derivative to the gradient of its cell. `weights` is
/// scratch space, one row per pin.
fn smooth_extent(
    pins: &[Pin],
    cells: &[(f64, f64)],
    gamma: f64,
    axis: Axis,
    weight: f64,
    weights: &mut [[(f64, f64); 2]],
    gradient: &mut [(f64, f64)],
) -> Extent {
    let first = axis.of(pins[0].position(cells));
    let (mut low, mut high) = (first, first);
    for pin in &pins[1..] {
        let z = axis.of(pin.position(cells));
        low = low.min(z);
        high = high.max(z);
    }
    if high - low <= gamma {
        let length = near_extent(pins, cells, gamma, axis, low, weight, weights, gradient);
        return Extent { length, unit: 1.0 };
    }
    // Halve every coordinate when the span itself overflows.
    let unit = if (high - low).is_finite() { 1.0 } else { 2.0 };
    let scale = 1.0 / unit;

    // Per pin, toward the maximum then the minimum. Per direction, the sums
    // of the weights and of the weighted distances over the pins.
    let mut sum = [(0.0, 0.0); 2];
    for (pin, row) in pins.iter().zip(weights.iter_mut()) {
        let z = axis.of(pin.position(cells));
        *row = [
            soft((high * scale - z * scale) / gamma * unit),
            soft((z * scale - low * scale) / gamma * unit),
        ];
        for (total, (weight, moment)) in sum.iter_mut().zip(row.iter()) {
            total.0 += weight;
            total.1 += moment;
        }
    }
    let mean = [sum[0].1 / sum[0].0, sum[1].1 / sum[1].0];

    for (pin, row) in pins.iter().zip(weights.iter()) {
        let toward_high = (row[0].0 * (1.0 + mean[0]) - row[0].1) / sum[0].0;
        let toward_low = (row[1].0 * (1.0 + mean[1]) - row[1].1) / sum[1].0;
        if let Pin::Movable { cell, .. } = *pin {
            axis.add(&mut gradient[cell], weight * (toward_high - toward_low));
        }
    }
    let smoothing = gamma * ((mean[0] + mean[1]) * scale);
    Extent {
        length: (high * scale - low * scale - smoothing).max(0.0),
        unit,
    }
}

/// [`smooth_extent`] for pins spanning at most `gamma` from `low`, evaluated
/// about their mean coordinate.
#[allow(clippy::too_many_arguments)]
fn near_extent(
    pins: &[Pin],
    cells: &[(f64, f64)],
    gamma: f64,
    axis: Axis,
    low: f64,
    weight: f64,
    weights: &mut [[(f64, f64); 2]],
    gradient: &mut [(f64, f64)],
) -> f64 {
    let count = pins.len() as f64;
    let mean: f64 = pins
        .iter()
        .map(|pin| (axis.of(pin.position(cells)) - low) / count)
        .sum();

    // Per pin, `(exp(v) - 1, d)` and `(exp(-v) - 1, v)`.
    let (mut up_sum, mut down_sum, mut sinh_sum) = (count, count, 0.0);
    for (pin, row) in pins.iter().zip(weights.iter_mut()) {
        let d = (axis.of(pin.position(cells)) - low) - mean;
        let v = d / gamma;
        *row = [(v.exp_m1(), d), ((-v).exp_m1(), v)];
        up_sum += row[0].0;
        down_sum += row[1].0;
        sinh_sum += 2.0 * v.sinh();
    }
    let (mut a, mut b) = (0.0, 0.0);
    for &[(up, d), (down, _)] in weights.iter() {
        a += d * (up / up_sum);
        b += d * (down / down_sum);
    }

    let shift = sinh_sum / (up_sum * down_sum);
    for (pin, &[(up, _), (down, v)]) in pins.iter().zip(weights.iter()) {
        if let Pin::Movable { cell, .. } = *pin {
            let difference = up / up_sum - down / down_sum - shift;
            let p = (1.0 + up) / up_sum;
            let q = (1.0 + down) / down_sum;
            let derivative = difference + p * (v - a / gamma) + q * (v - b / gamma);
            axis.add(&mut gradient[cell], weight * derivative);
        }
    }
    (a - b).max(0.0)
}
