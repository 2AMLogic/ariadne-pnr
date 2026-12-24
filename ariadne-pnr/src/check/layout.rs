//! The layout gates. Placement legality is judged by OpenROAD's
//! `check_placement`, run as an external program on the submitted DEF and
//! the LEF files exactly as the request names them, so the geometry is read
//! by a program that shares no code with the engine it judges. Routing and
//! supply connectivity are read from the DEF itself: a net is routed when it
//! carries wiring, and a supply pin is connected when a net of its use names
//! it. DRC is `klt drc` on a layout the request names. Each gate reports
//! `unverified`, never `pass`, when something it needs is missing.
use super::json::Value;
use super::{Finding, Gate, Part, Status};
use crate::def::{Connection, Net, Use};
use crate::lef::PinUse;
use std::collections::HashMap;

/// The component name of DEF's `( * pinName )`: that pin of every component
/// that has it.
const EVERY_COMPONENT: &str = "*";

fn names_every_component(net: &Net) -> bool {
    net.connections.iter().any(|connection| {
        matches!(connection, Connection::Component { component, .. } if component == EVERY_COMPONENT)
    })
}

/// The codes the placement gate reports an OpenROAD category as.
fn placement_code(category: &str) -> &'static str {
    match category {
        "Overlap_failures" => "overlap",
        "In_rows_failures" => "outside_rows",
        "Placement failures" => "unplaced",
        "Site_alignment_failures" => "off_site",
        "Padding_failures" => "padding",
        _ => "illegal",
    }
}

