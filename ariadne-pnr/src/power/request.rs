//! The request document: a [`REQUEST_SCHEMA`] JSON object read into a
//! [`Request`]. It is untrusted input: an unknown key, a wrong type or a
//! missing field is [`PowerError::Request`] and never a default.
use super::{PowerError, Rails, Request, Strap, Supply};
use crate::check::json::{self, Value};
use crate::def::Use;

/// The schema a request document declares.
pub const REQUEST_SCHEMA: &str = "ariadne-pnr/power-request/1";

impl Request {
    /// Reads one request document. It must fill the whole text and declare
    /// [`REQUEST_SCHEMA`].
    pub fn parse_json(text: &str) -> Result<Self, PowerError> {
        json::parse(text)
            .and_then(|value| read(&value))
            .map_err(PowerError::Request)
    }
}

type Parsed<T> = Result<T, String>;

fn read(value: &Value) -> Parsed<Request> {
    object(
        value,
        "the request",
        &["schema", "supplies", "rails", "straps", "vias"],
    )?;
    let schema = text(value, "the request", "schema")?;
    if schema != REQUEST_SCHEMA {
        return Err(format!(
            "the request: schema must be {REQUEST_SCHEMA}, not {schema}"
        ));
    }
    let supplies = list(value, "the request", "supplies")?
        .iter()
        .map(|v| {
            object(v, "a supply", &["net", "use"])?;
            let purpose = match text(v, "a supply", "use")? {
                "POWER" => Use::Power,
                "GROUND" => Use::Ground,
                other => {
                    return Err(format!(
                        "a supply: use must be POWER or GROUND, not {other}"
                    ))
                }
            };
            Ok(Supply {
                net: text(v, "a supply", "net")?.to_owned(),
                purpose,
            })
        })
        .collect::<Parsed<Vec<_>>>()?;
    let rails = required(value, "the request", "rails")?;
    object(rails, "rails", &["layer", "width"])?;
    let straps = list(value, "the request", "straps")?
        .iter()
        .map(|v| {
            object(v, "a strap", &["net", "layer", "width", "pitch", "offset"])?;
            Ok(Strap {
                net: text(v, "a strap", "net")?.to_owned(),
                layer: text(v, "a strap", "layer")?.to_owned(),
                width: integer(v, "a strap", "width")?,
                pitch: integer(v, "a strap", "pitch")?,
                offset: integer(v, "a strap", "offset")?,
            })
        })
        .collect::<Parsed<Vec<_>>>()?;
    let vias = list(value, "the request", "vias")?
        .iter()
        .map(|v| {
            v.as_str()
                .map(str::to_owned)
                .ok_or_else(|| "the request: vias must be strings".to_owned())
        })
        .collect::<Parsed<Vec<_>>>()?;
    Ok(Request {
        supplies,
        rails: Rails {
            layer: text(rails, "rails", "layer")?.to_owned(),
            width: integer(rails, "rails", "width")?,
        },
        straps,
        vias,
    })
}

/// The object `value`, whose keys are all in `allowed` and appear once.
fn object(value: &Value, role: &str, allowed: &[&str]) -> Parsed<()> {
    let entries = value
        .as_object()
        .ok_or_else(|| format!("{role} must be an object"))?;
    for (index, (name, _)) in entries.iter().enumerate() {
        if !allowed.contains(&name.as_str()) {
            return Err(format!("{role}: unknown key {name}"));
        }
        if entries[..index].iter().any(|(earlier, _)| earlier == name) {
            return Err(format!("{role}: key {name} is repeated"));
        }
    }
    Ok(())
}

fn required<'a>(value: &'a Value, role: &str, key: &str) -> Parsed<&'a Value> {
    value
        .get(key)
        .ok_or_else(|| format!("{role}: {key} is required"))
}

fn text<'a>(value: &'a Value, role: &str, key: &str) -> Parsed<&'a str> {
    required(value, role, key)?
        .as_str()
        .ok_or_else(|| format!("{role}: {key} must be a string"))
}

fn integer(value: &Value, role: &str, key: &str) -> Parsed<i64> {
    required(value, role, key)?
        .as_int()
        .ok_or_else(|| format!("{role}: {key} must be an integer"))
}

fn list<'a>(value: &'a Value, role: &str, key: &str) -> Parsed<&'a [Value]> {
    required(value, role, key)?
        .as_array()
        .ok_or_else(|| format!("{role}: {key} must be an array"))
}
