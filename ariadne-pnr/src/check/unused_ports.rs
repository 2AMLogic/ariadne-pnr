//! Top-level ports connected to nothing and supply nets, and the gaps of a
//! `klt sta` report that are theirs alone. A supply net is no signal net: a
//! signal SPEF has no parasitics to give it, yet `klt sta` counts it as a net
//! the SPEF does not name. An unused port has a net with no wire between two
//! things, so a SPEF has no parasitics to give it and no path ends on it,
//! yet `klt sta` counts it: its net as one the SPEF does not name, an input
//! as a driver without parasitics and an output as an unconstrained
//! endpoint. A gap is set aside only when the report lists every item of it
//! and the submitted DEF shows each one to be such a port.
use super::json::Value;
use crate::def::{Connection, Design, PinDirection, Use};
use std::collections::{BTreeMap, BTreeSet};

/// The unused ports of a design, by the unescaped names `klt sta` reports.
#[derive(Debug, Default)]
pub(crate) struct UnusedPorts {
    /// The nets whose only endpoint is one port.
    nets: BTreeSet<String>,
    /// The input and inout ports on those nets, which drive them.
    drivers: BTreeMap<String, String>,
    /// The output and inout ports on those nets, which paths would end on.
    loads: BTreeSet<String>,
    /// The `SPECIALNETS` of `USE POWER` or `USE GROUND` that `NETS` does not
    /// also name.
    supplies: BTreeSet<String>,
}

/// The nets a SPEF was let off naming, by why.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SetAside {
    pub(crate) unused_port_nets: usize,
    pub(crate) supply_nets: usize,
}

/// A DEF name as OpenSTA prints it in most places: without the escapes.
fn unescaped(name: &str) -> String {
    name.replace('\\', "")
}

impl UnusedPorts {
    /// The ports of `design` that share their net with no other port and no
    /// component pin. A name two DEF spellings unescape to is left out, so a
    /// reported name never stands for more than the port it was checked
    /// against.
    pub(crate) fn of(design: &Design) -> Self {
        let every_net = || design.nets.iter().chain(&design.special_nets);
        let mut spellings: BTreeMap<String, BTreeSet<&str>> = BTreeMap::new();
        let mut port_spellings: BTreeMap<String, usize> = BTreeMap::new();
        for name in every_net()
            .map(|net| &net.name)
            .chain(design.pins.iter().map(|pin| &pin.net))
        {
            spellings.entry(unescaped(name)).or_default().insert(name);
        }
        let mut ports_on: BTreeMap<&str, usize> = BTreeMap::new();
        for pin in &design.pins {
            *ports_on.entry(&pin.net).or_default() += 1;
            *port_spellings.entry(unescaped(&pin.name)).or_default() += 1;
        }
        // The nets each port is named on by a `( PIN name )` connection, and
        // the nets with any other endpoint than a port of their own.
        let mut wired: BTreeSet<&str> = design
            .special_nets
            .iter()
            .map(|net| net.name.as_str())
            .collect();
        let own: BTreeSet<(&str, &str)> = design
            .pins
            .iter()
            .map(|pin| (pin.net.as_str(), pin.name.as_str()))
            .collect();
        let mut elsewhere: BTreeSet<&str> = BTreeSet::new();
        for net in every_net() {
            for connection in &net.connections {
                match connection {
                    Connection::Pin(pin) if own.contains(&(&net.name, pin)) => {}
                    Connection::Pin(pin) => {
                        wired.insert(&net.name);
                        elsewhere.insert(pin);
                    }
                    Connection::Component { .. } => {
                        wired.insert(&net.name);
                    }
                }
            }
        }
        let mut unused = Self::default();
        for pin in &design.pins {
            let (net, name) = (unescaped(&pin.net), unescaped(&pin.name));
            if pin.special
                || ports_on[pin.net.as_str()] != 1
                || wired.contains(pin.net.as_str())
                || elsewhere.contains(pin.name.as_str())
                || spellings[&net].len() != 1
                || port_spellings[&name] != 1
            {
                continue;
            }
            unused.nets.insert(net.clone());
            match pin.direction {
                Some(PinDirection::Input) => {
                    unused.drivers.insert(name, net);
                }
                Some(PinDirection::Output) => {
                    unused.loads.insert(name);
                }
                Some(PinDirection::Inout) => {
                    unused.drivers.insert(name.clone(), net);
                    unused.loads.insert(name);
                }
                Some(PinDirection::Feedthru) | None => {}
            }
        }
        let regular: BTreeSet<String> =
            design.nets.iter().map(|net| unescaped(&net.name)).collect();
        unused.supplies = design
            .special_nets
            .iter()
            .filter(|net| matches!(net.purpose, Some(Use::Power | Use::Ground)))
            .map(|net| unescaped(&net.name))
            .filter(|name| spellings[name].len() == 1 && !regular.contains(name))
            .collect();
        unused
    }

