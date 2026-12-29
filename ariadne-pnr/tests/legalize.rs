//! Row legalization and the placement verifier, on designs built here.
//!
//! The checks in this file do not go through the library under test where
//! they judge it: `audit` compares every pair of footprints, `exhaustive`
//! tries every placement of a row, and the first-fit baseline is written
//! out in its test.

use ariadne_pnr::def::{
    self, Blockage, Component, Design, DieArea, Halo, Orientation, Placement, PlacementBlockage,
    PlacementLimit, Position, Row, RowRepeat,
};
use ariadne_pnr::geometry::DbuScale;
use ariadne_pnr::lef::{self, Technology};
use ariadne_pnr::legalize::{
    keep_outs, legalize, owned_site_intervals, partial_occupancy, site_intervals, verify,
    BlockageOption, KeepOut, KeepOuts, LegalizeError, Legalized, PartialOccupancy, Rect, RowDefect,
    SiteInterval, Verification, ViolationKind, MAX_VIOLATIONS,
};
use std::collections::{BTreeSet, HashMap};
use std::process::Command;
use std::time::Instant;
use Orientation::{FE, FN, FS, N, S, W};

/// The wanted lower left corner of each movable cell.
type Targets = HashMap<String, (f64, f64)>;

/// The width and height of site `unit` in DEF database units.
const SITE: i64 = 200;
const ROW: i64 = 2000;

/// `Wn` is `n` sites wide. `ONLYN` and `TURN` restrict the orientation, and
/// `RAM` is a block whose `ORIGIN` is not its corner.
const LIBRARY: &str = "\
    UNITS DATABASE MICRONS 1000 ; END UNITS
    SITE unit CLASS CORE ; SYMMETRY Y ; SIZE 0.2 BY 2 ; END unit
    SITE tall CLASS CORE ; SIZE 0.2 BY 4 ; END tall
    MACRO W1 CLASS CORE ; SIZE 0.2 BY 2 ; SYMMETRY X Y ; SITE unit ; END W1
    MACRO W2 CLASS CORE ; SIZE 0.4 BY 2 ; SYMMETRY X Y ; SITE unit ; END W2
    MACRO W3 CLASS CORE ; SIZE 0.6 BY 2 ; SYMMETRY X Y ; SITE unit ; END W3
    MACRO W4 CLASS CORE ; SIZE 0.8 BY 2 ; SYMMETRY X Y ; SITE unit ; END W4
    MACRO ONLYN CLASS CORE ; SIZE 0.4 BY 2 ; SITE unit ; END ONLYN
    MACRO TURN CLASS CORE ; SIZE 0.4 BY 2 ; SYMMETRY R90 ; SITE unit ; END TURN
    MACRO DOUBLE CLASS CORE ; SIZE 0.4 BY 4 ; SYMMETRY X Y ; SITE unit ; END DOUBLE
    MACRO ODD CLASS CORE ; SIZE 0.3 BY 2 ; SITE unit ; END ODD
    MACRO HIGH CLASS CORE ; SIZE 0.4 BY 4 ; SITE tall ; END HIGH
    MACRO NOSITE CLASS CORE ; SIZE 0.4 BY 2 ; END NOSITE
    MACRO NOSIZE CLASS CORE ; SITE unit ; END NOSIZE
    MACRO RAM CLASS BLOCK ; ORIGIN 0.3 0.1 ; SIZE 3.1 BY 5 ; END RAM
    END LIBRARY";

fn library() -> Technology {
    lef::parse(LIBRARY).unwrap()
}

/// The `SIZE` of a macro of [`LIBRARY`] in DEF database units.
fn size(model: &str) -> (i64, i64) {
    match model {
        "W1" => (SITE, ROW),
        "W2" | "ONLYN" | "TURN" => (2 * SITE, ROW),
        "W3" => (3 * SITE, ROW),
        "W4" => (4 * SITE, ROW),
        "RAM" => (3100, 5000),
        other => panic!("no size for {other}"),
    }
}

/// A design whose die has its lower left corner at zero.
fn design(die: (i64, i64), rows: Vec<Row>, components: Vec<Component>) -> Design {
    Design {
        divider_char: '/',
        busbit_chars: ('[', ']'),
        name: "top".into(),
        scale: Some(DbuScale::new(1000).unwrap()),
        die_area: Some(DieArea {
            points: vec![(0, 0), die],
        }),
        rows,
        tracks: vec![],
        gcell_grids: vec![],
        regions: Vec::new(),
        blockages: Vec::new(),
        groups: Vec::new(),
        components,
        pins: vec![],
        vias: vec![],
        non_default_rules: vec![],
        nets: vec![],
        special_nets: vec![],
        net_order: vec![],
    }
}

fn row(name: &str, y: i64, sites: i64, orientation: Orientation) -> Row {
    Row {
        name: name.into(),
        site: "unit".into(),
        origin: (0, y),
        orientation,
        repeat: Some(RowRepeat {
            count: (sites, 1),
            step: Some((SITE, 0)),
        }),
    }
}

/// Rows of site `unit` from zero upward, alternating `N` and `FS`.
fn rows(count: usize, sites: i64) -> Vec<Row> {
    (0..count)
        .map(|index| {
            let orientation = if index % 2 == 0 { N } else { FS };
            row(
                &format!("row{index}"),
                index as i64 * ROW,
                sites,
                orientation,
            )
        })
        .collect()
}

fn component(name: &str, model: &str, placement: Placement) -> Component {
    Component {
        name: name.into(),
        model: model.into(),
        placement,
        options: Default::default(),
    }
}

fn at(x: i64, y: i64, orientation: Orientation) -> Position {
    Position {
        location: (x, y),
        orientation,
    }
}

fn placed(name: &str, model: &str, x: i64, y: i64, orientation: Orientation) -> Component {
    component(name, model, Placement::Placed(at(x, y, orientation)))
}

fn fixed(name: &str, model: &str, x: i64, y: i64, orientation: Orientation) -> Component {
    component(name, model, Placement::Fixed(at(x, y, orientation)))
}

fn targets(entries: &[(&str, f64, f64)]) -> Targets {
    entries
        .iter()
        .map(|&(name, x, y)| (name.to_owned(), (x, y)))
        .collect()
}

/// The position of a component that has one.
fn position(component: &Component) -> Position {
    match component.placement {
        Placement::Placed(position) | Placement::Fixed(position) | Placement::Cover(position) => {
            position
        }
        Placement::Unplaced => panic!("{} has no location", component.name),
    }
}

fn location(design: &Design, name: &str) -> Position {
    position(design.components.iter().find(|c| c.name == name).unwrap())
}

/// The footprint `[x0, y0, x1, y1]`: the `SIZE` box, turned, with its lower
/// left corner at the location.
fn footprint(component: &Component) -> [i64; 4] {
    let Position {
        location: (x, y),
        orientation,
    } = position(component);
    let (width, height) = size(&component.model);
    let (width, height) = match orientation {
        N | S | FN | FS => (width, height),
        _ => (height, width),
    };
    [x, y, x + width, y + height]
}

fn share_area(a: &[i64; 4], b: &[i64; 4]) -> bool {
    a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
}

/// Checks a placement on rows of site `unit` without the library: every
/// `PLACED` cell lies in the die and in a row, starts on a site and keeps
/// the row's rails, and no two footprints share area. Every pair is compared.
fn audit(design: &Design) {
    let die = design.die_area.as_ref().unwrap().points[1];
    let boxes: Vec<[i64; 4]> = design.components.iter().map(footprint).collect();
    for (component, cell) in design.components.iter().zip(&boxes) {
        let Placement::Placed(position) = component.placement else {
            continue;
        };
        let name = &component.name;
        assert!(
            cell[0] >= 0 && cell[1] >= 0 && cell[2] <= die.0 && cell[3] <= die.1,
            "{name} leaves the die"
        );
        let row = design.rows.iter().find(|row| row.origin.1 == cell[1]);
        let row = row.unwrap_or_else(|| panic!("{name} is in no row"));
        let sites = row.repeat.unwrap().count.0;
        assert!(cell[0] >= row.origin.0 && cell[2] <= row.origin.0 + sites * SITE);
        assert_eq!((cell[0] - row.origin.0) % SITE, 0, "{name} is off its site");
        assert_eq!(cell[3] - cell[1], ROW);
        let rails = match row.orientation {
            N => [N, FN],
            FS => [FS, S],
            other => panic!("row orientation {other:?}"),
        };
        assert!(rails.contains(&position.orientation), "{name} rails");
    }
    for (index, a) in boxes.iter().enumerate() {
        for (b, other) in boxes[index + 1..].iter().zip(index + 1..) {
            assert!(
                !share_area(a, b),
                "{} overlaps {}",
                design.components[index].name,
                design.components[other].name
            );
        }
    }
}

/// `sum((x - x_target)^2 + (y - y_target)^2)` over the targets.
fn cost(design: &Design, targets: &Targets) -> f64 {
    let squared = |component: &Component| {
        let (x, y) = position(component).location;
        let (tx, ty) = targets[&component.name];
        (x as f64 - tx).powi(2) + (y as f64 - ty).powi(2)
    };
    let targeted = |component: &&Component| targets.contains_key(&component.name);
    design.components.iter().filter(targeted).map(squared).sum()
}

/// A linear congruential generator, so that fixtures repeat.
struct Lcg(u64);

impl Lcg {
    fn below(&mut self, bound: i64) -> i64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1);
        ((self.0 >> 33) % bound as u64) as i64
    }
}

/// `cells` movable cells one to four sites wide, most with targets crowded
/// into the middle of `rows` by `sites`, over blockers: a fixed cell in the
/// die corner, a fixed `RAM` off the site grid across three or two rows in
/// every sixth row, turned differently each time, and a `COVER` one.
fn crowded(cells: usize, rows_: usize, sites: i64) -> (Design, Targets) {
    let (width, height) = (sites * SITE, rows_ as i64 * ROW);
    let mut components = vec![fixed("tap", "W2", 0, 0, N)];
    for band in 0..rows_ as i64 / 6 {
        let orientation = [FN, W, S, FE][band as usize % 4];
        let x = 870 + SITE * ((band * 11) % (sites - 30));
        let y = band * 6 * ROW + 2500;
        components.push(fixed(&format!("ram{band}"), "RAM", x, y, orientation));
    }
    let lid = Placement::Cover(at(width - 5200, 4 * ROW, W));
    components.push(component("lid", "RAM", lid));

    let mut random = Lcg(cells as u64);
    let mut wanted = targets(&[
        ("left", -500.0, 2.0 * ROW as f64 + 100.0),
        ("right", width as f64 + 300.0, -100.0),
        ("inside_ram", 900.0, 2.0 * ROW as f64),
    ]);
    components.push(component("left", "W1", Placement::Unplaced));
    components.push(component("right", "W3", Placement::Unplaced));
    components.push(component("inside_ram", "W1", Placement::Unplaced));
    for index in 0..cells {
        let model = ["W1", "W2", "W3", "W4"][random.below(4) as usize];
        // Every eighth target lies anywhere, up to a site outside the die.
        let (x, y) = if index % 8 == 0 {
            let x = random.below(width + 2 * SITE) - SITE;
            (x, random.below(height + 2 * ROW) - ROW)
        } else {
            let x = width / 4 + random.below(width / 2);
            (x, height / 4 + random.below(height / 2))
        };
        let quarter = random.below(4) as f64 / 4.0;
        let name = format!("u{index}");
        let placement = if index % 2 == 0 {
            Placement::Placed(at(x, y, N))
        } else {
            Placement::Unplaced
        };
        components.push(component(&name, model, placement));
        wanted.insert(name, (x as f64 + quarter, y as f64 - quarter));
    }
    (
        design((width, height), rows(rows_, sites), components),
        wanted,
    )
}

/// Legalizes a crowded design twice and checks the result three ways.
fn check_crowded(cells: usize, rows: usize, sites: i64) -> (Legalized, Verification) {
    let library = library();
    let (design, wanted) = crowded(cells, rows, sites);
    let started = Instant::now();
    let legal = legalize(&design, &library, &wanted).unwrap();
    let legalized = started.elapsed();
    assert_eq!(legalize(&design, &library, &wanted).unwrap(), legal);

    audit(&legal.design);
    let started = Instant::now();
    let report = verify(&legal.design, &library).unwrap();
    let verified = started.elapsed();
    assert_eq!(report.violations, []);
    assert!(report.is_legal());
    assert_eq!(report.placed, design.components.len());

    // Only the placement of movable components differs from the input.
    let mut restored = legal.design.clone();
    for (component, original) in restored.components.iter_mut().zip(&design.components) {
        if matches!(
            original.placement,
            Placement::Placed(_) | Placement::Unplaced
        ) {
            assert!(matches!(component.placement, Placement::Placed(_)));
            component.placement = original.placement;
        }
    }
    assert_eq!(restored, design);

    // Cells touch the left and right die edges and a blocker's sites.
    let width = sites * SITE;
    let movable = || {
        let cells = legal.design.components.iter();
        cells.filter(|component| matches!(component.placement, Placement::Placed(_)))
    };
    assert_eq!(location(&legal.design, "left").location, (0, 2 * ROW));
    assert_eq!(
        location(&legal.design, "right").location.0,
        width - 3 * SITE
    );
    let ram = footprint(&design.components[1]);
    let (before, after) = (ram[0] / SITE * SITE, (ram[2] + SITE - 1) / SITE * SITE);
    assert!(movable().map(footprint).any(|cell| {
        cell[1] < ram[3] && ram[1] < cell[3] && (cell[2] == before || cell[0] == after)
    }));

    let stats = &legal.stats;
    assert_eq!(stats.cells, cells + 3);
    assert_eq!(stats.obstacles, rows / 6 + 2);
    let expected = cost(&legal.design, &wanted);
    assert!((stats.squared_displacement - expected).abs() <= 1e-9 * expected);
    assert!(stats.l1_displacement > 0.0);
    println!(
        "{cells} cells, {rows} rows of {sites} sites: {stats:?}; verify placed {} with {} \
         footprint comparisons; legalize {legalized:?}, verify {verified:?}",
        report.placed, report.overlap_tests
    );
    (legal, report)
}

