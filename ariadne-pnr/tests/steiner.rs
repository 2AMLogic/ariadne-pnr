//! Checks of the rectilinear Steiner estimator against closed forms, an
//! independent brute-force search and the invariants of a tree.
//!
//! The brute force rests on M. Hanan, "On Steiner's problem with rectilinear
//! distance" (1966): some minimum tree of `n` points has every Steiner point
//! on the grid of the points' coordinates and at most `n - 2` of them, so the
//! shortest spanning tree over the points and any such subset of the grid is
//! a minimum Steiner tree. The search and the spanning trees it compares are
//! written here, over all pairs of points, and share no code with the crate.
use ariadne_pnr::metrics::steiner::{
    self, Limits, Method, Point, SteinerError, Tree, EXACT_POINTS, HEURISTIC_POINTS,
    MAX_COORDINATE, MAX_EXACT_POINTS,
};
use std::time::{Duration, Instant};

/// SplitMix64, so every case is regenerated from its seed.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn below(&mut self, bound: u64) -> u64 {
        self.next() % bound
    }

    /// `count` distinct points with coordinates in `0..=span`.
    fn net(&mut self, count: usize, span: u64) -> Vec<Point> {
        let mut points: Vec<Point> = Vec::with_capacity(count);
        while points.len() < count {
            let point = (
                i128::from(self.below(span + 1)),
                i128::from(self.below(span + 1)),
            );
            if !points.contains(&point) {
                points.push(point);
            }
        }
        points
    }
}

fn distance(a: Point, b: Point) -> i128 {
    (a.0 - b.0).abs() + (a.1 - b.1).abs()
}

fn distinct(points: &[Point]) -> Vec<Point> {
    let mut points = points.to_vec();
    points.sort_unstable();
    points.dedup();
    points
}

fn axis(points: &[Point], select: fn(&Point) -> i128) -> Vec<i128> {
    let mut values: Vec<i128> = points.iter().map(select).collect();
    values.sort_unstable();
    values.dedup();
    values
}

fn half_perimeter(points: &[Point]) -> i128 {
    let (xs, ys) = (axis(points, |p| p.0), axis(points, |p| p.1));
    match (xs.first(), xs.last(), ys.first(), ys.last()) {
        (Some(x0), Some(x1), Some(y0), Some(y1)) => x1 - x0 + y1 - y0,
        _ => 0,
    }
}

/// The length of a rectilinear minimum spanning tree, by Prim's method over
/// all pairs of points.
fn spanning_length(points: &[Point]) -> i128 {
    let mut key = vec![i128::MAX; points.len()];
    let mut done = vec![false; points.len()];
    let mut total = 0;
    let mut current = 0;
    for _ in 1..points.len() {
        done[current] = true;
        let mut next = None;
        for other in 0..points.len() {
            if done[other] {
                continue;
            }
            key[other] = key[other].min(distance(points[current], points[other]));
            if next.is_none_or(|best| key[other] < key[best]) {
                next = Some(other);
            }
        }
        current = next.expect("an unreached point");
        total += key[current];
    }
    total
}

/// The shortest spanning tree over the points and up to `n - 2` other points
/// of their Hanan grid.
fn brute_force(points: &[Point]) -> i128 {
    let pins = distinct(points);
    let (xs, ys) = (axis(&pins, |p| p.0), axis(&pins, |p| p.1));
    let candidates: Vec<Point> = xs
        .iter()
        .flat_map(|&x| ys.iter().map(move |&y| (x, y)))
        .filter(|point| !pins.contains(point))
        .collect();
    fn search(
        candidates: &[Point],
        from: usize,
        room: usize,
        chosen: &mut Vec<Point>,
        best: &mut i128,
    ) {
        *best = (*best).min(spanning_length(chosen));
        if room == 0 {
            return;
        }
        for index in from..candidates.len() {
            chosen.push(candidates[index]);
            search(candidates, index + 1, room - 1, chosen, best);
            chosen.pop();
        }
    }
    let mut best = i128::MAX;
    let room = pins.len().saturating_sub(2);
    let mut chosen = pins;
    search(&candidates, 0, room, &mut chosen, &mut best);
    best
}

