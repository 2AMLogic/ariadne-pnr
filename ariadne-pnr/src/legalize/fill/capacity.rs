//! Tiling a free run within the remaining area of its partial blockages.

use super::{runs, Model, Placement, Rect, SiteInterval, Tiling};
use crate::legalize::partial::forbidden_starts;
use std::cmp::Reverse;
use std::collections::HashMap;
#[derive(Clone, Copy)]
struct Limits<'a> {
    caps: &'a [usize],
    // Each cell must fit in a single name-compatible span, sorted by start.
    spans: &'a [(i64, i64)],
}

type Score = (i64, Reverse<i64>);
type Visited = HashMap<(i64, Vec<i128>), Score>;

#[derive(Clone, Default)]
struct Plan {
    covered: i64,
    // Site offsets and indices into the tiling's widths.
    cells: Vec<(i64, usize)>,
}

impl Plan {
    fn score(&self) -> Score {
        (self.covered, Reverse(self.cells.len() as i64))
    }

    fn end(&self, tiling: &Tiling) -> i64 {
        self.cells
            .last()
            .map_or(0, |&(start, index)| start + tiling.widths[index].0)
    }

    fn extend(&mut self, tiling: &Tiling, mut start: i64, counts: &[i64]) {
        for (index, (&(width, _), &count)) in tiling.widths.iter().zip(counts).enumerate() {
            for _ in 0..count {
                self.cells.push((start, index));
                start += width;
            }
            self.covered += width * count;
        }
    }
}

fn coverage(tiling: &Tiling, counts: &[i64]) -> i64 {
    tiling
        .widths
        .iter()
        .zip(counts)
        .map(|(&(width, _), count)| width * count)
        .sum()
}

/// The area available to new `PLACED` footprints in each `PARTIAL` rectangle.
pub(super) struct RemainingCapacity<'a, 'design> {
    model: &'a Model<'design>,
    area: Vec<i128>,
}

impl<'a, 'design> RemainingCapacity<'a, 'design> {
    pub(super) fn new(model: &'a Model<'design>, footprints: &[Rect], owners: &[usize]) -> Self {
        let mut capacity = Self {
            model,
            area: model.partials.iter().map(|cap| cap.capacity).collect(),
        };
        let mut hits = Vec::new();
        for (&footprint, &owner) in footprints.iter().zip(owners) {
            if matches!(
                model.design.components[owner].placement,
                Placement::Placed(_)
            ) {
                capacity.hits(footprint, &mut hits);
                capacity.charge(footprint, &hits);
            }
        }
        capacity
    }

    pub(super) fn hits(&self, footprint: Rect, hits: &mut Vec<usize>) {
        self.model.partial_hits(footprint, hits);
        hits.retain(|&i| self.model.partials[i].capacity < self.model.partials[i].usable);
    }

    fn charge(&mut self, footprint: Rect, caps: &[usize]) {
        for &i in caps {
            self.area[i] -= footprint.shared_area(&self.model.partials[i].rect);
        }
    }

    fn forbidden(&self, run: &SiteInterval, width: i64, caps: &[usize]) -> Vec<(i128, i128)> {
        let mut ranges: Vec<_> = caps
            .iter()
            .filter_map(|&i| {
                forbidden_starts(run, width, self.model.partials[i].rect, self.area[i])
            })
            .filter(|&(first, last)| first <= last)
            .collect();
        ranges.sort_unstable();
        ranges
    }

    fn fits(&self, run: &SiteInterval, start: i64, width: i64, caps: &[usize]) -> bool {
        let footprint = run.footprint(start, width);
        caps.iter()
            .all(|&i| footprint.shared_area(&self.model.partials[i].rect) <= self.area[i])
    }

    /// Intersect the legal starts for this width with the complement of
    /// the cap exclusions. Both lists are sorted, even for overlapping regions.
    fn first_start(
        &self,
        run: &SiteInterval,
        from: i64,
        width: i64,
        limits: Limits<'_>,
    ) -> Option<i64> {
        let mut starts = limits.spans.iter().filter_map(|&(left, right)| {
            let start = left.max(from);
            (start <= right - width).then_some((start, right - width))
        });
        let (mut start, mut last) = starts.next()?;
        if self.fits(run, start, width, limits.caps) {
            return Some(start);
        }
        for (first, end) in self.forbidden(run, width, limits.caps) {
            if first > i128::from(start) {
                break;
            }
            let next = i64::try_from(end + 1).ok()?;
            start = start.max(next);
            while start > last {
                let (left, right) = starts.next()?;
                start = start.max(left);
                last = right;
            }
        }
        Some(start)
    }

