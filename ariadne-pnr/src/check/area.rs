//! The minimum `AREA` rule of a routing layer (*LEF/DEF 5.8 Language
//! Reference*, “Layer (Routing)”): a connected piece of metal must cover at
//! least that area. `def_geometry` reports the pieces below it and the
//! router patches the ones it draws, so both measure with this module.
//!
//! A piece is the rectangles of one net on one layer that overlap or share an
//! edge of positive length, and its area is that of their union: overlaps
//! count once and a bounding box counts nothing. Rectangles are
//! `[x0, y0, x1, y1]` in twice the database units, so an area is in quarters
//! of a square database unit.

use crate::geometry::DbuScale;

type Rect = [i128; 4];

/// The least area of a piece, in quarters of a square DEF database unit, for
/// an `area` in square LEF database units. An area with no exact value in the
/// DEF's units is rounded up, the strict side.
pub(crate) fn required(area: i64, lef: DbuScale, def: DbuScale) -> i128 {
    let (lef, def) = (
        i128::from(lef.dbu_per_micron()),
        i128::from(def.dbu_per_micron()),
    );
    let square = lef.saturating_mul(lef);
    let scaled = (4 * i128::from(area))
        .saturating_mul(def)
        .saturating_mul(def);
    scaled / square + i128::from(scaled % square != 0)
}

fn size([x0, y0, x1, y1]: Rect) -> i128 {
    (x1 - x0).max(0).saturating_mul((y1 - y0).max(0))
}

/// The area of the union of `rects`, or `None` when it is at least `enough`.
pub(crate) fn union_below(rects: &[Rect], enough: i128) -> Option<i128> {
    if enough <= 0 || rects.iter().any(|&r| size(r) >= enough) {
        return None;
    }
    let mut xs: Vec<i128> = rects.iter().flat_map(|r| [r[0], r[2]]).collect();
    xs.sort_unstable();
    xs.dedup();
    let mut by_y: Vec<&Rect> = rects.iter().collect();
    by_y.sort_unstable_by_key(|r| (r[1], r[3]));
    let mut total: i128 = 0;
    for slab in xs.windows(2) {
        let (mut height, mut top) = (0i128, i128::MIN);
        for r in by_y.iter().filter(|r| r[0] <= slab[0] && r[2] >= slab[1]) {
            if r[3] > top {
                height += r[3] - r[1].max(top);
                top = r[3];
            }
        }
        total = total.saturating_add((slab[1] - slab[0]).saturating_mul(height));
        if total >= enough {
            return None;
        }
    }
    Some(total)
}

/// The area of the union of `rects`.
pub(crate) fn union_area(rects: &[Rect]) -> i128 {
    union_below(rects, i128::MAX).unwrap_or(i128::MAX)
}

/// The area of the union of `rects` and the length of its boundary, holes
/// included. The sweep looks at the rectangles over each slab alone.
pub(crate) fn area_and_perimeter(rects: &[Rect]) -> (i128, i128) {
    let mut xs: Vec<i128> = rects.iter().flat_map(|r| [r[0], r[2]]).collect();
    xs.sort_unstable();
    xs.dedup();
    let mut by_x: Vec<&Rect> = rects.iter().collect();
    by_x.sort_unstable_by_key(|r| r[0]);
    let mut waiting = by_x.into_iter().peekable();
    // The rectangles over the slab, in order of their lower edge.
    let mut active: Vec<&Rect> = Vec::new();
    let (mut area, mut perimeter) = (0, 0);
    // The covered y intervals of the slab to the left.
    let mut before: Vec<(i128, i128)> = Vec::new();
    for slab in xs.windows(2) {
        active.retain(|r| r[2] > slab[0]);
        while let Some(r) = waiting.next_if(|r| r[0] <= slab[0]) {
            let at = active.partition_point(|known| known[1] <= r[1]);
            active.insert(at, r);
        }
        let mut covered: Vec<(i128, i128)> = Vec::new();
        for r in &active {
            match covered.last_mut() {
                Some(last) if r[1] <= last.1 => last.1 = last.1.max(r[3]),
                _ => covered.push((r[1], r[3])),
            }
        }
        let width = slab[1] - slab[0];
        area += width * covered.iter().map(|(low, high)| high - low).sum::<i128>();
        // Two horizontal edges to each interval, and the vertical edges where
        // one slab is covered and the other is not.
        perimeter += 2 * covered.len() as i128 * width;
        perimeter += uncommon(&before, &covered);
        before = covered;
    }
    (area, perimeter + uncommon(&before, &[]))
}

/// The length that lies in one of two lists of disjoint intervals and not in
/// the other.
fn uncommon(a: &[(i128, i128)], b: &[(i128, i128)]) -> i128 {
    let length = |list: &[(i128, i128)]| list.iter().map(|(low, high)| high - low).sum::<i128>();
    let (mut i, mut j, mut common) = (0, 0, 0);
    while i < a.len() && j < b.len() {
        common += (a[i].1.min(b[j].1) - a[i].0.max(b[j].0)).max(0);
        if a[i].1 < b[j].1 {
            i += 1;
        } else {
            j += 1;
        }
    }
    length(a) + length(b) - 2 * common
}

/// One rectangle of a net's metal on one layer.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Metal {
    pub net: usize,
    pub layer: usize,
    pub rect: Rect,
    /// The width spacing rules take it to have: its short side, or that of
    /// the whole via pad it is part of.
    pub rule_width: i128,
    /// Whether DEF wiring draws it, and not a pin alone.
    pub wired: bool,
}

/// A piece of metal below its layer's minimum area.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Island {
    pub net: usize,
    pub layer: usize,
    pub bbox: Rect,
    pub area: i128,
    pub required: i128,
    /// Indices into the metal, in increasing order.
    pub members: Vec<usize>,
}

