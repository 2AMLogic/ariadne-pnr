//! The layout gates. Placement legality is judged by OpenROAD's
//! `check_placement`, run as an external program on the submitted DEF and
//! the LEF files exactly as the request names them, so the geometry is read
//! by a program that shares no code with the engine it judges. Routing and
//! supply connectivity are read from the DEF itself: a net is routed when it
//! carries wiring, and a supply pin is connected when a net of its use names
//! it; `wiring` judges where that wiring reaches as metal. Where the wiring
//! of a layout reaches is `klt components`, asked about
//! one point of every pin shape the LEF and the DEF place. DRC is `klt drc`
//! on a layout the request names. Each gate reports `unverified`, never
//! `pass`, when something it needs is missing.
use super::json::Value;
use super::{Failure, Finding, Gate, Part, Status};
use crate::def::{
    effective_net_uses, Component, Connection, Design, PhysicalNet, Pin as DefPin, PinName,
    PinShape, Use, EVERY_COMPONENT,
};
use crate::geometry::on_component;
use crate::lef::{LayerKind, PinUse, Shape, Technology};
use std::collections::{BTreeMap, BTreeSet, HashMap};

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
/// wiring. A net whose wiring does not reach every pin is not caught by
/// that; [`signal_reach`] judges it on a layout when the request names a
/// stack. A `( * pinName )` connection may stand for any number of pins, so
/// a net with one and no wiring is never counted as joining a single pin.
pub(crate) fn nets_routed(
    sides: &super::Sides<'_>,
    limit: usize,
    reach: Option<&Reach>,
    drawn: Part,
) -> Gate {
    let mut gate = Gate::new("nets_routed");
    let mut part = Part::new("wired", limit);
    if let Some(submission) = super::gates::load(&mut part, "submission_def", &sides.submission) {
        for net in submission.physical_nets() {
            if net.is_supply() {
                // The wired check counts supply records only in the regular NETS section.
                if net
                    .records
                    .iter()
                    .any(|(_, kind)| *kind == crate::def::NetKind::Regular)
                {
                    part.count("supply", 1);
                }
                continue;
            }
            let count = net.connections().count();
            let wildcard = net
                .records
                .iter()
                .any(|(record, _)| record.names_every_component());
            if count < 2 && !wildcard {
                part.count("single_pin", 1);
                continue;
            }
            if net
                .records
                .iter()
                .flat_map(|(record, _)| &record.routes)
                .any(|route| !route.segments.is_empty())
            {
                part.count("routed", 1);
            } else if count < 2 {
                part.add(Finding::new(
                    Status::Unverified,
                    "wildcard_unrouted",
                    net.name,
                    "the net carries no wiring and a ( * pin ) connection, whose pin count this gate does not expand",
                ));
            } else {
                part.add(Finding::new(
                    Status::Fail,
                    "net_unrouted",
                    net.name,
                    format!("the net joins {count} connections and carries no wiring"),
                ));
            }
        }
    }
    gate.check(part);
    if let Some(reach) = reach {
        gate.check(signal_reach(reach, limit));
    }
    gate.check(drawn);
    gate
}

/// `power_connected`: every pin the LEF declares `USE POWER` or `USE GROUND`
/// is named by a net of that use, as is every such top-level pin. A net names
/// a component's pin either outright or as `( * pinName )`; an outright
/// connection takes precedence. A net that names a pin but whose wiring does
/// not reach it passes that; [`supply_reach`] judges it on a layout when the
/// request names a stack.
pub(crate) fn power_connected(
    sides: &super::Sides<'_>,
    limit: usize,
    reach: Option<&Reach>,
    drawn: Part,
) -> Gate {
    let mut gate = Gate::new("power_connected");
    let mut part = Part::new("pins", limit);
    let Some(submission) = super::gates::load(&mut part, "submission_def", &sides.submission)
    else {
        gate.check(part);
        gate.check(drawn);
        return gate;
    };
    let Some(technology) = super::gates::load(&mut part, "lef", &sides.technology) else {
        gate.check(part);
        gate.check(drawn);
        return gate;
    };
    let use_of = |purpose: PinUse| match purpose {
        PinUse::Power => Use::Power,
        PinUse::Ground => Use::Ground,
        PinUse::Signal | PinUse::Analog | PinUse::Clock => Use::Signal,
    };
    // The first net to name an endpoint keeps it. Its USE applies to all
    // records of that physical net, whichever one names the endpoint.
    let uses = effective_net_uses(
        &submission.nets,
        &submission.special_nets,
        &submission.net_order,
    );
    let mut component_pins: HashMap<(&str, &str), Option<Use>> = HashMap::new();
    let mut top_pins: HashMap<&str, Option<Use>> = HashMap::new();
    for net in submission.nets.iter().chain(&submission.special_nets) {
        let purpose = uses.get(net.name.as_str()).copied();
        for connection in &net.connections {
            match connection {
                Connection::Component { component, pin } => {
                    component_pins.entry((component, pin)).or_insert(purpose);
                }
                Connection::Pin(name) => {
                    top_pins.entry(name).or_insert(purpose);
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
                        pin.purpose.keyword(),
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
                        pin.purpose.keyword(),
                        purpose.map_or("of no declared use", Use::keyword)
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
                    pin.purpose.map_or("of no declared use", Use::keyword),
                    purpose.map_or("of no declared use", Use::keyword)
                ),
            )),
        }
    }
    gate.check(part);
    if let Some(reach) = reach {
        gate.check(supply_reach(reach, limit));
    }
    gate.check(drawn);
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

