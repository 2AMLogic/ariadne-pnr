//! The metrics. Cell area and routed wirelength come from the submitted DEF
//! and its LEF. Setup and hold slack, power and the two electrical limit
//! checks come from one `klt sta` run on the submitted DEF with the SPEF the
//! request names, at one corner. A metric is `measured` only when everything
//! it rests on was read, ran and reports itself complete, and `unverified`
//! with the reason otherwise, never a number in its place: an unconstrained
//! design reports a positive worst slack, and a SPEF that failed to annotate
//! still reports a finite one.
use super::json::Value;
use super::tools;
use super::unused_ports::UnusedPorts;
use super::{Failure, Metric};
use crate::def::{Design, Placement};
use crate::lef::{Macro, PinUse, Technology};

/// The `metrics.sta` block of a request: the one corner, clock and activity
/// the submission is timed with.
#[derive(Debug, Clone, PartialEq)]
pub struct Sta {
    pub cell_library: String,
    pub corner: String,
    pub clock_port: String,
    pub clock_period_ns: f64,
    pub input_delay_ns: Option<f64>,
    pub output_delay_ns: Option<f64>,
    pub propagated_clock: bool,
    /// The switching activity and the duty the power is estimated under,
    /// as OpenSTA's global pair. `None` leaves the engine's own default.
    pub activity: Option<f64>,
    pub duty: Option<f64>,
    pub timeout_s: u64,
}

const STA_KEYS: [&str; 10] = [
    "cell_library",
    "corner",
    "clock_port",
    "clock_period_ns",
    "input_delay_ns",
    "output_delay_ns",
    "propagated_clock",
    "activity",
    "duty",
    "timeout_s",
];

/// Reads the `metrics.sta` object, or `None` when the request has none.
pub(crate) fn parse_sta(value: Option<&Value>) -> Result<Option<Sta>, String> {
    let none = Value::Null;
    let value = value.unwrap_or(&none);
    if value.is_null() {
        return Ok(None);
    }
    super::keys(value, &STA_KEYS, "metrics.sta")?;
    let text = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| format!("metrics.sta: {key} must be a non-empty string"))
    };
    let number =
        |key: &str, holds: fn(f64) -> bool, complaint: &str| -> Result<Option<f64>, String> {
            match value.get(key) {
                None | Some(Value::Null) => Ok(None),
                Some(number) => number
                    .as_f64()
                    .filter(|number| holds(*number))
                    .map(Some)
                    .ok_or_else(|| format!("metrics.sta: {key} must be {complaint}")),
            }
        };
    let positive = |number: f64| number > 0.0;
    let nonnegative = |number: f64| number >= 0.0;
    let sta = Sta {
        cell_library: text("cell_library")?,
        corner: text("corner")?,
        clock_port: text("clock_port")?,
        clock_period_ns: number("clock_period_ns", positive, "a positive number")?
            .ok_or("metrics.sta: clock_period_ns is required")?,
        input_delay_ns: number("input_delay_ns", nonnegative, "a non-negative number")?,
        output_delay_ns: number("output_delay_ns", nonnegative, "a non-negative number")?,
        propagated_clock: match value.get("propagated_clock") {
            None | Some(Value::Null) => false,
            Some(flag) => flag
                .as_bool()
                .ok_or("metrics.sta: propagated_clock must be a boolean")?,
        },
        activity: number("activity", nonnegative, "a non-negative number")?,
        duty: number(
            "duty",
            |duty| (0.0..=1.0).contains(&duty),
            "a number from 0 to 1",
        )?,
        timeout_s: super::positive(value, "timeout_s", 600)
            .map_err(|_| "metrics.sta: timeout_s must be a positive integer".to_owned())?,
    };
    Ok(Some(sta))
}

