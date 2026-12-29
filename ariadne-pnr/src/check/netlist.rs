//! The structural netlist of one module, read from the design that Yosys
//! exports with `write_json` after `hierarchy -check -top`, with nothing
//! optimised away, so that a cell that drives nothing is still read:
//! `ports` and `cells` map each pin to its bits, least significant bit first,
//! and one integer is one electrical net. A bit given as a string is the
//! constant it is tied to. A port, or a pin of a cell's module, declared as a
//! range whose least index is not 0 carries `offset`, and an ascending range
//! `upto`: bit `i` of `n` is then `offset + i`, or `offset + n - 1 - i`. The
//! connections of an instance carry no numbering, so a pin of an instance
//! takes it from the port of the cell's module. A `[0:0]` range has neither
//! key: the module's `netnames` entry for the port carries the attribute
//! `single_bit_vector` instead. Nothing of the Verilog itself
//! is read here, so the judge of a submission shares no netlist reader with
//! the tool that wrote it.
use super::json::Value;
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Bit {
    Net(i64),
    Const(String),
}

/// How a declaration numbers the bits of a port or of a pin of an instance:
/// bit `i` of `n` is `offset + i`, or `offset + n - 1 - i` when the range
/// ascends.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Numbering {
    /// The least index the range declares, 0 for a scalar.
    pub offset: i64,
    /// Whether the range ascends, its last index being its least significant
    /// bit.
    pub upto: bool,
    /// Whether a declaration of one bit is a range, such as `[0:0]`, and not
    /// a scalar.
    pub single_bit_vector: bool,
}

impl Numbering {
    /// The numbering the port `name` of a Yosys module declares: a scalar and
    /// a range that starts at 0 carry neither key, and the module's net of
    /// that name tells a one-bit range from a scalar.
    fn of(module: &Value, name: &str, port: &Value) -> Result<Self, String> {
        let integer = |key: &str| match port.get(key) {
            None => Ok(0),
            Some(Value::Int(value)) => Ok(*value),
            Some(_) => Err(format!("port: {key} must be an integer")),
        };
        Ok(Self {
            offset: integer("offset")?,
            upto: integer("upto")? != 0,
            single_bit_vector: module
                .get("netnames")
                .and_then(|nets| nets.get(name))
                .and_then(|net| net.get("attributes"))
                .and_then(|attributes| attributes.get("single_bit_vector"))
                .is_some(),
        })
    }

    /// The endpoint of bit `index` among `width` bits of `stem`: a scalar is
    /// bare, and a bit of a range is `stem[i]` at its declared index.
    fn endpoint(&self, stem: &str, index: usize, width: usize) -> String {
        if width == 1 && self.offset == 0 && !self.upto && !self.single_bit_vector {
            return stem.to_owned();
        }
        let index = if self.upto {
            width as i64 - 1 - index as i64
        } else {
            index as i64
        };
        format!("{stem}[{}]", self.offset + index)
    }
}

/// A pin of an instance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Pin {
    pub name: String,
    /// The bits it connects, least significant bit first.
    pub bits: Vec<Bit>,
    pub numbering: Numbering,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Instance {
    pub name: String,
    pub cell: String,
    pub connections: Vec<Pin>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Port {
    pub name: String,
    pub direction: String,
    pub bits: Vec<Bit>,
    pub numbering: Numbering,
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
                name: source_name(name),
                direction: port.string("direction", "port")?.to_ascii_lowercase(),
                numbering: Numbering::of(module, name, port)?,
                bits: bits(port.get("bits").ok_or("port has no bits")?)?,
            });
        }
        let mut instances = Vec::new();
        let list = module.get("cells").ok_or("the module has no cells")?;
        for (name, cell) in list.as_object().ok_or("cells must be an object")? {
            let cell_type = cell.string("type", "cell")?;
            let module = match modules.get(cell_type) {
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
                module => module,
            };
            let declared = module.and_then(|module| {
                let ports = module.get("ports").and_then(Value::as_object)?;
                Some((module, ports))
            });
            let mut connections = Vec::new();
            let list = cell.get("connections").ok_or("cell has no connections")?;
            for (pin, value) in list.as_object().ok_or("connections must be an object")? {
                let port = declared.and_then(|(module, ports)| {
                    ports
                        .iter()
                        .find(|(port, _)| port == pin)
                        .map(|(_, port)| (module, port))
                });
                let numbering = match port {
                    Some((module, port)) => Numbering::of(module, pin, port)?,
                    None => Numbering::default(),
                };
                connections.push(Pin {
                    name: source_name(pin),
                    numbering,
                    bits: bits(value)?,
                });
            }
            instances.push(Instance {
                name: source_name(name),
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
            instance.connections.iter().map(move |pin| {
                (
                    format!("{} {}", instance.name, pin.name),
                    pin.bits.as_slice(),
                    &pin.numbering,
                )
            })
        });
        let ports = self.ports.iter().map(|port| {
            (
                format!("PIN {}", port.name),
                port.bits.as_slice(),
                &port.numbering,
            )
        });
        instances.chain(ports).flat_map(|(stem, bits, numbering)| {
            bits.iter()
                .enumerate()
                .map(move |(index, bit)| (bit, numbering.endpoint(&stem, index, bits.len())))
        })
    }
}

