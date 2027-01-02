//! Well-tap insertion: coverage judged by a check of its own, the tap counts
//! against an exhaustive search, the later stages on a tapped block, and the
//! `ariadne-tap` command.

use ariadne_pnr::cts::buffer::{insert, Request as CtsRequest};
use ariadne_pnr::def::{self, ComponentSource, Design, Orientation, Placement, RegionError};
use ariadne_pnr::geometry::Dbu;
use ariadne_pnr::lef::{self, Symmetry, Technology};
use ariadne_pnr::legalize::{
    fill, legalize, tap, verify, FillError, LegalizeError, Misfit, TapError, Tapped,
};
use ariadne_pnr::place::global::{place, GlobalPlaceOptions};
use ariadne_pnr::power::{generate, Request as PowerRequest};
use std::collections::HashMap;
use std::process::Command;

/// Sites 100 DBU wide and 1000 high.
const TECHNOLOGY: &str = "VERSION 5.8 ;
UNITS
  DATABASE MICRONS 1000 ;
END UNITS
LAYER M1
  TYPE ROUTING ;
  DIRECTION HORIZONTAL ;
  PITCH 0.2 ;
  WIDTH 0.05 ;
  SPACING 0.05 ;
END M1
SITE core
  CLASS CORE ;
  SYMMETRY Y ;
  SIZE 0.1 BY 1.0 ;
END core
END LIBRARY
";

fn cell(name: &str, class: &str, width: &str, extra: &str) -> String {
    format!(
        "MACRO {name}\n  CLASS {class} ;\n  SIZE {width} BY 1.0 ;\n  SYMMETRY X Y ;\n  SITE core ;\n{extra}END {name}\n"
    )
}

/// A two-site tap, a one-site logic cell, a one-site macro and two taps that
/// cannot serve.
fn library() -> Technology {
    let mut library = lef::parse(TECHNOLOGY).unwrap();
    let signal = "  PIN A\n    DIRECTION INPUT ;\n    PORT\n      LAYER M1 ;\n        RECT 0.02 0.4 0.08 0.5 ;\n    END\n  END A\n";
    let cells = [
        "VERSION 5.8 ;\n".to_owned(),
        cell("Tap", "CORE WELLTAP", "0.2", ""),
        cell("Spacer", "CORE SPACER", "0.2", ""),
        cell("Logic", "CORE", "0.1", ""),
        cell("Block", "BLOCK", "0.1", ""),
        cell("Signal", "CORE WELLTAP", "0.1", signal),
        cell("Uneven", "CORE WELLTAP", "0.15", ""),
        "END LIBRARY\n".to_owned(),
    ];
    lef::load_cells(&cells.concat(), &mut library).unwrap();
    library
}

/// Rows of `sites` sites alternating `N` and `FS`, with the sections `body`.
fn design(rows: u32, sites: u32, components: &[String], body: &str) -> Design {
    let mut text = format!(
        "VERSION 5.8 ;\nDIVIDERCHAR \"/\" ;\nBUSBITCHARS \"[]\" ;\nDESIGN top ;\nUNITS DISTANCE MICRONS 1000 ;\nDIEAREA ( 0 0 ) ( {} {} ) ;\n",
        sites * 100,
        rows * 1000
    );
    for row in 0..rows {
        let orientation = if row.is_multiple_of(2) { "N" } else { "FS" };
        text += &format!(
            "ROW r{row} core 0 {} {orientation} DO {sites} BY 1 STEP 100 0 ;\n",
            row * 1000
        );
    }
    let (regions, rest) = match body.split_once("END REGIONS\n") {
        Some((regions, rest)) => (format!("{regions}END REGIONS\n"), rest),
        None => (String::new(), body),
    };
    text += &regions;
    text += &format!("COMPONENTS {} ;\n", components.len());
    for component in components {
        text += &format!("  - {component} ;\n");
    }
    text += &format!("END COMPONENTS\n{rest}END DESIGN\n");
    def::validate(&text, &library()).unwrap_or_else(|error| panic!("{error}\n{text}"))
}

/// Whether every point of a row is within `distance` of the farther edge
/// of a tap in that row. Coverage boundaries are integral DBU, so checking
/// every whole and half DBU also finds gaps between integer boundaries.
fn covered((from, until): (Dbu, Dbu), taps: &[(Dbu, Dbu)], distance: Dbu) -> bool {
    (2 * from..=2 * until).all(|x| {
        taps.iter().any(|&(a, b)| {
            from <= a && b <= until && (x - 2 * a).abs().max((x - 2 * b).abs()) <= 2 * distance
        })
    })
}