/// The probes one `klt components` command line carries. Each is an
/// argument of about sixty bytes, so two thousand stay well within a
/// command line.
pub(crate) const PROBES_PER_RUN: usize = 2000;
/// The most probes a check asks, over all its runs: a bound on the memory
/// and on the number of runs a submission can cost. One with more pin shapes
/// than this is left `unverified` at the layout check, never partly judged.
pub(crate) const MAX_PROBES: usize = 1_000_000;

/// A conductor of the layout's stack: a LEF layer and the GDSII layer and
/// datatype that draws it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conductor {
    /// The LEF layer whose pins and wires the conductor draws.
    pub name: String,
    /// The GDSII layer and datatype, as `klt components` takes them.
    pub layer: [i64; 2],
}

/// A via of the layout's stack, between two of its conductors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StackVia {
    pub name: String,
    /// The GDSII layer and datatype of the via's shapes.
    pub layer: [i64; 2],
    /// The names of the two conductors the via joins.
    pub between: [String; 2],
}

/// The conductor and via layers of `submission.gds`, as the request's
/// `stack` names them. `klt components` takes the same fields, so nothing
/// here redefines them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stack {
    pub conductors: Vec<Conductor>,
    pub vias: Vec<StackVia>,
    /// The LEF layers of the wells, whose shapes on supply pins are set
    /// aside: no probe asks about them, so well ties are not judged.
    pub wells: Vec<String>,
    /// The layout's top cell, when it is not named like the design.
    pub top: Option<String>,
    /// The bound of one `klt components` run.
    pub timeout_s: u64,
}

