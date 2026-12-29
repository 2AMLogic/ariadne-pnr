//! Well-tap insertion: coverage judged by a check of its own, the tap counts
//! against an exhaustive search, the later stages on a tapped block, and the
//! `ariadne-tap` command.

use ariadne_pnr::cts::buffer::{insert, Request as CtsRequest};
use ariadne_pnr::def::{
    self, Blockage, Component, ComponentSource, Design, Orientation, Placement, PlacementLimit,
};
use ariadne_pnr::geometry::Dbu;
use ariadne_pnr::lef::{self, MacroClass, Technology};
use ariadne_pnr::legalize::{fill, legalize, tap, verify, Misfit, TapError, Tapped};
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

/// Whether every point of every stretch is within `distance` of the farther
/// edge of a tap inside that stretch. Everything is in half DBU steps.
fn covered(stretches: &[(Dbu, Dbu)], taps: &[(Dbu, Dbu)], distance: Dbu) -> bool {
    stretches.iter().all(|&(from, until)| {
        (2 * from..=2 * until).all(|x| {
            taps.iter().any(|&(a, b)| {
                from <= a && b <= until && (x - 2 * a).abs().max((x - 2 * b).abs()) <= 2 * distance
            })
        })
    })
}

/// The coverage definition of the documentation, applied to a written design
/// from its own records: the names of the rows that fail it. It takes nothing
/// from the insertion but the design.
fn uncovered_rows(
    design: &Design,
    library: &Technology,
    model: &str,
    distance: Dbu,
) -> Vec<String> {
    let size = |component: &Component| {
        let macro_ = library
            .macros
            .iter()
            .find(|macro_| macro_.name == component.model)
            .unwrap();
        (macro_.size.unwrap(), macro_.class)
    };
    let die = design.die_area.as_ref().unwrap().bounds().unwrap();
    let halos: Vec<_> = design
        .components
        .iter()
        .filter_map(|component| {
            let halo = component.options.halo.as_ref()?;
            let Placement::Fixed(p) = component.placement else {
                panic!("a halo here is on a fixed component");
            };
            // The margins are read as written, which is right for `N`.
            assert_eq!(p.orientation, Orientation::N);
            let ((w, h), _) = size(component);
            let (x, y) = p.location;
            Some([
                (x - halo.left, y - halo.bottom),
                (x + w + halo.right, y + h + halo.top),
            ])
        })
        .collect();
    let keep_outs: Vec<_> = design
        .blockages
        .iter()
        .filter_map(|blockage| match blockage {
            Blockage::Placement(entry)
                if !matches!(entry.limit, Some(PlacementLimit::Partial(_))) =>
            {
                Some(entry.rects.clone())
            }
            _ => None,
        })
        .flatten()
        .chain(halos)
        .collect();
    let mut failed = Vec::new();
    for row in &design.rows {
        let site = library.sites.iter().find(|s| s.name == row.site).unwrap();
        let (width, height) = (site.size.0, site.size.1);
        let (x, y) = row.origin;
        let meets = |[(ax, ay), (bx, by)]: [(Dbu, Dbu); 2], from: Dbu| {
            ax.min(bx) < from + width
                && ax.max(bx) > from
                && ay.min(by) < y + height
                && ay.max(by) > y
        };
        let fixed: Vec<_> = design
            .components
            .iter()
            .filter_map(|component| {
                let (Placement::Fixed(p) | Placement::Cover(p)) = component.placement else {
                    return None;
                };
                let ((w, h), class) = size(component);
                let (cx, cy) = p.location;
                let is_cell = matches!(class, MacroClass::Core(_) | MacroClass::Endcap(_));
                Some(([(cx, cy), (cx + w, cy + h)], is_cell, component))
            })
            .collect();
        let mut stretches: Vec<(Dbu, Dbu)> = Vec::new();
        for index in 0..row.repeat.unwrap().count.0 {
            let from = x + index * width;
            let in_die = from >= die[0].0 && from + width <= die[1].0;
            let macro_ = fixed.iter().any(|f| !f.1 && meets(f.0, from));
            let held = fixed.iter().any(|f| f.1 && meets(f.0, from));
            let kept_out = keep_outs.iter().any(|&rect| meets(rect, from));
            if !in_die || macro_ || (kept_out && !held) {
                continue;
            }
            match stretches.last_mut() {
                Some(last) if last.1 == from => last.1 += width,
                _ => stretches.push((from, from + width)),
            }
        }
        let taps: Vec<_> = fixed
            .iter()
            .filter(|f| f.2.model == model && f.0[0].1 == y)
            .map(|f| (f.0[0].0, f.0[1].0))
            .collect();
        if !covered(&stretches, &taps, distance) {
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
fn taps_keep_to_legal_sites_and_cover_every_stretch() {
    let library = library();
    // A macro cuts both rows, a soft and a hard blockage keep taps out of
    // the first, a partial one does not, and a name is taken.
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
    // The fixed cell at 700 is a stretch of its own only if the blockage
    // beside it cuts the row: sites 0..6, 7..20, 21..30 and 33..40.
    assert_eq!(segments, [4, 2]);

    // Removing any tap of a stretch that needs each one is found. Every tap
    // the search added is needed.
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

/// Every way to lay out eight sites as free, macro or fixed core cell: the
/// stage adds the fewest taps that any choice of legal sites needs, and
/// refuses exactly where no choice covers the row.
#[test]
fn the_tap_counts_match_an_exhaustive_search() {
    const SITES: u32 = 8;
    let library = library();
    for layout in 0..3_u32.pow(SITES) {
        let kinds: Vec<u32> = (0..SITES).map(|s| layout / 3_u32.pow(s) % 3).collect();
        let components: Vec<String> = kinds
            .iter()
            .enumerate()
            .filter(|(_, &kind)| kind != 0)
            .map(|(site, &kind)| {
                let model = if kind == 1 { "Block" } else { "Logic" };
                format!("c{site} {model} + FIXED ( {} 0 ) N", site * 100)
            })
            .collect();
        let input = design(1, SITES, &components, "");
        let mut stretches: Vec<(Dbu, Dbu)> = Vec::new();
        for (site, _) in kinds.iter().enumerate().filter(|(_, &kind)| kind != 1) {
            let from = site as Dbu * 100;
            match stretches.last_mut() {
                Some(last) if last.1 == from => last.1 += 100,
                _ => stretches.push((from, from + 100)),
            }
        }
        let starts: Vec<Dbu> = (0..SITES as usize - 1)
            .filter(|&s| kinds[s] == 0 && kinds[s + 1] == 0)
            .map(|s| s as Dbu * 100)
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
                    (apart && covered(&stretches, &taps, distance)).then_some(taps.len() as u64)
                })
                .min();
            let found = tap(&input, &library, "Tap", distance).ok();
            assert_eq!(
                found.as_ref().map(|result| result.report.taps),
                fewest,
                "layout {kinds:?}, distance {distance}"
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
    let input = design(2, 20, &["m Block + FIXED ( 100 1000 ) N".to_owned()], "");
    let error = |name: &str, distance| tap(&input, &library, name, distance).unwrap_err();
    // One site left of the macro in the second row takes no two-site tap.
    let narrow = error("Tap", 10_000);
    assert_eq!(
        narrow,
        TapError::Uncovered {
            row: "r1".to_owned(),
            x0: 0,
            x1: 100
        }
    );
    assert!(narrow.to_string().contains("row r1"), "{narrow}");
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
    std::fs::write(path("technology.lef"), CTS_TECH).unwrap();
    let tap_cell = "VERSION 5.8 ;\nMACRO Tap\n  CLASS CORE WELLTAP ;\n  SIZE 1.0 BY 2.0 ;\n  SYMMETRY X Y ;\n  SITE CtsSite ;\nEND Tap\nEND LIBRARY\n";
    std::fs::write(path("cells.lef"), CTS_CELLS).unwrap();
    std::fs::write(path("tap.lef"), tap_cell).unwrap();
    std::fs::write(path("in.def"), CTS_DESIGN).unwrap();
    let run = |out: &str, extra: &[&str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_ariadne-tap"));
        for lef in ["technology.lef", "cells.lef", "tap.lef"] {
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
    let first = run("a.def", &["--max-distance", "8000"]);
    let second = run("b.def", &["--max-distance", "8000"]);
    assert!(first.status.success(), "{first:?}");
    assert_eq!(first.stdout, second.stdout);
    assert_eq!(
        std::fs::read(path("a.def")).unwrap(),
        std::fs::read(path("b.def")).unwrap()
    );
    assert!(String::from_utf8_lossy(&first.stdout).starts_with("{\"schema\":\"ariadne-pnr/tap/1\""));
    let refused = run("c.def", &["--max-distance", "600"]);
    assert_eq!(refused.status.code(), Some(1), "{refused:?}");
    assert!(String::from_utf8_lossy(&refused.stderr).contains("row ROW_0"));
    assert!(!path("c.def").exists());
    assert_eq!(run("d.def", &[]).status.code(), Some(2));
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
