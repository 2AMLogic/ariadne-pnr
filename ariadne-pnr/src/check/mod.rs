//! The checker: one command that judges a finished place-and-route
//! submission against the design inputs it came from, whatever tool made it.
//! [`run`] reads a [`Request`] and returns a [`Report`]; each gate reports
//! `pass`, `fail` or `unverified` on its own, and the verdict is `fail` when
//! any gate fails, `unverified` when any is left unverified, and `pass` only
//! when every gate passes.
//!
//! # Request
//!
//! ```json
//! {
//!   "schema": "ariadne-pnr/check-request/1",
//!   "top": "chip",
//!   "inputs": { "netlist": "input.v", "def": "floorplan.def",
//!               "lef": ["technology.lef", "cells.lef"], "liberty": ["cells.lib"] },
//!   "submission": { "def": "output.def", "netlist": "output.v", "gds": "output.gds",
//!                   "spef": "output.spef" },
//!   "tools": { "yosys": { "binary": "yosys", "version": "Yosys 0.67", "timeout_s": 120 },
//!              "klt": { "binary": "klt", "version": "klt 0.10.11" },
//!              "openroad": { "binary": "openroad", "version": "26Q3-1510", "timeout_s": 120 } },
//!   "equiv": { "timeout_s": 600, "induction_depth": 4 },
//!   "drc": { "deck": "sky130", "top": "chip", "timeout_s": 300 },
//!   "stack": { "conductors": [{"name": "M1", "layer": [1, 0]}, {"name": "M2", "layer": [3, 0]}],
//!              "vias": [{"name": "V1", "layer": [2, 0], "between": ["M1", "M2"]}] },
//!   "metrics": { "extractor": "OpenROAD OpenRCX 26Q3-1510",
//!                "sta": { "cell_library": "sky130_fd_sc_hd", "corner": "tt_025C_1v80",
//!                         "clock_port": "clk", "clock_period_ns": 10.0,
//!                         "input_delay_ns": 0.0, "output_delay_ns": 0.0,
//!                         "propagated_clock": true, "activity": 0.1, "duty": 0.5 } },
//!   "max_findings": 100
//! }
//! ```
//!
//! Every path is relative to the request file. `tools`, `equiv`, `drc`,
//! `stack`, `metrics`, `submission.gds` and `submission.spef` may be
//! omitted. `stack` names the conductor and via layers of `submission.gds`
//! in the form `klt components` takes, and with it the checker asks that
//! program which component each pin's point lies on. `stack.wells`, a list
//! of LEF layer names such as `["nwell", "pwell"]`, sets aside the shapes
//! that supply pins draw on those `MASTERSLICE` layers; well ties are then
//! not judged. A tool's `version` is
//! the prefix its reported version must have; another version leaves the
//! gates that need the tool `unverified`. `tools.openroad` names the binary
//! that judges placement, and its pin also binds the engine that `klt sta`
//! reports; `klt` finds that one on `PATH` itself, so `binary` does not
//! reach it. `max_findings` bounds each diagnostic list, 1 to 1000; in a full
//! list a `fail` finding takes the place of an `unverified` one.
//!
//! # Gates
//!
//! | Gate | What it holds | Needs |
//! |---|---|---|
//! | `inputs_unchanged` | Die, ports, the instances the reference DEF holds `FIXED` or `COVER` (its macros and pads), every sequential cell by instance, and the reference's blockages. A sequential cell may change drive strength, never function. | DEF reader, Yosys, Liberty |
//! | `def_netlist_agree` | The submitted DEF and netlist name the same instances with the same cells, except physical-only cells, and join the same endpoints. | DEF reader, Yosys, Liberty |
//! | `equivalence` | The submitted netlist is logically equivalent to the input, by `klt equiv` with `engine: "yosys-sequential"`. | `klt`, Yosys |
//! | `placement_legal` | OpenROAD's `check_placement` finds no cell unplaced, off a site, outside the rows or overlapping another. The DEF and LEF files are given to OpenROAD as the request names them. | OpenROAD |
//! | `nets_routed` | Every signal net with two or more connections carries wiring, and the DEF's wiring, drawn as metal, joins each signal net's pins and touches no other net. With a `stack`, also that the pins of every signal net lie on one component of `submission.gds` and no other net's pin lies on it. | DEF reader; `klt` and a layout for the second |
//! | `power_connected` | Every pin the LEF declares `USE POWER` or `USE GROUND` is named by a net of that use, in `NETS` or `SPECIALNETS`, and the DEF's metal joins the pins of each supply net and touches no other. With a `stack`, also that every pin of a supply net lies where the net's other pins lie. | DEF reader, LEF reader; `klt` and a layout for the second |
//! | `antenna_ratios` | The LEF's process antenna ratios hold for every gate of every signal net at every fabrication step, on the DEF's wiring drawn as metal. LEF without antenna ratios, or without a gate area for an input pin, is `unverified`, never `pass`. The rules and assumptions are in `docs/checker.md`. | DEF reader, LEF reader |
//! | `drc_clean` | `klt drc` on `submission.gds` reports `clean` with the request's deck. | `klt`, a layout, a deck |
//!
//! # Metrics
//!
//! | Metric | Unit | From | Needs |
//! |---|---|---|---|
//! | `setup_wns_s`, `setup_tns_s`, `hold_wns_s`, `hold_tns_s` | s | `klt sta` on the submission with its SPEF | `klt`, OpenROAD, a PDK corner |
//! | `power_w` | W | the same run, under the activity the request states | the same |
//! | `cell_area_um2` | um^2 | the LEF `SIZE` of every component of the submission with a signal pin | DEF reader, LEF |
//! | `routed_wirelength_um` | um | the axis-aligned wires of the submission's regular nets | DEF reader |
//! | `max_capacitance_violations`, `max_transition_violations` | count | the same run's electrical limit checks | the same as timing |
//!
//! A metric is `measured`, with a value and the basis it holds under
//! (corner, extractor, clock and activity), or `unverified` with a `null`
//! value and the reason. Timing is read only when the design is constrained
//! and the SPEF annotated completely; a missing SPEF, a failed run or an
//! electrical check that did not run leaves its metrics `unverified`, never
//! a number. An `unverified` metric keeps the verdict from `pass`, as an
//! `unverified` gate does; a measured one is never a fault of its own.
//!
//! # What the verdict does not cover
//!
//! The DEF reader of this crate reads a subset of DEF 5.8 and refuses what it
//! does not model, so a submission that uses another construct is
//! `unverified`, never `pass`. Equivalence is register-correspondence
//! equivalence: any state group other than `ff`, or a renamed register,
//! is `unverified`.
//! `nets_routed` and `power_connected` judge the DEF's wiring as metal
//! (`def_geometry`), and, when the request names a `stack`, `klt components`
//! judges where the wiring of `submission.gds` reaches. The well shapes
//! set aside by `stack.wells` are judged by neither, so neither is whether a
//! well is tied to its supply. Spacing and width rules are not judged from
//! the DEF, and nothing compares the layout's wires with the DEF's routing.
//! Signal integrity is not judged yet. `klt sta`
//! reads the LEF and Liberty of a PDK it resolves by `cell_library` and
//! `corner`, not the files of the request; the deck it timed against is
//! recorded in each metric's basis.
use crate::def;
use crate::lef;
use crate::metrics::json::Writer;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

