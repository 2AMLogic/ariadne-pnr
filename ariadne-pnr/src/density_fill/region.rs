//! Polygons as horizontal trapezoids: their union area and the spans they
//! block.
//!
//! Every polygon is cut at the heights of its vertices and edge crossings.
//! Points of nonzero winding are inside. Coordinates are `f64` database
//! units. GDSII coordinates have 32 bits, so the corners and areas of a
//! rectilinear layout are exact.
use std::collections::BTreeMap;

/// The points between two sides from `y0` to `y1`. Each side gives its `x`
/// at `y0` and at `y1`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Trapezoid {
    pub y0: f64,
    pub y1: f64,
    pub left: (f64, f64),
    pub right: (f64, f64),
}

impl Trapezoid {
    pub fn rect([x0, y0, x1, y1]: [f64; 4]) -> Self {
        Self {
            y0,
            y1,
            left: (x0, x0),
            right: (x1, x1),
        }
    }

    /// Whether a side leans inwards, so that it blocks less with height.
    pub fn narrows(&self) -> bool {
        self.left.1 > self.left.0 || self.right.1 < self.right.0
    }

    fn at(&self, side: (f64, f64), y: f64) -> f64 {
        if side.0 == side.1 {
            return side.0;
        }
        side.0 + (side.1 - side.0) * ((y - self.y0) / (self.y1 - self.y0))
    }

    /// The least and greatest `x` between heights `low` and `high`, which
    /// must meet the trapezoid.
    pub fn span(&self, low: f64, high: f64) -> (f64, f64) {
        let (low, high) = (low.max(self.y0), high.min(self.y1));
        (
            self.at(self.left, low).min(self.at(self.left, high)),
            self.at(self.right, low).max(self.at(self.right, high)),
        )
    }
}

/// A polygon edge that is not horizontal, from its lower to its upper end.
#[derive(Clone, Copy)]
struct Edge {
    low: (f64, f64),
    high: (f64, f64),
    winding: i32,
}

impl Edge {
    fn at(&self, y: f64) -> f64 {
        if self.low.0 == self.high.0 {
            return self.low.0;
        }
        self.low.0 + (self.high.0 - self.low.0) * ((y - self.low.1) / (self.high.1 - self.low.1))
    }
}

/// The height at which two segments between the same heights cross, when
/// that is strictly between them. Each gives its `x` at both heights.
fn crossing(a: (f64, f64), b: (f64, f64), y0: f64, y1: f64) -> Option<f64> {
    let (low, high) = (a.0 - b.0, a.1 - b.1);
    if low * high >= 0.0 {
        return None;
    }
    let y = y0 + (y1 - y0) * (low / (low - high));
    (y > y0 && y < y1).then_some(y)
}

fn sorted(mut values: Vec<f64>) -> Vec<f64> {
    values.sort_by(f64::total_cmp);
    values.dedup();
    values
}

/// Calls `visit` with the slabs of `y0..y1` in which no two of `sides`
/// cross. Each side gives its `x` at `y0` and at `y1`.
fn uncrossed(sides: &[(f64, f64)], y0: f64, y1: f64, mut visit: impl FnMut(f64, f64)) {
    let mut cuts = vec![y0, y1];
    for (index, side) in sides.iter().enumerate() {
        for (other, against) in sides.iter().enumerate() {
            // Two vertical sides never cross.
            if side.0 != side.1 && (other > index || against.0 == against.1) {
                cuts.extend(crossing(*side, *against, y0, y1));
            }
        }
    }
    for pair in sorted(cuts).windows(2) {
        visit(pair[0], pair[1]);
    }
}

/// The trapezoids of one closed polygon. They do not overlap.
pub(super) fn decompose(points: &[(f64, f64)], out: &mut Vec<Trapezoid>) {
    let mut edges = Vec::with_capacity(points.len());
    for (a, b) in points.iter().zip(points.iter().cycle().skip(1)) {
        if a.1 < b.1 {
            edges.push(Edge {
                low: *a,
                high: *b,
                winding: 1,
            });
        } else if a.1 > b.1 {
            edges.push(Edge {
                low: *b,
                high: *a,
                winding: -1,
            });
        }
    }
    let heights = sorted(edges.iter().flat_map(|e| [e.low.1, e.high.1]).collect());
    for slab in heights.windows(2) {
        let (y0, y1) = (slab[0], slab[1]);
        let crossed: Vec<Edge> = edges
            .iter()
            .filter(|edge| edge.low.1 <= y0 && edge.high.1 >= y1)
            .copied()
            .collect();
        let sides: Vec<_> = crossed.iter().map(|e| (e.at(y0), e.at(y1))).collect();
        uncrossed(&sides, y0, y1, |y0, y1| {
            let mut order: Vec<_> = crossed
                .iter()
                .map(|edge| ((edge.at(y0), edge.at(y1)), edge.winding))
                .collect();
            order.sort_by(|(a, _), (b, _)| (a.0 + a.1).total_cmp(&(b.0 + b.1)));
            let (mut winding, mut left) = (0, (0.0, 0.0));
            for (side, turn) in order {
                if winding == 0 {
                    left = side;
                }
                winding += turn;
                if winding == 0 && side != left {
                    out.push(Trapezoid {
                        y0,
                        y1,
                        left,
                        right: side,
                    });
                }
            }
        });
    }
}

