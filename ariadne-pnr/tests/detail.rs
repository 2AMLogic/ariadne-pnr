//! Detailed placement on designs built here. The wirelength is judged by
//! `ariadne-metrics`' library, legality by `legalize::verify`, and the window
//! move against every order of its window.

use ariadne_pnr::def::{self, Design, Orientation, Placement};
use ariadne_pnr::lef::{self, Technology};
use ariadne_pnr::legalize::{legalize, verify};
use ariadne_pnr::metrics::{self, MetricsOptions};
use ariadne_pnr::place::detail::{improve, DetailError, DetailOptions, DetailStop, Improved};
use std::collections::HashMap;
use std::fmt::Write;

/// Pins sit off centre, so that the orientation of a cell counts. `ONLYN`
/// takes no orientation but `N`.
const LIBRARY: &str = "\
    UNITS DATABASE MICRONS 1000 ; END UNITS
    SITE unit CLASS CORE ; SYMMETRY Y ; SIZE 0.2 BY 2 ; END unit
    MACRO W1 CLASS CORE ; SIZE 0.2 BY 2 ; SYMMETRY X Y ; SITE unit ;
      PIN A PORT LAYER m1 ; RECT 0.02 0.2 0.06 0.4 ; END END A END W1
    MACRO W2 CLASS CORE ; SIZE 0.4 BY 2 ; SYMMETRY X Y ; SITE unit ;
      PIN A PORT LAYER m1 ; RECT 0.3 1.6 0.38 1.8 ; END END A END W2
    MACRO W3 CLASS CORE ; SIZE 0.6 BY 2 ; SYMMETRY X Y ; SITE unit ;
      PIN A PORT LAYER m1 ; RECT 0.04 0.2 0.1 0.4 ; END END A END W3
    MACRO W4 CLASS CORE ; SIZE 0.8 BY 2 ; SYMMETRY X Y ; SITE unit ;
      PIN A PORT LAYER m1 ; RECT 0.7 1.0 0.72 1.2 ; END END A END W4
    MACRO ONLYN CLASS CORE ; SIZE 0.4 BY 2 ; SITE unit ;
      PIN A PORT LAYER m1 ; RECT 0.0 0.0 0.1 0.1 ; END END A END ONLYN
    MACRO BLOCK CLASS BLOCK ; SIZE 2 BY 4 ;
      PIN A PORT LAYER m1 ; RECT 0.9 1.9 1.1 2.1 ; END END A END BLOCK
    END LIBRARY";

fn library() -> Technology {
    lef::parse(LIBRARY).unwrap()
}

/// A SplitMix64 generator.
struct Random(u64);

impl Random {
    fn below(&mut self, bound: u64) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        (z ^ (z >> 31)) % bound
    }
}

/// A DEF of `rows` rows of `sites` sites with the given statements.
fn source(rows: u64, sites: u64, sections: &str) -> String {
    let mut out = format!(
        "VERSION 5.8 ; DESIGN top ; UNITS DISTANCE MICRONS 1000 ;\n\
         DIEAREA ( 0 0 ) ( {} {} ) ;\n",
        sites * 200,
        rows * 2000
    );
    for row in 0..rows {
        let orientation = if row % 2 == 0 { "N" } else { "FS" };
        writeln!(
            out,
            "ROW r{row} unit 0 {} {orientation} DO {sites} BY 1 STEP 200 0 ;",
            row * 2000
        )
        .unwrap();
    }
    out + sections + "END DESIGN\n"
}

fn section(name: &str, items: &[String]) -> String {
    let mut out = format!("{name} {} ;\n", items.len());
    for item in items {
        writeln!(out, "- {item} ;").unwrap();
    }
    out + &format!("END {name}\n")
}

fn pin(name: &str, x: u64, y: u64) -> String {
    format!("{name} + NET {name} + LAYER m1 ( 0 0 ) ( 2 2 ) + PLACED ( {x} {y} ) N")
}

