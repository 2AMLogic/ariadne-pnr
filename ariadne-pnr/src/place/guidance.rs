//! The net criticality of a timing analysis, read from the guidance it
//! exports for placement, and the wirelength weight it gives each net.
//!
//! # Compatibility contract `ariadne-pnr/chronos-guidance/1`
//!
//! [`Guidance::parse`] reads the JSON timing guidance that Chronos writes
//! for placement and routing (2AMLogic/chronos, the `GuidanceReport` of
//! `chronos-harness`, commit `984e507`, #148). That export names no
//! version, so this crate versions what it accepts, and this is version 1:
//!
//! - The document is one JSON object (RFC 8259).
//! - `nets` is an array with one record per net bit it lists. A record is
//!   an object whose `net_name` is a string, the Verilog spelling of the
//!   net bit, and whose `criticality` is `null`, where no timed path
//!   passes the net bit, or a finite number in `[0, 1]`: the setup slack
//!   of the worst path through the net bit against a reference slack,
//!   clamped and taken to an exponent by Chronos, so that 1 is a failing
//!   path and 0 one with all the slack the reference allows. The range is
//!   judged on the number as written, before it is rounded to `f64`. A net
//!   bit is listed once.
//! - `summary.nets_truncated` is a boolean: whether `nets` leaves net bits
//!   out. Chronos then keeps the most critical ones, the most critical
//!   first.
//! - No other member is read, and each may be anything or absent: `design`,
//!   the rest of `summary`, the other members of a net record,
//!   `violations`, `cell_groups` and `buffer_cells`. A later export may add
//!   members freely.
//! - A document may state the contract it was written for in a top-level
//!   `version`, which must then be the number 1, in every `version` member
//!   should it state several. Any other value is refused
//!   with [`GuidanceCode::UnsupportedVersion`], so an export that changes
//!   what this contract reads is refused once it states a later version,
//!   never misread.
//!
//! # Matching
//!
//! [`Guidance::weights`] matches the records to the design by name, before
//! the placer keeps or drops a net: a record names a net of the design's
//! `NETS`, which takes its weight, or one of its `SPECIALNETS`, which the
//! placer does not model and whose record changes nothing. A record naming
//! anything else is refused with [`GuidanceCode::UnknownNet`]. A net of the
//! design that no record names weighs what a `null` criticality gives, the
//! unit weight.
//!
//! A report with `nets_truncated` set is accepted, and the net bits it
//! leaves out weigh the unit weight. They are the least critical ones, at
//! most as critical as the last one listed, so the unit weight understates
//! such a net by at most what the least listed criticality would add to it;
//! [`Guidance::truncated`] says whether a report is cut. `design` is read
//! as written and compared with nothing: a DEF design name and a Verilog
//! module name need not agree, and the net names decide.
//!
//! # Limits
//!
//! At most [`MAX_BYTES`] bytes are read, judged before anything is parsed,
//! and the document may nest at most 256 levels. An error lists at most
//! [`MAX_DIAGNOSTICS`] diagnostics and counts the rest in
//! [`GuidanceError::omitted`]. `summary.nets_truncated` is judged first,
//! wherever `summary` stands, then `nets`, its records in document order.
//!
//! # Weight mapping
//!
//! The exported criticality `c` is the input of the mapping and is not
//! transformed again: a net weighs `1 + (w - 1) c` for the critical net
//! weight `w`
//! ([`GlobalPlaceOptions::critical_net_weight`](super::global::GlobalPlaceOptions::critical_net_weight)),
//! a finite number of at least one. So a net of criticality zero weighs
//! what an unlisted or a `null` one weighs, one; a net of criticality one
//! weighs `w`; and a larger criticality never weighs less. The module
//! documentation of [`super::global`] says where the weight enters the
//! placement.

use crate::check::json::{self, Value};
use crate::def::Design;
use crate::metrics::json::Writer;
use std::collections::{HashMap, HashSet};
use std::fmt;

/// The compatibility contract a document is read under, as the JSON of an
/// error spells it.
pub const SCHEMA: &str = "ariadne-pnr/chronos-guidance/1";
/// The largest guidance document read, in bytes.
pub const MAX_BYTES: usize = 64 << 20;
/// The diagnostics an error lists before it counts the rest as omitted.
pub const MAX_DIAGNOSTICS: usize = 16;

