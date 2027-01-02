//! A GDSII reader for density: the polygons of chosen layers under one
//! structure, its extent, and where a shape can be added to it.
//!
//! The stream is untrusted. Every record is bounds-checked, and the
//! flattened shape count is limited before any shape is copied.
use super::FillError;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// A GDSII layer and datatype.
pub type Pair = (i16, i16);

/// How far the database unit may be from a whole fraction of a micron. It
/// covers the rounding of an eight-byte real, and moves no 32-bit coordinate
/// by more than 0.003 of a unit.
const UNIT_ROUNDOFF: f64 = 1e-12;

/// The most polygons and placements one flattened layout may have.
const MAX_FLATTENED: u64 = 20_000_000;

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

/// The box of some shapes.
#[derive(Clone, Copy, Default, PartialEq)]
struct Extent {
    /// Of the shapes whose outline is exact.
    exact: Option<Bounds>,
    /// Of every shape, with those whose outline depends on the reader at
    /// the farthest any reader draws them.
    reach: Option<Bounds>,
}

impl Extent {
    fn grow(&mut self, points: impl IntoIterator<Item = Point>) {
        for point in points {
            grow(&mut self.exact, [point]);
            grow(&mut self.reach, [point]);
        }
    }
}

/// What a structure holds with everything it places.
#[derive(Clone, Copy)]
struct Measure {
    extent: Extent,
    /// Its placements, itself included, and its wanted polygons.
    flattened: u64,
}

