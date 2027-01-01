//! `place::pins` and `ariadne-place-pins`: top-level pins on the die edge.
//! Clearance and optimality are checked here from the written geometry, not
//! from the stage's own slot list.

use ariadne_pnr::def::{self, Blockage, Design, PinRule, PinShape, Placement};
use ariadne_pnr::lef::{self, Technology};
use ariadne_pnr::metrics::pin_bounds;
use ariadne_pnr::place::pins::{place_pins, PinPlaceError, PinPlaceOptions, PlacedPins};
use std::path::{Path, PathBuf};
use std::process::Command;

const TECH: &str = "tests/fixtures/pins/technology.lef";
const CELLS: &str = "tests/fixtures/pins/macros.lef";
const DESIGN: &str = "tests/fixtures/pins/design.def";
const WIDTH: i128 = 100;
const SPACING: i128 = 100;

fn read(path: &str) -> String {
    std::fs::read_to_string(path).unwrap()
}

fn library() -> Technology {
    let mut library = lef::parse(&read(TECH)).unwrap();
    lef::load_cells(&read(CELLS), &mut library).unwrap();
    library
}

fn parse(text: &str) -> Design {
    def::validate(text, &library()).unwrap()
}

fn options() -> PinPlaceOptions {
    PinPlaceOptions {
        hor_layers: vec!["Across".into()],
        ver_layers: vec!["Up".into()],
        depth: None,
    }
}

fn run(design: &Design) -> Result<PlacedPins, PinPlaceError> {
    place_pins(design, &library(), &options())
}

/// The fixture without its blockages and supply wiring, holding `body` as
/// its `COMPONENTS`, `PINS` and `NETS`.
fn open_die(body: &str) -> Design {
    let text = read(DESIGN);
    let head = &text[..text.find("COMPONENTS").unwrap()];
    parse(&format!("{head}{body}END DESIGN\n"))
}

fn rect_of(design: &Design, name: &str) -> (String, [i128; 4]) {
    let pin = design.pins.iter().find(|pin| pin.name == name).unwrap();
    let PinShape::Rect { layer, .. } = &pin.ports[0].shapes[0] else {
        panic!("a rectangle");
    };
    (layer.clone(), pin_bounds(pin).unwrap())
}

fn area_tech() -> String {
    read(TECH)
        .replace("MANUFACTURINGGRID 0.005", "MANUFACTURINGGRID 0.004")
        .replace("WIDTH 0.1 ;", "WIDTH 0.01 ;")
        .replace("END Across", "  AREA 0.000144 ;\nEND Across")
        .replace("END Up", "  AREA 0.000193 ;\nEND Up")
}

/// One pin and one track per edge, so every usable slot appears in the DEF.
fn four_slots(blockages: &str) -> Design {
    let mut design = open_die(&format!(
        "PINS 4 ; - b + NET b ; - r + NET r ; - t + NET t ; - l + NET l ; END PINS\n{blockages}\n"
    ));
    for tracks in &mut design.tracks {
        tracks.count = 1;
    }
    design
}

#[test]
fn pin_area_uses_the_minimum_grid_depth_on_each_layer() {
    let tech = lef::parse(&area_tech()).unwrap();
    let design = four_slots("");
    let placed = place_pins(&design, &tech, &options()).unwrap();
    let written = def::validate(&def::write(&placed.design).unwrap(), &tech).unwrap();
    // WIDTH 10 rounds to 12. Across meets AREA 144 at depth 12. On Up,
    // depth 16 gives only 192, so AREA 193 needs the next grid line.
    for (pin, layer, expected) in [
        ("b", "Up", [192, 0, 204, 20]),
        ("r", "Across", [3988, 192, 4000, 204]),
        ("t", "Up", [192, 3980, 204, 4000]),
        ("l", "Across", [0, 192, 12, 204]),
    ] {
        assert_eq!(rect_of(&written, pin), (layer.into(), expected));
    }
}

