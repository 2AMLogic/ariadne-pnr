//! `def_geometry`: whether the wiring of the submitted DEF, drawn as metal,
//! joins the pins of each net and touches no other net, and whether each
//! piece of that metal covers its layer's minimum `AREA`
//! ([`crate::check::area`]). It reads the DEF and
//! the LEF alone, so it is the crate's own readers judging the submission,
//! apart from the `klt_components` check of a layout.
//!
//! Every shape is a closed rectangle in twice the database units, so that a
//! half width is an integer. Two shapes of one net on one layer are joined
//! when they overlap or share an edge of positive length; two nets are
//! shorted when their shapes on one layer meet at all, a corner included. The
//! LEF/DEF 5.8 reference gives no rule for a contact at one point, so each
//! side takes the reading that cannot pass a fault. Layers are joined only by
//! the cuts of a via, and by a pin whose `PORT` draws on several.
//!
//! Wire ends follow DEF 5.8. A regular wire (“Nets”, regular wiring) reaches
//! past each end by the extension the point states, else the `WIREEXT` of its
//! nondefault rule, else half its width. A special wire (“Special Nets”,
//! special wiring) ends at its points unless the point states an extension.
//! After a via the outgoing layer starts with its default extension.
//!
//! The shapes of one `PORT` of a macro pin, and of one port of a top-level
//! pin, are one terminal: LEF 5.8 “Macro” (pin statement) calls them
//! strongly connected. Separate ports are separate terminals, joined only by
//! drawn metal.

use super::layout::{joined, microns, set_aside, Stack};
use super::{area, Finding, Part, Status};
use crate::def::{
    Design, Net, NetKind, PhysicalNet, Pin as DefPin, PinName, PinRule, PinShape, RouteSegment,
    Taper, ViaDefinition, ViaGeometry, ViaReference,
};
use crate::geometry::{on_component, stroke_metal, DbuScale};
use crate::lef::{LayerKind, Macro, PinUse, Shape, Technology};
use crate::route::rect_width;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// The most cuts one generated via is drawn with.
const MAX_CUTS: i64 = 4096;
/// The most shapes a design is judged with.
const MAX_SHAPES: usize = 20_000_000;
/// The nets a finding of a short names.
const SHORTS_NAMED: usize = 3;
/// The children of one node of the search tree.
const FAN: usize = 16;

/// `[x1, y1, x2, y2]`, lower left and upper right, twice the DEF units.
type Rect = [i128; 4];

fn rect(a: (i128, i128), b: (i128, i128)) -> Rect {
    [a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)]
}

fn has_area(r: &Rect) -> bool {
    r[0] < r[2] && r[1] < r[3]
}

/// The widths of the intersection in x and y; negative when apart.
fn overlap(a: &Rect, b: &Rect) -> (i128, i128) {
    (
        a[2].min(b[2]) - a[0].max(b[0]),
        a[3].min(b[3]) - a[1].max(b[1]),
    )
}

/// Same-layer contact that joins metal in a net: area or a shared edge.
pub(crate) fn metal_contact(a: &Rect, b: &Rect) -> bool {
    let (dx, dy) = overlap(a, b);
    dx >= 0 && dy >= 0 && (dx > 0 || dy > 0)
}

/// The rectangles of a rectilinear polygon, one per horizontal slab and
/// interval, or `None` when an edge is neither horizontal nor vertical.
pub(crate) fn slabs(points: &[(i128, i128)]) -> Option<Vec<Rect>> {
    let edges = || points.iter().zip(points.iter().cycle().skip(1));
    if points.len() < 4 || edges().any(|(a, b)| a.0 != b.0 && a.1 != b.1) {
        return None;
    }
    let ys: BTreeSet<i128> = points.iter().map(|point| point.1).collect();
    let ys: Vec<i128> = ys.into_iter().collect();
    // Bounds the work, which grows with slabs times edges.
    if ys.len().saturating_mul(points.len()) > 4_000_000 {
        return None;
    }
    let mut found = Vec::new();
    for slab in ys.windows(2) {
        let mut xs: Vec<i128> = edges()
            .filter(|(a, b)| a.0 == b.0 && a.1.min(b.1) <= slab[0] && a.1.max(b.1) >= slab[1])
            .map(|(a, _)| a.0)
            .collect();
        xs.sort_unstable();
        for pair in xs.chunks(2) {
            if let [left, right] = *pair {
                found.push([left, slab[0], right, slab[1]]);
            }
        }
    }
    Some(found)
}

/// The [`slabs`] of a polygon and the one width spacing rules give them all,
/// the shorter side of the polygon's bounding box.
fn wide_slabs(points: &[(i128, i128)]) -> Option<(Vec<Rect>, i128)> {
    let parts = slabs(points)?;
    let width = if parts.is_empty() {
        0
    } else {
        rect_width(bound(&parts))
    };
    Some((parts, width))
}

/// The width spacing rules take from a pin or blockage shape `drawn` wide, in
/// twice the DEF units: its `DESIGNRULEWIDTH` where it declares one.
pub(crate) fn effective_width(rule: Option<&PinRule>, drawn: i128) -> i128 {
    match rule {
        Some(PinRule::DesignRuleWidth(width)) => 2 * i128::from(*width),
        Some(PinRule::Spacing(_)) | None => drawn,
    }
}

/// Disjoint sets of nodes, such as terminals and shapes. The representative
/// of a set is its smallest node.
#[derive(Clone, Default)]
pub(super) struct Sets(Vec<usize>);

impl Sets {
    /// `count` nodes, numbered from zero, each in a set of its own.
    pub(super) fn singletons(count: usize) -> Self {
        Sets((0..count).collect())
    }

    fn add(&mut self) -> usize {
        self.0.push(self.0.len());
        self.0.len() - 1
    }

    pub(super) fn find(&mut self, mut at: usize) -> usize {
        while self.0[at] != at {
            self.0[at] = self.0[self.0[at]];
            at = self.0[at];
        }
        at
    }

    pub(super) fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        self.0[a.max(b)] = a.min(b);
    }
}

struct Drawn {
    net: usize,
    layer: usize,
    rect: Rect,
    /// The width spacing rules take from the feature that drew it first. Any
    /// others are in [`Builder::other_widths`].
    rule_width: i128,
    node: usize,
}

struct Terminal<'a> {
    pin: PinName<'a>,
    port: usize,
    node: usize,
    /// Drawn on masterslice layers alone, which DEF wiring does not reach.
    well_only: bool,
    /// The nodes of the port's shapes.
    shapes: Vec<usize>,
}

#[derive(Default)]
struct Judged<'a> {
    name: &'a str,
    supply: bool,
    terminals: Vec<Terminal<'a>>,
    /// Why part of the net was not built: the first few, and how many.
    unbuilt: Vec<Finding>,
    unbuilt_beyond: usize,
    well_pins: usize,
    regular_wiring: bool,
    /// Set for a component pin that no net connects, drawn for a placement
    /// guard as a net of its own: the pin, with `name` the component.
    unused: Option<&'a str>,
    /// The nodes of the net's routed metal.
    routed: Vec<usize>,
}

/// One shape of a via about its origin: the layer, the rectangle.
type ViaShapes = Vec<(usize, Rect)>;

