//! The electrical model of a placed design: where the pins of a net are,
//! which of them drive it, and the wire a net needs. The documentation of
//! [`super`] gives the units and the load model.
use super::{RepairError, RepairOptions};
use crate::def::PinDirection as PortDirection;
use crate::def::{Connection, Design, Placement};
use crate::geometry::DbuScale;
use crate::lef::{Macro, PinDirection, PinUse, Shape, Technology};
use crate::legalize::LegalizeError;
use crate::metrics::geometry::Library;
use crate::metrics::steiner::{self, SteinerError};
use crate::metrics::{macro_library, pin_bounds};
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

/// One endpoint of a net, placed.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Endpoint {
    /// `instance/pin`, or the name of a top-level pin.
    pub spelling: String,
    pub pin: Pin,
    /// Twice the representative point of the pin, in DEF database units.
    pub position: (i128, i128),
    /// Whether the pin drives the net it is on.
    pub output: bool,
    /// The declared capacitance of the pin in fF, when it is a load.
    pub capacitance: Option<f64>,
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
pub(super) struct Geometry<'a> {
    design: &'a Design,
    library: Library<'a>,
    macros: HashMap<&'a str, Option<&'a Macro>>,
    lef_scale: DbuScale,
    def_scale: DbuScale,
    components: HashMap<&'a str, usize>,
    ports: HashMap<&'a str, usize>,
    pin_capacitance: HashMap<&'a str, HashMap<&'a str, f64>>,
    port_capacitance: HashMap<&'a str, f64>,
}

impl<'a> Geometry<'a> {
    /// Converts the macros `design` instantiates.
    pub(super) fn build(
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
        })
    }

    /// How the guidance spells a connection: `instance/pin`, or the name of
    /// a top-level pin.
    pub(super) fn spelling(connection: &Connection) -> String {
        match connection {
            Connection::Component { component, pin } => format!("{component}/{pin}"),
            Connection::Pin(name) => name.clone(),
        }
    }

    /// The direction of the signal pin `pin` of `cell`: `None` for a pin
    /// the cell does not declare or that carries power or ground.
    fn direction(
        macros: &HashMap<&str, Option<&Macro>>,
        cell: &str,
        pin: &str,
    ) -> Option<PinDirection> {
        let macro_ = macros.get(cell).copied().flatten()?;
        macro_
            .pins
            .iter()
            .find(|declared| declared.name == pin)
            .filter(|declared| !matches!(declared.purpose, PinUse::Power | PinUse::Ground))
            .map(|declared| declared.direction)
    }

    /// Whether the signal pin `pin` of `cell` is an output; `None` when the
    /// cell does not declare it as a signal pin.
    pub(super) fn is_output(&self, cell: &str, pin: &str) -> Option<bool> {
        Self::direction(&self.macros, cell, pin).map(|direction| {
            matches!(
                direction,
                PinDirection::Output | PinDirection::OutputTristate
            )
        })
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

    /// Twice the representative point of `pin` of `cell` placed with `N`
    /// at the origin, in DEF database units: the centre of its shapes. The
    /// target of a new instance is where that point is to land, less this.
    pub(super) fn pin_offset(&self, cell: &str, pin: &str) -> Option<(i128, i128)> {
        let macro_ = self.macros.get(cell).copied().flatten()?;
        let convert = |value: i64| self.lef_scale.convert_to(self.def_scale, i128::from(value));
        let (mut low, mut high) = (Option::<(i128, i128)>::None, Option::<(i128, i128)>::None);
        for declared in macro_.pins.iter().filter(|declared| declared.name == pin) {
            for shape in declared
                .ports
                .iter()
                .flat_map(|port| &port.geometry)
                .flat_map(|layer| &layer.shapes)
            {
                let corners: Vec<(i64, i64)> = match shape {
                    Shape::Rect(first, second) => vec![*first, *second],
                    Shape::Polygon(points) => points.clone(),
                };
                for (x, y) in corners {
                    let (x, y) = (convert(x)?, convert(y)?);
                    low = Some(match low {
                        None => (x, y),
                        Some((low_x, low_y)) => (low_x.min(x), low_y.min(y)),
                    });
                    high = Some(match high {
                        None => (x, y),
                        Some((high_x, high_y)) => (high_x.max(x), high_y.max(y)),
                    });
                }
            }
        }
        let (low, high) = (low?, high?);
        Some((
            low.0 + high.0 + 2 * convert(macro_.origin.0)?,
            low.1 + high.1 + 2 * convert(macro_.origin.1)?,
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

    /// Whether the connection drives the net it is on: an output pin of an
    /// instance, or a top-level `INPUT` pin, which feeds the net from
    /// outside. `None` when it names no pin of the design or a pin no cell
    /// declares.
    pub(super) fn drives(&self, connection: &Connection) -> Option<bool> {
        match connection {
            Connection::Component { component, pin } => {
                let index = *self.components.get(component.as_str())?;
                let cell = &self.design.components[index].model;
                self.is_output(cell, pin)
            }
            Connection::Pin(name) => {
                let index = *self.ports.get(name.as_str())?;
                Some(self.design.pins[index].direction == Some(PortDirection::Input))
            }
        }
    }

    /// The placed endpoint of a connection, or `None` when it names no pin
    /// of the design, a pin its cell does not draw, or one without a
    /// location. A pin that drives is no load, so it has no capacitance.
    pub(super) fn endpoint(&self, connection: &Connection) -> Option<Endpoint> {
        let spelling = Self::spelling(connection);
        let (pin, position, output, capacitance) = match connection {
            Connection::Component { component, pin } => {
                let index = *self.components.get(component.as_str())?;
                let component = &self.design.components[index];
                let position = match component.placement {
                    Placement::Placed(at) | Placement::Fixed(at) | Placement::Cover(at) => at,
                    Placement::Unplaced => return None,
                };
                let macro_ = self.library.macros.get(component.model.as_str())?;
                let centre = macro_.pin_center(pin, position).ok()?;
                let output = self.is_output(&component.model, pin)?;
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
                    output,
                    capacitance,
                )
            }
            Connection::Pin(name) => {
                let index = *self.ports.get(name.as_str())?;
                let port = &self.design.pins[index];
                let [x0, y0, x1, y1] = pin_bounds(port).ok()?;
                let output = port.direction == Some(PortDirection::Input);
                let capacitance = self.port_capacitance.get(name.as_str()).copied();
                (
                    Pin::Port(name.clone()),
                    (x0 + x1, y0 + y1),
                    output,
                    capacitance,
                )
            }
        };
        Some(Endpoint {
            spelling,
            pin,
            position,
            output,
            capacitance: if output { None } else { capacitance },
        })
    }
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
