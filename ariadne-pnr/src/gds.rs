//! A GDSII stream of a DEF design's route geometry, for a layout DRC of
//! routed wiring.
//!
//! [`route_geometry`] reads the `+ ROUTED`, `+ FIXED` and `+ COVER` wiring
//! of every regular and special net and draws it as closed rectangles, each
//! on the GDSII layer and datatype a [`LayerMap`] gives its LEF layer. It
//! reads no router state: a wrong coordinate in the DEF reaches the stream,
//! which is what lets an external deck judge the writer and the router
//! together. Pins, cell abstracts and blockages are not drawn: they are not
//! route geometry, and a library's pins are its own to check.
//!
//! # Geometry
//!
//! The drawing follows DEF 5.8 “Nets” and “Special Nets” as
//! [`crate::check::wiring`] does, in integers of half a database unit. A
//! regular wire takes its layer's `WIDTH` and reaches past each end by the
//! extension the point states, else half its width; a special wire takes the
//! width it states and ends at its points unless it states an extension. A
//! special wire that turns at a point without an extension also covers the
//! join with a square of its width, and one that reverses there reaches half
//! its width past it; a turn with an arm shorter than half the width is
//! refused. Coincident points draw a width square when both extensions equal
//! half the width. Two zero extensions add no metal. Other extensions at
//! coincident points give no unique rectangle and are refused. A `RECT`
//! patch uses the layer in effect after its point's vias. A via is drawn with the rectangles of its DEF
//! or LEF definition, turned by its orientation, and the wire goes on from
//! the via's other conductor. An implicit continuation starts with the new
//! layer's default extension. A `NEW` path may state its own extension.
//! A `TAPERRULE`, a nondefault rule, a polygon, a
//! via `PATTERN`, a generated cut with a nonpositive dimension, a cut array
//! beyond 4 096 cuts, a diagonal wire and an edge on half a database unit are
//! refused as [`StreamError::Unsupported`] or [`StreamError::Inexact`]:
//! nothing is approximated.
//!
//! # Stream
//!
//! [`Stream::gdsii`] writes GDSII records as the stream format defines them:
//! a `HEADER`, `BGNLIB`, `LIBNAME`, `UNITS`, one structure per stream and a
//! `BOUNDARY` with `LAYER`, `DATATYPE`, `XY` and `ENDEL` per rectangle. The
//! database unit is the DEF's, the user unit a micron, and the timestamps
//! are zero, so the same shapes give the same bytes. Coordinates are the
//! DEF's database units as GDSII integers.
//!
//! # Report
//!
//! [`Report`] describes a written stream as the `ariadne-pnr/gds/1` JSON
//! document of `ariadne-gds`.
//!
//! # Determinism
//!
//! Shapes follow the DEF's record order and the stream's layers follow the
//! layer map, so the same design, library and map give the same bytes.

use crate::def::{Design, Net, RoutePoint, RouteSegment, Taper, ViaDefinition, ViaGeometry};
use crate::geometry::DbuScale;
use crate::lef::{LayerKind, Technology, ViaShape};
use crate::metrics::json::Writer;
use std::collections::BTreeMap;
use std::fmt;

/// The most cuts one generated via is drawn with.
const MAX_CUTS: i64 = 4096;

/// Which GDSII layer and datatype draws each LEF layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayerMap {
    entries: Vec<(String, i16, i16)>,
}

impl LayerMap {
    /// A map from `(LEF layer, GDSII layer, datatype)` entries, in order.
    /// A layer number is from 0 to 1022, a datatype from 0 to 255, and a LEF
    /// layer is named once.
    pub fn new(entries: Vec<(String, i16, i16)>) -> Result<Self, StreamError> {
        for (name, layer, datatype) in &entries {
            if !(0..=1022).contains(layer) {
                return Err(StreamError::BadLayer(name.clone(), Some(*layer)));
            }
            if !(0..=255).contains(datatype) {
                return Err(StreamError::BadLayer(name.clone(), Some(*datatype)));
            }
        }
        for (index, (name, ..)) in entries.iter().enumerate() {
            if entries[..index].iter().any(|(seen, ..)| seen == name) {
                return Err(StreamError::DuplicateLayer(name.clone()));
            }
        }
        Ok(Self { entries })
    }

