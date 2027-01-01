//! Width-dependent clearance of proposed same-net fills. Check the selected
//! routes, fixed geometry and all candidate rectangles in one snapshot. A
//! component's bounding box gives a conservative width for a compound
//! conductor, just as it does for a compound via pad.

use super::{
    gap, gap_covered, rect_width, union_bounds, Bins, Inputs, LayerRect, Rect, RoutingSpacing,
};
use crate::route::area::Shape;
use crate::route::detailed::{DetailedError, Gap, NotchFill, SpacingCheck};
use std::collections::{BTreeMap, BTreeSet};

type Metal<Owner> = (Option<Owner>, LayerRect);

fn probe(remaining: &mut usize) -> Result<(), DetailedError> {
    *remaining = remaining
        .checked_sub(1)
        .ok_or(DetailedError::TooManySpacingChecks)?;
    Ok(())
}

/// Connected metal on one layer. Only the filled components need a new
/// clearance check, but the width on either side sets the spacing.
struct Component {
    members: Vec<usize>,
    width: i128,
}

fn components<Owner: Eq + Copy>(
    metal: &[Metal<Owner>],
    bins: &Bins,
    remaining: &mut usize,
) -> Result<(Vec<usize>, Vec<Component>), DetailedError> {
    let mut group = vec![usize::MAX; metal.len()];
    let mut components = Vec::new();
    for start in 0..metal.len() {
        if group[start] != usize::MAX {
            continue;
        }
        let id = components.len();
        group[start] = id;
        let (owner, first) = metal[start];
        let mut bounds = first.rect;
        let mut width = first.rule_width;
        let mut members = vec![start];
        let mut next = 0;
        // Unowned obstacles retain their declared width.
        while owner.is_some() && next < members.len() {
            let shape = &metal[members[next]].1;
            next += 1;
            for i in bins.near(shape, 0) {
                probe(remaining)?;
                let (other_owner, other) = &metal[i];
                if group[i] == usize::MAX
                    && owner == *other_owner
                    && crate::check::wiring::metal_contact(&shape.rect, &other.rect)
                {
                    group[i] = id;
                    bounds = union_bounds(bounds, other.rect);
                    width = width.max(other.rule_width);
                    members.push(i);
                }
            }
        }
        components.push(Component {
            members,
            width: width.max(rect_width(bounds)),
        });
    }
    Ok((group, components))
}

/// Can the component keep its fills? Test the clearance from each real edge
/// of the joined metal, including the original pads. For gaps on the same
/// net, the opening must actually be covered by that component.
struct Field<Owner> {
    metal: Vec<Metal<Owner>>,
    bins: Bins,
    group: Vec<usize>,
    components: Vec<Component>,
    first_selected: usize,
    first_fill: usize,
}

impl<Owner: Eq + Copy> Field<Owner> {
    fn new(
        metal: Vec<Metal<Owner>>,
        first_selected: usize,
        first_fill: usize,
        radii: &[i128],
        remaining: &mut usize,
    ) -> Result<Self, DetailedError> {
        let bins = Bins::new(metal.iter().map(|(_, s)| s.extent()), radii)
            .map_err(|_| DetailedError::TooManySpacingChecks)?;
        let (group, components) = components(&metal, &bins, remaining)?;
        Ok(Self {
            metal,
            bins,
            group,
            components,
            first_selected,
            first_fill,
        })
    }