/// Asserts that `tree` is a tree over the distinct points of `input`: the
/// pins first and ascending, then ascending Steiner points on the Hanan grid
/// that each join three branches or more; one edge fewer than points and no
/// cycle, so every point is connected; and a length that is the sum of the
/// edges' rectilinear lengths, no less than the half perimeter and no more
/// than a minimum spanning tree.
fn check(tree: &Tree, input: &[Point]) {
    let pins = distinct(input);
    assert_eq!(tree.pins, pins.len());
    assert_eq!(&tree.points[..tree.pins], pins.as_slice());
    let added = &tree.points[tree.pins..];
    assert!(added.windows(2).all(|pair| pair[0] < pair[1]), "{tree:?}");
    let (xs, ys) = (axis(&pins, |p| p.0), axis(&pins, |p| p.1));
    for point in added {
        assert!(!pins.contains(point), "{point:?} is a pin");
        assert!(xs.contains(&point.0) && ys.contains(&point.1), "{point:?}");
    }
    assert_eq!(tree.edges.len(), tree.points.len().saturating_sub(1));
    assert!(tree.edges.windows(2).all(|pair| pair[0] < pair[1]));
    let mut group: Vec<usize> = (0..tree.points.len()).collect();
    let mut degree = vec![0_usize; tree.points.len()];
    let mut length = 0;
    for &(a, b) in &tree.edges {
        assert!(a < b && b < tree.points.len(), "edge ({a}, {b})");
        let find = |group: &[usize], mut at: usize| {
            while group[at] != at {
                at = group[at];
            }
            at
        };
        let (root_a, root_b) = (find(&group, a), find(&group, b));
        assert_ne!(root_a, root_b, "the edge ({a}, {b}) closes a cycle");
        group[root_a] = root_b;
        degree[a] += 1;
        degree[b] += 1;
        length += distance(tree.points[a], tree.points[b]);
    }
    assert_eq!(length, tree.length);
    assert!(degree[tree.pins..].iter().all(|&count| count >= 3));
    assert!(half_perimeter(&pins) <= tree.length);
    assert!(
        tree.length <= spanning_length(&pins),
        "{} points",
        pins.len()
    );
}

/// A tree under the default limits, checked.
fn checked(points: &[Point]) -> Tree {
    let tree = steiner::tree(points).unwrap();
    check(&tree, points);
    tree
}

#[test]
fn up_to_three_distinct_points_cost_their_half_perimeter() {
    let empty = checked(&[]);
    assert_eq!((empty.points.len(), empty.length), (0, 0));
    let single = checked(&[(7, -3), (7, -3), (7, -3)]);
    assert_eq!(
        (single.points.as_slice(), single.length),
        (&[(7, -3)][..], 0)
    );
    assert!(single.edges.is_empty());
    let pair = checked(&[(4, 9), (-2, 1), (4, 9), (-2, 1)]);
    assert_eq!((pair.pins, pair.length), (2, 6 + 8));
    assert_eq!(pair.edges, vec![(0, 1)]);
    // The corner of an L is the median, so no point is added.
    let corner = checked(&[(0, 0), (5, 0), (5, 7)]);
    assert_eq!((corner.points.len(), corner.length), (3, 12));
    assert_eq!(corner.edges, vec![(0, 1), (1, 2)]);
    // Three points in general position meet at the median of each axis.
    let tee = checked(&[(0, 0), (10, 3), (4, 8), (10, 3)]);
    assert_eq!(tee.points, vec![(0, 0), (4, 8), (10, 3), (4, 3)]);
    assert_eq!((tee.pins, tee.length), (3, 10 + 8));
    assert_eq!(tee.edges, vec![(0, 3), (1, 3), (2, 3)]);
    let line = checked(&[(3, 3), (9, 3), (-4, 3)]);
    assert_eq!((line.points.len(), line.length), (3, 13));

    let mut rng = Rng(11);
    for count in 0..=3 {
        for span in [1, 2, 5, 1_000_000] {
            for _ in 0..50 {
                let mut points = rng.net(count, span);
                // A repeated connection is the same point.
                points.extend(points.clone());
                let tree = checked(&points);
                assert_eq!(tree.length, half_perimeter(&points), "{points:?}");
                assert_eq!(tree.method, Method::Exact);
                assert_eq!(tree.pins, count);
            }
        }
    }
}

