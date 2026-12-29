//! A structural gate-level Verilog netlist (IEEE 1364-2005) of a DEF design
//! and its LEF library: [`netlist`].
//!
//! The module is named for the design. The same design, library and
//! [`Options`] give the same bytes.
//!
//! # Names
//!
//! A DEF identifier is written verbatim, backslashes included, as a simple
//! identifier where it is one and else as an escaped identifier. A DEF
//! `genblk1\[0\].u0` is thus the Verilog `\genblk1\[0\].u0 `: the spelling
//! `ariadne-check` compares. A name with a character no identifier can hold
//! is refused ([`VerilogError::UnwritableName`]). Port and instance names are
//! never changed. An internal wire whose net name a port or an instance
//! already holds (repair and CTS move a top-level pin off the net that keeps
//! its name) is named `name$1`, `name$2`, ... and reported as `net_renamed`.
//!
//! # Ports
//!
//! Every `PINS` entry is a port, in the order of `PINS`. Bits `name[i]`, by
//! the design's `BUSBITCHARS`, become one vector `[max:min] name` when their
//! indices are contiguous, they share a direction and no scalar pin is called
//! `name`; otherwise each stays a scalar `\name[i] ` (`bus_not_grouped`).
//! Verilog has no feedthrough direction, so a `FEEDTHRU` pin and a pin
//! without `DIRECTION` are `inout` (`feedthru_as_inout`,
//! `direction_missing`).
//!
//! A net is named by its `inout` port, else by the port of its own name, else
//! by a wire. Every other port on it is joined by an `assign`. `assign` is
//! directional: two `inout` ports on one net, `FEEDTHRU` pins included, would
//! lose what drives one of them and are refused ([`VerilogError::InoutShort`]);
//! two `input` ports are reported (`inputs_shorted`).
//!
//! # Instances
//!
//! Every component is an instance, whatever its placement, with named port
//! connections in the order of its macro's pins. Macro pins `name[i]` with
//! contiguous indices are one vector port, connected by a concatenation in the
//! order of the range that [`CellBuses`] holds for it; a vector of two or more
//! bits without that range is refused ([`VerilogError::BusRange`]). An
//! unconnected bit of a connected vector is `1'bz` for an input pin, and for
//! any other a wire of its own, which nothing else is on
//! (`bus_pin_partially_connected`). The DEF has no net for such a bit, so
//! `def_netlist_agree` of `ariadne-check` does not pass either spelling. A `( * pin )` connection stands for that
//! pin of every component whose macro declares it and that no net names
//! outright.
//!
//! # Physical cells and supplies
//!
//! Without [`Options::include_physical`], a `SOURCE DIST` component whose
//! macro pins are all `USE POWER` or `USE GROUND` (or whose macro has no pin)
//! is left out. Without [`Options::include_pg`], no `USE POWER` or `USE
//! GROUND` cell pin is connected, and a supply top-level pin (by its own
//! `USE` or its net's) is a port only when its net also ties a signal pin of
//! an emitted instance.
use crate::def::{
    Component, ComponentSource, Connection, Design, Pin, PinDirection, Use, EVERY_COMPONENT,
};
use crate::lef::{Macro, PinDirection as MacroDirection, PinUse, Technology};
use crate::metrics::json::Writer;
use std::collections::{HashMap, HashSet};
use std::fmt;

mod buses;
mod names;
pub use buses::CellBuses;
use names::{bus_bit, identifier, writable};

/// The schema of [`Report::to_json`].
pub const SCHEMA: &str = "ariadne-pnr/verilog/1";

/// The most diagnostics a [`Report`] lists. The total stays exact.
pub const MAX_DIAGNOSTICS: usize = 256;

/// What a full physical netlist adds. Both are off by default.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Options {
    /// Instantiate the `SOURCE DIST` cells that have only supply pins.
    pub include_physical: bool,
    /// Connect the supply pins of cells and keep the supply ports.
    pub include_pg: bool,
}

