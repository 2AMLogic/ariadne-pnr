//! A GDSII reader for density: the polygons of chosen layers under one
//! structure, its extent, and where a shape can be added to it.
//!
//! The stream is untrusted. Every record is bounds-checked, and the
//! flattened shape count is limited.
use super::FillError;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// A GDSII layer and datatype.
pub type Pair = (i16, i16);

/// The most polygons and placements one flattened layout may have.
const MAX_FLATTENED: usize = 20_000_000;

/// The deepest hierarchy read.
const MAX_DEPTH: usize = 1000;

type Point = (i64, i64);
/// `[x0, y0, x1, y1]`.
type Bounds = [i64; 4];

fn refuse<T>(message: impl Into<String>) -> Result<T, FillError> {
    Err(FillError::Layout(message.into()))
}

/// The offset and orientation of a placed structure. The mirror about the
/// x axis comes before the quarter turns.
#[derive(Clone, Copy)]
struct Transform {
    mirror: bool,
    turns: u8,
    at: Point,
}

impl Transform {
    const IDENTITY: Self = Self {
        mirror: false,
        turns: 0,
        at: (0, 0),
    };

    fn apply(self, (x, y): Point) -> Point {
        let y = if self.mirror { -y } else { y };
        let (x, y) = match self.turns {
            0 => (x, y),
            1 => (-y, x),
            2 => (-x, -y),
            _ => (y, -x),
        };
        (x + self.at.0, y + self.at.1)
    }

    /// The transform that applies `inner` and then `self`.
    fn after(self, inner: Self) -> Self {
        let turns = if self.mirror {
            4 - inner.turns
        } else {
            inner.turns
        };
        Self {
            mirror: self.mirror != inner.mirror,
            turns: (self.turns + turns) % 4,
            at: self.apply(inner.at),
        }
    }
}

struct Reference {
    target: String,
    transform: Transform,
    /// The counts and steps of an array. A single placement is 1 by 1.
    counts: (i64, i64),
    steps: (Point, Point),
}

#[derive(Default)]
struct Structure {
    shapes: BTreeMap<Pair, Vec<Vec<Point>>>,
    /// Drawn on a pair that [`Layout::flatten`] cannot give exactly.
    unsupported: BTreeMap<Pair, &'static str>,
    bounds: Option<Bounds>,
    references: Vec<Reference>,
    /// The offset of its `ENDSTR` record.
    end: usize,
}

/// A GDSII stream that was read.
pub(super) struct Layout<'a> {
    bytes: &'a [u8],
    /// Database units per micron.
    pub dbu_per_micron: i64,
    structures: HashMap<String, Structure>,
    top: String,
    /// The bounding box of everything under the top structure.
    pub extent: Option<Bounds>,
}

struct Records<'a> {
    bytes: &'a [u8],
    at: usize,
}

struct Record<'a> {
    at: usize,
    kind: u8,
    body: &'a [u8],
}

impl<'a> Records<'a> {
    fn next(&mut self) -> Result<Record<'a>, FillError> {
        let at = self.at;
        let Some(head) = self.bytes.get(at..at + 4) else {
            return refuse("the stream ends without ENDLIB");
        };
        let length = usize::from(u16::from_be_bytes([head[0], head[1]]));
        let body = (length >= 4)
            .then(|| self.bytes.get(at + 4..at + length))
            .flatten();
        let Some(body) = body else {
            return refuse(format!("the record at byte {at} is cut short"));
        };
        self.at = at + length;
        Ok(Record {
            at,
            kind: head[2],
            body,
        })
    }
}

impl Record<'_> {
    fn short(&self) -> Result<i16, FillError> {
        match self.body {
            [a, b] => Ok(i16::from_be_bytes([*a, *b])),
            _ => refuse(format!("the record at byte {} is not one integer", self.at)),
        }
    }

    fn long(&self) -> Result<i64, FillError> {
        match self.body {
            [a, b, c, d] => Ok(i32::from_be_bytes([*a, *b, *c, *d]).into()),
            _ => refuse(format!("the record at byte {} is not one integer", self.at)),
        }
    }

    fn points(&self) -> Result<impl Iterator<Item = Point> + '_, FillError> {
        if !self.body.len().is_multiple_of(8) {
            return refuse(format!("the XY at byte {} is cut short", self.at));
        }
        let number = |b: &[u8]| i64::from(i32::from_be_bytes([b[0], b[1], b[2], b[3]]));
        Ok(self
            .body
            .as_chunks::<8>()
            .0
            .iter()
            .map(move |b| (number(&b[..4]), number(&b[4..]))))
    }

    fn name(&self) -> String {
        let end = self
            .body
            .iter()
            .rposition(|&b| b != 0)
            .map_or(0, |last| last + 1);
        String::from_utf8_lossy(&self.body[..end]).into_owned()
    }

    /// The eight-byte reals of the record.
    fn reals(&self) -> Vec<f64> {
        let real = |bytes: &[u8; 8]| {
            let mantissa = bytes[1..].iter().fold(0u64, |m, &b| m << 8 | u64::from(b));
            let exponent = i32::from(bytes[0] & 0x7F) - 64;
            let value = mantissa as f64 / (1u64 << 56) as f64 * 16f64.powi(exponent);
            if bytes[0] & 0x80 == 0 {
                value
            } else {
                -value
            }
        };
        self.body.as_chunks::<8>().0.iter().map(real).collect()
    }
}

