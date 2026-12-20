//! The rectangular bin grid shared by density and RUDY.
use super::{Code, MetricsError, MAX_GRID_AXIS};
use crate::geometry::Dbu;
use std::ops::Range;

/// A closed rectangular region in DEF DBU: the evaluation envelope, and so
/// the extent of every bin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Envelope {
    pub x0: Dbu,
    pub y0: Dbu,
    pub x1: Dbu,
    pub y1: Dbu,
}

impl Envelope {
    /// The envelope spanning two opposite corners, in either order.
    pub fn new(x0: Dbu, y0: Dbu, x1: Dbu, y1: Dbu) -> Self {
        let (x0, x1) = (x0.min(x1), x0.max(x1));
        let (y0, y1) = (y0.min(y1), y0.max(y1));
        Self { x0, y0, x1, y1 }
    }

    pub(crate) fn validate(self) -> Result<Self, MetricsError> {
        if self.x0 >= self.x1 || self.y0 >= self.y1 {
            return Err(MetricsError::single(
                Code::InvalidEnvelope,
                format!("({} {}) ({} {})", self.x0, self.y0, self.x1, self.y1),
                "the envelope must enclose a positive area",
            ));
        }
        Ok(self)
    }

    /// The width and height, widened so that their difference never overflows.
    pub fn size(self) -> (i128, i128) {
        (
            i128::from(self.x1) - i128::from(self.x0),
            i128::from(self.y1) - i128::from(self.y0),
        )
    }
}

/// `columns` by `rows` bins that tile an envelope. The unit remainder of an
/// axis is spread over its first bins, so no bin is empty, and the last bin
/// on each axis includes the envelope's upper boundary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grid {
    envelope: Envelope,
    /// Bin boundaries, `columns + 1` ascending values.
    xs: Vec<i128>,
    ys: Vec<i128>,
}

impl Grid {
    pub fn new(envelope: Envelope, columns: usize, rows: usize) -> Result<Self, MetricsError> {
        if !(1..=MAX_GRID_AXIS).contains(&columns) || !(1..=MAX_GRID_AXIS).contains(&rows) {
            let subject = format!("{columns}x{rows}");
            return Err(MetricsError::single(
                Code::GridOutOfRange,
                subject,
                format!("each grid axis must hold 1 to {MAX_GRID_AXIS} bins"),
            ));
        }
        let envelope = envelope.validate()?;
        let (width, height) = envelope.size();
        let xs = boundaries(i128::from(envelope.x0), width, columns);
        let ys = boundaries(i128::from(envelope.y0), height, rows);
        if xs.windows(2).any(|w| w[0] == w[1]) || ys.windows(2).any(|w| w[0] == w[1]) {
            return Err(MetricsError::single(
                Code::ZeroAreaBin,
                format!("{columns}x{rows}"),
                format!(
                    "the envelope spans only {} by {} DBU, too few for this grid",
                    width, height
                ),
            ));
        }
        Ok(Self { envelope, xs, ys })
    }

    pub fn envelope(&self) -> Envelope {
        self.envelope
    }

    pub fn columns(&self) -> usize {
        self.xs.len() - 1
    }

    pub fn rows(&self) -> usize {
        self.ys.len() - 1
    }

    /// The bin count, `columns * rows`.
    pub fn len(&self) -> usize {
        (self.xs.len() - 1) * (self.ys.len() - 1)
    }

    /// Whether the grid holds no bin; always false for a valid grid.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The row-major index of a bin: `y * columns + x`.
    pub fn index(&self, x: usize, y: usize) -> usize {
        y * self.columns() + x
    }

    /// The closed span of column `x`.
    pub fn x_bounds(&self, x: usize) -> (i128, i128) {
        (self.xs[x], self.xs[x + 1])
    }

    /// The closed span of row `y`.
    pub fn y_bounds(&self, y: usize) -> (i128, i128) {
        (self.ys[y], self.ys[y + 1])
    }