mod antenna;
pub(crate) mod area;
mod gates;
pub(crate) mod json;
mod layout;
pub(crate) mod liberty;
mod metrics;
mod netlist;
pub(crate) mod sha256;
mod tools;
mod unused_ports;
pub(crate) mod wiring;

pub(crate) use wiring::{
    drawn_metal, placement_metal, slabs, verify_placement_connectivity, PlacementError,
};

use gates::Sides;
use json::Value;
pub use layout::{Conductor, Deck, Stack, StackVia};
pub use metrics::Sta;
use netlist::Netlist;
use tools::{Tool, ToolError};

/// The schema of the report.
pub const SCHEMA: &str = "ariadne-pnr/check/1";
/// Tells the scratch directories of two runs of one process apart.
static SCRATCH: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
const REQUEST_SCHEMA: &str = "ariadne-pnr/check-request/1";
/// The findings a part lists before it counts the rest as omitted.
pub const DEFAULT_MAX_FINDINGS: usize = 100;
/// The largest `max_findings` a request may name.
pub const MAX_FINDINGS: usize = 1000;

/// The outcome of a gate, a check or the whole report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
    Pass,
    Unverified,
    Fail,
}

impl Status {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Unverified => "unverified",
            Self::Fail => "fail",
        }
    }
}

/// Why an input was not read: the finding code and the message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    pub code: &'static str,
    pub message: String,
}

/// One diagnostic: what was found, where, and whether it fails the part or
/// only leaves it unverified.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finding {
    pub status: Status,
    pub code: &'static str,
    pub subject: String,
    pub message: String,
}

impl Finding {
    pub(crate) fn new(
        status: Status,
        code: &'static str,
        subject: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            status,
            code,
            subject: subject.into(),
            message: message.into(),
        }
    }
}

/// A gate, or one check of a gate: its findings up to `limit`, the number it
/// left out, counts of what it compared and details worth recording.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub name: String,
    pub limit: usize,
    pub findings: Vec<Finding>,
    pub omitted: usize,
    /// The worst status of every finding added, listed or omitted.
    worst: Status,
    pub counts: Vec<(&'static str, usize)>,
    pub details: Vec<(&'static str, String)>,
}

impl Part {
    pub(crate) fn new(name: impl Into<String>, limit: usize) -> Self {
        Self {
            name: name.into(),
            limit,
            findings: Vec::new(),
            omitted: 0,
            worst: Status::Pass,
            counts: Vec::new(),
            details: Vec::new(),
        }
    }

    /// The worst status of its findings, the omitted ones included; `pass`
    /// when it found nothing.
    pub fn status(&self) -> Status {
        self.worst
    }

    pub(crate) fn add(&mut self, finding: Finding) {
        self.worst = self.worst.max(finding.status);
        if self.findings.len() < self.limit {
            self.findings.push(finding);
        } else {
            self.omitted += 1;
            // What fails the check must not be crowded out by what only
            // leaves it unverified: the last of those makes room.
            if finding.status == Status::Fail {
                if let Some(at) = self
                    .findings
                    .iter()
                    .rposition(|listed| listed.status != Status::Fail)
                {
                    self.findings.remove(at);
                    self.findings.push(finding);
                }
            }
        }
    }

    /// Counts `amount` findings of `status` that were never written out, as
    /// [`Self::add`] counts one that found the list full.
    pub(crate) fn omit(&mut self, status: Status, amount: usize) {
        if amount > 0 {
            self.worst = self.worst.max(status);
            self.omitted += amount;
        }
    }

    pub(crate) fn count(&mut self, name: &'static str, amount: usize) {
        match self.counts.iter_mut().find(|count| count.0 == name) {
            Some(count) => count.1 += amount,
            None => self.counts.push((name, amount)),
        }
    }

    pub(crate) fn detail(&mut self, name: &'static str, value: &str) {
        self.details.push((name, value.to_owned()));
    }

    /// The part's fields, written into an open object.
    fn write(&self, w: &mut Writer<'_>) {
        w.key("name");
        w.string(&self.name);
        w.key("status");
        w.string(self.status().as_str());
        w.key("counts");
        w.begin_object();
        for (name, amount) in &self.counts {
            w.key(name);
            w.usize(*amount);
        }
        w.end_object();
        w.key("details");
        w.begin_object();
        for (name, value) in &self.details {
            w.key(name);
            w.string(value);
        }
        w.end_object();
        w.key("findings");
        w.begin_array();
        for finding in &self.findings {
            w.begin_object();
            w.key("status");
            w.string(finding.status.as_str());
            w.key("code");
            w.string(finding.code);
            w.key("subject");
            w.string(&finding.subject);
            w.key("message");
            w.string(&finding.message);
            w.end_object();
        }
        w.end_array();
        w.key("omitted");
        w.usize(self.omitted);
    }
}

/// One gate: the checks it is made of. A gate with no check passes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gate {
    pub name: &'static str,
    pub checks: Vec<Part>,
}

impl Gate {
    pub(crate) fn new(name: &'static str) -> Self {
        Self {
            name,
            checks: Vec::new(),
        }
    }

    pub(crate) fn check(&mut self, part: Part) {
        self.checks.push(part);
    }

    /// The worst status of its checks.
    pub fn status(&self) -> Status {
        self.checks
            .iter()
            .map(Part::status)
            .max()
            .unwrap_or(Status::Pass)
    }

    fn write(&self, w: &mut Writer<'_>) {
        w.begin_object();
        w.key("name");
        w.string(self.name);
        w.key("status");
        w.string(self.status().as_str());
        w.key("checks");
        w.begin_array();
        for check in &self.checks {
            w.begin_object();
            check.write(w);
            w.end_object();
        }
        w.end_array();
        w.end_object();
    }
}

