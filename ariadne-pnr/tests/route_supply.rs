//! Coarse signal wire supply from tracks, blockages and fixed macros, on a
//! hand-counted grid.
//!
//! The grid is four columns by two rows of 1000 DBU cells. `M1` is
//! horizontal with tracks at `y` = 100, 500, 900, 1300 and 1700: three in
//! row 0 and two in row 1. `M2` is vertical with tracks at `x` = 200, 1200,
//! 2200 and 3200: one per column. So every `M1` edge of row 0 holds 3
//! tracks, every one of row 1 holds 2, and every `M2` edge holds 1.
//! Capacities are listed per layer in `(y, x)` order of the edge's lower
//! end: six `M1` edges, then four `M2` edges.

use ariadne_pnr::def::{self, Axis, Blockage, Design, LayerBlockage, ViaGeometry};
use ariadne_pnr::geometry::DbuScale;
use ariadne_pnr::lef::{self, Shape, Technology};
use ariadne_pnr::route::global::{
    route, Edge, EdgeKind, Node, RouteError, Routing, Schedule, MAX_CELLS, UNLIMITED,
};
use ariadne_pnr::route::supply::{supply, BlockageOption, Supply, SupplyError, MAX_TRACKS};

const LIBRARY: &str = "\
VERSION 5.8 ;
UNITS DATABASE MICRONS 1000 ; END UNITS
LAYER M1
  TYPE ROUTING ;
  DIRECTION HORIZONTAL ;
  PITCH 0.4 ;
  WIDTH 0.1 ;
  SPACING 0.1 ;
END M1
LAYER V1
  TYPE CUT ;
  WIDTH 0.05 ;
  SPACING 0.05 ;
END V1
LAYER M2
  TYPE ROUTING ;
  DIRECTION VERTICAL ;
  PITCH 1.0 ;
  WIDTH 0.2 ;
  SPACING 0.2 ;
END M2
MACRO BLOCK
  CLASS BLOCK ;
  ORIGIN 0.1 0.2 ;
  SIZE 2.0 BY 1.0 ;
  OBS
    LAYER M1 ;
      RECT 0.2 0.3 1.2 0.7 ;
    LAYER M2 ;
      RECT 0.4 0.1 0.8 0.6 ;
  END
END BLOCK
MACRO NOSIZE
  CLASS BLOCK ;
END NOSIZE
END LIBRARY";

const HEADER: &str = "\
VERSION 5.8 ;
DESIGN s ;
UNITS DISTANCE MICRONS 1000 ;
DIEAREA ( 0 0 ) ( 4000 2000 ) ;
GCELLGRID X 0 DO 5 STEP 1000 ;
GCELLGRID Y 0 DO 3 STEP 1000 ;
TRACKS Y 100 DO 5 STEP 400 LAYER M1 ;
TRACKS X 200 DO 4 STEP 1000 LAYER M2 ;
";

/// `M1` row 0, `M1` row 1, then the four `M2` edges.
const BASELINE: [&[u32]; 2] = [&[3, 3, 3, 2, 2, 2], &[1, 1, 1, 1]];

fn library() -> Technology {
    lef::parse(LIBRARY).expect("the LEF reads")
}

fn design(body: &str) -> Design {
    designed(HEADER, body)
}

fn designed(header: &str, body: &str) -> Design {
    def::parse(&format!("{header}{body}END DESIGN")).expect("the DEF reads")
}

fn derive(design: &Design, library: &Technology) -> Result<Supply, SupplyError> {
    supply(design, library, 1)
}

fn node(x: usize, y: usize, layer: usize) -> Node {
    Node { x, y, layer }
}

fn wire(x: usize, y: usize, layer: usize) -> Edge {
    Edge {
        from: node(x, y, layer),
        kind: EdgeKind::Wire,
    }
}

fn via(x: usize, y: usize, layer: usize) -> Edge {
    Edge {
        from: node(x, y, layer),
        kind: EdgeKind::Via,
    }
}

/// The capacity of every wire edge of each layer, in `(y, x)` order.
fn capacities(supply: &Supply) -> Vec<Vec<u32>> {
    (0..supply.layers().len())
        .map(|layer| {
            let mut edges = Vec::new();
            for y in 0..supply.y_lines().len() {
                for x in 0..supply.x_lines().len() {
                    if let Some(capacity) = supply.grid().capacity(wire(x, y, layer)) {
                        edges.push(capacity);
                    }
                }
            }
            edges
        })
        .collect()
}

fn assert_capacities(supply: &Supply, m1: &[u32], m2: &[u32]) {
    assert_eq!(supply.layers(), ["M1", "M2"]);
    let found = capacities(supply);
    assert_eq!(found[0], m1, "M1");
    assert_eq!(found[1], m2, "M2");
}

fn two_pin(supply: &Supply, from: Node, to: Node) -> Result<Routing, RouteError> {
    route(supply.grid(), &[vec![from, to]], &Schedule::default())
}

fn usage(routing: &Routing, edge: Edge) -> u32 {
    routing
        .edge_use
        .iter()
        .find(|used| used.edge == edge)
        .map_or(0, |used| used.usage)
}

