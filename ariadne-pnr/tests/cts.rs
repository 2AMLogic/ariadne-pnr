use ariadne_pnr::cts::{embed, synthesize, ClockTree, CtsError, Sink, Wire};

/// The stated bound on skew before snapping, relative to the largest delay.
const SKEW_BOUND: f64 = 1e-9;

const UNIT: Wire = Wire {
    resistance: 1.0,
    capacitance: 1.0,
};

/// Ohms and femtofarads per DBU of a thin wire at 1000 DBU per micron.
const THIN: Wire = Wire {
    resistance: 1e-3,
    capacitance: 2e-4,
};

fn sink(x: f64, y: f64, capacitance: f64) -> Sink {
    Sink {
        position: (x, y),
        capacitance,
    }
}

fn close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= 1e-9 * expected.abs().max(1.0),
        "{actual} != {expected}"
    );
}

/// Elmore delay of every sink, written independently of the module: for each
/// resistor on a sink's path, its resistance times half its own capacitance
/// plus every capacitance found below it by walking up from each node.
fn delays(tree: &ClockTree, sinks: &[Sink], wire: Wire) -> Vec<f64> {
    let nodes = &tree.nodes;
    let mut below = vec![0.0; nodes.len()];
    for (index, node) in nodes.iter().enumerate() {
        let pin = node.sink.map_or(0.0, |s| sinks[s].capacitance);
        let own_wire = wire.capacitance * node.edge_length;
        below[index] += pin;
        let mut up = node.parent;
        while let Some(ancestor) = up {
            below[ancestor] += pin + own_wire;
            up = nodes[ancestor].parent;
        }
    }
    let mut result = vec![f64::NAN; sinks.len()];
    for (index, node) in nodes.iter().enumerate() {
        let Some(s) = node.sink else { continue };
        let mut total = 0.0;
        let mut at = index;
        while let Some(parent) = nodes[at].parent {
            let length = nodes[at].edge_length;
            total += wire.resistance * length * (wire.capacitance * length / 2.0 + below[at]);
            at = parent;
        }
        result[s] = total;
    }
    result
}

fn relative_skew(delays: &[f64]) -> f64 {
    let largest = delays.iter().copied().fold(0.0, f64::max);
    let smallest = delays.iter().copied().fold(largest, f64::min);
    if largest == 0.0 {
        0.0
    } else {
        (largest - smallest) / largest
    }
}

/// Structure, edge lengths, reported figures and the independent skew.
fn verify(tree: &ClockTree, sinks: &[Sink], wire: Wire) {
    let mut reached = vec![0; sinks.len()];
    let mut children = vec![0; tree.nodes.len()];
    let extent = tree
        .nodes
        .iter()
        .map(|n| n.position.0.abs().max(n.position.1.abs()))
        .fold(1.0, f64::max);
    let mut total = 0.0;
    for (index, node) in tree.nodes.iter().enumerate() {
        assert_eq!(node.parent.is_none(), index == 0);
        if let Some(parent) = node.parent {
            assert!(parent < index);
            children[parent] += 1;
            let from = tree.nodes[parent].position;
            let distance = (node.position.0 - from.0).abs() + (node.position.1 - from.1).abs();
            assert!(
                node.edge_length >= distance - 1e-9 * extent,
                "edge {index} is {} long over {distance}",
                node.edge_length
            );
        }
        total += node.edge_length;
        if let Some(s) = node.sink {
            reached[s] += 1;
            assert_eq!(node.position, sinks[s].position);
        }
    }
    for (index, node) in tree.nodes.iter().enumerate() {
        assert_eq!(children[index] == 0, node.sink.is_some());
    }
    assert!(reached.iter().all(|&n| n == 1), "{reached:?}");
    close(tree.wirelength, total);
    let found = delays(tree, sinks, wire);
    for (&a, &b) in tree.sink_delays.iter().zip(&found) {
        close(a, b);
    }
    assert!(
        relative_skew(&found) <= SKEW_BOUND,
        "skew {} of delays {found:?}",
        relative_skew(&found)
    );
}

fn build(sinks: &[Sink], wire: Wire) -> ClockTree {
    let tree = synthesize(sinks, wire, None).unwrap();
    verify(&tree, sinks, wire);
    tree
}

#[test]
fn two_equal_sinks_merge_in_the_middle() {
    let sinks = [sink(0.0, 0.0, 1.0), sink(10.0, 0.0, 1.0)];
    let tree = build(&sinks, UNIT);
    assert_eq!(tree.nodes[0].position, (5.0, 0.0));
    close(tree.wirelength, 10.0);
    close(tree.detour_length, 0.0);
    close(tree.sink_delays[0], 17.5);
    close(tree.sink_delays[1], 17.5);
}

