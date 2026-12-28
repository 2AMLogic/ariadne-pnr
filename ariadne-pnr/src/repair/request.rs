//! The request document of [`super::repair`]: a [`REQUEST_SCHEMA`] JSON
//! object read into [`RepairOptions`]. It is untrusted input: an unknown
//! key, a wrong type, a duplicate or a missing required member is
//! [`RequestError::Format`] and never a default. Whether a number is in
//! range is [`super::repair`]'s to judge, with
//! [`RepairError::InvalidOption`](super::RepairError::InvalidOption). The
//! timing guidance is a separate document, read by
//! [`Guidance::parse`](super::Guidance::parse).
//!
//! # Schema `ariadne-pnr/repair-request/1`
//!
//! ```text
//! {
//!   "schema": "ariadne-pnr/repair-request/1",
//!   "wire_capacitance_ff_per_dbu": 1e-4,
//!   "pin_capacitance_ff": [ { "cell": "BUF", "pin": "A", "capacitance_ff": 2.0 } ],
//!   "port_capacitance_ff": [ { "pin": "out", "capacitance_ff": 2.0 } ],
//!   "max_capacitance_ff": [ { "cell": "BUF", "capacitance_ff": 6.0 } ],
//!   "max_wire_length_dbu": 10000.0,
//!   "max_fanout": 16
//! }
//! ```
//!
//! `schema` and `wire_capacitance_ff_per_dbu` are required, as is every key
//! of a list entry. The three lists may be absent or `null` and read as
//! empty; the two limits may be absent or `null` and judge nothing. A
//! `(cell, pin)` pair, a port or a cell may be named in its list once at
//! most. The units are those of [`RepairOptions`].
use super::RepairOptions;
use crate::check::json::{self, Value};
use crate::cts::request::{list, number, object, optional, text};
use std::collections::hash_map::{Entry, HashMap};
use std::fmt;
use std::hash::Hash;

/// The compatibility contract of the request, as the `schema` key spells it.
pub const REQUEST_SCHEMA: &str = "ariadne-pnr/repair-request/1";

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

impl RepairOptions {
    /// Reads one request document. It must fill the whole text and declare
    /// [`REQUEST_SCHEMA`].
    ///
    /// # Errors
    ///
    /// [`RequestError`] for a document the schema does not describe.
    pub fn parse_json(text: &str) -> Result<Self, RequestError> {
        let value = json::parse(text).map_err(RequestError::Format)?;
        read(&value)
    }
}

const ROLE: &str = "the request";

fn read(value: &Value) -> Result<RepairOptions, RequestError> {
    object(
        value,
        ROLE,
        &[
            "schema",
            "wire_capacitance_ff_per_dbu",
            "pin_capacitance_ff",
            "port_capacitance_ff",
            "max_capacitance_ff",
            "max_wire_length_dbu",
            "max_fanout",
        ],
    )
    .map_err(RequestError::Format)?;
    let schema = text(value, ROLE, "schema").map_err(RequestError::Format)?;
    if schema != REQUEST_SCHEMA {
        return Err(RequestError::Schema(schema.to_owned()));
    }
    body(value).map_err(RequestError::Format)
}

fn body(value: &Value) -> Result<RepairOptions, String> {
    Ok(RepairOptions {
        wire_capacitance_ff_per_dbu: number(value, ROLE, "wire_capacitance_ff_per_dbu")?,
        pin_capacitance_ff: capacitances(
            value,
            "pin_capacitance_ff",
            &["cell", "pin"],
            |entry, role| {
                Ok((
                    text(entry, role, "cell")?.to_owned(),
                    text(entry, role, "pin")?.to_owned(),
                ))
            },
        )?,
        port_capacitance_ff: capacitances(
            value,
            "port_capacitance_ff",
            &["pin"],
            |entry, role| Ok(text(entry, role, "pin")?.to_owned()),
        )?,
        max_capacitance_ff: capacitances(value, "max_capacitance_ff", &["cell"], |entry, role| {
            Ok(text(entry, role, "cell")?.to_owned())
        })?,
        max_wire_length_dbu: optional(value, "max_wire_length_dbu")
            .map(|_| number(value, ROLE, "max_wire_length_dbu"))
            .transpose()?,
        max_fanout: optional(value, "max_fanout")
            .map(|found| {
                found
                    .as_int()
                    .and_then(|fanout| usize::try_from(fanout).ok())
                    .ok_or_else(|| format!("{ROLE}: max_fanout must be a whole number"))
            })
            .transpose()?,
    })
}

/// The list `name` as a map: each entry is an object of the `keys` that
/// `key` reads and a `capacitance_ff`, and no key is named twice.
fn capacitances<K: Eq + Hash>(
    value: &Value,
    name: &str,
    keys: &[&str],
    key: impl Fn(&Value, &str) -> Result<K, String>,
) -> Result<HashMap<K, f64>, String> {
    let allowed: Vec<&str> = keys.iter().copied().chain(["capacitance_ff"]).collect();
    let mut map = HashMap::new();
    for (index, entry) in list(value, ROLE, name)?.iter().enumerate() {
        let role = format!("{name}[{index}]");
        object(entry, &role, &allowed)?;
        let capacitance = number(entry, &role, "capacitance_ff")?;
        match map.entry(key(entry, &role)?) {
            Entry::Vacant(slot) => slot.insert(capacitance),
            Entry::Occupied(_) => {
                return Err(format!("{role}: its {} is named twice", keys.join("/")))
            }
        };
    }
    Ok(map)
}
