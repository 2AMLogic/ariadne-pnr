//! Checks of the weighted-average wirelength kernel against its two-pin
//! closed form, exact half-perimeter wirelength and central differences.
use ariadne_pnr::place::wirelength::{evaluate, Net, Objective, Pin, WirelengthError};
use std::thread;

/// An analytic gradient matches a central difference to a relative error of
/// at most `RELATIVE_ERROR`, or to an absolute error of at most
/// `ABSOLUTE_ERROR` where the gradient is that close to zero.
const RELATIVE_ERROR: f64 = 1e-6;
const ABSOLUTE_ERROR: f64 = 1e-7;

struct Problem {
    cells: Vec<(f64, f64)>,
    nets: Vec<Net>,
}

/// SplitMix64 (Steele, Lea and Foster, 2014), so every random netlist can be
/// regenerated from its seed.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in `[0, 1)`, at the resolution of an `f64` mantissa.
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }

    fn range(&mut self, low: f64, high: f64) -> f64 {
        low + (high - low) * self.unit()
    }
}

fn movable(cell: usize, offset: (f64, f64)) -> Pin {
    Pin::Movable { cell, offset }
}

fn fixed(position: (f64, f64)) -> Pin {
    Pin::Fixed { position }
}

fn net(weight: f64, pins: Vec<Pin>) -> Net {
    Net { weight, pins }
}

fn position(pin: &Pin, cells: &[(f64, f64)]) -> (f64, f64) {
    match *pin {
        Pin::Movable { cell, offset } => (cells[cell].0 + offset.0, cells[cell].1 + offset.1),
        Pin::Fixed { position } => position,
    }
}

/// A seeded netlist: `cell_count` movable cells in `[0, extent)` on each
/// axis and `net_count` nets of one to `max_pins` pins, weighted in
/// `[0.5, 3)`. Every seventh pin is fixed when `with_fixed`; the others sit
/// on a random cell at an offset in `[-2, 2)` on each axis, so a cell often
/// carries several pins of one net.
fn random_problem(
    seed: u64,
    cell_count: usize,
    net_count: usize,
    max_pins: usize,
    extent: f64,
    with_fixed: bool,
) -> Problem {
    let mut rng = Rng(seed);
    let cells = (0..cell_count)
        .map(|_| (rng.range(0.0, extent), rng.range(0.0, extent)))
        .collect();
    let nets = (0..net_count)
        .map(|_| {
            let pin_count = 1 + (rng.next() % max_pins as u64) as usize;
            let pins = (0..pin_count)
                .map(|pin| {
                    if with_fixed && pin % 7 == 6 {
                        fixed((rng.range(0.0, extent), rng.range(0.0, extent)))
                    } else {
                        let cell = (rng.next() % cell_count as u64) as usize;
                        movable(cell, (rng.range(-2.0, 2.0), rng.range(-2.0, 2.0)))
                    }
                })
                .collect();
            net(rng.range(0.5, 3.0), pins)
        })
        .collect();
    Problem { cells, nets }
}

/// Exact weighted HPWL, summed net by net in the kernel's order.
fn hpwl(cells: &[(f64, f64)], nets: &[Net]) -> f64 {
    nets.iter()
        .map(|net| {
            let mut low = position(&net.pins[0], cells);
            let mut high = low;
            for pin in &net.pins[1..] {
                let p = position(pin, cells);
                low = (low.0.min(p.0), low.1.min(p.1));
                high = (high.0.max(p.0), high.1.max(p.1));
            }
            net.weight * ((high.0 - low.0) + (high.1 - low.1))
        })
        .sum()
}

fn value(cells: &[(f64, f64)], nets: &[Net], gamma: f64) -> f64 {
    evaluate(cells, nets, gamma).unwrap().value
}

/// `cells` with one coordinate of cell `index` moved by `delta`.
fn shifted(cells: &[(f64, f64)], index: usize, axis: usize, delta: f64) -> Vec<(f64, f64)> {
    let mut cells = cells.to_vec();
    if axis == 0 {
        cells[index].0 += delta;
    } else {
        cells[index].1 += delta;
    }
    cells
}

