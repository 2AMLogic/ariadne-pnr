//! Regions in the rows: which cells each free site interval takes, from the
//! fences and inclusive regions of the design, the capacity of a region for
//! its members, and how a placement complies with the regions. The
//! documentation of [`super`] states the model and its sources.
use super::{LegalizeError, Model, Rect, SiteInterval};
use crate::def::{Design, Placement, Region, RegionType};
use crate::geometry::{Dbu, Orientation};
use crate::metrics::json::Writer;
use std::collections::BTreeMap;
use std::fmt;

/// The most regions a [`Regions`] report lists. The count stays exact.
pub const MAX_REGIONS: usize = 256;

/// A free site interval and the regions whose union of rectangles contains
/// every one of its sites, as indices into `Design::regions` in increasing order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnedInterval {
    pub interval: SiteInterval,
    pub owners: Vec<usize>,
}

/// Which regions confine which movable cells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Confinement {
    /// Per region, whether it is a `FENCE`, which no non-member may enter.
    pub exclusive: Vec<bool>,
    /// Per component, the `FENCE` or inclusive region that confines it,
    /// when it is a movable member of one.
    pub confined: Vec<Option<usize>>,
}

/// The regions of `design`, from its resolved membership.
pub fn confinement(design: &Design, membership: &crate::def::RegionMembership) -> Confinement {
    Confinement::with(design, membership)
}

impl Confinement {
    /// The regions of `design`, from its resolved membership.
    pub(super) fn with(design: &Design, membership: &crate::def::RegionMembership) -> Self {
        Self {
            exclusive: design
                .regions
                .iter()
                .map(|region| region.region_type() == RegionType::Fence)
                .collect(),
            confined: design
                .components
                .iter()
                .zip(&membership.region_of)
                .map(|(component, region)| {
                    region.filter(|&region| {
                        matches!(
                            component.placement,
                            Placement::Placed(_) | Placement::Unplaced
                        ) && design.regions[region].region_type() != RegionType::Guide
                    })
                })
                .collect(),
        }
    }

    /// Whether the movable `component` may take sites in an interval that
    /// `owners` contain: a confined cell only inside its own region, an
    /// unconfined cell anywhere, and neither inside a fence other than its
    /// own.
    pub fn admits(&self, component: usize, owners: &[usize]) -> bool {
        self.admits_class(self.confined[component], owners)
    }

    /// [`Confinement::admits`] for the cells confined to `class`, or the
    /// unconfined ones.
    pub(crate) fn admits_class(&self, class: Option<usize>, owners: &[usize]) -> bool {
        class.is_none_or(|region| owners.contains(&region))
            && owners
                .iter()
                .all(|&owner| !self.exclusive[owner] || class == Some(owner))
    }

    /// Whether any region confines a cell or keeps one out.
    fn constrains(&self) -> bool {
        self.exclusive.contains(&true) || self.confined.iter().any(Option::is_some)
    }

    /// The maximal runs of abutting sites that admit the cells of `class`.
    /// A footprint may span pieces of different owners.
    pub(super) fn runs(&self, owned: &[OwnedInterval], class: Option<usize>) -> Vec<SiteInterval> {
        let mut runs: Vec<SiteInterval> = Vec::new();
        for piece in owned {
            if !self.admits_class(class, &piece.owners) {
                continue;
            }
            let next = piece.interval;
            match runs.last_mut() {
                Some(last)
                    if last.row == next.row && last.x + last.sites * last.site_width == next.x =>
                {
                    last.sites += next.sites;
                }
                _ => runs.push(next),
            }
        }
        runs
    }
}

/// The rectangles of `region` in the order of the axes, whatever corners the
/// DEF file names.
pub(super) fn rects(region: &Region) -> Vec<Rect> {
    region.rects.iter().copied().map(Rect::of_corners).collect()
}

/// Half-open ranges of site offsets.
type Ranges = Vec<(i64, i64)>;

