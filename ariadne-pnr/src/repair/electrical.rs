//! The electrical model of a placed design: where the pins of a net are,
//! which of them drive it, and the wire a net needs. The documentation of
//! [`super`] gives the units and the load model.
use super::{RepairError, RepairOptions};
use crate::check::{placement_metal, slabs};
use crate::def::PinDirection as PortDirection;
use crate::def::Use;
use crate::def::{Connection, Design, Placement, Position};
use crate::geometry::DbuScale;
use crate::lef::{LayerKind, Macro, PinDirection, PinUse, Shape, Technology};
use crate::legalize::{LegalizeError, Legalized};
use crate::metrics::geometry::Library;
use crate::metrics::steiner::{self, SteinerError};
use crate::metrics::{geometry::Scale, macro_library, pin_bounds};
use crate::route::inputs::end_reach;
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};

/// Which pin of the design an endpoint is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Pin {
    /// A pin of an instance: the instance, its cell and the pin.
    Component {
        instance: String,
        cell: String,
        pin: String,
    },
    /// A top-level port.
    Port(String),
}

/// A signal terminal as seen from inside its net.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum EndpointKind {
    Load,
    Driver,
    TristateDriver,
    Undirected,
}

impl EndpointKind {
    pub(super) fn is_driver(self) -> bool {
        matches!(self, Self::Driver | Self::TristateDriver)
    }
}

/// One endpoint of a net, placed.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Endpoint {
    /// `instance/pin`, or the name of a top-level pin.
    pub spelling: String,
    pub pin: Pin,
    /// Twice the representative point of the pin, in DEF database units.
    pub position: (i128, i128),
    pub kind: EndpointKind,
    /// The declared capacitance of the pin in fF, when it is a load.
    pub capacitance: Option<f64>,
}

impl Endpoint {
    /// Why an ordinary buffer cannot preserve this endpoint's behavior.
    pub(super) fn split_objection(&self) -> Option<String> {
        let reason = match self.kind {
            EndpointKind::TristateDriver => {
                "can go high impedance, which a repeater cannot preserve"
            }
            EndpointKind::Undirected => "may drive the net or load it, so no repeater can split it",
            EndpointKind::Load | EndpointKind::Driver => return None,
        };
        Some(format!("{} {reason}", self.spelling))
    }
}

/// A shape of a placed cell.
struct Metal<'a> {
    /// The pin it belongs to; `None` for an obstruction.
    pin: Option<&'a str>,
    supply: bool,
    layer: &'a str,
    rect: [i128; 4],
}

/// A piece of routed wiring, as rectangles in twice DEF database units.
struct Piece<'a> {
    net: &'a str,
    /// `None` when the layer is not followed: at and after a via.
    layer: Option<&'a str>,
    /// The metal the file states: the width, and past each end the router's
    /// end extension.
    solid: [i128; 4],
    /// Everything it may cover: at least half the width past each end.
    may: [i128; 4],
}

/// Why a change of a cell would disturb routed wiring.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum RoutingObjection {
    LosesSupply,
    Short,
}

