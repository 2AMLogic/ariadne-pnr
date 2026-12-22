use ariadne_pnr::place::density::{evaluate, Rect};

fn rect(x: f64, y: f64, width: f64, height: f64) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}

fn close(actual: f64, expected: f64, tolerance: f64) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{actual} != {expected} (tol {tolerance})"
    );
}

#[test]
fn charge_and_overflow_at_region_edges() {
    let region = rect(10.0, -2.0, 4.0, 2.0);
    let movable = [rect(10.0, -2.0, 1.0, 2.0)];
    let filler = [rect(13.0, -2.0, 1.0, 2.0)];
    let without_fixed = evaluate(region, (2, 1), &movable, &[], &filler, 0.5).unwrap();
    assert_eq!(without_fixed.energy, 0.0);
    let result = evaluate(region, (2, 1), &movable, &movable, &filler, 0.5).unwrap();
    assert_eq!(result.density, [1.0, 0.5]);
    close(result.density.iter().sum::<f64>() * 4.0, 6.0, 1e-14);
    assert_eq!(result.movable_gradient.len(), 1);
    assert_eq!(result.filler_gradient.len(), 1);
    assert!(result.energy > 0.0);
    // First bin has 2 movable area and capacity 0.5 * (4 - 2) = 1.
    assert_eq!(result.overflow, 0.5);
}

#[test]
fn overflow_uses_physical_area_and_caps_fixed_blockage() {
    let region = rect(0.0, 0.0, 4.0, 2.0);
    let small = rect(1.5, 0.5, 0.5, 1.0);
    let blockage = rect(0.0, 0.0, 2.0, 2.0);
    let filler = rect(2.0, 0.0, 2.0, 2.0);
    let result = evaluate(region, (2, 1), &[small], &[blockage; 2], &[filler], 0.75).unwrap();
    // All of small's physical area is blocked even though smoothing puts
    // charge in bin 1. Its original area also survives smoothing on both axes.
    assert_eq!(result.overflow, 1.0);
    assert_eq!(result.density, [2.0 + 0.125 * 0.625, 1.0 + 0.125 * 0.375]);
    let empty = evaluate(region, (2, 1), &[], &[blockage], &[filler], 0.75).unwrap();
    assert_eq!(empty.overflow, 0.0);
}

#[test]
fn uniform_density_gives_zero_energy_and_gradient() {
    let region = rect(0.0, 0.0, 8.0, 2.0);
    let cells: Vec<_> = (0..4)
        .map(|i| rect(2.0 * i as f64, 0.0, 2.0, 2.0))
        .collect();
    for grid in [(1, 1), (4, 1), (1, 8), (4, 8)] {
        let r = evaluate(region, grid, &cells, &[], &[], 1.0).unwrap();
        assert!(r.density.iter().all(|&d| d == 1.0));
        assert!(r.potential.iter().all(|&p| p == 0.0));
        assert_eq!(r.energy, 0.0);
        assert_eq!(r.movable_gradient, [(0.0, 0.0); 4]);
    }
}

#[test]
fn descent_separates_two_overlapping_equal_cells() {
    let region = rect(0.0, 0.0, 8.0, 1.0);
    let movable = [rect(2.25, 0.0, 2.0, 1.0), rect(3.75, 0.0, 2.0, 1.0)];
    let r = evaluate(region, (8, 1), &movable, &[], &[], 1.0).unwrap();
    let [left, right] = r.movable_gradient[..] else {
        panic!("missing gradients")
    };
    assert!(left.0 > 0.0 && right.0 < 0.0);
    close(left.0, -right.0, 1e-13);
    assert_eq!((left.1, right.1), (0.0, 0.0));
}

#[test]
fn mirror_reflects_potential_and_gradient_components() {
    let region = rect(0.0, 0.0, 8.0, 4.0);
    let m = rect(2.375, 0.375, 2.25, 0.75);
    let f = rect(0.75, 0.5, 3.0, 1.75);
    let fill = rect(4.375, 1.125, 0.5, 2.25);
    let run = |m, f, fill| evaluate(region, (8, 4), &[m], &[f], &[fill], 0.7).unwrap();
    let reference = run(m, f, fill);
    for (flip_x, flip_y) in [(true, false), (false, true), (true, true)] {
        let flip = |r: Rect| Rect {
            x: if flip_x {
                region.width - r.width - r.x
            } else {
                r.x
            },
            y: if flip_y {
                region.height - r.height - r.y
            } else {
                r.y
            },
            ..r
        };
        let other = run(flip(m), flip(f), flip(fill));
        close(reference.energy, other.energy, 1e-13);
        for j in 0..4 {
            for i in 0..8 {
                let k = (if flip_y { 3 - j } else { j }) * 8 + if flip_x { 7 - i } else { i };
                close(other.potential[k], reference.potential[j * 8 + i], 1e-13);
            }
        }
        for (a, b) in [
            (reference.movable_gradient[0], other.movable_gradient[0]),
            (reference.filler_gradient[0], other.filler_gradient[0]),
        ] {
            close(a.0, if flip_x { -b.0 } else { b.0 }, 1e-13);
            close(a.1, if flip_y { -b.1 } else { b.1 }, 1e-13);
        }
    }
}