/// The net criticality of a guidance document.
#[derive(Debug, Clone, PartialEq)]
pub struct Guidance {
    design: Option<String>,
    truncated: bool,
    /// The listed net bits in document order: the name and the criticality,
    /// `None` where the record states `null`. The names are distinct.
    nets: Vec<(String, Option<f64>)>,
}

/// Why no guidance could be read or matched.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GuidanceError {
    /// The defects found, in document order, at most [`MAX_DIAGNOSTICS`].
    pub diagnostics: Vec<GuidanceDiagnostic>,
    /// Diagnostics beyond [`MAX_DIAGNOSTICS`].
    pub omitted: usize,
}

/// One defect: its kind, the member or net it concerns, and what is wrong.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuidanceDiagnostic {
    pub code: GuidanceCode,
    pub subject: String,
    pub message: String,
}

/// The kind of a defect, as the JSON of an error spells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GuidanceCode {
    /// The document has more than [`MAX_BYTES`] bytes.
    TooLarge,
    /// The document is not JSON, or nests deeper than 256 levels.
    MalformedJson,
    /// The stated `version` is not the number 1.
    UnsupportedVersion,
    /// The document, `nets` or `summary.nets_truncated` is not what the
    /// contract reads.
    MalformedDocument,
    /// A record is not an object or states no `net_name` string.
    MalformedNet,
    /// A `criticality` is neither `null` nor a number.
    MalformedCriticality,
    /// A `criticality` is a number that is not finite, such as `1e999`.
    NonFiniteCriticality,
    /// A `criticality` is outside `[0, 1]`.
    CriticalityOutOfRange,
    /// A net bit is listed twice.
    DuplicateNet,
    /// A record names no net of the design.
    UnknownNet,
    /// The critical net weight given to [`Guidance::weights`] is not a
    /// finite number of at least one.
    InvalidWeight,
}

impl GuidanceCode {
    /// The spelling in the JSON of an error.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::TooLarge => "too_large",
            Self::MalformedJson => "malformed_json",
            Self::UnsupportedVersion => "unsupported_version",
            Self::MalformedDocument => "malformed_document",
            Self::MalformedNet => "malformed_net",
            Self::MalformedCriticality => "malformed_criticality",
            Self::NonFiniteCriticality => "non_finite_criticality",
            Self::CriticalityOutOfRange => "criticality_out_of_range",
            Self::DuplicateNet => "duplicate_net",
            Self::UnknownNet => "unknown_net",
            Self::InvalidWeight => "invalid_weight",
        }
    }
}

impl fmt::Display for GuidanceDiagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} [{}]: {}",
            self.subject,
            self.code.as_str(),
            self.message
        )
    }
}

impl fmt::Display for GuidanceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} diagnostic(s)", self.diagnostics.len() + self.omitted)?;
        for diagnostic in &self.diagnostics {
            write!(f, "\n{diagnostic}")?;
        }
        Ok(())
    }
}

impl std::error::Error for GuidanceError {}

impl GuidanceError {
    /// An error holding one diagnostic.
    fn single(code: GuidanceCode, subject: &str, message: impl Into<String>) -> Self {
        Self {
            diagnostics: vec![GuidanceDiagnostic {
                code,
                subject: subject.to_owned(),
                message: message.into(),
            }],
            omitted: 0,
        }
    }

    /// The error as JSON: the schema, then `error` with `diagnostics` (each
    /// `code`, `subject` and `message`) and `omitted`.
    pub fn to_json(&self) -> String {
        let mut out = String::new();
        let mut w = Writer::new(&mut out);
        w.begin_object();
        w.key("schema");
        w.string(SCHEMA);
        w.key("error");
        w.begin_object();
        w.key("diagnostics");
        w.begin_array();
        for diagnostic in &self.diagnostics {
            w.begin_object();
            w.key("code");
            w.string(diagnostic.code.as_str());
            w.key("subject");
            w.string(&diagnostic.subject);
            w.key("message");
            w.string(&diagnostic.message);
            w.end_object();
        }
        w.end_array();
        w.key("omitted");
        w.usize(self.omitted);
        w.end_object();
        w.end_object();
        out
    }
}

/// Gathers the diagnostics of one document as it is read.
#[derive(Debug, Default)]
struct Found {
    error: GuidanceError,
}

