//! Pin geometry: LEF to DEF units, the eight DEF orientations and the
//! representative point of a logical pin.
//!
//! Sources: LEF/DEF 5.8 Language Reference, DEF syntax, "Orientation" and
//! the `COMPONENTS` and `PINS` placement statements; LEF syntax, `MACRO`
//! `ORIGIN`, `SIZE`, `PIN` and `PORT`. The conventions below are checked
//! against OpenROAD as a black-box oracle in `tests/metrics.rs`.
use super::groups::{classify, Membership};
use super::steiner;
use super::{
    Code, Collector, GroupSplit, HalfDbu, MetricDiagnostic, NetMetrics, Operations, Wirelength,
};
use crate::def::{Connection, Design, Orientation, Pin, PinShape, Placement, Position};
use crate::geometry::DbuScale;
use crate::lef::{Macro, Shape, Technology};
use std::collections::{HashMap, HashSet};
use std::ops::ControlFlow;

/// The oriented footprint of a macro of `size` (width, height) placed with
/// its lower left corner at `location`: the oriented box starts there.
pub(crate) fn footprint(
    location: (i64, i64),
    orientation: Orientation,
    size: (i128, i128),
) -> [(i128, i128); 2] {
    let (x, y) = (i128::from(location.0), i128::from(location.1));
    let (w, h) = if orientation.swaps_axes() {
        (size.1, size.0)
    } else {
        size
    };
    [(x, y), (x + w, y + h)]
}

/// An axis-aligned region in DEF DBU.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Region {
    low: (i128, i128),
    high: (i128, i128),
}

impl Region {
    fn include(&mut self, x: i128, y: i128) {
        self.low = (self.low.0.min(x), self.low.1.min(y));
        self.high = (self.high.0.max(x), self.high.1.max(y));
    }

    /// The region spanned by the points, if there are any.
    fn of_points(mut points: impl Iterator<Item = (i128, i128)>) -> Option<Self> {
        let (x, y) = points.next()?;
        let mut this = Self {
            low: (x, y),
            high: (x, y),
        };
        for (x, y) in points {
            this.include(x, y);
        }
        Some(this)
    }

    /// The same region after `orientation` about the origin.
    fn rotated(self, orientation: Orientation) -> Self {
        let (a, b) = orientation.rotate(self.low.0, self.low.1);
        let (c, d) = orientation.rotate(self.high.0, self.high.1);
        Self {
            low: (a.min(c), b.min(d)),
            high: (a.max(c), b.max(d)),
        }
    }

    /// The region moved by `offset`.
    fn moved(self, offset: (i128, i128)) -> Self {
        Self {
            low: (self.low.0 + offset.0, self.low.1 + offset.1),
            high: (self.high.0 + offset.0, self.high.1 + offset.1),
        }
    }
}

/// A macro's geometry in DEF DBU.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MacroGeometry<'a> {
    pub size: (i128, i128),
    /// `ORIGIN`: where the LEF coordinate origin lies within the `SIZE` box.
    origin: (i128, i128),
    /// Per pin that has shapes, the region of every shape of every port, in
    /// DEF coordinates.
    pins: HashMap<&'a str, Region>,
    /// The name of every pin the macro declares, those without shapes too.
    declared: Vec<&'a str>,
}

impl<'a> MacroGeometry<'a> {
    /// Twice the representative point of pin `pin` on a component at `position`.
    pub fn pin_center(&self, pin: &str, position: Position) -> Result<(i128, i128), Code> {
        let region = self.pins.get(pin).ok_or(Code::UnknownPin)?;
        let center = |low: i128, high: i128, origin: i128| {
            low.checked_add(origin)?
                .checked_add(high.checked_add(origin)?)
        };
        let x = center(region.low.0, region.high.0, self.origin.0).ok_or(Code::Overflow)?;
        let y = center(region.low.1, region.high.1, self.origin.1).ok_or(Code::Overflow)?;
        let orientation = position.orientation;
        let (x, y) = if orientation.swaps_axes() {
            (y, x)
        } else {
            (x, y)
        };
        let (sign_x, sign_y) = orientation.rotate(1, 1);
        let (ax, ay) = orientation.anchor(self.size);
        let translate = |location: i64, anchor: i128, offset: i128, sign| {
            let shift = i128::from(location).checked_add(anchor)?.checked_mul(2)?;
            if sign == 1 {
                shift.checked_add(offset)
            } else {
                shift.checked_sub(offset)
            }
        };
        Ok((
            translate(position.location.0, ax, x, sign_x).ok_or(Code::Overflow)?,
            translate(position.location.1, ay, y, sign_y).ok_or(Code::Overflow)?,
        ))
    }