#[test]
fn crowded_cells_legalize_onto_sites_without_overlap() {
    check_crowded(50, 6, 48);
    check_crowded(500, 18, 110);
}

/// The operation counts are those of the algorithm, not of the machine, so
/// the bounds below hold on every run.
#[test]
fn five_thousand_cells_legalize_and_verify_within_operation_bounds() {
    let (legal, report) = check_crowded(5000, 54, 360);
    let stats = &legal.stats;
    let cells = stats.cells as u64;
    // Far below the cells times rows and cells times intervals of a full scan.
    assert!(stats.row_trials <= 12 * cells, "{stats:?}");
    assert!(stats.interval_trials <= 16 * cells, "{stats:?}");
    assert!(stats.merges <= 24 * cells, "{stats:?}");
    // One comparison per footprint and slab: about 12.5 million pairs exist.
    assert!(
        report.overlap_tests <= 2 * report.placed as u64,
        "{report:?}"
    );
}

/// The least sum of squared distances to `wanted` over every way to put
/// cells of `widths`, in this order, on whole sites of a run of `sites`.
fn exhaustive(widths: &[i64], wanted: &[f64], from: i64, sites: i64) -> f64 {
    let Some((&width, rest)) = widths.split_first() else {
        return 0.0;
    };
    let reserved: i64 = rest.iter().sum();
    (from..=sites - width - reserved)
        .map(|start| {
            let distance = start as f64 - wanted[0];
            distance * distance + exhaustive(rest, &wanted[1..], start + width, sites)
        })
        .fold(f64::INFINITY, f64::min)
}

/// The cells of each interval in increasing x, as indices into the
/// components: the row assignment and the order of a result.
fn assignment(legal: &Design, intervals: &[SiteInterval]) -> Vec<Vec<usize>> {
    let mut cells = vec![Vec::new(); intervals.len()];
    for (index, component) in legal.components.iter().enumerate() {
        let Placement::Placed(position) = component.placement else {
            continue;
        };
        let (x, y) = position.location;
        let interval = intervals.iter().position(|interval| {
            let end = interval.x + interval.sites * interval.site_width;
            interval.y == y && interval.x <= x && x < end
        });
        cells[interval.expect("a cell in a free interval")].push(index);
    }
    for interval in &mut cells {
        interval.sort_by_key(|&index| position(&legal.components[index]).location.0);
    }
    cells
}

#[test]
fn single_row_placements_attain_the_exhaustive_minimum() {
    let library = library();
    let mut random = Lcg(7);
    let mut compared = 0;
    for case in 0..600 {
        let sites = 8 + random.below(5);
        let mut components = Vec::new();
        // Every other row is split in two by a fixed cell.
        if case % 2 == 1 {
            let site = 2 + random.below(sites - 5);
            components.push(fixed("block", "W2", site * SITE, 0, N));
        }
        let mut wanted = HashMap::new();
        let mut room = sites - 4;
        for index in 0..1 + random.below(6) {
            let sites_wide = 1 + random.below(3);
            if sites_wide > room {
                break;
            }
            room -= sites_wide;
            let name = format!("c{index}");
            let model = ["W1", "W2", "W3"][sites_wide as usize - 1];
            components.push(component(&name, model, Placement::Unplaced));
            // Quarter sites from three sites left of the row to three right.
            let x = 50 * (random.below(sites * 4 + 24) - 12);
            wanted.insert(name, (x as f64, random.below(4000) as f64 - 1000.0));
        }
        let design = design((sites * SITE, ROW), rows(1, sites), components);
        let legal = match legalize(&design, &library, &wanted) {
            Ok(legal) => legal.design,
            // Free sites can be too scattered for a wide cell that comes late.
            Err(error) => {
                assert!(matches!(error, LegalizeError::Unassigned { .. }));
                continue;
            }
        };
        audit(&legal);
        let intervals = site_intervals(&design, &library).unwrap();
        for (interval, cells) in intervals.iter().zip(assignment(&legal, &intervals)) {
            let in_sites = |x: f64| (x - interval.x as f64) / SITE as f64;
            let cell = |index: &usize| &legal.components[*index];
            let widths: Vec<i64> = cells
                .iter()
                .map(|i| size(&cell(i).model).0 / SITE)
                .collect();
            let wanted: Vec<f64> = cells
                .iter()
                .map(|i| in_sites(wanted[&cell(i).name].0))
                .collect();
            let attained: f64 = cells
                .iter()
                .zip(&wanted)
                .map(|(i, wanted)| (in_sites(position(cell(i)).location.0 as f64) - wanted).powi(2))
                .sum();
            // Quarter sites are exact in binary, so the sums compare exactly.
            assert_eq!(
                attained,
                exhaustive(&widths, &wanted, 0, interval.sites),
                "case {case}: {widths:?} wanted at {wanted:?}"
            );
            compared += cells.len();
        }
    }
    assert!(compared > 1000, "only {compared} cells were compared");
}

/// The baseline is first fit. Each cell stays in the interval the legalizer
/// chose, in the same order. From left to right, a cell takes the site
/// nearest its target or, where that is taken, the first free one. Then,
/// from right to left, a cell that would pass the end of the interval moves
/// back to where it fits. The legalizer starts from the same rows and order
/// and must not cost more.
#[test]
fn cluster_relaxation_costs_no_more_than_first_fit_in_the_same_rows() {
    let library = library();
    let (design, wanted) = crowded(500, 18, 110);
    let legal = legalize(&design, &library, &wanted).unwrap().design;
    let intervals = site_intervals(&design, &library).unwrap();
    let mut baseline = legal.clone();
    for (interval, cells) in intervals.iter().zip(assignment(&legal, &intervals)) {
        let sites_wide = |index: usize| size(&legal.components[index].model).0 / SITE;
        let mut starts = Vec::new();
        let mut free = 0;
        for &index in &cells {
            let wanted = wanted[&legal.components[index].name].0;
            let nearest = ((wanted - interval.x as f64) / SITE as f64).round() as i64;
            let start = nearest.max(free);
            starts.push(start);
            free = start + sites_wide(index);
        }
        let mut end = interval.sites;
        for (start, &index) in starts.iter_mut().zip(&cells).rev() {
            *start = (*start).min(end - sites_wide(index));
            end = *start;
            let Placement::Placed(position) = &mut baseline.components[index].placement else {
                unreachable!()
            };
            position.location.0 = interval.x + *start * SITE;
        }
        // The legalizer is no worse in any interval.
        let names: Vec<&str> = cells
            .iter()
            .map(|&index| legal.components[index].name.as_str())
            .collect();
        let of_interval: Targets = names
            .iter()
            .map(|&name| (name.to_owned(), wanted[name]))
            .collect();
        assert!(
            cost(&legal, &of_interval) <= cost(&baseline, &of_interval),
            "{names:?}"
        );
    }
    audit(&baseline);
    assert!(verify(&baseline, &library).unwrap().is_legal());
    let (relaxed, first_fit) = (cost(&legal, &wanted), cost(&baseline, &wanted));
    println!("squared displacement: legalizer {relaxed}, first fit {first_fit}");
    assert!(relaxed < first_fit);
}

#[test]
fn blockers_and_the_die_split_rows_at_whole_sites() {
    // The die ends inside the last site of every row. `RAM` is 3100 by 5000
    // with its ORIGIN at (300, 100), which does not move its footprint.
    let blockers = vec![
        // Mirrored: 870..3970 by 2500..7500, inside sites 4 and 19, rows 1 to 3.
        fixed("mirror", "RAM", 870, 2500, FN),
        // A quarter turn: 4400..9400 by 8000..11100, rows 4 and 5.
        component("quarter", "RAM", Placement::Cover(at(4400, 8000, W))),
        // On the grid: sites 43 and 44 of row 0, whose neighbours stay free.
        fixed("cell", "W2", 8600, 0, N),
    ];
    let design = design((9500, 12000), rows(6, 48), blockers);
    let intervals = site_intervals(&design, &library()).unwrap();
    let runs: Vec<(usize, i64, i64)> = intervals
        .iter()
        .map(|interval| (interval.row, interval.x / SITE, interval.sites))
        .collect();
    let expected = [
        (0, 0, 43),
        (0, 45, 2),
        (1, 0, 4),
        (1, 20, 27),
        (2, 0, 4),
        (2, 20, 27),
        (3, 0, 4),
        (3, 20, 27),
        (4, 0, 22),
        (5, 0, 22),
    ];
    assert_eq!(runs, expected);
    assert!(intervals.iter().all(|interval| {
        let row = &design.rows[interval.row];
        (interval.y, interval.orientation) == (row.origin.1, row.orientation)
            && (interval.site_width, interval.site_height) == (SITE, ROW)
    }));

    // A die given by its four corners is the same rectangle.
    let mut corners = design.clone();
    corners.die_area = Some(DieArea {
        points: vec![(0, 0), (0, 12000), (9500, 12000), (9500, 0)],
    });
    assert_eq!(site_intervals(&corners, &library()).unwrap(), intervals);
}

#[test]
fn a_die_ring_must_follow_the_perimeter_of_its_rectangle_once() {
    let library = library();
    // One row of four sites with a cell on the first, in a die given by two
    // opposite corners.
    let cell = vec![placed("c", "W1", 0, 0, N)];
    let opposite = design((800, 2000), rows(1, 4), cell);
    let none = Targets::new();
    let intervals = site_intervals(&opposite, &library).unwrap();
    assert_eq!(intervals.iter().map(|run| run.sites).sum::<i64>(), 4);
    let legal = legalize(&opposite, &library, &none).unwrap();
    let report = verify(&opposite, &library).unwrap();
    assert!(report.is_legal());

    let ring = |points: &[(i64, i64)]| {
        let mut design = opposite.clone();
        design.die_area.as_mut().unwrap().points = points.to_vec();
        design
    };
    let same = |points: &[(i64, i64)]| {
        let design = ring(points);
        assert_eq!(
            site_intervals(&design, &library).as_ref(),
            Ok(&intervals),
            "{points:?}"
        );
        let moved = legalize(&design, &library, &none).unwrap();
        assert_eq!(
            moved.design.components, legal.design.components,
            "{points:?}"
        );
        assert_eq!(moved.stats, legal.stats, "{points:?}");
        assert_eq!(
            verify(&design, &library).as_ref(),
            Ok(&report),
            "{points:?}"
        );
    };
    let refused = |points: &[(i64, i64)]| {
        let design = ring(points);
        let error = LegalizeError::UnsupportedDieArea;
        assert_eq!(
            site_intervals(&design, &library).unwrap_err(),
            error,
            "{points:?}"
        );
        assert_eq!(
            legalize(&design, &library, &none).unwrap_err(),
            error,
            "{points:?}"
        );
        assert_eq!(verify(&design, &library).unwrap_err(), error, "{points:?}");
    };

    // Every order of the four corners, which are numbered around the die. An
    // order is the perimeter unless one of its steps joins opposite corners.
    let corners = [(0, 0), (800, 0), (800, 2000), (0, 2000)];
    let mut perimeters = 0;
    for code in 0..256_usize {
        let order = [0, 1, 2, 3].map(|place| (code >> (2 * place)) & 3);
        let mut distinct = order;
        distinct.sort_unstable();
        if distinct != [0, 1, 2, 3] {
            continue;
        }
        let points = order.map(|corner| corners[corner]);
        if (0..4).all(|step| order[step].abs_diff(order[(step + 1) % 4]) != 2) {
            perimeters += 1;
            same(&points);
        } else {
            refused(&points);
        }
    }
    // Four first corners and two directions.
    assert_eq!(perimeters, 8);

    // A repeated first corner or a point on an edge leaves the outline as it
    // is. Going around twice, or back along an edge, does not.
    let [a, b, c, d] = corners;
    same(&[a, b, c, d, a]);
    same(&[a, (400, 0), b, c, d]);
    refused(&[a, b, c, d, a, b, c, d]);
    refused(&[a, b, (400, 0), b, c, d]);
    // An outline without a point, or of one point, names no rectangle.
    refused(&[]);
    refused(&[a]);
}

/// What `site_intervals`, `legalize` and `verify` each answer for a design
/// that all three must refuse.
fn refusals(design: &Design, technology: &Technology) -> [LegalizeError; 3] {
    [
        site_intervals(design, technology).unwrap_err(),
        legalize(design, technology, &Targets::new()).unwrap_err(),
        verify(design, technology).unwrap_err(),
    ]
}

#[test]
fn a_macro_with_a_negative_size_is_a_typed_error() {
    let library = library();
    // Three sites. `held` is two sites wide and lies on the first two, under
    // the movable cell `u`.
    let over = |held: Placement| {
        let cells = vec![placed("u", "W1", 0, 0, N), component("held", "W2", held)];
        design((3 * SITE, ROW), rows(1, 3), cells)
    };
    let blockers = [Placement::Fixed(at(0, 0, N)), Placement::Cover(at(0, 0, N))];

    // At its true size a blocker takes its sites, and `u` has to leave them.
    for held in blockers {
        let input = over(held);
        let runs = site_intervals(&input, &library).unwrap();
        let free: Vec<(i64, i64)> = runs.iter().map(|run| (run.x, run.sites)).collect();
        assert_eq!(free, [(2 * SITE, 1)]);
        let legal = legalize(&input, &library, &Targets::new()).unwrap();
        assert_eq!(location(&legal.design, "u"), at(2 * SITE, 0, N));
        let overlap = (ViolationKind::Overlap, "u".to_owned(), Some("held".into()));
        assert_eq!(violations(&input), [overlap]);
    }

    // Turned inside out along either axis, the same macro has no footprint
    // to take a site or to overlap with. The LEF writer refuses it, and so
    // does every placement API, whether the component is a blocker or movable.
    let error = LegalizeError::NegativeSize { model: "W2".into() };
    for (size, dimension) in [((-1, ROW), "width"), ((2 * SITE, -1), "height")] {
        let mut inverted = library.clone();
        let wide = inverted.macros.iter_mut().find(|m| m.name == "W2");
        wide.unwrap().size = Some(size);
        assert_eq!(
            lef::write(&inverted),
            Err(lef::WriteError::NegativeMacroDimension(dimension))
        );
        let movable = [Placement::Placed(at(0, 0, N)), Placement::Unplaced];
        for held in blockers.into_iter().chain(movable) {
            assert_eq!(
                refusals(&over(held), &inverted),
                [error.clone(), error.clone(), error.clone()],
                "{dimension} of {held:?}"
            );
        }
    }
    assert!(!error.to_string().is_empty());
}