#[test]
fn default_depth_without_area_writes_the_width_sized_def() {
    let design = four_slots("");
    let mut expected = design.clone();
    expected.pins = open_die(
        "PINS 4 ;
         - b + NET b + LAYER Up ( -50 0 ) ( 50 100 ) + PLACED ( 200 0 ) N ;
         - r + NET r + LAYER Across ( -100 -50 ) ( 0 50 ) + PLACED ( 4000 200 ) N ;
         - t + NET t + LAYER Up ( -50 -100 ) ( 50 0 ) + PLACED ( 200 4000 ) N ;
         - l + NET l + LAYER Across ( 0 -50 ) ( 100 50 ) + PLACED ( 0 200 ) N ;
         END PINS\n",
    )
    .pins;
    assert_eq!(
        def::write(&run(&design).unwrap().design).unwrap(),
        def::write(&expected).unwrap()
    );
}

#[test]
fn pin_area_depth_must_fit_the_die_and_clear_obstacles() {
    let tech = lef::parse(&area_tech()).unwrap();
    // Both obstacles clear a 12-deep bottom pin. A 20-deep pin comes
    // within the metal spacing of 100 or overlaps the placement blockage.
    for obstacle in [
        "LAYER Up RECT ( 192 116 ) ( 204 120 )",
        "PLACEMENT RECT ( 192 16 ) ( 204 20 )",
    ] {
        let design = four_slots(&format!("BLOCKAGES 1 ; - {obstacle} ; END BLOCKAGES"));
        let error = place_pins(&design, &tech, &options()).unwrap_err();
        assert!(
            matches!(
                error,
                PinPlaceError::TooFewSlots {
                    needed: 4,
                    available: 3
                }
            ),
            "{error}"
        );
    }

    // At width 12 the full 4000-DBU die still falls one square DBU short.
    let tech = lef::parse(&area_tech().replace("0.000193", "0.048001")).unwrap();
    let error = place_pins(&four_slots(""), &tech, &options()).unwrap_err();
    assert!(matches!(error, PinPlaceError::Depth { layer } if layer == "Up"));
}

/// Whether two rectangles touch or are closer than `spacing` on both axes.
fn close(a: [i128; 4], b: [i128; 4], spacing: i128) -> bool {
    let dx = (a[0] - b[2]).max(b[0] - a[2]);
    let dy = (a[1] - b[3]).max(b[1] - a[3]);
    (dx <= 0 && dy <= 0) || (dx < spacing && dy < spacing)
}

/// Every assigned pin has the layer's width, lies in the die on its edge and
/// keeps its spacing from the other pins and from `obstacles`.
fn assert_legal(placed: &PlacedPins, obstacles: &[(&str, [i128; 4])], die: [i128; 4]) {
    let shapes: Vec<_> = placed
        .report
        .assigned
        .iter()
        .map(|pin| rect_of(&placed.design, &pin.name))
        .collect();
    for (index, (layer, rect)) in shapes.iter().enumerate() {
        let [x0, y0, x1, y1] = *rect;
        assert!(x1 - x0 >= WIDTH && y1 - y0 >= WIDTH, "{rect:?}");
        assert!(x0 >= die[0] && y0 >= die[1] && x1 <= die[2] && y1 <= die[3]);
        let on_edge = match layer.as_str() {
            "Across" => x0 == die[0] || x1 == die[2],
            _ => y0 == die[1] || y1 == die[3],
        };
        assert!(on_edge, "{layer} {rect:?}");
        for (other_layer, other) in shapes.iter().skip(index + 1) {
            assert!(layer != other_layer || !close(*rect, *other, SPACING));
        }
        for (other_layer, other) in obstacles {
            assert!(
                layer != other_layer || !close(*rect, *other, SPACING),
                "{layer} {rect:?} beside {other:?}"
            );
        }
    }
}