/// One metric: its value once it is measured, or `None` while it is
/// `unverified`; what the value holds under, and why there is none.
#[derive(Debug, Clone, PartialEq)]
pub struct Metric {
    pub name: &'static str,
    pub unit: &'static str,
    pub value: Option<f64>,
    /// What the value holds under, as `(name, value)` pairs in a fixed
    /// order. Empty while the metric is `unverified`.
    pub basis: Vec<(&'static str, String)>,
    /// Why the metric is `unverified`. Empty once it is measured.
    pub findings: Vec<Finding>,
}

impl Metric {
    /// A metric measured to `value` under `basis`.
    pub(crate) fn measured(
        name: &'static str,
        unit: &'static str,
        value: f64,
        basis: Vec<(&'static str, String)>,
    ) -> Self {
        Self {
            name,
            unit,
            value: Some(value),
            basis,
            findings: Vec::new(),
        }
    }

    /// A metric left `unverified` for `failure`, found at `subject`.
    pub(crate) fn unverified(
        name: &'static str,
        unit: &'static str,
        subject: impl Into<String>,
        failure: &Failure,
    ) -> Self {
        Self {
            name,
            unit,
            value: None,
            basis: Vec::new(),
            findings: vec![Finding::new(
                Status::Unverified,
                failure.code,
                subject,
                failure.message.clone(),
            )],
        }
    }

    pub fn is_measured(&self) -> bool {
        self.value.is_some()
    }

    /// What the metric lends to the verdict: `unverified` while it has no
    /// value, and `pass` once measured, since a measurement is never a
    /// fault of its own.
    pub fn verdict(&self) -> Status {
        if self.is_measured() {
            Status::Pass
        } else {
            Status::Unverified
        }
    }

    fn write(&self, w: &mut Writer<'_>) {
        w.begin_object();
        w.key("name");
        w.string(self.name);
        w.key("unit");
        w.string(self.unit);
        w.key("status");
        w.string(if self.is_measured() {
            "measured"
        } else {
            "unverified"
        });
        w.key("value");
        match self.value {
            Some(value) => w.float(value),
            None => w.null(),
        }
        w.key("basis");
        w.begin_object();
        for (name, value) in &self.basis {
            w.key(name);
            w.string(value);
        }
        w.end_object();
        w.key("findings");
        w.begin_array();
        for finding in &self.findings {
            w.begin_object();
            w.key("status");
            w.string(finding.status.as_str());
            w.key("code");
            w.string(finding.code);
            w.key("subject");
            w.string(&finding.subject);
            w.key("message");
            w.string(&finding.message);
            w.end_object();
        }
        w.end_array();
        w.end_object();
    }
}

/// An input file of the request, pinned by the SHA-256 of its content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRecord {
    pub role: String,
    pub path: String,
    pub sha256: Option<String>,
}

/// An external tool as the checker found it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolRecord {
    pub binary: String,
    pub version: Option<String>,
    pub pin: Option<String>,
}

/// The report of one run.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub top: String,
    pub gates: Vec<Gate>,
    pub metrics: Vec<Metric>,
    pub files: Vec<FileRecord>,
    pub tools: BTreeMap<&'static str, ToolRecord>,
}

impl Report {
    /// `fail` when a gate fails, else `unverified` when a gate or a metric
    /// is unverified, else `pass`.
    pub fn verdict(&self) -> Status {
        self.gates
            .iter()
            .map(Gate::status)
            .chain(self.metrics.iter().map(Metric::verdict))
            .max()
            .unwrap_or(Status::Pass)
    }

    /// The report as one JSON document, with every list in a fixed order.
    pub fn to_json(&self) -> String {
        let mut out = String::new();
        let mut w = Writer::new(&mut out);
        w.begin_object();
        w.key("schema");
        w.string(SCHEMA);
        w.key("top");
        w.string(&self.top);
        w.key("verdict");
        w.string(self.verdict().as_str());
        w.key("gates");
        w.begin_array();
        for gate in &self.gates {
            gate.write(&mut w);
        }
        w.end_array();
        w.key("metrics");
        w.begin_array();
        for metric in &self.metrics {
            metric.write(&mut w);
        }
        w.end_array();
        w.key("tools");
        w.begin_object();
        for (name, tool) in &self.tools {
            w.key(name);
            w.begin_object();
            w.key("binary");
            w.string(&tool.binary);
            w.key("version");
            optional(&mut w, &tool.version);
            w.key("pin");
            optional(&mut w, &tool.pin);
            w.end_object();
        }
        w.end_object();
        w.key("inputs");
        w.begin_array();
        for file in &self.files {
            w.begin_object();
            w.key("role");
            w.string(&file.role);
            w.key("path");
            w.string(&file.path);
            w.key("sha256");
            optional(&mut w, &file.sha256);
            w.end_object();
        }
        w.end_array();
        w.end_object();
        out
    }
}

fn optional(w: &mut Writer<'_>, value: &Option<String>) {
    match value {
        Some(value) => w.string(value),
        None => w.null(),
    }
}

/// An input file of a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Input {
    /// `input_netlist`, `reference_def`, `lef`, `liberty`, `submission_def`,
    /// `submission_netlist`, `submission_gds`, `drc_deck` or `spef`.
    pub role: &'static str,
    /// The file, resolved against the request file.
    pub path: PathBuf,
    /// The path as the request names it.
    pub name: String,
}

/// The DRC deck a request names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drc {
    pub deck: Deck,
    /// The top cell to check, when the stream has more than one.
    pub top: Option<String>,
    pub timeout_s: u64,
}

/// A parsed request.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub top: String,
    pub files: Vec<Input>,
    pub yosys: Option<String>,
    pub yosys_pin: Option<String>,
    pub yosys_timeout_s: u64,
    pub klt: Option<String>,
    pub klt_pin: Option<String>,
    pub openroad: Option<String>,
    pub openroad_pin: Option<String>,
    pub openroad_timeout_s: u64,
    /// The layout `drc_clean` runs on, when the request names one.
    pub gds: Option<Input>,
    /// The deck `drc_clean` runs, when the request names one.
    pub drc: Option<Drc>,
    /// The conductor and via layers of the layout, when the request names
    /// them: where its wiring reaches is judged then.
    pub stack: Option<Stack>,
    pub equiv_timeout_s: u64,
    pub induction_depth: u64,
    pub max_findings: usize,
    /// What produced the submission's SPEF, as the request states it.
    pub extractor: Option<String>,
    /// The corner and clock to time the submission at, when it is timed.
    pub sta: Option<Sta>,
}

