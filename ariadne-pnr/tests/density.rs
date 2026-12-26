use ariadne_pnr::place::density::{evaluate, evaluate_capped, reduction, Capped, Rect};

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

/// Eight unit sites in a row, one bin per site, with a 50 percent cap over
/// the middle four, sites 1 to 4: two sites of capacity inside and the four
/// outside unchanged, which a full row of eight cells shows as two sites of
/// excess.
#[test]
fn capped_rectangles_lower_capacity_once_and_only_where_they_reach() {
    use ariadne_pnr::place::density::{reduction, DensityError, RectKind};

    let region = rect(0.0, 0.0, 8.0, 1.0);
    let cap = |x: f64, width: f64, density: f64| Capped {
        rect: rect(x, 0.0, width, 1.0),
        density,
    };
    let half = cap(1.0, 4.0, 0.5);
    // The capacity the cap takes: half of its four sites.
    assert_eq!(reduction(region, &[], &[half], 1.0), 2.0);
    assert_eq!(reduction(region, &[], &[], 1.0), 0.0);
    // A cap no stricter than the target takes nothing; a stricter one
    // takes the difference.
    assert_eq!(reduction(region, &[], &[half], 0.4), 0.0);
    assert_eq!(reduction(region, &[], &[cap(1.0, 4.0, 0.2)], 0.4), 0.8);
    // Zero percent is a keep-out's share and 100 percent nothing.
    assert_eq!(reduction(region, &[], &[cap(1.0, 4.0, 0.0)], 1.0), 4.0);
    assert_eq!(reduction(region, &[], &[cap(1.0, 4.0, 1.0)], 1.0), 0.0);
    // A repeated rectangle takes once, and where two overlap the stricter
    // one alone sets the capacity: site 1 loses 1/2, sites 2 and 3 3/4.
    assert_eq!(reduction(region, &[], &[half, half], 1.0), 2.0);
    assert_eq!(
        reduction(region, &[], &[cap(1.0, 2.0, 0.5), cap(2.0, 2.0, 0.25)], 1.0),
        2.0
    );
    // Over a fixed rectangle the cap takes nothing: site 2 blocked leaves
    // sites 1, 3 and 4 under the cap, one and a half sites.
    let blocked = [rect(2.0, 0.0, 1.0, 1.0)];
    assert_eq!(reduction(region, &[], &[half], 1.0) - 0.5, 1.5);
    assert_eq!(reduction(region, &blocked, &[half], 1.0), 1.5);

    // One bin per site: a cell filling a capped site exceeds its half, so
    // a full row of eight has two sites of movable area over the capacity,
    // which is the overflow in full.
    let cells: Vec<_> = (0..8).map(|i| rect(i as f64, 0.0, 1.0, 1.0)).collect();
    let full = evaluate_capped(region, (8, 1), &cells, &[], &[], &[half], 1.0).unwrap();
    assert_eq!(full.overflow, 0.25);

    // Two bins of four sites: the rectangle crosses their edge and takes
    // one and a half sites from the left bin and half a site from the
    // right, no more. A full bin of four cells has that much excess on
    // either side.
    let left = rect(0.0, 0.0, 4.0, 1.0);
    let right = rect(4.0, 0.0, 4.0, 1.0);
    for (cells, excess) in [
        (vec![left], 0.375),
        (vec![right], 0.125),
        (vec![left, right], 0.25),
    ] {
        let r = evaluate_capped(region, (2, 1), &cells, &[], &[], &[half], 1.0).unwrap();
        assert_eq!(r.overflow, excess);
    }
    // Two sites of cells inside the cap and three outside it fit: no
    // overflow. A third site inside is half a site over its bin.
    let fit = [rect(1.0, 0.0, 2.0, 1.0), rect(5.0, 0.0, 3.0, 1.0)];
    let ok = evaluate_capped(region, (2, 1), &fit, &[], &[], &[half], 1.0).unwrap();
    assert_eq!(ok.overflow, 0.0);
    let over = [
        rect(1.0, 0.0, 2.0, 1.0),
        rect(3.0, 0.0, 1.0, 1.0),
        rect(5.0, 0.0, 3.0, 1.0),
    ];
    let over = evaluate_capped(region, (2, 1), &over, &[], &[], &[half], 1.0).unwrap();
    assert_eq!(over.overflow, 0.5 / 6.0);
    // The charge the cap carries for the field is its share of the target,
    // two sites in all.
    let bare = evaluate_capped(region, (2, 1), &[], &[], &[], &[half], 1.0).unwrap();
    assert_eq!(bare.density, [0.375, 0.125]);
    close(bare.density.iter().sum::<f64>() * 4.0, 2.0, 1e-15);
    // With a target of one half the cap of one half takes nothing and
    // carries no charge: the result is the plain kernel's.
    let plain = evaluate_capped(region, (2, 1), &[left, right], &[], &[], &[half], 0.5).unwrap();
    assert_eq!(plain.overflow, 0.5);
    assert_eq!(
        plain,
        evaluate(region, (2, 1), &[left, right], &[], &[], 0.5).unwrap()
    );

    // Without a cap the result is the plain kernel's, byte for byte.
    for grid in [(1, 1), (2, 1), (4, 2)] {
        let a = evaluate(region, grid, &cells, &[], &cells, 0.8).unwrap();
        let b = evaluate_capped(region, grid, &cells, &[], &cells, &[], 0.8).unwrap();
        assert_eq!(a, b);
    }
    // The density must be a fraction; the rectangle must lie inside.
    assert_eq!(
        evaluate_capped(region, (2, 1), &[], &[], &[], &[cap(1.0, 4.0, 1.5)], 1.0),
        Err(DensityError::InvalidCap { index: 0 })
    );
    assert_eq!(
        evaluate_capped(
            region,
            (2, 1),
            &[],
            &[],
            &[],
            &[half, cap(1.5, 4.0, f64::NAN)],
            1.0
        ),
        Err(DensityError::InvalidCap { index: 1 })
    );
    assert_eq!(
        evaluate_capped(region, (2, 1), &[], &[], &[], &[cap(7.0, 2.0, 0.5)], 1.0),
        Err(DensityError::OutsideRegion {
            kind: RectKind::Capped,
            index: 0
        })
    );
}