#[test]
fn a_row_may_leave_out_step_and_do() {
    let library = library();

    // `STEP` may be left out, with `DO` or without it. A row without `DO`
    // is one site.
    let counted = RowRepeat {
        count: (2, 1),
        step: None,
    };
    for (repeat, sites) in [(Some(counted), 2), (None, 1)] {
        let cell = vec![placed("c", "W1", 0, 0, N)];
        let mut design = design((2 * SITE, ROW), rows(1, 2), cell);
        design.rows[0].repeat = repeat;
        assert!(def::write(&design).is_ok());
        let runs = site_intervals(&design, &library).unwrap();
        assert_eq!(runs.iter().map(|run| run.sites).sum::<i64>(), sites);
        let legal = legalize(&design, &library, &Targets::new()).unwrap();
        assert_eq!(legal.design, design);
        assert!(verify(&design, &library).unwrap().is_legal());
    }
}

#[test]
fn targets_cover_the_signed_range_and_stop_before_its_end() {
    let library = library();
    let cell = vec![component("u", "W1", Placement::Unplaced)];
    let design = design((2000, 4000), rows(2, 10), cell);
    let wanted = |x: f64, y: f64| legalize(&design, &library, &targets(&[("u", x, y)]));
    // -2^63 is the least DBU coordinate. 2^63 is one past the greatest, which
    // has no `f64` of its own: `i64::MAX as f64` rounds up to 2^63.
    let least = i64::MIN as f64;
    let past = -least;
    assert_eq!(past, i64::MAX as f64);

    // The ends of the range are targets like any other: the nearest site is
    // the first of the bottom row, or the last of the top row.
    let low = wanted(least, least).unwrap();
    assert_eq!(location(&low.design, "u"), at(0, 0, N));
    let high = wanted(past.next_down(), past.next_down()).unwrap();
    assert_eq!(location(&high.design, "u"), at(1800, 2000, FS));

    // The first coordinate outside the range on each side, on each axis.
    let error = LegalizeError::InvalidTarget {
        component: "u".into(),
    };
    for outside in [past, least.next_down()] {
        assert_eq!(wanted(outside, 0.0), Err(error.clone()), "x {outside}");
        assert_eq!(wanted(0.0, outside), Err(error.clone()), "y {outside}");
    }
}

#[test]
fn a_name_the_library_declares_twice_is_a_typed_error() {
    // One row of four one-DBU sites. `held` is a fixed `B` on the first site
    // and `u` a movable cell on the second.
    let cells = vec![fixed("held", "B", 0, 0, N), placed("u", "W1", 1, 0, N)];
    let (input, unit) = unit_grid(0, 0, 4, 1, cells);
    let none = Targets::new();
    let refused = |design: &Design, library: &Technology, error: &LegalizeError, case: &str| {
        let each = [error.clone(), error.clone(), error.clone()];
        assert_eq!(refusals(design, library), each, "{case}");
        assert!(!error.to_string().is_empty());
    };
    // The library with one macro `B` for each width, in that order.
    let blocks = |widths: &[i64]| {
        let mut library = unit.clone();
        for &width in widths {
            let mut block = unit.macros[0].clone();
            block.name = "B".into();
            block.size = Some((width, 1));
            library.macros.push(block);
        }
        library
    };
    let free = |library: &Technology| -> Vec<(i64, i64)> {
        let runs = site_intervals(&input, library).unwrap();
        runs.iter().map(|run| (run.x, run.sites)).collect()
    };

    // Declared once, the width of `B` decides which sites are free, where
    // `u` goes and whether the input is legal.
    let narrow = blocks(&[1]);
    assert_eq!(free(&narrow), [(1, 3)]);
    assert_eq!(legalize(&input, &narrow, &none).unwrap().design, input);
    assert!(verify(&input, &narrow).unwrap().is_legal());
    let wide = blocks(&[2]);
    assert_eq!(free(&wide), [(2, 2)]);
    let legal = legalize(&input, &wide, &none).unwrap();
    assert_eq!(location(&legal.design, "u"), at(2, 0, N));
    let found = verify(&input, &wide).unwrap().violations;
    let found: Vec<_> = found.iter().map(|v| (v.kind, v.other.as_deref())).collect();
    assert_eq!(found, [(ViolationKind::Overlap, Some("u"))]);

    // Declared twice, neither order of the declarations says which one
    // `held` is. The LEF writer refuses the library, and so does every
    // placement API, also when the two declarations agree.
    let error = LegalizeError::DuplicateMacro { model: "B".into() };
    for widths in [[1, 2], [2, 1], [1, 1]] {
        let twice = blocks(&widths);
        let written = lef::write(&twice);
        assert_eq!(written, Err(lef::WriteError::DuplicateMacro("B".into())));
        let case = format!("B of widths {widths:?}");
        refused(&input, &twice, &error, &case);
    }

    // The site of the row, one for each width. The row's `STEP` is one DBU,
    // which only the narrow site fits.
    let sites = |widths: &[i64]| {
        let mut library = narrow.clone();
        library.sites.clear();
        for &width in widths {
            let mut site = unit.sites[0].clone();
            site.size = (width, 1);
            library.sites.push(site);
        }
        library
    };
    assert_eq!(sites(&[1]), narrow);
    let step = LegalizeError::UnsupportedRow {
        row: "r0".into(),
        defect: RowDefect::StepNotSiteWidth,
    };
    refused(&input, &sites(&[2]), &step, "a wide site");
    // The LEF reader refuses a second declaration of a site, so only a
    // library built in memory has one.
    let repeated = "UNITS DATABASE MICRONS 1000 ; END UNITS
        SITE unit CLASS CORE ; SIZE 0.001 BY 0.001 ; END unit
        SITE unit CLASS CORE ; SIZE 0.002 BY 0.001 ; END unit END LIBRARY";
    let refusal = lef::parse(repeated).unwrap_err().to_string();
    assert!(refusal.contains("duplicate SITE unit"), "{refusal}");
    let error = LegalizeError::DuplicateSite {
        site: "unit".into(),
    };
    for widths in [[1, 2], [2, 1], [1, 1]] {
        let case = format!("unit of widths {widths:?}");
        refused(&input, &sites(&widths), &error, &case);
    }

    // A site that no row uses, named by the macro of `held`. Declared once
    // it changes nothing here. Declared twice it is refused, whether `held`
    // is a blocker or movable.
    let named = |widths: &[i64]| {
        let mut library = narrow.clone();
        library.macros[1].site = Some("other".into());
        for &width in widths {
            let mut site = unit.sites[0].clone();
            site.name = "other".into();
            site.size = (width, 1);
            library.sites.push(site);
        }
        library
    };
    assert_eq!(free(&named(&[1])), [(1, 3)]);
    assert!(verify(&input, &named(&[1])).unwrap().is_legal());
    let error = LegalizeError::DuplicateSite {
        site: "other".into(),
    };
    for widths in [[1, 2], [2, 1]] {
        let (blocker, movable) = (Placement::Fixed, Placement::Placed);
        for held in [blocker(at(0, 0, N)), movable(at(0, 0, N))] {
            let design = with(input.clone(), "held", |c| c.placement = held);
            let case = format!("other of widths {widths:?} under {held:?}");
            refused(&design, &named(&widths), &error, &case);
        }
    }

    // A repeated name that the design does not use is not read. Without
    // `held`, no component is a `B`, and nothing names the site `other`.
    let mut unused = input.clone();
    unused.components.remove(0);
    let mut twice = named(&[1, 2]);
    twice.macros.push(twice.macros[1].clone());
    assert_eq!(
        site_intervals(&unused, &twice),
        site_intervals(&unused, &unit)
    );
    let kept = legalize(&unused, &twice, &none).unwrap();
    assert_eq!(kept, legalize(&unused, &unit, &none).unwrap());
    assert_eq!(kept.design, unused);
    assert!(verify(&unused, &twice).unwrap().is_legal());
}

#[test]
fn cells_take_the_orientation_their_row_and_macro_allow() {
    let cells = ["plain0", "plain1", "plain2", "plain3", "only_n", "turned"];
    let models = ["W2", "W2", "W2", "W2", "ONLYN", "TURN"];
    let components = cells.iter().zip(models);
    let components = components.map(|(name, model)| component(name, model, Placement::Unplaced));
    let design = design((2000, 8000), rows(4, 10), components.collect());
    let wanted = targets(&[
        ("plain0", 0.0, 0.0),
        ("plain1", 0.0, 2000.0),
        ("plain2", 0.0, 4000.0),
        ("plain3", 0.0, 6000.0),
        // Without SYMMETRY the macro stays `N`, so it leaves the `FS` row.
        ("only_n", 1000.0, 2100.0),
        // R90 allows `S` but not `FS`: the mirror image that site symmetry
        // `Y` makes equivalent.
        ("turned", 1000.0, 5900.0),
    ]);
    let legal = legalize(&design, &library(), &wanted).unwrap().design;
    let expected = [
        ("plain0", at(0, 0, N)),
        ("plain1", at(0, 2000, FS)),
        ("plain2", at(0, 4000, N)),
        ("plain3", at(0, 6000, FS)),
        ("only_n", at(1000, 4000, N)),
        ("turned", at(1000, 6000, S)),
    ];
    for (name, position) in expected {
        assert_eq!(location(&legal, name), position, "{name}");
    }
    assert!(verify(&legal, &library()).unwrap().is_legal());
}

#[test]
fn a_placed_cell_without_a_target_moves_to_the_nearest_site() {
    let cells = vec![
        placed("near", "W2", 1130, 1700, N),
        placed("kept", "W1", 400, 2000, FS),
    ];
    let design = design((2000, 4000), rows(2, 10), cells);
    let legal = legalize(&design, &library(), &HashMap::new()).unwrap();
    assert_eq!(location(&legal.design, "near"), at(1200, 2000, FS));
    assert_eq!(location(&legal.design, "kept"), at(400, 2000, FS));
    assert_eq!(
        legal.stats.squared_displacement,
        70.0 * 70.0 + 300.0 * 300.0
    );
    assert_eq!(legal.stats.l1_displacement, 370.0);
}

/// A grid with one-DBU site dimensions for testing individual coordinate bits.
fn unit_grid(
    x: i64,
    y: i64,
    count: i64,
    row_count: usize,
    cells: Vec<Component>,
) -> (Design, Technology) {
    let tech = lef::parse(
        "UNITS DATABASE MICRONS 1000 ; END UNITS
        SITE unit CLASS CORE ; SIZE 0.001 BY 0.001 ; END unit
        MACRO W1 CLASS CORE ; SIZE 0.001 BY 0.001 ; SITE unit ; END W1 END LIBRARY",
    )
    .unwrap();
    let rows = (0..row_count)
        .map(|i| {
            let mut r = row(&format!("r{i}"), y + i as i64, count, N);
            r.origin.0 = x;
            r.repeat.as_mut().unwrap().step = Some((1, 0));
            r
        })
        .collect();
    let mut input = design((x + count, y + row_count as i64), rows, cells);
    input.die_area.as_mut().unwrap().points[0] = (x, y);
    (input, tech)
}

#[test]
fn immutable_footprints_may_touch_but_must_not_overlap() {
    let cells = vec![
        fixed("fixed", "W1", 0, 0, N),
        placed("u", "W1", 2, 0, N),
        component("cover", "W1", Placement::Cover(at(0, 0, N))),
    ];
    let (mut input, tech) = unit_grid(0, 0, 10, 1, cells);
    assert_eq!(
        legalize(&input, &tech, &Targets::new()),
        Err(LegalizeError::OverlappingObstacles {
            first: "fixed".into(),
            second: "cover".into(),
        })
    );
    input.components[2].placement = Placement::Cover(at(1, 0, N));
    let legal = legalize(&input, &tech, &Targets::new()).unwrap();
    assert_eq!(legal.design, input);
    assert!(verify(&legal.design, &tech).unwrap().is_legal());
}

#[test]
fn capacity_and_cluster_endpoints_fit_on_maximum_length_rows() {
    let last_site = i64::MAX - 1;
    let cells = vec![placed("u", "W1", last_site, 0, N)];
    let (input, tech) = unit_grid(0, 0, i64::MAX, 1, cells);
    let legal = legalize(&input, &tech, &Targets::new()).unwrap();
    assert_eq!(legal.design, input);
    assert_eq!(legal.stats.squared_displacement, 0.0);

    let cells = vec![placed("a", "W1", 0, 0, N), placed("b", "W1", 0, 0, N)];
    let (input, mut tech) = unit_grid(0, 0, i64::MAX, 2, cells);
    tech.macros[0].size = Some((1_i64 << 62, 1));
    let legal = legalize(&input, &tech, &Targets::new()).unwrap();
    assert_eq!(location(&legal.design, "a").location, (0, 0));
    assert_eq!(location(&legal.design, "b").location, (0, 1));
    assert!(verify(&legal.design, &tech).unwrap().is_legal());
}

#[test]
fn ordered_placements_and_costs_preserve_single_dbu_at_large_origins() {
    let origin = (1_i64 << 53) + 1;
    // Adjacent integer targets can map to the same f64. Reverse declaration
    // and name order so a rounded sort cannot silently exchange their sites.
    let cells = vec![
        placed("a", "W1", origin + 3, origin, N),
        placed("z", "W1", origin + 2, origin, N),
        placed("b", "W1", origin + 1, origin + 1, N),
    ];
    let (input, tech) = unit_grid(origin, origin, 10, 2, cells);
    let legal = legalize(&input, &tech, &Targets::new()).unwrap();
    assert_eq!(legal.design, input);
    assert_eq!(legal.stats.squared_displacement, 0.0);
    assert_eq!(legal.stats.l1_displacement, 0.0);

    // An explicit target just outside the grid is also measured relative to
    // the exact row origin. Both coordinates must move by one DBU.
    let wanted = targets(&[("b", (origin - 1) as f64, (origin - 1) as f64)]);
    let legal = legalize(&input, &tech, &wanted).unwrap();
    assert_eq!(location(&legal.design, "b").location, (origin, origin));
    assert_eq!(legal.stats.squared_displacement, 2.0);
    assert_eq!(legal.stats.l1_displacement, 2.0);
}

