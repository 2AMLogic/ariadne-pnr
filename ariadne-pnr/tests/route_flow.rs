//! The routing flow on the SKY130-like routing fixture: GCell guides in
//! database units, detailed routes inside them, the `+ ROUTED` wiring in the
//! DEF, and three independent judges of that wiring: `ariadne-check`, an
//! OpenROAD import and a `klt drc` deck on a stream of the DEF's route
//! geometry. The tests that name [`with_openroad`], [`with_klt`] and
//! [`with_drc`] need those tools on `PATH`; without them they print `SKIPPED`
//! and return, which is not evidence of a verdict.

#[path = "route/guide_containment.rs"]
mod guide_containment;

#[path = "json/mod.rs"]
mod json;

use ariadne_pnr::check::{self, Gate, Status};
use ariadne_pnr::def::{self, Route, RoutePoint, RouteSegment, RouteStatus};
use ariadne_pnr::gds::{self, LayerMap, Stream};
use ariadne_pnr::lef;
use ariadne_pnr::route::detailed::{self, DetailedError};
use ariadne_pnr::route::flow::{self, Error, Options, Routed};
use ariadne_pnr::route::global::{self, Edge, EdgeKind, Node, Routing as Coarse, Schedule};
use ariadne_pnr::route::{inputs, supply};
use json::Json;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

const TECH: &str = include_str!("fixtures/sky130_like/technology.lef");
const CELLS: &str = include_str!("fixtures/routed/macros.lef");
const DEF: &str = include_str!("fixtures/routed/design.def");
const TIGHT: &str = include_str!("fixtures/routed/tight.def");
const LAYER_MAP: &str = include_str!("fixtures/routed/layer_map.json");
const RULES: &str = include_str!("fixtures/routed/route.rules");
const DECK: &str = include_str!("fixtures/routed/route.drc");
const IMPORT: &str = include_str!("routed-import.tcl");
/// The obstacle of the fixture on every signal layer, in database units.
const OBSTACLE: [i64; 4] = [5600, 0, 7700, 2700];
/// The signal layers of the fixture: each one's GDSII layer and LEF name.
const SIGNAL_LAYERS: [(i16, &str); 4] = [(1, "Lok"), (3, "S1"), (5, "S2"), (7, "S3")];

fn library() -> lef::Technology {
    library_with_tech(TECH)
}

fn library_with_tech(tech: &str) -> lef::Technology {
    let mut library = lef::parse(tech).expect("the technology LEF reads");
    library
        .macros
        .extend(lef::parse(CELLS).expect("the cell LEF reads").macros);
    library
}

fn design(text: &str) -> def::Design {
    def::parse(text).expect("the DEF reads")
}

fn routed() -> Routed {
    flow::route(&design(DEF), &library(), &Options::default()).expect("the fixture routes")
}

fn written(design: &def::Design) -> String {
    def::write(design).expect("the DEF writes")
}

fn routed_text() -> String {
    written(&routed().design)
}

fn map() -> LayerMap {
    LayerMap::parse_json(LAYER_MAP).expect("the layer map reads")
}

fn stream(text: &str) -> Stream {
    gds::route_geometry(&design(text), &library(), &map()).expect("the DEF streams")
}

fn temp(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("ariadne-route-flow-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a temporary directory");
    dir
}

fn on_path(tool: &str, flag: &str) -> bool {
    Command::new(tool)
        .arg(flag)
        .output()
        .is_ok_and(|out| out.status.success())
}

fn with_openroad() -> bool {
    let ready = on_path("openroad", "-version");
    if !ready {
        eprintln!("SKIPPED: this test needs openroad on PATH and it is not installed");
    }
    ready
}

fn with_klt() -> bool {
    let ready = on_path("klt", "--version");
    if !ready {
        eprintln!("SKIPPED: this test needs klt on PATH and it is not installed");
    }
    ready
}

/// `klt drc` on a deck given by file needs `klt` and a standalone `klayout`.
fn with_drc() -> bool {
    let ready = with_klt() && on_path("klayout", "-v");
    if !ready {
        eprintln!("SKIPPED: this test needs klt and a standalone klayout on PATH");
    }
    ready
}

/// The `nets_routed` gate of `ariadne-check` on the DEF `text`, with the
/// tools named as absent so that only the DEF checks judge.
fn nets_routed(dir: &Path, text: &str) -> Gate {
    std::fs::write(dir.join("technology.lef"), TECH).expect("the LEF writes");
    std::fs::write(dir.join("macros.lef"), CELLS).expect("the LEF writes");
    std::fs::write(dir.join("routed.def"), text).expect("the DEF writes");
    let request = r#"{ "schema":"ariadne-pnr/check-request/1", "top":"AriadneRouted",
        "inputs":{"netlist":"none.v","def":"routed.def","lef":["technology.lef","macros.lef"],
                  "liberty":["none.lib"]},
        "submission":{"def":"routed.def","netlist":"none.v"},
        "tools":{"yosys":{"binary":"ariadne-no-yosys"}, "klt":{"binary":"ariadne-no-klt"},
                 "openroad":{"binary":"ariadne-no-openroad"}} }"#;
    let report = check::run(&check::parse_request(request, dir).expect("the request reads"));
    report
        .gates
        .into_iter()
        .find(|gate| gate.name == "nets_routed")
        .expect("the gate")
}

fn codes(gate: &Gate, status: Status, code: &str) -> usize {
    gate.checks
        .iter()
        .map(|check| check.status())
        .zip(gate.checks.iter())
        .filter(|(found, _)| *found == status)
        .flat_map(|(_, check)| check.findings.iter().map(move |f| (check, f)))
        .filter(|(_, f)| f.code == code)
        .count()
}

/// A `+ ROUTED` wire of one point on `net`, through `edit`.
fn add_wire(text: &str, net: &str, layer: &str, from: (i64, i64), to: (i64, i64)) -> String {
    let mut design = design(text);
    let point = |location| RoutePoint {
        location,
        extension: Some(0),
        vias: Vec::new(),
        patches: Vec::new(),
    };
    design
        .nets
        .iter_mut()
        .find(|known| known.name == net)
        .expect("the net")
        .routes
        .push(Route {
            status: RouteStatus::Routed,
            segments: vec![RouteSegment {
                layer: layer.to_owned(),
                width: None,
                taper: None,
                shape: None,
                points: vec![point(from), point(to)],
            }],
        });
    written(&design)
}

/// Remove the vias of the emitted net while preserving every wire on its
/// stated layer. A path consisting solely of a via has no remaining geometry.
fn without_vias(text: &str, net: &str) -> String {
    let mut design = design(text);
    let record = design
        .nets
        .iter_mut()
        .find(|known| known.name == net)
        .unwrap();
    for route in &mut record.routes {
        for segment in &mut route.segments {
            for point in &mut segment.points {
                point.vias.clear();
            }
        }
        route
            .segments
            .retain(|s| s.points.len() > 1 || !s.points[0].patches.is_empty());
    }
    record.routes.retain(|r| !r.segments.is_empty());
    written(&design)
}

/// The signal-net rectangles on a signal layer that meet the obstacle. The
/// supply rails cross it.
fn through_obstacle(stream: &Stream) -> Vec<(String, i16)> {
    stream
        .shapes
        .iter()
        .filter(|shape| {
            let [x0, y0, x1, y1] = shape.rect;
            let [a, b, c, d] = OBSTACLE;
            !["vdd", "vss"].contains(&shape.net.as_str())
                && SIGNAL_LAYERS.iter().any(|(layer, _)| *layer == shape.layer)
                && x0 < c
                && a < x1
                && y0 < d
                && b < y1
        })
        .map(|shape| (shape.net.clone(), shape.layer))
        .collect()
}

#[test]
fn guides_are_the_dbu_cells_of_each_coarse_edge() {
    let supply = supply::supply(
        &design(DEF),
        &library(),
        1,
        supply::PlacedObstructions::Included,
    )
    .expect("the supply derives");
    assert_eq!(supply.layers(), ["Lok", "S1", "S2", "S3"]);
    assert_eq!((supply.x_lines()[1], supply.y_lines()[1]), (700, 700));
    let cell = |x, y, layer| Node { x, y, layer };
    let wire = |from, kind| Edge { from, kind };
    // S1 is vertical: its edge joins rows 3 and 4 of column 2.
    // S2 is horizontal: its edge joins columns 2 and 3 of row 3.
    let coarse = Coarse {
        converged: true,
        iterations: 1,
        routes: vec![vec![
            wire(cell(2, 3, 1), EdgeKind::Wire),
            wire(cell(2, 3, 2), EdgeKind::Wire),
            wire(cell(2, 3, 1), EdgeKind::Via),
        ]],
        edge_use: Vec::new(),
        total_overuse: 0,
        overused_edges: 0,
        worst_edges: Vec::new(),
        history: Vec::new(),
        history_dropped: 0,
        wirelength: 2,
        vias: 1,
    };
    let candidates = [BTreeSet::from([
        cell(2, 3, 1),
        cell(2, 4, 1),
        cell(5, 0, 2),
    ])];
    let guides = flow::guides(&supply, &candidates, &coarse).unwrap();
    let rect = |x0, y0, x1, y1| ariadne_pnr::route::detailed::Rect { x0, y0, x1, y1 };
    assert_eq!(
        guides.nets[0],
        [
            flow::GuideCell {
                layer: 1,
                rect: rect(1400, 2100, 2100, 2800)
            },
            flow::GuideCell {
                layer: 1,
                rect: rect(1400, 2800, 2100, 3500)
            },
            flow::GuideCell {
                layer: 2,
                rect: rect(1400, 2100, 2100, 2800)
            },
            flow::GuideCell {
                layer: 2,
                rect: rect(2100, 2100, 2800, 2800)
            },
            flow::GuideCell {
                layer: 2,
                rect: rect(3500, 0, 4200, 700)
            },
        ]
    );
    assert_eq!(guides.region(0).len(), 5);
    assert_eq!(
        guides.cells_by_layer(supply.layers()),
        [("S1".to_owned(), 2), ("S2".to_owned(), 3)]
    );
}

#[test]
fn guide_handoffs_require_one_guide_per_net() {
    use ariadne_pnr::route::detailed::DetailedError;

    let design = design(DEF);
    let lib = library();
    let inputs = inputs::derive(&design, &lib).unwrap();
    let supply = supply::supply(&design, &lib, 1, supply::PlacedObstructions::Included).unwrap();
    let routed = flow::route(&design, &lib, &Options::default()).unwrap();
    let regions = routed.guides.layered(&inputs, &supply).unwrap();
    let options = Options::default().detailed;
    assert_eq!(inputs.nets.len(), 5);
    for count in [0, 1, 4, 6] {
        let candidates = vec![BTreeSet::new(); count];
        assert_eq!(
            flow::guides(&supply, &candidates, &routed.coarse),
            Err(Error::CandidateSetCount {
                routes: 5,
                candidate_sets: count
            })
        );
        let partial = flow::Guides {
            nets: vec![routed.guides.nets[0].clone(); count],
        };
        let error = DetailedError::GuideCount {
            nets: 5,
            guides: count,
        };
        assert_eq!(partial.layered(&inputs, &supply), Err(error.clone()));
        assert_eq!(
            inputs.route_guided(&vec![regions[0].clone(); count], &options),
            Err(error)
        );
    }
    let mut missing = regions;
    missing[1].clear();
    assert_eq!(
        inputs.route_guided(&missing, &options),
        Err(DetailedError::EmptyGuide { net: 1 })
    );
    assert!(inputs.route(&options).unwrap().success);
}