    /// Whether the pin has any port geometry to score.
    pub fn has_pin_geometry(&self, pin: &str) -> bool {
        self.pins.contains_key(pin)
    }

    /// Whether the macro declares a pin of this name.
    pub fn declares(&self, pin: &str) -> bool {
        self.declared.contains(&pin)
    }
}

/// Converts LEF database units into DEF database units, exactly.
pub(crate) struct Scale {
    lef: DbuScale,
    def: DbuScale,
}

impl Scale {
    pub fn new(def: DbuScale, lef: DbuScale) -> Self {
        Self { lef, def }
    }

    fn convert(&self, value: i64, subject: &str) -> Result<i128, MetricDiagnostic> {
        self.lef
            .convert_to(self.def, i128::from(value))
            .ok_or_else(|| {
                MetricDiagnostic::new(
                    Code::InexactScaleConversion,
                    subject.to_owned(),
                    format!(
                        "{value} LEF DBU has no exact value at {} LEF and {} DEF DBU per micron",
                        self.lef.dbu_per_micron(),
                        self.def.dbu_per_micron()
                    ),
                )
            })
    }

    /// The geometry of `macro_`, or the first value that does not convert.
    pub(crate) fn macro_geometry<'a>(
        &self,
        macro_: &'a Macro,
    ) -> Result<MacroGeometry<'a>, MetricDiagnostic> {
        let name = macro_.name.as_str();
        let origin = (
            self.convert(macro_.origin.0, name)?,
            self.convert(macro_.origin.1, name)?,
        );
        let (width, height) = match macro_.size {
            Some(size) => size,
            None => {
                return Err(MetricDiagnostic::new(
                    Code::MacroWithoutSize,
                    name.to_owned(),
                    "the macro declares no SIZE",
                ))
            }
        };
        let size = (self.convert(width, name)?, self.convert(height, name)?);
        let mut pins = HashMap::new();
        for pin in &macro_.pins {
            let subject = format!("{name}.{pin_name}", pin_name = pin.name);
            let mut region: Option<Region> = None;
            for (x, y) in pin
                .ports
                .iter()
                .flat_map(|port| &port.geometry)
                .flat_map(|layer| &layer.shapes)
                .flat_map(vertices)
            {
                let (x, y) = (self.convert(x, &subject)?, self.convert(y, &subject)?);
                region = Some(match region {
                    None => Region {
                        low: (x, y),
                        high: (x, y),
                    },
                    Some(mut that) => {
                        that.include(x, y);
                        that
                    }
                });
            }
            if let Some(region) = region {
                pins.insert(pin.name.as_str(), region);
            }
        }
        let declared = macro_.pins.iter().map(|pin| pin.name.as_str()).collect();
        Ok(MacroGeometry {
            size,
            origin,
            pins,
            declared,
        })
    }
}

/// The vertices of a LEF shape, in LEF DBU.
fn vertices(shape: &Shape) -> impl Iterator<Item = (i64, i64)> {
    let corners: Vec<_> = match shape {
        Shape::Rect(first, second) => vec![*first, *second],
        Shape::Polygon(points) => points.clone(),
    };
    corners.into_iter()
}

/// The macros a design instantiates, converted to DEF DBU, and the models
/// whose defect is already reported.
#[derive(Debug, Default)]
pub(crate) struct Library<'a> {
    pub macros: HashMap<&'a str, MacroGeometry<'a>>,
    reported: HashSet<&'a str>,
}

impl<'a> Library<'a> {
    /// Converts every macro the design's components name, in name order.
    pub fn build(
        design: &'a Design,
        technology: &'a Technology,
        scale: &Scale,
        collector: &mut Collector,
    ) -> Self {
        let source_macros = technology.macro_index();
        let mut models: Vec<&'a str> = design
            .components
            .iter()
            .map(|component| component.model.as_str())
            .collect();
        models.sort_unstable();
        models.dedup();
        let mut this = Self::default();
        for model in models {
            let geometry = match source_macros.get(model) {
                Some(Some(macro_)) => scale.macro_geometry(macro_),
                Some(None) => Err(MetricDiagnostic::new(
                    Code::DuplicateMacro,
                    model.to_owned(),
                    "the LEF library declares multiple macros of this name",
                )),
                None => Err(MetricDiagnostic::new(
                    Code::UnknownMacro,
                    model.to_owned(),
                    "the LEF library declares no macro of this name",
                )),
            };
            match geometry {
                Ok(geometry) => {
                    this.macros.insert(model, geometry);
                }
                Err(diagnostic) => {
                    collector.record(diagnostic);
                    this.reported.insert(model);
                }
            }
        }
        this
    }
}