/// The baseline, the grid lines, the cells and the determinism of it all.
#[test]
fn tracks_supply_their_cells() {
    let supply = derive(&design(""), &library()).expect("the supply derives");
    assert_capacities(&supply, BASELINE[0], BASELINE[1]);
    assert_eq!(supply.x_lines(), [0, 1000, 2000, 3000, 4000]);
    assert_eq!(supply.y_lines(), [0, 1000, 2000]);
    assert_eq!(supply.cell(0, 0), Some((0, 0)));
    assert_eq!(supply.cell(999, 999), Some((0, 0)));
    assert_eq!(
        supply.cell(1000, 1000),
        Some((1, 1)),
        "a shared line belongs to the cell above or right"
    );
    assert_eq!(supply.cell(3999, 1999), Some((3, 1)));
    assert_eq!(supply.cell(4000, 0), None, "the last line is outside");
    assert_eq!(supply.cell(0, 2000), None);
    assert_eq!(supply.cell(-1, 500), None);
    assert_eq!(supply.layer("M1"), Some(0));
    assert_eq!(supply.layer("M2"), Some(1));
    assert_eq!(supply.layer("V1"), None, "a cut layer is not in the stack");

    // Via edges are the kernel's, unlimited, and the wire edges are ours.
    assert_eq!(supply.grid().capacity(via(0, 0, 0)), Some(UNLIMITED));
    assert_eq!(supply.grid().capacity(wire(2, 1, 0)), Some(2));
    assert_eq!(
        supply.grid().capacity(wire(3, 1, 0)),
        None,
        "no edge past the last column"
    );
    assert_eq!(
        supply.grid().capacity(wire(0, 1, 1)),
        None,
        "M2 has no edge above row 1"
    );

    let again = derive(&design(""), &library()).expect("the supply derives");
    assert_eq!(
        capacities(&supply),
        capacities(&again),
        "the same design and library give the same supply"
    );
    assert_eq!(
        (supply.x_lines(), supply.y_lines(), supply.layers()),
        (again.x_lines(), again.y_lines(), again.layers())
    );
    let routing = two_pin(&supply, node(0, 0, 0), node(3, 0, 0)).expect("the net routes");
    assert_eq!(
        routing,
        two_pin(&again, node(0, 0, 0), node(3, 0, 0)).unwrap()
    );
    assert_eq!((routing.wirelength, routing.vias), (3, 0));
    assert_eq!(supply.into_grid().capacity(wire(1, 1, 0)), Some(2));
}

#[test]
fn gcell_patterns_merge_only_their_declared_lines() {
    let header = HEADER.replace(
        "GCELLGRID X 0 DO 5 STEP 1000 ;",
        "GCELLGRID X 1000 DO 3 STEP 1500 ; GCELLGRID X 0 DO 2 STEP 1000 ;",
    );
    let supply = derive(&designed(&header, ""), &library()).unwrap();
    assert_eq!(supply.x_lines(), [0, 1000, 2500, 4000]);
    assert_eq!(supply.cell(2000, 500), Some((1, 0)));
    assert_eq!(supply.cell(4000, 500), None);
}

/// A track on a shared g-cell line belongs to the cell above it, a vertical
/// one to the cell to its right. Two declarations at the same coordinate
/// supply one track.
#[test]
fn boundary_tracks_belong_to_one_cell() {
    let body = "\
TRACKS Y 0 DO 1 STEP 100 LAYER M1 ;
TRACKS Y 1000 DO 1 STEP 100 LAYER M1 ;
TRACKS Y 500 DO 1 STEP 100 LAYER M1 ;
TRACKS X 1000 DO 1 STEP 100 LAYER M2 ;
";
    let supply = derive(&design(body), &library()).expect("the supply derives");
    // Row 0 gains y = 0 and row 1 gains y = 1000. The second y = 500
    // is the same track. Column 1 gains x = 1000.
    assert_capacities(&supply, &[4, 4, 4, 3, 3, 3], &[1, 2, 1, 1]);
}

#[test]
fn tracks_must_belong_to_a_gcell() {
    let library = library();
    for (statement, axis, coordinate) in [
        ("TRACKS X -1 DO 2 STEP 100 LAYER M2 ; ", Axis::X, -1),
        ("TRACKS Y 1000 DO 2 STEP 1000 LAYER M1 ; ", Axis::Y, 2000),
        ("TRACKS X 4001 DO 1 STEP 100 LAYER M2 ; ", Axis::X, 4001),
    ] {
        assert_eq!(
            derive(&design(statement), &library),
            Err(SupplyError::TrackOutsideGrid {
                statement: 2,
                axis,
                coordinate,
            })
        );
    }
}

/// A DEF rectangle on one layer removes the tracks that cross it, from the
/// edges whose two cells it meets, and nothing else: a rectangle abutting a
/// span's end removes nothing.
#[test]
fn def_rectangle_removes_crossing_tracks_on_its_layer() {
    let body = "BLOCKAGES 1 ; - LAYER M1 RECT ( 1000 400 ) ( 2000 1000 ) ; END BLOCKAGES ";
    let supply = derive(&design(body), &library()).expect("the supply derives");
    // Row 0 tracks y = 500 and 900 cross the rectangle. Its x range
    // [1000, 2000] meets the spans of edges (0, 0) and (1, 0), and ends
    // where the span of (2, 0) begins.
    assert_capacities(&supply, &[1, 1, 3, 2, 2, 2], BASELINE[1]);
}

/// A DEF polygon removes a track only where the polygon is, not where its
/// bounding box is: the triangle's tracks at y = 1300 and 1700 lie inside
/// its box but meet it only in column 3.
#[test]
fn def_polygon_removes_only_inside_the_polygon() {
    let body =
        "BLOCKAGES 1 ; - LAYER M1 POLYGON ( 2000 0 ) ( 4000 0 ) ( 4000 2000 ) ; END BLOCKAGES ";
    let supply = derive(&design(body), &library()).expect("the supply derives");
    // At y the triangle covers x in [2000 + y, 4000]. Row 0: every track
    // meets it over the spans of edges (1, 0) and (2, 0) and none over
    // (0, 0). Row 1: at y = 1300 and 1700 it lies at x >= 3300, so only
    // edge (2, 1) loses them; edge (1, 1) keeps both although the box
    // [2000, 4000] x [0, 2000] holds their spans' ends.
    assert_capacities(&supply, &[3, 0, 0, 2, 2, 0], BASELINE[1]);
}