/// Why [`netlist`] wrote nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VerilogError {
    /// A name holds a character no Verilog identifier can.
    UnwritableName { kind: &'static str, name: String },
    /// Two of the module's ports and instances would share a name.
    NameCollision { name: String },
    /// Two `PINS` entries have one name.
    DuplicatePin { pin: String },
    /// The library has no macro of this name, or more than one.
    Macro { component: String, model: String },
    /// A net names a component that `COMPONENTS` does not hold.
    UnknownComponent { net: String, component: String },
    /// A net names a pin that the component's macro does not declare.
    UnknownPin { component: String, pin: String },
    /// A net names a top-level pin that `PINS` does not hold.
    UnknownTopPin { net: String, pin: String },
    /// Two `inout` ports are on one net.
    InoutShort {
        net: String,
        first: String,
        second: String,
    },
    /// The order of a connected bus pin's bits is not established.
    BusRange {
        component: String,
        model: String,
        pin: String,
    },
    /// One pin is on two nets.
    ConflictingConnection {
        endpoint: String,
        first: String,
        second: String,
    },
}

impl fmt::Display for VerilogError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnwritableName { kind, name } => {
                write!(f, "the {kind} name {name:?} has no Verilog spelling")
            }
            Self::NameCollision { name } => {
                write!(f, "two ports or instances would be named {name}")
            }
            Self::DuplicatePin { pin } => write!(f, "PINS declares {pin} twice"),
            Self::Macro { component, model } => write!(
                f,
                "component {component} needs exactly one LEF macro {model}"
            ),
            Self::UnknownComponent { net, component } => {
                write!(f, "net {net} names the unknown component {component}")
            }
            Self::UnknownPin { component, pin } => {
                write!(f, "the macro of {component} has no pin {pin}")
            }
            Self::UnknownTopPin { net, pin } => {
                write!(f, "net {net} names the unknown top-level pin {pin}")
            }
            Self::InoutShort { net, first, second } => write!(
                f,
                "net {net} joins the inout ports {first} and {second}, which assign cannot"
            ),
            Self::BusRange {
                component,
                model,
                pin,
            } => write!(
                f,
                "component {component} needs the Liberty range of the bus {pin} of {model}"
            ),
            Self::ConflictingConnection {
                endpoint,
                first,
                second,
            } => write!(f, "{endpoint} is on both net {first} and net {second}"),
        }
    }
}

impl std::error::Error for VerilogError {}

/// Something the netlist says differently from the DEF.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub code: &'static str,
    pub subject: String,
    pub message: String,
}

/// What [`netlist`] wrote.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    pub design: String,
    pub options: Options,
    /// Declared ports, a vector being one, by direction.
    pub inputs: usize,
    pub outputs: usize,
    pub inouts: usize,
    /// The vector ports among them.
    pub buses: usize,
    /// The bits of all ports.
    pub port_bits: usize,
    pub wires: usize,
    pub assigns: usize,
    pub components: usize,
    pub instances: usize,
    pub skipped_physical: usize,
    /// The first [`MAX_DIAGNOSTICS`] diagnostics.
    pub diagnostics: Vec<Diagnostic>,
    /// The diagnostics beyond them.
    pub omitted: usize,
}

impl Report {
    fn diagnose(&mut self, code: &'static str, subject: &str, message: impl Into<String>) {
        if self.diagnostics.len() < MAX_DIAGNOSTICS {
            self.diagnostics.push(Diagnostic {
                code,
                subject: subject.to_owned(),
                message: message.into(),
            });
        } else {
            self.omitted += 1;
        }
    }

