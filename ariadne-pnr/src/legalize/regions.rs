//! Regions in the rows: which cells each free site interval takes, from the
//! fences and inclusive regions of the design, the capacity of a region for
//! its members, and how a placement complies with the regions. The
//! documentation of [`super`] states the model and its sources.
use super::{LegalizeError, Model, Rect, SiteInterval};
use crate::def::{Design, Placement, Region, RegionType};
use crate::geometry::Dbu;
use crate::metrics::json::Writer;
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
    region
        .rects
        .iter()
        .map(|&[(ax, ay), (bx, by)]| Rect {
            x0: ax.min(bx),
            y0: ay.min(by),
            x1: ax.max(bx),
            y1: ay.max(by),
        })
        .collect()
}

/// The number of sites of width `width` from the start of the interval to
/// `offset`, rounded down.
fn floor_site(offset: i128, width: i128) -> i64 {
    offset.div_euclid(width) as i64
}

/// As [`floor_site`], rounded up.
fn ceil_site(offset: i128, width: i128) -> i64 {
    -(-offset).div_euclid(width) as i64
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
    let meets = join(
        near.iter()
            .map(|rect| {
                (
                    floor_site(offset(rect.x0), width).clamp(0, sites),
                    ceil_site(offset(rect.x1), width).clamp(0, sites),
                )
            })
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
            .map(|(from, until)| {
                (
                    ceil_site(from, width).max(0),
                    floor_site(until, width).min(sites),
                )
            })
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
        cuts.retain(|&cut| (0..=sites).contains(&cut));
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

/// Whether the rows have room for the movable cells: in the sites open to
/// unconfined cells, and in those of each confining region for its members;
/// and, where a region constrains the rows, whether each cell has a run of
/// sites as wide as it is. A shortfall in number comes first, by site, then
/// by region; then the first cell, in `demands` order, too wide for its runs.
pub(super) fn check_capacity(
    design: &Design,
    model: &Model<'_>,
    regions: &Confinement,
    demands: &[Demand],
    owned: &[OwnedInterval],
) -> Result<(), super::LegalizeError> {
    use super::LegalizeError;
    // Per class, unconfined first: per site, the sites needed, those the
    // runs hold and the widest run.
    let classes = 1 + design.regions.len();
    let class = |region: Option<usize>| region.map_or(0, |region| region + 1);
    let none = vec![0_i64; model.sites.len()];
    let mut required = vec![none.clone(); classes];
    let mut available = vec![none.clone(); classes];
    let mut widest = vec![none; classes];
    for demand in demands {
        let total = &mut required[class(regions.confined[demand.component])][demand.site];
        *total = total.saturating_add(demand.sites);
    }
    for index in 0..classes {
        if required[index].iter().all(|&sites| sites == 0) {
            continue;
        }
        for run in regions.runs(owned, index.checked_sub(1)) {
            let site = model.rows[run.row].site;
            available[index][site] = available[index][site].saturating_add(run.sites);
            widest[index][site] = widest[index][site].max(run.sites);
        }
    }
    for index in 0..classes {
        if let Some(site) =
            (0..model.sites.len()).find(|&site| required[index][site] > available[index][site])
        {
            let (site_name, required, available) = (
                model.site_names[site].to_owned(),
                required[index][site],
                available[index][site],
            );
            return Err(match index.checked_sub(1) {
                Some(region) => LegalizeError::InsufficientRegionCapacity {
                    region: design.regions[region].name.clone(),
                    site: site_name,
                    required,
                    available,
                },
                None => LegalizeError::InsufficientCapacity {
                    site: site_name,
                    required,
                    available,
                },
            });
        }
    }
    // Without a fence or a member, fragmentation is left to the assignment.
    if !regions.constrains() {
        return Ok(());
    }
    for demand in demands {
        let region = regions.confined[demand.component];
        let available = widest[class(region)][demand.site];
        if demand.sites <= available {
            continue;
        }
        let component = design.components[demand.component].name.clone();
        return Err(match region {
            Some(region) => LegalizeError::RegionTooNarrow {
                component,
                region: design.regions[region].name.clone(),
                site: model.site_names[demand.site].to_owned(),
                required: demand.sites,
                available,
            },
            None => LegalizeError::Unassigned { component },
        });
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

/// Whether the half-open rectangles share area.
pub(super) fn overlaps(a: &Rect, b: &Rect) -> bool {
    a.x0 < b.x1 && b.x0 < a.x1 && a.y0 < b.y1 && b.y0 < a.y1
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
            (dx * dx + dy * dy).isqrt()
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
    /// The area of the free row sites inside the region, in square DEF DBU.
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
/// its movable members, their area, the free row sites inside it, and how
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
            let sites = if region.region_type() == RegionType::Guide {
                // A guide owns no interval: its free sites are those inside it.
                coverage(&rects, interval)
                    .0
                    .iter()
                    .map(|&(from, until)| until - from)
                    .sum()
            } else if regions.admits_class(Some(index), &piece.owners) {
                interval.sites
            } else {
                0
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
    let mut obstacles = Vec::new();
    for (index, component) in design.components.iter().enumerate() {
        if let Placement::Fixed(position) | Placement::Cover(position) = component.placement {
            obstacles.push(model.footprint(index, position)?);
        }
    }
    let free = super::abacus::free_intervals(model, &obstacles);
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
    check_region_capacity_with(design, technology, &design.region_membership()?)
}

/// [`check_region_capacity`] with the membership already resolved.
pub(crate) fn check_region_capacity_with(
    design: &Design,
    technology: &crate::lef::Technology,
    membership: &crate::def::RegionMembership,
) -> Result<(), LegalizeError> {
    let model = Model::build(design, technology)?;
    let confinement = Confinement::with(design, membership);
    let owned = owned_intervals(design, &model)?;
    check_capacity(
        design,
        &model,
        &confinement,
        &demands(design, &model)?,
        &owned,
    )
}