/// Central differences of the objective with step `h`, for the listed cells.
fn central_differences(
    problem: &Problem,
    gamma: f64,
    h: f64,
    indices: &[usize],
) -> Vec<(f64, f64)> {
    indices
        .iter()
        .map(|&index| {
            let difference = |axis| {
                (value(
                    &shifted(&problem.cells, index, axis, h),
                    &problem.nets,
                    gamma,
                ) - value(
                    &shifted(&problem.cells, index, axis, -h),
                    &problem.nets,
                    gamma,
                )) / (2.0 * h)
            };
            (difference(0), difference(1))
        })
        .collect()
}

fn all_cells(problem: &Problem) -> Vec<usize> {
    (0..problem.cells.len()).collect()
}

/// Every analytic gradient of the listed cells matches its central
/// difference. The objective is finite, strictly between zero and exact
/// HPWL, and has a nonzero gradient, so a trivial objective cannot pass.
fn check_gradients(problem: &Problem, gamma: f64, h: f64, indices: &[usize]) {
    let objective = evaluate(&problem.cells, &problem.nets, gamma).unwrap();
    let exact = hpwl(&problem.cells, &problem.nets);
    assert!(
        objective.value.is_finite() && objective.value > 0.0 && objective.value < exact,
        "value {} is not between zero and HPWL {}",
        objective.value,
        exact
    );
    let magnitude: f64 = objective
        .gradient
        .iter()
        .map(|g| g.0.abs() + g.1.abs())
        .sum();
    assert!(magnitude > 0.0, "every gradient is zero");
    let numeric = central_differences(problem, gamma, h, indices);
    for (&index, numeric) in indices.iter().zip(numeric) {
        let analytic = objective.gradient[index];
        for (name, a, n) in [("x", analytic.0, numeric.0), ("y", analytic.1, numeric.1)] {
            let error = (a - n).abs();
            let bound = (RELATIVE_ERROR * a.abs().max(n.abs())).max(ABSOLUTE_ERROR);
            assert!(
                error <= bound,
                "cell {index} {name}: analytic {a}, central difference {n}, error {error} above {bound}"
            );
        }
    }
}

fn assert_relative(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance * actual.abs().max(expected.abs()),
        "{actual} is not within {tolerance} of {expected}"
    );
}

/// `L * tanh(L / (2 * gamma))` for two pins `L` apart on one axis, and its
/// derivative with respect to `L`.
fn two_pin(length: f64, gamma: f64) -> (f64, f64) {
    let u = length / (2.0 * gamma);
    let t = u.tanh();
    (length * t, t + u * (1.0 - t * t))
}

/// The same objective twice over: every value bit-identical.
fn assert_same_bits(first: &Objective, second: &Objective) {
    assert_eq!(first.value.to_bits(), second.value.to_bits(), "value");
    assert_eq!(first.gradient.len(), second.gradient.len());
    for (index, (a, b)) in first.gradient.iter().zip(&second.gradient).enumerate() {
        assert_eq!(a.0.to_bits(), b.0.to_bits(), "x gradient of cell {index}");
        assert_eq!(a.1.to_bits(), b.1.to_bits(), "y gradient of cell {index}");
    }
}

#[test]
fn two_pin_nets_match_their_closed_form() {
    let gamma = 2.0;
    for ratio in [0.01, 0.1, 1.0, 5.0, 50.0] {
        let length = ratio * gamma;
        let cells = [(0.0, 7.0), (length, 7.0)];
        let nets = [net(
            1.0,
            vec![movable(0, (0.0, 0.0)), movable(1, (0.0, 0.0))],
        )];
        let objective = evaluate(&cells, &nets, gamma).unwrap();
        let (value, slope) = two_pin(length, gamma);
        assert_relative(objective.value, value, 1e-9);
        assert_relative(objective.gradient[0].0, -slope, 1e-9);
        assert_relative(objective.gradient[1].0, slope, 1e-9);
        assert_eq!(objective.gradient[0].1, 0.0);
        assert_eq!(objective.gradient[1].1, 0.0);
    }
}

#[test]
fn gradients_match_central_differences_on_seeded_random_nets() {
    // Spans of about ten gamma: most pins still shape the soft extremes.
    let problem = random_problem(0x0D1C_E202, 40, 60, 6, 200.0, true);
    check_gradients(&problem, 20.0, 1e-3, &all_cells(&problem));
    // Spans of about two hundred gamma: the extreme pins carry the gradient.
    let problem = random_problem(0x0B0A_2D1E, 30, 40, 5, 200.0, true);
    check_gradients(&problem, 1.0, 2e-4, &all_cells(&problem));
}