/// Reads a request document whose paths are relative to `base`.
pub fn parse_request(text: &str, base: &Path) -> Result<Request, String> {
    let document =
        json::parse(text).map_err(|error| format!("the request is not JSON: {error}"))?;
    match document.get("schema") {
        Some(Value::String(schema)) if schema == REQUEST_SCHEMA => {}
        _ => return Err(format!("the request schema must be {REQUEST_SCHEMA}")),
    }
    keys(
        &document,
        &[
            "schema",
            "top",
            "inputs",
            "submission",
            "tools",
            "equiv",
            "drc",
            "stack",
            "metrics",
            "max_findings",
        ],
        "request",
    )?;
    let top = document.string("top", "request")?.to_owned();
    let inputs = document
        .get("inputs")
        .ok_or("request: inputs is required")?;
    keys(inputs, &["netlist", "def", "lef", "liberty"], "inputs")?;
    let submission = document
        .get("submission")
        .ok_or("request: submission is required")?;
    keys(submission, &["def", "netlist", "gds", "spef"], "submission")?;
    let mut files = vec![
        input("input_netlist", inputs, "netlist", base)?,
        input("reference_def", inputs, "def", base)?,
    ];
    files.extend(inputs_of("lef", inputs, "lef", base)?);
    files.extend(inputs_of("liberty", inputs, "liberty", base)?);
    files.push(input("submission_def", submission, "def", base)?);
    files.push(input("submission_netlist", submission, "netlist", base)?);
    let gds = match submission.get("gds") {
        None | Some(Value::Null) => None,
        Some(_) => {
            let gds = input("submission_gds", submission, "gds", base)?;
            files.push(gds.clone());
            Some(gds)
        }
    };
    if submission.get("spef").is_some_and(|value| !value.is_null()) {
        files.push(input("spef", submission, "spef", base)?);
    }
    let none = Value::Null;
    let tools = document.get("tools").unwrap_or(&none);
    if !tools.is_null() {
        keys(tools, &["yosys", "klt", "openroad"], "tools")?;
    }
    let yosys = tool(tools.get("yosys"), "tools.yosys")?;
    let klt = tool(tools.get("klt"), "tools.klt")?;
    let openroad = tool(tools.get("openroad"), "tools.openroad")?;
    let equiv = document.get("equiv").unwrap_or(&none);
    if !equiv.is_null() {
        keys(equiv, &["timeout_s", "induction_depth"], "equiv")?;
    }
    let drc = document.get("drc").unwrap_or(&none);
    let drc = if drc.is_null() {
        None
    } else {
        keys(drc, &["deck", "deck_file", "top", "timeout_s"], "drc")?;
        let deck = match (drc.get("deck"), drc.get("deck_file")) {
            (Some(Value::String(name)), None | Some(Value::Null)) if !name.is_empty() => {
                Deck::Curated(name.to_owned())
            }
            (None | Some(Value::Null), Some(_)) => {
                let file = input("drc_deck", drc, "deck_file", base)?;
                files.push(file.clone());
                Deck::Native {
                    path: file.path.display().to_string(),
                    name: file.name,
                }
            }
            (Some(_), Some(_)) => {
                return Err("drc: name a curated deck or a deck file, not both".to_owned())
            }
            _ => return Err("drc: deck must be a name or deck_file a file".to_owned()),
        };
        let top = match drc.get("top") {
            None | Some(Value::Null) => None,
            Some(Value::String(top)) if !top.is_empty() => Some(top.to_owned()),
            Some(_) => return Err("drc: top must be a non-empty string".to_owned()),
        };
        Some(Drc {
            deck,
            top,
            timeout_s: positive(drc, "timeout_s", 300)?,
        })
    };
    let max_findings = match document.get("max_findings") {
        Some(value) => value
            .as_int()
            .filter(|count| (1..=MAX_FINDINGS as i64).contains(count))
            .ok_or("request: max_findings must be an integer from 1 to 1000")?,
        None => DEFAULT_MAX_FINDINGS as i64,
    };
    let none = Value::Null;
    let stack = match document.get("stack").unwrap_or(&none) {
        Value::Null => None,
        stack => Some(layout::parse_stack(stack).map_err(|message| format!("request: {message}"))?),
    };
    let metrics = document.get("metrics").unwrap_or(&none);
    let (extractor, sta) = if metrics.is_null() {
        (None, None)
    } else {
        keys(metrics, &["extractor", "sta"], "metrics")?;
        let extractor = match metrics.get("extractor") {
            None | Some(Value::Null) => None,
            Some(value) => Some(
                value
                    .as_str()
                    .filter(|text| !text.is_empty())
                    .map(str::to_owned)
                    .ok_or("metrics: extractor must be a non-empty string")?,
            ),
        };
        (extractor, metrics::parse_sta(metrics.get("sta"))?)
    };
    if files.iter().any(|file| file.role == "spef") && extractor.is_none() {
        return Err(
            "submission.spef needs metrics.extractor: the report must name what produced the SPEF"
                .to_owned(),
        );
    }
    Ok(Request {
        top,
        files,
        yosys: yosys.binary,
        yosys_pin: yosys.pin,
        yosys_timeout_s: yosys.timeout_s.unwrap_or(120),
        klt: klt.binary,
        klt_pin: klt.pin,
        openroad: openroad.binary,
        openroad_pin: openroad.pin,
        openroad_timeout_s: openroad.timeout_s.unwrap_or(120),
        gds,
        drc,
        stack,
        equiv_timeout_s: positive(equiv, "timeout_s", 600)?,
        induction_depth: positive(equiv, "induction_depth", 4)?,
        max_findings: max_findings as usize,
        extractor,
        sta,
    })
}

struct ToolRequest {
    binary: Option<String>,
    pin: Option<String>,
    timeout_s: Option<u64>,
}

fn tool(value: Option<&Value>, role: &str) -> Result<ToolRequest, String> {
    let none = Value::Null;
    let value = value.unwrap_or(&none);
    if value.is_null() {
        return Ok(ToolRequest {
            binary: None,
            pin: None,
            timeout_s: None,
        });
    }
    keys(value, &["binary", "version", "timeout_s"], role)?;
    Ok(ToolRequest {
        binary: value
            .get("binary")
            .map(|v| {
                v.as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| format!("{role}: binary must be a string"))
            })
            .transpose()?,
        pin: value
            .get("version")
            .map(|v| {
                v.as_str()
                    .map(str::to_owned)
                    .ok_or_else(|| format!("{role}: version must be a string"))
            })
            .transpose()?,
        timeout_s: if value.get("timeout_s").is_some() {
            Some(positive(value, "timeout_s", 120)?)
        } else {
            None
        },
    })
}

pub(crate) fn positive(value: &Value, key: &str, default: u64) -> Result<u64, String> {
    match value.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Int(count)) if *count > 0 => Ok(*count as u64),
        Some(_) => Err(format!("{key} must be a positive integer")),
    }
}

pub(crate) fn keys(value: &Value, allowed: &[&str], role: &str) -> Result<(), String> {
    for (name, _) in value
        .as_object()
        .ok_or_else(|| format!("{role} must be an object"))?
    {
        if !allowed.contains(&name.as_str()) {
            return Err(format!("{role}: unknown key {name}"));
        }
    }
    Ok(())
}

/// The file the string `key` of `value` names.
fn input(role: &'static str, value: &Value, key: &str, base: &Path) -> Result<Input, String> {
    let name = value.string(key, "inputs")?;
    if name.is_empty() {
        return Err(format!("inputs.{key} must name a file"));
    }
    Ok(Input {
        role,
        path: base.join(name),
        name: name.to_owned(),
    })
}

/// The files the array `key` of `value` names, at least one.
fn inputs_of(
    role: &'static str,
    value: &Value,
    key: &str,
    base: &Path,
) -> Result<Vec<Input>, String> {
    let list = value
        .get(key)
        .and_then(Value::as_array)
        .filter(|list| !list.is_empty())
        .ok_or_else(|| format!("inputs.{key} must name at least one file"))?;
    list.iter()
        .map(|item| {
            input(
                role,
                &Value::Object(vec![(key.to_owned(), item.clone())]),
                key,
                base,
            )
        })
        .collect()
}

