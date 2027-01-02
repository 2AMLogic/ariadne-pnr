//! The `ariadne-pnr/density-fill-request/1` document and the limits of a
//! [`Request`]. An unknown key, a wrong type, an off-grid length or a missing
//! field is [`FillError::Request`] and never a default.
use super::{FillError, Keepout, LayerFill, Pair, Request, Shapes, Support};
use crate::check::json::{self, Value};

/// The schema a request document declares.
pub const REQUEST_SCHEMA: &str = "ariadne-pnr/density-fill-request/1";

/// The most layers a request selects, which bounds the report.
pub const LAYER_LIMIT: usize = 64;

/// The longest length of a request, 10 mm.
const MAX_LENGTH_NM: i64 = 10_000_000;

/// The greatest numbers of a GDSII pair.
const MAX_LAYER: i16 = 1022;
const MAX_DATATYPE: i16 = 255;

type Parsed<T> = Result<T, String>;

impl Request {
    /// Reads one request document. It must fill the whole text, declare
    /// [`REQUEST_SCHEMA`] and pass [`Request::validate`].
    pub fn parse_json(text: &str) -> Result<Self, FillError> {
        let request = json::parse(text)
            .and_then(|value| read(&value))
            .map_err(FillError::Request)?;
        request.validate()?;
        Ok(request)
    }

    /// Checks every length, density and GDSII pair, and that no entry fills
    /// a pair that another entry fills or reads.
    pub fn validate(&self) -> Result<(), FillError> {
        self.check().map_err(FillError::Request)
    }

    fn check(&self) -> Parsed<()> {
        let role = "the request";
        length(role, "grid_nm", self.grid_nm, 1, 1)?;
        if self.layers.is_empty() || self.layers.len() > LAYER_LIMIT {
            return Err(format!(
                "{role}: layers must hold 1 to {LAYER_LIMIT} entries"
            ));
        }
        for layer in &self.layers {
            layer.check(self.grid_nm)?;
        }
        let mut seen = std::collections::BTreeSet::new();
        for shapes in self.layers.iter().flat_map(LayerFill::parts) {
            let (layer, datatype) = shapes.fill;
            if !seen.insert(shapes.fill) {
                return Err(format!("{role}: two entries fill layer {layer}/{datatype}"));
            }
        }
        // What one entry adds must not change what another has measured.
        for shapes in self.layers.iter().flat_map(LayerFill::parts) {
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
        Ok(())
    }
}

impl LayerFill {
    fn check(&self, grid: i64) -> Parsed<()> {
        let role = format!("layer {}", self.shapes.layer);
        length(&role, "width_nm", self.width_nm, 1, grid)?;
        length(&role, "height_nm", self.height_nm, 1, grid)?;
        for offset in [self.offset_nm.0, self.offset_nm.1] {
            length(&role, "each offset_nm", offset, 0, grid)?;
        }
        self.shapes.check(&role, grid)?;
        percent(&role, "target_pct", self.target_pct)?;
        if self.target_pct > self.shapes.max_pct {
            return Err(format!("{role}: target_pct is above max_pct"));
        }
        if let Some(support) = &self.support {
            let role = format!("{role}, the support");
            length(&role, "inset_nm", support.inset_nm, 0, grid)?;
            if 2 * support.inset_nm >= self.width_nm.min(self.height_nm) {
                return Err(format!("{role}: inset_nm leaves no rectangle"));
            }
            support.shapes.check(&role, grid)?;
        }
        Ok(())
    }
}

impl Shapes {
    fn check(&self, role: &str, grid: i64) -> Parsed<()> {
        let keepouts = self.keepouts.iter().map(|keepout| keepout.gds);
        for pair in self
            .drawn
            .iter()
            .copied()
            .chain([self.fill])
            .chain(keepouts)
        {
            if !(0..=MAX_LAYER).contains(&pair.0) || !(0..=MAX_DATATYPE).contains(&pair.1) {
                return Err(format!(
                    "{role}: layer {}/{} is not from 0/0 to {MAX_LAYER}/{MAX_DATATYPE}",
                    pair.0, pair.1
                ));
            }
        }
        if self.drawn.is_empty() || self.drawn.contains(&self.fill) {
            return Err(format!(
                "{role}: drawn must name at least one pair, and not the fill pair"
            ));
        }
        for (key, value, least) in [
            ("spacing_nm", self.spacing_nm, 1),
            ("circuit_spacing_nm", self.circuit_spacing_nm, 1),
            ("obstruction_spacing_nm", self.obstruction_spacing_nm, 0),
            ("edge_spacing_nm", self.edge_spacing_nm, 0),
        ] {
            length(role, key, value, least, grid)?;
        }
        for keepout in &self.keepouts {
            length(role, "a keepout's spacing_nm", keepout.spacing_nm, 0, grid)?;
        }
        percent(role, "max_pct", self.max_pct)
    }
}

fn length(role: &str, key: &str, value: i64, least: i64, grid: i64) -> Parsed<()> {
    if (least..=MAX_LENGTH_NM).contains(&value) && value % grid == 0 {
        return Ok(());
    }
    Err(format!(
        "{role}: {key} must be a whole number of nanometres from {least} to \
         {MAX_LENGTH_NM} and a multiple of {grid}"
    ))
}

fn percent(role: &str, key: &str, value: f64) -> Parsed<()> {
    if (0.0..=100.0).contains(&value) {
        return Ok(());
    }
    Err(format!("{role}: {key} must be a percentage from 0 to 100"))
}

/// The keys of an object.
struct Fields<'a> {
    value: &'a Value,
    role: &'a str,
}