    /// The JSON of the schema `ariadne-pnr/verilog/1`.
    pub fn to_json(&self) -> String {
        let mut out = String::new();
        let mut w = Writer::new(&mut out);
        w.begin_object();
        w.key("schema");
        w.string(SCHEMA);
        w.key("design");
        w.string(&self.design);
        for (key, value) in [
            ("include_physical", self.options.include_physical),
            ("include_pg", self.options.include_pg),
        ] {
            w.key(key);
            w.raw_json(if value { "true" } else { "false" });
        }
        let group = |w: &mut Writer<'_>, key: &str, counts: &[(&str, usize)]| {
            w.key(key);
            w.begin_object();
            for (key, value) in counts {
                w.key(key);
                w.usize(*value);
            }
            w.end_object();
        };
        group(
            &mut w,
            "ports",
            &[
                ("total", self.inputs + self.outputs + self.inouts),
                ("input", self.inputs),
                ("output", self.outputs),
                ("inout", self.inouts),
                ("buses", self.buses),
                ("bits", self.port_bits),
            ],
        );
        w.key("wires");
        w.usize(self.wires);
        w.key("assigns");
        w.usize(self.assigns);
        group(
            &mut w,
            "instances",
            &[
                ("components", self.components),
                ("emitted", self.instances),
                ("skipped_physical", self.skipped_physical),
            ],
        );
        w.key("diagnostics");
        w.begin_object();
        w.key("total");
        w.usize(self.diagnostics.len() + self.omitted);
        w.key("returned");
        w.usize(self.diagnostics.len());
        w.key("omitted");
        w.usize(self.omitted);
        w.key("truncated");
        w.raw_json(if self.omitted > 0 { "true" } else { "false" });
        w.key("items");
        w.begin_array();
        for diagnostic in &self.diagnostics {
            w.begin_object();
            w.key("code");
            w.string(diagnostic.code);
            w.key("subject");
            w.string(&diagnostic.subject);
            w.key("message");
            w.string(&diagnostic.message);
            w.end_object();
        }
        w.end_array();
        w.end_object();
        w.end_object();
        out
    }
}

/// A Verilog module and the report of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Netlist {
    /// The source text, ending in a newline.
    pub verilog: String,
    pub report: Report,
}

/// An instance while its connections are gathered.
struct Instance<'a> {
    macro_: &'a Macro,
    emitted: bool,
    /// The net of each connected macro pin, by the pin's index.
    nets: Vec<Option<usize>>,
}

/// One declaration of the module: a scalar, or a vector of the pins of a bus.
struct Declaration<'a> {
    name: String,
    keyword: &'static str,
    range: Option<(u32, u32)>,
    /// Each DEF pin of it with the expression that names it.
    bits: Vec<(&'a Pin, String)>,
}