/// Reads every file, runs every gate and returns the report. Nothing here
/// fails: whatever could not be read or run leaves its gate `unverified`.
pub fn run(request: &Request) -> Report {
    Run {
        request,
        files: Vec::new(),
    }
    .execute()
}

struct Run<'a> {
    request: &'a Request,
    files: Vec<FileRecord>,
}

impl Run<'_> {
    /// The files of one role, in request order.
    fn of_role(&self, role: &str) -> Vec<Input> {
        self.request
            .files
            .iter()
            .filter(|file| file.role == role)
            .cloned()
            .collect()
    }

    /// The bytes of a file, recording its digest, or that it is missing.
    fn bytes(&mut self, file: &Input) -> Result<Vec<u8>, Failure> {
        let unreadable = |message: String| Failure {
            code: "input_unreadable",
            message,
        };
        let shown = file.name.as_str();
        let bytes =
            std::fs::read(&file.path).map_err(|error| format!("cannot read {shown}: {error}"));
        self.files.push(FileRecord {
            role: file.role.to_owned(),
            path: shown.to_owned(),
            sha256: bytes.as_ref().ok().map(|bytes| sha256::hex(bytes)),
        });
        bytes.map_err(unreadable)
    }

    /// The text of a file, recording its digest or that it is missing.
    fn read(&mut self, file: &Input) -> Result<String, Failure> {
        let unreadable = |message: String| Failure {
            code: "input_unreadable",
            message,
        };
        let shown = file.name.as_str();
        self.bytes(file).and_then(|bytes| {
            String::from_utf8(bytes)
                .map_err(|error| unreadable(format!("{shown} is not UTF-8 text: {error}")))
        })
    }

    /// Every file of `role`, read in order.
    fn texts(&mut self, role: &str) -> Result<Vec<String>, Failure> {
        let files = self.of_role(role);
        files.into_iter().map(|file| self.read(&file)).collect()
    }

    fn execute(&mut self) -> Report {
        let request = self.request;
        let limit = request.max_findings;
        let yosys = Tool::new(
            request.yosys.as_deref(),
            request.yosys_pin.as_deref(),
            "yosys",
            "-V",
        );
        let klt = Tool::new(
            request.klt.as_deref(),
            request.klt_pin.as_deref(),
            "klt",
            "--version",
        );
        let openroad = Tool::new(
            request.openroad.as_deref(),
            request.openroad_pin.as_deref(),
            "openroad",
            "-version",
        );
        let unreadable = |message: String| Failure {
            code: "input_unreadable",
            message,
        };
        let library = self.texts("liberty").and_then(|texts| {
            let mut library = liberty::Library::default();
            for text in &texts {
                let parsed = liberty::parse(text).map_err(|message| {
                    unreadable(format!("a Liberty file does not read: {message}"))
                })?;
                library.cells.extend(parsed.cells);
            }
            Ok(library)
        });
        let lef = self.texts("lef").and_then(|texts| {
            let mut texts = texts.iter();
            let mut technology = lef::parse(texts.next().expect("one LEF"))
                .map_err(|d| unreadable(format!("a LEF file does not read: {d}")))?;
            for text in texts {
                lef::load_cells(text, &mut technology)
                    .map_err(|d| unreadable(format!("a cell LEF does not read: {d}")))?;
            }
            Ok(technology)
        });
        let reference = self.texts("reference_def").and_then(|texts| {
            def::parse(&texts[0])
                .map_err(|d| unreadable(format!("the reference DEF does not read: {d}")))
        });
        let submission = self.texts("submission_def").and_then(|texts| {
            let technology = lef.as_ref().map_err(|failure| {
                unreadable(format!("the LEF does not read: {}", failure.message))
            })?;
            def::validate(&texts[0], technology).map_err(|d| Failure {
                code: "submission_unreadable",
                message: format!("the submitted DEF does not read against the LEF: {d}"),
            })
        });
        let scratch = scratch_directory();
        let layout_file = self
            .of_role("submission_gds")
            .into_iter()
            .try_for_each(|file| self.bytes(&file).map(|_| ()));
        let _ = self.texts("drc_deck");
        let input = self.netlist(&yosys, &library, "input_netlist", "input", &scratch);
        let output = self.netlist(&yosys, &library, "submission_netlist", "output", &scratch);
        let sides = Sides {
            library: library.as_ref(),
            reference: reference.as_ref(),
            submission: submission.as_ref(),
            input: input.as_ref(),
            output: output.as_ref(),
            technology: lef.as_ref(),
        };
        let reach = self.layout_reach(&klt, &scratch, &layout_file, &sides);
        let (signal_drawn, supply_drawn) = self.def_geometry(&sides);
        let gates = vec![
            gates::inputs_unchanged(&sides, limit),
            gates::def_netlist_agree(&sides, limit),
            self.equivalence(&klt, &scratch, &sides),
            self.placement_legal(&openroad, &scratch, &sides),
            layout::nets_routed(&sides, limit, reach.as_ref(), signal_drawn),
            layout::power_connected(&sides, limit, reach.as_ref(), supply_drawn),
            antenna::antenna_ratios(&sides, limit),
            self.drc_clean(&klt, &scratch, &layout_file),
        ];
        let spef = self.texts("spef");
        let sta = self.sta_metrics(&klt, &scratch, submission.as_ref(), spef.as_deref());
        let layout = |failure: &Failure| {
            [
                Metric::unverified("cell_area_um2", "um^2", "submission_def", failure),
                Metric::unverified("routed_wirelength_um", "um", "submission_def", failure),
            ]
        };
        let [area, wirelength] = match (&submission, &lef) {
            (Ok(design), Ok(technology)) => [
                metrics::cell_area(design, technology),
                metrics::routed_wirelength(design),
            ],
            (Err(failure), _) | (_, Err(failure)) => layout(failure),
        };
        let metrics = [
            sta.setup_wns,
            sta.setup_tns,
            sta.hold_wns,
            sta.hold_tns,
            sta.power,
            area,
            wirelength,
            sta.max_capacitance,
            sta.max_transition,
        ];
        if let Ok(scratch) = &scratch {
            let _ = std::fs::remove_dir_all(scratch);
        }
        Report {
            top: request.top.clone(),
            gates,
            metrics: metrics.into(),
            files: self.files.clone(),
            tools: BTreeMap::from([
                (
                    "yosys",
                    ToolRecord {
                        binary: yosys.binary.clone(),
                        version: yosys.version.clone(),
                        pin: yosys.pin.clone(),
                    },
                ),
                (
                    "klt",
                    ToolRecord {
                        binary: klt.binary.clone(),
                        version: klt.version.clone(),
                        pin: klt.pin.clone(),
                    },
                ),
                (
                    "openroad",
                    ToolRecord {
                        binary: openroad.binary.clone(),
                        version: openroad.version.clone(),
                        pin: openroad.pin.clone(),
                    },
                ),
                (
                    "openroad_sta",
                    ToolRecord {
                        binary: "openroad".to_owned(),
                        version: sta.openroad,
                        pin: request.openroad_pin.clone(),
                    },
                ),
            ]),
        }
    }

    /// The structural netlist of one Verilog file, read by Yosys.
    fn netlist(
        &mut self,
        yosys: &Tool,
        library: &Result<liberty::Library, Failure>,
        role: &str,
        name: &str,
        scratch: &Result<PathBuf, Failure>,
    ) -> Result<Netlist, Failure> {
        let _ = self.texts(role);
        if let Some(failure) = yosys.rejected(", so no netlist can be read") {
            return Err(failure);
        }
        library.as_ref().map_err(|failure| failure.clone())?;
        let liberty = self.absolute_paths("liberty")?;
        let source = self.absolute_path(role)?;
        let scratch = scratch.as_ref().map_err(|failure| failure.clone())?;
        let output = scratch.join(format!("{name}.json"));
        tools::yosys_netlist(
            yosys,
            &liberty,
            &source,
            &self.request.top,
            &output.display().to_string(),
            Duration::from_secs(self.request.yosys_timeout_s),
        )
        .map_err(|error| tool_failure("yosys", error, &self.hidden_paths(scratch)))?;
        let text = std::fs::read_to_string(&output).map_err(|error| Failure {
            code: "tool_failed",
            message: format!("yosys wrote no design: {error}"),
        })?;
        json::parse(&text)
            .map_err(|error| Failure {
                code: "tool_output_unreadable",
                message: format!("yosys wrote no JSON: {error}"),
            })
            .and_then(|design| {
                Netlist::from_yosys(&design, &self.request.top).map_err(|message| Failure {
                    code: "netlist_unsupported",
                    message,
                })
            })
    }

    fn absolute_paths(&self, role: &str) -> Result<Vec<String>, Failure> {
        self.of_role(role)
            .iter()
            .map(|file| {
                absolute(&file.path).map_err(|error| Failure {
                    code: "input_unreadable",
                    message: format!("cannot resolve {}: {error}", file.name),
                })
            })
            .collect()
    }

    fn absolute_path(&self, role: &str) -> Result<String, Failure> {
        self.absolute_paths(role)
            .map(|mut paths| paths.swap_remove(0))
    }

    /// The host paths a tool may name, each with what a report says instead.
    fn hidden_paths(&self, scratch: &Path) -> Vec<(String, String)> {
        let mut hidden = Vec::new();
        let mut hide = |path: &Path, name: &str| {
            hidden.push((path.display().to_string(), name.to_owned()));
            if let Ok(resolved) = absolute(path) {
                hidden.push((resolved, name.to_owned()));
            }
        };
        for file in &self.request.files {
            hide(&file.path, &file.name);
        }
        hide(scratch, "<scratch>");
        hidden
    }

    fn equivalence(
        &self,
        klt: &Tool,
        scratch: &Result<PathBuf, Failure>,
        sides: &Sides<'_>,
    ) -> Gate {
        let mut gate = Gate::new("equivalence");
        let mut part = Part::new("yosys-sequential", self.request.max_findings);
        let stop =
            |code, message: String| Finding::new(Status::Unverified, code, "klt equiv", message);
        if let Some(failure) = klt.rejected("") {
            part.add(stop(failure.code, failure.message));
        } else if let Some(failure) = [&sides.input, &sides.output]
            .into_iter()
            .find_map(|netlist| netlist.as_ref().err())
        {
            part.add(Finding::new(
                Status::Unverified,
                failure.code,
                "netlist",
                failure.message.clone(),
            ));
        } else if let Err((instance, message)) = gates::unsupported_state(sides) {
            part.add(stop(
                "unsupported_sequential_cell",
                format!("{instance}: {message}, which the engine does not check"),
            ));
        } else {
            match scratch {
                Err(failure) => part.add(stop(failure.code, failure.message.clone())),
                Ok(scratch) => match self.klt_equiv(klt, scratch) {
                    Ok(report) => {
                        part = gates::equivalence_verdict(&report, self.request.max_findings)
                    }
                    Err(error) => {
                        let hidden = self.hidden_paths(scratch);
                        let failure = tool_failure("klt equiv", error, &hidden);
                        part.add(stop(failure.code, failure.message));
                    }
                },
            }
        }
        gate.check(part);
        gate
    }

    /// `placement_legal`: OpenROAD's `check_placement` on the submitted DEF
    /// and the LEF files, each given to OpenROAD by the path the request
    /// names, so nothing here rewrites the submission before it is judged.
    fn placement_legal(
        &self,
        openroad: &Tool,
        scratch: &Result<PathBuf, Failure>,
        sides: &Sides<'_>,
    ) -> Gate {
        let mut gate = Gate::new("placement_legal");
        let mut part = Part::new("check_placement", self.request.max_findings);
        let stop = |code, message: &str| {
            Finding::new(
                Status::Unverified,
                code,
                "check_placement",
                message.to_owned(),
            )
        };
        let from_failure = |failure: &Failure| stop(failure.code, &failure.message);
        if let Some(failure) = openroad.rejected("") {
            part.add(from_failure(&failure));
        } else if let Err(failure) = &sides.submission {
            part.add(from_failure(failure));
        } else if let Err(failure) = &sides.technology {
            part.add(from_failure(failure));
        } else {
            match scratch {
                Err(failure) => part.add(from_failure(failure)),
                Ok(scratch) => {
                    let hidden = self.hidden_paths(scratch);
                    match self.openroad_check_placement(openroad, scratch) {
                        Ok(violations) => {
                            for (code, subject, message) in violations {
                                part.add(Finding::new(
                                    Status::Fail,
                                    code,
                                    subject,
                                    tools::bounded(&message, &hidden),
                                ));
                            }
                            part.count(
                                "instances",
                                sides.submission.map_or(0, |design| design.components.len()),
                            );
                        }
                        Err(error) => {
                            let failure = tool_failure("check_placement", error, &hidden);
                            part.add(stop(failure.code, &failure.message));
                        }
                    }
                }
            }
        }
        gate.check(part);
        gate
    }

    /// Runs OpenROAD on the submission and reads the report it leaves in
    /// `scratch`: every violation it found, or none when the placement is
    /// legal. A report that is missing or unreadable after a failing check
    /// is an error, never an empty list.
    fn openroad_check_placement(
        &self,
        openroad: &Tool,
        scratch: &Path,
    ) -> Result<Vec<(&'static str, String, String)>, ToolError> {
        let unreadable = |message: String| ToolError::Failed(message);
        let lef = self
            .absolute_paths("lef")
            .map_err(|f| unreadable(f.message))?;
        let def = self
            .absolute_path("submission_def")
            .map_err(|f| unreadable(f.message))?;
        let report = scratch.join("placement.json");
        let run = tools::openroad_check_placement(
            openroad,
            &lef,
            &def,
            &report.display().to_string(),
            scratch,
            Duration::from_secs(self.request.openroad_timeout_s),
        )?;
        if run.caught == 0 {
            return Ok(Vec::new());
        }
        if !run.message.contains("DPL-0033") {
            return Err(ToolError::Failed(run.message));
        }
        let text = std::fs::read_to_string(&report).map_err(|error| {
            ToolError::Unreadable(format!("openroad wrote no placement report: {error}"))
        })?;
        let document = json::parse(&text).map_err(|error| {
            ToolError::Unreadable(format!(
                "openroad wrote a placement report that is not JSON: {error}"
            ))
        })?;
        let found = layout::placement_violations(&document);
        if found.is_empty() {
            return Err(ToolError::Unreadable(
                "openroad found placement violations and its report lists none".to_owned(),
            ));
        }
        Ok(found)
    }

    /// `drc_clean`: `klt drc` on the layout the request names, with the deck
    /// the request names. No layout or no deck leaves the gate `unverified`.
    /// `layout` is the layout file as it was read, for its digest.
    fn drc_clean(
        &self,
        klt: &Tool,
        scratch: &Result<PathBuf, Failure>,
        layout: &Result<(), Failure>,
    ) -> Gate {
        let mut gate = Gate::new("drc_clean");
        let mut part = Part::new("klt_drc", self.request.max_findings);
        let stop = |code, message: &str| {
            Finding::new(Status::Unverified, code, "klt drc", message.to_owned())
        };
        let from_failure = |failure: &Failure| stop(failure.code, &failure.message);
        let ready = match (&self.request.drc, &self.request.gds) {
            (None, _) => {
                part.add(stop(
                    "deck_missing",
                    "the request names no deck, so no rule was run",
                ));
                None
            }
            (Some(_), None) => {
                part.add(stop(
                    "layout_missing",
                    "the request names no GDS or OASIS layout to check",
                ));
                None
            }
            (Some(deck), Some(_)) => match layout {
                Err(unreadable) => {
                    part.add(from_failure(unreadable));
                    None
                }
                Ok(()) => Some(deck),
            },
        };
        if let Some(deck) = ready {
            if let Some(failure) = klt.rejected("") {
                part.add(from_failure(&failure));
            } else {
                match scratch {
                    Err(failure) => part.add(from_failure(failure)),
                    Ok(scratch) => {
                        let hidden = self.hidden_paths(scratch);
                        let run = self
                            .absolute_path("submission_gds")
                            .map_err(|f| ToolError::Failed(f.message))
                            .and_then(|layout| {
                                tools::klt_drc(
                                    klt,
                                    &layout,
                                    &deck.deck,
                                    deck.top.as_deref(),
                                    Duration::from_secs(deck.timeout_s),
                                )
                            });
                        match run {
                            Ok(report) => {
                                part = layout::drc_verdict(&report, self.request.max_findings)
                            }
                            Err(error) => {
                                let failure = tool_failure("klt drc", error, &hidden);
                                part.add(stop(failure.code, &failure.message));
                            }
                        }
                    }
                }
            }
        }
        gate.check(part);
        gate
    }

    /// What `klt components` answered about where the layout's wiring
    /// reaches, when the request names a stack. `None` when it names none:
    /// the DEF-level checks then say all these gates say.
    /// The `def_geometry` check of `nets_routed` and of `power_connected`.
    fn def_geometry(&self, sides: &Sides<'_>) -> (Part, Part) {
        let limit = self.request.max_findings;
        let mut signal = Part::new("def_geometry", limit);
        let design = gates::load(&mut signal, "submission_def", &sides.submission);
        let technology = gates::load(&mut signal, "lef", &sides.technology);
        match (design, technology) {
            (Some(design), Some(technology)) => {
                wiring::def_geometry(design, technology, self.request.stack.as_ref(), limit)
            }
            _ => (signal.clone(), signal),
        }
    }

    fn layout_reach(
        &self,
        klt: &Tool,
        scratch: &Result<PathBuf, Failure>,
        layout: &Result<(), Failure>,
        sides: &Sides<'_>,
    ) -> Option<layout::Reach> {
        let stack = self.request.stack.as_ref()?;
        let limit = self.request.max_findings;
        let mut reach = layout::Reach {
            endpoints: Vec::new(),
            arguments: Vec::new(),
            unasked: Vec::new(),
            unasked_beyond: 0,
            well_pins: 0,
            well_shapes: 0,
            report: Err(Failure {
                code: "layout_missing",
                message: "the request names a stack but no GDS or OASIS layout to probe".to_owned(),
            }),
        };
        let probed = match (&sides.submission, &sides.technology) {
            (Ok(design), Ok(technology)) => {
                layout::probes(design, technology, stack, &mut reach, limit)
            }
            (Err(failure), _) | (_, Err(failure)) => Err((*failure).clone()),
        };
        if let Err(failure) = probed {
            reach.report = Err(failure);
            return Some(reach);
        }
        if let Err(unreadable) = layout {
            reach.report = Err(unreadable.clone());
            return Some(reach);
        }
        if self.request.gds.is_none() {
            return Some(reach);
        }
        if let Some(failure) = klt.rejected("") {
            reach.report = Err(failure);
            return Some(reach);
        }
        let scratch = match scratch {
            Ok(scratch) => scratch,
            Err(failure) => {
                reach.report = Err(failure.clone());
                return Some(reach);
            }
        };
        let hidden = self.hidden_paths(scratch);
        let run = self
            .absolute_path("submission_gds")
            .map_err(|failure| ToolError::Failed(failure.message))
            .and_then(|layout| {
                let vias = stack.vias_json();
                tools::klt_components(
                    klt,
                    &layout,
                    &stack.conductors_json(),
                    vias.as_deref(),
                    stack.top(&self.request.top),
                    &reach.arguments,
                    Duration::from_secs(stack.timeout_s),
                )
            });
        reach.report = run.map_err(|error| tool_failure("klt components", error, &hidden));
        Some(reach)
    }

    /// The `klt equiv` report for the two netlists. The first Liberty file
    /// gives each side its logic; any other is read as black boxes.
    fn klt_equiv(&self, klt: &Tool, scratch: &Path) -> Result<Value, ToolError> {
        let unreadable = |message: String| ToolError::Failed(message);
        let liberty = self
            .absolute_paths("liberty")
            .map_err(|f| unreadable(f.message))?;
        let side = |role: &str| {
            let mut side = vec![
                (
                    "sources".to_owned(),
                    Value::Array(vec![Value::String(
                        self.absolute_path(role)
                            .map_err(|f| unreadable(f.message))?,
                    )]),
                ),
                ("top".to_owned(), Value::String(self.request.top.clone())),
                ("liberty".to_owned(), Value::String(liberty[0].clone())),
            ];
            if liberty.len() > 1 {
                side.push((
                    "blackbox_liberty".to_owned(),
                    Value::Array(
                        liberty[1..]
                            .iter()
                            .map(|file| Value::String(file.clone()))
                            .collect(),
                    ),
                ));
            }
            Ok(side)
        };
        let request = Value::Object(vec![
            ("gold".to_owned(), Value::Object(side("input_netlist")?)),
            (
                "gate".to_owned(),
                Value::Object(side("submission_netlist")?),
            ),
            (
                "engine".to_owned(),
                Value::String("yosys-sequential".to_owned()),
            ),
            (
                "timeout_s".to_owned(),
                Value::Int(self.request.equiv_timeout_s as i64),
            ),
            (
                "induction_depth".to_owned(),
                Value::Int(self.request.induction_depth as i64),
            ),
        ]);
        tools::klt_equiv(
            klt,
            &request,
            scratch,
            Duration::from_secs(3 * self.request.equiv_timeout_s + 60),
        )
    }

    /// The seven metrics that need `klt sta`, and the engine version it
    /// reported. Every one of them is `unverified` whenever the run gives
    /// nothing to read: no corner, no SPEF, a tool that did not run, or a
    /// report that does not read.
    fn sta_metrics(
        &mut self,
        klt: &Tool,
        scratch: &Result<PathBuf, Failure>,
        submission: Result<&def::Design, &Failure>,
        spef: Result<&[String], &Failure>,
    ) -> metrics::StaMetrics {
        let request = self.request;
        let stop = |code, message: String| Failure { code, message };
        let Some(sta) = &request.sta else {
            return metrics::StaMetrics::unverified(
                "metrics.sta",
                &stop(
                    "sta_not_requested",
                    "the request names no corner to time the submission at".to_owned(),
                ),
            );
        };
        if let Some(failure) = klt.rejected(", so the submission cannot be timed") {
            return metrics::StaMetrics::unverified("klt sta", &failure);
        }
        let design = match submission {
            Ok(design) => design,
            Err(failure) => return metrics::StaMetrics::unverified("submission_def", failure),
        };
        if self.of_role("spef").is_empty() {
            return metrics::StaMetrics::unverified(
                "spef",
                &stop(
                    "spef_missing",
                    "the request names no SPEF, so the submission has no extracted parasitics to be timed with".to_owned(),
                ),
            );
        }
        if let Err(failure) = spef {
            return metrics::StaMetrics::unverified("spef", failure);
        }
        let Some(extractor) = &request.extractor else {
            return metrics::StaMetrics::unverified(
                "metrics.extractor",
                &stop(
                    "extractor_unstated",
                    "the request names no extractor for the SPEF".to_owned(),
                ),
            );
        };
        let scratch = match scratch {
            Ok(scratch) => scratch,
            Err(failure) => return metrics::StaMetrics::unverified("klt sta", failure),
        };
        let (def, spef) = match (
            self.absolute_path("submission_def"),
            self.absolute_path("spef"),
        ) {
            (Ok(def), Ok(spef)) => (def, spef),
            (Err(failure), _) | (_, Err(failure)) => {
                return metrics::StaMetrics::unverified("input", &failure)
            }
        };
        let sta_request = metrics::sta_request(sta, &request.top, &def, &spef);
        let report = match tools::klt_sta(
            klt,
            &sta_request,
            scratch,
            Duration::from_secs(sta.timeout_s),
        ) {
            Ok(report) => report,
            Err(error) => {
                let hidden = self.hidden_paths(scratch);
                let failure = tool_failure("klt sta", error, &hidden);
                return metrics::StaMetrics::unverified("klt sta", &failure);
            }
        };
        let hidden = self.hidden_paths(scratch);
        let unused = unused_ports::UnusedPorts::of(design);
        let mut metrics = metrics::sta_metrics(&report, sta, extractor, &unused, &hidden);
        if let Some(pin) = &request.openroad_pin {
            if !metrics
                .openroad
                .as_deref()
                .is_some_and(|version| version.starts_with(pin.as_str()))
            {
                let found = match &metrics.openroad {
                    Some(version) => format!(
                        "klt sta ran on openroad {:?}",
                        tools::bounded(version, &hidden)
                    ),
                    None => "klt sta named no OpenROAD version".to_owned(),
                };
                let openroad = metrics.openroad.clone();
                metrics = metrics::StaMetrics::unverified(
                    "klt sta",
                    &stop(
                        "tool_version_mismatch",
                        format!("{found} and the request pins {pin:?}"),
                    ),
                );
                metrics.openroad = openroad;
            }
        }
        metrics
    }
}