impl Found {
    fn push(&mut self, code: GuidanceCode, subject: &str, message: impl Into<String>) {
        if self.error.diagnostics.len() < MAX_DIAGNOSTICS {
            self.error.diagnostics.push(GuidanceDiagnostic {
                code,
                subject: subject.to_owned(),
                message: message.into(),
            });
        } else {
            self.error.omitted += 1;
        }
    }

    fn finish(self) -> Result<(), GuidanceError> {
        if self.error.diagnostics.is_empty() {
            Ok(())
        } else {
            Err(self.error)
        }
    }
}

/// A JSON value as a diagnostic names it: a number as written, the rest by
/// its kind.
fn spell(text: &str) -> String {
    match json::parse(text) {
        Ok(Value::Int(_) | Value::Float(_)) | Err(_) => text.to_owned(),
        Ok(other) => other.to_string(),
    }
}

/// A JSON number as written, without rounding: its magnitude is
/// `0.digits` times ten to the `point`. Rounding to `f64` would move the
/// near neighbours of zero and one onto them.
struct Decimal {
    negative: bool,
    /// The significant digits, with no zero at either end; empty for zero.
    digits: String,
    point: i128,
}

impl Decimal {
    /// Reads `text`, or `None` when it starts no JSON number. `text` is one
    /// well-formed JSON value.
    fn read(text: &str) -> Option<Self> {
        let unsigned = text.strip_prefix('-').unwrap_or(text);
        if !unsigned.starts_with(|c: char| c.is_ascii_digit()) {
            return None;
        }
        let (mantissa, exponent) = unsigned.split_once(['e', 'E']).unwrap_or((unsigned, "0"));
        let (integer, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
        let all = format!("{integer}{fraction}");
        let significant = all.trim_start_matches('0');
        let leading = all.len() - significant.len();
        // An exponent beyond `i64` is as good as the end of its range.
        let exponent = exponent
            .parse::<i64>()
            .unwrap_or(if exponent.starts_with('-') {
                i64::MIN
            } else {
                i64::MAX
            });
        Some(Self {
            negative: unsigned.len() < text.len(),
            digits: significant.trim_end_matches('0').to_owned(),
            point: i128::from(exponent) + integer.len() as i128 - leading as i128,
        })
    }

    fn is_one(&self) -> bool {
        !self.negative && self.digits == "1" && self.point == 1
    }

    /// Whether the number is in `[0, 1]`; a negative zero is zero.
    fn is_in_unit_interval(&self) -> bool {
        self.digits.is_empty() || (!self.negative && (self.point <= 0 || self.is_one()))
    }
}

/// The wirelength weight of a net of `criticality`: see the module
/// documentation.
pub(crate) fn weight_of(criticality: Option<f64>, critical_net_weight: f64) -> f64 {
    criticality.map_or(1.0, |c| 1.0 + (critical_net_weight - 1.0) * c)
}

impl Guidance {
    /// Reads the guidance `text` states under the module's contract.
    ///
    /// # Errors
    ///
    /// [`GuidanceError`] with one diagnostic for a document that is too
    /// large, malformed, not an object or of another version, and with the
    /// document's defects in order otherwise: a malformed `nets` or
    /// `summary.nets_truncated`, a malformed record, a malformed, non-finite
    /// or out-of-range `criticality`, a net bit listed twice. The net names
    /// are matched to a design by [`weights`](Self::weights), not here.
    pub fn parse(text: &str) -> Result<Self, GuidanceError> {
        Self::read(text, MAX_BYTES).map(|(guidance, _)| guidance)
    }

    /// [`parse`] with the JSON document it judged, for a reader of the
    /// members the contract leaves unread.
    pub(crate) fn parse_with_document(text: &str) -> Result<(Self, Value), GuidanceError> {
        Self::read(text, MAX_BYTES)
    }