#[test]
fn guides_reject_cells_and_edges_outside_the_supplied_grid() {
    let lib = library();
    let routed = routed();
    let mut coarse = routed.coarse;
    let changed = design(&DEF.replace("X 0 DO 13 STEP 700", "X 0 DO 7 STEP 1400"));
    let supply = supply::supply(&changed, &lib, 1, supply::PlacedObstructions::Included).unwrap();
    let inputs = inputs::derive(&changed, &lib).unwrap();
    let mut candidates: Vec<BTreeSet<Node>> = inputs
        .nets
        .iter()
        .map(|net| {
            net.terminals
                .iter()
                .flat_map(|terminal| &terminal.access)
                .map(|access| {
                    let (x, y) = supply.cell(access.node.x, access.node.y).unwrap();
                    Node {
                        x,
                        y,
                        layer: supply.layer(inputs.layer_name(access.node.layer)).unwrap(),
                    }
                })
                .collect()
        })
        .collect();
    // The expanded guide also checks its input if callers reuse GuideCells
    // from the old grid, or provide an out-of-range layer themselves.
    assert!(matches!(
        routed.guides.layered(&inputs, &supply),
        Err(ariadne_pnr::route::detailed::DetailedError::BadRect { .. })
    ));
    assert_eq!(candidates.len(), coarse.routes.len());
    assert!(matches!(
        flow::guides(&supply, &candidates, &coarse),
        Err(Error::GuideEdgeOutsideGrid { .. })
    ));
    for tree in &mut coarse.routes {
        tree.clear();
    }
    let cell = |x, y, layer| Node { x, y, layer };
    for outside in [
        cell(6, 0, 0),
        cell(0, 9, 0),
        cell(0, 0, 4),
        cell(usize::MAX, 0, 1),
    ] {
        candidates[1].insert(outside);
        assert_eq!(
            flow::guides(&supply, &candidates, &coarse),
            Err(Error::GuideCandidateOutsideGrid {
                net: 1,
                cell: outside
            })
        );
        candidates[1].remove(&outside);
    }
    let mut guides = flow::guides(&supply, &candidates, &coarse).unwrap();
    assert!(guides.layered(&inputs, &supply).is_ok());
    guides.nets[1][0].layer = supply.layers().len();
    assert_eq!(
        guides.layered(&inputs, &supply),
        Err(ariadne_pnr::route::detailed::DetailedError::BadRect { net: 1, rect: 0 })
    );
    for (from, kind) in [
        (cell(5, 0, 2), EdgeKind::Wire), // horizontal edge past the last column
        (cell(0, 8, 1), EdgeKind::Wire), // vertical edge past the last row
        (cell(0, 0, 3), EdgeKind::Via),  // no layer above the last
        (cell(0, 0, usize::MAX), EdgeKind::Via),
        (cell(usize::MAX, 0, 2), EdgeKind::Wire),
    ] {
        let edge = Edge { from, kind };
        coarse.routes[2] = vec![edge];
        assert_eq!(
            flow::guides(&supply, &candidates, &coarse),
            Err(Error::GuideEdgeOutsideGrid { net: 2, edge })
        );
    }
}

/// The GCell columns 8 to 10 hold no coarse capacity on any signal layer
/// across the obstacle's rows, while the columns beside it keep theirs. Lok
/// has no `TRACKS` statement and no capacity anywhere.
#[test]
fn the_obstacle_leaves_no_capacity_on_its_layers() {
    let supply = supply::supply(
        &design(DEF),
        &library(),
        1,
        supply::PlacedObstructions::Included,
    )
    .expect("the supply derives");
    for (_, name) in SIGNAL_LAYERS {
        let layer = supply.layer(name).expect("the layer is in the stack");
        let vertical = supply.grid().direction(layer) == Some(global::Direction::Vertical);
        let (inside, beside) = if vertical {
            (Node { x: 8, y: 1, layer }, Node { x: 8, y: 5, layer })
        } else {
            (Node { x: 8, y: 1, layer }, Node { x: 4, y: 1, layer })
        };
        let wire = |from| Edge {
            from,
            kind: EdgeKind::Wire,
        };
        assert_eq!(supply.grid().capacity(wire(inside)), Some(0), "{name}");
        let capacity = supply
            .grid()
            .capacity(wire(beside))
            .expect("an edge of the grid");
        if name == "Lok" {
            assert_eq!(capacity, 0);
        } else {
            assert!(capacity > 0, "{name}");
        }
    }
}

/// The supply counts the `OBS` of the placed cells and the metal of `vdd`
/// and `vss`, each by hand: u0's `OBS` covers the two `S1` tracks of
/// column 0, x = 210 and 630, over y in [280, 1120], which meets the spans
/// of the column's edges from rows 0 and 1 and not from row 2; the `OBS`
/// of u1 and u2 together cover both tracks of column 2. The `S2`
/// rail of `vss` at y = 70 runs along track 140 of row 0, the rail of
/// `vdd` at y = 2730 along track 2660 of row 3 and the second rail of
/// `vss` at y = 5530 along track 5460 of row 7. The `S3` drop of `vss` at
/// x = 210 takes track 210 of column 0 from every edge below row 8, and
/// the short drop of `vdd` at x = 8190 takes track 8190 of column 11 from
/// the edges whose spans meet y in [2730, 3010]. Without the option a
/// placed cell's `OBS` counts for nothing, and a via edge stays unlimited.
#[test]
fn the_supply_counts_placed_cell_obstructions_and_the_rails() {
    let (design, lib) = (design(DEF), library());
    let included = supply::supply(&design, &lib, 1, supply::PlacedObstructions::Included).unwrap();
    let excluded = supply::supply(&design, &lib, 1, supply::PlacedObstructions::Excluded).unwrap();
    let (s1, s2, s3) = (1, 2, 3);
    let wire = |x, y, layer| Edge {
        from: Node { x, y, layer },
        kind: EdgeKind::Wire,
    };
    let via = |x, y, layer| Edge {
        from: Node { x, y, layer },
        kind: EdgeKind::Via,
    };
    let (counted, plain) = (included.grid(), excluded.grid());
    assert_eq!(
        [
            counted.capacity(wire(0, 0, s1)),
            counted.capacity(wire(0, 1, s1)),
            counted.capacity(wire(0, 2, s1)),
            counted.capacity(wire(2, 0, s1)),
        ],
        [Some(0), Some(0), Some(2), Some(0)],
        "u0 takes both tracks of column 0, u1 with u2 those of column 2, below row 2"
    );
    assert_eq!(
        [
            plain.capacity(wire(0, 0, s1)),
            plain.capacity(wire(0, 1, s1)),
            plain.capacity(wire(0, 2, s1)),
        ],
        [Some(2), Some(2), Some(2)],
        "without the option the placed cells' OBS count for nothing"
    );
    assert_eq!(
        [
            counted.capacity(wire(0, 0, s2)),
            counted.capacity(wire(0, 3, s2)),
            counted.capacity(wire(0, 7, s2)),
            counted.capacity(wire(0, 1, s2)),
        ],
        [Some(1), Some(2), Some(2), Some(3)],
        "a rail takes one track of rows 0, 3 and 7, and none of row 1"
    );
    for (x, y) in [(0, 0), (5, 3), (11, 7)] {
        assert_eq!(
            plain.capacity(wire(x, y, s2)),
            counted.capacity(wire(x, y, s2)),
            "the rails are no placed cells, at ({x}, {y})"
        );
    }
    assert_eq!(
        [
            counted.capacity(wire(0, 0, s3)),
            counted.capacity(wire(0, 7, s3)),
            counted.capacity(wire(2, 0, s3)),
            counted.capacity(wire(11, 2, s3)),
            counted.capacity(wire(11, 4, s3)),
            counted.capacity(wire(11, 5, s3)),
        ],
        [Some(1), Some(1), Some(2), Some(1), Some(1), Some(2)],
        "the long drop takes the first track of column 0 below row 8, the short one that of column 11 over rows 2 to 4"
    );
    assert_eq!(counted.capacity(via(0, 0, s2)), Some(global::UNLIMITED));
}