/// The wire of every net of `design`.
fn wire_pieces<'a>(
    design: &'a Design,
    technology: &'a Technology,
    lef_scale: DbuScale,
    def_scale: DbuScale,
) -> Vec<Piece<'a>> {
    let mut pieces = Vec::new();
    let records = design
        .nets
        .iter()
        .map(|net| (false, net))
        .chain(design.special_nets.iter().map(|net| (true, net)));
    for (special, net) in records {
        for segment in net.routes.iter().flat_map(|route| &route.segments) {
            let default = || {
                technology
                    .layers
                    .iter()
                    .find(|layer| layer.name == segment.layer)
                    .and_then(|layer| match &layer.kind {
                        LayerKind::Routing(routing) => lef_scale
                            .convert_to(def_scale, i128::from(routing.width))
                            .and_then(|width| i64::try_from(width).ok()),
                        _ => None,
                    })
            };
            let width = segment.width.or_else(default).unwrap_or_default();
            // Half the width in the doubled units.
            let half = i128::from(width);
            let twice = |x: i64, y: i64| (2 * i128::from(x), 2 * i128::from(y));
            let square = |(x, y): (i128, i128)| [x - half, y - half, x + half, y + half];
            let mut layer = Some(segment.layer.as_str());
            let mut push = |layer, solid, may| {
                pieces.push(Piece {
                    net: net.name.as_str(),
                    layer,
                    solid,
                    may,
                });
            };
            for (at, point) in segment.points.iter().enumerate() {
                let (x, y) = point.location;
                for patch in &point.patches {
                    let low = twice(x + patch[0], y + patch[1]);
                    let high = twice(x + patch[2], y + patch[3]);
                    let rect = [low.0, low.1, high.0, high.1];
                    push(None, rect, rect);
                }
                let here = twice(x, y);
                if !point.vias.is_empty() {
                    push(None, square(here), square(here));
                    layer = None;
                }
                let Some(next) = segment.points.get(at + 1) else {
                    if segment.points.len() == 1 {
                        push(layer, square(here), square(here));
                    }
                    continue;
                };
                let there = twice(next.location.0, next.location.1);
                // The rectangle from `here` to `there`, reaching `ahead`
                // past `there` and `behind` past `here`.
                let along = |behind: i128, ahead: i128| {
                    if here.1 == there.1 {
                        let (low, high) = if here.0 <= there.0 {
                            (here.0 - behind, there.0 + ahead)
                        } else {
                            (there.0 - ahead, here.0 + behind)
                        };
                        [low, here.1 - half, high, here.1 + half]
                    } else {
                        let (low, high) = if here.1 <= there.1 {
                            (here.1 - behind, there.1 + ahead)
                        } else {
                            (there.1 - ahead, here.1 + behind)
                        };
                        [here.0 - half, low, here.0 + half, high]
                    }
                };
                let (behind, ahead) = (
                    end_reach(point.outgoing_extension(), width, special, None),
                    end_reach(next.extension, width, special, None),
                );
                let may = along(behind.max(half), ahead.max(half));
                // A diagonal wire is not a rectangle: nothing of it is sure.
                if here.0 == there.0 || here.1 == there.1 {
                    push(layer, along(behind, ahead), may);
                } else {
                    let ends = [square(here), square(there)];
                    let may = [
                        ends[0][0].min(ends[1][0]),
                        ends[0][1].min(ends[1][1]),
                        ends[0][2].max(ends[1][2]),
                        ends[0][3].max(ends[1][3]),
                    ];
                    push(layer, square(here), may);
                }
            }
        }
    }
    pieces
}

/// The wire of a net.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Wire {
    /// The Steiner tree length, in DBU.
    pub length_dbu: f64,
    /// The longest path of the tree from the driver to a load, in DBU.
    pub longest_path_dbu: f64,
}

/// The design's pins in DEF database units, with the directions of LEF and
/// the declared capacitances.
pub(crate) struct Geometry<'a> {
    design: &'a Design,
    library: Library<'a>,
    macros: HashMap<&'a str, Option<&'a Macro>>,
    lef_scale: DbuScale,
    def_scale: DbuScale,
    components: HashMap<&'a str, usize>,
    ports: HashMap<&'a str, usize>,
    pin_capacitance: HashMap<&'a str, HashMap<&'a str, f64>>,
    port_capacitance: HashMap<&'a str, f64>,
    obstacles: Vec<Piece<'a>>,
}

impl<'a> Geometry<'a> {
    /// Converts the macros `design` instantiates.
    pub(crate) fn build(
        design: &'a Design,
        technology: &'a Technology,
        options: &'a RepairOptions,
    ) -> Result<Self, RepairError> {
        let mut geometry = Self::build_pins(design, technology, options)?;
        geometry.obstacles = wire_pieces(design, technology, technology.scale, geometry.def_scale);
        Ok(geometry)
    }

    pub(crate) fn build_pins(
        design: &'a Design,
        technology: &'a Technology,
        options: &'a RepairOptions,
    ) -> Result<Self, RepairError> {
        let def_scale = design
            .scale
            .ok_or(RepairError::Legalize(LegalizeError::MissingUnits))?;
        let library = macro_library(design, technology, def_scale).map_err(RepairError::Library)?;
        let mut components = HashMap::with_capacity(design.components.len());
        for (index, component) in design.components.iter().enumerate() {
            components.entry(component.name.as_str()).or_insert(index);
        }
        let mut ports = HashMap::with_capacity(design.pins.len());
        for (index, pin) in design.pins.iter().enumerate() {
            ports.entry(pin.name.as_str()).or_insert(index);
        }
        let mut pin_capacitance = HashMap::new();
        for ((cell, pin), value) in &options.pin_capacitance_ff {
            pin_capacitance
                .entry(cell.as_str())
                .or_insert_with(HashMap::new)
                .insert(pin.as_str(), *value);
        }
        let port_capacitance = options
            .port_capacitance_ff
            .iter()
            .map(|(name, value)| (name.as_str(), *value))
            .collect();
        Ok(Self {
            design,
            library,
            macros: technology.macro_index(),
            lef_scale: technology.scale,
            def_scale,
            components,
            ports,
            pin_capacitance,
            port_capacitance,
            obstacles: Vec::new(),
        })
    }

