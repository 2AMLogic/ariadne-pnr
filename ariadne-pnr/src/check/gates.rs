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
use crate::def::{
    density_fraction, Blockage, BlockagePurpose, BlockageShape, Component, Connection, Design, Net,
    PinRule, Placement, PlacementLimit, Use,
};
use crate::geometry::{Dbu, Orientation};
use std::borrow::Cow;
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

/// The design inputs and the submission, each as it was read or the reason
/// it was not.
pub(crate) struct Sides<'a> {
    pub library: Result<&'a Library, &'a Failure>,
    pub reference: Result<&'a Design, &'a Failure>,
    pub submission: Result<&'a Design, &'a Failure>,
    pub input: Result<&'a Netlist, &'a Failure>,
    pub output: Result<&'a Netlist, &'a Failure>,
    pub technology: Result<&'a crate::lef::Technology, &'a Failure>,
}

/// The part's input `role`, or `None` after recording that it was not read.
pub(crate) fn load<'a, T>(
    part: &mut Part,
    role: &str,
    result: &'a Result<T, &'a Failure>,
) -> Option<&'a T> {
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
    gate.check(blockages(sides, limit));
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

/// The die's vertices in the common scale, as [`outline`] orders them, with
/// the file's own conversion factor.
fn die_shape(design: &Design) -> Option<(Vec<(i128, i128)>, Dbu)> {
    let scale = design.scale?.dbu_per_micron();
    Some((outline(&design.die_area.as_ref()?.points, scale), scale))
}

