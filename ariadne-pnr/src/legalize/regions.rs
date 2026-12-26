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

/// A free site interval and the regions whose rectangles contain every one
/// of its sites, as indices into `Design::regions` in increasing order.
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
    /// `owners` contain: a confined cell only inside its own region, and an
    /// unconfined cell in none that a fence owns.
    pub fn admits(&self, component: usize, owners: &[usize]) -> bool {
        match self.confined[component] {
            Some(region) => owners.contains(&region),
            None => !owners.iter().any(|&region| self.exclusive[region]),
        }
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

/// Splits the free site intervals of the rows where the ownership of the
/// sites changes, and drops the sites that a fence partly covers, which no
/// cell can occupy: a member would not lie inside it and any other cell
/// would overlap it. A site lies in a region when a rectangle of the region
/// contains it; the interval that holds it is cut at every rectangle edge
/// the sites meet, and each piece is owned by the regions that contain all
/// of it. A region that cuts a row across its height, or a site across its
/// width, owns no site there.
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
            y,
            sites,
            site_width,
            site_height,
            ..
        } = *interval;
        let (width, height) = (i128::from(site_width), i128::from(site_height));
        let top = i128::from(y) + height;
        // Site offsets from the start of the interval.
        let mut cuts = vec![0_i64, sites];
        let mut inside: Vec<(i64, i64, usize)> = Vec::new();
        let mut blocked: Vec<(i64, i64)> = Vec::new();
        for &(index, ref rects, fence) in regions.iter() {
            for rect in rects {
                if rect.is_empty()
                    || i128::from(rect.y1) <= i128::from(y)
                    || top <= i128::from(rect.y0)
                    || i128::from(rect.x1) <= i128::from(x)
                    || i128::from(x) + i128::from(sites) * width <= i128::from(rect.x0)
                {
                    continue;
                }
                let from = i128::from(rect.x0) - i128::from(x);
                let until = i128::from(rect.x1) - i128::from(x);
                let meets = (
                    floor_site(from, width).clamp(0, sites),
                    ceil_site(until, width).clamp(0, sites),
                );
                // A rectangle that spans the row's height contains whole
                // sites; one that cuts across it meets them all in part.
                let whole = if rect.y0 <= y && top <= i128::from(rect.y1) {
                    let first = ceil_site(from, width).max(0);
                    (first, (floor_site(until, width) - 1 + 1).max(first))
                } else {
                    (0, 0)
                };
                let partial: [(i64, i64); 2] = if whole.0 < whole.1 {
                    [(meets.0, whole.0), (whole.1, meets.1)]
                } else {
                    [(meets.0, meets.1), (0, 0)]
                };
                if whole.0 < whole.1 {
                    inside.push((whole.0, whole.1, index));
                    cuts.extend([whole.0, whole.1]);
                }
                if fence {
                    for piece in partial {
                        if piece.0 < piece.1 {
                            blocked.push(piece);
                            cuts.extend([piece.0, piece.1]);
                        }
                    }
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

/// Whether the rows have room for the movable cells: in the intervals open
/// to unconfined cells, and in those of each confining region for its
/// members. The first shortfall is the error, by site, then by region.
pub(super) fn check_capacity(
    design: &Design,
    model: &Model<'_>,
    regions: &Confinement,
    demands: &[Demand],
    owned: &[OwnedInterval],
) -> Result<(), super::LegalizeError> {
    use super::LegalizeError;
    let mut open_required = vec![0_i64; model.sites.len()];
    let mut open_available = vec![0_i64; model.sites.len()];
    let mut region_required = vec![vec![0_i64; model.sites.len()]; design.regions.len()];
    let mut region_available = vec![vec![0_i64; model.sites.len()]; design.regions.len()];
    for demand in demands {
        let add = |total: &mut i64| *total = total.saturating_add(demand.sites);
        match regions.confined[demand.component] {
            Some(region) => add(&mut region_required[region][demand.site]),
            None => add(&mut open_required[demand.site]),
        }
    }
    for piece in owned {
        let site = model.rows[piece.interval.row].site;
        if !piece.owners.iter().any(|&region| regions.exclusive[region]) {
            open_available[site] = open_available[site].saturating_add(piece.interval.sites);
        }
        for &region in &piece.owners {
            let total = &mut region_available[region][site];
            *total = total.saturating_add(piece.interval.sites);
        }
    }
    if let Some(site) =
        (0..model.sites.len()).find(|&site| open_required[site] > open_available[site])
    {
        return Err(LegalizeError::InsufficientCapacity {
            site: model.site_names[site].to_owned(),
            required: open_required[site],
            available: open_available[site],
        });
    }
    for (region, required) in region_required.iter().enumerate() {
        if let Some(site) =
            (0..model.sites.len()).find(|&site| required[site] > region_available[region][site])
        {
            return Err(LegalizeError::InsufficientRegionCapacity {
                region: design.regions[region].name.clone(),
                site: model.site_names[site].to_owned(),
                required: required[site],
                available: region_available[region][site],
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
    let model = Model::build(design, technology)?;
    let membership = design.region_membership()?;
    let regions = Confinement::with(design, &membership);
    let owned = owned_intervals(design, &model, &regions)?;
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
            let inside = if region.region_type() == RegionType::Guide {
                // A guide owns no interval: its free sites are those inside it.
                let free = Rect {
                    x0: interval.x,
                    y0: interval.y,
                    x1: interval.x + interval.sites * interval.site_width,
                    y1: interval.y + interval.site_height,
                };
                contains(&rects, &free)
            } else {
                piece.owners.contains(&index)
            };
            if inside {
                item.available_site_area += i128::from(interval.sites)
                    * i128::from(interval.site_width)
                    * i128::from(interval.site_height);
            }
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
    regions: &Confinement,
) -> Result<Vec<OwnedInterval>, super::LegalizeError> {
    let _ = regions;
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
    let membership = design.region_membership()?;
    let confinement = Confinement::with(design, &membership);
    owned_intervals(design, &model, &confinement)
}

/// Whether the rows have room for the movable cells of `design`, as
/// [`legalize`](super::legalize) checks before assigning them.
///
/// # Errors
///
/// As [`owned_site_intervals`], and the capacity errors of
/// [`check_capacity`].
pub fn check_region_capacity(
    design: &Design,
    technology: &crate::lef::Technology,
) -> Result<(), LegalizeError> {
    let model = Model::build(design, technology)?;
    let membership = design.region_membership()?;
    let confinement = Confinement::with(design, &membership);
    let owned = owned_intervals(design, &model, &confinement)?;
    check_capacity(
        design,
        &model,
        &confinement,
        &demands(design, &model)?,
        &owned,
    )
}