/// The records of one element that say what it is.
#[derive(Default)]
struct Element {
    layer: i16,
    datatype: i16,
    points: Vec<Point>,
    width: i64,
    path_type: i16,
    extensions: (i64, i64),
    name: String,
    mirror: bool,
    absolute: bool,
    magnification: Option<f64>,
    angle: f64,
    counts: (i64, i64),
}

fn element(records: &mut Records) -> Result<Element, FillError> {
    let mut element = Element {
        counts: (1, 1),
        ..Element::default()
    };
    loop {
        let record = records.next()?;
        match record.kind {
            0x0D => element.layer = record.short()?,
            // DATATYPE, TEXTTYPE, NODETYPE and BOXTYPE.
            0x0E | 0x16 | 0x2A | 0x2E => element.datatype = record.short()?,
            0x0F => element.width = record.long()?.abs(),
            0x10 => element.points.extend(record.points()?),
            0x11 => return Ok(element),
            0x12 => element.name = record.name(),
            0x13 => match record.body {
                [a, b, c, d] => {
                    let count = |a, b| i64::from(i16::from_be_bytes([a, b]));
                    element.counts = (count(*a, *b), count(*c, *d));
                }
                _ => return refuse(format!("the COLROW at byte {} is cut short", record.at)),
            },
            0x1A => {
                let flags = record.short()?;
                element.mirror = flags < 0;
                element.absolute = flags & 0b110 != 0;
            }
            0x1B => element.magnification = record.reals().first().copied(),
            0x1C => element.angle = record.reals().first().copied().unwrap_or(0.0),
            0x21 => element.path_type = record.short()?,
            0x30 => element.extensions.0 = record.long()?,
            0x31 => element.extensions.1 = record.long()?,
            0x04..=0x07 => {
                return refuse(format!(
                    "the element before byte {} has no ENDEL",
                    record.at
                ));
            }
            _ => {} // Properties, flags and presentation draw nothing.
        }
    }
}

fn reference(element: Element) -> Result<Reference, FillError> {
    let name = element.name;
    let quarter = element.angle / 90.0;
    if quarter.fract() != 0.0 || element.absolute || element.magnification.is_some_and(|m| m != 1.0)
    {
        return refuse(format!(
            "the placement of {name} is magnified or not at a multiple of 90 degrees"
        ));
    }
    let (columns, rows) = element.counts;
    let (at, steps) = match element.points[..] {
        [at] if (columns, rows) == (1, 1) => (at, ((0, 0), (0, 0))),
        [at, column, row] if columns > 0 && rows > 0 => {
            let step = |end: Point, count: i64| {
                let (x, y) = (end.0 - at.0, end.1 - at.1);
                (x % count == 0 && y % count == 0).then_some((x / count, y / count))
            };
            match (step(column, columns), step(row, rows)) {
                (Some(column), Some(row)) => (at, (column, row)),
                _ => return refuse(format!("the array of {name} has a fractional pitch")),
            }
        }
        _ => return refuse(format!("the placement of {name} has no usable origin")),
    };
    Ok(Reference {
        target: name,
        transform: Transform {
            mirror: element.mirror,
            turns: quarter.rem_euclid(4.0) as u8,
            at,
        },
        counts: element.counts,
        steps,
    })
}