/// Sorts half-open site ranges and joins those that meet.
fn join(mut ranges: Vec<(i64, i64)>) -> Vec<(i64, i64)> {
    ranges.retain(|range| range.0 < range.1);
    ranges.sort_unstable();
    let mut joined: Vec<(i64, i64)> = Vec::with_capacity(ranges.len());
    for (from, until) in ranges {
        match joined.last_mut() {
            Some(last) if from <= last.1 => last.1 = last.1.max(until),
            _ => joined.push((from, until)),
        }
    }
    joined
}

/// The sites of `interval`, as ranges of offsets from its start, that the
/// union of `rects` contains whole, and those it shares any area with.
fn coverage(rects: &[Rect], interval: &SiteInterval) -> (Ranges, Ranges) {
    let SiteInterval {
        x,
        y,
        sites,
        site_width,
        site_height,
        ..
    } = *interval;
    let width = i128::from(site_width);
    let (low, top) = (i128::from(y), i128::from(y) + i128::from(site_height));
    let right = i128::from(x) + i128::from(sites) * width;
    let near: Vec<&Rect> = rects
        .iter()
        .filter(|rect| {
            !rect.is_empty()
                && low < i128::from(rect.y1)
                && i128::from(rect.y0) < top
                && i128::from(x) < i128::from(rect.x1)
                && i128::from(rect.x0) < right
        })
        .collect();
    if near.is_empty() {
        return (Vec::new(), Vec::new());
    }
    let offset = |at: Dbu| i128::from(at) - i128::from(x);
    // A region can extend beyond either end of the DBU range relative to
    // the row's origin. Clip the quotient to the interval before narrowing.
    let clip = |site: i128| site.clamp(0, i128::from(sites)) as i64;
    let floor_site = |offset: i128| clip(offset.div_euclid(width));
    let ceil_site = |offset: i128| clip(-(-offset).div_euclid(width));
    let meets = join(
        near.iter()
            .map(|rect| (floor_site(offset(rect.x0)), ceil_site(offset(rect.x1))))
            .collect(),
    );
    // The row cut into slabs at the rectangles' y edges: a site is whole
    // when every slab covers it.
    let mut edges = vec![low, top];
    edges.extend(
        near.iter()
            .flat_map(|rect| [i128::from(rect.y0), i128::from(rect.y1)])
            .filter(|&edge| low < edge && edge < top),
    );
    edges.sort_unstable();
    edges.dedup();
    let mut whole = vec![(0, sites)];
    for slab in edges.windows(2) {
        let mut spans: Vec<(i128, i128)> = near
            .iter()
            .filter(|rect| i128::from(rect.y0) <= slab[0] && slab[1] <= i128::from(rect.y1))
            .map(|rect| (offset(rect.x0), offset(rect.x1)))
            .collect();
        spans.sort_unstable();
        // Abutting and overlapping spans cover a site together.
        let mut covered: Vec<(i128, i128)> = Vec::with_capacity(spans.len());
        for (from, until) in spans {
            match covered.last_mut() {
                Some(last) if from <= last.1 => last.1 = last.1.max(until),
                _ => covered.push((from, until)),
            }
        }
        let covered: Vec<(i64, i64)> = covered
            .into_iter()
            .map(|(from, until)| (ceil_site(from), floor_site(until)))
            .collect();
        whole = join(
            whole
                .iter()
                .flat_map(|&(a, b)| covered.iter().map(move |&(c, d)| (a.max(c), b.min(d))))
                .collect(),
        );
    }
    (whole, meets)
}