#[test]
fn ordered_placement_rounds_to_the_nearest_site_on_both_sides_of_a_tie() {
    let cells = vec![component("u", "W1", Placement::Unplaced)];
    let (input, tech) = unit_grid(-2, 0, 10, 1, cells);
    for tie in [-0.5_f64, 0.5] {
        for (target, expected) in [
            (tie.next_down(), tie.floor()),
            (tie, tie.ceil()),
            (tie.next_up(), tie.ceil()),
        ] {
            let legal = legalize(&input, &tech, &targets(&[("u", target, 0.0)])).unwrap();
            assert_eq!(location(&legal.design, "u").location, (expected as i64, 0));
            assert_eq!(legal.stats.l1_displacement, (expected - target).abs());
            assert_eq!(
                legal.stats.squared_displacement,
                exhaustive(&[1], &[target], -2, 8)
            );
        }
    }
}

#[test]
fn row_trials_charge_only_the_incremental_displacement() {
    let cells = vec![
        placed("a", "W2", -200_000_000, 0, N),
        placed("b", "W1", 0, 0, N),
        placed("c", "W2", 3, 0, N),
    ];
    let (mut input, mut tech) = unit_grid(0, 0, 4, 2, cells);
    input.rows[1].repeat.as_mut().unwrap().count = (1, 1);
    let mut wide = tech.macros[0].clone();
    wide.name = "W2".into();
    wide.size = Some((2, 1));
    tech.macros.push(wide);

    let legal = legalize(&input, &tech, &Targets::new()).unwrap();
    assert_eq!(location(&legal.design, "a").location, (0, 0));
    assert_eq!(location(&legal.design, "b").location, (0, 1));
    assert_eq!(location(&legal.design, "c").location, (2, 0));
    assert!(verify(&legal.design, &tech).unwrap().is_legal());
}

#[test]
fn adjacent_cells_preserve_the_side_of_a_half_site_tie() {
    let cells = vec![placed("a", "W1", 0, 0, N), placed("b", "W1", 1, 0, N)];
    let (input, tech) = unit_grid(-3, 0, 8, 1, cells);
    for (x, first) in [(0.5_f64.next_down(), -1), (0.5, 0), (0.5_f64.next_up(), 0)] {
        let wanted = targets(&[("a", -0.5, 0.0), ("b", x, 0.0)]);
        let legal = legalize(&input, &tech, &wanted).unwrap();
        assert_eq!(location(&legal.design, "a").location, (first, 0));
        assert_eq!(location(&legal.design, "b").location, (first + 1, 0));
        assert_eq!(
            legal.stats.squared_displacement,
            exhaustive(&[1, 1], &[-0.5, x], -3, 5)
        );
    }
}

/// Three rows of ten sites in a die that fits them. Cells share edges with
/// each other, with the fixed cell and with the die.
fn touching() -> Design {
    let cells = vec![
        fixed("fixed", "W2", 800, 0, N),
        placed("a", "W2", 400, 0, N),
        placed("b", "W1", 1200, 0, FN),
        placed("c", "W3", 0, 2000, FS),
        placed("d", "W4", 1200, 2000, S),
        placed("e", "W2", 0, 4000, N),
    ];
    design((2000, 6000), rows(3, 10), cells)
}

/// `design` with one component changed.
fn with(mut design: Design, name: &str, change: impl FnOnce(&mut Component)) -> Design {
    change(
        design
            .components
            .iter_mut()
            .find(|c| c.name == name)
            .unwrap(),
    );
    design
}

fn moved(design: Design, name: &str, position: Position) -> Design {
    with(design, name, |c| c.placement = Placement::Placed(position))
}

/// The violations as `(kind, component, other)`.
fn violations(design: &Design) -> Vec<(ViolationKind, String, Option<String>)> {
    let report = verify(design, &library()).unwrap();
    assert_eq!(report.violation_count as usize, report.violations.len());
    assert_eq!(report.is_legal(), report.violations.is_empty());
    let violations = report.violations.into_iter();
    violations.map(|v| (v.kind, v.component, v.other)).collect()
}

fn one(kind: ViolationKind, component: &str) -> Vec<(ViolationKind, String, Option<String>)> {
    vec![(kind, component.to_owned(), None)]
}

#[test]
fn the_verifier_accepts_shared_edges_and_names_each_defect() {
    use ViolationKind::*;
    audit(&touching());
    let report = verify(&touching(), &library()).unwrap();
    assert!(report.is_legal());
    assert_eq!(report.placed, 6);

    // Off the site grid, in x.
    let off_site = moved(touching(), "e", at(50, 4000, N));
    assert_eq!(violations(&off_site), one(OffSite, "e"));
    // Upside down in its row: the rails are swapped.
    for (name, y, orientation) in [("e", 4000, FS), ("e", 4000, S), ("c", 2000, N)] {
        let swapped = moved(touching(), name, at(0, y, orientation));
        assert_eq!(violations(&swapped), one(WrongOrientation, name));
    }
    // A quarter turn that happens to stay inside the row.
    let quarter = moved(touching(), "e", at(0, 4000, W));
    assert_eq!(violations(&quarter), one(WrongOrientation, "e"));
    // A mirror image that the macro does not allow, and its legal twin.
    let mut mirrored = touching();
    mirrored.components.push(placed("n", "ONLYN", 800, 4000, N));
    assert_eq!(violations(&mirrored), []);
    let mirrored = moved(mirrored, "n", at(800, 4000, FN));
    assert_eq!(violations(&mirrored), one(WrongOrientation, "n"));

    // Past the die, though still on a site of its row.
    let mut small_die = touching();
    small_die.die_area.as_mut().unwrap().points[1] = (1900, 6000);
    assert_eq!(violations(&small_die), one(OutsideDie, "d"));
    // Between rows, past the end of a row, and beyond every row.
    let between = moved(touching(), "e", at(800, 3900, N));
    assert_eq!(violations(&between), one(OutsideRow, "e"));
    let mut short_rows = touching();
    short_rows.rows[2] = row("row2", 4000, 8, N);
    let past_end = moved(short_rows.clone(), "e", at(1400, 4000, N));
    assert_eq!(violations(&past_end), one(OutsideRow, "e"));
    let beyond = moved(short_rows, "e", at(1600, 4000, N));
    assert_eq!(violations(&beyond), one(OutsideRow, "e"));
    // In a row of another site.
    let mut other_site = touching();
    other_site.die_area.as_mut().unwrap().points[1] = (2000, 10000);
    let mut tall = row("tall0", 6000, 10, N);
    tall.site = "tall".into();
    other_site.rows.push(tall);
    let other_site = moved(other_site, "e", at(0, 6000, N));
    assert_eq!(violations(&other_site), one(WrongSite, "e"));
    // Without a location.
    let unplaced = with(touching(), "e", |c| c.placement = Placement::Unplaced);
    assert_eq!(violations(&unplaced), one(Unplaced, "e"));

    // A cell on a cell, and a cell on the fixed cell. Each is on its sites.
    let on_cell = moved(touching(), "e", at(400, 0, N));
    let pair =
        |first: &str, second: &str| vec![(Overlap, first.to_owned(), Some(second.to_owned()))];
    assert_eq!(violations(&on_cell), pair("a", "e"));
    let on_fixed = moved(touching(), "a", at(600, 0, N));
    assert_eq!(violations(&on_fixed), pair("fixed", "a"));

    // A movable cell taller than its site cannot be verified.
    let mut tall_cell = touching();
    tall_cell.components.push(placed("t", "DOUBLE", 0, 4000, N));
    let error = LegalizeError::UnsupportedMultiHeight {
        component: "t".into(),
        model: "DOUBLE".into(),
    };
    assert_eq!(verify(&tall_cell, &library()), Err(error));
}

#[test]
fn the_verifier_lists_a_bounded_number_of_violations() {
    let cells =
        (0..MAX_VIOLATIONS + 44).map(|i| component(&format!("u{i}"), "W1", Placement::Unplaced));
    let design = design((2000, 4000), rows(2, 10), cells.collect());
    let report = verify(&design, &library()).unwrap();
    assert_eq!(report.violation_count as usize, MAX_VIOLATIONS + 44);
    assert_eq!(report.violations.len(), MAX_VIOLATIONS);
    assert_eq!(report.violations[MAX_VIOLATIONS - 1].component, "u255");
    assert_eq!(report.placed, 0);
    assert!(!report.is_legal());
}

#[test]
fn every_component_that_overlaps_another_is_named() {
    let library = library();
    let mut random = Lcg(11);
    let mut clean = 0;
    for case in 0..300 {
        // Cells on sites of four rows, under up to two blocks anywhere,
        // turned any way: off the site grid and across rows.
        let mut components = Vec::new();
        for name in ["ram0", "ram1"].into_iter().take(random.below(3) as usize) {
            let orientation = [N, S, W, Orientation::E, FN, FS, FE, Orientation::FW];
            let orientation = orientation[random.below(8) as usize];
            let (x, y) = (10 * random.below(100), 10 * random.below(300));
            components.push(fixed(name, "RAM", x, y, orientation));
        }
        for index in 0..random.below(16) {
            let model = ["W1", "W2", "W3", "W4"][random.below(4) as usize];
            let (site, row) = (random.below(26), random.below(4));
            let orientation = if row % 2 == 0 { N } else { FS };
            let cell = placed(
                &format!("u{index}"),
                model,
                site * SITE,
                row * ROW,
                orientation,
            );
            components.push(cell);
        }
        let design = design((6000, 8000), rows(4, 30), components);
        let boxes: Vec<[i64; 4]> = design.components.iter().map(footprint).collect();
        let mut expected = BTreeSet::new();
        for (a, first) in design.components.iter().enumerate() {
            for (b, second) in design.components.iter().enumerate().skip(a + 1) {
                if share_area(&boxes[a], &boxes[b]) {
                    expected.extend([first.name.as_str(), second.name.as_str()]);
                }
            }
        }
        let report = verify(&design, &library).unwrap();
        assert_eq!(report.violation_count as usize, report.violations.len());
        let mut named = BTreeSet::new();
        for violation in &report.violations {
            assert_eq!(violation.kind, ViolationKind::Overlap, "case {case}");
            let other = violation.other.as_deref().unwrap();
            let index = |name: &str| design.components.iter().position(|c| c.name == name);
            let (a, b) = (index(&violation.component).unwrap(), index(other).unwrap());
            assert!(a < b && share_area(&boxes[a], &boxes[b]), "case {case}");
            named.extend([violation.component.as_str(), other]);
        }
        assert_eq!(named, expected, "case {case}");
        clean += usize::from(expected.is_empty());
    }
    assert!((10..290).contains(&clean), "{clean} designs had no overlap");
}