/// The rectangles of a path with square corners, in doubled units so that an
/// odd width stays exact.
fn path(element: &Element) -> Result<Vec<[i64; 4]>, &'static str> {
    let width = element.width;
    let (first, last) = match element.path_type {
        0 => (0, 0),
        2 => (width, width),
        4 => (2 * element.extensions.0, 2 * element.extensions.1),
        _ => return Err("a path with round ends"),
    };
    let mut points = element.points.clone();
    points.dedup();
    let directions: Vec<Point> = points
        .windows(2)
        .map(|w| ((w[1].0 - w[0].0).signum(), (w[1].1 - w[0].1).signum()))
        .collect();
    if directions.is_empty() || directions.iter().any(|d| d.0 != 0 && d.1 != 0) {
        return Err("a path that is not rectilinear");
    }
    if directions
        .windows(2)
        .any(|w| (w[0].0 + w[1].0, w[0].1 + w[1].1) == (0, 0))
    {
        return Err("a path that turns back");
    }
    let mut out = Vec::new();
    for (index, (w, d)) in points.windows(2).zip(&directions).enumerate() {
        // A right-angle turn is filled out to the corner.
        let turn = |other: Option<&Point>, end| match other {
            Some(other) if other == d => 0,
            Some(_) => width,
            None => end,
        };
        let before = turn(index.checked_sub(1).map(|i| &directions[i]), first);
        let after = turn(directions.get(index + 1), last);
        let (a, b) = (
            (2 * w[0].0 - d.0 * before, 2 * w[0].1 - d.1 * before),
            (2 * w[1].0 + d.0 * after, 2 * w[1].1 + d.1 * after),
        );
        let (across_x, across_y) = (width * d.1.abs(), width * d.0.abs());
        out.push([
            a.0.min(b.0) - across_x,
            a.1.min(b.1) - across_y,
            a.0.max(b.0) + across_x,
            a.1.max(b.1) + across_y,
        ]);
    }
    Ok(out)
}

fn grow(bounds: &mut Option<Bounds>, points: impl IntoIterator<Item = Point>) {
    for (x, y) in points {
        let b = bounds.get_or_insert([x, y, x, y]);
        *b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
    }
}

impl Structure {
    fn draw(&mut self, kind: u8, element: Element, wanted: &BTreeSet<Pair>) {
        let pair = (element.layer, element.datatype);
        match kind {
            0x08 | 0x2D => {
                grow(&mut self.bounds, element.points.iter().copied());
                if wanted.contains(&pair) {
                    self.shapes.entry(pair).or_default().push(element.points);
                }
            }
            0x09 => match path(&element) {
                Ok(_) if element.width == 0 => grow(&mut self.bounds, element.points),
                Ok(rects) => {
                    let odd = rects.iter().flatten().any(|edge| edge % 2 != 0);
                    for [x0, y0, x1, y1] in rects {
                        let (low, high) = (
                            (x0.div_euclid(2), y0.div_euclid(2)),
                            ((x1 + 1).div_euclid(2), (y1 + 1).div_euclid(2)),
                        );
                        grow(&mut self.bounds, [low, high]);
                        if wanted.contains(&pair) {
                            self.shapes.entry(pair).or_default().push(vec![
                                low,
                                (high.0, low.1),
                                high,
                                (low.0, high.1),
                            ]);
                        }
                    }
                    if odd {
                        self.unsupported
                            .entry(pair)
                            .or_insert("a path of odd width");
                    }
                }
                Err(reason) => {
                    let reach =
                        element.width + element.extensions.0.max(element.extensions.1).max(0);
                    for (x, y) in &element.points {
                        grow(
                            &mut self.bounds,
                            [(x - reach, y - reach), (x + reach, y + reach)],
                        );
                    }
                    self.unsupported.entry(pair).or_insert(reason);
                }
            },
            // TEXT and NODE have points but no metal.
            _ => grow(&mut self.bounds, element.points),
        }
    }
}

impl<'a> Layout<'a> {
    /// Reads `bytes`, keeping the shapes on the `wanted` pairs, and finds
    /// the structure `top`.
    pub fn read(bytes: &'a [u8], top: &str, wanted: &BTreeSet<Pair>) -> Result<Self, FillError> {
        let mut records = Records { bytes, at: 0 };
        let mut dbu_per_micron = None;
        let mut structures = HashMap::new();
        let mut open: Option<(String, Structure)> = None;
        loop {
            let record = records.next()?;
            match (record.kind, &mut open) {
                (0x03, None) => {
                    let meters = record.reals().get(1).copied().unwrap_or(0.0);
                    let per_micron = 1e-6 / meters;
                    let rounded = per_micron.round();
                    if !(1.0..=1e6).contains(&rounded)
                        || (per_micron - rounded).abs() > 1e-6 * rounded
                    {
                        return refuse("the database unit is not a whole fraction of a micron");
                    }
                    dbu_per_micron = Some(rounded as i64);
                }
                (0x05, None) => {
                    let name = records.next()?;
                    if name.kind != 0x06 {
                        return refuse(format!("the structure at byte {} has no name", record.at));
                    }
                    open = Some((name.name(), Structure::default()));
                }
                (0x07, Some(_)) => {
                    let (name, mut structure) = open.take().expect("matched");
                    structure.end = record.at;
                    if structures.insert(name.clone(), structure).is_some() {
                        return refuse(format!("the stream defines {name} twice"));
                    }
                }
                (0x0A | 0x0B, Some((_, structure))) => {
                    structure
                        .references
                        .push(reference(element(&mut records)?)?);
                }
                (0x08 | 0x09 | 0x0C | 0x15 | 0x2D, Some((_, structure))) => {
                    structure.draw(record.kind, element(&mut records)?, wanted);
                }
                (0x04, None) => break,
                (0x04 | 0x05, Some((name, _))) => {
                    return refuse(format!("the structure {name} has no ENDSTR"));
                }
                _ => {}
            }
        }
        let Some(dbu_per_micron) = dbu_per_micron else {
            return refuse("the stream has no UNITS");
        };
        if !structures.contains_key(top) {
            return refuse(format!(
                "the stream has no structure {top}, the name of the DEF design"
            ));
        }
        let mut layout = Self {
            bytes,
            dbu_per_micron,
            structures,
            top: top.to_owned(),
            extent: None,
        };
        layout.extent = layout.bounds(top, 0, &mut HashMap::new())?;
        Ok(layout)
    }

