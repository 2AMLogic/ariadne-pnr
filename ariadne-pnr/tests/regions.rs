//! `REGIONS` and `GROUPS` in placement, legalization and verification:
//! fences that confine their members and keep other cells out, inclusive
//! regions, the `GUIDE` attraction, and the typed diagnostics. Clauses cited
//! are of the *LEF/DEF 5.8 Language Reference*, “DEF Syntax”.

#[path = "global_place/generate.rs"]
#[allow(dead_code)]
mod generate;

use ariadne_pnr::def::{
    self, Component, Design, DieArea, Group, Orientation, Placement, Position, Region, RegionError,
    RegionKind, RegionType, Row, RowRepeat,
};
use ariadne_pnr::geometry::DbuScale;
use ariadne_pnr::lef::{self, Technology};
use ariadne_pnr::legalize::{
    legalize, region_compliance, verify, LegalizeError, RegionCompliance, ViolationKind,
};
use ariadne_pnr::place::global::{global_place, place, GlobalPlaceError, GlobalPlaceOptions};
use generate::{benchmark, library, Kind, Size};
use std::collections::HashMap;
use std::process::Command;

const SITE: i64 = 200;
const ROW: i64 = 2000;

const LIBRARY: &str = "\
    UNITS DATABASE MICRONS 1000 ; END UNITS
    SITE unit CLASS CORE ; SYMMETRY Y ; SIZE 0.2 BY 2 ; END unit
    MACRO W1 CLASS CORE ; SIZE 0.2 BY 2 ; SYMMETRY X Y ; SITE unit ; END W1
    MACRO W2 CLASS CORE ; SIZE 0.4 BY 2 ; SYMMETRY X Y ; SITE unit ; END W2
    END LIBRARY";

fn rect(x0: i64, y0: i64, x1: i64, y1: i64) -> [(i64, i64); 2] {
    [(x0, y0), (x1, y1)]
}

fn region(name: &str, rects: &[[(i64, i64); 2]], kind: Option<RegionKind>) -> Region {
    Region {
        name: name.into(),
        rects: rects.to_vec(),
        kind,
    }
}

/// Two rows of site `unit`, 200 by 2000 DBU, under a die of `sites` sites.
fn design(sites: i64, regions: Vec<Region>, components: Vec<Component>) -> Design {
    Design {
        divider_char: '/',
        busbit_chars: ('[', ']'),
        name: "top".into(),
        scale: Some(DbuScale::new(1000).unwrap()),
        die_area: Some(DieArea {
            points: vec![(0, 0), (sites * SITE, 2 * ROW)],
        }),
        rows: (0..2)
            .map(|i| Row {
                name: format!("row{i}"),
                site: "unit".into(),
                origin: (0, i * ROW),
                orientation: Orientation::N,
                repeat: Some(RowRepeat {
                    count: (sites, 1),
                    step: Some((SITE, 0)),
                }),
            })
            .collect(),
        tracks: vec![],
        gcell_grids: vec![],
        regions,
        components,
        pins: vec![],
        blockages: vec![],
        groups: vec![],
        vias: vec![],
        non_default_rules: vec![],
        nets: vec![],
        special_nets: vec![],
        net_order: vec![],
    }
}

fn placed(name: &str, model: &str, x: i64, y: i64) -> Component {
    Component {
        name: name.into(),
        model: model.into(),
        placement: Placement::Placed(Position {
            location: (x, y),
            orientation: Orientation::N,
        }),
        options: Default::default(),
    }
}

fn movable(name: &str, model: &str) -> Component {
    Component {
        name: name.into(),
        model: model.into(),
        placement: Placement::Unplaced,
        options: Default::default(),
    }
}

fn assign(entries: &[(&str, &str)], design: &mut Design) {
    for (name, region) in entries {
        design
            .components
            .iter_mut()
            .find(|c| c.name == *name)
            .unwrap()
            .options
            .region = Some(region.to_string());
    }
}

/// The `SIZE` of a macro in DEF DBU.
fn size(technology: &Technology, model: &str) -> (i64, i64) {
    let size = technology
        .macros
        .iter()
        .find(|m| m.name == model)
        .unwrap()
        .size
        .unwrap();
    (size.0, size.1)
}

/// The half-open footprint `[x0, y0, x1, y1]` of a placed cell, judged
/// without the library: these cells are one row high and never turned.
fn footprint(technology: &Technology, component: &Component) -> [i64; 4] {
    let Placement::Placed(Position {
        location: (x, y), ..
    }) = component.placement
    else {
        panic!("{} is not placed", component.name)
    };
    let (width, height) = size(technology, &component.model);
    [x, y, x + width, y + height]
}

fn share_area(a: &[i64; 4], b: &[i64; 4]) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

fn normalised([(ax, ay), (bx, by)]: [(i64, i64); 2]) -> [i64; 4] {
    [ax.min(bx), ay.min(by), ax.max(bx), ay.max(by)]
}

/// Whether the footprint of `component` lies inside the union of `rects`,
/// judged without the library: every site-sized tile of it lies in a
/// rectangle.
fn inside_union(technology: &Technology, component: &Component, rects: &[[(i64, i64); 2]]) -> bool {
    let f = footprint(technology, component);
    let tiles = |from: i64, to: i64| {
        (from..to)
            .step_by(SITE as usize)
            .map(move |at| (at, (at + SITE).min(to)))
    };
    tiles(f[0], f[2]).all(|(x0, x1)| {
        tiles(f[1], f[3]).all(|(y0, y1)| {
            rects.iter().any(|&corners| {
                let [low_x, low_y, high_x, high_y] = normalised(corners);
                low_x <= x0 && x1 <= high_x && low_y <= y0 && y1 <= high_y
            })
        })
    })
}

