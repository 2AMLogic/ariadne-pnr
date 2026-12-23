//! The gates that need no tool run: they compare the submission with the
//! design inputs and with itself. Every finding carries its own status, so a
//! part that found nothing is `pass` only because nothing it looked at
//! differed; whatever it could not read is `unverified`, never silently
//! absent. Geometry compares in a common scale of 20000 units per micron,
//! which every DEF conversion factor divides.
use super::json::Value;
use super::liberty::Library;
use super::netlist::{Netlist, Port};
use super::{Failure, Finding, Gate, Part, Status};
use crate::def::{Connection, Design, Net, Placement, Use};
use crate::geometry::{Dbu, Orientation};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

/// The design inputs and the submission, each as it was read or the reason
/// it was not.
pub(crate) struct Sides<'a> {
    pub library: Result<&'a Library, &'a Failure>,
    pub reference: Result<&'a Design, &'a Failure>,
    pub submission: Result<&'a Design, &'a Failure>,
    pub input: Result<&'a Netlist, &'a Failure>,
    pub output: Result<&'a Netlist, &'a Failure>,
}

/// The part's input `role`, or `None` after recording that it was not read.
fn load<'a, T>(part: &mut Part, role: &str, result: &'a Result<T, &'a Failure>) -> Option<&'a T> {
    match result {
        Ok(value) => Some(value),
        Err(failure) => {
            part.add(Finding::new(
                Status::Unverified,
                failure.code,
                role,
                failure.message.clone(),
            ));
            None
        }
    }
}

pub(crate) fn inputs_unchanged(sides: &Sides<'_>, limit: usize) -> Gate {
    let mut gate = Gate::new("inputs_unchanged");
    gate.check(die(sides, limit));
    gate.check(ports(sides, limit));
    gate.check(fixed_instances(sides, limit));
    gate.check(sequential_cells(sides, limit));
    gate
}

fn die(sides: &Sides<'_>, limit: usize) -> Part {
    let mut part = Part::new("die", limit);
    if let (Some(reference), Some(submission)) = (
        load(&mut part, "reference_def", &sides.reference),
        load(&mut part, "submission_def", &sides.submission),
    ) {
        match (die_shape(reference), die_shape(submission)) {
            (Some((expected, _)), Some((found, _))) if expected == found => part.count("compared", 1),
            (Some((expected, expected_scale)), Some((found, found_scale))) => part.add(Finding::new(
                Status::Fail,
                "die_changed",
                "DIEAREA",
                format!(
                    "the reference is {expected:?} at {expected_scale} DBU per micron and the submission {found:?} at {found_scale}"
                ),
            )),
            (None, _) => part.add(Finding::new(
                Status::Unverified,
                "reference_die_missing",
                "DIEAREA",
                "the reference DEF declares no DIEAREA to hold the submission to",
            )),
            (_, None) => part.add(Finding::new(
                Status::Fail,
                "die_missing",
                "DIEAREA",
                "the submitted DEF declares no DIEAREA",
            )),
        }
    }
    part
}

/// The die's vertices in the common scale, started at the least vertex and
/// turned the way that makes its second vertex the lesser of its neighbours,
/// with the file's own conversion factor.
fn die_shape(design: &Design) -> Option<(Vec<(i128, i128)>, Dbu)> {
    let scale = design.scale?.dbu_per_micron();
    let mut points: Vec<(i128, i128)> = design
        .die_area
        .as_ref()?
        .points
        .iter()
        .map(|&(x, y)| (common(x, scale), common(y, scale)))
        .collect();
    if points.len() == 2 && points[0] > points[1] {
        points.swap(0, 1);
    } else if points.len() > 2 {
        let start = points
            .iter()
            .enumerate()
            .min_by_key(|&(index, point)| (*point, index))
            .map_or(0, |(index, _)| index);
        points.rotate_left(start);
        if points[1] > points[points.len() - 1] {
            points[1..].reverse();
        }
    }
    Some((points, scale))
}

/// A database unit of a file with `scale` units per micron, in the common scale.
fn common(value: Dbu, scale: Dbu) -> i128 {
    i128::from(value) * i128::from(20000 / scale)
}

/// Where a placed record sits, in the common scale of its file.
fn at(design: &Design, placement: &Placement) -> Option<((i128, i128), Orientation)> {
    let position = match placement {
        Placement::Placed(position) | Placement::Fixed(position) | Placement::Cover(position) => {
            position
        }
        Placement::Unplaced => return None,
    };
    let scale = design.scale?.dbu_per_micron();
    let (x, y) = position.location;
    Some(((common(x, scale), common(y, scale)), position.orientation))
}

