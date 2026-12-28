//! Filler insertion on small designs whose sites are counted by hand, the
//! `ariadne-fill` command, and OpenROAD's `check_placement` on a filled
//! design as a black-box oracle.

use ariadne_pnr::check::{self, Status};
use ariadne_pnr::def::{self, Component, ComponentSource, Design, Orientation, Placement};
use ariadne_pnr::lef::{self, Technology};
use ariadne_pnr::legalize::{
    empty_site_intervals, fill, verify, FillError, Filled, Gap, Misfit, ViolationKind,
};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Sites 100 DBU wide and 1000 high.
const TECHNOLOGY: &str = "VERSION 5.8 ;
UNITS
  DATABASE MICRONS 1000 ;
END UNITS
MANUFACTURINGGRID 0.005 ;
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
SITE other
  CLASS CORE ;
  SIZE 0.1 BY 1.0 ;
END other
END LIBRARY
";

/// A macro of `sites` sites with both rails, and `extra` pins.
fn cell(name: &str, class: &str, sites: u32, site: &str, extra: &str) -> String {
    let width = f64::from(sites) / 10.0;
    let rail = |pin: &str, purpose: &str, low: f64, high: f64| {
        format!(
            "  PIN {pin}\n    DIRECTION INOUT ;\n    USE {purpose} ;\n    PORT\n      LAYER M1 ;\n        RECT 0 {low} {width} {high} ;\n    END\n  END {pin}\n"
        )
    };
    format!(
        "MACRO {name}\n  CLASS {class} ;\n  ORIGIN 0 0 ;\n  SIZE {width} BY 1.0 ;\n  SYMMETRY X Y ;\n  SITE {site} ;\n{}{}{extra}END {name}\n",
        rail("VPWR", "POWER", 0.95, 1.0),
        rail("VGND", "GROUND", 0.0, 0.05),
    )
}

fn cells_lef() -> String {
    let signal = "  PIN A\n    DIRECTION INPUT ;\n    PORT\n      LAYER M1 ;\n        RECT 0.02 0.4 0.08 0.5 ;\n    END\n  END A\n";
    let mut text = String::from("VERSION 5.8 ;\n");
    text += &cell("Gate", "CORE", 2, "core", signal);
    for sites in [1, 2, 3, 4] {
        text += &cell(&format!("Fill{sites}"), "CORE SPACER", sites, "core", "");
    }
    text += &cell("Signal", "CORE SPACER", 1, "core", signal);
    text += &cell("Elsewhere", "CORE SPACER", 1, "other", "");
    text += "MACRO Tall\n  CLASS CORE SPACER ;\n  SIZE 0.1 BY 2.0 ;\n  SITE core ;\nEND Tall\n";
    text +=
        "MACRO Uneven\n  CLASS CORE SPACER ;\n  SIZE 0.15 BY 1.0 ;\n  SITE core ;\nEND Uneven\n";
    text += "END LIBRARY\n";
    text
}

fn library() -> Technology {
    let mut library = lef::parse(TECHNOLOGY).unwrap();
    lef::load_cells(&cells_lef(), &mut library).unwrap();
    library
}

const SUPPLIES: &str = "SPECIALNETS 2 ;
  - VPWR ( * VPWR ) + USE POWER ;
  - VGND ( * VGND ) + USE GROUND ;
END SPECIALNETS
";