#[test]
fn a_weighted_net_with_fixed_pins_and_several_cell_pins_differentiates() {
    let problem = Problem {
        cells: vec![(10.0, 20.0), (30.0, 5.0), (50.0, 50.0)],
        nets: vec![net(
            2.5,
            vec![
                movable(0, (0.0, 0.0)),
                movable(0, (3.0, -4.0)),
                movable(1, (1.0, 1.0)),
                fixed((80.0, 20.0)),
                fixed((12.0, 90.0)),
            ],
        )],
    };
    let objective = evaluate(&problem.cells, &problem.nets, 5.0).unwrap();
    // Both pinned cells move the value on both axes; the unconnected cell
    // does not.
    assert!(objective.gradient[..2]
        .iter()
        .all(|g| g.0 != 0.0 && g.1 != 0.0));
    assert_eq!(objective.gradient[2], (0.0, 0.0));
    check_gradients(&problem, 5.0, 1e-4, &[0, 1, 2]);
}

#[test]
fn the_smooth_value_stays_below_hpwl_and_converges_as_gamma_shrinks() {
    let problem = random_problem(0x0C04_E27E, 12, 8, 9, 100.0, true);
    let exact = hpwl(&problem.cells, &problem.nets);
    let mut previous = 0.0;
    let mut gamma = 100.0;
    for _ in 0..12 {
        let value = value(&problem.cells, &problem.nets, gamma);
        assert!(
            value <= exact,
            "gamma {gamma}: {value} exceeds HPWL {exact}"
        );
        assert!(
            value >= previous,
            "gamma {gamma}: {value} below {previous} at a larger gamma"
        );
        previous = value;
        gamma /= 4.0;
    }
    assert_relative(previous, exact, 1e-12);

    // Two distinct extreme pins a distance L apart: the gap below exact
    // HPWL is 2 L / (e^(L / gamma) + 1) per unit of weight, and shrinks.
    let cells = [(0.0, 0.0), (30.0, 0.0)];
    let nets = [net(
        2.0,
        vec![movable(0, (0.0, 0.0)), movable(1, (0.0, 0.0))],
    )];
    let mut previous_gap = f64::INFINITY;
    for gamma in [30.0, 6.0, 1.0, 0.125, 1e-4] {
        let gap = 60.0 - value(&cells, &nets, gamma);
        let closed = 2.0 * 2.0 * 30.0 / ((30.0 / gamma).exp() + 1.0);
        // A gap is resolved to the rounding of the value, about 7e-15 here.
        assert!(
            (gap - closed).abs() <= 1e-9 * closed + 1e-13,
            "gamma {gamma}: gap {gap} against closed form {closed}"
        );
        assert!(gap <= previous_gap, "gamma {gamma}: gap {gap} grew");
        previous_gap = gap;
    }
    assert_eq!(value(&cells, &nets, 1e-4), 60.0);
}

#[test]
fn translating_every_pin_changes_neither_value_nor_gradient() {
    let gamma = 3.0;

    // Exact arithmetic: every coordinate stays a short binary fraction.
    let problem = Problem {
        cells: vec![(0.0, 0.0), (12.5, 3.25), (40.0, 17.5), (63.75, 44.0)],
        nets: vec![
            net(
                1.5,
                vec![
                    movable(0, (0.5, 0.25)),
                    movable(1, (-1.0, 2.0)),
                    movable(3, (0.0, 0.0)),
                    fixed((70.0, 2.5)),
                ],
            ),
            net(
                0.75,
                vec![
                    movable(2, (0.25, -0.5)),
                    movable(2, (3.0, 3.0)),
                    movable(0, (0.0, 0.0)),
                ],
            ),
            net(2.0, vec![movable(1, (0.0, 0.0)), fixed((12.5, 3.25))]),
        ],
    };
    let before = evaluate(&problem.cells, &problem.nets, gamma).unwrap();
    let moved = translated(&problem, (4096.5, -8192.25));
    let after = evaluate(&moved.cells, &moved.nets, gamma).unwrap();
    assert!(before.value > 0.0 && before.gradient.iter().any(|g| g.0 != 0.0));
    assert_same_bits(&before, &after);

    // Coordinates near 3e6 resolve about 5e-10, so only the rounding of the
    // shifted sums can differ.
    let problem = random_problem(0x5A1F_7E1D, 24, 30, 7, 200.0, true);
    let before = evaluate(&problem.cells, &problem.nets, gamma).unwrap();
    let moved = translated(&problem, (1e6 + 0.1, -3e6 - 0.3));
    let after = evaluate(&moved.cells, &moved.nets, gamma).unwrap();
    assert!(before.value > 0.0 && before.gradient.iter().any(|g| g.0 != 0.0));
    assert_relative(after.value, before.value, 1e-10);
    for (index, (a, b)) in before.gradient.iter().zip(&after.gradient).enumerate() {
        assert!((a.0 - b.0).abs() <= 1e-8, "x gradient of cell {index}");
        assert!((a.1 - b.1).abs() <= 1e-8, "y gradient of cell {index}");
    }
}