#[test]
fn defects_are_typed_errors_and_leave_the_design_as_it_was() {
    use LegalizeError::*;
    let library = library();
    // Two rows of ten sites, and one unplaced cell `u` wanted at the origin.
    let base = |model: &str| {
        let cell = component("u", model, Placement::Unplaced);
        design((2000, 4000), rows(2, 10), vec![cell])
    };
    let origin = targets(&[("u", 0.0, 0.0)]);
    let of = |model: &str| (base(model), origin.clone());
    let named = |model: &str| ("u".to_owned(), model.to_owned());
    let mut cases: Vec<(&str, (Design, Targets), LegalizeError)> = Vec::new();

    let mut input = of("W1");
    input.0.scale = None;
    cases.push(("no units", input, MissingUnits));
    let mut input = of("W1");
    input.0.die_area = None;
    cases.push(("no die", input, MissingDieArea));
    let mut input = of("W1");
    input.0.die_area = Some(DieArea {
        points: vec![
            (0, 0),
            (0, 4000),
            (1000, 4000),
            (1000, 2000),
            (2000, 2000),
            (2000, 0),
        ],
    });
    cases.push(("an L-shaped die", input, UnsupportedDieArea));

    let mut input = of("W1");
    input.0.rows[1].site = "nope".into();
    let error = UnknownSite {
        row: "row1".into(),
        site: "nope".into(),
    };
    cases.push(("an unknown site", input, error));
    let unsupported = |row: &str, defect| UnsupportedRow {
        row: row.into(),
        defect,
    };
    let mut input = of("W1");
    input.0.rows[1].repeat.as_mut().unwrap().count = (1, 3);
    cases.push((
        "a vertical row",
        input,
        unsupported("row1", RowDefect::Vertical),
    ));
    let mut input = of("W1");
    input.0.rows[1].repeat.as_mut().unwrap().count = (0, 1);
    let error = unsupported("row1", RowDefect::InvalidCount);
    cases.push(("a row without sites", input, error));
    let mut input = of("W1");
    input.0.rows[0].repeat.as_mut().unwrap().step = Some((250, 0));
    let error = unsupported("row0", RowDefect::StepNotSiteWidth);
    cases.push(("a row with gaps", input, error));
    let mut input = of("W1");
    input.0.rows[1].orientation = W;
    cases.push((
        "a turned row",
        input,
        unsupported("row1", RowDefect::Rotated),
    ));
    let mut input = of("W1");
    input.0.rows.push(row("again", 2000, 4, FS));
    let error = unsupported("again", RowDefect::Overlapping);
    cases.push(("rows that overlap", input, error));

    let mut input = of("W1");
    input.0.components.push(fixed("u", "W1", 0, 0, N));
    let error = DuplicateComponent {
        component: "u".into(),
    };
    cases.push(("a repeated name", input, error));
    let (component, model) = named("MISSING");
    cases.push((
        "an unknown macro",
        of("MISSING"),
        UnknownMacro { component, model },
    ));
    let error = MissingSize {
        model: "NOSIZE".into(),
    };
    cases.push(("a macro without SIZE", of("NOSIZE"), error));
    let (component, model) = named("NOSITE");
    let error = MissingSite { component, model };
    assert_eq!(verify(&base("NOSITE"), &library), Err(error.clone()));
    cases.push(("a macro without SITE", of("NOSITE"), error));
    let (component, model) = named("DOUBLE");
    let error = UnsupportedMultiHeight { component, model };
    assert_eq!(verify(&base("DOUBLE"), &library), Err(error.clone()));
    cases.push(("a movable cell two rows high", of("DOUBLE"), error));
    let (component, model) = named("ODD");
    let error = IncompatibleSite { component, model };
    assert_eq!(verify(&base("ODD"), &library), Err(error.clone()));
    cases.push(("a width between sites", of("ODD"), error));
    let (component, model) = named("HIGH");
    let error = IncompatibleSite { component, model };
    cases.push(("a site without rows", of("HIGH"), error));
    let mut input = of("ONLYN");
    input.0.rows[0].orientation = FS;
    let (component, model) = named("ONLYN");
    let error = IncompatibleOrientation { component, model };
    cases.push(("no row for the orientation", input, error));

    let mut input = of("W1");
    input.0.components.push(fixed("held", "W1", 0, 2000, FS));
    input
        .1
        .extend(targets(&[("held", 0.0, 0.0), ("ghost", 0.0, 0.0)]));
    let error = UnknownTarget {
        component: "ghost".into(),
    };
    cases.push(("targets for nothing movable", input, error));
    let error = MissingTarget {
        component: "u".into(),
    };
    cases.push(("no target", (base("W1"), HashMap::new()), error));
    for x in [f64::NAN, f64::INFINITY, 1e19] {
        let error = InvalidTarget {
            component: "u".into(),
        };
        cases.push((
            "a target off the number line",
            (base("W1"), targets(&[("u", x, 0.0)])),
            error,
        ));
    }

    // Six cells of four sites need 24 of the 20 sites.
    let wide = (0..6).map(|i| placed(&format!("w{i}"), "W4", 0, 0, N));
    let input = design((2000, 4000), rows(2, 10), wide.collect());
    let error = InsufficientCapacity {
        site: "unit".into(),
        required: 24,
        available: 20,
    };
    cases.push(("too many cells", (input, HashMap::new()), error));
    // Four sites are free, two on each side of the fixed cell.
    let split = vec![fixed("held", "W2", 400, 0, N), placed("w", "W4", 0, 0, N)];
    let input = design((1200, 2000), rows(1, 6), split);
    let error = Unassigned {
        component: "w".into(),
    };
    cases.push(("free sites too scattered", (input, HashMap::new()), error));

    for (case, (design, wanted), expected) in cases {
        let before = design.clone();
        assert_eq!(
            legalize(&design, &library, &wanted),
            Err(expected.clone()),
            "{case}"
        );
        assert_eq!(design, before, "{case}");
        assert!(!expected.to_string().is_empty());
    }

    // A dimension that falls between DEF units, and a site without area.
    let half_unit = "UNITS DATABASE MICRONS 2000 ; END UNITS
        SITE unit CLASS CORE ; SIZE 0.2005 BY 2 ; END unit
        MACRO W1 SIZE 0.2 BY 2 ; SITE unit ; END W1 END LIBRARY";
    let (design, wanted) = of("W1");
    let error = InexactScale {
        subject: "unit".into(),
    };
    let half_unit = lef::parse(half_unit).unwrap();
    assert_eq!(legalize(&design, &half_unit, &wanted), Err(error.clone()));
    assert_eq!(verify(&design, &half_unit), Err(error.clone()));
    assert_eq!(site_intervals(&design, &half_unit), Err(error));
    let mut flat = library.clone();
    flat.sites[0].size.0 = 0;
    let error = EmptySite {
        site: "unit".into(),
    };
    assert_eq!(legalize(&design, &flat, &wanted), Err(error));
}

/// A dimension that converts exactly, but beyond the signed 64-bit range,
/// overflows: it is not a value between DEF units.
#[test]
fn an_exact_dimension_beyond_the_signed_range_overflows() {
    // 2^62 LEF DBU at 100 per micron is 200 times as many DEF DBU at 20000
    // per micron, more than a `Dbu` holds. The design has no row, since a
    // row's step would have to change with the scale too.
    let mut wide = library();
    wide.scale = DbuScale::new(100).unwrap();
    let macro_ = wide
        .macros
        .iter_mut()
        .find(|macro_| macro_.name == "W1")
        .unwrap();
    macro_.size = Some((1 << 62, 200));
    let cell = component("u", "W1", Placement::Unplaced);
    let mut design = design((2000, 4000), Vec::new(), vec![cell]);
    design.scale = Some(DbuScale::new(20000).unwrap());
    let wanted = targets(&[("u", 0.0, 0.0)]);
    let error = LegalizeError::Overflow {
        subject: "W1".into(),
    };
    assert_eq!(legalize(&design, &wide, &wanted), Err(error.clone()));
    assert_eq!(verify(&design, &wide), Err(error.clone()));
    assert_eq!(site_intervals(&design, &wide), Err(error.clone()));
    assert_eq!(keep_outs(&design, &wide), Err(error));
}

/// A placement blockage of `limit` over one rectangle.
fn blockage(limit: Option<PlacementLimit>, rect: [(i64, i64); 2]) -> Blockage {
    Blockage::Placement(PlacementBlockage {
        limit,
        pushdown: false,
        component: None,
        rects: vec![rect],
    })
}

fn rect(x0: i64, y0: i64, x1: i64, y1: i64) -> Rect {
    Rect { x0, y0, x1, y1 }
}

/// A `HALO` of the four margins, hard or soft.
fn halo(soft: bool, left: i64, bottom: i64, right: i64, top: i64) -> Halo {
    Halo {
        soft,
        left,
        bottom,
        right,
        top,
    }
}

/// Four rows of forty sites under a die that fits them, with two fixed
/// `RAM`s, a fixed cell, three blockages and two halos:
///
/// ```text
///             0        5        10       15       20       25       30       35
/// row 3 (FS): .  .  .  .  .  .  .  .  .  .  .  .  .  .  .  .  .  B  R  R  R  R  R  .  .  .
/// row 2 (N):  A  A  A  A  A  A  A  A  A  A  A  A  A  A  A  A  .  .  .  .  R  R  R  R  .  .  .
/// row 1 (FS): A  A  A  A  A  A  A  A  A  A  A  A  A  A  A  A  .  .  .  .  R  R  R  R  .  .  .
/// row 0 (N):  A  A  A  A  A  A  A  A  A  A  A  A  A  A  A  A  .  T  T  .  .  .  C  C  C  C  C  C  C  C  .  .
/// ```
///
/// `A` is `ram2`, [0, 3100] by [0, 5000], `R` is `ram`, [4000, 7100] by
/// [3000, 8000], `T` the cell `tap` and `C` the two hard blockages, [6100,
/// 7100] and [6500, 7500] by [0, 1000], which overlap each other and clip
/// the lower half of row 0, touching sites 30 and 37 in part. The soft
/// blockage is [3400, 5000] by [6000, 8000], under `ram` and its halo.
/// The halo of `ram2` is (1000, 100, 500, 600), soft: [-1000, -100] by
/// [3600, 5600], which reaches over `tap`. The halo of `ram` is (500, 300,
/// 200, 400), hard: [3500, 2700] by [7300, 8400]; the two halos overlap
/// over sites 17 and 18 of rows 1 and 2.
fn keep_out_design() -> Design {
    let mut design = design(
        (8000, 8000),
        rows(4, 40),
        vec![
            placed("u0", "W1", 6200, 0, N),
            placed("u1", "W1", 1800, 2000, FS),
            component("u2", "W2", Placement::Unplaced),
            component("ram2", "RAM", Placement::Fixed(at(0, 0, N))),
            fixed("tap", "W2", 3400, 0, N),
            component("ram", "RAM", Placement::Fixed(at(4000, 3000, N))),
        ],
    );
    design.components[3].options.halo = Some(halo(true, 1000, 100, 500, 600));
    design.components[5].options.halo = Some(halo(false, 500, 300, 200, 400));
    design.blockages = vec![
        blockage(None, [(6100, 0), (7100, 1000)]),
        blockage(Some(PlacementLimit::Soft), [(3400, 6000), (5000, 8000)]),
        blockage(None, [(6500, 0), (7500, 1000)]),
    ];
    design
}

#[test]
fn keep_outs_take_sites_that_are_hand_counted() {
    let library = library();
    let design = keep_out_design();
    let found = keep_outs(&design, &library).unwrap();
    assert_eq!(
        found.items,
        [
            KeepOut {
                rect: rect(6100, 0, 7100, 1000),
                soft: false,
                halo: None,
            },
            KeepOut {
                rect: rect(3400, 6000, 5000, 8000),
                soft: true,
                halo: None,
            },
            KeepOut {
                rect: rect(6500, 0, 7500, 1000),
                soft: false,
                halo: None,
            },
            KeepOut {
                rect: rect(-1000, -100, 3600, 5600),
                soft: true,
                halo: Some("ram2".into()),
            },
            KeepOut {
                rect: rect(3500, 2700, 7300, 8400),
                soft: false,
                halo: Some("ram".into()),
            },
        ]
    );

    // Free sites before the keep-outs: 22, 8, 8 and 24; after: 13, 3, 3
    // and 20. Row 0 loses site 16 to the halo of `ram2` and 30 to 37 to
    // the two blockages together, each of which alone takes six; rows 1
    // and 2 lose 16 to 19, where the two halos meet over sites 17 and 18,
    // and 36; row 3 loses 17 to 19, under the soft blockage and the halo
    // of `ram` alike, and 36. The halos alone remove 1 + 5 + 5 + 4 sites
    // and the blockages alone 8 + 0 + 0 + 3; three of the sites of row 3
    // are in both sums and once in the total.
    let site_area = |sites: i128| sites * 200 * 2000;
    assert_eq!(found.removed_area, site_area(23));
    assert_eq!(found.halo_area, site_area(15));
    assert_eq!(found.blockage_area, site_area(11));
    assert_eq!(found.overlapping, 2, "u0 is in the blockage, u1 in a halo");
    assert_eq!(
        runs(&site_intervals(&design, &library).unwrap()),
        [
            (0, 19, 11),
            (0, 38, 2),
            (1, 37, 3),
            (2, 37, 3),
            (3, 0, 17),
            (3, 37, 3)
        ]
    );

    // A cell in an exclusion moves out; `u2`, wanted in the halo of `ram`,
    // takes the sites before it. The halos meet over the footprints of
    // nothing: `ram2`'s reaches over `tap` and both are legal.
    let legal = legalize(&design, &library, &targets(&[("u2", 3500.0, 6000.0)])).unwrap();
    assert_eq!(location(&legal.design, "u0"), at(5800, 0, N));
    assert_eq!(location(&legal.design, "u1"), at(3800, 0, N));
    assert_eq!(location(&legal.design, "u2"), at(3000, 6000, FS));
    assert_eq!(legal.stats.intervals, 6);
    audit(&legal.design);
    let report = verify(&legal.design, &library).unwrap();
    assert_eq!(report.violations, []);
    let after = keep_outs(&legal.design, &library).unwrap();
    assert_eq!((after.overlapping, after.items), (0, found.items));
    let written = def::write(&legal.design).unwrap();
    assert_eq!(&def::parse(&written).unwrap(), &legal.design);
    let read = def::parse(&written).unwrap();
    assert_eq!(read.blockages, design.blockages);
    assert_eq!(read.components[3].options, design.components[3].options);

    // Without the keep-outs the same design has other free sites: the
    // intervals join up around them.
    let mut plain = design.clone();
    plain.blockages.clear();
    for component in &mut plain.components {
        component.options.halo = None;
    }
    assert_eq!(
        runs(&site_intervals(&plain, &library).unwrap()),
        [
            (0, 16, 1),
            (0, 19, 21),
            (1, 16, 4),
            (1, 36, 4),
            (2, 16, 4),
            (2, 36, 4),
            (3, 0, 20),
            (3, 36, 4)
        ]
    );
    assert_eq!(
        keep_outs(&plain, &library).unwrap(),
        KeepOuts {
            items: Vec::new(),
            removed_area: 0,
            blockage_area: 0,
            halo_area: 0,
            overlapping: 0,
        }
    );
}

/// The free runs of each row as `(row, first site, sites)`.
fn runs(intervals: &[SiteInterval]) -> Vec<(usize, i64, i64)> {
    intervals
        .iter()
        .map(|run| (run.row, run.x / SITE, run.sites))
        .collect()
}

#[test]
fn exclusions_reduce_capacity_and_the_diagnostic_repeats() {
    let library = library();
    let none = Targets::new();
    // Nine cells on a row of ten sites fit; with the first eight sites
    // blocked they do not, and twice over.
    let cells: Vec<Component> = (0..9)
        .map(|i| placed(&format!("u{i}"), "W1", i * 200, 0, N))
        .collect();
    let mut blocked = design((2000, ROW), rows(1, 10), cells);
    blocked.blockages = vec![blockage(None, [(-100, -100), (1600, 500)])];
    let error = LegalizeError::InsufficientCapacity {
        site: "unit".into(),
        required: 9,
        available: 2,
    };
    for _ in 0..2 {
        assert_eq!(legalize(&blocked, &library, &none), Err(error.clone()));
    }
    assert_eq!(
        site_intervals(&blocked, &library)
            .unwrap()
            .iter()
            .map(|run| run.sites)
            .sum::<i64>(),
        2
    );
    // A soft blockage, or a halo, removes the same sites.
    blocked.blockages[0] = blockage(Some(PlacementLimit::Soft), [(-100, -100), (1600, 500)]);
    assert_eq!(legalize(&blocked, &library, &none), Err(error.clone()));
    blocked.blockages.clear();
    blocked
        .components
        .insert(0, component("held", "W1", Placement::Fixed(at(0, 0, N))));
    blocked.components[0].options.halo = Some(halo(true, 0, 0, 1200, 0));
    assert_eq!(
        legalize(&blocked, &library, &none),
        Err(LegalizeError::InsufficientCapacity {
            site: "unit".into(),
            required: 9,
            available: 3,
        })
    );
    // Without the exclusions the cells fit, and the halo is kept out.
    let mut plain = blocked.clone();
    plain.components[0].options.halo = None;
    assert!(legalize(&plain, &library, &none).is_ok());
}