/// The distance from the centre of `component` to the nearest of `rects`,
/// zero when the centre is inside one.
fn centre_distance(
    technology: &Technology,
    component: &Component,
    rects: &[[(i64, i64); 2]],
) -> f64 {
    let f = footprint(technology, component);
    let (cx, cy) = ((f[0] + f[2]) as f64 / 2.0, (f[1] + f[3]) as f64 / 2.0);
    rects
        .iter()
        .map(|&corners| {
            let [low_x, low_y, high_x, high_y] = normalised(corners);
            let dx = (low_x as f64 - cx).max(cx - high_x as f64).max(0.0);
            let dy = (low_y as f64 - cy).max(cy - high_y as f64).max(0.0);
            dx.hypot(dy)
        })
        .fold(f64::INFINITY, f64::min)
}

/// A target at the origin for every movable cell of the benchmark.
fn all_targets(design: &Design) -> HashMap<String, (f64, f64)> {
    design
        .components
        .iter()
        .filter(|c| matches!(c.placement, Placement::Placed(_) | Placement::Unplaced))
        .map(|c| (c.name.clone(), (0.0, 0.0)))
        .collect()
}

fn options() -> GlobalPlaceOptions {
    GlobalPlaceOptions {
        seed: 7,
        ..GlobalPlaceOptions::default()
    }
}

/// The `Hundreds` mesh, with an L-shaped `FENCE` over the free centre of
/// the die, between the four macros: two rows of 44 sites and two more rows
/// of the western 22. The cells `c0` to `c29` are its members: `c0` to `c9`
/// through the `+ REGION` of the component, `c10` to `c29` through the
/// `c1%` and `c2%` patterns of a `GROUPS` entry, `%` standing for any one character.
fn fenced() -> (Design, Technology) {
    let mut design = benchmark(Kind::Grid, Size::Hundreds, 7);
    let side = design.die_area.as_ref().unwrap().points[1].0;
    let (x0, x1) = (63 * SITE, 107 * SITE);
    let mid = (side / 2) / ROW * ROW;
    design.regions = vec![Region {
        name: "core".into(),
        rects: vec![
            rect(x0, mid - ROW, x1, mid + ROW),
            rect(x0, mid + ROW, x0 + 22 * SITE, mid + 3 * ROW),
        ],
        kind: Some(RegionKind::Fence),
    }];
    design.groups = vec![Group {
        name: "half".into(),
        members: vec!["c1%".into(), "c2%".into()],
        region: Some("core".into()),
    }];
    for component in &mut design.components {
        if (0..10).any(|d| component.name == format!("c{d}")) {
            component.options.region = Some("core".into());
        }
    }
    let (technology, membership) = (library(), design.region_membership().unwrap());
    let mut members: Vec<usize> = membership.members[0]
        .iter()
        .map(|&c| design.components[c].name[1..].parse::<usize>().unwrap())
        .collect();
    members.sort_unstable();
    assert_eq!(members, (0..30).collect::<Vec<_>>());
    let area: i64 = members
        .iter()
        .map(|&cell| {
            let component = design
                .components
                .iter()
                .find(|c| c.name == format!("c{cell}"))
                .unwrap();
            let (width, height) = size(&technology, &component.model);
            width * height
        })
        .sum();
    assert!(
        area < 100 * SITE * ROW,
        "{area} of {} available",
        132 * SITE * ROW
    );
    (design, technology)
}

/// A fence's members all lie inside it and nothing else does, after `place`.
#[test]
fn fence_members_stay_inside_and_others_stay_out() {
    let (design, technology) = fenced();
    let membership = design.region_membership().unwrap();

    let placed = place(&design, &technology, &options()).unwrap();
    let legal = &placed.legalized.design;
    assert!(verify(legal, &technology).unwrap().is_legal());
    let rects = &design.regions[0].rects;
    for (component, before) in legal.components.iter().zip(&design.components) {
        assert_eq!(component.name, before.name);
        if matches!(component.placement, Placement::Placed(_)) {
            let f = footprint(&technology, component);
            let enters = rects
                .iter()
                .any(|&corners| share_area(&f, &normalised(corners)));
            if membership.region_of[design
                .components
                .iter()
                .position(|c| c.name == component.name)
                .unwrap()]
            .is_some()
            {
                assert!(
                    inside_union(&technology, component, rects),
                    "{} at {f:?} left the fence",
                    component.name
                );
            } else {
                assert!(!enters, "{} at {f:?} entered the fence", component.name);
            }
        }
    }
    let report = region_compliance(legal, &technology).unwrap();
    assert_eq!(report.total, 1);
    let item = &report.items[0];
    assert_eq!(
        (
            item.name.as_str(),
            item.region_type,
            item.members,
            item.inside,
            item.outside,
            item.max_outside_distance
        ),
        ("core", RegionType::Fence, 30, 30, 0, 0)
    );
    assert_eq!(item.available_site_area, i128::from(132 * SITE * ROW));
    assert!(item.member_area < item.available_site_area);
    // The telemetry carries the report, bounded, and is null without legalization.
    let telemetry = &placed.global.telemetry;
    assert_eq!(telemetry.regions.as_ref().unwrap(), &report);
    assert!(telemetry.to_json().contains(&format!(
        r#""regions":{{"total":1,"returned":1,"omitted":0,"items":[{{"region_name":"core","region_type":"fence","member_count":30,"member_area_dbu2":{},"available_site_area_dbu2":{},"inside_count":30,"outside_count":0,"max_outside_distance_dbu":0}}]}},"records":{{"#,
        item.member_area, item.available_site_area
    )));
    assert!(global_place(&design, &technology, &options())
        .unwrap()
        .telemetry
        .regions
        .is_none());
    // Equal inputs give the same bytes.
    let again = place(&design, &technology, &options()).unwrap();
    assert_eq!(
        def::write(&again.legalized.design).unwrap(),
        def::write(legal).unwrap()
    );
    assert_eq!(again.global.telemetry.to_json(), telemetry.to_json());
}

