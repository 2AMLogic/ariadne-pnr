//! Density fill on synthetic layouts. The tests write the input GDSII, read
//! the output with their own small reader, and judge it by counting 100 nm
//! cells and measuring distances between rectangles, so they share no
//! geometry with the library.

use ariadne_pnr::def::{self, Design};
use ariadne_pnr::density_fill::{fill, FillError, Filled, LayerReport, Limit, Outcome, Request};
use ariadne_pnr::lef::{self, Technology};
use std::path::{Path, PathBuf};
use std::process::Command;

/// The side of a counted cell in nanometres, which is also the fill grid.
const CELL: i64 = 100;

type Pair = (i16, i16);
/// `[x0, y0, x1, y1]` in nanometres, which are database units here.
type Rect = [i64; 4];

const METALS: [(&str, i16); 5] = [
    ("Metal1", 34),
    ("Metal2", 36),
    ("Metal3", 42),
    ("Metal4", 46),
    ("Metal5", 81),
];

const LEF: &str = "VERSION 5.8 ;
UNITS
  DATABASE MICRONS 1000 ;
END UNITS
LAYER Metal1
  TYPE ROUTING ;
  DIRECTION HORIZONTAL ;
  PITCH 1 ;
  WIDTH 0.4 ;
END Metal1
MACRO block
  CLASS BLOCK ;
  ORIGIN 0 0 ;
  SIZE 10 BY 6 ;
  OBS
    LAYER Metal1 ;
      RECT 0 0 4 2 ;
  END
END block
END LIBRARY
";

fn library() -> Technology {
    lef::parse(LEF).unwrap()
}

/// A DEF on a die of `corners` in microns with more `sections`.
fn design(corners: &[(i64, i64)], sections: &str) -> Design {
    let corners: String = corners
        .iter()
        .map(|(x, y)| format!("( {} {} ) ", x * 1000, y * 1000))
        .collect();
    let text = format!(
        "VERSION 5.8 ;\nDESIGN chip ;\nUNITS DISTANCE MICRONS 1000 ;\nDIEAREA {corners};\n{sections}END DESIGN\n"
    );
    def::validate(&text, &library()).unwrap()
}

/// A GDSII writer for the inputs.
struct Gds(Vec<u8>);

impl Gds {
    fn new() -> Self {
        let mut gds = Self(Vec::new());
        gds.record(0x00, 0x02, &600i16.to_be_bytes());
        gds.record(0x01, 0x02, &[0; 24]);
        gds.record(0x02, 0x06, b"lib\0");
        // 0.001 user units and 1e-9 metres per database unit.
        let units = [
            0x3E, 0x41, 0x89, 0x37, 0x4B, 0xC6, 0xA7, 0xF0, 0x39, 0x44, 0xB8, 0x2F, 0xA0, 0x9B,
            0x5A, 0x54,
        ];
        gds.record(0x03, 0x05, &units);
        gds
    }

    fn record(&mut self, kind: u8, data: u8, body: &[u8]) {
        self.0.extend(((body.len() + 4) as u16).to_be_bytes());
        self.0.extend([kind, data]);
        self.0.extend(body);
    }

    fn shorts(&mut self, kind: u8, values: &[i16]) {
        let body: Vec<u8> = values.iter().flat_map(|v| v.to_be_bytes()).collect();
        self.record(kind, 0x02, &body);
    }

    fn xy(&mut self, points: &[(i64, i64)]) {
        let body: Vec<u8> = points
            .iter()
            .flat_map(|p| [p.0 as i32, p.1 as i32])
            .flat_map(i32::to_be_bytes)
            .collect();
        self.record(0x10, 0x03, &body);
    }

    fn name(&mut self, kind: u8, name: &str) {
        let mut body = name.as_bytes().to_vec();
        body.resize(body.len().next_multiple_of(2), 0);
        self.record(kind, 0x06, &body);
    }

    fn cell(mut self, name: &str, draw: impl FnOnce(&mut Self)) -> Self {
        self.record(0x05, 0x02, &[0; 24]);
        self.name(0x06, name);
        draw(&mut self);
        self.record(0x07, 0x00, &[]);
        self
    }

    fn polygon(&mut self, pair: Pair, points: &[(i64, i64)]) {
        self.record(0x08, 0x00, &[]);
        self.shorts(0x0D, &[pair.0]);
        self.shorts(0x0E, &[pair.1]);
        self.xy(&[points, &points[..1]].concat());
        self.record(0x11, 0x00, &[]);
    }