#[test]
fn assigns_signal_pins_clear_of_what_the_design_holds() {
    let design = parse(&read(DESIGN));
    let placed = run(&design).unwrap();
    let names: Vec<_> = placed
        .report
        .assigned
        .iter()
        .map(|pin| pin.name.as_str())
        .collect();
    assert_eq!(names, ["a", "b", "y", "spare"]);
    assert_eq!(placed.report.unchanged, 3);
    for name in ["fixed", "vdd", "vss"] {
        let find = |design: &Design| design.pins.iter().find(|p| p.name == name).cloned();
        assert_eq!(find(&placed.design), find(&design));
    }
    let mut expected = design.clone();
    expected.pins = placed.design.pins.clone();
    assert_eq!(placed.design, expected, "only pins change");

    let obstacles = [
        ("Up", [0, 0, 1100, 300]),
        ("Across", [0, 850, 4000, 1150]),
        ("Up", [2900, 0, 3100, 4000]),
        ("Across", [0, 2150, 100, 2250]),
    ];
    assert_legal(&placed, &obstacles, [0, 0, 4000, 4000]);

    // The written DEF reads back and repeats.
    let text = def::write(&placed.design).unwrap();
    assert_eq!(parse(&text), placed.design);
    assert_eq!(def::write(&run(&design).unwrap().design).unwrap(), text);
    assert!(run(&placed.design).unwrap().report.assigned.is_empty());
}

#[test]
fn fills_a_crowded_die_legally_up_to_its_capacity() {
    // Tracks closer than width plus spacing, out to the corners.
    let text = read(DESIGN)
        .replace("TRACKS X 200 DO 10 STEP 400", "TRACKS X 0 DO 81 STEP 50")
        .replace("TRACKS Y 200 DO 10 STEP 400", "TRACKS Y 0 DO 81 STEP 50");
    let head = &text[..text.find("COMPONENTS").unwrap()];
    let with_pins = |count: usize| {
        let pins: String = (0..count)
            .map(|i| format!("    - p{i} + NET p{i} ;\n"))
            .collect();
        parse(&format!(
            "{head}PINS {count} ;\n{pins}END PINS\nEND DESIGN\n"
        ))
    };
    let capacity = run(&with_pins(1)).unwrap().report.slots;
    // Centres 200 apart from 50 to 3850: 20 to a side.
    assert_eq!(capacity, 80);
    let placed = run(&with_pins(capacity)).unwrap();
    assert_legal(&placed, &[], [0, 0, 4000, 4000]);
    let error = run(&with_pins(capacity + 1)).unwrap_err();
    assert!(
        matches!(
            error,
            PinPlaceError::TooFewSlots {
                needed: 81,
                available: 80
            }
        ),
        "{error}"
    );
    assert_eq!(
        error.to_string(),
        "too few pin slots: 81 needed, 80 available"
    );
}

#[test]
fn two_layers_of_one_direction_and_blockage_rules_are_honoured() {
    let design = parse(&read(DESIGN).replace("- LAYER Up RECT", "- LAYER Up + SPACING 500 RECT"));
    let placed = run(&design).unwrap();
    for pin in &placed.report.assigned {
        let (layer, rect) = rect_of(&placed.design, &pin.name);
        assert!(layer != "Up" || !close(rect, [0, 0, 1100, 300], 500));
    }
}