    /// The closed span of bin `x`, `y` as `(x_low, y_low, x_high, y_high)`.
    pub fn bin(&self, x: usize, y: usize) -> (i128, i128, i128, i128) {
        let (x_low, x_high) = self.x_bounds(x);
        let (y_low, y_high) = self.y_bounds(y);
        (x_low, y_low, x_high, y_high)
    }

    /// The width of column `x`.
    pub fn width(&self, x: usize) -> i128 {
        self.xs[x + 1] - self.xs[x]
    }

    /// The height of row `y`.
    pub fn height(&self, y: usize) -> i128 {
        self.ys[y + 1] - self.ys[y]
    }

    /// The widths of the columns, in order.
    pub fn widths(&self) -> impl Iterator<Item = i128> + '_ {
        self.xs.windows(2).map(|w| w[1] - w[0])
    }

    /// The heights of the rows, in order.
    pub fn heights(&self) -> impl Iterator<Item = i128> + '_ {
        self.ys.windows(2).map(|w| w[1] - w[0])
    }

    /// The columns whose span shares positive length with `[low, high]`.
    pub(crate) fn columns_meeting(&self, low: i128, high: i128) -> Range<usize> {
        meeting(&self.xs, 1, low, high)
    }

    /// The rows whose span shares positive length with `[low, high]`.
    pub(crate) fn rows_meeting(&self, low: i128, high: i128) -> Range<usize> {
        meeting(&self.ys, 1, low, high)
    }

    /// [`Self::columns_meeting`] for coordinates in half DBU.
    pub(crate) fn columns_meeting_in_half_dbu(&self, low: i128, high: i128) -> Range<usize> {
        meeting(&self.xs, 2, low, high)
    }

    /// [`Self::rows_meeting`] for coordinates in half DBU.
    pub(crate) fn rows_meeting_in_half_dbu(&self, low: i128, high: i128) -> Range<usize> {
        meeting(&self.ys, 2, low, high)
    }

    /// The column that owns the line `x`, in half DBU: bins are half-open,
    /// except that the last one includes the envelope's upper boundary.
    /// `None` outside.
    pub(crate) fn column_owning_in_half_dbu(&self, x: i128) -> Option<usize> {
        owning(&self.xs, 2, x)
    }

    /// The row that owns the line `y`, in half DBU; see
    /// [`Self::column_owning_in_half_dbu`].
    pub(crate) fn row_owning_in_half_dbu(&self, y: i128) -> Option<usize> {
        owning(&self.ys, 2, y)
    }
}

/// The `count + 1` boundaries that split `length` from `start` as evenly as
/// the integer grid allows.
fn boundaries(start: i128, length: i128, count: usize) -> Vec<i128> {
    let count = count as i128;
    let (base, remainder) = (length / count, length % count);
    (0..=count)
        .map(|k| start + k * base + k.min(remainder))
        .collect()
}

/// Among the `n` spans of ascending `bounds`, scaled by `scale`, those that
/// share positive length with `[low, high]`.
fn meeting(bounds: &[i128], scale: i128, low: i128, high: i128) -> Range<usize> {
    if low >= high {
        return 0..0;
    }
    let n = bounds.len() - 1;
    // Span `k` meets the interval when its upper boundary lies beyond `low`
    // and its lower boundary lies below `high`.
    let first = bounds[1..].partition_point(|&b| b * scale <= low);
    let last = bounds.partition_point(|&b| b * scale < high).min(n);
    if first > last {
        0..0
    } else {
        first..last
    }
}

/// The one scaled span that owns the line at `coordinate`.
fn owning(bounds: &[i128], scale: i128, coordinate: i128) -> Option<usize> {
    let n = bounds.len() - 1;
    if coordinate < bounds[0] * scale || coordinate > bounds[n] * scale {
        return None;
    }
    if coordinate == bounds[n] * scale {
        return Some(n - 1);
    }
    Some(bounds[1..].partition_point(|&b| b * scale <= coordinate))
}
