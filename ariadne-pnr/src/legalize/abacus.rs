//! Free site intervals and the Abacus assignment. The documentation of
//! [`super`] states the method and its sources.
use super::partial::{check_partial_capacity, forbidden_starts};
use super::regions::{carve, check_capacity, Confinement, Demand};
use super::{
    orientation_in_row, overlap_witnesses, Cell, LegalizeError, Model, Partial, Rect, Site,
};
use crate::def::{Design, Orientation, Placement, Position};
use crate::geometry::Dbu;
use crate::lef::Technology;
use crate::metrics::json::Writer;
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

impl Stats {
    /// Writes the legalization object shared by the CTS and repair reports.
    pub(crate) fn write_json(&self, w: &mut Writer<'_>) {
        w.begin_object();
        for (key, value) in [
            ("cells", self.cells),
            ("obstacles", self.obstacles),
            ("intervals", self.intervals),
        ] {
            w.key(key);
            w.usize(value);
        }
        for (key, value) in [
            ("row_trials", self.row_trials),
            ("interval_trials", self.interval_trials),
            ("merges", self.merges),
        ] {
            w.key(key);
            w.int(i128::from(value));
        }
        w.key("squared_displacement_dbu2");
        w.float(self.squared_displacement);
        w.key("l1_displacement_dbu");
        w.float(self.l1_displacement);
        w.end_object();
    }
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
    let free = free_intervals(&model, model.takes_sites(&obstacles));
    let owned = carve(&free, design);
    let demands: Vec<_> = movables
        .iter()
        .map(|cell| Demand {
            component: cell.component,
            site: cell.site,
            sites: cell.sites,
        })
        .collect();
    check_capacity(design, &model, &confinement, &demands, &owned)?;
    check_partial_capacity(&model, &confinement, &demands, &owned)?;
    let key = |cell: &Movable| design.components[cell.component].name.as_str();
    movables.sort_by(|a, b| {
        a.x.cmp(&b.x)
            .then_with(|| a.y.cmp(&b.y))
            .then_with(|| key(a).cmp(key(b)))
    });

    // An entire site that exceeds a cap on its own is a permanent
    // separator. Identify those sites once across all assignment phases.
    let barriers: Vec<_> = model
        .partials
        .iter()
        .filter(|cap| cap.capacity < cap.usable)
        .flat_map(|cap| {
            free.iter().filter_map(move |run| {
                let (first, last) = cap.unusable_sites(run)?;
                Some(run.footprint(first, last - first + 1))
            })
        })
        .collect();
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
    let mut result = assign(
        &model,
        &confinement,
        &movables,
        &obstacles,
        &barriers,
        false,
        &mut stats,
    );
    if result.is_err() && !barriers.is_empty() {
        // Separate runs commit earlier cells to one side. A second attempt
        // in the original runs can move a cluster across the separator or
        // identify the rectangle and charge that prevented that move.
        let retry = assign(
            &model,
            &confinement,
            &movables,
            &obstacles,
            &[],
            false,
            &mut stats,
        );
        if !unassigned(&retry) {
            result = retry;
        }
    }
    if unassigned(&result) {
        // Narrow cells taken in x order can use up the only runs that hold a
        // wide one. A last attempt takes the widest first; as that leaves x
        // order, a cell may also go in ahead of cells already assigned. A
        // failure here reports the first attempt's error.
        movables.sort_by(|a, b| {
            b.sites
                .cmp(&a.sites)
                .then_with(|| a.x.cmp(&b.x))
                .then_with(|| a.y.cmp(&b.y))
                .then_with(|| key(a).cmp(key(b)))
        });
        let retry = assign(
            &model,
            &confinement,
            &movables,
            &obstacles,
            &barriers,
            true,
            &mut stats,
        );
        if retry.is_ok() {
            result = retry;
        }
    }
    result.map(|design| Legalized { design, stats })
}

fn unassigned(result: &Result<Design, LegalizeError>) -> bool {
    matches!(
        result,
        Err(LegalizeError::Unassigned { .. } | LegalizeError::UnassignedInRegion { .. })
    )
}

