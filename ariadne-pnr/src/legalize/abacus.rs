//! Free site intervals and the Abacus assignment. The documentation of
//! [`super`] states the method and its sources.
use super::{overlap_witnesses, Cell, LegalizeError, Model, Rect, Site};
use crate::def::{Design, Orientation, Placement, Position};
use crate::geometry::Dbu;
use crate::lef::Technology;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

/// A maximal run of free sites in one row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SiteInterval {
    /// Index of the row in `Design::rows`.
    pub row: usize,
    /// The lower left corner of the first free site.
    pub x: Dbu,
    pub y: Dbu,
    /// How many sites follow each other from there.
    pub sites: i64,
    pub site_width: Dbu,
    pub site_height: Dbu,
    /// The orientation of the row.
    pub orientation: Orientation,
}

/// A legal placement and how it was reached.
#[derive(Debug, Clone, PartialEq)]
pub struct Legalized {
    /// The input with every movable component `PLACED` on a legal site.
    pub design: Design,
    pub stats: Stats,
}

/// Sizes, operation counts and displacement of one legalization.
#[derive(Debug, Clone, PartialEq)]
pub struct Stats {
    /// Movable components placed.
    pub cells: usize,
    /// `FIXED` and `COVER` components kept in place.
    pub obstacles: usize,
    /// Free site intervals of the rows.
    pub intervals: usize,
    /// Rows a cell looked into, summed over the cells.
    pub row_trials: u64,
    /// Intervals a cell looked at, summed over the cells.
    pub interval_trials: u64,
    /// Cluster merges over all interval trials.
    pub merges: u64,
    /// `sum((x - x_target)^2 + (y - y_target)^2)` in squared DEF DBU.
    pub squared_displacement: f64,
    /// `sum(|x - x_target| + |y - y_target|)` in DEF DBU.
    pub l1_displacement: f64,
}

/// The free site intervals of the design's rows, in increasing `(y, x)`:
/// the sites inside the die that no `FIXED` or `COVER` footprint meets.
pub fn site_intervals(
    design: &Design,
    technology: &Technology,
) -> Result<Vec<SiteInterval>, LegalizeError> {
    let model = Model::build(design, technology)?;
    let mut obstacles = Vec::new();
    for (index, component) in design.components.iter().enumerate() {
        if let Placement::Fixed(position) | Placement::Cover(position) = component.placement {
            obstacles.push(model.footprint(index, position)?);
        }
    }
    Ok(free_intervals(&model, &obstacles))
}