/// Reads the request's `stack` object.
pub(crate) fn parse_stack(value: &Value) -> Result<Stack, String> {
    super::keys(
        value,
        &["conductors", "vias", "wells", "top", "timeout_s"],
        "stack",
    )?;
    // A name goes into a `--probe` argument, `name=<id>,layer=<conductor>,
    // ...`, so it can hold no comma, no `=` and no whitespace.
    let named = |entry: &Value, role: &str| {
        entry
            .get("name")
            .and_then(Value::as_str)
            .filter(|name| {
                !name.is_empty()
                    && !name.contains([',', '='])
                    && !name.chars().any(char::is_whitespace)
            })
            .map(str::to_owned)
            .ok_or_else(|| {
                format!("{role}: name must be a non-empty string with no comma, `=` or whitespace")
            })
    };
    let layer = |entry: &Value, role: &str| -> Result<[i64; 2], String> {
        let pair = entry
            .get("layer")
            .and_then(Value::as_array)
            .filter(|pair| pair.len() == 2)
            .ok_or_else(|| format!("{role}: layer must be a layer and a datatype"))?;
        let mut numbers = [0; 2];
        for (slot, value) in numbers.iter_mut().zip(pair) {
            *slot = value
                .as_int()
                .filter(|number| (0..=65535).contains(number))
                .ok_or_else(|| format!("{role}: layer must be two integers from 0 to 65535"))?;
        }
        Ok(numbers)
    };
    let conductors = value
        .get("conductors")
        .and_then(Value::as_array)
        .filter(|list| !list.is_empty())
        .ok_or("stack: conductors must name at least one layer")?;
    let mut stack = Stack {
        conductors: Vec::new(),
        vias: Vec::new(),
        wells: Vec::new(),
        top: None,
        timeout_s: super::positive(value, "timeout_s", 300)?,
    };
    for entry in conductors {
        super::keys(entry, &["name", "layer"], "stack.conductors")?;
        let name = named(entry, "stack.conductors")?;
        if stack.conductors.iter().any(|known| known.name == name) {
            return Err(format!("stack: conductor {name:?} is named twice"));
        }
        stack.conductors.push(Conductor {
            name,
            layer: layer(entry, "stack.conductors")?,
        });
    }
    let none = Value::Null;
    let vias = value.get("vias").unwrap_or(&none);
    if !vias.is_null() {
        for entry in vias.as_array().ok_or("stack: vias must be an array")? {
            super::keys(entry, &["name", "layer", "between"], "stack.vias")?;
            let name = named(entry, "stack.vias")?;
            if stack.vias.iter().any(|known| known.name == name) {
                return Err(format!("stack: via {name:?} is named twice"));
            }
            let ends = entry
                .get("between")
                .and_then(Value::as_array)
                .filter(|ends| ends.len() == 2)
                .ok_or("stack.vias: between must name two conductors")?;
            let mut between = [String::new(), String::new()];
            for (slot, end) in between.iter_mut().zip(ends) {
                let end = end
                    .as_str()
                    .filter(|end| !end.is_empty())
                    .ok_or("stack.vias: between must name two conductors")?;
                if !stack.conductors.iter().any(|known| known.name == end) {
                    return Err(format!("stack.vias: no conductor is named {end:?}"));
                }
                *slot = end.to_owned();
            }
            if between[0] == between[1] {
                return Err(format!("stack.vias: {name:?} joins a conductor to itself"));
            }
            stack.vias.push(StackVia {
                name,
                layer: layer(entry, "stack.vias")?,
                between,
            });
        }
    }
    let wells = value.get("wells").unwrap_or(&none);
    if !wells.is_null() {
        for entry in wells.as_array().ok_or("stack: wells must be an array")? {
            let name = entry
                .as_str()
                .filter(|name| !name.is_empty())
                .ok_or("stack: wells must name LEF layers")?;
            if stack.wells.iter().any(|known| known == name) {
                return Err(format!("stack: well {name:?} is named twice"));
            }
            if stack.conductors.iter().any(|known| known.name == name) {
                return Err(format!("stack: {name:?} is both a conductor and a well"));
            }
            stack.wells.push(name.to_owned());
        }
    }
    if let Some(top) = value.get("top") {
        stack.top = Some(
            top.as_str()
                .filter(|top| !top.is_empty())
                .map(str::to_owned)
                .ok_or("stack: top must be a non-empty string")?,
        );
    }
    Ok(stack)
}

impl Stack {
    /// The conductors as `--conductors` takes them.
    pub(crate) fn conductors_json(&self) -> String {
        let list = Value::Array(
            self.conductors
                .iter()
                .map(|conductor| {
                    Value::Object(vec![
                        ("name".to_owned(), Value::String(conductor.name.clone())),
                        (
                            "layer".to_owned(),
                            Value::Array(
                                conductor
                                    .layer
                                    .iter()
                                    .map(|number| Value::Int(*number))
                                    .collect(),
                            ),
                        ),
                    ])
                })
                .collect(),
        );
        let mut text = String::new();
        list.write(&mut text);
        text
    }

    /// The vias as `--vias` takes them, or `None` when the stack has none.
    pub(crate) fn vias_json(&self) -> Option<String> {
        if self.vias.is_empty() {
            return None;
        }
        let list = Value::Array(
            self.vias
                .iter()
                .map(|via| {
                    Value::Object(vec![
                        ("name".to_owned(), Value::String(via.name.clone())),
                        (
                            "layer".to_owned(),
                            Value::Array(
                                via.layer.iter().map(|number| Value::Int(*number)).collect(),
                            ),
                        ),
                        (
                            "between".to_owned(),
                            Value::Array(
                                via.between
                                    .iter()
                                    .map(|end| Value::String(end.clone()))
                                    .collect(),
                            ),
                        ),
                    ])
                })
                .collect(),
        );
        let mut text = String::new();
        list.write(&mut text);
        Some(text)
    }

    /// The layout's top cell: the stack's own, else the design's.
    pub(crate) fn top<'a>(&'a self, design: &'a str) -> &'a str {
        self.top.as_deref().unwrap_or(design)
    }
}

/// One point of a pin's geometry that a run asked the layout about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Endpoint {
    /// The net the pin belongs to.
    pub net: String,
    /// Whether that net is a supply net.
    pub supply: bool,
    /// The pin as a finding names it: `u_inv2/A` or `PIN clk`.
    pub pin: String,
    /// The probe's name, which the answer echoes.
    pub probe: String,
}

