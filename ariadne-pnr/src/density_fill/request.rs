//! The `ariadne-pnr/density-fill-request/1` document. An unknown key, a
//! wrong type, an off-grid length or a missing field is
//! [`FillError::Request`] and never a default.
use super::{FillError, Keepout, LayerFill, Pair, Request, Shapes, Support};
use crate::check::json::{self, Value};

/// The schema a request document declares.
pub const REQUEST_SCHEMA: &str = "ariadne-pnr/density-fill-request/1";

/// The most layers a request selects, which bounds the report.
pub const LAYER_LIMIT: usize = 64;

/// The longest length of a request, 10 mm.
const MAX_LENGTH_NM: i64 = 10_000_000;

type Parsed<T> = Result<T, String>;

impl Request {
    /// Reads one request document. It must fill the whole text and declare
    /// [`REQUEST_SCHEMA`].
    pub fn parse_json(text: &str) -> Result<Self, FillError> {
        json::parse(text)
            .and_then(|value| read(&value))
            .map_err(FillError::Request)
    }
}

/// The keys of an object and the grid its lengths must be on.
struct Fields<'a> {
    value: &'a Value,
    role: &'a str,
    grid: i64,
}

impl<'a> Fields<'a> {
    fn new(value: &'a Value, role: &'a str, grid: i64, keys: &[&str]) -> Parsed<Self> {
        value.keys(role, keys, Some("appears twice"))?;
        Ok(Self { value, role, grid })
    }

    fn length(&self, key: &str, least: i64) -> Parsed<i64> {
        let role = self.role;
        let length = self.value.required(key, role)?.as_int();
        length
            .filter(|n| (least..=MAX_LENGTH_NM).contains(n) && n % self.grid == 0)
            .ok_or_else(|| {
                format!(
                    "{role}: {key} must be a whole number of nanometres from {least} to \
                     {MAX_LENGTH_NM} and a multiple of {}",
                    self.grid
                )
            })
    }

    fn percent(&self, key: &str) -> Parsed<f64> {
        self.value
            .required(key, self.role)?
            .as_f64()
            .filter(|p| (0.0..=100.0).contains(p))
            .ok_or_else(|| format!("{}: {key} must be a percentage from 0 to 100", self.role))
    }

    fn list(&self, key: &str) -> Parsed<&'a [Value]> {
        self.value
            .required(key, self.role)?
            .as_array()
            .ok_or_else(|| format!("{}: {key} must be an array", self.role))
    }

    fn pair(&self, key: &str) -> Parsed<Pair> {
        pair(self.value.required(key, self.role)?, self.role, key)
    }

    /// What the fill layer and a support layer have in common.
    fn shapes(&self) -> Parsed<Shapes> {
        let drawn = self
            .list("drawn")?
            .iter()
            .map(|v| pair(v, self.role, "drawn"))
            .collect::<Parsed<Vec<_>>>()?;
        let fill = self.pair("fill")?;
        if drawn.is_empty() || drawn.contains(&fill) {
            return Err(format!(
                "{}: drawn must name at least one pair, and not the fill pair",
                self.role
            ));
        }
        let keepouts = self
            .list("keepouts")?
            .iter()
            .map(|v| {
                let role = format!("{}, a keepout", self.role);
                let fields = Fields::new(v, &role, self.grid, &["gds", "spacing_nm"])?;
                Ok(Keepout {
                    gds: fields.pair("gds")?,
                    spacing_nm: fields.length("spacing_nm", 0)?,
                })
            })
            .collect::<Parsed<Vec<_>>>()?;
        Ok(Shapes {
            layer: self.value.string("layer", self.role)?.to_owned(),
            drawn,
            fill,
            spacing_nm: self.length("spacing_nm", 1)?,
            circuit_spacing_nm: self.length("circuit_spacing_nm", 1)?,
            obstruction_spacing_nm: self.length("obstruction_spacing_nm", 0)?,
            edge_spacing_nm: self.length("edge_spacing_nm", 0)?,
            keepouts,
            max_pct: self.percent("max_pct")?,
        })
    }
}