#[test]
fn a_cross_is_shorter_than_its_spanning_tree() {
    let cross = [(1, 0), (0, 1), (2, 1), (1, 2)];
    let tree = checked(&cross);
    assert_eq!(tree.length, 4);
    assert_eq!(spanning_length(&cross), 6);
    assert_eq!(half_perimeter(&cross), 4);
    assert_eq!(tree.points, vec![(0, 1), (1, 0), (1, 2), (2, 1), (1, 1)]);
    assert_eq!(tree.edges, vec![(0, 4), (1, 4), (2, 4), (3, 4)]);
    assert_eq!(tree.method, Method::Exact);
    // The same cross through each other method.
    let heuristic = steiner::tree_with(
        &cross,
        Limits {
            exact: 3,
            heuristic: 4,
        },
    )
    .unwrap();
    check(&heuristic, &cross);
    assert_eq!(
        (heuristic.length, heuristic.method),
        (4, Method::IteratedOneSteiner)
    );
    let spanning = steiner::tree_with(
        &cross,
        Limits {
            exact: 3,
            heuristic: 3,
        },
    )
    .unwrap();
    check(&spanning, &cross);
    assert_eq!(
        (spanning.length, spanning.pins, spanning.method),
        (6, 4, Method::SpanningTree)
    );
    assert_eq!(spanning.points.len(), 4);
}

#[test]
fn the_exact_method_matches_brute_force_over_hanan_points() {
    // (points, coordinate span, cases): a small span keeps the grid, and so
    // the search, small enough to cover every size the exact method takes.
    let plan: [(usize, u64, usize); 10] = [
        (4, 2, 40),
        (4, 1000, 40),
        (5, 3, 40),
        (5, 1000, 30),
        (6, 3, 30),
        (6, 1000, 4),
        (7, 3, 20),
        (8, 3, 12),
        (8, 4, 6),
        (9, 4, 6),
    ];
    assert_eq!(EXACT_POINTS, 9, "extend the plan to the new limit");
    let mut rng = Rng(48);
    let mut shorter = 0;
    for (count, span, cases) in plan {
        for case in 0..cases {
            let mut points = rng.net(count, span);
            if case % 2 == 1 {
                for point in &mut points {
                    *point = (point.0 - 1_000_000_000_007, point.1 + (1 << 70));
                }
            }
            let tree = checked(&points);
            assert_eq!(tree.method, Method::Exact);
            assert_eq!(tree.pins, count);
            let expected = brute_force(&points);
            assert_eq!(tree.length, expected, "{points:?}");
            assert!(tree.length <= spanning_length(&points));
            shorter += usize::from(tree.length < spanning_length(&points));
        }
    }
    assert!(
        shorter > 50,
        "{shorter} cases with a tree shorter than spanning"
    );
}

/// The distinct-point counts tried in each method's range.
const SIZES: [usize; 16] = [4, 5, 6, 7, 8, 9, 10, 11, 13, 17, 24, 40, 64, 65, 90, 300];

fn expected_method(count: usize) -> Method {
    if count <= EXACT_POINTS {
        Method::Exact
    } else if count <= HEURISTIC_POINTS {
        Method::IteratedOneSteiner
    } else {
        Method::SpanningTree
    }
}

#[test]
fn lengths_lie_between_the_half_perimeter_and_the_spanning_tree() {
    let mut rng = Rng(1966);
    let mut seen = [0_usize; 3];
    for count in SIZES {
        // A span near the point count makes many equal distances.
        let tight = (count as f64).sqrt().ceil() as u64 + 1;
        for span in [tight, 2 * tight + 3, 100_000] {
            for _ in 0..3 {
                let points = rng.net(count, span);
                let tree = checked(&points);
                let spanning = spanning_length(&points);
                assert!(tree.length <= spanning, "{count} points, span {span}");
                assert_eq!(tree.method, expected_method(count));
                if tree.method == Method::SpanningTree {
                    assert_eq!(tree.length, spanning, "{count} points, span {span}");
                    assert_eq!(tree.points.len(), count);
                }
                seen[tree.method as usize] += 1;
            }
        }
    }
    assert!(seen.iter().all(|&cases| cases >= 27), "{seen:?}");
}

#[test]
fn the_spanning_fallback_is_a_minimum_spanning_tree() {
    let mut rng = Rng(1982);
    let fallback = Limits {
        exact: 3,
        heuristic: 3,
    };
    // Dense grids, where most distances tie, and sparse ones.
    for (count, span) in [
        (4, 1),
        (9, 2),
        (25, 4),
        (60, 9),
        (150, 14),
        (400, 30),
        (400, 1 << 40),
        (2000, 5000),
    ] {
        for _ in 0..(2000 / count).clamp(1, 40) {
            let points = rng.net(count, span);
            let tree = steiner::tree_with(&points, fallback).unwrap();
            check(&tree, &points);
            assert_eq!(tree.method, Method::SpanningTree);
            assert_eq!(tree.points.len(), count);
            assert_eq!(tree.length, spanning_length(&points), "{count} in {span}");
        }
    }
    // Every point on one line, in either direction.
    for line in [
        (0..500).map(|step| (step * 3, 7)).collect::<Vec<Point>>(),
        (0..500).map(|step| (-2, step * step)).collect(),
        (0..500).map(|step| (step, step)).collect(),
        (0..500).map(|step| (step, -step)).collect(),
    ] {
        let tree = steiner::tree_with(&line, fallback).unwrap();
        check(&tree, &line);
        assert_eq!(tree.length, spanning_length(&line));
    }
}