/// The netlist of `design`, whose component macros are those of `library` and
/// whose cell bus ranges are those of `cells`.
pub fn netlist(
    design: &Design,
    library: &Technology,
    cells: &CellBuses,
    options: &Options,
) -> Result<Netlist, VerilogError> {
    let mut report = Report {
        design: design.name.clone(),
        options: *options,
        components: design.components.len(),
        ..Report::default()
    };
    check_name("design", &design.name)?;
    let mut instances = instances(design, library, options)?;
    let index: HashMap<&str, usize> = design
        .components
        .iter()
        .enumerate()
        .map(|(i, component)| (component.name.as_str(), i))
        .collect();
    let mut pins: HashMap<&str, &Pin> = HashMap::new();
    for pin in &design.pins {
        if pins.insert(&pin.name, pin).is_some() {
            return Err(VerilogError::DuplicatePin {
                pin: pin.name.clone(),
            });
        }
    }

    // Connect every instance pin and find the nets the module keeps.
    let physical = design.physical_nets();
    let mut kept = Vec::with_capacity(physical.len());
    let mut ties_signal = vec![false; physical.len()];
    for (n, net) in physical.iter().enumerate() {
        check_name("net", net.name)?;
        // A signal net is always declared, a supply net for what it connects.
        kept.push(!net.is_supply());
        for connection in net
            .records
            .iter()
            .flat_map(|(record, _)| &record.connections)
        {
            let (component, pin) = match connection {
                Connection::Component { component, pin } => (component, pin),
                Connection::Pin(name) => {
                    let found =
                        pins.get(name.as_str())
                            .ok_or_else(|| VerilogError::UnknownTopPin {
                                net: net.name.to_owned(),
                                pin: name.clone(),
                            })?;
                    if found.net != net.name {
                        return Err(VerilogError::ConflictingConnection {
                            endpoint: format!("PIN {name}"),
                            first: found.net.clone(),
                            second: net.name.to_owned(),
                        });
                    }
                    continue;
                }
            };
            let found = if component == EVERY_COMPONENT {
                let declares = |component: &Component, pin: &str| {
                    index
                        .get(component.name.as_str())
                        .is_some_and(|&i| macro_pin(design, instances[i].macro_, pin).is_some())
                };
                match design.wildcard_components(pin, declares) {
                    Some(found) => found
                        .iter()
                        .map(|component| index[component.name.as_str()])
                        .collect(),
                    None => {
                        report.diagnose(
                            "wildcard_matches_nothing",
                            net.name,
                            format!("no component has the pin of ( * {pin} )"),
                        );
                        Vec::new()
                    }
                }
            } else {
                vec![*index.get(component.as_str()).ok_or_else(|| {
                    VerilogError::UnknownComponent {
                        net: net.name.to_owned(),
                        component: component.clone(),
                    }
                })?]
            };
            for i in found {
                let instance = &mut instances[i];
                let name = &design.components[i].name;
                let p = macro_pin(design, instance.macro_, pin).ok_or_else(|| {
                    VerilogError::UnknownPin {
                        component: name.clone(),
                        pin: pin.clone(),
                    }
                })?;
                let supply = is_supply_pin(instance.macro_.pins[p].purpose);
                if !instance.emitted || (supply && !options.include_pg) {
                    continue;
                }
                if let Some(other) = instance.nets[p].filter(|&other| other != n) {
                    return Err(VerilogError::ConflictingConnection {
                        endpoint: format!("{name} {pin}"),
                        first: physical[other].name.to_owned(),
                        second: net.name.to_owned(),
                    });
                }
                instance.nets[p] = Some(n);
                ties_signal[n] |= !supply;
                kept[n] = true;
            }
        }
    }

    let net_index: HashMap<&str, usize> = physical
        .iter()
        .enumerate()
        .map(|(n, net)| (net.name, n))
        .collect();
    let ports: Vec<&Pin> = design
        .pins
        .iter()
        .filter(|pin| {
            let n = net_index[pin.net.as_str()];
            let supply =
                matches!(pin.purpose, Some(Use::Power | Use::Ground)) || physical[n].is_supply();
            let emitted = !supply || options.include_pg || ties_signal[n];
            kept[n] |= emitted;
            emitted
        })
        .collect();
    let declarations = declarations(design, &ports, &mut report)?;

    // Ports and instances share the module's namespace, and keep their names.
    let mut taken: HashSet<&str> = HashSet::new();
    let names = declarations.iter().map(|port| port.name.as_str()).chain(
        design
            .components
            .iter()
            .zip(&instances)
            .filter(|(_, instance)| instance.emitted)
            .map(|(component, _)| component.name.as_str()),
    );
    for name in names {
        check_name("port or instance", name)?;
        if !taken.insert(name) {
            return Err(VerilogError::NameCollision {
                name: name.to_owned(),
            });
        }
    }

    // Name every net, and join the other ports on it.
    let mut on_net: Vec<Vec<(&Pin, &str, &str)>> = vec![Vec::new(); physical.len()];
    for declaration in &declarations {
        for (pin, expression) in &declaration.bits {
            on_net[net_index[pin.net.as_str()]].push((pin, expression, declaration.keyword));
        }
    }
    let mut signals = vec![String::new(); physical.len()];
    let mut wires = Vec::new();
    let mut assigns = Vec::new();
    let mut renamed: HashSet<String> = HashSet::new();
    for (n, net) in physical.iter().enumerate() {
        if !kept[n] {
            continue;
        }
        let ports = &on_net[n];
        let mut inouts = (0..ports.len()).filter(|&i| ports[i].2 == "inout");
        let inout = inouts.next();
        if let (Some(first), Some(second)) = (inout, inouts.next()) {
            return Err(VerilogError::InoutShort {
                net: net.name.to_owned(),
                first: ports[first].0.name.clone(),
                second: ports[second].0.name.clone(),
            });
        }
        let base = inout.or_else(|| ports.iter().position(|(pin, _, _)| pin.name == net.name));
        signals[n] = match base {
            Some(base) => ports[base].1.to_owned(),
            None => {
                let mut name = net.name.to_owned();
                if taken.contains(net.name) {
                    let mut suffix = 0_u64;
                    while taken.contains(name.as_str())
                        || net_index.contains_key(name.as_str())
                        || renamed.contains(&name)
                    {
                        suffix += 1;
                        name = format!("{}${suffix}", net.name);
                    }
                    report.diagnose(
                        "net_renamed",
                        net.name,
                        format!("a port or an instance has the name; the wire is {name}"),
                    );
                    renamed.insert(name.clone());
                }
                let wire = identifier(&name).into_owned();
                wires.push(wire.clone());
                wire
            }
        };
        // Whether an input port already drives the net.
        let mut driven = base.is_some_and(|base| ports[base].2 == "input");
        for (i, (pin, expression, keyword)) in ports.iter().enumerate() {
            if base == Some(i) {
                continue;
            }
            let signal = &signals[n];
            assigns.push(if *keyword == "input" {
                format!("{signal} = {expression}")
            } else {
                format!("{expression} = {signal}")
            });
            if *keyword == "input" {
                if driven {
                    report.diagnose(
                        "inputs_shorted",
                        &pin.name,
                        "two input ports are on one net",
                    );
                }
                driven = true;
            }
        }
    }

    let mut text = format!("module {}", identifier(&design.name));
    if !declarations.is_empty() {
        let list: Vec<_> = declarations
            .iter()
            .map(|port| identifier(&port.name))
            .collect();
        text += &format!(" (\n  {}\n)", list.join(",\n  "));
    }
    text += ";\n";
    for port in &declarations {
        let range = port
            .range
            .map_or(String::new(), |(high, low)| format!(" [{high}:{low}]"));
        text += &format!("  {}{range} {};\n", port.keyword, identifier(&port.name));
        match port.keyword {
            "input" => report.inputs += 1,
            "output" => report.outputs += 1,
            _ => report.inouts += 1,
        }
        report.buses += usize::from(port.range.is_some());
        report.port_bits += port.bits.len();
    }
    let mut open = OpenBits {
        taken: &taken,
        nets: &net_index,
        used: renamed,
        wires,
    };
    let mut body = String::new();
    for (component, instance) in design.components.iter().zip(&instances) {
        if !instance.emitted {
            report.skipped_physical += 1;
            continue;
        }
        report.instances += 1;
        check_name("macro", &component.model)?;
        let connections = connections(
            &component.name,
            instance,
            &signals,
            cells,
            options,
            &mut open,
            &mut report,
        )?;
        body += &format!(
            "  {} {} ({});\n",
            identifier(&component.model),
            identifier(&component.name),
            connections.join(", ")
        );
    }
    report.wires = open.wires.len();
    report.assigns = assigns.len();
    for wire in open.wires {
        text += &format!("  wire {wire};\n");
    }
    for assign in assigns {
        text += &format!("  assign {assign};\n");
    }
    text += &body;
    text += "endmodule\n";
    Ok(Netlist {
        verilog: text,
        report,
    })
}