/// The problem with every cell and every fixed pin moved by `by`. Offsets
/// are kept, so movable pins follow their cells.
fn translated(problem: &Problem, by: (f64, f64)) -> Problem {
    Problem {
        cells: problem
            .cells
            .iter()
            .map(|c| (c.0 + by.0, c.1 + by.1))
            .collect(),
        nets: problem
            .nets
            .iter()
            .map(|net| Net {
                weight: net.weight,
                pins: net
                    .pins
                    .iter()
                    .map(|pin| match *pin {
                        Pin::Fixed { position } => fixed((position.0 + by.0, position.1 + by.1)),
                        other => other,
                    })
                    .collect(),
            })
            .collect(),
    }
}

#[test]
fn gradients_sum_to_zero_without_fixed_pins() {
    let problem = random_problem(0x05A0_2E00, 40, 60, 6, 200.0, false);
    let objective = evaluate(&problem.cells, &problem.nets, 20.0).unwrap();
    let mut sum = (0.0, 0.0);
    let mut magnitude = 0.0;
    for g in &objective.gradient {
        sum = (sum.0 + g.0, sum.1 + g.1);
        magnitude += g.0.abs() + g.1.abs();
    }
    let bound = 1e-12 * (1.0 + magnitude);
    assert!(magnitude > 0.0, "every gradient is zero");
    assert!(
        sum.0.abs() <= bound && sum.1.abs() <= bound,
        "sums {sum:?} above {bound}"
    );
    check_gradients(&problem, 20.0, 1e-3, &all_cells(&problem));
}

#[test]
fn fixed_pins_change_the_value_and_receive_no_gradient() {
    let cells = [(0.0, 0.0), (10.0, 0.0), (40.0, 40.0)];
    let gamma = 2.0;
    let pins = || vec![movable(0, (0.0, 0.0)), movable(1, (0.0, 0.0))];
    let without = evaluate(&cells, &[net(1.0, pins())], gamma).unwrap();

    let mut with = pins();
    with.push(fixed((60.0, 0.0)));
    let problem = Problem {
        cells: cells.to_vec(),
        nets: vec![net(1.0, with)],
    };
    let with = evaluate(&problem.cells, &problem.nets, gamma).unwrap();
    assert!(with.value > without.value);
    assert_eq!(with.gradient[2], (0.0, 0.0));
    assert!(with.gradient[0].0 < 0.0 && with.gradient[1].0 > 0.0);
    check_gradients(&problem, gamma, 1e-4, &[0, 1, 2]);

    // Only fixed pins, 5 apart on each axis: wirelength, no gradient.
    let only_fixed = [net(1.0, vec![fixed((0.0, 0.0)), fixed((5.0, 5.0))])];
    assert_eq!(
        evaluate(&cells, &only_fixed, gamma).unwrap(),
        Objective {
            value: 2.0 * two_pin(5.0, gamma).0,
            gradient: vec![(0.0, 0.0); 3]
        }
    );
}

