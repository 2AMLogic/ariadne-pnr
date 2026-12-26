//! Tightness of the placed movable footprints, the empty legal sites of the
//! rows, and the groups: their fill factors and the split of the regular
//! nets over their membership.
use super::geometry::{footprint, Library};
use super::{
    EmptySites, GroupMetrics, Groups, HalfDbu, KeepOuts, MetricsError, NetClass, Tightness,
    MAX_KEEP_OUTS,
};
use crate::def::{Component, Design, Placement};
use crate::lef::Technology;
use crate::legalize::{empty_site_intervals, keep_outs as read_keep_outs, SiteInterval};
use dashu_ratio::RBig;
use std::collections::HashMap;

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
                    "the footprint area or its sum exceeds the signed 128-bit range",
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
            fill: (width > 0 && height > 0).then(|| {
                // The bounding area can exceed i128 even when the footprints fit.
                let bbox_area = RBig::from(width) * RBig::from(height);
                (RBig::from(self.area) / bbox_area).to_f64().value()
            }),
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
/// `None` when the legalizer cannot determine the sites. See the module
/// documentation of [`super`] for the connectivity.
pub(crate) fn empty_sites(
    design: &Design,
    technology: &Technology,
) -> Result<Option<EmptySites>, MetricsError> {
    let Ok(intervals) = empty_site_intervals(design, technology) else {
        return Ok(None);
    };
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
    for_each_edge_contact(&intervals, |a, b| {
        let (root_a, root_b) = (find(&mut parent, a), find(&mut parent, b));
        if root_a != root_b {
            let (keep, moved) = if size[root_a] >= size[root_b] {
                (root_a, root_b)
            } else {
                (root_b, root_a)
            };
            parent[moved] = keep;
            size[keep] += size[moved];
        }
    });
    let mut component_areas = vec![0_i128; count];
    let mut vacant = 0_i128;
    for (index, interval) in intervals.iter().enumerate() {
        let area = site_area(interval)?;
        let total = &mut component_areas[find(&mut parent, index)];
        *total = total.checked_add(area).ok_or_else(overflow)?;
        vacant = vacant.checked_add(area).ok_or_else(overflow)?;
    }
    Ok(Some(EmptySites {
        vacant_area: vacant,
        largest_area: component_areas.into_iter().max().unwrap_or(0),
    }))
}

/// What the placement keep-outs of `design` remove and hit; `None` when
/// the legalizer cannot determine them, as for [`empty_sites`]. The detail
/// keeps the first [`MAX_KEEP_OUTS`] keep-outs; `total` counts them all.
pub(crate) fn keep_outs(design: &Design, technology: &Technology) -> Option<KeepOuts> {
    let found = read_keep_outs(design, technology).ok()?;
    let total = found.items.len();
    let mut items = found.items;
    items.truncate(MAX_KEEP_OUTS);
    Some(KeepOuts {
        removed_area: found.removed_area,
        blockage_area: found.blockage_area,
        halo_area: found.halo_area,
        overlapping_cells: found.overlapping,
        total,
        items,
    })
}

/// Visit runs that share a positive-length edge in either direction.
fn for_each_edge_contact(intervals: &[SiteInterval], mut visit: impl FnMut(usize, usize)) {
    let mut low_edges = Vec::with_capacity(intervals.len());
    let mut high_edges = Vec::with_capacity(intervals.len());
    for swap_axes in [false, true] {
        low_edges.clear();
        high_edges.clear();
        for (index, run) in intervals.iter().enumerate() {
            // The legalizer checked that the ends of the containing row fit.
            let x = (run.x, run.x + run.sites * run.site_width);
            let y = (run.y, run.y + run.site_height);
            let ((low, high), (start, end)) = if swap_axes { (y, x) } else { (x, y) };
            low_edges.push((low, start, end, index));
            high_edges.push((high, start, end, index));
        }
        low_edges.sort_unstable();
        high_edges.sort_unstable();

        // At a shared line, spans on each side are disjoint because the
        // rows have disjoint interiors. Advance past the edge that ends first.
        let (mut low, mut high) = (0, 0);
        while let (Some(&(a_line, a_start, a_end, a)), Some(&(b_line, b_start, b_end, b))) =
            (low_edges.get(low), high_edges.get(high))
        {
            if a_line == b_line && a_start < b_end && b_start < a_end {
                visit(a, b);
            }
            if (a_line, a_end) <= (b_line, b_end) {
                low += 1;
            } else {
                high += 1;
            }
        }
    }
}

fn overflow() -> MetricsError {
    MetricsError::single(
        super::Code::Overflow,
        "empty sites",
        "an empty site area exceeds the signed 128-bit range",
    )
}

fn site_area(interval: &SiteInterval) -> Result<i128, MetricsError> {
    i128::from(interval.sites)
        .checked_mul(i128::from(interval.site_width))
        .and_then(|area| area.checked_mul(i128::from(interval.site_height)))
        .ok_or_else(overflow)
}

/// The fill factor of every group of `members`, in their order: the groups
/// without a `REGION` in `GROUPS` order, as [`Design::unbound_groups`]
/// resolves them.
pub(crate) fn groups(
    members: &[crate::def::Members<'_>],
    library: &Library<'_>,
) -> Result<Groups, MetricsError> {
    let mut items = Vec::with_capacity(members.len());
    for members in members {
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