    /// [`Self::new`] from an `ariadne-pnr/layer-map/1` document, a JSON
    /// object whose keys are LEF layers and whose values are
    /// `[layer, datatype]` pairs.
    pub fn parse_json(text: &str) -> Result<Self, StreamError> {
        let value = crate::check::json::parse(text).map_err(StreamError::Map)?;
        let members = value
            .as_object()
            .ok_or(StreamError::Map("not an object".to_owned()))?;
        let mut entries = Vec::new();
        for (name, value) in members {
            let pair = value
                .as_array()
                .filter(|pair| pair.len() == 2)
                .ok_or_else(|| {
                    StreamError::Map(format!("{name} is not a [layer, datatype] pair"))
                })?;
            let number = |value: &crate::check::json::Value| {
                value
                    .as_int()
                    .and_then(|n| i16::try_from(n).ok())
                    .ok_or_else(|| StreamError::Map(format!("{name} is not two small integers")))
            };
            entries.push((name.clone(), number(&pair[0])?, number(&pair[1])?));
        }
        Self::new(entries)
    }

    /// The entries, in the order given.
    pub fn entries(&self) -> &[(String, i16, i16)] {
        &self.entries
    }

    fn of(&self, lef: &str) -> Result<(i16, i16), StreamError> {
        self.entries
            .iter()
            .find(|(name, ..)| name == lef)
            .map(|(_, layer, datatype)| (*layer, *datatype))
            .ok_or_else(|| StreamError::UnmappedLayer(lef.to_owned()))
    }
}

/// Why a design yields no stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamError {
    /// The layer map does not read, or names a layer twice or out of range.
    Map(String),
    /// A LEF layer is named twice in the map.
    DuplicateLayer(String),
    /// A GDSII layer or datatype is out of range.
    BadLayer(String, Option<i16>),
    /// No map entry draws a layer the wiring uses.
    UnmappedLayer(String),
    /// A construct the stream does not draw, and what it names.
    Unsupported(&'static str, String),
    /// A shape has an edge on half a database unit, a coordinate beyond
    /// GDSII's 32 bits, or a LEF value with no exact DEF value: what it is,
    /// and the net, layer or via it comes from.
    Inexact(&'static str, String),
    /// The design states no database units.
    Units,
}

impl fmt::Display for StreamError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Map(message) => write!(f, "the layer map does not read: {message}"),
            Self::DuplicateLayer(layer) => write!(f, "the layer map names {layer} twice"),
            Self::BadLayer(layer, value) => write!(
                f,
                "the layer map gives {} {value:?}, which GDSII cannot hold",
                layer
            ),
            Self::UnmappedLayer(layer) => write!(f, "the layer map does not draw {layer}"),
            Self::Unsupported(what, subject) => {
                write!(f, "{subject}: {what} is not drawn")
            }
            Self::Inexact(what, subject) => {
                write!(f, "{subject}: {what} has no exact database unit here")
            }
            Self::Units => write!(f, "the design states no database units"),
        }
    }
}

impl std::error::Error for StreamError {}

/// One drawn rectangle: its GDSII layer and datatype, its closed box in the
/// DEF's database units, and the net whose wiring drew it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shape {
    /// The GDSII layer.
    pub layer: i16,
    /// The GDSII datatype.
    pub datatype: i16,
    /// `[x0, y0, x1, y1]`, in database units.
    pub rect: [i64; 4],
    /// The DEF net the rectangle came from.
    pub net: String,
}

/// The route geometry of a design, ready to stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stream {
    /// The design, the name of the stream's one structure.
    pub top: String,
    /// Database units per micron of the DEF, the stream's database unit.
    pub dbu_per_micron: i64,
    /// The rectangles in the order the design declares their nets.
    pub shapes: Vec<Shape>,
}

impl Stream {
    /// The GDSII layer and datatype pairs with shapes, ascending, each with
    /// its number of shapes.
    pub fn layers(&self) -> Vec<((i16, i16), usize)> {
        let mut counts: BTreeMap<(i16, i16), usize> = BTreeMap::new();
        for Shape {
            layer, datatype, ..
        } in &self.shapes
        {
            *counts.entry((*layer, *datatype)).or_default() += 1;
        }
        counts.into_iter().collect()
    }