/// The rows that fail the distance check, using the legal tap placements
/// and ROW records of the fixture.
fn uncovered_rows(
    design: &Design,
    library: &Technology,
    model: &str,
    distance: Dbu,
) -> Vec<String> {
    let tap = library
        .macros
        .iter()
        .find(|cell| cell.name == model)
        .unwrap();
    let tap_width = tap.size.unwrap().0;
    let fixed: Vec<_> = design
        .components
        .iter()
        .filter(|component| component.model == model)
        .filter_map(|component| match component.placement {
            Placement::Fixed(p) | Placement::Cover(p) => Some(p.location),
            Placement::Placed(_) | Placement::Unplaced => None,
        })
        .collect();
    let mut failed = Vec::new();
    for row in &design.rows {
        let site = library.sites.iter().find(|s| s.name == row.site).unwrap();
        let (x, y) = row.origin;
        let end = x + row.repeat.map_or(1, |repeat| repeat.count.0) * site.size.0;
        let taps: Vec<_> = fixed
            .iter()
            .filter(|&&(tap_x, tap_y)| tap_y == y && (tap_x - x) % site.size.0 == 0)
            .map(|&(tap_x, _)| (tap_x, tap_x + tap_width))
            .collect();
        if !covered((x, end), &taps, distance) {
            failed.push(row.name.clone());
        }
    }
    failed
}

/// The added taps as `(x, y, orientation)`, after checking what every run
/// must keep.
fn added(input: &Design, result: &Tapped, library: &Technology) -> Vec<(Dbu, Dbu, Orientation)> {
    let tapped = &result.design;
    assert_eq!(
        tapped.components[..input.components.len()],
        input.components[..]
    );
    assert_eq!(tapped.nets, input.nets);
    assert_eq!(tapped.special_nets, input.special_nets);
    assert_eq!(
        result.report.taps,
        (tapped.components.len() - input.components.len()) as u64
    );
    let text = def::write(tapped).unwrap();
    assert_eq!(&def::validate(&text, library).unwrap(), tapped);
    let again = tap(
        tapped,
        library,
        &result.report.model,
        result.report.max_distance,
    )
    .unwrap();
    assert_eq!(again.design, *tapped);
    assert_eq!(again.report.taps, 0);
    tapped.components[input.components.len()..]
        .iter()
        .map(|component| {
            let Placement::Fixed(position) = component.placement else {
                panic!("{} is not fixed", component.name);
            };
            assert_eq!(component.options.source, Some(ComponentSource::Dist));
            (
                position.location.0,
                position.location.1,
                position.orientation,
            )
        })
        .collect()
}

#[test]
fn taps_keep_to_legal_sites_and_cover_every_row() {
    let library = library();
    // Both rows extend across the macros. Soft and hard blockages also
    // restrict sites in the first row, and a partial blockage in the second
    // permits taps.
    let input = design(
        2,
        40,
        &[
            "m Block + FIXED ( 2000 0 ) N".to_owned(),
            "n Block + FIXED ( 2000 1000 ) N".to_owned(),
            "TAP_0 Logic + PLACED ( 0 0 ) N".to_owned(),
            "f Logic + FIXED ( 700 0 ) N".to_owned(),
        ],
        "BLOCKAGES 3 ;
  - PLACEMENT + SOFT RECT ( 600 0 ) ( 650 1000 ) ;
  - PLACEMENT RECT ( 3000 0 ) ( 3300 1000 ) ;
  - PLACEMENT + PARTIAL 50 RECT ( 0 1000 ) ( 2000 2000 ) ;
END BLOCKAGES
",
    );
    let result = tap(&input, &library, "Tap", 800).unwrap();
    let taps = added(&input, &result, &library);
    assert_eq!(
        uncovered_rows(&result.design, &library, "Tap", 800),
        Vec::<String>::new()
    );
    let legalized = legalize(&result.design, &library, &HashMap::new()).unwrap();
    assert!(verify(&legalized.design, &library).unwrap().is_legal());
    for &(x, y, orientation) in &taps {
        let row = if y == 0 {
            Orientation::N
        } else {
            Orientation::FS
        };
        assert_eq!(orientation, row);
        assert_eq!(x % 100, 0);
        // Off the macro, the blockages and the fixed cell of the first row.
        let taken: &[(Dbu, Dbu)] = if y == 0 {
            &[(600, 800), (2000, 2100), (3000, 3300)]
        } else {
            &[(2000, 2100)]
        };
        assert!(
            taken.iter().all(|&(a, b)| x + 200 <= a || b <= x),
            "{x} {y}"
        );
    }
    assert_eq!(result.design.components[4].name, "TAP_1");
    let segments: Vec<_> = result.report.rows.iter().map(|r| r.segments).collect();
    assert_eq!(segments, [1, 1]);

    // Every tap the search added is needed.
    for index in input.components.len()..result.design.components.len() {
        let mut without = result.design.clone();
        without.components.remove(index);
        assert_eq!(
            uncovered_rows(&without, &library, "Tap", 800).len(),
            1,
            "tap {index}"
        );
    }
}

