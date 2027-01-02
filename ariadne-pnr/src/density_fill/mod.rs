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
//! the top structure. A point under several shapes counts once. The target
//! is measured against the box of the extent and the die, and the upper
//! bound against the extent before fill, so that a die that the layout does
//! not reach across cannot make either wrong.
//!
//! # Legal places
//!
//! A rectangle lies inside the DEF `DIEAREA` on the manufacturing grid. It
//! keeps the requested spacing from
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
//! Rows rise from the bottom of the die. Each starts at the lowest height
//! where an obstacle or a placed rectangle stops blocking, and takes every
//! rectangle that fits from left to right. When more places are legal than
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

use crate::def::{Blockage, BlockagePurpose, Design, PinRule, ViaGeometry};
use crate::lef::{Shape, Technology};
use layout::Layout;
use region::{decompose, outside, union_area, Obstacles, Trapezoid};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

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
    /// corner its edge spacing allows.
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
    /// The request does not read.
    Request(String),
    /// The GDSII stream does not read, or has no exact area.
    Layout(String),
    /// The DEF design lacks or contradicts something the fill needs.
    Design(String),
}

impl fmt::Display for FillError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Request(message) => write!(f, "the request does not read: {message}"),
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
    obstacles: Obstacles,
    before: f64,
}

/// The layout and design every layer is filled against.
struct Context<'a> {
    design: &'a Design,
    library: &'a Technology,
    polygons: BTreeMap<Pair, Vec<Vec<(i64, i64)>>>,
    die: Vec<(f64, f64)>,
    /// GDSII database units per DEF database unit.
    def_scale: f64,
    /// GDSII database units per nanometre.
    per_nm: f64,
}

/// Adds the fill of `request` to `gdsii`, the full layout of `design`. See
/// the [module documentation](self).
pub fn fill(
    design: &Design,
    library: &Technology,
    gdsii: &[u8],
    request: &Request,
) -> Result<Filled, FillError> {
    let refuse = |message: &str| FillError::Design(message.to_owned());
    let mut wanted = BTreeSet::new();
    for shapes in request.layers.iter().flat_map(LayerFill::parts) {
        wanted.insert(shapes.fill);
        wanted.extend(&shapes.drawn);
        wanted.extend(shapes.keepouts.iter().map(|k| k.gds));
    }
    let layout = Layout::read(gdsii, &design.name, &wanted)?;
    layout.check(&wanted)?;
    let scale = design.scale.ok_or(refuse("it has no UNITS"))?;
    let corners = &design
        .die_area
        .as_ref()
        .ok_or(refuse("it has no DIEAREA"))?
        .points;
    let def_scale = layout.dbu_per_micron as f64 / scale.dbu_per_micron() as f64;
    let scaled = |(x, y): (i64, i64)| (x as f64 * def_scale, y as f64 * def_scale);
    let die = match corners[..] {
        [a, b] => vec![scaled(a), scaled((b.0, a.1)), scaled(b), scaled((a.0, b.1))],
        _ => corners.iter().copied().map(scaled).collect(),
    };
    if request.grid_nm * layout.dbu_per_micron % 1000 != 0 {
        return Err(FillError::Layout(format!(
            "its database unit, 1/{} um, does not divide the {} nm grid",
            layout.dbu_per_micron, request.grid_nm
        )));
    }
    let context = Context {
        design,
        library,
        polygons: layout.flatten()?,
        die,
        def_scale,
        per_nm: layout.dbu_per_micron as f64 / 1000.0,
    };
    let (_, bounds) = outside(&context.die);
    if bounds.iter().any(|v| v.abs() > f64::from(i32::MAX)) {
        return Err(refuse("its DIEAREA is beyond GDSII's 32-bit coordinates"));
    }
    let extent = layout.extent.map(|b| b.map(|v| v as f64));
    let widest = extent.map_or(bounds, |e| join(e, bounds));
    let extent = extent.unwrap_or(bounds);

    let (mut elements, mut final_extent) = (Vec::new(), extent);
    let mut results = Vec::new();
    let grid = request.grid_nm as f64 * context.per_nm;
    for layer in &request.layers {
        let result = context.layer(layer, grid, size(extent), size(widest))?;
        for &at in &result.places {
            for part in &result.parts {
                let rect = part.rect(at);
                boundary(&mut elements, part.shapes.fill, rect);
                final_extent = join(final_extent, rect);
            }
        }
        results.push(result);
    }
    let gdsii_out = layout.with_elements(&elements);
    let report = Report {
        top: design.name.clone(),
        input_sha256: crate::check::sha256::hex(gdsii),
        output_sha256: crate::check::sha256::hex(&gdsii_out),
        extent_before_um: extent.map(|v| v / layout.dbu_per_micron as f64),
        extent_after_um: final_extent.map(|v| v / layout.dbu_per_micron as f64),
        layers: results
            .iter()
            .zip(&request.layers)
            .map(|(result, layer)| {
                let unit = (layout.dbu_per_micron as f64).powi(2);
                result.report(layer, [size(extent), size(final_extent)], unit)
            })
            .collect(),
    };
    Ok(Filled {
        gdsii: gdsii_out,
        report,
    })
}

