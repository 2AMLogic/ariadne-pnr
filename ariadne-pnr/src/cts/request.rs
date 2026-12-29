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
//!       "intrinsic_delay_fs": 10.0, "max_load_ff": 6.0,
//!       "intrinsic_slew_ps": 20.0, "slew_ps_per_ff": 3.0 }
//!   ],
//!   "pin_capacitance_ff": [ { "cell": "CtsFF", "pin": "CK", "capacitance_ff": 2.0 } ],
//!   "port_capacitance_ff": [ { "pin": "clk_in", "capacitance_ff": 2.0 } ],
//!   "max_transition_ps": 100.0,
//!   "source_driver": { "intrinsic_slew_ps": 20.0, "slew_ps_per_ff": 1.0 }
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
//!
//! # Transition limit
//!
//! `max_transition_ps`, in ps, turns on the transition limit of
//! [`Request::max_transition_ps`]; absent or `null`, no transition is judged
//! and the pass is as without these keys. `source_driver`, the model of
//! whatever drives the clock net, and in each buffer cell the pair
//! `intrinsic_slew_ps` (ps) and `slew_ps_per_ff` (ps/fF) give the output
//! transition `intrinsic_slew_ps + slew_ps_per_ff * load`, 10 % to 90 %. A
//! coefficient that is absent or `null` is absent, `source_driver` may be
//! absent or `null`, and one coefficient of a pair without the other is
//! [`RequestError::Format`]. A buffer cell without the pair is not inserted
//! under a limit, and a source without it leaves its own stage unjudged. A
//! number of these keys written with a minus sign, `-0` and `-1e-400`
//! included, is [`RequestError::Format`]; whether a limit is above zero is
//! [`insert`](super::buffer::insert)'s to judge. Models are checked with or
//! without a limit.
use super::buffer::{BufferCell, Request};
use super::Wire;
use crate::check::json::{self, Value};
use crate::repair::SlewDriver;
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
        read(&value, text)
    }
}

const SLEW_KEYS: [&str; 2] = ["intrinsic_slew_ps", "slew_ps_per_ff"];
const BUFFER_KEYS: [&str; 9] = [
    "cell",
    "input",
    "output",
    "input_capacitance_ff",
    "drive_resistance_ohm",
    "intrinsic_delay_fs",
    "max_load_ff",
    "intrinsic_slew_ps",
    "slew_ps_per_ff",
];
const PIN_KEYS: [&str; 3] = ["cell", "pin", "capacitance_ff"];
const PORT_KEYS: [&str; 2] = ["pin", "capacitance_ff"];

fn read(value: &Value, source: &str) -> Result<Request, RequestError> {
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
            "max_transition_ps",
            "source_driver",
        ],
    )
    .map_err(RequestError::Format)?;
    let schema = value
        .string("schema", "the request")
        .map_err(RequestError::Format)?;
    if schema != REQUEST_SCHEMA {
        return Err(RequestError::Schema(schema.to_owned()));
    }
    body(value, &json::members(source)).map_err(RequestError::Format)
}

/// The text of the member `name`, as written.
fn written<'a>(members: &[(String, &'a str)], name: &str) -> &'a str {
    members
        .iter()
        .find(|(key, _)| key == name)
        .map_or("", |(_, text)| *text)
}

/// The optional number `key` of a transition model or limit; `None` when
/// absent or `null`. The sign is judged as written, since reading loses that
/// of `-0` and of a negative underflow.
fn unsigned(
    value: &Value,
    members: &[(String, &str)],
    role: &str,
    key: &str,
) -> Result<Option<f64>, String> {
    if value.non_null(key).is_none() {
        return Ok(None);
    }
    let read = number(value, role, key)?;
    if written(members, key).starts_with('-') {
        return Err(format!("{role}: {key} must not be negative"));
    }
    Ok(Some(read))
}

/// The transition model of the two keys of `value`, if it has them.
fn slew_driver(
    value: &Value,
    members: &[(String, &str)],
    role: &str,
) -> Result<Option<SlewDriver>, String> {
    let intrinsic = unsigned(value, members, role, SLEW_KEYS[0])?;
    let per_ff = unsigned(value, members, role, SLEW_KEYS[1])?;
    match (intrinsic, per_ff) {
        (Some(intrinsic_slew_ps), Some(slew_ps_per_ff)) => Ok(Some(SlewDriver {
            intrinsic_slew_ps,
            slew_ps_per_ff,
        })),
        (None, None) => Ok(None),
        _ => Err(format!(
            "{role}: {} and {} must be given together",
            SLEW_KEYS[0], SLEW_KEYS[1]
        )),
    }
}

fn body(value: &Value, members: &[(String, &str)]) -> Result<Request, String> {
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
    let source_slew = match value.non_null("source_driver") {
        Some(driver) => {
            object(driver, "source_driver", &SLEW_KEYS)?;
            let members = json::members(written(members, "source_driver"));
            slew_driver(driver, &members, "source_driver")?
        }
        None => None,
    };
    let texts = json::elements(written(members, "buffers"));
    Ok(Request {
        net: value.string("net", "the request")?.to_owned(),
        wire: Wire {
            resistance: number(wire, "wire", "resistance_ohm_per_dbu")?,
            capacitance: number(wire, "wire", "capacitance_ff_per_dbu")?,
        },
        buffers: value
            .optional_array("buffers", "the request")?
            .iter()
            .enumerate()
            .map(|(index, cell)| buffer_cell(cell, texts.get(index).copied().unwrap_or("")))
            .collect::<Result<_, _>>()?,
        pin_capacitance_ff,
        port_capacitance_ff,
        max_transition_ps: unsigned(value, members, "the request", "max_transition_ps")?,
        source_slew,
    })
}

fn buffer_cell(value: &Value, source: &str) -> Result<BufferCell, String> {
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
        slew: slew_driver(value, &json::members(source), role)?,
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
