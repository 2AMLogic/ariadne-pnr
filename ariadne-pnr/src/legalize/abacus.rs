//! Free site intervals and the Abacus assignment. The documentation of
//! [`super`] states the method and its sources.
use super::regions::{carve, check_capacity, Confinement, Demand};
use super::{check_with, overlap_witnesses, Cell, LegalizeError, Model, Rect, Site};
use crate::def::{Design, Orientation, Placement, Position};
use crate::geometry::Dbu;
use crate::lef::Technology;
use dashu_base::Abs;
use dashu_ratio::RBig;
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
/// the sites inside the die that no `FIXED` or `COVER` footprint and no
/// keep-out meets.
pub fn site_intervals(
    design: &Design,
    technology: &Technology,
) -> Result<Vec<SiteInterval>, LegalizeError> {
    intervals(design, technology, false)
}

/// The empty site intervals of a placed design, in increasing `(y, x)`:
/// the free sites of [`site_intervals`] that no `PLACED` footprint meets
/// either.
pub fn empty_site_intervals(
    design: &Design,
    technology: &Technology,
) -> Result<Vec<SiteInterval>, LegalizeError> {
    intervals(design, technology, true)
}

fn intervals(
    design: &Design,
    technology: &Technology,
    placed_too: bool,
) -> Result<Vec<SiteInterval>, LegalizeError> {
    let model = Model::build(design, technology)?;
    let (obstacles, _) = model.placed_footprints(placed_too)?;
    Ok(free_intervals(&model, model.takes_sites(&obstacles)))
}

/// Places every movable component of `design` on a legal site near its
/// target and returns the result as a new design.
///
/// `targets` maps a movable component to the wanted lower left corner of
/// its footprint, in DEF database units. Each coordinate is a finite number
/// from `-2^63` up to but not including `2^63`. A `PLACED` component without
/// a target keeps its location as the target. An unplaced one needs a target.
pub fn legalize(
    design: &Design,
    technology: &Technology,
    targets: &HashMap<String, (f64, f64)>,
) -> Result<Legalized, LegalizeError> {
    legalize_with(design, technology, targets, &design.region_membership()?)
}