/// Why a part of a net cannot be drawn.
type Unbuilt = (&'static str, String);

fn lef_dbu(lef: DbuScale, def: Option<DbuScale>, value: i64) -> Result<i64, Unbuilt> {
    if def == Some(lef) {
        return Ok(value);
    }
    def.and_then(|scale| lef.convert_to(scale, i128::from(value)))
        .and_then(|value| i64::try_from(value).ok())
        .ok_or_else(|| {
            (
                "inexact_lef_geometry",
                format!("{value} LEF database units do not convert to DEF database units"),
            )
        })
}

/// The rectilinear pad and cut metal of a fixed LEF via about its origin.
pub(crate) fn lef_via_shapes(
    via: &crate::lef::Via,
    technology: &Technology,
    def_scale: Option<DbuScale>,
) -> Result<ViaShapes, Unbuilt> {
    let mut shapes = Vec::new();
    let convert = |(x, y)| {
        let double = |v| lef_dbu(technology.scale, def_scale, v).map(|v| 2 * i128::from(v));
        Ok::<_, Unbuilt>((double(x)?, double(y)?))
    };
    for entry in &via.layers {
        let layer = technology
            .layers
            .iter()
            .position(|l| l.name == entry.name)
            .ok_or_else(|| {
                (
                    "layer_unknown",
                    format!("the LEF declares no layer {}", entry.name),
                )
            })?;
        for shape in &entry.shapes {
            match shape {
                crate::lef::ViaShape::Rect { corners, .. } => {
                    shapes.push((layer, rect(convert(corners[0])?, convert(corners[1])?)));
                }
                crate::lef::ViaShape::Polygon { points, .. } => {
                    let points = points
                        .iter()
                        .copied()
                        .map(convert)
                        .collect::<Result<Vec<_>, _>>()?;
                    let parts = slabs(&points).ok_or_else(|| {
                        (
                            "shape_unsupported",
                            format!("a polygon of via {} is not rectilinear", via.name),
                        )
                    })?;
                    shapes.extend(parts.into_iter().map(|part| (layer, part)));
                }
            }
        }
    }
    shapes.retain(|(_, rect)| has_area(rect));
    Ok(shapes)
}

/// A cut conducts to the pads of its via with which it shares positive area.
fn join_via_cuts(sets: &mut Sets, shapes: &[Drawn], technology: &Technology) {
    let (cuts, pads): (Vec<_>, Vec<_>) = shapes
        .iter()
        .partition(|s| matches!(technology.layers[s.layer].kind, LayerKind::Cut(_)));
    for cut in cuts {
        for pad in &pads {
            let (x, y) = overlap(&cut.rect, &pad.rect);
            if x > 0 && y > 0 {
                sets.join(cut.node, pad.node);
            }
        }
    }
}

/// Electrically connected pieces of a via stack drawn at the origin.
/// A crossing may use only pads on the same connected piece to join its wires.
pub(crate) fn via_stack_components<'a>(
    vias: impl Iterator<Item = &'a [(usize, Rect)]>,
    technology: &Technology,
) -> Vec<ViaShapes> {
    let mut sets = Sets::default();
    let mut shapes = Vec::new();
    for via in vias {
        let first = shapes.len();
        shapes.extend(via.iter().map(|&(layer, rect)| Drawn {
            layer,
            rect,
            rule_width: rect_width(rect),
            node: sets.add(),
            net: 0,
        }));
        join_via_cuts(&mut sets, &shapes[first..], technology);
    }
    join_single_net(&shapes, &mut sets);
    let mut groups: BTreeMap<usize, ViaShapes> = BTreeMap::new();
    for shape in shapes {
        groups
            .entry(sets.find(shape.node))
            .or_default()
            .push((shape.layer, shape.rect));
    }
    groups.into_values().collect()
}

struct Builder<'a> {
    design: &'a Design,
    technology: &'a Technology,
    stack: Option<&'a Stack>,
    limit: usize,
    /// Whether the default extension of regular wire ends is left out.
    bare_ends: bool,
    /// Further distinct widths of a shape that features of several widths
    /// draw, by its index in `shapes`. The widest does not stand for the
    /// rest: a `SPACING RANGE` can hold a narrower one alone.
    other_widths: OtherWidths,
    /// Abstract pins with no shapes contribute no placement metal.
    allow_abstract_pins: bool,
    layers: HashMap<&'a str, usize>,
    macros: HashMap<&'a str, &'a Macro>,
    components: HashMap<&'a str, &'a crate::def::Component>,
    pins: HashMap<&'a str, &'a DefPin>,
    vias: HashMap<&'a str, Result<ViaShapes, Unbuilt>>,
    sets: Sets,
    shapes: Vec<Drawn>,
    /// The index in `shapes` of each net's rectangle on a layer.
    seen: HashMap<(usize, usize, Rect), usize>,
    /// The node of every shape drawn, including one that was drawn before.
    log: Vec<usize>,
}

impl<'a> Builder<'a> {
    fn new(
        design: &'a Design,
        technology: &'a Technology,
        stack: Option<&'a Stack>,
        limit: usize,
        bare_ends: bool,
    ) -> Self {
        Self {
            design,
            technology,
            stack,
            limit,
            bare_ends,
            other_widths: HashMap::new(),
            allow_abstract_pins: false,
            layers: technology
                .layers
                .iter()
                .enumerate()
                .map(|(at, layer)| (layer.name.as_str(), at))
                .collect(),
            macros: technology
                .macros
                .iter()
                .map(|m| (m.name.as_str(), m))
                .collect(),
            components: design
                .components
                .iter()
                .map(|c| (c.name.as_str(), c))
                .collect(),
            pins: design.pins.iter().map(|p| (p.name.as_str(), p)).collect(),
            vias: HashMap::new(),
            sets: Sets::default(),
            shapes: Vec::new(),
            seen: HashMap::new(),
            log: Vec::new(),
        }
    }

    /// Whether the LEF makes `pin` a power or a ground pin.
    fn is_supply_pin(&self, pin: PinName<'_>) -> bool {
        let PinName::Component(component, pin) = pin else {
            return false;
        };
        self.components
            .get(component)
            .and_then(|known| self.macros.get(known.model.as_str()))
            .and_then(|macro_| macro_.pins.iter().find(|known| known.name == pin))
            .is_some_and(|pin| matches!(pin.purpose, PinUse::Power | PinUse::Ground))
    }

    fn lef_dbu(&self, value: i64) -> Result<i64, Unbuilt> {
        lef_dbu(self.technology.scale, self.design.scale, value)
    }

    fn layer(&self, name: &str) -> Result<usize, Unbuilt> {
        self.layers
            .get(name)
            .copied()
            .ok_or_else(|| ("layer_unknown", format!("the LEF declares no layer {name}")))
    }

    fn is_cut(&self, layer: usize) -> bool {
        matches!(self.technology.layers[layer].kind, LayerKind::Cut(_))
    }

    /// The node of a shape of `net`, the same one for the same shape again.
    /// `rule_width` is the width of the feature it is part of, and each
    /// distinct one is kept.
    fn draw(&mut self, net: usize, layer: usize, rect: Rect, rule_width: i128) -> usize {
        if let Some(&at) = self.seen.get(&(net, layer, rect)) {
            let known = &self.shapes[at];
            self.log.push(known.node);
            if known.rule_width != rule_width {
                let others = self.other_widths.entry(at).or_default();
                if !others.contains(&rule_width) {
                    others.push(rule_width);
                }
            }
            return known.node;
        }
        let node = self.sets.add();
        self.seen.insert((net, layer, rect), self.shapes.len());
        self.log.push(node);
        self.shapes.push(Drawn {
            net,
            layer,
            rect,
            rule_width,
            node,
        });
        node
    }

    /// One terminal of `net`, its shapes joined by the pin. Each is a layer,
    /// a rectangle and the width of the shape it is part of.
    fn terminal(
        &mut self,
        at: usize,
        net: &mut Judged<'a>,
        pin: PinName<'a>,
        port: usize,
        drawn: &[(usize, Rect, i128)],
    ) {
        let node = self.sets.add();
        let mut well_only = true;
        let mut shapes = Vec::with_capacity(drawn.len());
        for &(layer, rect, rule_width) in drawn {
            well_only &= self.technology.layers[layer].kind == LayerKind::Masterslice;
            let shape = self.draw(at, layer, rect, rule_width);
            self.sets.join(node, shape);
            shapes.push(shape);
        }
        net.terminals.push(Terminal {
            pin,
            port,
            node,
            well_only,
            shapes,
        });
    }

    fn unbuilt(&self, net: &mut Judged<'a>, subject: &str, (code, message): Unbuilt) {
        if self.allow_abstract_pins
            && matches!(code, "pin_without_geometry" | "wildcard_matches_nothing")
        {
            return;
        }
        if net.unbuilt.len() < self.limit {
            net.unbuilt
                .push(Finding::new(Status::Unverified, code, subject, message));
        } else {
            net.unbuilt_beyond += 1;
        }
    }