    fn prefix_width(
        &self,
        run: &SiteInterval,
        start: i64,
        minimum: i64,
        limits: Limits<'_>,
    ) -> i64 {
        let end = limits
            .spans
            .iter()
            .take_while(|&&(left, _)| left <= start)
            .map(|&(_, right)| right)
            .max()
            .expect("a feasible start");
        widest(minimum, end - start, |width| {
            self.fits(run, start, width, limits.caps)
        })
    }

    /// A feasible starting plan. Charge only the sites the tiling covers.
    fn prefix_tiles(
        &mut self,
        run: &SiteInterval,
        tiling: &mut Tiling,
        limits: Limits<'_>,
    ) -> Plan {
        let narrowest = tiling.widths.last().expect("at least one width").0;
        let mut site = 0;
        let mut plan = Plan::default();
        while let Some(start) = self.first_start(run, site, narrowest, limits) {
            let limit = self.prefix_width(run, start, narrowest, limits);
            let counts = tiling.cover(limit);
            let width = coverage(tiling, &counts);
            self.charge(run.footprint(start, width), limits.caps);
            plan.extend(tiling, start, &counts);
            site = start + width;
        }
        plan
    }

    /// A cap forces some sites to stay empty. Removing a site saves at most
    /// one site's full width of overlap with that cap.
    fn width_upper_bound(&self, run: &SiteInterval, start: i64, caps: &[usize]) -> i64 {
        let footprint = run.footprint(start, run.sites - start);
        let pitch = i128::from(run.site_width);
        let origin = i128::from(run.x);
        let mut losses = Vec::new();
        for &i in caps {
            let cap = self.model.partials[i].rect;
            let excess = footprint.shared_area(&cap) - self.area[i];
            if excess <= 0 {
                continue;
            }
            let height =
                i128::from(footprint.y1.min(cap.y1)) - i128::from(footprint.y0.max(cap.y0));
            let left = (i128::from(cap.x0) - origin)
                .div_euclid(pitch)
                .max(i128::from(start));
            let right = ((i128::from(cap.x1) - origin - 1).div_euclid(pitch) + 1)
                .min(i128::from(run.sites));
            let empty = 1 + (excess - 1) / (pitch * height);
            losses.push((right, left, empty as i64));
        }
        // Add the losses of disjoint cap spans. For overlapping spans take
        // the best such bound so no site is counted twice.
        if losses.is_empty() {
            return run.sites - start;
        }
        losses.sort_unstable();
        let mut empty = vec![0];
        for (index, &(_, left, loss)) in losses.iter().enumerate() {
            let before = losses[..index].partition_point(|&(right, _, _)| right <= left);
            empty.push(empty[index].max(empty[before] + loss));
        }
        run.sites - start - empty[losses.len()]
    }

    /// Skip runs where even the narrowest cell cannot fit, before
    /// requiring a name for the run.
    pub(super) fn can_fit(&self, run: &SiteInterval, width: i64, caps: &[usize]) -> bool {
        let limits = Limits {
            caps,
            spans: &[(0, run.sites)],
        };
        self.first_start(run, 0, width, limits).is_some()
    }

    pub(super) fn tile(
        &mut self,
        run: &SiteInterval,
        tiling: &mut Tiling,
        caps: &[usize],
        spans: &[(i64, i64)],
    ) -> Vec<(i64, usize)> {
        let limits = Limits { caps, spans };
        let mut best = Plan::default();
        if spans.contains(&(0, run.sites)) && self.fits(run, 0, run.sites, caps) {
            let counts = tiling.cover(run.sites);
            best.extend(tiling, 0, &counts);
            self.charge(run.footprint(0, best.covered), caps);
            return best.cells;
        }
        if tiling.widths.len() == 1 {
            // With one width, placing each cell as early as possible is optimal.
            return self.prefix_tiles(run, tiling, limits).cells;
        }
        let saved: Vec<_> = caps.iter().map(|&i| self.area[i]).collect();
        best = self.prefix_tiles(run, tiling, limits);
        for (&i, area) in caps.iter().zip(saved) {
            self.area[i] = area;
        }
        self.improve(run, tiling, limits, &mut best);
        for &(start, index) in &best.cells {
            self.charge(run.footprint(start, tiling.widths[index].0), caps);
        }
        best.cells
    }

