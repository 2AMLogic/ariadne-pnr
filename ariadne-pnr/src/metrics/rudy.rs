//! Directional RUDY and the track-length supply.
//!
//! RUDY, the rectangular uniform wire density, follows P. Spindler and
//! F. M. Johannes, "Fast and accurate wire density estimation for global
//! routing" (2007): a net whose bounding box is `W` by `H` is estimated to
//! need `W` of horizontal and `H` of vertical wire, spread uniformly over
//! its box, so the box carries a horizontal density of `W / (W H) = 1 / H`
//! and a vertical density of `1 / W`. Each bin receives the density times the
//! area of the box that lies in the bin.
//!
//! The supply is the length of track available in a bin: DEF 5.8 `TRACKS`
//! defines one arithmetic progression of track coordinates per statement and
//! layer, which this module counts in closed form, without enumerating tracks.
//! A track supplies the direction its LEF layer declares, so a `TRACKS Y`
//! grid belongs on a `HORIZONTAL` layer and a `TRACKS X` grid on a `VERTICAL`
//! one; every track is taken to span the whole envelope. On one layer and
//! axis, a coordinate that several grids define counts once: the distinct
//! grids are combined by inclusion and exclusion of their intersections,
//! each itself an arithmetic progression. An unknown layer, a non-routing
//! layer, a diagonal direction, an axis that contradicts the layer's
//! direction or a nonpositive step supplies nothing and is reported.
use super::grid::Grid;
use super::{
    Collector, Deduplication, Direction, Hotspot, Operations, Rudy, UnsupportedTracks, Wirelength,
};
use crate::def::{Axis, Design, Tracks};
use crate::lef::{Direction as LayerDirection, LayerKind, Technology};
use std::collections::BTreeMap;

/// The most grids on one layer and axis whose overlaps are removed exactly.
const MAX_EXACT_GRIDS: usize = 12;

/// Demand and supply per bin, and the ranked hotspots.
pub(crate) struct RudyInput<'a> {
    pub design: &'a Design,
    pub technology: &'a Technology,
    pub grid: &'a Grid,
    pub wirelength: &'a Wirelength,
    pub top_hotspots: usize,
}

/// An arithmetic progression of track coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Progression {
    start: i128,
    step: i128,
    count: i128,
}

impl Progression {
    /// The number of coordinates in the closed range `[low, high]`.
    fn count_in(self, low: i128, high: i128) -> i128 {
        if low > high {
            return 0;
        }
        let last = floor_div(high - self.start, self.step).min(self.count - 1);
        let first = ceil_div(low - self.start, self.step).max(0);
        (last - first + 1).max(0)
    }

    /// The coordinates this progression shares with `other`, itself a
    /// progression whose step is the least common multiple of both steps.
    /// `None` when they share none, or when the result overflows.
    fn intersect(self, other: Self) -> Option<Self> {
        let g = gcd(self.step, other.step);
        let difference = other.start - self.start;
        if difference % g != 0 {
            return None;
        }
        // Solve `i * (self.step / g) = difference / g (mod other.step / g)`
        // for the smallest `i`, which names the first common coordinate.
        let (self_ratio, other_ratio) = (self.step / g, other.step / g);
        let (_, inverse, _) = extended_gcd(self_ratio, other_ratio);
        let i = ((difference / g).rem_euclid(other_ratio) * inverse.rem_euclid(other_ratio))
            .rem_euclid(other_ratio);
        let first = self.start.checked_add(i.checked_mul(self.step)?)?;
        let j = (first - other.start) / other.step;
        let step = self.step.checked_mul(other_ratio)?;
        // Common coordinates are `first + t * step`; the index ranges of both
        // progressions bound `t` from below and from above.
        let lowest = ceil_div(-i, other_ratio).max(ceil_div(-j, self_ratio));
        let highest = floor_div(self.count - 1 - i, other_ratio)
            .min(floor_div(other.count - 1 - j, self_ratio));
        if lowest > highest {
            return None;
        }
        Some(Self {
            start: first.checked_add(lowest.checked_mul(step)?)?,
            step,
            count: highest - lowest + 1,
        })
    }
}

/// The number of distinct coordinates of the union within `[low, high]`.
fn union_count(progressions: &[Progression], low: i128, high: i128) -> i128 {
    let mut total = 0;
    for mask in 1..(1_usize << progressions.len()) {
        let mut common: Option<Progression> = None;
        for (index, progression) in progressions.iter().enumerate() {
            if mask & (1 << index) == 0 {
                continue;
            }
            common = match common {
                None => Some(*progression),
                Some(acc) => acc.intersect(*progression),
            };
            if common.is_none() {
                break;
            }
        }
        if let Some(common) = common {
            let count = common.count_in(low, high);
            total += if mask.count_ones() % 2 == 1 {
                count
            } else {
                -count
            };
        }
    }
    total
}

fn gcd(mut a: i128, mut b: i128) -> i128 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

