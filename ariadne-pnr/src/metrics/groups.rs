//! Tightness of the placed movable footprints, the empty legal sites of the
//! rows, and the groups: their fill factors and the split of the regular
//! nets over their membership.
use super::geometry::{footprint, Library};
use super::{EmptySites, GroupMetrics, Groups, HalfDbu, MetricsError, NetClass, Tightness};
use crate::def::{Component, Design, Placement};
use crate::lef::Technology;
use crate::legalize::{empty_site_intervals, SiteInterval};
use std::collections::{BTreeMap, HashMap};

/// The eligible groups of each component, by name: its indices into the
/// design's groups without a `REGION`, in `GROUPS` order. The placer's
/// cohesion term reads the same membership through
/// [`Design::unbound_groups`](crate::def::Design::unbound_groups).
pub(crate) type Membership<'a> = HashMap<&'a str, Vec<usize>>;

/// The membership of the resolved `groups`.
pub(crate) fn membership<'a>(groups: &[crate::def::Members<'a>]) -> Membership<'a> {
    let mut membership = Membership::default();
    for (index, members) in groups.iter().enumerate() {
        for component in &members.components {
            membership
                .entry(component.name.as_str())
                .or_default()
                .push(index);
        }
    }
    membership
}

/// The class of a regular net from the groups of its endpoints, each a
/// component's groups or `None` for a top-level pin; see the schema in the
/// module documentation of [`super`].
pub(crate) fn classify(endpoints: &[Option<&[usize]>]) -> NetClass {
    let mut touches = false;
    let mut components_only = true;
    let mut shared: Option<Vec<usize>> = None;
    for groups in endpoints {
        match groups {
            None => components_only = false,
            Some(groups) => {
                touches |= !groups.is_empty();
                shared = Some(match shared {
                    None => groups.to_vec(),
                    Some(so_far) => so_far
                        .iter()
                        .copied()
                        .filter(|group| groups.contains(group))
                        .collect(),
                });
            }
        }
    }
    if components_only && shared.is_some_and(|groups| !groups.is_empty()) {
        NetClass::IntraGroup
    } else if touches {
        NetClass::CrossBoundary
    } else {
        NetClass::Ungrouped
    }
}

/// The enclosing rectangle of placed movable footprints and their summed
/// area, each footprint counted in full wherever it lies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Enclosure {
    low: (i128, i128),
    high: (i128, i128),
    area: i128,
}

impl Enclosure {
    /// The enclosure of the `PLACED` components among `components` of a
    /// known macro; `None` without any.
    pub(crate) fn of<'a>(
        components: impl IntoIterator<Item = &'a Component>,
        library: &Library<'_>,
    ) -> Result<Option<Self>, MetricsError> {
        let mut enclosure: Option<Self> = None;
        for component in components {
            let Placement::Placed(position) = component.placement else {
                continue;
            };
            let Some(macro_) = library.macros.get(component.model.as_str()) else {
                continue; // The macro's defect is already reported.
            };
            let [low, high] = footprint(position.location, position.orientation, macro_.size);
            let overflow = || {
                MetricsError::single(
                    super::Code::Overflow,
                    &component.name,
                    "the footprint area or the enclosing rectangle exceeds the signed 128-bit range",
                )
            };
            let area = (high.0 - low.0)
                .checked_mul(high.1 - low.1)
                .ok_or_else(overflow)?;
            enclosure = Some(match enclosure {
                None => Self { low, high, area },
                Some(mut that) => {
                    that.low = (that.low.0.min(low.0), that.low.1.min(low.1));
                    that.high = (that.high.0.max(high.0), that.high.1.max(high.1));
                    that.area = that.area.checked_add(area).ok_or_else(overflow)?;
                    that
                }
            });
        }
        Ok(enclosure)
    }

    /// The tightness of the enclosure: the footprint area over the area of
    /// the box, `None` for a box without area.
    pub(crate) fn tightness(&self) -> Tightness {
        let (width, height) = (self.high.0 - self.low.0, self.high.1 - self.low.1);
        Tightness {
            footprint_area: self.area,
            bbox: Some([
                HalfDbu::from(self.low.0),
                HalfDbu::from(self.low.1),
                HalfDbu::from(self.high.0),
                HalfDbu::from(self.high.1),
            ]),
            fill: (width > 0 && height > 0).then(|| self.area as f64 / (width * height) as f64),
        }
    }
}

/// The tightness of every placed movable component; see
/// [`Enclosure::tightness`]. Without one, the box is `None`, the area zero
/// and the fill `None`.
pub(crate) fn tightness(design: &Design, library: &Library<'_>) -> Result<Tightness, MetricsError> {
    Ok(Enclosure::of(&design.components, library)?
        .map_or(Tightness::EMPTY, |enclosure| enclosure.tightness()))
}