    fn component_pin(
        &mut self,
        at: usize,
        net: &mut Judged<'a>,
        component: &'a str,
        pin: &'a str,
    ) -> Result<(), Unbuilt> {
        let known = *self.components.get(component).ok_or_else(|| {
            (
                "component_unknown",
                format!("the DEF has no component {component}"),
            )
        })?;
        let macro_ = *self.macros.get(known.model.as_str()).ok_or_else(|| {
            (
                "cell_unknown",
                format!("the LEF files do not describe {}", known.model),
            )
        })?;
        let declared = macro_
            .pins
            .iter()
            .find(|known| known.name == pin)
            .ok_or_else(|| {
                (
                    "pin_unknown",
                    format!("the LEF cell {} has no pin {pin}", known.model),
                )
            })?;
        let Some(position) = known.placement.position() else {
            return Err(("pin_unplaced", format!("{component} is not placed")));
        };
        let size = macro_.size.ok_or_else(|| {
            (
                "macro_without_size",
                format!("the LEF cell {} declares no SIZE", known.model),
            )
        })?;
        let (lef, def) = (self.technology.scale, self.design.scale);
        let convert = |(x, y)| Ok::<_, Unbuilt>((lef_dbu(lef, def, x)?, lef_dbu(lef, def, y)?));
        let (size, origin) = (convert(size)?, convert(macro_.origin)?);
        let place = |point| {
            let (x, y) = convert(point)?;
            Ok::<_, Unbuilt>(on_component(
                position.orientation,
                position.location,
                size,
                origin,
                (2 * i128::from(x), 2 * i128::from(y)),
            ))
        };
        let (mut drawn_ports, mut wells) = (0, 0);
        for (port_index, port) in declared.ports.iter().enumerate() {
            let mut drawn = Vec::new();
            for geometry in &port.geometry {
                if self.stack.is_some_and(|stack| {
                    set_aside(self.technology, stack, declared.purpose, &geometry.layer)
                }) {
                    wells += geometry.shapes.len();
                    continue;
                }
                let layer = self.layer(&geometry.layer)?;
                for shape in &geometry.shapes {
                    match shape {
                        Shape::Rect(a, b) => {
                            let rect = rect(place(*a)?, place(*b)?);
                            drawn.push((layer, rect, rect_width(rect)));
                        }
                        Shape::Polygon(points) => {
                            let points = points
                                .iter()
                                .copied()
                                .map(place)
                                .collect::<Result<Vec<_>, _>>()?;
                            let (parts, width) = wide_slabs(&points).ok_or_else(|| {
                                (
                                    "shape_unsupported",
                                    format!("a polygon of {component}/{pin} is not rectilinear"),
                                )
                            })?;
                            drawn.extend(parts.into_iter().map(|part| (layer, part, width)));
                        }
                    }
                }
            }
            drawn.retain(|(_, rect, _)| has_area(rect));
            if !drawn.is_empty() {
                drawn_ports += 1;
                self.terminal(
                    at,
                    net,
                    PinName::Component(component, pin),
                    port_index,
                    &drawn,
                );
            }
        }
        if drawn_ports == 0 {
            if wells > 0 && matches!(declared.purpose, PinUse::Power | PinUse::Ground) {
                net.well_pins += 1;
            } else {
                return Err((
                    "pin_without_geometry",
                    "the LEF gives the pin no shape".to_owned(),
                ));
            }
        }
        Ok(())
    }

    fn top_pin(&mut self, at: usize, net: &mut Judged<'a>, name: &'a str) -> Result<(), Unbuilt> {
        let pin = *self.pins.get(name).ok_or_else(|| {
            (
                "pin_unknown",
                format!("the DEF has no top-level pin {name}"),
            )
        })?;
        let label = format!("PIN {name}");
        let mut drawn_ports = 0;
        let mut unplaced = false;
        for (port_index, port) in pin.ports.iter().enumerate() {
            if self.allow_abstract_pins && port.shapes.is_empty() {
                continue;
            }
            let Some(position) = port.placement.position() else {
                unplaced = true;
                continue;
            };
            let place = |(x, y): (i64, i64)| {
                let (x, y) = position
                    .orientation
                    .rotate(2 * i128::from(x), 2 * i128::from(y));
                (
                    x + 2 * i128::from(position.location.0),
                    y + 2 * i128::from(position.location.1),
                )
            };
            let mut drawn = Vec::new();
            for shape in &port.shapes {
                match shape {
                    PinShape::Rect {
                        layer,
                        corners,
                        rule,
                    } => {
                        let rect = rect(place(corners[0]), place(corners[1]));
                        let width = effective_width(rule.as_ref(), rect_width(rect));
                        drawn.push((self.layer(layer)?, rect, width));
                    }
                    PinShape::Polygon {
                        layer,
                        points,
                        rule,
                    } => {
                        let layer = self.layer(layer)?;
                        let points: Vec<_> = points.iter().map(|p| place(*p)).collect();
                        let (parts, width) = wide_slabs(&points).ok_or_else(|| {
                            (
                                "shape_unsupported",
                                format!("a polygon of {label} is not rectilinear"),
                            )
                        })?;
                        let width = effective_width(rule.as_ref(), width);
                        drawn.extend(parts.into_iter().map(|part| (layer, part, width)));
                    }
                }
            }
            drawn.retain(|(_, rect, _)| has_area(rect));
            if !drawn.is_empty() {
                drawn_ports += 1;
                self.terminal(at, net, PinName::Top(name), port_index, &drawn);
            }
        }
        if unplaced {
            return Err(("pin_unplaced", format!("a port of {label} is not placed")));
        }
        if drawn_ports == 0 {
            return Err(("pin_without_geometry", format!("{label} has no shape")));
        }
        Ok(())
    }