#[test]
fn the_verifier_names_a_cell_in_each_kind_of_keep_out() {
    let library = library();
    // One row of fourteen sites. A hard and a soft blockage each cover two
    // sites with a cell on them, and a third blockage reaches into both.
    // `m1` and `m2` are fixed cells whose halos, hard and soft, cover the
    // two sites right of them; `e` touches the soft halo and is legal.
    let cells = vec![
        placed("a", "W2", 0, 0, N),
        placed("b", "W2", 400, 0, N),
        placed("c", "W2", 1200, 0, N),
        placed("d", "W1", 2200, 0, N),
        placed("e", "W2", 2400, 0, N),
        component("m1", "W2", Placement::Fixed(at(800, 0, N))),
        component("m2", "W2", Placement::Fixed(at(1600, 0, N))),
    ];
    let mut layout = design((2800, ROW), rows(1, 14), cells);
    layout.blockages = vec![
        blockage(None, [(0, 0), (400, 2000)]),
        blockage(Some(PlacementLimit::Soft), [(400, 0), (800, 2000)]),
        blockage(None, [(200, 0), (600, 2000)]),
    ];
    layout.components[5].options.halo = Some(halo(false, 0, 0, 400, 0));
    layout.components[6].options.halo = Some(halo(true, 0, 0, 400, 0));
    let (hard, soft) = (ViolationKind::KeepOut, ViolationKind::KeepOut);
    assert_eq!(
        violations(&layout),
        [
            (hard, "a".into(), None),
            (hard, "a".into(), None),
            (soft, "b".into(), None),
            (soft, "b".into(), None),
            (hard, "c".into(), Some("m1".into())),
            (soft, "d".into(), Some("m2".into())),
        ]
    );
    assert_eq!(keep_outs(&layout, &library).unwrap().overlapping, 4);
    // No other violation: every cell is on its sites and overlaps nothing.
    assert_eq!(verify(&layout, &library).unwrap().violation_count, 6);
    // A cell that only touches a keep-out is legal, and one DBU inside it
    // is not.
    let of_e = |x: i64| {
        violations(&moved(layout.clone(), "e", at(x, 0, N)))
            .into_iter()
            .filter(|v| v.1 == "e")
            .collect::<Vec<_>>()
    };
    assert_eq!(of_e(2400), []);
    assert_eq!(
        of_e(2399),
        [
            (soft, "e".into(), Some("m2".into())),
            (ViolationKind::OffSite, "e".into(), None)
        ]
    );

    // A fixed component inside a keep-out is legal; a placed one is not.
    let row = |cells: Vec<Component>, blockages: Vec<Blockage>| {
        let mut row = design((2000, ROW), rows(1, 10), cells);
        row.blockages = blockages;
        row
    };
    let whole = vec![blockage(None, [(0, 0), (2000, 2000)])];
    let under = row(vec![fixed("held", "W2", 400, 0, N)], whole.clone());
    assert_eq!(violations(&under), []);
    assert_eq!(keep_outs(&under, &library).unwrap().overlapping, 0);
    let inside = row(vec![placed("held", "W2", 400, 0, N)], whole);
    assert_eq!(violations(&inside), one(ViolationKind::KeepOut, "held"));
    assert_eq!(keep_outs(&inside, &library).unwrap().overlapping, 1);
}

#[test]
fn halos_follow_the_orientation_of_their_component() {
    let library = library();
    // `RAM` has its ORIGIN at (300, 100) in DEF units, which moves its
    // pins and not its box: the footprint is [2000, 3000] to [5100, 8000]
    // or, turned, to [7000, 6100]. The margins (100, 200, 300, 400) follow
    // the orientation: the expected boxes come from the table of
    // `halo_rect`, which OpenROAD confirms below.
    let expected = [
        (N, [1900, 2800, 5400, 8400]),
        (S, [1700, 2600, 5200, 8200]),
        (W, [1600, 2900, 7200, 6400]),
        (Orientation::E, [1800, 2700, 7400, 6200]),
        (FN, [1700, 2800, 5200, 8400]),
        (FS, [1900, 2600, 5400, 8200]),
        (Orientation::FW, [1800, 2900, 7400, 6400]),
        (FE, [1600, 2700, 7200, 6200]),
    ];
    let cell = vec![component("u", "W1", Placement::Unplaced)];
    for (orientation, [x0, y0, x1, y1]) in expected {
        for status in [Placement::Fixed, Placement::Cover] {
            let mut design = design((10_000, 10_000), rows(5, 50), cell.clone());
            design
                .components
                .push(component("ram", "RAM", status(at(2000, 3000, orientation))));
            design.components[1].options.halo = Some(halo(true, 100, 200, 300, 400));
            let found = keep_outs(&design, &library).unwrap();
            assert_eq!(
                found.items,
                [KeepOut {
                    rect: rect(x0, y0, x1, y1),
                    soft: true,
                    halo: Some("ram".into()),
                }],
                "{orientation:?} {status:?}"
            );
        }
    }
}

/// Writes the halo probe for OpenROAD and compares the halo it reports
/// around each orientation with the legalizer's.
#[test]
fn openroad_agrees_on_the_halo_of_every_orientation() {
    if Command::new("openroad").arg("-version").output().is_err() {
        eprintln!("openroad is not installed; the oracle check is skipped");
        return;
    }
    let directory =
        std::env::temp_dir().join(format!("ariadne-legalize-test-{}", std::process::id()));
    std::fs::create_dir_all(&directory).unwrap();
    let lef_text = "VERSION 5.8 ; UNITS DATABASE MICRONS 1000 ; END UNITS\n\
                    SITE unit CLASS CORE ; SIZE 0.2 BY 2 ; END unit\n\
                    MACRO blk CLASS BLOCK ; ORIGIN 0.3 0.1 ; SIZE 3.1 BY 5 ; END blk\nEND LIBRARY\n";
    let mut instances = String::new();
    for spelled in ["N", "S", "W", "E", "FN", "FS", "FW", "FE"] {
        instances.push_str(&format!(
            "    - m_{spelled} blk + FIXED ( 2000 3000 ) {spelled} + HALO 100 200 300 400 ;\n"
        ));
    }
    let probe = format!(
        "VERSION 5.8 ; DESIGN probe ; UNITS DISTANCE MICRONS 1000 ;\n\
         DIEAREA ( 0 0 ) ( 20000 20000 ) ;\nCOMPONENTS 8 ;\n{instances}END COMPONENTS\nEND DESIGN\n"
    );
    let _ = std::fs::write(directory.join("probe.lef"), lef_text);
    let _ = std::fs::write(directory.join("probe.def"), &probe);
    let script = "read_lef probe.lef\nread_def probe.def\n\
        set block [ord::get_db_block]\n\
        foreach inst [$block getInsts] { set b [$inst getBBox]; set h [$inst getTransformedHalo]; puts \"ARIADNE [$inst getName] [$b xMin] [$b yMin] [$b xMax] [$b yMax] [$h xMin] [$h yMin] [$h xMax] [$h yMax]\" }\n";
    let _ = std::fs::write(directory.join("probe.tcl"), script);
    let run = Command::new("openroad")
        .args(["-no_init", "-exit", "probe.tcl"])
        .current_dir(&directory)
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
    let _ = std::fs::remove_dir_all(&directory);
    assert!(run.status.success(), "{text}");
    assert!(
        !text.contains("[WARNING") && !text.contains("[ERROR"),
        "{text}"
    );

    let library = lef::parse(lef_text).unwrap();
    let design = def::parse(&probe).unwrap();
    let found = keep_outs(&design, &library).unwrap();
    assert_eq!(found.items.len(), 8);
    let mut checked = 0;
    for line in text.lines().filter(|line| line.starts_with("ARIADNE ")) {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let numbers: Vec<i64> = fields[2..].iter().map(|f| f.parse().unwrap()).collect();
        let [x0, y0, x1, y1] = numbers[..4].try_into().unwrap();
        let [l, b, r, t] = numbers[4..].try_into().unwrap();
        let keep_out = &found.items[checked];
        assert_eq!(keep_out.halo.as_deref(), Some(fields[1]));
        assert_eq!(
            keep_out.rect,
            rect(x0 - l, y0 - b, x1 + r, y1 + t),
            "{line}"
        );
        checked += 1;
    }
    assert_eq!(checked, 8, "{text}");
}

#[test]
fn unsupported_keep_outs_are_typed_errors_for_every_entry_point() {
    use LegalizeError::*;
    let library = library();
    let cells = vec![placed("u", "W1", 600, 0, N), fixed("held", "W2", 0, 0, N)];
    let base = |blockages: Vec<Blockage>, halo: Option<(usize, Halo)>| {
        let mut design = design((2000, ROW), rows(1, 10), cells.clone());
        design.blockages = blockages;
        if let Some((index, halo)) = halo {
            design.components[index].options.halo = Some(halo);
        }
        design
    };
    let refused = |design: &Design, error: &LegalizeError| {
        let each = [error.clone(), error.clone(), error.clone()];
        assert_eq!(refusals(design, &library), each, "{error}");
        assert_eq!(keep_outs(design, &library).as_ref(), Err(error), "{error}");
        assert!(!error.to_string().is_empty());
    };
    let option = |blockage, option| UnsupportedBlockageOption { blockage, option };

    // A layer blockage is not a keep-out and counts in the index. A
    // partial blockage is a cap and no refusal; with `+ PUSHDOWN` it is
    // refused like any other blockage.
    let layer =
        "- LAYER m1 RECT ( 0 0 ) ( 1 1 ) ; - PLACEMENT + PARTIAL 50 + PUSHDOWN RECT ( 0 0 ) ( 400 2000 ) ;";
    refused(
        &base(
            def::parse(&format!(
                "DESIGN d ; UNITS DISTANCE MICRONS 1000 ; BLOCKAGES 2 ; {layer} END BLOCKAGES END DESIGN"
            ))
            .unwrap()
            .blockages,
            None,
        ),
        &option(1, BlockageOption::Pushdown),
    );
    // Bound to a component as well.
    let mut bound = blockage(
        Some(PlacementLimit::Partial("50".into())),
        [(0, 0), (400, 2000)],
    );
    if let Blockage::Placement(blockage) = &mut bound {
        blockage.component = Some("u".into());
    }
    refused(
        &base(vec![bound], None),
        &option(0, BlockageOption::Component),
    );
    for (modifier, kind) in [
        ("PUSHDOWN", BlockageOption::Pushdown),
        ("COMPONENT u", BlockageOption::Component),
    ] {
        let text = format!(
            "DESIGN d ; UNITS DISTANCE MICRONS 1000 ; BLOCKAGES 1 ; - PLACEMENT + {modifier} RECT ( 0 0 ) ( 400 2000 ) ; END BLOCKAGES END DESIGN"
        );
        refused(
            &base(def::parse(&text).unwrap().blockages, None),
            &option(0, kind),
        );
    }
    // Both at once: the first is named.
    let mut pushdown = blockage(None, [(0, 0), (400, 2000)]);
    if let Blockage::Placement(blockage) = &mut pushdown {
        blockage.pushdown = true;
        blockage.component = Some("u".into());
    }
    refused(
        &base(vec![pushdown], None),
        &option(0, BlockageOption::Pushdown),
    );

    // A halo on a movable component, placed or not; the same halo on the
    // fixed one is read.
    for status in [Placement::Placed(at(600, 0, N)), Placement::Unplaced] {
        let mut design = base(Vec::new(), Some((0, halo(false, 1, 1, 1, 1))));
        design.components[0].placement = status;
        refused(
            &design,
            &UnsupportedHalo {
                component: "u".into(),
            },
        );
    }
    let held = base(Vec::new(), Some((1, halo(false, 1, 1, 1, 1))));
    assert_eq!(keep_outs(&held, &library).unwrap().items.len(), 1);
    // A negative margin.
    refused(
        &base(Vec::new(), Some((1, halo(false, -1, 1, 1, 1)))),
        &NegativeHalo {
            component: "held".into(),
        },
    );
    // A margin that leaves the signed range.
    let far = design((2000, ROW), rows(1, 10), vec![fixed("far", "W1", 0, 0, N)]);
    let mut far = with(far, "far", |c| {
        c.placement = Placement::Fixed(at(i64::MIN, 0, N))
    });
    far.components[0].options.halo = Some(halo(false, 1, 0, 0, 0));
    assert_eq!(
        keep_outs(&far, &library),
        Err(Overflow {
            subject: "far".into()
        })
    );
    assert_eq!(
        site_intervals(&far, &library),
        Err(Overflow {
            subject: "far".into()
        })
    );
}

/// The `PARTIAL` cap of `density` over the four sites 2 to 5 of a row of
/// ten, as [`rect`]: its capacity is half of the four sites it covers.
fn partial(density: &str) -> Blockage {
    blockage(
        Some(PlacementLimit::Partial(density.into())),
        [(2 * SITE, 0), (6 * SITE, ROW)],
    )
}

/// The area of the placed movable footprints of `design` inside `region`,
/// from the footprints alone: each clipped to the rectangle.
fn area_inside(design: &Design, region: Rect) -> i128 {
    design
        .components
        .iter()
        .filter(|c| matches!(c.placement, Placement::Placed(_)))
        .map(footprint)
        .map(|[x0, y0, x1, y1]| {
            i128::from((x1.min(region.x1) - x0.max(region.x0)).max(0))
                * i128::from((y1.min(region.y1) - y0.max(region.y0)).max(0))
        })
        .sum()
}

