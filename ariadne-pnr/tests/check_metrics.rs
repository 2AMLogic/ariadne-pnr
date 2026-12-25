//! The metrics of the checker on the `tests/fixtures/check` fixture: cell
//! area and routed wirelength from the DEF and the LEF, and timing, power
//! and the two electrical limit checks from `klt sta`. That run is answered
//! by `tests/fixtures/check/sta-klt.sh`, a stand-in that replays the
//! `sta-report.json` beside the DEF it is asked to time, a report recorded
//! from the real `klt 0.10.11` and OpenROAD `26Q3-1510` on 2026-12-23, so
//! these tests run everywhere. They are evidence for how the
//! checker reads a report and for when it refuses to, not for what `klt sta`
//! reports: that is recorded in `docs/checker.md` from the run itself. Every
//! way a run has too little to measure leaves its metric `unverified`, never
//! a number that reads as clean.
use ariadne_pnr::check::{self, Metric, Report, Request};
use std::path::{Path, PathBuf};

const FIXTURE: &str = "tests/fixtures/check";
const FILES: [&str; 9] = [
    "cells.lib",
    "technology.lef",
    "cells.lef",
    "floorplan.def",
    "output.def",
    "input.v",
    "output.v",
    "output.spef",
    "sta-report.json",
];

/// The `metrics` block of a request that times the submission, as the
/// recorded report was timed.
const STA: &str = r#", "metrics": { "extractor": "klt extract 0.10.11", "sta": {
  "cell_library": "sky130_fd_sc_hd", "corner": "tt_025C_1v80", "clock_port": "clk",
  "clock_period_ns": 0.3, "input_delay_ns": 0.0, "output_delay_ns": 0.0,
  "propagated_clock": true, "activity": 0.1, "duty": 0.5 } } "#;
const STA_METRICS: [&str; 7] = [
    "setup_wns_s",
    "setup_tns_s",
    "hold_wns_s",
    "hold_tns_s",
    "power_w",
    "max_capacitance_violations",
    "max_transition_violations",
];
const TIMING: [&str; 4] = ["setup_wns_s", "setup_tns_s", "hold_wns_s", "hold_tns_s"];

/// A copy of the fixture in a fresh temporary directory.
fn fixture(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "ariadne-check-metrics-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a temporary directory");
    for file in FILES {
        std::fs::copy(format!("{FIXTURE}/{file}"), dir.join(file)).expect("the fixture copies");
    }
    dir
}

/// The stand-in `klt`, where the repository keeps it: a request may name a
/// tool by any path, and this one lies outside the fixture copies.
fn stand_in_path() -> PathBuf {
    Path::new(FIXTURE)
        .canonicalize()
        .expect("the fixtures")
        .join("sta-klt.sh")
}

/// The request text with the given `submission` additions, `tools` and
/// `metrics` members.
fn text(submission: &str, tools: &str, metrics: &str) -> String {
    format!(
        r#"{{ "schema": "ariadne-pnr/check-request/1", "top": "chip",
             "inputs": {{ "netlist": "input.v", "def": "floorplan.def",
                         "lef": ["technology.lef", "cells.lef"], "liberty": ["cells.lib"] }},
             "submission": {{ "def": "output.def", "netlist": "output.v"{submission} }}
             {tools} {metrics} }}"#
    )
}

/// The `tools` member: no Yosys, the `klt` entry `klt` names (the stand-in
/// by default) and `extra` members, such as an `openroad` pin.
fn tools(klt: &str, extra: &str) -> String {
    let klt = if klt.is_empty() {
        format!(r#""binary": "{}""#, stand_in_path().display())
    } else {
        klt.to_owned()
    };
    let extra = if extra.is_empty() {
        String::new()
    } else {
        format!(", {extra}")
    };
    format!(
        r#", "tools": {{ "yosys": {{ "binary": "ariadne-no-yosys" }}, "klt": {{ {klt} }}{extra} }} "#
    )
}

/// The `tools` member that names no Yosys and the stand-in `klt`.
fn stand_in() -> String {
    tools("", "")
}

/// A request of the fixture copy `dir`, with its SPEF unless `spef` is
/// `false`, timed when `metrics` is [`STA`].
fn request(dir: &Path, spef: bool, metrics: &str) -> Request {
    let spef = if spef {
        r#", "spef": "output.spef""#
    } else {
        ""
    };
    let text = text(spef, &stand_in(), metrics);
    check::parse_request(&text, dir).expect("the request reads")
}

/// Rewrites `file` in `dir` with each `from` replaced by `to`.
fn edit(dir: &Path, file: &str, from: &str, to: &str) {
    let path = dir.join(file);
    let source = std::fs::read_to_string(&path).expect("the fixture file");
    assert!(source.contains(from), "{file} does not contain {from:?}");
    std::fs::write(&path, source.replace(from, to)).expect("the fixture file writes");
}

/// Rewrites the first `from` after `anchor` in `file`.
fn edit_after(dir: &Path, file: &str, anchor: &str, from: &str, to: &str) {
    let path = dir.join(file);
    let source = std::fs::read_to_string(&path).expect("the fixture file");
    let at = source.find(anchor).expect("the anchor");
    let (before, after) = source.split_at(at);
    assert!(
        after.contains(from),
        "{file} has no {from:?} after {anchor:?}"
    );
    let rewritten = format!("{before}{}", after.replacen(from, to, 1));
    std::fs::write(&path, rewritten).expect("the fixture file writes");
}

/// Routes two nets of the submitted DEF with axis-aligned wires, 5500 DBU
/// in all: 400 on `M1` and 350 on `M2` for `n_1`, 1000 on `M2` and 3750 on
/// `M1` for `clk`.
fn route(dir: &Path) {
    edit(
        dir,
        "output.def",
        "    - n_1 ( u_inv0 Y ) ( u_dff0 D ) ;\n",
        "    - n_1 ( u_inv0 Y ) ( u_dff0 D )\n      + ROUTED M1 ( 3750 1100 ) ( 3750 1500 ) M1_V1_M2\n        NEW M2 ( 3750 1500 ) ( 4100 1500 ) ;\n",
    );
    edit(
        dir,
        "output.def",
        "    - clk ( PIN clk ) ( u_dff0 CLK ) ( u_dff1 CLK ) ;\n",
        "    - clk ( PIN clk ) ( u_dff0 CLK ) ( u_dff1 CLK )\n      + ROUTED M2 ( 500 100 ) ( 500 1100 ) M1_V1_M2\n        NEW M1 ( 500 1100 ) ( 4250 1100 ) ;\n",
    );
}

fn metric<'a>(report: &'a Report, name: &str) -> &'a Metric {
    report
        .metrics
        .iter()
        .find(|metric| metric.name == name)
        .unwrap_or_else(|| panic!("the metric {name}"))
}