    fn rect(&mut self, pair: Pair, [x0, y0, x1, y1]: Rect) {
        self.polygon(pair, &[(x0, y0), (x1, y0), (x1, y1), (x0, y1)]);
    }

    fn path(&mut self, pair: Pair, kind: i16, width: i32, points: &[(i64, i64)]) {
        self.record(0x09, 0x00, &[]);
        self.shorts(0x0D, &[pair.0]);
        self.shorts(0x0E, &[pair.1]);
        self.shorts(0x21, &[kind]);
        self.record(0x0F, 0x03, &width.to_be_bytes());
        self.xy(points);
        self.record(0x11, 0x00, &[]);
    }

    /// A placement, mirrored first when asked, then turned by an angle whose
    /// eight-byte real is given. Three points make an array of `counts`.
    fn place(
        &mut self,
        name: &str,
        mirror: bool,
        angle: [u8; 8],
        counts: Option<[i16; 2]>,
        points: &[(i64, i64)],
    ) {
        self.record(if counts.is_some() { 0x0B } else { 0x0A }, 0x00, &[]);
        self.name(0x12, name);
        self.record(0x1A, 0x01, &[if mirror { 0x80 } else { 0 }, 0]);
        self.record(0x1C, 0x05, &angle);
        if let Some(counts) = counts {
            self.shorts(0x13, &counts);
        }
        self.xy(points);
        self.record(0x11, 0x00, &[]);
    }

    fn end(mut self) -> Vec<u8> {
        self.record(0x04, 0x00, &[]);
        self.0
    }
}

const DEGREES_0: [u8; 8] = [0; 8];
const DEGREES_45: [u8; 8] = [0x42, 0x2D, 0, 0, 0, 0, 0, 0];
const DEGREES_90: [u8; 8] = [0x42, 0x5A, 0, 0, 0, 0, 0, 0];

/// The top structure alone, drawn on a die outline that fixes the extent.
fn layout(die: Rect, draw: impl FnOnce(&mut Gds)) -> Vec<u8> {
    Gds::new()
        .cell("chip", |gds| {
            gds.rect((0, 0), die);
            draw(gds);
        })
        .end()
}

/// The elements that `output` has and `input` lacks, as rectangles. Every
/// other byte must be unchanged, and the elements must be in `chip`.
fn added(input: &[u8], output: &[u8]) -> Vec<(Pair, Rect)> {
    let extra = output.len() - input.len();
    // `chip` is the last structure of every layout here.
    let at = input.len() - 8;
    assert_eq!(&input[at..], [0, 4, 7, 0, 0, 4, 4, 0]);
    assert_eq!(&output[..at], &input[..at]);
    assert_eq!(&output[at + extra..], &input[at..]);
    let mut rects = Vec::new();
    let mut bytes = &output[at..at + extra];
    while !bytes.is_empty() {
        let (element, rest) = bytes.split_at(64);
        bytes = rest;
        let short = |at: usize| i16::from_be_bytes([element[at], element[at + 1]]);
        assert_eq!(element[..8], [0, 4, 8, 0, 0, 6, 13, 2]);
        assert_eq!(element[10..14], [0, 6, 14, 2]);
        assert_eq!(element[16..20], [0, 44, 16, 3]);
        assert_eq!(element[60..], [0, 4, 17, 0]);
        let xy: Vec<i64> = element[20..60]
            .chunks(4)
            .map(|b| i32::from_be_bytes(b.try_into().unwrap()).into())
            .collect();
        let [x0, y0, x1, y1] = [xy[0], xy[1], xy[4], xy[5]];
        assert_eq!(xy, [x0, y0, x1, y0, x1, y1, x0, y1, x0, y0]);
        assert!(x0 < x1 && y0 < y1);
        rects.push(((short(8), short(14)), [x0, y0, x1, y1]));
    }
    rects
}

/// The percentage of the 100 nm cells of `region` that `rects` cover.
fn counted(region: Rect, rects: &[Rect]) -> f64 {
    let [x0, y0, x1, y1] = region.map(|v| v / CELL);
    let (width, height) = ((x1 - x0) as usize, (y1 - y0) as usize);
    let mut cells = vec![false; width * height];
    for rect in rects {
        assert!(rect.iter().all(|v| v % CELL == 0));
        let [a, b, c, d] = rect.map(|v| v / CELL);
        for y in b.max(y0)..d.min(y1) {
            for x in a.max(x0)..c.min(x1) {
                cells[(y - y0) as usize * width + (x - x0) as usize] = true;
            }
        }
    }
    100.0 * cells.iter().filter(|c| **c).count() as f64 / cells.len() as f64
}