/// The port a DEF pin belongs to: a bus bit `name[i]` is a pin of `name`.
fn port_of(pin: &str) -> &str {
    pin.split_once('[').map_or(pin, |(name, _)| name)
}

/// A pin name of a DEF as the checker compares it with a netlist bit or with
/// a pin of another DEF: a bus bit is `name[i]`, whichever pair of bus bit
/// characters its own file declares (DEF 5.8, “Bus Bit Characters”). A file
/// that keeps the default pair, or a name without the opening character, is
/// returned as it is.
fn bit_name<'a>(design: &Design, name: &'a str) -> Cow<'a, str> {
    let (open, close) = design.busbit_chars;
    if (open, close) == ('[', ']') {
        return Cow::Borrowed(name);
    }
    match name.split_once(open) {
        None => Cow::Borrowed(name),
        Some((stem, index)) => Cow::Owned(format!(
            "{stem}[{}]",
            index.strip_suffix(close).unwrap_or(index)
        )),
    }
}

/// Whether a DEF pin is a bit of the netlist `port`, by the bus bit
/// characters of the DEF it is read from.
fn is_bit_of(design: &Design, pin: &crate::def::Pin, port: &Port) -> bool {
    port_of(&bit_name(design, &pin.name)) == port.name
}

/// Whether a regular DEF net is a supply: `USE POWER` or `USE GROUND`.
fn is_supply(net: &Net) -> bool {
    matches!(net.purpose, Some(Use::Power | Use::Ground))
}

fn ports(sides: &Sides<'_>, limit: usize) -> Part {
    let mut part = Part::new("ports", limit);
    let (Some(input), Some(output)) = (
        load(&mut part, "input_netlist", &sides.input),
        load(&mut part, "submission_netlist", &sides.output),
    ) else {
        return part;
    };
    part.count("ports", input.ports.len());
    for port in &input.ports {
        match output.ports.iter().find(|found| found.name == port.name) {
            None => part.add(Finding::new(
                Status::Fail,
                "port_removed",
                &port.name,
                "the submitted netlist has no such port",
            )),
            Some(found)
                if found.direction != port.direction || found.bits.len() != port.bits.len() =>
            {
                part.add(Finding::new(
                    Status::Fail,
                    "port_changed",
                    &port.name,
                    format!(
                        "the input has a {}-bit {} and the submission a {}-bit {}",
                        port.bits.len(),
                        port.direction,
                        found.bits.len(),
                        found.direction
                    ),
                ))
            }
            Some(_) => {}
        }
    }
    for port in &output.ports {
        if input
            .ports
            .iter()
            .all(|expected| expected.name != port.name)
        {
            part.add(Finding::new(
                Status::Fail,
                "port_added",
                &port.name,
                "the input netlist has no such port",
            ));
        }
    }
    let (Some(reference), Some(submission)) = (
        load(&mut part, "reference_def", &sides.reference),
        load(&mut part, "submission_def", &sides.submission),
    ) else {
        return part;
    };
    for port in &input.ports {
        let expected: Vec<_> = reference
            .pins
            .iter()
            .filter(|pin| is_bit_of(reference, pin, port))
            .collect();
        let found: Vec<_> = submission
            .pins
            .iter()
            .filter(|pin| is_bit_of(submission, pin, port))
            .collect();
        if found.is_empty() {
            part.add(Finding::new(
                Status::Fail,
                "port_missing_from_def",
                &port.name,
                "the submitted DEF has no pin for the port",
            ));
            continue;
        }
        if found.len() != port.bits.len() {
            part.add(Finding::new(
                Status::Fail,
                "port_pin_count_changed",
                &port.name,
                format!(
                    "the port has {} bits and the submitted DEF {} pins",
                    port.bits.len(),
                    found.len()
                ),
            ));
        }
        for pin in &found {
            if let Some(direction) = pin.direction {
                if !direction_agrees(direction, &port.direction) {
                    part.add(Finding::new(
                        Status::Fail,
                        "port_direction_changed",
                        &pin.name,
                        format!(
                            "the netlist says {} and the DEF {direction:?}",
                            port.direction
                        ),
                    ));
                }
            }
        }
        if expected.len() != found.len()
            || expected
                .iter()
                .any(|pin| at(reference, pin_placement(pin)).is_none())
        {
            part.add(Finding::new(
                Status::Unverified,
                "port_location_unverified",
                &port.name,
                "the reference DEF places no such pin, so a move cannot be judged",
            ));
            continue;
        }
        for pin in &expected {
            let found_pin = submission.pins.iter().find(|candidate| {
                bit_name(submission, &candidate.name) == bit_name(reference, &pin.name)
            });
            let expected_at = at(reference, pin_placement(pin));
            let found_at = found_pin.and_then(|pin| at(submission, pin_placement(pin)));
            if expected_at.is_some() && expected_at == found_at {
                part.count("compared", 1);
            } else {
                part.add(Finding::new(
                    Status::Fail,
                    "port_moved",
                    &pin.name,
                    "the submitted DEF places the pin elsewhere than the reference",
                ));
            }
        }
    }
    part
}