#[test]
fn large_diagonal_crossings_remove_tracks_on_both_slopes() {
    let header = "\
        VERSION 5.8 ; DESIGN s ; UNITS DISTANCE MICRONS 1000 ;
        GCELLGRID X -9000000000000000000 DO 5 STEP 4500000000000000000 ;
        GCELLGRID Y 0 DO 3 STEP 4500000000000000000 ;
        TRACKS Y 8000000000000000000 DO 1 STEP 1000 LAYER M1 ;
    ";
    let library = library();
    let bound = 9_000_000_000_000_000_000_i64;
    for (bottom_x, top_x, expected) in [
        (-bound, bound, [0, 0, 0, 1, 1, 0]),
        (bound, -bound, [0, 0, 0, 0, 1, 1]),
    ] {
        // At y = 8e18 the two diagonals cross at x = 8e18 and x = -8e18.
        // Each triangle therefore blocks the track on one outer edge.
        let body = format!(
            "BLOCKAGES 1 ; - LAYER M1 \
             POLYGON ( {bottom_x} -{bound} ) ( {top_x} {bound} ) ( {top_x} -{bound} ) ; \
             END BLOCKAGES "
        );
        let supply = derive(&designed(header, &body), &library).unwrap();
        assert_capacities(&supply, &expected, &[0; 4]);
    }
}

/// The oriented `OBS` of a fixed macro with a nonzero `ORIGIN`, placed with
/// an orientation that swaps the axes, removes tracks where its hand-placed
/// DEF rectangles do.
#[test]
fn fixed_macro_obstruction_removes_tracks_where_its_shapes_land() {
    // Macro BLOCK: ORIGIN (100, 200), SIZE (2000, 1000), placed FIXED at
    // (3000, 0) W. A LEF point p lands at O(p + o) + anchor_O(s) + location
    // with O(x, y) = (-y, x) and anchor_W(s) = (1000, 0):
    //   (4000 - (p.y + 200), p.x + 100 + 300) = (3800 - p.y, p.x + 100).
    // M1 RECT (200, 300) (1200, 700) lands at x in [3100, 3500] and y in
    // [300, 1300]; M2 RECT (400, 100) (800, 600) at x in [3200, 3700] and
    // y in [500, 900].
    let body = "COMPONENTS 1 ; - u_block BLOCK + FIXED ( 3000 0 ) W ; END COMPONENTS ";
    let fixed = derive(&design(body), &library()).expect("the supply derives");
    // M1: row 0 tracks 500 and 900 meet the M1 shape over edge (2, 0);
    // row 1 track 1300 runs along its top edge over edge (2, 1).
    // M2: track x = 3200 runs along the M2 shape's left edge in column 3.
    assert_capacities(&fixed, &[3, 3, 1, 2, 2, 1], &[1, 1, 1, 0]);

    let placed = "BLOCKAGES 2 ; \
        - LAYER M1 RECT ( 3100 300 ) ( 3500 1300 ) ; \
        - LAYER M2 RECT ( 3200 500 ) ( 3700 900 ) ; \
        END BLOCKAGES ";
    assert_eq!(
        capacities(&fixed),
        capacities(&derive(&design(placed), &library()).unwrap()),
        "the OBS lands on the hand-placed rectangles"
    );

    let cover = "COMPONENTS 1 ; - u_block BLOCK + COVER ( 3000 0 ) W ; END COMPONENTS ";
    assert_eq!(
        capacities(&fixed),
        capacities(&derive(&design(cover), &library()).unwrap())
    );
    // A placed component can move, so its OBS removes nothing.
    let movable = "COMPONENTS 1 ; - u_block BLOCK + PLACED ( 3000 0 ) W ; END COMPONENTS ";
    let supply = derive(&design(movable), &library()).expect("the supply derives");
    assert_capacities(&supply, BASELINE[0], BASELINE[1]);
}

#[test]
fn fixed_and_cover_components_report_routing_halos() {
    let library = library();
    let header = HEADER.replace("TRACKS Y 100 DO 5", "TRACKS Y 500 DO 1");
    for placement in ["FIXED", "COVER"] {
        let component = format!("COMPONENTS 1 ; - u_block BLOCK + {placement} ( 1000 1000 ) N");
        let plain = def::validate(
            &format!("{header}{component} ; END COMPONENTS END DESIGN"),
            &library,
        )
        .unwrap();
        // The M1 track at Y=500 is parallel to the block's bottom edge at Y=1000.
        let supply = derive(&plain, &library).unwrap();
        let edge = wire(1, 0, 0);
        assert_eq!(supply.grid().capacity(edge), Some(1));
        let route = two_pin(&supply, edge.from, node(2, 0, 0)).unwrap();
        assert_eq!(usage(&route, edge), 1);

        let halo = def::validate(
            &format!("{header}{component} + ROUTEHALO 600 M1 M2 ; END COMPONENTS END DESIGN"),
            &library,
        )
        .unwrap();
        let error = derive(&halo, &library).unwrap_err();
        assert_eq!(
            error,
            SupplyError::UnsupportedRouteHalo {
                component: "u_block".into(),
            }
        );
        assert!(error.to_string().contains("ROUTEHALO"));
    }
}

