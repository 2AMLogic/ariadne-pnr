//! The `ariadne-pnr/density-fill/1` JSON document.
use super::Pair;
use crate::metrics::json::Writer;

/// The schema of [`Report`].
pub const REPORT_SCHEMA: &str = "ariadne-pnr/density-fill/1";

/// What a fill measured and added. Its length is bounded by the layers of
/// the request.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    /// The filled structure.
    pub top: String,
    pub input_sha256: String,
    pub output_sha256: String,
    /// `[x0, y0, x1, y1]` of everything under the structure, in microns.
    pub extent_before_um: [f64; 4],
    pub extent_after_um: [f64; 4],
    /// In the order of the request.
    pub layers: Vec<LayerReport>,
}

/// The area a layer covers, overlaps once, and its share of the extent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Coverage {
    pub area_um2: f64,
    pub density_pct: f64,
}

/// How a layer ended against its target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// At the target before any fill. Nothing was added.
    AlreadyMet,
    /// At the target with fill.
    Reached,
    /// Below the target.
    Shortfall,
}

/// What kept a layer from its target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Limit {
    /// The placement found no more legal places.
    Space,
    /// One more rectangle would pass the layer's upper bound.
    MaxDensity,
    /// One more rectangle would pass the upper bound of its support.
    SupportMaxDensity,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LayerReport {
    pub layer: String,
    pub fill: Pair,
    pub target_pct: f64,
    pub max_pct: f64,
    pub before: Coverage,
    pub after: Coverage,
    /// The rectangles added.
    pub rectangles: usize,
    /// The places found. Zero when the layer needed none.
    pub legal_rectangles: usize,
    pub outcome: Outcome,
    /// Set for a shortfall alone.
    pub limit: Option<Limit>,
    pub support: Option<SupportReport>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SupportReport {
    pub layer: String,
    pub fill: Pair,
    pub max_pct: f64,
    pub before: Coverage,
    pub after: Coverage,
    pub rectangles: usize,
}

fn coverage(w: &mut Writer, key: &str, coverage: Coverage) {
    w.key(key);
    w.begin_object();
    w.key("area_um2");
    w.float(coverage.area_um2);
    w.key("density_pct");
    w.float(coverage.density_pct);
    w.end_object();
}

fn name(w: &mut Writer, layer: &str, fill: Pair) {
    w.key("layer");
    w.string(layer);
    w.key("fill");
    w.int_array([fill.0.into(), fill.1.into()]);
}

impl Report {
    /// The report as one line of JSON.
    pub fn to_json(&self) -> String {
        let mut out = String::new();
        let mut w = Writer::new(&mut out);
        w.begin_object();
        w.key("schema");
        w.string(REPORT_SCHEMA);
        w.key("top");
        w.string(&self.top);
        w.key("input_gdsii_sha256");
        w.string(&self.input_sha256);
        w.key("output_gdsii_sha256");
        w.string(&self.output_sha256);
        w.key("extent_before_um");
        w.float_array(self.extent_before_um);
        w.key("extent_after_um");
        w.float_array(self.extent_after_um);
        w.key("layers");
        w.begin_array();
        for layer in &self.layers {
            w.begin_object();
            name(&mut w, &layer.layer, layer.fill);
            w.key("target_pct");
            w.float(layer.target_pct);
            w.key("max_pct");
            w.float(layer.max_pct);
            coverage(&mut w, "before", layer.before);
            coverage(&mut w, "after", layer.after);
            w.key("rectangles");
            w.usize(layer.rectangles);
            w.key("legal_rectangles");
            w.usize(layer.legal_rectangles);
            w.key("result");
            w.string(match layer.outcome {
                Outcome::AlreadyMet => "already_met",
                Outcome::Reached => "reached",
                Outcome::Shortfall => "shortfall",
            });
            w.key("shortfall_pct");
            w.float((layer.target_pct - layer.after.density_pct).max(0.0));
            w.key("limit");
            w.optional_string(layer.limit.map(|limit| match limit {
                Limit::Space => "legal_space",
                Limit::MaxDensity => "max_density",
                Limit::SupportMaxDensity => "support_max_density",
            }));
            w.key("support");
            match &layer.support {
                None => w.null(),
                Some(support) => {
                    w.begin_object();
                    name(&mut w, &support.layer, support.fill);
                    w.key("max_pct");
                    w.float(support.max_pct);
                    coverage(&mut w, "before", support.before);
                    coverage(&mut w, "after", support.after);
                    w.key("rectangles");
                    w.usize(support.rectangles);
                    w.end_object();
                }
            }
            w.end_object();
        }
        w.end_array();
        w.end_object();
        out
    }
}