#[test]
fn a_halo_keeps_taps_out_and_a_fence_gives_its_region() {
    let library = library();
    let input = design(
        1,
        30,
        &["m Block + FIXED ( 1400 0 ) N + HALO 200 0 200 0".to_owned()],
        "REGIONS 1 ;
  - f ( 0 0 ) ( 500 1000 ) + TYPE FENCE ;
END REGIONS
",
    );
    let result = tap(&input, &library, "Tap", 600).unwrap();
    added(&input, &result, &library);
    assert!(uncovered_rows(&result.design, &library, "Tap", 600).is_empty());
    for component in &result.design.components[1..] {
        let Placement::Fixed(position) = component.placement else {
            unreachable!()
        };
        let x = position.location.0;
        assert!(x + 200 <= 1200 || x >= 1700, "{x}");
        // Wholly in the fence, with its region, or wholly outside it.
        assert!(x + 200 <= 500 || x >= 500, "{x}");
        assert_eq!(component.options.region.is_some(), x + 200 <= 500, "{x}");
    }
}

/// Every way to lay out eight sites as free or occupied by a fixed cell: the
/// stage adds the fewest taps that any choice of legal sites needs, and
/// refuses exactly where no choice covers the row.
#[test]
fn the_tap_counts_match_an_exhaustive_search() {
    const SITES: u32 = 8;
    let library = library();
    for layout in 0..1_u32 << SITES {
        let free = |site| (layout >> site) & 1_u32 == 0;
        let components: Vec<String> = (0..SITES)
            .filter(|&site| !free(site))
            .map(|site| format!("c{site} Block + FIXED ( {} 0 ) N", site * 100))
            .collect();
        let input = design(1, SITES, &components, "");
        let starts: Vec<Dbu> = (0..SITES - 1)
            .filter(|&site| free(site) && free(site + 1))
            .map(|site| Dbu::from(site) * 100)
            .collect();
        for distance in [150, 200, 299, 300, 450] {
            let fewest = (0..1_u32 << starts.len())
                .filter_map(|mask| {
                    let taps: Vec<_> = starts
                        .iter()
                        .enumerate()
                        .filter(|(i, _)| mask >> i & 1 == 1)
                        .map(|(_, &x)| (x, x + 200))
                        .collect();
                    let apart = taps.windows(2).all(|pair| pair[0].1 <= pair[1].0);
                    (apart && covered((0, Dbu::from(SITES) * 100), &taps, distance))
                        .then_some(taps.len() as u64)
                })
                .min();
            let found = tap(&input, &library, "Tap", distance).ok();
            assert_eq!(
                found.as_ref().map(|result| result.report.taps),
                fewest,
                "occupied sites {layout:08b}, distance {distance}"
            );
            if let Some(result) = found {
                assert!(uncovered_rows(&result.design, &library, "Tap", distance).is_empty());
            }
        }
    }
}