/// Splits the free site intervals of the rows where the ownership of the
/// sites changes, and drops the sites that a fence partly covers, which no
/// cell can occupy: a member would not lie inside it and any other cell
/// would overlap it. A site lies in a region when the union of the region's
/// rectangles contains it; the interval that holds it is cut where that
/// changes, and each piece is owned by the regions that contain all of it. A
/// region that cuts a row across its height, or a site across its width,
/// owns no site there.
///
/// With no `FENCE` or inclusive region, every interval is returned unsplit
/// and unowned.
pub fn carve(intervals: &[SiteInterval], design: &Design) -> Vec<OwnedInterval> {
    if design.regions.is_empty() {
        return intervals
            .iter()
            .map(|&interval| OwnedInterval {
                interval,
                owners: Vec::new(),
            })
            .collect();
    }
    // A `GUIDE` confines nobody and carves nothing.
    let regions: Vec<(usize, Vec<Rect>, bool)> = design
        .regions
        .iter()
        .enumerate()
        .filter(|(_, region)| region.region_type() != RegionType::Guide)
        .map(|(index, region)| {
            (
                index,
                rects(region),
                region.region_type() == RegionType::Fence,
            )
        })
        .collect();
    let mut owned = Vec::with_capacity(intervals.len());
    for interval in intervals {
        let SiteInterval {
            x,
            sites,
            site_width,
            ..
        } = *interval;
        let width = i128::from(site_width);
        // Site offsets from the start of the interval.
        let mut cuts = vec![0_i64, sites];
        let mut inside: Vec<(i64, i64, usize)> = Vec::new();
        let mut blocked: Vec<(i64, i64)> = Vec::new();
        for &(index, ref rects, fence) in regions.iter() {
            let (whole, meets) = coverage(rects, interval);
            for &(from, until) in &whole {
                inside.push((from, until, index));
                cuts.extend([from, until]);
            }
            if fence {
                // What the fence meets and does not contain.
                for &(from, until) in &meets {
                    let mut at = from;
                    for &(a, b) in whole.iter().filter(|w| from <= w.0 && w.1 <= until) {
                        blocked.push((at, a));
                        cuts.extend([at, a]);
                        at = b;
                    }
                    blocked.push((at, until));
                    cuts.extend([at, until]);
                }
            }
        }
        cuts.sort_unstable();
        cuts.dedup();
        for pair in cuts.windows(2) {
            let (from, until) = (pair[0], pair[1]);
            if blocked.iter().any(|&(a, b)| a <= from && until <= b) {
                continue;
            }
            let mut owners = Vec::new();
            for &(a, b, region) in &inside {
                if a <= from && until <= b && owners.last() != Some(&region) {
                    owners.push(region);
                }
            }
            owned.push(OwnedInterval {
                interval: SiteInterval {
                    x: Dbu::try_from(i128::from(x) + i128::from(from) * width)
                        .expect("a site of the interval"),
                    sites: until - from,
                    ..*interval
                },
                owners,
            });
        }
    }
    // Pieces that abut and share their owners are one interval.
    let mut merged: Vec<OwnedInterval> = Vec::with_capacity(owned.len());
    for piece in owned {
        match merged.last_mut() {
            Some(last)
                if last.interval.row == piece.interval.row
                    && last.owners == piece.owners
                    && last.interval.x + last.interval.sites * last.interval.site_width
                        == piece.interval.x =>
            {
                last.interval.sites += piece.interval.sites;
            }
            _ => merged.push(piece),
        }
    }
    merged
}

/// A movable cell that needs sites: its component, its site and its width.
pub(super) struct Demand {
    pub component: usize,
    pub site: usize,
    pub sites: i64,
}

pub(crate) const HORIZONTAL: [Orientation; 4] = [
    Orientation::N,
    Orientation::FN,
    Orientation::S,
    Orientation::FS,
];

pub(crate) const ORIENTATION_MASKS: usize = 1 << HORIZONTAL.len();

/// Counts and longest contiguous runs of free sites, by row orientation.
#[derive(Clone, Copy, Default)]
pub(crate) struct RowCapacity {
    sites: [i64; 4],
    widest: [i64; 4],
}

impl RowCapacity {
    pub(crate) fn add_run(&mut self, orientation: usize, width: i64) {
        self.sites[orientation] = self.sites[orientation].saturating_add(width);
        self.widest[orientation] = self.widest[orientation].max(width);
    }

    pub(crate) fn available(&self, mask: usize) -> i64 {
        self.sites
            .iter()
            .enumerate()
            .filter(|(index, _)| mask & (1 << index) != 0)
            .fold(0_i64, |sum, (_, sites)| sum.saturating_add(*sites))
    }

    /// The allowed orientations with a run wide enough for this cell.
    pub(crate) fn fitting(&self, allowed: usize, width: i64) -> usize {
        let mut mask = 0;
        for (index, &widest) in self.widest.iter().enumerate() {
            if widest >= width {
                mask |= 1 << index;
            }
        }
        mask & allowed
    }