#[test]
fn the_heuristic_stays_between_the_exact_tree_and_the_spanning_tree() {
    let mut rng = Rng(1992);
    let heuristic = Limits {
        exact: 3,
        heuristic: HEURISTIC_POINTS,
    };
    let (mut exact_total, mut heuristic_total, mut spanning_total) = (0, 0, 0);
    let mut optimal = 0;
    let mut cases = 0;
    for count in 4..=EXACT_POINTS {
        for span in [3, 6, 40, 100_000] {
            for _ in 0..12 {
                let points = rng.net(count, span.max(count as u64 / 2));
                let exact = checked(&points);
                let tree = steiner::tree_with(&points, heuristic).unwrap();
                check(&tree, &points);
                assert_eq!(tree.method, Method::IteratedOneSteiner);
                assert!(exact.length <= tree.length, "{points:?}");
                assert!(tree.length <= spanning_length(&points), "{points:?}");
                exact_total += exact.length;
                heuristic_total += tree.length;
                spanning_total += spanning_length(&points);
                optimal += usize::from(exact.length == tree.length);
                cases += 1;
            }
        }
    }
    eprintln!(
        "ariadne steiner: {cases} nets of 4 to {EXACT_POINTS} points: iterated 1-Steiner is optimal on {optimal}, \
         heuristic/exact {:.5}, spanning/exact {:.5}",
        heuristic_total as f64 / exact_total as f64,
        spanning_total as f64 / exact_total as f64
    );
    // The heuristic recovers most of what a spanning tree gives away.
    assert!(heuristic_total * 100 <= exact_total * 102);
    assert!(spanning_total * 100 >= exact_total * 105);
}

/// The eight symmetries of the grid, then a translation.
fn moved(points: &[Point], symmetry: u8, by: Point) -> Vec<Point> {
    points
        .iter()
        .map(|&(x, y)| {
            let (x, y) = if symmetry & 1 == 0 { (x, y) } else { (y, x) };
            let x = if symmetry & 2 == 0 { x } else { -x };
            let y = if symmetry & 4 == 0 { y } else { -y };
            (x + by.0, y + by.1)
        })
        .collect()
}

#[test]
fn length_ignores_pin_order_translation_axis_swap_and_reflection() {
    let mut rng = Rng(2026);
    for count in SIZES {
        let tight = (count as f64).sqrt().ceil() as u64 + 1;
        for span in [tight, 3 * tight, 1_000_003] {
            let points = rng.net(count, span);
            let tree = checked(&points);
            // Any order and any repetition of the pins is the same net.
            let mut shuffled = points.clone();
            for index in (1..shuffled.len()).rev() {
                shuffled.swap(index, rng.below(index as u64 + 1) as usize);
            }
            shuffled.extend_from_slice(&points[..count / 2]);
            assert_eq!(checked(&shuffled), tree, "{count} points, span {span}");
            let mut reversed = points.clone();
            reversed.reverse();
            assert_eq!(checked(&reversed), tree);
            for symmetry in 0..8 {
                let by = [(0, 0), (-977, 1 << 60), (1 << 90, -(1 << 90))][symmetry as usize % 3];
                let image = moved(&points, symmetry, by);
                let other = checked(&image);
                assert_eq!(
                    (other.length, other.method, other.pins),
                    (tree.length, tree.method, tree.pins),
                    "{count} points, span {span}, symmetry {symmetry}, moved by {by:?}"
                );
            }
            // A translation alone, by each offset.
            for by in [(-977, 1 << 60), (1 << 90, -(1 << 90))] {
                assert_eq!(checked(&moved(&points, 0, by)).length, tree.length);
            }
        }
    }
}