/// A track that meets several obstacles is removed once, and a capacity
/// never drops below zero.
#[test]
fn overlapping_obstacles_remove_a_track_once() {
    let body = "BLOCKAGES 3 ; \
        - LAYER M1 RECT ( 1000 400 ) ( 2000 600 ) ; \
        - LAYER M1 RECT ( 1500 400 ) ( 2500 600 ) ; \
        - LAYER M1 POLYGON ( 1200 800 ) ( 1800 800 ) ( 1800 1000 ) ( 1200 1000 ) ; \
        END BLOCKAGES ";
    let supply = derive(&design(body), &library()).expect("the supply derives");
    // Both rectangles hold track 500; the polygon holds track 900. Over
    // edge (0, 0) both tracks go; over (1, 0) track 500 goes once for two
    // rectangles; over (2, 0) only track 500, by the second rectangle.
    assert_capacities(&supply, &[1, 1, 2, 2, 2, 2], BASELINE[1]);
}

/// Slots, fill and placement blockages leave the wire supply alone;
/// `+ EXCEPTPGNET` keeps signal nets out in full.
#[test]
fn slots_fills_and_placement_blockages_leave_capacity_intact() {
    let body = "BLOCKAGES 3 ; \
        - LAYER M1 + SLOTS RECT ( 0 0 ) ( 4000 2000 ) ; \
        - LAYER M2 + FILLS RECT ( 0 0 ) ( 4000 2000 ) ; \
        - PLACEMENT RECT ( 0 0 ) ( 4000 2000 ) ; \
        END BLOCKAGES ";
    let supply = derive(&design(body), &library()).expect("the supply derives");
    assert_capacities(&supply, BASELINE[0], BASELINE[1]);

    let body =
        "BLOCKAGES 1 ; - LAYER M1 + EXCEPTPGNET RECT ( 1000 0 ) ( 2000 2000 ) ; END BLOCKAGES ";
    let supply = derive(&design(body), &library()).expect("the supply derives");
    assert_capacities(&supply, &[0, 0, 3, 0, 0, 2], BASELINE[1]);
}

/// Unsupported modifiers on wire blockages are reported by name and index.
/// Slots and cut-layer blockages contribute no wire obstacles.
#[test]
fn unmodelled_blockage_options_are_refused() {
    let library = library();
    for (text, option) in [
        ("+ PUSHDOWN", BlockageOption::Pushdown),
        ("+ COMPONENT u_block", BlockageOption::Component),
        ("+ SPACING 10", BlockageOption::Spacing),
        ("+ DESIGNRULEWIDTH 20", BlockageOption::DesignRuleWidth),
        ("+ MASK 1", BlockageOption::Mask),
    ] {
        let body = format!(
            "COMPONENTS 1 ; - u_block BLOCK + UNPLACED ; END COMPONENTS \
            BLOCKAGES 2 ; - LAYER M1 RECT ( 0 0 ) ( 100 100 ) ; \
            - LAYER M2 {text} RECT ( 0 0 ) ( 100 100 ) ; END BLOCKAGES "
        );
        assert_eq!(
            derive(&design(&body), &library),
            Err(SupplyError::UnsupportedBlockageOption {
                blockage: 1,
                option
            }),
            "{text}"
        );
    }
    let body = "BLOCKAGES 2 ; \
        - LAYER M1 + SLOTS + PUSHDOWN RECT ( 0 0 ) ( 4000 2000 ) ; \
        - LAYER V1 + SPACING 10 RECT ( 0 0 ) ( 4000 2000 ) ; \
        END BLOCKAGES ";
    let supply = derive(&design(body), &library).expect("the supply derives");
    assert_capacities(&supply, BASELINE[0], BASELINE[1]);
}

#[test]
fn unknown_def_blockage_layers_are_reported() {
    let body = "BLOCKAGES 2 ; \
        - LAYER V1 RECT ( 0 0 ) ( 4000 2000 ) ; \
        - LAYER MISSING RECT ( 0 0 ) ( 4000 2000 ) ; \
        END BLOCKAGES ";
    assert_eq!(
        derive(&design(body), &library()),
        Err(SupplyError::UnknownObstacleLayer {
            subject: "blockage 1".into(),
            layer: "MISSING".into(),
        })
    );
}

#[test]
fn macro_obstructions_distinguish_cut_layers_from_unknown_layers() {
    let fixed = design("COMPONENTS 1 ; - u_block BLOCK + FIXED ( 3000 0 ) W ; END COMPONENTS ");
    let on_cut = lef::parse(&LIBRARY.replace("    LAYER M1 ;", "    LAYER V1 ;")).unwrap();
    let supply = derive(&fixed, &on_cut).unwrap();
    assert_capacities(&supply, BASELINE[0], &[1, 1, 1, 0]);

    let unknown = lef::parse(&LIBRARY.replace("    LAYER M1 ;", "    LAYER MISSING ;")).unwrap();
    assert_eq!(
        derive(&fixed, &unknown),
        Err(SupplyError::UnknownObstacleLayer {
            subject: "component u_block".into(),
            layer: "MISSING".into(),
        })
    );
}

/// A two-pin net detours around an edge whose capacity a blockage zeroes,
/// with no use of that edge; a cut through every layer is unreachable.
#[test]
fn routes_avoid_physically_blocked_edges() {
    let body = "BLOCKAGES 1 ; - LAYER M1 RECT ( 1000 0 ) ( 2000 1000 ) ; END BLOCKAGES ";
    let supply = derive(&design(body), &library()).expect("the supply derives");
    assert_capacities(&supply, &[0, 0, 3, 2, 2, 2], BASELINE[1]);
    let routing = two_pin(&supply, node(0, 0, 0), node(3, 0, 0)).expect("the net routes");
    assert!(routing.converged);
    assert_eq!(
        (routing.wirelength, routing.vias),
        (5, 4),
        "up, over row 1, down"
    );
    assert_eq!(usage(&routing, wire(0, 0, 0)), 0);
    assert_eq!(usage(&routing, wire(1, 0, 0)), 0);

    let cut = "BLOCKAGES 2 ; \
        - LAYER M1 RECT ( 1000 0 ) ( 2000 2000 ) ; \
        - LAYER M2 RECT ( 1000 0 ) ( 2000 2000 ) ; \
        END BLOCKAGES ";
    let supply = derive(&design(cut), &library()).expect("the supply derives");
    assert_capacities(&supply, &[0, 0, 3, 0, 0, 2], &[1, 0, 1, 1]);
    assert_eq!(
        two_pin(&supply, node(0, 0, 0), node(3, 0, 0)),
        Err(RouteError::UnreachablePin { net: 0, pin: 1 })
    );
}

