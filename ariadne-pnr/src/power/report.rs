//! The report of a run, JSON of the schema [`REPORT_SCHEMA`].
use crate::metrics::json::Writer;

/// The schema of [`Report::to_json`].
pub const REPORT_SCHEMA: &str = "ariadne-pnr/power-report/1";
/// The most unverified pins the report names; the rest are counted.
pub const UNVERIFIED_LIMIT: usize = 20;

/// What the stage drew and what it could not verify.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub design: String,
    /// One per requested supply, in request order.
    pub supplies: Vec<SupplyReport>,
    /// Pins bound to a supply whose contact was not verified, each as
    /// `(pin, reason)`, at most [`UNVERIFIED_LIMIT`] of them.
    pub unverified: Vec<(String, &'static str)>,
    /// How many more there are.
    pub unverified_omitted: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SupplyReport {
    pub net: String,
    pub rails: usize,
    pub straps: usize,
    pub vias: usize,
    /// Pins the wiring was verified to reach.
    pub reached_pins: usize,
}

impl Report {
    /// Whether every bound supply pin was verified to be reached.
    pub fn contact_verified(&self) -> bool {
        self.unverified.is_empty() && self.unverified_omitted == 0
    }

    pub fn to_json(&self) -> String {
        let mut out = String::new();
        let mut w = Writer::new(&mut out);
        w.begin_object();
        w.key("schema");
        w.string(REPORT_SCHEMA);
        w.key("design");
        w.string(&self.design);
        w.key("contact");
        w.string(if self.contact_verified() {
            "verified"
        } else {
            "unverified"
        });
        w.key("supplies");
        w.begin_array();
        for supply in &self.supplies {
            w.begin_object();
            w.key("net");
            w.string(&supply.net);
            w.key("rails");
            w.usize(supply.rails);
            w.key("straps");
            w.usize(supply.straps);
            w.key("vias");
            w.usize(supply.vias);
            w.key("reached_pins");
            w.usize(supply.reached_pins);
            w.end_object();
        }
        w.end_array();
        w.key("unverified");
        w.begin_object();
        w.key("total");
        w.usize(self.unverified.len() + self.unverified_omitted);
        w.key("omitted");
        w.usize(self.unverified_omitted);
        w.key("items");
        w.begin_array();
        for (pin, reason) in &self.unverified {
            w.begin_object();
            w.key("pin");
            w.string(pin);
            w.key("reason");
            w.string(reason);
            w.end_object();
        }
        w.end_array();
        w.end_object();
        w.end_object();
        out
    }
}