    /// For each subset of orientations, the members that can *only* use
    /// that subset must fit in its combined capacity.
    pub(crate) fn shortfall(&self, demand: &[i64; ORIENTATION_MASKS]) -> Option<(i64, i64)> {
        for mask in 1..ORIENTATION_MASKS {
            let required = demand
                .iter()
                .enumerate()
                .filter(|(feasible, _)| feasible & mask == *feasible)
                .fold(0_i64, |total, (_, &count)| total.saturating_add(count));
            let available = self.available(mask);
            if required > available {
                return Some((required, available));
            }
        }
        None
    }
}

/// The orientations in which the site and the cell's symmetries permit placement.
pub(crate) fn allowed_rows(symmetry: [bool; 3], site_symmetric_y: bool) -> usize {
    HORIZONTAL
        .iter()
        .enumerate()
        .fold(0, |mask, (index, &row)| {
            if super::orientation_in_row(row, symmetry, site_symmetric_y).is_some() {
                mask | (1 << index)
            } else {
                mask
            }
        })
}

/// Whether the rows have room for the movable cells, by class and site.
/// For confined members, both the capacity and widest run must also
/// accommodate the member's allowed row orientations.
pub(super) fn check_capacity(
    design: &Design,
    model: &Model<'_>,
    regions: &Confinement,
    demands: &[Demand],
    owned: &[OwnedInterval],
) -> Result<(), LegalizeError> {
    let classes = 1 + design.regions.len();
    let class = |region: Option<usize>| region.map_or(0, |region| region + 1);
    let mut required = vec![vec![0_i64; model.sites.len()]; classes];
    // Per class, site and row orientation: total sites and widest run.
    let mut capacity = vec![vec![RowCapacity::default(); model.sites.len()]; classes];
    for demand in demands {
        let total = &mut required[class(regions.confined[demand.component])][demand.site];
        *total = total.saturating_add(demand.sites);
    }
    for (index, needed) in required.iter().enumerate() {
        if needed.iter().all(|&sites| sites == 0) {
            continue;
        }
        for run in regions.runs(owned, index.checked_sub(1)) {
            let site = model.rows[run.row].site;
            let orientation = HORIZONTAL
                .iter()
                .position(|&o| o == run.orientation)
                .expect("the row model accepts only horizontal orientations");
            capacity[index][site].add_run(orientation, run.sites);
        }
        for (site, &required) in needed.iter().enumerate() {
            let available = capacity[index][site].available(ORIENTATION_MASKS - 1);
            if required > available {
                let site = model.site_names[site].to_owned();
                return Err(match index.checked_sub(1) {
                    Some(region) => LegalizeError::InsufficientRegionCapacity {
                        region: design.regions[region].name.clone(),
                        site,
                        required,
                        available,
                    },
                    None => LegalizeError::InsufficientCapacity {
                        site,
                        required,
                        available,
                    },
                });
            }
        }
    }
    // Without a fence or a member, fragmentation is left to the assignment.
    if !regions.constrains() {
        return Ok(());
    }
    let mut constrained_demand = BTreeMap::<_, [i64; ORIENTATION_MASKS]>::new();
    for demand in demands {
        let region = regions.confined[demand.component];
        let cell = &model.cells[demand.component];
        let site = &model.sites[demand.site];
        let allowed = if region.is_some() {
            allowed_rows(cell.symmetry, site.symmetric_y)
        } else {
            ORIENTATION_MASKS - 1
        };
        let capacities = &capacity[class(region)][demand.site];
        let feasible = capacities.fitting(allowed, demand.sites);
        if feasible != 0 {
            if let Some(region) = region {
                let count = &mut constrained_demand
                    .entry((region, demand.site))
                    .or_insert([0; ORIENTATION_MASKS])[feasible];
                *count = count.saturating_add(demand.sites);
            }
            continue;
        }
        let component = design.components[demand.component].name.clone();
        if let Some(region) = region {
            let region = design.regions[region].name.clone();
            let site = model.site_names[demand.site].to_owned();
            let required = demand.sites;
            let available = capacities.available(allowed);
            let widest = capacities
                .widest
                .iter()
                .enumerate()
                .filter(|(index, _)| allowed & (1 << index) != 0)
                .map(|(_, &width)| width)
                .max()
                .unwrap_or(0);
            return Err(if required > available {
                LegalizeError::InsufficientRegionCapacity {
                    region,
                    site,
                    required,
                    available,
                }
            } else {
                LegalizeError::RegionTooNarrow {
                    component,
                    region,
                    site,
                    required,
                    available: widest,
                }
            });
        }
        return Err(LegalizeError::Unassigned { component });
    }
    // Cells restricted to the same subset of orientations share its
    // capacity. There are only four row orientations to consider.
    for ((region, site), counts) in constrained_demand {
        let capacities = &capacity[class(Some(region))][site];
        if let Some((required, available)) = capacities.shortfall(&counts) {
            return Err(LegalizeError::InsufficientRegionCapacity {
                region: design.regions[region].name.clone(),
                site: model.site_names[site].to_owned(),
                required,
                available,
            });
        }
    }
    Ok(())
}