    /// `handled` may record an undrawn pin itself. Other errors become findings.
    fn connections(
        &mut self,
        at: usize,
        net: &mut Judged<'a>,
        physical: &PhysicalNet<'a>,
        mut handled: impl FnMut(PinName<'a>, &'static str) -> bool,
    ) {
        let mut done: BTreeSet<(&str, &str)> = BTreeSet::new();
        for connection in physical.connections() {
            match connection {
                PinName::Top(name) => {
                    if let Err(why) = self.top_pin(at, net, name) {
                        if !handled(PinName::Top(name), why.0) {
                            self.unbuilt(net, &format!("PIN {name}"), why);
                        }
                    }
                }
                PinName::Component(component, pin) => {
                    let components = if component == crate::def::EVERY_COMPONENT {
                        let macros = &self.macros;
                        let found = self.design.wildcard_components(pin, |component, pin| {
                            macros
                                .get(component.model.as_str())
                                .is_some_and(|m| m.pins.iter().any(|known| known.name == pin))
                        });
                        let subject = format!("( * {pin} )");
                        if let Some(unknown) = self
                            .design
                            .components
                            .iter()
                            .find(|c| !self.macros.contains_key(c.model.as_str()))
                        {
                            let why = (
                                "cell_unknown",
                                format!("the LEF files do not describe {}", unknown.model),
                            );
                            self.unbuilt(net, &subject, why);
                        }
                        match found {
                            Some(found) => found.iter().map(|c| c.name.as_str()).collect(),
                            None => {
                                let why = (
                                    "wildcard_matches_nothing",
                                    format!("no component's LEF cell declares the pin {pin}"),
                                );
                                self.unbuilt(net, &subject, why);
                                Vec::new()
                            }
                        }
                    } else {
                        vec![component]
                    };
                    for component in components {
                        if done.insert((component, pin)) {
                            if let Err(why) = self.component_pin(at, net, component, pin) {
                                if !handled(PinName::Component(component, pin), why.0) {
                                    self.unbuilt(net, &format!("{component}/{pin}"), why);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    /// The shapes of a via named in a route, about its origin.
    fn via_shapes(&self, name: &str) -> Result<ViaShapes, Unbuilt> {
        let mut shapes = Vec::new();
        let double = |(x, y): (i64, i64)| (2 * i128::from(x), 2 * i128::from(y));
        let polygon_error = || {
            (
                "shape_unsupported",
                format!("a polygon of via {name} is not rectilinear"),
            )
        };
        if let Some(via) = self.design.vias.iter().find(|via| via.name == name) {
            match &via.definition {
                ViaDefinition::Fixed(list) => {
                    for shape in list {
                        let layer = self.layer(&shape.layer)?;
                        match &shape.geometry {
                            ViaGeometry::Rect([a, b]) => {
                                shapes.push((layer, rect(double(*a), double(*b))));
                            }
                            ViaGeometry::Polygon(points) => {
                                let points: Vec<_> = points.iter().map(|p| double(*p)).collect();
                                let parts = slabs(&points).ok_or_else(polygon_error)?;
                                shapes.extend(parts.into_iter().map(|part| (layer, part)));
                            }
                        }
                    }
                }
                ViaDefinition::Generated(rule) => {
                    let (rows, columns) = rule.row_col.unwrap_or((1, 1));
                    if rule.pattern.is_some()
                        || rows < 1
                        || columns < 1
                        || rows.saturating_mul(columns) > MAX_CUTS
                    {
                        return Err((
                            "via_unsupported",
                            format!("via {name} has a PATTERN or a cut array not drawn here"),
                        ));
                    }
                    let [bottom, cut, top] = &rule.layers;
                    let (pads, cuts) = rule.rectangles(rows, columns);
                    let cut = self.layer(cut)?;
                    shapes.extend(cuts.map(|rect| (cut, rect)));
                    for (pad, layer) in pads.into_iter().zip([bottom, top]) {
                        shapes.push((self.layer(layer)?, pad));
                    }
                }
            }
        } else if let Some(via) = self.technology.vias.iter().find(|via| via.name == name) {
            return lef_via_shapes(via, self.technology, self.design.scale);
        } else {
            return Err(("via_unknown", format!("no via is named {name}")));
        }
        shapes.retain(|(_, rect)| has_area(rect));
        Ok(shapes)
    }

    /// Draws a via at `at_point` and gives the conductor the wire goes on
    /// from, coming from `layer`.
    fn via(
        &mut self,
        at: usize,
        via: &'a ViaReference,
        at_point: (i128, i128),
        layer: usize,
    ) -> Result<usize, Unbuilt> {
        if !self.vias.contains_key(via.name.as_str()) {
            let shapes = self.via_shapes(&via.name);
            self.vias.insert(&via.name, shapes);
        }
        let shapes = self.vias[via.name.as_str()].clone()?;
        let conductors: BTreeSet<usize> = shapes
            .iter()
            .map(|(layer, _)| *layer)
            .filter(|layer| !self.is_cut(*layer))
            .collect();
        if conductors.len() != 2 || !conductors.contains(&layer) {
            return Err((
                "via_layer_mismatch",
                format!(
                    "via {} does not lead on from {}",
                    via.name, self.technology.layers[layer].name
                ),
            ));
        }
        let mut drawn = Vec::with_capacity(shapes.len());
        // A wide pad may be drawn as several narrow rectangles.
        let mut bounds: BTreeMap<usize, Rect> = BTreeMap::new();
        for &(layer, shape) in shapes.iter().filter(|(layer, _)| !self.is_cut(*layer)) {
            bounds
                .entry(layer)
                .and_modify(|b| {
                    *b = [
                        b[0].min(shape[0]),
                        b[1].min(shape[1]),
                        b[2].max(shape[2]),
                        b[3].max(shape[3]),
                    ];
                })
                .or_insert(shape);
        }
        for (layer, shape) in shapes {
            let turn = |x, y| {
                let (x, y) = via
                    .orientation
                    .map_or((x, y), |orientation| orientation.rotate(x, y));
                (x + at_point.0, y + at_point.1)
            };
            let placed = rect(turn(shape[0], shape[1]), turn(shape[2], shape[3]));
            let rule_width = rect_width(*bounds.get(&layer).unwrap_or(&placed));
            drawn.push(Drawn {
                net: at,
                layer,
                rect: placed,
                rule_width,
                node: self.draw(at, layer, placed, rule_width),
            });
        }
        join_via_cuts(&mut self.sets, &drawn, self.technology);
        Ok(conductors
            .into_iter()
            .find(|other| *other != layer)
            .unwrap_or(layer))
    }

    /// The width of a wire and, on a regular net, the extension of its ends
    /// that state none.
    fn wire_size(
        &self,
        record: &Net,
        special: bool,
        segment: &RouteSegment,
        layer: usize,
    ) -> Result<(i64, Option<i64>), Unbuilt> {
        let name = &self.technology.layers[layer].name;
        if special {
            let width = segment.width.ok_or_else(|| {
                (
                    "wire_width_unknown",
                    format!("a special wire on {name} states no width"),
                )
            })?;
            return Ok((width, None));
        }
        let rule = match &segment.taper {
            Some(Taper::Default) => None,
            Some(Taper::Rule(rule)) => Some(rule),
            None => record.non_default_rule.as_ref(),
        };
        let (width, extension) = match rule {
            Some(rule) => {
                let found = self
                    .design
                    .non_default_rules
                    .iter()
                    .find(|known| known.name == *rule)
                    .and_then(|known| known.layers.iter().find(|l| l.layer == *name))
                    .ok_or_else(|| {
                        (
                            "rule_unknown",
                            format!("the DEF gives no width on {name} for the rule {rule}"),
                        )
                    })?;
                (found.width, found.wire_extension)
            }
            None => match &self.technology.layers[layer].kind {
                LayerKind::Routing(routing) => (self.lef_dbu(routing.width)?, None),
                _ => {
                    return Err((
                        "wire_width_unknown",
                        format!("{name} is no routing layer, so a wire on it has no width"),
                    ))
                }
            },
        };
        Ok((width, extension))
    }

    fn segment(
        &mut self,
        at: usize,
        record: &'a Net,
        special: bool,
        segment: &'a RouteSegment,
    ) -> Result<(), Unbuilt> {
        let mut layer = self.layer(&segment.layer)?;
        let mut previous: Option<&crate::def::RoutePoint> = None;
        // The direction of the preceding stroke in the same run.
        let mut incoming = None;
        let mut unsupported = None;
        for (index, point) in segment.points.iter().enumerate() {
            let here = (
                2 * i128::from(point.location.0),
                2 * i128::from(point.location.1),
            );
            if let Some(from) = previous {
                let (width, rule_extension) = self.wire_size(record, special, segment, layer)?;
                // Half the width, in doubled units.
                let half = i128::from(width);
                let there = (
                    2 * i128::from(from.location.0),
                    2 * i128::from(from.location.1),
                );
                let reach = |extension, at_pin_end: bool| match extension {
                    Some(extension) => 2 * i128::from(extension),
                    None if special => 0,
                    None if self.bare_ends && at_pin_end => 0,
                    None => rule_extension.map_or(half, |value| 2 * i128::from(value)),
                };
                let before = reach(
                    from.outgoing_extension(),
                    index == 1 && from.vias.is_empty(),
                );
                let after = reach(
                    point.extension,
                    index + 1 == segment.points.len() && point.vias.is_empty(),
                );
                let metal = stroke_metal(
                    [there, here],
                    half,
                    [before, after],
                    special && from.extension.is_none(),
                    &mut incoming,
                );
                for wire in metal.rects.into_iter().flatten().filter(has_area) {
                    // A stroke can be shorter than the wire is wide.
                    self.draw(at, layer, wire, 2 * half);
                }
                unsupported = unsupported.or(metal.unsupported);
            }
            for via in &point.vias {
                layer = self.via(at, via, here, layer)?;
                incoming = None;
            }
            for [x1, y1, x2, y2] in &point.patches {
                let patch = rect(
                    (here.0 + 2 * i128::from(*x1), here.1 + 2 * i128::from(*y1)),
                    (here.0 + 2 * i128::from(*x2), here.1 + 2 * i128::from(*y2)),
                );
                if has_area(&patch) {
                    self.draw(at, layer, patch, rect_width(patch));
                }
            }
            previous = Some(point);
        }
        // The rest of the wire is drawn and judged all the same.
        match unsupported {
            Some(reason) => Err(("shape_unsupported", reason.to_owned())),
            None => Ok(()),
        }
    }

    fn wiring(&mut self, at: usize, net: &mut Judged<'a>, physical: &PhysicalNet<'a>) {
        for &(record, kind) in &physical.records {
            let special = kind == NetKind::Special;
            for segment in record.routes.iter().flat_map(|route| &route.segments) {
                net.regular_wiring |= !special;
                if let Err(why) = self.segment(at, record, special, segment) {
                    let name = net.name;
                    self.unbuilt(net, name, why);
                }
                if self.shapes.len() > MAX_SHAPES {
                    return;
                }
            }
        }
    }
}

/// Existing DEF metal that can obstruct a placement, in twice DEF units:
/// routes (including via pads and patches) and placed top-level pin shapes.
pub(crate) struct PlacementMetal<'a> {
    pub net: &'a str,
    pub layer: &'a str,
    pub rect: Rect,
    pub rule_width: i128,
    /// Further widths spacing rules take, when several features draw it.
    pub other_widths: Vec<i128>,
}

/// Draws the existing metal using the same rules as the DEF geometry check.
pub(crate) fn placement_metal<'a>(
    design: &'a Design,
    technology: &'a Technology,
) -> Result<Vec<PlacementMetal<'a>>, (String, String)> {
    let mut builder = Builder::new(design, technology, None, 1, false);
    let nets = design.physical_nets();
    for (at, physical) in nets.iter().enumerate() {
        let mut net = Judged {
            name: physical.name,
            ..Judged::default()
        };
        builder.wiring(at, &mut net, physical);
        if let Some(finding) = net.unbuilt.pop() {
            return Err((physical.name.to_owned(), finding.message));
        }
        for pin in physical.connections().filter_map(|pin| match pin {
            PinName::Top(name) => Some(name),
            PinName::Component(..) => None,
        }) {
            if builder
                .pins
                .get(pin)
                .is_some_and(|pin| pin.ports.iter().all(|port| port.shapes.is_empty()))
            {
                continue;
            }
            builder
                .top_pin(at, &mut net, pin)
                .map_err(|(_, reason)| (physical.name.to_owned(), reason))?;
            if builder.shapes.len() > MAX_SHAPES {
                break;
            }
        }
        if builder.shapes.len() > MAX_SHAPES {
            return Err((
                physical.name.to_owned(),
                format!("the design has more than {MAX_SHAPES} shapes"),
            ));
        }
    }
    let mut other_widths = builder.other_widths;
    Ok(builder
        .shapes
        .into_iter()
        .enumerate()
        .map(|(at, shape)| PlacementMetal {
            net: nets[shape.net].name,
            layer: technology.layers[shape.layer].name.as_str(),
            rect: shape.rect,
            rule_width: shape.rule_width,
            other_widths: other_widths.remove(&at).unwrap_or_default(),
        })
        .collect())
}

/// Contact of one bound supply pin, ordered so that merging its ports keeps
/// any failure, then any reason that contact could not be verified.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum PinContact {
    Reached,
    WellOnly,
    NoGeometry,
    Unplaced,
    Unreached,
}

pub(crate) enum GridError {
    Undrawable(String),
    /// A piece of drawn metal outside the largest component of the grid.
    Disconnected {
        layer: usize,
        rect: Rect,
    },
}

/// Draw the emitted grid by itself, so a pin cannot mask a break in its
/// wiring. Once all wires, pads and cuts are in one component, draw the
/// terminals and check every port against that component.
pub(crate) fn grid_contact<'a>(
    design: &'a Design,
    technology: &'a Technology,
    physical: &PhysicalNet<'a>,
) -> Result<BTreeMap<PinName<'a>, PinContact>, GridError> {
    let mut builder = Builder::new(design, technology, None, 1, false);
    let mut net = Judged {
        name: physical.name,
        ..Judged::default()
    };
    builder.wiring(0, &mut net, physical);
    if let Some(finding) = net.unbuilt.pop() {
        return Err(GridError::Undrawable(finding.message));
    }
    if builder.shapes.len() > MAX_SHAPES {
        return Err(GridError::Undrawable(format!(
            "grid exceeds {MAX_SHAPES} shapes"
        )));
    }
    join_single_net(&builder.shapes, &mut builder.sets);
    let roots = builder.shapes.iter().map(|s| builder.sets.find(s.node));
    let (main, _) = largest_component(roots)
        .ok_or_else(|| GridError::Undrawable("grid has no drawn metal".to_owned()))?;
    if let Some(apart) = builder
        .shapes
        .iter()
        .find(|s| builder.sets.find(s.node) != main)
    {
        return Err(GridError::Disconnected {
            layer: apart.layer,
            rect: apart.rect,
        });
    }

    let mut pins = BTreeMap::new();
    builder.connections(0, &mut net, physical, |pin, code| {
        let status = match code {
            "pin_unplaced" => PinContact::Unplaced,
            "pin_without_geometry" => PinContact::NoGeometry,
            _ => return false,
        };
        pins.insert(pin, status);
        true
    });
    if let Some(finding) = net.unbuilt.pop() {
        return Err(GridError::Undrawable(format!(
            "{}: {}",
            finding.subject, finding.message
        )));
    }
    if builder.shapes.len() > MAX_SHAPES {
        return Err(GridError::Undrawable(format!(
            "grid and pins exceed {MAX_SHAPES} shapes"
        )));
    }
    join_single_net(&builder.shapes, &mut builder.sets);
    let grid = builder.sets.find(main);
    for terminal in net.terminals {
        let status = if terminal.well_only {
            PinContact::WellOnly
        } else if builder.sets.find(terminal.node) == grid {
            PinContact::Reached
        } else {
            PinContact::Unreached
        };
        let pin = pins.entry(terminal.pin).or_insert(status);
        *pin = (*pin).max(status);
    }
    Ok(pins)
}

/// A packed tree of rectangles, searched for those that meet a given one.
struct Tree {
    /// The indices of the shapes, in leaf order.
    order: Vec<usize>,
    /// The bounding boxes of each level, from the leaves' up; a box at `i`
    /// covers the `FAN` entries from `i * FAN` of the level below.
    levels: Vec<Vec<Rect>>,
}

fn bound(rects: &[Rect]) -> Rect {
    let mut out = rects[0];
    for r in &rects[1..] {
        out = [
            out[0].min(r[0]),
            out[1].min(r[1]),
            out[2].max(r[2]),
            out[3].max(r[3]),
        ];
    }
    out
}

impl Tree {
    /// Sorted into vertical slices by x, then by y within each.
    fn new(rect: impl Fn(usize) -> Rect, mut order: Vec<usize>) -> Self {
        let leaves = order.len().div_ceil(FAN);
        let slices = (leaves as f64).sqrt().ceil().max(1.0) as usize;
        let slice = (order.len().div_ceil(slices)).div_ceil(FAN).max(1) * FAN;
        order.sort_by_key(|&i| (rect(i)[0] + rect(i)[2], i));
        for chunk in order.chunks_mut(slice) {
            chunk.sort_by_key(|&i| (rect(i)[1] + rect(i)[3], i));
        }
        let first: Vec<Rect> = order.iter().map(|&i| rect(i)).collect();
        let mut levels = vec![first];
        while levels.last().is_some_and(|level| level.len() > FAN) {
            let next = levels[levels.len() - 1].chunks(FAN).map(bound).collect();
            levels.push(next);
        }
        Self { order, levels }
    }

    fn meeting(&self, query: &Rect, mut found: impl FnMut(usize)) {
        let meets = |r: &Rect| {
            let (x, y) = overlap(query, r);
            x >= 0 && y >= 0
        };
        let top = self.levels.len() - 1;
        let mut stack: Vec<(usize, usize)> =
            (0..self.levels[top].len()).map(|i| (top, i)).collect();
        while let Some((level, at)) = stack.pop() {
            if !meets(&self.levels[level][at]) {
                continue;
            }
            if level == 0 {
                found(self.order[at]);
            } else {
                let below = self.levels[level - 1].len();
                stack.extend((at * FAN..below.min((at + 1) * FAN)).map(|i| (level - 1, i)));
            }
        }
    }
}

/// Visit each pair of `rects`, as indices in increasing order, that touches.
pub(crate) fn touching_pairs(rects: &[Rect], mut visit: impl FnMut(usize, usize)) {
    let tree = Tree::new(|i| rects[i], (0..rects.len()).collect());
    for (at, rect) in rects.iter().enumerate() {
        tree.meeting(rect, |other| {
            if other > at {
                visit(at, other);
            }
        });
    }
}

/// Where two nets first meet: the layer and the intersection.
type Contact = (usize, Rect);

/// The nets built and joined: what each one is and what it meets.
struct Drawing<'a> {
    nets: Vec<Judged<'a>>,
    sets: Sets,
    shorts: Vec<BTreeMap<usize, Contact>>,
    shapes: usize,
    /// Every shape drawn, for the minimum area rule.
    metal: Vec<area::Metal>,
}

/// The shapes as [`area::Metal`], told apart by whether wiring draws them.
fn as_metal(shapes: &[Drawn], nets: &[Judged<'_>]) -> Vec<area::Metal> {
    let routed: HashSet<usize> = nets.iter().flat_map(|net| &net.routed).copied().collect();
    shapes
        .iter()
        .map(|shape| area::Metal {
            net: shape.net,
            layer: shape.layer,
            rect: shape.rect,
            wired: routed.contains(&shape.node),
            rule_width: shape.rule_width,
        })
        .collect()
}

/// Further widths spacing rules take for metal that features of several
/// widths draw, by the index of that metal.
type OtherWidths = HashMap<usize, Vec<i128>>;

/// The metal of the nets of `design` as `def_geometry` draws it: wiring, via
/// pads and patches, and the pins each net connects. The nets are indices into
/// [`Design::physical_nets`], the layers into [`Technology::layers`].
pub(crate) fn drawn_metal(
    design: &Design,
    technology: &Technology,
) -> Result<(Vec<area::Metal>, OtherWidths), (String, String)> {
    let drawn = draw_metal(design, technology, None, 1, false, false)
        .map_err(|(net, (_, reason))| (net.to_owned(), reason))?;
    let metal = as_metal(&drawn.builder.shapes, &drawn.nets);
    Ok((metal, drawn.builder.other_widths))
}

/// One net as the antenna check sees it: its metal as `def_geometry` draws
/// it, and which of those shapes each pin port is.
pub(super) struct AntennaNet<'a> {
    pub name: &'a str,
    pub supply: bool,
    /// Layer (an index into [`Technology::layers`]) and rectangle.
    pub shapes: Vec<(usize, Rect)>,
    /// Each drawn pin port, with its indices into `shapes`.
    pub pins: Vec<(PinName<'a>, Vec<usize>)>,
    pub unbuilt: Vec<Finding>,
    pub unbuilt_beyond: usize,
}

/// The nets of `design` for the antenna check; `bare_ends` leaves the default
/// extension off the wire ends at pins.
pub(super) fn antenna_nets<'a>(
    design: &'a Design,
    technology: &'a Technology,
    limit: usize,
    bare_ends: bool,
) -> Result<Vec<AntennaNet<'a>>, (&'static str, String)> {
    let drawn =
        draw_metal(design, technology, None, limit, bare_ends, false).map_err(|(_, why)| why)?;
    let mut nets: Vec<AntennaNet<'a>> = drawn
        .nets
        .iter()
        .map(|net| AntennaNet {
            name: net.name,
            supply: net.supply,
            shapes: Vec::new(),
            pins: Vec::new(),
            unbuilt: net.unbuilt.clone(),
            unbuilt_beyond: net.unbuilt_beyond,
        })
        .collect();
    let mut at_node = HashMap::new();
    for shape in &drawn.builder.shapes {
        let shapes = &mut nets[shape.net].shapes;
        at_node.insert(shape.node, shapes.len());
        shapes.push((shape.layer, shape.rect));
    }
    for (net, judged) in nets.iter_mut().zip(&drawn.nets) {
        net.pins = judged
            .terminals
            .iter()
            .map(|terminal| {
                let shapes = terminal.shapes.iter().map(|node| at_node[node]).collect();
                (terminal.pin, shapes)
            })
            .collect();
    }
    Ok(nets)
}