#[test]
fn repeated_runs_give_identical_trees() {
    let mut rng = Rng(7);
    for count in SIZES {
        let points = rng.net(count, 2 * count as u64);
        let first = checked(&points);
        let text = format!("{first:?}");
        for _ in 0..3 {
            let again = steiner::tree(&points).unwrap();
            assert_eq!(again, first);
            assert_eq!(format!("{again:?}"), text, "byte for byte");
        }
        if first.pins > 3 {
            assert!(first.steps > 0);
        }
    }
}

#[test]
fn half_unit_and_extreme_coordinates_stay_exact() {
    // Points in half units: an odd coordinate is a half-unit pin centre.
    let cross = [(3, 0), (0, 3), (7, 3), (3, 6)];
    let tree = checked(&cross);
    assert_eq!(tree.length, 13, "6.5 units");
    assert_eq!(tree.points[4], (3, 3));
    // Two sides of a square and a bar between them that passes the fifth pin.
    let five = [(1, 1), (9, 1), (5, 4), (1, 9), (9, 9)];
    assert_eq!(checked(&five).length, 3 * 8);
    assert_eq!(brute_force(&five), 3 * 8);

    // The whole permitted range, where a length exceeds 64 bits.
    let reach = MAX_COORDINATE;
    let wide = [(-reach, 0), (reach, 0), (0, reach), (0, -reach)];
    let tree = checked(&wide);
    assert_eq!(tree.length, 4 * reach);
    assert_eq!(tree.points[4], (0, 0));
    let corner = [
        (reach, reach),
        (reach - 2, reach - 1),
        (reach - 1, reach - 2),
        (reach - 1, reach - 1),
        (-reach, -reach),
    ];
    assert_eq!(checked(&corner).length, 4 * reach + 1);
    assert_eq!(brute_force(&corner), 4 * reach + 1);
    for (heuristic, expected) in [(4, 4 * reach), (3, 6 * reach)] {
        let limits = Limits {
            exact: 3,
            heuristic,
        };
        let tree = steiner::tree_with(&wide, limits).unwrap();
        check(&tree, &wide);
        assert_eq!(tree.length, expected);
    }

    for point in [(reach + 1, 0), (0, -reach - 1), (i128::MIN, i128::MAX)] {
        let error = steiner::tree(&[(0, 0), point, (1, 1)]).unwrap_err();
        assert_eq!(error, SteinerError::CoordinateOutOfRange { point });
        assert!(error.to_string().contains("2^96"), "{error}");
    }
    let limit = MAX_EXACT_POINTS + 1;
    let error = steiner::tree_with(
        &cross,
        Limits {
            exact: limit,
            heuristic: limit,
        },
    )
    .unwrap_err();
    assert_eq!(error, SteinerError::ExactLimitOutOfRange { limit });
    // The largest exact limit is accepted and still exact.
    let mut rng = Rng(12);
    let points = rng.net(MAX_EXACT_POINTS, 4);
    let widest = steiner::tree_with(
        &points,
        Limits {
            exact: MAX_EXACT_POINTS,
            heuristic: MAX_EXACT_POINTS,
        },
    )
    .unwrap();
    check(&widest, &points);
    assert_eq!(widest.method, Method::Exact);
    assert!(widest.length <= checked(&points).length);
}

/// How many nets of a design have each number of pins: mostly two and three,
/// a tail of mid-sized nets and a few of high fanout.
fn pin_count(rng: &mut Rng) -> usize {
    match rng.below(1000) {
        0..=549 => 2,
        550..=749 => 3,
        750..=849 => 4,
        850..=899 => 5,
        900..=959 => 6 + rng.below(4) as usize,
        960..=989 => 10 + rng.below(HEURISTIC_POINTS as u64 - 9) as usize,
        _ => HEURISTIC_POINTS + 1 + rng.below(400) as usize,
    }
}