/// The empty legal sites of `design`, connected through shared edges;
/// `None` when the legalizer cannot read the rows, the die or the
/// components, so the sites are undefined. See the module documentation of
/// [`super`] for the connectivity.
pub(crate) fn empty_sites(
    design: &Design,
    technology: &Technology,
) -> Result<Option<EmptySites>, MetricsError> {
    let Ok(intervals) = empty_site_intervals(design, technology) else {
        return Ok(None);
    };
    let areas: Vec<i128> = intervals.iter().map(site_area).collect::<Result<_, _>>()?;
    let count = intervals.len();
    // Union-find over the runs, by size with path halving.
    let mut parent: Vec<usize> = (0..count).collect();
    let mut size = vec![1_usize; count];
    let find = |parent: &mut [usize], mut at: usize| {
        while parent[at] != at {
            parent[at] = parent[parent[at]];
            at = parent[at];
        }
        at
    };
    // The runs of each band, by the band's lower y and then its height;
    // within a band they follow each other along x.
    let mut bands: BTreeMap<(i64, i64), Vec<usize>> = BTreeMap::new();
    for (index, interval) in intervals.iter().enumerate() {
        bands
            .entry((interval.y, interval.site_height))
            .or_default()
            .push(index);
    }
    for (&(y, height), below) in &bands {
        // Each band that starts directly above, whatever its height; a
        // band's runs are disjoint and sorted along x.
        for (_, above) in bands.range((y + height, i64::MIN)..=(y + height, i64::MAX)) {
            let (mut a, mut b) = (0, 0);
            while a < below.len() && b < above.len() {
                let (low, high) = (below[a], above[b]);
                let ((x0, x1), (x0_above, x1_above)) =
                    (span(&intervals[low]), span(&intervals[high]));
                if x0 < x1_above && x0_above < x1 {
                    let (root_low, root_high) = (find(&mut parent, low), find(&mut parent, high));
                    if root_low != root_high {
                        let (keep, moved) = if size[root_low] >= size[root_high] {
                            (root_low, root_high)
                        } else {
                            (root_high, root_low)
                        };
                        parent[moved] = keep;
                        size[keep] += size[moved];
                    }
                }
                // A run that ends first meets no later run of the other band.
                if x1 <= x1_above {
                    a += 1;
                } else {
                    b += 1;
                }
            }
        }
    }
    let mut component: HashMap<usize, i128> = HashMap::new();
    let mut vacant = 0_i128;
    for (index, &area) in areas.iter().enumerate() {
        let root = find(&mut parent, index);
        let total = component.entry(root).or_insert(0);
        *total = total.checked_add(area).ok_or_else(overflow)?;
        vacant = vacant.checked_add(area).ok_or_else(overflow)?;
    }
    Ok(Some(EmptySites {
        vacant_area: vacant,
        largest_area: component.values().copied().max().unwrap_or(0),
    }))
}

fn overflow() -> MetricsError {
    MetricsError::single(
        super::Code::Overflow,
        "empty sites",
        "an empty site area exceeds the signed 128-bit range",
    )
}

fn span(interval: &SiteInterval) -> (i64, i64) {
    (
        interval.x,
        interval.x + interval.sites * interval.site_width,
    )
}

fn site_area(interval: &SiteInterval) -> Result<i128, MetricsError> {
    i128::from(interval.sites)
        .checked_mul(i128::from(interval.site_width))
        .and_then(|area| area.checked_mul(i128::from(interval.site_height)))
        .ok_or_else(overflow)
}

/// The fill factor of every group without a `REGION`, in `GROUPS` order.
pub(crate) fn groups(design: &Design, library: &Library<'_>) -> Result<Groups, MetricsError> {
    let mut items = Vec::with_capacity(design.groups.len());
    for members in design.unbound_groups() {
        let enclosure = Enclosure::of(members.components.iter().copied(), library)?;
        let (footprint_area, bbox, fill) = match enclosure {
            Some(enclosure) => {
                let tightness = enclosure.tightness();
                (tightness.footprint_area, tightness.bbox, tightness.fill)
            }
            None => (0, None, None),
        };
        items.push(GroupMetrics {
            name: members.group.name.clone(),
            members: members.components.len(),
            movable: members
                .components
                .iter()
                .filter(|component| matches!(component.placement, Placement::Placed(_)))
                .count(),
            footprint_area,
            bbox,
            fill,
        });
    }
    let defined: Vec<f64> = items.iter().filter_map(|group| group.fill).collect();
    let mean_fill =
        (!defined.is_empty()).then(|| defined.iter().sum::<f64>() / defined.len() as f64);
    Ok(Groups {
        total: items.len(),
        mean_fill,
        split: Default::default(),
        items,
    })
}

impl Groups {
    /// The `top_groups` least compact groups: by fill ascending, a group
    /// without a fill last, ties by ascending name. The aggregates over
    /// every group stay as they are.
    pub(crate) fn truncate(&mut self, top_groups: usize) {
        self.items.sort_by(|a, b| {
            a.fill
                .unwrap_or(f64::INFINITY)
                .partial_cmp(&b.fill.unwrap_or(f64::INFINITY))
                .expect("a fill is finite or the infinity of an undefined one")
                .then_with(|| a.name.cmp(&b.name))
        });
        self.items.truncate(top_groups);
    }
}