#[test]
fn unequal_capacitance_moves_the_merge_point() {
    let sinks = [sink(0.0, 0.0, 1.0), sink(10.0, 0.0, 3.0)];
    let tree = build(&sinks, UNIT);
    close(tree.nodes[0].position.0, 40.0 / 7.0);
    close(tree.nodes[1].edge_length, 40.0 / 7.0);
    close(tree.nodes[2].edge_length, 30.0 / 7.0);
    close(tree.sink_delays[0], 1080.0 / 49.0);
    close(tree.sink_delays[1], 1080.0 / 49.0);
}

/// Negative control: equal pins give the tree that balances wire length, and
/// evaluated with the unequal pins it is far outside the skew bound.
#[test]
fn balancing_wire_length_fails_the_unequal_capacitance_case() {
    let equal = [sink(0.0, 0.0, 1.0), sink(10.0, 0.0, 1.0)];
    let unequal = [sink(0.0, 0.0, 1.0), sink(10.0, 0.0, 3.0)];
    let by_length = synthesize(&equal, UNIT, None).unwrap();
    assert_eq!(
        by_length.nodes[1].edge_length,
        by_length.nodes[2].edge_length
    );
    let found = delays(&by_length, &unequal, UNIT);
    close(found[0], 17.5);
    close(found[1], 27.5);
    assert!(relative_skew(&found) > SKEW_BOUND);
}

/// Two sinks alone never need a detour; a merged pair beside a third sink does.
#[test]
fn a_slow_subtree_lengthens_the_other_wire() {
    let sinks = [
        sink(0.0, 0.0, 1.0),
        sink(10.0, 0.0, 1.0),
        sink(5.0, 0.0, 1.0),
    ];
    // The pair has delay 17.5 at (5, 0), and 5 * (5 / 2 + 1) = 17.5.
    for merges in [[(0, 1), (3, 2)], [(0, 1), (2, 3)]] {
        let tree = embed(&sinks, &merges, UNIT, None).unwrap();
        verify(&tree, &sinks, UNIT);
        close(tree.wirelength, 15.0);
        close(tree.detour_length, 5.0);
        close(tree.sink_delays[2], 17.5);
    }
}

#[test]
fn four_corners_of_a_square_meet_in_its_centre() {
    let sinks = [
        sink(0.0, 0.0, 1.0),
        sink(2.0, 0.0, 1.0),
        sink(0.0, 2.0, 1.0),
        sink(2.0, 2.0, 1.0),
    ];
    let tree = build(&sinks, UNIT);
    assert_eq!(tree.nodes[0].position, (1.0, 1.0));
    close(tree.wirelength, 6.0);
    close(tree.detour_length, 0.0);
    for &delay in &tree.sink_delays {
        close(delay, 6.0);
    }
}

#[test]
fn coincident_sinks_need_no_wire() {
    let sinks = [
        sink(3.0, -4.0, 1.0),
        sink(3.0, -4.0, 5.0),
        sink(3.0, -4.0, 0.0),
    ];
    let tree = build(&sinks, UNIT);
    assert_eq!(tree.wirelength, 0.0);
    assert_eq!(tree.skew, 0.0);
    assert!(tree.nodes.iter().all(|n| n.position == (3.0, -4.0)));
}

#[test]
fn one_sink_and_none() {
    let one = build(&[sink(7.0, 8.0, 2.0)], UNIT);
    assert_eq!(one.nodes.len(), 1);
    assert_eq!((one.wirelength, one.skew), (0.0, 0.0));
    assert_eq!(one.sink_delays, [0.0]);

    for source in [None, Some((1.0, 1.0))] {
        let none = synthesize(&[], UNIT, source).unwrap();
        assert!(none.nodes.is_empty() && none.sink_delays.is_empty());
        assert_eq!((none.wirelength, none.skew), (0.0, 0.0));
        assert!(none.snap().unwrap().nodes.is_empty());
    }
}

#[test]
fn the_source_wire_is_part_of_the_tree() {
    let sinks = [sink(0.0, 0.0, 1.0), sink(10.0, 0.0, 1.0)];
    let tree = synthesize(&sinks, UNIT, Some((5.0, 3.0))).unwrap();
    verify(&tree, &sinks, UNIT);
    assert_eq!(tree.nodes[0].position, (5.0, 3.0));
    assert_eq!(tree.nodes[1].position, (5.0, 0.0));
    close(tree.wirelength, 13.0);
    // 17.5 below the merge point, and 3 * (3 / 2 + 12) above it.
    close(tree.sink_delays[0], 58.0);
}