#[test]
fn spacing_ranges_take_the_declared_width_of_each_shape() {
    let tech =
        lef::parse(&read(TECH).replace("END Up", "SPACING 0.28 RANGE 0.30 0.60 ; END Up")).unwrap();
    // The bottom slot ends at y=100, and is itself too narrow for the range.
    // The near shape is `drawn` square and declares `near`. A distant one
    // declares `far`, which must neither hide the near width nor add to it.
    for (drawn, near, far, gap, legal) in [
        (100, 300, 700, 200, false),
        (100, 600, 700, 279, false),
        (100, 300, 700, 280, true),
        (100, 700, 700, 200, true),
        (100, 299, 300, 200, true),
        (400, 601, 700, 200, true),
        (400, 299, 700, 200, true),
        (400, 600, 700, 279, false),
        (400, 600, 700, 280, true),
        (601, 601, 700, 200, true),
    ] {
        let (y, half) = (100 + gap, drawn / 2);
        let (right, middle, top) = (150 + drawn, y + half, y + drawn);
        // The same outline as a rectangle and split in two by a vertex.
        let blocked = [
            format!("RECT ( 150 {y} ) ( {right} {top} )"),
            format!(
                "POLYGON ( 150 {y} ) ( {right} {y} ) ( {right} {middle} ) ( {right} {top} )
                 ( 150 {top} )"
            ),
        ]
        .map(|shape| {
            four_slots(&format!(
                "BLOCKAGES 2 ;
                 - LAYER Up + DESIGNRULEWIDTH {near} {shape} ;
                 - LAYER Up + DESIGNRULEWIDTH {far} RECT ( 2000 2000 ) ( 2100 2100 ) ;
                 END BLOCKAGES"
            ))
        });
        let pinned = [
            format!("LAYER Up DESIGNRULEWIDTH {near} ( 0 0 ) ( {drawn} {drawn} )"),
            format!(
                "POLYGON Up DESIGNRULEWIDTH {near} ( 0 0 ) ( {drawn} 0 ) ( {drawn} {half} )
                 ( {drawn} {drawn} ) ( 0 {drawn} )"
            ),
        ]
        .map(|shape| {
            let mut design = four_slots("");
            design.pins.extend(
                open_die(&format!(
                    "PINS 2 ;
                     - far + NET far + LAYER Up DESIGNRULEWIDTH {far} ( 0 0 ) ( 100 100 )
                       + FIXED ( 2000 2000 ) N ;
                     - near + NET near + {shape} + FIXED ( 150 {y} ) N ;
                     END PINS "
                ))
                .pins,
            );
            design
        });
        for design in blocked.into_iter().chain(pinned) {
            let case = format!("{drawn} wide declared {near}, and {far}, at {gap}");
            match place_pins(&design, &tech, &options()) {
                Ok(_) => assert!(legal, "{case}"),
                Err(PinPlaceError::TooFewSlots {
                    needed: 4,
                    available: 3,
                }) => assert!(!legal, "{case}"),
                Err(error) => panic!("{case}: {error}"),
            }
        }
    }
}

#[test]
fn a_negative_declared_width_is_refused() {
    let mut design = four_slots(
        "BLOCKAGES 1 ;
         - LAYER Up + DESIGNRULEWIDTH 400 RECT ( 150 300 ) ( 550 700 ) ;
         END BLOCKAGES",
    );
    let Blockage::Layer(blockage) = &mut design.blockages[0] else {
        panic!("a layer blockage");
    };
    blockage.rule = Some(PinRule::DesignRuleWidth(-1));
    let error = run(&design).unwrap_err();
    assert!(
        matches!(&error, PinPlaceError::Undrawn(why) if why.contains("DESIGNRULEWIDTH")),
        "{error}"
    );
}

/// Twice the centre of every slot of an empty 4000 die with tracks at
/// `200 + 400 i`.
fn empty_die_slots() -> Vec<(i128, i128)> {
    (0..10)
        .map(|i| 200 + 400 * i)
        .flat_map(|t| [(100, 2 * t), (7900, 2 * t), (2 * t, 100), (2 * t, 7900)])
        .collect()
}