fn parse(text: &str) -> Design {
    def::parse(text).unwrap_or_else(|error| panic!("{error}\n{text}"))
}

/// `ariadne-metrics`' total HPWL, in half DBU.
fn hpwl(design: &Design) -> i128 {
    metrics::evaluate(design, &library(), &MetricsOptions::default(), None)
        .unwrap()
        .total_hpwl()
        .0
}

fn options(window: usize) -> DetailOptions {
    let mut options = DetailOptions::default();
    options.window = window;
    options
}

/// Runs the pass and holds it to what every run promises.
fn check(design: &Design, options: &DetailOptions) -> Improved {
    let improved = improve(design, &library(), options).unwrap();
    let stats = improved.stats;
    assert!(verify(&improved.design, &library()).unwrap().is_legal());
    assert_eq!(stats.hpwl_before.0, hpwl(design));
    assert_eq!(stats.hpwl_after.0, hpwl(&improved.design));
    assert!(stats.hpwl_after.0 <= stats.hpwl_before.0);
    assert!(stats.moves_kept <= stats.moves_tried);
    assert!(stats.moves_tried <= options.move_budget);
    for (was, is) in design.components.iter().zip(&improved.design.components) {
        assert_eq!((&was.name, &was.model), (&is.name, &is.model));
        if matches!(was.placement, Placement::Fixed(_) | Placement::Cover(_)) {
            assert_eq!(was.placement, is.placement);
        }
    }
    assert_eq!(improve(design, &library(), options).unwrap(), improved);
    improved
}

fn orders(items: &[usize]) -> Vec<Vec<usize>> {
    if items.is_empty() {
        return vec![Vec::new()];
    }
    let mut out = Vec::new();
    for (nth, &first) in items.iter().enumerate() {
        let mut rest = items.to_vec();
        rest.remove(nth);
        for mut order in orders(&rest) {
            order.insert(0, first);
            out.push(order);
        }
    }
    out
}

/// A full row of cells of distinct widths: no swap and no shift exists, so
/// the window over the whole row must find the best of all its orders.
#[test]
fn the_window_move_finds_the_best_order_of_the_window() {
    const WIDTHS: [u64; 4] = [1, 2, 3, 4];
    let mut improved_cases = 0;
    for seed in 0..40 {
        let mut random = Random(seed);
        let pins: Vec<String> = (0..4)
            .map(|i| {
                let (x, y) = (random.below(1999), random.below(1999));
                pin(&format!("p{i}"), x, y)
            })
            .collect();
        let mut nets: Vec<String> = (0..4)
            .map(|i| format!("p{i} ( PIN p{i} ) ( c{i} A )"))
            .collect();
        nets.push(format!(
            "n ( c{} A ) ( c{} A )",
            random.below(2),
            2 + random.below(2)
        ));
        let row = |order: &[usize]| {
            let mut x = 0;
            let mut components = vec![String::new(); 4];
            for &cell in order {
                let width = WIDTHS[cell];
                components[cell] = format!("c{cell} W{width} + PLACED ( {x} 0 ) N");
                x += width * 200;
            }
            let sections = section("COMPONENTS", &components)
                + &section("PINS", &pins)
                + &section("NETS", &nets);
            parse(&source(1, 10, &sections))
        };
        let mut start = vec![0, 1, 2, 3];
        for i in (1..4).rev() {
            start.swap(i, random.below(i as u64 + 1) as usize);
        }
        let design = row(&start);
        let best = orders(&[0, 1, 2, 3])
            .iter()
            .map(|order| hpwl(&row(order)))
            .min()
            .unwrap();
        let result = check(&design, &options(4));
        assert_eq!(result.stats.hpwl_after.0, best, "seed {seed}");
        improved_cases += usize::from(best < hpwl(&design));
    }
    assert!(improved_cases > 20, "{improved_cases}");
}