/// Every violation of an OpenROAD `check_placement -report_file_name`
/// document: the code, the instance and a message, sorted by category and
/// instance so the report does not depend on the tool's own order.
pub(crate) fn placement_violations(report: &Value) -> Vec<(&'static str, String, String)> {
    let mut found = Vec::new();
    let Some(categories) = report
        .get("DPL")
        .and_then(|dpl| dpl.get("category"))
        .and_then(Value::as_object)
    else {
        return found;
    };
    for (category, checks) in categories {
        let Some(violations) = checks.get("violations").and_then(Value::as_array) else {
            continue;
        };
        for violation in violations {
            let names: Vec<String> = violation
                .get("sources")
                .and_then(Value::as_array)
                .map(|sources| {
                    sources
                        .iter()
                        .filter(|source| source.get("type").and_then(Value::as_str) == Some("inst"))
                        .filter_map(|source| source.get("name").and_then(Value::as_str))
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            let subject = names.first().cloned().unwrap_or_else(|| "?".to_owned());
            let box_text = box_text(violation);
            let mut message = format!("OpenROAD check_placement: {category} at {box_text}");
            if names.len() > 1 {
                message.push_str(&format!(" with {}", names[1..].join(", ")));
            }
            found.push((placement_code(category), subject, message));
        }
    }
    found.sort_by(|a, b| (&a.1, &a.2).cmp(&(&b.1, &b.2)));
    found
}

/// The violation's first box as `(x1 y1) (x2 y2)` in the tool's units.
fn box_text(violation: &Value) -> String {
    let points: Vec<String> = violation
        .get("shape")
        .and_then(Value::as_array)
        .and_then(|shapes| shapes.first())
        .and_then(|shape| shape.get("points"))
        .and_then(Value::as_array)
        .map(|points| {
            points
                .iter()
                .filter_map(|point| {
                    Some(format!(
                        "{} {}",
                        point.get("x").and_then(Value::as_str)?,
                        point.get("y").and_then(Value::as_str)?
                    ))
                })
                .collect()
        })
        .unwrap_or_default();
    if points.is_empty() {
        "no box".to_owned()
    } else {
        points
            .iter()
            .map(|point| format!("({point})"))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// `nets_routed`: every signal net with two or more connections carries
/// wiring. A net whose wiring does not reach every pin is not caught here;
/// that needs `klt lvs` on a layout. A `( * pinName )` connection may stand
/// for any number of pins, so a net with one and no wiring is never counted
/// as joining a single pin.
pub(crate) fn nets_routed(sides: &super::Sides<'_>, limit: usize) -> Gate {
    let mut gate = Gate::new("nets_routed");
    let mut part = Part::new("wired", limit);
    if let Some(submission) = super::gates::load(&mut part, "submission_def", &sides.submission) {
        for net in &submission.nets {
            if matches!(net.purpose, Some(Use::Power) | Some(Use::Ground)) {
                part.count("supply", 1);
                continue;
            }
            let wildcard = names_every_component(net);
            if net.connections.len() < 2 && !wildcard {
                part.count("single_pin", 1);
                continue;
            }
            if net.routes.iter().any(|route| !route.segments.is_empty()) {
                part.count("routed", 1);
            } else if net.connections.len() < 2 {
                part.add(Finding::new(
                    Status::Unverified,
                    "wildcard_unrouted",
                    &net.name,
                    "the net carries no wiring and a ( * pin ) connection, whose pin count this gate does not expand",
                ));
            } else {
                part.add(Finding::new(
                    Status::Fail,
                    "net_unrouted",
                    &net.name,
                    format!(
                        "the net joins {} connections and carries no wiring",
                        net.connections.len()
                    ),
                ));
            }
        }
    }
    gate.check(part);
    gate
}

/// `power_connected`: every pin the LEF declares `USE POWER` or `USE GROUND`
/// is named by a net of that use, as is every such top-level pin. A net names
/// a component's pin either outright or as `( * pinName )`; an outright
/// connection takes precedence. A net that
/// names a pin but whose wiring does not reach it passes here; that needs
/// `check_power_grid` or `klt lvs` on a layout.
pub(crate) fn power_connected(sides: &super::Sides<'_>, limit: usize) -> Gate {
    let mut gate = Gate::new("power_connected");
    let mut part = Part::new("pins", limit);
    let Some(submission) = super::gates::load(&mut part, "submission_def", &sides.submission)
    else {
        gate.check(part);
        return gate;
    };
    let Some(technology) = super::gates::load(&mut part, "lef", &sides.technology) else {
        gate.check(part);
        return gate;
    };
    let use_of = |purpose: PinUse| match purpose {
        PinUse::Power => Use::Power,
        PinUse::Ground => Use::Ground,
        PinUse::Signal | PinUse::Analog | PinUse::Clock => Use::Signal,
    };
    // One pass over the nets; the first net to name an endpoint keeps it.
    let mut component_pins: HashMap<(&str, &str), Option<Use>> = HashMap::new();
    let mut top_pins: HashMap<&str, Option<Use>> = HashMap::new();
    for net in submission.nets.iter().chain(&submission.special_nets) {
        for connection in &net.connections {
            match connection {
                Connection::Component { component, pin } => {
                    component_pins
                        .entry((component, pin))
                        .or_insert(net.purpose);
                }
                Connection::Pin(name) => {
                    top_pins.entry(name).or_insert(net.purpose);
                }
            }
        }
    }
    for component in &submission.components {
        let Some(macro_) = technology.macro_by_name(&component.model) else {
            continue;
        };
        for pin in macro_
            .pins
            .iter()
            .filter(|pin| matches!(pin.purpose, PinUse::Power | PinUse::Ground))
        {
            part.count("pins", 1);
            let named = component_pins
                .get(&(component.name.as_str(), pin.name.as_str()))
                .or_else(|| component_pins.get(&(EVERY_COMPONENT, pin.name.as_str())));
            let subject = format!("{}/{}", component.name, pin.name);
            match named.copied() {
                None => part.add(Finding::new(
                    Status::Fail,
                    "power_pin_disconnected",
                    subject,
                    format!(
                        "no net names the {} pin of {}",
                        pin.purpose.display(),
                        component.model
                    ),
                )),
                Some(purpose) if purpose == Some(use_of(pin.purpose)) => part.count("connected", 1),
                Some(purpose) => part.add(Finding::new(
                    Status::Fail,
                    "power_pin_wrong_use",
                    subject,
                    format!(
                        "the pin is {} and the net that names it is {}",
                        pin.purpose.display(),
                        purpose.map_or("of no declared use", Use::display)
                    ),
                )),
            }
        }
    }
    for pin in submission
        .pins
        .iter()
        .filter(|pin| matches!(pin.purpose, Some(Use::Power) | Some(Use::Ground)))
    {
        part.count("pins", 1);
        let subject = format!("PIN {}", pin.name);
        match top_pins.get(pin.name.as_str()).copied() {
            None => part.add(Finding::new(
                Status::Fail,
                "power_pin_disconnected",
                subject,
                "no net names the top-level supply pin",
            )),
            Some(purpose) if purpose == pin.purpose => part.count("connected", 1),
            Some(purpose) => part.add(Finding::new(
                Status::Fail,
                "power_pin_wrong_use",
                subject,
                format!(
                    "the pin is {} and the net that names it is {}",
                    pin.purpose.map_or("of no declared use", Use::display),
                    purpose.map_or("of no declared use", Use::display)
                ),
            )),
        }
    }
    gate.check(part);
    gate
}

/// The DRC gate's part from the report `klt drc` wrote. `clean` passes;
/// `violations` fails; a partial, unknown or empty coverage is
/// `unverified`, as is anything else.
pub(crate) fn drc_verdict(report: &Value, limit: usize) -> Part {
    let mut part = Part::new("klt_drc", limit);
    for (name, key) in [
        ("deck", "name"),
        ("deck_hash", "content_hash"),
        ("deck_released", "released"),
    ] {
        if let Some(value) = report
            .get("provenance")
            .and_then(|p| p.get("deck"))
            .and_then(|d| d.get(key))
        {
            part.detail(name, &scalar(value));
        }
    }
    // On the `klayout` engine the deck runs under the standalone
    // application, `klayout_version`, and the wheel beside it is
    // `klayout_module_version`; the mismatch flag says whether that
    // application is the one this `klt` was tested against.
    for key in [
        "klt_version",
        "klayout_version",
        "klayout_module_version",
        "klayout_version_mismatch",
    ] {
        if let Some(value) = report
            .get("provenance")
            .and_then(|p| p.get(key))
            .map(scalar)
            .filter(|value| !value.is_empty())
        {
            part.detail(key, &value);
        }
    }
    let coverage = report.get("coverage");
    let count = |list: &str| {
        coverage
            .and_then(|c| c.get(list))
            .and_then(Value::as_array)
            .map_or(0, <[Value]>::len)
    };
    part.detail("rules_checked", &count("checked").to_string());
    part.detail("rules_skipped", &count("skipped").to_string());
    part.detail(
        "layers_without_rules",
        &count("layers_in_stream_without_rules").to_string(),
    );
    match report.string("status", "klt drc report") {
        Ok("clean") => part.count("clean", 1),
        Ok("violations") => {
            let violations = report
                .get("violations")
                .and_then(Value::as_array)
                .unwrap_or(&[]);
            part.count(
                "violations",
                report
                    .get("violation_count")
                    .and_then(Value::as_int)
                    .unwrap_or(violations.len() as i64)
                    .max(0) as usize,
            );
            if violations.is_empty() {
                part.add(Finding::new(
                    Status::Unverified,
                    "tool_output_unreadable",
                    "klt drc report",
                    "klt drc reported violations and listed none",
                ));
            }
            for violation in violations {
                let rule = violation
                    .get("rule")
                    .and_then(Value::as_str)
                    .unwrap_or("?");
                let layer = violation
                    .get("layer")
                    .and_then(Value::as_str)
                    .unwrap_or("?");
                let cell = violation
                    .get("cell")
                    .and_then(Value::as_str)
                    .unwrap_or("?");
                let bbox = violation.get("bbox").map(|b| {
                    format!(
                        "({} {})-({} {})",
                        b.get("left").map(scalar).unwrap_or_default(),
                        b.get("bottom").map(scalar).unwrap_or_default(),
                        b.get("right").map(scalar).unwrap_or_default(),
                        b.get("top").map(scalar).unwrap_or_default()
                    )
                });
                part.add(Finding::new(
                    Status::Fail,
                    "drc_violation",
                    rule,
                    match bbox {
                        Some(bbox) => format!("{rule}: {layer} in {cell} at {bbox} DBU"),
                        None => format!("{rule}: {layer} in {cell} at no box"),
                    },
                ));
            }
        }
        Ok("clean_partial") => part.add(Finding::new(
            Status::Unverified,
            "coverage_partial",
            "klt drc",
            format!(
                "the deck ran clean but skipped {} rule(s) that could have found a violation",
                count("skipped")
            ),
        )),
        Ok("coverage_unknown") | Ok("not_checked") => part.add(Finding::new(
            Status::Unverified,
            "coverage_unknown",
            "klt drc",
            "the deck's coverage is unknown or it checked nothing, so a clean result proves nothing",
        )),
        Ok(other) => part.add(Finding::new(
            Status::Unverified,
            "tool_output_unreadable",
            "klt drc report",
            format!("klt drc reported a status this gate does not judge: {other}"),
        )),
        Err(message) => part.add(Finding::new(
            Status::Unverified,
            "tool_output_unreadable",
            "klt drc report",
            message,
        )),
    }
    part
}

/// The DRC deck a request names: a curated deck by name, or a PDK's native
/// deck by file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Deck {
    /// `--deck name`: a curated deck that runs on the pip engine.
    Curated(String),
    /// `--engine klayout --deck-file path`: a PDK's native deck, with the
    /// path the checker runs and the name the request uses for it.
    Native { path: String, name: String },
}

/// A scalar of a tool's report as text, or nothing for a container.
fn scalar(value: &Value) -> String {
    match value {
        Value::Bool(value) => value.to_string(),
        Value::Int(value) => value.to_string(),
        Value::Float(value) => value.to_string(),
        Value::String(value) => value.clone(),
        _ => String::new(),
    }
}

impl Use {
    fn display(self) -> &'static str {
        match self {
            Use::Signal => "SIGNAL",
            Use::Analog => "ANALOG",
            Use::Power => "POWER",
            Use::Ground => "GROUND",
            Use::Clock => "CLOCK",
            Use::Tieoff => "TIEOFF",
            Use::Reset => "RESET",
            Use::Scan => "SCAN",
        }
    }
}

impl PinUse {
    fn display(self) -> &'static str {
        match self {
            PinUse::Signal => "SIGNAL",
            PinUse::Analog => "ANALOG",
            PinUse::Power => "POWER",
            PinUse::Ground => "GROUND",
            PinUse::Clock => "CLOCK",
        }
    }
}