/// [`legalize`] with the region membership already resolved.
pub(crate) fn legalize_with(
    design: &Design,
    technology: &Technology,
    targets: &HashMap<String, (f64, f64)>,
    membership: &crate::def::RegionMembership,
) -> Result<Legalized, LegalizeError> {
    let model = Model::build(design, technology)?;
    let name = |index: usize| design.components[index].name.clone();
    let confinement = Confinement::with(design, membership);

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
                // DBUs span -2^63 up to but not including 2^63. The upper
                // end is the negated lower one, because `Dbu::MAX as f64`
                // rounds up to 2^63 itself. NaN lies in no range.
                let least = Dbu::MIN as f64;
                let range = least..-least;
                if !(range.contains(&x) && range.contains(&y)) {
                    return Err(LegalizeError::InvalidTarget {
                        component: name(index),
                    });
                }
                (
                    RBig::try_from(x).expect("validated finite target"),
                    RBig::try_from(y).expect("validated finite target"),
                )
            }
            (None, Some((x, y))) => (RBig::from(x), RBig::from(y)),
            (None, None) => {
                return Err(LegalizeError::MissingTarget {
                    component: name(index),
                })
            }
        };
        let (site, sites) = model.movable(index)?;
        if confinement.confined[index].is_none() {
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
    // The free sites, split where the regions' ownership changes.
    let owned = carve(
        &free_intervals(&model, model.takes_sites(&obstacles)),
        design,
    );
    check_capacity(
        design,
        &model,
        &confinement,
        &movables
            .iter()
            .map(|cell| Demand {
                component: cell.component,
                site: cell.site,
                sites: cell.sites,
            })
            .collect::<Vec<_>>(),
        &owned,
    )?;
    check_with(&model)?;
    let key = |cell: &Movable| design.components[cell.component].name.as_str();
    movables.sort_by(|a, b| {
        a.x.cmp(&b.x)
            .then_with(|| a.y.cmp(&b.y))
            .then_with(|| key(a).cmp(key(b)))
    });

    // One phase for the members of each confining region, in `REGIONS`
    // order, then one for the cells no region confines, so that a cell an
    // inclusive region does not confine does not take the sites its members
    // still need. Each phase assigns into the runs of sites that admit its
    // cells and that the earlier phases left free.
    let class = |cell: &Movable| confinement.confined[cell.component];
    let mut phases: Vec<Option<usize>> = movables.iter().map(class).collect();
    phases.sort_unstable_by_key(|&region| region.unwrap_or(usize::MAX));
    phases.dedup();

    let mut legal = design.clone();
    let mut stats = Stats {
        cells: movables.len(),
        obstacles: obstacles.len(),
        intervals: 0,
        row_trials: 0,
        interval_trials: 0,
        merges: 0,
        squared_displacement: 0.0,
        l1_displacement: 0.0,
    };
    // The immovable footprints, then those of the cells already assigned.
    let mut taken = obstacles;
    // What each capped rectangle still admits, over every phase.
    let mut budget: Vec<i128> = model
        .partials
        .iter()
        .map(|partial| partial.capacity)
        .collect();
    for phase in phases {
        let free = free_intervals(&model, model.takes_sites(&taken));
        let runs = confinement.runs(&carve(&free, design), phase);
        let intervals: Vec<SiteInterval> = runs.iter().map(|run| run.interval).collect();
        // Per interval, the area one site of it charges each capped
        // rectangle it lies in.
        let charges: Vec<Vec<(usize, i128)>> = runs
            .iter()
            .map(|run| {
                run.capped
                    .iter()
                    .map(|zone| (zone.region, zone.site_area))
                    .collect()
            })
            .collect();
        stats.intervals += intervals.len();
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

        for (index, cell) in movables.iter().enumerate() {
            if class(cell) != phase {
                continue;
            }
            let info = &model.cells[cell.component];
            let mut best: Option<(RBig, usize, Appended)> = None;
            // A capped rectangle whose budget a trial with room would exceed.
            let mut blocked: Option<(usize, i128)> = None;
            let above = bands.partition_point(|band| cell.y > RBig::from(intervals[band.start].y));
            outward(
                0..bands.len(),
                above,
                |band| (&cell.y - RBig::from(band_y(band))).abs(),
                |band, dy| {
                    let vertical = &dy * &dy;
                    if best.as_ref().is_some_and(|(cost, ..)| vertical >= *cost) {
                        return false;
                    }
                    stats.row_trials += 1;
                    let band = bands[band].clone();
                    let right = band.start
                        + intervals[band.clone()]
                            .partition_point(|interval| cell.x >= RBig::from(interval.x));
                    // How far the cell must move in x to lie inside the interval:
                    // right to its start, or left to the last place it fits.
                    let reach = |segment: usize| {
                        let interval = &intervals[segment];
                        let end = interval.x + interval.sites * interval.site_width;
                        let from_start = &cell.x - RBig::from(interval.x);
                        if from_start < RBig::ZERO {
                            -from_start
                        } else {
                            (&cell.x - RBig::from(end) + RBig::from(info.size.0)).max(RBig::ZERO)
                        }
                    };
                    outward(band, right, reach, |segment, dx| {
                        if best
                            .as_ref()
                            .is_some_and(|(cost, ..)| &vertical + &dx * &dx >= *cost)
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
                        if let Some(over) =
                            charges[segment]
                                .iter()
                                .copied()
                                .find(|&(region, site_area)| {
                                    i128::from(cell.sites) * site_area > budget[region]
                                })
                        {
                            blocked = blocked.or(Some(over));
                            return true;
                        }
                        let target = &cell.x - RBig::from(interval.x);
                        let appended = state.append(target, cell.sites, &mut stats.merges);
                        let cost = &vertical + &appended.increase;
                        if best.as_ref().is_none_or(|(least, ..)| cost < *least) {
                            best = Some((cost, segment, appended));
                        }
                        true
                    });
                    true
                },
            );
            let Some((_, segment, appended)) = best else {
                return Err(match blocked {
                    Some((region, site_area)) => LegalizeError::PartialCapacity {
                        blockage: model.partials[region].blockage,
                        required: model.partials[region].capacity - budget[region]
                            + i128::from(cell.sites) * site_area,
                        available: model.partials[region].capacity,
                    },
                    None => match confinement.confined[cell.component] {
                        Some(region) => LegalizeError::UnassignedInRegion {
                            component: name(cell.component),
                            region: design.regions[region].name.clone(),
                        },
                        None => LegalizeError::Unassigned {
                            component: name(cell.component),
                        },
                    },
                });
            };
            let state = &mut segments[segment];
            state.clusters.truncate(appended.keep);
            state.clusters.push(appended.cluster);
            state.cells.push(index);
            state.used += cell.sites;
            for &(region, site_area) in &charges[segment] {
                budget[region] -= i128::from(cell.sites) * site_area;
            }
        }

        for (segment, interval) in segments.iter().zip(&intervals) {
            let site = &model.sites[model.rows[interval.row].site];
            let ends = segment
                .clusters
                .iter()
                .skip(1)
                .map(|cluster| cluster.first)
                .chain([segment.cells.len()]);
            for ((cluster, mut start), end) in
                segment.clusters.iter().zip(segment.starts()).zip(ends)
            {
                for &index in &segment.cells[cluster.first..end] {
                    let cell = &movables[index];
                    let location = (interval.x + start * interval.site_width, interval.y);
                    start += cell.sites;
                    taken.push(Rect {
                        x0: location.0,
                        y0: location.1,
                        x1: location.0 + cell.sites * interval.site_width,
                        y1: location.1 + interval.site_height,
                    });
                    let info = &model.cells[cell.component];
                    let orientation = orientation_in(interval.orientation, info, site)
                        .expect("the trial checked the orientation");
                    let dx = (&cell.x - RBig::from(location.0)).to_f64().value();
                    let dy = (&cell.y - RBig::from(location.1)).to_f64().value();
                    stats.squared_displacement += dx * dx + dy * dy;
                    stats.l1_displacement += dx.abs() + dy.abs();
                    legal.components[cell.component].placement = Placement::Placed(Position {
                        location,
                        orientation,
                    });
                }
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
    x: RBig,
    y: RBig,
    site: usize,
    sites: i64,
}

/// The orientation a cell takes in a row of orientation `row`: the row's
/// own, or its mirror image about the y axis where the site is symmetric.
pub(super) fn orientation_in(row: Orientation, cell: &Cell, site: &Site) -> Option<Orientation> {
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
    distance: impl Fn(usize) -> RBig,
    mut visit: impl FnMut(usize, RBig) -> bool,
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
struct Cluster {
    /// The number of cells: the weight of the cluster.
    e: i64,
    /// Sum of target DBUs relative to the interval, less in-cluster offsets.
    sum: RBig,
    /// The optimal continuous start, clamped inside the interval.
    start: RBig,
    /// The width in sites.
    w: i64,
    /// Index of the first cell in `Segment::cells`.
    first: usize,
}

impl Cluster {
    /// Moving the old start by d changes sum((x - target)^2) by
    /// d * (e*d + 2*(e*start - sum)). The constant cost cancels algebraically.
    fn movement_cost(&self, new_start: &RBig) -> RBig {
        let d = new_start - &self.start;
        if d.is_zero() {
            return d;
        }
        let gradient = (&self.start * RBig::from(self.e) - &self.sum) * RBig::from(2);
        &d * (&d * RBig::from(self.e) + gradient)
    }
}

/// The outcome of appending a cell to an interval.
struct Appended {
    /// How many clusters stay as they are.
    keep: usize,
    /// The cluster that replaces the rest and holds the new cell.
    cluster: Cluster,
    /// The increase of the interval's cost, in squared DBUs.
    increase: RBig,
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

    /// Appends a cell of `width` sites wanted at `target`, merging backwards
    /// while the last cluster overlaps the one before it. The caller checks
    /// that the cell fits. Nothing is stored.
    fn append(&self, target: RBig, width: i64, merges: &mut u64) -> Appended {
        let bounded = |start: RBig, width| {
            start.clamp(
                RBig::ZERO,
                RBig::from((self.sites - width) * self.site_width),
            )
        };
        let start = bounded(target.clone(), width);
        let displacement = &start - &target;
        let mut increase = &displacement * &displacement;
        let mut cluster = Cluster {
            e: 1,
            sum: target,
            start,
            w: width,
            first: self.cells.len(),
        };
        let mut keep = self.clusters.len();
        while let Some(before) = keep.checked_sub(1).map(|last| &self.clusters[last]) {
            let width_dbu = RBig::from(before.w * self.site_width);
            if &before.start + &width_dbu <= cluster.start {
                break;
            }
            let e = before.e + cluster.e;
            let w = before.w + cluster.w;
            let sum = &before.sum + &cluster.sum - &width_dbu * RBig::from(cluster.e);
            let start = bounded(&sum / RBig::from(e), w);
            increase += before.movement_cost(&start) + cluster.movement_cost(&(&start + width_dbu));
            cluster = Cluster {
                e,
                sum,
                start,
                w,
                first: before.first,
            };
            keep -= 1;
            *merges += 1;
        }
        Appended {
            keep,
            increase,
            cluster,
        }
    }

    /// Bounded starts are nonnegative. Rounding them to sites preserves
    /// their order and their separation by whole cell widths.
    fn starts(&self) -> impl Iterator<Item = i64> + '_ {
        self.clusters.iter().map(|cluster| {
            (&cluster.start / RBig::from(self.site_width))
                .round()
                .try_into()
                .expect("a bounded cluster start fits within the interval")
        })
    }
}

/// The runs of sites of each row that lie inside the die and meet no
/// rectangle of `taken`, an immutable footprint or a keep-out, in
/// increasing `(y, x)`.
pub(super) fn free_intervals(
    model: &Model<'_>,
    taken: impl Iterator<Item = Rect>,
) -> Vec<SiteInterval> {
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
    for obstacle in taken.filter(|obstacle| !obstacle.is_empty()) {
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