/// Random designs with a fixed macro and its halo, a blockage, a `PARTIAL`
/// blockage, a fence and cells that take one orientation only.
fn random_design(seed: u64, extra: bool) -> Design {
    let mut random = Random(seed);
    let (rows, sites) = (8_u64, 80_u64);
    let mut components = vec!["ram BLOCK + FIXED ( 6000 4000 ) N + HALO 200 0 200 0".to_owned()];
    let mut targets = HashMap::new();
    for i in 0..90 {
        let model = ["W1", "W2", "W2", "W3", "W4", "ONLYN"][random.below(6) as usize];
        components.push(format!("c{i} {model} + UNPLACED"));
        targets.insert(
            format!("c{i}"),
            (
                random.below(sites * 200) as f64,
                random.below(rows * 2000) as f64,
            ),
        );
    }
    let pins: Vec<String> = (0..12)
        .map(|i| {
            let (x, y) = (random.below(sites * 200), random.below(rows * 2000));
            pin(&format!("p{i}"), x, y)
        })
        .collect();
    let mut nets = Vec::new();
    for i in 0..60 {
        let mut net = format!("n{i}");
        for _ in 0..2 + random.below(3) {
            write!(net, " ( c{} A )", random.below(90)).unwrap();
        }
        if i < 12 {
            write!(net, " ( PIN p{i} )").unwrap();
        }
        if i == 0 {
            net.push_str(" ( ram A )");
        }
        nets.push(net);
    }
    let mut sections = String::new();
    if extra {
        sections += &section(
            "REGIONS",
            &["f ( 0 8000 ) ( 6000 16000 ) + TYPE FENCE".into()],
        );
    }
    sections += &section("COMPONENTS", &components);
    sections += &section("PINS", &pins);
    if extra {
        sections += &section(
            "BLOCKAGES",
            &[
                "PLACEMENT RECT ( 12000 0 ) ( 13000 6000 )".into(),
                "PLACEMENT + PARTIAL 50.0 RECT ( 0 0 ) ( 6000 4000 )".into(),
            ],
        );
    }
    sections += &section("NETS", &nets);
    if extra {
        sections += &section("GROUPS", &["g c0 c1 c2 c3 c4 c5 + REGION f".into()]);
    }
    let design = parse(&source(rows, sites, &sections));
    legalize(&design, &library(), &targets).unwrap().design
}

#[test]
fn every_constraint_holds_and_the_wirelength_falls() {
    for extra in [false, true] {
        for seed in 0..12 {
            let design = random_design(seed, extra);
            let improved = check(&design, &DetailOptions::default());
            let stats = improved.stats;
            assert_eq!(stats.stop, DetailStop::Converged, "seed {seed}");
            // Targets drawn at random leave much to gain.
            assert!(
                stats.hpwl_after.0 * 10 < stats.hpwl_before.0 * 9,
                "seed {seed} {extra}: {stats:?}"
            );
            for component in &improved.design.components {
                if component.model == "ONLYN" {
                    let Placement::Placed(position) = component.placement else {
                        panic!("placed")
                    };
                    assert_eq!(position.orientation, Orientation::N);
                }
            }
        }
    }
}

#[test]
fn the_move_budget_bounds_the_run() {
    let design = random_design(1, true);
    for budget in [0, 1, 500] {
        let mut options = DetailOptions::default();
        options.move_budget = budget;
        let stats = check(&design, &options).stats;
        assert_eq!(stats.moves_tried, budget);
        assert_eq!(stats.stop, DetailStop::MoveBudget);
    }
    let mut none = DetailOptions::default();
    none.move_budget = 0;
    assert_eq!(improve(&design, &library(), &none).unwrap().design, design);
}

