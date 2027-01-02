//! Density fill: unconnected dummy rectangles in a full GDSII layout.
//!
//! [`fill`] reads the merged layout of a design, cells included, and adds
//! rectangles on the fill layers a [`Request`] selects until each reaches
//! its target density. It adds no net, via or other shape. `docs/density-fill.md`
//! describes the request and the GF180MCU settings.
//!
//! # Density
//!
//! The density of a layer is the area its drawn and fill shapes cover, over
//! the area of the layout's extent, the bounding box of everything under
//! the top structure. A point under several shapes counts once. Fill stays
//! inside that extent, so no layer's fill changes what another is measured
//! over. A layout whose extent is uncertain or has no area is refused.
//!
//! # Legal places
//!
//! A rectangle lies inside the DEF `DIEAREA` and the layout's extent, on the
//! manufacturing grid. It keeps the requested spacing from
//!
//! * the drawn shapes of its layer, whether wiring, supply or cell geometry,
//! * the fill already in the layout and the fill added,
//! * the shapes of each keep-out layer,
//! * the LEF `OBS` of every placed macro on its layer, and
//! * the DEF `BLOCKAGES` of its layer, except `SLOTS`. A `SPACING` of the
//!   blockage counts when it is greater.
//!
//! Two shapes are too close when they are nearer than the spacing along `x`
//! and along `y` at once. That refuses every place the Euclidean distance
//! refuses, and a few more at corners.
//!
//! A layer with a [`Support`] gets a second rectangle under each of its own,
//! inset on every side, as a dummy Poly2 square needs dummy COMP. Both must
//! be legal on their own layers.
//!
//! # Placement
//!
//! Rows rise from the bottom of that area. Each starts at the lowest height
//! where an obstacle or a placed rectangle stops blocking, and takes every
//! rectangle that fits from left to right. Beside a slanted side that leans
//! away, space opens at any height, so every grid step there is a row. Where
//! that is over 100,000 steps in one layer, only every second, third or
//! later one is, as the limit needs. When more places are legal than
//! the target needs, an even choice along that order is used. The result is
//! deterministic. It is greedy, so a shortfall says that this placement
//! found no more room, not that none exists.

mod layout;
mod region;
mod report;
mod request;

pub use layout::Pair;
pub use report::{Coverage, LayerReport, Limit, Outcome, Report, SupportReport, REPORT_SCHEMA};
pub use request::{LAYER_LIMIT, REQUEST_SCHEMA};

use crate::def::{Blockage, BlockagePurpose, Design, PinRule, Position, ViaGeometry};
use crate::lef::{Macro, Shape, Technology};
use layout::Layout;
use region::{decompose, outside, union_area, Obstacles, Trapezoid};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

/// The most legal places one layer may have. It bounds the memory and time of
/// a search whose squares are tiny next to the layout.
const MAX_PLACES: usize = 4_000_000;

/// The most rows one layer may have for slanted obstacles alone. It bounds the
/// time of a search whose grid is tiny next to the layout.
const MAX_SLOPE_ROWS: i64 = 100_000;

/// What to fill. Lengths are whole nanometres and multiples of the grid.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    /// The manufacturing grid of every added corner.
    pub grid_nm: i64,
    /// The selected layers, each with its own fill pair.
    pub layers: Vec<LayerFill>,
}

/// The shapes of one layer and the distances fill keeps from them.
#[derive(Debug, Clone, PartialEq)]
pub struct Shapes {
    /// The LEF and DEF name, which finds its obstructions and blockages.
    pub layer: String,
    /// The pairs that hold circuit shapes.
    pub drawn: Vec<Pair>,
    /// The pair that takes the fill. Shapes already on it count as fill.
    pub fill: Pair,
    /// From fill to fill.
    pub spacing_nm: i64,
    /// From fill to the drawn pairs.
    pub circuit_spacing_nm: i64,
    /// From fill to LEF `OBS` and DEF `BLOCKAGES`.
    pub obstruction_spacing_nm: i64,
    /// From fill to the die edge.
    pub edge_spacing_nm: i64,
    pub keepouts: Vec<Keepout>,
    /// The density no fill may take the layer above.
    pub max_pct: f64,
}

/// A GDSII pair that fill stays away from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Keepout {
    pub gds: Pair,
    pub spacing_nm: i64,
}