fn pin_placement(pin: &crate::def::Pin) -> &Placement {
    static UNPLACED: Placement = Placement::Unplaced;
    pin.ports.first().map_or(&UNPLACED, |port| &port.placement)
}

fn direction_agrees(def: crate::def::PinDirection, netlist: &str) -> bool {
    use crate::def::PinDirection as Direction;
    matches!(
        (def, netlist),
        (Direction::Input, "input") | (Direction::Output, "output") | (Direction::Inout, "inout")
    )
}

fn fixed_instances(sides: &Sides<'_>, limit: usize) -> Part {
    let mut part = Part::new("fixed_instances", limit);
    let (Some(reference), Some(submission)) = (
        load(&mut part, "reference_def", &sides.reference),
        load(&mut part, "submission_def", &sides.submission),
    ) else {
        return part;
    };
    let fixed = |component: &crate::def::Component| {
        matches!(
            component.placement,
            Placement::Fixed(_) | Placement::Cover(_)
        )
    };
    for component in reference
        .components
        .iter()
        .filter(|component| fixed(component))
    {
        part.count("checked", 1);
        match submission
            .components
            .iter()
            .find(|found| found.name == component.name)
        {
            None => part.add(Finding::new(
                Status::Fail,
                "fixed_instance_removed",
                &component.name,
                format!(
                    "the reference holds a {} of it and the submission has none",
                    component.model
                ),
            )),
            Some(found) => {
                if found.model != component.model {
                    part.add(Finding::new(
                        Status::Fail,
                        "fixed_instance_retyped",
                        &component.name,
                        format!(
                            "the reference says {} and the submission {}",
                            component.model, found.model
                        ),
                    ));
                }
                if at(reference, &component.placement) != at(submission, &found.placement) {
                    part.add(Finding::new(
                        Status::Fail,
                        "fixed_instance_moved",
                        &component.name,
                        "the submission places it elsewhere than the reference",
                    ));
                }
            }
        }
    }
    part
}

fn sequential_cells(sides: &Sides<'_>, limit: usize) -> Part {
    let mut part = Part::new("sequential_cells", limit);
    let (Some(input), Some(output)) = (
        load(&mut part, "input_netlist", &sides.input),
        load(&mut part, "submission_netlist", &sides.output),
    ) else {
        return part;
    };
    let Some(library) = load(&mut part, "liberty", &sides.library) else {
        return part;
    };
    for instance in &input.instances {
        let Some(cell) = library.get(&instance.cell) else {
            part.add(Finding::new(
                Status::Unverified,
                "cell_unknown",
                &instance.cell,
                format!(
                    "the Liberty files do not describe the cell of {}",
                    instance.name
                ),
            ));
            continue;
        };
        let Some(state) = &cell.state else { continue };
        part.count("sequential", 1);
        match output
            .instance(&instance.name)
            .and_then(|found| library.get(&found.cell))
        {
            None => part.add(Finding::new(
                Status::Fail,
                "sequential_instance_removed",
                &instance.name,
                format!(
                    "the input holds a {} and the submission has no such instance",
                    cell.name
                ),
            )),
            Some(found) if found.state.as_ref() != Some(state) || found.pins != cell.pins => part
                .add(Finding::new(
                    Status::Fail,
                    "sequential_instance_retyped",
                    &instance.name,
                    format!("a {} became a {}", cell.name, found.name),
                )),
            Some(found) if found.name != cell.name => part.count("resized", 1),
            Some(_) => {}
        }
    }
    for instance in &output.instances {
        let sequential = |netlist: &Netlist| {
            netlist
                .instance(&instance.name)
                .and_then(|found| library.get(&found.cell))
                .is_some_and(|cell| cell.state.is_some())
        };
        if sequential(output) && !sequential(input) {
            part.add(Finding::new(
                Status::Fail,
                "sequential_instance_added",
                &instance.name,
                "the input netlist has no such sequential instance",
            ));
        }
    }
    part
}