#[test]
fn capped_widths_below_the_spacing_of_their_position_are_kept() {
    use ariadne_pnr::place::density::reduction;

    let zero = |x: f64, width: f64| Capped {
        rect: rect(x, 0.0, width, 1.0),
        density: 0.0,
    };
    // At 1e16 the far end of a width of 1.5 is not a float of its own.
    let region = rect(1e16, 0.0, 4.0, 1.0);
    let wide = zero(1e16, 1.5);
    assert_eq!(reduction(region, &[], &[wide], 1.0), 1.5);
    let out = evaluate_capped(region, (4, 1), &[], &[], &[], &[wide], 1.0).unwrap();
    assert_eq!(out.density, [1.0, 0.5, 0.0, 0.0]);
    // And a width of 1e-18 at 2.125 rounds away altogether.
    let region = rect(0.0, 0.0, 8.0, 1.0);
    let sliver = zero(2.125, 1e-18);
    assert_eq!(reduction(region, &[], &[sliver], 1.0), 1e-18);
    let out = evaluate_capped(region, (8, 1), &[], &[], &[], &[sliver], 1.0).unwrap();
    assert_eq!(out.density[2], 1e-18);
}

#[test]
fn cap_charge_excludes_fixed_coverage_and_counts_overlaps_once() {
    let region = rect(0.0, 0.0, 2.0, 1.0);
    let left = rect(0.0, 0.0, 1.0, 1.0);
    let cap = Capped {
        rect: left,
        density: 0.5,
    };
    let single = evaluate_capped(region, (2, 1), &[], &[], &[], &[cap], 1.0).unwrap();
    let repeated = evaluate_capped(region, (2, 1), &[], &[], &[], &[cap, cap], 1.0).unwrap();
    assert_eq!(single.density, [0.5, 0.0]);
    assert_eq!(single, repeated);
    let stricter = Capped {
        rect: left,
        density: 0.25,
    };
    let overlap = evaluate_capped(region, (2, 1), &[], &[], &[], &[cap, stricter], 1.0).unwrap();
    assert_eq!(overlap.density, [0.75, 0.0]);
    let fixed = evaluate_capped(region, (2, 1), &[], &[left], &[], &[cap], 1.0).unwrap();
    assert_eq!(
        fixed,
        evaluate(region, (2, 1), &[], &[left], &[], 1.0).unwrap()
    );
}

