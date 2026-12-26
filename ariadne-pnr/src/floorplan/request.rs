//! The request document: an [`REQUEST_SCHEMA`] JSON object read into a
//! [`Request`]. It is untrusted input: an unknown key, a wrong type or a
//! missing field is [`InputError::Format`] and never a default.
use super::{
    Core, HardBlock, InputError, Margins, Request, Shape, SoftModule, Strap, Straps, Weights,
    REQUEST_SCHEMA,
};
use crate::check::json::{self, Value};
use crate::def::Orientation;

impl Request {
    /// Reads one request document. It must fill the whole text, and
    /// declare [`REQUEST_SCHEMA`].
    pub fn parse_json(text: &str) -> Result<Self, InputError> {
        let value = json::parse(text).map_err(InputError::Format)?;
        read(&value)
    }
}

type Parsed<T> = Result<T, String>;

fn read(value: &Value) -> Result<Request, InputError> {
    let format = InputError::Format;
    object(
        value,
        "the request",
        &[
            "schema", "core", "hard", "soft", "weights", "budget", "seed",
        ],
    )
    .map_err(format)?;
    let schema = text(value, "the request", "schema").map_err(format)?;
    if schema != REQUEST_SCHEMA {
        return Err(InputError::Schema(schema.to_owned()));
    }
    body(value, schema).map_err(InputError::Format)
}

fn body(value: &Value, schema: &str) -> Parsed<Request> {
    let budget = integer(value, "the request", "budget")?;
    if budget < 0 {
        return Err("the request: budget must be nonnegative".to_owned());
    }
    let seed = match optional(value, "seed") {
        Some(_) => integer(value, "the request", "seed")?,
        None => 1,
    };
    if seed < 0 {
        return Err("the request: seed must be nonnegative".to_owned());
    }
    Ok(Request {
        schema: schema.to_owned(),
        core: core(required(value, "the request", "core")?)?,
        hard: list(value, "the request", "hard")?
            .iter()
            .map(hard_block)
            .collect::<Parsed<Vec<_>>>()?,
        soft: list(value, "the request", "soft")?
            .iter()
            .map(soft_module)
            .collect::<Parsed<Vec<_>>>()?,
        weights: match optional(value, "weights") {
            Some(v) => weights(v)?,
            None => Weights {
                area: 1,
                inter_block: 1,
                io: 1,
            },
        },
        budget: budget as u64,
        seed: seed as u64,
    })
}

fn core(value: &Value) -> Parsed<Core> {
    object(value, "core", &["x0", "y0", "x1", "y1"])?;
    Ok(Core {
        x0: integer(value, "core", "x0")?,
        y0: integer(value, "core", "y0")?,
        x1: integer(value, "core", "x1")?,
        y1: integer(value, "core", "y1")?,
    })
}

fn hard_block(value: &Value) -> Parsed<HardBlock> {
    object(
        value,
        "a hard block",
        &["component", "orientations", "halo", "strap"],
    )?;
    let orientations = list(value, "a hard block", "orientations")?
        .iter()
        .map(|v| {
            v.as_str()
                .and_then(Orientation::from_keyword)
                .ok_or_else(|| {
                    format!("a hard block: orientations must name DEF orientations, not {v}")
                })
        })
        .collect::<Parsed<Vec<_>>>()?;
    Ok(HardBlock {
        component: text(value, "a hard block", "component")?.to_owned(),
        orientations,
        halo: match optional(value, "halo") {
            Some(v) => Some(margins(v)?),
            None => None,
        },
        strap: match optional(value, "strap") {
            Some(v) => straps(v)?,
            None => Straps { x: None, y: None },
        },
    })
}

fn margins(value: &Value) -> Parsed<Margins> {
    object(value, "halo", &["left", "bottom", "right", "top"])?;
    Ok(Margins {
        left: integer(value, "halo", "left")?,
        bottom: integer(value, "halo", "bottom")?,
        right: integer(value, "halo", "right")?,
        top: integer(value, "halo", "top")?,
    })
}