/// Two pins on the only `S2` track of row 0, three columns apart, and a
/// `SPECIALNETS` strap between them on that track. Without the strap the
/// coarse route takes the two direct edges; with it, the strap has taken
/// the last track of both, and the coarse route detours over `S1`, the
/// `S2` track of row 1 and `S1` again. The detailed route inside that
/// guide reaches the track of row 1 from the pins by its jogs, stays clear
/// of the strap, and the checker's own reader passes it: the pins stay
/// reachable beside the strap.
#[test]
fn a_strap_that_takes_the_last_track_of_an_edge_forces_a_detour() {
    let text = |special: &str| {
        def::validate(
            &format!(
                "VERSION 5.8 ; DESIGN strap ; UNITS DISTANCE MICRONS 1000 ;
                DIEAREA ( 0 0 ) ( 2800 2100 ) ;
                GCELLGRID X 0 DO 4 STEP 700 ;
                GCELLGRID Y 0 DO 3 STEP 700 ;
                TRACKS X 210 DO 3 STEP 700 LAYER S1 ;
                TRACKS Y 350 DO 2 STEP 700 LAYER S2 ;
                PINS 2 ;
                - a + NET n + LAYER S2 ( -70 -70 ) ( 70 70 ) + PLACED ( 210 350 ) N ;
                - b + NET n + LAYER S2 ( -70 -70 ) ( 70 70 ) + PLACED ( 1610 350 ) N ;
                END PINS
                NETS 1 ; - n ( PIN a ) ( PIN b ) ; END NETS
                SPECIALNETS 1 ;
                - vdd + USE POWER {special} ;
                END SPECIALNETS END DESIGN"
            ),
            &library(),
        )
        .expect("the DEF reads")
    };
    let lib = library();
    let (clear, strapped) = ((text("")), text("+ ROUTED S2 140 ( 700 350 ) ( 1400 350 )"));
    let (s1, s2) = (1, 2);
    let wire = |x, y, layer| Edge {
        from: Node { x, y, layer },
        kind: EdgeKind::Wire,
    };
    let derived = |design: &def::Design| {
        supply::supply(design, &lib, 1, supply::PlacedObstructions::Included).unwrap()
    };
    let capacity = |design: &def::Design, edge| derived(design).grid().capacity(edge);
    assert_eq!(capacity(&clear, wire(0, 0, s2)), Some(1));
    assert_eq!(capacity(&clear, wire(1, 0, s2)), Some(1));
    assert_eq!(
        capacity(&strapped, wire(0, 0, s2)),
        Some(0),
        "the strap reaches x in [700, 1400], inside the span [0, 1400) of edge (0, 0)"
    );
    assert_eq!(
        capacity(&strapped, wire(1, 0, s2)),
        Some(0),
        "and inside the span [700, 2100) of edge (1, 0)"
    );
    assert_eq!(capacity(&strapped, wire(0, 1, s2)), Some(1));
    let used = |coarse: &Coarse, edge| {
        coarse
            .edge_use
            .iter()
            .find(|used| used.edge == edge)
            .map_or(0, |used| used.usage)
    };
    let options = Options::default();
    let direct = flow::route(&clear, &lib, &options).expect("the net routes");
    assert_eq!(
        (direct.coarse.vias, direct.coarse.wirelength),
        (0, 2),
        "{:?}",
        direct.coarse.routes
    );
    assert_eq!(used(&direct.coarse, wire(0, 0, s2)), 1);
    assert_eq!(used(&direct.coarse, wire(1, 0, s2)), 1);
    assert_eq!(
        direct.guides.cells_by_layer(derived(&clear).layers()),
        [("S2".to_owned(), 5)]
    );
    let detour = flow::route(&strapped, &lib, &options).expect("the net routes around the strap");
    assert_eq!(
        (detour.coarse.vias, detour.coarse.wirelength),
        (4, 4),
        "{:?}",
        detour.coarse.routes
    );
    for x in [0, 1] {
        assert_eq!(used(&detour.coarse, wire(x, 0, s2)), 0);
    }
    for edge in [
        wire(0, 1, s2),
        wire(1, 1, s2),
        wire(0, 0, s1),
        wire(2, 0, s1),
    ] {
        assert_eq!(used(&detour.coarse, edge), 1, "{edge:?}");
    }
    // The guide opens the detour's cells: column 0 and column 2 on S1, and row 1 on S2.
    assert_eq!(
        detour.guides.cells_by_layer(derived(&strapped).layers()),
        [("S1".to_owned(), 4), ("S2".to_owned(), 5)]
    );
    assert_eq!(detour.report.violations, 0);
    assert_eq!(detour.report.nets[0].terminals, 2);
    // The strap is [700, 280] to [1400, 420] on S2; no metal of the net meets it.
    let shapes = stream(&written(&detour.design));
    assert!(shapes.of_net("n").count() >= 2);
    assert!(shapes.of_net("n").all(|shape| {
        let [x0, y0, x1, y1] = shape.rect;
        shape.layer != 5 || x1 <= 700 || 1400 <= x0 || y1 <= 280 || 420 <= y0
    }));
    let dir = temp("strap-detour");
    assert_eq!(
        nets_routed(&dir, &written(&detour.design)).status(),
        Status::Pass
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_flow_routes_the_fixture_and_its_report_is_deterministic() {
    let first = routed();
    let text = written(&first.design);
    assert_eq!(text, routed_text(), "a second run writes the same DEF");
    assert_eq!(first.report.to_json(), routed().report.to_json());
    let report = &first.report;
    assert_eq!((report.grid.columns, report.grid.rows), (12, 9));
    assert_eq!(
        report.grid.layers,
        (4, ["Lok", "S1", "S2", "S3"].map(String::from).to_vec())
    );
    assert!(
        report.coarse.iterations >= 1
            && report.coarse.history.0.len() as u32 == report.coarse.iterations
    );
    assert_eq!(
        report.coarse.history.0.last().map(|i| i.overused_edges),
        Some(0)
    );
    assert_eq!(
        report.detailed.history.0.last().map(|i| i.violations),
        Some(0)
    );
    assert_eq!((report.violations, report.nets_omitted), (0, 0));
    let nets: Vec<_> = report.nets.iter().map(|net| net.name.as_str()).collect();
    assert_eq!(nets, ["n1", "n2", "n3", "n4", "n5"]);
    assert_eq!(
        report.nets[3].by_layer,
        [("S1".to_owned(), 770), ("S2".to_owned(), 4200)]
    );
    let n1 = &report.nets[0];
    assert_eq!(n1.guide_cells, 29);
    assert_eq!(n1.terminals, 3, "the multi-pin net");
    assert!(
        n1.by_layer.len() >= 2,
        "a multilayer route: {:?}",
        n1.by_layer
    );
    assert!(
        n1.by_via.iter().any(|(via, _)| via == "S1_Cut1_S2"),
        "{:?}",
        n1.by_via
    );
    assert!(
        report.nets[4].wires == 0,
        "a net of one terminal is not wired"
    );
    let (wirelength, by_layer, vias, by_via) = report.totals();
    assert_eq!(
        wirelength,
        report.nets.iter().map(|net| net.wirelength).sum::<u64>()
    );
    assert_eq!(vias, report.nets.iter().map(|net| net.vias).sum::<u64>());
    // No TRACKS names Lok, so no coarse edge and no pin is on it, and the
    // detailed route may not use it either.
    let used: Vec<_> = by_layer.iter().map(|(layer, _)| layer.as_str()).collect();
    assert!(!used.contains(&"Lok"), "{used:?}");
    assert_eq!(by_via.iter().map(|(_, count)| *count).sum::<u64>(), vias);
    let json = report.to_json();
    for expected in [
        "\"schema\":\"ariadne-pnr/route/1\"",
        "\"wirelength\":23520",
        "\"violations\":0",
        "\"unrouted\":0",
    ] {
        assert!(json.contains(expected), "{expected}: {json}");
    }
    // The written wiring reads back with everything else unchanged.
    let back = design(&text);
    let input = design(DEF);
    assert_eq!(back.components, input.components);
    assert_eq!(back.pins, input.pins);
    assert_eq!(back.special_nets, input.special_nets);
    assert_eq!(back.blockages, input.blockages);
    for (net, was) in back.nets.iter().zip(&input.nets) {
        assert_eq!((&net.name, &net.connections), (&was.name, &was.connections));
    }
    let vias: usize = back
        .nets
        .iter()
        .flat_map(|net| &net.routes)
        .map(|route| route.segments.len())
        .sum();
    assert!(vias >= report.nets.iter().map(|net| net.wires).sum::<usize>());
    assert!(back.nets.iter().all(|net| net
        .routes
        .iter()
        .all(|route| route.status == RouteStatus::Routed)));
}

#[test]
fn the_detour_stays_clear_of_the_obstacle_and_a_seeded_wire_through_it_fails() {
    let first = routed();
    let lines = supply::supply(
        &design(DEF),
        &library(),
        1,
        supply::PlacedObstructions::Included,
    )
    .expect("the supply derives")
    .x_lines()
    .to_vec();
    // The coarse tree of n1 reaches the columns right of the obstacle, which
    // it can only cross by leaving rows 1 to 2.
    assert!(
        first.coarse.routes[0]
            .iter()
            .any(|edge| lines[edge.from.x] >= OBSTACLE[2]),
        "{:?}",
        first.coarse.routes[0]
    );
    let shapes = stream(&written(&first.design));
    assert!(shapes.of_net("n1").count() > 3);
    assert!(through_obstacle(&shapes).is_empty());
    let seeded = add_wire(
        &written(&first.design),
        "n5",
        "S2",
        (6000, 1000),
        (7000, 1000),
    );
    assert_eq!(through_obstacle(&stream(&seeded)), [("n5".to_owned(), 5)]);
}

#[test]
fn a_non_converged_coarse_route_is_a_bounded_failure() {
    let options = Options {
        global: Schedule {
            max_iterations: 5,
            present_factor: 0,
            history_increment: 0,
            ..Schedule::default()
        },
        ..Options::default()
    };
    let error = flow::route(&design(TIGHT), &library(), &options).expect_err("two nets, one edge");
    let Error::NotConverged {
        iterations,
        overused_edges,
        total_overuse,
        worst_edges,
    } = &error
    else {
        panic!("{error}");
    };
    assert_eq!((*iterations, *overused_edges, *total_overuse), (5, 1, 1));
    assert_eq!(worst_edges.len(), 1);
    assert_eq!((worst_edges[0].1, worst_edges[0].2), (2, 1));
    assert_eq!(
        worst_edges[0].0,
        Edge {
            from: Node {
                x: 0,
                y: 1,
                layer: 1
            },
            kind: EdgeKind::Wire
        }
    );
    let text = format!("{error}");
    assert!(
        text.contains("did not converge in 5 iterations") && text.contains("used 2 of 1"),
        "{text}"
    );
    // The schedule's default converges nothing here either: the edge is the
    // only way for both nets.
    assert!(matches!(
        flow::route(&design(TIGHT), &library(), &Options::default()),
        Err(Error::NotConverged { .. })
    ));
}

#[test]
fn the_checker_passes_nets_routed_and_finds_a_dropped_via_and_a_short() {
    let dir = temp("check");
    let text = routed_text();
    let gate = nets_routed(&dir, &text);
    assert_eq!(gate.status(), Status::Pass, "{:?}", gate.checks);
    assert!(gate
        .checks
        .iter()
        .any(|check| check.name == "def_geometry" && check.status() == Status::Pass));
    assert!(gate
        .checks
        .iter()
        .any(|check| check.name == "wired" && check.status() == Status::Pass));
    let open = nets_routed(&dir, &without_vias(&text, "n3"));
    assert_eq!(open.status(), Status::Fail, "{:?}", open.checks);
    assert!(
        codes(&open, Status::Fail, "net_open") >= 1,
        "{:?}",
        open.checks
    );
    // A wire of n5 on n3's S1 track, over n3's wire from u2.Y up to its via.
    let short = nets_routed(
        &dir,
        &add_wire(&text, "n5", "S1", (2310, 2000), (2310, 2200)),
    );
    assert_eq!(short.status(), Status::Fail);
    assert!(
        codes(&short, Status::Fail, "net_short") >= 1,
        "{:?}",
        short.checks
    );
    std::fs::remove_dir_all(&dir).expect("the directory goes");
}

fn openroad_fixture(name: &str, script: &str) -> String {
    let dir = temp(name);
    for (file, contents) in [
        ("technology.lef", TECH),
        ("macros.lef", CELLS),
        ("cells.lib", include_str!("fixtures/routed/cells.lib")),
        ("routed.def", &routed_text()),
        ("check.tcl", script),
    ] {
        std::fs::write(dir.join(file), contents).expect("the fixture writes");
    }
    let output = Command::new("openroad")
        .current_dir(&dir)
        .args(["-no_init", "-exit", "check.tcl"])
        .output()
        .expect("openroad runs");
    std::fs::remove_dir_all(&dir).expect("the directory goes");
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.status.success(), "{text}");
    text
}

#[test]
fn openroad_reads_the_extracted_spef_with_every_routed_endpoint() {
    if with_openroad() {
        openroad_fixture("spef", include_str!("routed-spef.tcl"));
    }
}

#[test]
fn openroad_imports_the_routed_def() {
    if !with_openroad() {
        return;
    }
    let text = openroad_fixture("openroad", IMPORT);
    assert!(
        text.contains("ARIADNE IMPORT OK regular_nets=5 special_nets=2 connections=28"),
        "{text}"
    );
    assert!(
        !text
            .lines()
            .any(|line| line.contains("[WARNING") || line.contains("[ERROR")),
        "{text}"
    );
}

/// OpenROAD's detailed-route DRC checks only the last `RECT` of a wire, so
/// each patch of a node takes a wire of its own, joined to the others of the
/// node by `NEW`.
#[test]
fn each_patch_of_a_node_is_written_as_its_own_wire() {
    let text = routed_text();
    // The jog and the along-track stub end on the sides of the two pins.
    assert!(text.contains("+ ROUTED S1 ( 630 1260 0 ) ( 980 1260 0 )"));
    assert!(text.contains("+ ROUTED S1 ( 1050 1530 0 ) ( 1050 1400 0 )"));
    let expected = [
        "+ ROUTED S1 ( 630 1260 0 ) RECT ( -70 -70 70 140 )",
        "NEW S1 ( 630 1260 0 ) RECT ( -70 -70 70 70 )",
        "NEW S1 ( 630 1260 0 ) RECT ( 350 -70 490 140 )",
    ]
    .join("\n      ");
    assert!(text.contains(&expected), "{text}");
    let mut checked_order = false;
    for net in &design(&text).nets {
        let has_edge = |r: &Route| {
            r.segments
                .iter()
                .any(|s| s.points.len() > 1 || s.points.iter().any(|p| !p.vias.is_empty()))
        };
        let patch = net.routes.iter().position(|r| {
            r.segments
                .iter()
                .any(|s| s.points.iter().any(|p| !p.patches.is_empty()))
        });
        if let (Some(last_edge), Some(first_patch)) = (net.routes.iter().rposition(has_edge), patch)
        {
            assert!(
                last_edge < first_patch,
                "{} starts a patch before its paths",
                net.name
            );
            checked_order = true;
        }
        for segment in net.routes.iter().flat_map(|route| &route.segments) {
            for point in &segment.points {
                assert!(point.patches.len() <= 1, "{}: {point:?}", net.name);
            }
        }
    }
    assert!(
        checked_order,
        "the fixture has a net with both paths and terminal patches"
    );
}

/// The stream: every layer of the map carries a rectangle, and `klt layers`
/// reads the same layers from the file.
#[test]
fn the_stream_covers_every_layer_of_the_coverage_claim() {
    let shapes = stream(&routed_text());
    let layers = shapes.layers();
    for (lef, layer, datatype) in map().entries() {
        assert!(
            layers
                .iter()
                .any(|((l, d), count)| l == layer && d == datatype && *count > 0),
            "no shape on {lef}"
        );
    }
    assert_eq!(layers.len(), map().entries().len());
    let bytes = shapes.gdsii().expect("the stream writes");
    assert_eq!(
        bytes,
        shapes.gdsii().expect("the stream writes again"),
        "not deterministic"
    );
    if !with_klt() {
        return;
    }
    let dir = temp("layers");
    std::fs::write(dir.join("routed.gds"), &bytes).expect("the stream writes");
    let output = Command::new("klt")
        .args(["layers", "routed.gds", "--format", "json"])
        .current_dir(&dir)
        .output()
        .expect("klt runs");
    std::fs::remove_dir_all(&dir).expect("the directory goes");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report = Json::parse(&String::from_utf8_lossy(&output.stdout)).expect("the report reads");
    let listed: BTreeSet<(i64, i64)> = report
        .at("layers")
        .items()
        .map(|layer| (layer.at("layer").int(), layer.at("datatype").int()))
        .collect();
    let written: BTreeSet<(i64, i64)> = layers
        .into_iter()
        .map(|((layer, datatype), _)| (i64::from(layer), i64::from(datatype)))
        .collect();
    assert_eq!(listed, written);
}

#[test]
fn klt_drc_passes_the_routed_stream_and_fails_a_seeded_fault() {
    if !with_drc() {
        return;
    }
    let dir = temp("drc");
    let text = routed_text();
    let clean = stream(&text);
    std::fs::write(
        dir.join("clean.gds"),
        clean.gdsii().expect("the stream writes"),
    )
    .expect("the file writes");
    // Coincident points draw a width square. Its left edge at 2390 is 10
    // DBU from the right edge of n3's S1 wire at 2380 (required gap 70).
    let fault = stream(&text.replace(
        "- n5 ( u0 A ) ;",
        "- n5 ( u0 A ) + ROUTED S1 ( 2460 2200 ) ( 2460 2200 ) ;",
    ));
    assert_eq!(clean.of_net("n5").count() + 1, fault.of_net("n5").count());
    std::fs::write(
        dir.join("fault.gds"),
        fault.gdsii().expect("the stream writes"),
    )
    .expect("the file writes");
    std::fs::write(dir.join("route.drc"), DECK).expect("the deck writes");
    std::fs::write(dir.join("route.rules"), RULES).expect("the manifest writes");
    let rules: Vec<&str> = RULES
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let run = |layout: &str, control: Option<&str>| {
        let mut command = Command::new("klt");
        command.args([
            "drc",
            layout,
            "--engine",
            "klayout",
            "--deck-file",
            "route.drc",
            "--expect-rule-categories-file",
            "route.rules",
            "--format",
            "json",
        ]);
        if let Some(control) = control {
            command.args(["--negative-control", control]);
        }
        let output = command.current_dir(&dir).output().expect("klt drc runs");
        let (stdout, stderr) = (
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr),
        );
        Json::parse(&stdout).unwrap_or_else(|why| panic!("no report ({why}): {stdout}{stderr}"))
    };
    let clean = run("clean.gds", Some("fault.gds"));
    assert_eq!(clean.at("status").str(), "clean");
    assert_eq!(clean.at("violation_count").int(), 0);
    let coverage = clean.at("coverage");
    let checked: BTreeSet<&str> = coverage
        .at("rules_checked")
        .items()
        .map(|rule| rule.str())
        .collect();
    let skipped = coverage.at("skipped");
    assert_eq!(checked, rules.iter().copied().collect());
    assert!(
        skipped.items().next().is_none() && coverage.at("rules_skipped").items().next().is_none()
    );
    assert!(coverage.at("known").boolean());
    let assertion = clean.at("coverage_assertion");
    assert_eq!(
        (
            assertion.at("satisfied").boolean(),
            assertion.at("kind").str()
        ),
        (true, "expected_rule_category_names")
    );
    assert_eq!(clean.at("negative_control").at("status").str(), "passed");
    // The same square as a `RECT` patch, in both X-corner orders.
    for (file, rect) in [
        ("ordered.gds", "-70 -70 70 70"),
        ("reversed.gds", "70 -70 -70 70"),
    ] {
        let patch = stream(&text.replace(
            "- n5 ( u0 A ) ;",
            &format!("- n5 ( u0 A ) + ROUTED S1 ( 2460 2200 0 ) RECT ( {rect} ) ;"),
        ));
        std::fs::write(dir.join(file), patch.gdsii().expect("the stream writes"))
            .expect("the file writes");
        let report = run("clean.gds", Some(file));
        assert_eq!(
            report.at("negative_control").at("status").str(),
            "passed",
            "{rect}"
        );
    }
    for name in ["klt_version", "klayout_version"] {
        assert!(!clean.at("provenance").at(name).str().is_empty());
    }
    let hash = clean
        .at("provenance")
        .at("deck")
        .at("content_hash")
        .str()
        .to_owned();
    assert!(hash.starts_with("sha256:"), "{hash}");
    let fault = run("fault.gds", None);
    assert_eq!(fault.at("status").str(), "violations");
    assert!(
        fault.at("rule_counts").at("s1.space.1").int() >= 1,
        "{}",
        fault.at("rule_counts").show()
    );
    let checked: BTreeSet<&str> = fault
        .at("coverage")
        .at("rules_checked")
        .items()
        .map(|rule| rule.str())
        .collect();
    assert_eq!(checked, rules.iter().copied().collect());
    // Keep n3's 170-by-170 pads. With a 26-by-26 cut its right margin
    // is 85 - (dx + 13) DBU. Move a cut entirely off both pads as well.
    for (file, dx, dy, status) in [
        ("displaced.gds", 400, 300, "violations"),
        ("margin-4.gds", 68, 0, "violations"),
        ("margin-5.gds", 67, 0, "clean"),
    ] {
        let via = format!(
            "VIAS 1 ; - shifted + RECT S1 ( -85 -85 ) ( 85 85 )
            + RECT Cut1 ( {} {} ) ( {} {} ) + RECT S2 ( -85 -85 ) ( 85 85 ) ; END VIAS",
            dx - 13,
            dy - 13,
            dx + 13,
            dy + 13
        );
        let layout = text
            .replace("NETS 5 ;", &format!("{via}\nNETS 5 ;"))
            .replace("( 3150 4060 0 ) S1_Cut1_S2", "( 3150 4060 0 ) shifted");
        let stream = stream(&layout);
        let cut = [3137 + dx, 4047 + dy, 3163 + dx, 4073 + dy];
        assert!(stream
            .of_net("n3")
            .any(|shape| shape.layer == 4 && shape.rect == cut));
        std::fs::write(dir.join(file), stream.gdsii().unwrap()).unwrap();
        let report = run(file, None);
        assert_eq!(report.at("status").str(), status, "{file}");
        if status == "violations" {
            for rule in ["s1.cut1.enclosure.1", "s2.cut1.enclosure.1"] {
                assert!(
                    report.at("rule_counts").at(rule).int() > 0,
                    "{file}: {rule}"
                );
            }
        }
    }
    let control = run("clean.gds", Some("displaced.gds"));
    assert_eq!(control.at("negative_control").at("status").str(), "passed");
    std::fs::remove_dir_all(&dir).expect("the directory goes");
}