#[test]
fn an_empty_bin_contributes_no_overflow_with_overlapping_fixed_shapes() {
    let region = rect(0.0, 0.0, 2.0, 1.0);
    let fixed = rect(0.0, 0.0, 0.5, 1.0);
    let movable = rect(1.0, 0.0, 1.0, 1.0);
    let cap = Capped {
        rect: rect(0.5, 0.0, 0.5, 1.0),
        density: 0.0,
    };
    let result = evaluate_capped(
        region,
        (2, 1),
        &[movable],
        &[fixed, fixed],
        &[],
        &[cap],
        1.0,
    )
    .unwrap();
    assert_eq!(result.overflow, 0.0);
}

#[test]
fn cap_charge_is_stable_at_large_origins_and_tiny_targets() {
    let target = f64::from_bits(1);
    for x in [0.0, 1e16] {
        let region = rect(x, 0.0, 4.0, 1.0);
        let cap = Capped {
            rect: rect(x, 0.0, 1.5, 1.0),
            density: 0.0,
        };
        let result = evaluate_capped(region, (4, 1), &[], &[], &[], &[cap], target).unwrap();
        assert_eq!(result.density, [1.0, 0.5, 0.0, 0.0]);
    }
}

#[test]
fn adjacent_caps_stay_distinct_far_from_the_grid_origin() {
    use ariadne_pnr::place::density::reduction;

    let width = 10_000_000_000_000_004.0;
    let region = rect(-1e16, 0.0, width, 1.0);
    let caps = [0.0, 1.0].map(|x| Capped {
        rect: rect(x, 0.0, 1.0, 1.0),
        density: 0.0,
    });
    for fixed in [vec![], vec![caps[1].rect]] {
        let loss = reduction(region, &fixed, &caps, 1.0);
        assert_eq!(loss, 2.0 - fixed.len() as f64);
        for nx in [1, 2, 4] {
            let field = evaluate_capped(region, (nx, 1), &[], &fixed, &[], &caps, 1.0).unwrap();
            let charge: f64 = field.density.iter().sum::<f64>() * (width / nx as f64);
            assert!((charge - 2.0).abs() < 1e-12, "{charge}");
        }
    }
}

#[test]
fn a_cap_crosses_the_unrounded_interior_bin_edge() {
    // In world coordinates the third bin ends at 0.75. Multiplying the
    // bin width by three in isolation rounds the offset up by 0.25.
    let bin = (1_u64 << 50) as f64;
    let region = rect(-3.0 * bin, 0.0, 4.0 * bin + 1.0, 1.0);
    let cap = Capped {
        rect: rect(0.5, 0.0, 0.5, 1.0),
        density: 0.0,
    };
    let field = evaluate_capped(region, (4, 1), &[], &[], &[], &[cap], 1.0).unwrap();
    let quarter = 0.25 / (region.width / 4.0);
    assert_eq!(field.density, [0.0, 0.0, quarter, quarter]);
}

#[test]
fn fixed_footprints_and_caps_share_the_bin_edges() {
    let bin = (1_u64 << 50) as f64;
    let region = rect(-3.0 * bin, 0.0, 4.0 * bin + 1.0, 1.0);
    let at = rect(0.5, 0.0, 0.5, 1.0);
    let cap = Capped {
        rect: at,
        density: 0.0,
    };
    let fixed = evaluate_capped(region, (4, 1), &[], &[at], &[], &[cap], 1.0).unwrap();
    let alone = evaluate_capped(region, (4, 1), &[], &[], &[], &[cap], 1.0).unwrap();
    assert_eq!(fixed.density, alone.density);
}

#[test]
fn a_bin_at_exactly_its_cap_does_not_overflow() {
    let width = (1_u64 << 54) as f64;
    let region = rect(0.0, 0.0, width, 1.0);
    let cap = Capped {
        rect: region,
        density: 1.0 / width,
    };
    let cell = rect(0.0, 0.0, 1.0, 1.0);
    let field = evaluate_capped(region, (1, 1), &[cell], &[], &[], &[cap], 1.0).unwrap();
    assert_eq!(field.overflow, 0.0);
}

#[test]
fn the_least_target_is_not_lost_to_the_order_of_multiplication() {
    let region = rect(0.0, 0.0, 0.125, 8.0);
    let cap = Capped {
        rect: region,
        density: 0.0,
    };
    let least = f64::from_bits(1);
    assert_eq!(reduction(region, &[], &[cap], least), least);
}