/// Places every movable component of `design` on a legal site near its
/// target and returns the result as a new design.
///
/// `targets` maps a movable component to the wanted lower left corner of
/// its footprint, in DEF database units. A `PLACED` component without a
/// target keeps its location as the target. An unplaced one needs a target.
pub fn legalize(
    design: &Design,
    technology: &Technology,
    targets: &HashMap<String, (f64, f64)>,
) -> Result<Legalized, LegalizeError> {
    let model = Model::build(design, technology)?;
    let name = |index: usize| design.components[index].name.clone();

    // The orientations of the rows of each site.
    let mut row_orientations = vec![Vec::new(); model.sites.len()];
    for row in &model.rows {
        if !row_orientations[row.site].contains(&row.orientation) {
            row_orientations[row.site].push(row.orientation);
        }
    }
    let mut obstacles = Vec::new();
    let mut obstacle_owners = Vec::new();
    let mut movables = Vec::new();
    let mut matched = 0;
    for (index, component) in design.components.iter().enumerate() {
        let location = match component.placement {
            Placement::Fixed(position) | Placement::Cover(position) => {
                obstacles.push(model.footprint(index, position)?);
                obstacle_owners.push(index);
                continue;
            }
            Placement::Placed(position) => Some(position.location),
            Placement::Unplaced => None,
        };
        let (x, y) = match (targets.get(&component.name), location) {
            (Some(&target), _) => {
                matched += 1;
                let (x, y) = target;
                let limit = Dbu::MAX as f64;
                if !(x.abs() <= limit && y.abs() <= limit) {
                    return Err(LegalizeError::InvalidTarget {
                        component: name(index),
                    });
                }
                (Coordinate::target(x), Coordinate::target(y))
            }
            (None, Some((x, y))) => (Coordinate::integer(x.into()), Coordinate::integer(y.into())),
            (None, None) => {
                return Err(LegalizeError::MissingTarget {
                    component: name(index),
                })
            }
        };
        let (site, sites) = model.movable(index)?;
        let named = || (name(index), component.model.clone());
        let orientations = &row_orientations[site];
        if orientations.is_empty() {
            let (component, model) = named();
            return Err(LegalizeError::IncompatibleSite { component, model });
        }
        let cell = &model.cells[index];
        if !orientations
            .iter()
            .any(|&row| orientation_in(row, cell, &model.sites[site]).is_some())
        {
            let (component, model) = named();
            return Err(LegalizeError::IncompatibleOrientation { component, model });
        }
        movables.push(Movable {
            component: index,
            x,
            y,
            site,
            sites,
        });
    }
    if matched != targets.len() {
        let movable: HashSet<&str> = movables
            .iter()
            .map(|cell| design.components[cell.component].name.as_str())
            .collect();
        let stray = targets
            .keys()
            .filter(|target| !movable.contains(target.as_str()))
            .min()
            .expect("an unmatched target");
        return Err(LegalizeError::UnknownTarget {
            component: stray.clone(),
        });
    }

    if let Some(&(first, second)) = overlap_witnesses(&obstacles, &mut 0).first() {
        return Err(LegalizeError::OverlappingObstacles {
            first: name(obstacle_owners[first]),
            second: name(obstacle_owners[second]),
        });
    }
    let intervals = free_intervals(&model, &obstacles);
    let mut required = vec![0_i64; model.sites.len()];
    for cell in &movables {
        required[cell.site] = required[cell.site].saturating_add(cell.sites);
    }
    let mut available = vec![0_i64; model.sites.len()];
    for interval in &intervals {
        let site = model.rows[interval.row].site;
        available[site] = available[site].saturating_add(interval.sites);
    }
    if let Some(site) = (0..model.sites.len()).find(|&site| required[site] > available[site]) {
        return Err(LegalizeError::InsufficientCapacity {
            site: model.site_names[site].to_owned(),
            required: required[site],
            available: available[site],
        });
    }

    let key = |cell: &Movable| design.components[cell.component].name.as_str();
    movables.sort_by(|a, b| {
        a.x.cmp(b.x)
            .then(a.y.cmp(b.y))
            .then_with(|| key(a).cmp(key(b)))
    });

    // Intervals come in increasing (y, x). A band is the intervals of one y.
    let mut segments: Vec<Segment> = intervals.iter().map(Segment::new).collect();
    let mut bands: Vec<Range<usize>> = Vec::new();
    for (index, interval) in intervals.iter().enumerate() {
        match bands.last_mut() {
            Some(band) if intervals[band.start].y == interval.y => band.end = index + 1,
            _ => bands.push(index..index + 1),
        }
    }
    let band_y = |band: usize| intervals[bands[band].start].y;

    let mut stats = Stats {
        cells: movables.len(),
        obstacles: obstacles.len(),
        intervals: intervals.len(),
        row_trials: 0,
        interval_trials: 0,
        merges: 0,
        squared_displacement: 0.0,
        l1_displacement: 0.0,
    };
    for (index, cell) in movables.iter().enumerate() {
        let info = &model.cells[cell.component];
        let mut best: Option<(f64, usize, Appended)> = None;
        let above = bands.partition_point(|band| cell.y.offset(intervals[band.start].y) > 0.0);
        outward(
            0..bands.len(),
            above,
            |band| cell.y.offset(band_y(band)).abs(),
            |band, dy| {
                let vertical = dy * dy;
                if best.as_ref().is_some_and(|(cost, ..)| vertical >= *cost) {
                    return false;
                }
                stats.row_trials += 1;
                let band = bands[band].clone();
                let right = band.start
                    + intervals[band.clone()]
                        .partition_point(|interval| cell.x.offset(interval.x) >= 0.0);
                // How far the cell must move in x to lie inside the interval:
                // right to its start, or left to the last place it fits.
                let reach = |segment: usize| {
                    let interval = &intervals[segment];
                    let end = interval.x + interval.sites * interval.site_width;
                    let from_start = cell.x.offset(interval.x);
                    if from_start < 0.0 {
                        -from_start
                    } else {
                        cell.x.shifted(i128::from(info.size.0)).offset(end).max(0.0)
                    }
                };
                outward(band, right, reach, |segment, dx| {
                    if best
                        .as_ref()
                        .is_some_and(|(cost, ..)| vertical + dx * dx >= *cost)
                    {
                        return false;
                    }
                    stats.interval_trials += 1;
                    let interval = &intervals[segment];
                    let row = &model.rows[interval.row];
                    let state = &segments[segment];
                    if row.site != cell.site
                        || cell.sites > interval.sites - state.used
                        || orientation_in(interval.orientation, info, &model.sites[row.site])
                            .is_none()
                    {
                        return true;
                    }
                    let target = cell.x.shifted(-i128::from(interval.x));
                    let appended = state.append(target, cell.sites, &mut stats.merges);
                    let cost = vertical + appended.increase;
                    if best.as_ref().is_none_or(|(least, ..)| cost < *least) {
                        best = Some((cost, segment, appended));
                    }
                    true
                });
                true
            },
        );
        let Some((_, segment, appended)) = best else {
            return Err(LegalizeError::Unassigned {
                component: name(cell.component),
            });
        };
        let state = &mut segments[segment];
        state.clusters.truncate(appended.keep);
        state.clusters.push(appended.cluster);
        state.cells.push(index);
        state.used += cell.sites;
    }

    let mut legal = design.clone();
    for (segment, interval) in segments.iter().zip(&intervals) {
        let site = &model.sites[model.rows[interval.row].site];
        let ends = segment
            .clusters
            .iter()
            .skip(1)
            .map(|cluster| cluster.first)
            .chain([segment.cells.len()]);
        for ((cluster, mut start), end) in segment.clusters.iter().zip(segment.starts()).zip(ends) {
            for &index in &segment.cells[cluster.first..end] {
                let cell = &movables[index];
                let location = (interval.x + start * interval.site_width, interval.y);
                start += cell.sites;
                let info = &model.cells[cell.component];
                let orientation = orientation_in(interval.orientation, info, site)
                    .expect("the trial checked the orientation");
                let (dx, dy) = (cell.x.offset(location.0), cell.y.offset(location.1));
                stats.squared_displacement += dx * dx + dy * dy;
                stats.l1_displacement += dx.abs() + dy.abs();
                legal.components[cell.component].placement = Placement::Placed(Position {
                    location,
                    orientation,
                });
            }
        }
    }
    Ok(Legalized {
        design: legal,
        stats,
    })
}