/// The Euclidean distance between two rectangles, zero when they meet.
fn distance(a: Rect, b: Rect) -> f64 {
    let x = (b[0] - a[2]).max(a[0] - b[2]).max(0) as f64;
    let y = (b[1] - a[3]).max(a[1] - b[3]).max(0) as f64;
    x.hypot(y)
}

fn only(rects: &[(Pair, Rect)], pair: Pair) -> Vec<Rect> {
    rects
        .iter()
        .filter(|(p, _)| *p == pair)
        .map(|(_, r)| *r)
        .collect()
}

fn assert_apart(rects: &[Rect], spacing: f64) {
    for (index, a) in rects.iter().enumerate() {
        for b in &rects[index + 1..] {
            assert!(distance(*a, *b) >= spacing, "{a:?} and {b:?}");
        }
    }
}

fn assert_clear(rects: &[Rect], of: &[Rect], spacing: f64) {
    for rect in rects {
        for shape in of {
            let found = distance(*rect, *shape);
            let meet = rect[0] < shape[2]
                && shape[0] < rect[2]
                && rect[1] < shape[3]
                && shape[1] < rect[3];
            assert!(
                found >= spacing && !meet,
                "{rect:?} is {found} from {shape:?}"
            );
        }
    }
}

fn close(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-9, "{a} is not {b}");
}

/// One metal entry with 2 um squares 1 um apart and 2 um from the circuit.
fn metal(name: &str, layer: i16, target: f64, more: &str) -> String {
    format!(
        r#"{{"layer":"{name}","drawn":[[{layer},0]],"fill":[{layer},4],"width_nm":2000,"height_nm":2000,
        "offset_nm":[0,0],"spacing_nm":1000,"circuit_spacing_nm":2000,"obstruction_spacing_nm":1500,
        "edge_spacing_nm":500,"keepouts":[{{"gds":[152,5],"spacing_nm":6000}}],"target_pct":{target},{more}}}"#
    )
}

const POLY: &str = r#"{"layer":"Poly2","drawn":[[30,0]],"fill":[30,4],"width_nm":5600,"height_nm":5600,
    "offset_nm":[0,0],"spacing_nm":1100,"circuit_spacing_nm":5000,"obstruction_spacing_nm":5000,
    "edge_spacing_nm":0,"keepouts":[{"gds":[22,0],"spacing_nm":3200}],"target_pct":14.5,"max_pct":60,
    "support":{"layer":"COMP","drawn":[[22,0]],"fill":[22,4],"inset_nm":300,"spacing_nm":1900,
    "circuit_spacing_nm":3500,"obstruction_spacing_nm":3500,"edge_spacing_nm":1000,
    "keepouts":[{"gds":[30,0],"spacing_nm":1500}],"max_pct":70}}"#;

fn request(layers: &[String]) -> Request {
    Request::parse_json(&document(layers)).unwrap()
}

fn document(layers: &[String]) -> String {
    format!(
        r#"{{"schema":"ariadne-pnr/density-fill-request/1","grid_nm":{CELL},"layers":[{}]}}"#,
        layers.join(",")
    )
}

fn run(design: &Design, gds: &[u8], request: &Request) -> (Filled, Vec<(Pair, Rect)>) {
    let filled = fill(design, &library(), gds, request).unwrap();
    let rects = added(gds, &filled.gdsii);
    (filled, rects)
}

const DIE: Rect = [0, 0, 60_000, 60_000];
const CORNERS: [(i64, i64); 2] = [(0, 0), (60, 60)];

fn counts(layer: &LayerReport) -> (usize, usize, Outcome, Option<Limit>) {
    (
        layer.rectangles,
        layer.legal_rectangles,
        layer.outcome,
        layer.limit,
    )
}