#[test]
fn emitted_metal_stays_in_the_union_of_its_layers_guide_cells() {
    guide_containment::check(&routed(), &design(DEF), &library());
}

/// `DEF` with `n4` declared in `SPECIALNETS` alone, `regular` in its former
/// place and its pin at `pin`.
fn n4_special(regular: &str, pin: &str) -> String {
    DEF.replace("    - n4 ( PIN in_a ) ( u7 A ) ;\n", regular)
        .replace(
            "SPECIALNETS 2 ;\n",
            "SPECIALNETS 3 ;\n    - n4 ( PIN in_a ) ( u7 A ) + USE SIGNAL ;\n",
        )
        .replace(
            "NETS 5 ;\n    - n1",
            &format!("NETS {} ;\n    - n1", 4 + regular.lines().count()),
        )
        .replace("( 210 3710 )", pin)
}

#[test]
fn a_special_only_signal_net_is_required_and_written_in_section_order() {
    let options = Options::default();
    let blocked = design(&n4_special("", "( 6400 1520 )"));
    match flow::route(&blocked, &library(), &options) {
        Err(Error::Unrouted { left_out, .. }) => assert_eq!(left_out, ["n4"]),
        other => panic!("an inaccessible n4 is not a success: {other:?}"),
    }
    let open = design(&n4_special("    - vdd + USE SIGNAL ;\n", "( 210 3710 )"));
    let routed = flow::route(&open, &library(), &options).expect("it routes");
    let back = design(&written(&routed.design));
    let n4 = back.nets.iter().find(|net| net.name == "n4").expect("n4");
    assert!(!n4.routes.is_empty());
    assert_eq!(back.special_nets, open.special_nets);
}