/// The wires of the module, and the names a new one must avoid.
struct OpenBits<'a> {
    taken: &'a HashSet<&'a str>,
    nets: &'a HashMap<&'a str, usize>,
    used: HashSet<String>,
    wires: Vec<String>,
}

impl OpenBits<'_> {
    /// Declares a wire that nothing else is on, for one open bit of a pin.
    fn declare(&mut self, stem: &str) -> String {
        let mut suffix = 0_u64;
        let mut name = format!("{stem}$nc");
        while self.taken.contains(name.as_str())
            || self.nets.contains_key(name.as_str())
            || self.used.contains(&name)
        {
            suffix += 1;
            name = format!("{stem}$nc{suffix}");
        }
        let wire = identifier(&name).into_owned();
        self.used.insert(name);
        self.wires.push(wire.clone());
        wire
    }
}

fn check_name(kind: &'static str, name: &str) -> Result<(), VerilogError> {
    if writable(name) {
        Ok(())
    } else {
        Err(VerilogError::UnwritableName {
            kind,
            name: name.to_owned(),
        })
    }
}

fn is_supply_pin(purpose: PinUse) -> bool {
    matches!(purpose, PinUse::Power | PinUse::Ground)
}

/// The macro and the fate of every component, in `COMPONENTS` order.
fn instances<'a>(
    design: &Design,
    library: &'a Technology,
    options: &Options,
) -> Result<Vec<Instance<'a>>, VerilogError> {
    let macros = library.macro_index();
    design
        .components
        .iter()
        .map(|component| {
            let macro_ = macros
                .get(component.model.as_str())
                .copied()
                .flatten()
                .ok_or_else(|| VerilogError::Macro {
                    component: component.name.clone(),
                    model: component.model.clone(),
                })?;
            let physical = component.options.source == Some(ComponentSource::Dist)
                && macro_.pins.iter().all(|pin| is_supply_pin(pin.purpose));
            Ok(Instance {
                macro_,
                emitted: options.include_physical || !physical,
                nets: vec![None; macro_.pins.len()],
            })
        })
        .collect()
}