/// One selected layer.
#[derive(Debug, Clone, PartialEq)]
pub struct LayerFill {
    pub shapes: Shapes,
    pub width_nm: i64,
    pub height_nm: i64,
    /// Where the first rectangle goes in an empty die, from the lower left
    /// corner its edge spacing and the extent allow.
    pub offset_nm: (i64, i64),
    pub target_pct: f64,
    pub support: Option<Support>,
}

/// A rectangle on another layer under each rectangle of a fill layer.
#[derive(Debug, Clone, PartialEq)]
pub struct Support {
    pub shapes: Shapes,
    /// How far each side lies inside the fill rectangle.
    pub inset_nm: i64,
}

impl LayerFill {
    /// The shapes of the layer and of its support.
    fn parts(&self) -> impl Iterator<Item = &Shapes> {
        std::iter::once(&self.shapes).chain(self.support.iter().map(|s| &s.shapes))
    }
}

/// Why a layout was not filled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FillError {
    /// The request does not read, holds a value out of range, or gives a
    /// layer too many places to search.
    Request(String),
    /// The GDSII stream does not read, or has no exact area.
    Layout(String),
    /// The DEF design lacks or contradicts something the fill needs.
    Design(String),
}

impl fmt::Display for FillError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Request(message) => write!(f, "the request is refused: {message}"),
            Self::Layout(message) => write!(f, "the layout is refused: {message}"),
            Self::Design(message) => write!(f, "the design is refused: {message}"),
        }
    }
}

impl std::error::Error for FillError {}

/// A filled layout.
#[derive(Debug, Clone, PartialEq)]
pub struct Filled {
    /// The input stream with the fill added to its top structure.
    pub gdsii: Vec<u8>,
    pub report: Report,
}

/// One rectangle a placement draws, relative to its lower left corner.
struct Part<'a> {
    shapes: &'a Shapes,
    inset: f64,
    size: (f64, f64),
    /// The areas covered before fill and of the whole extent.
    before: f64,
    extent: f64,
}

struct Placed<'a> {
    position: Position,
    model: &'a Macro,
    size: (i64, i64),
}

/// Resolve the components once, even if every layer already meets its target.
fn placements<'a>(design: &Design, library: &'a Technology) -> Result<Vec<Placed<'a>>, FillError> {
    let macros = library.macro_index();
    let mut placed = Vec::with_capacity(design.components.len());
    for component in &design.components {
        let refuse = |what| FillError::Design(format!("component {} {what}", component.name));
        let Some(position) = component.placement.position() else {
            return Err(refuse("is not placed"));
        };
        let Some(Some(model)) = macros.get(component.model.as_str()) else {
            return Err(refuse("has no unique LEF macro"));
        };
        let Some(size) = model.size else {
            return Err(refuse("has a macro without SIZE"));
        };
        placed.push(Placed {
            position,
            model,
            size,
        });
    }
    Ok(placed)
}

/// The layout and design every layer is filled against.
struct Context<'a> {
    design: &'a Design,
    placed: Vec<Placed<'a>>,
    polygons: BTreeMap<Pair, Vec<Vec<(i64, i64)>>>,
    die: Vec<(f64, f64)>,
    extent: [f64; 4],
    /// GDSII database units per micron.
    dbu: i64,
    /// DEF database units per micron.
    def_dbu: i64,
    /// LEF database units per micron.
    lef_dbu: i64,
}

/// `value` in units of `to` per micron, from units of `from` per micron. A
/// whole result is exact, because both steps round to the nearest number.
fn rescale(value: i64, from: i64, to: i64) -> f64 {
    value as f64 * to as f64 / from as f64
}