/// What a run asked a layout and what `klt components` answered.
#[derive(Debug, Clone)]
pub(crate) struct Reach {
    /// Every probe, in the order the DEF writes the nets and their connections.
    pub endpoints: Vec<Endpoint>,
    /// Each probe's `--probe` argument, beside its endpoint.
    pub arguments: Vec<String>,
    /// The pins that got no probe, each with why, up to the finding limit.
    pub unasked: Vec<Finding>,
    /// How many more pins got no probe than `unasked` lists.
    pub unasked_beyond: usize,
    /// The supply pins drawn on wells alone, which got no probe.
    pub well_pins: usize,
    /// The well shapes of supply pins that no probe asks about, those of
    /// `well_pins` included.
    pub well_shapes: usize,
    /// The report, or why there is none.
    pub report: Result<Value, Failure>,
}

/// A point of a pin shape in the layout: the conductor it lies on and twice
/// the DEF database units.
struct Point {
    layer: String,
    x: i128,
    y: i128,
}

/// The point of a LEF shape to ask about, twice the LEF database units: the
/// centre of a rectangle, the first vertex of a polygon. Each lies on its shape.
fn shape_points(shape: &Shape) -> Option<(i128, i128)> {
    match shape {
        Shape::Rect((x1, y1), (x2, y2)) => Some((
            i128::from(*x1) + i128::from(*x2),
            i128::from(*y1) + i128::from(*y2),
        )),
        Shape::Polygon(points) => points
            .first()
            .map(|(x, y)| (2 * i128::from(*x), 2 * i128::from(*y))),
    }
}

/// The points of a component's pin, and how many of its shapes were set
/// aside as lying on a well.
#[derive(Default)]
struct Points {
    probed: Vec<Point>,
    wells: usize,
}

/// Whether a pin's shapes on `layer` are set aside: the request names the
/// layer as a well, the LEF declares it `MASTERSLICE`, so it is no routing
/// metal, and the pin is a supply pin.
pub(super) fn set_aside(
    technology: &Technology,
    stack: &Stack,
    purpose: PinUse,
    layer: &str,
) -> bool {
    matches!(purpose, PinUse::Power | PinUse::Ground)
        && stack.wells.iter().any(|well| well == layer)
        && technology
            .layers
            .iter()
            .any(|known| known.name == layer && known.kind == LayerKind::Masterslice)
}

/// The points of a component's pin, on the conductors the stack maps.
fn component_points(
    technology: &Technology,
    component: &Component,
    pin: &str,
    stack: &Stack,
) -> Result<Points, Failure> {
    let stop = |code: &'static str, message: String| Err(Failure { code, message });
    let Some(macro_) = technology.macro_by_name(&component.model) else {
        return stop(
            "cell_unknown",
            format!("the LEF files do not describe {}", component.model),
        );
    };
    let Some(declared) = macro_.pins.iter().find(|known| known.name == pin) else {
        return stop(
            "pin_unknown",
            format!("the LEF cell {} has no pin {pin}", component.model),
        );
    };
    let Some(position) = component.placement.position() else {
        return stop(
            "pin_unplaced",
            format!(
                "{} is not placed, so its pins are at no point",
                component.name
            ),
        );
    };
    let Some(size) = macro_.size else {
        return stop(
            "macro_without_size",
            format!("the LEF cell {} declares no SIZE", component.model),
        );
    };
    let mut points = Points::default();
    for geometry in declared.ports.iter().flat_map(|port| &port.geometry) {
        if set_aside(technology, stack, declared.purpose, &geometry.layer) {
            points.wells += geometry.shapes.len();
            continue;
        }
        let Some(conductor) = stack.conductors.iter().find(|c| c.name == geometry.layer) else {
            return stop(
                "layer_unmapped",
                format!(
                    "the LEF draws a pin of {} on {}, which the stack does not map",
                    component.model, geometry.layer
                ),
            );
        };
        for shape in &geometry.shapes {
            if let Some((x, y)) = shape_points(shape) {
                let (x, y) = on_component(
                    position.orientation,
                    position.location,
                    size,
                    macro_.origin,
                    (x, y),
                );
                points.probed.push(Point {
                    layer: conductor.name.clone(),
                    x,
                    y,
                });
            }
        }
    }
    Ok(points)
}