/// A fence nobody belongs to keeps every movable cell out.
#[test]
fn an_empty_fence_excludes_every_cell() {
    let (mut design, technology) = fenced();
    design.groups.clear();
    for component in &mut design.components {
        component.options.region = None;
    }
    let placed = place(&design, &technology, &options()).unwrap();
    let legal = &placed.legalized.design;
    assert!(verify(legal, &technology).unwrap().is_legal());
    let rects = &design.regions[0].rects;
    for component in &legal.components {
        if matches!(component.placement, Placement::Placed(_)) {
            let f = footprint(&technology, component);
            assert!(
                !rects
                    .iter()
                    .any(|&corners| share_area(&f, &normalised(corners))),
                "{} at {f:?} entered the empty fence",
                component.name
            );
        }
    }
    let report = region_compliance(legal, &technology).unwrap();
    assert_eq!((report.items[0].members, report.items[0].outside), (0, 0));
    assert_eq!(
        report.items[0].available_site_area,
        i128::from(132 * SITE * ROW)
    );
}

/// A `GROUPS` pattern binds its members to the group's region, and the
/// regions a component is assigned to must agree.
#[test]
fn group_patterns_bind_members_and_conflicts_are_typed() {
    let (mut design, technology) = fenced();
    let membership = design.region_membership().unwrap();
    let mut bound: Vec<usize> = membership.members[0]
        .iter()
        .filter(|&&c| design.components[c].options.region.is_none())
        .map(|&c| design.components[c].name[1..].parse::<usize>().unwrap())
        .collect();
    bound.sort_unstable();
    assert_eq!(bound, (10..30).collect::<Vec<_>>());

    // A cell of that group is also named by a group bound to another fence.
    let side = design.die_area.as_ref().unwrap().points[1].0;
    let mid = (side / 2) / ROW * ROW;
    design.regions.push(Region {
        name: "east".into(),
        rects: vec![rect(63 * SITE, mid + ROW, 107 * SITE, mid + 3 * ROW)],
        kind: Some(RegionKind::Fence),
    });
    design.groups.push(Group {
        name: "clash".into(),
        members: vec!["c10".into(), "nosuch*".into()],
        region: Some("east".into()),
    });
    let error = place(&design, &technology, &options()).unwrap_err();
    assert_eq!(
        error,
        GlobalPlaceError::Legalize(LegalizeError::Region(RegionError::ConflictingMembership {
            component: "c10".into(),
            first: "core".into(),
            second: "east".into(),
        }))
    );
    assert_eq!(
        error.to_string(),
        "component c10 is assigned to regions core and east"
    );
    assert!(matches!(
        legalize(&design, &technology, &HashMap::new()),
        Err(LegalizeError::Region(
            RegionError::ConflictingMembership { .. }
        ))
    ));
    assert!(matches!(
        verify(&design, &technology),
        Err(LegalizeError::Region(
            RegionError::ConflictingMembership { .. }
        ))
    ));
    // An unknown region is named with its owner.
    design.groups[1].region = Some("nowhere".into());
    assert_eq!(
        legalize(&design, &technology, &HashMap::new()).unwrap_err(),
        LegalizeError::Region(RegionError::UnknownRegion {
            owner: "group clash".into(),
            region: "nowhere".into()
        })
    );
    // The same region twice is no conflict.
    design.groups[1].region = Some("core".into());
    assert_eq!(design.region_membership().unwrap().members[0].len(), 30);
}

/// A fence with less free site area than its members need is refused by
/// name, with the shortfall, before any placement.
#[test]
fn an_over_capacity_fence_is_a_typed_error() {
    let (mut design, technology) = fenced();
    // One row of ten sites for the ninety or so the members need.
    let side = design.die_area.as_ref().unwrap().points[1].0;
    let (x, y) = (85 * SITE, (side / 2) / ROW * ROW);
    design.regions[0].rects = vec![rect(x, y, x + 10 * SITE, y + ROW)];
    let required: i64 = (0..30)
        .map(|cell| {
            let component = design
                .components
                .iter()
                .find(|c| c.name == format!("c{cell}"))
                .unwrap();
            size(&technology, &component.model).0 / SITE
        })
        .sum();
    let expected = LegalizeError::InsufficientRegionCapacity {
        region: "core".into(),
        site: "unit".into(),
        required,
        available: 10,
    };
    assert!(required > 10);
    assert_eq!(
        place(&design, &technology, &options()).unwrap_err(),
        GlobalPlaceError::Legalize(expected.clone())
    );
    assert_eq!(
        global_place(&design, &technology, &options()).unwrap_err(),
        GlobalPlaceError::Legalize(expected.clone())
    );
    assert_eq!(
        expected.to_string(),
        format!(
            "the members of region core need {required} sites of unit and 10 are free inside it"
        )
    );
    let targets = all_targets(&design);
    assert_eq!(
        legalize(&design, &technology, &targets).unwrap_err(),
        expected
    );
}