/// The vertices of a rectangle's two corners or of a polygon in the common
/// scale, started at the least vertex and turned the way that makes its second
/// vertex the lesser of its neighbours.
fn outline(points: &[(Dbu, Dbu)], scale: Dbu) -> Vec<(i128, i128)> {
    let mut points: Vec<(i128, i128)> = points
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
    points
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

/// Every blockage the reference floorplan declares, shape by shape: the
/// submission must declare the same area with the same restriction. A
/// submission may add blockages.
fn blockages(sides: &Sides<'_>, limit: usize) -> Part {
    let mut part = Part::new("blockages", limit);
    let (Some(reference), Some(submission)) = (
        load(&mut part, "reference_def", &sides.reference),
        load(&mut part, "submission_def", &sides.submission),
    ) else {
        return part;
    };
    let found: BTreeSet<_> = blockage_shapes(submission).collect();
    for shape in blockage_shapes(reference) {
        part.count("checked", 1);
        if !covered(&found, &shape) {
            let (restriction, points) = shape;
            part.add(Finding::new(
                Status::Fail,
                "blockage_missing",
                &restriction,
                format!(
                    "the reference holds it at {points:?}, in units of 1/20000 micron, and the submission does not"
                ),
            ));
        }
    }
    part
}

/// Whether `found` holds `shape` or a stricter form of it: a blockage without
/// `EXCEPTPGNET` also keeps out what one with it lets through.
fn covered(
    found: &BTreeSet<(String, Vec<(i128, i128)>)>,
    shape: &(String, Vec<(i128, i128)>),
) -> bool {
    let (restriction, points) = shape;
    found.contains(shape)
        || found.contains(&(restriction.replace(" EXCEPTPGNET", ""), points.clone()))
}

/// Each shape of each blockage of a design: what it restricts, and where in the
/// common scale. `PUSHDOWN` restricts nothing and is left out, and so is how
/// the shapes are grouped into `BLOCKAGES` entries.
fn blockage_shapes(design: &Design) -> impl Iterator<Item = (String, Vec<(i128, i128)>)> + '_ {
    let scale = design.scale.map_or(1, |scale| scale.dbu_per_micron());
    design.blockages.iter().flat_map(move |blockage| {
        let (restriction, shapes): (String, Vec<Vec<(i128, i128)>>) = match blockage {
            Blockage::Layer(blockage) => {
                let mut restriction = format!("LAYER {}", blockage.layer);
                match blockage.purpose {
                    Some(BlockagePurpose::Slots) => restriction.push_str(" SLOTS"),
                    Some(BlockagePurpose::Fills) => restriction.push_str(" FILLS"),
                    None => {}
                }
                if blockage.except_pg_net {
                    restriction.push_str(" EXCEPTPGNET");
                }
                if let Some(component) = &blockage.component {
                    restriction.push_str(&format!(" COMPONENT {component}"));
                }
                match blockage.rule {
                    Some(PinRule::Spacing(value)) => {
                        restriction.push_str(&format!(" SPACING {}", common(value, scale)));
                    }
                    Some(PinRule::DesignRuleWidth(value)) => {
                        restriction.push_str(&format!(" DESIGNRULEWIDTH {}", common(value, scale)));
                    }
                    None => {}
                }
                if let Some(mask) = blockage.mask {
                    restriction.push_str(&format!(" MASK {mask}"));
                }
                let shapes = blockage.shapes.iter().map(|shape| match shape {
                    BlockageShape::Rect(corners) => outline(corners, scale),
                    // A polygon with a rectangle's four corners is not told
                    // apart from the two-corner form.
                    BlockageShape::Polygon(points) => outline(points, scale),
                });
                (restriction, shapes.collect())
            }
            Blockage::Placement(blockage) => {
                let mut restriction = "PLACEMENT".to_owned();
                match &blockage.limit {
                    Some(PlacementLimit::Soft) => restriction.push_str(" SOFT"),
                    Some(PlacementLimit::Partial(text)) => {
                        if let Some(fraction) = density_fraction(text) {
                            let value = fraction * dashu_ratio::RBig::from(100);
                            restriction.push_str(&format!(" PARTIAL {value}"));
                        }
                    }
                    None => {}
                }
                if let Some(component) = &blockage.component {
                    restriction.push_str(&format!(" COMPONENT {component}"));
                }
                let shapes = blockage.rects.iter().map(|rect| outline(rect, scale));
                (restriction, shapes.collect())
            }
        };
        shapes
            .into_iter()
            .map(move |shape| (restriction.clone(), shape))
    })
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
    let mut library = None;
    let mut unknown = Vec::new();
    let wildcard = submission.nets.iter().any(Net::names_every_component);
    if wildcard || submission.nets.iter().any(is_supply) {
        let Some(found) = load(&mut part, "liberty", &sides.library) else {
            return part;
        };
        library = Some(*found);
    }
    if let Some(found) = library.filter(|_| wildcard) {
        unknown.extend(
            submission
                .components
                .iter()
                .filter(|component| found.get(&component.model).is_none()),
        );
    }
    for component in &unknown {
        part.add(Finding::new(
            Status::Unverified,
            "wildcard_cell_unknown",
            &component.name,
            format!(
                "a ( * pin ) connection may stand for this {} and the Liberty files do not describe the cell, so whether it has the pin is unknown",
                component.model
            ),
        ));
    }
    let signals = SignalPins::new(submission, output, library);
    let mut def: BTreeMap<Vec<String>, &Net> = BTreeMap::new();
    for net in &submission.nets {
        if net.names_every_component() && !unknown.is_empty() {
            continue;
        }
        let endpoints = def_endpoints(submission, net, library);
        match def.entry(endpoints.joined) {
            Entry::Vacant(entry) => {
                entry.insert(net);
            }
            // Two nets with the same endpoints compare as one, which would
            // hide a supply that holds signal pins of another net.
            Entry::Occupied(entry) => {
                let supply = is_supply(net) || is_supply(entry.get());
                if supply && entry.key().iter().any(|end| signals.holds(end)) {
                    part.add(Finding::new(
                        Status::Fail,
                        "supply_net_short",
                        &net.name,
                        format!(
                            "the net and {} join the same signal pins and one of them is a supply",
                            entry.get().name
                        ),
                    ));
                }
            }
        }
        for pin in endpoints.unmatched {
            part.add(Finding::new(
                Status::Unverified,
                "wildcard_matches_nothing",
                &net.name,
                format!("the net names ( * {pin} ) and no component of the design has this pin"),
            ));
        }
    }
    let netlist: BTreeSet<Vec<String>> = output.nets().into_values().collect();
    let mut set_aside = 0;
    for (endpoints, net) in &def {
        if netlist.contains(endpoints) {
            continue;
        }
        if is_supply(net) && !endpoints.iter().any(|end| signals.holds(end)) {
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
    if unknown.is_empty() {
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

/// The endpoints that carry a signal: those the netlist connects or ties, and
/// every pin of a component that its Liberty cell declares as a signal pin,
/// which the netlist may leave open.
struct SignalPins<'a> {
    netlist: BTreeSet<String>,
    cells: BTreeMap<&'a str, &'a str>,
    library: Option<&'a Library>,
}

impl<'a> SignalPins<'a> {
    fn new(design: &'a Design, netlist: &Netlist, library: Option<&'a Library>) -> Self {
        let mut connected: BTreeSet<String> = netlist.nets().into_values().flatten().collect();
        connected.extend(netlist.constants().into_iter().map(|(end, _)| end));
        Self {
            netlist: connected,
            cells: design
                .components
                .iter()
                .map(|component| (component.name.as_str(), component.model.as_str()))
                .collect(),
            library,
        }
    }

    fn holds(&self, endpoint: &str) -> bool {
        if self.netlist.contains(endpoint) {
            return true;
        }
        let Some((component, pin)) = endpoint.split_once(' ') else {
            return false;
        };
        let cell = self
            .cells
            .get(component)
            .and_then(|model| self.library?.get(model));
        cell.is_some_and(|cell| {
            cell.pins
                .iter()
                .any(|(name, _)| name == pin || name == port_of(pin))
        })
    }
}

/// The endpoints of a regular DEF net: those it joins, sorted, and the pins
/// of its `( * pin )` connections that no component's Liberty cell declares.
struct DefEndpoints<'a> {
    joined: Vec<String>,
    unmatched: Vec<&'a str>,
}

/// A regular DEF net as the endpoints it joins. A `( * pin )` connection
/// stands for that pin of every component whose Liberty cell declares it and
/// that no net names outright. A pin name is read by the bus bit characters of
/// its file.
fn def_endpoints<'a>(design: &Design, net: &'a Net, library: Option<&Library>) -> DefEndpoints<'a> {
    let declares = |component: &Component, pin: &str| {
        library.is_some_and(|library| {
            library
                .get(&component.model)
                .is_some_and(|cell| cell.pins.iter().any(|(name, _)| name == pin))
        })
    };
    let mut endpoints = DefEndpoints {
        joined: Vec::new(),
        unmatched: Vec::new(),
    };
    for connection in &net.connections {
        if let Some(pin) = connection.wildcard_pin() {
            match design.wildcard_components(pin, declares) {
                Some(found) => endpoints.joined.extend(
                    found
                        .iter()
                        .map(|component| format!("{} {}", component.name, bit_name(design, pin))),
                ),
                None => endpoints.unmatched.push(pin),
            }
            continue;
        }
        endpoints.joined.push(match connection {
            Connection::Component { component, pin } => {
                format!("{component} {}", bit_name(design, pin))
            }
            Connection::Pin(name) => format!("PIN {}", bit_name(design, name)),
        });
    }
    endpoints.joined.sort();
    endpoints.joined.dedup();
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
            let state = library.get(&instance.cell)?.state.as_ref()?;
            (state.kind != "ff").then(|| {
                (
                    instance.name.clone(),
                    format!("{} holds a {}", instance.cell, state.kind),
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
    fn blockages_compare_by_restriction_and_area() {
        let shapes = |units: i64, body: &str| {
            let design = crate::def::parse(&format!(
                "DESIGN d ; UNITS DISTANCE MICRONS {units} ; BLOCKAGES {body} END BLOCKAGES END DESIGN"
            ))
            .expect("the DEF reads");
            super::blockage_shapes(&design).collect::<BTreeSet<_>>()
        };
        let reference = shapes(
            1000,
            "2 ; - PLACEMENT + PARTIAL 50 RECT ( 0 0 ) ( 10 20 ) RECT ( 30 0 ) ( 40 20 ) ;
             - LAYER m + EXCEPTPGNET + SPACING 5 RECT ( 0 0 ) ( 10 10 ) ;",
        );
        // Another scale, corner order, entry grouping and density spelling,
        // `PUSHDOWN` added and `EXCEPTPGNET` dropped.
        let same = shapes(
            2000,
            "3 ; - PLACEMENT + PARTIAL 50.000000 + PUSHDOWN RECT ( 80 40 ) ( 60 0 ) ;
             - PLACEMENT + PARTIAL 50 RECT ( 0 0 ) ( 20 40 ) ;
             - LAYER m + SPACING 10 RECT ( 0 0 ) ( 20 20 ) ;",
        );
        assert!(reference.iter().all(|shape| super::covered(&same, shape)));
        let exact_half = shapes(
            1000,
            "1 ; - PLACEMENT + PARTIAL 50 RECT ( 0 0 ) ( 10 20 ) ;",
        );
        let above_half = shapes(
            1000,
            &format!(
                "1 ; - PLACEMENT + PARTIAL 50.{}1 RECT ( 0 0 ) ( 10 20 ) ;",
                "0".repeat(70)
            ),
        );
        assert!(!super::covered(&above_half, exact_half.first().unwrap()));
        // Adding `EXCEPTPGNET` loosens a blockage.
        let loose = shapes(1000, "1 ; - LAYER m + EXCEPTPGNET RECT ( 0 0 ) ( 1 1 ) ;");
        let strict = shapes(1000, "1 ; - LAYER m RECT ( 0 0 ) ( 1 1 ) ;");
        assert!(!strict.iter().all(|shape| super::covered(&loose, shape)));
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

    #[test]
    fn a_signal_pin_the_netlist_leaves_open_still_holds_a_signal() {
        let design = crate::def::parse(
            "VERSION 5.8 ;\nDESIGN t ;\nUNITS DISTANCE MICRONS 1000 ;\nCOMPONENTS 1 ;\n- u0 BUF ;\nEND COMPONENTS\nEND DESIGN\n",
        )
        .expect("the design reads");
        let library = crate::check::liberty::parse(
            "library (l) { cell (BUF) { pg_pin (VGND) { pg_type : primary_ground; } \
             pin (Y) { direction : output; } bus (D) { direction : input; } } }",
        )
        .expect("the library reads");
        let netlist = Netlist {
            ports: Vec::new(),
            instances: Vec::new(),
        };
        let signals = SignalPins::new(&design, &netlist, Some(&library));
        assert!(signals.holds("u0 Y"));
        assert!(signals.holds("u0 D[1]"));
        assert!(!signals.holds("u0 VGND"));
        assert!(!signals.holds("PIN VGND"));
    }
}