/// A name as the source spells it. Yosys reports a user's identifier that
/// begins with `$` or `\` with one more `\` before it, which tells it from
/// the names Yosys makes itself.
fn source_name(name: &str) -> String {
    match name.strip_prefix('\\') {
        Some(rest) if rest.starts_with(['$', '\\']) => rest.to_owned(),
        _ => name.to_owned(),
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

    /// A design in the form Yosys writes for ports declared `[2:1]`, `[1:2]`,
    /// `[3:3]` and `[-1:0]` and for a blackbox whose pins are declared `[4:3]`
    /// and `[7:7]`: a range that does not start at 0 carries `offset`, an
    /// ascending one `upto`, on a port of the module or on the port of the
    /// cell's module.
    fn offset_design() -> Value {
        json::parse(
            r#"{"modules": {
              "BB": {"attributes": {"blackbox": "01"},
                     "ports": {"A": {"direction": "input", "bits": [2, 3], "offset": 3},
                               "Y": {"direction": "output", "bits": [4], "offset": 7}}},
              "top": {"ports": {"d": {"direction": "input", "bits": [5, 6], "offset": 1},
                                "a": {"direction": "input", "bits": [8, 9], "offset": 1, "upto": 1},
                                "z": {"direction": "input", "bits": [11, 12], "offset": -1, "upto": 1},
                                "t": {"direction": "output", "bits": [4], "offset": 3},
                                "s": {"direction": "input", "bits": [10]}},
                      "cells": {"u0": {"type": "BB", "connections": {"A": [6, 5], "Y": [4]}},
                                "u1": {"type": "BB", "connections": {"A": [9, 8], "Y": []}}}}}}"#,
        )
        .unwrap()
    }

    #[test]
    fn a_bus_keeps_the_indices_it_declares() {
        let netlist = Netlist::from_yosys(&offset_design(), "top").unwrap();
        let nets = netlist.nets();
        assert_eq!(nets[&4], ["PIN t[3]", "u0 Y[7]"]);
        assert_eq!(nets[&5], ["PIN d[1]", "u0 A[4]"]);
        assert_eq!(nets[&6], ["PIN d[2]", "u0 A[3]"]);
        assert_eq!(nets[&8], ["PIN a[2]", "u1 A[4]"]);
        assert_eq!(nets[&9], ["PIN a[1]", "u1 A[3]"]);
        assert_eq!(nets[&10], ["PIN s"], "a scalar stays bare");
        assert_eq!(nets[&11], ["PIN z[0]"], "an index may be negative");
        assert_eq!(nets[&12], ["PIN z[-1]"]);
    }

    /// A design in the form Yosys writes for one-bit ports declared `[0:0]`
    /// beside scalars, on the module and on a black-box cell: the two differ
    /// only in the attributes of their `netnames` entries.
    #[test]
    fn a_one_bit_range_from_zero_is_not_a_scalar() {
        let design = json::parse(
            r#"{"modules": {
              "BB": {"attributes": {"blackbox": "00000000000000000000000000000001"},
                     "ports": {"A": {"direction": "input", "bits": [2]},
                               "B": {"direction": "input", "bits": [3]}},
                     "netnames": {"A": {"bits": [2], "attributes": {"single_bit_vector": "00000000000000000000000000000001"}},
                                  "B": {"bits": [3], "attributes": {}}}},
              "top": {"ports": {"a": {"direction": "input", "bits": [4]},
                                "b": {"direction": "input", "bits": [5]}},
                      "cells": {"u0": {"type": "BB", "connections": {"A": [4], "B": [5]}}},
                      "netnames": {"a": {"bits": [4], "attributes": {"single_bit_vector": "00000000000000000000000000000001"}},
                                   "b": {"bits": [5], "attributes": {}}}}}}"#,
        )
        .unwrap();
        let nets = Netlist::from_yosys(&design, "top").unwrap().nets();
        assert_eq!(nets[&4], ["PIN a[0]", "u0 A[0]"]);
        assert_eq!(nets[&5], ["PIN b", "u0 B"]);
    }

    #[test]
    fn an_offset_that_is_not_an_integer_is_refused() {
        for (port, complaint) in [
            (
                r#""direction": "input", "bits": [1], "offset": "one""#,
                "offset",
            ),
            (r#""direction": "input", "bits": [1], "upto": true"#, "upto"),
        ] {
            let text = format!(
                r#"{{"modules": {{"top": {{"ports": {{"d": {{{port}}}}}, "cells": {{}}}}}}}}"#
            );
            let error = Netlist::from_yosys(&json::parse(&text).unwrap(), "top").unwrap_err();
            assert!(error.contains(complaint), "{error}");
        }
    }

    #[test]
    fn a_name_yosys_marks_reads_as_the_source_spells_it() {
        for (reported, name) in [
            (r"\$abc$1$u0", "$abc$1$u0"),
            (r"\\lead", r"\lead"),
            (r"a\[0\]", r"a\[0\]"),
            (r"\plain", r"\plain"),
            ("$paramod", "$paramod"),
        ] {
            assert_eq!(source_name(reported), name);
        }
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