/// Adds the fill of `request` to `gdsii`, the full layout of `design`. A
/// request that [`Request::validate`] refuses is an error here too. See the
/// [module documentation](self).
pub fn fill(
    design: &Design,
    library: &Technology,
    gdsii: &[u8],
    request: &Request,
) -> Result<Filled, FillError> {
    request.validate()?;
    let refuse = |message: &str| FillError::Design(message.to_owned());
    let mut wanted = BTreeSet::new();
    for shapes in request.layers.iter().flat_map(LayerFill::parts) {
        wanted.insert(shapes.fill);
        wanted.extend(&shapes.drawn);
        wanted.extend(shapes.keepouts.iter().map(|k| k.gds));
    }
    let layout = Layout::read(gdsii, &design.name, &wanted)?;
    layout.check(&wanted)?;
    let extent = layout.extent()?.map(|v| v as f64);
    let scale = design.scale.ok_or(refuse("it has no UNITS"))?;
    let die_area = design
        .die_area
        .as_ref()
        .ok_or(refuse("it has no DIEAREA"))?;
    die_area
        .validate()
        .map_err(|error| refuse(&error.to_string()))?;
    let corners = &die_area.points;
    let dbu = layout.dbu_per_micron;
    let def_dbu = scale.dbu_per_micron();
    let scaled = |(x, y)| (rescale(x, def_dbu, dbu), rescale(y, def_dbu, dbu));
    let die = match corners[..] {
        [a, b] => vec![scaled(a), scaled((b.0, a.1)), scaled(b), scaled((a.0, b.1))],
        _ => corners.iter().copied().map(scaled).collect(),
    };
    if request.grid_nm * dbu % 1000 != 0 {
        return Err(FillError::Layout(format!(
            "its database unit, 1/{dbu} um, does not divide the {} nm grid",
            request.grid_nm
        )));
    }
    let context = Context {
        design,
        placed: placements(design, library)?,
        polygons: layout.flatten()?,
        die,
        extent,
        dbu,
        def_dbu,
        lef_dbu: library.scale.dbu_per_micron(),
    };
    let (_, bounds) = outside(&context.die);
    if bounds.iter().any(|v| v.abs() > f64::from(i32::MAX)) {
        return Err(refuse("its DIEAREA is beyond GDSII's 32-bit coordinates"));
    }
    let mut elements = Vec::new();
    let mut layers = Vec::new();
    for layer in &request.layers {
        let chosen = context.layer(layer, request.grid_nm)?;
        for &at in &chosen.places {
            for part in &chosen.parts {
                boundary(&mut elements, part.shapes.fill, part.rect(at));
            }
        }
        layers.push(chosen.report(layer, (dbu as f64).powi(2)));
    }
    let gdsii_out = layout.with_elements(&elements);
    let report = Report {
        top: design.name.clone(),
        input_sha256: crate::check::sha256::hex(gdsii),
        output_sha256: crate::check::sha256::hex(&gdsii_out),
        extent_um: extent.map(|v| v / dbu as f64),
        layers,
    };
    Ok(Filled {
        gdsii: gdsii_out,
        report,
    })
}

/// One GDSII `BOUNDARY` of a rectangle on whole database units.
fn boundary(out: &mut Vec<u8>, (layer, datatype): Pair, rect: [f64; 4]) {
    use crate::gds::record;
    let [x0, y0, x1, y1] = rect.map(|v| v as i32);
    let corners = [x0, y0, x1, y0, x1, y1, x0, y1, x0, y0];
    record(out, 0x08, 0x00, &[]);
    record(out, 0x0D, 0x02, &layer.to_be_bytes());
    record(out, 0x0E, 0x02, &datatype.to_be_bytes());
    record(out, 0x10, 0x03, &corners.map(i32::to_be_bytes).concat());
    record(out, 0x11, 0x00, &[]);
}

/// The fill chosen for one layer.
struct Chosen<'a> {
    parts: Vec<Part<'a>>,
    places: Vec<(f64, f64)>,
    legal: usize,
    limit: Option<Limit>,
}

impl Part<'_> {
    fn rect(&self, (x, y): (f64, f64)) -> [f64; 4] {
        let (x, y) = (x + self.inset, y + self.inset);
        [x, y, x + self.size.0, y + self.size.1]
    }

    fn area(&self, added: usize) -> f64 {
        self.before + added as f64 * (self.size.0 * self.size.1)
    }

    /// The density with `added` rectangles, in percent. The fill is planned
    /// with the same number that is reported, so a limit met exactly is met.
    fn density(&self, added: usize) -> f64 {
        self.area(added) * 100.0 / self.extent
    }

    fn coverage(&self, added: usize, unit: f64) -> Coverage {
        Coverage {
            area_um2: self.area(added) / unit,
            density_pct: self.density(added),
        }
    }
}