#[test]
fn grid_limit_counts_cells_between_distinct_lines() {
    let mut library = library();
    library.layers.retain(|layer| layer.name == "M1");
    let mut design = design("");
    design.tracks.clear();
    design.die_area = None; // These grids are far wider than the die.
    design.gcell_grids[0].count = MAX_CELLS as i64 + 1;
    design.gcell_grids[0].step = 1;
    design.gcell_grids[1].count = 2;

    // One full-width pattern and two overlapping partial patterns describe
    // the same legal grid at the kernel limit.
    let full = derive(&design, &library).unwrap();
    assert_eq!(full.x_lines().len(), MAX_CELLS + 1);
    assert_eq!(full.cell(MAX_CELLS as i64 - 1, 0), Some((MAX_CELLS - 1, 0)));

    let half = MAX_CELLS as i64 / 2;
    design.gcell_grids[0].count = half + 2;
    let mut second = design.gcell_grids[0].clone();
    second.start = half;
    second.count = half + 1;
    design.gcell_grids.push(second);
    let overlapping = derive(&design, &library).unwrap();
    assert_eq!(overlapping.x_lines(), full.x_lines());

    // One more distinct boundary now exceeds the limit.
    design.gcell_grids[2].count += 1;
    assert_eq!(
        derive(&design, &library).unwrap_err(),
        SupplyError::Route(RouteError::GridTooLarge)
    );
}

/// The GCell grid must be present and well formed, and fit the kernel.
#[test]
fn invalid_grids_are_refused() {
    let library = library();
    let without_y = HEADER.replace("GCELLGRID Y 0 DO 3 STEP 1000 ;\n", "");
    assert_eq!(
        derive(&designed(&without_y, ""), &library),
        Err(SupplyError::MissingGcellGrid { axis: Axis::Y })
    );
    let zero_step = HEADER.replace("GCELLGRID Y 0 DO 3 STEP 1000", "GCELLGRID Y 0 DO 3 STEP 0");
    assert_eq!(
        derive(&designed(&zero_step, ""), &library),
        Err(SupplyError::InvalidGcellGrid { axis: Axis::Y })
    );
    let one_line = HEADER.replace(
        "GCELLGRID Y 0 DO 3 STEP 1000",
        "GCELLGRID Y 0 DO 1 STEP 1000",
    );
    assert_eq!(
        derive(&designed(&one_line, ""), &library),
        Err(SupplyError::InvalidGcellGrid { axis: Axis::Y })
    );
    assert_eq!(
        derive(&design("GCELLGRID X 500 DO 1 STEP 100 ; "), &library),
        Err(SupplyError::InvalidGcellGrid { axis: Axis::X })
    );
    let huge = HEADER
        .replace(
            "GCELLGRID X 0 DO 5 STEP 1000",
            "GCELLGRID X 0 DO 2000 STEP 1000",
        )
        .replace(
            "GCELLGRID Y 0 DO 3 STEP 1000",
            "GCELLGRID Y 0 DO 2000 STEP 1000",
        )
        // These grids reach past the die.
        .replace("DIEAREA ( 0 0 ) ( 4000 2000 ) ;\n", "");
    assert_eq!(
        derive(&designed(&huge, ""), &library),
        Err(SupplyError::Route(RouteError::GridTooLarge))
    );
    let far = HEADER.replace(
        "GCELLGRID X 0 DO 5 STEP 1000",
        "GCELLGRID X 9223372036854775700 DO 5 STEP 1000",
    );
    assert_eq!(
        derive(&designed(&far, ""), &library),
        Err(SupplyError::Overflow {
            subject: "the GCELLGRID along X".into()
        })
    );
    let mut no_units = design("");
    no_units.scale = None;
    assert_eq!(derive(&no_units, &library), Err(SupplyError::MissingUnits));
}

/// `TRACKS` statements must name a routing layer of the stack, run along
/// its direction and step forward.
#[test]
fn invalid_tracks_are_refused() {
    let library = library();
    let cases = [
        (
            "TRACKS Y 500 DO 1 STEP 1000 ; ",
            SupplyError::MissingTrackLayers { statement: 0 },
        ),
        (
            "TRACKS X 100 DO 5 STEP 400 LAYER M1 ; ",
            SupplyError::TrackAxis {
                statement: 0,
                layer: "M1".into(),
            },
        ),
        (
            "TRACKS Y 100 DO 5 STEP 0 LAYER M1 ; ",
            SupplyError::TrackStep { statement: 0 },
        ),
        (
            "TRACKS Y 100 DO 5 STEP 400 LAYER V1 ; ",
            SupplyError::TrackLayer {
                statement: 0,
                layer: "V1".into(),
            },
        ),
        (
            "TRACKS Y 100 DO 5 STEP 400 LAYER M9 ; ",
            SupplyError::TrackLayer {
                statement: 0,
                layer: "M9".into(),
            },
        ),
    ];
    let header = HEADER
        .replace("TRACKS Y 100 DO 5 STEP 400 LAYER M1 ;\n", "")
        .replace("TRACKS X 200 DO 4 STEP 1000 LAYER M2 ;\n", "");
    for (statement, error) in cases {
        assert_eq!(
            derive(&designed(&header, statement), &library),
            Err(error),
            "{statement}"
        );
    }
}

