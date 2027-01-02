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

/// An eight-byte GDSII real. `value` must be positive.
fn real(mut value: f64) -> [u8; 8] {
    let mut exponent = 64;
    while value < 1.0 / 16.0 {
        value *= 16.0;
        exponent -= 1;
    }
    let mut bytes = ((value * 2f64.powi(56)) as u64).to_be_bytes();
    bytes[0] = exponent;
    bytes
}

impl Gds {
    fn new() -> Self {
        Self::with_units(1.0 / 1000.0)
    }

    /// A stream whose database unit is `unit` microns.
    fn with_units(unit: f64) -> Self {
        let mut gds = Self(Vec::new());
        gds.record(0x00, 0x02, &600i16.to_be_bytes());
        gds.record(0x01, 0x02, &[0; 24]);
        gds.record(0x02, 0x06, b"lib\0");
        let units = [real(unit), real(unit * 1e-6)].concat();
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

    /// A BOUNDARY or BOX on 7/0 with just the given points.
    fn raw(&mut self, kind: u8, points: &[(i64, i64)]) {
        self.record(kind, 0x00, &[]);
        self.shorts(0x0D, &[7]);
        self.shorts(if kind == 0x2D { 0x2E } else { 0x0E }, &[0]);
        self.xy(points);
        self.record(0x11, 0x00, &[]);
    }

    fn rect(&mut self, pair: Pair, [x0, y0, x1, y1]: Rect) {
        self.polygon(pair, &[(x0, y0), (x1, y0), (x1, y1), (x0, y1)]);
    }

    fn path(&mut self, pair: Pair, kind: i16, width: i32, points: &[(i64, i64)]) {
        self.path_with_ends(pair, kind, width, [0, 0], points);
    }

    fn path_with_ends(
        &mut self,
        pair: Pair,
        kind: i16,
        width: i32,
        ends: [i32; 2],
        points: &[(i64, i64)],
    ) {
        self.record(0x09, 0x00, &[]);
        self.shorts(0x0D, &[pair.0]);
        self.shorts(0x0E, &[pair.1]);
        self.shorts(0x21, &[kind]);
        self.record(0x0F, 0x03, &width.to_be_bytes());
        if kind == 4 {
            self.record(0x30, 0x03, &ends[0].to_be_bytes());
            self.record(0x31, 0x03, &ends[1].to_be_bytes());
        }
        self.xy(points);
        self.record(0x11, 0x00, &[]);
    }

    fn text(&mut self, at: (i64, i64)) {
        self.record(0x0C, 0x00, &[]);
        self.shorts(0x0D, &[7]);
        self.shorts(0x16, &[0]);
        self.xy(&[at]);
        self.name(0x19, "label");
        self.record(0x11, 0x00, &[]);
    }

    fn node(&mut self, points: &[(i64, i64)]) {
        self.record(0x15, 0x00, &[]);
        self.shorts(0x0D, &[7]);
        self.shorts(0x2A, &[0]);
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
fn a_layer_that_needs_no_fill_still_requires_placed_components() {
    let unplaced = design(
        &CORNERS,
        "COMPONENTS 1 ;\n- a block + UNPLACED ;\nEND COMPONENTS\n",
    );
    let gds = layout(DIE, |gds| gds.rect((34, 0), DIE));
    let request = request(&[metal("Metal1", 34, 30.0, r#""max_pct":60"#)]);
    assert!(matches!(
        fill(&unplaced, &library(), &gds, &request),
        Err(FillError::Design(message)) if message.contains("component a is not placed")
    ));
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
fn fill_stays_inside_a_layout_smaller_than_the_die() {
    // Two metals, of which one meets its target and the other does not.
    let outline = [20_000, 10_000, 50_000, 40_000];
    let wide = [20_000, 10_000, 50_000, 22_000];
    let gds = layout(outline, |gds| gds.rect((34, 0), wide));
    let request = request(&[
        metal("Metal1", 34, 30.0, r#""max_pct":60"#),
        metal("Metal2", 36, 30.0, r#""max_pct":30.5"#),
    ]);
    let (filled, rects) = run(&design(&CORNERS, ""), &gds, &request);
    assert_eq!(filled.report.extent_um, [20.0, 10.0, 50.0, 40.0]);
    let [first, second] = &filled.report.layers[..] else {
        panic!("two layers");
    };
    assert_eq!(counts(first), (0, 0, Outcome::AlreadyMet, None));
    assert_eq!(first.after.density_pct, 40.0);
    assert_eq!(second.outcome, Outcome::Reached);
    let own = only(&rects, (36, 4));
    assert_eq!(own.len(), rects.len());
    assert!(own.iter().all(|r| r[0] >= outline[0]
        && r[1] >= outline[1]
        && r[2] <= outline[2]
        && r[3] <= outline[3]));
    close(second.after.density_pct, counted(outline, &own));
    assert!((30.0..=30.5).contains(&second.after.density_pct));
}

#[test]
fn a_layer_that_passes_over_its_own_extent_is_left_alone() {
    let gds = layout([0, 0, 10_000, 10_000], |gds| {
        gds.rect((34, 0), [0, 0, 10_000, 4000])
    });
    let die = design(&[(0, 0), (20, 20)], "");
    let (filled, rects) = run(
        &die,
        &gds,
        &request(&[metal("Metal1", 34, 30.0, r#""max_pct":60"#)]),
    );
    assert!(rects.is_empty());
    assert_eq!(filled.gdsii, gds);
    let report = &filled.report.layers[0];
    assert_eq!(counts(report), (0, 0, Outcome::AlreadyMet, None));
    assert_eq!(report.after.density_pct, 40.0);
}

#[test]
fn a_target_equal_to_the_upper_bound_is_reached_exactly() {
    // 29 squares of 4 um2 on 400 um2. 29 / 100 * 400 is below 116 in `f64`.
    let gds = layout([0, 0, 20_000, 20_000], |_| {});
    let (filled, rects) = run(
        &design(&[(0, 0), (20, 20)], ""),
        &gds,
        &request(&[metal("Metal1", 34, 29.0, r#""max_pct":29"#)]),
    );
    assert_eq!(rects.len(), 29);
    let report = &filled.report.layers[0];
    assert_eq!(counts(report), (29, 36, Outcome::Reached, None));
    assert_eq!(report.after.density_pct, 29.0);
}

#[test]
fn a_database_unit_that_is_not_a_whole_nanometre_keeps_sizes_and_grid() {
    // 1,440 nm is 2,016 units and the 5 nm grid is 7.
    let side = 60 * 1400;
    let gds = Gds::with_units(1.0 / 1400.0)
        .cell("chip", |gds| gds.rect((0, 0), [0, 0, side, side]))
        .end();
    let layer = metal("Metal1", 34, 30.0, r#""max_pct":60"#)
        .replace("_nm\":2000,\n", "_nm\":1440,\n")
        .replace(r#""width_nm":2000"#, r#""width_nm":1440"#)
        .replace(r#""edge_spacing_nm":500"#, r#""edge_spacing_nm":0"#);
    let text = document(&[layer]).replace(r#""grid_nm":100"#, r#""grid_nm":5"#);
    let request = Request::parse_json(&text).unwrap();
    assert_eq!(
        (request.layers[0].width_nm, request.layers[0].height_nm),
        (1440, 1440)
    );
    let (filled, rects) = run(&design(&CORNERS, ""), &gds, &request);
    assert!(rects.len() > 100);
    for (_, rect) in &rects {
        assert_eq!((rect[2] - rect[0], rect[3] - rect[1]), (2016, 2016));
        assert!(rect.iter().all(|v| v % 7 == 0), "{rect:?}");
    }
    let report = &filled.report.layers[0];
    assert_eq!(report.outcome, Outcome::Reached);
    close(
        report.after.density_pct,
        100.0 * (rects.len() * 2016 * 2016) as f64 / (side * side) as f64,
    );
}

#[test]
fn a_database_unit_that_misses_the_grid_is_refused() {
    // 10 mm from the origin, 1 / 1200 um cut to six digits is off by 4 nm.
    let far = design(&[(10_000, 0), (10_020, 20)], "");
    let request = request(&[metal("Metal1", 34, 30.0, r#""max_pct":60"#)]);
    let gds = |unit| {
        Gds::with_units(unit)
            .cell("chip", |gds| {
                gds.rect((0, 0), [12_000_000, 0, 12_024_000, 24_000])
            })
            .end()
    };
    let (_, rects) = run(&far, &gds(1.0 / 1200.0), &request);
    assert!(!rects.is_empty());
    assert!(rects
        .iter()
        .all(|(_, r)| r[0] >= 12_000_600 && r[2] <= 12_023_400));
    for unit in [0.000833333, 0.00083333333333] {
        match fill(&far, &library(), &gds(unit), &request) {
            Err(FillError::Layout(message)) => {
                assert!(message.contains("whole fraction of a micron"), "{message}")
            }
            other => panic!("{other:?}"),
        }
    }
}

/// The request of the GF180MCU counter.
fn gf180mcu() -> Request {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../scripts/checker/designs/counter/density-fill-gf180mcuD.json");
    Request::parse_json(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn space_that_a_slanted_side_uncovers_between_rows_is_filled() {
    // A Metal2 side on the line x + y = 25 um leaves one corner open.
    let side = 24_000;
    let wire = [0, 0, 5000, side];
    let slanted = [(0, 0), (side, 0), (side, 1000), (1000, side), (0, side)];
    let gds = layout([0, 0, side, side], |gds| {
        gds.rect((34, 0), wire);
        gds.polygon((36, 0), &slanted);
    });
    let (filled, rects) = run(&design(&[(0, 0), (24, 24)], ""), &gds, &gf180mcu());
    let report = &filled.report.layers[0];
    assert_eq!(report.outcome, Outcome::Reached);
    let own = only(&rects, (34, 4));
    // 14 squares of 4 um2 take 20.83% above 30.5%.
    assert_eq!(own.len(), 14);
    assert_apart(&own, 980.0);
    assert_clear(&own, &[wire], 2000.0);
    for [x0, y0, x1, y1] in own {
        assert!((x0 + y0 - 25_000) as f64 / 2f64.sqrt() >= 1000.0);
        assert!(x1 <= side - 490 && y1 <= side - 490);
        assert!(x0 % 5 == 0 && y0 % 5 == 0);
    }
}

#[test]
fn the_gf180mcu_request_keeps_metal_and_poly_away_from_the_guard_ring() {
    // GR.2 applies to the combined drawn and dummy layers.
    let ring = [
        [1000, 1000, 119_000, 17_000],
        [1000, 103_000, 119_000, 119_000],
        [1000, 17_000, 17_000, 103_000],
        [103_000, 17_000, 119_000, 103_000],
    ];
    let gds = layout([0, 0, 120_000, 120_000], |gds| {
        for side in ring {
            gds.rect((167, 5), side);
        }
    });
    let (_, rects) = run(&design(&[(0, 0), (120, 120)], ""), &gds, &gf180mcu());
    for layer in [34, 36, 42, 46, 81, 30] {
        let own = only(&rects, (layer, 4));
        assert!(!own.is_empty());
        assert_clear(&own, &ring, 10_000.0);
    }
}

#[test]
fn the_gf180mcu_request_keeps_metal1_and_metal2_off_plfuse() {
    // EF.18 and EF.19 use PLFUSE (125/5), distinct from POLYFUSE (220/0).
    let fuse = [13_000, 13_000, 14_260, 13_180];
    let gds = layout(DIE, |gds| gds.rect((125, 5), fuse));
    let (_, rects) = run(&design(&CORNERS, ""), &gds, &gf180mcu());
    for layer in [34, 36] {
        let own = only(&rects, (layer, 4));
        assert!(!own.is_empty());
        assert_clear(&own, &[fuse], 5.0);
    }
}

#[test]
fn the_gf180mcu_request_keeps_fill_clear_of_blockage_markers() {
    let marker = [0, 0, 30_000, 60_000];
    for (index, (_, layer)) in METALS.iter().enumerate() {
        let gds = layout(DIE, |gds| gds.rect((*layer, 5), marker));
        let (filled, rects) = run(&design(&CORNERS, ""), &gds, &gf180mcu());
        for (other, (_, metal)) in METALS.iter().enumerate() {
            let own = only(&rects, (*metal, 4));
            assert!(!own.is_empty());
            if other == index {
                assert_clear(&own, &[marker], 2000.0);
            } else {
                assert_eq!(filled.report.layers[other].outcome, Outcome::Reached);
            }
        }
    }
}

/// Wires that cross on every layer.
#[test]
fn the_gf180mcu_request_keeps_fill_clear_of_the_layers_above_and_below() {
    let request = gf180mcu();
    let side = 120_000;
    let circuit = [
        (30, [30_000, 40_000, 30_400, 60_000]),
        (34, [0, 20_000, side, 20_600]),
        (36, [60_000, 0, 60_400, side]),
        (42, [0, 70_000, side, 70_400]),
        (46, [90_000, 0, 91_600, side]),
        (81, [0, 100_000, side, 101_600]),
    ];
    let gds = layout([0, 0, side, side], |gds| {
        circuit
            .iter()
            .for_each(|(layer, rect)| gds.rect((*layer, 0), *rect))
    });
    let (filled, rects) = run(&design(&[(0, 0), (120, 120)], ""), &gds, &request);
    // DM.4 to DM.7, and DPF.12 and DPF.13.
    for (layer, near, spacing) in [
        (34, &[30, 36][..], 1000.0),
        (36, &[34, 42], 1000.0),
        (42, &[36, 46], 1000.0),
        (46, &[42, 81], 1000.0),
        (81, &[46], 1000.0),
        (30, &[34, 36], 2000.0),
    ] {
        let own = only(&rects, (layer, 4));
        assert!(!own.is_empty());
        for (_, wire) in circuit.iter().filter(|(other, _)| near.contains(other)) {
            assert_clear(&own, &[*wire], spacing);
        }
    }
    assert!(filled
        .report
        .layers
        .iter()
        .all(|layer| layer.outcome == Outcome::Reached));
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
    refused(
        &chip(|gds| {
            let points = [(4000, 4000), (8000, 4000), (8000, 4100), (8000, 4200)];
            gds.path((34, 0), 0, 2000, &points)
        }),
        "ends inside its own bend on layer 34/0",
    );
    refused(
        &chip(|gds| {
            let points = [(0, 0), (9000, 0)];
            gds.path_with_ends((34, 0), 4, 2000, [-5000, -4100], &points)
        }),
        "shorter than its negative extensions on layer 34/0",
    );
    // Shapes that readers drop or complete, on a layer that is not requested
    // and where they would pass the extent or not.
    let ring = [(0, 0), (70_000, 0), (70_000, 5000), (0, 5000), (0, 0)];
    let bow = [ring[0], ring[2], ring[1], ring[3], ring[0]];
    type Malformed<'a> = (u8, &'a [(i64, i64)], &'a str);
    let malformed: [Malformed; 8] = [
        (0x08, &[(70_000, 0)], "BOUNDARY"),
        (0x08, &[(1000, 0)], "BOUNDARY"),
        (0x08, &[], "BOUNDARY"),
        (0x08, &[ring[0], ring[1], ring[0]], "BOUNDARY"),
        (0x08, &ring[..4], "BOUNDARY"),
        (0x2D, &ring[..4], "BOX"),
        (0x2D, &[ring[0], ring[2]], "BOX"),
        (0x2D, &bow, "BOX"),
    ];
    for (kind, points, words) in malformed {
        refused(&layout(DIE, |gds| gds.raw(kind, points)), words);
    }
    for kind in [0x08, 0x2D] {
        let gds = layout(DIE, |gds| gds.raw(kind, &ring));
        let filled = fill(&whole, &library(), &gds, &request).unwrap();
        assert_eq!(filled.report.extent_um, [0.0, 0.0, 70.0, 60.0]);
    }
    // The structure of the design under another one, once and in an array,
    // also where only a structure between them is placed.
    for (counts, points) in [
        (None, &[(0, 0)][..]),
        (Some([2, 1]), &[(0, 0), (200_000, 0), (0, 0)]),
    ] {
        let gds = Gds::new()
            .cell("chip", |gds| gds.rect((0, 0), DIE))
            .cell("middle", |gds| {
                gds.place("chip", false, DEGREES_0, counts, points)
            })
            .cell("root", |gds| {
                gds.rect((34, 0), [0, 0, 60_000, 30_000]);
                gds.place("middle", false, DEGREES_0, None, &[(0, 0)]);
            })
            .end();
        refused(&gds, "middle places chip");
    }
    // A long chain of structures, each placing the one defined before it.
    let leaf = |gds: &mut Gds| gds.rect((34, 0), DIE);
    let deep = (0..20_000).fold(Gds::new().cell("s0", leaf), |gds, i| {
        let (name, inner) = (format!("s{}", i + 1), format!("s{i}"));
        gds.cell(&name, |gds| {
            gds.place(&inner, false, DEGREES_0, None, &[(0, 0)])
        })
    });
    let deep = deep.cell("chip", |gds| {
        gds.place("s20000", false, DEGREES_0, None, &[(0, 0)])
    });
    let deep = fill(&whole, &library(), &deep.end(), &request).unwrap();
    assert_eq!(deep.report.layers[0].before.density_pct, 100.0);
    let far = design(&[(0, 0), (3_000_000, 60)], "");
    let gds = layout(DIE, |_| {});
    assert!(matches!(
        fill(&far, &library(), &gds, &request),
        Err(FillError::Design(_))
    ));
    // A layout without an area has no density.
    refused(&chip(|_| {}), "no area");
    refused(&chip(|gds| gds.text((0, 0))), "no area");
    refused(&chip(|gds| gds.rect((0, 0), [0, 0, 9000, 0])), "no area");
    // Shapes that readers draw differently may not decide the extent, on
    // any layer or in any cell. Inside it they change nothing.
    let round = |y| move |gds: &mut Gds| gds.path((7, 0), 1, 2000, &[(2000, y), (9000, y)]);
    let bent = |gds: &mut Gds| {
        gds.path((7, 0), 0, 400, &[(1000, 1000), (9000, 1000), (1000, 1500)]);
    };
    type Draw<'a> = &'a dyn Fn(&mut Gds);
    let pulled = |gds: &mut Gds, back| {
        let points = [(20_000, 30_000), (30_000, 30_000)];
        gds.path_with_ends((7, 0), 4, 0, [back, 0], &points);
    };
    let inexact: [(Draw, bool); 9] = [
        // Drawn back past its far end, to where the extent does not reach.
        (&|gds| pulled(gds, -40_001), false),
        (&|gds| pulled(gds, -11_000), true),
        (&round(500), false),
        (&round(20_000), true),
        (&bent, false),
        (
            &|gds| gds.path((7, 0), 0, 401, &[(2000, 30_000), (9000, 30_000)]),
            true,
        ),
        (&|gds| gds.path((7, 0), 0, 401, &[(0, 0), (9000, 0)]), false),
        (&|gds| gds.node(&[(0, 0), (60_001, 0)]), false),
        (&|gds| gds.node(&[(0, 0), (60_000, 0)]), true),
    ];
    for (index, (draw, inside)) in inexact.into_iter().enumerate() {
        let gds = Gds::new()
            .cell("leaf", |gds| draw(gds))
            .cell("chip", |gds| {
                gds.rect((0, 0), DIE);
                gds.place("leaf", false, DEGREES_0, None, &[(0, 0)]);
            })
            .end();
        if inside {
            assert!(fill(&whole, &library(), &gds, &request).is_ok(), "{index}");
        } else {
            refused(&gds, "extent is not certain");
        }
    }
    // 40,000 placements of a cell of 1,000 shapes that places nothing.
    let many = Gds::new()
        .cell("leaf", |gds| {
            (0..1000).for_each(|_| gds.rect((34, 0), [0, 0, 100, 100]))
        })
        .cell("chip", |gds| {
            let corners = [(0, 0), (40_000, 0), (0, 40_000)];
            gds.place("leaf", false, DEGREES_0, Some([200, 200]), &corners);
        })
        .end();
    refused(&many, "flattens to over 20000000 shapes");
    let gds = layout(DIE, |gds| gds.rect((34, 0), [0, 0, 1000, 1000]));
    for end in 0..gds.len() {
        assert!(matches!(
            fill(&whole, &library(), &gds[..end], &request),
            Err(FillError::Layout(_))
        ));
    }
}

#[test]
fn a_path_has_the_area_and_the_extent_that_its_ends_give() {
    let small = design(&[(0, 0), (10, 10)], "");
    let outline = [0, 0, 10_000, 10_000];
    let request = request(&[metal("Metal1", 34, 20.0, r#""max_pct":20"#).replace(
        r#""circuit_spacing_nm":2000"#,
        r#""circuit_spacing_nm":1000"#,
    )]);
    type Case<'a> = (i16, i32, [i32; 2], &'a [(i64, i64)], &'a [Rect]);
    let cases: [Case; 4] = [
        // The last leg ends just where the bend does.
        (
            0,
            2000,
            [0, 0],
            &[(1000, 1000), (5000, 1000), (5000, 2000)],
            &[[1000, 0, 6000, 2000]],
        ),
        // Its points split a leg, and the middle leg is short.
        (
            0,
            2000,
            [0, 0],
            &[
                (1000, 1000),
                (4900, 1000),
                (5000, 1000),
                (5000, 1300),
                (7000, 1300),
            ],
            &[
                [1000, 0, 6000, 2000],
                [4000, 0, 6000, 2300],
                [4000, 300, 7000, 2300],
            ],
        ),
        (
            4,
            1000,
            [-500, 700],
            &[(1000, 1000), (1000, 4000), (3000, 4000)],
            &[[500, 1500, 1500, 4500], [500, 3500, 3700, 4500]],
        ),
        (4, 0, [-5000, 0], &[(-4000, 3000), (9000, 3000)], &[]),
    ];
    for (kind, width, ends, points, covers) in cases {
        let gds = layout(outline, |gds| {
            gds.path_with_ends((34, 0), kind, width, ends, points)
        });
        let (filled, rects) = run(&small, &gds, &request);
        assert_eq!(filled.report.extent_um, [0.0, 0.0, 10.0, 10.0]);
        let report = &filled.report.layers[0];
        close(report.before.density_pct, counted(outline, covers));
        let all = [covers, &only(&rects, (34, 4))].concat();
        close(report.after.density_pct, counted(outline, &all));
        assert!(report.after.density_pct <= 20.0);
    }
}

#[test]
fn a_die_whose_outline_doubles_back_is_filled_only_where_it_encloses() {
    let corners = [(0, 0), (10, 0), (10, 3), (0, 3), (0, 10)];
    let gds = layout([0, 0, 10_000, 10_000], |_| {});
    let request = request(&[metal("Metal1", 34, 30.0, r#""max_pct":60"#)]);
    let (filled, rects) = run(&design(&corners, ""), &gds, &request);
    assert_eq!(rects.len(), 3);
    assert!(rects.iter().all(|(_, r)| r[1] == 500 && r[3] == 2500));
    assert_eq!(filled.report.layers[0].outcome, Outcome::Shortfall);
}

#[test]
fn a_die_built_in_code_that_the_def_reader_would_refuse_is_an_error() {
    let gds = layout([0, 0, 10_000, 10_000], |_| {});
    let request = request(&[metal("Metal1", 34, 30.0, r#""max_pct":60"#)]);
    let triangle = vec![(0, 0), (10_000, 0), (0, 10_000)];
    for (points, words) in [
        (triangle, "diagonal"),
        (vec![(0, 0)], "at least two points"),
    ] {
        let mut die = design(&[(0, 0), (10, 10)], "");
        die.die_area.as_mut().unwrap().points = points;
        match fill(&die, &library(), &gds, &request) {
            Err(FillError::Design(message)) => assert!(message.contains(words), "{message}"),
            other => panic!("{words}: {other:?}"),
        }
    }
}

#[test]
fn a_layer_with_too_many_places_is_refused() {
    let gds = layout([0, 0, 1_000_000, 1_000_000], |_| {});
    let layer = metal("Metal1", 34, 0.000001, r#""max_pct":0.000001"#)
        .replace("_nm\":2000,", "_nm\":100,")
        .replace(r#""spacing_nm":1000"#, r#""spacing_nm":100"#);
    match fill(
        &design(&[(0, 0), (1000, 1000)], ""),
        &library(),
        &gds,
        &request(&[layer]),
    ) {
        Err(FillError::Request(message)) => assert!(
            message.contains("Metal1 has over 4000000 legal places"),
            "{message}"
        ),
        other => panic!("{other:?}"),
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

#[test]
fn fill_refuses_a_request_built_in_code_that_the_reader_would() {
    let good = request(&[
        metal("Metal1", 34, 30.0, r#""max_pct":60"#),
        POLY.to_owned(),
    ]);
    let whole = design(&CORNERS, "");
    let gds = layout(DIE, |_| {});
    assert!(good.validate().is_ok());
    type Change = fn(&mut Request);
    let changes: [(Change, &str); 15] = [
        (|r| r.layers.push(r.layers[0].clone()), "two entries fill"),
        (|r| r.layers.clear(), "1 to 64 entries"),
        (|r| r.grid_nm = 0, "grid_nm must be"),
        (|r| r.layers[0].shapes.spacing_nm = 0, "spacing_nm must be"),
        (
            |r| r.layers[0].shapes.circuit_spacing_nm = -100,
            "circuit_spacing_nm must be",
        ),
        (
            |r| r.layers[0].shapes.edge_spacing_nm = -100,
            "edge_spacing_nm must be",
        ),
        (
            |r| r.layers[0].shapes.keepouts[0].spacing_nm = 50,
            "keepout's spacing_nm must be",
        ),
        (|r| r.layers[0].width_nm = i64::MAX, "width_nm must be"),
        (|r| r.layers[0].height_nm = 0, "height_nm must be"),
        (|r| r.layers[0].offset_nm.1 = -100, "offset_nm must be"),
        (|r| r.layers[0].target_pct = f64::NAN, "target_pct must be"),
        (|r| r.layers[0].shapes.max_pct = f64::NAN, "max_pct must be"),
        (|r| r.layers[0].shapes.fill = (34, 256), "layer 34/256"),
        (
            |r| r.layers[1].support.as_mut().unwrap().inset_nm = 2800,
            "leaves no rectangle",
        ),
        (
            |r| r.layers[1].support.as_mut().unwrap().shapes.spacing_nm = 0,
            "the support: spacing_nm must be",
        ),
    ];
    for (change, words) in changes {
        let mut request = good.clone();
        change(&mut request);
        match fill(&whole, &library(), &gds, &request) {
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