/// The points of a top-level pin, each about its port's own placement: the
/// convention the metrics use, which OpenROAD confirms as an oracle.
fn top_points(pin: &DefPin, stack: &Stack) -> Result<Points, Failure> {
    let mut points = Vec::new();
    for port in &pin.ports {
        let Some(position) = port.placement.position() else {
            return Err(Failure {
                code: "pin_unplaced",
                message: format!("a port of PIN {} is not placed", pin.name),
            });
        };
        for shape in &port.shapes {
            let (layer, point) = match shape {
                PinShape::Rect { layer, corners, .. } => (
                    layer,
                    (
                        i128::from(corners[0].0) + i128::from(corners[1].0),
                        i128::from(corners[0].1) + i128::from(corners[1].1),
                    ),
                ),
                PinShape::Polygon { layer, points, .. } => match points.first() {
                    Some((x, y)) => (layer, (2 * i128::from(*x), 2 * i128::from(*y))),
                    None => continue,
                },
            };
            let Some(conductor) = stack.conductors.iter().find(|c| c.name == *layer) else {
                return Err(Failure {
                    code: "layer_unmapped",
                    message: format!(
                        "the DEF draws a shape of PIN {name} on {layer}, which the stack does not map",
                        name = pin.name
                    ),
                });
            };
            let (x, y) = position.orientation.rotate(point.0, point.1);
            points.push(Point {
                layer: conductor.name.clone(),
                x: x + 2 * i128::from(position.location.0),
                y: y + 2 * i128::from(position.location.1),
            });
        }
    }
    Ok(Points {
        probed: points,
        wells: 0,
    })
}

/// A number of microns, `numerator / denominator`, as an exact decimal. The
/// denominator is a DEF scale or twice one, so the decimal always ends.
pub(super) fn microns(numerator: i128, denominator: i128) -> String {
    let sign = if numerator < 0 { "-" } else { "" };
    let mut remainder = numerator.abs();
    let mut out = format!("{sign}{}", remainder / denominator);
    remainder %= denominator;
    if remainder != 0 {
        out.push('.');
        for _ in 0..32 {
            remainder *= 10;
            out.push(char::from(b'0' + (remainder / denominator) as u8));
            remainder %= denominator;
            if remainder == 0 {
                break;
            }
        }
    }
    out
}

/// Records a pin that got no probe.
fn cannot_ask(reach: &mut Reach, limit: usize, pin: &str, failure: Failure) {
    if reach.unasked.len() < limit {
        reach.unasked.push(Finding::new(
            Status::Unverified,
            failure.code,
            pin,
            failure.message,
        ));
    } else {
        reach.unasked_beyond += 1;
    }
}

/// Adds a probe for each point of a pin, or records why there is none.
fn ask(
    reach: &mut Reach,
    limit: usize,
    scale: i64,
    net: &PhysicalNet<'_>,
    pin: &str,
    points: Result<Points, Failure>,
) {
    if let Ok(points) = &points {
        reach.well_shapes += points.wells;
        if points.probed.is_empty() && points.wells > 0 {
            reach.well_pins += 1;
        }
    }
    match points {
        Ok(points) if points.probed.is_empty() && points.wells > 0 => {}
        Ok(points) if points.probed.is_empty() => cannot_ask(
            reach,
            limit,
            pin,
            Failure {
                code: "pin_without_geometry",
                message: "the LEF gives the pin no shape to probe".to_owned(),
            },
        ),
        Ok(points) => {
            for point in points.probed {
                let probe = format!("p{}", reach.endpoints.len());
                reach.arguments.push(format!(
                    "name={probe},layer={},x={},y={}",
                    point.layer,
                    microns(point.x, 2 * i128::from(scale)),
                    microns(point.y, 2 * i128::from(scale))
                ));
                reach.endpoints.push(Endpoint {
                    net: net.name.to_owned(),
                    supply: net.is_supply(),
                    pin: pin.to_owned(),
                    probe,
                });
            }
        }
        Err(failure) => cannot_ask(reach, limit, pin, failure),
    }
}