/// The most common root and its population, favouring the first drawn on ties.
fn largest_component(roots: impl Iterator<Item = usize>) -> Option<(usize, usize)> {
    let mut counts: BTreeMap<usize, usize> = BTreeMap::new();
    for root in roots {
        *counts.entry(root).or_default() += 1;
    }
    counts
        .into_iter()
        .max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0)))
}

impl Drawing<'_> {
    /// The terminals of net `at` outside the group most of them are in, the
    /// size of that group, and whether all those apart are on wells alone.
    fn apart(&mut self, at: usize) -> (Vec<String>, usize, bool) {
        let terminals = &self.nets[at].terminals;
        let roots: Vec<usize> = terminals.iter().map(|t| self.sets.find(t.node)).collect();
        let Some((main, size)) = largest_component(roots.iter().copied()) else {
            return (Vec::new(), 0, false);
        };
        let apart = terminals.iter().zip(&roots).filter(|(_, r)| **r != main);
        let wells = apart.clone().all(|(t, _)| t.well_only);
        (apart.map(|(t, _)| t.pin.label()).collect(), size, wells)
    }

    fn open(&mut self, at: usize) -> bool {
        !self.apart(at).0.is_empty()
    }
}

/// Visit each distinct pair of shapes that meets on a layer.
fn contacts(shapes: &[Drawn], mut visit: impl FnMut(&Drawn, &Drawn, Rect)) {
    let mut by_layer: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (at, shape) in shapes.iter().enumerate() {
        by_layer.entry(shape.layer).or_default().push(at);
    }
    for members in by_layer.into_values() {
        let tree = Tree::new(|i| shapes[i].rect, members.clone());
        for at in members {
            let a = &shapes[at];
            tree.meeting(&a.rect, |other| {
                if other > at {
                    let b = &shapes[other];
                    let intersection = [
                        a.rect[0].max(b.rect[0]),
                        a.rect[1].max(b.rect[1]),
                        a.rect[2].min(b.rect[2]),
                        a.rect[3].min(b.rect[3]),
                    ];
                    visit(a, b, intersection);
                }
            });
        }
    }
}