    /// The rectangles of net `net`, in stream order.
    pub fn of_net<'a>(&'a self, net: &'a str) -> impl Iterator<Item = &'a Shape> + 'a {
        self.shapes.iter().filter(move |shape| shape.net == net)
    }

    /// The stream as GDSII bytes, one structure named [`Stream::top`].
    pub fn gdsii(&self) -> Result<Vec<u8>, StreamError> {
        let microns = 1.0 / self.dbu_per_micron as f64;
        let mut out = Vec::new();
        record(&mut out, 0x00, 0x02, &600i16.to_be_bytes());
        record(&mut out, 0x01, 0x02, &[0u8; 24]);
        name(&mut out, 0x02, &self.top)?;
        let units = [real(microns), real(microns * 1e-6)];
        record(&mut out, 0x03, 0x05, &units.concat());
        record(&mut out, 0x05, 0x02, &[0u8; 24]);
        name(&mut out, 0x06, &self.top)?;
        for Shape {
            layer,
            datatype,
            rect: [x0, y0, x1, y1],
            net,
        } in &self.shapes
        {
            let inexact = |_| StreamError::Inexact("a coordinate", format!("net {net}"));
            let points = [(*x0, *y0), (*x1, *y0), (*x1, *y1), (*x0, *y1), (*x0, *y0)];
            let mut xy = Vec::with_capacity(5 * 8);
            for (x, y) in points {
                let x = i32::try_from(x).map_err(inexact)?;
                let y = i32::try_from(y).map_err(inexact)?;
                xy.extend_from_slice(&x.to_be_bytes());
                xy.extend_from_slice(&y.to_be_bytes());
            }
            record(&mut out, 0x08, 0x00, &[]);
            record(&mut out, 0x0D, 0x02, &layer.to_be_bytes());
            record(&mut out, 0x0E, 0x02, &datatype.to_be_bytes());
            record(&mut out, 0x10, 0x03, &xy);
            record(&mut out, 0x11, 0x00, &[]);
        }
        record(&mut out, 0x07, 0x00, &[]);
        record(&mut out, 0x04, 0x00, &[]);
        Ok(out)
    }
}

/// The schema of [`Report`].
pub const REPORT_SCHEMA: &str = "ariadne-pnr/gds/1";

/// The most layer and datatype rows a [`Report`] lists.
pub const REPORT_LAYER_LIMIT: usize = 256;

/// What one written GDSII stream holds, the `ariadne-pnr/gds/1` report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    /// The length of the GDSII bytes.
    pub bytes: usize,
    /// The lowercase hexadecimal SHA-256 of the GDSII bytes.
    pub sha256: String,
    /// The rectangles of the whole stream.
    pub rectangles: usize,
    /// The via placements on the route points of regular and special nets,
    /// each counted once however many rectangles draw it.
    pub vias: usize,
    /// The first [`REPORT_LAYER_LIMIT`] rows of [`Stream::layers`].
    pub layers: Vec<((i16, i16), usize)>,
    /// Whether [`Stream::layers`] has more rows than [`Self::layers`].
    pub layers_truncated: bool,
}

impl Report {
    /// The report of `gdsii`, the bytes of `stream`, which was drawn from
    /// `design`.
    pub fn new(design: &Design, stream: &Stream, gdsii: &[u8]) -> Self {
        let vias = design
            .nets
            .iter()
            .chain(&design.special_nets)
            .flat_map(|net| &net.routes)
            .flat_map(|route| &route.segments)
            .flat_map(|segment| &segment.points)
            .map(|point| point.vias.len())
            .sum();
        let mut layers = stream.layers();
        let layers_truncated = layers.len() > REPORT_LAYER_LIMIT;
        layers.truncate(REPORT_LAYER_LIMIT);
        Self {
            bytes: gdsii.len(),
            sha256: crate::check::sha256::hex(gdsii),
            rectangles: stream.shapes.len(),
            vias,
            layers,
            layers_truncated,
        }
    }

    /// The report as one line of JSON.
    pub fn to_json(&self) -> String {
        let mut out = String::new();
        let mut w = Writer::new(&mut out);
        w.begin_object();
        w.key("schema");
        w.string(REPORT_SCHEMA);
        w.key("gdsii_bytes");
        w.usize(self.bytes);
        w.key("gdsii_sha256");
        w.string(&self.sha256);
        w.key("rectangles");
        w.usize(self.rectangles);
        w.key("vias");
        w.usize(self.vias);
        w.key("layer_limit");
        w.usize(REPORT_LAYER_LIMIT);
        w.key("layers_truncated");
        w.boolean(self.layers_truncated);
        w.key("layers");
        w.begin_array();
        for &((layer, datatype), rectangles) in &self.layers {
            w.begin_object();
            w.key("layer");
            w.usize(layer.unsigned_abs().into());
            w.key("datatype");
            w.usize(datatype.unsigned_abs().into());
            w.key("rectangles");
            w.usize(rectangles);
            w.end_object();
        }
        w.end_array();
        w.end_object();
        out
    }
}