#[test]
fn a_weighted_net_is_not_traded_for_an_unweighted_one() {
    let design = random_design(2, false);
    let mut options = DetailOptions::default();
    options.net_weights = (0..10).map(|i| (format!("n{i}"), 1000.0)).collect();
    let weighted = |design: &Design| -> f64 {
        let all = MetricsOptions {
            top_nets: 100,
            ..MetricsOptions::default()
        };
        metrics::evaluate(design, &library(), &all, None)
            .unwrap()
            .wirelength
            .nets
            .iter()
            .map(|net| {
                let weight = options
                    .net_weights
                    .iter()
                    .find(|(name, _)| *name == net.name)
                    .map_or(1.0, |(_, weight)| *weight);
                weight * net.hpwl.to_f64()
            })
            .sum()
    };
    let improved = check(&design, &options);
    assert!(weighted(&improved.design) <= weighted(&design));
}

#[test]
fn an_illegal_placement_and_a_bad_option_are_refused() {
    let mut design = random_design(3, false);
    for window in [0, 1, 7] {
        assert_eq!(
            improve(&design, &library(), &options(window)),
            Err(DetailError::InvalidOption("window"))
        );
    }
    let first = design.components[1].placement;
    design.components[2].placement = first;
    assert!(matches!(
        improve(&design, &library(), &DetailOptions::default()),
        Err(DetailError::Illegal(_))
    ));
}

/// A row of four sites holding one cell of `model` at x = 0, on a net with a
/// fixed pin whose centre is at `(x, y)`.
fn one_cell(model: &str, x: u64, y: u64) -> Design {
    let sections = section("COMPONENTS", &[format!("c {model} + PLACED ( 0 0 ) N")])
        + &section("PINS", &[pin("p", x - 1, y - 1)])
        + &section("NETS", &["p ( PIN p ) ( c A )".into()]);
    parse(&source(1, 4, &sections))
}

#[test]
fn a_shift_aims_the_pin_and_not_the_middle_of_the_cell() {
    // The pin of `W3` is 70 DBU right of its corner.
    let design = one_cell("W3", 270, 300);
    assert_eq!(
        check(&design, &DetailOptions::default()).stats.hpwl_after.0,
        0
    );
}

#[test]
fn a_shift_tries_the_sites_on_both_sides_of_the_best_position() {
    // The pin of `W1` is 40 DBU right of its corner: the best corner is 190.
    let design = one_cell("W1", 230, 300);
    let after = check(&design, &DetailOptions::default()).stats.hpwl_after;
    assert_eq!(after.0, 2 * 10);
}

#[test]
fn a_repeated_top_level_pin_is_refused() {
    let sections = section("COMPONENTS", &["c W1 + PLACED ( 0 0 ) N".into()])
        + &section("PINS", &[pin("p", 600, 300), pin("p", 200, 300)])
        + &section("NETS", &["p ( PIN p ) ( c A )".into()]);
    let design = parse(&source(1, 4, &sections));
    let Err(DetailError::Metrics(error)) = improve(&design, &library(), &DetailOptions::default())
    else {
        panic!("a repeated pin name is ambiguous")
    };
    assert_eq!(
        error.diagnostics[0].code.as_str(),
        "duplicate_top_level_pin"
    );
}

/// One shift shortens three nets and lengthens two by as much. Weighted, it
/// loses, though the first product alone overflows.
#[test]
fn a_huge_weight_does_not_hide_a_weighted_loss() {
    let mut pins = Vec::new();
    let mut nets = Vec::new();
    for (i, x) in [600, 600, 600, 0, 0].into_iter().enumerate() {
        pins.push(pin(&format!("p{i}"), x, 300));
        nets.push(format!("p{i} ( PIN p{i} ) ( c A )"));
    }
    let sections = section("COMPONENTS", &["c W1 + PLACED ( 0 0 ) N".into()])
        + &section("PINS", &pins)
        + &section("NETS", &nets);
    let design = parse(&source(1, 4, &sections));
    let mut options = DetailOptions::default();
    options.net_weights = [5e305, 1.0, 1.0, 4e305, 4e305]
        .into_iter()
        .enumerate()
        .map(|(i, weight)| (format!("p{i}"), weight))
        .collect();
    assert_eq!(check(&design, &options).design, design);
    // Unweighted, the shift is a gain.
    assert_ne!(check(&design, &DetailOptions::default()).design, design);
}