fn join_contact(sets: &mut Sets, a: &Drawn, b: &Drawn, [x1, y1, x2, y2]: Rect) {
    if x1 < x2 || y1 < y2 {
        sets.join(a.node, b.node);
    }
}

/// Join all same-layer contacts in a drawing that contains a single net.
fn join_single_net(shapes: &[Drawn], sets: &mut Sets) {
    contacts(shapes, |a, b, r| join_contact(sets, a, b, r));
}

struct MetalDrawing<'a> {
    builder: Builder<'a>,
    nets: Vec<Judged<'a>>,
}

fn draw_metal<'a>(
    design: &'a Design,
    technology: &'a Technology,
    stack: Option<&'a Stack>,
    limit: usize,
    bare_ends: bool,
    for_placement: bool,
) -> Result<MetalDrawing<'a>, (&'a str, Unbuilt)> {
    let mut builder = Builder::new(design, technology, stack, limit, bare_ends);
    builder.allow_abstract_pins = for_placement;
    let mut nets = Vec::new();
    for (at, physical) in design.physical_nets().into_iter().enumerate() {
        let mut net = Judged {
            name: physical.name,
            supply: physical.is_supply(),
            ..Judged::default()
        };
        builder.connections(at, &mut net, &physical, |_, _| false);
        let unrouted = builder.log.len();
        builder.wiring(at, &mut net, &physical);
        // A wire that lies exactly on a pin's shape is routed metal too.
        net.routed = builder.log[unrouted..].to_vec();
        if for_placement {
            // A design need not state `USE` on the net of its supply pins.
            net.supply |= net.terminals.iter().any(|t| builder.is_supply_pin(t.pin));
            if let Some(finding) = net.unbuilt.pop() {
                return Err((physical.name, (finding.code, finding.message)));
            }
        }
        nets.push(net);
        if builder.shapes.len() > MAX_SHAPES {
            return Err((
                physical.name,
                (
                    "shape_limit",
                    format!("the design has more than {MAX_SHAPES} shapes, so none are judged"),
                ),
            ));
        }
    }
    if for_placement {
        draw_unused(&mut builder, &mut nets)
            .map_err(|(component, finding)| (component, (finding.code, finding.message)))?;
    }
    Ok(MetalDrawing { builder, nets })
}