/// Whether the half-open `footprint` lies inside the union of `rects`.
/// The footprint is cut into the slabs between the rectangles' y edges;
/// inside each, the covered length must be its whole width.
pub(super) fn contains(rects: &[Rect], footprint: &Rect) -> bool {
    let mut edges: Vec<Dbu> = rects
        .iter()
        .filter(|rect| !rect.is_empty())
        .flat_map(|rect| [rect.y0, rect.y1])
        .filter(|&edge| footprint.y0 <= edge && edge <= footprint.y1)
        .collect();
    edges.push(footprint.y0);
    edges.push(footprint.y1);
    edges.sort_unstable();
    edges.dedup();
    edges.windows(2).all(|slab| {
        let (low, high) = (slab[0], slab[1]);
        let mut spans: Vec<(i128, i128)> = rects
            .iter()
            .filter(|rect| rect.y0 <= low && high <= rect.y1)
            .map(|rect| (i128::from(rect.x0), i128::from(rect.x1)))
            .collect();
        spans.sort_unstable();
        let mut reach = i128::from(footprint.x0);
        for (from, until) in spans {
            if from > reach {
                break;
            }
            reach = reach.max(until);
        }
        reach >= i128::from(footprint.x1)
    })
}

/// The distance from `footprint` to the nearer of the region's rectangles,
/// as the floor of the Euclidean distance in DBU; zero when they meet.
fn exterior_distance(rects: &[Rect], footprint: &Rect) -> i128 {
    rects
        .iter()
        .map(|rect| {
            let dx = (i128::from(rect.x0) - i128::from(footprint.x1))
                .max(i128::from(footprint.x0) - i128::from(rect.x1))
                .max(0);
            let dy = (i128::from(rect.y0) - i128::from(footprint.y1))
                .max(i128::from(footprint.y0) - i128::from(rect.y1))
                .max(0);
            // Each squared DBU gap fits in u128, but their sum can have
            // 129 bits. A quarter of the sum fits, and its integer root
            // gives the distance rounded down to an even integer.
            let x = dx.unsigned_abs().pow(2);
            let y = dy.unsigned_abs().pow(2);
            let quarter = x / 4 + y / 4; // Square remainders mod 4 are 0 or 1.
            let root = quarter.isqrt();
            // The next odd square is 4 * (root * (root + 1)) + 1.
            let odd_square = root * (root + 1);
            let odd = quarter > odd_square || (quarter == odd_square && x % 4 + y % 4 != 0);
            (2 * root + u128::from(odd)) as i128
        })
        .min()
        .unwrap_or(0)
}

/// What one region's members look like in a placement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegionCompliance {
    pub name: String,
    pub region_type: RegionType,
    /// Movable members.
    pub members: usize,
    /// The footprint area of the movable members, in square DEF DBU.
    pub member_area: i128,
    /// The area of the row sites its members can use inside the region, in square DEF DBU.
    pub available_site_area: i128,
    /// Members whose whole footprint lies inside the region.
    pub inside: usize,
    /// The other members, those without a location included.
    pub outside: usize,
    /// The greatest distance from an outside member that has a location to
    /// the region, in DEF DBU; zero when there is none.
    pub max_outside_distance: i128,
}

