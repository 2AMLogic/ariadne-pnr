//! Bin density of placed footprints, and displacement from a reference
//! placement.
use super::geometry::{footprint, Library};
use super::grid::Grid;
use super::{
    BinDensity, Code, Collector, Density, Displacement, MetricsError, Operations, Reference,
};
use crate::def::{Design, Placement, Position};

/// Utilization histogram buckets: ten half-open deciles from 0.0 to 1.0, then
/// one bucket for 1.0 and above.
pub const HISTOGRAM_BUCKETS: usize = 11;

/// The footprint area of every placed component, binned and split by
/// movability. Geometry outside the envelope is clipped away and only counted
/// in the outside totals.
pub(crate) fn density(
    design: &Design,
    library: &Library<'_>,
    grid: &Grid,
    operations: &mut Operations,
) -> Result<Density, MetricsError> {
    let envelope = grid.envelope();
    let (ex0, ey0, ex1, ey1) = (
        i128::from(envelope.x0),
        i128::from(envelope.y0),
        i128::from(envelope.x1),
        i128::from(envelope.y1),
    );
    let mut bins = Vec::with_capacity(grid.len());
    for iy in 0..grid.rows() {
        for ix in 0..grid.columns() {
            let area = grid.width(ix).checked_mul(grid.height(iy)).ok_or_else(|| {
                MetricsError::single(
                    Code::Overflow,
                    format!("bin ({ix}, {iy})"),
                    "the bin area exceeds the signed 128-bit range",
                )
            })?;
            bins.push(BinDensity {
                area,
                movable: 0,
                immutable: 0,
            });
        }
    }
    let (mut outside_movable, mut outside_immutable) = (0_i128, 0_i128);
    let mut total_occupied = 0_i128;
    for component in &design.components {
        let (position, movable) = match component.placement {
            Placement::Unplaced => continue,
            Placement::Placed(position) => (position, true),
            Placement::Fixed(position) | Placement::Cover(position) => (position, false),
        };
        let Some(macro_) = library.macros.get(component.model.as_str()) else {
            continue; // The macro's defect is already reported.
        };
        let [low, high] = footprint(position.location, position.orientation, macro_.size);
        let inside =
            |low: i128, high: i128, lo: i128, hi: i128| (high.min(hi) - low.max(lo)).max(0);
        let overflow = |message| MetricsError::single(Code::Overflow, &component.name, message);
        // The whole footprint may exceed i128 even when both reported
        // parts fit. Validate the clipped and outside areas separately.
        let area = ((high.0 - low.0) as u128)
            .checked_mul((high.1 - low.1) as u128)
            .ok_or_else(|| overflow("the footprint area exceeds the unsigned 128-bit range"))?;
        let clipped =
            inside(low.0, high.0, ex0, ex1) as u128 * inside(low.1, high.1, ey0, ey1) as u128;
        let outside = i128::try_from(area - clipped)
            .map_err(|_| overflow("the outside area exceeds the signed 128-bit range"))?;
        let clipped = i128::try_from(clipped)
            .map_err(|_| overflow("the in-envelope area exceeds the signed 128-bit range"))?;
        // Each bin contribution is part of this nonnegative sum. Checking it
        // also bounds the per-bin and population sums used in the JSON report.
        total_occupied = total_occupied
            .checked_add(clipped)
            .ok_or_else(|| overflow("total occupied area exceeds the signed 128-bit range"))?;
        let outside_sum = if movable {
            &mut outside_movable
        } else {
            &mut outside_immutable
        };
        *outside_sum = outside_sum
            .checked_add(outside)
            .ok_or_else(|| overflow("total outside area exceeds the signed 128-bit range"))?;
        for iy in grid.rows_meeting(low.1, high.1) {
            let (y_low, y_high) = grid.y_bounds(iy);
            let dy = inside(low.1, high.1, y_low, y_high);
            for ix in grid.columns_meeting(low.0, high.0) {
                let (x_low, x_high) = grid.x_bounds(ix);
                let dx = inside(low.0, high.0, x_low, x_high);
                let bin = &mut bins[grid.index(ix, iy)];
                let occupied = dx * dy;
                if movable {
                    bin.movable += occupied;
                } else {
                    bin.immutable += occupied;
                }
                operations.footprint_bin_visits += 1;
            }
        }
    }
    let mut histogram = vec![0; HISTOGRAM_BUCKETS];
    for bin in &bins {
        histogram[histogram_bucket(bin.occupied(), bin.area)] += 1;
    }
    Ok(Density {
        bins,
        outside_movable,
        outside_immutable,
        histogram,
    })
}

/// The bucket for `occupied / area`. The threshold for decile `k` is
/// `ceil(k * area / 10)`. Split the area before multiplying to keep it exact.
fn histogram_bucket(occupied: i128, area: i128) -> usize {
    let (whole, remainder) = (area / 10, area % 10);
    (1..HISTOGRAM_BUCKETS)
        .rev()
        .find(|&bucket| {
            let k = bucket as i128;
            occupied >= k * whole + (k * remainder + 9) / 10
        })
        .unwrap_or(0)
}

/// The L1 displacement of every movable component from `reference`: mean,
/// nearest-rank p95 and maximum in DEF DBU.
pub(crate) fn displacement(
    design: &Design,
    reference: &Reference,
    collector: &mut Collector,
) -> Displacement {
    let mut values = Vec::new();
    for component in &design.components {
        let Position { location, .. } = match component.placement {
            Placement::Placed(position) => position,
            Placement::Unplaced | Placement::Fixed(_) | Placement::Cover(_) => continue,
        };
        match reference.location(&component.name) {
            Some(target) => {
                let dx = (i128::from(location.0) - i128::from(target.0)).abs();
                let dy = (i128::from(location.1) - i128::from(target.1)).abs();
                values.push(dx + dy);
            }
            None => collector.push(
                Code::MissingReference,
                component.name.clone(),
                "the reference placement has no placed component of this name",
            ),
        }
    }
    values.sort_unstable();
    let count = values.len();
    let l1_sum = values.iter().sum();
    Displacement {
        count,
        l1_sum,
        mean: (count > 0).then_some(l1_sum as f64 / count as f64),
        p95: nearest_rank(&values, 95),
        max: values.last().copied(),
    }
}

/// The nearest-rank percentile `percent` of ascending `values`: the value at
/// rank `ceil(percent / 100 * n)`.
fn nearest_rank(values: &[i128], percent: i128) -> Option<i128> {
    let n = i128::try_from(values.len()).ok()?;
    if n == 0 {
        return None;
    }
    let rank = ((n * percent + 99) / 100).clamp(1, n);
    values
        .get(usize::try_from(rank - 1).expect("a positive rank"))
        .copied()
}