/// `[x0, y0, x1, y1]` in twice the DEF database units, edges included.
type Rect = [i128; 4];

/// The route geometry of `design` under `technology`, on the layers `map`
/// names. See the [module documentation](self).
pub fn route_geometry(
    design: &Design,
    technology: &Technology,
    map: &LayerMap,
) -> Result<Stream, StreamError> {
    let scale = design.scale.ok_or(StreamError::Units)?;
    let layers: BTreeMap<&str, usize> = technology
        .layers
        .iter()
        .enumerate()
        .map(|(at, layer)| (layer.name.as_str(), at))
        .collect();
    let layer_of = |name: &str| {
        layers
            .get(name)
            .copied()
            .ok_or_else(|| StreamError::Unsupported("a wire, via or patch layer", name.to_owned()))
    };
    let mut stream = Stream {
        top: design.name.clone(),
        dbu_per_micron: scale.dbu_per_micron(),
        shapes: Vec::new(),
    };
    let records = design
        .nets
        .iter()
        .map(|net| (net, false))
        .chain(design.special_nets.iter().map(|net| (net, true)));
    for (record, special) in records {
        for segment in record.routes.iter().flat_map(|route| &route.segments) {
            let mut layer = layer_of(&segment.layer)?;
            let mut previous: Option<&RoutePoint> = None;
            // The direction of the preceding stroke in the same run.
            let mut incoming = None;
            for point in &segment.points {
                let here = (
                    2 * i128::from(point.location.0),
                    2 * i128::from(point.location.1),
                );
                if let Some(from) = previous {
                    let width = wire_width(record, segment, special, technology, scale, layer)?;
                    for rect in
                        wire_rectangles(&record.name, [from, point], width, special, &mut incoming)?
                            .into_iter()
                            .flatten()
                    {
                        draw(
                            &mut stream,
                            map,
                            &technology.layers,
                            (&record.name, None),
                            layer,
                            rect,
                        )?;
                    }
                }
                for via in &point.vias {
                    let (shapes, next) =
                        via_shapes(design, technology, &layer_of, via.name.as_str(), layer)?;
                    let turn = |x: i128, y: i128| {
                        let (x, y) = via
                            .orientation
                            .map_or((x, y), |orientation| orientation.rotate(x, y));
                        (x + here.0, y + here.1)
                    };
                    for (at, [x0, y0, x1, y1]) in shapes {
                        let placed = [
                            turn(x0, y0).0.min(turn(x1, y1).0),
                            turn(x0, y0).1.min(turn(x1, y1).1),
                            turn(x0, y0).0.max(turn(x1, y1).0),
                            turn(x0, y0).1.max(turn(x1, y1).1),
                        ];
                        draw(
                            &mut stream,
                            map,
                            &technology.layers,
                            (&record.name, Some(&via.name)),
                            at,
                            placed,
                        )?;
                    }
                    incoming = None;
                    layer = next;
                }
                for [dx1, dy1, dx2, dy2] in &point.patches {
                    // DEF allows the two corners in either order.
                    let patch = [
                        here.0 + 2 * i128::from(*dx1.min(dx2)),
                        here.1 + 2 * i128::from(*dy1.min(dy2)),
                        here.0 + 2 * i128::from(*dx1.max(dx2)),
                        here.1 + 2 * i128::from(*dy1.max(dy2)),
                    ];
                    draw(
                        &mut stream,
                        map,
                        &technology.layers,
                        (&record.name, None),
                        layer,
                        patch,
                    )?;
                }
                previous = Some(point);
            }
        }
    }
    Ok(stream)
}