fn hpwl(points: impl IntoIterator<Item = (i128, i128)>) -> i128 {
    let (mut x0, mut y0, mut x1, mut y1) = (i128::MAX, i128::MAX, i128::MIN, i128::MIN);
    for (x, y) in points {
        (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
    }
    x1 - x0 + y1 - y0
}

#[test]
fn matches_the_exhaustive_optimum_and_beats_spreading() {
    // u0 and u1 sit on the same spot by the left edge, so their pins compete.
    // Twice the pin centres: A of a cell at (200, 1600) is (500, 4200).
    let body = "COMPONENTS 3 ;
        - u0 Buf + PLACED ( 200 1600 ) N ;
        - u1 Buf + PLACED ( 200 1600 ) N ;
        - u2 Buf + PLACED ( 3400 3000 ) N ;
    END COMPONENTS
    PINS 3 ;
        - p + NET p ; - q + NET q ; - r + NET r ;
    END PINS
    NETS 3 ;
        - p ( PIN p ) ( u0 A ) ;
        - q ( PIN q ) ( u1 A ) ( u0 Y ) ;
        - r ( PIN r ) ( u2 Y ) ( u1 Y ) ;
    END NETS
    ";
    let fixed: [&[(i128, i128)]; 3] = [
        &[(500, 4200)],
        &[(500, 4200), (1100, 4200)],
        &[(7500, 7000), (1100, 4200)],
    ];
    let slots = empty_die_slots();
    let mut best = i128::MAX;
    for (i, &p) in slots.iter().enumerate() {
        for (j, &q) in slots.iter().enumerate() {
            for (k, &r) in slots.iter().enumerate() {
                if i != j && i != k && j != k {
                    let total: i128 = [p, q, r]
                        .iter()
                        .zip(fixed)
                        .map(|(&at, net)| hpwl(net.iter().copied().chain([at])))
                        .sum();
                    best = best.min(total);
                }
            }
        }
    }
    let placed = run(&open_die(body)).unwrap();
    assert_eq!(placed.report.slots, slots.len());
    assert_eq!(placed.report.hpwl_half_dbu, best);
    let written: i128 = ["p", "q", "r"]
        .iter()
        .zip(fixed)
        .map(|(name, net)| {
            let [x0, y0, x1, y1] = rect_of(&placed.design, name).1;
            hpwl(net.iter().copied().chain([(x0 + x1, y0 + y1)]))
        })
        .sum();
    assert_eq!(written, best);

    // The baseline ignores connectivity: the same pins with no located cell,
    // which are spread along the edge in PINS order.
    let unplaced = body
        .replace("+ PLACED ( 200 1600 ) N", "")
        .replace("+ PLACED ( 3400 3000 ) N", "");
    let spread = run(&open_die(&unplaced)).unwrap();
    assert_eq!(spread.report.anchored, 0);
    let baseline: i128 = ["p", "q", "r"]
        .iter()
        .zip(fixed)
        .map(|(name, net)| {
            let [x0, y0, x1, y1] = rect_of(&spread.design, name).1;
            hpwl(net.iter().copied().chain([(x0 + x1, y0 + y1)]))
        })
        .sum();
    assert!(best < baseline, "{best} {baseline}");
}

#[test]
fn unplaced_cells_are_left_out_and_free_pins_are_spread() {
    let body = "COMPONENTS 2 ;
        - u0 Buf + PLACED ( 200 1000 ) N ;
        - u1 Buf ;
    END COMPONENTS
    PINS 4 ;
        - near + NET near ; - far + NET far ; - s + NET s ; - t + NET t ;
    END PINS
    NETS 2 ;
        - near ( PIN near ) ( u0 A ) ( u1 A ) ;
        - far ( PIN far ) ( u1 Y ) ;
    END NETS
    ";
    let placed = run(&open_die(body)).unwrap();
    assert_eq!(placed.report.anchored, 1);
    // By the placed cell, whatever the unplaced one does later.
    let [x0, y0, x1, y1] = rect_of(&placed.design, "near").1;
    assert_eq!([x0, y0, x1, y1], [0, 1350, 100, 1450]);
    // The other three are apart from each other.
    let free: Vec<_> = ["far", "s", "t"]
        .iter()
        .map(|name| rect_of(&placed.design, name).1)
        .collect();
    for (i, a) in free.iter().enumerate() {
        for b in &free[i + 1..] {
            assert!(!close(*a, *b, 2000), "{a:?} {b:?}");
        }
    }
}

#[test]
fn pins_that_share_a_net_are_drawn_together() {
    let body = "PINS 2 ;
        - in + NET through ; - out + NET through ;
    END PINS
    NETS 1 ;
        - through ( PIN in ) ( PIN out ) ;
    END NETS
    ";
    let placed = run(&open_die(body)).unwrap();
    assert_eq!(placed.report.coupled, 2);
    assert!(!placed.report.refinement_limited);
    // The tracks on either side of a corner: centres (200, 50) and
    // (50, 200), closer than two tracks of one edge.
    assert_eq!(placed.report.hpwl_half_dbu, 600);
}

#[test]
fn refuses_what_it_cannot_place_with_a_typed_error() {
    let design = parse(&read(DESIGN));
    let with = |change: &dyn Fn(&mut PinPlaceOptions)| {
        let mut options = options();
        change(&mut options);
        place_pins(&design, &library(), &options).unwrap_err()
    };
    assert!(matches!(
        with(&|o| o.hor_layers.clear()),
        PinPlaceError::NoLayer("horizontal")
    ));
    assert!(matches!(
        with(&|o| o.ver_layers = vec!["Nowhere".into()]),
        PinPlaceError::UnknownLayer(_)
    ));
    assert!(matches!(
        with(&|o| o.ver_layers = vec!["Cut".into()]),
        PinPlaceError::NotRouting(_)
    ));
    assert!(matches!(
        with(&|o| o.ver_layers = vec!["Across".into()]),
        PinPlaceError::WrongDirection { .. }
    ));
    assert!(matches!(
        with(&|o| o.depth = Some(50)),
        PinPlaceError::Depth { .. }
    ));

    let refuse = |from: &str, to: &str| {
        let text = read(DESIGN).replace(from, to);
        run(&parse(&text)).unwrap_err()
    };
    assert!(matches!(
        refuse("TRACKS X 200 DO 10 STEP 400 LAYER Up ;\n", ""),
        PinPlaceError::MissingTracks(layer) if layer == "Up"
    ));
    for outline in [
        "( 0 0 ) ( 0 4000 ) ( 4000 4000 ) ( 4000 2000 ) ( 2000 2000 ) ( 2000 0 )",
        "( 0 0 ) ( 0 4000 )",
    ] {
        let error = refuse("( 0 0 ) ( 4000 4000 ) ;", &format!("{outline} ;"));
        assert!(matches!(error, PinPlaceError::NonRectangularDie), "{error}");
    }
    assert!(matches!(
        refuse(
            "+ FIXED ( 0 2200 ) N ;",
            "+ FIXED ( 0 2200 ) N + PORT + LAYER Up ( 0 0 ) ( 100 100 ) ;"
        ),
        PinPlaceError::PartlyPlacedPin(pin) if pin == "fixed"
    ));
}

#[test]
fn refuses_metal_it_cannot_draw() {
    let mut design = parse(&read(DESIGN));
    design.special_nets[0].routes[0].segments[0].width = None;
    let error = run(&design).unwrap_err();
    assert!(matches!(error, PinPlaceError::Undrawn(_)), "{error}");
}

#[test]
fn the_router_reaches_placed_pins_over_a_clear_track() {
    let placed = run(&parse(&read(DESIGN))).unwrap();
    let inputs = ariadne_pnr::route::inputs::derive(&placed.design, &library()).unwrap();
    // `b` faces pin metal of `u1` and this library has no via to leave the
    // layer by: clearance, not routability, is what the stage checks.
    for name in ["PIN a", "PIN y"] {
        let terminal = inputs
            .nets
            .iter()
            .flat_map(|net| &net.terminals)
            .find(|terminal| terminal.label == name)
            .unwrap();
        assert!(!terminal.access.is_empty(), "{terminal:?}");
    }
}

fn scratch(name: &str) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("pin-place-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn command(binary: &str, tech: &Path, def: &Path, def_out: &Path) -> Command {
    let mut command = Command::new(binary);
    command
        .arg("--lef")
        .arg(tech)
        .args(["--lef", CELLS, "--def"])
        .arg(def)
        .arg("--def-out")
        .arg(def_out);
    command
}

fn place_command(tech: &Path, def: &Path, def_out: &Path) -> Command {
    let mut command = command(env!("CARGO_BIN_EXE_ariadne-place-pins"), tech, def, def_out);
    command.args(["--hor-layer", "Across", "--ver-layer", "Up"]);
    command
}

#[test]
fn explicit_pin_area_depth_is_checked_after_grid_rounding() {
    let tech = area_tech();
    let design = four_slots("");
    let shallow = PinPlaceOptions {
        depth: Some(16),
        ..options()
    };
    let error = place_pins(&design, &lef::parse(&tech).unwrap(), &shallow).unwrap_err();
    assert!(matches!(error, PinPlaceError::MinArea { layer, required_depth: 20 } if layer == "Up"));

    let dir = scratch("area-depth");
    let lef = dir.join("tech.lef");
    let input = dir.join("in.def");
    let def_out = dir.join("out.def");
    std::fs::write(&lef, tech).unwrap();
    std::fs::write(&input, def::write(&design).unwrap()).unwrap();
    let place = |depth| {
        place_command(&lef, &input, &def_out)
            .args(["--depth", depth])
            .output()
            .unwrap()
    };
    let refused = place("16");
    assert_eq!(refused.status.code(), Some(1), "{refused:?}");
    let message = String::from_utf8(refused.stderr).unwrap();
    assert!(
        message.contains("Up") && message.contains("AREA"),
        "{message}"
    );
    assert!(refused.stdout.is_empty());
    assert!(!def_out.exists());

    let accepted = place("17");
    assert!(accepted.status.success(), "{accepted:?}");
    let written = parse(&std::fs::read_to_string(def_out).unwrap());
    for (pin, expected) in [
        ("b", (12, 20)),
        ("t", (12, 20)),
        ("r", (20, 12)),
        ("l", (20, 12)),
    ] {
        let (_, [x0, y0, x1, y1]) = rect_of(&written, pin);
        assert_eq!((x1 - x0, y1 - y0), expected);
    }
}

#[test]
fn the_command_writes_the_library_result_and_the_placer_accepts_it() {
    let dir = scratch("command");
    let first = dir.join("first.def");
    let output = place_command(TECH.as_ref(), DESIGN.as_ref(), &first)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let library_result = run(&parse(&read(DESIGN))).unwrap();
    let written = format!("{}\n", def::write(&library_result.design).unwrap());
    assert_eq!(std::fs::read_to_string(&first).unwrap(), written);
    assert_eq!(
        String::from_utf8(output.stdout.clone()).unwrap(),
        format!("{}\n", library_result.report.to_json())
    );

    let second = dir.join("second.def");
    let again = place_command(TECH.as_ref(), DESIGN.as_ref(), &second)
        .output()
        .unwrap();
    assert_eq!(again.stdout, output.stdout);
    assert_eq!(std::fs::read(&second).unwrap(), written.as_bytes());

    let placed = command(
        env!("CARGO_BIN_EXE_ariadne-place"),
        TECH.as_ref(),
        &first,
        &dir.join("placed.def"),
    )
    .output()
    .unwrap();
    // `fixed`, `vdd` and `vss` are on no net of NETS, so the unplaced supply
    // pins do not stop the placer.
    assert!(placed.status.success(), "{placed:?}");
    assert!(parse(&written)
        .pins
        .iter()
        .any(|pin| pin.name == "a" && pin.ports[0].placement != Placement::Unplaced));
}

#[test]
fn the_command_writes_nothing_when_refused() {
    let dir = scratch("refused");
    let input = dir.join("input.def");
    let text = read(DESIGN).replace("DO 10 STEP 400", "DO 1 STEP 400");
    std::fs::write(&input, text).unwrap();
    let def_out = dir.join("out.def");
    let output = place_command(TECH.as_ref(), &input, &def_out)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let message = String::from_utf8(output.stderr).unwrap();
    assert!(
        message.contains("needed") && message.contains("available"),
        "{message}"
    );
    assert!(output.stdout.is_empty());
    assert!(!def_out.exists());
}

#[test]
fn openroad_reads_the_written_def() {
    if Command::new("openroad").arg("-version").output().is_err() {
        eprintln!("openroad is not installed; the oracle check is skipped");
        return;
    }
    let dir = scratch("openroad");
    for (source, name) in [(TECH, "technology.lef"), (CELLS, "macros.lef")] {
        std::fs::copy(source, dir.join(name)).unwrap();
    }
    let placed = run(&parse(&read(DESIGN))).unwrap();
    std::fs::write(dir.join("placed.def"), def::write(&placed.design).unwrap()).unwrap();
    std::fs::write(
        dir.join("read.tcl"),
        "read_lef technology.lef\nread_lef macros.lef\nread_def placed.def\n\
         foreach t [[ord::get_db_block] getBTerms] { set b [$t getBBox]; puts \"ARIADNE BT [$t getName] [$b xMin] [$b yMin] [$b xMax] [$b yMax]\" }\n\
         exit 0\n",
    )
    .unwrap();
    let output = Command::new("openroad")
        .args(["-no_init", "-exit", "read.tcl"])
        .current_dir(&dir)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&output.stdout);
    for name in ["a", "b", "y", "spare"] {
        let [x0, y0, x1, y1] = rect_of(&placed.design, name).1;
        let line = format!("ARIADNE BT {name} {x0} {y0} {x1} {y1}");
        assert!(text.contains(&line), "{line}\n{text}");
    }
}
