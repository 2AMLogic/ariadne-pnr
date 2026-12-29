//! The request document of [`super::buffer::insert`]: a [`REQUEST_SCHEMA`]
//! JSON object read into a [`Request`]. It is untrusted input: an unknown
//! key, a wrong type, a duplicate or a missing field is
//! [`RequestError::Format`] and never a default. The document states every
//! field of the request; whether the values are in range is
//! [`insert`](super::buffer::insert)'s to judge, with its typed errors.
//!
//! # Schema `ariadne-pnr/cts-request/1`
//!
//! ```text
//! {
//!   "schema": "ariadne-pnr/cts-request/1",
//!   "net": "clk",
//!   "wire": { "resistance_ohm_per_dbu": 1.0, "capacitance_ff_per_dbu": 1e-4 },
//!   "buffers": [
//!     { "cell": "CtsBuf", "input": "A", "output": "Z",
//!       "input_capacitance_ff": 1.0, "drive_resistance_ohm": 1.0,
//!       "intrinsic_delay_fs": 10.0, "max_load_ff": 6.0 }
//!   ],
//!   "pin_capacitance_ff": [ { "cell": "CtsFF", "pin": "CK", "capacitance_ff": 2.0 } ],
//!   "port_capacitance_ff": [ { "pin": "clk_in", "capacitance_ff": 2.0 } ]
//! }
//! ```
//!
//! Every key of the first three members is required but the lists. A buffer
//! is a [`BufferCell`] under the names of its fields; a pin capacitance is
//! one entry of [`Request::pin_capacitance_ff`] and a port capacitance one
//! of [`Request::port_capacitance_ff`], in the units of the module
//! documentation. The three lists may be absent or `null` and read as
//! empty, which [`insert`](super::buffer::insert) refuses for the buffers,
//! and a `(cell, pin)` pair or a pin may be named in one list once at most.
use super::buffer::{BufferCell, Request};
use super::Wire;
use crate::check::json::{self, Value};
use std::collections::HashMap;
use std::fmt;

/// The compatibility contract of the request, as the `schema` key spells it.
pub const REQUEST_SCHEMA: &str = "ariadne-pnr/cts-request/1";

/// Why a request document does not read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RequestError {
    /// The document is not the JSON the schema describes.
    Format(String),
    /// `schema` is not [`REQUEST_SCHEMA`].
    Schema(String),
}

impl fmt::Display for RequestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Format(message) => write!(f, "the request does not read: {message}"),
            Self::Schema(found) => {
                write!(f, "the request schema is {found}, not {REQUEST_SCHEMA}")
            }
        }
    }
}

impl std::error::Error for RequestError {}

impl Request {
    /// Reads one request document. It must fill the whole text and declare
    /// [`REQUEST_SCHEMA`].
    pub fn parse_json(text: &str) -> Result<Self, RequestError> {
        let value = json::parse(text).map_err(RequestError::Format)?;
        read(&value)
    }
}

const BUFFER_KEYS: [&str; 7] = [
    "cell",
    "input",
    "output",
    "input_capacitance_ff",
    "drive_resistance_ohm",
    "intrinsic_delay_fs",
    "max_load_ff",
];
const PIN_KEYS: [&str; 3] = ["cell", "pin", "capacitance_ff"];
const PORT_KEYS: [&str; 2] = ["pin", "capacitance_ff"];

fn read(value: &Value) -> Result<Request, RequestError> {
    object(
        value,
        "the request",
        &[
            "schema",
            "net",
            "wire",
            "buffers",
            "pin_capacitance_ff",
            "port_capacitance_ff",
        ],
    )
    .map_err(RequestError::Format)?;
    let schema = value
        .string("schema", "the request")
        .map_err(RequestError::Format)?;
    if schema != REQUEST_SCHEMA {
        return Err(RequestError::Schema(schema.to_owned()));
    }
    body(value).map_err(RequestError::Format)
}

fn body(value: &Value) -> Result<Request, String> {
    let wire = value.required("wire", "the request")?;
    object(
        wire,
        "wire",
        &["resistance_ohm_per_dbu", "capacitance_ff_per_dbu"],
    )?;
    let mut pin_capacitance_ff = HashMap::new();
    for entry in value.optional_array("pin_capacitance_ff", "the request")? {
        object(entry, "a pin capacitance", &PIN_KEYS)?;
        let key = (
            entry.string("cell", "a pin capacitance")?.to_owned(),
            entry.string("pin", "a pin capacitance")?.to_owned(),
        );
        let capacitance = number(entry, "a pin capacitance", "capacitance_ff")?;
        if pin_capacitance_ff.contains_key(&key) {
            return Err(format!(
                "a pin capacitance: pin {}/{} is named twice",
                key.0, key.1
            ));
        }
        pin_capacitance_ff.insert(key, capacitance);
    }
    let mut port_capacitance_ff = HashMap::new();
    for entry in value.optional_array("port_capacitance_ff", "the request")? {
        object(entry, "a port capacitance", &PORT_KEYS)?;
        let pin = entry.string("pin", "a port capacitance")?.to_owned();
        let capacitance = number(entry, "a port capacitance", "capacitance_ff")?;
        if port_capacitance_ff.contains_key(&pin) {
            return Err(format!("a port capacitance: pin {pin} is named twice"));
        }
        port_capacitance_ff.insert(pin, capacitance);
    }
    Ok(Request {
        net: value.string("net", "the request")?.to_owned(),
        wire: Wire {
            resistance: number(wire, "wire", "resistance_ohm_per_dbu")?,
            capacitance: number(wire, "wire", "capacitance_ff_per_dbu")?,
        },
        buffers: value
            .optional_array("buffers", "the request")?
            .iter()
            .map(buffer_cell)
            .collect::<Result<_, _>>()?,
        pin_capacitance_ff,
        port_capacitance_ff,
    })
}

fn buffer_cell(value: &Value) -> Result<BufferCell, String> {
    object(value, "a buffer cell", &BUFFER_KEYS)?;
    let role = "a buffer cell";
    let field = |name: &str| number(value, role, name);
    Ok(BufferCell {
        cell: value.string("cell", role)?.to_owned(),
        input: value.string("input", role)?.to_owned(),
        output: value.string("output", role)?.to_owned(),
        input_capacitance_ff: field("input_capacitance_ff")?,
        drive_resistance_ohm: field("drive_resistance_ohm")?,
        intrinsic_delay_fs: field("intrinsic_delay_fs")?,
        max_load_ff: field("max_load_ff")?,
    })
}

/// The object `value`, whose keys are all in `allowed` and distinct.
pub(crate) fn object(value: &Value, role: &str, allowed: &[&str]) -> Result<(), String> {
    value.keys(role, allowed, Some("appears twice"))
}

/// The finite number `key`.
pub(crate) fn number(value: &Value, role: &str, key: &str) -> Result<f64, String> {
    value
        .get(key)
        .and_then(Value::as_f64)
        .ok_or_else(|| format!("{role}: {key} must be a finite number"))
}