#[test]
fn several_pins_on_one_cell_accumulate_into_its_gradient() {
    let gamma = 4.0;
    let shared = Problem {
        cells: vec![(0.0, 0.0), (30.0, 0.0)],
        nets: vec![net(
            1.5,
            vec![
                movable(0, (0.0, 0.0)),
                movable(0, (10.0, 2.0)),
                movable(1, (0.0, 0.0)),
            ],
        )],
    };
    let split = Problem {
        cells: vec![(0.0, 0.0), (0.0, 0.0), (30.0, 0.0)],
        nets: vec![net(
            1.5,
            vec![
                movable(0, (0.0, 0.0)),
                movable(1, (10.0, 2.0)),
                movable(2, (0.0, 0.0)),
            ],
        )],
    };
    let shared = evaluate(&shared.cells, &shared.nets, gamma).unwrap();
    let split = evaluate(&split.cells, &split.nets, gamma).unwrap();
    assert!(shared.value > 0.0 && shared.gradient[0].0 != 0.0 && shared.gradient[0].1 != 0.0);
    assert_eq!(shared.value.to_bits(), split.value.to_bits());
    assert_eq!(
        shared.gradient[0].0.to_bits(),
        (split.gradient[0].0 + split.gradient[1].0).to_bits()
    );
    assert_eq!(
        shared.gradient[0].1.to_bits(),
        (split.gradient[0].1 + split.gradient[1].1).to_bits()
    );
    assert_eq!(shared.gradient[1], split.gradient[2]);
}

#[test]
fn coincident_single_pin_and_high_fanout_nets_stay_finite() {
    let gamma = 3.0;

    // Four coincident pins on three cells and one fixed position.
    let cells = [(3.0, 4.0), (5.0, 6.0), (9.0, 9.0)];
    let nets = [net(
        1.0,
        vec![
            movable(0, (1.0, 1.0)),
            movable(1, (-1.0, -1.0)),
            fixed((4.0, 5.0)),
            movable(2, (-5.0, -4.0)),
        ],
    )];
    assert_eq!(
        evaluate(&cells, &nets, gamma).unwrap(),
        Objective {
            value: 0.0,
            gradient: vec![(0.0, 0.0); 3]
        }
    );

    // One-pin nets, movable and fixed.
    let singles = [
        net(2.0, vec![movable(0, (0.0, 0.0))]),
        net(1.0, vec![fixed((7.0, 8.0))]),
    ];
    assert_eq!(
        evaluate(&cells, &singles, gamma).unwrap(),
        Objective {
            value: 0.0,
            gradient: vec![(0.0, 0.0); 3]
        }
    );

    // A 1024-pin net over a 32 by 32 grid of cells.
    let side = 32;
    let problem = Problem {
        cells: (0..side * side)
            .map(|i| ((i % side) as f64 * 7.3, (i / side) as f64 * 7.3))
            .collect(),
        nets: vec![net(
            1.0,
            (0..side * side).map(|i| movable(i, (0.5, 0.5))).collect(),
        )],
    };
    let objective = evaluate(&problem.cells, &problem.nets, gamma).unwrap();
    assert!(objective.value.is_finite() && objective.value > 0.0);
    assert!(objective
        .gradient
        .iter()
        .all(|g| g.0.is_finite() && g.1.is_finite()));
    let sum_x: f64 = objective.gradient.iter().map(|g| g.0).sum();
    let sum_y: f64 = objective.gradient.iter().map(|g| g.1).sum();
    assert!(
        sum_x.abs() <= 1e-12 && sum_y.abs() <= 1e-12,
        "sums {sum_x} and {sum_y}"
    );
    check_gradients(
        &problem,
        gamma,
        1e-4,
        &[0, 1, 15, 16, 17, 31, 32, 500, 511, 512, 513, 1000, 1023],
    );
}