/// An index from name to the record of that name; a repeated name is reported.
pub(crate) fn by_name<'a>(
    names: impl IntoIterator<Item = &'a str>,
    code: Code,
    collector: &mut Collector,
) -> HashMap<&'a str, usize> {
    let mut index = HashMap::new();
    for (position, name) in names.into_iter().enumerate() {
        if index.insert(name, position).is_some() {
            collector.push(
                code,
                name,
                "two records share this name, so connections to it are ambiguous",
            );
        }
    }
    index
}

/// The box of a top-level pin in DEF DBU, as `[x_low, y_low, x_high, y_high]`:
/// the union of its port shapes, each about its own placement. Shared with the
/// sibling `ariadne-wasm` crate; not part of the stable API.
#[doc(hidden)]
pub fn pin_bounds(pin: &Pin) -> Result<[i128; 4], &'static str> {
    let mut union: Option<Region> = None;
    for port in &pin.ports {
        let position = match port.placement {
            Placement::Unplaced => return Err("a port of this pin is not placed"),
            Placement::Placed(position)
            | Placement::Fixed(position)
            | Placement::Cover(position) => position,
        };
        let points = port.shapes.iter().flat_map(|shape| {
            let corners: Vec<_> = match shape {
                PinShape::Rect { corners, .. } => corners.to_vec(),
                PinShape::Polygon { points, .. } => points.clone(),
            };
            corners
                .into_iter()
                .map(|(x, y)| (i128::from(x), i128::from(y)))
        });
        let region = Region::of_points(points).ok_or("a port of this pin has no shape")?;
        let region = region.rotated(position.orientation).moved((
            i128::from(position.location.0),
            i128::from(position.location.1),
        ));
        union = Some(match union {
            None => region,
            Some(mut that) => {
                that.include(region.low.0, region.low.1);
                that.include(region.high.0, region.high.1);
                that
            }
        });
    }
    union
        .map(|region| [region.low.0, region.low.1, region.high.0, region.high.1])
        .ok_or("the pin has no port geometry")
}

/// Twice the representative point of a top-level pin: the center of its box.
fn pin_center(pin: &Pin) -> Result<(i128, i128), &'static str> {
    let [x_low, y_low, x_high, y_high] = pin_bounds(pin)?;
    Ok((x_low + x_high, y_low + y_high))
}

/// A defect of one endpoint of net `net`: collected, and stopping the
/// measurement of that net.
fn endpoint_defect(
    collector: &mut Collector,
    net: &str,
    code: Code,
    message: String,
) -> ControlFlow<(), (i128, i128)> {
    collector.push(code, format!("net {net}"), message);
    ControlFlow::Break(())
}

/// Twice the representative point of pin `pin` of `component`, or a break.
fn component_endpoint(
    component: &crate::def::Component,
    pin: &str,
    library: &Library<'_>,
    net: &str,
    collector: &mut Collector,
) -> ControlFlow<(), (i128, i128)> {
    let position = match component.placement {
        Placement::Unplaced => {
            return endpoint_defect(
                collector,
                net,
                Code::UnplacedComponent,
                format!("({} {pin}): the component is not placed", component.name),
            )
        }
        Placement::Placed(position) | Placement::Fixed(position) | Placement::Cover(position) => {
            position
        }
    };
    let Some(macro_) = library.macros.get(component.model.as_str()) else {
        return ControlFlow::Break(()); // Already reported with the macro.
    };
    match macro_.pin_center(pin, position) {
        Ok(center) => ControlFlow::Continue(center),
        Err(Code::Overflow) => endpoint_defect(
            collector,
            net,
            Code::Overflow,
            format!(
                "({} {pin}): pin center exceeds the half-DBU range",
                component.name
            ),
        ),
        Err(_) => endpoint_defect(
            collector,
            net,
            Code::UnknownPin,
            format!(
                "({} {pin}): the macro {} has no geometry for this pin",
                component.name, component.model
            ),
        ),
    }
}