#[test]
fn five_thousand_nets_record_their_steps_and_time() {
    const NETS: usize = 5000;
    let mut rng = Rng(5000);
    let nets: Vec<Vec<Point>> = (0..NETS)
        .map(|_| {
            let count = pin_count(&mut rng);
            let origin = (rng.below(1_000_000), rng.below(1_000_000));
            let mut points = rng.net(count, 40 + 30 * count as u64);
            for point in &mut points {
                *point = (
                    point.0 + i128::from(origin.0),
                    point.1 + i128::from(origin.1),
                );
            }
            points
        })
        .collect();
    // Per method: nets, points, steps, wall time and the largest step count.
    let mut tally = [(0_usize, 0_usize, 0_u64, Duration::ZERO, 0_u64); 3];
    let (mut total, mut half_perimeters) = (0_i128, 0_i128);
    for points in &nets {
        let started = Instant::now();
        let tree = steiner::tree(points).unwrap();
        let elapsed = started.elapsed();
        let entry = &mut tally[tree.method as usize];
        *entry = (
            entry.0 + 1,
            entry.1 + tree.pins,
            entry.2 + tree.steps,
            entry.3 + elapsed,
            entry.4.max(tree.steps),
        );
        assert_eq!(tree.method, expected_method(tree.pins));
        check(&tree, points);
        total += tree.length;
        half_perimeters += half_perimeter(points);
    }
    for (method, (count, points, steps, time, largest)) in [
        Method::Exact,
        Method::IteratedOneSteiner,
        Method::SpanningTree,
    ]
    .into_iter()
    .zip(tally)
    {
        eprintln!(
            "ariadne steiner: {NETS} nets, {}: {count} nets, {points} points, {steps} steps, {time:?}, at most {largest} steps for one net",
            method.as_str()
        );
    }
    eprintln!("ariadne steiner: total length {total}, total half perimeter {half_perimeters}");
    assert!(tally.iter().all(|entry| entry.0 > 20), "{tally:?}");
    assert!(total > half_perimeters);
    // The documented bounds, per net. The dynamic program visits each of at
    // most 81 cells once per split of a subset of eight points and four
    // times per subset. A round of the heuristic prices at most `n^2` grid
    // points twice against fewer than `2 n` nodes and rebuilds a spanning
    // tree at most `3 n` times; there are at most `2 n` rounds. The fallback
    // is linearithmic.
    let cells = (EXACT_POINTS * EXACT_POINTS) as u64;
    let subsets = 1_u64 << (EXACT_POINTS - 1);
    assert!(tally[0].4 <= cells * (3_u64.pow(EXACT_POINTS as u32 - 1) / 2 + 4 * subsets));
    let n = HEURISTIC_POINTS as u64;
    assert!(tally[1].4 <= n * n + 2 * n * (2 * n * n * 2 * n + 3 * n * 4 * n * n));
    let n = (HEURISTIC_POINTS + 400) as u64;
    assert!(tally[2].4 <= 64 * n * (64 - n.leading_zeros()) as u64);
}

/// Prints, per net size, the steps and wall time of each method and the
/// length it reaches against a spanning tree: the measurements behind
/// [`EXACT_POINTS`] and [`HEURISTIC_POINTS`]. Run it optimized:
///
/// ```text
/// cargo test --release -p ariadne-pnr --test steiner -- --ignored --nocapture
/// ```
#[test]
#[ignore = "a measurement, not a check"]
fn measure_each_method_by_net_size() {
    let mut rng = Rng(1971);
    let mut measure = |label: &str, count: usize, limits: Limits, nets: usize| {
        let (mut steps, mut length, mut spanning) = (0_u64, 0_i128, 0_i128);
        let mut time = Duration::ZERO;
        for _ in 0..nets {
            let points = rng.net(count, 1000 * count as u64);
            let started = Instant::now();
            let tree = steiner::tree_with(&points, limits).unwrap();
            time += started.elapsed();
            steps += tree.steps;
            length += tree.length;
            // The fallback is the spanning tree; all pairs are slow here.
            spanning += match tree.method {
                Method::SpanningTree => tree.length,
                _ => spanning_length(&points),
            };
        }
        eprintln!(
            "ariadne steiner: {label:>18} {count:>6} points, {nets:>3} nets: {:>9} steps and {:>12?} per net, length/spanning {:.4}",
            steps / nets as u64,
            time / nets as u32,
            length as f64 / spanning as f64
        );
    };
    for count in 4..=MAX_EXACT_POINTS {
        let exact = Limits {
            exact: count,
            heuristic: count,
        };
        measure("exact", count, exact, 200);
        let heuristic = Limits {
            exact: 3,
            heuristic: count,
        };
        measure("iterated_1_steiner", count, heuristic, 200);
    }
    for count in [16, 24, 32, 48, 64, 96, 128, 192] {
        let heuristic = Limits {
            exact: 3,
            heuristic: count,
        };
        measure("iterated_1_steiner", count, heuristic, 40);
    }
    for count in [48, 128, 1000, 10_000, 100_000] {
        let fallback = Limits {
            exact: 3,
            heuristic: 3,
        };
        measure("spanning_tree", count, fallback, 3);
    }
}