/// A member that no interval of its fence has room for is named with its
/// fence, rather than placed outside it.
#[test]
fn a_member_too_wide_for_its_fence_is_named_with_it() {
    let (mut design, technology) = fenced();
    // A fence of two one-site columns, with room for two sites in all: a
    // two-site cell fits in neither.
    let side = design.die_area.as_ref().unwrap().points[1].0;
    let (x, y) = (85 * SITE, (side / 2) / ROW * ROW);
    design.regions[0].rects = vec![
        rect(x, y, x + SITE, y + ROW),
        rect(x + 2 * SITE, y, x + 3 * SITE, y + ROW),
    ];
    design.groups.clear();
    for component in &mut design.components {
        component.options.region = None;
    }
    let cell = design
        .components
        .iter_mut()
        .find(|c| c.model == "G2")
        .unwrap();
    cell.options.region = Some("core".into());
    let name = cell.name.clone();
    let error = legalize(&design, &technology, &all_targets(&design)).unwrap_err();
    assert_eq!(
        error,
        LegalizeError::RegionTooNarrow {
            component: name,
            region: "core".into(),
            site: "unit".into(),
            required: 2,
            available: 1
        }
    );
}

/// An inclusive region, one without `+ TYPE`, keeps its members in and lets
/// other cells enter.
#[test]
fn an_untyped_region_confines_only_its_members() {
    let (mut design, technology) = fenced();
    design.regions[0].kind = None;
    assert_eq!(design.regions[0].region_type(), RegionType::Inclusive);
    let placed = place(&design, &technology, &options()).unwrap();
    let legal = &placed.legalized.design;
    assert!(verify(legal, &technology).unwrap().is_legal());
    let rects = &design.regions[0].rects;
    let membership = design.region_membership().unwrap();
    for (component, before) in legal.components.iter().zip(&design.components) {
        if membership.region_of[design
            .components
            .iter()
            .position(|c| c.name == before.name)
            .unwrap()]
        .is_some()
        {
            assert!(
                inside_union(&technology, component, rects),
                "{} left",
                component.name
            );
        }
    }
    assert_eq!(
        placed.global.telemetry.regions.as_ref().unwrap().items[0].region_type,
        RegionType::Inclusive
    );
}