fn assign(
    model: &Model<'_>,
    confinement: &Confinement,
    movables: &[Movable],
    obstacles: &[Rect],
    barriers: &[Rect],
    insert: bool,
    stats: &mut Stats,
) -> Result<Design, LegalizeError> {
    let design = model.design;
    let name = |component: usize| design.components[component].name.clone();
    // One phase for the members of each confining region, in `REGIONS`
    // order, then one for the cells no region confines, so that a cell an
    // inclusive region does not confine does not take the sites its members
    // still need. Each phase assigns into the runs of sites that admit its
    // cells and that the earlier phases left free.
    let class = |cell: &Movable| confinement.confined[cell.component];
    let mut phases: Vec<Option<usize>> = movables.iter().map(class).collect();
    phases.sort_unstable_by_key(|&region| region.unwrap_or(usize::MAX));
    phases.dedup();

    // Trial counters span both attempts. Placement measurements describe
    // the returned design alone.
    stats.intervals = 0;
    stats.squared_displacement = 0.0;
    stats.l1_displacement = 0.0;
    let mut legal = design.clone();
    // The immovable footprints, then those of the cells already assigned.
    let mut taken = obstacles.to_vec();
    taken.extend_from_slice(barriers);
    let mut budgets = CapBudgets {
        partials: &model.partials,
        occupied: vec![0; model.partials.len()],
    };
    let has_caps = budgets
        .partials
        .iter()
        .any(|partial| partial.capacity < partial.usable);
    for phase in phases {
        let free = free_intervals(model, model.takes_sites(&taken));
        let intervals = confinement.runs(&carve(&free, design), phase);
        let caps: Vec<Vec<usize>> = intervals
            .iter()
            .map(|interval| {
                let mut hits = Vec::new();
                if has_caps {
                    model.partial_hits(interval.footprint(0, interval.sites), &mut hits);
                    hits.retain(|&index| {
                        let partial = &model.partials[index];
                        partial.capacity < partial.usable
                    });
                }
                hits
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
        // Cap snapping can leave a cluster away from its optimum, so only
        // an interval without a cap has the displacement as a lower bound.
        let capped_bands: Vec<bool> = bands
            .iter()
            .map(|band| caps[band.clone()].iter().any(|hits| !hits.is_empty()))
            .collect();

        // Only these need a look once the displacement bound is reached.
        let bounded_out: Vec<usize> = (0..bands.len())
            .filter(|&band| capped_bands[band])
            .collect();
        let capped_runs: Vec<Vec<usize>> = bands
            .iter()
            .map(|band| {
                band.clone()
                    .filter(|&segment| !caps[segment].is_empty())
                    .collect()
            })
            .collect();

        for (index, cell) in movables.iter().enumerate() {
            if class(cell) != phase {
                continue;
            }
            let info = &model.cells[cell.component];
            let mut best: Option<Trial> = None;
            // A capped rectangle whose budget a trial with room would exceed.
            let mut blocked = None;
            let above = bands.partition_point(|band| cell.y > RBig::from(intervals[band.start].y));
            outward_past_bound(
                0..bands.len(),
                above,
                &bounded_out,
                |band| (&cell.y - RBig::from(band_y(band))).abs(),
                |band, dy| {
                    let vertical = &dy * &dy;
                    let capped = capped_bands[band];
                    if !capped && best.as_ref().is_some_and(|trial| vertical >= trial.cost) {
                        return false;
                    }
                    stats.row_trials += 1;
                    let capped_runs = &capped_runs[band];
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
                    outward_past_bound(band, right, capped_runs, reach, |segment, dx| {
                        if caps[segment].is_empty()
                            && best
                                .as_ref()
                                .is_some_and(|trial| &vertical + &dx * &dx >= trial.cost)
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
                        let target = &cell.x - RBig::from(interval.x);
                        let appended = state.append(target.clone(), cell.sites, &mut stats.merges);
                        let fitted = budgets.fit(interval, state, &caps[segment], appended);
                        // Where a cap rejected or moved the appended
                        // cluster, leaving a gap may be cheaper.
                        let (mut chosen, gaps) = match fitted {
                            Ok(trial) => {
                                let relocated = trial.relocated;
                                (Some(trial), relocated || insert)
                            }
                            Err(error) => {
                                blocked = blocked.take().or(error);
                                (None, true)
                            }
                        };
                        if gaps {
                            let mut keep = |fitted: Fitted| {
                                if chosen.as_ref().is_none_or(|best| {
                                    fitted.appended.increase < best.appended.increase
                                }) {
                                    chosen = Some(fitted);
                                }
                            };
                            // A cap can push a cluster into an abutting
                            // one, so also move them together, until
                            // taking more of them only costs more.
                            let mut joined = state.append(target.clone(), cell.sites, &mut 0);
                            let mut last: Option<RBig> = None;
                            while joined.replace.start > 0 {
                                joined = state.merge_back(joined);
                                stats.merges += 1;
                                let trial = joined.clone();
                                let Ok(fitted) =
                                    budgets.fit(interval, state, &caps[segment], trial)
                                else {
                                    continue;
                                };
                                let cost = fitted.appended.increase.clone();
                                let worse = last.replace(cost.clone()).is_some_and(|l| cost > l);
                                keep(fitted);
                                if worse {
                                    break;
                                }
                            }
                            for at in 0..=state.clusters.len() {
                                let trial = state.singleton(target.clone(), cell.sites, at);
                                let Ok(gap) = budgets.fit(interval, state, &caps[segment], trial)
                                else {
                                    continue;
                                };
                                keep(gap);
                            }
                        }
                        let Some(Fitted {
                            appended,
                            occupancy,
                            ..
                        }) = chosen
                        else {
                            return true;
                        };
                        let cost = &vertical + &appended.increase;
                        if best.as_ref().is_none_or(|trial| cost < trial.cost) {
                            best = Some(Trial {
                                cost,
                                segment,
                                appended,
                                occupancy,
                            });
                        }
                        true
                    });
                    true
                },
            );
            let Some(Trial {
                segment,
                appended,
                occupancy,
                ..
            }) = best
            else {
                return Err(match blocked {
                    Some(Shortfall { region, required }) => LegalizeError::PartialCapacity {
                        blockage: model.partials[region].blockage,
                        required,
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
            segments[segment].commit(appended, index, cell.sites);
            for (region, occupied) in occupancy {
                budgets.occupied[region] = occupied;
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
    Ok(legal)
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
    orientation_in_row(row, cell.symmetry, site.symmetric_y)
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
#[derive(Clone)]
struct Cluster {
    /// The number of cells: the weight of the cluster.
    e: i64,
    /// Sum of target DBUs relative to the interval, less in-cluster offsets.
    sum: RBig,
    /// The continuous start, or a site chosen to satisfy a cap.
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

/// The outcome of adding a cell to an interval.
#[derive(Clone)]
struct Appended {
    /// The suffix replaced by an append, or the empty range at an open gap.
    replace: Range<usize>,
    /// The cluster that holds the new cell.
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

    fn bounded(&self, start: RBig, width: i64) -> RBig {
        start.clamp(
            RBig::ZERO,
            RBig::from((self.sites - width) * self.site_width),
        )
    }

    fn singleton(&self, target: RBig, width: i64, at: usize) -> Appended {
        let start = self.bounded(target.clone(), width);
        let displacement = &start - &target;
        Appended {
            replace: at..at,
            cluster: Cluster {
                e: 1,
                sum: target,
                start,
                w: width,
                first: self
                    .clusters
                    .get(at)
                    .map_or(self.cells.len(), |cluster| cluster.first),
            },
            increase: &displacement * &displacement,
        }
    }

    /// Appends a cell of `width` sites wanted at `target`, merging backwards
    /// while the last cluster overlaps the one before it. The caller checks
    /// that the cell fits. Nothing is stored.
    fn append(&self, target: RBig, width: i64, merges: &mut u64) -> Appended {
        let mut appended = self.singleton(target, width, self.clusters.len());
        while let Some(before) = self.clusters[..appended.replace.start].last() {
            if &before.start + RBig::from(before.w * self.site_width) <= appended.cluster.start {
                break;
            }
            appended = self.merge_back(appended);
            *merges += 1;
        }
        appended
    }

    /// Joins the new cluster to the one before it, which there must be.
    fn merge_back(&self, appended: Appended) -> Appended {
        let Appended {
            mut replace,
            cluster,
            mut increase,
        } = appended;
        replace.start -= 1;
        let before = &self.clusters[replace.start];
        let width_dbu = RBig::from(before.w * self.site_width);
        let e = before.e + cluster.e;
        let w = before.w + cluster.w;
        let sum = &before.sum + &cluster.sum - &width_dbu * RBig::from(cluster.e);
        let start = self.bounded(&sum / RBig::from(e), w);
        increase += before.movement_cost(&start) + cluster.movement_cost(&(&start + width_dbu));
        Appended {
            replace,
            increase,
            cluster: Cluster {
                e,
                sum,
                start,
                w,
                first: before.first,
            },
        }
    }

    fn commit(&mut self, trial: Appended, index: usize, width: i64) {
        if trial.replace.end == self.clusters.len() {
            self.clusters.truncate(trial.replace.start);
            self.clusters.push(trial.cluster);
            self.cells.push(index);
        } else {
            self.cells.insert(trial.cluster.first, index);
            for cluster in &mut self.clusters[trial.replace.start..] {
                cluster.first += 1;
            }
            self.clusters.insert(trial.replace.start, trial.cluster);
        }
        self.used += width;
    }

    /// Bounded starts are nonnegative. Rounding them to sites preserves
    /// their order and their separation by whole cell widths.
    fn starts(&self) -> impl Iterator<Item = i64> + '_ {
        self.clusters
            .iter()
            .map(|cluster| self.snap(&cluster.start))
    }

    fn snap(&self, start: &RBig) -> i64 {
        (start / RBig::from(self.site_width))
            .round()
            .try_into()
            .expect("a bounded cluster start fits within the interval")
    }
}

impl SiteInterval {
    pub(super) fn footprint(&self, start: i64, width: i64) -> Rect {
        Rect {
            x0: self.x + start * self.site_width,
            y0: self.y,
            x1: self.x + (start + width) * self.site_width,
            y1: self.y + self.site_height,
        }
    }
}

struct Trial {
    cost: RBig,
    segment: usize,
    appended: Appended,
    occupancy: Vec<(usize, i128)>,
}

struct Fitted {
    appended: Appended,
    occupancy: Vec<(usize, i128)>,
    /// Whether the cluster left the start it would have without caps.
    relocated: bool,
}

struct Shortfall {
    region: usize,
    required: i128,
}

struct CapBudgets<'a> {
    partials: &'a [Partial],
    occupied: Vec<i128>,
}

impl CapBudgets<'_> {
    /// Every cluster is contiguous. Its intersection with each cap equals
    /// the sum of the intersections of its cells, including those moved by
    /// a merge. Trial occupancy starts by refunding the replaced clusters.
    fn fit(
        &self,
        interval: &SiteInterval,
        segment: &Segment,
        caps: &[usize],
        mut appended: Appended,
    ) -> Result<Fitted, Option<Shortfall>> {
        let cluster = &mut appended.cluster;
        let low = segment.clusters[..appended.replace.start]
            .last()
            .map_or(0, |old| segment.snap(&old.start) + old.w);
        let high = segment
            .clusters
            .get(appended.replace.end)
            .map_or(interval.sites, |next| segment.snap(&next.start))
            - cluster.w;
        if low > high {
            return Err(None);
        }
        // An append merged as far as it must go is already between its
        // neighbours; a cluster put into a gap need not be.
        if caps.is_empty() && (low..=high).contains(&segment.snap(&cluster.start)) {
            return Ok(Fitted {
                appended,
                occupancy: Vec::new(),
                relocated: false,
            });
        }
        let remaining: Vec<(usize, i128)> = caps
            .iter()
            .map(|&index| {
                let rect = &self.partials[index].rect;
                let refund: i128 = segment.clusters[appended.replace.clone()]
                    .iter()
                    .map(|old| {
                        interval
                            .footprint(segment.snap(&old.start), old.w)
                            .shared_area(rect)
                    })
                    .sum();
                (index, self.occupied[index] - refund)
            })
            .collect();
        let occupancy = |start| {
            let footprint = interval.footprint(start, cluster.w);
            remaining.iter().map(move |&(index, already)| {
                (
                    index,
                    already + footprint.shared_area(&self.partials[index].rect),
                )
            })
        };

        let original = segment.snap(&cluster.start);
        let nearest = original.clamp(low, high);
        let over = occupancy(nearest).find(|&(index, area)| area > self.partials[index].capacity);
        if original == nearest && over.is_none() && appended.replace.end == segment.clusters.len() {
            let occupancy = occupancy(original).collect();
            return Ok(Fitted {
                appended,
                occupancy,
                relocated: false,
            });
        }
        let mut forbidden: Vec<_> = remaining
            .iter()
            .filter_map(|&(index, already)| {
                let cap = &self.partials[index];
                let room = cap.capacity - already;
                forbidden_starts(interval, cluster.w, cap.rect, room)
            })
            .collect();
        let ideal = &cluster.start / RBig::from(interval.site_width);
        let Some(start) = nearest_start(low, high, original, &ideal, &mut forbidden) else {
            return Err(over.map(|(region, required)| Shortfall { region, required }));
        };
        let occupancy = occupancy(start).collect();
        let snapped = RBig::from(start * interval.site_width);
        appended.increase += cluster.movement_cost(&snapped);
        cluster.start = snapped;
        Ok(Fitted {
            appended,
            occupancy,
            relocated: start != original,
        })
    }
}

fn nearest_start(
    low: i64,
    high: i64,
    want: i64,
    ideal: &RBig,
    forbidden: &mut [(i128, i128)],
) -> Option<i64> {
    let want = i128::from(want.clamp(low, high));
    let (mut left, mut right) = (want, want);
    forbidden.sort_unstable();
    for &(first, last) in forbidden.iter().rev() {
        if first <= left && left <= last {
            left = first - 1;
        }
    }
    for &(first, last) in forbidden.iter() {
        if first <= right && right <= last {
            right = last + 1;
        }
    }
    match (left >= i128::from(low), right <= i128::from(high)) {
        (false, false) => None,
        (true, false) => Some(left as i64),
        (false, true) => Some(right as i64),
        (true, true) => {
            let (left, right) = (left as i64, right as i64);
            Some(if ideal - RBig::from(left) <= RBig::from(right) - ideal {
                left
            } else {
                right
            })
        }
    }
}

/// [`outward`] until `visit` returns false, then the indices of `always`
/// that the walk did not reach, in the same order. `visit` must accept
/// those. No distance is computed for any other index past the stop.
fn outward_past_bound(
    range: Range<usize>,
    middle: usize,
    always: &[usize],
    distance: impl Fn(usize) -> RBig,
    mut visit: impl FnMut(usize, RBig) -> bool,
) {
    let (mut low, mut high) = (middle, middle);
    outward(range, middle, &distance, |index, at| {
        let more = visit(index, at);
        if more {
            low = low.min(index);
            high = high.max(index + 1);
        }
        more
    });
    let mut rest: Vec<_> = always
        .iter()
        .filter(|&&index| index < low || index >= high)
        .map(|&index| (distance(index), index))
        .collect();
    rest.sort_unstable();
    for (at, index) in rest {
        visit(index, at);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bounded_walk_measures_only_what_it_must_still_visit() {
        let measured = std::cell::Cell::new(0);
        let mut visited = Vec::new();
        outward_past_bound(
            0..1000,
            0,
            &[1, 700],
            |index| {
                measured.set(measured.get() + 1);
                RBig::from(index)
            },
            |index, _| {
                visited.push(index);
                index < 3 || index == 700
            },
        );
        assert_eq!(visited, [0, 1, 2, 3, 700]);
        assert!(measured.get() <= 6, "{}", measured.get());
    }
}