    /// The nets the SPEF does not annotate, when that is all an incomplete
    /// `spef_annotation` block holds against it: no reader warning, delays
    /// the SPEF changed, every missing net a supply net or the net of an
    /// unused port and every driver without parasitics, floating instance
    /// outputs aside, such a port. So a signal net passed off as a supply
    /// is still refused for its driver. `None` for any other account, including
    /// one with a field absent or a sample shorter than its count.
    pub(crate) fn explain_annotation(&self, annotation: &Value) -> Option<SetAside> {
        let count = |key: &str| annotation.get(key).and_then(Value::as_int);
        if count("reader_warning_count") != Some(0)
            || annotation.get("delay_changed").and_then(Value::as_bool) != Some(true)
        {
            return None;
        }
        let missing = names(annotation.get("design_nets_missing_sample")?)?;
        let gap = count("design_nets_total")?.checked_sub(count("design_nets_annotated")?)?;
        if missing.is_empty()
            || i64::try_from(missing.len()) != Ok(gap)
            || !missing
                .iter()
                .all(|net| self.nets.contains(net) || self.supplies.contains(net))
        {
            return None;
        }
        let drivers = names(annotation.get("unannotated_driver_sample")?)?;
        let gating =
            count("unannotated_driver_count")?.checked_sub(count("floating_driver_count")?)?;
        if i64::try_from(drivers.len()) != Ok(gating)
            || !drivers.iter().all(|port| {
                self.drivers
                    .get(port)
                    .is_some_and(|net| missing.contains(net))
            })
        {
            return None;
        }
        let supply_nets = missing.intersection(&self.supplies).count();
        Some(SetAside {
            unused_port_nets: missing.len() - supply_nets,
            supply_nets,
        })
    }

    /// Whether incomplete `constraint_completeness` holds nothing but unused
    /// ports as unconstrained endpoints: every register clocked, and the
    /// whole list of endpoints given.
    pub(crate) fn explain_constraints(&self, completeness: &Value) -> bool {
        let found = |check: &str| {
            let block = completeness.get(check)?;
            (block.get("status")?.as_str()? == "ok").then_some(block)
        };
        let count = |block: &Value| block.get("count").and_then(Value::as_int);
        if found("unclocked_registers").and_then(count) != Some(0) {
            return false;
        }
        let Some(endpoints) = found("unconstrained_endpoints") else {
            return false;
        };
        let Some(sample) = endpoints.get("sample").and_then(names) else {
            return false;
        };
        endpoints.get("truncated").and_then(Value::as_bool) == Some(false)
            && !sample.is_empty()
            && count(endpoints) == i64::try_from(sample.len()).ok()
            && sample.iter().all(|port| self.loads.contains(port))
    }
}

/// A report's list of names, unescaped, or `None` when it is not a list of
/// distinct strings.
fn names(list: &Value) -> Option<BTreeSet<String>> {
    let list = list.as_array()?;
    let names: BTreeSet<String> = list
        .iter()
        .map(|name| name.as_str().map(unescaped))
        .collect::<Option<_>>()?;
    (names.len() == list.len()).then_some(names)
}