/// OpenROAD, read as a black box, classifies a region without `+ TYPE` as
/// inclusive, a `FENCE` as exclusive and a `GUIDE` as suggested.
#[test]
fn openroad_reads_the_three_region_types() {
    let version = Command::new("openroad").arg("-version").output();
    let Ok(version) = version else {
        eprintln!("SKIPPED: this test needs openroad on PATH and it is not installed");
        return;
    };
    println!("openroad {}", String::from_utf8_lossy(&version.stdout));
    let (mut design, _) = fenced();
    design.groups.clear();
    for component in &mut design.components {
        component.options.region = None;
    }
    design.regions[0].kind = None;
    let side = design.die_area.as_ref().unwrap().points[1].0;
    let mid = (side / 2) / ROW * ROW;
    design.regions.extend([
        Region {
            name: "pen".into(),
            rects: vec![rect(63 * SITE, mid - ROW, 107 * SITE, mid + ROW)],
            kind: Some(RegionKind::Fence),
        },
        Region {
            name: "nest".into(),
            rects: vec![rect(63 * SITE, mid + ROW, 107 * SITE, mid + 3 * ROW)],
            kind: Some(RegionKind::Guide),
        },
    ]);
    design.components.truncate(3);
    design.nets.clear();
    design.pins.clear();
    for (component, region) in design.components.iter_mut().zip(["core", "pen", "nest"]) {
        component.options.region = Some(region.into());
    }
    let dir = std::env::temp_dir().join(format!("ariadne-regions-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("design.def"), def::write(&design).unwrap()).unwrap();
    std::fs::write(dir.join("technology.lef"), lef::write(&library()).unwrap()).unwrap();
    let script = "read_lef technology.lef\nread_def design.def\nforeach r [[ord::get_db_block] getRegions] { puts \"TYPE [$r getName] [$r getRegionType]\" }\n";
    std::fs::write(dir.join("q.tcl"), script).unwrap();
    let output = Command::new("openroad")
        .args(["-no_splash", "-exit", "q.tcl"])
        .current_dir(&dir)
        .output()
        .expect("openroad runs");
    let log = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(log.contains("TYPE core INCLUSIVE"), "{log}");
    assert!(log.contains("TYPE pen EXCLUSIVE"), "{log}");
    assert!(log.contains("TYPE nest SUGGESTED"), "{log}");
}

/// `verify` reports a member outside its region and a non-member inside a
/// fence on a hand-built placement, edge sharing being legal.
#[test]
fn verify_reports_both_fence_violations() {
    let library = lef::parse(LIBRARY).unwrap();
    // An L: ten sites of the lower row, five of the upper.
    let fence = [
        rect(10 * SITE, 0, 20 * SITE, ROW),
        rect(10 * SITE, ROW, 15 * SITE, 2 * ROW),
    ];
    let mut design = design(
        40,
        vec![
            region("pen", &fence, Some(RegionKind::Fence)),
            region("soft", &[rect(30 * SITE, 0, 40 * SITE, ROW)], None),
        ],
        vec![
            placed("in", "W2", 12 * SITE, 0),
            placed("touching", "W2", 6 * SITE, 0),
            placed("intruder", "W2", 11 * SITE, ROW),
            placed("outside", "W1", 16 * SITE, ROW),
            placed("straddling", "W2", 19 * SITE, 0),
            placed("edge", "W1", 21 * SITE, 0),
            placed("corner", "W2", 9 * SITE, 0),
            placed("free", "W2", 0, 0),
            placed("softin", "W1", 35 * SITE, 0),
            placed("softout", "W1", 25 * SITE, 0),
        ],
    );
    assign(
        &[
            ("in", "pen"),
            ("outside", "pen"),
            ("straddling", "pen"),
            ("corner", "pen"),
            ("softin", "soft"),
            ("softout", "soft"),
        ],
        &mut design,
    );
    let found = verify(&design, &library).unwrap();
    assert!(!found.is_legal());
    assert_eq!(
        found
            .violations
            .iter()
            .map(|v| (v.kind, v.component.as_str(), v.other.as_deref()))
            .collect::<Vec<_>>(),
        [
            (ViolationKind::InsideFence, "intruder", Some("pen")),
            (ViolationKind::OutsideRegion, "outside", Some("pen")),
            (ViolationKind::OutsideRegion, "straddling", Some("pen")),
            (ViolationKind::OutsideRegion, "corner", Some("pen")),
            (ViolationKind::OutsideRegion, "softout", Some("soft")),
        ]
    );
    assert_eq!(found.violation_count, 5);
    let report = region_compliance(&design, &library).unwrap();
    assert_eq!(report.total, 2);
    assert_eq!(
        report.items[0],
        RegionCompliance {
            name: "pen".into(),
            region_type: RegionType::Fence,
            members: 4,
            member_area: i128::from(7 * SITE * ROW),
            available_site_area: i128::from(15 * SITE * ROW),
            inside: 1,
            outside: 3,
            // `outside` touches the lower rectangle's top edge: distance zero.
            max_outside_distance: 0,
        }
    );
    assert_eq!((report.items[1].inside, report.items[1].outside), (1, 1));
    // Moving the intruder out and the members in clears every violation.
    let mut at = |name: &str, x: i64, y: i64| {
        design
            .components
            .iter_mut()
            .find(|c| c.name == name)
            .unwrap()
            .placement = Placement::Placed(Position {
            location: (x, y),
            orientation: Orientation::N,
        });
    };
    at("intruder", 0, ROW);
    at("outside", 13 * SITE, ROW);
    at("straddling", 17 * SITE, 0);
    at("corner", 14 * SITE, 0);
    at("softout", 37 * SITE, 0);
    assert!(verify(&design, &library).unwrap().is_legal());
}

/// A `GUIDE` draws its members toward it: the median distance of the
/// members' centres to the guide is lower than without the guide, on the
/// same design, seed and options.
#[test]
fn a_guide_attracts_its_members() {
    let mut design = benchmark(Kind::Cones, Size::Hundreds, 7);
    let side = design.die_area.as_ref().unwrap().points[1].0;
    let guide = [rect(
        63 * SITE,
        3 * side / 4 - 2 * ROW,
        85 * SITE,
        3 * side / 4,
    )];
    design.regions = vec![region("nest", &guide, Some(RegionKind::Guide))];
    design.groups = vec![Group {
        name: "birds".into(),
        members: (0..40).map(|cell| format!("c{cell}")).collect(),
        region: Some("nest".into()),
    }];
    let technology = library();
    let with = place(&design, &technology, &options())
        .unwrap()
        .legalized
        .design;
    let mut without = design.clone();
    without.regions.clear();
    without.groups.clear();
    let plain = place(&without, &technology, &options())
        .unwrap()
        .legalized
        .design;
    let median = |legal: &Design| {
        let mut distances: Vec<f64> = (0..40)
            .map(|cell| {
                centre_distance(
                    &technology,
                    legal
                        .components
                        .iter()
                        .find(|c| c.name == format!("c{cell}"))
                        .unwrap(),
                    &guide,
                )
            })
            .collect();
        distances.sort_by(f64::total_cmp);
        (distances[19] + distances[20]) / 2.0
    };
    let (drawn, undrawn) = (median(&with), median(&plain));
    println!("guide: median member distance {drawn} DBU with the guide, {undrawn} DBU without");
    assert!(drawn < undrawn / 2.0, "{drawn} against {undrawn}");
    assert!(verify(&with, &technology).unwrap().is_legal());
    let report = region_compliance(&with, &technology).unwrap();
    assert_eq!(
        (report.items[0].members, report.items[0].region_type),
        (40, RegionType::Guide)
    );
    // A zero weight is the plain placement, component for component.
    let off = GlobalPlaceOptions {
        guide_weight: 0.0,
        ..options()
    };
    let off = place(&design, &technology, &off).unwrap().legalized.design;
    assert_eq!(off.components, plain.components);
}

/// Sites that a fence only partly covers, or rows it cuts across, belong to
/// nobody: the legalizer puts no cell there, member or not.
#[test]
fn partial_sites_and_cut_rows_take_no_cell() {
    let library = lef::parse(LIBRARY).unwrap();
    // From site 10 and a half to site 20 of the lower row, and half a row
    // into the upper one.
    let fence = [rect(10 * SITE + 100, 0, 20 * SITE, ROW + 1000)];
    let mut design = design(
        40,
        vec![region("pen", &fence, Some(RegionKind::Fence))],
        vec![
            movable("a", "W1"),
            movable("b", "W1"),
            movable("c", "W2"),
            movable("d", "W1"),
            movable("e", "W2"),
        ],
    );
    assign(&[("a", "pen"), ("b", "pen"), ("c", "pen")], &mut design);
    let targets: HashMap<String, (f64, f64)> = [
        ("a", (15 * SITE, ROW)),
        ("b", (18 * SITE, ROW)),
        ("c", (14 * SITE, ROW)),
        ("d", (14 * SITE, ROW)),
        ("e", (19 * SITE, 0)),
    ]
    .into_iter()
    .map(|(name, (x, y))| (name.to_string(), (x as f64, y as f64)))
    .collect();
    let legal = legalize(&design, &library, &targets).unwrap().design;
    assert!(verify(&legal, &library).unwrap().is_legal());
    for name in ["a", "b", "c", "d", "e"] {
        let component = legal.components.iter().find(|c| c.name == name).unwrap();
        let f = footprint(&library, component);
        let enters = share_area(&f, &normalised(fence[0]));
        if ["a", "b", "c"].contains(&name) {
            assert!(inside_union(&library, component, &fence), "{name} at {f:?}");
            assert_eq!(f[1], 0, "{name} left the row the fence spans");
        } else {
            assert!(!enters, "{name} at {f:?} entered the fence");
        }
    }
    // The members take sites 11 to 19 of the lower row: nine sites free.
    let report = region_compliance(&legal, &library).unwrap();
    assert_eq!(
        report.items[0].available_site_area,
        i128::from(9 * SITE * ROW)
    );
    assert_eq!((report.items[0].inside, report.items[0].outside), (3, 0));
}

fn unit_library() -> Technology {
    lef::parse(LIBRARY).unwrap()
}

fn location(design: &Design, name: &str) -> (i64, i64) {
    let component = design.components.iter().find(|c| c.name == name).unwrap();
    match component.placement {
        Placement::Placed(position) => position.location,
        _ => panic!("{name} is not placed"),
    }
}

#[test]
fn a_member_keeps_out_of_a_fence_that_is_not_its_own() {
    let technology = unit_library();
    let mut design = design(
        4,
        vec![
            region("a", &[rect(0, 0, 800, ROW)], Some(RegionKind::Fence)),
            region("b", &[rect(200, 0, 600, ROW)], Some(RegionKind::Fence)),
        ],
        vec![movable("m", "W1")],
    );
    assign(&[("m", "a")], &mut design);
    let placed = place(&design, &technology, &options()).unwrap();
    let (x, y) = location(&placed.legalized.design, "m");
    assert!(y == 0 && (x == 0 || x == 600), "({x}, {y})");
    assert!(verify(&placed.legalized.design, &technology)
        .unwrap()
        .is_legal());

    design.components[0] = placed_member("m", 400);
    let report = verify(&design, &technology).unwrap();
    assert_eq!(report.violations.len(), 1);
    assert_eq!(report.violations[0].kind, ViolationKind::InsideFence);
    assert_eq!(report.violations[0].other.as_deref(), Some("b"));
}

fn placed_member(name: &str, x: i64) -> Component {
    let mut component = placed(name, "W1", x, 0);
    component.options.region = Some("a".into());
    component
}

#[test]
fn an_infeasible_fence_is_a_typed_error_before_placement() {
    let technology = unit_library();
    let fenced_w2 = |fence| {
        let mut design = design(
            4,
            vec![region("a", &[fence], Some(RegionKind::Fence))],
            vec![movable("m", "W2")],
        );
        assign(&[("m", "a")], &mut design);
        place(&design, &technology, &options()).unwrap_err()
    };
    // One site wide over two rows: two sites, never two abutting.
    assert_eq!(
        fenced_w2(rect(0, 0, SITE, 2 * ROW)),
        GlobalPlaceError::Legalize(LegalizeError::RegionTooNarrow {
            component: "m".into(),
            region: "a".into(),
            site: "unit".into(),
            required: 2,
            available: 1,
        })
    );
    // Half a row high: no site at all.
    assert_eq!(
        fenced_w2(rect(0, 0, 4 * SITE, ROW / 2)),
        GlobalPlaceError::Legalize(LegalizeError::InsufficientRegionCapacity {
            region: "a".into(),
            site: "unit".into(),
            required: 2,
            available: 0,
        })
    );
}

#[test]
fn footprints_span_the_rectangles_of_a_union_and_region_boundaries() {
    let technology = unit_library();
    // Two half-row rectangles make one whole site.
    let halves = [rect(0, 0, SITE, ROW / 2), rect(0, ROW / 2, SITE, ROW)];
    let mut fenced = design(
        2,
        vec![region("a", &halves, Some(RegionKind::Fence))],
        vec![movable("m", "W1")],
    );
    assign(&[("m", "a")], &mut fenced);
    let legal = legalize(&fenced, &technology, &all_targets(&fenced))
        .unwrap()
        .design;
    assert_eq!(location(&legal, "m"), (0, 0));

    // A memberless inclusive region does not split the row for others.
    let inclusive = design(
        2,
        vec![region("a", &[rect(0, 0, SITE, 2 * ROW)], None)],
        vec![movable("w", "W2")],
    );
    let legal = legalize(&inclusive, &technology, &all_targets(&inclusive))
        .unwrap()
        .design;
    assert_eq!(location(&legal, "w"), (0, 0));
    assert!(verify(&legal, &technology).unwrap().is_legal());
}

#[test]
fn a_guide_counts_the_sites_it_covers_in_a_longer_interval() {
    let technology = unit_library();
    let design = design(
        4,
        vec![region(
            "g",
            &[rect(SITE, 0, 3 * SITE, ROW)],
            Some(RegionKind::Guide),
        )],
        vec![],
    );
    let report = region_compliance(&design, &technology).unwrap();
    assert_eq!(report.items[0].available_site_area, 800_000);
}

#[test]
fn the_filler_bound_covers_all_partitions_together() {
    let technology = unit_library();
    // Two partitions of 2.5 million sites each: either alone is within the
    // bound on fillers, both are not.
    let sites = 2_500_000;
    let mut design = design(
        sites,
        vec![region(
            "a",
            &[rect(0, 0, sites * SITE, ROW)],
            Some(RegionKind::Fence),
        )],
        vec![movable("m", "W1"), movable("n", "W1")],
    );
    assign(&[("m", "a")], &mut design);
    let options = GlobalPlaceOptions {
        target_density: 1.0,
        ..options()
    };
    assert_eq!(
        global_place(&design, &technology, &options).unwrap_err(),
        GlobalPlaceError::TooManyFillers
    );
}

/// Exercise the same layouts after DEF serialization and validation.
fn checked(design: &Design, technology: &Technology) -> Design {
    def::validate(&def::write(design).unwrap(), technology).unwrap()
}

#[test]
fn a_fence_extending_past_the_row_does_not_wrap_its_site_offsets() {
    let technology = lef::parse(&LIBRARY.replace("0.2 BY", "0.001 BY")).unwrap();
    let mut design = design(
        4,
        vec![region(
            "fence",
            &[rect(-1000, 0, i64::MAX, 2 * ROW)],
            Some(RegionKind::Fence),
        )],
        vec![movable("cell", "W1")],
    );
    design.die_area.as_mut().unwrap().points = vec![(-1000, 0), (-996, 2 * ROW)];
    for row in &mut design.rows {
        row.origin.0 = -1000;
        row.repeat.as_mut().unwrap().step = Some((1, 0));
    }
    let error = place(&checked(&design, &technology), &technology, &options()).unwrap_err();
    assert_eq!(
        error,
        GlobalPlaceError::Legalize(LegalizeError::InsufficientCapacity {
            site: "unit".into(),
            required: 1,
            available: 0,
        })
    );

    // The fence covers the first row and touches only part of the second.
    // Members can use the first row and the second row has no usable sites.
    design.regions[0].rects[0][1].1 -= 1;
    assign(&[("cell", "fence")], &mut design);
    let design = checked(&design, &technology);
    let placed = place(&design, &technology, &options()).unwrap();
    let legal = &placed.legalized.design;
    assert_eq!(location(legal, "cell").1, 0);
    assert!(verify(legal, &technology).unwrap().is_legal());
    assert_eq!(
        placed.global.telemetry.regions.unwrap().items[0].available_site_area,
        i128::from(4 * ROW)
    );
}

#[test]
fn inclusive_members_and_unconfined_cells_share_density_and_overflow() {
    use ariadne_pnr::place::density::{evaluate, Rect};
    use ariadne_pnr::place::global::StopReason;

    let technology = unit_library();
    let mut design = design(
        2,
        vec![region("shared", &[rect(0, 0, 2 * SITE, ROW)], None)],
        vec![movable("member", "W1"), movable("other", "W1")],
    );
    design.rows.truncate(1);
    assign(&[("member", "shared")], &mut design);
    let design = checked(&design, &technology);
    let initial = GlobalPlaceOptions {
        target_density: 1.0,
        max_iterations: 0,
        ..options()
    };
    let placed = global_place(&design, &technology, &initial).unwrap();
    let cells = ["member", "other"].map(|name| {
        let (x, y) = placed.targets[name];
        Rect {
            x,
            y,
            width: SITE as f64,
            height: ROW as f64,
        }
    });
    let field = Rect {
        x: 0.0,
        y: 0.0,
        width: (2 * SITE) as f64,
        height: ROW as f64,
    };
    let bins = placed.telemetry.bins;
    let joint = evaluate(field, (bins, bins), &cells, &[], &[], 1.0).unwrap();
    assert!(joint.overflow > 0.4, "{}", joint.overflow);
    assert!((placed.telemetry.final_overflow - joint.overflow).abs() < 1e-12);
    assert_eq!(placed.telemetry.fillers, 0);
    assert_eq!(placed.telemetry.stop, StopReason::IterationLimit);

    let optimized = global_place(
        &design,
        &technology,
        &GlobalPlaceOptions {
            max_iterations: 4,
            ..initial
        },
    )
    .unwrap();
    assert!(optimized.telemetry.iterations > 0);
    assert!(optimized.telemetry.final_overflow < joint.overflow);
}

#[test]
fn overlapping_inclusive_regions_share_fillers_and_keep_their_own_bounds() {
    let technology = unit_library();
    let mut design = design(
        8,
        vec![
            region("left", &[rect(0, 0, 3 * SITE, ROW)], None),
            region("right", &[rect(2 * SITE, 0, 8 * SITE, ROW)], None),
        ],
        vec![
            movable("a", "W1"),
            movable("b", "W1"),
            movable("other", "W1"),
        ],
    );
    design.rows.truncate(1);
    assign(&[("a", "left"), ("b", "right")], &mut design);
    let design = checked(&design, &technology);
    let placed = place(
        &design,
        &technology,
        &GlobalPlaceOptions {
            target_density: 1.0,
            ..options()
        },
    )
    .unwrap();
    assert_eq!(placed.global.telemetry.fillers, 5);
    let targets = &placed.global.targets;
    assert!((0.0..=(2 * SITE) as f64).contains(&targets["a"].0));
    assert!(((2 * SITE) as f64..=(7 * SITE) as f64).contains(&targets["b"].0));
    assert!(verify(&placed.legalized.design, &technology)
        .unwrap()
        .is_legal());
}

#[test]
fn fence_capacity_counts_only_compatible_runs() {
    let technology = lef::parse(&LIBRARY.replace("SYMMETRY X Y", "SYMMETRY Y")).unwrap();
    let mut design = design(
        2,
        vec![region(
            "a",
            &[rect(0, ROW, 2 * SITE, 2 * ROW)],
            Some(RegionKind::Fence),
        )],
        vec![movable("member", "W1")],
    );
    design.rows[1].orientation = Orientation::FS;
    assign(&[("member", "a")], &mut design);

    let design_fs = checked(&design, &technology);
    let expected = |required, available| LegalizeError::InsufficientRegionCapacity {
        region: "a".into(),
        site: "unit".into(),
        required,
        available,
    };
    assert_eq!(
        global_place(&design_fs, &technology, &options()).unwrap_err(),
        GlobalPlaceError::Legalize(expected(1, 0))
    );
    assert_eq!(
        legalize(&design_fs, &technology, &all_targets(&design_fs)).unwrap_err(),
        expected(1, 0)
    );

    // The members can individually use the one N site, which is also
    // the entire compatible capacity they have to share.
    design.regions[0].rects.push(rect(0, 0, SITE, ROW));
    design.components.push(movable("second", "W1"));
    assign(&[("second", "a")], &mut design);
    let design = checked(&design, &technology);
    assert_eq!(
        global_place(&design, &technology, &options()).unwrap_err(),
        GlobalPlaceError::Legalize(expected(2, 1))
    );
}

#[test]
fn guide_available_area_excludes_fences_and_keep_outs() {
    let technology = unit_library();
    let mut design = design(
        4,
        vec![
            region(
                "guide",
                &[rect(0, 0, 4 * SITE, ROW)],
                Some(RegionKind::Guide),
            ),
            region(
                "fence",
                &[rect(0, 0, 4 * SITE, ROW)],
                Some(RegionKind::Fence),
            ),
        ],
        vec![movable("member", "W1")],
    );
    assign(&[("member", "guide")], &mut design);
    let fully_reserved = checked(&design, &technology);
    assert_eq!(
        region_compliance(&fully_reserved, &technology)
            .unwrap()
            .items[0]
            .available_site_area,
        0
    );

    // Leave one usable site of the guide between the fence and the hard
    // blockage. The optimizer, legalization and reporting share these rows.
    design.regions[1].rects[0][1].0 = 2 * SITE;
    design.blockages = vec![def::Blockage::Placement(def::PlacementBlockage {
        limit: None,
        pushdown: false,
        component: None,
        rects: vec![rect(3 * SITE, 0, 4 * SITE, ROW)],
    })];
    let design = checked(&design, &technology);
    let placed = place(&design, &technology, &options()).unwrap();
    assert!(verify(&placed.legalized.design, &technology)
        .unwrap()
        .is_legal());
    assert_eq!(
        placed.global.telemetry.regions.unwrap().items[0].available_site_area,
        i128::from(SITE * ROW)
    );
}

#[test]
fn zero_area_fence_does_not_overlap_a_cell() {
    let technology = unit_library();
    let design = design(
        2,
        vec![region(
            "empty",
            &[rect(100, 0, 100, ROW)],
            Some(RegionKind::Fence),
        )],
        vec![placed("member", "W1", 0, 0)],
    );
    let design = checked(&design, &technology);
    assert!(verify(&design, &technology).unwrap().is_legal());
    let legal = legalize(&design, &technology, &HashMap::new())
        .unwrap()
        .design;
    assert_eq!(location(&legal, "member"), (0, 0));
    assert!(verify(&legal, &technology).unwrap().is_legal());
}

#[test]
fn compliance_floors_distance_across_the_dbu_range() {
    let technology = unit_library();
    let guide = region(
        "guide",
        &[rect(i64::MIN, i64::MIN, i64::MIN + 1, i64::MIN + 1)],
        Some(RegionKind::Guide),
    );
    // The first squared distance exceeds i128::MAX, the second exceeds
    // u128::MAX. The expected values are the integer roots of the exact
    // squared gaps from the footprint's lower left to the guide's upper right.
    for (x, y, expected) in [
        (SITE, 0, 13_043_817_825_332_782_352),
        (i64::MAX - 999, i64::MAX - 4999, 26_087_635_650_665_560_180),
    ] {
        let mut design = design(4, vec![guide.clone()], vec![placed("member", "W1", x, y)]);
        design.die_area.as_mut().unwrap().points = vec![(x - SITE, y), (x + 3 * SITE, y + 2 * ROW)];
        for row in &mut design.rows {
            row.origin.0 += x - SITE;
            row.origin.1 += y;
        }
        assign(&[("member", "guide")], &mut design);
        let design = checked(&design, &technology);
        let report = region_compliance(&design, &technology).unwrap();
        assert_eq!(report.items[0].outside, 1);
        assert_eq!(report.items[0].max_outside_distance, expected);
    }
}