/// The region compliance of a placement, bounded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Regions {
    /// Regions in the design.
    pub total: usize,
    /// The first [`MAX_REGIONS`], in `REGIONS` order.
    pub items: Vec<RegionCompliance>,
}

impl Regions {
    /// Regions dropped to honour the bound.
    pub fn omitted(&self) -> usize {
        self.total - self.items.len()
    }

    /// The JSON of the `regions` object of the placement telemetry.
    pub fn to_json(&self) -> String {
        let mut out = String::new();
        self.write_json(&mut out);
        out
    }

    pub(super) fn write_json(&self, out: &mut String) {
        let mut w = Writer::new(out);
        w.begin_object();
        w.key("total");
        w.usize(self.total);
        w.key("returned");
        w.usize(self.items.len());
        w.key("omitted");
        w.usize(self.omitted());
        w.key("items");
        w.begin_array();
        for item in &self.items {
            w.begin_object();
            w.key("region_name");
            w.string(&item.name);
            w.key("region_type");
            w.string(item.region_type.as_str());
            w.key("member_count");
            w.usize(item.members);
            for (key, value) in [
                ("member_area_dbu2", item.member_area),
                ("available_site_area_dbu2", item.available_site_area),
            ] {
                w.key(key);
                w.int(value);
            }
            w.key("inside_count");
            w.usize(item.inside);
            w.key("outside_count");
            w.usize(item.outside);
            w.key("max_outside_distance_dbu");
            w.int(item.max_outside_distance);
            w.end_object();
        }
        w.end_array();
        w.end_object();
    }
}

impl fmt::Display for Regions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.to_json())
    }
}

/// The region compliance of the placement of `design`: for every region,
/// its movable members, their area, the sites available to them inside it, and how
/// many members lie inside, with the greatest distance of the others.
///
/// A member lies inside when its whole footprint is in the union of the
/// region's rectangles; rectangles are half-open, so one that only shares an
/// edge lies outside at distance zero. An unplaced member is outside.
///
/// # Errors
///
/// As [`super::Model::build`], plus the region membership that does not
/// resolve.
pub fn region_compliance(
    design: &Design,
    technology: &crate::lef::Technology,
) -> Result<Regions, super::LegalizeError> {
    region_compliance_with(design, technology, &design.region_membership()?)
}

/// [`region_compliance`] with the membership already resolved.
pub(crate) fn region_compliance_with(
    design: &Design,
    technology: &crate::lef::Technology,
    membership: &crate::def::RegionMembership,
) -> Result<Regions, super::LegalizeError> {
    let model = Model::build(design, technology)?;
    let regions = Confinement::with(design, membership);
    let owned = owned_intervals(design, &model)?;
    let mut items = Vec::with_capacity(design.regions.len());
    for (index, region) in design.regions.iter().enumerate() {
        let rects = rects(region);
        let mut item = RegionCompliance {
            name: region.name.clone(),
            region_type: region.region_type(),
            members: 0,
            member_area: 0,
            available_site_area: 0,
            inside: 0,
            outside: 0,
            max_outside_distance: 0,
        };
        for &component in &membership.members[index] {
            let placement = &design.components[component].placement;
            if matches!(placement, Placement::Fixed(_) | Placement::Cover(_)) {
                continue;
            }
            item.members += 1;
            let (width, height) = model.cells[component].size;
            item.member_area += i128::from(width) * i128::from(height);
            let position = match placement {
                Placement::Placed(position) => position,
                _ => {
                    item.outside += 1;
                    continue;
                }
            };
            let footprint = model.footprint(component, *position)?;
            if contains(&rects, &footprint) {
                item.inside += 1;
            } else {
                item.outside += 1;
                item.max_outside_distance = item
                    .max_outside_distance
                    .max(exterior_distance(&rects, &footprint));
            }
        }
        for piece in &owned {
            let interval = &piece.interval;
            let sites = match region.region_type() {
                RegionType::Guide if regions.admits_class(None, &piece.owners) => {
                    coverage(&rects, interval)
                        .0
                        .iter()
                        .map(|&(from, until)| until - from)
                        .sum()
                }
                RegionType::Guide => 0,
                _ if regions.admits_class(Some(index), &piece.owners) => interval.sites,
                _ => 0,
            };
            item.available_site_area += i128::from(sites)
                * i128::from(interval.site_width)
                * i128::from(interval.site_height);
        }
        items.push(item);
    }
    let total = items.len();
    items.truncate(MAX_REGIONS);
    Ok(Regions { total, items })
}