#[test]
fn an_empty_die_reaches_the_target_of_every_layer() {
    let mut layers: Vec<_> = METALS
        .iter()
        .map(|(name, layer)| metal(name, *layer, 30.5, r#""max_pct":60"#))
        .collect();
    layers.push(POLY.to_owned());
    let gds = layout(DIE, |_| {});
    let (filled, rects) = run(&design(&CORNERS, ""), &gds, &request(&layers));
    let pairs = METALS
        .iter()
        .map(|(_, layer)| ((*layer, 4), 30.5))
        .chain([((30, 4), 14.5)]);
    for ((pair, target), report) in pairs.zip(&filled.report.layers) {
        let own = only(&rects, pair);
        let density = counted(DIE, &own);
        assert!(density >= target);
        // One rectangle fewer would miss the target.
        assert!(counted(DIE, &own[1..]) < target);
        assert_eq!((report.fill, report.outcome), (pair, Outcome::Reached));
        assert_eq!(
            (report.before.density_pct, report.rectangles),
            (0.0, own.len())
        );
        close(report.after.density_pct, density);
        close(report.after.area_um2, density * 36.0);
        let (side, spacing, edge) = if pair.0 == 30 {
            (5600, 1100.0, 0)
        } else {
            (2000, 1000.0, 500)
        };
        assert!(own
            .iter()
            .all(|r| (r[2] - r[0], r[3] - r[1]) == (side, side)));
        assert!(own.iter().all(|r| r[0] >= edge
            && r[1] >= edge
            && r[2] <= 60_000 - edge
            && r[3] <= 60_000 - edge));
        assert_apart(&own, spacing);
        // The choice is spread over the die, not packed at one end.
        for quadrant in [[0, 0, 30_000, 30_000], [30_000, 30_000, 60_000, 60_000]] {
            assert!((counted(quadrant, &own) - density).abs() < 5.0);
        }
    }
    // Each poly square lies 0.3 um out from its own dummy COMP.
    let (poly, comp) = (only(&rects, (30, 4)), only(&rects, (22, 4)));
    let inner: Vec<_> = poly
        .iter()
        .map(|r| [r[0] + 300, r[1] + 300, r[2] - 300, r[3] - 300])
        .collect();
    assert_eq!(comp, inner);
    assert_apart(&comp, 1900.0);
    assert!(comp
        .iter()
        .all(|r| r[0] >= 1000 && r[1] >= 1000 && r[2] <= 59_000 && r[3] <= 59_000));
    let support = filled.report.layers[5].support.as_ref().unwrap();
    close(support.after.density_pct, counted(DIE, &comp));
}

/// A die with a cell placed four ways, wires, a path, overlaps, old fill, a
/// keep-out, LEF obstructions and DEF blockages.
fn occupied() -> (Design, Vec<u8>, Vec<Rect>, Vec<Rect>) {
    let sections = "COMPONENTS 2 ;
- a block + PLACED ( 40000 40000 ) N ;
- b block + PLACED ( 20000 50000 ) FS ;
END COMPONENTS
BLOCKAGES 4 ;
- LAYER Metal1 RECT ( 50000 2000 ) ( 58000 6000 ) ;
- LAYER Metal1 + FILLS + SPACING 3000 RECT ( 50000 16000 ) ( 54000 20000 ) ;
- LAYER Metal1 + SLOTS RECT ( 0 0 ) ( 60000 60000 ) ;
- PLACEMENT RECT ( 0 0 ) ( 60000 60000 ) ;
END BLOCKAGES
";
    let metal = (34, 0);
    let gds = Gds::new()
        .cell("leaf", |gds| gds.rect(metal, [0, 0, 3000, 1000]))
        .cell("pair", |gds| {
            gds.place("leaf", false, DEGREES_0, None, &[(0, 0)]);
            gds.place("leaf", true, DEGREES_90, None, &[(5000, 0)]);
        })
        .cell("chip", |gds| {
            gds.rect((0, 0), DIE);
            gds.rect(metal, [0, 30_000, 60_000, 31_000]);
            gds.rect(metal, [10_000, 30_500, 12_000, 36_000]);
            gds.rect(metal, [10_000, 30_500, 12_000, 36_000]);
            gds.path(
                metal,
                2,
                400,
                &[(20_000, 10_000), (30_000, 10_000), (30_000, 20_000)],
            );
            gds.rect((34, 4), [45_000, 24_000, 47_000, 26_000]);
            gds.rect((152, 5), [5000, 45_000, 6000, 46_000]);
            gds.rect((36, 0), [0, 0, 60_000, 2000]);
            gds.place("pair", true, DEGREES_90, None, &[(4000, 5000)]);
            gds.place(
                "leaf",
                false,
                DEGREES_0,
                Some([3, 2]),
                &[(32_000, 34_000), (47_000, 34_000), (32_000, 38_000)],
            );
        })
        .end();
    // `leaf` mirrored and turned maps (x, y) to (y, x).
    let pair = [[0, 0, 3000, 1000], [5000, 0, 6000, 3000]];
    let mut drawn: Vec<Rect> = pair
        .iter()
        .map(|[a, b, c, d]| [4000 + b, 5000 + a, 4000 + d, 5000 + c])
        .collect();
    drawn.extend([
        [0, 30_000, 60_000, 31_000],
        [10_000, 30_500, 12_000, 36_000],
        [19_800, 9800, 30_200, 10_200],
        [29_800, 9800, 30_200, 20_200],
    ]);
    for i in 0..3 {
        for j in 0..2 {
            drawn.push([
                32_000 + 5000 * i,
                34_000 + 2000 * j,
                35_000 + 5000 * i,
                35_000 + 2000 * j,
            ]);
        }
    }
    // OBS of 4 by 2 um: at the lower left when N, at the upper left when FS.
    let obstructions = vec![
        [40_000, 40_000, 44_000, 42_000],
        [20_000, 54_000, 24_000, 56_000],
        [50_000, 2000, 58_000, 6000],
    ];
    (design(&CORNERS, sections), gds, drawn, obstructions)
}

#[test]
fn an_occupied_die_keeps_every_spacing_and_counts_overlaps_once() {
    let (design, gds, drawn, obstructions) = occupied();
    let old = [45_000, 24_000, 47_000, 26_000];
    // A target that needs every legal place.
    let request = request(&[metal("Metal1", 34, 60.0, r#""max_pct":90"#)]);
    let (filled, rects) = run(&design, &gds, &request);
    let own = only(&rects, (34, 4));
    assert!(own.len() > 100);
    assert_eq!(own.len(), rects.len());
    assert_clear(&own, &drawn, 2000.0);
    assert_clear(&own, &[old], 1000.0);
    assert_clear(&own, &[[5000, 45_000, 6000, 46_000]], 6000.0);
    assert_clear(&own, &obstructions, 1500.0);
    assert_clear(&own, &[[50_000, 16_000, 54_000, 20_000]], 3000.0);
    assert_apart(&own, 1000.0);
    assert!(own
        .iter()
        .all(|r| r[0] >= 500 && r[1] >= 500 && r[2] <= 59_500 && r[3] <= 59_500));
    let report = &filled.report.layers[0];
    let before = [&drawn[..], &[old]].concat();
    close(report.before.density_pct, counted(DIE, &before));
    close(
        report.after.density_pct,
        counted(DIE, &[&before[..], &own].concat()),
    );
    assert_eq!(
        counts(report),
        (own.len(), own.len(), Outcome::Shortfall, Some(Limit::Space))
    );

    // No legal place is left, by a scan over the grid.
    let free = |rect: Rect| {
        let far = |of: &[Rect], spacing: i64| {
            of.iter().all(|s| {
                rect[0] >= s[2] + spacing
                    || s[0] >= rect[2] + spacing
                    || rect[1] >= s[3] + spacing
                    || s[1] >= rect[3] + spacing
            })
        };
        far(&drawn, 2000)
            && far(&own, 1000)
            && far(&[old], 1000)
            && far(&obstructions, 1500)
            && far(&[[5000, 45_000, 6000, 46_000]], 6000)
            && far(&[[50_000, 16_000, 54_000, 20_000]], 3000)
    };
    for x in (500..=57_500).step_by(100) {
        for y in (500..=57_500).step_by(100) {
            assert!(
                !free([x, y, x + 2000, y + 2000]),
                "({x}, {y}) is legal and empty"
            );
        }
    }
    // Two runs agree.
    assert_eq!(fill(&design, &library(), &gds, &request).unwrap(), filled);
}

#[test]
fn poly_keeps_clear_of_the_circuit_on_both_of_its_layers() {
    let (poly, comp) = (
        [20_000, 20_000, 21_000, 40_000],
        [30_000, 20_000, 40_000, 24_000],
    );
    let gds = layout(DIE, |gds| {
        gds.rect((30, 0), poly);
        gds.rect((22, 0), comp);
    });
    let (filled, rects) = run(&design(&CORNERS, ""), &gds, &request(&[POLY.to_owned()]));
    let (squares, active) = (only(&rects, (30, 4)), only(&rects, (22, 4)));
    assert_eq!(squares.len(), active.len());
    assert_clear(&squares, &[poly], 5000.0);
    assert_clear(&squares, &[comp], 3200.0);
    assert_clear(&active, &[comp], 3500.0);
    assert_clear(&active, &[poly], 1500.0);
    let report = &filled.report.layers[0];
    assert_eq!(report.outcome, Outcome::Reached);
    close(
        report.after.density_pct,
        counted(DIE, &[&squares[..], &[poly]].concat()),
    );
    let support = report.support.as_ref().unwrap();
    close(support.before.density_pct, counted(DIE, &[comp]));
    close(
        support.after.density_pct,
        counted(DIE, &[&active[..], &[comp]].concat()),
    );
}

#[test]
fn a_layer_at_or_above_its_target_gets_nothing() {
    // Exactly half of the die, in two shapes that overlap.
    let gds = layout(DIE, |gds| {
        gds.rect((34, 0), [0, 0, 60_000, 20_000]);
        gds.rect((34, 0), [0, 10_000, 60_000, 30_000]);
    });
    for target in [50.0, 30.0] {
        let request = request(&[metal("Metal1", 34, target, r#""max_pct":50"#)]);
        let (filled, rects) = run(&design(&CORNERS, ""), &gds, &request);
        assert!(rects.is_empty());
        assert_eq!(filled.gdsii, gds);
        let report = &filled.report.layers[0];
        assert_eq!(report.before.density_pct, 50.0);
        assert_eq!(report.after, report.before);
        assert_eq!(counts(report), (0, 0, Outcome::AlreadyMet, None));
    }
}

#[test]
fn a_target_out_of_reach_is_a_shortfall_within_every_limit() {
    // A 3.5 um gap between wires leaves no room 2 um from both.
    let wires: Vec<Rect> = (0..12)
        .map(|i| [0, 5000 * i, 60_000, 5000 * i + 1500])
        .collect();
    let gds = layout(DIE, |gds| {
        wires.iter().for_each(|wire| gds.rect((34, 0), *wire))
    });
    let whole = design(&CORNERS, "");
    let (filled, rects) = run(
        &whole,
        &gds,
        &request(&[metal("Metal1", 34, 40.0, r#""max_pct":60"#)]),
    );
    let report = &filled.report.layers[0];
    assert!(rects.is_empty());
    assert_eq!(report.before.density_pct, 30.0);
    assert_eq!(
        counts(report),
        (0, 0, Outcome::Shortfall, Some(Limit::Space))
    );
    assert!(filled
        .report
        .to_json()
        .contains(r#""result":"shortfall","shortfall_pct":10,"limit":"legal_space""#));

    // Squares of 4 um2 on 100 um2: one more than five would pass 20.5%.
    let small = design(&[(0, 0), (10, 10)], "");
    let gds = layout([0, 0, 10_000, 10_000], |_| {});
    let (filled, rects) = run(
        &small,
        &gds,
        &request(&[metal("Metal1", 34, 20.5, r#""max_pct":20.5"#)]),
    );
    assert_eq!(rects.len(), 5);
    let report = &filled.report.layers[0];
    assert_eq!(
        counts(report),
        (5, 9, Outcome::Shortfall, Some(Limit::MaxDensity))
    );
    assert_eq!(report.after.density_pct, 20.0);

    // The upper bound of the dummy COMP stops the poly above it.
    let poly = POLY.replace(r#""max_pct":70"#, r#""max_pct":3"#);
    let (filled, rects) = run(&whole, &layout(DIE, |_| {}), &request(&[poly]));
    let report = &filled.report.layers[0];
    assert_eq!(
        (report.outcome, report.limit),
        (Outcome::Shortfall, Some(Limit::SupportMaxDensity))
    );
    // 25 um2 each on 3600 um2: four squares are 2.8%.
    assert_eq!(
        (only(&rects, (22, 4)).len(), only(&rects, (30, 4)).len()),
        (4, 4)
    );
}

#[test]
fn only_the_selected_layers_change() {
    let (design, gds, ..) = occupied();
    let (_, rects) = run(
        &design,
        &gds,
        &request(&[metal("Metal3", 42, 30.5, r#""max_pct":60"#)]),
    );
    assert!(!rects.is_empty());
    assert!(rects.iter().all(|(pair, _)| *pair == (42, 4)));
}

#[test]
fn fill_stays_inside_a_die_that_is_not_a_rectangle() {
    let corners = [(0, 0), (60, 0), (60, 20), (20, 20), (20, 60), (0, 60)];
    let gds = layout(DIE, |_| {});
    let request = request(&[metal("Metal1", 34, 60.0, r#""max_pct":90"#)]);
    let (filled, rects) = run(&design(&corners, ""), &gds, &request);
    let own = only(&rects, (34, 4));
    assert!(own.iter().any(|r| r[0] > 40_000) && own.iter().any(|r| r[1] > 40_000));
    assert_clear(&own, &[[20_000, 20_000, 60_000, 60_000]], 500.0);
    close(
        filled.report.layers[0].after.density_pct,
        counted(DIE, &own),
    );
}

#[test]
fn a_slanted_polygon_has_its_exact_area_and_keeps_its_spacing() {
    let triangle = [(10_000, 10_000), (50_000, 10_000), (10_000, 50_000)];
    let gds = layout(DIE, |gds| {
        gds.polygon((34, 0), &triangle);
        gds.rect((34, 0), [10_000, 10_000, 20_000, 20_000]);
    });
    let request = request(&[metal("Metal1", 34, 60.0, r#""max_pct":90"#)]);
    let (filled, rects) = run(&design(&CORNERS, ""), &gds, &request);
    close(filled.report.layers[0].before.area_um2, 800.0);
    let past_the_slope = rects.iter().filter(|(_, r)| r[0] > 12_000 && r[1] > 12_000);
    for (_, [x0, y0, ..]) in past_the_slope {
        // The distance from the lower left corner to the line x + y = 60 um.
        assert!((x0 + y0 - 60_000) as f64 / 2f64.sqrt() >= 2000.0);
    }
}

#[test]
fn a_layout_smaller_than_the_die_is_measured_over_its_final_extent() {
    let gds = Gds::new()
        .cell("chip", |gds| {
            gds.rect((34, 0), [20_000, 20_000, 30_000, 30_000])
        })
        .end();
    let request = request(&[metal("Metal1", 34, 30.0, r#""max_pct":100"#)]);
    let (filled, rects) = run(&design(&CORNERS, ""), &gds, &request);
    assert_eq!(filled.report.extent_before_um, [20.0, 20.0, 30.0, 30.0]);
    assert_eq!(filled.report.layers[0].before.density_pct, 100.0);
    let all: Vec<Rect> = rects
        .iter()
        .map(|(_, r)| *r)
        .chain([[20_000, 20_000, 30_000, 30_000]])
        .collect();
    let extent = all.iter().fold(all[0], |e, r| {
        [
            e[0].min(r[0]),
            e[1].min(r[1]),
            e[2].max(r[2]),
            e[3].max(r[3]),
        ]
    });
    assert_eq!(
        filled.report.extent_after_um,
        extent.map(|v| v as f64 / 1000.0)
    );
    close(
        filled.report.layers[0].after.density_pct,
        counted(extent, &all),
    );
}

#[test]
fn a_layout_that_cannot_be_measured_is_refused() {
    let whole = design(&CORNERS, "");
    let request = request(&[metal("Metal1", 34, 30.0, r#""max_pct":60"#)]);
    let refused = |gds: &[u8], words: &str| match fill(&whole, &library(), gds, &request) {
        Err(FillError::Layout(message)) => assert!(message.contains(words), "{message}"),
        other => panic!("{words}: {other:?}"),
    };
    let chip = |draw: fn(&mut Gds)| Gds::new().cell("chip", draw).end();
    refused(&Gds::new().cell("other", |_| {}).end(), "no structure chip");
    refused(
        &chip(|gds| gds.place("gone", false, DEGREES_0, None, &[(0, 0)])),
        "does not define it",
    );
    refused(
        &chip(|gds| gds.place("chip", false, DEGREES_0, None, &[(0, 0)])),
        "places itself",
    );
    refused(
        &chip(|gds| gds.place("chip", false, DEGREES_45, None, &[(0, 0)])),
        "multiple of 90",
    );
    refused(
        &chip(|gds| gds.path((34, 0), 1, 400, &[(0, 0), (9000, 0)])),
        "round ends on layer 34/0",
    );
    refused(
        &chip(|gds| gds.path((34, 0), 0, 400, &[(0, 0), (9000, 9000)])),
        "not rectilinear",
    );
    refused(
        &chip(|gds| gds.place("chip", false, DEGREES_0, Some([3, 1]), &[(0, 0)])),
        "no usable origin",
    );
    // A chain of structures, each placing the one defined before it.
    let deep = (0..1100).fold(Gds::new().cell("s0", |_| {}), |gds, i| {
        let (name, inner) = (format!("s{}", i + 1), format!("s{i}"));
        gds.cell(&name, |gds| {
            gds.place(&inner, false, DEGREES_0, None, &[(0, 0)])
        })
    });
    let deep = deep.cell("chip", |gds| {
        gds.place("s1100", false, DEGREES_0, None, &[(0, 0)])
    });
    refused(&deep.end(), "nested over 1000 deep");
    let far = design(&[(0, 0), (3_000_000, 60)], "");
    let gds = layout(DIE, |_| {});
    assert!(matches!(
        fill(&far, &library(), &gds, &request),
        Err(FillError::Design(_))
    ));
    // The same path on a layer that nothing measures is only an extent.
    let other = chip(|gds| gds.path((7, 0), 1, 400, &[(0, 0), (9000, 0)]));
    assert!(fill(&whole, &library(), &other, &request).is_ok());
    let gds = layout(DIE, |gds| gds.rect((34, 0), [0, 0, 1000, 1000]));
    for end in 0..gds.len() {
        assert!(matches!(
            fill(&whole, &library(), &gds[..end], &request),
            Err(FillError::Layout(_))
        ));
    }
}

#[test]
fn a_request_that_does_not_read_is_refused() {
    let good = document(&[
        metal("Metal1", 34, 30.0, r#""max_pct":60"#),
        POLY.to_owned(),
    ]);
    assert!(Request::parse_json(&good).is_ok());
    for (from, to, words) in [
        ("fill-request/1", "fill-request/2", "schema must be"),
        (
            r#""width_nm":2000"#,
            r#""width_nm":2050"#,
            "width_nm must be",
        ),
        (
            r#""spacing_nm":1000"#,
            r#""spacing_nm":0"#,
            "spacing_nm must be",
        ),
        (r#""width_nm":2000,"#, "", "width_nm is required"),
        (
            r#""offset_nm":[0,0],"spacing_nm":1000"#,
            r#""offset_nm":[0],"spacing_nm":1000"#,
            "offset_nm must be",
        ),
        (
            r#""max_pct":60}"#,
            r#""max_pct":20}"#,
            "target_pct is above max_pct",
        ),
        (
            r#""max_pct":60}"#,
            r#""max_pct":60,"colour":1}"#,
            "unknown key colour",
        ),
        (r#""fill":[34,4]"#, r#""fill":[34,0]"#, "not the fill pair"),
        (
            r#""fill":[34,4]"#,
            r#""fill":[22,4]"#,
            "two entries fill layer 22/4",
        ),
        (r#""gds":[152,5]"#, r#""gds":[30,4]"#, "reads layer 30/4"),
        (
            r#""inset_nm":300"#,
            r#""inset_nm":2800"#,
            "leaves no rectangle",
        ),
    ] {
        let changed = good.replacen(from, to, 1);
        assert_ne!(changed, good, "{from}");
        match Request::parse_json(&changed) {
            Err(FillError::Request(message)) => assert!(message.contains(words), "{message}"),
            other => panic!("{words}: {other:?}"),
        }
    }
}

struct Directory(PathBuf);

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn the_command_writes_what_the_library_gives_and_nothing_on_a_refusal() {
    let directory =
        Directory(std::env::temp_dir().join(format!("density-fill-{}", std::process::id())));
    std::fs::create_dir_all(&directory.0).unwrap();
    let file = |name: &str| directory.0.join(name);
    let layers = [metal("Metal1", 34, 30.5, r#""max_pct":60"#)];
    let gds = layout(DIE, |_| {});
    std::fs::write(file("lib.lef"), LEF).unwrap();
    std::fs::write(
        file("chip.def"),
        "VERSION 5.8 ;\nDESIGN chip ;\nUNITS DISTANCE MICRONS 1000 ;\nDIEAREA ( 0 0 ) ( 60000 60000 ) ;\nEND DESIGN\n",
    )
    .unwrap();
    std::fs::write(file("in.gds"), &gds).unwrap();
    std::fs::write(file("request.json"), document(&layers)).unwrap();
    let command = |input: &Path, out: &Path| {
        Command::new(env!("CARGO_BIN_EXE_ariadne-density-fill"))
            .args([
                "--lef".as_ref(),
                file("lib.lef").as_os_str(),
                "--def".as_ref(),
                file("chip.def").as_os_str(),
            ])
            .args([
                "--gds".as_ref(),
                input.as_os_str(),
                "--request".as_ref(),
                file("request.json").as_os_str(),
            ])
            .args([
                "--gds-out".as_ref(),
                out.as_os_str(),
                "--output".as_ref(),
                file("report.json").as_os_str(),
            ])
            .output()
            .unwrap()
    };
    let run = command(&file("in.gds"), &file("out.gds"));
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let expected = fill(&design(&CORNERS, ""), &library(), &gds, &request(&layers)).unwrap();
    assert_eq!(std::fs::read(file("out.gds")).unwrap(), expected.gdsii);
    let report = std::fs::read_to_string(file("report.json")).unwrap();
    assert_eq!(report, expected.report.to_json() + "\n");
    assert!(report.starts_with(r#"{"schema":"ariadne-pnr/density-fill/1","top":"chip","#));

    let refused = command(&file("lib.lef"), &file("none.gds"));
    assert_eq!(refused.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&refused.stderr)
        .starts_with("ariadne-density-fill: the layout is refused"));
    assert!(!file("none.gds").exists());
    assert_eq!(
        std::fs::read_to_string(file("report.json")).unwrap(),
        report
    );
    let shared = command(&file("in.gds"), &file("report.json"));
    assert_eq!(shared.status.code(), Some(2));
}