/// A movable component, its target and its width in sites.
struct Movable {
    component: usize,
    x: Coordinate,
    y: Coordinate,
    site: usize,
    sites: i64,
}

/// Whole DBUs and a residual of at most half a DBU. Keeping the parts
/// separate preserves site-scale differences at large DEF coordinates.
#[derive(Clone, Copy)]
struct Coordinate {
    whole: i128,
    fraction: f64,
}

impl Coordinate {
    fn integer(whole: i128) -> Self {
        Self {
            whole,
            fraction: 0.0,
        }
    }

    fn target(value: f64) -> Self {
        let nearest = value.round();
        Self {
            whole: nearest as i128,
            fraction: value - nearest,
        }
    }

    fn shifted(self, dbu: i128) -> Self {
        Self {
            whole: self.whole + dbu,
            ..self
        }
    }

    fn offset(self, origin: Dbu) -> f64 {
        (self.whole - i128::from(origin)) as f64 + self.fraction
    }

    fn difference(self, other: Self) -> f64 {
        (self.whole - other.whole) as f64 + (self.fraction - other.fraction)
    }

    fn cmp(self, other: Self) -> std::cmp::Ordering {
        self.whole
            .cmp(&other.whole)
            .then_with(|| self.fraction.total_cmp(&other.fraction))
    }

    fn plus(self, other: Self) -> Self {
        Self::target(self.fraction + other.fraction).shifted(self.whole + other.whole)
    }

    /// Round self / divisor to the nearest integer, choosing the higher
    /// integer at a tie. Compare the remainder directly with half a stride.
    fn nearest(self, divisor: i128) -> i128 {
        let lower = self.whole.div_euclid(divisor);
        let twice_remainder = 2 * self.whole.rem_euclid(divisor);
        lower + i128::from((twice_remainder - divisor) as f64 >= -2.0 * self.fraction)
    }
}