/// Asks for every endpoint of every net, in the order the DEF writes them:
/// one probe per shape of the pin's geometry, on the conductor the stack
/// maps its layer to. A pin that gets no probe is recorded, never skipped.
pub(crate) fn probes(
    design: &Design,
    technology: &Technology,
    stack: &Stack,
    reach: &mut Reach,
    limit: usize,
) -> Result<(), Failure> {
    let scale = design.scale.ok_or_else(|| Failure {
        code: "units_missing",
        message: "the submitted DEF declares no UNITS, so no pin is at a point".to_owned(),
    })?;
    let declares = |component: &Component, pin: &str| {
        technology
            .macro_by_name(&component.model)
            .is_some_and(|macro_| macro_.pins.iter().any(|candidate| candidate.name == pin))
    };
    // Preserve the first declaration of a name for endpoint lookup.
    let mut components: HashMap<&str, &Component> = HashMap::new();
    for component in &design.components {
        components
            .entry(component.name.as_str())
            .or_insert(component);
    }
    let mut pins = HashMap::new();
    for pin in &design.pins {
        pins.entry(pin.name.as_str()).or_insert(pin);
    }
    for net in design.physical_nets() {
        for connection in net.connections() {
            match connection {
                PinName::Component(EVERY_COMPONENT, pin) => {
                    if let Some(found) = design.wildcard_components(pin, declares) {
                        for component in found {
                            ask(
                                reach,
                                limit,
                                scale.dbu_per_micron(),
                                &net,
                                &format!("{}/{}", component.name, pin),
                                component_points(technology, component, pin, stack),
                            );
                        }
                    } else {
                        cannot_ask(
                            reach,
                            limit,
                            net.name,
                            Failure {
                                code: "wildcard_matches_nothing",
                                message: format!(
                                    "no component's LEF cell declares the pin {pin} that ( * {pin} ) stands for"
                                ),
                            },
                        );
                    }
                }
                PinName::Component(component, pin) => {
                    let points = components
                        .get(component)
                        .ok_or_else(|| Failure {
                            code: "component_unknown",
                            message: format!("the DEF has no component {component}"),
                        })
                        .and_then(|known| component_points(technology, known, pin, stack));
                    ask(
                        reach,
                        limit,
                        scale.dbu_per_micron(),
                        &net,
                        &format!("{component}/{pin}"),
                        points,
                    );
                }
                PinName::Top(name) => {
                    let points = pins
                        .get(name)
                        .ok_or_else(|| Failure {
                            code: "pin_unknown",
                            message: format!("the DEF has no top-level pin {name}"),
                        })
                        .and_then(|known| top_points(known, stack));
                    ask(
                        reach,
                        limit,
                        scale.dbu_per_micron(),
                        &net,
                        &format!("PIN {name}"),
                        points,
                    );
                }
            }
        }
    }
    within_limit(reach.endpoints.len())
}

/// `probe_limit` when there are more probes than a check asks.
fn within_limit(probes: usize) -> Result<(), Failure> {
    if probes > MAX_PROBES {
        return Err(Failure {
            code: "probe_limit",
            message: format!(
                "the submission has {probes} pin shapes to probe, more than the {MAX_PROBES} a check asks, so none were probed"
            ),
        });
    }
    Ok(())
}

/// The component each probe landed on, or that the layout had no conductor
/// there, in the order the probes were asked.
fn landings(report: &Value, endpoints: &[Endpoint]) -> Result<Vec<Option<String>>, String> {
    let probes = report
        .get("probes")
        .and_then(Value::as_array)
        .ok_or("klt components listed no probes")?;
    let mut index: HashMap<&str, usize> = HashMap::new();
    for (position, endpoint) in endpoints.iter().enumerate() {
        index.insert(endpoint.probe.as_str(), position);
    }
    let mut found = vec![None; endpoints.len()];
    let mut answered = 0;
    for probe in probes {
        let Some(name) = probe.get("name").and_then(Value::as_str) else {
            return Err("klt components listed a probe with no name".to_owned());
        };
        let Some(position) = index.get(name) else {
            return Err(format!(
                "klt components answered a probe {name:?} that was not asked"
            ));
        };
        found[*position] = match probe.get("found").and_then(Value::as_bool) {
            Some(true) => Some(
                probe
                    .get("component_id")
                    .and_then(Value::as_str)
                    .ok_or_else(|| {
                        format!("klt components found probe {name} and named no component")
                    })?
                    .to_owned(),
            ),
            Some(false) => None,
            None => {
                return Err(format!(
                    "klt components did not say whether probe {name} was found"
                ))
            }
        };
        answered += 1;
    }
    if answered != endpoints.len() {
        return Err(format!(
            "klt components answered {answered} of the {} probes asked",
            endpoints.len()
        ));
    }
    Ok(found)
}

/// A pin of a net and the component its probe lies on.
struct Landed<'a> {
    pin: &'a str,
    component: Option<&'a str>,
}

/// The pins of a net that was probed, in the order the DEF writes them.
struct LandedNet<'a> {
    name: &'a str,
    supply: bool,
    pins: Vec<Landed<'a>>,
}