/// A macro with a signal, analog or clock pin is a cell a netlist may
/// instantiate; one whose pins are all power or ground, or that has none, is
/// physical-only, like a filler, a decap or a tap.
fn has_signal_pin(macro_: &Macro) -> bool {
    macro_
        .pins
        .iter()
        .any(|pin| matches!(pin.purpose, PinUse::Signal | PinUse::Analog | PinUse::Clock))
}

fn unverified(
    name: &'static str,
    unit: &'static str,
    subject: impl Into<String>,
    failure: Failure,
) -> Metric {
    Metric::unverified(name, unit, subject, &failure)
}

fn stop(code: &'static str, message: impl Into<String>) -> Failure {
    Failure {
        code,
        message: message.into(),
    }
}

/// The cell area: the LEF `SIZE` footprint of every component of the design
/// that has a signal, analog or clock pin, in square microns at the DEF's
/// scale. Physical-only cells are left out and counted, so the number is
/// the design's and not the filler insertion's; an unplaced component
/// counts, since its cell has its area wherever it goes.
pub(crate) fn cell_area(design: &Design, technology: &Technology) -> Metric {
    const NAME: &str = "cell_area_um2";
    const UNIT: &str = "um^2";
    let mut area = 0i128;
    let (mut counted, mut physical_only, mut unplaced) = (0, 0, 0);
    for component in &design.components {
        let Some(macro_) = technology.macro_by_name(&component.model) else {
            return unverified(
                NAME,
                UNIT,
                "submission_def",
                stop(
                    "unknown_macro",
                    format!(
                        "component {} uses {}, which the LEF does not declare",
                        component.name, component.model
                    ),
                ),
            );
        };
        if !has_signal_pin(macro_) {
            physical_only += 1;
            continue;
        }
        let Some((width, height)) = macro_.size else {
            return unverified(
                NAME,
                UNIT,
                macro_.name.as_str(),
                stop(
                    "macro_without_size",
                    format!("{} declares no SIZE, so its area is unknown", macro_.name),
                ),
            );
        };
        area += i128::from(width) * i128::from(height);
        counted += 1;
        if matches!(component.placement, Placement::Unplaced) {
            unplaced += 1;
        }
    }
    let Some(scale) = design.scale else {
        return unverified(
            NAME,
            UNIT,
            "submission_def",
            stop(
                "missing_def_scale",
                "the submitted DEF declares no UNITS to read its areas in",
            ),
        );
    };
    let per_micron = f64::from(scale.dbu_per_micron() as u32);
    Metric::measured(
        NAME,
        UNIT,
        area as f64 / (per_micron * per_micron),
        vec![
            ("components", counted.to_string()),
            ("physical_only", physical_only.to_string()),
            ("unplaced", unplaced.to_string()),
        ],
    )
}

/// The routed wirelength: the length of every wire of the design's regular
/// nets, in microns at the DEF's scale. A wire is the axis-aligned path
/// between its points; a via, or a point alone, adds nothing. Special nets
/// are left out and counted. A wire that runs diagonally is not measured,
/// so the metric is `unverified` rather than a longer number.
pub(crate) fn routed_wirelength(design: &Design) -> Metric {
    const NAME: &str = "routed_wirelength_um";
    const UNIT: &str = "um";
    let mut length = 0i128;
    let mut nets = 0;
    for net in &design.nets {
        if net.routes.is_empty() {
            continue;
        }
        nets += 1;
        for segment in net.routes.iter().flat_map(|route| &route.segments) {
            for pair in segment.points.windows(2) {
                let ((x0, y0), (x1, y1)) = (pair[0].location, pair[1].location);
                let (dx, dy) = (i128::from(x0.abs_diff(x1)), i128::from(y0.abs_diff(y1)));
                if dx != 0 && dy != 0 {
                    return unverified(
                        NAME,
                        UNIT,
                        net.name.as_str(),
                        stop(
                            "wire_not_axis_aligned",
                            format!(
                                "a wire on {} runs diagonally from ({x0}, {y0}) to ({x1}, {y1}), and only axis-aligned wires are measured",
                                segment.layer
                            ),
                        ),
                    );
                }
                length += dx + dy;
            }
        }
    }
    let Some(scale) = design.scale else {
        return unverified(
            NAME,
            UNIT,
            "submission_def",
            stop(
                "missing_def_scale",
                "the submitted DEF declares no UNITS to read its wires in",
            ),
        );
    };
    Metric::measured(
        NAME,
        UNIT,
        length as f64 / f64::from(scale.dbu_per_micron() as u32),
        vec![
            ("nets", nets.to_string()),
            ("special_nets", design.special_nets.len().to_string()),
        ],
    )
}