#[test]
fn track_budget_counts_all_declarations() {
    let mut design = design("");
    design.die_area = None; // The tall grid reaches past the die.
    design.gcell_grids[1].step = MAX_TRACKS as i64;
    let mut tracks = design.tracks[0].clone();
    tracks.count = MAX_TRACKS as i64 / 2 + 1;
    tracks.step = 1;
    design.tracks = vec![tracks.clone(), tracks];
    assert_eq!(
        derive(&design, &library()),
        Err(SupplyError::TooManyTracks { statement: 1 })
    );
}

#[test]
fn supply_rejects_nonpositive_counts_in_the_design_model() {
    let library = library();
    for count in [0, -1] {
        let mut invalid_tracks = design("");
        invalid_tracks.tracks[1].count = count;
        assert_eq!(
            derive(&invalid_tracks, &library),
            Err(SupplyError::TrackCount { statement: 1 })
        );

        let mut invalid_grid = design("GCELLGRID X 0 DO 1 STEP 1000 ; ");
        invalid_grid.gcell_grids[2].count = count;
        assert_eq!(
            derive(&invalid_grid, &library),
            Err(SupplyError::InvalidGcellGrid { axis: Axis::X })
        );
    }
}

/// A diagonal routing layer, an unknown macro, a macro without `SIZE`, a
/// polygon with another edge and a bad via cost are each refused by name.
#[test]
fn unsupported_inputs_are_refused() {
    // The library ends with END LIBRARY, so insert the layer before it.
    let text = LIBRARY.replace("END LIBRARY", "LAYER M3 TYPE ROUTING ; DIRECTION DIAG45 ; PITCH 0.4 ; WIDTH 0.1 ; SPACING 0.1 ; END M3\nEND LIBRARY");
    let diagonal = lef::parse(&text).unwrap();
    assert_eq!(
        derive(&design(""), &diagonal),
        Err(SupplyError::DiagonalLayer { layer: "M3".into() })
    );

    let library = library();
    let body = "COMPONENTS 1 ; - u_x NOPE + FIXED ( 0 0 ) N ; END COMPONENTS ";
    assert_eq!(
        derive(&design(body), &library),
        Err(SupplyError::UnknownMacro {
            component: "u_x".into(),
            model: "NOPE".into()
        })
    );
    let body = "COMPONENTS 1 ; - u_x NOSIZE + FIXED ( 0 0 ) N ; END COMPONENTS ";
    assert_eq!(
        derive(&design(body), &library),
        Err(SupplyError::MissingSize {
            model: "NOSIZE".into()
        })
    );

    let mut broken = design("");
    broken.blockages.push(Blockage::Layer(LayerBlockage {
        layer: "M1".into(),
        purpose: None,
        pushdown: false,
        except_pg_net: false,
        component: None,
        rule: None,
        mask: None,
        shapes: vec![ViaGeometry::Polygon(vec![(0, 0), (1000, 100), (2000, 0)])],
    }));
    assert_eq!(
        derive(&broken, &library),
        Err(SupplyError::InvalidPolygon {
            subject: "blockage 0".into()
        })
    );
    let plain = design("");
    assert_eq!(
        supply(&plain, &library, 0),
        Err(SupplyError::Route(RouteError::ParameterOutOfRange(
            "via_cost"
        )))
    );
    let supply = supply(&plain, &library, 3).expect("the supply derives");
    assert_capacities(&supply, BASELINE[0], BASELINE[1]);
    assert_eq!(
        two_pin(&supply, node(0, 0, 0), node(3, 0, 0)).unwrap().vias,
        0
    );
}

#[test]
fn short_obstruction_polygons_identify_their_source() {
    let mut def = design("BLOCKAGES 1 ; - LAYER M1 RECT ( 0 0 ) ( 1000 1000 ) ; END BLOCKAGES ");
    let fixed = design("COMPONENTS 1 ; - u_block BLOCK + FIXED ( 0 0 ) N ; END COMPONENTS ");
    let mut library = library();
    let points = [(500, 500), (1500, 500)];
    for count in 0..=2 {
        let polygon = points[..count].to_vec();
        let Blockage::Layer(blockage) = &mut def.blockages[0] else {
            unreachable!()
        };
        blockage.shapes[0] = ViaGeometry::Polygon(polygon.clone());
        assert_eq!(
            derive(&def, &library),
            Err(SupplyError::TooFewPolygonPoints {
                subject: "blockage 0".into()
            })
        );

        library.macros[0].obstructions[0].shapes[0] = lef::Shape::Polygon(polygon);
        assert_eq!(
            derive(&fixed, &library),
            Err(SupplyError::TooFewPolygonPoints {
                subject: "component u_block".into()
            })
        );
    }
}

#[test]
fn zero_area_macro_obstructions_are_rejected() {
    let header = HEADER.replace("TRACKS Y 100 DO 5", "TRACKS Y 500 DO 1");
    let fixed = designed(
        &header,
        "COMPONENTS 1 ; - u_block BLOCK + FIXED ( 1000 0 ) N ; END COMPONENTS ",
    );
    let mut library = library();
    // The macro's Y origin adds 200 DBU, putting both shapes on the only M1 track.
    for (shape, keyword) in [
        (lef::Shape::Rect((0, 300), (1000, 300)), "RECT"),
        (
            lef::Shape::Polygon(vec![(0, 300), (500, 300), (1000, 300)]),
            "POLYGON",
        ),
    ] {
        library.macros[0].obstructions[0].shapes[0] = shape;
        let expected = lef::WriteError::ZeroAreaShape(keyword);
        assert_eq!(lef::write(&library), Err(expected.clone()));
        assert_eq!(
            derive(&fixed, &library),
            Err(SupplyError::InvalidObstructionGeometry {
                component: "u_block".into(),
                error: expected,
            })
        );
    }
}