/// Rows of 20 sites from the origin, alternating `N` and `FS`, with the
/// sections `body`.
fn design(rows: u32, components: &[&str], body: &str) -> Design {
    let mut text = format!(
        "VERSION 5.8 ;\nDIVIDERCHAR \"/\" ;\nBUSBITCHARS \"[]\" ;\nDESIGN top ;\nUNITS DISTANCE MICRONS 1000 ;\nDIEAREA ( 0 0 ) ( 2000 {} ) ;\n",
        rows * 1000
    );
    for row in 0..rows {
        let orientation = if row.is_multiple_of(2) { "N" } else { "FS" };
        text += &format!(
            "ROW r{row} core 0 {} {orientation} DO 20 BY 1 STEP 100 0 ;\n",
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

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|name| (*name).to_owned()).collect()
}

/// Fills and checks what every result must keep: it passes `verify`, the
/// input's records are unchanged, and a second run adds nothing.
fn filled(input: &Design, fillers: &[&str]) -> Filled {
    let library = library();
    let result = fill(input, &library, &names(fillers)).unwrap();
    let verification = verify(&result.design, &library).unwrap();
    assert!(verification.is_legal(), "{:?}", verification.violations);
    assert_eq!(
        result.design.components[..input.components.len()],
        input.components[..]
    );
    let count = result.design.components.len() - input.components.len();
    assert_eq!(result.report.fillers, count as u64);
    let empty: i128 = empty_site_intervals(&result.design, &library)
        .unwrap()
        .iter()
        .map(|interval| i128::from(interval.sites))
        .sum();
    assert_eq!(result.report.empty_sites, empty);
    // The written DEF reads back as the same design.
    let text = def::write(&result.design).unwrap();
    assert_eq!(def::validate(&text, &library).unwrap(), result.design);
    let again = fill(&result.design, &library, &names(fillers)).unwrap();
    assert_eq!(again.report.fillers, 0);
    assert_eq!(again.design, result.design);
    result
}

/// The added fillers as `(macro, x, y, orientation)`.
fn added(input: &Design, result: &Filled) -> Vec<(String, i64, i64, Orientation)> {
    result.design.components[input.components.len()..]
        .iter()
        .map(|component| {
            let Placement::Placed(position) = component.placement else {
                panic!("{} is not placed", component.name);
            };
            assert_eq!(component.options.source, Some(ComponentSource::Dist));
            let (x, y) = position.location;
            (component.model.clone(), x, y, position.orientation)
        })
        .collect()
}

fn entry(model: &str, x: i64, y: i64, orientation: Orientation) -> (String, i64, i64, Orientation) {
    (model.to_owned(), x, y, orientation)
}

fn gap(row: &str, x: i64, y: i64, sites: i64) -> Gap {
    Gap {
        row: row.to_owned(),
        x,
        y,
        sites,
    }
}

#[test]
fn widths_cover_a_gap_that_the_largest_first_would_not() {
    // Six empty sites between two gates: 3 + 3, not 4 and two left over.
    let input = design(
        1,
        &[
            "a Gate + PLACED ( 0 0 ) N",
            "b Gate + PLACED ( 800 0 ) N",
            "c Gate + FIXED ( 1000 0 ) N",
        ],
        SUPPLIES,
    );
    let result = filled(&input, &["Fill4", "Fill3"]);
    use Orientation::N;
    // And the eight sites after `c`: 4 + 4.
    assert_eq!(
        added(&input, &result),
        [
            entry("Fill3", 200, 0, N),
            entry("Fill3", 500, 0, N),
            entry("Fill4", 1200, 0, N),
            entry("Fill4", 1600, 0, N),
        ]
    );
    assert_eq!(result.report.sites_filled, 14);
    assert_eq!(result.report.gap_count, 0);
    assert_eq!(
        result.report.cells,
        [("Fill4".to_owned(), 2), ("Fill3".to_owned(), 2)]
    );
    let with_unit_filler = filled(&input, &["Fill4", "Fill3", "Fill1"]);
    assert_eq!(added(&input, &with_unit_filler), added(&input, &result));
}

#[test]
fn a_clipped_row_a_flipped_row_and_a_gap_no_width_fits() {
    // Row r0 is cut at x = 1250 by a soft blockage that clips site 12, and
    // at 300 by a hard one: sites 0..2 (a gate), 3 blocked, 4..12 free.
    // Row r1 is FS with gates leaving 2 sites free, then 9.
    let body = "BLOCKAGES 2 ;
  - PLACEMENT + SOFT RECT ( 1250 0 ) ( 2000 1000 ) ;
  - PLACEMENT RECT ( 300 100 ) ( 400 200 ) ;
END BLOCKAGES
"
    .to_owned()
        + SUPPLIES;
    let input = design(
        2,
        &[
            "a Gate + PLACED ( 0 0 ) N",
            "b Gate + PLACED ( 200 1000 ) FS",
            "c Gate + PLACED ( 1700 1000 ) S",
            "FILLER_0 Gate + PLACED ( 600 1000 ) FS",
        ],
        &body,
    );
    let result = filled(&input, &["Fill3", "Fill4"]);
    use Orientation::{FS, N};
    // r0: site 2 takes nothing; sites 4..12 are 4 + 4. r1: sites 0..2 take
    // nothing, nor do sites 4..6; the nine sites 8..17 are 3 + 3 + 3.
    let fillers = added(&input, &result);
    assert_eq!(fillers[0], entry("Fill4", 400, 0, N));
    assert_eq!(fillers[1], entry("Fill4", 800, 0, N));
    assert!(fillers[2..].iter().all(|f| f.2 == 1000 && f.3 == FS));
    assert_eq!(
        fillers[2..].iter().map(|f| f.1).collect::<Vec<_>>(),
        [800, 1100, 1400]
    );
    assert_eq!(
        result.report.gaps,
        [
            gap("r0", 200, 0, 1),
            gap("r1", 0, 1000, 2),
            gap("r1", 400, 1000, 2),
            gap("r1", 1900, 1000, 1),
        ]
    );
    assert_eq!((result.report.gap_count, result.report.empty_sites), (4, 6));
    // The component that had the first name keeps it.
    assert!(result.design.components[4..]
        .iter()
        .all(|component| component.name != "FILLER_0"));
}

#[test]
fn a_halo_keeps_fillers_out() {
    let input = design(
        1,
        &["m Gate + FIXED ( 800 0 ) N + HALO 200 0 300 0"],
        SUPPLIES,
    );
    let result = filled(&input, &["Fill1"]);
    let xs: Vec<i64> = added(&input, &result).iter().map(|f| f.1 / 100).collect();
    assert_eq!(xs, [0, 1, 2, 3, 4, 5, 13, 14, 15, 16, 17, 18, 19]);
}

#[test]
fn a_long_list_of_gaps_is_bounded_and_counted() {
    let components: Vec<String> = (0..60)
        .flat_map(|row: u32| {
            (0..6).map(move |k| {
                let orientation = if row.is_multiple_of(2) { "N" } else { "FS" };
                format!(
                    "g{row}_{k} Gate + PLACED ( {} {} ) {orientation}",
                    k * 300,
                    row * 1000
                )
            })
        })
        .collect();
    let components: Vec<&str> = components.iter().map(String::as_str).collect();
    let input = design(60, &components, SUPPLIES);
    // One free site after each gate but the last, which leaves three.
    let result = filled(&input, &["Fill4"]);
    assert_eq!(result.report.fillers, 0);
    assert_eq!(result.report.gap_count, 360);
    assert_eq!(result.report.gaps.len(), 256);
    assert_eq!(result.report.empty_sites, 60 * 8);
}

#[test]
fn a_fence_takes_its_own_fillers_and_cuts_the_runs() {
    // The fence holds sites 5..15 whole and half of site 15.
    let body = "REGIONS 2 ;
  - pen ( 500 0 ) ( 1550 1000 ) + TYPE FENCE ;
  - soft ( 1600 0 ) ( 1800 1000 ) ;
END REGIONS
"
    .to_owned()
        + SUPPLIES;
    let input = design(1, &[], &body);
    let result = filled(&input, &["Fill4", "Fill1"]);
    let fillers: Vec<(i64, i64, Option<&str>)> = result
        .design
        .components
        .iter()
        .map(|c: &Component| {
            let Placement::Placed(p) = c.placement else {
                panic!()
            };
            let width = if c.model == "Fill4" { 4 } else { 1 };
            (p.location.0 / 100, width, c.options.region.as_deref())
        })
        .collect();
    let inside = Some("pen");
    assert_eq!(
        fillers,
        [
            (0, 4, None),
            (4, 1, None),
            (5, 4, inside),
            (9, 4, inside),
            (13, 1, inside),
            (14, 1, inside),
            (16, 4, None),
        ]
    );
    assert_eq!(result.report.gaps, [gap("r0", 1500, 0, 1)]);
}

#[test]
fn only_the_first_declaration_of_a_fence_name_can_take_fillers() {
    let input = design(
        1,
        &[],
        "REGIONS 2 ;
  - pen ( 0 0 ) ( 100 1000 ) + TYPE FENCE ;
  - pen ( 100 0 ) ( 200 1000 ) + TYPE FENCE ;
END REGIONS
BLOCKAGES 1 ;
  - PLACEMENT RECT ( 200 0 ) ( 2000 1000 ) ;
END BLOCKAGES
",
    );
    let result = filled(&input, &["Fill1"]);
    assert_eq!(result.report.sites_filled, 1);
    assert_eq!(result.report.gaps, [gap("r0", 100, 0, 1)]);
    assert_eq!(
        result.design.region_membership().unwrap().region_of,
        [Some(0)]
    );
    let dir = scratch("duplicate-fence", &input);
    let run = command(&dir, &["Fill1"], "filled.def");
    assert_eq!(run.status.code(), Some(0), "{run:?}");
    let output = std::fs::read_to_string(dir.join("filled.def")).unwrap();
    let output = def::validate(&output, &library()).unwrap();
    assert!(verify(&output, &library()).unwrap().is_legal());
    assert_eq!(output, result.design);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_group_that_claims_the_names_is_answered_by_another_or_by_an_error() {
    let body = |pattern: &str| {
        format!(
            "REGIONS 1 ;
  - pen ( 1000 0 ) ( 2000 1000 ) + TYPE FENCE ;
END REGIONS
{SUPPLIES}GROUPS 1 ;
  - g {pattern} + REGION pen ;
END GROUPS
"
        )
    };
    // Fillers outside the fence may not be named `FILLER_*`.
    let input = design(1, &[], &body("FILLER_*"));
    let result = filled(&input, &["Fill1"]);
    let named = |prefix: &str| {
        result
            .design
            .components
            .iter()
            .filter(|c| c.name.starts_with(prefix))
            .count()
    };
    assert_eq!((named("FILLER_"), named("ariadne_filler_")), (10, 10));

    let input = design(1, &[], &body("*"));
    assert!(matches!(
        fill(&input, &library(), &names(&["Fill1"])),
        Err(FillError::NameClaimed { .. })
    ));
}

#[test]
fn a_name_skipped_outside_a_fence_can_be_used_inside_it() {
    let input = design(
        1,
        &[],
        "REGIONS 1 ;
  - pen ( 100 0 ) ( 200 1000 ) + TYPE FENCE ;
END REGIONS
BLOCKAGES 1 ;
  - PLACEMENT RECT ( 200 0 ) ( 2000 1000 ) ;
END BLOCKAGES
GROUPS 1 ;
  - claimed *0 + REGION pen ;
END GROUPS
",
    );
    let result = filled(&input, &["Fill1"]);
    let names: Vec<_> = result
        .design
        .components
        .iter()
        .map(|component| component.name.as_str())
        .collect();
    assert_eq!(names, ["FILLER_1", "FILLER_0"]);
    assert_eq!(
        result.design.region_membership().unwrap().region_of,
        [None, Some(0)]
    );
}

#[test]
fn a_group_can_claim_a_filler_whose_footprint_is_inside_its_inclusive_region() {
    let body = "REGIONS 1 ;
  - incl ( 0 0 ) ( 150 1000 ) ( 150 0 ) ( 600 1000 ) ;
END REGIONS
BLOCKAGES 1 ;
  - PLACEMENT RECT ( 800 0 ) ( 2000 1000 ) ;
END BLOCKAGES
GROUPS 1 ;
  - all FILLER_* + REGION incl ;
END GROUPS
";
    let input = design(1, &[], body);
    let result = filled(&input, &["Fill4"]);
    assert_eq!(result.report.sites_filled, 8);
    let components = &result.design.components;
    assert_eq!(components[0].name, "FILLER_0");
    assert_eq!(components[1].name, "ariadne_filler_0");
    assert_eq!(
        result.design.region_membership().unwrap().region_of,
        [Some(0), None]
    );
}

#[test]
fn group_membership_can_require_two_narrow_fillers_instead_of_one_wide_one() {
    let input = design(
        1,
        &[],
        "REGIONS 2 ;
  - west ( 0 0 ) ( 200 1000 ) ;
  - east ( 200 0 ) ( 400 1000 ) ;
END REGIONS
BLOCKAGES 1 ;
  - PLACEMENT RECT ( 400 0 ) ( 2000 1000 ) ;
END BLOCKAGES
GROUPS 2 ;
  - left FILLER_* + REGION west ;
  - right ariadne_filler_* + REGION east ;
END GROUPS
",
    );
    let result = filled(&input, &["Fill4", "Fill2"]);
    assert_eq!(result.report.sites_filled, 4);
    assert_eq!(result.design, filled(&input, &["Fill2"]).design);
}

#[test]
fn a_claimed_name_can_require_a_later_start() {
    let input = design(
        1,
        &[],
        "REGIONS 1 ;
  - pen ( 100 0 ) ( 300 1000 ) ;
END REGIONS
BLOCKAGES 1 ;
  - PLACEMENT RECT ( 300 0 ) ( 2000 1000 ) ;
END BLOCKAGES
GROUPS 1 ;
  - all * + REGION pen ;
END GROUPS
",
    );
    let result = filled(&input, &["Fill2"]);
    assert_eq!(result.report.gaps, [gap("r0", 0, 0, 1)]);
    assert_eq!(
        added(&input, &result),
        [entry("Fill2", 100, 0, Orientation::N)]
    );
}

#[test]
fn overlapping_regions_and_a_cap_can_require_a_different_order_of_widths() {
    // The cap rules out site 0. Starting at 1, a width-three cell would
    // cross the west boundary. Widths two then three fill the entire rest.
    let input = design(
        1,
        &[],
        "REGIONS 2 ;
  - west ( 0 0 ) ( 300 1000 ) ;
  - east ( 200 0 ) ( 600 1000 ) ;
END REGIONS
BLOCKAGES 2 ;
  - PLACEMENT + PARTIAL 0 RECT ( 0 0 ) ( 100 1000 ) ;
  - PLACEMENT RECT ( 600 0 ) ( 2000 1000 ) ;
END BLOCKAGES
GROUPS 2 ;
  - left FILLER_* + REGION west ;
  - right ariadne_filler_* + REGION east ;
END GROUPS
",
    );
    let result = filled(&input, &["Fill3", "Fill2"]);
    assert_eq!(result.report.capped_sites, 1);
    assert_eq!(
        added(&input, &result),
        [
            entry("Fill2", 100, 0, Orientation::N),
            entry("Fill3", 300, 0, Orientation::N),
        ]
    );
}

#[test]
fn report_counts_sites_across_rows_beyond_signed_64_bits() {
    let mut tech = lef::parse(&TECHNOLOGY.replace("0.1 BY", "0.001 BY")).unwrap();
    lef::load_cells(
        &cells_lef().replace("SIZE 0.1 BY", "SIZE 0.001 BY"),
        &mut tech,
    )
    .unwrap();
    let input = def::validate(
        "VERSION 5.8 ;
DESIGN large ;
UNITS DISTANCE MICRONS 1000 ;
DIEAREA ( 0 0 ) ( 5000000000000000000 2000 ) ;
ROW a core 0 0 N DO 5000000000000000000 BY 1 STEP 1 0 ;
ROW b core 0 1000 FS DO 5000000000000000000 BY 1 STEP 1 0 ;
COMPONENTS 0 ;
END COMPONENTS
BLOCKAGES 1 ;
  - PLACEMENT + PARTIAL 0 RECT ( 0 0 ) ( 5000000000000000000 2000 ) ;
END BLOCKAGES
END DESIGN
",
        &tech,
    )
    .unwrap();
    let report = fill(&input, &tech, &names(&["Fill1"])).unwrap().report;
    assert_eq!(report.fillers, 0);
    assert_eq!(report.gaps.len(), 2);
    let total = 10_000_000_000_000_000_000_i128;
    assert_eq!(report.empty_sites, total);
    assert_eq!(report.capped_sites, total);
    let json = report.to_json();
    for field in ["empty_sites", "capped_sites"] {
        assert!(json.contains(&format!("\"{field}\":{total}")));
    }
}

#[test]
fn a_partial_blockage_holds_sites_back() {
    // The gate leaves room for three more sites under the cap.
    let body = "BLOCKAGES 1 ;
  - PLACEMENT + PARTIAL 50 RECT ( 0 0 ) ( 1000 1000 ) ;
END BLOCKAGES
"
    .to_owned()
        + SUPPLIES;
    let input = design(1, &["a Gate + PLACED ( 100 0 ) N"], &body);
    let result = filled(&input, &["Fill1", "Fill4"]);
    // Site 0 takes one. The other two join the ten uncapped sites in
    // three width-four fillers, the fewest cells for that coverage.
    let xs: Vec<i64> = added(&input, &result).iter().map(|f| f.1 / 100).collect();
    assert_eq!(xs, [0, 8, 12, 16]);
    assert_eq!(result.report.sites_filled, 13);
    assert_eq!(result.report.capped_sites, 5);
    assert_eq!(result.report.gaps, [gap("r0", 300, 0, 5)]);

    // A cap that nothing can reach holds nothing back, and a cap of zero
    // over half a site's width takes that site.
    let body = "BLOCKAGES 2 ;
  - PLACEMENT + PARTIAL 100 RECT ( 0 0 ) ( 1000 1000 ) ;
  - PLACEMENT + PARTIAL 0 RECT ( 1550 0 ) ( 1650 500 ) ;
END BLOCKAGES
"
    .to_owned()
        + SUPPLIES;
    let input = design(1, &[], &body);
    let result = filled(&input, &["Fill1"]);
    assert_eq!(result.report.capped_sites, 2);
    assert_eq!(result.report.gaps, [gap("r0", 1500, 0, 2)]);
}

#[test]
fn a_partial_budget_is_spent_only_on_whole_fillers() {
    let body = "BLOCKAGES 3 ;
  - PLACEMENT + PARTIAL 50 RECT ( 0 0 ) ( 1200 1000 ) ;
  - PLACEMENT + PARTIAL 0 RECT ( 300 0 ) ( 400 1000 ) ;
  - PLACEMENT RECT ( 1200 0 ) ( 2000 1000 ) ;
END BLOCKAGES
";
    let input = design(1, &[], body);
    let result = filled(&input, &["Fill2"]);
    let xs: Vec<i64> = added(&input, &result).iter().map(|f| f.1 / 100).collect();
    assert_eq!(xs, [0, 4, 6]);
    assert_eq!(result.report.sites_filled, 6);
    assert_eq!(result.report.capped_sites, 6);

    // With room for five sites, only two width-two fillers fit. A one-site
    // remainder of the budget can cover one of the six empty sites.
    let input = design(
        1,
        &[],
        "BLOCKAGES 2 ;
  - PLACEMENT + PARTIAL 50 RECT ( 0 0 ) ( 1000 1000 ) ;
  - PLACEMENT RECT ( 1000 0 ) ( 2000 1000 ) ;
END BLOCKAGES
",
    );
    let result = filled(&input, &["Fill2"]);
    assert_eq!(result.report.sites_filled, 4);
    assert_eq!(result.report.empty_sites, 6);
    assert_eq!(result.report.capped_sites, 5);
}

#[test]
fn a_narrow_filler_does_not_hide_a_wider_covering_at_a_later_site() {
    let input = design(
        1,
        &[],
        "BLOCKAGES 2 ;
  - PLACEMENT + PARTIAL 75 RECT ( 0 0 ) ( 400 1000 ) ;
  - PLACEMENT RECT ( 500 0 ) ( 2000 1000 ) ;
END BLOCKAGES
",
    );
    for widths in [&["Fill4"][..], &["Fill4", "Fill3"][..]] {
        let result = filled(&input, widths);
        assert_eq!(result.report.sites_filled, 4);
        assert_eq!(
            added(&input, &result),
            [entry("Fill4", 100, 0, Orientation::N)]
        );
        assert_eq!(result.report.gaps, [gap("r0", 0, 0, 1)]);
    }
}

#[test]
fn a_cap_can_make_two_separated_fillers_cover_more_than_one_wide_filler() {
    let input = design(
        1,
        &[],
        "BLOCKAGES 2 ;
  - PLACEMENT + PARTIAL 50 RECT ( 100 0 ) ( 300 1000 ) ;
  - PLACEMENT RECT ( 500 0 ) ( 2000 1000 ) ;
END BLOCKAGES
",
    );
    for widths in [&["Fill2"][..], &["Fill2", "Fill3"][..]] {
        let result = filled(&input, widths);
        assert_eq!(result.report.sites_filled, 4);
        assert_eq!(
            added(&input, &result),
            [
                entry("Fill2", 0, 0, Orientation::N),
                entry("Fill2", 300, 0, Orientation::N)
            ],
        );
    }
}

#[test]
fn tiling_with_overlapping_caps_matches_exhaustive_small_placements() {
    // Occupancy masks independently enumerate every placement on nine sites.
    // For each contiguous occupied span the table gives the minimum number
    // of cells of widths 2, 3 and 4.
    let min_cells = [0, 99, 1, 1, 1, 2, 2, 2, 2, 3];
    for first_percent in [0, 25, 50, 75] {
        for second_percent in [25, 50, 75] {
            let caps = [(75_i64, 475_i64, first_percent), (250, 825, second_percent)];
            let input = design(
                1,
                &[],
                &format!(
                    "BLOCKAGES 3 ;
  - PLACEMENT + PARTIAL {first_percent} RECT ( 75 0 ) ( 475 1000 ) ;
  - PLACEMENT + PARTIAL {second_percent} RECT ( 250 0 ) ( 825 1000 ) ;
  - PLACEMENT RECT ( 900 0 ) ( 2000 1000 ) ;
END BLOCKAGES
",
                ),
            );
            let expected = (0_u32..1 << 9)
                .filter(|&mask| {
                    caps.iter().all(|&(left, right, percent)| {
                        let covered: i64 = (0..9)
                            .filter(|&site| mask & (1 << site) != 0)
                            .map(|site| (right.min((site + 1) * 100) - left.max(site * 100)).max(0))
                            .sum();
                        covered * 100 <= (right - left) * percent
                    })
                })
                .filter_map(|mask| {
                    let mut spans = 0;
                    let mut cells = 0;
                    for site in 0..=9 {
                        if mask & (1 << site) == 0 {
                            cells += min_cells[spans];
                            spans = 0;
                        } else {
                            spans += 1;
                        }
                    }
                    (cells < 99).then_some((i128::from(mask.count_ones()), -(cells as i64)))
                })
                .max()
                .unwrap();
            let result = filled(&input, &["Fill2", "Fill3", "Fill4"]);
            assert_eq!(
                (result.report.sites_filled, -(result.report.fillers as i64)),
                expected,
                "{caps:?}",
            );
        }
    }
}

/// The connections of each net, and how many supply pins are unconnected.
fn supplies(nets: &str) -> (Vec<(String, usize)>, u64) {
    let input = design(1, &["a Gate + PLACED ( 0 0 ) N"], nets);
    let result = filled(&input, &["Fill3"]);
    assert_eq!(result.report.fillers, 6);
    let connections = result
        .design
        .special_nets
        .iter()
        .chain(&result.design.nets)
        .map(|net| (net.name.clone(), net.connections.len()))
        .collect();
    (connections, result.report.unbound_pins())
}

fn counts(list: &[(&str, usize)]) -> Vec<(String, usize)> {
    list.iter().map(|&(n, c)| (n.to_owned(), c)).collect()
}

#[test]
fn supply_pins_go_to_the_net_of_their_use() {
    // A wildcard already covers them.
    assert_eq!(supplies(SUPPLIES), (counts(&[("VPWR", 1), ("VGND", 1)]), 0));
    // Nets that list pins outright gain the six fillers.
    let listed = "SPECIALNETS 2 ;
  - VPWR ( a VPWR ) + USE POWER ;
  - VGND ( a VGND ) + USE GROUND ;
END SPECIALNETS
";
    assert_eq!(supplies(listed), (counts(&[("VPWR", 7), ("VGND", 7)]), 0));
    // Of two power nets, the one that names the pin; a regular net serves.
    let two = "NETS 2 ;
  - AON + USE POWER ;
  - VPWR ( a VPWR ) + USE POWER ;
END NETS
";
    assert_eq!(supplies(two), (counts(&[("AON", 0), ("VPWR", 7)]), 6));
    // Two power nets and neither names the pin: ambiguous. No ground net.
    let ambiguous = "SPECIALNETS 2 ;
  - AON + USE POWER ;
  - SW + USE POWER ;
END SPECIALNETS
";
    assert_eq!(supplies(ambiguous), (counts(&[("AON", 0), ("SW", 0)]), 12));
    // No supply net at all: every pin is reported.
    let input = design(1, &[], "");
    let report = filled(&input, &["Fill4"]).report;
    let unbound: Vec<(&str, u64)> = report
        .unbound
        .iter()
        .map(|u| (u.pin.as_str(), u.count))
        .collect();
    assert_eq!(unbound, [("VPWR", 5), ("VGND", 5)]);
    assert!(report.to_json().contains("\"unbound_supply_pins\":10"));
}

#[test]
fn an_incompatible_wildcard_requires_an_explicit_override() {
    let body = "SPECIALNETS 3 ;
  - VSS ( * VGND ) + USE GROUND ;
  - VDD ( a VPWR ) + USE POWER ;
  - OTHER + USE POWER ;
END SPECIALNETS
";
    let mut input = design(1, &["a Gate + PLACED ( 0 0 ) N"], body);
    let dir = scratch("supply-conflict", &input);
    let model = cell("Mixed", "CORE SPACER", 3, "core", "").replace("USE GROUND", "USE POWER");
    let cells = cells_lef().replace("END LIBRARY", &format!("{model}END LIBRARY"));
    std::fs::write(dir.join("cells.lef"), &cells).unwrap();
    let mut technology = lef::parse(TECHNOLOGY).unwrap();
    lef::load_cells(&cells, &mut technology).unwrap();
    assert_eq!(
        fill(&input, &technology, &names(&["Mixed"])),
        Err(FillError::WildcardSupplyConflict {
            model: "Mixed".into(),
            pin: "VGND".into(),
            purpose: def::Use::Power,
            net: "VSS".into(),
        })
    );
    let run = command(&dir, &["Mixed"], "refused.def");
    assert_eq!(run.status.code(), Some(1), "{run:?}");
    let message = String::from_utf8(run.stderr).unwrap();
    assert!(message.contains("wildcard") && message.contains("Mixed") && message.contains("VGND"));
    assert!(run.stdout.is_empty());
    assert!(!dir.join("refused.def").exists());

    // Once VDD is the only power net, the outright endpoints override VSS.
    input.special_nets.pop();
    std::fs::write(dir.join("design.def"), def::write(&input).unwrap()).unwrap();
    let run = command(&dir, &["Mixed"], "filled.def");
    assert_eq!(run.status.code(), Some(0), "{run:?}");
    assert!(String::from_utf8(run.stdout)
        .unwrap()
        .contains("\"unbound_supply_pins\":0"));
    let output = def::parse(&std::fs::read_to_string(dir.join("filled.def")).unwrap()).unwrap();
    assert_eq!(output.special_nets[0], input.special_nets[0]);
    for filler in &output.components[1..] {
        assert!(output.special_nets[1]
            .connections
            .contains(&def::Connection::Component {
                component: filler.name.clone(),
                pin: "VGND".into(),
            }));
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_checker_uses_the_physical_net_type_for_split_supply_records() {
    let input = design(
        1,
        &["a Gate + PLACED ( 0 0 ) N"],
        "SPECIALNETS 2 ;
  - VDD ;
  - VSS ( a VGND ) + USE GROUND ;
END SPECIALNETS
NETS 1 ;
  - VDD ( a VPWR ) + USE POWER ;
END NETS
",
    );
    let result = filled(&input, &["Fill3"]);
    assert_eq!(result.report.unbound_pins(), 0);
    assert_eq!(result.design.special_nets[0].connections.len(), 6);
    assert_eq!(result.design.special_nets[0].purpose, None);
    assert_eq!(result.design.nets, input.nets);

    let dir = scratch("split-supply", &input);
    std::fs::write(dir.join("filled.def"), def::write(&result.design).unwrap()).unwrap();
    std::fs::write(dir.join("top.v"), "module top; endmodule\n").unwrap();
    std::fs::write(dir.join("cells.lib"), "library (test) {}\n").unwrap();
    for (submission, pin_count) in [("design.def", 2), ("filled.def", 14)] {
        let request = check::parse_request(
            &format!(
                r#"{{
            "schema": "ariadne-pnr/check-request/1", "top": "top",
            "inputs": {{ "netlist": "top.v", "def": "design.def",
                         "lef": ["technology.lef", "cells.lef"], "liberty": ["cells.lib"] }},
            "submission": {{ "def": "{submission}", "netlist": "top.v" }},
            "tools": {{ "openroad": {{ "binary": "ariadne-no-openroad" }},
                        "yosys": {{ "binary": "ariadne-no-yosys" }},
                        "klt": {{ "binary": "ariadne-no-klt" }} }}
        }}"#
            ),
            &dir,
        )
        .unwrap();
        let report = check::run(&request);
        let pins = &report
            .gates
            .iter()
            .find(|gate| gate.name == "power_connected")
            .unwrap()
            .checks[0];
        assert_eq!(pins.status(), Status::Pass, "{submission}: {pins:?}");
        assert_eq!(pins.counts, [("pins", pin_count), ("connected", pin_count)]);
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn unbound_pin_details_are_bounded_without_truncating_the_total() {
    let mut extra = String::new();
    for index in 0..300 {
        extra.push_str(&format!("PIN P{index}\n  DIRECTION INOUT ;\n  USE POWER ;\n  PORT\n    LAYER M1 ;\n    RECT 0 0 0.05 0.05 ;\n  END\nEND P{index}\n"));
    }
    let mut technology = library();
    let model = cell("ManyPins", "CORE SPACER", 1, "core", &extra);
    lef::load_cells(&format!("{model}END LIBRARY\n"), &mut technology).unwrap();
    let input = design(
        1,
        &[],
        "BLOCKAGES 1 ;
  - PLACEMENT RECT ( 200 0 ) ( 2000 1000 ) ;
END BLOCKAGES
",
    );
    let result = fill(&input, &technology, &names(&["ManyPins"])).unwrap();
    assert_eq!(result.report.fillers, 2);
    assert_eq!(result.report.unbound_pins(), 604);
    assert_eq!(result.report.unbound.len(), 256);
    let json = result.report.to_json();
    assert!(json.contains("\"unbound_supply_pins\":604"));
    assert_eq!(json.matches("\"pin\":").count(), 256);
    assert_eq!(result.report.unbound.last().unwrap().pin, "P253");
}

#[test]
fn macros_that_cannot_fill_are_named_errors() {
    let input = design(1, &[], SUPPLIES);
    let library = library();
    let error = |list: &[&str]| fill(&input, &library, &names(list)).unwrap_err();
    assert_eq!(error(&[]), FillError::NoFillers);
    assert_eq!(
        error(&["Fill1", "Nope"]),
        FillError::UnknownMacro {
            model: "Nope".into()
        }
    );
    assert_eq!(
        error(&["Signal"]),
        FillError::SignalPin {
            model: "Signal".into(),
            pin: "A".into()
        }
    );
    for (model, misfit) in [
        ("Elsewhere", Misfit::NoRowOfSite),
        ("Tall", Misfit::Height),
        ("Uneven", Misfit::Width),
    ] {
        assert_eq!(
            error(&[model]),
            FillError::DoesNotFit {
                model: model.into(),
                misfit
            }
        );
    }
}

#[test]
fn an_illegal_placement_is_refused() {
    let input = design(1, &["a Gate + UNPLACED"], SUPPLIES);
    assert_eq!(
        fill(&input, &library(), &names(&["Fill1"])),
        Err(FillError::IllegalPlacement {
            violations: 1,
            kind: ViolationKind::Unplaced,
            component: "a".into()
        })
    );
}

/// A new directory for one test, with the two LEFs and `input` as a DEF.
fn scratch(test: &str, input: &Design) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("fill-{test}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("technology.lef"), TECHNOLOGY).unwrap();
    std::fs::write(dir.join("cells.lef"), cells_lef()).unwrap();
    std::fs::write(dir.join("design.def"), def::write(input).unwrap()).unwrap();
    dir
}

fn command(dir: &Path, fillers: &[&str], out: &str) -> std::process::Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ariadne-fill"));
    command.current_dir(dir).args([
        "--lef",
        "technology.lef",
        "--lef",
        "cells.lef",
        "--def",
        "design.def",
        "--def-out",
        out,
    ]);
    for filler in fillers {
        command.args(["--filler", filler]);
    }
    command.output().unwrap()
}

#[test]
fn the_command_writes_the_library_result_and_nothing_on_a_refusal() {
    let input = design(2, &["a Gate + PLACED ( 0 0 ) N"], SUPPLIES);
    let dir = scratch("command", &input);
    let library = library();
    let expected = fill(&input, &library, &names(&["Fill4", "Fill1"])).unwrap();
    for out in ["one.def", "two.def"] {
        let run = command(&dir, &["Fill4", "Fill1"], out);
        assert_eq!(run.status.code(), Some(0), "{run:?}");
        assert_eq!(
            std::fs::read_to_string(dir.join(out)).unwrap(),
            format!("{}\n", def::write(&expected.design).unwrap())
        );
        assert_eq!(
            String::from_utf8(run.stdout).unwrap(),
            format!("{}\n", expected.report.to_json())
        );
    }
    let run = command(&dir, &["Signal"], "refused.def");
    assert_eq!(run.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&run.stderr).contains("signal pin A"));
    assert!(!dir.join("refused.def").exists());
    let run = command(&dir, &[], "usage.def");
    assert_eq!(run.status.code(), Some(2));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn openroad_accepts_a_filled_design() {
    let Ok(version) = Command::new("openroad").arg("-version").output() else {
        eprintln!("SKIPPED: this test needs openroad on PATH and it is not installed");
        return;
    };
    println!("openroad {}", String::from_utf8_lossy(&version.stdout));
    let body = "REGIONS 1 ;
  - pen ( 500 0 ) ( 1500 1000 ) + TYPE FENCE ;
END REGIONS
"
    .to_owned()
        + SUPPLIES;
    let input = design(
        2,
        &[
            "a Gate + PLACED ( 0 0 ) N",
            "b Gate + PLACED ( 300 1000 ) FS",
        ],
        &body,
    );
    let result = filled(&input, &["Fill4", "Fill3", "Fill1"]);
    assert_eq!(result.report.gap_count, 0);
    let dir = scratch("openroad", &result.design);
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