#[test]
fn spans_far_larger_than_gamma_stay_finite() {
    let gamma = 1.0;
    for length in [1e6, 1e12, 1e300] {
        let cells = [(0.0, 0.0), (length, 0.0), (0.5 * length, -0.25 * length)];
        let nets = [net(
            2.0,
            vec![
                movable(0, (0.0, 0.0)),
                movable(1, (0.0, 0.0)),
                movable(2, (0.0, 0.0)),
                fixed((-length / 3.0, length / 6.0)),
            ],
        )];
        let objective = evaluate(&cells, &nets, gamma).unwrap();
        assert_relative(objective.value, hpwl(&cells, &nets), 1e-12);
        assert!(objective
            .gradient
            .iter()
            .all(|g| g.0.is_finite() && g.1.is_finite()));
    }

    // A span beyond the floating-point range has an infinite wirelength, as
    // its HPWL does, and finite gradients.
    let cells = [(-f64::MAX, 0.0), (f64::MAX, 0.0)];
    let nets = [net(
        1.0,
        vec![movable(0, (0.0, 0.0)), movable(1, (0.0, 0.0))],
    )];
    let objective = evaluate(&cells, &nets, gamma).unwrap();
    assert_eq!(objective.value, hpwl(&cells, &nets));
    assert!(objective
        .gradient
        .iter()
        .all(|g| g.0.is_finite() && g.1.is_finite()));
}

#[test]
fn invalid_inputs_return_typed_errors() {
    let cells = [(0.0, 0.0), (1.0, f64::NAN)];
    let good = || net(1.0, vec![movable(0, (0.0, 0.0)), fixed((1.0, 1.0))]);

    for gamma in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert_eq!(
            evaluate(&cells[..1], &[good()], gamma),
            Err(WirelengthError::NonFiniteGamma)
        );
    }
    for gamma in [0.0, -0.0, -1.0] {
        assert_eq!(
            evaluate(&cells[..1], &[good()], gamma),
            Err(WirelengthError::NonPositiveGamma)
        );
    }
    assert_eq!(
        evaluate(&cells, &[good()], 1.0),
        Err(WirelengthError::NonFiniteCell { cell: 1 })
    );
    assert_eq!(
        evaluate(&cells[..1], &[net(1.0, vec![]), good()], 1.0),
        Err(WirelengthError::EmptyNet { net: 0 })
    );
    for weight in [-0.5, f64::NAN, f64::INFINITY] {
        assert_eq!(
            evaluate(&cells[..1], &[net(weight, vec![fixed((0.0, 0.0))])], 1.0),
            Err(WirelengthError::InvalidWeight { net: 0 })
        );
    }
    assert_eq!(
        evaluate(
            &cells[..1],
            &[net(
                1.0,
                vec![movable(0, (0.0, 0.0)), movable(3, (0.0, 0.0))]
            )],
            1.0
        ),
        Err(WirelengthError::UnknownCell {
            net: 0,
            pin: 1,
            cell: 3
        })
    );
    assert_eq!(
        evaluate(&cells[..1], &[net(1.0, vec![fixed((f64::NAN, 0.0))])], 1.0),
        Err(WirelengthError::NonFinitePin { net: 0, pin: 0 })
    );
    assert_eq!(
        evaluate(
            &cells[..1],
            &[net(1.0, vec![movable(0, (0.0, f64::INFINITY))])],
            1.0
        ),
        Err(WirelengthError::NonFinitePin { net: 0, pin: 0 })
    );

    // The first defect in input order is the one reported.
    assert_eq!(
        evaluate(
            &cells[..1],
            &[good(), net(1.0, vec![]), net(-1.0, vec![])],
            1.0
        ),
        Err(WirelengthError::EmptyNet { net: 1 })
    );
    assert_eq!(
        evaluate(&cells[..1], &[good()], f64::NAN),
        Err(WirelengthError::NonFiniteGamma)
    );

    let error = WirelengthError::UnknownCell {
        net: 0,
        pin: 1,
        cell: 3,
    };
    assert_eq!(
        error.to_string(),
        "pin 1 of net 0 names cell 3, which does not exist"
    );
    fn is_error<E: std::error::Error>(_: &E) {}
    is_error(&error);
}

#[test]
fn an_empty_netlist_and_zero_weight_nets_contribute_nothing() {
    assert_eq!(
        evaluate(&[], &[], 1.0).unwrap(),
        Objective {
            value: 0.0,
            gradient: vec![]
        }
    );
    let problem = random_problem(0x02E0_0E00, 8, 10, 5, 100.0, true);
    assert_eq!(
        evaluate(&problem.cells, &[], 1.0).unwrap(),
        Objective {
            value: 0.0,
            gradient: vec![(0.0, 0.0); 8]
        }
    );

    let zero = net(
        0.0,
        vec![
            movable(0, (0.0, 0.0)),
            movable(1, (0.0, 0.0)),
            fixed((50.0, 50.0)),
        ],
    );
    assert_eq!(
        evaluate(&problem.cells, std::slice::from_ref(&zero), 1.0).unwrap(),
        Objective {
            value: 0.0,
            gradient: vec![(0.0, 0.0); 8]
        }
    );
    let mut nets = vec![zero];
    nets.extend(problem.nets.iter().cloned());
    assert_eq!(
        evaluate(&problem.cells, &nets, 1.0).unwrap(),
        evaluate(&problem.cells, &problem.nets, 1.0).unwrap()
    );
}