fn pair(value: &Value, role: &str, key: &str) -> Parsed<Pair> {
    let number = |v: &Value, most| {
        v.as_int()
            .filter(|n| (0..=most).contains(n))
            .map(|n| n as i16)
    };
    value
        .as_array()
        .and_then(|found| match found {
            [layer, datatype] => Some((number(layer, 1022)?, number(datatype, 255)?)),
            _ => None,
        })
        .ok_or_else(|| format!("{role}: {key} must be a GDSII [layer, datatype] up to [1022, 255]"))
}

const SHAPES: [&str; 9] = [
    "layer",
    "drawn",
    "fill",
    "spacing_nm",
    "circuit_spacing_nm",
    "obstruction_spacing_nm",
    "edge_spacing_nm",
    "keepouts",
    "max_pct",
];

fn read(value: &Value) -> Parsed<Request> {
    let role = "the request";
    let fields = Fields::new(value, role, 1, &["schema", "grid_nm", "layers"])?;
    let schema = value.string("schema", role)?;
    if schema != REQUEST_SCHEMA {
        return Err(format!(
            "{role}: schema must be {REQUEST_SCHEMA}, not {schema}"
        ));
    }
    let grid = fields.length("grid_nm", 1)?;
    let layers = fields
        .list("layers")?
        .iter()
        .map(|v| layer(v, grid))
        .collect::<Parsed<Vec<_>>>()?;
    if layers.is_empty() || layers.len() > LAYER_LIMIT {
        return Err(format!(
            "{role}: layers must hold 1 to {LAYER_LIMIT} entries"
        ));
    }
    let mut seen = std::collections::BTreeSet::new();
    for shapes in layers.iter().flat_map(LayerFill::parts) {
        let (layer, datatype) = shapes.fill;
        if !seen.insert(shapes.fill) {
            return Err(format!("{role}: two entries fill layer {layer}/{datatype}"));
        }
    }
    // What one entry adds must not change what another has measured.
    for shapes in layers.iter().flat_map(LayerFill::parts) {
        let keepouts = shapes.keepouts.iter().map(|k| &k.gds);
        if let Some((layer, datatype)) = shapes
            .drawn
            .iter()
            .chain(keepouts)
            .find(|p| seen.contains(p))
        {
            return Err(format!(
                "{role}: {} reads layer {layer}/{datatype}, which an entry fills",
                shapes.layer
            ));
        }
    }
    Ok(Request {
        grid_nm: grid,
        layers,
    })
}

fn layer(value: &Value, grid: i64) -> Parsed<LayerFill> {
    let keys = [
        &SHAPES[..],
        &[
            "width_nm",
            "height_nm",
            "offset_nm",
            "target_pct",
            "support",
        ],
    ]
    .concat();
    let name = value.get("layer").and_then(Value::as_str).unwrap_or("?");
    let role = format!("layer {name}");
    let fields = Fields::new(value, &role, grid, &keys)?;
    let offset = Fields {
        value,
        role: &role,
        grid,
    }
    .list("offset_nm")?;
    let along = |v: &Value| {
        v.as_int()
            .filter(|n| (0..=MAX_LENGTH_NM).contains(n) && n % grid == 0)
    };
    let offset_nm = match offset {
        [x, y] => along(x).zip(along(y)),
        _ => None,
    }
    .ok_or_else(|| format!("{role}: offset_nm must be two lengths of at least 0 on the grid"))?;
    let (width_nm, height_nm) = (
        fields.length("width_nm", 1)?,
        fields.length("height_nm", 1)?,
    );
    let support = match value.non_null("support") {
        None => None,
        Some(value) => {
            let role = format!("{role}, the support");
            let keys = [&SHAPES[..], &["inset_nm"]].concat();
            let fields = Fields::new(value, &role, grid, &keys)?;
            let inset_nm = fields.length("inset_nm", 0)?;
            if 2 * inset_nm >= width_nm.min(height_nm) {
                return Err(format!("{role}: inset_nm leaves no rectangle"));
            }
            Some(Support {
                shapes: fields.shapes()?,
                inset_nm,
            })
        }
    };
    let (shapes, target_pct) = (fields.shapes()?, fields.percent("target_pct")?);
    if target_pct > shapes.max_pct {
        return Err(format!("{role}: target_pct is above max_pct"));
    }
    Ok(LayerFill {
        shapes,
        width_nm,
        height_nm,
        offset_nm,
        target_pct,
        support,
    })
}