/// The finding for a tool run that gave no result.
fn tool_failure(tool: &str, error: ToolError, hidden: &[(String, String)]) -> Failure {
    let (code, message) = match error {
        ToolError::Missing => ("tool_missing", "the program did not start".to_owned()),
        ToolError::TimedOut => (
            "tool_timeout",
            "the run did not end within its bound and was killed".to_owned(),
        ),
        ToolError::Failed(message) => ("tool_failed", message),
        ToolError::Unreadable(message) => ("tool_output_unreadable", message),
    };
    Failure {
        code,
        message: format!("{tool}: {}", tools::bounded(&message, hidden)),
    }
}

/// An absolute path without symbolic links, or why it has none.
fn absolute(path: &Path) -> std::io::Result<String> {
    std::fs::canonicalize(path).map(|path| path.display().to_string())
}

/// A new directory for one run's intermediate files, which on Unix only its
/// owner can enter. A name that already exists is never reused: its contents
/// would be someone else's to choose.
fn scratch_directory() -> Result<PathBuf, Failure> {
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    let mut reason = String::from("the run made no attempt");
    for _ in 0..100 {
        let path = std::env::temp_dir().join(format!(
            "ariadne-check-{}-{}",
            std::process::id(),
            SCRATCH.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        match builder.create(&path) {
            Ok(()) => return Ok(path),
            Err(error) => reason = error.to_string(),
        }
    }
    Err(Failure {
        code: "tool_failed",
        message: format!("no scratch directory could be made: {reason}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_list_keeps_what_fails_over_what_is_unverified() {
        let finding = |status, subject| Finding::new(status, "code", subject, "message");
        let mut part = Part::new("part", 2);
        part.add(finding(Status::Unverified, "a"));
        part.add(finding(Status::Unverified, "b"));
        part.add(finding(Status::Fail, "c"));
        part.add(finding(Status::Unverified, "d"));
        part.add(finding(Status::Fail, "e"));
        part.add(finding(Status::Fail, "f"));
        let listed: Vec<_> = part.findings.iter().map(|f| f.subject.as_str()).collect();
        assert_eq!(listed, ["c", "e"]);
        assert_eq!(part.omitted, 4);
        assert_eq!(part.status(), Status::Fail);
    }

    #[test]
    fn an_omitted_finding_still_sets_the_status() {
        let mut part = Part::new("part", 1);
        part.add(Finding::new(Status::Unverified, "first", "a", "listed"));
        part.add(Finding::new(Status::Fail, "second", "b", "omitted"));
        assert_eq!((part.findings.len(), part.omitted), (1, 1));
        assert_eq!(part.status(), Status::Fail);
    }
}
