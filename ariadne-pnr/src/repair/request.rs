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
//!   "max_fanout": 16,
//!   "slew": {
//!     "wire_resistance_ohm_per_dbu": 0.01,
//!     "cell_drivers": [ { "cell": "BUF", "intrinsic_slew_ps": 10.0, "slew_ps_per_ff": 3.0 } ],
//!     "port_drivers": [ { "pin": "in", "intrinsic_slew_ps": 20.0, "slew_ps_per_ff": 1.0 } ],
//!     "max_transition_ps": 100.0,
//!     "cell_max_transition_ps": [ { "cell": "BUF", "limit_ps": 80.0 } ]
//!   }
//! }
//! ```
//!
//! `schema` and `wire_capacitance_ff_per_dbu` are required, as is every key
//! of a list entry. The three lists may be absent or `null` and read as
//! empty; the two limits may be absent or `null` and judge nothing. A
//! `(cell, pin)` pair, a port or a cell may be named in its list once at
//! most. The units are those of [`RepairOptions`].
//!
//! `slew` may be absent or `null`, which judges no slew. In it
//! `wire_resistance_ohm_per_dbu` is required, as is every key of a list
//! entry; the lists and `max_transition_ps` may be absent or `null`, and a
//! cell or port is named in its list once at most. The units are those of
//! [`SlewOptions`](super::SlewOptions).
//!
//! Two things are judged on a number as it is written, because reading it
//! loses them. A capacitance below zero but too small to read as anything
//! except `-0.0` is [`RequestError::Format`]; a zero written with a minus
//! sign is zero. `max_fanout` is an integer, without a point or an
//! exponent, of at most [`usize::MAX`].
use super::{RepairOptions, SlewDriver, SlewOptions};
use crate::check::json::{self, Value};
use crate::cts::request::{number, object};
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
        read(&value, text)
    }
}

const ROLE: &str = "the request";

fn read(value: &Value, source: &str) -> Result<RepairOptions, RequestError> {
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
            "slew",
        ],
    )
    .map_err(RequestError::Format)?;
    let schema = value.string("schema", ROLE).map_err(RequestError::Format)?;
    if schema != REQUEST_SCHEMA {
        return Err(RequestError::Schema(schema.to_owned()));
    }
    body(value, &json::members(source)).map_err(RequestError::Format)
}

/// The members of an object, each value as written.
type Written<'a> = [(String, &'a str)];

/// The text of the member `name`.
fn written<'a>(members: &Written<'a>, name: &str) -> Option<&'a str> {
    members
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, text)| *text)
}

/// The number `key`, a capacitance or a slew term. One written below zero that reads as `-0.0`, such
/// as `-1e-400`, is refused here: no later check of the range can tell it
/// from zero.
fn capacitance(value: &Value, members: &Written, role: &str, key: &str) -> Result<f64, String> {
    let read = number(value, role, key)?;
    let negative = written(members, key)
        .and_then(|text| text.strip_prefix('-'))
        .and_then(|magnitude| magnitude.split(['e', 'E']).next())
        .is_some_and(|mantissa| mantissa.bytes().any(|digit| matches!(digit, b'1'..=b'9')));
    if negative && read == 0.0 {
        return Err(format!("{role}: {key} must not be negative"));
    }
    Ok(read)
}

fn body(value: &Value, members: &Written) -> Result<RepairOptions, String> {
    Ok(RepairOptions {
        wire_capacitance_ff_per_dbu: capacitance(
            value,
            members,
            ROLE,
            "wire_capacitance_ff_per_dbu",
        )?,
        pin_capacitance_ff: capacitances(
            value,
            members,
            "pin_capacitance_ff",
            &["cell", "pin"],
            |entry, role| {
                Ok((
                    entry.string("cell", role)?.to_owned(),
                    entry.string("pin", role)?.to_owned(),
                ))
            },
        )?,
        port_capacitance_ff: capacitances(
            value,
            members,
            "port_capacitance_ff",
            &["pin"],
            |entry, role| Ok(entry.string("pin", role)?.to_owned()),
        )?,
        max_capacitance_ff: capacitances(
            value,
            members,
            "max_capacitance_ff",
            &["cell"],
            |entry, role| Ok(entry.string("cell", role)?.to_owned()),
        )?,
        max_wire_length_dbu: value
            .non_null("max_wire_length_dbu")
            .map(|_| number(value, ROLE, "max_wire_length_dbu"))
            .transpose()?,
        max_fanout: value
            .non_null("max_fanout")
            .map(|_| {
                // Parsed from the text: `Value` holds no integer above `i64`.
                written(members, "max_fanout")
                    .and_then(|text| text.parse().ok())
                    .ok_or_else(|| format!("{ROLE}: max_fanout must be a whole number"))
            })
            .transpose()?,
        slew: value
            .non_null("slew")
            .map(|found| slew(found, written(members, "slew").unwrap_or_default()))
            .transpose()?,
    })
}

