//! Global placement followed by legalization, on the generated benchmarks of
//! `global_place/generate.rs`: a mesh, a systolic array and random logic
//! cones, each with fixed I/O pins and fixed macros, at a few hundred and a
//! few thousand cells. The netlists, the placer and the random baseline all
//! use seed 7 ([`SEED`]). Reproduce the figures with
//!
//! ```text
//! cargo test -p ariadne-pnr --test global_place -- --nocapture --test-threads 2
//! ```
//!
//! Each benchmark prints its cell count, its iterations, its final overflow,
//! its global-placement HPWL, its legalized HPWL, the legalized HPWL of the
//! random baseline and the ratio of the last two; lengths are DEF database
//! units.

#[path = "global_place/generate.rs"]
mod generate;

use ariadne_pnr::def::Orientation;
use ariadne_pnr::def::{
    self, Blockage, Component, ComponentOptions, Design, Halo, Placement, PlacementBlockage,
    PlacementLimit, Position,
};
use ariadne_pnr::lef::{self, Technology};
use ariadne_pnr::legalize::{
    keep_outs, legalize, partial_occupancy, site_intervals, verify, BlockageOption, LegalizeError,
};
use ariadne_pnr::metrics::{self, MetricsOptions};
use ariadne_pnr::place::global::{
    global_place, place, GlobalPlaceError, GlobalPlaceOptions, StopReason, MAX_RECORDS,
};
use generate::{benchmark, library, under_utilized_of, Kind, Random, Size};
use std::collections::HashMap;

/// The seed of the netlists, the placer and the random baseline.
const SEED: u64 = 7;
/// The row height of the benchmarks, in DBU.
const ROW: i64 = 2000;

fn options() -> GlobalPlaceOptions {
    GlobalPlaceOptions {
        seed: SEED,
        ..GlobalPlaceOptions::default()
    }
}

fn hpwl(design: &Design) -> f64 {
    metrics::evaluate(design, &library(), &MetricsOptions::default(), None)
        .unwrap()
        .total_hpwl()
        .to_f64()
}

/// Uniformly random targets over the die, run through the same legalizer as
/// the placer's targets.
fn baseline(design: &Design) -> Design {
    let side = design.die_area.as_ref().unwrap().points[1].0 as u64;
    let mut random = Random(SEED);
    let targets: HashMap<String, (f64, f64)> = design
        .components
        .iter()
        .filter(|c| c.placement == Placement::Unplaced)
        .map(|c| {
            let at = (random.below(side) as f64, random.below(side) as f64);
            (c.name.clone(), at)
        })
        .collect();
    legalize(design, &library(), &targets).unwrap().design
}

fn run(kind: Kind, size: Size) {
    let design = benchmark(kind, size, SEED);
    let placed = place(&design, &library(), &options()).unwrap();
    let telemetry = &placed.global.telemetry;
    let legal = &placed.legalized.design;
    let (ours, random) = (hpwl(legal), hpwl(&baseline(&design)));
    println!(
        "{kind:?}/{size:?}: {} cells, {} iterations, overflow {:.4}, global HPWL {:.0}, \
         legal HPWL {ours:.0}, random {random:.0}, ratio {:.3}",
        telemetry.movable,
        telemetry.iterations,
        telemetry.final_overflow,
        telemetry.final_hpwl,
        ours / random
    );
    assert_eq!(telemetry.stop, StopReason::OverflowReached);
    assert!(telemetry.final_overflow <= 0.10);
    assert!(verify(legal, &library()).unwrap().is_legal());
    let written = def::write(legal).unwrap();
    assert_eq!(&def::parse(&written).unwrap(), legal);
    assert!(ours <= 0.65 * random, "{ours} against {random}");
}

#[test]
fn hundreds_of_cells() {
    for kind in [Kind::Grid, Kind::Systolic, Kind::Cones] {
        run(kind, Size::Hundreds);
    }
}

#[test]
fn thousands_of_cells() {
    for kind in [Kind::Grid, Kind::Systolic, Kind::Cones] {
        run(kind, Size::Thousands);
    }
}

/// The smallest benchmark, for the tests of behaviour.
fn small() -> Design {
    benchmark(Kind::Grid, Size::Hundreds, SEED)
}

#[test]
fn equal_inputs_give_identical_def_and_telemetry() {
    let run = || {
        let placed = place(&small(), &library(), &options()).unwrap();
        (
            def::write(&placed.legalized.design).unwrap(),
            placed.global.telemetry.to_json(),
        )
    };
    assert_eq!(run(), run());
}