#[test]
fn what_cannot_be_tapped_is_a_typed_error() {
    let library = library();
    let mut input = design(1, 20, &[], "");
    let mut fragment = input.rows[0].clone();
    fragment.name = "fragment".to_owned();
    fragment.origin.0 = 1900;
    fragment.repeat.as_mut().unwrap().count.0 = 1;
    input.rows[0].repeat.as_mut().unwrap().count.0 = 19;
    input.rows.push(fragment);
    let error = |name: &str, distance| tap(&input, &library, name, distance).unwrap_err();
    // The one-site ROW fragment abuts the first row and cannot fit a tap.
    let narrow = error("Tap", 10_000);
    assert_eq!(
        narrow,
        TapError::Uncovered {
            row: "fragment".to_owned(),
            x0: 1900,
            x1: 2000
        }
    );
    assert!(narrow.to_string().contains("row fragment"), "{narrow}");
    assert_eq!(error("Tap", 0), TapError::InvalidDistance { distance: 0 });
    assert!(matches!(error("Nope", 500), TapError::UnknownMacro { .. }));
    assert!(matches!(error("Signal", 500), TapError::SignalPin { .. }));
    assert!(matches!(
        error("Uneven", 500),
        TapError::DoesNotFit {
            misfit: Misfit::Width,
            ..
        }
    ));
}

#[test]
fn a_pinless_spacer_cannot_be_used_as_a_tap() {
    let error = tap(&design(1, 10, &[], ""), &library(), "Spacer", 600).unwrap_err();
    assert_eq!(
        error,
        TapError::NotWellTap {
            model: "Spacer".to_owned(),
        }
    );
    assert!(error.to_string().contains("CORE WELLTAP"), "{error}");
}

#[test]
fn group_membership_constrains_the_candidate_footprints() {
    let library = library();
    let input = design(
        1,
        10,
        &[],
        "REGIONS 1 ;
  - pen ( 0 0 ) ( 200 1000 ) ;
END REGIONS
GROUPS 1 ;
  - all * + REGION pen ;
END GROUPS
",
    );
    let result = tap(&input, &library, "Tap", 1000).unwrap();
    assert_eq!(added(&input, &result, &library), [(0, 0, Orientation::N)]);
    let membership = result.design.region_membership().unwrap();
    assert_eq!(membership.region_of, [Some(0)]);
}

#[test]
fn existing_taps_need_both_macro_and_site_orientation_support() {
    let input = design(1, 10, &["old Tap + FIXED ( 400 0 ) FN".to_owned()], "");
    for (site_allows, macro_allows) in [(false, false), (true, false), (false, true), (true, true)]
    {
        let mut library = library();
        if !site_allows {
            library.sites[0]
                .symmetry
                .retain(|&flag| flag != Symmetry::Y);
        }
        if !macro_allows {
            let tap = library
                .macros
                .iter_mut()
                .find(|cell| cell.name == "Tap")
                .unwrap();
            tap.symmetry.retain(|&flag| flag != Symmetry::Y);
        }
        let result = tap(&input, &library, "Tap", 600).unwrap();
        let new = added(&input, &result, &library);
        if site_allows && macro_allows {
            assert_eq!(result.report.existing_taps, 1);
            assert!(new.is_empty());
        } else {
            assert_eq!(result.report.existing_taps, 0);
            assert_eq!(new.len(), 2);
        }
    }
}

#[test]
fn unresolved_group_regions_return_a_typed_error_from_the_library() {
    let text = def::write(&design(1, 10, &[], "")).unwrap().replace(
        "END DESIGN",
        "GROUPS 1 ;\n  - all * + REGION missing ;\nEND GROUPS\nEND DESIGN",
    );
    let input = def::parse(&text).unwrap();
    assert_eq!(
        tap(&input, &library(), "Tap", 600).unwrap_err(),
        TapError::Legalize(LegalizeError::Region(RegionError::UnknownRegion {
            owner: "group all".to_owned(),
            region: "missing".to_owned(),
        }))
    );
}

const CTS_TECH: &str = include_str!("fixtures/cts/technology.lef");
const CTS_CELLS: &str = include_str!("fixtures/cts/macros.lef");
const CTS_DESIGN: &str = include_str!("fixtures/cts/design.def");
const CTS_REQUEST: &str = include_str!("fixtures/cts/request.json");

/// The library `cells` with a tap of `width` by `height` microns on `site`,
/// with a supply rail of `rail` microns on `layer` at each of its edges.
fn with_tap(
    technology: &str,
    cells: &str,
    (site, layer): (&str, &str),
    (width, height, rail): (f64, f64, f64),
) -> Technology {
    let pin = |name: &str, purpose: &str, low: f64, high: f64| {
        format!(
            "  PIN {name}\n    DIRECTION INOUT ;\n    USE {purpose} ;\n    PORT\n      LAYER {layer} ;\n        RECT 0 {low} {width} {high} ;\n    END\n  END {name}\n"
        )
    };
    let tap = format!(
        "MACRO Tap\n  CLASS CORE WELLTAP ;\n  ORIGIN 0 0 ;\n  SIZE {width} BY {height} ;\n  SYMMETRY X Y ;\n  SITE {site} ;\n{}{}END Tap\n",
        // Three decimals: whole database units.
        pin("VPWR", "POWER", ((height - rail) * 1000.0).round() / 1000.0, height),
        pin("VGND", "GROUND", 0.0, rail),
    );
    let mut library = lef::parse(technology).unwrap();
    lef::load_cells(cells, &mut library).unwrap();
    lef::load_cells(&format!("VERSION 5.8 ;\n{tap}END LIBRARY\n"), &mut library).unwrap();
    library
}