/// The free site intervals of the rows, carved by the regions of `design`.
pub(super) fn owned_intervals(
    design: &Design,
    model: &Model<'_>,
) -> Result<Vec<OwnedInterval>, super::LegalizeError> {
    let (obstacles, _) = model.placed_footprints(false)?;
    let free = super::abacus::free_intervals(model, model.takes_sites(&obstacles));
    Ok(carve(&free, design))
}

/// The sites that the movable cells of `design` need, for [`check_capacity`].
pub(super) fn demands(
    design: &Design,
    model: &Model<'_>,
) -> Result<Vec<Demand>, super::LegalizeError> {
    (0..design.components.len())
        .filter(|&index| {
            matches!(
                design.components[index].placement,
                Placement::Placed(_) | Placement::Unplaced
            )
        })
        .map(|index| {
            let (site, sites) = model.movable(index)?;
            Ok(Demand {
                component: index,
                site,
                sites,
            })
        })
        .collect()
}

/// The free site intervals of the rows of `design`, carved by its regions.
///
/// # Errors
///
/// Whatever [`super::Model::build`] cannot read, and a region membership
/// that does not resolve.
pub fn owned_site_intervals(
    design: &Design,
    technology: &crate::lef::Technology,
) -> Result<Vec<OwnedInterval>, LegalizeError> {
    let model = Model::build(design, technology)?;
    design.region_membership()?;
    owned_intervals(design, &model)
}

/// Whether the rows have room for the movable cells of `design`, as
/// [`legalize`](super::legalize) checks before assigning them.
///
/// # Errors
///
/// As [`owned_site_intervals`], a shortfall of sites for a region or for the
/// unconfined cells, and a cell wider than every run of sites it may take.
pub fn check_region_capacity(
    design: &Design,
    technology: &crate::lef::Technology,
) -> Result<(), LegalizeError> {
    let membership = design.region_membership()?;
    RegionSites::build(design, technology)?.check_capacity(&membership)
}

/// A single carving of the physical rows, also used to check their capacity.
pub(crate) struct RegionSites<'a> {
    model: Model<'a>,
    pub(crate) intervals: Vec<OwnedInterval>,
}

impl<'a> RegionSites<'a> {
    pub(crate) fn build(
        design: &'a Design,
        technology: &'a crate::lef::Technology,
    ) -> Result<Self, LegalizeError> {
        Self::from_model(Model::build(design, technology)?)
    }

    /// The rows of the model's design, carved by its regions.
    pub(crate) fn from_model(model: Model<'a>) -> Result<Self, LegalizeError> {
        let intervals = owned_intervals(model.design, &model)?;
        Ok(Self { model, intervals })
    }

    pub(crate) fn check_partial_capacity(
        &self,
        membership: &crate::def::RegionMembership,
    ) -> Result<(), LegalizeError> {
        let model = &self.model;
        if model.partials.iter().any(|cap| cap.capacity < cap.usable) {
            super::partial::check_partial_capacity(
                model,
                &Confinement::with(model.design, membership),
                &demands(model.design, model)?,
                &self.intervals,
            )?;
        }
        Ok(())
    }

    pub(crate) fn caps(&self) -> impl Iterator<Item = (Rect, f64)> + '_ {
        self.model
            .partials
            .iter()
            .filter(|partial| partial.capacity < partial.usable)
            .map(|partial| (partial.rect, partial.fraction.to_f64().value()))
    }

    pub(crate) fn check_capacity(
        &self,
        membership: &crate::def::RegionMembership,
    ) -> Result<(), LegalizeError> {
        let design = self.model.design;
        check_capacity(
            design,
            &self.model,
            &Confinement::with(design, membership),
            &demands(design, &self.model)?,
            &self.intervals,
        )
    }
}