    /// The bounding box of structure `name`. `known` holds those found, and
    /// `None` for one whose box is being found.
    fn bounds<'s>(
        &'s self,
        name: &'s str,
        depth: usize,
        known: &mut HashMap<&'s str, Option<Option<Bounds>>>,
    ) -> Result<Option<Bounds>, FillError> {
        match known.get(name) {
            Some(Some(bounds)) => return Ok(*bounds),
            Some(None) => return refuse(format!("the structure {name} places itself")),
            None => {}
        }
        let Some(structure) = self.structures.get(name) else {
            return refuse(format!("the stream places {name} and does not define it"));
        };
        if depth > MAX_DEPTH {
            return refuse(format!(
                "the structure {name} is nested over {MAX_DEPTH} deep"
            ));
        }
        known.insert(name, None);
        let mut bounds = structure.bounds;
        for reference in &structure.references {
            if let Some([x0, y0, x1, y1]) = self.bounds(&reference.target, depth + 1, known)? {
                let (columns, rows) = reference.counts;
                for (i, j) in [
                    (0, 0),
                    (columns - 1, 0),
                    (0, rows - 1),
                    (columns - 1, rows - 1),
                ] {
                    let placed = reference.placed(i, j);
                    grow(&mut bounds, [(x0, y0), (x1, y1)].map(|p| placed.apply(p)));
                }
            }
        }
        known.insert(name, Some(bounds));
        Ok(bounds)
    }

    /// The polygons of every wanted pair under the top structure.
    pub fn flatten(&self) -> Result<BTreeMap<Pair, Vec<Vec<Point>>>, FillError> {
        let mut out = BTreeMap::<Pair, Vec<Vec<Point>>>::new();
        let mut pending = vec![(self.top.as_str(), Transform::IDENTITY)];
        let mut count = 0usize;
        while let Some((name, transform)) = pending.pop() {
            let structure = &self.structures[name];
            count += 1 + structure.shapes.values().map(Vec::len).sum::<usize>();
            for reference in &structure.references {
                let (columns, rows) = reference.counts;
                if count + pending.len() + (columns * rows) as usize > MAX_FLATTENED {
                    return refuse(format!(
                        "the layout flattens to over {MAX_FLATTENED} shapes"
                    ));
                }
                for i in 0..columns {
                    for j in 0..rows {
                        pending.push((&reference.target, transform.after(reference.placed(i, j))));
                    }
                }
            }
            for (pair, polygons) in &structure.shapes {
                let placed = polygons
                    .iter()
                    .map(|points| points.iter().map(|&p| transform.apply(p)).collect());
                out.entry(*pair).or_default().extend(placed);
            }
        }
        Ok(out)
    }

    /// Refuses a wanted pair that some structure draws inexactly.
    pub fn check(&self, wanted: &BTreeSet<Pair>) -> Result<(), FillError> {
        let mut names: Vec<_> = self.structures.iter().collect();
        names.sort_by_key(|(name, _)| *name);
        for (name, structure) in names {
            for (pair, reason) in &structure.unsupported {
                if wanted.contains(pair) {
                    return refuse(format!(
                        "{name} draws {reason} on layer {}/{}",
                        pair.0, pair.1
                    ));
                }
            }
        }
        Ok(())
    }

    /// The stream with `elements` added at the end of the top structure.
    /// Every other byte is as it was read.
    pub fn with_elements(&self, elements: &[u8]) -> Vec<u8> {
        let end = self.structures[&self.top].end;
        [&self.bytes[..end], elements, &self.bytes[end..]].concat()
    }
}

impl Reference {
    fn placed(&self, column: i64, row: i64) -> Transform {
        let ((cx, cy), (rx, ry)) = self.steps;
        Transform {
            at: (
                self.transform.at.0 + column * cx + row * rx,
                self.transform.at.1 + column * cy + row * ry,
            ),
            ..self.transform
        }
    }
}