fn straps(value: &Value) -> Parsed<Straps> {
    object(value, "strap", &["x", "y"])?;
    let one = |axis: &str| -> Parsed<Option<Strap>> {
        match optional(value, axis) {
            Some(v) => {
                object(v, "strap", &["pitch", "phase"])?;
                Ok(Some(Strap {
                    pitch: integer(v, "strap", "pitch")?,
                    phase: integer(v, "strap", "phase")?,
                }))
            }
            None => Ok(None),
        }
    };
    Ok(Straps {
        x: one("x")?,
        y: one("y")?,
    })
}

fn weights(value: &Value) -> Parsed<Weights> {
    object(value, "weights", &["area", "inter_block", "io"])?;
    let weight = |key: &str| -> Parsed<i64> {
        Ok(match optional(value, key) {
            Some(_) => integer(value, "weights", key)?,
            None => 1,
        })
    };
    Ok(Weights {
        area: weight("area")?,
        inter_block: weight("inter_block")?,
        io: weight("io")?,
    })
}

fn soft_module(value: &Value) -> Parsed<SoftModule> {
    object(
        value,
        "a soft module",
        &[
            "name",
            "members",
            "density",
            "shapes",
            "min_sites",
            "min_rows",
            "area",
        ],
    )?;
    let members = list(value, "a soft module", "members")?
        .iter()
        .map(|v| {
            v.as_str()
                .map(str::to_owned)
                .ok_or_else(|| "a soft module: members must be strings".to_owned())
        })
        .collect::<Parsed<Vec<_>>>()?;
    let density = required(value, "a soft module", "density")?
        .as_f64()
        .ok_or("a soft module: density must be a number")?;
    let shapes = list(value, "a soft module", "shapes")?
        .iter()
        .map(|v| {
            object(v, "a shape", &["sites", "rows"])?;
            Ok(Shape {
                sites: integer(v, "a shape", "sites")?,
                rows: integer(v, "a shape", "rows")?,
            })
        })
        .collect::<Parsed<Vec<_>>>()?;
    let minimum = |key: &str| -> Parsed<i64> {
        Ok(match optional(value, key) {
            Some(_) => integer(value, "a soft module", key)?,
            None => 0,
        })
    };
    Ok(SoftModule {
        name: text(value, "a soft module", "name")?.to_owned(),
        members,
        density,
        shapes,
        min_sites: minimum("min_sites")?,
        min_rows: minimum("min_rows")?,
        area: match optional(value, "area") {
            Some(_) => Some(i128::from(integer(value, "a soft module", "area")?)),
            None => None,
        },
    })
}

/// The object `value`, whose keys are all in `allowed`.
fn object<'a>(value: &'a Value, role: &str, allowed: &[&str]) -> Parsed<&'a Value> {
    let entries = value
        .as_object()
        .ok_or_else(|| format!("{role} must be an object"))?;
    for (name, _) in entries {
        if !allowed.contains(&name.as_str()) {
            return Err(format!("{role}: unknown key {name}"));
        }
    }
    Ok(value)
}

/// The value of `key`; `None` when absent or `null`.
fn optional<'a>(value: &'a Value, key: &str) -> Option<&'a Value> {
    match value.get(key) {
        None | Some(Value::Null) => None,
        Some(found) => Some(found),
    }
}

fn required<'a>(value: &'a Value, role: &str, key: &str) -> Parsed<&'a Value> {
    value
        .get(key)
        .ok_or_else(|| format!("{role}: {key} is required"))
}

fn text<'a>(value: &'a Value, role: &str, key: &str) -> Parsed<&'a str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{role}: {key} must be a string"))
}

fn integer(value: &Value, role: &str, key: &str) -> Parsed<i64> {
    value
        .get(key)
        .and_then(Value::as_int)
        .ok_or_else(|| format!("{role}: {key} must be an integer"))
}

/// The array `key`, empty when absent.
fn list<'a>(value: &'a Value, role: &str, key: &str) -> Parsed<&'a [Value]> {
    match optional(value, key) {
        Some(v) => v
            .as_array()
            .ok_or_else(|| format!("{role}: {key} must be an array")),
        None => Ok(&[]),
    }
}