#[test]
fn telemetry_reports_truncation() {
    let bounded = GlobalPlaceOptions {
        max_iterations: 20,
        max_records: 7,
        ..options()
    };
    let telemetry = global_place(&small(), &library(), &bounded)
        .unwrap()
        .telemetry;
    assert_eq!(telemetry.stop, StopReason::IterationLimit);
    assert_eq!((telemetry.total_records, telemetry.omitted()), (21, 14));
    let kept: Vec<usize> = telemetry.records.iter().map(|r| r.iteration).collect();
    assert_eq!(kept, [0, 1, 2, 17, 18, 19, 20]);
    let json = telemetry.to_json();
    assert!(json.starts_with(r#"{"schema":"ariadne-pnr/global-place/2","design":"bench","#));
    assert!(json.contains(r#""regions":null,"records":{"total":21"#));
    assert!(json.contains(r#""stop":"iteration_limit""#));
    assert!(json.contains(r#""records":{"total":21,"returned":7,"omitted":14,"items":[{"#));
}

#[test]
fn fixed_components_stay_and_a_fixed_only_design_needs_no_iterations() {
    let mut design = small();
    let placed = place(&design, &library(), &options()).unwrap();
    for (before, after) in design
        .components
        .iter()
        .zip(&placed.legalized.design.components)
    {
        if matches!(before.placement, Placement::Fixed(_)) {
            assert_eq!(before, after);
            assert!(!placed.global.targets.contains_key(&before.name));
        }
    }

    design
        .components
        .retain(|c| matches!(c.placement, Placement::Fixed(_)));
    design.nets.clear();
    let placed = place(&design, &library(), &options()).unwrap();
    assert_eq!(placed.global.telemetry.stop, StopReason::NoMovableCells);
    assert_eq!(placed.global.telemetry.iterations, 0);
    assert!(placed.global.targets.is_empty());
    assert_eq!(placed.legalized.design, design);
}

fn refused(design: &Design, options: &GlobalPlaceOptions) -> GlobalPlaceError {
    global_place(design, &library(), options).unwrap_err()
}

#[test]
fn unsupported_and_invalid_inputs_are_typed_errors() {
    for (bad, name) in [
        (
            GlobalPlaceOptions {
                target_density: 0.0,
                ..options()
            },
            "target_density",
        ),
        (
            GlobalPlaceOptions {
                overflow_threshold: f64::NAN,
                ..options()
            },
            "overflow_threshold",
        ),
        (
            GlobalPlaceOptions {
                max_records: MAX_RECORDS + 1,
                ..options()
            },
            "max_records",
        ),
    ] {
        assert_eq!(
            refused(&small(), &bad),
            GlobalPlaceError::InvalidOption(name)
        );
    }

    // A hard blockage and the halos of the fixed macros are honoured; a
    // partial blockage with `+ PUSHDOWN`, a blockage bound to a component,
    // a halo on a movable cell are refused with the legalizer's typed
    // errors. A partial blockage alone is a cap, which `place` honours
    // below.
    let mut partial = small();
    partial.blockages = vec![
        Blockage::Placement(placement_blockage(None, [(0, 0), (1000, 1000)])),
        Blockage::Placement(placement_blockage(
            Some(PlacementLimit::Partial("50".into())),
            [(0, 0), (1000, 1000)],
        )),
    ];
    if let Blockage::Placement(blockage) = &mut partial.blockages[1] {
        blockage.pushdown = true;
    }
    assert_eq!(
        refused(&partial, &options()),
        GlobalPlaceError::Legalize(LegalizeError::UnsupportedBlockageOption {
            blockage: 1,
            option: BlockageOption::Pushdown,
        })
    );
    let mut bound = small();
    bound.blockages = vec![Blockage::Placement(placement_blockage(
        None,
        [(0, 0), (1000, 1000)],
    ))];
    if let Blockage::Placement(blockage) = &mut bound.blockages[0] {
        blockage.component = Some("c0".into());
    }
    assert_eq!(
        refused(&bound, &options()),
        GlobalPlaceError::Legalize(LegalizeError::UnsupportedBlockageOption {
            blockage: 0,
            option: BlockageOption::Component,
        })
    );
    let mut halo = small();
    halo.components[0].options = ComponentOptions {
        halo: Some(Halo {
            soft: false,
            left: 1,
            bottom: 1,
            right: 1,
            top: 1,
        }),
        ..ComponentOptions::default()
    };
    assert_eq!(
        refused(&halo, &options()),
        GlobalPlaceError::Legalize(LegalizeError::UnsupportedHalo {
            component: small().components[0].name.clone()
        })
    );

    // A movable macro is many rows high.
    let mut tall = small();
    let block = tall.components.iter_mut().find(|c| c.model == "BLOCK");
    block.unwrap().placement = Placement::Unplaced;
    let mut tall_library = library();
    let site = Some("unit".to_string());
    for macro_ in &mut tall_library.macros {
        if macro_.name == "BLOCK" {
            macro_.site.clone_from(&site);
        }
    }
    assert!(matches!(
        global_place(&tall, &tall_library, &options()),
        Err(GlobalPlaceError::Legalize(
            LegalizeError::UnsupportedMultiHeight { .. }
        ))
    ));

    let mut dangling = small();
    dangling.pins.clear();
    assert!(matches!(
        refused(&dangling, &options()),
        GlobalPlaceError::Connectivity { .. }
    ));

    // A die this small cannot hold the cells.
    let mut full = small();
    full.rows.truncate(1);
    assert_eq!(
        refused(&full, &options()),
        GlobalPlaceError::InsufficientArea
    );
}

/// A placement blockage of `limit` over one rectangle.
fn placement_blockage(limit: Option<PlacementLimit>, rect: [(i64, i64); 2]) -> PlacementBlockage {
    PlacementBlockage {
        limit,
        pushdown: false,
        component: None,
        rects: vec![rect],
    }
}

/// The lower left and upper right corner of a placed component's footprint:
/// the `SIZE` box of its macro, turned, with its lower left corner at the
/// location. Read here from the LEF, apart from the engine's geometry.
fn box_of(component: &Component, library: &Technology) -> [i64; 4] {
    let Position {
        location: (x, y),
        orientation,
    } = match component.placement {
        Placement::Placed(position) | Placement::Fixed(position) | Placement::Cover(position) => {
            position
        }
        Placement::Unplaced => panic!("{} has no location", component.name),
    };
    let size = library
        .macros
        .iter()
        .find(|m| m.name == component.model)
        .unwrap()
        .size
        .unwrap();
    // The library and the designs are at 1000 DBU per micron.
    let (width, height) = (size.0, size.1);
    let (width, height) = if orientation.swaps_axes() {
        (height, width)
    } else {
        (width, height)
    };
    [x, y, x + width, y + height]
}

fn share_area(a: &[i64; 4], b: &[i64; 4]) -> bool {
    a[0].max(b[0]) < a[2].min(b[2]) && a[1].max(b[1]) < a[3].min(b[3])
}

/// `small()`, a die of 34,000 by 34,000 DBU in 17 rows, with a hard
/// blockage over two whole rows, a soft one over the left of two others, a
/// hard halo on `m0` and a soft halo on `m1`, and three cells placed inside
/// the hard blockage. The cells fill about 53% of the free row area
/// without the keep-outs and about 70% of what is left of them.
fn keep_out_benchmark() -> Design {
    let mut design = small();
    let side = design.die_area.as_ref().unwrap().points[1].0;
    assert_eq!((side, design.rows.len()), (34_000, 17));
    design.blockages = vec![
        Blockage::Placement(placement_blockage(None, [(0, 4 * ROW), (side, 6 * ROW)])),
        Blockage::Placement(placement_blockage(
            Some(PlacementLimit::Soft),
            [(0, 12 * ROW), (8000, 14 * ROW)],
        )),
    ];
    for (name, soft, margin) in [("m0", false, 1000), ("m1", true, 2000)] {
        let component = design
            .components
            .iter_mut()
            .find(|c| c.name == name)
            .unwrap();
        component.options.halo = Some(Halo {
            soft,
            left: margin,
            bottom: margin / 2,
            right: margin,
            top: margin / 2,
        });
    }
    for (index, row) in [5, 4, 5].into_iter().enumerate() {
        design.components[index].placement = Placement::Placed(Position {
            location: (index as i64 * 600, row * ROW),
            orientation: Orientation::N,
        });
    }
    design
}

/// One cell of `width` microns, the site width, on one long row.
fn narrow(width: &str, height: u32, sites: u32) -> (Design, Technology) {
    let library = lef::parse(&format!(
        "UNITS DATABASE MICRONS 1000 ; END UNITS\n\
         SITE thin CLASS CORE ; SIZE 0.001 BY {height} ; END thin\n\
         MACRO C CLASS CORE ; SIZE {width} BY {height} ; SITE thin ; END C\n\
         END LIBRARY\n"
    ))
    .unwrap();
    let design = def::parse(&format!(
        "VERSION 5.8 ;\nDESIGN narrow ;\nUNITS DISTANCE MICRONS 1000 ;\n\
         DIEAREA ( 0 0 ) ( {sites} {die} ) ;\n\
         ROW r thin 0 0 N DO {sites} BY 1 STEP 1 0 ;\n\
         COMPONENTS 1 ;\n- c C ;\nEND COMPONENTS\nEND DESIGN\n",
        die = height * 1000
    ))
    .unwrap();
    (design, library)
}

#[test]
fn cells_that_would_need_unbounded_fillers_are_typed_errors() {
    // A cell without width is the legalizer's error.
    let (design, library) = narrow("0", 2, 1000);
    assert!(matches!(
        global_place(&design, &library, &options()),
        Err(GlobalPlaceError::Legalize(
            LegalizeError::IncompatibleSite { .. }
        ))
    ));
    // Millions of fillers of one DBU; and a width that is under 1/2048 of
    // the scaled unit (8192 DBU), which would round to no width at all.
    for (height, sites) in [(2, 10_000_000), (9, 100_000_000)] {
        let (design, library) = narrow("0.001", height, sites);
        assert_eq!(
            global_place(&design, &library, &options()),
            Err(GlobalPlaceError::TooManyFillers)
        );
    }
}

/// The weights of the compact-placement comparison on the under-utilized
/// die: a group weighs like five nets, and the periphery bias is 0.003, in
/// the units of the density gradient. The sweep the test prints shows the
/// trend around them: the cohesion term carries the gain, and a periphery
/// bias from about 0.03 upward packs the fillers into a ring that squeezes
/// the cells away from the boundary pins and costs wirelength.
const COMPACT_BIAS: f64 = 0.003;
const COMPACT_COHESION: f64 = 5.0;

/// What one placement of the under-utilized die measures.
struct Measured {
    target: f64,
    stop: StopReason,
    overflow: f64,
    hpwl: f64,
    fills: Vec<f64>,
    mean_fill: f64,
    largest_empty: i128,
    design: Design,
}

fn measure(design: &Design, technology: &Technology, options: &GlobalPlaceOptions) -> Measured {
    let placed = place(design, technology, options).unwrap();
    let legal = placed.legalized.design;
    let report = metrics::evaluate(&legal, technology, &MetricsOptions::default(), None).unwrap();
    let fills = report
        .groups
        .items
        .iter()
        .map(|group| group.fill.unwrap())
        .collect();
    Measured {
        target: placed.global.telemetry.target_density,
        stop: placed.global.telemetry.stop,
        overflow: placed.global.telemetry.final_overflow,
        hpwl: report.total_hpwl().to_f64(),
        mean_fill: report.groups.mean_fill.unwrap(),
        largest_empty: report.empty_sites.unwrap().largest_area,
        fills,
        design: legal,
    }
}

/// Compact placement and group cohesion on a die whose cells fill about a
/// quarter of the free row area, against the analytical placer with both
/// terms off: the same floorplan, netlist, seed, density target, overflow
/// threshold and iteration budget. The table the test prints has the
/// effective density target, the utilization, the stop reason, the final
/// overflow, the legalized HPWL, the six group fill factors and their mean,
/// and the largest connected empty-site area of each run.
#[test]
fn compact_placement_and_cohesion_on_an_under_utilized_die() {
    let design = under_utilized_of(Kind::Cones, SEED);
    let technology = library();
    let free: i128 = site_intervals(&design, &technology)
        .unwrap()
        .iter()
        .map(|i| i128::from(i.sites) * i128::from(i.site_width) * i128::from(i.site_height))
        .sum();
    let movable: i128 = design
        .components
        .iter()
        .filter(|c| c.placement == Placement::Unplaced)
        .map(|c| {
            let size = technology
                .macros
                .iter()
                .find(|m| m.name == c.model)
                .unwrap()
                .size
                .unwrap();
            i128::from(size.0) * i128::from(size.1)
        })
        .sum();
    let utilization = movable as f64 / free as f64;
    assert!(utilization <= 0.35, "{utilization}");
    assert_eq!(design.groups.len(), 6);

    let enabled_options = GlobalPlaceOptions {
        periphery_bias: COMPACT_BIAS,
        cohesion_weight: COMPACT_COHESION,
        ..options()
    };
    let disabled = measure(&design, &technology, &options());
    let enabled = measure(&design, &technology, &enabled_options);
    println!(
        "under-utilized die: movable {movable} DBU^2, free {free} DBU^2, utilization {utilization:.6}");
    for (name, run) in [("disabled", &disabled), ("enabled", &enabled)] {
        println!(
            "{name}: target {:.4}, {:?}, overflow {:.6}, legal HPWL {:.0}, group fills {:?}, \
             mean fill {:.6}, largest empty-site area {} DBU^2",
            run.target,
            run.stop,
            run.overflow,
            run.hpwl,
            run.fills,
            run.mean_fill,
            run.largest_empty
        );
    }
    // The sweep around the comparison weights, for the record.
    for (bias, cohesion) in [
        (0.0, COMPACT_COHESION),
        (0.03, COMPACT_COHESION),
        (0.3, COMPACT_COHESION),
        (COMPACT_BIAS, 0.0),
    ] {
        let run = measure(
            &design,
            &technology,
            &GlobalPlaceOptions {
                periphery_bias: bias,
                cohesion_weight: cohesion,
                ..options()
            },
        );
        println!(
            "sweep bias {bias} cohesion {cohesion}: {:?}, overflow {:.6}, legal HPWL {:.0}, \
             mean fill {:.6}, largest empty-site area {} DBU^2",
            run.stop, run.overflow, run.hpwl, run.mean_fill, run.largest_empty
        );
    }

    for run in [&disabled, &enabled] {
        assert_eq!(run.stop, StopReason::OverflowReached);
        assert!(run.overflow <= options().overflow_threshold);
        assert_eq!(run.fills.len(), 6);
    }
    assert!(
        enabled.hpwl < disabled.hpwl,
        "{} against {}",
        enabled.hpwl,
        disabled.hpwl
    );
    assert!(
        enabled.mean_fill > disabled.mean_fill,
        "{} against {}",
        enabled.mean_fill,
        disabled.mean_fill
    );
    let verification = verify(&enabled.design, &technology).unwrap();
    assert!(verification.is_legal(), "{verification:?}");
    assert_eq!(verification.violation_count, 0, "no overlap, no violation");

    // The fixed macros stay, and an equal second run gives the same bytes.
    for (before, after) in design.components.iter().zip(&enabled.design.components) {
        if matches!(before.placement, Placement::Fixed(_)) {
            assert_eq!(before, after);
        }
    }
    let again = place(&design, &technology, &enabled_options).unwrap();
    assert_eq!(
        def::write(&again.legalized.design).unwrap(),
        def::write(&enabled.design).unwrap()
    );
    assert_eq!(
        again.global.telemetry.to_json(),
        place(&design, &technology, &enabled_options)
            .unwrap()
            .global
            .telemetry
            .to_json()
    );
}

/// The movable cells in a keep-out, by an independent footprint check:
/// every `PLACED` footprint of `design` against the rectangles of `found`.
fn movable_cells_in(design: &Design, found: &ariadne_pnr::legalize::KeepOuts) -> usize {
    design
        .components
        .iter()
        .filter(|c| matches!(c.placement, Placement::Placed(_)))
        .filter(|c| {
            let cell = box_of(c, &library());
            found.items.iter().any(|k| {
                let r = k.rect;
                share_area(&cell, &[r.x0, r.y0, r.x1, r.y1])
            })
        })
        .count()
}

#[test]
fn keep_outs_are_honoured_by_place() {
    let design = keep_out_benchmark();
    let library = library();
    let before = keep_outs(&design, &library).unwrap();
    assert_eq!(before.items.len(), 4, "two blockages and two halos");
    assert_eq!(before.overlapping, 3, "the three cells in the blockage");
    assert_eq!(movable_cells_in(&design, &before), 3);
    assert!(before.halo_area > 0 && before.blockage_area > 0);
    assert_eq!(
        keep_outs(&small(), &library).unwrap().removed_area,
        0,
        "the benchmark itself has no keep-out"
    );

    let placed = place(&design, &library, &options()).unwrap();
    let legal = &placed.legalized.design;
    let telemetry = &placed.global.telemetry;
    let after = keep_outs(legal, &library).unwrap();
    assert_eq!(after.items, before.items);
    assert_eq!((after.overlapping, movable_cells_in(legal, &after)), (0, 0));
    assert_eq!(
        after.removed_area,
        keep_outs(&design, &library).unwrap().removed_area
    );
    let verification = verify(legal, &library).unwrap();
    assert!(verification.is_legal(), "{verification:?}");
    assert_eq!(telemetry.stop, StopReason::OverflowReached);
    assert!(telemetry.final_overflow <= 0.10);
    // The hard blockage leaves no free site in its two rows, so no cell
    // can be legalized there; the three that began in it have left it.
    let intervals = site_intervals(&design, &library).unwrap();
    assert!(!intervals.iter().any(|i| (4 * ROW..6 * ROW).contains(&i.y)));
    for (index, component) in legal.components.iter().take(3).enumerate() {
        let Placement::Placed(position) = component.placement else {
            panic!("cell {index} is not placed")
        };
        assert!(
            !(4 * ROW..6 * ROW).contains(&position.location.1),
            "cell {index} is still in the blockage"
        );
    }

    // The written DEF reads back with its keep-outs and their SOFT flags.
    let written = def::write(legal).unwrap();
    let read = def::parse(&written).unwrap();
    assert_eq!(&read, legal);
    assert_eq!(read.blockages.len(), 2);
    assert!(matches!(
        &read.blockages[0],
        Blockage::Placement(b) if b.limit.is_none()
    ));
    assert!(matches!(
        &read.blockages[1],
        Blockage::Placement(b) if b.limit == Some(PlacementLimit::Soft)
    ));
    let halo_of = |design: &Design, name: &str| {
        design
            .components
            .iter()
            .find(|c| c.name == name)
            .unwrap()
            .options
            .halo
            .unwrap()
    };
    assert_eq!(halo_of(&read, "m0"), halo_of(&design, "m0"));
    assert_eq!(halo_of(&read, "m1"), halo_of(&design, "m1"));
    assert!(halo_of(&read, "m1").soft);
    assert!(!halo_of(&read, "m0").soft);

    // Equal inputs give the same bytes.
    let again = place(&design, &library, &options()).unwrap();
    assert_eq!(def::write(&again.legalized.design).unwrap(), written);
    assert_eq!(again.global.telemetry.to_json(), telemetry.to_json());
}

#[test]
fn the_density_target_is_raised_against_the_area_the_keep_outs_leave() {
    let design = keep_out_benchmark();
    let library = library();
    let free = |design: &Design| -> i128 {
        site_intervals(design, &library)
            .unwrap()
            .iter()
            .map(|i| i128::from(i.sites) * i128::from(i.site_width) * i128::from(i.site_height))
            .sum()
    };
    let movable: i128 = design
        .components
        .iter()
        .filter(|c| !matches!(c.placement, Placement::Fixed(_)))
        .map(|c| {
            // The library and the design are both at 1000 DBU per micron.
            let size = library
                .macros
                .iter()
                .find(|m| m.name == c.model)
                .unwrap()
                .size
                .unwrap();
            assert_eq!(
                (
                    library.scale.dbu_per_micron(),
                    design.scale.unwrap().dbu_per_micron()
                ),
                (1000, 1000)
            );
            i128::from(size.0) * i128::from(size.1)
        })
        .sum();
    let (with, without) = (free(&design), free(&small()));
    assert_eq!(
        without - with,
        keep_outs(&design, &library).unwrap().removed_area
    );
    assert_eq!(keep_outs(&small(), &library).unwrap().removed_area, 0);
    // A target below the movable-to-free ratio is raised to it.
    let low = GlobalPlaceOptions {
        target_density: 0.5,
        ..options()
    };
    let telemetry = global_place(&design, &library, &low).unwrap().telemetry;
    let ratio = movable as f64 / with as f64;
    assert!(ratio > 0.5, "{ratio}");
    assert!((telemetry.target_density - ratio).abs() <= 1e-12 * ratio);
    let plain = global_place(&small(), &library, &low).unwrap().telemetry;
    assert!(plain.target_density < telemetry.target_density);
    assert!(
        (plain.target_density - movable as f64 / without as f64).abs()
            <= 1e-12 * plain.target_density
    );
}

/// The smallest benchmark under a `PARTIAL` blockage of `density` over
/// the last 8,000 DBU of the die: forty sites of every row, under the cap,
/// and the rest of each row outside it.
fn partial_benchmark(density: &str) -> Design {
    let mut design = small();
    let side = design.die_area.as_ref().unwrap().points[1].0;
    design.blockages = vec![Blockage::Placement(placement_blockage(
        Some(PlacementLimit::Partial(density.into())),
        [(26_000, 0), (side, 17 * ROW)],
    ))];
    design
}

/// The movable area inside `region`, from the footprints of `design` read
/// here from the LEF, apart from the engine's geometry.
fn movable_area_inside(design: &Design, region: [i64; 4]) -> i128 {
    design
        .components
        .iter()
        .filter(|c| matches!(c.placement, Placement::Placed(_)))
        .map(|c| box_of(c, &library()))
        .map(|[x0, y0, x1, y1]| {
            i128::from((x1.min(region[2]) - x0.max(region[0])).max(0))
                * i128::from((y1.min(region[3]) - y0.max(region[1])).max(0))
        })
        .sum()
}

#[test]
fn partial_blockages_are_honoured_by_place() {
    let design = partial_benchmark("50");
    let library = library();
    let region = [26_000, 0, 34_000, 17 * ROW];
    let before = partial_occupancy(&design, &library).unwrap();
    assert_eq!(before.len(), 1);
    // Eight sites of every one of the seventeen rows are under the cap,
    // less what the two fixed macros and the halos take; the cap is half.
    let free = |design: &Design| -> i128 {
        site_intervals(design, &library)
            .unwrap()
            .iter()
            .map(|i| i128::from(i.sites) * i128::from(i.site_width) * i128::from(i.site_height))
            .sum()
    };
    assert_eq!(free(&small()), free(&design), "a cap removes no site");
    // Forty sites of each row less the fixed macros' and their halos';
    // the cap is their half. Nothing is placed yet.
    assert!(before[0].usable_area > 0);
    assert_eq!(before[0].capacity, before[0].usable_area / 2);
    assert_eq!(before[0].occupied_area, 0);

    let placed = place(&design, &library, &options()).unwrap();
    let legal = &placed.legalized.design;
    let after = partial_occupancy(legal, &library).unwrap();
    // Positive movable area inside the region, no more than the cap,
    // counted the same way from the footprints.
    assert!(
        after[0].occupied_area > 0 && after[0].occupied_area <= after[0].capacity,
        "{after:?}"
    );
    assert_eq!(after[0].usable_area, before[0].usable_area);
    assert_eq!(after[0].capacity, before[0].capacity);
    assert_eq!(after[0].occupied_area, movable_area_inside(legal, region));
    assert!(!after[0].is_exceeded());
    let verification = verify(legal, &library).unwrap();
    assert!(verification.is_legal(), "{verification:?}");
    // The empty sites and the keep-outs are defined for a design with a cap.
    let report = metrics::evaluate(legal, &library, &MetricsOptions::default(), None).unwrap();
    assert!(report.empty_sites.is_some() && report.keep_outs.is_some());
    // The written DEF keeps the cap and reads back the same.
    let written = def::write(legal).unwrap();
    assert!(written.contains("+ PARTIAL 50"), "{written}");
    let read = def::parse(&written).unwrap();
    assert_eq!(&read, legal);

    // Equal inputs give the same bytes.
    let again = place(&design, &library, &options()).unwrap();
    assert_eq!(def::write(&again.legalized.design).unwrap(), written);
    assert_eq!(
        again.global.telemetry.to_json(),
        placed.global.telemetry.to_json()
    );

    // A cap of zero empties the region and one of 100 percent leaves every
    // site: the latter is the plain benchmark's placement, byte for byte.
    let empty = place(&partial_benchmark("0"), &library, &options()).unwrap();
    let after = partial_occupancy(&empty.legalized.design, &library).unwrap();
    assert_eq!((after[0].capacity, after[0].occupied_area), (0, 0));
    assert!(verify(&empty.legalized.design, &library)
        .unwrap()
        .is_legal());
    let full = place(&partial_benchmark("100"), &library, &options()).unwrap();
    let after = partial_occupancy(&full.legalized.design, &library).unwrap();
    assert_eq!(after[0].capacity, after[0].usable_area);
    assert!(!after[0].is_exceeded());
    let plain = place(&small(), &library, &options()).unwrap();
    assert_eq!(
        (
            full.legalized.design.components.clone(),
            full.global.telemetry.to_json()
        ),
        (
            plain.legalized.design.components,
            plain.global.telemetry.to_json()
        ),
        "a cap of 100 percent changes nothing"
    );

    // A cap the cells cannot fit under is refused with the blockage and
    // the excess, before any iteration and the same way twice.
    let mut whole = small();
    let side = whole.die_area.as_ref().unwrap().points[1].0;
    whole.blockages = vec![Blockage::Placement(placement_blockage(
        Some(PlacementLimit::Partial("10".into())),
        [(0, 0), (side, side)],
    ))];
    let occupancy = partial_occupancy(&whole, &library).unwrap();
    let required: i128 = whole
        .components
        .iter()
        .filter(|c| c.placement == Placement::Unplaced)
        .map(|c| {
            let size = library
                .macros
                .iter()
                .find(|m| m.name == c.model)
                .unwrap()
                .size
                .unwrap();
            i128::from(size.0) * i128::from(size.1)
        })
        .sum();
    assert!(occupancy[0].capacity < required);
    let error = LegalizeError::PartialCapacity {
        blockage: 0,
        required,
        available: occupancy[0].capacity,
    };
    for _ in 0..2 {
        assert_eq!(
            global_place(&whole, &library, &options()),
            Err(GlobalPlaceError::Legalize(error.clone()))
        );
        assert_eq!(
            place(&whole, &library, &options()),
            Err(GlobalPlaceError::Legalize(error.clone()))
        );
    }
    let text = error.to_string();
    assert!(
        text.contains("partial blockage 0")
            && text.contains("472800000")
            && text.contains("90000000"),
        "{text}"
    );
}

fn partial_row(sites: u32, cells: u32) -> (Design, Technology) {
    let (mut design, technology) = narrow("0.001", 2, sites);
    let template = design.components.pop().unwrap();
    design.components = (0..cells)
        .map(|i| Component {
            name: format!("c{i}"),
            ..template.clone()
        })
        .collect();
    (design, technology)
}

fn row_cap(density: &str, from: i64, until: i64, top: i64) -> Blockage {
    Blockage::Placement(placement_blockage(
        Some(PlacementLimit::Partial(density.into())),
        [(from, 0), (until, top)],
    ))
}

#[test]
fn global_placement_uses_independent_exact_partial_budgets() {
    let (mut design, technology) = partial_row(2, 1);
    design.blockages = vec![row_cap("50", 0, 2, 1000)];
    let options = GlobalPlaceOptions {
        max_iterations: 20,
        ..options()
    };
    assert!(global_place(&design, &technology, &options).is_ok());
    let placed = place(&design, &technology, &options).unwrap();
    let occupied = partial_occupancy(&placed.legalized.design, &technology).unwrap();
    assert_eq!(
        (occupied[0].occupied_area, occupied[0].capacity),
        (1000, 1000)
    );
    assert!(verify(&placed.legalized.design, &technology)
        .unwrap()
        .is_legal());

    let (mut design, technology) = partial_row(3, 2);
    design.blockages = vec![row_cap("50", 0, 2, ROW), row_cap("50", 1, 3, ROW)];
    assert!(global_place(&design, &technology, &options).is_ok());
    let placed = place(&design, &technology, &options).unwrap();
    let occupied = partial_occupancy(&placed.legalized.design, &technology).unwrap();
    for cap in occupied {
        assert_eq!((cap.occupied_area, cap.capacity), (2000, 2000));
    }
    assert!(verify(&placed.legalized.design, &technology)
        .unwrap()
        .is_legal());

    let (mut design, technology) = partial_row(2, 2);
    let duplicate = row_cap("50", 0, 2, ROW);
    design.blockages = vec![duplicate.clone(), duplicate];
    let error = GlobalPlaceError::Legalize(LegalizeError::PartialCapacity {
        blockage: 0,
        required: 4000,
        available: 2000,
    });
    assert_eq!(
        global_place(&design, &technology, &options),
        Err(error.clone())
    );
    assert_eq!(place(&design, &technology, &options), Err(error));
}

#[test]
fn global_target_and_filler_budget_come_from_capacity_at_the_requested_target() {
    let (mut design, technology) = partial_row(8, 4);
    let options = GlobalPlaceOptions {
        target_density: 0.5,
        max_iterations: 20,
        ..options()
    };
    let no_cap = global_place(&design, &technology, &options)
        .unwrap()
        .telemetry;
    design.blockages = vec![row_cap("75", 0, 8, ROW)];
    let nonbinding = global_place(&design, &technology, &options)
        .unwrap()
        .telemetry;
    assert_eq!((nonbinding.target_density, nonbinding.fillers), (0.5, 0));
    assert_eq!(nonbinding, no_cap);
    design.blockages = vec![row_cap("25", 0, 4, ROW)];
    let binding = global_place(&design, &technology, &options)
        .unwrap()
        .telemetry;
    assert_eq!((binding.target_density, binding.fillers), (0.75, 0));
}

/// The placement of the smallest benchmark before keep-outs were honoured:
/// the HPWL and overflow, six positions and a checksum over every position.
///
/// The run stops after 20 iterations. Results repeat on one platform only,
/// and over a full run the rounding differences between platforms grow; this
/// short they stay far below the tolerances and the site grid.
#[test]
fn a_design_without_keep_outs_places_as_before() {
    let short = GlobalPlaceOptions {
        max_iterations: 20,
        ..options()
    };
    let placed = place(&small(), &library(), &short).unwrap();
    let telemetry = &placed.global.telemetry;
    assert_eq!(
        (telemetry.iterations, telemetry.movable, telemetry.fillers),
        (20, 400, 361)
    );
    let near = |actual: f64, expected: f64| (actual - expected).abs() <= 1e-9 * expected;
    let (hpwl, overflow) = (telemetry.final_hpwl, telemetry.final_overflow);
    assert!(near(hpwl, 1_402_499.725_142_528), "{hpwl}");
    assert!(near(overflow, 0.567_436_619_988_220_3), "{overflow}");
    let legal = &placed.legalized.design;
    for (name, x, y, orientation) in [
        ("c64", 28000, 12000, Orientation::N),
        ("c58", 2600, 16000, Orientation::N),
        ("c341", 1200, 16000, Orientation::N),
        ("c394", 13000, 8000, Orientation::N),
        ("c170", 16600, 24000, Orientation::N),
        ("c362", 2600, 14000, Orientation::FS),
    ] {
        let component = legal.components.iter().find(|c| c.name == name).unwrap();
        assert_eq!(
            component.placement,
            Placement::Placed(Position {
                location: (x, y),
                orientation
            }),
            "{name}"
        );
    }
    // Weighted by the place in the list, so that exchanged cells show.
    let checksum: i64 = legal
        .components
        .iter()
        .zip(1_i64..)
        .map(|(c, i)| match c.placement {
            Placement::Placed(p) => i * (p.location.0 * 3 + p.location.1),
            _ => 0,
        })
        .sum();
    assert_eq!(checksum, 5_368_600_000);
}

/// The outputs of the two entry points on `small()` at commit `0559d10`,
/// before net criticality was read, written there with [`options`]: the
/// telemetry JSON of each entry point, the targets of `global_place`
/// serialized in name order as `name x y` lines, and the legalized DEF of
/// `place`. A placement without guidance repeats them byte for byte.
///
/// The telemetry and the targets are kept per architecture, as
/// `grid_hundreds.<arch>.<output>`, because the placer's transcendental
/// functions come from the platform's libm and the last digits of a float
/// differ between x86_64 and aarch64; the legalized DEF, whose coordinates
/// are on the site grid, is one file: both architectures wrote the same
/// bytes. On a Linux GNU target of one of the two architectures the
/// comparison is byte for byte; elsewhere the telemetry and the targets
/// agree with the x86_64 baseline within a relative tolerance, and the
/// legalized DEF is checked for what it holds.
#[cfg(target_arch = "aarch64")]
mod baseline {
    pub const GLOBAL: &str =
        include_str!("fixtures/place_baseline/grid_hundreds.aarch64.global_place.json");
    pub const PLACE: &str =
        include_str!("fixtures/place_baseline/grid_hundreds.aarch64.place.json");
    pub const TARGETS: &str = include_str!("fixtures/place_baseline/grid_hundreds.aarch64.targets");
}

#[cfg(not(target_arch = "aarch64"))]
mod baseline {
    pub const GLOBAL: &str =
        include_str!("fixtures/place_baseline/grid_hundreds.x86_64.global_place.json");
    pub const PLACE: &str = include_str!("fixtures/place_baseline/grid_hundreds.x86_64.place.json");
    pub const TARGETS: &str = include_str!("fixtures/place_baseline/grid_hundreds.x86_64.targets");
}

/// The legalized DEF of `place` at `0559d10`, the same on x86_64 and on
/// aarch64.
const BASELINE_DEF: &str = include_str!("fixtures/place_baseline/grid_hundreds.place.def");

/// Whether the baselines were written on this target.
const BASELINE_EXACT: bool = cfg!(all(
    target_os = "linux",
    target_env = "gnu",
    any(target_arch = "x86_64", target_arch = "aarch64")
));

/// The global targets in name order, one `name x y` line per cell, the
/// coordinates in DEF DBU as Rust prints them.
fn targets_in_name_order(targets: &HashMap<String, (f64, f64)>) -> String {
    let mut lines: Vec<String> = targets
        .iter()
        .map(|(name, (x, y))| format!("{name} {x} {y}\n"))
        .collect();
    lines.sort();
    lines.concat()
}

/// The tokens of a JSON document or a target listing: strings, numbers,
/// names and the one-character delimiters.
fn tokens(text: &str) -> Vec<&str> {
    const DELIMITERS: [char; 6] = ['{', '}', '[', ']', ',', ':'];
    let mut tokens = Vec::new();
    let mut rest = text;
    loop {
        let trimmed = rest.trim_start();
        if trimmed.is_empty() {
            return tokens;
        }
        let first = trimmed.chars().next().unwrap();
        let end = if first == '"' {
            trimmed[1..].find('"').map_or(trimmed.len(), |end| end + 2)
        } else if DELIMITERS.contains(&first) {
            first.len_utf8()
        } else {
            trimmed
                .find(|c: char| c.is_whitespace() || DELIMITERS.contains(&c))
                .unwrap_or(trimmed.len())
        };
        tokens.push(&trimmed[..end]);
        rest = &trimmed[end..];
    }
}

/// Whether `actual` and `baseline` tokenize alike: every token but a
/// number equal, and every number within a relative tolerance.
fn within_tolerance(actual: &str, baseline: &str) -> Result<(), String> {
    let (actual, baseline) = (tokens(actual), tokens(baseline));
    for (index, (a, b)) in actual.iter().zip(&baseline).enumerate() {
        if a == b {
            continue;
        }
        let (Ok(a), Ok(b)) = (a.parse::<f64>(), b.parse::<f64>()) else {
            return Err(format!("token {index}: {a} against {b}"));
        };
        let scale = a.abs().max(b.abs()).max(1.0);
        let within = (a - b).abs() <= 1e-9 * scale;
        if !within {
            return Err(format!("token {index}: {a} against {b}"));
        }
    }
    if actual.len() != baseline.len() {
        return Err(format!(
            "{} tokens against {}",
            actual.len(),
            baseline.len()
        ));
    }
    Ok(())
}

#[test]
fn without_guidance_both_entry_points_place_as_at_0559d10() {
    let design = small();
    let global = global_place(&design, &library(), &options()).unwrap();
    let placed = place(&design, &library(), &options()).unwrap();
    let written = def::write(&placed.legalized.design).unwrap();
    // The two entry points share the placement, and without guidance every
    // net weighs one.
    assert_eq!(placed.global.targets, global.targets);
    assert_eq!(placed.global.net_weights.len(), 440);
    assert!(global.net_weights.iter().all(|(_, w)| *w == 1.0));
    assert!(placed.global.net_weights.iter().all(|(_, w)| *w == 1.0));
    if BASELINE_EXACT {
        assert_eq!(global.telemetry.to_json(), baseline::GLOBAL);
        assert_eq!(placed.global.telemetry.to_json(), baseline::PLACE);
        assert_eq!(targets_in_name_order(&global.targets), baseline::TARGETS);
        assert_eq!(written, BASELINE_DEF, "the legalized DEF");
    } else {
        for (actual, baseline) in [
            (global.telemetry.to_json(), baseline::GLOBAL),
            (placed.global.telemetry.to_json(), baseline::PLACE),
            (targets_in_name_order(&global.targets), baseline::TARGETS),
        ] {
            within_tolerance(&actual, baseline).unwrap();
        }
        assert_eq!(def::parse(&written).unwrap(), placed.legalized.design);
        assert_eq!(
            placed
                .legalized
                .design
                .components
                .iter()
                .filter(|c| matches!(c.placement, Placement::Placed(_)))
                .count(),
            400
        );
        assert!(verify(&placed.legalized.design, &library())
            .unwrap()
            .is_legal());
    }
}

#[test]
fn partial_feasibility_respects_fence_membership() {
    let options = GlobalPlaceOptions {
        max_iterations: 2,
        ..options()
    };
    let (mut fenced, mut tech) = partial_row(4, 2);
    // These two site-compatible macros allow different row orientations.
    // Their combined demand still has to fit in the same fence.
    let mut mirrored = tech.macros[0].clone();
    mirrored.name = "MIRRORED".into();
    mirrored.symmetry.push(lef::Symmetry::X);
    tech.macros.push(mirrored);
    fenced.components[1].model = "MIRRORED".into();
    fenced.regions.push(def::Region {
        name: "left".into(),
        rects: vec![[(0, 0), (2, ROW)]],
        kind: Some(def::RegionKind::Fence),
    });
    for cell in &mut fenced.components {
        cell.options.region = Some("left".into());
    }
    // The whole rectangle's budget is shared, even when only part of it
    // lies in the fence. Here the budget admits the two members.
    fenced.blockages = vec![row_cap("50", 0, 4, ROW)];
    assert!(global_place(&fenced, &tech, &options).is_ok());
    // Shrinking the rectangle to the fence halves its budget.
    fenced.blockages = vec![row_cap("50", 0, 2, ROW)];
    let error = GlobalPlaceError::Legalize(LegalizeError::PartialCapacity {
        blockage: 0,
        required: i128::from(2 * ROW),
        available: i128::from(ROW),
    });
    assert_eq!(global_place(&fenced, &tech, &options), Err(error.clone()));
    assert_eq!(place(&fenced, &tech, &options), Err(error));
}

#[test]
fn overlapping_zero_caps_exclude_the_union_of_their_sites() {
    let (mut covered, tech) = partial_row(3, 1);
    covered.blockages = vec![row_cap("0", 0, 2, ROW), row_cap("0", 1, 3, ROW)];
    // Honouring the first cap leaves only site two, inside the second.
    let error = GlobalPlaceError::Legalize(LegalizeError::PartialCapacity {
        blockage: 1,
        required: i128::from(ROW),
        available: 0,
    });
    assert_eq!(
        global_place(&covered, &tech, &options()),
        Err(error.clone())
    );
    assert_eq!(place(&covered, &tech, &options()), Err(error));
}

#[test]
fn what_each_fence_must_put_inside_a_shared_cap_adds_up() {
    let options = GlobalPlaceOptions {
        max_iterations: 2,
        ..options()
    };
    let (mut design, tech) = partial_row(4, 3);
    for (site, cell) in [(0, 0), (1, 1)] {
        let name = format!("fence{site}");
        design.regions.push(def::Region {
            name: name.clone(),
            rects: vec![[(site, 0), (site + 1, ROW)]],
            kind: Some(def::RegionKind::Fence),
        });
        design.components[cell].options.region = Some(name);
    }
    // The third cell is unconfined and has room outside the cap.
    design.blockages = vec![row_cap("50", 0, 2, ROW)];
    let error = GlobalPlaceError::Legalize(LegalizeError::PartialCapacity {
        blockage: 0,
        required: i128::from(2 * ROW),
        available: i128::from(ROW),
    });
    assert_eq!(global_place(&design, &tech, &options), Err(error.clone()));
    assert_eq!(place(&design, &tech, &options), Err(error));
}