fn join(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[2].max(b[2]),
        a[3].max(b[3]),
    ]
}

fn size(b: [f64; 4]) -> f64 {
    (b[2] - b[0]) * (b[3] - b[1])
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

    fn area(&self) -> f64 {
        self.size.0 * self.size.1
    }

    fn coverage(&self, added: usize, extent: f64, unit: f64) -> Coverage {
        let area = self.before + added as f64 * self.area();
        Coverage {
            area_um2: area / unit,
            density_pct: area * 100.0 / extent,
        }
    }
}

impl Chosen<'_> {
    fn report(&self, layer: &LayerFill, [before, after]: [f64; 2], unit: f64) -> LayerReport {
        let count = self.places.len();
        let measured = |part: &Part| {
            (
                part.coverage(0, before, unit),
                part.coverage(count, after, unit),
            )
        };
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
    fn nm(&self, length: i64) -> f64 {
        length as f64 * self.per_nm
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
    fn blocking(&self, shapes: &Shapes) -> Result<Vec<(Trapezoid, f64)>, FillError> {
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
        add(self.obstructions(&shapes.layer)?, spacing);
        for blockage in &self.design.blockages {
            let Blockage::Layer(blockage) = blockage else {
                continue;
            };
            if blockage.layer != shapes.layer || blockage.purpose == Some(BlockagePurpose::Slots) {
                continue;
            }
            let own = match blockage.rule {
                Some(PinRule::Spacing(own)) => own as f64 * self.def_scale,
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
                    .map(|p| (p.0 as f64 * self.def_scale, p.1 as f64 * self.def_scale))
                    .collect();
                decompose(&points, &mut parts);
            }
            add(parts, spacing.max(own));
        }
        Ok(out)
    }

    /// The LEF `OBS` of `layer` in every component.
    fn obstructions(&self, layer: &str) -> Result<Vec<Trapezoid>, FillError> {
        let refuse =
            |name: &str, what: &str| Err(FillError::Design(format!("component {name} {what}")));
        let macros = self.library.macro_index();
        let scale = self.per_nm * 1000.0 / self.library.scale.dbu_per_micron() as f64;
        let scaled = |(x, y): (i64, i64)| (x as f64 * scale, y as f64 * scale);
        let mut out = Vec::new();
        for component in &self.design.components {
            let Some(position) = component.placement.position() else {
                return refuse(&component.name, "is not placed");
            };
            let Some(Some(model)) = macros.get(component.model.as_str()) else {
                return refuse(&component.name, "has no unique LEF macro");
            };
            let Some(size) = model.size else {
                return refuse(&component.name, "has a macro without SIZE");
            };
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
                            x + position.location.0 as f64 * self.def_scale,
                            y + position.location.1 as f64 * self.def_scale,
                        )
                    })
                    .collect();
                decompose(&points, &mut out);
            }
        }
        Ok(out)
    }

    /// Chooses the places of one layer. `least` and `most` are the areas the
    /// upper bound and the target are measured against.
    fn layer<'r>(
        &self,
        layer: &'r LayerFill,
        grid: f64,
        least: f64,
        most: f64,
    ) -> Result<Chosen<'r>, FillError> {
        let mut parts = Vec::new();
        let mut heights = BTreeSet::new();
        let insets = std::iter::once(0).chain(layer.support.iter().map(|s| s.inset_nm));
        // Rows of grid steps, so that heights order as integers.
        let step = |v: f64| (v / grid).ceil() as i64;
        for (shapes, inset) in layer.parts().zip(insets) {
            let size = (
                self.nm(layer.width_nm - 2 * inset),
                self.nm(layer.height_nm - 2 * inset),
            );
            let inset = self.nm(inset);
            let blocking = self.blocking(shapes)?;
            let reach = blocking.iter().fold(0.0, |most: f64, b| most.max(b.1));
            let mut obstacles = Obstacles::new(size.1 + 2.0 * reach + grid);
            for (trapezoid, spacing) in blocking {
                heights.insert(step(trapezoid.y1 + spacing - inset));
                obstacles.add(trapezoid, spacing);
            }
            let covered = shapes.drawn.iter().copied().chain([shapes.fill]);
            let before = union_area(&self.trapezoids(covered));
            parts.push(Part {
                shapes,
                inset,
                size,
                obstacles,
                before,
            });
        }
        let needed = (layer.target_pct / 100.0 * most - parts[0].before) / parts[0].area();
        let needed = if needed > 0.0 {
            needed.ceil() as usize
        } else {
            0
        };
        if needed == 0 {
            return Ok(Chosen {
                parts,
                places: Vec::new(),
                legal: 0,
                limit: None,
            });
        }

        // The corners a rectangle may have inside the box of the die.
        let (_, die) = outside(&self.die);
        let edge = |part: &Part| self.nm(part.shapes.edge_spacing_nm) - part.inset;
        let edge = parts.iter().map(edge).fold(0.0, f64::max);
        let (width, height) = parts[0].size;
        let low = (
            step(die[0] + edge + self.nm(layer.offset_nm.0)),
            step(die[1] + edge + self.nm(layer.offset_nm.1)),
        );
        let high = (die[2] - edge - width, die[3] - edge - height);
        let advance = parts
            .iter()
            .map(|part| part.size.0 + self.nm(part.shapes.spacing_nm))
            .fold(0.0, f64::max);
        let rise = parts
            .iter()
            .map(|part| part.size.1 + self.nm(part.shapes.spacing_nm))
            .fold(0.0, f64::max);
        heights.insert(low.1);
        let mut heights = heights.split_off(&low.1);
        let (mut places, mut blocked) = (Vec::new(), Vec::new());
        while let Some(row) = heights.pop_first() {
            let y = row as f64 * grid;
            if y > high.1 {
                break;
            }
            blocked.clear();
            for part in &parts {
                let from = blocked.len();
                let [_, y0, _, y1] = part.rect((0.0, y));
                part.obstacles.blocked(y0, y1, part.size.0, &mut blocked);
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
                    places.push((x, y));
                    x += advance;
                }
                x = x.max(step(to) as f64 * grid);
            }
            if places.len() > first {
                heights.insert(row + step(rise));
            }
            for &at in &places[first..] {
                for part in &mut parts {
                    let spacing = self.nm(part.shapes.spacing_nm);
                    part.obstacles.add(Trapezoid::rect(part.rect(at)), spacing);
                }
            }
        }

        let room = |part: &Part| {
            let room = (part.shapes.max_pct / 100.0 * least - part.before) / part.area();
            room.max(0.0).floor() as usize
        };
        let legal = places.len();
        let (mut count, mut limit) = (needed.min(legal), Limit::Space);
        for (part, reason) in parts
            .iter()
            .zip([Limit::MaxDensity, Limit::SupportMaxDensity])
        {
            if room(part) < count {
                (count, limit) = (room(part), reason);
            }
        }
        // An even choice of `count` of the legal places.
        let mut index = 0;
        places.retain(|_| {
            index += 1;
            index * count / legal > (index - 1) * count / legal
        });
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