pub(crate) fn def_netlist_agree(sides: &Sides<'_>, limit: usize) -> Gate {
    let mut gate = Gate::new("def_netlist_agree");
    gate.check(instances(sides, limit));
    gate.check(connectivity(sides, limit));
    gate
}

fn instances(sides: &Sides<'_>, limit: usize) -> Part {
    let mut part = Part::new("instances", limit);
    let (Some(submission), Some(output)) = (
        load(&mut part, "submission_def", &sides.submission),
        load(&mut part, "submission_netlist", &sides.output),
    ) else {
        return part;
    };
    let library = load(&mut part, "liberty", &sides.library);
    for instance in &output.instances {
        match submission
            .components
            .iter()
            .find(|component| component.name == instance.name)
        {
            None => part.add(Finding::new(
                Status::Fail,
                "instance_missing_from_def",
                &instance.name,
                "the netlist instantiates it and the DEF has no such component",
            )),
            Some(component) if component.model != instance.cell => part.add(Finding::new(
                Status::Fail,
                "instance_model_differs",
                &instance.name,
                format!(
                    "the netlist says {} and the DEF {}",
                    instance.cell, component.model
                ),
            )),
            Some(_) => part.count("compared", 1),
        }
    }
    for component in &submission.components {
        if output.instance(&component.name).is_some() {
            continue;
        }
        match library.and_then(|library| library.get(&component.model)) {
            Some(cell) if cell.physical_only() => part.count("physical_only", 1),
            Some(_) => part.add(Finding::new(
                Status::Fail,
                "component_not_in_netlist",
                &component.name,
                format!(
                    "the DEF places a {} that the netlist does not instantiate",
                    component.model
                ),
            )),
            None => part.add(Finding::new(
                Status::Unverified,
                "cell_unknown",
                &component.model,
                format!(
                    "the Liberty files do not describe the cell of {}",
                    component.name
                ),
            )),
        }
    }
    part
}

fn connectivity(sides: &Sides<'_>, limit: usize) -> Part {
    let mut part = Part::new("connectivity", limit);
    let (Some(submission), Some(output)) = (
        load(&mut part, "submission_def", &sides.submission),
        load(&mut part, "submission_netlist", &sides.output),
    ) else {
        return part;
    };
    part.count("def_nets", submission.nets.len());
    part.count("netlist_nets", output.nets().len());
    let mut def: BTreeMap<Vec<String>, &Net> = BTreeMap::new();
    for net in &submission.nets {
        def.entry(def_endpoints(submission, net)).or_insert(net);
    }
    let netlist: BTreeSet<Vec<String>> = output.nets().into_values().collect();
    let mut set_aside = 0;
    for (endpoints, net) in &def {
        if netlist.contains(endpoints) {
            continue;
        }
        if is_supply(net) {
            set_aside += 1;
            continue;
        }
        part.add(Finding::new(
            Status::Fail,
            "net_missing_from_netlist",
            &net.name,
            format!("the DEF net joins {endpoints:?} and no netlist net does"),
        ));
    }
    if set_aside > 0 {
        part.count("supply_nets_set_aside", set_aside);
    }
    for endpoints in &netlist {
        if !def.contains_key(endpoints) {
            part.add(Finding::new(
                Status::Fail,
                "net_missing_from_def",
                endpoints.first().cloned().unwrap_or_default(),
                format!("a netlist net joins {endpoints:?} and no DEF net does"),
            ));
        }
    }
    for (endpoint, constant) in output.constants() {
        part.add(Finding::new(
            Status::Fail,
            "constant_connection",
            &endpoint,
            format!("the netlist ties it to {constant:?} and a DEF net cannot"),
        ));
    }
    part
}

/// A regular DEF net as the sorted endpoints it joins, each of its pins by
/// the bus bit characters of its file.
fn def_endpoints(design: &Design, net: &Net) -> Vec<String> {
    let mut endpoints: Vec<String> = net
        .connections
        .iter()
        .map(|connection| match connection {
            Connection::Component { component, pin } => {
                format!("{component} {}", bit_name(design, pin))
            }
            Connection::Pin(name) => format!("PIN {}", bit_name(design, name)),
        })
        .collect();
    endpoints.sort();
    endpoints.dedup();
    endpoints
}

/// Whether either netlist holds state that `klt equiv` does not check, with
/// the first instance that holds it.
pub(crate) fn unsupported_state(sides: &Sides<'_>) -> Result<(), (String, String)> {
    let Ok(library) = &sides.library else {
        return Ok(());
    };
    for netlist in [&sides.input, &sides.output].into_iter().flatten() {
        let unsupported = netlist.instances.iter().find_map(|instance| {
            let (kind, _) = library.get(&instance.cell)?.state.as_ref()?;
            (*kind != "ff").then(|| {
                (
                    instance.name.clone(),
                    format!("{} holds a {kind}", instance.cell),
                )
            })
        });
        if let Some(found) = unsupported {
            return Err(found);
        }
    }
    Ok(())
}