/// The orientation a cell takes in a row of orientation `row`: the row's
/// own, or its mirror image about the y axis where the site is symmetric.
fn orientation_in(row: Orientation, cell: &Cell, site: &Site) -> Option<Orientation> {
    let mirrored = match row {
        Orientation::N => Orientation::FN,
        Orientation::FN => Orientation::N,
        Orientation::S => Orientation::FS,
        Orientation::FS => Orientation::S,
        quarter_turn => quarter_turn,
    };
    if cell.allows(row) {
        Some(row)
    } else {
        (site.symmetric_y && cell.allows(mirrored)).then_some(mirrored)
    }
}

/// Visits the indices of `range` from `middle` outward in nondecreasing
/// `distance`, the lower index first at equal distance, until `visit`
/// returns false. `distance` must not decrease away from `middle` on either
/// side.
fn outward(
    range: Range<usize>,
    middle: usize,
    distance: impl Fn(usize) -> f64,
    mut visit: impl FnMut(usize, f64) -> bool,
) {
    let (mut low, mut high) = (middle, middle);
    loop {
        let below = (low > range.start).then(|| distance(low - 1));
        let above = (high < range.end).then(|| distance(high));
        let (index, distance) = match (below, above) {
            (None, None) => return,
            (Some(below), Some(above)) if below <= above => (low - 1, below),
            (Some(below), None) => (low - 1, below),
            (_, Some(above)) => (high, above),
        };
        if index < middle {
            low -= 1;
        } else {
            high += 1;
        }
        if !visit(index, distance) {
            return;
        }
    }
}

/// Cells that abut, with targets measured from the start of their interval.
#[derive(Clone)]
struct Cluster {
    /// The number of cells: the weight of the cluster.
    e: i128,
    /// Sum of the target DBUs relative to the interval, with each cell's
    /// offset inside the cluster subtracted. Its mean is the optimal start.
    sum: Coordinate,
    /// The cost at the optimal start, in squared DBUs.
    v: f64,
    /// The width in sites.
    w: i64,
    /// Index of the first cell in `Segment::cells`.
    first: usize,
}

impl Cluster {
    fn mean(&self) -> Coordinate {
        let whole = self.sum.nearest(self.e);
        let remainder = self.sum.whole - whole * self.e;
        Coordinate {
            whole,
            fraction: (remainder as f64 + self.sum.fraction) / self.e as f64,
        }
    }
}

/// The outcome of appending a cell to an interval.
struct Appended {
    /// How many clusters stay as they are.
    keep: usize,
    /// The cluster that replaces the rest and holds the new cell.
    cluster: Cluster,
    /// The increase of the interval's cost, in squared DBUs.
    increase: f64,
}

/// The cells assigned to one interval.
struct Segment {
    site_width: Dbu,
    sites: i64,
    used: i64,
    clusters: Vec<Cluster>,
    /// Indices into the sorted movable cells, in placement order.
    cells: Vec<usize>,
}

impl Segment {
    fn new(interval: &SiteInterval) -> Self {
        Self {
            site_width: interval.site_width,
            sites: interval.sites,
            used: 0,
            clusters: Vec::new(),
            cells: Vec::new(),
        }
    }

    /// Where the cluster starts: its optimum, kept inside the interval.
    fn start(&self, cluster: &Cluster) -> Coordinate {
        let mean = cluster.mean();
        let last = (self.sites - cluster.w) * self.site_width;
        if mean.offset(0) < 0.0 {
            Coordinate::integer(0)
        } else if mean.offset(last) > 0.0 {
            Coordinate::integer(last.into())
        } else {
            mean
        }
    }

    fn cost(&self, cluster: &Cluster) -> f64 {
        let offset = self.start(cluster).difference(cluster.mean());
        cluster.v + cluster.e as f64 * offset * offset
    }

    /// Appends a cell of `width` sites wanted at `target`, merging backwards
    /// while the last cluster overlaps the one before it. The caller checks
    /// that the cell fits. Nothing is stored.
    fn append(&self, target: Coordinate, width: i64, merges: &mut u64) -> Appended {
        let mut cluster = Cluster {
            e: 1,
            sum: target,
            v: 0.0,
            w: width,
            first: self.cells.len(),
        };
        let mut keep = self.clusters.len();
        let mut replaced = 0.0;
        while let Some(before) = keep.checked_sub(1).map(|last| &self.clusters[last]) {
            let width_dbu = i128::from(before.w * self.site_width);
            let before_end = self.start(before).shifted(width_dbu);
            if before_end.difference(self.start(&cluster)) <= 0.0 {
                break;
            }
            replaced += self.cost(before);
            // Where `before` starts when `cluster` sits at its optimum.
            let shifted = cluster.sum.shifted(-width_dbu * cluster.e);
            let e = before.e + cluster.e;
            let apart = before.mean().difference(cluster.mean().shifted(-width_dbu));
            cluster = Cluster {
                e,
                sum: before.sum.plus(shifted),
                v: before.v
                    + cluster.v
                    + before.e as f64 * cluster.e as f64 / e as f64 * apart * apart,
                w: before.w + cluster.w,
                first: before.first,
            };
            keep -= 1;
            *merges += 1;
        }
        Appended {
            keep,
            increase: self.cost(&cluster) - replaced,
            cluster,
        }
    }