#[test]
fn repeated_and_concurrent_evaluations_are_bit_identical() {
    let problem = random_problem(0x1DE7_71A7, 30, 40, 7, 150.0, true);
    let gamma = 4.0;
    let first = evaluate(&problem.cells, &problem.nets, gamma).unwrap();
    assert!(first.value > 0.0 && first.gradient.iter().any(|g| g.0 != 0.0));
    assert_same_bits(
        &first,
        &evaluate(&problem.cells, &problem.nets, gamma).unwrap(),
    );

    // Two evaluations in flight at once see no shared state.
    let shared = std::sync::Arc::new(problem);
    let workers: Vec<_> = (0..2)
        .map(|_| {
            let shared = shared.clone();
            thread::spawn(move || evaluate(&shared.cells, &shared.nets, gamma).unwrap())
        })
        .collect();
    for worker in workers {
        assert_same_bits(&first, &worker.join().unwrap());
    }
}

fn two_cells(weight: f64) -> Net {
    net(weight, vec![movable(0, (0.0, 0.0)), movable(1, (0.0, 0.0))])
}

#[test]
fn representable_weighted_results_survive_unweighted_overflow() {
    // Each extent is representable and their sum is not.
    let cells = [(0.0, 0.0), (1e308, 1e308)];
    let objective = evaluate(&cells, &[two_cells(0.25)], 1.0).unwrap();
    assert_relative(objective.value, 5e307, 1e-12);
    assert_eq!(objective.gradient, vec![(-0.25, -0.25), (0.25, 0.25)]);
    // A disabled net of that geometry leaves the rest of the objective alone.
    let disabled = evaluate(&cells, &[two_cells(0.0)], 1.0).unwrap();
    assert_eq!(disabled.value, 0.0);
    assert_eq!(disabled.gradient, vec![(0.0, 0.0); 2]);

    // One extent is itself beyond the floating-point range.
    let cells = [(-1e308, 0.0), (1e308, 0.0)];
    let objective = evaluate(&cells, &[two_cells(0.5)], 1e308).unwrap();
    let u = 1.0f64;
    assert_relative(objective.value, 1e308 * u.tanh(), 1e-12);
    let slope = 0.5 * (u.tanh() + u * (1.0 - u.tanh() * u.tanh()));
    assert_relative(objective.gradient[0].0, -slope, 1e-12);
    assert_relative(objective.gradient[1].0, slope, 1e-12);
}

#[test]
fn a_pin_position_that_overflows_is_an_error() {
    let cells = [(1e308, 0.0)];
    let nets = [net(1.0, vec![movable(0, (1e308, 0.0))])];
    assert_eq!(
        evaluate(&cells, &nets, 1.0),
        Err(WirelengthError::NonFinitePin { net: 0, pin: 0 })
    );
}

#[test]
fn a_gamma_far_larger_than_the_span_keeps_value_and_gradient() {
    let cells = [(1.0, 0.0)];
    for scale in [1e9, 1e17, 1e200, 1e308] {
        let nets = [net(scale, vec![fixed((0.0, 0.0)), movable(0, (0.0, 0.0))])];
        let objective = evaluate(&cells, &nets, scale).unwrap();
        // weight * L * tanh(L / (2 gamma)) is L^2 / 2 here, with slope L.
        assert_relative(objective.value, 0.5, 1e-9);
        assert_relative(objective.gradient[0].0, 1.0, 1e-9);
    }
}

#[test]
fn gradients_match_central_differences_when_gamma_exceeds_every_span() {
    let problem = random_problem(0x1A26_E6A3, 20, 30, 7, 200.0, true);
    check_gradients(&problem, 500.0, 1e-2, &all_cells(&problem));
}