/// The join and body of one DEF stroke, in doubled database units. A pair
/// of coincident points on a run has no axis and preserves its direction.
fn wire_rectangles(
    net: &str,
    [from, to]: [&RoutePoint; 2],
    width: i64,
    special: bool,
    incoming: &mut Option<(i128, i128)>,
) -> Result<[Option<Rect>; 2], StreamError> {
    let doubled = |(x, y)| (2 * i128::from(x), 2 * i128::from(y));
    let (x0, y0) = doubled(from.location);
    let (x1, y1) = doubled(to.location);
    let delta = (x1 - x0, y1 - y0);
    let half = i128::from(width);
    let reach = |extension| match extension {
        Some(extension) => 2 * i128::from(extension),
        None if special => 0,
        None => half,
    };
    let (mut before, after) = (reach(from.outgoing_extension()), reach(to.extension));
    let square = [x0 - half, y0 - half, x0 + half, y0 + half];
    let unsupported = |reason| StreamError::Unsupported(reason, format!("net {net}"));
    if delta == (0, 0) {
        return if before == 0 && after == 0 {
            Ok([None, None])
        } else if before == half && after == half {
            Ok([None, Some(square)])
        } else {
            Err(unsupported("a coincident wire with directional extensions"))
        };
    }
    if delta.0 != 0 && delta.1 != 0 {
        return Err(unsupported("a wire that is not horizontal or vertical"));
    }
    let mut join = None;
    if let Some(last) = incoming.filter(|_| special && from.extension.is_none()) {
        if (last.0 == 0) != (delta.0 == 0) {
            let length = |(x, y): (i128, i128)| x.abs() + y.abs();
            if length(last) < half || length(delta) < half {
                return Err(unsupported(
                    "a bend with an arm shorter than half the width",
                ));
            }
            join = Some(square);
        } else if last.0.signum() != delta.0.signum() || last.1.signum() != delta.1.signum() {
            before = half;
        }
    }
    *incoming = Some(delta);
    let extent = |start: i128, end: i128| {
        if start < end {
            (start - before, end + after)
        } else {
            (end - after, start + before)
        }
    };
    let wire = if y0 == y1 {
        let (low, high) = extent(x0, x1);
        [low, y0 - half, high, y0 + half]
    } else {
        let (low, high) = extent(y0, y1);
        [x0 - half, low, x0 + half, high]
    };
    Ok([join, Some(wire)])
}

/// The positive width in DEF database units of a wire of `segment` on `layer`.
fn wire_width(
    record: &Net,
    segment: &RouteSegment,
    special: bool,
    technology: &Technology,
    scale: DbuScale,
    layer: usize,
) -> Result<i64, StreamError> {
    let layer = &technology.layers[layer];
    let subject = || format!("net {}, layer {}", record.name, layer.name);
    let width = if special {
        segment
            .width
            .ok_or_else(|| StreamError::Unsupported("a special wire without width", subject()))?
    } else {
        if !matches!(
            (&segment.taper, &record.non_default_rule),
            (None | Some(Taper::Default), None)
        ) {
            return Err(StreamError::Unsupported(
                "a wire under a nondefault rule",
                subject(),
            ));
        }
        let LayerKind::Routing(routing) = &layer.kind else {
            return Err(StreamError::Unsupported(
                "a wire on a layer that is not routing",
                subject(),
            ));
        };
        technology
            .scale
            .convert_to(scale, i128::from(routing.width))
            .and_then(|width| i64::try_from(width).ok())
            .ok_or_else(|| StreamError::Inexact("the wire width", subject()))?
    };
    if width <= 0 {
        return Err(StreamError::Unsupported(
            "a wire with nonpositive width",
            format!("{}, width {width}", subject()),
        ));
    }
    Ok(width)
}

