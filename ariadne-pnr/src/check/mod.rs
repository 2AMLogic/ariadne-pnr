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
//!   "submission": { "def": "output.def", "netlist": "output.v" },
//!   "tools": { "yosys": { "binary": "yosys", "version": "Yosys 0.67", "timeout_s": 120 },
//!              "klt": { "binary": "klt", "version": "klt 0.10.11" } },
//!   "equiv": { "timeout_s": 600, "induction_depth": 4 },
//!   "max_findings": 100
//! }
//! ```
//!
//! Every path is relative to the request file. `tools` and `equiv` may be
//! omitted. A tool's `version` is the prefix its reported version must have;
//! another version leaves the gates that need the tool `unverified`.
//! `max_findings` bounds each diagnostic list, 1 to 1000.
//!
//! # Gates
//!
//! | Gate | What it holds | Needs |
//! |---|---|---|
//! | `inputs_unchanged` | Die, ports, the instances the reference DEF holds `FIXED` or `COVER` (its macros and pads), and every sequential cell by instance. A sequential cell may change drive strength, never function. | DEF reader, Yosys, Liberty |
//! | `def_netlist_agree` | The submitted DEF and netlist name the same instances with the same cells, except physical-only cells, and join the same endpoints. | DEF reader, Yosys, Liberty |
//! | `equivalence` | The submitted netlist is logically equivalent to the input, by `klt equiv` with `engine: "yosys-sequential"`. | `klt`, Yosys |
//! | `placement_legal`, `nets_routed`, `power_connected`, `drc_clean` | Reserved for the layout gates. | — |
//!
//! The metrics are reserved the same way: each is `unverified` with a `null`
//! value until a sibling issue measures it.
//!
//! # What the verdict does not cover
//!
//! The DEF reader of this crate reads a subset of DEF 5.8 and refuses what it
//! does not model, so a submission that uses another construct is
//! `unverified`, never `pass`. Equivalence is register-correspondence
//! equivalence: a latch, a memory or a renamed register is `unverified`.
//! A port declared `[0:0]` reads as a scalar, so `def_netlist_agree` fails a
//! correct submission whose DEF names it `name[0]`. Power nets, routing,
//! placement legality, timing and signal integrity are not judged yet.
use crate::def;
use crate::lef;
use crate::metrics::json::Writer;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

mod gates;
mod json;
mod liberty;
mod netlist;
mod sha256;
mod tools;

use gates::Sides;
use json::Value;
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
/// The layout gates that sibling issues implement.
pub const RESERVED_GATES: [&str; 4] = [
    "placement_legal",
    "nets_routed",
    "power_connected",
    "drc_clean",
];
/// The metrics a sibling issue measures, with their unit.
pub const RESERVED_METRICS: [(&str, &str); 9] = [
    ("setup_wns_s", "s"),
    ("setup_tns_s", "s"),
    ("hold_wns_s", "s"),
    ("hold_tns_s", "s"),
    ("power_w", "W"),
    ("cell_area_um2", "um^2"),
    ("routed_wirelength_um", "um"),
    ("max_capacitance_violations", "count"),
    ("max_transition_violations", "count"),
];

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