/// The area the trapezoids cover. A point under several counts once.
pub(super) fn union_area(trapezoids: &[Trapezoid]) -> f64 {
    let mut order: Vec<&Trapezoid> = trapezoids.iter().collect();
    order.sort_by(|a, b| a.y0.total_cmp(&b.y0));
    let heights = sorted(trapezoids.iter().flat_map(|t| [t.y0, t.y1]).collect());
    let (mut next, mut area) = (0, 0.0);
    let mut active: Vec<&Trapezoid> = Vec::new();
    for slab in heights.windows(2) {
        let (y0, y1) = (slab[0], slab[1]);
        active.retain(|trapezoid| trapezoid.y1 > y0);
        while next < order.len() && order[next].y0 <= y0 {
            active.push(order[next]);
            next += 1;
        }
        let covered = |low: f64, high: f64| {
            let middle = low + (high - low) / 2.0;
            let mut spans: Vec<(f64, f64)> = active
                .iter()
                .map(|t| (t.at(t.left, middle), t.at(t.right, middle)))
                .collect();
            spans.sort_by(|a, b| a.0.total_cmp(&b.0));
            let (mut length, mut end) = (0.0, f64::NEG_INFINITY);
            for (from, to) in spans {
                length += (to - from.max(end)).max(0.0);
                end = end.max(to);
            }
            length * (high - low)
        };
        if active
            .iter()
            .all(|t| t.left.0 == t.left.1 && t.right.0 == t.right.1)
        {
            area += covered(y0, y1);
        } else {
            let sides: Vec<_> = active
                .iter()
                .flat_map(|t| [t.left, t.right].map(|side| (t.at(side, y0), t.at(side, y1))))
                .collect();
            uncrossed(&sides, y0, y1, |low, high| area += covered(low, high));
        }
    }
    area
}

/// The part of the bounding box of a rectilinear `polygon` that is outside
/// it, and that box. Heights at which the polygon has no interior, as where
/// its edges double back, are outside over the whole box.
pub(super) fn outside(polygon: &[(f64, f64)]) -> (Vec<Trapezoid>, [f64; 4]) {
    let mut inside = Vec::new();
    decompose(polygon, &mut inside);
    let bounds = polygon.iter().fold(
        [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ],
        |b, p| [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)],
    );
    let mut gaps = Vec::new();
    let mut top = bounds[1];
    for row in inside.chunk_by(|a, b| a.y0 == b.y0) {
        if row[0].y0 > top {
            gaps.push(Trapezoid::rect([bounds[0], top, bounds[2], row[0].y0]));
        }
        top = row[0].y1;
        let mut from = bounds[0];
        let ends = row.iter().map(|t| (t.left.0, t.right.0));
        for (left, right) in ends.chain([(bounds[2], bounds[2])]) {
            if left > from {
                gaps.push(Trapezoid::rect([from, row[0].y0, left, row[0].y1]));
            }
            from = right;
        }
    }
    if bounds[3] > top {
        gaps.push(Trapezoid::rect([bounds[0], top, bounds[2], bounds[3]]));
    }
    (gaps, bounds)
}

/// Trapezoids, each with the spacing kept from it, found by height.
pub(super) struct Obstacles {
    bin: f64,
    bins: BTreeMap<i64, Vec<(Trapezoid, f64)>>,
}

impl Obstacles {
    /// An empty set with bins `bin` database units high.
    pub fn new(bin: f64) -> Self {
        Self {
            bin,
            bins: BTreeMap::new(),
        }
    }

    fn rows(&self, low: f64, high: f64) -> std::ops::RangeInclusive<i64> {
        (low / self.bin).floor() as i64..=(high / self.bin).floor() as i64
    }

    pub fn add(&mut self, trapezoid: Trapezoid, spacing: f64) {
        for row in self.rows(trapezoid.y0 - spacing, trapezoid.y1 + spacing) {
            self.bins.entry(row).or_default().push((trapezoid, spacing));
        }
    }

    /// Drops the bins that end below height `low`, for a search that only
    /// rises from there.
    pub fn forget_below(&mut self, low: f64) {
        let row = (low / self.bin).floor() as i64;
        while self.bins.first_key_value().is_some_and(|(r, _)| *r < row) {
            self.bins.pop_first();
        }
    }