    /// Try sequences of widths from left to right. For a given next width,
    /// only its first feasible start is needed: moving that cell left
    /// cannot raise its charge to a cap that reaches any later cell. For a
    /// cap ending before the later cells, only the moved cell's own charge
    /// matters, which the first-start search already checked.
    fn improve(
        &mut self,
        run: &SiteInterval,
        tiling: &mut Tiling,
        limits: Limits<'_>,
        best: &mut Plan,
    ) {
        let mut path = Plan::default();
        let mut visited = Visited::new();
        if !self.can_improve(run, tiling, limits, &path, best, &mut visited) {
            return;
        }
        // One frame per prefix of the path, with the widths still to try.
        let choices = 0..tiling.widths.len();
        let mut branches = vec![choices.clone()];
        while let Some(widths) = branches.last_mut() {
            let tail = path.end(tiling);
            let choice = widths.find_map(|index| {
                self.first_start(run, tail, tiling.widths[index].0, limits)
                    .map(|start| (start, index))
            });
            if let Some((start, index)) = choice {
                let width = tiling.widths[index].0;
                self.charge(run.footprint(start, width), limits.caps);
                path.cells.push((start, index));
                path.covered += width;
                let branch = if self.can_improve(run, tiling, limits, &path, best, &mut visited) {
                    choices.clone()
                } else {
                    0..0
                };
                branches.push(branch);
            } else {
                branches.pop();
                if let Some((start, index)) = path.cells.pop() {
                    let width = tiling.widths[index].0;
                    let footprint = run.footprint(start, width);
                    for &i in limits.caps {
                        self.area[i] += footprint.shared_area(&self.model.partials[i].rect);
                    }
                    path.covered -= width;
                }
            }
        }
    }

    /// Prune a prefix if its bound is already beaten or if the same tail
    /// had a better prefix. If the bound fits in one block, finish the path.
    fn can_improve(
        &self,
        run: &SiteInterval,
        tiling: &mut Tiling,
        limits: Limits<'_>,
        path: &Plan,
        best: &mut Plan,
        visited: &mut Visited,
    ) -> bool {
        let tail = path.end(tiling);
        let counts = tiling.cover(self.width_upper_bound(run, tail, limits.caps));
        let width = coverage(tiling, &counts);
        let cells = counts.iter().sum::<i64>();
        if (
            path.covered + width,
            Reverse(path.cells.len() as i64 + cells),
        ) <= best.score()
        {
            return false;
        }
        let footprint = run.footprint(tail, run.sites - tail);
        let available = limits
            .caps
            .iter()
            .map(|&i| self.area[i].min(footprint.shared_area(&self.model.partials[i].rect)))
            .collect();
        let prior = visited
            .entry((tail, available))
            .or_insert((0, Reverse(i64::MAX)));
        if path.score() <= *prior {
            return false;
        }
        *prior = path.score();
        if let Some(start) = self.first_start(run, tail, width, limits) {
            best.clone_from(path);
            best.extend(tiling, start, &counts);
            return false;
        }
        if path.score() > best.score() {
            best.clone_from(path);
        }
        true
    }

    pub(super) fn capped_sites(
        mut self,
        declared: &HashMap<&str, usize>,
        free: &[SiteInterval],
    ) -> i128 {
        if self
            .model
            .partials
            .iter()
            .all(|cap| cap.capacity >= cap.usable)
        {
            return 0;
        }
        let mut hits = Vec::new();
        let mut count = 0;
        for (run, _) in runs(self.model.design, declared, free) {
            self.hits(run.footprint(0, run.sites), &mut hits);
            count += i128::from(run.sites);
            let limits = Limits {
                caps: &hits,
                spans: &[(0, run.sites)],
            };
            let mut site = 0;
            while let Some(start) = self.first_start(&run, site, 1, limits) {
                let length = self.prefix_width(&run, start, 1, limits);
                self.charge(run.footprint(start, length), &hits);
                site = start + length;
                count -= i128::from(length);
            }
        }
        count
    }
}

// Find the last affordable width by binary search. The lower bound fits.
fn widest(mut low: i64, mut high: i64, fits: impl Fn(i64) -> bool) -> i64 {
    while low < high {
        let middle = high - (high - low) / 2;
        if fits(middle) {
            low = middle;
        } else {
            high = middle - 1;
        }
    }
    low
}