/// The least count up to `most` that `below` is false for. It must be true
/// up to some count and false from there on.
fn first_not(most: usize, below: impl Fn(usize) -> bool) -> usize {
    let (mut low, mut high) = (0, most);
    while low < high {
        let middle = low + (high - low) / 2;
        if below(middle) {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    low
}

/// The rows from `low` to `high` that lie in one of `ranges`, both ends
/// included. Above `limit` rows, evenly spaced ones and every start remain.
fn rows_within(mut ranges: Vec<(i64, i64)>, low: i64, high: i64, limit: i64) -> Vec<i64> {
    ranges.sort_unstable();
    let mut merged: Vec<(i64, i64)> = Vec::new();
    for (from, to) in ranges {
        let (from, to) = (from.max(low), to.min(high));
        match merged.last_mut() {
            _ if from > to => {}
            Some(last) if from <= last.1 + 1 => last.1 = last.1.max(to),
            _ => merged.push((from, to)),
        }
    }
    let total: i64 = merged.iter().map(|(from, to)| to - from + 1).sum();
    let stride = (total - 1).max(0) / limit + 1;
    merged
        .into_iter()
        .flat_map(|(from, to)| (from..=to).step_by(stride as usize))
        .collect()
}

/// Keeps an even choice of `count` of the `places`. A count that is not
/// below their number keeps all.
fn spread<T>(places: &mut Vec<T>, count: usize) {
    let total = places.len();
    if count >= total {
        return;
    }
    // The running remainder of `index * count / total`. It stays below
    // `total`, so that no product can overflow.
    let mut remainder = 0;
    places.retain(|_| {
        let keep = remainder >= total - count;
        if keep {
            remainder -= total - count;
        } else {
            remainder += count;
        }
        keep
    });
}

impl Chosen<'_> {
    fn report(&self, layer: &LayerFill, unit: f64) -> LayerReport {
        let count = self.places.len();
        let measured = |part: &Part| (part.coverage(0, unit), part.coverage(count, unit));
        let (start, end) = measured(&self.parts[0]);
        let outcome = if end.density_pct < layer.target_pct {
            Outcome::Shortfall
        } else if count == 0 {
            Outcome::AlreadyMet
        } else {
            Outcome::Reached
        };
        LayerReport {
            layer: layer.shapes.layer.clone(),
            fill: layer.shapes.fill,
            target_pct: layer.target_pct,
            max_pct: layer.shapes.max_pct,
            before: start,
            after: end,
            rectangles: count,
            legal_rectangles: self.legal,
            outcome,
            limit: self.limit.filter(|_| outcome == Outcome::Shortfall),
            support: self.parts.get(1).map(|part| {
                let (before, after) = measured(part);
                SupportReport {
                    layer: part.shapes.layer.clone(),
                    fill: part.shapes.fill,
                    max_pct: part.shapes.max_pct,
                    before,
                    after,
                    rectangles: count,
                }
            }),
        }
    }
}

impl Context<'_> {
    /// A length in GDSII database units, which divide the request's grid.
    fn nm(&self, length: i64) -> f64 {
        (length * self.dbu / 1000) as f64
    }

    fn def_length(&self, length: i64) -> f64 {
        rescale(length, self.def_dbu, self.dbu)
    }

    fn trapezoids(&self, pairs: impl IntoIterator<Item = Pair>) -> Vec<Trapezoid> {
        let mut out = Vec::new();
        for polygon in pairs
            .into_iter()
            .filter_map(|p| self.polygons.get(&p))
            .flatten()
        {
            let points: Vec<_> = polygon.iter().map(|p| (p.0 as f64, p.1 as f64)).collect();
            decompose(&points, &mut out);
        }
        out
    }

    /// Everything fill on `shapes` keeps away from, with its spacing.
    fn blocking(&self, shapes: &Shapes) -> Vec<(Trapezoid, f64)> {
        let mut out = Vec::new();
        let mut add = |parts: Vec<Trapezoid>, spacing| {
            out.extend(parts.into_iter().map(|part| (part, spacing)));
        };
        add(
            self.trapezoids(shapes.drawn.iter().copied()),
            self.nm(shapes.circuit_spacing_nm),
        );
        add(self.trapezoids([shapes.fill]), self.nm(shapes.spacing_nm));
        for keepout in &shapes.keepouts {
            add(self.trapezoids([keepout.gds]), self.nm(keepout.spacing_nm));
        }
        add(outside(&self.die).0, self.nm(shapes.edge_spacing_nm));
        let spacing = self.nm(shapes.obstruction_spacing_nm);
        add(self.obstructions(&shapes.layer), spacing);
        for blockage in &self.design.blockages {
            let Blockage::Layer(blockage) = blockage else {
                continue;
            };
            if blockage.layer != shapes.layer || blockage.purpose == Some(BlockagePurpose::Slots) {
                continue;
            }
            let own = match blockage.rule {
                Some(PinRule::Spacing(own)) => self.def_length(own),
                _ => 0.0,
            };
            let mut parts = Vec::new();
            for shape in &blockage.shapes {
                let corners = match shape {
                    ViaGeometry::Rect([a, b]) => box_points(*a, *b).to_vec(),
                    ViaGeometry::Polygon(points) => points.clone(),
                };
                let points: Vec<_> = corners
                    .iter()
                    .map(|p| (self.def_length(p.0), self.def_length(p.1)))
                    .collect();
                decompose(&points, &mut parts);
            }
            add(parts, spacing.max(own));
        }
        out
    }

    /// The LEF `OBS` of `layer` in every component.
    fn obstructions(&self, layer: &str) -> Vec<Trapezoid> {
        let lef_dbu = self.lef_dbu;
        let scaled = |(x, y)| (rescale(x, lef_dbu, self.dbu), rescale(y, lef_dbu, self.dbu));
        let mut out = Vec::new();
        for &Placed {
            position,
            model,
            size,
        } in &self.placed
        {
            let geometry = model.obstructions.iter().filter(|g| g.layer == layer);
            for shape in geometry.flat_map(|g| &g.shapes) {
                let corners = match shape {
                    Shape::Rect(a, b) => box_points(*a, *b).to_vec(),
                    Shape::Polygon(points) => points.clone(),
                };
                let points: Vec<_> = corners
                    .iter()
                    .map(|p| {
                        let point = scaled((p.0 + model.origin.0, p.1 + model.origin.1));
                        let (x, y) = position.orientation.place(scaled(size), point);
                        (
                            x + self.def_length(position.location.0),
                            y + self.def_length(position.location.1),
                        )
                    })
                    .collect();
                decompose(&points, &mut out);
            }
        }
        out
    }

    /// Chooses the places of one layer.
    fn layer<'r>(&self, layer: &'r LayerFill, grid_nm: i64) -> Result<Chosen<'r>, FillError> {
        let grid = self.nm(grid_nm);
        let extent = self.extent;
        let mut parts = Vec::new();
        let insets = std::iter::once(0).chain(layer.support.iter().map(|s| s.inset_nm));
        for (shapes, inset) in layer.parts().zip(insets) {
            let size = (
                self.nm(layer.width_nm - 2 * inset),
                self.nm(layer.height_nm - 2 * inset),
            );
            let covered = shapes.drawn.iter().copied().chain([shapes.fill]);
            let before = union_area(&self.trapezoids(covered));
            parts.push(Part {
                shapes,
                inset: self.nm(inset),
                size,
                before,
                extent: (extent[2] - extent[0]) * (extent[3] - extent[1]),
            });
        }
        if parts[0].density(0) >= layer.target_pct {
            return Ok(Chosen {
                parts,
                places: Vec::new(),
                legal: 0,
                limit: None,
            });
        }

        // Only layers that need fill need a sweep. Heights count grid steps.
        let step = |v: f64| (v / grid).ceil() as i64;
        let mut heights = BTreeSet::new();
        let mut slopes = Vec::new();
        let mut obstacles = Vec::new();
        for part in &parts {
            let blocking = self.blocking(part.shapes);
            for (trapezoid, spacing) in &blocking {
                let end = step(trapezoid.y1 + spacing - part.inset);
                heights.insert(end);
                if trapezoid.narrows() {
                    slopes.push((step(trapezoid.y0 + spacing - part.inset), end));
                }
            }
            obstacles.push(Obstacles::new(blocking));
        }

        // The corners a rectangle may have inside the extent and the box of
        // the die.
        let (_, die) = outside(&self.die);
        let edge = |part: &Part| self.nm(part.shapes.edge_spacing_nm) - part.inset;
        let edge = parts.iter().map(edge).fold(0.0, f64::max);
        let (width, height) = parts[0].size;
        let low = (
            step((die[0] + edge).max(extent[0]) + self.nm(layer.offset_nm.0)),
            step((die[1] + edge).max(extent[1]) + self.nm(layer.offset_nm.1)),
        );
        let high = (
            (die[2] - edge).min(extent[2]) - width,
            (die[3] - edge).min(extent[3]) - height,
        );
        let advance = parts
            .iter()
            .map(|part| part.size.0 + self.nm(part.shapes.spacing_nm))
            .fold(0.0, f64::max);
        let rise = parts
            .iter()
            .map(|part| part.size.1 + self.nm(part.shapes.spacing_nm))
            .fold(0.0, f64::max);
        heights.insert(low.1);
        let last = (high.1 / grid).floor() as i64;
        heights.extend(rows_within(slopes, low.1, last, MAX_SLOPE_ROWS));
        let mut heights = heights.split_off(&low.1);
        let (mut places, mut blocked) = (Vec::new(), Vec::new());
        while let Some(row) = heights.pop_first() {
            let y = row as f64 * grid;
            if y > high.1 {
                break;
            }
            blocked.clear();
            for (part, sweep) in parts.iter().zip(&mut obstacles) {
                let from = blocked.len();
                let [_, y0, _, y1] = part.rect((0.0, y));
                sweep.blocked(y0, y1, part.size.0, &mut blocked);
                for interval in &mut blocked[from..] {
                    *interval = (interval.0 - part.inset, interval.1 - part.inset);
                }
            }
            blocked.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut x = low.0 as f64 * grid;
            let first = places.len();
            let ends = blocked.iter().copied().chain([(high.0, f64::INFINITY)]);
            for (from, to) in ends {
                while x <= from && x <= high.0 {
                    if places.len() == MAX_PLACES {
                        return Err(FillError::Request(format!(
                            "layer {} has over {MAX_PLACES} legal places in this layout",
                            layer.shapes.layer
                        )));
                    }
                    places.push((x, y));
                    x += advance;
                }
                x = x.max(step(to) as f64 * grid);
            }
            if places.len() > first {
                heights.insert(row + step(rise));
            }
            for &at in &places[first..] {
                for (part, sweep) in parts.iter().zip(&mut obstacles) {
                    let spacing = self.nm(part.shapes.spacing_nm);
                    sweep.add_fill(part.rect(at), spacing);
                }
            }
        }

        let legal = places.len();
        let needed = first_not(legal, |n| parts[0].density(n) < layer.target_pct);
        let (mut count, mut limit) = (needed, Limit::Space);
        for (part, reason) in parts
            .iter()
            .zip([Limit::MaxDensity, Limit::SupportMaxDensity])
        {
            let room = first_not(legal, |n| part.density(n + 1) <= part.shapes.max_pct);
            if room < count {
                (count, limit) = (room, reason);
            }
        }
        spread(&mut places, count);
        Ok(Chosen {
            parts,
            places,
            legal,
            limit: Some(limit),
        })
    }
}

