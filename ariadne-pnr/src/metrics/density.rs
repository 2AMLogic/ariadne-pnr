//! Bin density of placed footprints, and displacement from a reference
//! placement.
use super::geometry::{footprint, Library};
use super::grid::Grid;
use super::{BinDensity, Code, Collector, Density, Displacement, Operations, Reference};
use crate::def::{Design, Placement, Position};

/// Utilization histogram buckets: ten half-open deciles from 0.0 to 1.0, then
/// one bucket for 1.0 and above.
pub const HISTOGRAM_BUCKETS: usize = 11;

/// Adds `term` to `sum`; on overflow, saturates and reports the `subject`.
fn accumulate(sum: &mut i128, term: i128, subject: &str, collector: &mut Collector) {
    match sum.checked_add(term) {
        Some(value) => *sum = value,
        None => {
            *sum = i128::MAX;
            collector.push(
                Code::Overflow,
                subject,
                "an accumulated area exceeds the 128-bit range",
            );
        }
    }
}

/// The footprint area of every placed component, binned and split by
/// movability. Geometry outside the envelope is clipped away and only counted
/// in the outside totals.
pub(crate) fn density(
    design: &Design,
    library: &Library<'_>,
    grid: &Grid,
    collector: &mut Collector,
    operations: &mut Operations,
) -> Density {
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
            let area = grid.width(ix) * grid.height(iy);
            bins.push(BinDensity {
                area,
                movable: 0,
                immutable: 0,
            });
        }
    }
    let (mut outside_movable, mut outside_immutable) = (0, 0);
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
        let area = (high.0 - low.0)
            .checked_mul(high.1 - low.1)
            .expect("a footprint fits the 128-bit range");
        let outside = area - inside(low.0, high.0, ex0, ex1) * inside(low.1, high.1, ey0, ey1);
        let outside_sum = if movable {
            &mut outside_movable
        } else {
            &mut outside_immutable
        };
        accumulate(outside_sum, outside, &component.name, collector);
        for iy in grid.rows_meeting(low.1, high.1) {
            let (y_low, y_high) = grid.y_bounds(iy);
            let dy = inside(low.1, high.1, y_low, y_high);
            for ix in grid.columns_meeting(low.0, high.0) {
                let (x_low, x_high) = grid.x_bounds(ix);
                let dx = inside(low.0, high.0, x_low, x_high);
                let bin = &mut bins[grid.index(ix, iy)];
                let occupied = dx * dy;
                if movable {
                    accumulate(&mut bin.movable, occupied, &component.name, collector);
                } else {
                    accumulate(&mut bin.immutable, occupied, &component.name, collector);
                }
                operations.footprint_bin_visits += 1;
            }
        }
    }
    let mut histogram = vec![0; HISTOGRAM_BUCKETS];
    for bin in &bins {
        let scaled = (bin.movable + bin.immutable) * 10;
        let bucket = if scaled >= bin.area * 10 {
            HISTOGRAM_BUCKETS - 1
        } else {
            (scaled / bin.area) as usize
        };
        histogram[bucket] += 1;
    }
    Density {
        bins,
        outside_movable,
        outside_immutable,
        histogram,
    }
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
        mean: (count > 0).then(|| l1_sum as f64 / count as f64),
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