    /// [`parse`] under a byte limit of its own, with the document read.
    fn read(text: &str, max_bytes: usize) -> Result<(Self, Value), GuidanceError> {
        if text.len() > max_bytes {
            return Err(GuidanceError::single(
                GuidanceCode::TooLarge,
                "document",
                format!(
                    "the guidance is {} bytes; at most {max_bytes} are read",
                    text.len()
                ),
            ));
        }
        let document = match json::parse(text) {
            Ok(document) => document,
            Err(message) => {
                return Err(GuidanceError::single(
                    GuidanceCode::MalformedJson,
                    "document",
                    message,
                ));
            }
        };
        if document.as_object().is_none() {
            return Err(GuidanceError::single(
                GuidanceCode::MalformedDocument,
                "document",
                "the guidance must be a JSON object",
            ));
        }
        let members = json::members(text);
        // Every `version` member is judged, not only the one a reader would
        // pick, so that their order cannot decide what the document states.
        let other_version = members.iter().find(|(name, stated)| {
            name == "version" && !Decimal::read(stated).is_some_and(|d| d.is_one())
        });
        if let Some((_, stated)) = other_version {
            return Err(GuidanceError::single(
                GuidanceCode::UnsupportedVersion,
                "version",
                format!(
                    "the guidance states version {}; this crate reads version 1",
                    spell(stated)
                ),
            ));
        }
        let mut found = Found::default();
        let truncated = document
            .get("summary")
            .and_then(|summary| summary.get("nets_truncated"))
            .and_then(Value::as_bool);
        let truncated = match truncated {
            Some(truncated) => truncated,
            None => {
                found.push(
                    GuidanceCode::MalformedDocument,
                    "summary.nets_truncated",
                    "must be a boolean",
                );
                false
            }
        };
        let records = document.get("nets").and_then(Value::as_array);
        let mut nets: Vec<(String, Option<f64>)> = Vec::new();
        match records {
            Some(records) => {
                let written = members
                    .iter()
                    .find(|(name, _)| name == "nets")
                    .map_or_else(Vec::new, |(_, value)| json::elements(value));
                nets = Self::records(records, &written, &mut found);
            }
            None => found.push(GuidanceCode::MalformedDocument, "nets", "must be an array"),
        }
        found.finish()?;
        let guidance = Self {
            design: document
                .get("design")
                .and_then(Value::as_str)
                .map(str::to_owned),
            truncated,
            nets,
        };
        Ok((guidance, document))
    }

    /// The net records of `records` in order, each defect of one pushed to
    /// `found`. A defective record is left out. `written` is the text of
    /// each record, in the same order.
    fn records(
        records: &[Value],
        written: &[&str],
        found: &mut Found,
    ) -> Vec<(String, Option<f64>)> {
        let mut nets: Vec<(String, Option<f64>)> = Vec::with_capacity(records.len());
        let mut listed: HashSet<&str> = HashSet::with_capacity(records.len());
        for (index, (record, text)) in records.iter().zip(written).enumerate() {
            let fields = record.as_object();
            let name = record.get("net_name").and_then(Value::as_str);
            let Some(name) = name.filter(|_| fields.is_some()) else {
                found.push(
                    GuidanceCode::MalformedNet,
                    &format!("nets[{index}]"),
                    if fields.is_some() {
                        "net_name must be a string"
                    } else {
                        "must be an object"
                    },
                );
                continue;
            };
            if !listed.insert(name) {
                found.push(
                    GuidanceCode::DuplicateNet,
                    name,
                    "nets lists this net bit twice",
                );
                continue;
            }
            let criticality = match record.get("criticality") {
                Some(value) if value.is_null() => None,
                Some(value @ (Value::Int(_) | Value::Float(_))) => {
                    let Some(criticality) = value.as_f64() else {
                        found.push(
                            GuidanceCode::NonFiniteCriticality,
                            name,
                            "criticality must be finite",
                        );
                        continue;
                    };
                    let stated = json::members(text)
                        .into_iter()
                        .find(|(member, _)| member == "criticality")
                        .map_or("", |(_, stated)| stated);
                    if !Decimal::read(stated).is_some_and(|d| d.is_in_unit_interval()) {
                        found.push(
                            GuidanceCode::CriticalityOutOfRange,
                            name,
                            format!("criticality {stated} is outside [0, 1]"),
                        );
                        continue;
                    }
                    Some(criticality)
                }
                _ => {
                    found.push(
                        GuidanceCode::MalformedCriticality,
                        name,
                        "criticality must be null or a number",
                    );
                    continue;
                }
            };
            nets.push((name.to_owned(), criticality));
        }
        nets
    }