fn box_points(a: (i64, i64), b: (i64, i64)) -> [(i64, i64); 4] {
    [a, (b.0, a.1), b, (a.0, b.1)]
}

#[cfg(test)]
mod tests {
    use super::{rows_within, spread};

    #[test]
    fn slopes_give_every_row_up_to_the_limit_and_even_ones_past_it() {
        let ranges = vec![(20, 24), (-5, 2), (1, 4), (5, 6), (30, 99), (50, 40)];
        let all: Vec<i64> = (0..=6).chain(20..=24).chain(30..=32).collect();
        assert_eq!(rows_within(ranges.clone(), 0, 32, 15), all);
        let half = [0, 2, 4, 6, 20, 22, 24, 30, 32];
        assert_eq!(rows_within(ranges.clone(), 0, 32, 14), half);
        assert_eq!(rows_within(ranges, 7, 19, 14), []);
        assert_eq!(rows_within(Vec::new(), 0, 9, 14), []);
    }

    #[test]
    fn an_even_choice_keeps_exactly_the_planned_count() {
        // 110,889 times 75,000 is above 32 bits.
        for (total, count) in [(110_889, 75_000), (36, 29), (9, 5), (7, 0), (7, 7), (0, 0)] {
            let mut kept: Vec<u64> = (1..=total).collect();
            spread(&mut kept, count as usize);
            let expected: Vec<u64> = (1..=total)
                .filter(|i| i * count / total > (i - 1) * count / total)
                .collect();
            assert_eq!(kept.len() as u64, count);
            assert_eq!(kept, expected);
        }
    }
}