/// The rectangles of via `name` about its origin, by LEF layer index, and
/// the conductor a wire goes on from when it arrives on `layer`.
fn via_shapes<H>(
    design: &Design,
    technology: &Technology,
    layer_of: &H,
    name: &str,
    layer: usize,
) -> Result<(Vec<(usize, Rect)>, usize), StreamError>
where
    H: Fn(&str) -> Result<usize, StreamError>,
{
    let mut shapes: Vec<(usize, Rect)> = Vec::new();
    let scale = design.scale.ok_or(StreamError::Units)?;
    if let Some(via) = design.vias.iter().find(|via| via.name == name) {
        match &via.definition {
            ViaDefinition::Fixed(list) => {
                for shape in list {
                    let at = layer_of(&shape.layer)?;
                    match &shape.geometry {
                        ViaGeometry::Rect([a, b]) => {
                            shapes.push((at, rect((a.0, a.1), (b.0, b.1))));
                        }
                        ViaGeometry::Polygon(_) => {
                            return Err(StreamError::Unsupported(
                                "a polygon of a via",
                                format!("via {name}"),
                            ));
                        }
                    }
                }
            }
            ViaDefinition::Generated(rule) => {
                let (cut_x, cut_y) = rule.cut_size;
                if cut_x <= 0 || cut_y <= 0 {
                    return Err(StreamError::Unsupported(
                        "a generated cut with nonpositive dimensions",
                        format!("via {name} (CUTSIZE {cut_x} {cut_y})"),
                    ));
                }
                let (rows, columns) = rule.row_col.unwrap_or((1, 1));
                if rule.pattern.is_some()
                    || rows < 1
                    || columns < 1
                    || rows.saturating_mul(columns) > MAX_CUTS
                {
                    return Err(StreamError::Unsupported(
                        "a via with a PATTERN or a cut array beyond 4096 cuts",
                        format!("via {name}"),
                    ));
                }
                let [bottom, cut, top] = &rule.layers;
                // Every dimension of the rule in doubled units.
                let doubled = |(x, y): (i64, i64)| (2 * i128::from(x), 2 * i128::from(y));
                let (cx, cy) = doubled((cut_x, cut_y));
                let (sx, sy) = doubled(rule.cut_spacing);
                let (ox, oy) = doubled(rule.origin.unwrap_or((0, 0)));
                let offset = rule.offset.unwrap_or([(0, 0); 2]);
                let width = i128::from(columns) * cx + i128::from(columns - 1) * sx;
                let height = i128::from(rows) * cy + i128::from(rows - 1) * sy;
                // `cx` and `sx` are even, so half the array is exact.
                let (left, low) = (ox - width / 2, oy - height / 2);
                let cut = layer_of(cut)?;
                for row in 0..i128::from(rows) {
                    for column in 0..i128::from(columns) {
                        let (x, y) = (left + column * (cx + sx), low + row * (cy + sy));
                        shapes.push((cut, [x, y, x + cx, y + cy]));
                    }
                }
                for (side, layer) in [bottom, top].into_iter().enumerate() {
                    let (ex, ey) = doubled(rule.enclosure[side]);
                    let (dx, dy) = doubled(offset[side]);
                    shapes.push((
                        layer_of(layer)?,
                        [
                            left - ex + dx,
                            low - ey + dy,
                            left + width + ex + dx,
                            low + height + ey + dy,
                        ],
                    ));
                }
            }
        }
    } else if let Some(via) = technology.vias.iter().find(|via| via.name == name) {
        let to_def = |value: i64| -> Result<i128, StreamError> {
            technology
                .scale
                .convert_to(scale, i128::from(value))
                .ok_or_else(|| StreamError::Inexact("a LEF via coordinate", format!("via {name}")))
        };
        for entry in &via.layers {
            let at = layer_of(&entry.name)?;
            for shape in &entry.shapes {
                match shape {
                    ViaShape::Rect { corners, .. } => {
                        let corner = |(x, y)| -> Result<(i128, i128), StreamError> {
                            Ok((to_def(x)?, to_def(y)?))
                        };
                        let (a, b) = (corner(corners[0])?, corner(corners[1])?);
                        shapes.push((
                            at,
                            [
                                2 * a.0.min(b.0),
                                2 * a.1.min(b.1),
                                2 * a.0.max(b.0),
                                2 * a.1.max(b.1),
                            ],
                        ));
                    }
                    ViaShape::Polygon { .. } => {
                        return Err(StreamError::Unsupported(
                            "a polygon of a via",
                            format!("via {name}"),
                        ));
                    }
                }
            }
        }
    } else {
        return Err(StreamError::Unsupported(
            "an unknown via",
            format!("via {name}"),
        ));
    }
    let conductors: Vec<usize> = shapes
        .iter()
        .map(|(at, _)| *at)
        .filter(|at| !matches!(technology.layers[*at].kind, LayerKind::Cut(_)))
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    let other = conductors
        .iter()
        .find(|conductor| **conductor != layer && conductors.contains(&layer));
    let next = match (conductors.len(), conductors.contains(&layer), other) {
        (2, true, Some(next)) => *next,
        _ => {
            return Err(StreamError::Unsupported(
                "a via that does not lead on from its wire's layer",
                format!("via {name}"),
            ));
        }
    };
    Ok((shapes, next))
}

fn rect(a: (i64, i64), b: (i64, i64)) -> Rect {
    [
        2 * i128::from(a.0.min(b.0)),
        2 * i128::from(a.1.min(b.1)),
        2 * i128::from(a.0.max(b.0)),
        2 * i128::from(a.1.max(b.1)),
    ]
}