/// The code of the finding that left `metric` unverified.
fn code(metric: &Metric) -> &'static str {
    assert!(!metric.is_measured(), "{} is measured", metric.name);
    assert_eq!(
        metric.findings.len(),
        1,
        "{}: {:?}",
        metric.name,
        metric.findings
    );
    metric.findings[0].code
}

fn basis<'a>(metric: &'a Metric, name: &str) -> &'a str {
    metric
        .basis
        .iter()
        .find(|(key, _)| *key == name)
        .map(|(_, value)| value.as_str())
        .unwrap_or_else(|| panic!("{} has no {name} in its basis", metric.name))
}

fn close(metric: &Metric, expected: f64) {
    let value = metric.value.expect("the metric is measured");
    assert!(
        (value - expected).abs() <= 1e-12 * expected.abs().max(1.0),
        "{} is {value}, not {expected}",
        metric.name
    );
}

fn assert_unverified(report: &Report, names: &[&str], expected: &'static str) {
    for name in names {
        assert_eq!(code(metric(report, name)), expected, "{name}");
    }
}

fn assert_measured(report: &Report, names: &[&str]) {
    for name in names {
        assert!(metric(report, name).is_measured(), "{name}");
    }
}

#[test]
fn every_metric_is_measured_with_its_basis() {
    let dir = fixture("measured");
    route(&dir);
    let report = check::run(&request(&dir, true, STA));
    let names: Vec<_> = report.metrics.iter().map(|metric| metric.name).collect();
    assert_eq!(
        names,
        [
            "setup_wns_s",
            "setup_tns_s",
            "hold_wns_s",
            "hold_tns_s",
            "power_w",
            "cell_area_um2",
            "routed_wirelength_um",
            "max_capacitance_violations",
            "max_transition_violations",
        ]
    );
    assert!(report.metrics.iter().all(Metric::is_measured));
    assert!(report
        .metrics
        .iter()
        .all(|metric| metric.findings.is_empty()));

    // The recorded report's numbers, in seconds, watts and counts.
    close(metric(&report, "setup_wns_s"), -4.26591e-9);
    close(metric(&report, "setup_tns_s"), -4.41743e-9);
    close(metric(&report, "hold_wns_s"), 0.02652e-9);
    close(metric(&report, "hold_tns_s"), 0.0);
    close(metric(&report, "power_w"), 0.6458e-3);
    close(metric(&report, "max_capacitance_violations"), 1.0);
    close(metric(&report, "max_transition_violations"), 2.0);

    // Five cells with a signal pin of 1.0 by 2.0 microns; the capacitor
    // block and the filler have none. The two routed nets of `route`.
    let area = metric(&report, "cell_area_um2");
    close(area, 10.0);
    assert_eq!(
        area.basis,
        [
            ("components", "5".to_owned()),
            ("physical_only", "2".to_owned()),
            ("unplaced", "0".to_owned())
        ]
    );
    let wirelength = metric(&report, "routed_wirelength_um");
    close(wirelength, 5.5);
    assert_eq!(
        wirelength.basis,
        [("nets", "2".to_owned()), ("special_nets", "0".to_owned())]
    );

    // Corner, extractor, clock and activity, as the report and the request
    // state them.
    let setup = metric(&report, "setup_wns_s");
    assert_eq!(basis(setup, "corner"), "sky130_fd_sc_hd__tt_025C_1v80");
    assert_eq!(
        basis(setup, "deck"),
        "sha256:8e78e14442062dba34d414fca6490b2f6b96038d4510d1438ca44fee31487135"
    );
    assert_eq!(basis(setup, "extractor"), "klt extract 0.10.11");
    assert_eq!(basis(setup, "parasitics"), "spef");
    assert_eq!(basis(setup, "clock_mode"), "propagated");
    assert_eq!(basis(setup, "clock_period_ns"), "0.3");
    let power = metric(&report, "power_w");
    assert_eq!(basis(power, "activity_source"), "global");
    assert_eq!(basis(power, "activity"), "0.1");
    assert_eq!(basis(power, "duty"), "0.5");
    assert_eq!(basis(power, "corner"), basis(setup, "corner"));
    assert_eq!(
        basis(metric(&report, "max_capacitance_violations"), "extractor"),
        "klt extract 0.10.11"
    );

    assert_eq!(
        report.tools["openroad_sta"].version.as_deref(),
        Some("26Q3-1510-g6cb3f2b704")
    );
    assert_eq!(report.tools["openroad_sta"].pin, None);
    assert!(report
        .files
        .iter()
        .any(|file| file.role == "spef" && file.path == "output.spef" && file.sha256.is_some()));
    let json = report.to_json();
    assert!(json.contains(r#""name":"setup_wns_s","unit":"s","status":"measured""#));
    assert!(json.contains(r#""basis":{"corner":"sky130_fd_sc_hd__tt_025C_1v80""#));
    assert!(!json.contains(&dir.display().to_string()), "{json}");
}

#[test]
fn the_sta_request_carries_the_constraint_and_the_activity() {
    let dir = fixture("sta-request");
    check::run(&request(&dir, true, STA));
    let seen = std::fs::read_to_string(dir.join("sta-request-seen.json")).expect("the request");
    for member in [
        r#""schema":"klt.sta.request/1""#,
        r#""hdl_toplevel":"chip""#,
        r#""cell_library":"sky130_fd_sc_hd""#,
        r#""corner":"tt_025C_1v80""#,
        r#""clock_port":"clk""#,
        r#""clock_period_ns":0.3"#,
        r#""input_delay_ns":0"#,
        r#""output_delay_ns":0"#,
        r#""propagated_clock":true"#,
        r#""power_activity":{"activity":0.1,"duty":0.5}"#,
        r#""geometry_source":"routed""#,
    ] {
        assert!(seen.contains(member), "{member} is missing from {seen}");
    }
    let spef = dir.join("output.spef");
    let spef = spef.canonicalize().expect("the SPEF").display().to_string();
    assert!(seen.contains(&format!(r#""spef":"{spef}""#)), "{seen}");

    // The least a request may state: no delay, an ideal clock and the
    // engine's own activity.
    let dir = fixture("sta-request-minimal");
    check::run(&request(
        &dir,
        true,
        r#", "metrics": { "extractor": "x", "sta": { "cell_library": "Lc", "corner": "tt",
             "clock_port": "clk", "clock_period_ns": 10 } } "#,
    ));
    let seen = std::fs::read_to_string(dir.join("sta-request-seen.json")).expect("the request");
    assert!(seen.contains(r#""clock_period_ns":10"#));
    for absent in [
        "input_delay_ns",
        "output_delay_ns",
        "propagated_clock",
        "power_activity",
    ] {
        assert!(!seen.contains(absent), "{absent} is in {seen}");
    }
}

#[test]
fn a_missing_spef_or_corner_leaves_the_sta_metrics_unverified() {
    let dir = fixture("no-spef");
    let report = check::run(&request(&dir, false, STA));
    assert_unverified(&report, &STA_METRICS, "spef_missing");
    assert_measured(&report, &["cell_area_um2", "routed_wirelength_um"]);
    assert_eq!(report.tools["openroad_sta"].version, None);
    assert!(!report.files.iter().any(|file| file.role == "spef"));

    let dir = fixture("no-sta");
    let report = check::run(&request(
        &dir,
        true,
        r#", "metrics": { "extractor": "x" } "#,
    ));
    assert_unverified(&report, &STA_METRICS, "sta_not_requested");
    assert!(report
        .files
        .iter()
        .any(|file| file.role == "spef" && file.sha256.is_some()));

    let dir = fixture("unreadable-spef");
    let request = text(r#", "spef": "absent.spef""#, &stand_in(), STA);
    let report = check::run(&check::parse_request(&request, &dir).expect("the request reads"));
    assert_unverified(&report, &STA_METRICS, "input_unreadable");
    assert!(report
        .files
        .iter()
        .any(|file| file.path == "absent.spef" && file.sha256.is_none()));
    // The layout gates fail this unwired fixture, so only `pass` is ruled out.
    assert_ne!(report.verdict(), check::Status::Pass);
}

#[test]
fn an_unconstrained_design_is_unverified_never_a_clean_number() {
    // What OpenSTA reports for a design it has no path to time: a positive
    // worst slack, and a zero TNS.
    let dir = fixture("unconstrained");
    edit(
        &dir,
        "sta-report.json",
        r#""timing_status": "constrained""#,
        r#""timing_status": "unconstrained""#,
    );
    edit(
        &dir,
        "sta-report.json",
        r#""worst_slack_ns": -4.26591"#,
        r#""worst_slack_ns": 1e+39"#,
    );
    edit(
        &dir,
        "sta-report.json",
        r#""total_negative_slack_ns": -4.41743"#,
        r#""total_negative_slack_ns": 0"#,
    );
    let report = check::run(&request(&dir, true, STA));
    assert_unverified(&report, &TIMING, "timing_unconstrained");
    assert_eq!(
        metric(&report, "setup_wns_s").findings[0].message,
        "klt sta reports the design \"unconstrained\", so its slack numbers are not measurements"
    );
    assert_measured(
        &report,
        &[
            "power_w",
            "max_capacitance_violations",
            "max_transition_violations",
        ],
    );

    // A constrained design whose constraints leave endpoints out.
    let dir = fixture("incomplete-constraints");
    edit(
        &dir,
        "sta-report.json",
        r#""status": "complete""#,
        r#""status": "incomplete""#,
    );
    edit_after(
        &dir,
        "sta-report.json",
        r#""unconstrained_endpoints""#,
        r#""count": 0"#,
        r#""count": 2"#,
    );
    let report = check::run(&request(&dir, true, STA));
    assert_unverified(&report, &TIMING, "constraints_incomplete");
    let message = metric(&report, "setup_wns_s").findings[0].message.clone();
    assert!(message.contains("2 unconstrained endpoints"), "{message}");

    // A Liberty model the reader discarded.
    let dir = fixture("liberty-warning");
    edit(
        &dir,
        "sta-report.json",
        r#""liberty_warnings": {
    "count": 0"#,
        r#""liberty_warnings": {
    "count": 1"#,
    );
    let report = check::run(&request(&dir, true, STA));
    assert_unverified(&report, &TIMING, "liberty_model_discarded");

    // No status to read at all is not a measurement either.
    let dir = fixture("no-status");
    edit(
        &dir,
        "sta-report.json",
        r#""timing_status": "constrained",
"#,
        "",
    );
    let report = check::run(&request(&dir, true, STA));
    assert_unverified(&report, &TIMING, "timing_status_missing");
}

#[test]
fn an_incomplete_spef_annotation_is_unverified_for_every_sta_metric() {
    let dir = fixture("annotation");
    edit(
        &dir,
        "sta-report.json",
        r#""annotation_complete": true"#,
        r#""annotation_complete": false,
      "annotation_warning": "only 1 of 8 nets in the linked design are named by this SPEF""#,
    );
    let report = check::run(&request(&dir, true, STA));
    assert_unverified(&report, &STA_METRICS, "spef_annotation_incomplete");
    let message = metric(&report, "setup_wns_s").findings[0].message.clone();
    assert!(message.contains("only 1 of 8 nets"), "{message}");
    assert_eq!(
        report.tools["openroad_sta"].version.as_deref(),
        Some("26Q3-1510-g6cb3f2b704"),
        "the engine that ran is recorded whatever its numbers are worth"
    );
    assert!(report.metrics.iter().all(|metric| metric.value.is_none()
        || metric.name == "cell_area_um2"
        || metric.name == "routed_wirelength_um"));
}

/// The fixture copy `dir` with its report saying the SPEF annotated the
/// design only in part, warning as `warning` says.
fn incomplete_annotation(dir: &Path, warning: &str) {
    edit(
        dir,
        "sta-report.json",
        r#""annotation_complete": true"#,
        r#""annotation_complete": false"#,
    );
    edit(
        dir,
        "sta-report.json",
        r#""annotation_warning": null"#,
        &format!(r#""annotation_warning": "{warning}""#),
    );
}

/// The run of `dir`, every `klt sta` metric `unverified` for one finding
/// with the same message, and that message.
fn incomplete_run(dir: &Path) -> (Report, String) {
    let report = check::run(&request(dir, true, STA));
    assert_unverified(&report, &STA_METRICS, "spef_annotation_incomplete");
    let messages: Vec<String> = STA_METRICS
        .iter()
        .map(|name| metric(&report, name).findings[0].message.clone())
        .collect();
    assert!(
        messages.windows(2).all(|pair| pair[0] == pair[1]),
        "{messages:?}"
    );
    (report, messages[0].clone())
}

#[test]
fn an_annotation_warning_is_said_whole_or_cut_to_its_end() {
    // Short: as the report says it.
    let dir = fixture("annotation-short");
    let warning = "only 1 of 8 nets in the linked design are named by this SPEF";
    incomplete_annotation(&dir, warning);
    assert_eq!(incomplete_run(&dir).1, warning);

    // Over-long: its last 500 characters, behind the count of those cut.
    let dir = fixture("annotation-long");
    incomplete_annotation(&dir, &"x".repeat(600));
    assert_eq!(
        incomplete_run(&dir).1,
        format!("(100 characters omitted) {}", "x".repeat(500))
    );
}

#[test]
fn an_annotation_warning_naming_a_path_names_the_request_file() {
    let [first, second] = [
        "annotation-path",
        "annotation-path-in-a-much-longer-directory-name",
    ]
    .map(|name| {
        let dir = fixture(name);
        let named = |file: &str| {
            dir.join(file)
                .canonicalize()
                .expect("the file")
                .display()
                .to_string()
        };
        let warning = format!(
            "{} annotates no net of {}",
            named("output.spef"),
            named("output.def")
        );
        incomplete_annotation(&dir, &warning);
        let (report, message) = incomplete_run(&dir);
        assert_eq!(message, "output.spef annotates no net of output.def");
        let json = report.to_json();
        assert!(!json.contains("ariadne-check-"), "{json}");
        json
    });
    assert_eq!(first, second);
}

#[test]
fn every_report_string_a_finding_quotes_names_the_request_file() {
    // The fixture copy `dir` with each `to` of `rewrites`, `<def>` standing
    // for the submitted DEF's host path, in place of its `from`.
    let with_paths = |name: &str, rewrites: &[(&str, &str)]| {
        let dir = fixture(name);
        let def = dir
            .join("output.def")
            .canonicalize()
            .expect("the DEF")
            .display()
            .to_string();
        for (from, to) in rewrites {
            edit(&dir, "sta-report.json", from, &to.replace("<def>", &def));
        }
        let report = check::run(&request(&dir, true, STA));
        let json = report.to_json();
        assert!(!json.contains("ariadne-check-"), "{json}");
        report
    };
    let said = |report: &Report, name: &str| metric(report, name).findings[0].message.clone();

    // The first refusal on each way through the report.
    let report = with_paths(
        "report-paths-first",
        &[
            (
                r#""timing_status": "constrained""#,
                r#""timing_status": "<def>""#,
            ),
            (
                r#""parasitics_source": "spef""#,
                r#""parasitics_source": "<def>""#,
            ),
        ],
    );
    assert_unverified(&report, &TIMING, "timing_unconstrained");
    assert_eq!(
        said(&report, "setup_wns_s"),
        "klt sta reports the design \"output.def\", so its slack numbers are not measurements"
    );
    assert_eq!(
        said(&report, "max_capacitance_violations"),
        "klt sta checked the electrical limits against output.def, not the SPEF"
    );

    // The next refusal on each way.
    let report = with_paths(
        "report-paths-next",
        &[
            (r#""status": "complete""#, r#""status": "<def>""#),
            (r#""coverage": "checked""#, r#""coverage": "<def>""#),
        ],
    );
    assert_unverified(&report, &TIMING, "constraints_incomplete");
    assert_eq!(
        said(&report, "setup_wns_s"),
        "klt sta reports the constraints \"output.def\": 0 unconstrained endpoints and 0 unclocked registers, so the slack numbers do not cover the design"
    );
    let limits = ["max_transition_violations", "max_capacitance_violations"];
    assert_unverified(&report, &limits, "electrical_check_unchecked");
    assert_eq!(
        said(&report, "max_transition_violations"),
        "klt sta reports the max_transition check as \"output.def\""
    );
}

#[test]
fn an_engine_version_naming_a_path_is_quoted_without_the_path() {
    let dir = fixture("engine-version");
    let def = dir
        .join("output.def")
        .canonicalize()
        .expect("the DEF")
        .display()
        .to_string();
    edit(
        &dir,
        "sta-report.json",
        r#""engine_version": "26Q3-1510-g6cb3f2b704""#,
        &format!(r#""engine_version": "{} {def}""#, "v".repeat(600)),
    );
    let request = text(
        r#", "spef": "output.spef""#,
        &tools("", r#""openroad": { "version": "25Q1" }"#),
        STA,
    );
    let report = check::run(&check::parse_request(&request, &dir).expect("the request reads"));
    assert_unverified(&report, &STA_METRICS, "tool_version_mismatch");
    assert_eq!(
        metric(&report, "setup_wns_s").findings[0].message,
        format!(
            "klt sta ran on openroad \"(111 characters omitted) {} output.def\" and the request pins \"25Q1\"",
            "v".repeat(489)
        )
    );
}

#[test]
fn an_electrical_check_that_did_not_run_is_unverified_alone() {
    let dir = fixture("check-not-run");
    edit_after(
        &dir,
        "sta-report.json",
        r#""max_transition""#,
        r#""coverage": "checked""#,
        r#""coverage": "not_run""#,
    );
    let report = check::run(&request(&dir, true, STA));
    assert_unverified(
        &report,
        &["max_transition_violations"],
        "electrical_check_unchecked",
    );
    assert_eq!(
        metric(&report, "max_transition_violations").findings[0].message,
        "klt sta reports the max_transition check as \"not_run\""
    );
    assert_measured(
        &report,
        &["setup_wns_s", "power_w", "max_capacitance_violations"],
    );

    // A check against something other than the SPEF.
    let dir = fixture("check-no-spef");
    edit(
        &dir,
        "sta-report.json",
        r#""parasitics_source": "spef""#,
        r#""parasitics_source": "none""#,
    );
    let report = check::run(&request(&dir, true, STA));
    let limits = ["max_transition_violations", "max_capacitance_violations"];
    assert_unverified(&report, &limits, "parasitics_source_none");
    for name in limits {
        assert_eq!(
            metric(&report, name).findings[0].message,
            "klt sta checked the electrical limits against none, not the SPEF",
            "{name}"
        );
    }
    assert_measured(&report, &["setup_wns_s", "power_w"]);

    // A report that says nothing about its parasitics.
    let dir = fixture("check-no-parasitics");
    edit(
        &dir,
        "sta-report.json",
        r#""parasitics_source": "spef","#,
        "",
    );
    let report = check::run(&request(&dir, true, STA));
    assert_unverified(&report, &limits, "parasitics_source_none");
    assert_eq!(
        metric(&report, "max_capacitance_violations").findings[0].message,
        "klt sta checked the electrical limits against nothing, not the SPEF"
    );

    // A checked count of `null` is not a zero.
    let dir = fixture("check-null-count");
    edit_after(
        &dir,
        "sta-report.json",
        r#""max_capacitance""#,
        r#""violation_count": 1"#,
        r#""violation_count": null"#,
    );
    let report = check::run(&request(&dir, true, STA));
    assert_unverified(
        &report,
        &["max_capacitance_violations"],
        "electrical_check_unchecked",
    );
}

#[test]
fn a_failed_run_is_unverified_and_names_no_host_path() {
    // The stand-in fails as `klt sta` fails when there is no report.
    let [first, second] = ["failed", "failed-in-a-much-longer-directory-name"].map(|name| {
        let dir = fixture(name);
        std::fs::remove_file(dir.join("sta-report.json")).expect("the report goes");
        let report = check::run(&request(&dir, true, STA));
        assert_unverified(&report, &STA_METRICS, "tool_failed");
        let message = metric(&report, "setup_wns_s").findings[0].message.clone();
        assert!(message.contains("[ERROR ODB-0421]"), "{message}");
        assert!(!message.contains("openroad invocation"), "{message}");
        assert_eq!(report.tools["openroad_sta"].version, None);
        let json = report.to_json();
        assert!(!json.contains(&dir.display().to_string()), "{json}");
        assert!(!json.contains("ariadne-check-"), "{json}");
        json
    });
    assert_eq!(first, second);

    // A `klt` that is not there, one of another version than the pin, and
    // an engine of another version than its pin.
    let dir = fixture("no-klt");
    let request = text(
        r#", "spef": "output.spef""#,
        &tools(r#""binary": "ariadne-no-klt""#, ""),
        STA,
    );
    let report = check::run(&check::parse_request(&request, &dir).expect("the request reads"));
    assert_unverified(&report, &STA_METRICS, "tool_missing");

    let dir = fixture("klt-pin");
    let pinned = format!(
        r#""binary": "{}", "version": "klt 9""#,
        stand_in_path().display()
    );
    let request = text(r#", "spef": "output.spef""#, &tools(&pinned, ""), STA);
    let report = check::run(&check::parse_request(&request, &dir).expect("the request reads"));
    assert_unverified(&report, &STA_METRICS, "tool_version_mismatch");
    assert_eq!(
        metric(&report, "setup_wns_s").findings[0].message,
        "klt reports \"klt 0.0 (stand-in)\" and the request pins \"klt 9\""
    );
    assert!(
        !dir.join("sta-request-seen.json").exists(),
        "no run for a klt of another version"
    );

    let dir = fixture("openroad-pin");
    let request = text(
        r#", "spef": "output.spef""#,
        &tools("", r#""openroad": { "version": "25Q1" }"#),
        STA,
    );
    let report = check::run(&check::parse_request(&request, &dir).expect("the request reads"));
    assert_unverified(&report, &STA_METRICS, "tool_version_mismatch");
    assert_eq!(
        metric(&report, "setup_wns_s").findings[0].message,
        "klt sta ran on openroad \"26Q3-1510-g6cb3f2b704\" and the request pins \"25Q1\""
    );
    assert_eq!(
        report.tools["openroad_sta"].version.as_deref(),
        Some("26Q3-1510-g6cb3f2b704"),
        "the engine that ran is recorded all the same"
    );
    assert_eq!(report.tools["openroad_sta"].pin.as_deref(), Some("25Q1"));
}

#[test]
fn two_runs_give_the_same_metrics() {
    let [first, second] = ["twice", "twice-in-a-much-longer-directory-name"].map(|name| {
        let dir = fixture(name);
        route(&dir);
        check::run(&request(&dir, true, STA)).to_json()
    });
    assert_eq!(first, second);
    assert!(
        first.contains(
            r#""name":"setup_wns_s","unit":"s","status":"measured","value":-0.00000000426591"#
        ),
        "{first}"
    );
    assert!(first.contains(r#""name":"power_w","unit":"W","status":"measured","value":0.0006458"#));
}

#[test]
fn a_diagonal_wire_and_a_cell_without_size_are_unverified() {
    let dir = fixture("diagonal");
    edit(
        &dir,
        "output.def",
        "    - n_1 ( u_inv0 Y ) ( u_dff0 D ) ;\n",
        "    - n_1 ( u_inv0 Y ) ( u_dff0 D )\n      + ROUTED M1 ( 3750 1100 ) ( 3850 1200 ) ;\n",
    );
    let report = check::run(&request(&dir, true, STA));
    let wirelength = metric(&report, "routed_wirelength_um");
    assert_eq!(code(wirelength), "wire_not_axis_aligned");
    assert_eq!(wirelength.findings[0].subject, "n_1");
    assert!(wirelength.findings[0]
        .message
        .contains("(3750, 1100) to (3850, 1200)"));
    assert_measured(&report, &["cell_area_um2", "setup_wns_s"]);

    // A special net is not signal routing: it is counted, not measured.
    let dir = fixture("special-net");
    edit(
        &dir,
        "output.def",
        "END DESIGN",
        "SPECIALNETS 1 ;\n    - VPWR ( u_inv0 VPWR ) + ROUTED M2 100 ( 0 1900 ) ( 14000 1900 ) ;\nEND SPECIALNETS\n\nEND DESIGN",
    );
    let report = check::run(&request(&dir, true, STA));
    let wirelength = metric(&report, "routed_wirelength_um");
    close(wirelength, 0.0);
    assert_eq!(
        wirelength.basis,
        [("nets", "0".to_owned()), ("special_nets", "1".to_owned())]
    );

    let dir = fixture("no-size");
    edit(
        &dir,
        "cells.lef",
        "MACRO LC_BUF_1\n  CLASS CORE ;\n  ORIGIN 0 0 ;\n  SIZE 1.0 BY 2.0 ;\n",
        "MACRO LC_BUF_1\n  CLASS CORE ;\n  ORIGIN 0 0 ;\n",
    );
    let report = check::run(&request(&dir, true, STA));
    let area = metric(&report, "cell_area_um2");
    assert_eq!(code(area), "macro_without_size");
    assert_eq!(area.findings[0].subject, "LC_BUF_1");
    assert!(area.basis.is_empty());
    assert_measured(&report, &["routed_wirelength_um", "setup_wns_s"]);
}

#[test]
fn an_unreadable_submission_leaves_its_metrics_unverified() {
    let dir = fixture("unknown-macro");
    edit(&dir, "output.def", "u_inv0 LC_INV_2", "u_inv0 LC_NOPE");
    let report = check::run(&request(&dir, true, STA));
    for name in ["cell_area_um2", "routed_wirelength_um"]
        .into_iter()
        .chain(STA_METRICS)
    {
        assert_eq!(
            code(metric(&report, name)),
            "submission_unreadable",
            "{name}"
        );
        assert_eq!(metric(&report, name).findings[0].subject, "submission_def");
    }
    assert!(
        !dir.join("sta-request-seen.json").exists(),
        "no run on a DEF that does not read"
    );
}

#[test]
fn the_metrics_block_is_validated() {
    let dir = fixture("validation");
    let least = r#", "metrics": { "extractor": "klt extract", "sta": {
        "cell_library": "Lc", "corner": "tt", "clock_port": "clk", "clock_period_ns": 10 } } "#;
    let parsed = check::parse_request(&text(r#", "spef": "output.spef""#, "", least), &dir)
        .expect("the least sta block reads");
    let sta = parsed.sta.expect("sta");
    assert_eq!(
        (
            sta.cell_library.as_str(),
            sta.corner.as_str(),
            sta.clock_port.as_str()
        ),
        ("Lc", "tt", "clk")
    );
    assert_eq!(sta.clock_period_ns, 10.0);
    assert_eq!((sta.input_delay_ns, sta.output_delay_ns), (None, None));
    assert_eq!(
        (sta.propagated_clock, sta.activity, sta.duty),
        (false, None, None)
    );
    assert_eq!(sta.timeout_s, 600);
    assert_eq!(parsed.extractor.as_deref(), Some("klt extract"));
    assert_eq!(parsed.openroad_pin, None);
    let openroad = tools("", r#""openroad": { "version": "26Q3" }"#);
    let parsed =
        check::parse_request(&text("", &openroad, ""), &dir).expect("an openroad pin reads");
    assert_eq!(parsed.openroad_pin.as_deref(), Some("26Q3"));

    let sta = |fields: &str| {
        format!(
            r#", "metrics": {{ "extractor": "x", "sta": {{ "cell_library": "Lc", "corner": "tt", "clock_port": "clk"{fields} }} }} "#
        )
    };
    let (full, none) = (
        sta(
            r#", "clock_period_ns": 10, "input_delay_ns": 0, "output_delay_ns": 1, "propagated_clock": true, "activity": 0.1, "duty": 0.5, "timeout_s": 30"#,
        ),
        r#", "metrics": { "extractor": "x", "sta": { "cell_library": "Lc", "corner": "tt", "clock_port": "clk" } } "#,
    );
    for (metrics, tools, complaint) in [
        (r#", "metrics": { "extractr": "x" } "#.to_owned(), String::new(), "unknown key"),
        (full.replace(r#""clock_period_ns": 10"#, r#""clock_period_ns": 0"#), String::new(), "positive number"),
        (full.replace(r#""clock_period_ns": 10"#, r#""clock_period_ns": "10""#), String::new(), "positive number"),
        (full.replace(r#""input_delay_ns": 0"#, r#""input_delay_ns": -1"#), String::new(), "non-negative number"),
        (full.replace(r#""duty": 0.5"#, r#""duty": 1.5"#), String::new(), "from 0 to 1"),
        (full.replace(r#""activity": 0.1"#, r#""activity": -0.1"#), String::new(), "non-negative number"),
        (full.replace(r#""propagated_clock": true"#, r#""propagated_clock": "true""#), String::new(), "boolean"),
        (full.replace(r#""timeout_s": 30"#, r#""timeout_s": 0"#), String::new(), "timeout_s"),
        (none.to_owned(), String::new(), "clock_period_ns is required"),
        (none.replace(r#""clock_port": "clk""#, r#""clock_port": """#), String::new(), "non-empty string"),
        (r#", "metrics": { "extractor": "", "sta": { "cell_library": "Lc", "corner": "tt", "clock_port": "clk", "clock_period_ns": 10 } } "#.to_owned(), String::new(), "non-empty string"),
        (r#", "metrics": { "sta": { "cell_library": "Lc", "corner": "tt", "clock_port": "clk", "clock_period_ns": 10 } } "#.to_owned(), String::new(), "metrics.extractor"),
        (least.to_owned(), tools("", r#""openroad": { "binry": "openroad" }"#), "unknown key"),
        (least.to_owned(), tools("", r#""openroad": { "version": 26 }"#), "version must be a string"),
    ] {
        let error = check::parse_request(&text(r#", "spef": "output.spef""#, &tools, &metrics), &dir)
            .expect_err(complaint);
        assert!(error.contains(complaint), "{complaint}: {error}");
    }
    // The request itself needs no metrics, and the corner alone is no
    // reason to refuse a request without a SPEF.
    check::parse_request(&text("", "", ""), &dir).expect("no metrics reads");
    check::parse_request(&text("", "", r#", "metrics": { "sta": { "cell_library": "Lc", "corner": "tt", "clock_port": "clk", "clock_period_ns": 10 } } "#), &dir)
        .expect("a corner without a SPEF reads");
}

/// What a case changes in a file of the fixture, as `(from, to)`.
type Change = (&'static str, &'static str);

/// The fixture copy with two ports connected to nothing, the input `u[0]`
/// and the output `z`, and its report saying of them what `klt sta
/// 0.10.12.dev16+g9ff9a5764e1a` says of such ports: their nets unnamed by
/// the SPEF, the input a driver without parasitics, in its escaped
/// spelling, and the output an unconstrained endpoint.
fn unused_ports(name: &str) -> PathBuf {
    let dir = fixture(name);
    edit(
        &dir,
        "output.def",
        "PINS 5 ;\n",
        "PINS 7 ;\n    - u[0] + NET u[0] + DIRECTION INPUT + USE SIGNAL ;\n    - z + NET z + DIRECTION OUTPUT + USE SIGNAL ;\n",
    );
    incomplete_annotation(&dir, "2 nets unnamed");
    for (from, to) in [
        (r#""design_nets_total": 8"#, r#""design_nets_total": 10"#),
        (
            r#""design_nets_missing_sample": []"#,
            r#""design_nets_missing_sample": ["u[0]", "z"]"#,
        ),
        (
            r#""unannotated_driver_count": 0"#,
            r#""unannotated_driver_count": 1"#,
        ),
        (
            r#""unannotated_driver_sample": []"#,
            r#""unannotated_driver_sample": ["u\\[0\\]"]"#,
        ),
        (
            r#""status": "complete",
    "unconstrained_endpoints": {
      "status": "ok",
      "count": 0,
      "sample": [],"#,
            r#""status": "incomplete",
    "unconstrained_endpoints": {
      "status": "ok",
      "count": 1,
      "sample": ["z"],"#,
        ),
    ] {
        edit(&dir, "sta-report.json", from, to);
    }
    dir
}

#[test]
fn unused_ports_alone_leave_every_sta_metric_measured() {
    let dir = unused_ports("unused");
    let report = check::run(&request(&dir, true, STA));
    assert_measured(&report, &STA_METRICS);
    for name in STA_METRICS {
        assert_eq!(
            basis(metric(&report, name), "unused_port_nets"),
            "2",
            "{name}"
        );
    }
    assert_eq!(
        check::run(&request(&dir, true, STA)).to_json(),
        report.to_json()
    );
}

#[test]
fn an_unnamed_net_that_is_not_an_unused_port_is_unverified() {
    // Each case is the unused ports with one thing more, in the DEF or in
    // the report.
    let cases: [(&str, &str, Change); 15] = [
        // A wired net the SPEF omits, besides the ports.
        (
            "wired-net",
            "sta-report.json",
            (
                r#""design_nets_total": 10,
    "design_nets_missing_sample": ["u[0]", "z"]"#,
                r#""design_nets_total": 11,
    "design_nets_missing_sample": ["n_1", "u[0]", "z"]"#,
            ),
        ),
        // The DEF wires the "unused" port to a cell, or to another port.
        (
            "port-on-a-cell",
            "output.def",
            ("NETS 8 ;\n", "NETS 9 ;\n    - z ( PIN z ) ( u_inv0 A ) ;\n"),
        ),
        (
            "port-to-port",
            "output.def",
            (
                "PINS 7 ;\n",
                "PINS 8 ;\n    - y + NET z + DIRECTION INPUT ;\n",
            ),
        ),
        (
            "port-on-another-net",
            "output.def",
            ("( PIN clk )", "( PIN clk ) ( PIN z )"),
        ),
        // A list shorter than its count.
        (
            "truncated-nets",
            "sta-report.json",
            (r#""design_nets_total": 10"#, r#""design_nets_total": 30"#),
        ),
        (
            "truncated-drivers",
            "sta-report.json",
            (
                r#""unannotated_driver_count": 1"#,
                r#""unannotated_driver_count": 30"#,
            ),
        ),
        (
            "cell-driver",
            "sta-report.json",
            (r#"["u\\[0\\]"]"#, r#"["u_inv0/Y"]"#),
        ),
        (
            "reader-warning",
            "sta-report.json",
            (
                r#""reader_warning_count": 0"#,
                r#""reader_warning_count": 1"#,
            ),
        ),
        (
            "delays-unchanged",
            "sta-report.json",
            (r#""delay_changed": true"#, r#""delay_changed": false"#),
        ),
        // Evidence the report does not give.
        (
            "no-reader-warnings",
            "sta-report.json",
            (r#""reader_warning_count""#, r#""other_1""#),
        ),
        (
            "no-delay-check",
            "sta-report.json",
            (r#""delay_changed""#, r#""other_2""#),
        ),
        (
            "no-net-sample",
            "sta-report.json",
            (r#""design_nets_missing_sample""#, r#""other_3""#),
        ),
        (
            "no-driver-sample",
            "sta-report.json",
            (r#""unannotated_driver_sample""#, r#""other_4""#),
        ),
        (
            "no-driver-count",
            "sta-report.json",
            (r#""unannotated_driver_count""#, r#""other_5""#),
        ),
        (
            "no-floating-count",
            "sta-report.json",
            (r#""floating_driver_count""#, r#""other_6""#),
        ),
    ];
    for (name, file, (from, to)) in cases {
        let dir = unused_ports(name);
        edit(&dir, file, from, to);
        assert_eq!(incomplete_run(&dir).1, "2 nets unnamed", "{name}");
    }
}

#[test]
fn an_unconstrained_endpoint_that_is_not_an_unused_port_is_unverified() {
    let cases: [(&str, Change); 4] = [
        ("wired-endpoint", (r#"["z"]"#, r#"["q[0]"]"#)),
        (
            "more-endpoints",
            (
                r#""count": 1,
      "sample": ["z"]"#,
                r#""count": 2,
      "sample": ["z"]"#,
            ),
        ),
        (
            "truncated-endpoints",
            (
                r#""sample": ["z"],
      "truncated": false"#,
                r#""sample": ["z"],
      "truncated": true"#,
            ),
        ),
        (
            "unclocked-register",
            (
                r#""unclocked_registers": {
      "status": "ok",
      "count": 0"#,
                r#""unclocked_registers": {
      "status": "ok",
      "count": 1"#,
            ),
        ),
    ];
    for (name, (from, to)) in cases {
        let dir = unused_ports(name);
        edit(&dir, "sta-report.json", from, to);
        let report = check::run(&request(&dir, true, STA));
        assert_unverified(&report, &TIMING, "constraints_incomplete");
        assert_measured(&report, &["power_w", "max_capacitance_violations"]);
    }
}

/// The unused ports with the two supply nets in `SPECIALNETS`, which a signal
/// SPEF does not name either, as `klt sta` reports them on a routed design.
fn supply_nets(name: &str) -> PathBuf {
    let dir = unused_ports(name);
    edit(
        &dir,
        "output.def",
        "END NETS\n",
        "END NETS\nSPECIALNETS 2 ;\n    - VPWR ( * VPWR ) + USE POWER ;\n    - VGND ( * VGND ) + USE GROUND ;\nEND SPECIALNETS\n",
    );
    for (from, to) in [
        (r#""design_nets_total": 10"#, r#""design_nets_total": 12"#),
        (r#"["u[0]", "z"]"#, r#"["VGND", "VPWR", "u[0]", "z"]"#),
    ] {
        edit(&dir, "sta-report.json", from, to);
    }
    dir
}

#[test]
fn unnamed_supply_nets_leave_every_sta_metric_measured() {
    let dir = supply_nets("supply");
    let report = check::run(&request(&dir, true, STA));
    assert_measured(&report, &STA_METRICS);
    for name in STA_METRICS {
        assert_eq!(basis(metric(&report, name), "supply_nets"), "2", "{name}");
        assert_eq!(
            basis(metric(&report, name), "unused_port_nets"),
            "2",
            "{name}"
        );
    }
}

#[test]
fn missing_parasitics_on_a_connected_net_are_unverified_beside_supply_nets() {
    let cases: [(&str, &str, Change); 5] = [
        (
            "supply-and-wired-net",
            "sta-report.json",
            (
                r#""design_nets_total": 12,
    "design_nets_missing_sample": ["VGND", "#,
                r#""design_nets_total": 13,
    "design_nets_missing_sample": ["n_1", "VGND", "#,
            ),
        ),
        (
            "special-signal-net",
            "output.def",
            ("+ USE POWER", "+ USE SIGNAL"),
        ),
        ("special-net-without-use", "output.def", ("+ USE POWER", "")),
        (
            "supply-also-a-regular-net",
            "output.def",
            ("NETS 8 ;\n", "NETS 9 ;\n    - VPWR ( u_inv0 A ) ;\n"),
        ),
        // A signal net passed off as a supply still has its driver.
        (
            "supply-with-a-cell-driver",
            "sta-report.json",
            (r#"["u\\[0\\]"]"#, r#"["u_inv0/Y"]"#),
        ),
    ];
    for (name, file, (from, to)) in cases {
        let dir = supply_nets(name);
        edit(&dir, file, from, to);
        assert_eq!(incomplete_run(&dir).1, "2 nets unnamed", "{name}");
    }
}