    /// Checks placement against drawn DEF metal, including ports and
    /// nondefault routes. A drawing failure makes the edit unverifiable.
    pub(crate) fn with_def_metal(
        mut self,
        technology: &'a Technology,
    ) -> Result<Self, (String, String)> {
        self.obstacles = placement_metal(self.design, technology)?
            .into_iter()
            .map(|metal| Piece {
                net: metal.net,
                layer: Some(metal.layer),
                solid: metal.rect,
                may: metal.rect,
            })
            .collect();
        Ok(self)
    }

    /// How the guidance spells a connection: `instance/pin`, or the name of
    /// a top-level pin.
    pub(super) fn spelling(connection: &Connection) -> String {
        match connection {
            Connection::Component { component, pin } => format!("{component}/{pin}"),
            Connection::Pin(name) => name.clone(),
        }
    }

    /// The supply pins of `cell`: each power or ground pin's name, and
    /// whether it is ground.
    pub(super) fn supplies(&self, cell: &str) -> BTreeSet<(&'a str, bool)> {
        let macro_ = self.macros.get(cell).copied().flatten();
        macro_
            .into_iter()
            .flat_map(|macro_| &macro_.pins)
            .filter_map(|pin| match pin.purpose {
                PinUse::Power => Some((pin.name.as_str(), false)),
                PinUse::Ground => Some((pin.name.as_str(), true)),
                _ => None,
            })
            .collect()
    }

    /// What LEF makes of `pin` of `cell`, a supply pin included, or `None`
    /// when the cell does not declare it.
    pub(super) fn role(&self, cell: &str, pin: &str) -> Option<Role> {
        let macro_ = self.macros.get(cell).copied().flatten()?;
        let declared = macro_.pins.iter().find(|declared| declared.name == pin)?;
        Some(match (declared.purpose, declared.direction) {
            (PinUse::Power, _) => Role::Power,
            (PinUse::Ground, _) => Role::Ground,
            (_, direction) => Role::Signal(direction),
        })
    }

    /// Why `instance` cannot go from the cell and position `before` to
    /// `after` without changing what routed wiring its metal touches:
    /// `before` is `None` for an instance the design does not have yet. A
    /// supply pin must keep every wire of its nets it may have touched, and
    /// no pin or obstruction may come to touch wiring of another net. What
    /// cannot be told counts against the change.
    pub(super) fn routing_objection(
        &self,
        instance: &str,
        before: Option<(&str, Position)>,
        after: (&str, Position),
    ) -> Option<RoutingObjection> {
        if self.obstacles.is_empty() {
            return None;
        }
        let old = before.map_or_else(Vec::new, |(cell, at)| self.metal(cell, at));
        let new = self.metal(after.0, after.1);
        // The shapes of one owner: a pin, or `None` for the obstructions.
        let of = |metal: &[Metal<'a>], owner: Option<&str>| -> Vec<(&'a str, [i128; 4])> {
            metal
                .iter()
                .filter(|shape| shape.pin == owner)
                .map(|shape| (shape.layer, shape.rect))
                .collect()
        };
        let owners: BTreeSet<Option<&str>> =
            old.iter().chain(&new).map(|shape| shape.pin).collect();
        for owner in owners {
            let (was, now) = (of(&old, owner), of(&new, owner));
            if was == now {
                continue;
            }
            let supply = old
                .iter()
                .chain(&new)
                .any(|shape| shape.pin == owner && shape.supply);
            let nets = owner.map_or_else(HashSet::new, |pin| self.nets_of(instance, after.0, pin));
            for wire in &self.obstacles {
                let touches = |metal: &[(&str, [i128; 4])], rect: &[i128; 4]| {
                    metal.iter().any(|(on, shape)| {
                        wire.layer.is_none_or(|layer| layer == *on)
                            && rect[0] <= shape[2]
                            && shape[0] <= rect[2]
                            && rect[1] <= shape[3]
                            && shape[1] <= rect[3]
                    })
                };
                if nets.contains(wire.net) {
                    if supply && touches(&was, &wire.may) && !touches(&now, &wire.solid) {
                        return Some(RoutingObjection::LosesSupply);
                    }
                } else if touches(&now, &wire.may) && !touches(&was, &wire.solid) {
                    return Some(RoutingObjection::Short);
                }
            }
        }
        None
    }