#[test]
fn zero_wire_values_are_valid() {
    let sinks = random_sinks(&mut Random(7), 9);
    for (resistance, capacitance) in [(0.0, 1.0), (1.0, 0.0), (0.0, 0.0)] {
        let wire = Wire {
            resistance,
            capacitance,
        };
        let tree = build(&sinks, wire);
        if resistance == 0.0 {
            assert_eq!(tree.skew, 0.0);
            assert!(tree.sink_delays.iter().all(|&d| d == 0.0));
            assert!(tree.detour_length <= 1e-6);
        }
    }
    let unloaded: Vec<Sink> = sinks
        .iter()
        .map(|s| sink(s.position.0, s.position.1, 0.0))
        .collect();
    for capacitance in [0.0, 1.0] {
        let wire = Wire {
            resistance: 1.0,
            capacitance,
        };
        build(&unloaded, wire);
    }
}

#[test]
fn a_side_without_capacitance_cannot_be_slowed() {
    let sinks = [
        sink(0.0, 0.0, 1.0),
        sink(10.0, 0.0, 1.0),
        sink(5.0, 0.0, 0.0),
    ];
    let wire = Wire {
        resistance: 1.0,
        capacitance: 0.0,
    };
    assert_eq!(
        embed(&sinks, &[(0, 1), (3, 2)], wire, None),
        Err(CtsError::Unbalanceable { merge: 1 })
    );
}

/// SplitMix64 (Steele, Lea and Flood, OOPSLA 2014).
struct Random(u64);

impl Random {
    fn unit(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) >> 11) as f64 / (1u64 << 53) as f64
    }
}

fn random_sinks(random: &mut Random, count: usize) -> Vec<Sink> {
    (0..count)
        .map(|_| {
            sink(
                random.unit() * 1e5,
                random.unit() * 1e5,
                0.5 + random.unit() * 40.0,
            )
        })
        .collect()
}

#[test]
fn random_sink_sets_have_no_skew() {
    let mut random = Random(176);
    let mut detoured = 0;
    for count in [2, 3, 4, 5, 8, 17, 64, 257, 1000] {
        for wire in [UNIT, THIN] {
            for _ in 0..3 {
                let mut sinks = random_sinks(&mut random, count);
                // Some coincident and collinear pins.
                sinks[count / 2].position = sinks[0].position;
                sinks[count - 1].position.0 = sinks[0].position.0;
                let tree = build(&sinks, wire);
                detoured += usize::from(tree.detour_length > 1.0);
                assert_eq!(tree, synthesize(&sinks, wire, None).unwrap());
                let from_source = synthesize(&sinks, wire, Some((-10.0, 2e5))).unwrap();
                verify(&from_source, &sinks, wire);

                let snapped = tree.snap().unwrap();
                for node in &snapped.nodes {
                    if let Some(parent) = node.parent {
                        let from = snapped.nodes[parent].position;
                        let distance =
                            from.0.abs_diff(node.position.0) + from.1.abs_diff(node.position.1);
                        assert!(node.edge_length as u64 >= distance);
                    }
                }
                close(snapped.added_skew, snapped.skew - tree.skew);
            }
        }
    }
    assert!(detoured > 0, "no case exercised a detour");
}

/// Every merge order over the clusters in `active`.
fn all_topologies(
    active: &[usize],
    next: usize,
    merges: &mut Vec<(usize, usize)>,
    visit: &mut impl FnMut(&[(usize, usize)]),
) {
    if active.len() == 1 {
        visit(merges);
        return;
    }
    for i in 0..active.len() {
        for j in i + 1..active.len() {
            let mut rest = active.to_vec();
            merges.push((rest[i], rest[j]));
            rest.remove(j);
            rest.remove(i);
            rest.push(next);
            all_topologies(&rest, next + 1, merges, visit);
            merges.pop();
        }
    }
}

/// Records, without judging, how far the partition's wirelength is from the
/// best topology under the same embedding. See it with `--nocapture`.
#[test]
fn brute_force_over_topologies_is_never_longer() {
    const CASES: usize = 100;
    let mut random = Random(5);
    for count in 2..=5 {
        let (mut mean, mut worst) = (0.0, 0.0_f64);
        for _ in 0..CASES {
            let sinks = random_sinks(&mut random, count);
            let ours = synthesize(&sinks, THIN, None).unwrap().wirelength;
            let mut best = f64::INFINITY;
            let active: Vec<usize> = (0..count).collect();
            all_topologies(&active, count, &mut Vec::new(), &mut |merges| {
                let tree = embed(&sinks, merges, THIN, None).unwrap();
                verify(&tree, &sinks, THIN);
                best = best.min(tree.wirelength);
            });
            assert!(best <= ours * (1.0 + 1e-12), "{best} > {ours}");
            let gap = (ours - best) / best;
            mean += gap / CASES as f64;
            worst = worst.max(gap);
        }
        println!("{count} sinks: mean gap {mean:.4}, worst gap {worst:.4}");
    }
}