/// `g`, `x` and `y` with `a x + b y = g = gcd(a, b)`, for `b > 0`.
fn extended_gcd(a: i128, b: i128) -> (i128, i128, i128) {
    let (mut old_r, mut r) = (a, b);
    let (mut old_s, mut s) = (1, 0);
    let (mut old_t, mut t) = (0, 1);
    while r != 0 {
        let q = old_r / r;
        (old_r, r) = (r, old_r - q * r);
        (old_s, s) = (s, old_s - q * s);
        (old_t, t) = (t, old_t - q * t);
    }
    (old_r, old_s, old_t)
}

fn floor_div(a: i128, b: i128) -> i128 {
    a.div_euclid(b)
}

fn ceil_div(a: i128, b: i128) -> i128 {
    -((-a).div_euclid(b))
}

/// RUDY demand, track supply and hotspots for every bin of `grid`.
pub(crate) fn rudy(
    input: &RudyInput<'_>,
    collector: &mut Collector,
    operations: &mut Operations,
) -> Rudy {
    let grid = input.grid;
    let bins = grid.len();
    let mut horizontal = vec![0.0_f64; bins];
    let mut vertical = vec![0.0_f64; bins];
    let (mut horizontal_demand_total, mut vertical_demand_total) = (0.0_f64, 0.0_f64);
    for net in &input.wirelength.nets {
        let Some([x0, y0, x1, y1]) = net.bbox else {
            continue;
        };
        // The box in half DBU keeps every edge exact.
        let (x0, y0, x1, y1) = (x0.0, y0.0, x1.0, y1.0);
        let (width, height) = (x1 - x0, y1 - y0);
        if width == 0 && height == 0 {
            continue; // A point box needs no wire.
        }
        if height == 0 || width == 0 {
            // A degenerate box is a segment: its length in its own direction,
            // owned by the one row or column that contains it.
            let horizontal_segment = height == 0;
            let (fixed, from, to) = if horizontal_segment {
                (y0, x0, x1)
            } else {
                (x0, y0, y1)
            };
            let owner = if horizontal_segment {
                grid.row_owning_in_half_dbu(fixed)
            } else {
                grid.column_owning_in_half_dbu(fixed)
            };
            let Some(owner) = owner else {
                continue; // The segment lies outside the envelope.
            };
            let range = if horizontal_segment {
                grid.columns_meeting_in_half_dbu(from, to)
            } else {
                grid.rows_meeting_in_half_dbu(from, to)
            };
            for index in range {
                let (low, high) = if horizontal_segment {
                    grid.x_bounds(index)
                } else {
                    grid.y_bounds(index)
                };
                let length = to.min(2 * high) - from.max(2 * low);
                let bin = if horizontal_segment {
                    grid.index(index, owner)
                } else {
                    grid.index(owner, index)
                };
                let demand = length as f64 / 2.0;
                if horizontal_segment {
                    horizontal[bin] += demand;
                } else {
                    vertical[bin] += demand;
                }
                operations.net_box_bin_visits += 1;
            }
            continue;
        }
        // A box of half-DBU width `w` and height `h` has area `w h / 4` and
        // densities `2 / h` horizontally and `2 / w` vertically, so a piece of
        // half-DBU area `a` takes `a / (2 h)` and `a / (2 w)` of wire.
        for iy in grid.rows_meeting_in_half_dbu(y0, y1) {
            let (y_low, y_high) = grid.y_bounds(iy);
            let dy = y1.min(2 * y_high) - y0.max(2 * y_low);
            for ix in grid.columns_meeting_in_half_dbu(x0, x1) {
                let (x_low, x_high) = grid.x_bounds(ix);
                let dx = x1.min(2 * x_high) - x0.max(2 * x_low);
                let area = dx * dy;
                let bin = grid.index(ix, iy);
                horizontal[bin] += area as f64 / (2.0 * height as f64);
                vertical[bin] += area as f64 / (2.0 * width as f64);
                operations.net_box_bin_visits += 1;
            }
        }
    }
    for bin in 0..bins {
        horizontal_demand_total += horizontal[bin];
        vertical_demand_total += vertical[bin];
    }
    let supply = supply(input, grid, collector);
    let mut horizontal_supply = vec![0_i128; bins];
    let mut vertical_supply = vec![0_i128; bins];
    let (mut horizontal_supply_total, mut vertical_supply_total) = (0_i128, 0_i128);
    for iy in 0..grid.rows() {
        for ix in 0..grid.columns() {
            let bin = grid.index(ix, iy);
            horizontal_supply[bin] = supply.rows[iy] * grid.width(ix);
            vertical_supply[bin] = supply.columns[ix] * grid.height(iy);
            horizontal_supply_total += horizontal_supply[bin];
            vertical_supply_total += vertical_supply[bin];
        }
    }
    let mut candidates = Vec::new();
    for iy in 0..grid.rows() {
        for ix in 0..grid.columns() {
            let bin = grid.index(ix, iy);
            for (direction, demand, track) in [
                (
                    Direction::Horizontal,
                    horizontal[bin],
                    horizontal_supply[bin],
                ),
                (Direction::Vertical, vertical[bin], vertical_supply[bin]),
            ] {
                if demand > 0.0 {
                    candidates.push(Hotspot {
                        x: ix,
                        y: iy,
                        direction,
                        demand,
                        supply: track,
                        ratio: (track > 0).then(|| demand / track as f64),
                    });
                }
            }
        }
    }
    let rank = |hotspot: &Hotspot| hotspot.ratio.unwrap_or(f64::INFINITY);
    candidates.sort_by(|a, b| {
        rank(b)
            .partial_cmp(&rank(a))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.x.cmp(&b.x))
            .then(a.y.cmp(&b.y))
            .then(a.direction.cmp(&b.direction))
    });
    let hotspot_total = candidates.len();
    candidates.truncate(input.top_hotspots);
    Rudy {
        horizontal_demand: horizontal,
        vertical_demand: vertical,
        horizontal_demand_total,
        vertical_demand_total,
        horizontal_supply,
        vertical_supply,
        horizontal_supply_total,
        vertical_supply_total,
        track_statements: design_tracks(input.design),
        layer_entries: supply.layer_entries,
        unsupported: supply.unsupported,
        unsupported_omitted: supply.unsupported_omitted,
        deduplication: if supply.exact {
            Deduplication::Exact
        } else {
            Deduplication::Partial
        },
        hotspot_total,
        hotspots: candidates,
    }
}