    fn clear(
        &self,
        id: usize,
        rule: &RoutingSpacing,
        remaining: &mut usize,
    ) -> Result<bool, DetailedError> {
        let component = &self.components[id];
        for &i in &component.members {
            let (net, shape) = self.metal[i];
            let mut seen = BTreeSet::new();
            for j in self.bins.near(&shape, rule.radius()) {
                probe(remaining)?;
                if !seen.insert(j) {
                    continue;
                }
                let (other_net, other) = self.metal[j];
                let (dx, dy) = gap(&shape.rect, &other.rect);
                let original = rule.between(&shape, &other);
                let joined =
                    rule.between_widths(component.width, self.components[self.group[j]].width);
                let spacing = original.max(joined);
                // A zero spacing still forbids contact between different nets.
                let least = spacing.max(i128::from(net != other_net));
                if dx >= least || dy >= least {
                    continue;
                }
                // An unchanged pair of original shapes was checked when the
                // moves were selected. Only new metal or a higher tier can
                // introduce a spacing violation.
                if i < self.first_fill && j < self.first_fill && spacing == original {
                    continue;
                }
                if net != other_net || id != self.group[j] {
                    return Ok(false);
                }
                if dx <= 0 && dy <= 0 {
                    continue;
                }
                let both_new = i >= self.first_selected && j >= self.first_selected;
                let allowed = |k: usize| {
                    (self.group[k] == id && (!both_new || k >= self.first_selected))
                        .then(|| self.metal[k].1.rect)
                };
                if !gap_covered(&shape, &other.rect, &self.bins, allowed, remaining)? {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }
}

pub(super) fn check(
    inputs: &Inputs,
    obstacles: &[Metal<&str>],
    selected: &[Metal<&str>],
    candidates: BTreeMap<NotchFill, Vec<Gap>>,
    result: &mut SpacingCheck,
    remaining: &mut usize,
) -> Result<(), DetailedError> {
    let layers: BTreeSet<_> = candidates.keys().map(|fill| fill.layer).collect();
    let affected = |(_, shape): &&Metal<&str>| layers.contains(&shape.layer);
    let mut metal: Vec<_> = obstacles.iter().filter(affected).copied().collect();
    let first_selected = metal.len();
    metal.extend(selected.iter().filter(affected).copied());
    let first_fill = metal.len();
    metal.extend(candidates.keys().map(|fill| {
        (
            Some(inputs.nets[fill.net].name.as_str()),
            LayerRect::new(fill.layer, fill.rect),
        )
    }));
    let radii: Vec<_> = inputs
        .routing_spacing
        .iter()
        .map(|(_, rule)| rule.radius())
        .collect();
    let field = Field::new(metal, first_selected, first_fill, &radii, remaining)?;
    let mut checked = vec![None; field.components.len()];
    for (i, (fill, gaps)) in candidates.into_iter().enumerate() {
        let id = field.group[first_fill + i];
        let clear = match checked[id] {
            Some(clear) => clear,
            None => *checked[id].insert(field.clear(
                id,
                &inputs.routing_spacing[fill.layer].1,
                remaining,
            )?),
        };
        if clear {
            result.fills.push(fill);
        } else {
            // Reject all fills on a failing piece, so removing one cannot
            // expose a gap that another accepted fill relied on it to close.
            result.gaps.extend(gaps);
        }
    }
    Ok(())
}

/// Recheck accepted notches on this layer before a minimum-area patch is
/// committed. The area index contains all earlier patches. Only layers with
/// width-dependent spacing need this check beyond the ordinary patch rules.
pub(in crate::route) fn area_patch_clear(
    shapes: &[Shape],
    first_routed: usize,
    fills: &[(usize, Rect)],
    patch: Shape,
    spacing: &RoutingSpacing,
    remaining: &mut usize,
) -> bool {
    let Some(left) = remaining.checked_sub(shapes.len() + fills.len()) else {
        *remaining = 0;
        return false;
    };
    *remaining = left;
    let on_layer = |shapes: &[Shape], metal: &mut Vec<_>| {
        metal.extend(
            shapes
                .iter()
                .filter(|s| s.layer == patch.layer)
                .map(|s| (s.net, LayerRect::new(0, s.rect).with_width(s.rule_width))),
        );
    };
    let mut metal = Vec::new();
    on_layer(&shapes[..first_routed], &mut metal);
    let first_selected = metal.len();
    on_layer(&shapes[first_routed..], &mut metal);
    let first_fill = metal.len();
    metal.extend(
        fills
            .iter()
            .map(|&(net, rect)| (Some(net), LayerRect::new(0, rect))),
    );
    metal.push((patch.net, LayerRect::new(0, patch.rect)));
    let Ok(field) = Field::new(
        metal,
        first_selected,
        first_fill,
        &[spacing.radius()],
        remaining,
    ) else {
        return false;
    };
    let groups: BTreeSet<_> = field.group[first_fill..first_fill + fills.len()]
        .iter()
        .copied()
        .collect();
    groups
        .into_iter()
        .all(|id| field.clear(id, spacing, remaining) == Ok(true))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn later_area_patches_preserve_clearance_to_joined_metal() {
        let rect = |x0, x1| [x0, 0, x1, 800];
        let shape = |net, rect| Shape {
            layer: 1,
            rect,
            rule_width: rect_width(rect),
            net: Some(net),
        };
        let fill = rect(40, 300);
        let metal = [
            shape(0, rect(0, 40)),
            shape(0, fill),
            shape(0, rect(300, 340)),
        ];
        let rule = RoutingSpacing {
            baseline: 320,
            increases: vec![(300, 560)],
            ..RoutingSpacing::default()
        };
        let clear = |rule, x: i128, width: i128| {
            area_patch_clear(
                &metal,
                0,
                &[(0, fill)],
                shape(1, rect(x, x + width)),
                rule,
                &mut super::super::MAX_SHAPE_PROBES.clone(),
            )
        };
        assert!(!clear(&rule, 899, 40));
        assert!(clear(&rule, 900, 40));
        // Only the joined 170-DBU conductor matches. The later patch is
        // wider than the upper bound, and each piece alone is narrower.
        let bounded = RoutingSpacing {
            baseline: 320,
            ranges: vec![crate::lef::SpacingRange {
                distance: 280,
                min_width: 150,
                max_width: 200,
            }],
            ..RoutingSpacing::default()
        };
        assert!(!clear(&bounded, 899, 800));
        assert!(clear(&bounded, 900, 800));
    }

    #[test]
    fn a_zero_spacing_still_forbids_contact_with_another_net() {
        let shape = |net, rect| Shape {
            layer: 1,
            rect,
            rule_width: rect_width(rect),
            net: Some(net),
        };
        let fill = [40, 0, 300, 800];
        let metal = [
            shape(0, [0, 0, 40, 800]),
            shape(0, fill),
            shape(0, [300, 0, 340, 800]),
        ];
        // No width here is in the range, so it asks for no distance.
        let rule = RoutingSpacing {
            ranges: vec![crate::lef::SpacingRange {
                distance: 280,
                min_width: 300,
                max_width: 320,
            }],
            ..RoutingSpacing::default()
        };
        // Against the right edge of the joined metal, then its corner.
        for (x, y, clear) in [
            (340, 0, false),
            (340, 800, false),
            (341, 0, true),
            (341, 801, true),
        ] {
            assert_eq!(
                area_patch_clear(
                    &metal,
                    0,
                    &[(0, fill)],
                    shape(1, [x, y, x + 800, y + 800]),
                    &rule,
                    &mut super::super::MAX_SHAPE_PROBES.clone(),
                ),
                clear,
                "at ({x}, {y})"
            );
        }
    }
}