/// The gate's part from the report `klt equiv` wrote. `equivalent` passes;
/// a `counterexample` that its simulation reproduced fails; everything else,
/// including a counterexample nobody reproduced, is `unverified`.
pub(crate) fn equivalence_verdict(report: &Value, limit: usize) -> Part {
    let mut part = Part::new("yosys-sequential", limit);
    if let Some(version) = report.get("engine_version").and_then(Value::as_str) {
        part.detail("yosys_version", version);
    }
    if let Some(depth) = report.get("induction_depth").and_then(Value::as_int) {
        part.detail("induction_depth", &depth.to_string());
    }
    let counterexample = report.get("counterexample");
    let confirmed = counterexample
        .and_then(|ce| ce.get("confirmed_by_simulation"))
        .is_some_and(|value| matches!(value, Value::Bool(true)));
    let codes: Vec<String> = report
        .get("diagnostics")
        .and_then(Value::as_array)
        .map(|diagnostics| {
            diagnostics
                .iter()
                .filter_map(|diagnostic| diagnostic.string("code", "diagnostic").ok())
                .take(limit)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let first = counterexample
        .and_then(|ce| ce.get("first_diverging_cycle"))
        .and_then(Value::as_int);
    match report.string("status", "klt equiv report") {
        Ok("equivalent") => part.count("proven", 1),
        Ok("counterexample") if confirmed => part.add(Finding::new(
            Status::Fail,
            "not_equivalent",
            "top",
            format!(
                "klt equiv found a diverging trace reproduced by simulation, first at cycle {}",
                first.map_or(0, |cycle| cycle.max(1))
            ),
        )),
        Ok("counterexample") => part.add(Finding::new(
            Status::Unverified,
            "counterexample_unconfirmed",
            "top",
            "the solver reported a counterexample that its simulation did not reproduce or could not run",
        )),
        Ok(_) => part.add(Finding::new(
            Status::Unverified,
            "inconclusive",
            "top",
            format!("klt equiv reached no verdict: {}", codes.join(", ")),
        )),
        Err(message) => part.add(Finding::new(Status::Unverified, "tool_output_unreadable", "klt equiv report", message)),
    }
    part
}

/// A gate that a sibling issue has not implemented yet.
pub(crate) fn reserved(name: &'static str, limit: usize) -> Gate {
    let mut gate = Gate::new(name);
    let mut part = Part::new(name, limit);
    part.add(Finding::new(
        Status::Unverified,
        "not_implemented",
        name,
        "this gate is reserved and judges nothing yet",
    ));
    gate.check(part);
    gate
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An empty design that declares `busbit_chars`.
    fn design(busbit_chars: &str) -> Design {
        crate::def::parse(&format!(
            "VERSION 5.8 ;\nDIVIDERCHAR \"/\" ;\nBUSBITCHARS {busbit_chars} ;\nDESIGN t ;\nUNITS DISTANCE MICRONS 1000 ;\nEND DESIGN\n"
        ))
        .expect("the design reads")
    }

    #[test]
    fn a_bus_bit_is_read_with_the_bus_bit_characters_of_its_file() {
        let bracketed = design("\"[]\"");
        assert_eq!(bit_name(&bracketed, "d[0]"), "d[0]");
        assert_eq!(
            bit_name(&bracketed, "d<0>"),
            "d<0>",
            "the default pair rewrites nothing"
        );
        assert_eq!(bit_name(&design("\"<>\""), "d<0>"), "d[0]");
        assert_eq!(bit_name(&design("\"{}\""), "u_inv0"), "u_inv0");
        assert_eq!(bit_name(&design("\"{}\""), "q{1}"), "q[1]");
        assert_eq!(bit_name(&design("\"<>\""), "A<4>"), "A[4]");
        assert_eq!(port_of(&bit_name(&design("\"<>\""), "d<3>")), "d");
    }

    #[test]
    fn an_omitted_bus_bit_declaration_is_the_default_pair() {
        let design = crate::def::parse(
            "VERSION 5.8 ;\nDESIGN t ;\nUNITS DISTANCE MICRONS 1000 ;\nEND DESIGN\n",
        )
        .expect("the design reads");
        assert_eq!(design.busbit_chars, ('[', ']'));
        assert_eq!(bit_name(&design, "d<0>"), "d<0>");
    }
}