/// The `klt sta` request for the submission: its DEF, timed at the corner of
/// the request, with the SPEF as its parasitics.
pub(crate) fn sta_request(sta: &Sta, top: &str, def: &str, spef: &str) -> Value {
    let mut constraints = vec![
        (
            "clock_port".to_owned(),
            Value::String(sta.clock_port.clone()),
        ),
        (
            "clock_period_ns".to_owned(),
            Value::Float(sta.clock_period_ns),
        ),
    ];
    for (key, delay) in [
        ("input_delay_ns", sta.input_delay_ns),
        ("output_delay_ns", sta.output_delay_ns),
    ] {
        if let Some(delay) = delay {
            constraints.push((key.to_owned(), Value::Float(delay)));
        }
    }
    if sta.propagated_clock {
        constraints.push(("propagated_clock".to_owned(), Value::Bool(true)));
    }
    if sta.activity.is_some() || sta.duty.is_some() {
        let activity = [("activity", sta.activity), ("duty", sta.duty)]
            .into_iter()
            .filter_map(|(key, value)| value.map(|value| (key.to_owned(), Value::Float(value))))
            .collect();
        constraints.push(("power_activity".to_owned(), Value::Object(activity)));
    }
    let string = |text: &str| Value::String(text.to_owned());
    Value::Object(vec![
        ("schema".to_owned(), string("klt.sta.request/1")),
        ("def".to_owned(), string(def)),
        ("hdl_toplevel".to_owned(), string(top)),
        (
            "pdk".to_owned(),
            Value::Object(vec![
                ("cell_library".to_owned(), string(&sta.cell_library)),
                ("corner".to_owned(), string(&sta.corner)),
            ]),
        ),
        ("constraints".to_owned(), Value::Object(constraints)),
        ("spef".to_owned(), string(spef)),
        ("geometry_source".to_owned(), string("routed")),
    ])
}

/// The seven metrics that come from `klt sta`, with the engine version the
/// run reported.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct StaMetrics {
    pub setup_wns: Metric,
    pub setup_tns: Metric,
    pub hold_wns: Metric,
    pub hold_tns: Metric,
    pub power: Metric,
    pub max_capacitance: Metric,
    pub max_transition: Metric,
    pub openroad: Option<String>,
}

impl StaMetrics {
    /// All seven, `unverified` for `failure` found at `subject`.
    pub(crate) fn unverified(subject: &str, failure: &Failure) -> Self {
        let metric = |name, unit| Metric::unverified(name, unit, subject, failure);
        Self {
            setup_wns: metric("setup_wns_s", "s"),
            setup_tns: metric("setup_tns_s", "s"),
            hold_wns: metric("hold_wns_s", "s"),
            hold_tns: metric("hold_tns_s", "s"),
            power: metric("power_w", "W"),
            max_capacitance: metric("max_capacitance_violations", "count"),
            max_transition: metric("max_transition_violations", "count"),
            openroad: None,
        }
    }
}