/// One shift shortens two nets of tiny weight and lengthens one of ten times
/// that weight, so it loses, whatever a net it does not change weighs.
#[test]
fn an_unmoved_heavy_net_does_not_hide_a_weighted_loss() {
    let mut pins = Vec::new();
    let mut nets = Vec::new();
    for (i, x) in [600, 600, 0].into_iter().enumerate() {
        pins.push(pin(&format!("p{i}"), x, 300));
        nets.push(format!("p{i} ( PIN p{i} ) ( c A )"));
    }
    pins.push(pin("p3", 400, 300));
    nets.push("p3 ( PIN p3 )".into());
    let sections = section("COMPONENTS", &["c W1 + PLACED ( 0 0 ) N".into()])
        + &section("PINS", &pins)
        + &section("NETS", &nets);
    let design = parse(&source(1, 4, &sections));
    for heavy in [1.0, 1e200, f64::MAX] {
        let mut options = DetailOptions::default();
        options.net_weights = [1e-200, 1e-200, 1e-199, heavy]
            .into_iter()
            .enumerate()
            .map(|(i, weight)| (format!("p{i}"), weight))
            .collect();
        assert_eq!(check(&design, &options).design, design);
    }
}

/// Swapping two cells leaves the `PARTIAL` area as it was, though counting the
/// arriving cell before the departing one would not fit in an `i128`.
#[test]
fn a_swap_updates_a_partial_rectangle_at_once() {
    const S: i64 = 8_000_000_000_000_000_000;
    let technology = lef::parse(
        "VERSION 5.8 ; UNITS DATABASE MICRONS 1000 ; END UNITS
        LAYER m1 TYPE ROUTING ; DIRECTION HORIZONTAL ; PITCH 0.2 ; WIDTH 0.1 ; END m1
        SITE big CLASS CORE ; SIZE 8000000000000000 BY 8000000000000000 ; END big
        MACRO HUGE CLASS CORE ; SIZE 8000000000000000 BY 8000000000000000 ; SITE big ;
          PIN A PORT LAYER m1 ; RECT 1 1 3 3 ; END END A END HUGE
        END LIBRARY",
    )
    .unwrap();
    let mut text = format!(
        "VERSION 5.8 ; DESIGN top ; UNITS DISTANCE MICRONS 1000 ;\n\
         DIEAREA ( -{S} -{S} ) ( {S} {S} ) ;\n\
         ROW a big -{S} -{S} N ;\nROW b big 0 -{S} N ;\nROW c big 0 0 N ;\n"
    );
    text += &section(
        "COMPONENTS",
        &[
            format!("l HUGE + PLACED ( -{S} -{S} ) N"),
            format!("r HUGE + PLACED ( 0 -{S} ) N"),
            "t HUGE + PLACED ( 0 0 ) N".into(),
        ],
    );
    let y = 2000 - S;
    text += &section(
        "PINS",
        &[format!(
            "p + NET p + LAYER m1 ( 0 0 ) ( 0 0 ) + PLACED ( 2000 {y} ) N"
        )],
    );
    text += &section("NETS", &["p ( PIN p ) ( l A )".into()]);
    text += &section(
        "BLOCKAGES",
        &[format!(
            "PLACEMENT + PARTIAL 100.0 RECT ( 0 -{S} ) ( {S} {S} )"
        )],
    );
    let design = parse(&(text + "END DESIGN\n"));
    verify(&design, &technology).unwrap();

    let improved = improve(&design, &technology, &DetailOptions::default()).unwrap();
    assert_eq!(improved.stats.hpwl_after.0, 0);
    verify(&improved.design, &technology).unwrap();
}