/// Draws every component pin that no net connects. Its metal is as real as
/// any other: a net that touches it gains whatever drives or loads it.
fn draw_unused<'a>(
    builder: &mut Builder<'a>,
    nets: &mut Vec<Judged<'a>>,
) -> Result<(), (&'a str, Finding)> {
    let connected: BTreeSet<(&str, &str)> = nets
        .iter()
        .flat_map(|net| &net.terminals)
        .filter_map(|terminal| match terminal.pin {
            PinName::Component(component, pin) => Some((component, pin)),
            PinName::Top(_) => None,
        })
        .collect();
    let design = builder.design;
    for component in &design.components {
        let Some(&macro_) = builder.macros.get(component.model.as_str()) else {
            continue;
        };
        for pin in &macro_.pins {
            let name = component.name.as_str();
            if connected.contains(&(name, pin.name.as_str())) {
                continue;
            }
            let mut net = Judged {
                name,
                supply: matches!(pin.purpose, PinUse::Power | PinUse::Ground),
                unused: Some(pin.name.as_str()),
                ..Judged::default()
            };
            if let Err(why) = builder.component_pin(nets.len(), &mut net, name, &pin.name) {
                builder.unbuilt(&mut net, name, why);
            }
            if let Some(finding) = net.unbuilt.pop() {
                return Err((name, finding));
            }
            nets.push(net);
            if builder.shapes.len() > MAX_SHAPES {
                return Err((
                    name,
                    Finding::new(
                        Status::Unverified,
                        "shape_limit",
                        name,
                        format!("the design has more than {MAX_SHAPES} shapes"),
                    ),
                ));
            }
        }
    }
    Ok(())
}

fn draw<'a>(
    design: &'a Design,
    technology: &'a Technology,
    stack: Option<&'a Stack>,
    limit: usize,
    bare_ends: bool,
) -> Result<Drawing<'a>, Unbuilt> {
    let MetalDrawing { builder, nets } =
        draw_metal(design, technology, stack, limit, bare_ends, false).map_err(|(_, why)| why)?;
    let Builder {
        mut sets, shapes, ..
    } = builder;
    let mut shorts = vec![BTreeMap::new(); nets.len()];
    contacts(&shapes, |a, b, rect| {
        if a.net == b.net {
            join_contact(&mut sets, a, b, rect);
        } else {
            let contact = (a.layer, rect);
            for (net, partner) in [(a.net, b.net), (b.net, a.net)] {
                let known = shorts[net].entry(partner).or_insert(contact);
                *known = (*known).min(contact);
            }
        }
    });
    let metal = as_metal(&shapes, &nets);
    Ok(Drawing {
        nets,
        sets,
        shorts,
        shapes: shapes.len(),
        metal,
    })
}

pub(crate) enum PlacementError {
    Unverified { net: String, reason: String },
    Short { net: String, other_net: String },
    Open { net: String },
}

/// The net or unconnected signal pin a shape belongs to. An unconnected
/// supply pin names nothing: it only conducts.
fn electrical_name<'a>(net: &Judged<'a>) -> Option<(&'a str, Option<&'a str>)> {
    (net.unused.is_none() || !net.supply).then_some((net.name, net.unused))
}

fn spelled((name, unused): (&str, Option<&str>)) -> String {
    match unused {
        Some(pin) => format!("{name}/{pin}"),
        None => name.to_owned(),
    }
}

fn short_between(first: (&str, Option<&str>), second: (&str, Option<&str>)) -> PlacementError {
    let mut names = [spelled(first), spelled(second)];
    names.sort_unstable();
    let [net, other_net] = names;
    PlacementError::Short { net, other_net }
}

/// Every shape that touches another conducts to it, whatever nets the two
/// are drawn for.
fn conductors(drawing: &MetalDrawing) -> Sets {
    let mut sets = drawing.builder.sets.clone();
    contacts(&drawing.builder.shapes, |a, b, rect| {
        if a.net == b.net {
            join_contact(&mut sets, a, b, rect);
        } else {
            sets.join(a.node, b.node);
        }
    });
    sets
}

/// A conductor of `after` must not reach two names that `before` kept
/// electrically apart, even by way of pins no net connects.
fn new_bridge(before: &MetalDrawing, after: &MetalDrawing) -> Option<PlacementError> {
    let mut old = conductors(before);
    // All the metal of one name is one electrical node.
    let mut names = HashMap::new();
    for shape in &before.builder.shapes {
        if let Some(name) = electrical_name(&before.nets[shape.net]) {
            let node = *names.entry(name).or_insert(shape.node);
            old.join(node, shape.node);
        }
    }
    let mut new = conductors(after);
    let mut reached = HashMap::new();
    for shape in &after.builder.shapes {
        let Some(name) = electrical_name(&after.nets[shape.net]) else {
            continue;
        };
        // A name `before` did not draw stands apart from every other.
        let class = names.get(&name).map(|&node| old.find(node));
        let root = new.find(shape.node);
        let &mut (first, known) = reached.entry(root).or_insert((name, class));
        if first != name && (class.is_none() || class != known) {
            return Some(short_between(first, name));
        }
    }
    None
}

/// Joins each net's metal, and whatever a pin no net connects carries: a
/// rail can be the only path between two parts of a net.
fn join_through_unused(drawing: &mut MetalDrawing) {
    let MetalDrawing { builder, nets } = drawing;
    let sets = &mut builder.sets;
    contacts(&builder.shapes, |a, b, rect| {
        if a.net == b.net || nets[a.net].unused.is_some() || nets[b.net].unused.is_some() {
            join_contact(sets, a, b, rect);
        }
    });
}

/// Guard electrical connectivity across a placement edit and clock split.
/// New shorts, direct or through pins no net connects, splits of existing
/// connected groups and new supply pins off a routed or connected supply are
/// errors. A design can be partially wired before and after the edit.
pub(crate) fn verify_placement_connectivity(
    before: &Design,
    after: &Design,
    technology: &Technology,
    clock: &str,
) -> Result<(), PlacementError> {
    let draw = |design| {
        draw_metal(design, technology, None, 1, false, true).map_err(|(net, (_, reason))| {
            PlacementError::Unverified {
                net: net.to_owned(),
                reason,
            }
        })
    };
    let mut before = draw(before)?;
    let mut after = draw(after)?;

    let old_nets: HashMap<_, _> = before
        .nets
        .iter()
        .enumerate()
        .map(|(i, n)| ((n.name, n.unused), i))
        .collect();
    let existed = |shape: &Drawn| {
        let net = &after.nets[shape.net];
        old_nets.get(&(net.name, net.unused)).is_some_and(|&net| {
            before
                .builder
                .seen
                .contains_key(&(net, shape.layer, shape.rect))
        })
    };
    let mut short = None;
    contacts(&after.builder.shapes, |a, b, _| {
        if a.net != b.net && short.is_none() && !(existed(a) && existed(b)) {
            let (first, second) = (&after.nets[a.net], &after.nets[b.net]);
            // Abutting supply rails that no net connects are how a row is
            // built. Two signal pins stay apart even with no net on either:
            // they may both be drivers.
            let harmless = match (first.unused, second.unused) {
                (Some(_), Some(_)) => first.supply || second.supply,
                (Some(_), None) => first.supply && second.supply,
                (None, Some(_)) => first.supply && second.supply,
                (None, None) => false,
            };
            if harmless {
                return;
            }
            short = Some(short_between(
                (first.name, first.unused),
                (second.name, second.unused),
            ));
        }
    });
    if let Some(short) = short.or_else(|| new_bridge(&before, &after)) {
        return Err(short);
    }

    join_through_unused(&mut before);
    join_through_unused(&mut after);
    // Compare the partitions by typed endpoint and port: a partial net may
    // already have several groups, each of which must stay connected.
    let mut new_roots = HashMap::new();
    for net in &after.nets {
        for terminal in &net.terminals {
            let root = after.builder.sets.find(terminal.node);
            new_roots.insert((net.name, terminal.pin, terminal.port), root);
        }
    }
    let mut groups = HashMap::new();
    for net in before.nets.iter().filter(|net| net.name != clock) {
        for terminal in &net.terminals {
            let old_root = before.builder.sets.find(terminal.node);
            let new_root = new_roots
                .get(&(net.name, terminal.pin, terminal.port))
                .copied();
            // Keyed by net: a floating rail may already join two of them. A
            // pin no net connects is a name of its own beside the other pins
            // of its instance, which only abutment may have joined it to.
            let group = groups
                .entry((net.name, net.unused, old_root))
                .or_insert(new_root);
            if new_root.is_none() || *group != new_root {
                return Err(PlacementError::Open {
                    net: net.name.to_owned(),
                });
            }
        }
    }
    // Every pin the edit adds to a supply must reach its reference metal: the
    // one group its terminals formed, by route or abutment, else any of its
    // routes. A supply with neither has no grid to join. Wells are not routed.
    for net in after
        .nets
        .iter()
        .filter(|net| net.supply && net.unused.is_none())
    {
        let Some(&at) = old_nets.get(&(net.name, None)) else {
            continue;
        };
        let old: Vec<_> = before.nets[at]
            .terminals
            .iter()
            .filter(|terminal| !terminal.well_only)
            .collect();
        let roots: BTreeSet<_> = old
            .iter()
            .map(|terminal| before.builder.sets.find(terminal.node))
            .collect();
        let routed = !net.routed.is_empty();
        let grouped = roots.len() == 1 && (old.len() > 1 || routed);
        if !grouped && !routed {
            continue;
        }
        let known: BTreeSet<_> = old.iter().map(|t| (t.pin, t.port)).collect();
        let reference: Vec<usize> = if grouped {
            net.terminals
                .iter()
                .filter(|t| known.contains(&(t.pin, t.port)))
                .map(|t| t.node)
                .collect()
        } else {
            net.routed.clone()
        };
        let grid: BTreeSet<_> = reference
            .into_iter()
            .map(|node| after.builder.sets.find(node))
            .collect();
        for terminal in net.terminals.iter().filter(|t| !t.well_only) {
            if !known.contains(&(terminal.pin, terminal.port))
                && !grid.contains(&after.builder.sets.find(terminal.node))
            {
                return Err(PlacementError::Open {
                    net: net.name.to_owned(),
                });
            }
        }
    }
    Ok(())
}