#[test]
fn routing_and_connectivity_include_assignments_from_pins() {
    let lib = library();
    let dir = temp("pin-assignments");
    let implicit = DEF.replace("( PIN in_a ) ( u7 A )", "( u7 A )");
    let pins_only = "VERSION 5.8 ; DESIGN AriadneRouted ; UNITS DISTANCE MICRONS 1000 ;
        DIEAREA ( 0 0 ) ( 8400 6300 ) ;
        GCELLGRID X 0 DO 13 STEP 700 ; GCELLGRID Y 0 DO 10 STEP 700 ;
        TRACKS X 210 DO 20 STEP 420 LAYER S1 S3 ; TRACKS Y 140 DO 22 STEP 280 LAYER S2 ;
        BLOCKAGES 1 ; - LAYER S2 RECT ( 5600 0 ) ( 7700 2700 ) ; END BLOCKAGES
        PINS 2 ;
        - in_a + NET n4 + LAYER S2 ( -70 -70 ) ( 70 70 ) + PLACED ( 1050 6020 ) N ;
        - other + NET n4 + LAYER S2 ( -70 -70 ) ( 70 70 ) + PLACED ( 3150 6020 ) N ;
        END PINS END DESIGN";
    for (text, in_a) in [(implicit.as_str(), "210 3710"), (pins_only, "1050 6020")] {
        let parsed = def::validate(text, &lib).unwrap();
        let routed = flow::route(&parsed, &lib, &Options::default()).unwrap();
        let n4 = routed
            .report
            .nets
            .iter()
            .find(|net| net.name == "n4")
            .unwrap();
        assert_eq!(n4.terminals, 2);
        assert!(n4.wires > 0);
        let mut emitted = def::validate(&written(&routed.design), &lib).unwrap();
        assert_eq!(emitted.pins, parsed.pins);
        assert_eq!(nets_routed(&dir, &written(&emitted)).status(), Status::Pass);
        emitted
            .nets
            .iter_mut()
            .find(|net| net.name == "n4")
            .unwrap()
            .routes
            .clear();
        let open = nets_routed(&dir, &written(&emitted));
        for code in ["net_open", "net_unrouted"] {
            assert!(
                open.checks
                    .iter()
                    .flat_map(|check| &check.findings)
                    .any(|finding| finding.subject == "n4" && finding.code == code),
                "{:?}",
                open.checks
            );
        }
        let blocked = def::validate(&text.replace(in_a, "6400 1520"), &lib).unwrap();
        let Err(Error::Unrouted {
            left_out, findings, ..
        }) = flow::route(&blocked, &lib, &Options::default())
        else {
            panic!("in_a cannot be reached");
        };
        assert_eq!(left_out, ["n4"]);
        assert_eq!(findings, ["net n4: PIN in_a"]);
    }
    // One physical pin cannot join two nets with conflicting declarations.
    let conflict = DEF.replace("in_a + NET n4", "in_a + NET other");
    let Err(Error::Unrouted {
        left_out, findings, ..
    }) = flow::route(
        &def::validate(&conflict, &lib).unwrap(),
        &lib,
        &Options::default(),
    )
    else {
        panic!("in_a is assigned to a different net");
    };
    assert_eq!(left_out, ["n4"]);
    assert_eq!(findings, ["net n4: PIN in_a"]);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_supply_by_effective_use_is_not_a_required_signal_net() {
    let text = DEF.replace("NETS 5 ;\n", "NETS 6 ;\n").replace(
        "    - n5 ( u0 A ) ;\n",
        "    - n5 ( u0 A ) ;\n    - vdd ( u0 VPWR ) ( u1 VPWR ) ;\n",
    );
    flow::route(&design(&text), &library(), &Options::default()).expect("vdd is power");
}

/// A via and wires whose rectangles are computed by hand: every dimension in
/// database units, half a width past an implicit end, a square at a special
/// bend and nothing past a stated zero extension.
#[test]
fn the_stream_draws_generated_vias_wire_ends_and_bends_at_full_scale() {
    let text = DEF.replace(
        "NETS 5 ;\n    - n1 ( u0 Y ) ( u1 A ) ( PIN out_y ) ;",
        "VIAS 1 ;\n    - cut26 + VIARULE r + CUTSIZE 26 26 + LAYERS S1 Cut1 S2 \
         + CUTSPACING 40 40 + ENCLOSURE 10 10 20 20 ;\nEND VIAS\n\
         NETS 5 ;\n    - n1 ( u0 Y ) ( u1 A ) ( PIN out_y ) \
         + ROUTED S1 ( 1000 2000 ) ( 1000 3000 ) NEW S1 ( 4000 2000 ) cut26 ;",
    );
    let rects = |shapes: &Stream, net: &str| -> Vec<[i64; 4]> {
        shapes.of_net(net).map(|shape| shape.rect).collect()
    };
    let shapes = stream(&text);
    assert_eq!(
        rects(&shapes, "n1"),
        [
            [930, 1930, 1070, 3070],
            [3987, 1987, 4013, 2013],
            [3977, 1977, 4023, 2023],
            [3967, 1967, 4033, 2033],
        ]
    );
    for (path, expected) in [
        (
            "( 100 150 ) ( 200 150 ) ( 200 250 )",
            vec![
                [100, 100, 200, 200],
                [150, 100, 250, 200],
                [150, 150, 250, 250],
            ],
        ),
        (
            "( 100 150 ) ( 200 150 0 ) ( 200 250 )",
            vec![[100, 100, 200, 200], [150, 150, 250, 250]],
        ),
    ] {
        let text = DEF.replace(
            "+ ROUTED S2 140 ( 140 2730 ) ( 8260 2730 )",
            &format!("+ ROUTED S2 100 {path}\n      NEW S2 140 ( 140 2730 ) ( 8260 2730 )"),
        );
        let drawn = rects(&stream(&text), "vdd");
        assert_eq!(drawn[..expected.len()], expected[..], "{path}");
    }
}

#[test]
fn retained_wiring_cannot_use_a_known_illegal_via() {
    // The cut is 400 DBU to the right and 300 above its pads.
    let invalid = "- shift + RECT S1 ( -85 -85 ) ( 85 85 )
        + RECT Cut1 ( 387 287 ) ( 413 313 ) + RECT S2 ( -85 -85 ) ( 85 85 ) ;";
    let lib = library();
    let baseline = routed().report;
    for count in [1, inputs::MAX_FINDINGS + 1] {
        let defs = (0..count)
            .map(|i| invalid.replace("shift", &format!("shift{i}")))
            .collect::<Vec<_>>()
            .join("\n");
        let sample = DEF.replace(
            "NETS 5 ;",
            &format!("VIAS {count} ;\n{defs}\nEND VIAS\nNETS 5 ;"),
        );
        let report = flow::route(&design(&sample), &lib, &Options::default())
            .unwrap()
            .report;
        let json = Json::parse(&report.to_json()).unwrap();
        let totals = json.at("totals");
        assert_eq!(totals.at("violations").int(), 0);
        assert_eq!(totals.at("unverified").int(), baseline.unverified as i64);
        assert_eq!(totals.at("unused_illegal_vias").int(), count as i64);
        assert!(report
            .findings
            .iter()
            .any(|line| line.contains("illegal shift0:")));
        assert_eq!(
            report.findings.len() + report.dropped_findings,
            baseline.findings.len() + baseline.dropped_findings + count
        );

        // The last definition can lie beyond the diagnostic sample.
        let name = format!("shift{}", count - 1);
        for (net, placed) in [
            (
                "n5",
                sample.replace(
                    "- n5 ( u0 A ) ;",
                    &format!("- n5 ( u0 A ) + ROUTED S1 ( 7140 3500 ) {name} ;"),
                ),
            ),
            (
                "vss",
                sample.replace(
                    "+ USE GROUND",
                    &format!("+ USE GROUND + FIXED S1 140 ( 7140 3500 ) {name}"),
                ),
            ),
        ] {
            assert_eq!(
                flow::route(&design(&placed), &lib, &Options::default()),
                Err(Error::IllegalViaPlacement {
                    net: net.to_owned(),
                    via: name.clone(),
                    location: (7140, 3500),
                    code: "via_enclosure",
                })
            );
        }
    }
}

/// A 2 by 3 array with a shifted origin and separate pad offsets: cuts in
/// row-major order then the pads, computed by hand and compared with
/// KLayout's own reading of the DEF. Cuts of odd size have half-unit edges,
/// which the stream refuses.
#[test]
fn a_generated_array_streams_in_order_and_matches_the_independent_def_reader() {
    let text = DEF
        .replace(
            "NETS 5 ;",
            "VIAS 1 ;\n    - array + VIARULE r + CUTSIZE 26 26 + LAYERS S1 Cut1 S2 \
             + CUTSPACING 40 40 + ENCLOSURE 20 10 10 30 + ROWCOL 2 3 \
             + ORIGIN -30 40 + OFFSET 10 -20 -20 10 ;\nEND VIAS\nNETS 5 ;",
        )
        .replace(
            "- n5 ( u0 A ) ;",
            "- n5 ( u0 A ) + ROUTED S1 ( 4000 2000 ) array ;",
        );
    let shapes = stream(&text);
    let drawn: Vec<_> = shapes.of_net("n5").map(|shape| shape.rect).collect();
    assert_eq!(
        drawn,
        [
            [3891, 1994, 3917, 2020],
            [3957, 1994, 3983, 2020],
            [4023, 1994, 4049, 2020],
            [3891, 2060, 3917, 2086],
            [3957, 2060, 3983, 2086],
            [4023, 2060, 4049, 2086],
            [3881, 1964, 4079, 2076],
            [3861, 1974, 4039, 2126],
        ]
    );

    let odd = text.replace("CUTSIZE 26 26", "CUTSIZE 25 27");
    let refused = gds::route_geometry(&design(&odd), &library(), &map());
    assert!(
        matches!(refused, Err(gds::StreamError::Inexact(..))),
        "{refused:?}"
    );

    if !on_path("klayout", "-v") {
        eprintln!("SKIPPED: comparing DEF and GDS requires klayout on PATH");
        return;
    }
    let dir = temp("via-array");
    for (name, contents) in [
        ("technology.lef", TECH),
        ("macros.lef", CELLS),
        ("layer_map.json", LAYER_MAP),
        ("compare.py", include_str!("compare-route-geometry.py")),
        ("routed.def", text.as_str()),
    ] {
        std::fs::write(dir.join(name), contents).unwrap();
    }
    std::fs::write(dir.join("routed.gds"), shapes.gdsii().unwrap()).unwrap();
    let output = Command::new("klayout")
        .args(["-b", "-r", "compare.py"])
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(
        output.status.success()
            && String::from_utf8_lossy(&output.stdout).contains("DEF and GDS route geometry agree"),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    std::fs::remove_dir_all(dir).unwrap();
}

/// A 40-DBU pad overhang exposes an outgoing half-width extension (70 DBU)
/// that the fixture's ordinary 85-DBU pad covers.
#[test]
fn via_wire_ends_match_the_checked_route_and_the_independent_def_reader() {
    let tech = TECH.replace(
        "RECT ( -0.085 -0.085 ) ( 0.085 0.085 ) ;\nEND S1_Cut1_S2",
        "RECT ( -0.040 -0.070 ) ( 0.040 0.070 ) ;\nEND S1_Cut1_S2",
    );
    let lib = library_with_tech(&tech);
    // n3 drops from u2.Y on S1 to its via at (2310, 4060) and runs on S2
    // beside the wire of n5, which ends at x = 2175.
    let input = add_wire(DEF, "n5", "S2", (2035, 4060), (2175, 4060));
    let routed = flow::route(&design(&input), &lib, &Options::default()).unwrap();
    let text = written(&routed.design);
    let explicit = "NEW S2 ( 2310 4060 0 )";
    assert!(text.contains(explicit), "{text}");

    // Join the paths again. Varying the incoming extension on S1 must
    // leave the implicit half-width extension on S2 alone.
    let implicit = text.replacen(explicit, "", 1);
    let extended = implicit.replace("( 2310 4060 0 ) S1_Cut1_S2", "( 2310 4060 110 ) S1_Cut1_S2");
    let dir = temp("via-ends");
    std::fs::write(dir.join("technology.lef"), tech).unwrap();
    std::fs::write(dir.join("macros.lef"), CELLS).unwrap();
    std::fs::write(dir.join("layer_map.json"), LAYER_MAP).unwrap();
    std::fs::write(
        dir.join("compare.py"),
        include_str!("compare-route-geometry.py"),
    )
    .unwrap();
    let external = on_path("klayout", "-v");
    if !external {
        eprintln!("SKIPPED: comparing DEF and GDS requires klayout on PATH");
    }
    for (text, s1_end, s2_start, clearance) in [
        (text, 4060, 2310, 95),
        (implicit, 4060, 2240, 65),
        (extended, 4170, 2240, 65),
    ] {
        let design = design(&text);
        let stream = gds::route_geometry(&design, &lib, &map()).unwrap();
        let incoming = [2240, 1530, 2380, s1_end];
        let outgoing = [s2_start, 3990, 3150, 4130];
        assert!(stream
            .of_net("n3")
            .any(|s| s.layer == 3 && s.rect == incoming));
        let physical = inputs::derive(&design, &lib).unwrap();
        for (layer, rect) in [("S1", incoming), ("S2", outgoing)] {
            let doubled = rect.map(|x| i128::from(x) * 2);
            assert!(physical
                .obstacles
                .iter()
                .any(|obs| obs.net.as_deref() == Some("n3")
                    && obs.layer == layer
                    && obs.rect == doubled));
        }
        let s2: Vec<_> = stream.of_net("n3").filter(|s| s.layer == 5).collect();
        assert!(s2.iter().any(|s| s.rect == outgoing));
        let left = s2.iter().map(|s| s.rect[0]).min().unwrap();
        assert_eq!(left - 2175, clearance);
        if external {
            std::fs::write(dir.join("routed.def"), text).unwrap();
            std::fs::write(dir.join("routed.gds"), stream.gdsii().unwrap()).unwrap();
            let output = Command::new("klayout")
                .args(["-b", "-r", "compare.py"])
                .current_dir(&dir)
                .output()
                .unwrap();
            assert!(
                output.status.success()
                    && String::from_utf8_lossy(&output.stdout)
                        .contains("DEF and GDS route geometry agree"),
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_single_pin_with_two_ports_needs_both_ports_reachable() {
    let text = DEF
        .replace("( PIN in_a ) ( u7 A )", "( PIN in_a )")
        .replace(
            "+ LAYER S1 ( -70 -70 ) ( 70 70 )\n      + PLACED ( 210 3710 ) N",
            "+ PORT + LAYER S1 ( -70 -70 ) ( 70 70 ) + PLACED ( 210 3710 ) N\n\
         + PORT + LAYER S1 ( -70 -70 ) ( 70 70 ) + PLACED ( 6400 1520 ) N",
        );
    let lib = library();
    for blocked in [text.clone(), text.replace(" + PLACED ( 6400 1520 ) N", "")] {
        let design = def::validate(&blocked, &lib).unwrap();
        let Err(Error::Unrouted {
            left_out, findings, ..
        }) = flow::route(&design, &lib, &Options::default())
        else {
            panic!("the second port of in_a cannot be reached");
        };
        assert_eq!(left_out, ["n4"]);
        assert_eq!(findings, ["net n4: PIN in_a PORT 2"]);
    }
    let port = "+ PORT + LAYER S1 ( -70 -70 ) ( 70 70 ) + PLACED ( 6400 1520 ) N";
    let blocked_count = inputs::MAX_FINDINGS + 3;
    let many = text.replace(port, &format!("{port} ").repeat(blocked_count));
    let Err(Error::Unrouted {
        left_out,
        findings,
        dropped_findings,
        ..
    }) = flow::route(
        &def::validate(&many, &lib).unwrap(),
        &lib,
        &Options::default(),
    )
    else {
        panic!("all the extra ports are blocked");
    };
    assert_eq!(left_out, ["n4"]);
    assert_eq!(findings.len(), flow::MAX_ERROR_ITEMS);
    assert_eq!(dropped_findings, blocked_count - findings.len());

    // A single inaccessible physical port has no other port to join.
    let single = DEF
        .replace("( PIN in_a ) ( u7 A )", "( PIN in_a )")
        .replace("210 3710", "6400 1520");
    flow::route(
        &def::validate(&single, &lib).unwrap(),
        &lib,
        &Options::default(),
    )
    .unwrap();
}

#[test]
fn either_corner_order_of_a_rect_patch_streams_the_same_metal() {
    let path = |rect: &str| {
        DEF.replace(
            "- n5 ( u0 A ) ;",
            &format!("- n5 ( u0 A ) + ROUTED S1 ( 2040 2200 0 ) RECT ( {rect} ) ;"),
        )
    };
    for rect in [
        "-70 -70 70 70",
        "70 -70 -70 70",
        "-70 70 70 -70",
        "70 70 -70 -70",
    ] {
        let shapes = stream(&path(rect));
        let drawn: Vec<_> = shapes.of_net("n5").map(|s| (s.layer, s.rect)).collect();
        assert_eq!(drawn, [(3, [1970, 2130, 2110, 2270])], "{rect}");
    }
}

#[test]
fn a_regular_wire_with_a_nonpositive_lef_width_is_refused() {
    let design = design(
        "VERSION 5.8 ; DESIGN widths ; UNITS DISTANCE MICRONS 1000 ;
         NETS 1 ; - signal + ROUTED S1 ( 100 100 ) ( 900 100 ) ; END NETS END DESIGN",
    );
    for width in ["0", "-0.14"] {
        let tech = TECH.replacen("WIDTH 0.14 ;", &format!("WIDTH {width} ;"), 1);
        let error = gds::route_geometry(&design, &library_with_tech(&tech), &map()).unwrap_err();
        assert!(matches!(error, gds::StreamError::Unsupported(_, _)));
        let message = error.to_string();
        assert!(message.contains("net signal, layer S1"), "{message}");
        assert!(message.contains("nonpositive width"), "{message}");
    }
}

#[test]
fn coincident_wire_points_stream_only_when_the_geometry_is_determined() {
    let path = |ends: &str| {
        DEF.replace(
            "- n5 ( u0 A ) ;",
            &format!("- n5 ( u0 A ) + ROUTED S1 {ends} ;"),
        )
    };
    for ends in [
        "( 1200 2200 ) ( 1200 2200 )",
        "( 1200 2200 70 ) ( 1200 2200 )",
    ] {
        let shapes = stream(&path(ends));
        let drawn: Vec<_> = shapes.of_net("n5").map(|s| (s.layer, s.rect)).collect();
        assert_eq!(drawn, [(3, [1130, 2130, 1270, 2270])]);
    }
    assert_eq!(
        stream(&path("( 1200 2200 0 ) ( 1200 2200 0 )"))
            .of_net("n5")
            .count(),
        0
    );
    assert!(matches!(
        gds::route_geometry(
            &design(&path("( 1200 2200 0 ) ( 1200 2200 )")),
            &library(),
            &map()
        ),
        Err(gds::StreamError::Unsupported(_, _))
    ));
}

#[test]
fn sparse_stops_cannot_bridge_a_gap_in_the_layer_guide_with_an_access_stub() {
    let text = "VERSION 5.8 ; DESIGN gap ; UNITS DISTANCE MICRONS 1000 ;
        DIEAREA ( 0 0 ) ( 6400 1000 ) ;
        GCELLGRID X 0 DO 17 STEP 400 ;
        GCELLGRID Y 0 DO 2 STEP 1000 ;
        TRACKS X 200 DO 2 STEP 6000 LAYER S1 S3 ;
        TRACKS Y 500 DO 1 STEP 1000 LAYER Lok S2 ;
        PINS 2 ;
        - a + NET n + LAYER Lok ( -85 -85 ) ( 85 85 ) + LAYER S2 ( -85 -85 ) ( 85 85 )
          + PLACED ( 200 500 ) N ;
        - b + NET n + LAYER Lok ( -85 -85 ) ( 85 85 ) + LAYER S2 ( -85 -85 ) ( 85 85 )
          + PLACED ( 6200 500 ) N ;
        END PINS
        NETS 1 ; - n ( PIN a ) ( PIN b ) ; END NETS
        SPECIALNETS 1 ; - rail + USE POWER + ROUTED Lok 170 ( 3000 500 ) ( 3400 500 ) ;
        END SPECIALNETS END DESIGN";
    let lib = library();
    let design = def::validate(text, &lib).unwrap();
    match flow::route(&design, &lib, &Options::default()) {
        Err(Error::Unrouted { .. }) => {}
        Ok(routed) => panic!("crossed the gap: {}", written(&routed.design)),
        Err(other) => panic!("{other}"),
    }
    // Four 1600-DBU columns make the two expanded S2 guides meet at
    // X=3200. Neither guide alone covers the long stub.
    let wide = text.replace("17 STEP 400", "5 STEP 1600");
    let routed = flow::route(
        &def::validate(&wide, &lib).unwrap(),
        &lib,
        &Options::default(),
    )
    .unwrap();
    let shapes = stream(&written(&routed.design));
    assert!(
        shapes
            .of_net("n")
            .any(|s| s.layer == 5 && s.rect == [200, 430, 6115, 570]),
        "the long S2 stub crosses the union of the guides"
    );
}

/// The reproducer of #286: two pins on the S2 tracks 1540 and 2380, in
/// GCells `(2, 1)` and `(5, 1)`. Every candidate of either pin is on S2,
/// and no track of one pin's candidates is a track of the other's.
const SINGLE_LAYER: &str = "VERSION 5.8 ; DESIGN GuideProbe ; UNITS DISTANCE MICRONS 1000 ;
    DIEAREA ( 0 0 ) ( 8400 6300 ) ;
    TRACKS X 210 DO 20 STEP 420 LAYER S1 ;
    TRACKS X 210 DO 20 STEP 420 LAYER S3 ;
    TRACKS Y 140 DO 22 STEP 280 LAYER S2 ;
    GCELLGRID X 0 DO 13 STEP 700 ;
    GCELLGRID Y 0 DO 6 STEP 1260 ;
    PINS 2 ;
    - a + NET n + DIRECTION INPUT + USE SIGNAL
      + LAYER S2 ( -70 -70 ) ( 70 70 ) + PLACED ( 1470 1540 ) N ;
    - b + NET n + DIRECTION OUTPUT + USE SIGNAL
      + LAYER S2 ( -70 -70 ) ( 70 70 ) + PLACED ( 3570 2380 ) N ;
    END PINS
    NETS 1 ; - n ( PIN a ) ( PIN b ) ; END NETS
    END DESIGN";

#[test]
fn a_coarse_tree_on_one_layer_opens_that_layers_via_neighbours() {
    use ariadne_pnr::route::detailed::Finding;

    let lib = library();
    let design = def::validate(SINGLE_LAYER, &lib).unwrap();
    let inputs = inputs::derive(&design, &lib).unwrap();
    let layer = |name: &str| {
        (0..inputs.layers.len())
            .find(|&l| inputs.layer_name(l) == name)
            .unwrap()
    };
    let (s1, s2, s3) = (layer("S1"), layer("S2"), layer("S3"));
    let net = &inputs.nets[0];
    let tracks: Vec<BTreeSet<i64>> = net
        .terminals
        .iter()
        .map(|t| t.access.iter().map(|a| a.node.y).collect())
        .collect();
    assert!(
        net.terminals
            .iter()
            .all(|t| t.access.iter().all(|a| a.node.layer == s2)),
        "every candidate lies on S2"
    );
    assert!(
        tracks[0].is_disjoint(&tracks[1]),
        "the pins share no access track: {tracks:?}"
    );
    let s2_tracks: BTreeSet<i64> = inputs.layers[s2].tracks.iter().copied().collect();

    let routed = flow::route(&design, &lib, &Options::default()).expect("a via detour fits");
    // The coarse tree converged on three S2 wire edges along row 1, from
    // column 2 to column 5, and every guide cell is on S2.
    assert!(routed.coarse.converged);
    assert_eq!((routed.coarse.vias, routed.coarse.wirelength), (0, 3));
    let supply = supply::supply(&design, &lib, 1, supply::PlacedObstructions::Included).unwrap();
    let tree = &routed.coarse.routes[0];
    assert_eq!(tree.len(), 3);
    assert!(tree.iter().all(|edge| edge.kind == EdgeKind::Wire));
    assert_eq!(
        (
            tree.iter().map(|edge| edge.from.y).collect::<BTreeSet<_>>(),
            tree.iter().map(|edge| edge.from.x).min(),
            tree.iter().map(|edge| edge.from.x).max(),
        ),
        (BTreeSet::from([1]), Some(2), Some(4))
    );
    assert!(
        tree.iter()
            .all(|edge| supply.layers()[edge.from.layer] == "S2"),
        "every coarse edge is on S2"
    );
    assert!(
        routed.guides.nets[0]
            .iter()
            .all(|cell| supply.layers()[cell.layer] == "S2"),
        "every guide cell is on S2"
    );

    // The guide opens S1 and S3 over exactly the grown S2 cells, and no
    // other layer.
    let regions = routed.guides.layered(&inputs, &supply).unwrap();
    let on = |l: usize| -> BTreeSet<_> {
        regions[0]
            .iter()
            .filter(|(k, _)| *k == l)
            .map(|(_, r)| *r)
            .collect()
    };
    assert!(!on(s2).is_empty());
    assert_eq!(on(s1), on(s2));
    assert_eq!(on(s3), on(s2));
    assert_eq!(regions[0].len(), 3 * on(s2).len());

    // The baseline: with every other layer closed, as before the fix, the
    // second terminal is inaccessible although the coarse route converged.
    let mut closed = regions.clone();
    closed[0].retain(|&(l, _)| l == s2);
    let routing = inputs
        .route_guided(&closed, &Options::default().detailed)
        .unwrap();
    assert!(!routing.success);
    assert_eq!(
        routing.findings,
        [Finding::Inaccessible {
            net: 0,
            terminal: 1
        }]
    );

    // The wiring joins the pins on S2 through a track change on S1 or S3.
    let record = &routed.design.nets[0];
    assert_eq!(record.name, "n");
    let segments: Vec<&RouteSegment> = record.routes.iter().flat_map(|r| &r.segments).collect();
    assert!(record
        .routes
        .iter()
        .all(|r| r.status == RouteStatus::Routed));
    let detour: Vec<&RouteSegment> = segments
        .iter()
        .copied()
        .filter(|s| s.layer == "S1" || s.layer == "S3")
        .collect();
    assert_eq!(detour.len(), 1, "{segments:?}");
    let ends = (
        detour[0].points.first().unwrap().location,
        detour[0].points.last().unwrap().location,
    );
    assert_ne!(ends.0 .1, ends.1 .1, "the segment changes track");
    assert!(s2_tracks.contains(&ends.0 .1) && s2_tracks.contains(&ends.1 .1));
    let via = match detour[0].layer.as_str() {
        "S1" => "S1_Cut1_S2",
        "S3" => "S2_Cut2_S3",
        other => panic!("{other}"),
    };
    let vias: Vec<&str> = segments
        .iter()
        .flat_map(|s| &s.points)
        .flat_map(|p| &p.vias)
        .map(|v| v.name.as_str())
        .collect();
    assert_eq!(vias, [via, via]);
    assert_eq!(routed.report.nets[0].by_via, [(via.to_owned(), 2)]);
    assert_eq!(routed.report.nets[0].by_layer.len(), 2);

    // The emitted metal touches both pins and stays inside the per-layer
    // guide: the detour is bounded by the net's own cells.
    let geometry = stream(&written(&routed.design));
    let touches =
        |a: [i64; 4], b: [i64; 4]| a[0] <= b[2] && b[0] <= a[2] && a[1] <= b[3] && b[1] <= a[3];
    for pin in [[1400, 1470, 1540, 1610], [3500, 2310, 3640, 2450]] {
        assert!(
            geometry
                .of_net("n")
                .filter(|shape| shape.layer == 5)
                .any(|shape| touches(shape.rect, pin)),
            "no S2 metal reaches the pin at {pin:?}"
        );
    }
    let (xs, ys) = (supply.x_lines(), supply.y_lines());
    for shape in geometry.of_net("n") {
        let Some(&(_, name)) = SIGNAL_LAYERS
            .iter()
            .find(|(number, _)| *number == shape.layer)
        else {
            continue; // Cut layers have no guide.
        };
        let [x0, y0, x1, y1] = shape.rect;
        for x in xs.windows(2).filter(|x| x[0] < x1 && x0 < x[1]) {
            for y in ys.windows(2).filter(|y| y[0] < y1 && y0 < y[1]) {
                assert!(
                    regions[0]
                        .iter()
                        .filter(|(l, _)| inputs.layer_name(*l) == name)
                        .any(|(_, r)| r.contains(x[0], y[0]) && r.contains(x[1], y[1])),
                    "{shape:?} leaves the {name} guide at {x:?} x {y:?}"
                );
            }
        }
    }
    // The written DEF joins the pins, and a second run writes the same.
    let dir = temp("single-layer");
    assert_eq!(
        nets_routed(&dir, &written(&routed.design)).status(),
        Status::Pass
    );
    std::fs::remove_dir_all(dir).unwrap();
    let again = flow::route(&design, &lib, &Options::default()).unwrap();
    assert_eq!(written(&again.design), written(&routed.design));
    assert_eq!(again.report.to_json(), routed.report.to_json());
}

/// Both pins are in one coarse cell on horizontal S2. The power strap
/// divides every S2 track in two. The via neighbours S1 and S3 are
/// vertical, so it takes the next horizontal layer, Lok, to cross.
#[test]
fn a_single_layer_guide_can_retry_across_a_power_strap() {
    let lib = library();
    let design = def::validate(
        "VERSION 5.8 ; DESIGN crossing ; UNITS DISTANCE MICRONS 1000 ;
         DIEAREA ( 0 0 ) ( 5040 3360 ) ;
         GCELLGRID X 0 DO 2 STEP 5040 ; GCELLGRID Y 0 DO 2 STEP 3360 ;
         TRACKS Y 140 DO 12 STEP 280 LAYER Lok S2 ;
         TRACKS X 210 DO 12 STEP 420 LAYER S1 S3 ;
         PINS 2 ;
           - a + NET n + LAYER S2 ( -70 -70 ) ( 70 70 ) + PLACED ( 1050 1540 ) N ;
           - b + NET n + LAYER S2 ( -70 -70 ) ( 70 70 ) + PLACED ( 3990 1540 ) N ;
         END PINS
         NETS 1 ; - n ( PIN a ) ( PIN b ) ; END NETS
         SPECIALNETS 1 ; - vdd + USE POWER + ROUTED S2 280 ( 2520 0 ) ( 2520 3360 ) ;
         END SPECIALNETS END DESIGN",
        &lib,
    )
    .unwrap();
    let options = Options::default();
    let first = flow::guided_inputs(&design, &lib, &options).unwrap();
    assert!(
        !first
            .inputs
            .route_guided(&first.regions, &options.detailed)
            .unwrap()
            .success
    );
    let routed = flow::route(&design, &lib, &options).unwrap();
    assert!(routed.report.nets[0]
        .by_layer
        .iter()
        .any(|(layer, length)| layer == "Lok" && *length > 0));
    assert_eq!(routed.design.special_nets, design.special_nets);
}

/// [`Guides::layered`] is public and the via spans of [`inputs::Inputs`] are
/// too: a span the graph rejects is rejected before it opens any layer.
#[test]
fn a_via_span_outside_the_graph_is_rejected_before_the_guide_opens_it() {
    use ariadne_pnr::route::detailed::DetailedError;

    let lib = library();
    let design = def::validate(SINGLE_LAYER, &lib).unwrap();
    let mut inputs = inputs::derive(&design, &lib).unwrap();
    let routed = flow::route(&design, &lib, &Options::default()).unwrap();
    let supply = supply::supply(&design, &lib, 1, supply::PlacedObstructions::Included).unwrap();
    let via = inputs
        .vias
        .iter()
        .position(|via| via.name == "S1_Cut1_S2")
        .unwrap();
    let (bottom, top) = (inputs.vias[via].bottom, inputs.vias[via].top);
    let count = inputs.layers.len();
    // The first index past the layers, a huge one, and an empty span.
    for (bottom, top) in [(bottom, count), (bottom, usize::MAX), (top, top)] {
        (inputs.vias[via].bottom, inputs.vias[via].top) = (bottom, top);
        let expected = DetailedError::ViaLayers { via };
        assert_eq!(inputs.graph().unwrap_err(), expected);
        assert_eq!(
            routed.guides.layered(&inputs, &supply).unwrap_err(),
            expected,
            "span {bottom}..={top}"
        );
    }
}

/// The fixture's DEF without its `GCELLGRID` statements.
fn without_grid() -> def::Design {
    let mut design = design(DEF);
    design.gcell_grids.clear();
    design
}

fn grid(axis: def::Axis, start: i64, count: i64, step: i64) -> def::GcellGrid {
    def::GcellGrid {
        axis,
        start,
        count,
        step,
    }
}

/// The lines of the statements of `axis`, ascending and distinct.
fn lines_of(grids: &[def::GcellGrid], axis: def::Axis) -> Vec<i64> {
    let lines: BTreeSet<i64> = grids
        .iter()
        .filter(|grid| grid.axis == axis)
        .flat_map(|grid| (0..grid.count).map(move |k| grid.start + k * grid.step))
        .collect();
    lines.into_iter().collect()
}

/// X tracks every 420 and Y tracks every 280 give GCells of 1260 by 840 on
/// the die of 8400 by 6300, the remainders in the last cells.
#[test]
fn a_design_without_a_grid_routes_on_a_derived_one_that_reads_back() {
    use def::Axis::{X, Y};
    let routed = flow::route(&without_grid(), &library(), &Options::default())
        .expect("the fixture routes on a derived grid");
    assert_eq!(
        routed.design.gcell_grids,
        [
            grid(X, 0, 6, 1260),
            grid(X, 6300, 2, 2100),
            grid(Y, 0, 7, 840),
            grid(Y, 5040, 2, 1260),
        ]
    );
    let back = design(&written(&routed.design));
    assert_eq!(back.gcell_grids, routed.design.gcell_grids);
    assert_eq!(
        lines_of(&back.gcell_grids, X),
        [0, 1260, 2520, 3780, 5040, 6300, 8400]
    );
    let supply = supply::supply(&back, &library(), 1, supply::PlacedObstructions::Included)
        .expect("the written grid supplies");
    assert_eq!(supply.x_lines(), lines_of(&back.gcell_grids, X));
    assert_eq!(supply.y_lines(), lines_of(&back.gcell_grids, Y));
    assert_eq!(
        (routed.report.grid.columns, routed.report.grid.rows),
        (6, 7)
    );
    let json = routed.report.to_json();
    let derived = "\"source\":\"derived\",\"step\":{\"x\":1260,\"y\":840},\
                   \"last_step\":{\"x\":2100,\"y\":1260}}";
    assert!(json.contains(derived), "{json}");
    // Routing the output again, without its wiring, reads the grid it carries.
    let mut unrouted = back.clone();
    for net in &mut unrouted.nets {
        net.routes.clear();
    }
    let again = flow::route(&unrouted, &library(), &Options::default()).expect("it routes again");
    assert!(again.report.to_json().contains("\"source\":\"read\"}"));
}

#[test]
fn the_caller_sets_the_derived_gcell_size_and_a_declared_grid_stays() {
    use def::Axis::{X, Y};
    let options = |size| Options {
        gcell_size: Some(size),
        ..Options::default()
    };
    let sized = flow::route(&without_grid(), &library(), &options((700, 700))).expect("it routes");
    assert_eq!(
        sized.design.gcell_grids,
        design(DEF).gcell_grids,
        "a die of a whole number of steps needs one statement an axis"
    );
    let kept = flow::route(&design(DEF), &library(), &options((1400, 1400))).expect("it routes");
    assert_eq!(kept.design.gcell_grids, design(DEF).gcell_grids);
    assert!(kept.report.to_json().contains("\"source\":\"read\"}"));
    for (size, axis) in [((0, 700), X), ((700, -1), Y)] {
        for design in [without_grid(), design(DEF)] {
            assert_eq!(
                flow::route(&design, &library(), &options(size)),
                Err(Error::Supply(supply::SupplyError::InvalidGcellSize {
                    axis
                }))
            );
        }
    }
    for (kept, missing) in [(X, Y), (Y, X)] {
        let mut one_axis = design(DEF);
        one_axis.gcell_grids.retain(|grid| grid.axis == kept);
        assert_eq!(
            flow::route(&one_axis, &library(), &Options::default()),
            Err(Error::Supply(supply::SupplyError::MissingGcellGrid {
                axis: missing
            }))
        );
    }
}

/// A die from (-100, 50) to (3000, 2550): 3100 by 2500, neither a whole
/// number of steps of 1000. The X track at 2900 and the point there lie past
/// the last uniform line.
#[test]
fn a_derived_grid_reaches_the_far_edges_of_a_die_away_from_the_origin() {
    use def::Axis::{X, Y};
    let text = "VERSION 5.8 ; DESIGN d ; UNITS DISTANCE MICRONS 1000 ;
        DIEAREA ( -100 50 ) ( 3000 2550 ) ;
        TRACKS X 100 DO 5 STEP 700 LAYER S1 ; TRACKS Y 190 DO 9 STEP 280 LAYER S2 ;
        END DESIGN";
    let mut design = design(text);
    design.gcell_grids =
        supply::derived_gcell_grids(&design, Some((1000, 1000))).expect("a grid derives");
    assert_eq!(lines_of(&design.gcell_grids, X), [-100, 900, 1900, 3000]);
    assert_eq!(lines_of(&design.gcell_grids, Y), [50, 1050, 2550]);
    let supply = supply::supply(&design, &library(), 1, supply::PlacedObstructions::Included)
        .expect("every track is in a cell");
    assert_eq!(supply.cell(2900, 2430), Some((2, 1)), "the remainder");
    assert_eq!(supply.cell(2999, 2549), Some((2, 1)));
    assert_eq!(supply.cell(3000, 2550), None, "the far edge is in no cell");

    // A die shorter than one step is one cell.
    let one = supply::derived_gcell_grids(&design, Some((5000, i64::MAX))).expect("one cell");
    assert_eq!(one, [grid(X, -100, 2, 3100), grid(Y, 50, 2, 2500)]);
}

#[test]
fn the_derived_size_follows_the_tracks_and_the_row_pitch() {
    use def::Axis::{X, Y};
    let derive = |records: &str| {
        let text = format!(
            "VERSION 5.8 ; DESIGN d ; UNITS DISTANCE MICRONS 1000 ;
             DIEAREA ( 0 0 ) ( 6000 6000 ) ; {records} END DESIGN"
        );
        supply::derived_gcell_grids(&design(&text), None)
    };
    let rows = "ROW a LokRow 0 0 N ; ROW b LokRow 0 1500 S ;";
    let x = "TRACKS X 0 DO 2 STEP 500 LAYER S1 ; TRACKS X 0 DO 2 STEP 400 LAYER S3 ;";
    // The finest X step is 400; the row pitch caps three Y steps of 600.
    assert_eq!(
        derive(&format!("{rows} {x} TRACKS Y 0 DO 2 STEP 600 LAYER S2 ;")),
        Ok(vec![grid(X, 0, 6, 1200), grid(Y, 0, 5, 1500)])
    );
    assert_eq!(
        derive(&format!("{rows} {x}")),
        Ok(vec![grid(X, 0, 6, 1200), grid(Y, 0, 5, 1500)])
    );
    for (records, axis) in [
        (rows.to_owned(), X),
        (format!("ROW a LokRow 0 0 N ; {x}"), Y),
    ] {
        assert_eq!(
            derive(&records),
            Err(supply::SupplyError::MissingGcellPitch { axis })
        );
    }
}

#[test]
fn a_design_no_grid_derives_from_is_a_typed_error() {
    use supply::SupplyError;
    let refused = |design: &def::Design| {
        flow::route(design, &library(), &Options::default()).expect_err("no grid derives")
    };
    // Without a DIEAREA every layer needs TRACKS, or the inputs stop first.
    let mut bare = without_grid();
    bare.die_area = None;
    bare.tracks.push(def::Tracks {
        axis: def::Axis::Y,
        start: 140,
        count: 22,
        step: 280,
        layers: vec!["Lok".to_owned()],
    });
    assert_eq!(refused(&bare), Error::Supply(SupplyError::MissingDieArea));
    // An L: the rectangle of its bounds leaves the outline.
    let mut bent = without_grid();
    bent.die_area = Some(def::DieArea {
        points: vec![
            (0, 0),
            (8400, 0),
            (8400, 6300),
            (4200, 6300),
            (4200, 6000),
            (0, 6000),
        ],
    });
    assert_eq!(
        refused(&bent),
        Error::Supply(SupplyError::GcellGridOutsideDie)
    );
    let mut flat = without_grid();
    flat.die_area = Some(def::DieArea {
        points: vec![(0, 0), (8400, 0)],
    });
    assert_eq!(
        supply::derived_gcell_grids(&flat, None),
        Err(SupplyError::EmptyDie { axis: def::Axis::Y })
    );
    // 8400 by 6300 cells of one unit are more than the kernel holds.
    let fine = Options {
        gcell_size: Some((1, 1)),
        ..Options::default()
    };
    assert_eq!(
        flow::route(&without_grid(), &library(), &fine),
        Err(Error::Supply(SupplyError::Route(
            global::RouteError::GridTooLarge
        )))
    );
}

/// The fixture on a die `by` times as wide and as tall: the same nets and
/// placement, with its tracks and GCells run out to the new edges.
fn enlarged(by: u32) -> def::Design {
    let mut text = DEF.to_owned();
    for (old, new) in [
        ("( 8400 6300 )", format!("( {} {} )", 8400 * by, 6300 * by)),
        ("210 DO 20 STEP", format!("210 DO {} STEP", 20 * by)),
        ("140 DO 22 STEP", format!("140 DO {} STEP", 45 * by / 2)),
        ("X 0 DO 13 STEP", format!("X 0 DO {} STEP", 12 * by + 1)),
        ("Y 0 DO 10 STEP", format!("Y 0 DO {} STEP", 9 * by + 1)),
    ] {
        assert!(text.contains(old), "{old}");
        text = text.replace(old, &new);
    }
    design(&text)
}

/// A pin access region reaches 6,720 DBU from a pin, past the fixture's own
/// die, so the dies compared are five and twenty times its size.
#[test]
fn the_guided_graph_does_not_grow_with_the_die() {
    let (library, options) = (library(), Options::default());
    let [small, large] = [5, 20]
        .map(|by| flow::guided_inputs(&enlarged(by), &library, &options).expect("guides derive"));
    assert_eq!(small.inputs.counts, large.inputs.counts);
    assert_eq!(
        small.inputs.conflict_totals(),
        large.inputs.conflict_totals()
    );
    // The whole die's graph grows past the kernel's node limit over the same
    // range, and holds more moves at the smaller size already.
    let whole = inputs::derive(&enlarged(5), &library).expect("inputs derive");
    assert!(small.inputs.counts.moves < whole.counts.moves);
    assert_eq!(
        inputs::derive(&enlarged(20), &library),
        Err(inputs::Error::Kernel(DetailedError::TooManyNodes))
    );
    let wiring = |design: &def::Design| {
        let routed = flow::route(design, &library, &options).expect("the fixture routes");
        routed
            .design
            .nets
            .iter()
            .map(|net| net.routes.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(wiring(&design(DEF)), wiring(&enlarged(20)));
}

/// Building only inside the guides and near pins changes no route: the graph
/// of the whole die, searched inside the same guides, takes the same moves.
#[test]
fn the_guided_graph_routes_as_the_whole_die_graph_does() {
    let (design, library, options) = (design(DEF), library(), Options::default());
    let prepared = flow::guided_inputs(&design, &library, &options).expect("guides derive");
    let whole = inputs::derive(&design, &library).expect("inputs derive");
    let route = |inputs: &inputs::Inputs| {
        inputs
            .route_guided(&prepared.regions, &options.detailed)
            .expect("the guides route")
    };
    let (built, dense) = (route(&prepared.inputs), route(&whole));
    assert!(built.success);
    assert_eq!(built, dense);
    assert!(prepared.inputs.counts.moves < whole.counts.moves);
    let (different, same) = prepared.inputs.conflict_totals().expect("totals");
    assert!(Some(different) < whole.counts.conflicts);
    assert!(Some(same) <= whole.counts.same_net_conflicts);
    // The guided build lists no pair.
    assert_eq!(prepared.inputs.counts.conflicts, None);
    assert!(prepared.inputs.conflicts.is_empty());
    // The graph the inputs hand out holds the built moves alone.
    let graph = prepared.inputs.graph().expect("a graph");
    assert_eq!(graph.move_count(), prepared.inputs.counts.moves);
    // The conflicts it derives are those the whole die lists, among the moves
    // it holds.
    let dense = whole.graph().expect("a graph");
    let built = prepared.inputs.graph().expect("a graph");
    let of = |graph: &detailed::Graph, m, same: bool| -> Vec<detailed::Move> {
        let list = if same {
            graph.same_net_conflicts_of(m)
        } else {
            graph.conflicts_of(m)
        };
        list.iter()
            .map(|&other| graph.get(other).expect("a move"))
            .filter(|&other| built.move_index(other).is_some())
            .collect()
    };
    let mut seen = 0;
    for m in 0..graph.move_count() {
        let id = graph.get(m).expect("a move");
        let in_dense = dense.move_index(id).expect("a move of the whole die");
        for same in [false, true] {
            let found = of(&graph, m, same);
            seen += found.len();
            assert_eq!(found, of(&dense, in_dense, same), "{id:?}");
        }
    }
    assert_eq!(seen, 2 * (different + same));
    // The split by layer and cause accounts for every move and pair.
    let rows = prepared
        .inputs
        .graph_split(&prepared.guide_area)
        .expect("a split")
        .expect("a build limited to regions");
    let sum = |field: fn(&inputs::Split) -> usize| rows.iter().map(field).sum::<usize>();
    assert_eq!(sum(|r| r.nodes), prepared.inputs.counts.nodes);
    assert_eq!(sum(|r| r.moves), prepared.inputs.counts.moves);
    assert_eq!(sum(|r| r.shapes), prepared.inputs.counts.shapes);
    assert_eq!(sum(|r| r.conflicts), different);
    assert_eq!(sum(|r| r.same_net_conflicts), same);
    assert_eq!(whole.graph_split(&prepared.guide_area), Ok(None));
}

/// The `Min Area` violations OpenROAD's detailed-route DRC finds in `text`.
fn openroad_min_area(name: &str, text: &str) -> usize {
    let dir = temp(name);
    for (file, data) in [
        ("technology.lef", TECH),
        ("macros.lef", CELLS),
        ("routed.def", text),
        ("routed-min-area.tcl", include_str!("routed-min-area.tcl")),
    ] {
        std::fs::write(dir.join(file), data).expect("the file writes");
    }
    let output = Command::new("openroad")
        .current_dir(&dir)
        .args(["-no_init", "-exit", "routed-min-area.tcl"])
        .output()
        .expect("openroad runs");
    let log = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        output.status.success() && log.contains("ARIADNE DRC DONE"),
        "{log}"
    );
    let report = std::fs::read_to_string(dir.join("drc.rpt")).expect("the report reads");
    std::fs::remove_dir_all(&dir).expect("the directory goes");
    report.matches("violation type: Min Area").count()
}

#[test]
fn openroad_finds_no_min_area_violation_in_the_routed_def() {
    if !with_openroad() {
        return;
    }
    let text = routed_text();
    assert_eq!(openroad_min_area("min-area", &text), 0);
    // The control: a lone under-area pad is reported.
    let seeded = text.replace(
        "- n5 ( u0 A ) ;",
        "- n5 ( u0 A ) + ROUTED S2 ( 3000 1000 0 ) RECT ( -85 -85 85 85 ) ;",
    );
    assert_ne!(seeded, text);
    assert_eq!(openroad_min_area("min-area-control", &seeded), 1);
}

/// Two pins one above the other, on `Lok` and on `S2`: the route stacks two
/// vias, which leave `S1` with their pads alone.
const STACK: &str = "VERSION 5.8 ; DESIGN Stack ; UNITS DISTANCE MICRONS 1000 ;
    DIEAREA ( 0 0 ) ( 4200 2800 ) ;
    TRACKS Y 140 DO 10 STEP 280 LAYER Lok S2 ; TRACKS X 210 DO 10 STEP 420 LAYER S1 ;
    PINS 2 ;
    - a + NET n + LAYER Lok ( -85 -85 ) ( 85 85 ) + PLACED ( 1050 1260 ) N ;
    - b + NET n + LAYER S2 ( -70 -70 ) ( 70 70 ) + PLACED ( 1050 1260 ) N ;
    END PINS
    NETS 1 ; - n ( PIN a ) ( PIN b ) ; END NETS
    END DESIGN";

/// The fixture technology without its minimum areas.
fn tech_without_area() -> String {
    let stripped: Vec<&str> = TECH
        .lines()
        .filter(|line| !line.trim_start().starts_with("AREA "))
        .collect();
    assert_eq!(TECH.lines().count() - stripped.len(), 4);
    stripped.join("\n")
}

fn under_area(dir: &Path, text: &str) -> Vec<String> {
    let gate = nets_routed(dir, text);
    gate.checks
        .iter()
        .flat_map(|check| &check.findings)
        .filter(|finding| finding.code == "min_area")
        .map(|finding| finding.message.clone())
        .collect()
}

#[test]
fn a_stacked_via_and_a_short_stub_are_patched_up_to_the_minimum_area() {
    let plain = library_with_tech(&tech_without_area());
    let dir = temp("area");
    for (name, text) in [("stack", STACK), ("fixture", DEF)] {
        let parsed = design(text);
        let bare = flow::route(&parsed, &plain, &Options::default()).expect("routes");
        let patched = flow::route(&parsed, &library(), &Options::default()).expect("routes");
        let again = flow::route(&parsed, &library(), &Options::default()).expect("routes");
        assert_eq!(written(&patched.design), written(&again.design), "{name}");
        // The layers' areas add patches, and change nothing else.
        let mut added = 0;
        for (before, after) in bare.design.nets.iter().zip(&patched.design.nets) {
            assert_eq!(before.routes[..], after.routes[..before.routes.len()]);
            for route in &after.routes[before.routes.len()..] {
                let [segment] = &route.segments[..] else {
                    panic!("{route:?}");
                };
                assert_eq!(segment.points.len(), 1);
                assert_eq!(segment.points[0].patches.len(), 1);
                assert!(segment.points[0].vias.is_empty());
                added += 1;
            }
        }
        assert!(added > 0, "{name}");
        assert!(
            !under_area(&dir, &written(&bare.design)).is_empty(),
            "{name}: the unpatched route is below the minimum"
        );
        let gate = nets_routed(&dir, &written(&patched.design));
        assert_eq!(gate.status(), Status::Pass, "{name}: {:?}", gate.checks);
        if name == "stack" {
            let found = under_area(&dir, &written(&bare.design));
            assert!(found.iter().any(|m| m.contains("on S1")), "{found:?}");
        }
    }
    std::fs::remove_dir_all(&dir).expect("the directory goes");
}

#[test]
fn a_piece_no_patch_can_bring_up_to_the_minimum_is_an_error_naming_it() {
    // No patch of 100 um2 fits the die.
    let huge = library_with_tech(&TECH.replace("AREA 0.06 ;", "AREA 100 ;"));
    let parsed = design(STACK);
    let error = flow::route(&parsed, &huge, &Options::default()).expect_err("no room");
    let Error::MinimumArea { net, layer, .. } = &error else {
        panic!("{error}");
    };
    assert_eq!((net.as_str(), layer.as_str()), ("n", "S1"));
    assert!(error.to_string().contains("net n on S1"), "{error}");
    assert_eq!(
        flow::route(&parsed, &huge, &Options::default()).expect_err("again"),
        error
    );
}

#[test]
fn a_minimum_area_patch_moves_to_clear_a_stripe_in_the_spacing_range() {
    let tech = library_with_tech(&TECH.replace(
        "SPACING 0.07 ;\nEND S1",
        "SPACING 0.14 ; SPACING 0.28 RANGE 0.30 0.60 ;\nEND S1",
    ));
    // The via pads start at y=1175. The preferred patch extends down to
    // y=990, leaving 200 DBU to a stripe ending at y=790.
    let gap = |width: i64, top: i64| {
        let y = top - width / 2;
        let input = STACK.replace(
            "END DESIGN",
            &format!(
                "SPECIALNETS 1 ; - vdd + USE POWER + ROUTED S1 {width} ( 500 {y} ) ( 1600 {y} ) ;
             END SPECIALNETS END DESIGN"
            ),
        );
        let out = flow::route(&design(&input), &tech, &Options::default()).unwrap();
        out.design.nets[0]
            .routes
            .iter()
            .flat_map(|r| &r.segments)
            .filter(|s| s.layer == "S1")
            .flat_map(|s| &s.points)
            .flat_map(|p| p.patches.iter().map(|r| p.location.1 + r[1]))
            .min()
            .expect("S1 patch")
            - top
    };
    assert_eq!(gap(298, 790), 200);
    assert!(gap(300, 790) >= 280);
    assert_eq!(gap(300, 710), 280);
    assert_eq!(gap(602, 790), 200);
}

#[test]
fn a_minimum_area_patch_takes_the_width_of_a_whole_polygon_pin() {
    let tech = library_with_tech(&TECH.replace(
        "SPACING 0.07 ;\nEND S1",
        "SPACING 0.14 ; SPACING 0.28 RANGE 0.30 0.60 ;\nEND S1",
    ));
    // The pin ends at y=790, as the stripe above does.
    let gap = |height: i64, split: &str| {
        let input = STACK
            .replace("PINS 2 ;", "PINS 3 ;")
            .replace(
                "END PINS",
                &format!(
                    "- c + NET c + POLYGON S1 ( 0 0 ) ( 1100 0 ) {split} ( 1100 {height} )
                     ( 0 {height} ) + PLACED ( 500 {} ) N ; END PINS",
                    790 - height
                ),
            )
            .replace("NETS 1 ;", "NETS 2 ; - c ( PIN c ) ;");
        let out = flow::route(&design(&input), &tech, &Options::default()).unwrap();
        out.design
            .nets
            .iter()
            .flat_map(|net| &net.routes)
            .flat_map(|r| &r.segments)
            .filter(|s| s.layer == "S1")
            .flat_map(|s| &s.points)
            .flat_map(|p| p.patches.iter().map(|r| p.location.1 + r[1]))
            .min()
            .expect("S1 patch")
            - 790
    };
    // Slabs 200 high of a pin 400 wide, then 350 high of one 700 wide.
    for split in ["", "( 1100 200 )"] {
        assert!(gap(400, split) >= 280, "{split}");
    }
    for split in ["", "( 1100 350 )"] {
        assert_eq!(gap(700, split), 200, "{split}");
    }
}

#[test]
fn a_patch_keeps_the_spacing_of_a_via_pad_drawn_as_two_rectangles() {
    let spaced = TECH.replace("AREA 0.06 ;", "AREA 0.065 ;").replace(
        "SPACING 0.07 ;\nEND S1",
        "SPACINGTABLE PARALLELRUNLENGTH 0.0 WIDTH 0.0 0.07 WIDTH 0.16 0.17 ;\nEND S1",
    );
    let halves = spaced.replace(
        "LAYER S1 ;\n    RECT ( -0.085 -0.085 ) ( 0.085 0.085 ) ;",
        "LAYER S1 ;\n    RECT ( -0.085 -0.085 ) ( 0 0.085 ) ;\n    \
         RECT ( 0 -0.085 ) ( 0.085 0.085 ) ;",
    );
    assert!(spaced.contains("WIDTH 0.16 0.17") && halves != spaced);
    let two = STACK
        .replace("PINS 2 ;", "PINS 4 ;")
        .replace(
            "END PINS",
            "- c + NET m + LAYER Lok ( -85 -85 ) ( 85 85 ) + PLACED ( 1050 700 ) N ;
             - d + NET m + LAYER S2 ( -70 -70 ) ( 70 70 ) + PLACED ( 1050 700 ) N ;
             END PINS",
        )
        .replace("NETS 1 ;", "NETS 2 ; - m ( PIN c ) ( PIN d ) ;");
    // Both pads are 170 wide, so 170 apart: n's from y 1175 up, m's up to 785.
    for tech in [&spaced, &halves] {
        let library = library_with_tech(tech);
        let routed = flow::route(&design(&two), &library, &Options::default()).expect("routes");
        let mut patched = 0;
        for net in &routed.design.nets {
            for segment in net.routes.iter().flat_map(|route| &route.segments) {
                for point in segment.points.iter().filter(|_| segment.layer == "S1") {
                    for [_, y0, _, y1] in &point.patches {
                        let (low, high) = (point.location.1 + y0, point.location.1 + y1);
                        if net.name == "n" {
                            assert!(low - 785 >= 170, "n's patch starts at {low}");
                        } else {
                            assert!(1175 - high >= 170, "m's patch ends at {high}");
                        }
                        patched += 1;
                    }
                }
            }
        }
        assert_eq!(patched, 2);
    }
}

#[test]
fn a_patch_grows_in_both_dimensions_where_a_thin_one_does_not_fit() {
    let library = library_with_tech(&TECH.replacen(
        "AREA 0.06 ;\n  SPACING 0.07 ;\nEND S1",
        "AREA 0.6 ;\n  SPACING 0.07 ;\nEND S1",
        1,
    ));
    let routed = flow::route(&design(STACK), &library, &Options::default()).expect("routes");
    assert!(routed.design.nets[0]
        .routes
        .iter()
        .flat_map(|route| &route.segments)
        .flat_map(|segment| &segment.points)
        .flat_map(|point| &point.patches)
        .any(|[x0, y0, x1, y1]| (x1 - x0).min(y1 - y0) > 300));
}