    /// The nets that connect `pin` of `instance`: those that name it, and
    /// without one those with a `( * pin )` its cell declares.
    fn nets_of(&self, instance: &str, cell: &str, pin: &str) -> HashSet<&'a str> {
        let design: &'a Design = self.design;
        let records = || design.nets.iter().chain(&design.special_nets);
        let named: HashSet<&str> = records()
            .filter(|net| {
                net.connections.iter().any(|connection| {
                    matches!(connection, Connection::Component { component, pin: named }
                        if component == instance && named == pin)
                })
            })
            .map(|net| net.name.as_str())
            .collect();
        if !named.is_empty() || self.role(cell, pin).is_none() {
            return named;
        }
        records()
            .filter(|net| {
                net.connections
                    .iter()
                    .any(|connection| connection.wildcard_pin() == Some(pin))
            })
            .map(|net| net.name.as_str())
            .collect()
    }

    /// The pin and obstruction shapes of a `cell` at `position`, as
    /// bounding rectangles in twice DEF database units.
    fn metal(&self, cell: &str, position: Position) -> Vec<Metal<'a>> {
        let Some(macro_) = self.macros.get(cell).copied().flatten() else {
            return Vec::new();
        };
        let Some(size) = self.size(cell) else {
            return Vec::new();
        };
        let convert = |value: i64| self.lef_scale.convert_to(self.def_scale, i128::from(value));
        let orientation = position.orientation;
        let anchor = orientation.anchor(size);
        // A LEF point of the placed macro, in twice DEF database units.
        let place = |(x, y): (i64, i64)| {
            let x = convert(x)? + convert(macro_.origin.0)?;
            let y = convert(y)? + convert(macro_.origin.1)?;
            let (x, y) = if orientation.swaps_axes() {
                (y, x)
            } else {
                (x, y)
            };
            let (sign_x, sign_y) = orientation.rotate(1, 1);
            Some((
                2 * (i128::from(position.location.0) + anchor.0 + i128::from(sign_x) * x),
                2 * (i128::from(position.location.1) + anchor.1 + i128::from(sign_y) * y),
            ))
        };
        let pins = macro_.pins.iter().flat_map(|pin| {
            let supply = matches!(pin.purpose, PinUse::Power | PinUse::Ground);
            pin.ports
                .iter()
                .flat_map(|port| &port.geometry)
                .map(move |layer| (Some(pin.name.as_str()), supply, layer))
        });
        let obstructions = macro_.obstructions.iter().map(|layer| (None, false, layer));
        pins.chain(obstructions)
            .flat_map(|(pin, supply, layer)| {
                layer.shapes.iter().flat_map(move |shape| {
                    // A polygon is its pieces: the empty corners of its
                    // bounding box are no metal.
                    let pieces = match shape {
                        Shape::Polygon(_) => shape
                            .vertices()
                            .map(place)
                            .collect::<Option<Vec<_>>>()
                            .and_then(|points| slabs(&points)),
                        Shape::Rect(..) => None,
                    };
                    pieces
                        .unwrap_or_else(|| {
                            bounds(shape.vertices().map(place)).into_iter().collect()
                        })
                        .into_iter()
                        .map(move |rect| Metal {
                            pin,
                            supply,
                            layer: layer.layer.as_str(),
                            rect,
                        })
                })
            })
            .collect()
    }

    /// The `USE` a port or a LEF pin of the connection declares, when it is
    /// not that of a digital signal.
    pub(super) fn non_digital_use(&self, connection: &Connection) -> Option<&'static str> {
        match connection {
            Connection::Pin(name) => {
                let index = *self.ports.get(name.as_str())?;
                self.design.pins[index]
                    .purpose
                    .filter(|purpose| {
                        matches!(
                            purpose,
                            Use::Analog | Use::Power | Use::Ground | Use::Tieoff
                        )
                    })
                    .map(Use::keyword)
            }
            Connection::Component { .. } => self
                .component_pins(connection)
                .into_iter()
                .filter_map(|(_, cell, pin)| {
                    let macro_ = self.macros.get(cell).copied().flatten()?;
                    macro_.pins.iter().find(|declared| declared.name == pin)
                })
                .find(|declared| declared.purpose == PinUse::Analog)
                .map(|declared| declared.purpose.keyword()),
        }
    }

    /// Whether a port or a LEF pin of the connection declares `USE CLOCK`.
    pub(super) fn is_clock_pin(&self, connection: &Connection) -> bool {
        match connection {
            Connection::Pin(name) => self
                .ports
                .get(name.as_str())
                .is_some_and(|&index| self.design.pins[index].purpose == Some(Use::Clock)),
            Connection::Component { .. } => {
                self.component_pins(connection)
                    .into_iter()
                    .any(|(_, cell, pin)| {
                        self.macros
                            .get(cell)
                            .copied()
                            .flatten()
                            .is_some_and(|macro_| {
                                macro_.pins.iter().any(|declared| {
                                    declared.name == pin && declared.purpose == PinUse::Clock
                                })
                            })
                    })
            }
        }
    }

    /// The component pins a connection stands for, as `(instance, cell,
    /// pin)`: one for a named pin, and for `( * pin )` every component whose
    /// cell declares the pin.
    pub(super) fn component_pins<'c>(
        &'c self,
        connection: &'c Connection,
    ) -> Vec<(&'a str, &'a str, &'c str)> {
        let Connection::Component { component, pin } = connection else {
            return Vec::new();
        };
        let design: &'a Design = self.design;
        let declares = |cell: &str| {
            let macro_ = self.macros.get(cell).copied().flatten();
            macro_.is_some_and(|macro_| macro_.pins.iter().any(|declared| declared.name == *pin))
        };
        let found: Vec<_> = if connection.wildcard_pin().is_some() {
            design
                .components
                .iter()
                .filter(|component| declares(&component.model))
                .collect()
        } else {
            self.components
                .get(component.as_str())
                .map(|&index| &design.components[index])
                .into_iter()
                .collect()
        };
        found
            .into_iter()
            .map(|component| {
                (
                    component.name.as_str(),
                    component.model.as_str(),
                    pin.as_str(),
                )
            })
            .collect()
    }

    /// The instances with a signal pin on a physical net that carries wiring
    /// in `NETS` or in `SPECIALNETS`: moving or replacing one would leave
    /// that wire behind. Supply pins are left out, as a row's rail follows
    /// its cells.
    pub(super) fn wired_components(&self) -> HashSet<&'a str> {
        let design: &'a Design = self.design;
        let records = || design.nets.iter().chain(&design.special_nets);
        let wired: HashSet<&str> = records()
            .filter(|net| !net.routes.is_empty())
            .map(|net| net.name.as_str())
            .collect();
        records()
            .filter(|net| wired.contains(net.name.as_str()))
            .flat_map(|net| &net.connections)
            .flat_map(|connection| self.component_pins(connection))
            .filter(|&(_, cell, pin)| !self.supplies(cell).iter().any(|(name, _)| *name == pin))
            .map(|(instance, _, _)| instance)
            .collect()
    }

    /// Legalizes `edited`, an edit of this geometry's `design` that only
    /// appends components or changes the cells in `resized`, without taking
    /// an instance off its routed wiring. A `PLACED` instance with a wired
    /// signal pin is an obstacle to the legalizer, then what it was. One
    /// whose move would take a supply pin off its routed wiring or bring
    /// metal onto another net's is held where it was and the design
    /// legalized again; each retry fixes at least one more instance at its
    /// original placement.
    pub(crate) fn legalize_holding(
        &self,
        design: &Design,
        mut edited: Design,
        resized: &HashMap<usize, String>,
        run: impl Fn(&Design) -> Result<Legalized, LegalizeError>,
    ) -> Result<Legalized, LegalizeError> {
        let wired = self.wired_components();
        let mut held = HashSet::new();
        for component in &mut edited.components {
            if let Placement::Placed(at) = component.placement {
                if wired.contains(component.name.as_str()) {
                    component.placement = Placement::Fixed(at);
                    held.insert(component.name.clone());
                }
            }
        }
        loop {
            let mut legalized = run(&edited)?;
            let stranded = self.stranded(design, resized, &legalized.design);
            if stranded.is_empty() {
                for component in &mut legalized.design.components {
                    if let Placement::Fixed(at) = component.placement {
                        if held.contains(&component.name) {
                            component.placement = Placement::Placed(at);
                        }
                    }
                }
                return Ok(legalized);
            }
            for component in &mut edited.components {
                if let Some(&at) = stranded.get(component.name.as_str()) {
                    component.placement = Placement::Fixed(at);
                    held.insert(component.name.clone());
                }
            }
        }
    }

    /// The instances of `design` whose move in `legalized` would take a
    /// supply pin off its routed wiring or bring metal onto another net's,
    /// and where each was. One already held is where it was.
    fn stranded<'d>(
        &self,
        design: &'d Design,
        resized: &HashMap<usize, String>,
        legalized: &Design,
    ) -> HashMap<&'d str, Position> {
        design
            .components
            .iter()
            .enumerate()
            .zip(&legalized.components)
            .filter_map(|((index, before), after)| {
                let (was, now) = (before.placement.position()?, after.placement.position()?);
                if was == now {
                    return None;
                }
                let cell = resized.get(&index).unwrap_or(&before.model);
                self.routing_objection(&before.name, Some((&before.model, was)), (cell, now))
                    .map(|_| (before.name.as_str(), was))
            })
            .collect()
    }

    /// Whether a new instance of `cell` at `position` would touch existing
    /// metal of a net it is not on.
    pub(crate) fn shorts(&self, instance: &str, cell: &str, position: Position) -> bool {
        self.routing_objection(instance, None, (cell, position))
            .is_some()
    }

    /// The first supply pin a new instance of `cell` would leave
    /// unconnected. A `( * pin )` connection reaches a new instance; a
    /// design that connects no pin of that supply's kind models none.
    pub(super) fn unconnected_supply(&self, cell: &str) -> Option<&'a str> {
        let records = || self.design.nets.iter().chain(&self.design.special_nets);
        let connections = || records().flat_map(|net| &net.connections);
        self.supplies(cell)
            .into_iter()
            .find(|&(name, ground)| {
                !connections().any(|connection| connection.wildcard_pin() == Some(name))
                    && connections()
                        .flat_map(|connection| self.component_pins(connection))
                        .any(|(_, cell, pin)| {
                            self.supplies(cell)
                                .iter()
                                .any(|&(other, kind)| other == pin && kind == ground)
                        })
            })
            .map(|(name, _)| name)
    }

    /// Whether the LEF library declares the macro `cell` exactly once.
    pub(super) fn declares_cell(&self, cell: &str) -> bool {
        self.macros.get(cell).is_some_and(|macro_| macro_.is_some())
    }

    /// The input and the output pin of `cell` when it is a buffer: a macro
    /// with exactly one signal `INPUT` pin and one signal `OUTPUT` pin, and
    /// no other signal pin.
    pub(super) fn buffer_pins(&self, cell: &str) -> Option<(&'a str, &'a str)> {
        let macro_ = self.macros.get(cell).copied().flatten()?;
        buffer_pins(macro_)
    }

    /// Twice the representative point of `pin` of `cell` placed with `N`
    /// at the origin, in DEF database units: the centre of its shapes. The
    /// target of a new instance is where that point is to land, less this.
    pub(super) fn pin_offset(&self, cell: &str, pin: &str) -> Option<(i128, i128)> {
        let macro_ = self.macros.get(cell).copied().flatten()?;
        let convert = |value: i64| self.lef_scale.convert_to(self.def_scale, i128::from(value));
        let points = macro_
            .pins
            .iter()
            .filter(|declared| declared.name == pin)
            .flat_map(|declared| &declared.ports)
            .flat_map(|port| &port.geometry)
            .flat_map(|layer| &layer.shapes)
            .flat_map(Shape::vertices)
            .map(|(x, y)| Some((convert(x)?, convert(y)?)));
        let [low_x, low_y, high_x, high_y] = bounds(points)?;
        Some((
            low_x + high_x + 2 * convert(macro_.origin.0)?,
            low_y + high_y + 2 * convert(macro_.origin.1)?,
        ))
    }

    /// The `SIZE` of `cell` in DEF database units, or `None` when the
    /// library does not declare the macro once, without a `SIZE` or with
    /// one that does not convert exactly.
    pub(super) fn size(&self, cell: &str) -> Option<(i128, i128)> {
        let macro_ = self.macros.get(cell).copied().flatten()?;
        let (width, height) = macro_.size?;
        let convert = |value: i64| self.lef_scale.convert_to(self.def_scale, i128::from(value));
        Some((convert(width)?, convert(height)?))
    }

    /// The behavior of a signal connection. A top-level input feeds its
    /// net from outside the design.
    pub(super) fn endpoint_kind(&self, connection: &Connection) -> Option<EndpointKind> {
        Some(match connection {
            Connection::Component { component, pin } => {
                let index = *self.components.get(component.as_str())?;
                let cell = &self.design.components[index].model;
                let Role::Signal(direction) = self.role(cell, pin)? else {
                    return None;
                };
                match direction {
                    PinDirection::Input => EndpointKind::Load,
                    PinDirection::Output => EndpointKind::Driver,
                    PinDirection::OutputTristate => EndpointKind::TristateDriver,
                    PinDirection::Inout | PinDirection::Feedthru => EndpointKind::Undirected,
                }
            }
            Connection::Pin(name) => {
                let index = *self.ports.get(name.as_str())?;
                match self.design.pins[index].direction {
                    Some(PortDirection::Input) => EndpointKind::Driver,
                    Some(PortDirection::Output) => EndpointKind::Load,
                    Some(PortDirection::Inout | PortDirection::Feedthru) | None => {
                        EndpointKind::Undirected
                    }
                }
            }
        })
    }

    /// The point of `pin` of `instance` were it a `cell`, as
    /// [`Geometry::endpoint`] gives it.
    pub(super) fn pin_position(
        &self,
        instance: &str,
        cell: &str,
        pin: &str,
    ) -> Option<(i128, i128)> {
        let index = *self.components.get(instance)?;
        let at = self.design.components[index].placement.position()?;
        // `self.library` holds the macros the design instantiates, which a
        // stronger cell need not be among.
        let macro_ = self.macros.get(cell).copied().flatten()?;
        let scale = Scale::new(self.def_scale, self.lef_scale);
        scale.macro_geometry(macro_).ok()?.pin_center(pin, at).ok()
    }

    /// The placed endpoint of a connection, or `None` when it names no pin
    /// of the design, a pin its cell does not draw, or one without a
    /// location. A pin that drives is no load, so it has no capacitance.
    pub(super) fn endpoint(&self, connection: &Connection) -> Option<Endpoint> {
        let spelling = Self::spelling(connection);
        let kind = self.endpoint_kind(connection)?;
        let (pin, position, capacitance) = match connection {
            Connection::Component { component, pin } => {
                let index = *self.components.get(component.as_str())?;
                let component = &self.design.components[index];
                let position = component.placement.position()?;
                let macro_ = self.library.macros.get(component.model.as_str())?;
                let centre = macro_.pin_center(pin, position).ok()?;
                let capacitance = self
                    .pin_capacitance
                    .get(component.model.as_str())
                    .and_then(|pins| pins.get(pin.as_str()))
                    .copied();
                (
                    Pin::Component {
                        instance: component.name.clone(),
                        cell: component.model.clone(),
                        pin: pin.clone(),
                    },
                    centre,
                    capacitance,
                )
            }
            Connection::Pin(name) => {
                let index = *self.ports.get(name.as_str())?;
                let port = &self.design.pins[index];
                let [x0, y0, x1, y1] = pin_bounds(port).ok()?;
                let capacitance = self.port_capacitance.get(name.as_str()).copied();
                (Pin::Port(name.clone()), (x0 + x1, y0 + y1), capacitance)
            }
        };
        Some(Endpoint {
            spelling,
            pin,
            position,
            kind,
            capacitance: if kind.is_driver() { None } else { capacitance },
        })
    }
}