/// The pin of `macro_` that a connection names: as written, or as the bus bit
/// it is by the design's bus bit characters.
fn macro_pin(design: &Design, macro_: &Macro, name: &str) -> Option<usize> {
    let find = |name: &str| macro_.pins.iter().position(|pin| pin.name == name);
    find(name).or_else(|| {
        let (stem, index) = bus_bit(name, design.busbit_chars)?;
        find(&format!("{stem}[{index}]"))
    })
}

/// The members of each bus of `names` that can be one vector: its indices
/// contiguous and no name equal to its stem. Each stem maps to its
/// `(index, position)` pairs, the greatest index first; `None` for a stem
/// whose bits stay scalars.
fn buses<'a>(
    names: &[&'a str],
    busbit: (char, char),
) -> HashMap<&'a str, Option<Vec<(u32, usize)>>> {
    let scalars: HashSet<&str> = names.iter().copied().collect();
    let mut members: HashMap<&str, Vec<(u32, usize)>> = HashMap::new();
    for (position, name) in names.iter().enumerate() {
        if let Some((stem, index)) = bus_bit(name, busbit) {
            members.entry(stem).or_default().push((index, position));
        }
    }
    members
        .into_iter()
        .map(|(stem, mut bits)| {
            bits.sort_unstable_by(|a, b| b.cmp(a));
            let contiguous = bits.windows(2).all(|pair| pair[0].0 - pair[1].0 == 1);
            let vector = contiguous && !scalars.contains(stem);
            (stem, vector.then_some(bits))
        })
        .collect()
}

/// The port declarations of the emitted `pins`, in `PINS` order, a vector at
/// its first bit.
fn declarations<'a>(
    design: &Design,
    pins: &[&'a Pin],
    report: &mut Report,
) -> Result<Vec<Declaration<'a>>, VerilogError> {
    let keywords: Vec<&'static str> = pins
        .iter()
        .map(|pin| match pin.direction {
            Some(PinDirection::Input) => "input",
            Some(PinDirection::Output) => "output",
            Some(PinDirection::Inout) => "inout",
            Some(PinDirection::Feedthru) => {
                report.diagnose("feedthru_as_inout", &pin.name, "FEEDTHRU is written inout");
                "inout"
            }
            None => {
                report.diagnose(
                    "direction_missing",
                    &pin.name,
                    "a pin without DIRECTION is written inout",
                );
                "inout"
            }
        })
        .collect();
    let names: Vec<&str> = pins.iter().map(|pin| pin.name.as_str()).collect();
    let buses = buses(&names, design.busbit_chars);
    let mut declared: HashSet<&str> = HashSet::new();
    let mut ungrouped: HashSet<&str> = HashSet::new();
    let mut declarations = Vec::new();
    for (position, pin) in pins.iter().enumerate() {
        check_name("pin", &pin.name)?;
        let bit = bus_bit(&pin.name, design.busbit_chars);
        if let Some((stem, _)) = bit {
            let vector = buses[stem].as_ref().filter(|bits| {
                bits.iter()
                    .all(|&(_, member)| keywords[member] == keywords[bits[0].1])
            });
            if let Some(bits) = vector {
                if declared.insert(stem) {
                    declarations.push(Declaration {
                        name: stem.to_owned(),
                        keyword: keywords[position],
                        range: Some((bits[0].0, bits[bits.len() - 1].0)),
                        bits: bits
                            .iter()
                            .map(|&(index, member)| {
                                (pins[member], format!("{}[{index}]", identifier(stem)))
                            })
                            .collect(),
                    });
                }
                continue;
            }
            if ungrouped.insert(stem) {
                report.diagnose(
                    "bus_not_grouped",
                    stem,
                    "the bits are not one contiguous vector of one direction; each is a scalar",
                );
            }
        }
        // A scalar bit is spelled with `[` and `]`, as `ariadne-check` reads it.
        let name = bit.map_or_else(
            || pin.name.clone(),
            |(stem, index)| format!("{stem}[{index}]"),
        );
        declarations.push(Declaration {
            bits: vec![(*pin, identifier(&name).into_owned())],
            name,
            keyword: keywords[position],
            range: None,
        });
    }
    Ok(declarations)
}