    /// The first site of each cluster: its start rounded to the nearest
    /// site, then kept in order and inside the interval in whole sites.
    fn starts(&self) -> Vec<i64> {
        let mut starts = Vec::with_capacity(self.clusters.len());
        let mut free = 0;
        let mut remaining = self.used;
        for cluster in &self.clusters {
            // Rounding the mean onto a site divides the sum only once.
            // Reserve space for this and all later clusters before adding widths.
            let site = cluster.sum.nearest(cluster.e * i128::from(self.site_width));
            let start = site.clamp(i128::from(free), i128::from(self.sites - remaining)) as i64;
            starts.push(start);
            free = start + cluster.w;
            remaining -= cluster.w;
        }
        starts
    }
}

/// The runs of sites of each row that lie inside the die and meet no
/// obstacle, in increasing `(y, x)`.
fn free_intervals(model: &Model<'_>, obstacles: &[Rect]) -> Vec<SiteInterval> {
    let rects: Vec<Rect> = (0..model.rows.len())
        .map(|row| model.row_rect(row))
        .collect();
    let mut order: Vec<usize> = (0..rects.len()).collect();
    order.sort_unstable_by_key(|&row| (rects[row].y0, rects[row].x0));
    let tallest = model.sites.iter().map(|site| site.height).max();
    let tallest = i128::from(tallest.unwrap_or(0));

    // How many sites of the row end at or before `x`, or start before it.
    let sites_until = |row: usize, x: Dbu, round_up: bool| {
        let width = i128::from(model.sites[model.rows[row].site].width);
        let offset = i128::from(x) - i128::from(rects[row].x0);
        let sites = if round_up {
            -(-offset).div_euclid(width)
        } else {
            offset.div_euclid(width)
        };
        // Clamped to the row, whose count fits.
        sites.clamp(0, i128::from(model.rows[row].count)) as i64
    };
    // The blocked site ranges of each row: outside the die, then obstacles.
    let mut blocked: Vec<Vec<(i64, i64)>> = rects
        .iter()
        .enumerate()
        .map(|(row, rect)| {
            let count = model.rows[row].count;
            if rect.y0 < model.die.y0 || rect.y1 > model.die.y1 {
                return vec![(0, count)];
            }
            vec![
                (0, sites_until(row, model.die.x0, true)),
                (sites_until(row, model.die.x1, false), count),
            ]
        })
        .collect();
    for obstacle in obstacles.iter().filter(|obstacle| !obstacle.is_empty()) {
        // A row that starts the tallest site height or more below the
        // obstacle ends at or below it.
        let lowest = i128::from(obstacle.y0) - tallest;
        let first = order.partition_point(|&row| i128::from(rects[row].y0) <= lowest);
        for &row in &order[first..] {
            if rects[row].y0 >= obstacle.y1 {
                break;
            }
            if rects[row].y1 > obstacle.y0 {
                blocked[row].push((
                    sites_until(row, obstacle.x0, false),
                    sites_until(row, obstacle.x1, true),
                ));
            }
        }
    }

    let mut intervals = Vec::new();
    for row in order {
        let sites = &model.rows[row];
        let site = &model.sites[sites.site];
        // A range that clamping left empty blocks nothing and must not
        // split a run. The end of the row closes the last run.
        blocked[row].retain(|&(from, until)| from < until);
        blocked[row].sort_unstable();
        blocked[row].push((sites.count, sites.count));
        let mut free = 0;
        for &(from, until) in &blocked[row] {
            if from > free {
                intervals.push(SiteInterval {
                    row,
                    x: sites.x + free * site.width,
                    y: sites.y,
                    sites: from - free,
                    site_width: site.width,
                    site_height: site.height,
                    orientation: sites.orientation,
                });
            }
            free = free.max(until);
        }
    }
    intervals
}