fn design_tracks(design: &Design) -> usize {
    design.tracks.len()
}

struct Supply {
    /// Distinct horizontal tracks per row and vertical tracks per column.
    rows: Vec<i128>,
    columns: Vec<i128>,
    layer_entries: usize,
    unsupported: Vec<UnsupportedTracks>,
    unsupported_omitted: usize,
    exact: bool,
}

/// The track-length supply implied by the `TRACKS` statements.
fn supply(input: &RudyInput<'_>, grid: &Grid, _collector: &mut Collector) -> Supply {
    // Per layer and axis, with `true` for the Y axis, the progressions.
    let mut groups: BTreeMap<(usize, bool), Vec<Progression>> = BTreeMap::new();
    let mut unsupported = Vec::new();
    let mut unsupported_omitted = 0;
    let mut layer_entries = 0;
    for (statement, tracks) in input.design.tracks.iter().enumerate() {
        for layer in &tracks.layers {
            layer_entries += 1;
            match track_group(input.technology, tracks, layer) {
                Ok((key, progression)) => groups.entry(key).or_default().push(progression),
                Err(reason) => {
                    if unsupported.len() < MAX_UNSUPPORTED {
                        unsupported.push(UnsupportedTracks {
                            statement,
                            layer: layer.clone(),
                            reason,
                        });
                    } else {
                        unsupported_omitted += 1;
                    }
                }
            }
        }
    }
    let mut exact = true;
    let mut rows = vec![0_i128; grid.rows()];
    let mut columns = vec![0_i128; grid.columns()];
    for ((_, along_y), progressions) in &groups {
        let mut distinct: Vec<Progression> = progressions.clone();
        distinct.sort_unstable();
        distinct.dedup();
        let mut count = |low: i128, high: i128| {
            if distinct.len() <= MAX_EXACT_GRIDS {
                union_count(&distinct, low, high)
            } else {
                exact = false;
                distinct.iter().map(|p| p.count_in(low, high)).sum()
            }
        };
        // A row or column owns `[low, high)`, except the last, which keeps
        // the envelope's upper boundary; coordinates are whole DBU.
        if *along_y {
            for iy in 0..grid.rows() {
                let (low, high) = grid.y_bounds(iy);
                rows[iy] += count(low, high - i128::from(iy + 1 < grid.rows()));
            }
        } else {
            for ix in 0..grid.columns() {
                let (low, high) = grid.x_bounds(ix);
                columns[ix] += count(low, high - i128::from(ix + 1 < grid.columns()));
            }
        }
    }
    Supply {
        rows,
        columns,
        layer_entries,
        unsupported,
        unsupported_omitted,
        exact,
    }
}

/// The most unsupported track layer entries kept in a report.
const MAX_UNSUPPORTED: usize = 100;

/// The layer-and-axis group of one `TRACKS` layer entry, with its progression.
fn track_group(
    technology: &Technology,
    tracks: &Tracks,
    layer: &str,
) -> Result<((usize, bool), Progression), &'static str> {
    let Some((index, declared)) = technology
        .layers
        .iter()
        .enumerate()
        .find(|(_, candidate)| candidate.name == *layer)
    else {
        return Err("the LEF library declares no layer of this name");
    };
    let LayerKind::Routing(routing) = &declared.kind else {
        return Err("the layer is not a routing layer");
    };
    let expected = match routing.direction {
        LayerDirection::Horizontal => Axis::Y,
        LayerDirection::Vertical => Axis::X,
        LayerDirection::Diag45 | LayerDirection::Diag135 => {
            return Err("diagonal layer directions are not supported")
        }
    };
    if tracks.axis != expected {
        return Err("the TRACKS axis contradicts the layer direction");
    }
    if tracks.step <= 0 {
        return Err("the track step is not positive");
    }
    Ok((
        (index, tracks.axis == Axis::Y),
        Progression {
            start: i128::from(tracks.start),
            step: i128::from(tracks.step),
            count: i128::from(tracks.count),
        },
    ))
}