/// The `def_geometry` check of the signal nets and that of the supply nets.
pub(crate) fn def_geometry(
    design: &Design,
    technology: &Technology,
    stack: Option<&Stack>,
    limit: usize,
) -> (Part, Part) {
    let mut signal = Part::new("def_geometry", limit);
    let mut supply = Part::new("def_geometry", limit);
    let failed = |signal: &mut Part, supply: &mut Part, (code, message): Unbuilt| {
        for part in [signal, supply] {
            part.add(Finding::new(
                Status::Unverified,
                code,
                "submission_def",
                message.clone(),
            ));
        }
    };
    let Some(scale) = design.scale else {
        let why = (
            "units_missing",
            "the submitted DEF declares no UNITS".to_owned(),
        );
        failed(&mut signal, &mut supply, why);
        return (signal, supply);
    };
    let denominator = 2 * i128::from(scale.dbu_per_micron());
    let mut drawing = match draw(design, technology, stack, limit, false) {
        Ok(drawing) => drawing,
        Err(why) => {
            failed(&mut signal, &mut supply, why);
            return (signal, supply);
        }
    };
    // Under `NOWIREEXTENSIONATPIN` a regular wire may end at its point. The
    // statement's value is not kept, so a net is judged with and without the
    // default extension and left unverified where the two differ.
    let mut bare = technology
        .omitted
        .kinds()
        .iter()
        .any(|omission| omission.keyword == "NOWIREEXTENSIONATPIN")
        .then(|| draw(design, technology, stack, limit, true))
        .and_then(Result::ok);
    let minimum = |layer: usize| match &technology.layers[layer].kind {
        LayerKind::Routing(routing) => routing
            .min_area
            .map(|least| area::required(least, technology.scale, scale)),
        _ => None,
    };
    let found = area::small_islands(&drawing.metal, minimum);
    // The bare-end metal lies within the extended, so a piece found there is
    // under area under both readings. A bare piece within none of them passes
    // only if its wire is extended.
    let doubtful_area: BTreeSet<usize> = bare
        .as_ref()
        .map(|bare| area::small_islands(&bare.metal, minimum))
        .unwrap_or_default()
        .into_iter()
        .filter(|piece| {
            !found.iter().any(|whole| {
                (whole.net, whole.layer) == (piece.net, piece.layer)
                    && whole.bbox[0] <= piece.bbox[0]
                    && whole.bbox[1] <= piece.bbox[1]
                    && whole.bbox[2] >= piece.bbox[2]
                    && whole.bbox[3] >= piece.bbox[3]
            })
        })
        .map(|piece| piece.net)
        .collect();
    let mut small = found.into_iter().peekable();
    for at in 0..drawing.nets.len() {
        let (apart, rest, wells) = drawing.apart(at);
        let doubtful = bare.as_mut().is_some_and(|bare| {
            drawing.nets[at].regular_wiring
                && (bare.open(at) != !apart.is_empty()
                    || !bare.shorts[at].keys().eq(drawing.shorts[at].keys()))
        });
        let net = &drawing.nets[at];
        let part = if net.supply { &mut supply } else { &mut signal };
        part.count("nets", 1);
        if net.well_pins > 0 {
            part.count("well_pins_set_aside", net.well_pins);
        }
        for finding in &net.unbuilt {
            part.add(finding.clone());
        }
        part.omit(Status::Unverified, net.unbuilt_beyond);
        while let Some(island) = small.next_if(|island| island.net == at) {
            let [x0, y0, x1, y1] = island.bbox.map(|edge| microns(edge, denominator));
            let square = denominator * denominator;
            // Metal that was not built could make up the area.
            let status = if net.unbuilt.is_empty() {
                Status::Fail
            } else {
                Status::Unverified
            };
            part.count("under_area", 1);
            part.add(Finding::new(
                status,
                "min_area",
                net.name,
                format!(
                    "metal on {} in ( {x0} {y0} ) ( {x1} {y1} ) covers {} um2, below the \
                     minimum of {} um2",
                    technology.layers[island.layer].name,
                    microns(island.area, square),
                    microns(island.required, square)
                ),
            ));
        }
        if doubtful || (net.regular_wiring && doubtful_area.contains(&at)) {
            part.add(Finding::new(
                Status::Unverified,
                "wire_extension_at_pin",
                net.name,
                "the LEF states NOWIREEXTENSIONATPIN and the net's result depends on a wire's end extension",
            ));
        }
        if doubtful {
            continue;
        }
        // Metal that was not built could join an open net.
        let incomplete = !net.unbuilt.is_empty();
        if !apart.is_empty() && !incomplete {
            let status = if wells {
                Status::Unverified
            } else {
                Status::Fail
            };
            part.count("open", 1);
            part.add(Finding::new(
                status,
                if wells { "well_unjudged" } else { "net_open" },
                net.name,
                format!(
                    "the DEF's metal leaves {} apart from the net's other {rest} terminal(s)",
                    joined(&apart)
                ),
            ));
        }
        // What was built does touch, whatever else was not.
        let others = &drawing.shorts[at];
        if !others.is_empty() {
            let mut named: Vec<String> = others
                .iter()
                .take(SHORTS_NAMED)
                .map(|(other, (layer, r))| {
                    format!(
                        "{} (on {} at {} {})",
                        drawing.nets[*other].name,
                        technology.layers[*layer].name,
                        microns(r[0], denominator),
                        microns(r[1], denominator)
                    )
                })
                .collect();
            if others.len() > SHORTS_NAMED {
                named.push(format!("{} more", others.len() - SHORTS_NAMED));
            }
            part.count("shorted", 1);
            part.add(Finding::new(
                Status::Fail,
                if net.supply {
                    "power_net_short"
                } else {
                    "net_short"
                },
                net.name,
                format!("the DEF's metal touches {}", named.join(", ")),
            ));
        }
    }
    signal.detail("shapes_drawn", &drawing.shapes.to_string());
    (signal, supply)
}

#[cfg(test)]
mod tests {
    use super::Sets;

    #[test]
    fn the_smallest_node_represents_its_set() {
        let mut sets = Sets::singletons(5);
        sets.join(4, 3);
        sets.join(3, 1);
        sets.join(4, 1);
        let roots: Vec<usize> = (0..5).map(|at| sets.find(at)).collect();
        assert_eq!(roots, [0, 1, 2, 1, 1]);
        assert_eq!(sets.add(), 5);
        sets.join(5, 0);
        assert_eq!(sets.find(5), 0);
    }
}