/// What a LEF pin is: a supply, or a signal of a direction class.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Role {
    Power,
    Ground,
    Signal(PinDirection),
}

/// The bounding rectangle of the converted points, `None` for none of them
/// or for one that does not convert.
fn bounds(points: impl Iterator<Item = Option<(i128, i128)>>) -> Option<[i128; 4]> {
    let mut points = points;
    let (x, y) = points.next()??;
    points.try_fold([x, y, x, y], |[low_x, low_y, high_x, high_y], point| {
        let (x, y) = point?;
        Some([low_x.min(x), low_y.min(y), high_x.max(x), high_y.max(y)])
    })
}

/// The Steiner tree of `points`, rooted at `root`: its length and its
/// longest path from the root to a point.
pub(super) fn wire(points: &[(i128, i128)], root: (i128, i128)) -> Result<Wire, SteinerError> {
    let tree = steiner::tree(points)?;
    let start = tree
        .points
        .iter()
        .position(|&point| point == root)
        .expect("the root is one of the points");
    let mut adjacent: Vec<Vec<usize>> = vec![Vec::new(); tree.points.len()];
    for &(a, b) in &tree.edges {
        adjacent[a].push(b);
        adjacent[b].push(a);
    }
    let far = i128::MAX;
    let mut distance = vec![far; tree.points.len()];
    distance[start] = 0;
    let mut queue = VecDeque::from([start]);
    while let Some(at) = queue.pop_front() {
        for &next in &adjacent[at] {
            if distance[next] == far {
                let (a, b) = (tree.points[at], tree.points[next]);
                distance[next] = distance[at] + (a.0 - b.0).abs() + (a.1 - b.1).abs();
                queue.push_back(next);
            }
        }
    }
    // The given points come first in the tree; the rest are Steiner points.
    let longest = (0..tree.pins)
        .map(|point| distance[point])
        .max()
        .unwrap_or(0);
    Ok(Wire {
        length_dbu: tree.length as f64 / 2.0,
        longest_path_dbu: longest as f64 / 2.0,
    })
}