#[test]
fn placement_clock_tree_and_filler_insertion_keep_the_taps() {
    let library = with_tap(CTS_TECH, CTS_CELLS, ("CtsSite", "M2"), (1.0, 2.0, 0.15));
    let floorplan = def::validate(CTS_DESIGN, &library).unwrap();
    let tapped = tap(&floorplan, &library, "Tap", 8000).unwrap();
    added(&floorplan, &tapped, &library);
    let taps: Vec<_> = tapped.design.components[floorplan.components.len()..].to_vec();
    assert!(taps.len() >= 10, "{}", taps.len());

    let check = |design: &Design, stage: &str| {
        for tap in &taps {
            assert!(design.components.contains(tap), "{stage}: {}", tap.name);
        }
        let verification = verify(design, &library).unwrap();
        assert!(
            verification.is_legal(),
            "{stage}: {:?}",
            verification.violations
        );
        assert!(
            uncovered_rows(design, &library, "Tap", 8000).is_empty(),
            "{stage}"
        );
    };
    let placed = place(&tapped.design, &library, &GlobalPlaceOptions::default()).unwrap();
    check(&placed.legalized.design, "placement");
    let request = CtsRequest::parse_json(CTS_REQUEST).unwrap();
    let buffered = insert(&placed.legalized.design, &library, &request).unwrap();
    assert!(buffered.design.components.len() > placed.legalized.design.components.len());
    check(&buffered.design, "clock tree");
    let filled = fill(&buffered.design, &library, &["CtsFill".to_owned()]).unwrap();
    assert!(filled.report.fillers > 0);
    check(&filled.design, "fill");
}

const POWER_TECH: &str = include_str!("fixtures/sky130_like/technology.lef");
const POWER_CELLS: &str = include_str!("fixtures/routed/macros.lef");
const POWER_DESIGN: &str = include_str!("fixtures/power/design.def");
const POWER_REQUEST: &str = include_str!("fixtures/power/request.json");

#[test]
fn the_supply_rails_reach_every_tap() {
    let library = with_tap(POWER_TECH, POWER_CELLS, ("LokRow", "S2"), (0.84, 2.8, 0.14));
    let input = def::validate(POWER_DESIGN, &library).unwrap();
    let request = PowerRequest::parse_json(POWER_REQUEST).unwrap();
    let tapped = tap(&input, &library, "Tap", 2520).unwrap();
    let taps = added(&input, &tapped, &library).len();
    assert!(taps > 0);
    let placed = legalize(&tapped.design, &library, &HashMap::new()).unwrap();
    let before = generate(
        &legalize(&input, &library, &HashMap::new()).unwrap().design,
        &library,
        &request,
    )
    .unwrap();
    let after = generate(&placed.design, &library, &request).unwrap();
    assert!(after.report.contact_verified(), "{:?}", after.report);
    for (without, with) in before.report.supplies.iter().zip(&after.report.supplies) {
        assert_eq!(with.reached_pins, without.reached_pins + taps);
    }
}