    /// The open intervals of `x` at which a rectangle `width` wide between
    /// heights `low` and `high` comes closer to an obstacle than its
    /// spacing, along `x` and along `y` at once.
    pub fn blocked(&self, low: f64, high: f64, width: f64, out: &mut Vec<(f64, f64)>) {
        for row in self.rows(low, high) {
            for (trapezoid, spacing) in self.bins.get(&row).into_iter().flatten() {
                let (from, to) = (low - spacing, high + spacing);
                if trapezoid.y1 > from && trapezoid.y0 < to {
                    let (left, right) = trapezoid.span(from, to);
                    out.push((left - spacing - width, right + spacing));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(polygons: &[&[(f64, f64)]]) -> f64 {
        let mut parts = Vec::new();
        for polygon in polygons {
            decompose(polygon, &mut parts);
        }
        union_area(&parts)
    }

    #[test]
    fn a_union_counts_each_point_once() {
        let square: &[_] = &[(0.0, 0.0), (4.0, 0.0), (4.0, 4.0), (0.0, 4.0)];
        let shifted: &[_] = &[(2.0, 2.0), (2.0, 6.0), (6.0, 6.0), (6.0, 2.0)];
        assert_eq!(area(&[square]), 16.0);
        assert_eq!(area(&[square, square, shifted]), 28.0);
        let triangle: &[_] = &[(0.0, 0.0), (4.0, 4.0), (0.0, 4.0)];
        let mirrored: &[_] = &[(4.0, 0.0), (4.0, 4.0), (0.0, 4.0)];
        assert_eq!(area(&[triangle]), 8.0);
        assert_eq!(area(&[triangle, mirrored]), 12.0);
        let ell: &[_] = &[
            (0.0, 0.0),
            (3.0, 0.0),
            (3.0, 1.0),
            (1.0, 1.0),
            (1.0, 3.0),
            (0.0, 3.0),
        ];
        assert_eq!(area(&[ell]), 5.0);
    }

    #[test]
    fn a_bow_tie_and_a_keyhole_keep_their_nonzero_points() {
        let bow: &[_] = &[(0.0, 0.0), (4.0, 4.0), (4.0, 0.0), (0.0, 4.0)];
        assert_eq!(area(&[bow]), 8.0);
        let ring: &[_] = &[
            (0.0, 0.0),
            (6.0, 0.0),
            (6.0, 6.0),
            (0.0, 6.0),
            (0.0, 0.0),
            (2.0, 2.0),
            (2.0, 4.0),
            (4.0, 4.0),
            (4.0, 2.0),
            (2.0, 2.0),
        ];
        assert_eq!(area(&[ring]), 32.0);
    }

    #[test]
    fn the_outside_of_an_ell_is_its_notch() {
        let ell = [
            (0.0, 0.0),
            (3.0, 0.0),
            (3.0, 1.0),
            (1.0, 1.0),
            (1.0, 3.0),
            (0.0, 3.0),
        ];
        let (gaps, bounds) = outside(&ell);
        assert_eq!(gaps, [Trapezoid::rect([1.0, 1.0, 3.0, 3.0])]);
        assert_eq!(bounds, [0.0, 0.0, 3.0, 3.0]);
    }

    #[test]
    fn a_height_without_interior_is_outside() {
        // The closing edge runs back down over the left side.
        let flag = [(0.0, 0.0), (9.0, 0.0), (9.0, 3.0), (0.0, 3.0), (0.0, 9.0)];
        let (gaps, bounds) = outside(&flag);
        assert_eq!(gaps, [Trapezoid::rect([0.0, 3.0, 9.0, 9.0])]);
        assert_eq!(bounds, [0.0, 0.0, 9.0, 9.0]);
        // The same below and between two parts.
        let spine = [
            (0.0, 0.0),
            (0.0, 2.0),
            (4.0, 2.0),
            (4.0, 3.0),
            (0.0, 3.0),
            (0.0, 5.0),
            (4.0, 5.0),
            (4.0, 6.0),
            (0.0, 6.0),
        ];
        let (gaps, _) = outside(&spine);
        let gap = |y0, y1| Trapezoid::rect([0.0, y0, 4.0, y1]);
        assert_eq!(gaps, [gap(0.0, 2.0), gap(3.0, 5.0)]);
        let (gaps, _) = outside(&[(0.0, 0.0), (4.0, 0.0), (4.0, 4.0), (4.0, 0.0)]);
        assert_eq!(gaps, [gap(0.0, 4.0)]);
    }

    #[test]
    fn an_interval_is_blocked_within_the_spacing_and_open_at_it() {
        let mut obstacles = Obstacles::new(5.0);
        obstacles.add(Trapezoid::rect([10.0, 10.0, 20.0, 20.0]), 2.0);
        let blocked = |low, high| {
            let mut out = Vec::new();
            obstacles.blocked(low, high, 3.0, &mut out);
            out.dedup();
            out
        };
        assert_eq!(blocked(9.0, 12.0), [(5.0, 22.0)]);
        assert_eq!(blocked(5.0, 8.0), []);
        assert_eq!(blocked(5.0, 8.5), [(5.0, 22.0)]);
        assert_eq!(blocked(22.0, 25.0), []);
    }
}