/// The Elmore delay of the distributed RC tree from `root` to each of
/// `points`, in Ω·fF, and the length of that tree in DBU. The tree is [`steiner::tree`] of the points; an edge
/// of length `l` DBU is a π segment of resistance `r·l` and capacitance
/// `c·l`, half at each end. `loads[i]` is the capacitance at `points[i]`, in
/// fF; those of points that share a location add up.
pub(super) fn elmore(
    points: &[(i128, i128)],
    loads: &[f64],
    root: (i128, i128),
    resistance_ohm_per_dbu: f64,
    capacitance_ff_per_dbu: f64,
) -> Result<(Vec<f64>, f64), SteinerError> {
    let tree = steiner::tree(points)?;
    let index: HashMap<(i128, i128), usize> = tree
        .points
        .iter()
        .enumerate()
        .map(|(at, &point)| (point, at))
        .collect();
    let mut adjacent: Vec<Vec<usize>> = vec![Vec::new(); tree.points.len()];
    for &(a, b) in &tree.edges {
        adjacent[a].push(b);
        adjacent[b].push(a);
    }
    // Every point after its parent, from the root.
    let start = index[&root];
    let mut order = vec![start];
    let mut parent = vec![usize::MAX; tree.points.len()];
    parent[start] = start;
    let mut next = 0;
    while let Some(&at) = order.get(next) {
        next += 1;
        for &child in &adjacent[at] {
            if parent[child] == usize::MAX {
                parent[child] = at;
                order.push(child);
            }
        }
    }
    // The length of the edge from the parent, in DBU: the tree's points are
    // in twice DEF database units.
    let length = |at: usize| {
        let (a, b) = (tree.points[at], tree.points[parent[at]]);
        ((a.0 - b.0).abs() + (a.1 - b.1).abs()) as f64 / 2.0
    };
    let mut downstream = vec![0.0; tree.points.len()];
    for (point, load) in points.iter().zip(loads) {
        downstream[index[point]] += load;
    }
    for &at in order.iter().skip(1).rev() {
        downstream[parent[at]] += downstream[at] + capacitance_ff_per_dbu * length(at);
    }
    let mut delay = vec![0.0; tree.points.len()];
    for &at in order.iter().skip(1) {
        let wire = capacitance_ff_per_dbu * length(at);
        delay[at] =
            delay[parent[at]] + resistance_ohm_per_dbu * length(at) * (wire / 2.0 + downstream[at]);
    }
    let delays = points.iter().map(|point| delay[index[point]]).collect();
    Ok((delays, tree.length as f64 / 2.0))
}

/// The input and output of a macro with exactly two signal pins.
pub(crate) fn buffer_pins(macro_: &Macro) -> Option<(&str, &str)> {
    let signal = |pin: &crate::lef::Pin| !matches!(pin.purpose, PinUse::Power | PinUse::Ground);
    let mut pins = macro_.pins.iter().filter(|pin| signal(pin));
    let (first, second) = (pins.next()?, pins.next()?);
    if pins.next().is_some() {
        return None;
    }
    match (first.direction, second.direction) {
        (PinDirection::Input, PinDirection::Output) => {
            Some((first.name.as_str(), second.name.as_str()))
        }
        (PinDirection::Output, PinDirection::Input) => {
            Some((second.name.as_str(), first.name.as_str()))
        }
        _ => None,
    }
}