/// The pieces of `metal` that hold wiring and are below the area `minimum`
/// gives their layer, sorted by net, layer, then bounding box. Contacts are
/// found with a two-dimensional index.
///
/// A piece of pin metal alone is not judged: no wiring draws it, so its area
/// is a property of the cell or floorplan that declares the pin.
pub(crate) fn small_islands(
    metal: &[Metal],
    minimum: impl Fn(usize) -> Option<i128>,
) -> Vec<Island> {
    let mut order: Vec<usize> = (0..metal.len())
        .filter(|&i| minimum(metal[i].layer).is_some())
        .collect();
    order.sort_unstable_by_key(|&i| (metal[i].net, metal[i].layer, metal[i].rect, i));
    let mut found = Vec::new();
    for group in
        order.chunk_by(|&a, &b| (metal[a].net, metal[a].layer) == (metal[b].net, metal[b].layer))
    {
        let (net, layer) = (metal[group[0]].net, metal[group[0]].layer);
        let Some(required) = minimum(layer) else {
            continue;
        };
        let mut roots: Vec<usize> = (0..group.len()).collect();
        fn root(roots: &mut [usize], mut at: usize) -> usize {
            while roots[at] != at {
                roots[at] = roots[roots[at]];
                at = roots[at];
            }
            at
        }
        let rects: Vec<Rect> = group.iter().map(|&i| metal[i].rect).collect();
        super::wiring::touching_pairs(&rects, |a, b| {
            if super::wiring::metal_contact(&rects[a], &rects[b]) {
                let (x, y) = (root(&mut roots, a), root(&mut roots, b));
                roots[x.max(y)] = x.min(y);
            }
        });
        let mut pieces = std::collections::BTreeMap::<usize, Vec<usize>>::new();
        for (at, &index) in group.iter().enumerate() {
            pieces.entry(root(&mut roots, at)).or_default().push(index);
        }
        let first_of_group = found.len();
        for mut members in pieces.into_values() {
            if !members.iter().any(|&i| metal[i].wired) {
                continue;
            }
            let rects: Vec<Rect> = members.iter().map(|&i| metal[i].rect).collect();
            let Some(area) = union_below(&rects, required) else {
                continue;
            };
            let mut bbox = rects[0];
            for r in &rects {
                bbox = [
                    bbox[0].min(r[0]),
                    bbox[1].min(r[1]),
                    bbox[2].max(r[2]),
                    bbox[3].max(r[3]),
                ];
            }
            members.sort_unstable();
            found.push(Island {
                net,
                layer,
                bbox,
                area,
                required,
                members,
            });
        }
        found[first_of_group..].sort_by_key(|island| island.bbox);
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wired(rect: Rect) -> Metal {
        Metal {
            net: 0,
            layer: 0,
            rect,
            rule_width: 0,
            wired: true,
        }
    }

    #[test]
    fn the_union_counts_an_overlap_once() {
        assert_eq!(union_area(&[[0, 0, 4, 4], [2, 0, 6, 4]]), 24);
        assert_eq!(union_area(&[[0, 0, 4, 4], [1, 1, 2, 2]]), 16);
        assert_eq!(union_area(&[[0, 0, 4, 4], [8, 8, 9, 9]]), 17);
    }

    #[test]
    fn the_perimeter_is_that_of_the_union() {
        let union_perimeter = |rects: &[Rect]| {
            let (area, perimeter) = area_and_perimeter(rects);
            assert_eq!(area, union_area(rects));
            perimeter
        };
        assert_eq!(union_perimeter(&[[0, 0, 4, 2]]), 12);
        // Overlapping and abutting pieces count their outline once.
        assert_eq!(union_perimeter(&[[0, 0, 4, 4], [2, 0, 6, 4]]), 20);
        assert_eq!(union_perimeter(&[[0, 0, 2, 2], [2, 0, 4, 2]]), 12);
        // A ring counts the edge of its hole.
        let ring = [[0, 0, 6, 2], [0, 4, 6, 6], [0, 2, 2, 4], [4, 2, 6, 4]];
        assert_eq!(union_perimeter(&ring), 32);
    }

    #[test]
    fn a_piece_exactly_at_the_minimum_passes_and_corners_do_not_join() {
        let metal = [wired([0, 0, 2, 2]), wired([2, 0, 4, 2])];
        assert!(small_islands(&metal, |_| Some(8)).is_empty());
        assert_eq!(small_islands(&metal, |_| Some(9))[0].area, 8);
        let corner = [wired([0, 0, 2, 2]), wired([2, 2, 4, 4])];
        assert_eq!(small_islands(&corner, |_| Some(8)).len(), 2);
    }

    #[test]
    fn rails_stacked_over_one_span_stay_apart() {
        let metal: Vec<Metal> = (0..20_000)
            .map(|at| wired([0, 4 * at, 100, 4 * at + 2]))
            .collect();
        assert_eq!(small_islands(&metal, |_| Some(201)).len(), metal.len());
    }

    #[test]
    fn pin_metal_alone_and_layers_without_a_minimum_are_not_judged() {
        let pin = [Metal {
            wired: false,
            ..wired([0, 0, 1, 1])
        }];
        assert!(small_islands(&pin, |_| Some(100)).is_empty());
        assert!(small_islands(&[wired([0, 0, 1, 1])], |_| None).is_empty());
    }

    #[test]
    fn the_minimum_scales_to_the_def_units_and_rounds_up() {
        let scale = |n| DbuScale::new(n).expect("positive");
        assert_eq!(required(144_000, scale(1000), scale(1000)), 576_000);
        assert_eq!(required(144_000, scale(1000), scale(2000)), 2_304_000);
        assert_eq!(required(1, scale(2000), scale(1000)), 1);
    }
}