impl<'a> Fields<'a> {
    fn new(value: &'a Value, role: &'a str, keys: &[&str]) -> Parsed<Self> {
        value.keys(role, keys, Some("appears twice"))?;
        Ok(Self { value, role })
    }

    fn length(&self, key: &str) -> Parsed<i64> {
        self.value
            .required(key, self.role)?
            .as_int()
            .ok_or_else(|| format!("{}: {key} must be a whole number of nanometres", self.role))
    }

    fn percent(&self, key: &str) -> Parsed<f64> {
        self.value
            .required(key, self.role)?
            .as_f64()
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
            .collect::<Parsed<_>>()?;
        let role = format!("{}, a keepout", self.role);
        let keepouts = self
            .list("keepouts")?
            .iter()
            .map(|v| {
                let fields = Fields::new(v, &role, &["gds", "spacing_nm"])?;
                Ok(Keepout {
                    gds: fields.pair("gds")?,
                    spacing_nm: fields.length("spacing_nm")?,
                })
            })
            .collect::<Parsed<_>>()?;
        Ok(Shapes {
            layer: self.value.string("layer", self.role)?.to_owned(),
            drawn,
            fill: self.pair("fill")?,
            spacing_nm: self.length("spacing_nm")?,
            circuit_spacing_nm: self.length("circuit_spacing_nm")?,
            obstruction_spacing_nm: self.length("obstruction_spacing_nm")?,
            edge_spacing_nm: self.length("edge_spacing_nm")?,
            keepouts,
            max_pct: self.percent("max_pct")?,
        })
    }
}

/// A GDSII pair. [`Request::validate`] narrows its range further.
fn pair(value: &Value, role: &str, key: &str) -> Parsed<Pair> {
    let number = |v: &Value| i16::try_from(v.as_int()?).ok();
    value
        .as_array()
        .and_then(|found| match found {
            [layer, datatype] => Some((number(layer)?, number(datatype)?)),
            _ => None,
        })
        .ok_or_else(|| {
            format!(
                "{role}: {key} must be a GDSII [layer, datatype] up to [{MAX_LAYER}, {MAX_DATATYPE}]"
            )
        })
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
    let fields = Fields::new(value, role, &["schema", "grid_nm", "layers"])?;
    let schema = value.string("schema", role)?;
    if schema != REQUEST_SCHEMA {
        return Err(format!(
            "{role}: schema must be {REQUEST_SCHEMA}, not {schema}"
        ));
    }
    Ok(Request {
        grid_nm: fields.length("grid_nm")?,
        layers: fields
            .list("layers")?
            .iter()
            .map(layer)
            .collect::<Parsed<_>>()?,
    })
}

fn layer(value: &Value) -> Parsed<LayerFill> {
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
    let fields = Fields::new(value, &role, &keys)?;
    let offset_nm = match fields.list("offset_nm")? {
        [x, y] => x.as_int().zip(y.as_int()),
        _ => None,
    }
    .ok_or_else(|| format!("{role}: offset_nm must be two lengths in nanometres"))?;
    let support = match value.non_null("support") {
        None => None,
        Some(value) => {
            let role = format!("{role}, the support");
            let keys = [&SHAPES[..], &["inset_nm"]].concat();
            let fields = Fields::new(value, &role, &keys)?;
            Some(Support {
                inset_nm: fields.length("inset_nm")?,
                shapes: fields.shapes()?,
            })
        }
    };
    Ok(LayerFill {
        shapes: fields.shapes()?,
        width_nm: fields.length("width_nm")?,
        height_nm: fields.length("height_nm")?,
        offset_nm,
        target_pct: fields.percent("target_pct")?,
        support,
    })
}