#[test]
fn snapping_reports_the_skew_it_adds() {
    let sinks = [sink(0.0, 0.0, 1.0), sink(10.0, 0.0, 3.0)];
    let snapped = build(&sinks, UNIT).snap().unwrap();
    assert_eq!(snapped.nodes[0].position, (6, 0));
    assert_eq!(snapped.nodes[1].edge_length, 6);
    assert_eq!(snapped.nodes[2].edge_length, 4);
    assert_eq!((snapped.wirelength, snapped.detour_length), (10, 0));
    // 6 * (6 / 2 + 1) - 4 * (4 / 2 + 3).
    close(snapped.skew, 4.0);
    close(snapped.added_skew, 4.0);
}

#[test]
fn bad_values_are_typed_errors() {
    let good = [sink(0.0, 0.0, 1.0), sink(1.0, 1.0, 1.0)];
    for bad in [f64::NAN, f64::INFINITY, -1.0] {
        let resistance = Wire {
            resistance: bad,
            ..UNIT
        };
        assert_eq!(
            synthesize(&good, resistance, None),
            Err(CtsError::InvalidWireResistance)
        );
        let capacitance = Wire {
            capacitance: bad,
            ..UNIT
        };
        assert_eq!(
            synthesize(&good, capacitance, None),
            Err(CtsError::InvalidWireCapacitance)
        );
        assert_eq!(
            synthesize(&[good[0], sink(1.0, 1.0, bad)], UNIT, None),
            Err(CtsError::InvalidSinkCapacitance { sink: 1 })
        );
    }
    for bad in [f64::NAN, f64::NEG_INFINITY] {
        assert_eq!(
            synthesize(&[good[0], sink(0.0, bad, 1.0)], UNIT, None),
            Err(CtsError::NonFiniteSink { sink: 1 })
        );
        assert_eq!(
            synthesize(&good, UNIT, Some((bad, 0.0))),
            Err(CtsError::NonFiniteSource)
        );
    }
}

#[test]
fn bad_topologies_are_typed_errors() {
    let sinks = random_sinks(&mut Random(1), 3);
    for (merges, merge) in [
        (vec![(0, 1)], 1),
        (vec![(0, 0), (1, 2)], 0),
        (vec![(0, 3), (1, 2)], 0),
        (vec![(0, 1), (0, 2)], 1),
        (vec![(0, 1), (2, 9)], 1),
    ] {
        assert_eq!(
            embed(&sinks, &merges, UNIT, None),
            Err(CtsError::InvalidTopology { merge })
        );
    }
}

#[test]
fn very_large_values_are_errors_and_never_panic() {
    let values = [f64::MAX, 1e300, 1e200, 1e19, 1.0, 1e-300, 0.0];
    for &x in &values {
        for &pin in &values {
            for &resistance in &values {
                for &capacitance in &values {
                    let sinks = [sink(x, -x, pin), sink(-x, x, 1.0), sink(0.0, x, pin)];
                    let wire = Wire {
                        resistance,
                        capacitance,
                    };
                    for source in [None, Some((-x, -x))] {
                        match synthesize(&sinks, wire, source) {
                            Ok(tree) => {
                                assert!(tree.wirelength.is_finite() && tree.skew.is_finite());
                                assert!(tree.sink_delays.iter().all(|d| d.is_finite()));
                                if let Err(error) = tree.snap() {
                                    assert_eq!(error, CtsError::Overflow);
                                }
                            }
                            Err(error) => assert!(
                                matches!(
                                    error,
                                    CtsError::Overflow | CtsError::Unbalanceable { .. }
                                ),
                                "{error}"
                            ),
                        }
                    }
                }
            }
        }
    }
    let far = [sink(1e19, 0.0, 1.0), sink(1e19, 4.0, 1.0)];
    assert_eq!(
        synthesize(&far, UNIT, None).unwrap().snap(),
        Err(CtsError::Overflow)
    );
    let beyond = [sink(f64::MAX, 0.0, 1.0), sink(-f64::MAX, 0.0, 1.0)];
    assert_eq!(synthesize(&beyond, UNIT, None), Err(CtsError::Overflow));
}