#[derive(Default)]
struct Structure {
    shapes: BTreeMap<Pair, Vec<Vec<Point>>>,
    /// Drawn on a pair that [`Layout::flatten`] cannot give exactly.
    unsupported: BTreeMap<Pair, &'static str>,
    extent: Extent,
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
    measure: Measure,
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

impl Element {
    /// What is wrong with the points of a shape of this `kind`. Readers drop
    /// or complete such a shape, each in its own way, so it has no extent.
    fn fault(&self, kind: u8) -> Option<&'static str> {
        let (fine, fault) = match (kind, &self.points[..]) {
            (0x08, points) => (
                points.len() >= 4 && points.first() == points.last(),
                "a BOUNDARY that is not a closed ring of at least four points",
            ),
            (0x2D, points) => (
                matches!(*points, [a, b, c, d, end] if end == a
                    && ([b, d] == [(c.0, a.1), (a.0, c.1)]
                        || [d, b] == [(c.0, a.1), (a.0, c.1)])),
                "a BOX that is not a closed ring of four corners",
            ),
            (0x0C, points) => (points.len() == 1, "a TEXT without a single point"),
            (_, points) => (!points.is_empty(), "a PATH or NODE without points"),
        };
        (!fine).then_some(fault)
    }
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
    let direction = |a: Point, b: Point| ((b.0 - a.0).signum(), (b.1 - a.1).signum());
    // The corners alone, so that every leg runs from bend to bend.
    let mut points: Vec<Point> = Vec::with_capacity(element.points.len());
    for &point in &element.points {
        match points[..] {
            [.., last] if last == point => continue,
            [.., before, last] if direction(before, last) == direction(last, point) => {
                points.pop();
            }
            _ => {}
        }
        points.push(point);
    }
    let directions: Vec<Point> = points.windows(2).map(|w| direction(w[0], w[1])).collect();
    if directions.is_empty() || directions.iter().any(|d| d.0 != 0 && d.1 != 0) {
        return Err("a path that is not rectilinear");
    }
    if directions
        .windows(2)
        .any(|w| (w[0].0 + w[1].0, w[0].1 + w[1].1) == (0, 0))
    {
        return Err("a path that turns back");
    }
    let end = directions.len() - 1;
    let mut out = Vec::new();
    for (index, (w, d)) in points.windows(2).zip(&directions).enumerate() {
        let length = 2 * ((w[1].0 - w[0].0).abs() + (w[1].1 - w[0].1).abs());
        // A right-angle turn is filled out to the corner.
        let before = if index == 0 { first } else { width };
        let after = if index == end { last } else { width };
        // An end inside the square of a bend cuts that square, and ends
        // drawn back past each other leave no path.
        let outer = index == 0 || index == end;
        if end > 0 && outer && length + before + after < 2 * width {
            return Err("a path that ends inside its own bend");
        }
        if length + before + after < 0 {
            return Err("a path shorter than its negative extensions");
        }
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

/// How far from its points any reader may draw a path. A bend is taken at
/// its full miter, and an end at the corner of a square cap.
fn path_reach(element: &Element) -> i64 {
    let half = element.width as f64 / 2.0;
    // A negative extension longer than the path comes out at the other end.
    let cap = element.extensions.0.abs().max(element.extensions.1.abs()) as f64;
    let mut points = element.points.clone();
    points.dedup();
    let bends = points.windows(3).map(|p| {
        let side = |to: Point| ((to.0 - p[1].0) as f64, (to.1 - p[1].1) as f64);
        let (a, b) = (side(p[0]), side(p[2]));
        let cosine = (a.0 * b.0 + a.1 * b.1) / (a.0.hypot(a.1) * b.0.hypot(b.1));
        half / ((1.0 - cosine) / 2.0).max(0.0).sqrt()
    });
    let reach = bends.fold(half.hypot(cap.max(half)), f64::max);
    // A path that turns back has no finite miter.
    reach.ceil().min(f64::from(i32::MAX)) as i64 + 1
}

fn grow(bounds: &mut Option<Bounds>, points: impl IntoIterator<Item = Point>) {
    for (x, y) in points {
        let b = bounds.get_or_insert([x, y, x, y]);
        *b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
    }
}

impl Structure {
    /// Measures it with what `inner` gives for the structures it places.
    fn measure(&self, inner: impl Fn(&str) -> Measure) -> Measure {
        let polygons = self.shapes.values().map(Vec::len).sum::<usize>();
        let mut whole = Measure {
            extent: self.extent,
            flattened: 1 + polygons as u64,
        };
        for reference in &self.references {
            let inner = inner(&reference.target);
            let (columns, rows) = reference.counts;
            let placed = ((columns * rows) as u64).saturating_mul(inner.flattened);
            whole.flattened = whole.flattened.saturating_add(placed);
            for (i, j) in [
                (0, 0),
                (columns - 1, 0),
                (0, rows - 1),
                (columns - 1, rows - 1),
            ] {
                let transform = reference.placed(i, j);
                for (bounds, inner) in [
                    (&mut whole.extent.exact, inner.extent.exact),
                    (&mut whole.extent.reach, inner.extent.reach),
                ] {
                    if let Some([x0, y0, x1, y1]) = inner {
                        grow(bounds, [(x0, y0), (x1, y1)].map(|p| transform.apply(p)));
                    }
                }
            }
        }
        whole
    }

    fn draw(&mut self, kind: u8, element: Element, wanted: &BTreeSet<Pair>) {
        let pair = (element.layer, element.datatype);
        match kind {
            0x08 | 0x2D => {
                self.extent.grow(element.points.iter().copied());
                if wanted.contains(&pair) {
                    self.shapes.entry(pair).or_default().push(element.points);
                }
            }
            0x09 => match path(&element) {
                Ok(rects) if rects.iter().flatten().all(|edge| edge % 2 == 0) => {
                    for rect in rects {
                        let [x0, y0, x1, y1] = rect.map(|edge| edge / 2);
                        self.extent.grow([(x0, y0), (x1, y1)]);
                        // A path without width has an extent and no area.
                        if element.width > 0 && wanted.contains(&pair) {
                            let corners = vec![(x0, y0), (x1, y0), (x1, y1), (x0, y1)];
                            self.shapes.entry(pair).or_default().push(corners);
                        }
                    }
                }
                inexact => {
                    let reason = inexact.err().unwrap_or("a path of odd width");
                    let reach = path_reach(&element);
                    for (x, y) in &element.points {
                        let corners = [(x - reach, y - reach), (x + reach, y + reach)];
                        grow(&mut self.extent.reach, corners);
                    }
                    self.unsupported.entry(pair).or_insert(reason);
                }
            },
            // Not every reader keeps a NODE.
            0x15 => grow(&mut self.extent.reach, element.points),
            // TEXT has a point but no metal.
            _ => self.extent.grow(element.points),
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
                        || (per_micron - rounded).abs() > UNIT_ROUNDOFF * rounded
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
                    let element = element(&mut records)?;
                    if let Some(fault) = element.fault(record.kind) {
                        return refuse(format!("the element at byte {} is {fault}", record.at));
                    }
                    structure.draw(record.kind, element, wanted);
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
            measure: Measure {
                extent: Extent::default(),
                flattened: 0,
            },
        };
        layout.measure = layout.measured()?;
        layout.check_top()?;
        Ok(layout)
    }

    /// Refuses a stream that places the top structure in another one. Shapes
    /// outside it would go unseen, and its fill would repeat with it.
    fn check_top(&self) -> Result<(), FillError> {
        let places_top = |s: &Structure| s.references.iter().any(|r| r.target == self.top);
        let parents = self.structures.iter().filter(|(_, s)| places_top(s));
        match parents.map(|(name, _)| name).min() {
            Some(parent) => refuse(format!(
                "{parent} places {}, the structure of the DEF design, which must be a top structure",
                self.top
            )),
            None => Ok(()),
        }
    }

    /// The bounding box of everything under the top structure. Refuses a
    /// box without area, over which no density is defined, and one that a
    /// shape without an exact outline may pass.
    pub fn extent(&self) -> Result<Bounds, FillError> {
        let Extent { exact, reach } = self.measure.extent;
        if exact != reach {
            return refuse(
                "its extent is not certain, because a NODE or a path with round ends, \
                 diagonal segments, an odd width or a cut bend may reach past every other shape",
            );
        }
        match exact {
            Some(b) if b[0] < b[2] && b[1] < b[3] => Ok(b),
            _ => refuse("its extent has no area, so it has no density"),
        }
    }

    /// Measures the top structure, and every structure under it first.
    fn measured(&self) -> Result<Measure, FillError> {
        // `None` stands for a structure that is on the stack.
        let mut known = HashMap::<&str, Option<Measure>>::from([(self.top.as_str(), None)]);
        // Each with the number of its references that were followed.
        let mut stack = vec![(self.top.as_str(), 0)];
        loop {
            let (name, followed) = stack.last_mut().expect("the top returns when it ends");
            let structure = &self.structures[*name];
            if let Some(reference) = structure.references.get(*followed) {
                *followed += 1;
                let target = reference.target.as_str();
                match known.get(target) {
                    Some(Some(_)) => {}
                    Some(None) => {
                        return refuse(format!("the structure {target} places itself"));
                    }
                    None if self.structures.contains_key(target) => {
                        known.insert(target, None);
                        stack.push((target, 0));
                    }
                    None => {
                        return refuse(format!(
                            "the stream places {target} and does not define it"
                        ));
                    }
                }
                continue;
            }
            let measure = structure.measure(|name| known[name].expect("measured before"));
            known.insert(*name, Some(measure));
            stack.pop();
            if stack.is_empty() {
                return Ok(measure);
            }
        }
    }

    /// The polygons of every wanted pair under the top structure.
    pub fn flatten(&self) -> Result<BTreeMap<Pair, Vec<Vec<Point>>>, FillError> {
        if self.measure.flattened > MAX_FLATTENED {
            return refuse(format!(
                "the layout flattens to over {MAX_FLATTENED} shapes"
            ));
        }
        let mut out = BTreeMap::<Pair, Vec<Vec<Point>>>::new();
        let mut pending = vec![(self.top.as_str(), Transform::IDENTITY)];
        while let Some((name, transform)) = pending.pop() {
            let structure = &self.structures[name];
            for reference in &structure.references {
                let (columns, rows) = reference.counts;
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