/// Puts a doubled rectangle on the stream, in database units. `from` is the
/// net that draws it and, for a via's rectangle, the via.
fn draw(
    stream: &mut Stream,
    map: &LayerMap,
    layers: &[crate::lef::Layer],
    (net, via): (&str, Option<&str>),
    layer: usize,
    rect: Rect,
) -> Result<(), StreamError> {
    if rect[0] >= rect[2] || rect[1] >= rect[3] {
        return Ok(());
    }
    let name = &layers[layer].name;
    let (gds_layer, datatype) = map.of(name)?;
    let inexact = |what| {
        let via = via.map_or_else(String::new, |via| format!(", via {via}"));
        StreamError::Inexact(what, format!("net {net}{via}, layer {name}"))
    };
    let mut corners = [0i64; 4];
    for (corner, edge) in corners.iter_mut().zip(rect) {
        if edge % 2 != 0 {
            return Err(inexact("a rectangle edge"));
        }
        *corner = i64::try_from(edge / 2).map_err(|_| inexact("a coordinate"))?;
    }
    stream.shapes.push(Shape {
        layer: gds_layer,
        datatype,
        rect: corners,
        net: net.to_owned(),
    });
    Ok(())
}

/// One GDSII record: its length, type, data type and body.
fn record(out: &mut Vec<u8>, kind: u8, data_type: u8, body: &[u8]) {
    let length = body.len() + 4;
    out.extend_from_slice(&(length as u16).to_be_bytes());
    out.push(kind);
    out.push(data_type);
    out.extend_from_slice(body);
}

/// A name record: ASCII bytes, padded to an even length.
fn name(out: &mut Vec<u8>, kind: u8, text: &str) -> Result<(), StreamError> {
    let bytes = text.as_bytes();
    if bytes.is_empty() || bytes.iter().any(|&byte| byte > 0x7E) {
        return Err(StreamError::Unsupported(
            "a name that is not printable ASCII",
            text.to_owned(),
        ));
    }
    let mut body = bytes.to_vec();
    if body.len() % 2 == 1 {
        body.push(0);
    }
    record(out, kind, 0x06, &body);
    Ok(())
}

/// A GDSII eight-byte real: a sign, a base-16 exponent in excess of 64 and
/// a 56-bit mantissa in `[1/16, 1)`.
fn real(value: f64) -> [u8; 8] {
    if value == 0.0 {
        return [0; 8];
    }
    let sign = u8::from(value < 0.0) << 7;
    let mut mantissa = value.abs();
    let mut exponent = 64i32;
    while mantissa >= 1.0 {
        mantissa /= 16.0;
        exponent += 1;
    }
    while mantissa < 1.0 / 16.0 {
        mantissa *= 16.0;
        exponent -= 1;
    }
    let mut bits = (mantissa * (1u64 << 56) as f64).round() as u64;
    if bits == 1u64 << 56 {
        bits >>= 4;
        exponent += 1;
    }
    let mut out = [0u8; 8];
    out[0] = sign | (exponent as u8 & 0x7F);
    out[1..].copy_from_slice(&bits.to_be_bytes()[1..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_lists_a_bounded_number_of_layers_and_totals_them_all() {
        let design = crate::def::parse("VERSION 5.8 ;\nDESIGN t ;\nEND DESIGN\n").unwrap();
        for (pairs, truncated) in [(REPORT_LAYER_LIMIT, false), (REPORT_LAYER_LIMIT + 1, true)] {
            let stream = Stream {
                top: "t".to_owned(),
                dbu_per_micron: 1000,
                shapes: (0..pairs)
                    .rev()
                    .map(|layer| Shape {
                        layer: layer as i16,
                        datatype: 0,
                        rect: [0, 0, 1, 1],
                        net: "n".to_owned(),
                    })
                    .collect(),
            };
            let report = Report::new(&design, &stream, b"abc");
            assert_eq!(report.rectangles, pairs);
            assert_eq!(report.layers.len(), REPORT_LAYER_LIMIT);
            assert_eq!(report.layers[0], ((0, 0), 1));
            assert_eq!(report.layers_truncated, truncated);
            assert!(report
                .to_json()
                .contains(&format!(r#""layers_truncated":{truncated},"#)));
        }
    }
}