#[test]
fn the_command_repeats_its_bytes_and_writes_nothing_on_a_refusal() {
    let dir = std::env::temp_dir().join(format!("ariadne-tap-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = |name: &str| dir.join(name);
    std::fs::write(path("technology.lef"), TECHNOLOGY).unwrap();
    let taps = format!(
        "VERSION 5.8 ;\n{}END LIBRARY\n",
        cell("Tap", "CORE WELLTAP", "0.2", "")
    );
    std::fs::write(path("tap.lef"), taps).unwrap();
    std::fs::write(path("in.def"), def::write(&design(1, 10, &[], "")).unwrap()).unwrap();
    let run = |out: &str, extra: &[&str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_ariadne-tap"));
        for lef in ["technology.lef", "tap.lef"] {
            command.arg("--lef").arg(path(lef));
        }
        command
            .arg("--def")
            .arg(path("in.def"))
            .arg("--def-out")
            .arg(path(out))
            .args(["--tap", "Tap"])
            .args(extra)
            .output()
            .unwrap()
    };
    let first = run("a.def", &["--max-distance", "600"]);
    let second = run("b.def", &["--max-distance", "600"]);
    assert!(first.status.success(), "{first:?}");
    assert_eq!(first.stdout, second.stdout);
    assert_eq!(
        std::fs::read(path("a.def")).unwrap(),
        std::fs::read(path("b.def")).unwrap()
    );
    assert!(String::from_utf8_lossy(&first.stdout).starts_with("{\"schema\":\"ariadne-pnr/tap/1\""));
    assert_eq!(run("d.def", &[]).status.code(), Some(2));

    let blocked = design(
        1,
        10,
        &[],
        "BLOCKAGES 1 ;\n  - PLACEMENT + SOFT RECT ( 200 0 ) ( 800 1000 ) ;\nEND BLOCKAGES\n",
    );
    std::fs::write(path("in.def"), def::write(&blocked).unwrap()).unwrap();
    let report = path("blocked.json");
    let refused = run(
        "blocked.def",
        &[
            "--max-distance",
            "200",
            "--output",
            report.to_str().unwrap(),
        ],
    );
    assert_eq!(refused.status.code(), Some(1), "{refused:?}");
    assert!(String::from_utf8_lossy(&refused.stderr).contains("row r0"));
    assert!(refused.stdout.is_empty());
    assert!(!path("blocked.def").exists());
    assert!(!report.exists());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn openroad_accepts_a_tapped_design() {
    let Ok(version) = Command::new("openroad").arg("-version").output() else {
        eprintln!("SKIPPED: this test needs openroad on PATH and it is not installed");
        return;
    };
    println!("openroad {}", String::from_utf8_lossy(&version.stdout));
    let input = design(4, 40, &["a Logic + PLACED ( 500 0 ) N".to_owned()], "");
    let library = library();
    let tapped = tap(&input, &library, "Tap", 700).unwrap();
    let legalized = legalize(&tapped.design, &library, &HashMap::new()).unwrap();
    let dir = std::env::temp_dir().join(format!("ariadne-tap-openroad-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let cells = format!(
        "VERSION 5.8 ;\n{}{}END LIBRARY\n",
        cell("Tap", "CORE WELLTAP", "0.2", ""),
        cell("Logic", "CORE", "0.1", "")
    );
    std::fs::write(dir.join("technology.lef"), TECHNOLOGY).unwrap();
    std::fs::write(dir.join("cells.lef"), cells).unwrap();
    std::fs::write(
        dir.join("design.def"),
        def::write(&legalized.design).unwrap(),
    )
    .unwrap();
    let script = "read_lef technology.lef\nread_lef cells.lef\nread_def design.def\ncheck_placement -verbose\nputs ACCEPTED\n";
    std::fs::write(dir.join("check.tcl"), script).unwrap();
    let run = Command::new("openroad")
        .args(["-no_splash", "-exit", "check.tcl"])
        .current_dir(&dir)
        .output()
        .unwrap();
    let log = format!(
        "{}{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
    println!("{log}");
    assert!(run.status.success() && log.contains("ACCEPTED"), "{log}");
    assert!(!log.contains("Error"), "{log}");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Filler and tap errors give the same reason for each misfit.
#[test]
fn misfit_messages_share_their_reasons() {
    let reasons = [
        (Misfit::NoSize, "it declares no SIZE"),
        (Misfit::NoSite, "it names no SITE of the library"),
        (Misfit::NoRowOfSite, "no row uses its site"),
        (Misfit::Height, "it is not one site high"),
        (Misfit::Width, "it is not a whole number of sites wide"),
        (Misfit::TooWide, "it is too many sites wide"),
        (Misfit::Orientation, "no row takes an orientation it allows"),
    ];
    for (misfit, reason) in reasons {
        let model = "M".to_owned();
        assert_eq!(
            FillError::DoesNotFit { model, misfit }.to_string(),
            format!("filler macro M does not fit the rows: {reason}")
        );
        let model = "M".to_owned();
        assert_eq!(
            TapError::DoesNotFit { model, misfit }.to_string(),
            format!("tap macro M does not fit the rows: {reason}")
        );
    }
}
