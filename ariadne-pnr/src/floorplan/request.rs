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
    let schema = value.string("schema", "the request").map_err(format)?;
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
    let seed = match value.non_null("seed") {
        Some(_) => integer(value, "the request", "seed")?,
        None => 1,
    };
    if seed < 0 {
        return Err("the request: seed must be nonnegative".to_owned());
    }
    Ok(Request {
        schema: schema.to_owned(),
        core: core(value.required("core", "the request")?)?,
        hard: value
            .optional_array("hard", "the request")?
            .iter()
            .map(hard_block)
            .collect::<Parsed<Vec<_>>>()?,
        soft: value
            .optional_array("soft", "the request")?
            .iter()
            .map(soft_module)
            .collect::<Parsed<Vec<_>>>()?,
        weights: match value.non_null("weights") {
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
    let orientations = value
        .optional_array("orientations", "a hard block")?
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
        component: value.string("component", "a hard block")?.to_owned(),
        orientations,
        halo: match value.non_null("halo") {
            Some(v) => Some(margins(v)?),
            None => None,
        },
        strap: match value.non_null("strap") {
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
        match value.non_null(axis) {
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
        Ok(match value.non_null(key) {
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
    let members = value
        .optional_array("members", "a soft module")?
        .iter()
        .map(|v| {
            v.as_str()
                .map(str::to_owned)
                .ok_or_else(|| "a soft module: members must be strings".to_owned())
        })
        .collect::<Parsed<Vec<_>>>()?;
    let density = value
        .required("density", "a soft module")?
        .as_f64()
        .ok_or("a soft module: density must be a number")?;
    let shapes = value
        .optional_array("shapes", "a soft module")?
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
        Ok(match value.non_null(key) {
            Some(_) => integer(value, "a soft module", key)?,
            None => 0,
        })
    };
    Ok(SoftModule {
        name: value.string("name", "a soft module")?.to_owned(),
        members,
        density,
        shapes,
        min_sites: minimum("min_sites")?,
        min_rows: minimum("min_rows")?,
        area: match value.non_null("area") {
            Some(_) => Some(i128::from(integer(value, "a soft module", "area")?)),
            None => None,
        },
    })
}

/// The object `value`, whose keys are all in `allowed`. A repeated key
/// reads as its first value.
fn object(value: &Value, role: &str, allowed: &[&str]) -> Parsed<()> {
    value.keys(role, allowed, None)
}

fn integer(value: &Value, role: &str, key: &str) -> Parsed<i64> {
    value
        .get(key)
        .and_then(Value::as_int)
        .ok_or_else(|| format!("{role}: {key} must be an integer"))
}