/// What a report holds under, as `(name, value)` pairs.
type Basis = Vec<(&'static str, String)>;

/// The metric `value` names, `unverified` for `failure` when there is none.
fn from_result(
    name: &'static str,
    unit: &'static str,
    value: Result<f64, Failure>,
    basis: Basis,
) -> Metric {
    match value {
        Ok(value) => Metric::measured(name, unit, value, basis),
        Err(failure) => Metric::unverified(name, unit, "klt sta", &failure),
    }
}

/// Reads the `klt sta` report into the seven metrics. Whatever keeps the
/// run from being read leaves all of them `unverified`: a run that did not
/// analyse the design, a report that names no deck, or a SPEF that did not
/// annotate completely, unless all it lacks is the `unused` ports and supply
/// nets of the submitted DEF. Each metric then stands on its own. Text the report
/// gives to a finding goes through [`tools::bounded`] with the host paths of
/// `hidden`, like every other tool text.
pub(crate) fn sta_metrics(
    report: &Value,
    sta: &Sta,
    extractor: &str,
    unused: &UnusedPorts,
    hidden: &[(String, String)],
) -> StaMetrics {
    let openroad = report
        .get("engine_version")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let all = |failure: &Failure| {
        let mut metrics = StaMetrics::unverified("klt sta", failure);
        metrics.openroad = openroad.clone();
        metrics
    };
    if report.get("status").and_then(Value::as_str) != Some("ok")
        || report.get("engine").and_then(Value::as_str) != Some("openroad")
    {
        return all(&stop(
            "tool_output_unreadable",
            "klt sta wrote no OpenROAD report to read",
        ));
    }
    let deck = report
        .get("provenance")
        .and_then(|provenance| provenance.get("deck"));
    let named = |key: &str| {
        deck.and_then(|deck| deck.get(key))
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    let (Some(corner), Some(deck_hash)) = (named("name"), named("content_hash")) else {
        return all(&stop(
            "tool_output_unreadable",
            "klt sta named no Liberty deck, so its corner is unknown",
        ));
    };
    let annotation = report.get("spef_annotation");
    // The unused-port and supply nets the SPEF was let off naming.
    let set_aside = match annotation
        .and_then(|annotation| annotation.get("annotation_complete"))
        .and_then(Value::as_bool)
    {
        Some(true) => None,
        Some(false) => {
            let explained = annotation.and_then(|block| unused.explain_annotation(block));
            if explained.is_none() {
                let warning = annotation
                    .and_then(|annotation| annotation.get("annotation_warning"))
                    .and_then(Value::as_str)
                    .unwrap_or("the SPEF did not annotate the whole design");
                return all(&stop(
                    "spef_annotation_incomplete",
                    tools::bounded(warning, hidden),
                ));
            }
            explained
        }
        None => {
            return all(&stop(
                "spef_annotation_incomplete",
                "klt sta gave no evidence that the SPEF annotated the design",
            ))
        }
    };
    let clock_mode = || {
        report
            .get("clock_mode")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    };
    let common = || -> Basis {
        let mut basis = vec![
            ("corner", corner.clone()),
            ("deck", deck_hash.clone()),
            ("extractor", extractor.to_owned()),
            ("parasitics", "spef".to_owned()),
        ];
        if let Some(nets) = set_aside {
            for (name, count) in [
                ("unused_port_nets", nets.unused_port_nets),
                ("supply_nets", nets.supply_nets),
            ] {
                if count > 0 {
                    basis.push((name, count.to_string()));
                }
            }
        }
        basis
    };
    let timing_basis = || -> Basis {
        let mut basis = common();
        basis.push(("clock_mode", clock_mode()));
        basis.push(("clock_period_ns", sta.clock_period_ns.to_string()));
        basis
    };
    StaMetrics {
        setup_wns: from_result(
            "setup_wns_s",
            "s",
            slack(report, "worst_slack_ns", unused, hidden),
            timing_basis(),
        ),
        setup_tns: from_result(
            "setup_tns_s",
            "s",
            slack(report, "total_negative_slack_ns", unused, hidden),
            timing_basis(),
        ),
        hold_wns: from_result(
            "hold_wns_s",
            "s",
            slack(report, "worst_hold_slack_ns", unused, hidden),
            timing_basis(),
        ),
        hold_tns: from_result(
            "hold_tns_s",
            "s",
            slack(report, "total_negative_hold_slack_ns", unused, hidden),
            timing_basis(),
        ),
        power: power_metric(report, &common()),
        max_capacitance: limit_metric(report, Limit::Capacitance, &common(), hidden),
        max_transition: limit_metric(report, Limit::Transition, &common(), hidden),
        openroad,
    }
}

/// OpenSTA's slack for a path it has no constraint for: positive, and
/// larger than any real slack.
const UNCONSTRAINED: f64 = 1e30;

/// `value` times ten to the `exponent`, through the digits the engine wrote:
/// 0.6458 milliwatts is 0.0006458 watts, not the neighbouring double that a
/// binary division rounds to.
fn decimal_shift(value: f64, exponent: i32) -> f64 {
    format!("{value}e{exponent}").parse().unwrap_or(value)
}

/// One of the four slack numbers, in seconds, once the report shows they
/// are measurements of the whole design.
fn slack(
    report: &Value,
    key: &str,
    unused: &UnusedPorts,
    hidden: &[(String, String)],
) -> Result<f64, Failure> {
    timing_ready(report, unused, hidden)?;
    match report.get(key).and_then(Value::as_f64) {
        Some(value) if value.abs() < UNCONSTRAINED => Ok(decimal_shift(value, -9)),
        Some(value) => Err(stop(
            "slack_unavailable",
            format!("klt sta reports {key} as {value}, which is not a measurement"),
        )),
        None => Err(stop(
            "slack_unavailable",
            format!("klt sta reports no {key} for this design"),
        )),
    }
}

/// Whether the slack numbers cover the design: a constrained design whose
/// every endpoint has a constraint, every register a clock and every timing
/// model its Liberty declared. An unused port is no endpoint of the design.
fn timing_ready(
    report: &Value,
    unused: &UnusedPorts,
    hidden: &[(String, String)],
) -> Result<(), Failure> {
    match report.get("timing_status").and_then(Value::as_str) {
        Some("constrained") => {}
        Some(other) => {
            return Err(stop(
                "timing_unconstrained",
                format!(
                    "klt sta reports the design {:?}, so its slack numbers are not measurements",
                    tools::bounded(other, hidden)
                ),
            ))
        }
        None => {
            return Err(stop(
                "timing_status_missing",
                "klt sta reported no timing_status to read its slack numbers under",
            ))
        }
    }
    let completeness = report.get("constraint_completeness");
    let gap = |check: &str| {
        completeness
            .and_then(|block| block.get(check))
            .and_then(|found| found.get("count"))
            .and_then(Value::as_f64)
            .map(|count| count.to_string())
            .unwrap_or_else(|| "an unknown number of".to_owned())
    };
    match completeness
        .and_then(|block| block.get("status"))
        .and_then(Value::as_str)
    {
        Some("complete") => {}
        Some("incomplete")
            if completeness.is_some_and(|block| unused.explain_constraints(block)) => {}
        Some(other) => {
            return Err(stop(
                "constraints_incomplete",
                format!(
                    "klt sta reports the constraints {:?}: {} unconstrained endpoints and {} unclocked registers, so the slack numbers do not cover the design",
                    tools::bounded(other, hidden),
                    gap("unconstrained_endpoints"),
                    gap("unclocked_registers")
                ),
            ))
        }
        None => {
            return Err(stop(
                "constraints_incomplete",
                "klt sta reported no constraint_completeness to read its slack numbers under",
            ))
        }
    }
    match report
        .get("liberty_warnings")
        .and_then(|warnings| warnings.get("count"))
        .and_then(Value::as_int)
    {
        Some(0) => Ok(()),
        Some(count) => Err(stop(
            "liberty_model_discarded",
            format!(
                "the Liberty reader discarded {count} timing model(s), so the slack numbers omit the paths they would have launched"
            ),
        )),
        None => Err(stop(
            "liberty_model_discarded",
            "klt sta reported no liberty_warnings to read its slack numbers under",
        )),
    }
}

/// The power in watts, under the activity the engine says it applied.
fn power_metric(report: &Value, common: &[(&'static str, String)]) -> Metric {
    const NAME: &str = "power_w";
    const UNIT: &str = "W";
    let unmeasured = |message: String| {
        Metric::unverified(NAME, UNIT, "klt sta", &stop("power_unavailable", message))
    };
    let basis = report.get("power_basis");
    let number = |key: &str| {
        basis
            .and_then(|basis| basis.get(key))
            .and_then(Value::as_f64)
    };
    let Some(source) = basis
        .and_then(|basis| basis.get("activity_source"))
        .and_then(Value::as_str)
    else {
        return unmeasured("klt sta named no activity the power was estimated under".to_owned());
    };
    if source == "pins" {
        return unmeasured(
            "klt sta estimated the power under per-pin activity the report does not list"
                .to_owned(),
        );
    }
    let Some(milliwatts) = report.get("estimated_power_mw").and_then(Value::as_f64) else {
        return unmeasured("klt sta reports no estimated_power_mw for this design".to_owned());
    };
    let mut basis = common.to_vec();
    basis.push((
        "clock_mode",
        report
            .get("clock_mode")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
    ));
    basis.push(("activity_source", source.to_owned()));
    for key in ["activity", "duty"] {
        if let Some(value) = number(key) {
            basis.push((key, value.to_string()));
        }
    }
    Metric::measured(NAME, UNIT, decimal_shift(milliwatts, -3), basis)
}

#[derive(Debug, Clone, Copy)]
enum Limit {
    Capacitance,
    Transition,
}

impl Limit {
    fn name(self) -> (&'static str, &'static str) {
        match self {
            Self::Capacitance => ("max_capacitance", "max_capacitance_violations"),
            Self::Transition => ("max_transition", "max_transition_violations"),
        }
    }
}

/// One electrical limit check's violation count, once the report shows the
/// check ran against the SPEF's parasitics.
fn limit_metric(
    report: &Value,
    limit: Limit,
    common: &[(&'static str, String)],
    hidden: &[(String, String)],
) -> Metric {
    let (check, name) = limit.name();
    const UNIT: &str = "count";
    let unmeasured =
        |code, message: String| Metric::unverified(name, UNIT, "klt sta", &stop(code, message));
    let Some(checks) = report.get("electrical_checks") else {
        return unmeasured(
            "electrical_check_unchecked",
            "klt sta reported no electrical_checks".to_owned(),
        );
    };
    let parasitics = checks.get("parasitics_source").and_then(Value::as_str);
    if parasitics != Some("spef") {
        return unmeasured(
            "parasitics_source_none",
            format!(
                "klt sta checked the electrical limits against {}, not the SPEF",
                tools::bounded(parasitics.unwrap_or("nothing"), hidden)
            ),
        );
    }
    let Some(found) = checks.get(check) else {
        return unmeasured(
            "electrical_check_unchecked",
            format!("klt sta reported no {check} check"),
        );
    };
    match found.get("coverage").and_then(Value::as_str) {
        Some("checked") => {}
        Some(other) => {
            return unmeasured(
                "electrical_check_unchecked",
                format!(
                    "klt sta reports the {check} check as {:?}",
                    tools::bounded(other, hidden)
                ),
            )
        }
        None => {
            return unmeasured(
                "electrical_check_unchecked",
                format!("klt sta reported no coverage for the {check} check"),
            )
        }
    }
    match found.get("violation_count").and_then(Value::as_f64) {
        Some(count) if count >= 0.0 && count.fract() == 0.0 => {
            Metric::measured(name, UNIT, count, common.to_vec())
        }
        _ => unmeasured(
            "electrical_check_unchecked",
            format!("klt sta reports no violation count for the {check} check"),
        ),
    }
}