    /// The net weights of `design`'s `NETS`, in that order: that of the
    /// record naming each net, and the unit weight for a net that no record
    /// names or whose record states `null`. `critical_net_weight` is the
    /// weight of a net of criticality one.
    ///
    /// # Errors
    ///
    /// [`GuidanceError`] with one [`GuidanceCode::InvalidWeight`] diagnostic
    /// when `critical_net_weight` is not a finite number of at least one, and
    /// otherwise with an [`GuidanceCode::UnknownNet`] diagnostic per
    /// record that names no net of `NETS` or `SPECIALNETS`, in document
    /// order.
    pub fn weights(
        &self,
        design: &Design,
        critical_net_weight: f64,
    ) -> Result<Vec<f64>, GuidanceError> {
        if !(critical_net_weight.is_finite() && critical_net_weight >= 1.0) {
            return Err(GuidanceError::single(
                GuidanceCode::InvalidWeight,
                "critical_net_weight",
                "must be a finite number of at least one",
            ));
        }
        let mut weights = vec![1.0; design.nets.len()];
        let by_name: HashMap<&str, usize> = self
            .nets
            .iter()
            .enumerate()
            .map(|(index, (name, _))| (name.as_str(), index))
            .collect();
        let mut matched = vec![false; self.nets.len()];
        for (weight, net) in weights.iter_mut().zip(&design.nets) {
            if let Some(&index) = by_name.get(net.name.as_str()) {
                matched[index] = true;
                *weight = weight_of(self.nets[index].1, critical_net_weight);
            }
        }
        for net in &design.special_nets {
            if let Some(&index) = by_name.get(net.name.as_str()) {
                matched[index] = true;
            }
        }
        let mut found = Found::default();
        for ((name, _), matched) in self.nets.iter().zip(&matched) {
            if !*matched {
                found.push(
                    GuidanceCode::UnknownNet,
                    name,
                    "no net of the design has this name",
                );
            }
        }
        found.finish()?;
        Ok(weights)
    }

    /// The `design` of the document as written, or `None` when it states no
    /// string. Compared with nothing.
    pub fn design(&self) -> Option<&str> {
        self.design.as_deref()
    }

    /// Whether `summary.nets_truncated` is set: the document leaves net
    /// bits out.
    pub fn truncated(&self) -> bool {
        self.truncated
    }