fn landed_nets<'a>(
    endpoints: &'a [Endpoint],
    components: &'a [Option<String>],
) -> Vec<LandedNet<'a>> {
    let mut nets: Vec<LandedNet<'_>> = Vec::new();
    let mut index: HashMap<&str, usize> = HashMap::new();
    for (endpoint, component) in endpoints.iter().zip(components) {
        let position = match index.get(endpoint.net.as_str()) {
            Some(position) => *position,
            None => {
                nets.push(LandedNet {
                    name: &endpoint.net,
                    supply: endpoint.supply,
                    pins: Vec::new(),
                });
                index.insert(&endpoint.net, nets.len() - 1);
                nets.len() - 1
            }
        };
        nets[position].pins.push(Landed {
            pin: &endpoint.pin,
            component: component.as_deref(),
        });
    }
    nets
}

/// The component the most of a net's pins lie on; the least id breaks a
/// tie. `None` when no pin of the net lies on a conductor.
fn reference<'a>(pins: &[Landed<'a>]) -> Option<&'a str> {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for pin in pins {
        if let Some(component) = pin.component {
            *counts.entry(component).or_default() += 1;
        }
    }
    counts
        .into_iter()
        .max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(a.0)))
        .map(|(component, _)| component)
}

/// The other nets that lie on a component of a net: the first few, each with
/// the least component the two share, and how many there are in all.
#[derive(Debug)]
struct Shorted<'a> {
    first: Vec<(usize, &'a str)>,
    total: usize,
}

/// The nets a finding of a short names.
const SHORTS_NAMED: usize = 3;