/// The named port connections of one instance, in macro pin order, a vector
/// at its first bit.
fn connections(
    component: &str,
    instance: &Instance<'_>,
    signals: &[String],
    cells: &CellBuses,
    options: &Options,
    open: &mut OpenBits<'_>,
    report: &mut Report,
) -> Result<Vec<String>, VerilogError> {
    let (names, nets): (Vec<&str>, Vec<Option<usize>>) = instance
        .macro_
        .pins
        .iter()
        .zip(&instance.nets)
        .filter(|(pin, _)| options.include_pg || !is_supply_pin(pin.purpose))
        .map(|(pin, net)| (pin.name.as_str(), *net))
        .unzip();
    let buses = buses(&names, ('[', ']'));
    let mut done: HashSet<&str> = HashSet::new();
    let mut connections = Vec::new();
    for (position, name) in names.iter().enumerate() {
        check_name("macro pin", name)?;
        let bus =
            bus_bit(name, ('[', ']')).and_then(|(stem, _)| Some((stem, buses[stem].as_ref()?)));
        if let Some((stem, bits)) = bus {
            if !done.insert(stem) || bits.iter().all(|&(_, member)| nets[member].is_none()) {
                continue;
            }
            let model = &instance.macro_.name;
            let (high, low) = (bits[0].0, bits[bits.len() - 1].0);
            let ascending = if high == low {
                false
            } else {
                cells
                    .ascending(model, stem, low, high)
                    .ok_or_else(|| VerilogError::BusRange {
                        component: component.to_owned(),
                        model: model.clone(),
                        pin: stem.to_owned(),
                    })?
            };
            // Leftmost first: `bits` has the greatest index first.
            let mut ordered = bits.clone();
            if ascending {
                ordered.reverse();
            }
            let mut partial = false;
            let values: Vec<String> = ordered
                .iter()
                .map(|&(index, member)| {
                    if let Some(net) = nets[member] {
                        return signals[net].clone();
                    }
                    partial = true;
                    // A constant is legal on an input only.
                    let input = instance.macro_.pins.iter().any(|pin| {
                        pin.name == names[member] && pin.direction == MacroDirection::Input
                    });
                    if input {
                        "1'bz".to_owned()
                    } else {
                        open.declare(&format!("{component}.{stem}[{index}]"))
                    }
                })
                .collect();
            if partial {
                report.diagnose(
                    "bus_pin_partially_connected",
                    &format!("{component} {stem}"),
                    "an unconnected input bit is 1'bz, any other a wire of its own",
                );
            }
            connections.push(format!(".{}({{{}}})", identifier(stem), values.join(", ")));
        } else if let Some(net) = nets[position] {
            connections.push(format!(".{}({})", identifier(name), signals[net]));
        }
    }
    Ok(connections)
}