    /// The listed net bits in document order, each with its criticality,
    /// `None` where the record states `null`.
    pub fn nets(&self) -> &[(String, Option<f64>)] {
        &self.nets
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A record of the contract's shape with the criticality `criticality`.
    fn record(name: &str, criticality: &str) -> String {
        format!(
            "{{\"net_name\":\"{name}\",\"driver_pin\":\"u1/A\",\"sink_count\":1,\
             \"total_load_ff\":2.0,\"max_cap_limit_ff\":null,\"cap_slack_ff\":null,\
             \"worst_sink_slew_ps\":20.0,\"max_slew_limit_ps\":100.0,\"slew_slack_ps\":80.0,\
             \"worst_setup_slack_ps\":11.5,\"worst_hold_slack_ps\":22.0,\
             \"criticality\":{criticality}}}"
        )
    }

    /// A document of the contract's shape around `records`.
    fn document(records: &[String]) -> String {
        let mut text = String::from(
            "{\"design\":\"top\",\"summary\":{\"worst_setup_slack_ps\":11.5,\
             \"total_negative_setup_slack_ps\":0.0,\"worst_hold_slack_ps\":22.0,\
             \"total_negative_hold_slack_ps\":0.0,\"electrical_violation_count\":1,\
             \"net_count\":9,\"nets_truncated\":false,\"reference_slack_ps\":100.0},\
             \"nets\":[",
        );
        text.push_str(&records.join(","));
        text.push_str(
            "],\"violations\":[{\"pin\":\"u1/A\",\"kind\":\"max_capacitance\",\
             \"limit\":50.0,\"value\":60.0,\"slack\":-10.0}],\
             \"cell_groups\":[{\"cells\":[{\"name\":\"BUF1\",\"drive_ps_per_ff\":54.1,\
             \"footprint\":\"BUF\"}]}],\"buffer_cells\":[{\"name\":\"BUF1\",\
             \"drive_ps_per_ff\":54.1,\"footprint\":\"BUF\"}]}",
        );
        text
    }

    /// `document(records)` with `member` in place of its `design`.
    fn with_member(records: &[String], member: &str) -> String {
        let text = document(records);
        format!("{member}{}", &text[text.find(',').unwrap() + 1..])
    }

    fn codes(error: &GuidanceError) -> Vec<GuidanceCode> {
        error.diagnostics.iter().map(|d| d.code).collect()
    }

    #[test]
    fn reads_the_export_as_version_1() {
        let text = document(&[
            record("clk", "null"),
            record("n1", "0.8837"),
            record("n2", "1"),
            record("q1", "0"),
        ]);
        let guidance = Guidance::parse(&text).unwrap();
        assert_eq!(guidance.design(), Some("top"));
        assert!(!guidance.truncated());
        assert_eq!(
            guidance.nets(),
            [
                ("clk".to_owned(), None),
                ("n1".to_owned(), Some(0.8837)),
                ("n2".to_owned(), Some(1.0)),
                ("q1".to_owned(), Some(0.0)),
            ]
        );
        // The same document may state the contract it was written for.
        for stated in ["{\"version\":1,", "{\"version\":1.0,", "{\"version\":1e0,"] {
            assert_eq!(
                Guidance::parse(&with_member(&[], stated)).unwrap(),
                Guidance {
                    design: None,
                    truncated: false,
                    nets: Vec::new(),
                }
            );
        }
        // Only the members of the contract are read: the rest may be absent
        // or anything, and a member unknown to the contract changes nothing.
        let bare = Guidance::parse("{\"summary\":{\"nets_truncated\":true},\"nets\":[]}").unwrap();
        assert_eq!((bare.design(), bare.truncated()), (None, true));
        let odd = Guidance::parse(&with_member(
            &[record("a", "0.5")],
            "{\"design\":[],\"extra\":{\"x\":1},",
        ))
        .unwrap();
        assert_eq!(odd.design(), None);
        assert_eq!(
            odd.nets(),
            [("a".to_owned(), Some(0.5))],
            "a bad member the contract does not read is not judged"
        );
        let later = with_member(&[record("a", "0.5")], "{\"schema\":\"anything\",");
        assert_eq!(Guidance::parse(&later).unwrap(), odd);
    }

    #[test]
    fn refuses_every_other_explicit_version() {
        let records = [record("a", "0.5")];
        for (stated, spelled) in [
            ("{\"version\":2,", "2"),
            ("{\"version\":0,", "0"),
            ("{\"version\":1.5,", "1.5"),
            ("{\"version\":1e999,", "1e999"),
            ("{\"version\":\"1\",", "a string"),
            ("{\"version\":null,", "null"),
            ("{\"version\":true,", "a boolean"),
            ("{\"version\":[1],", "an array"),
            ("{\"version\":{},", "an object"),
        ] {
            let error = Guidance::parse(&with_member(&records, stated)).unwrap_err();
            assert_eq!(
                codes(&error),
                [GuidanceCode::UnsupportedVersion],
                "{stated}"
            );
            assert_eq!(
                error.to_string(),
                format!(
                    "1 diagnostic(s)\nversion [unsupported_version]: the guidance states \
                     version {spelled}; this crate reads version 1"
                ),
                "{stated}"
            );
            assert_eq!(error.omitted, 0);
        }
    }

    #[test]
    fn refuses_malformed_documents() {
        for text in ["", "{", "[1,]", "1 2", "{\"a\":1,}", "nul"] {
            let error = Guidance::parse(text).unwrap_err();
            assert_eq!(codes(&error), [GuidanceCode::MalformedJson], "{text:?}");
            assert_eq!(error.omitted, 0);
        }
        // The reader's bound on nesting: a record of 255 nested arrays
        // reads, one more is refused.
        let nested = |depth: usize| {
            let brackets = format!("{}{}", "[".repeat(depth), "]".repeat(depth));
            document(&[brackets])
        };
        let error = Guidance::parse(&nested(256)).unwrap_err();
        assert_eq!(
            error.to_string(),
            "1 diagnostic(s)\ndocument [malformed_json]: nesting deeper than 256 levels"
        );
        assert_eq!(
            Guidance::parse(&nested(255)).unwrap_err().diagnostics[0].subject,
            "nets[0]"
        );

        for text in ["[]", "\"x\"", "1", "null"] {
            let error = Guidance::parse(text).unwrap_err();
            assert_eq!(
                error.to_string(),
                "1 diagnostic(s)\ndocument [malformed_document]: the guidance must be a JSON object"
            );
        }
        let flag = ("summary.nets_truncated", GuidanceCode::MalformedDocument);
        let array = ("nets", GuidanceCode::MalformedDocument);
        let record = ("nets[0]", GuidanceCode::MalformedNet);
        for (text, expected) in [
            ("{}", vec![flag, array]),
            ("{\"summary\":{},\"nets\":[]}", vec![flag]),
            ("{\"summary\":null,\"nets\":[]}", vec![flag]),
            (
                "{\"summary\":{\"nets_truncated\":0},\"nets\":[]}",
                vec![flag],
            ),
            (
                "{\"summary\":{\"nets_truncated\":\"false\"},\"nets\":[]}",
                vec![flag],
            ),
            (
                "{\"summary\":{\"nets_truncated\":false},\"nets\":{}}",
                vec![array],
            ),
            (
                "{\"summary\":{\"nets_truncated\":false},\"nets\":null}",
                vec![array],
            ),
            ("{\"summary\":{\"nets_truncated\":false}}", vec![array]),
            ("{\"nets\":[]}", vec![flag]),
            ("{\"summary\":{},\"nets\":[1]}", vec![flag, record]),
            // The member read first wins, as in every JSON reader of the crate.
            (
                "{\"summary\":{},\"summary\":{\"nets_truncated\":false},\"nets\":[]}",
                vec![flag],
            ),
            (
                "{\"nets\":[1],\"nets\":[],\"summary\":{\"nets_truncated\":false}}",
                vec![record],
            ),
        ] {
            let error = Guidance::parse(text).unwrap_err();
            assert_eq!(
                error
                    .diagnostics
                    .iter()
                    .map(|d| (d.subject.as_str(), d.code))
                    .collect::<Vec<_>>(),
                expected,
                "{text}"
            );
            assert_eq!(error.omitted, 0, "{text}");
        }
        assert_eq!(
            Guidance::parse("{}").unwrap_err().to_string(),
            "2 diagnostic(s)\nsummary.nets_truncated [malformed_document]: must be a boolean\n\
             nets [malformed_document]: must be an array"
        );
    }

    #[test]
    fn refuses_bad_records_in_document_order() {
        let text = document(&[
            "[]".to_owned(),
            "{\"criticality\":null}".to_owned(),
            "{\"net_name\":7,\"criticality\":null}".to_owned(),
            record("a", "0.1"),
            record("b", "\"0.5\""),
            record("c", "1e999"),
            record("d", "-0.25"),
            record("e", "1.0001"),
            record("a", "0.9"),
            record("f", "true"),
            record("g", "{}"),
            record("h", "[]"),
            "{\"net_name\":\"i\"}".to_owned(),
        ]);
        let error = Guidance::parse(&text).unwrap_err();
        assert_eq!(
            error.to_string(),
            "12 diagnostic(s)\n\
             nets[0] [malformed_net]: must be an object\n\
             nets[1] [malformed_net]: net_name must be a string\n\
             nets[2] [malformed_net]: net_name must be a string\n\
             b [malformed_criticality]: criticality must be null or a number\n\
             c [non_finite_criticality]: criticality must be finite\n\
             d [criticality_out_of_range]: criticality -0.25 is outside [0, 1]\n\
             e [criticality_out_of_range]: criticality 1.0001 is outside [0, 1]\n\
             a [duplicate_net]: nets lists this net bit twice\n\
             f [malformed_criticality]: criticality must be null or a number\n\
             g [malformed_criticality]: criticality must be null or a number\n\
             h [malformed_criticality]: criticality must be null or a number\n\
             i [malformed_criticality]: criticality must be null or a number"
        );
        assert_eq!(error.omitted, 0);
        assert_eq!(
            Guidance::parse(&text).unwrap_err(),
            error,
            "the diagnostics of one document repeat"
        );
        // The same records without their defects read; the endpoints and a
        // negative zero are criticalities.
        let text = document(&[
            record("j", "-0.0"),
            record("a", "0.1"),
            record("k", "0"),
            record("l", "1"),
            record("m", "1e0"),
        ]);
        assert_eq!(
            Guidance::parse(&text).unwrap().nets(),
            [
                ("j".to_owned(), Some(0.0)),
                ("a".to_owned(), Some(0.1)),
                ("k".to_owned(), Some(0.0)),
                ("l".to_owned(), Some(1.0)),
                ("m".to_owned(), Some(1.0)),
            ]
        );
    }

    #[test]
    fn lists_at_most_max_diagnostics_and_counts_the_rest() {
        let bad: Vec<String> = (0..MAX_DIAGNOSTICS * 3)
            .map(|i| record(&format!("n{i}"), "2"))
            .collect();
        let text = document(&bad);
        let error = Guidance::parse(&text).unwrap_err();
        assert_eq!(error.diagnostics.len(), MAX_DIAGNOSTICS);
        assert_eq!(error.omitted, MAX_DIAGNOSTICS * 2);
        assert_eq!(
            (
                error.diagnostics[0].subject.as_str(),
                error.diagnostics[MAX_DIAGNOSTICS - 1].subject.as_str()
            ),
            ("n0", "n15")
        );
        assert_eq!(
            error.to_string().lines().next(),
            Some(format!("{} diagnostic(s)", MAX_DIAGNOSTICS * 3).as_str())
        );
        // Equal documents give equal diagnostics and equal JSON.
        assert_eq!(Guidance::parse(&text).unwrap_err(), error);
        assert_eq!(
            Guidance::parse(&text).unwrap_err().to_json(),
            error.to_json()
        );
        assert_eq!(
            error.to_json(),
            format!(
                "{{\"schema\":\"ariadne-pnr/chronos-guidance/1\",\"error\":{{\"diagnostics\":[{}],\
                 \"omitted\":{}}}}}",
                (0..MAX_DIAGNOSTICS)
                    .map(|i| format!(
                        "{{\"code\":\"criticality_out_of_range\",\"subject\":\"n{i}\",\
                         \"message\":\"criticality 2 is outside [0, 1]\"}}"
                    ))
                    .collect::<Vec<_>>()
                    .join(","),
                MAX_DIAGNOSTICS * 2
            )
        );
        let unknown = GuidanceError::single(
            GuidanceCode::UnknownNet,
            "x",
            "no net of the design has this name",
        );
        assert_eq!(
            unknown.to_json(),
            "{\"schema\":\"ariadne-pnr/chronos-guidance/1\",\"error\":{\"diagnostics\":[{\"code\":\
             \"unknown_net\",\"subject\":\"x\",\"message\":\"no net of the design has this name\"}],\
             \"omitted\":0}}"
        );
    }

    #[test]
    fn bounds_the_document_size_before_parsing() {
        let text = document(&[record("a", "0.5")]);
        assert_eq!(Guidance::read(&text, text.len()).unwrap().0.nets().len(), 1);
        // Not JSON either, so the bound is judged before a byte is parsed.
        let error = Guidance::read("x", 0).unwrap_err();
        assert_eq!(
            error.to_string(),
            "1 diagnostic(s)\ndocument [too_large]: the guidance is 1 bytes; at most 0 are read"
        );
        let oversized = " ".repeat(MAX_BYTES + 1);
        assert_eq!(
            Guidance::parse(&oversized).unwrap_err().diagnostics[0].code,
            GuidanceCode::TooLarge
        );
    }

    #[test]
    fn hands_the_judged_document_to_its_reader() {
        let text = document(&[record("a", "0.5")]);
        let (guidance, document) = Guidance::parse_with_document(&text).unwrap();
        assert_eq!(guidance, Guidance::parse(&text).unwrap());
        assert_eq!(document.get("design").and_then(Value::as_str), Some("top"));
        assert_eq!(
            document
                .get("nets")
                .and_then(Value::as_array)
                .map(<[_]>::len),
            Some(1)
        );
        // A refused document gives its reader nothing.
        assert!(Guidance::parse_with_document("{}").is_err());
        assert!(Guidance::parse_with_document("x").is_err());
    }

    #[test]
    fn maps_criticality_to_weight() {
        for weight in [1.0, 2.0, 2.5, 10.0, 1e6] {
            assert_eq!(weight_of(None, weight), 1.0);
            assert_eq!(weight_of(Some(0.0), weight), 1.0);
            assert_eq!(weight_of(Some(-0.0), weight), 1.0);
            assert_eq!(weight_of(Some(1.0), weight), weight);
            // Strictly increasing while the weight is not one, at the four
            // decimals the export rounds a criticality to.
            let mut previous = 1.0;
            for c in [0.0001, 0.1, 0.25, 0.5, 0.7428, 0.8837, 0.9999] {
                let next = weight_of(Some(c), weight);
                assert!(next >= previous, "{weight}, {c}");
                assert_eq!(next > previous, weight > 1.0, "{weight}, {c}");
                if weight > 1.0 {
                    assert!(
                        ((next - 1.0) / (weight - 1.0) - c).abs() < 1e-12,
                        "{weight}, {c}"
                    );
                }
                previous = next;
            }
            assert!(weight_of(Some(0.9999), weight) <= weight);
        }
    }
}