/// [`Shorted`] for each net, in the order the nets were probed. A net visits
/// only the components its own pins lie on, and only the named nets are
/// kept, so neither time nor memory grows with nets times components.
fn shorts<'a>(nets: &'a [LandedNet<'a>]) -> Vec<Shorted<'a>> {
    let components = |net: &LandedNet<'a>| -> BTreeSet<&'a str> {
        net.pins.iter().filter_map(|pin| pin.component).collect()
    };
    let mut on: HashMap<&str, BTreeSet<usize>> = HashMap::new();
    for (position, net) in nets.iter().enumerate() {
        for component in components(net) {
            on.entry(component).or_default().insert(position);
        }
    }
    nets.iter()
        .enumerate()
        .map(|(position, net)| {
            let mut others: BTreeMap<usize, &str> = BTreeMap::new();
            for component in components(net) {
                for other in &on[component] {
                    if *other != position {
                        others.entry(*other).or_insert(component);
                    }
                }
            }
            Shorted {
                total: others.len(),
                first: others.into_iter().take(SHORTS_NAMED).collect(),
            }
        })
        .collect()
}

/// The nets a net is shorted to: up to three, each with a component they
/// share, then how many more there are.
fn shorted_text(nets: &[LandedNet<'_>], others: &Shorted<'_>) -> String {
    let mut text = others
        .first
        .iter()
        .map(|(other, component)| format!("{} (on {component})", nets[*other].name))
        .collect::<Vec<_>>()
        .join(", ");
    let more = others.total - others.first.len();
    if more > 0 {
        text.push_str(&format!(" and {more} more"));
    }
    text
}

/// Starts the layout check of a gate: the answer is read, and every pin that
/// got no probe is a finding. `Err` is the part when there is no answer. Why
/// there is none comes first, so the finding limit never crowds it out.
fn opened(reach: &Reach, limit: usize) -> Result<(Part, Vec<Option<String>>), Part> {
    let mut part = Part::new("klt_components", limit);
    let answer = match &reach.report {
        Ok(report) => landings(report, &reach.endpoints)
            .map(|components| (report, components))
            .map_err(|message| Failure {
                code: "tool_output_unreadable",
                message,
            }),
        Err(failure) => Err(failure.clone()),
    };
    if let Err(failure) = &answer {
        part.add(Finding::new(
            Status::Unverified,
            failure.code,
            "klt components",
            &failure.message,
        ));
    }
    for finding in &reach.unasked {
        part.add(finding.clone());
    }
    part.omit(Status::Unverified, reach.unasked_beyond);
    let unprobed = reach.unasked.len() + reach.unasked_beyond;
    if unprobed > 0 {
        part.count("pins_unprobed", unprobed);
    }
    // Said whatever the answer: the verdict does not cover what was set aside.
    for (name, amount) in [
        ("well_pins_set_aside", reach.well_pins),
        ("well_shapes_set_aside", reach.well_shapes),
    ] {
        if amount > 0 {
            part.count(name, amount);
        }
    }
    let Ok((report, components)) = answer else {
        return Err(part);
    };
    part.count(
        "components",
        report
            .get("component_count")
            .and_then(Value::as_int)
            .unwrap_or(0)
            .max(0) as usize,
    );
    part.count("probes", reach.endpoints.len());
    part.count(
        "found",
        components
            .iter()
            .filter(|component| component.is_some())
            .count(),
    );
    Ok((part, components))
}

/// `nets_routed` on the layout: the pins of every signal net lie on one
/// component, and no other net's pin lies on it. A net of one pin cannot be
/// open, only shorted.
pub(crate) fn signal_reach(reach: &Reach, limit: usize) -> Part {
    let (mut part, components) = match opened(reach, limit) {
        Ok(opened) => opened,
        Err(part) => return part,
    };
    let nets = landed_nets(&reach.endpoints, &components);
    let shorts = shorts(&nets);
    for (position, net) in nets.iter().enumerate() {
        if net.supply {
            continue;
        }
        part.count("nets", 1);
        if net.pins.len() > 1 {
            match reference(&net.pins) {
                None => {
                    part.count("open", 1);
                    part.add(Finding::new(
                        Status::Fail,
                        "net_open",
                        net.name,
                        "no conductor of the stack lies at any of the net's pins",
                    ));
                }
                Some(reference) => {
                    let apart: Vec<String> = net
                        .pins
                        .iter()
                        .filter(|pin| pin.component != Some(reference))
                        .map(|pin| match pin.component {
                            Some(component) => format!("{} on {component}", pin.pin),
                            None => format!("{} on no conductor", pin.pin),
                        })
                        .collect();
                    if !apart.is_empty() {
                        part.count("open", 1);
                        part.add(Finding::new(
                            Status::Fail,
                            "net_open",
                            net.name,
                            format!(
                                "the net's pins lie apart in the layout: {}, and {} on {reference}",
                                joined(&apart),
                                net.pins.len() - apart.len()
                            ),
                        ));
                    }
                }
            }
        }
        if shorts[position].total > 0 {
            part.count("shorted", 1);
            part.add(Finding::new(
                Status::Fail,
                "net_short",
                net.name,
                format!(
                    "the net is shorted to {}",
                    shorted_text(&nets, &shorts[position])
                ),
            ));
        }
    }
    part
}

/// `power_connected` on the layout: every pin of a supply net lies on the
/// component the net's other pins lie on, and no other net lies on it.
pub(crate) fn supply_reach(reach: &Reach, limit: usize) -> Part {
    let (mut part, components) = match opened(reach, limit) {
        Ok(opened) => opened,
        Err(part) => return part,
    };
    let nets = landed_nets(&reach.endpoints, &components);
    let shorts = shorts(&nets);
    for (position, net) in nets.iter().enumerate() {
        if !net.supply {
            continue;
        }
        part.count("nets", 1);
        part.count("pins", net.pins.len());
        let reference = reference(&net.pins);
        for pin in &net.pins {
            let apart = match (pin.component, reference) {
                (None, _) => Some("no conductor of the stack lies at the pin".to_owned()),
                (Some(component), Some(reference)) if component != reference => Some(format!(
                    "the pin lies on {component} and the rest of {} on {reference}",
                    net.name
                )),
                _ => None,
            };
            if let Some(message) = apart {
                part.count("unreached", 1);
                part.add(Finding::new(
                    Status::Fail,
                    "power_pin_unreached",
                    pin.pin,
                    message,
                ));
            }
        }
        if shorts[position].total > 0 {
            part.count("shorted", 1);
            part.add(Finding::new(
                Status::Fail,
                "power_net_short",
                net.name,
                format!(
                    "the net is shorted to {}",
                    shorted_text(&nets, &shorts[position])
                ),
            ));
        }
    }
    part
}

/// Up to three entries, then how many more there are.
pub(super) fn joined(entries: &[String]) -> String {
    let mut text = entries
        .iter()
        .take(3)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    if entries.len() > 3 {
        text.push_str(&format!(" and {} more", entries.len() - 3));
    }
    text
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drc_reports_both_deck_release_states() {
        for released in [true, false] {
            let report = crate::check::json::parse(&format!(
                r#"{{"status":"clean","provenance":{{"deck":{{"released":{released}}}}}}}"#
            ))
            .unwrap();
            let part = drc_verdict(&report, 1);
            assert_eq!(part.status(), Status::Pass);
            assert!(part
                .details
                .contains(&("deck_released", released.to_string())));
        }
    }

    #[test]
    fn only_more_probes_than_the_limit_are_refused() {
        assert_eq!(within_limit(MAX_PROBES), Ok(()));
        let failure = within_limit(MAX_PROBES + 1).expect_err("over the limit");
        assert_eq!(failure.code, "probe_limit");
        assert!(failure.message.contains("so none were probed"));
    }
}