#[test]
fn partial_blockages_cap_the_area_inside_them() {
    let library = library();
    let site_area = |sites: i128| sites * 200 * 2000;
    let cells = |count: usize| -> Vec<Component> {
        (0..count)
            .map(|i| placed(&format!("u{i}"), "W1", (2 + i as i64) * SITE, 0, N))
            .collect()
    };
    let layout = |blockages: Vec<Blockage>, cells: Vec<Component>| {
        let mut design = design((10 * SITE, ROW), rows(1, 10), cells);
        design.blockages = blockages;
        design
    };
    // A row of ten sites; the rectangle covers sites 2 to 5 and half of
    // their area is the capacity: two sites, the rest of the row unchanged.
    let half = layout(vec![partial("50")], Vec::new());
    let region = rect(400, 0, 1200, 2000);
    let occupancy = |occupied: i128| {
        vec![PartialOccupancy {
            blockage: 0,
            nth: 0,
            rect: region,
            max_density: "50".into(),
            usable_area: site_area(4),
            capacity: site_area(2),
            occupied_area: occupied,
        }]
    };
    assert_eq!(partial_occupancy(&half, &library).unwrap(), occupancy(0));
    assert_eq!(
        runs(&site_intervals(&half, &library).unwrap()),
        [(0, 0, 10)],
        "the capped sites stay free"
    );
    assert_eq!(partial_occupancy(&half, &library).unwrap()[0].excess(), 0);
    let owned = owned_site_intervals(&half, &library).unwrap();
    assert_eq!(owned.len(), 1);
    assert_eq!((owned[0].interval.x, owned[0].interval.sites), (0, 10));

    // Four cells wanted on the four sites: only two sites inside may be
    // taken, so the first three move left by one, putting one of them
    // outside, and the last goes past the rectangle. The squared cost is
    // four sites, against eight for keeping two cells where they are.
    let four = layout(vec![partial("50")], cells(4));
    let legal = legalize(&four, &library, &Targets::new()).unwrap();
    for (name, x) in [("u0", 200), ("u1", 400), ("u2", 600), ("u3", 1200)] {
        assert_eq!(location(&legal.design, name).location.0, x, "{name}");
    }
    audit(&legal.design);
    assert!(verify(&legal.design, &library).unwrap().is_legal());
    let found = partial_occupancy(&legal.design, &library).unwrap();
    assert_eq!(found, occupancy(site_area(2)));
    assert_eq!(area_inside(&legal.design, region), site_area(2));
    assert_eq!((found[0].excess(), found[0].is_exceeded()), (0, false));

    // Three hand-placed cells inside exceed the cap: each of them is one
    // violation naming the blockage and its rectangle, in declaration
    // order, and nothing else is wrong with the row.
    let over = layout(vec![partial("50")], cells(3));
    assert_eq!(area_inside(&over, region), site_area(3));
    let found = partial_occupancy(&over, &library).unwrap();
    assert_eq!(found[0].occupied_area, site_area(3));
    assert_eq!(
        (found[0].excess(), found[0].is_exceeded()),
        (site_area(1), true)
    );
    let report = verify(&over, &library).unwrap();
    assert_eq!(
        violations(&over),
        [
            (
                ViolationKind::PartialDensity,
                "u0".into(),
                Some("blockage 0 rect 0".into())
            ),
            (
                ViolationKind::PartialDensity,
                "u1".into(),
                Some("blockage 0 rect 0".into())
            ),
            (
                ViolationKind::PartialDensity,
                "u2".into(),
                Some("blockage 0 rect 0".into())
            ),
        ]
    );
    assert!(!report.is_legal());

    // A two-site cell that straddles the boundary counts for the site it
    // has inside only: with one cell inside it reaches the cap exactly and
    // is legal; one DBU further in, it is not on its site and exceeds it.
    let straddle = layout(
        vec![partial("50")],
        vec![placed("a", "W1", 400, 0, N), placed("b", "W2", 1000, 0, N)],
    );
    assert_eq!(area_inside(&straddle, region), site_area(2));
    let found = partial_occupancy(&straddle, &library).unwrap();
    assert_eq!(found[0].occupied_area, site_area(2));
    assert!(verify(&straddle, &library).unwrap().is_legal());
    let legal = legalize(&straddle, &library, &Targets::new()).unwrap();
    assert_eq!(legal.design.components, straddle.components);
    let mut nudge = straddle.clone();
    nudge.components[1].placement = Placement::Placed(at(999, 0, N));
    assert_eq!(
        partial_occupancy(&nudge, &library).unwrap()[0].occupied_area,
        site_area(2) + 2000
    );
    assert_eq!(
        violations(&nudge)
            .into_iter()
            .filter(|v| v.0 == ViolationKind::PartialDensity)
            .collect::<Vec<_>>(),
        [
            (
                ViolationKind::PartialDensity,
                "a".into(),
                Some("blockage 0 rect 0".into())
            ),
            (
                ViolationKind::PartialDensity,
                "b".into(),
                Some("blockage 0 rect 0".into())
            ),
        ]
    );

    // At 0 percent nothing fits: a cell wanted inside moves out, and one
    // left there violates the cap with any area inside. At 100 percent the
    // capacity is the usable area, nothing is cut, and the four cells stay.
    let zero = layout(vec![partial("0")], vec![placed("u0", "W1", 400, 0, N)]);
    assert_eq!(partial_occupancy(&zero, &library).unwrap()[0].capacity, 0);
    let legal = legalize(&zero, &library, &Targets::new()).unwrap();
    assert_eq!(location(&legal.design, "u0").location.0, 200);
    assert!(verify(&legal.design, &library).unwrap().is_legal());
    assert_eq!(
        violations(&zero),
        [(
            ViolationKind::PartialDensity,
            "u0".into(),
            Some("blockage 0 rect 0".into())
        )]
    );
    let full = layout(vec![partial("100")], cells(4));
    let found = partial_occupancy(&full, &library).unwrap();
    assert_eq!(
        (
            found[0].usable_area,
            found[0].capacity,
            found[0].occupied_area
        ),
        (site_area(4), site_area(4), site_area(4))
    );
    assert_eq!(
        runs(&site_intervals(&full, &library).unwrap()),
        [(0, 0, 10)]
    );
    let carved: Vec<(i64, i64)> = owned_site_intervals(&full, &library)
        .unwrap()
        .iter()
        .map(|piece| (piece.interval.x / SITE, piece.interval.sites))
        .collect();
    assert_eq!(carved, [(0, 10)]);
    let legal = legalize(&full, &library, &Targets::new()).unwrap();
    for (index, component) in legal.design.components.iter().enumerate() {
        assert_eq!(
            location(&legal.design, &component.name).location.0,
            (2 + index as i64) * SITE
        );
    }
    assert!(verify(&full, &library).unwrap().is_legal());

    // A rectangle off the site grid: site 2 and site 6 each share 100 DBU
    // with it, the three between lie whole inside, and a cell is charged
    // what its own sites share. The usable area and the cap are the same
    // half of the rectangle's width over the row.
    let skewed = layout(
        vec![blockage(
            Some(PlacementLimit::Partial("50".into())),
            [(500, 0), (1300, ROW)],
        )],
        Vec::new(),
    );
    assert_eq!(
        partial_occupancy(&skewed, &library).unwrap()[0],
        PartialOccupancy {
            blockage: 0,
            nth: 0,
            rect: rect(500, 0, 1300, 2000),
            max_density: "50".into(),
            usable_area: site_area(4),
            capacity: site_area(2),
            occupied_area: 0,
        }
    );
    // Five cells wanted on sites 2 to 6: the first three move left by
    // one, leaving sites 2 and 3 charged 600,000, which admits the 200,000
    // of site 6 but not the 400,000 of site 4; the last two move right.
    let mut five = skewed.clone();
    five.components = (2..7)
        .map(|site| placed(&format!("u{site}"), "W1", site * SITE, 0, N))
        .collect();
    let legal = legalize(&five, &library, &Targets::new()).unwrap();
    let x = |name: &str| location(&legal.design, name).location.0;
    assert_eq!(
        (x("u2"), x("u3"), x("u4"), x("u5"), x("u6")),
        (200, 400, 600, 1200, 1400)
    );
    audit(&legal.design);
    assert!(verify(&legal.design, &library).unwrap().is_legal());
    let found = partial_occupancy(&legal.design, &library).unwrap();
    assert_eq!(found[0].occupied_area, 800_000);
    assert_eq!(
        area_inside(&legal.design, rect(500, 0, 1300, 2000)),
        800_000
    );

    // Overlapping and repeated rectangles are each charged the same cell
    // and checked one against the other: the blockage names its rectangle
    // twice, and a second blockage caps sites 3 and 4 at half of them. A
    // hard exclusion takes sites 5 and 6, which lowers the usable area of
    // the first rectangles and is verified on its own.
    let mixed = layout(
        vec![
            Blockage::Placement(PlacementBlockage {
                limit: Some(PlacementLimit::Partial("50".into())),
                pushdown: false,
                component: None,
                rects: vec![[(400, 0), (1200, ROW)], [(400, 0), (1200, ROW)]],
            }),
            blockage(
                Some(PlacementLimit::Partial("50".into())),
                [(600, 0), (1000, ROW)],
            ),
            blockage(None, [(1000, 0), (1400, ROW)]),
        ],
        Vec::new(),
    );
    let found = partial_occupancy(&mixed, &library).unwrap();
    let (cap, half_of_two) = (site_area(2) * 3 / 4, site_area(1));
    assert_eq!(
        found
            .iter()
            .map(|o| (
                o.blockage,
                o.nth,
                o.usable_area,
                o.capacity,
                o.occupied_area
            ))
            .collect::<Vec<_>>(),
        [
            (0, 0, site_area(3), cap, 0),
            (0, 1, site_area(3), cap, 0),
            (1, 0, site_area(2), half_of_two, 0),
        ]
    );
    // Three cells wanted on sites 2, 3 and 4: one site of the zone can be
    // taken, so the first two move left by one together, and the third
    // goes right of the exclusion.
    let mut three = mixed.clone();
    three.components = (2..5)
        .map(|site| placed(&format!("u{site}"), "W1", site * SITE, 0, N))
        .collect();
    let legal = legalize(&three, &library, &Targets::new()).unwrap();
    let x = |name: &str| location(&legal.design, name).location.0;
    assert_eq!((x("u2"), x("u3"), x("u4")), (200, 400, 1400));
    audit(&legal.design);
    assert!(verify(&legal.design, &library).unwrap().is_legal());
    let found = partial_occupancy(&legal.design, &library).unwrap();
    assert_eq!(
        found.iter().map(|o| o.occupied_area).collect::<Vec<_>>(),
        [site_area(1), site_area(1), 0]
    );
    for (item, region) in found.iter().zip([
        rect(400, 0, 1200, 2000),
        rect(400, 0, 1200, 2000),
        rect(600, 0, 1000, 2000),
    ]) {
        assert_eq!(item.occupied_area, area_inside(&legal.design, region));
    }
    // Hand-placed cells over every cap and one on the exclusion: the
    // exclusion and each rectangle are reported on their own.
    let mut clash = mixed.clone();
    clash.components = vec![
        placed("a", "W1", 400, 0, N),
        placed("b", "W1", 600, 0, N),
        placed("c", "W1", 800, 0, N),
        placed("d", "W1", 1000, 0, N),
    ];
    let over = |name: &str, nth: usize| {
        (
            ViolationKind::PartialDensity,
            name.into(),
            Some(format!("blockage 0 rect {nth}")),
        )
    };
    assert_eq!(
        violations(&clash),
        [
            (ViolationKind::KeepOut, "d".into(), None),
            over("a", 0),
            over("b", 0),
            over("c", 0),
            over("d", 0),
            over("a", 1),
            over("b", 1),
            over("c", 1),
            over("d", 1),
            (
                ViolationKind::PartialDensity,
                "b".into(),
                Some("blockage 1 rect 0".into())
            ),
            (
                ViolationKind::PartialDensity,
                "c".into(),
                Some("blockage 1 rect 0".into())
            ),
        ]
    );
    assert_eq!(
        partial_occupancy(&clash, &library)
            .unwrap()
            .iter()
            .map(|o| o.excess())
            .collect::<Vec<_>>(),
        [
            site_area(4) - cap,
            site_area(4) - cap,
            site_area(2) - half_of_two
        ]
    );

    // A cap that cannot be met is a typed, repeating diagnostic with the
    // blockage and the excess, never a placement: three cells on a row of
    // four sites all under the same half cap. Two fit.
    let tight = |count: usize| {
        let cells: Vec<Component> = (0..count)
            .map(|site| placed(&format!("u{site}"), "W1", site as i64 * SITE, 0, N))
            .collect();
        let mut design = design((4 * SITE, ROW), rows(1, 4), cells);
        design.blockages = vec![blockage(
            Some(PlacementLimit::Partial("50".into())),
            [(0, 0), (4 * SITE, ROW)],
        )];
        design
    };
    let error = LegalizeError::PartialCapacity {
        blockage: 0,
        required: site_area(3),
        available: site_area(2),
    };
    for _ in 0..2 {
        assert_eq!(
            legalize(&tight(3), &library, &Targets::new()),
            Err(error.clone())
        );
    }
    // A fourth cell adds its own area to what the cells need.
    let fourth = LegalizeError::PartialCapacity {
        blockage: 0,
        required: site_area(4),
        available: site_area(2),
    };
    assert_eq!(legalize(&tight(4), &library, &Targets::new()), Err(fourth));
    let text = error.to_string();
    assert!(
        text.contains("partial blockage 0") && text.contains("1200000") && text.contains("800000"),
        "{text}"
    );
    // Hand-placed, the three cells are over the cap: three violations and
    // an excess of one site.
    assert_eq!(verify(&tight(3), &library).unwrap().violation_count, 3);
    assert_eq!(
        partial_occupancy(&tight(3), &library).unwrap()[0].excess(),
        site_area(1)
    );
    let legal = legalize(&tight(2), &library, &Targets::new()).unwrap();
    assert!(verify(&legal.design, &library).unwrap().is_legal());
    assert!(verify(&legal.design, &library).unwrap().is_legal());

    // The written DEF keeps the cap and reads back the same.
    let written = def::write(&four).unwrap();
    assert!(written.contains("+ PARTIAL 50"), "{written}");
    assert_eq!(&def::parse(&written).unwrap(), &four);
}