#[test]
fn empty_macro_obstruction_layers_are_rejected() {
    let fixed = design("COMPONENTS 1 ; - u_block BLOCK + FIXED ( 0 0 ) N ; END COMPONENTS ");
    let mut library = library();
    library.macros[0].obstructions[0].shapes.clear();
    let expected = lef::WriteError::EmptyLayerGeometry("M1".into());
    assert_eq!(lef::write(&library), Err(expected.clone()));
    assert_eq!(
        derive(&fixed, &library),
        Err(SupplyError::InvalidObstructionGeometry {
            component: "u_block".into(),
            error: expected,
        })
    );
}

#[test]
fn empty_wire_blockages_are_rejected() {
    let mut def = design(
        "BLOCKAGES 2 ; - PLACEMENT RECT ( 0 0 ) ( 1000 1000 ) ; \
        - LAYER M1 RECT ( 0 0 ) ( 1000 1000 ) ; END BLOCKAGES ",
    );
    let Blockage::Layer(blockage) = &mut def.blockages[1] else {
        unreachable!()
    };
    blockage.shapes.clear();
    let expected = def::WriteError::EmptyBlockage;
    assert_eq!(def::write(&def), Err(expected.clone()));
    assert_eq!(
        derive(&def, &library()),
        Err(SupplyError::InvalidBlockageGeometry {
            blockage: 1,
            error: expected,
        })
    );
}

/// LEF and DEF scales need not agree: a LEF value converts exactly when it
/// can, and a value that cannot is refused.
#[test]
fn lef_values_convert_exactly_or_not_at_all() {
    // At 2000 units per micron every LEF value of BLOCK is even, so each
    // lands on the same DEF coordinate as at 1000.
    let odd = LIBRARY
        .replace("DATABASE MICRONS 1000", "DATABASE MICRONS 2000")
        .replace("ORIGIN 0.1 0.2", "ORIGIN 0.1005 0.2");
    let odd = lef::parse(&odd).unwrap();
    let body = "COMPONENTS 1 ; - u_block BLOCK + FIXED ( 3000 0 ) W ; END COMPONENTS ";
    assert_eq!(
        derive(&design(body), &odd),
        Err(SupplyError::InexactScale {
            model: "BLOCK".into()
        })
    );

    let exact =
        lef::parse(&LIBRARY.replace("DATABASE MICRONS 1000", "DATABASE MICRONS 2000")).unwrap();
    let at_two_thousand = derive(&design(body), &exact).expect("the supply derives");
    let at_one_thousand = derive(&design(body), &library()).expect("the supply derives");
    assert_eq!(capacities(&at_two_thousand), capacities(&at_one_thousand));
    assert_eq!(capacities(&at_two_thousand)[0], [3, 3, 1, 2, 2, 1]);
    assert_eq!(capacities(&at_two_thousand)[1], [1, 1, 1, 0]);
}

/// An obstruction vertex is converted once its macro's `ORIGIN` is added,
/// so two values with no exact DEF value can land on one.
#[test]
fn an_obstruction_vertex_converts_with_its_origin() {
    // At 2000 units per micron a LEF DBU is half a DEF DBU. The x of the
    // origin moves half a DEF DBU right and every x vertex of the
    // obstructions half a DEF DBU left: alone each lies between DEF units,
    // and added each corner is where it was at 1000.
    let half = LIBRARY
        .replace("DATABASE MICRONS 1000", "DATABASE MICRONS 2000")
        .replace("ORIGIN 0.1 0.2", "ORIGIN 0.1005 0.2")
        .replace("RECT 0.2 0.3 1.2 0.7", "RECT 0.1995 0.3 1.1995 0.7")
        .replace("RECT 0.4 0.1 0.8 0.6", "RECT 0.3995 0.1 0.7995 0.6");
    let half = lef::parse(&half).unwrap();
    let block = &half.macros[0];
    assert_eq!(block.origin.0, 201);
    assert_eq!(
        block.obstructions[0].shapes,
        vec![Shape::Rect((399, 600), (2399, 1400))]
    );
    let body = "COMPONENTS 1 ; - u_block BLOCK + FIXED ( 1000 500 ) N ; END COMPONENTS ";
    let shifted = derive(&design(body), &half).expect("the sums convert exactly");
    // The `M1` rectangle takes y = 1300 from every edge of row 1, and the
    // `M2` rectangle lies between the `M2` tracks.
    assert_capacities(&shifted, &[3, 3, 3, 1, 1, 1], &[1, 1, 1, 1]);
    let exact = derive(&design(body), &library()).unwrap();
    assert_eq!(capacities(&shifted), capacities(&exact));
}