#[test]
fn seeded_movables_and_fillers_match_energy_differences_and_repeat_bitwise() {
    let region = rect(-9.0, 6.0, 24.0, 16.0);
    let mut seed = 0xb65b_2f1a_u32;
    let mut draw = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        seed >> 8
    };
    // In bin units: widths in eighths, origins at odd multiples of 1/128.
    // Every original or widened edge clears any bin boundary by >= 1/128.
    let mut axis = |bin_size: f64| {
        let size = f64::from(1 + draw() % 23) / 8.0;
        let pos = 0.5 + f64::from(1 + 2 * (draw() % 255)) / 128.0;
        (pos * bin_size, size * bin_size)
    };
    let mut random_rect = || {
        let (x, width) = axis(3.0);
        let (y, height) = axis(2.0);
        rect(region.x + x, region.y + y, width, height)
    };
    for _ in 0..12 {
        let cells: Vec<_> = (0..7).map(|_| random_rect()).collect();
        let fixed = [random_rect(), random_rect()];
        let run = |cells: &[Rect]| {
            evaluate(region, (8, 8), &cells[..5], &fixed, &cells[5..], 0.7).unwrap()
        };
        let r = run(&cells);
        let repeat = run(&cells);
        let bits = |r: &ariadne_pnr::place::density::Density| {
            r.density
                .iter()
                .chain(&r.potential)
                .copied()
                .chain([r.energy, r.overflow])
                .chain(
                    r.movable_gradient
                        .iter()
                        .chain(&r.filler_gradient)
                        .flat_map(|&(x, y)| [x, y]),
                )
                .map(f64::to_bits)
                .collect::<Vec<_>>()
        };
        assert_eq!(bits(&r), bits(&repeat));
        let total_area: f64 = cells.iter().chain(&fixed).map(|c| c.width * c.height).sum();
        close(r.density.iter().sum::<f64>() * 6.0, total_area, 1e-12);
        for (i, &(gx, gy)) in r
            .movable_gradient
            .iter()
            .chain(&r.filler_gradient)
            .enumerate()
        {
            for (horizontal, analytic) in [(true, gx), (false, gy)] {
                let energy = |delta: f64| {
                    let mut shifted = cells.clone();
                    if horizontal {
                        shifted[i].x += delta;
                    } else {
                        shifted[i].y += delta;
                    }
                    run(&shifted).energy
                };
                let step = 1.0 / 256.0;
                let numeric = (energy(step) - energy(-step)) / (2.0 * step);
                close(analytic, numeric, (numeric.abs() * 1e-6).max(1e-9));
            }
        }
    }
}

#[test]
fn one_sided_gradient_at_deposited_edges_and_walls() {
    let region = rect(0.0, 0.0, 8.0, 1.0);
    let fixed = [rect(0.375, 0.0, 2.25, 1.0)];
    // The first two cells have both deposited edges on bin boundaries. The
    // next two just start/stop sliding the widened footprint at a wall.
    for (x, w, direction) in [
        (2.0, 2.0, 1.0),
        (3.25, 0.5, 1.0),
        (0.25, 0.5, 1.0),
        (7.25, 0.5, 1.0),
        (0.0, 0.5, 1.0),
        (7.5, 0.5, -1.0),
        (6.0, 2.0, -1.0),
    ] {
        let run = |delta| {
            evaluate(
                region,
                (8, 1),
                &[rect(x + delta, 0.0, w, 1.0)],
                &fixed,
                &[],
                1.0,
            )
            .unwrap()
        };
        let h = direction / 1024.0;
        let r = run(0.0);
        // The quadratic term cancels in the three-point one-sided stencil.
        let expected = (-3.0 * r.energy + 4.0 * run(h).energy - run(2.0 * h).energy) / (2.0 * h);
        close(r.movable_gradient[0].0, expected, 2e-11);
    }
}

#[test]
fn tiny_fixed_rect_inside_one_bin_keeps_its_area() {
    let region = rect(0.0, 0.0, 4.0, 1.0);
    let fixed = rect(2.125, 0.0, 1e-18, 1.0);
    let result = evaluate(region, (4, 1), &[], &[fixed], &[], 1.0).unwrap();
    assert_eq!(result.density, [0.0, 0.0, fixed.width, 0.0]);
}

#[test]
fn invalid_inputs_have_typed_errors() {
    use ariadne_pnr::place::density::{DensityError as E, RectKind};
    let region = rect(0.0, 0.0, 4.0, 2.0);
    let run = |region, bins, target| evaluate(region, bins, &[], &[], &[], target);
    for bins in [(0, 1), (3, 4), (2, 6), (1usize << (usize::BITS - 1), 4)] {
        assert_eq!(run(region, bins, 0.5), Err(E::InvalidGrid));
    }
    for t in [0.0, -0.01, 1.01, f64::NAN, f64::INFINITY] {
        assert_eq!(run(region, (2, 2), t), Err(E::InvalidTarget));
    }
    for bad in [
        Rect {
            x: f64::NAN,
            ..region
        },
        Rect {
            height: 0.0,
            ..region
        },
        Rect {
            width: f64::INFINITY,
            ..region
        },
    ] {
        assert_eq!(run(bad, (2, 2), 0.5), Err(E::InvalidRegion));
        let err = E::InvalidRectangle {
            kind: RectKind::Fixed,
            index: 1,
        };
        assert_eq!(
            evaluate(region, (2, 2), &[], &[region, bad], &[], 1.0),
            Err(err)
        );
    }
    let negative = Rect {
        width: -1.0,
        ..region
    };
    assert_eq!(
        evaluate(region, (2, 2), &[], &[], &[negative], 1.0),
        Err(E::InvalidRectangle {
            kind: RectKind::Filler,
            index: 0
        })
    );
    for outside in [
        Rect { y: -0.1, ..region },
        Rect {
            width: 4.1,
            ..region
        },
        rect(4.0, 0.0, 1e-18, 1.0),
    ] {
        let err = E::OutsideRegion {
            kind: RectKind::Movable,
            index: 0,
        };
        assert_eq!(
            evaluate(region, (2, 2), &[outside], &[], &[], 1.0),
            Err(err)
        );
    }
}
