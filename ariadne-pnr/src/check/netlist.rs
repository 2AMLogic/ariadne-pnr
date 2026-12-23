//! The structural netlist of one module, read from the design that Yosys
//! exports with `write_json` after `hierarchy -check -top` and `opt_clean`:
//! `ports` and `cells` map each pin to its bits, least significant bit first,
//! and one integer is one electrical net. A bit given as a string is the
//! constant it is tied to. Nothing of the Verilog itself is read here, so the
//! judge of a submission shares no netlist reader with the tool that wrote it.
use super::json::Value;
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Bit {
    Net(i64),
    Const(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Instance {
    pub name: String,
    pub cell: String,
    /// Each pin and the bits it connects, least significant bit first.
    pub connections: Vec<(String, Vec<Bit>)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Port {
    pub name: String,
    pub direction: String,
    pub bits: Vec<Bit>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Netlist {
    pub ports: Vec<Port>,
    pub instances: Vec<Instance>,
}

impl Netlist {
    /// The module `top` of a Yosys design.
    pub(crate) fn from_yosys(design: &Value, top: &str) -> Result<Self, String> {
        let modules = design.get("modules").ok_or("the design has no modules")?;
        let module = modules
            .get(top)
            .ok_or_else(|| format!("the design has no module {top}"))?;
        let mut ports = Vec::new();
        let list = module.get("ports").ok_or("the module has no ports")?;
        for (name, port) in list.as_object().ok_or("ports must be an object")? {
            ports.push(Port {
                name: name.clone(),
                direction: port.string("direction", "port")?.to_ascii_lowercase(),
                bits: bits(port.get("bits").ok_or("port has no bits")?)?,
            });
        }
        let mut instances = Vec::new();
        let list = module.get("cells").ok_or("the module has no cells")?;
        for (name, cell) in list.as_object().ok_or("cells must be an object")? {
            let cell_type = cell.string("type", "cell")?;
            match modules.get(cell_type) {
                Some(nested)
                    if nested
                        .get("attributes")
                        .and_then(|a| a.get("blackbox"))
                        .is_none() =>
                {
                    return Err(format!(
                        "instance {name} is of module {cell_type}, which has logic: a hierarchical netlist is unsupported"
                    ));
                }
                _ => {}
            }
            let mut connections = Vec::new();
            let list = cell.get("connections").ok_or("cell has no connections")?;
            for (pin, value) in list.as_object().ok_or("connections must be an object")? {
                connections.push((pin.clone(), bits(value)?));
            }
            instances.push(Instance {
                name: name.clone(),
                cell: cell_type.to_owned(),
                connections,
            });
        }
        Ok(Self { ports, instances })
    }

    pub(crate) fn instance(&self, name: &str) -> Option<&Instance> {
        self.instances.iter().find(|instance| instance.name == name)
    }

    /// Each electrical net and the endpoints on it, sorted: `instance pin`,
    /// `instance pin[i]`, `PIN port` or `PIN port[i]`.
    pub(crate) fn nets(&self) -> BTreeMap<i64, Vec<String>> {
        let mut nets: BTreeMap<i64, Vec<String>> = BTreeMap::new();
        for (bit, endpoint) in self.endpoints() {
            if let Bit::Net(net) = bit {
                nets.entry(*net).or_default().push(endpoint);
            }
        }
        for endpoints in nets.values_mut() {
            endpoints.sort();
        }
        nets
    }

    /// The pin endpoints tied to a constant, each with that constant.
    pub(crate) fn constants(&self) -> Vec<(String, String)> {
        self.endpoints()
            .filter_map(|(bit, endpoint)| match bit {
                Bit::Const(value) => Some((endpoint, value.clone())),
                Bit::Net(_) => None,
            })
            .collect()
    }

    /// Every pin endpoint of the module with the bit it connects.
    fn endpoints(&self) -> impl Iterator<Item = (&Bit, String)> {
        let instances = self.instances.iter().flat_map(|instance| {
            instance
                .connections
                .iter()
                .map(move |(pin, bits)| (instance.name.as_str(), pin.as_str(), bits.as_slice()))
        });
        let ports = self
            .ports
            .iter()
            .map(|port| (port.name.as_str(), "", port.bits.as_slice()));
        instances.chain(ports).flat_map(|(name, pin, bits)| {
            let subject = if pin.is_empty() {
                format!("PIN {name}")
            } else {
                name.to_owned()
            };
            let single = bits.len() == 1;
            bits.iter()
                .enumerate()
                .map(move |(index, bit)| (bit, endpoint(&subject, pin, index, single)))
        })
    }
}

/// `subject pin` or `subject pin[index]`; an empty pin is a port's own bit.
fn endpoint(subject: &str, pin: &str, index: usize, single: bool) -> String {
    if pin.is_empty() && single {
        subject.to_owned()
    } else if pin.is_empty() {
        format!("{subject}[{index}]")
    } else if single {
        format!("{subject} {pin}")
    } else {
        format!("{subject} {pin}[{index}]")
    }
}

fn bits(value: &Value) -> Result<Vec<Bit>, String> {
    value
        .as_array()
        .ok_or("bits must be an array")?
        .iter()
        .map(|item| match item {
            Value::Int(net) => Ok(Bit::Net(*net)),
            Value::String(text) => Ok(Bit::Const(text.clone())),
            _ => Err("a bit is an integer or a string".to_owned()),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check::json;

    fn design() -> Value {
        json::parse(
            r#"{"modules": {
              "INV": {"attributes": {"blackbox": "01"}, "ports": {"A": {"direction": "input", "bits": [2]}, "Y": {"direction": "output", "bits": [3]}}},
              "top": {"ports": {"d": {"direction": "input", "bits": [2, 3]}, "q": {"direction": "output", "bits": [5]}},
                      "cells": {"u0": {"type": "INV", "connections": {"A": [3], "Y": [5]}},
                                "u1": {"type": "INV", "connections": {"A": ["0"], "Y": [9]}}}}}}"#,
        )
        .unwrap()
    }

    #[test]
    fn nets_join_endpoints_by_bit() {
        let netlist = Netlist::from_yosys(&design(), "top").unwrap();
        assert_eq!(netlist.nets()[&3], ["PIN d[1]", "u0 A"]);
        assert_eq!(netlist.nets()[&5], ["PIN q", "u0 Y"]);
        assert_eq!(netlist.constants(), [("u1 A".to_owned(), "0".to_owned())]);
        assert!(netlist.instance("u1").is_some());
        assert_eq!(netlist.ports[0].direction, "input");
    }

    #[test]
    fn rejects_missing_or_hierarchical_modules() {
        assert!(Netlist::from_yosys(&design(), "missing").is_err());
        let nested = json::parse(
            r#"{"modules": {"sub": {"ports": {}, "cells": {}}, "top": {"ports": {}, "cells": {"u": {"type": "sub", "connections": {}}}}}}"#,
        )
        .unwrap();
        assert!(Netlist::from_yosys(&nested, "top")
            .unwrap_err()
            .contains("hierarchical"));
        let unknown = json::parse(
            r#"{"modules": {"top": {"ports": {}, "cells": {"u": {"type": "sub", "connections": {}}}}}}"#,
        )
        .unwrap();
        assert!(Netlist::from_yosys(&unknown, "top").is_ok());
    }
}