/// The `slew` object, `source` its text.
fn slew(value: &Value, source: &str) -> Result<SlewOptions, String> {
    const ROLE: &str = "slew";
    object(
        value,
        ROLE,
        &[
            "wire_resistance_ohm_per_dbu",
            "cell_drivers",
            "port_drivers",
            "max_transition_ps",
            "cell_max_transition_ps",
        ],
    )?;
    let members = json::members(source);
    Ok(SlewOptions {
        wire_resistance_ohm_per_dbu: capacitance(
            value,
            &members,
            ROLE,
            "wire_resistance_ohm_per_dbu",
        )?,
        cell_drivers: drivers(value, &members, "cell_drivers", "cell")?,
        port_drivers: drivers(value, &members, "port_drivers", "pin")?,
        max_transition_ps: value
            .non_null("max_transition_ps")
            .map(|_| number(value, ROLE, "max_transition_ps"))
            .transpose()?,
        cell_max_transition_ps: entries(
            value,
            &members,
            "cell_max_transition_ps",
            &["cell"],
            &["limit_ps"],
            |entry, _, role| {
                Ok((
                    entry.string("cell", role)?.to_owned(),
                    number(entry, role, "limit_ps")?,
                ))
            },
        )?,
    })
}

/// The list `name` of driver parameters, by the entry's `key`.
fn drivers(
    value: &Value,
    members: &Written,
    name: &str,
    key: &str,
) -> Result<HashMap<String, SlewDriver>, String> {
    entries(
        value,
        members,
        name,
        &[key],
        &["intrinsic_slew_ps", "slew_ps_per_ff"],
        |entry, members, role| {
            Ok((
                entry.string(key, role)?.to_owned(),
                SlewDriver {
                    intrinsic_slew_ps: capacitance(entry, members, role, "intrinsic_slew_ps")?,
                    slew_ps_per_ff: capacitance(entry, members, role, "slew_ps_per_ff")?,
                },
            ))
        },
    )
}

/// The list `name` as a map: each entry is an object of `allowed` keys that
/// `read` turns into a key and a value, and no key is named twice.
fn entries<K: Eq + Hash, V>(
    value: &Value,
    members: &Written,
    name: &str,
    keys: &[&str],
    values: &[&str],
    read: impl Fn(&Value, &Written, &str) -> Result<(K, V), String>,
) -> Result<HashMap<K, V>, String> {
    let allowed: Vec<&str> = keys.iter().chain(values).copied().collect();
    let mut map = HashMap::new();
    let texts = written(members, name).map_or_else(Vec::new, json::elements);
    for (index, entry) in value.optional_array(name, ROLE)?.iter().enumerate() {
        let role = format!("{name}[{index}]");
        object(entry, &role, &allowed)?;
        let members = texts
            .get(index)
            .map_or_else(Vec::new, |text| json::members(text));
        let (key, read) = read(entry, &members, &role)?;
        match map.entry(key) {
            Entry::Vacant(slot) => slot.insert(read),
            Entry::Occupied(_) => {
                return Err(format!("{role}: its {} is named twice", keys.join("/")))
            }
        };
    }
    Ok(map)
}

/// The list `name` of capacitances: each entry is an object of the `keys`
/// that `key` reads and a `capacitance_ff`, and no key is named twice.
fn capacitances<K: Eq + Hash>(
    value: &Value,
    members: &Written,
    name: &str,
    keys: &[&str],
    key: impl Fn(&Value, &str) -> Result<K, String>,
) -> Result<HashMap<K, f64>, String> {
    let values = ["capacitance_ff"];
    entries(
        value,
        members,
        name,
        keys,
        &values,
        |entry, members, role| {
            let capacitance = capacitance(entry, members, role, "capacitance_ff")?;
            Ok((key(entry, role)?, capacitance))
        },
    )
}