/// Twice the representative point of one endpoint of a net that a connection
/// names outright, or a break.
fn endpoint(
    connection: &Connection,
    design: &Design,
    library: &Library<'_>,
    components: &HashMap<&str, usize>,
    pins: &HashMap<&str, usize>,
    net: &str,
    collector: &mut Collector,
) -> ControlFlow<(), (i128, i128)> {
    match connection {
        Connection::Component { component, pin } => {
            let Some(index) = components.get(component.as_str()) else {
                return endpoint_defect(
                    collector,
                    net,
                    Code::UnknownComponent,
                    format!("({component} {pin}): no component of this name"),
                );
            };
            component_endpoint(&design.components[*index], pin, library, net, collector)
        }
        Connection::Pin(name) => {
            let Some(index) = pins.get(name.as_str()) else {
                return endpoint_defect(
                    collector,
                    net,
                    Code::UnknownTopLevelPin,
                    format!("(PIN {name}): no top-level pin of this name"),
                );
            };
            match pin_center(&design.pins[*index]) {
                Ok(center) => ControlFlow::Continue(center),
                Err(reason) => endpoint_defect(
                    collector,
                    net,
                    Code::PinPortUnplaced,
                    format!("(PIN {name}): {reason}"),
                ),
            }
        }
    }
}

/// Per regular net, the bounding box, HPWL and Steiner estimate of its
/// endpoints, which are held as twice their coordinates throughout. A
/// `( * pin )` connection is one endpoint for each component it stands for.
/// Each net is also classed against `membership`; see [`super::groups`].
pub(crate) fn wirelength(
    design: &Design,
    library: &Library<'_>,
    components: &HashMap<&str, usize>,
    pins: &HashMap<&str, usize>,
    membership: &Membership<'_>,
    collector: &mut Collector,
    operations: &mut Operations,
) -> Wirelength {
    let mut nets = Vec::with_capacity(design.nets.len());
    let mut total = 0_i128;
    let mut total_steiner = 0_i128;
    let mut by_class = GroupSplit::default();
    let mut points = Vec::new();
    let mut classes = Vec::new();
    for net in &design.nets {
        let mut low = (i128::MAX, i128::MAX);
        let mut high = (i128::MIN, i128::MIN);
        points.clear();
        classes.clear();
        let mut endpoints = 0;
        let mut include = |x: i128, y: i128| {
            low = (low.0.min(x), low.1.min(y));
            high = (high.0.max(x), high.1.max(y));
            points.push((x, y));
        };
        for connection in &net.connections {
            if let Some(pin) = connection.wildcard_pin() {
                let declares = |component: &crate::def::Component, pin: &str| {
                    library
                        .macros
                        .get(component.model.as_str())
                        .is_some_and(|macro_| macro_.declares(pin))
                };
                let Some(found) = design.wildcard_components(pin, declares) else {
                    collector.push(
                        Code::UnknownPin,
                        format!("net {}", net.name),
                        format!("(* {pin}): no component of the design has this pin"),
                    );
                    continue;
                };
                endpoints += found.len();
                for component in found {
                    if let ControlFlow::Continue((x, y)) =
                        component_endpoint(component, pin, library, &net.name, collector)
                    {
                        include(x, y);
                        classes.push(Some(
                            membership
                                .get(component.name.as_str())
                                .map_or(&[] as &[usize], Vec::as_slice),
                        ));
                    }
                }
                continue;
            }
            endpoints += 1;
            if let ControlFlow::Continue((x, y)) = endpoint(
                connection, design, library, components, pins, &net.name, collector,
            ) {
                include(x, y);
                classes.push(match connection {
                    Connection::Component { component, .. } => Some(
                        membership
                            .get(component.as_str())
                            .map_or(&[] as &[usize], Vec::as_slice),
                    ),
                    Connection::Pin(_) => None,
                });
            }
        }
        let class = classify(&classes);
        by_class.nets[class.index()] += 1;
        let bbox = (!points.is_empty()).then_some([
            HalfDbu(low.0),
            HalfDbu(low.1),
            HalfDbu(high.0),
            HalfDbu(high.1),
        ]);
        let hpwl = match bbox {
            Some([x0, y0, x1, y1]) => HalfDbu(x1.0 - x0.0 + y1.0 - y0.0),
            None => HalfDbu(0),
        };
        total += hpwl.0;
        by_class.hpwl[class.index()].0 += hpwl.0;
        let (steiner, steiner_method) = match steiner::tree(&points) {
            Ok(tree) => {
                operations.steiner_steps += u128::from(tree.steps);
                (HalfDbu(tree.length), tree.method)
            }
            Err(error) => {
                collector.push(
                    Code::Overflow,
                    format!("net {}", net.name),
                    error.to_string(),
                );
                (HalfDbu(0), steiner::Method::Exact)
            }
        };
        total_steiner += steiner.0;
        nets.push(NetMetrics {
            name: net.name.clone(),
            pins: endpoints,
            hpwl,
            class,
            steiner,
            steiner_method,
            bbox,
        });
    }
    Wirelength {
        total: HalfDbu(total),
        total_steiner: HalfDbu(total_steiner),
        by_class,
        nets,
    }
}