#[test]
fn partial_blockages_admit_cells_crossing_their_boundaries() {
    let library = library();
    let partial = |left, bottom, right, top| {
        blockage(
            Some(PlacementLimit::Partial("50".into())),
            [(left, bottom), (right, top)],
        )
    };
    for (sites, block, cell, occupied) in [
        (
            2,
            partial(0, 0, 2 * SITE, ROW / 2),
            placed("a", "W1", 0, 0, N),
            200_000,
        ),
        (
            3,
            partial(SITE, 0, 3 * SITE, ROW),
            placed("a", "W2", 0, 0, N),
            400_000,
        ),
    ] {
        let mut design = design((sites * SITE, ROW), rows(1, sites), vec![cell]);
        design.blockages = vec![block];
        let original = verify(&design, &library).unwrap();
        assert!(original.is_legal(), "{original:?}");
        let result = legalize(&design, &library, &Targets::new()).unwrap();
        let cap = &partial_occupancy(&result.design, &library).unwrap()[0];
        assert_eq!(area_inside(&result.design, cap.rect), occupied);
        assert_eq!((cap.occupied_area, cap.capacity), (occupied, occupied));
        assert!(verify(&result.design, &library).unwrap().is_legal());
    }
}

#[test]
fn partial_density_spelling_is_exact_and_invalid_values_are_typed() {
    let library = library();
    let mut layout = design(
        (2 * SITE, ROW),
        rows(1, 2),
        vec![placed("a", "W1", 0, 0, N)],
    );
    let block = |spelling: &str| {
        blockage(
            Some(PlacementLimit::Partial(spelling.into())),
            [(0, 0), (2 * SITE, ROW)],
        )
    };
    let below_half = format!("49.{}", "9".repeat(40));
    layout.blockages = vec![block(&below_half)];
    let written = def::write(&layout).unwrap();
    assert_eq!(def::parse(&written).unwrap(), layout);
    let cap = &partial_occupancy(&layout, &library).unwrap()[0];
    assert_eq!(
        (cap.capacity, cap.occupied_area, cap.excess()),
        (399_999, 400_000, 1)
    );
    assert_eq!(
        verify(&layout, &library).unwrap().violations[0].kind,
        ViolationKind::PartialDensity
    );
    for invalid in [
        "abc",
        "100.000000000000000000000000000000000000001",
        "-1e-999999999999999999999",
    ] {
        layout.blockages = vec![block(invalid)];
        assert_eq!(
            partial_occupancy(&layout, &library),
            Err(LegalizeError::InvalidPartialDensity {
                blockage: 0,
                density: invalid.into(),
            })
        );
        assert!(def::write(&layout).is_err());
        let invalid_def = written.replace(&below_half, invalid);
        assert!(def::parse(&invalid_def).is_err());
    }
    for (spelling, expected) in [
        ("5e1", 400_000),
        ("+5.0E-1", 4_000),
        ("1e-999999999999999999999", 0),
    ] {
        layout.blockages = vec![block(spelling)];
        assert_eq!(
            partial_occupancy(&layout, &library).unwrap()[0].capacity,
            expected
        );
    }
}

#[test]
fn partial_budget_tracks_clusters_that_move_and_gaps_they_leave() {
    let library = library();
    let cap = |density: &str| {
        blockage(
            Some(PlacementLimit::Partial(density.into())),
            [(SITE, 0), (3 * SITE, ROW)],
        )
    };
    let mut merged = design(
        (3 * SITE, ROW),
        rows(1, 3),
        vec![placed("a", "W1", SITE, 0, N), placed("b", "W1", SITE, 0, N)],
    );
    merged.blockages = vec![cap("50")];
    let legal = legalize(&merged, &library, &Targets::new()).unwrap();
    assert!(legal.stats.merges > 0);
    // The first cell leaves the cap as the new cell enters it. The total is
    // one site, even though the original cluster and its replacement overlap.
    assert_eq!(location(&legal.design, "a").location.0, 0);
    assert_eq!(location(&legal.design, "b").location.0, SITE);
    let cap_before = &partial_occupancy(&legal.design, &library).unwrap()[0];
    assert_eq!(
        area_inside(&legal.design, cap_before.rect),
        cap_before.capacity
    );
    assert!(verify(&legal.design, &library).unwrap().is_legal());

    let mut gap = design(
        (4 * SITE, ROW),
        rows(1, 4),
        vec![
            placed("a", "W1", 3 * SITE, 0, N),
            placed("b", "W1", 3 * SITE, 0, N),
        ],
    );
    gap.blockages = vec![cap("0")];
    let legal = legalize(&gap, &library, &Targets::new()).unwrap();
    assert_eq!(location(&legal.design, "a").location.0, 3 * SITE);
    assert_eq!(location(&legal.design, "b").location.0, 0);
    assert!(verify(&legal.design, &library).unwrap().is_legal());
}

#[test]
fn a_cap_that_moves_a_merged_cluster_is_compared_with_leaving_a_gap() {
    let library = library();
    let mut input = design(
        (5 * SITE, ROW),
        rows(1, 5),
        vec![
            placed("a", "W1", 0, 0, N),
            placed("b", "W1", 0, 0, N),
            placed("c", "W2", 3 * SITE, 0, N),
        ],
    );
    input.blockages = vec![blockage(
        Some(PlacementLimit::Partial("50".into())),
        [(SITE, 0), (2 * SITE, ROW)],
    )];
    // Moving the merged pair past the cap would leave no room for `c`.
    let legal = legalize(&input, &library, &Targets::new()).unwrap();
    for (name, x) in [("a", 0), ("b", 2 * SITE), ("c", 3 * SITE)] {
        assert_eq!(location(&legal.design, name).location.0, x, "{name}");
    }
    assert!(verify(&legal.design, &library).unwrap().is_legal());
}

#[test]
fn disjoint_caps_add_up_to_a_shortfall() {
    let (mut input, tech) = unit_grid(
        0,
        0,
        4,
        1,
        (0..3)
            .map(|i| placed(&format!("u{i}"), "W1", 0, 0, N))
            .collect(),
    );
    let cap = |from, until| {
        blockage(
            Some(PlacementLimit::Partial("50".into())),
            [(from, 0), (until, 1)],
        )
    };
    input.blockages = vec![cap(0, 2), cap(2, 4)];
    assert_eq!(
        legalize(&input, &tech, &Targets::new()),
        Err(LegalizeError::PartialCapacity {
            blockage: 0,
            required: 2,
            available: 1,
        })
    );
}

#[test]
fn occupied_area_past_the_integer_range_is_a_typed_error() {
    let tech = lef::parse(
        "UNITS DATABASE MICRONS 1000 ; END UNITS
        SITE huge CLASS CORE ; SIZE 9223372036854775.807 BY 9223372036854775.807 ; END huge
        MACRO BIG CLASS CORE ; SIZE 9223372036854775.807 BY 9223372036854775.807 ;
        SITE huge ; END BIG END LIBRARY",
    )
    .unwrap();
    let mut only = row("r0", 0, 1, N);
    only.site = "huge".into();
    only.repeat.as_mut().unwrap().step = Some((i64::MAX, 0));
    let cells = (0..3)
        .map(|i| placed(&format!("u{i}"), "BIG", 0, 0, N))
        .collect();
    let mut input = design((i64::MAX, i64::MAX), vec![only], cells);
    input.blockages = vec![blockage(
        Some(PlacementLimit::Partial("50".into())),
        [(0, 0), (i64::MAX, i64::MAX)],
    )];
    let error = LegalizeError::Overflow {
        subject: "partial blockage 0".into(),
    };
    assert_eq!(partial_occupancy(&input, &tech), Err(error.clone()));
    assert_eq!(verify(&input, &tech), Err(error));
}

#[test]
fn a_local_cap_leaves_the_other_rows_pruned() {
    let (mut input, targets) = crowded(5000, 54, 360);
    let library = library();
    let open = legalize(&input, &library, &targets).unwrap().stats;
    let row = input.rows[0].origin;
    input.blockages = vec![blockage(
        Some(PlacementLimit::Partial("50".into())),
        [(row.0 + 4 * SITE, row.1), (row.0 + 5 * SITE, row.1 + ROW)],
    )];
    let capped = legalize(&input, &library, &targets).unwrap().stats;
    // At most the capped row is visited in addition, once per cell.
    assert!(
        capped.row_trials <= open.row_trials + 5000,
        "{capped:?} {open:?}"
    );
    assert!(
        capped.interval_trials <= open.interval_trials + 2 * 5000,
        "{capped:?} {open:?}"
    );
}

#[test]
fn an_unusable_site_separates_abacus_clusters() {
    let tech = library();
    let mut input = design(
        (6 * SITE, ROW),
        rows(1, 6),
        ["W1", "W1", "W1", "W2"]
            .iter()
            .enumerate()
            .map(|(i, model)| placed(&format!("u{i}"), model, 3 * SITE, 0, N))
            .collect(),
    );
    let corners = [(2 * SITE, 0), (3 * SITE, ROW)];
    input.blockages = vec![blockage(None, corners)];
    let expected = legalize(&input, &tech, &Targets::new()).unwrap().design;
    // Both caps forbid occupying even a single site at index two.
    for percent in ["0", "50"] {
        input.blockages = vec![blockage(
            Some(PlacementLimit::Partial(percent.into())),
            corners,
        )];
        let legal = legalize(&input, &tech, &Targets::new()).unwrap().design;
        assert_eq!(legal.components, expected.components);
        assert!(verify(&legal, &tech).unwrap().is_legal());
    }
}

#[test]
fn a_barrier_that_fragments_wide_cells_names_the_cap() {
    let tech = library();
    let mut input = design(
        (7 * SITE, ROW),
        rows(1, 7),
        (0..3)
            .map(|i| placed(&format!("w{i}"), "W2", 0, 0, N))
            .collect(),
    );
    // There are six usable sites and every cell fits in either run, but
    // each three-site run can take only one two-site cell.
    input.blockages = vec![blockage(
        Some(PlacementLimit::Partial("0".into())),
        [(3 * SITE, 0), (4 * SITE, ROW)],
    )];
    assert_eq!(
        legalize(&input, &tech, &Targets::new()),
        Err(LegalizeError::PartialCapacity {
            blockage: 0,
            required: i128::from(SITE * ROW),
            available: 0,
        })
    );
}

#[test]
fn only_sites_whose_own_overlap_exceeds_the_budget_separate_runs() {
    let tech = library();
    let mut input = design(
        (3 * SITE, ROW),
        rows(1, 3),
        vec![
            placed("left", "W1", 0, 0, N),
            placed("right", "W1", 2 * SITE, 0, N),
        ],
    );
    // The middle site alone costs 200 * ROW, over the 120 * ROW
    // budget. Each adjacent site touches only 20 * ROW and can be used.
    input.blockages = vec![blockage(
        Some(PlacementLimit::Partial("50".into())),
        [(SITE - 20, 0), (2 * SITE + 20, ROW)],
    )];
    let legal = legalize(&input, &tech, &Targets::new()).unwrap().design;
    assert_eq!(legal.components, input.components);
    assert_eq!(
        partial_occupancy(&legal, &tech).unwrap()[0].occupied_area,
        i128::from(40 * ROW)
    );

    // Neither site can absorb this sliver. The excess is measured in
    // overlap area, even though the cut removes two entire sites.
    let mut sliver = design(
        (2 * SITE, ROW),
        rows(1, 2),
        vec![placed("one", "W1", 0, 0, N)],
    );
    sliver.blockages = vec![blockage(
        Some(PlacementLimit::Partial("25".into())),
        [(SITE - 1, 0), (SITE + 1, ROW)],
    )];
    assert_eq!(
        legalize(&sliver, &tech, &Targets::new()),
        Err(LegalizeError::PartialCapacity {
            blockage: 0,
            required: i128::from(ROW),
            available: i128::from(ROW / 2),
        })
    );
}

#[test]
fn a_cap_collision_moves_abutting_cells_together() {
    let library = library();
    // The targets abut, and only moving both leaves the two-site cell
    // one site inside the cap.
    let mut input = design(
        (4 * SITE, ROW),
        rows(1, 4),
        vec![
            placed("a", "W1", SITE, 0, N),
            placed("b", "W2", 2 * SITE, 0, N),
        ],
    );
    input.blockages = vec![blockage(
        Some(PlacementLimit::Partial("50".into())),
        [(2 * SITE, 0), (4 * SITE, ROW)],
    )];
    let legal = legalize(&input, &library, &Targets::new()).unwrap();
    for (name, x) in [("a", 0), ("b", SITE)] {
        assert_eq!(location(&legal.design, name).location.0, x, "{name}");
    }
    assert!(verify(&legal.design, &library).unwrap().is_legal());
}

#[test]
fn a_wide_cell_that_comes_late_still_gets_the_only_run_that_holds_it() {
    // Well taps cut rows like this: runs of three and six sites. In x order
    // the narrow cell takes the wider run, leaving no four sites anywhere.
    let input = design(
        (10 * SITE, ROW),
        rows(1, 10),
        vec![
            fixed("tap", "W1", 3 * SITE, 0, N),
            placed("narrow", "W3", 4 * SITE, 0, N),
            placed("wide", "W4", 6 * SITE, 0, N),
        ],
    );
    let legal = legalize(&input, &library(), &HashMap::new())
        .expect("there is a legal placement")
        .design;
    audit(&legal);
    assert_eq!(location(&legal, "narrow").location, (0, 0));
    assert_eq!(location(&legal, "wide").location, (6 * SITE, 0));
}

#[test]
fn a_cell_put_ahead_of_assigned_ones_overlaps_none_of_them() {
    // Runs of 9 and 12 sites around a tap. The wide cells go first, and the
    // narrow ones are wanted left of, inside and between them.
    let mut components = vec![
        fixed("tap", "W1", 9 * SITE, 0, N),
        placed("wide0", "W4", 3 * SITE, 0, N),
        placed("wide1", "W4", 14 * SITE, 0, N),
        placed("late", "W4", 18 * SITE, 0, N),
    ];
    for (index, x) in [0, 4, 8, 12].into_iter().enumerate() {
        components.push(placed(&format!("n{index}"), "W2", x * SITE, 0, N));
    }
    let input = design((22 * SITE, ROW), rows(1, 22), components);
    let legal = legalize(&input, &library(), &HashMap::new())
        .expect("there is a legal placement")
        .design;
    audit(&legal);
}
