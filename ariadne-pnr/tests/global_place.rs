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

use ariadne_pnr::def::{
    self, Blockage, ComponentOptions, Design, Halo, Placement, PlacementBlockage,
};
use ariadne_pnr::lef::{self, Technology};
use ariadne_pnr::legalize::{legalize, verify, LegalizeError};
use ariadne_pnr::metrics::{self, MetricsOptions};
use ariadne_pnr::place::global::{
    global_place, place, GlobalPlaceError, GlobalPlaceOptions, StopReason, MAX_RECORDS,
};
use generate::{benchmark, library, Kind, Random, Size};
use std::collections::HashMap;

/// The seed of the netlists, the placer and the random baseline.
const SEED: u64 = 7;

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
    assert!(json.starts_with(r#"{"schema":"ariadne-pnr/global-place/1","design":"bench","#));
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

    let mut blocked = small();
    blocked
        .blockages
        .push(Blockage::Placement(PlacementBlockage {
            limit: None,
            pushdown: false,
            component: None,
            rects: vec![[(0, 0), (1000, 1000)]],
        }));
    assert!(matches!(
        refused(&blocked, &options()),
        GlobalPlaceError::Unsupported(_)
    ));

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
    assert!(matches!(
        refused(&halo, &options()),
        GlobalPlaceError::Unsupported(_)
    ));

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