/// One metric: its value, or `None` while it is `unverified`.
#[derive(Debug, Clone, PartialEq)]
pub struct Metric {
    pub name: &'static str,
    pub unit: &'static str,
    pub status: Status,
    pub value: Option<f64>,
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
    /// `fail` when a gate fails, else `unverified` when one is unverified,
    /// else `pass`.
    pub fn verdict(&self) -> Status {
        self.gates
            .iter()
            .map(Gate::status)
            .chain(self.metrics.iter().map(|metric| metric.status))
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
            w.begin_object();
            w.key("name");
            w.string(metric.name);
            w.key("unit");
            w.string(metric.unit);
            w.key("status");
            w.string(metric.status.as_str());
            w.key("value");
            match metric.value {
                Some(value) => w.float(value),
                None => w.null(),
            }
            w.end_object();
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
    /// `input_netlist`, `reference_def`, `lef`, `liberty`, `submission_def`
    /// or `submission_netlist`.
    pub role: &'static str,
    /// The file, resolved against the request file.
    pub path: PathBuf,
    /// The path as the request names it.
    pub name: String,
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
    pub equiv_timeout_s: u64,
    pub induction_depth: u64,
    pub max_findings: usize,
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
    keys(submission, &["def", "netlist"], "submission")?;
    let mut files = vec![
        input("input_netlist", inputs, "netlist", base)?,
        input("reference_def", inputs, "def", base)?,
    ];
    files.extend(inputs_of("lef", inputs, "lef", base)?);
    files.extend(inputs_of("liberty", inputs, "liberty", base)?);
    files.push(input("submission_def", submission, "def", base)?);
    files.push(input("submission_netlist", submission, "netlist", base)?);
    let none = Value::Null;
    let tools = document.get("tools").unwrap_or(&none);
    if !tools.is_null() {
        keys(tools, &["yosys", "klt"], "tools")?;
    }
    let yosys = tool(tools.get("yosys"), "tools.yosys")?;
    let klt = tool(tools.get("klt"), "tools.klt")?;
    let equiv = document.get("equiv").unwrap_or(&none);
    if !equiv.is_null() {
        keys(equiv, &["timeout_s", "induction_depth"], "equiv")?;
    }
    let max_findings = match document.get("max_findings") {
        Some(value) => value
            .as_int()
            .filter(|count| (1..=MAX_FINDINGS as i64).contains(count))
            .ok_or("request: max_findings must be an integer from 1 to 1000")?,
        None => DEFAULT_MAX_FINDINGS as i64,
    };
    Ok(Request {
        top,
        files,
        yosys: yosys.binary,
        yosys_pin: yosys.pin,
        yosys_timeout_s: yosys.timeout_s.unwrap_or(120),
        klt: klt.binary,
        klt_pin: klt.pin,
        equiv_timeout_s: positive(equiv, "timeout_s", 600)?,
        induction_depth: positive(equiv, "induction_depth", 4)?,
        max_findings: max_findings as usize,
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

fn positive(value: &Value, key: &str, default: u64) -> Result<u64, String> {
    match value.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(Value::Int(count)) if *count > 0 => Ok(*count as u64),
        Some(_) => Err(format!("{key} must be a positive integer")),
    }
}

fn keys(value: &Value, allowed: &[&str], role: &str) -> Result<(), String> {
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

    /// The text of a file, recording its digest or that it is missing.
    fn read(&mut self, file: &Input) -> Result<String, Failure> {
        let unreadable = |message: String| Failure {
            code: "input_unreadable",
            message,
        };
        let shown = file.name.as_str();
        let path = file.path.as_path();
        let bytes = std::fs::read(path)
            .map_err(|error| format!("cannot read {shown}: {error}"))
            .and_then(|bytes| {
                self.files.push(FileRecord {
                    role: file.role.to_owned(),
                    path: shown.to_owned(),
                    sha256: Some(sha256::hex(&bytes)),
                });
                String::from_utf8(bytes)
                    .map_err(|error| format!("{shown} is not UTF-8 text: {error}"))
            });
        if bytes.is_err() && !self.files.iter().any(|file| file.path == shown) {
            self.files.push(FileRecord {
                role: file.role.to_owned(),
                path: shown.to_owned(),
                sha256: None,
            });
        }
        bytes.map_err(unreadable)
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
        let input = self.netlist(&yosys, &library, "input_netlist", "input", &scratch);
        let output = self.netlist(&yosys, &library, "submission_netlist", "output", &scratch);
        let sides = Sides {
            library: library.as_ref(),
            reference: reference.as_ref(),
            submission: submission.as_ref(),
            input: input.as_ref(),
            output: output.as_ref(),
        };
        let mut gates = vec![
            gates::inputs_unchanged(&sides, limit),
            gates::def_netlist_agree(&sides, limit),
            self.equivalence(&klt, &scratch, &sides),
        ];
        gates.extend(
            RESERVED_GATES
                .iter()
                .map(|name| gates::reserved(name, limit)),
        );
        if let Ok(scratch) = &scratch {
            let _ = std::fs::remove_dir_all(scratch);
        }
        Report {
            top: request.top.clone(),
            gates,
            metrics: RESERVED_METRICS
                .iter()
                .map(|&(name, unit)| Metric {
                    name,
                    unit,
                    status: Status::Unverified,
                    value: None,
                })
                .collect(),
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
        if !yosys.available() {
            return Err(Failure {
                code: "tool_missing",
                message: format!(
                    "`{} -V` did not run, so no netlist can be read",
                    yosys.binary
                ),
            });
        }
        if yosys.matches_pin() == Some(false) {
            return Err(Failure {
                code: "tool_version_mismatch",
                message: format!(
                    "yosys reports {:?} and the request pins {:?}",
                    yosys.version, yosys.pin
                ),
            });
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
        if !klt.available() {
            part.add(stop(
                "tool_missing",
                format!("`{} --version` did not run", klt.binary),
            ));
        } else if klt.matches_pin() == Some(false) {
            part.add(stop(
                "tool_version_mismatch",
                format!(
                    "klt reports {:?} and the request pins {:?}",
                    klt.version, klt.pin
                ),
            ));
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
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    let mut last = None;
    for _ in 0..100 {
        let path = std::env::temp_dir().join(format!(
            "ariadne-check-{}-{}",
            std::process::id(),
            SCRATCH.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        match builder.create(&path) {
            Ok(()) => return Ok(path),
            Err(error) => last = Some(error.kind()),
        }
    }
    Err(Failure {
        code: "tool_failed",
        message: format!("no scratch directory could be made: {last:?}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_omitted_finding_still_sets_the_status() {
        let mut part = Part::new("part", 1);
        part.add(Finding::new(Status::Unverified, "first", "a", "listed"));
        part.add(Finding::new(Status::Fail, "second", "b", "omitted"));
        assert_eq!((part.findings.len(), part.omitted), (1, 1));
        assert_eq!(part.status(), Status::Fail);
    }
}