#[test]
fn gcell_grid_must_lie_inside_the_die_outline() {
    let header = |die: &str| {
        HEADER
            .replace("( 0 0 ) ( 4000 2000 )", die)
            .replace("DO 5 STEP 1000 ;", "DO 4 STEP 1000 ;")
            .replace("DO 4 STEP 1000 LAYER M2", "DO 3 STEP 1000 LAYER M2")
    };
    let read = |die: &str| derive(&designed(&header(die), ""), &library());

    // The U's bounding box is the grid, but its top middle cell is off the die.
    let u = "( 0 0 ) ( 3000 0 ) ( 3000 2000 ) ( 2000 2000 ) ( 2000 1000 ) \
             ( 1000 1000 ) ( 1000 2000 ) ( 0 2000 )";
    assert_eq!(read(u), Err(SupplyError::GcellGridOutsideDie));
    for outside in [
        "( 0 0 ) ( 2999 2000 )",
        "( 1 0 ) ( 3000 2000 )",
        "( 0 0 ) ( 3000 1999 )",
        "( 0 1 ) ( 3000 2000 )",
        "( 5000 0 ) ( 8000 2000 )",
    ] {
        assert_eq!(
            read(outside),
            Err(SupplyError::GcellGridOutsideDie),
            "{outside}"
        );
    }

    for inside in [
        "( 0 0 ) ( 3000 2000 )",
        "( 3000 2000 ) ( 0 0 )",
        "( -1 -1 ) ( 4000 3000 )",
        // An L whose notch is clear of the grid.
        "( 0 0 ) ( 4000 0 ) ( 4000 1000 ) ( 3000 1000 ) ( 3000 2000 ) ( 0 2000 )",
    ] {
        let supply = read(inside).expect(inside);
        let routing = two_pin(&supply, node(0, 1, 0), node(2, 1, 0)).expect("the net routes");
        assert_eq!((routing.wirelength, routing.vias), (2, 0), "{inside}");
    }

    let mut invalid = design("");
    invalid.die_area.as_mut().expect("a die").points.truncate(1);
    assert_eq!(
        derive(&invalid, &library()),
        Err(SupplyError::InvalidDieArea {
            error: def::WriteError::TooFewDiePoints
        })
    );
}

#[test]
fn negative_macro_dimensions_are_rejected() {
    let design = design("COMPONENTS 1 ; - u BLOCK + FIXED ( 0 0 ) FN ; END COMPONENTS\n");
    for (dimension, size) in [("width", (-1000, 1000)), ("height", (2000, -1000))] {
        let mut technology = library();
        technology.macros[0].size = Some(size);
        assert_eq!(
            derive(&design, &technology),
            Err(SupplyError::InvalidMacroSize {
                component: "u".to_owned(),
                error: lef::WriteError::NegativeMacroDimension(dimension),
            })
        );
    }
}

/// A repeated name would let declaration order decide the physical grid.
#[test]
fn ambiguous_names_are_rejected() {
    let fixed = design("COMPONENTS 1 ; - u BLOCK + FIXED ( 0 0 ) N ; END COMPONENTS ");

    let mut clear = library();
    clear.macros[0].obstructions.clear();
    let clear = clear.macros[0].clone();
    for first in [0, 1] {
        let mut technology = library();
        technology.macros.insert(first, clear.clone());
        assert_eq!(
            lef::write(&technology),
            Err(lef::WriteError::DuplicateMacro("BLOCK".into()))
        );
        assert_eq!(
            derive(&fixed, &technology),
            Err(SupplyError::DuplicateMacro {
                model: "BLOCK".into()
            })
        );
    }

    // A repeated routing or cut layer.
    for index in [0, 1] {
        let mut technology = library();
        let again = technology.layers[index].clone();
        let name = again.name.clone();
        technology.layers.insert(index + 1, again);
        assert_eq!(
            lef::write(&technology),
            Err(lef::WriteError::DuplicateLayer(name.clone()))
        );
        assert_eq!(
            derive(&design(""), &technology),
            Err(SupplyError::DuplicateLayer { layer: name })
        );
    }

    for status in ["FIXED ( 0 1000 ) N", "PLACED ( 0 1000 ) N"] {
        let twice = design(&format!(
            "COMPONENTS 2 ; - u BLOCK + FIXED ( 0 0 ) N ; - u BLOCK + {status} ; \
             END COMPONENTS "
        ));
        assert_eq!(
            derive(&twice, &library()),
            Err(SupplyError::DuplicateComponent {
                component: "u".into()
            })
        );
    }
}

/// Unit factors outside the formats are refused before any placement
/// arithmetic, however large the coordinates.
#[test]
fn invalid_unit_factors_are_rejected_before_placement() {
    for orientation in ["FN", "FS"] {
        let mut def = design(&format!(
            "COMPONENTS 1 ; - u BLOCK + FIXED ( 0 0 ) {orientation} ; END COMPONENTS "
        ));
        def.scale = Some(DbuScale::new(i64::MAX).unwrap());
        let mut technology = library();
        technology.scale = DbuScale::new(1).unwrap();
        let block = &mut technology.macros[0];
        block.size = Some((i64::MAX, i64::MAX));
        block.origin = (i64::MIN, i64::MIN);
        block.obstructions[0].shapes = vec![Shape::Rect((i64::MIN, 0), (i64::MIN + 1, 100))];
        assert_eq!(
            derive(&def, &technology),
            Err(SupplyError::InvalidDefScale { scale: i64::MAX })
        );
        def.scale = Some(DbuScale::new(1000).unwrap());
        assert_eq!(
            derive(&def, &technology),
            Err(SupplyError::InvalidLefScale { scale: 1 })
        );
    }
}

/// The widest supported factors and coordinates transform without overflow.
#[test]
fn extreme_coordinates_at_supported_factors_do_not_overflow() {
    for orientation in ["N", "S", "W", "E", "FN", "FS", "FW", "FE"] {
        let mut def = design(&format!(
            "COMPONENTS 1 ; - u BLOCK + FIXED ( 0 0 ) {orientation} ; END COMPONENTS "
        ));
        def.scale = Some(DbuScale::new(20000).unwrap());
        let mut technology = library();
        technology.scale = DbuScale::new(100).unwrap();
        let block = &mut technology.macros[0];
        block.size = Some((i64::MAX, i64::MAX));
        block.origin = (i64::MIN, i64::MIN);
        block.obstructions[0].shapes = vec![Shape::Rect((i64::MIN, i64::MIN), (i64::MAX, 0))];
        derive(&def, &technology).expect(orientation);
    }
}
