//! The repair pass: which nets are judged, how each is edited, and what
//! the edited design's model says of each. The documentation of [`super`]
//! states the rules and the policies.
use super::electrical::{wire, Endpoint, EndpointKind, Geometry, Pin, RoutingObjection, Wire};
use super::guidance::{CellDrive, NetRecord, ViolationKind};
use super::slew::{self, Judged, Node, SlewDriver, SlewOptions};
use super::{
    Code, Diagnostic, Edit, Guidance, Items, NetReport, Origin, Outcome, RepairError,
    RepairOptions, Repaired, Report, Standing, ViolationReport,
};
use crate::def::{Component, Connection, Design, Net, NetKind, Placement, Position, Use};
use crate::lef::Technology;
use crate::legalize::{self, Stats};
use crate::metrics::steiner::SteinerError;
use std::collections::{BTreeSet, HashMap, HashSet};

/// Why a net is judged when its wire is not long.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cause {
    /// The record or a violation states a load above the limit.
    Load,
    /// A slew violation names a pin of the net.
    Violation,
    /// The slew model puts a pin of the net above its limit.
    Slew,
}

/// What the pass does with a net.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    /// Choose an edit for it.
    Edit,
    /// Report it as it is.
    List,
    /// Leave it out.
    Skip,
}

/// The edit of one net.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Action {
    /// Component `component` instantiates `to_cell` instead of `from_cell`.
    Upsize {
        component: usize,
        from_cell: String,
        to_cell: String,
    },
    /// The net is split into segments, each driven by the repeater of the
    /// segment before it.
    Split { segments: Vec<Segment> },
}

/// One segment of a split net.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Segment {
    /// The loads of the original net it drives, by endpoint.
    sinks: Vec<usize>,
    /// The repeater that drives the next segment, by index into
    /// [`Plan::repeaters`]; `None` for the last.
    repeater: Option<usize>,
}

/// A repeater the pass inserts.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Repeater {
    /// The instance, and the net it drives.
    name: String,
    net: String,
    cell: String,
    /// Twice the point its input pin is targeted at, in DEF database
    /// units.
    target: (i128, i128),
}

/// The buffer cell every repeater instantiates.
#[derive(Debug, Clone, PartialEq)]
struct Buffer {
    cell: String,
    input: String,
    output: String,
    /// Twice the point of the input pin from the cell's corner, in DEF
    /// database units, oriented `N`.
    input_offset: (i128, i128),
    capacitance: f64,
    limit: f64,
    /// The slew parameters and limits of the cell, with a slew model.
    drive: Option<SlewDriver>,
    input_transition: Option<f64>,
    output_transition: Option<f64>,
}

/// The identity of a pin, which its spelling is not: a port may be spelled
/// like an instance's pin. The instance, `None` for a port, and the name.
type PinId = (Option<String>, String);

fn pin_id(pin: &Pin) -> PinId {
    match pin {
        Pin::Component { instance, pin, .. } => (Some(instance.clone()), pin.clone()),
        Pin::Port(name) => (None, name.clone()),
    }
}

/// What one net of `NETS` is to the pass.
struct NetState<'a> {
    /// The resolved endpoints.
    endpoints: Vec<Endpoint>,
    /// For each endpoint, the connection it belongs to, in `NETS` order.
    connections: Vec<usize>,
    /// Connections that name no placed pin.
    unresolved: usize,
    wildcard: bool,
    /// The one output among the endpoints, when there is exactly one.
    driver: Option<usize>,
    outputs: usize,
    record: Option<&'a NetRecord>,
    /// The violations of the guidance that name a pin of the net.
    violations: Vec<usize>,
    cause: Option<Cause>,
    /// Whether the longest branch breaks the wire limit, where it is known.
    long: Option<bool>,
    action: Option<Action>,
}

impl<'a> NetState<'a> {
    fn empty() -> Self {
        Self {
            endpoints: Vec::new(),
            connections: Vec::new(),
            unresolved: 0,
            wildcard: false,
            driver: None,
            outputs: 0,
            record: None,
            violations: Vec::new(),
            cause: None,
            long: None,
            action: None,
        }
    }
}

/// What the model says of one net, before its name and origin.
#[derive(Debug, Clone, PartialEq)]
struct Measured {
    load_ff: Option<f64>,
    limit_ff: Option<f64>,
    capacitance: Standing,
    max_path_dbu: Option<f64>,
    wire: Standing,
    fanout: usize,
    fanout_standing: Standing,
    /// The Steiner tree of the net, where it could be built.
    tree: Option<Wire>,
}

/// The pass over one design.
pub(super) struct Plan<'a> {
    design: &'a Design,
    guidance: &'a Guidance,
    options: &'a RepairOptions,
    nets: Vec<NetState<'a>>,
    /// The regular nets each pin spelling is a connection of.
    pin_nets: HashMap<String, Vec<usize>>,
    special_pins: HashSet<String>,
    component_names: HashSet<&'a str>,
    net_names: HashSet<&'a str>,
    /// The names given to the repeaters and their nets.
    taken: HashSet<String>,
    repeaters: Vec<Repeater>,
    buffer: Option<Buffer>,
    edits: Items<Edit>,
    diagnostics: Items<Diagnostic>,
    net_reports: Items<NetReport>,
    violation_reports: Items<ViolationReport>,
    /// The origin of each judged net of `NETS`.
    origins: Vec<Option<Origin>>,
    /// The components whose cell was replaced, and the new cell.
    resized: HashMap<usize, String>,
    /// [`Plan::resized`] by instance name.
    resized_names: HashMap<&'a str, String>,
    /// The pin of the design each violation of the guidance names, where
    /// its spelling resolves to exactly one.
    bound: Vec<Option<PinId>>,
    /// The least `max_transition` limit the guidance states on each bound
    /// pin.
    pin_limits: HashMap<PinId, f64>,
}

/// The configured transition limit of a pin.
fn configured_limit(slew: &SlewOptions, pin: &Pin) -> Option<f64> {
    match pin {
        Pin::Component { cell, .. } => slew.configured_limit(Some(cell)),
        Pin::Port(_) => slew.configured_limit(None),
    }
}

/// Where a component sits, when it is placed.
fn position_of(placement: Placement) -> Option<Position> {
    match placement {
        Placement::Placed(at) | Placement::Fixed(at) | Placement::Cover(at) => Some(at),
        Placement::Unplaced => None,
    }
}

/// The load a driver sees and the wire of its net: the sum of the loads'
/// declared capacitances, `None` where one is not declared, plus the wire
/// capacitance per DBU times the Steiner tree length.
fn load(
    endpoints: &[Endpoint],
    driver: usize,
    wire_capacitance: f64,
) -> Result<(Option<f64>, Wire), SteinerError> {
    let points: Vec<_> = endpoints.iter().map(|endpoint| endpoint.position).collect();
    let wire = wire(&points, endpoints[driver].position)?;
    let mut total = Some(0.0);
    for (index, endpoint) in endpoints.iter().enumerate() {
        if index != driver {
            total = total
                .zip(endpoint.capacitance)
                .map(|(sum, value)| sum + value);
        }
    }
    let total = total.map(|sum| sum + wire_capacitance * wire.length_dbu);
    Ok((total, wire))
}

/// The endpoint that drives `endpoints`, when exactly one does.
fn driver_of(endpoints: &[Endpoint]) -> Option<usize> {
    let mut outputs = endpoints
        .iter()
        .enumerate()
        .filter(|(_, endpoint)| endpoint.kind.is_driver());
    let driver = outputs.next()?;
    outputs.next().is_none().then_some(driver.0)
}

/// Measures a net of the edited design whose endpoints are all known: its
/// load against `limit`, its wire against the wire limit and its loads
/// against the fanout limit.
fn measure(
    endpoints: &[Endpoint],
    driver: Option<usize>,
    limit: Option<f64>,
    options: &RepairOptions,
) -> Measured {
    let (load, tree) = match driver {
        Some(driver) => match load(endpoints, driver, options.wire_capacitance_ff_per_dbu) {
            Ok((load, wire)) => (load, Some(wire)),
            Err(_) => (None, None),
        },
        None => (None, None),
    };
    measure_with(endpoints, load, tree, limit, options, true)
}

/// [`measure`] of a net whose load and tree are given, or not: `complete`
/// is false for a net with a `( * pin )` connection, whose loads its
/// endpoints do not all name, and then no limit of loads is judged.
fn measure_with(
    endpoints: &[Endpoint],
    load_ff: Option<f64>,
    tree: Option<Wire>,
    limit: Option<f64>,
    options: &RepairOptions,
    complete: bool,
) -> Measured {
    let fanout = endpoints
        .iter()
        .filter(|endpoint| !endpoint.kind.is_driver())
        .count();
    let fanout_standing = match (options.max_fanout, complete) {
        (Some(max), true) if fanout > max => Standing::Fail,
        (Some(_), true) => Standing::Pass,
        _ => Standing::Unverified,
    };
    Measured {
        load_ff,
        limit_ff: limit,
        capacitance: match (load_ff, limit) {
            (Some(load), Some(limit)) if load <= limit => Standing::Pass,
            (Some(_), Some(_)) => Standing::Fail,
            _ => Standing::Unverified,
        },
        max_path_dbu: tree.map(|tree| tree.longest_path_dbu),
        wire: match (tree, options.max_wire_length_dbu) {
            (Some(tree), Some(threshold)) if tree.longest_path_dbu <= threshold => Standing::Pass,
            (Some(_), Some(_)) => Standing::Fail,
            _ => Standing::Unverified,
        },
        fanout,
        fanout_standing,
        tree,
    }
}

/// The pins an instance is connected by: those a net names outright, and
/// those of `( * pin )` connections, which reach it where its cell declares
/// the pin.
struct Connected {
    named: BTreeSet<String>,
    wildcard: BTreeSet<String>,
}

/// Whether `candidate` can replace the driver cell: the same footprint,
/// the same `SIZE`, every pin the instance connects with the same
/// direction class, and a smaller drive. Otherwise, why not.
fn compatible(
    driver: &CellDrive,
    candidate: &CellDrive,
    connected: &Connected,
    geometry: &Geometry<'_>,
) -> Result<(), &'static str> {
    let (Some(mine), Some(theirs)) = (driver.footprint.as_deref(), candidate.footprint.as_deref())
    else {
        return Err("its footprint is not stated");
    };
    if mine != theirs {
        return Err("its footprint differs");
    }
    if !geometry.declares_cell(&candidate.name) {
        return Err("the LEF library does not declare its macro once");
    }
    let (Some(mine), Some(theirs)) = (geometry.size(&driver.name), geometry.size(&candidate.name))
    else {
        return Err("its SIZE is not stated");
    };
    if mine != theirs {
        return Err("its SIZE differs");
    }
    let pins = |cell: &str| -> BTreeSet<&str> {
        let reached = |pin: &&String| geometry.role(cell, pin).is_some();
        connected
            .named
            .iter()
            .chain(connected.wildcard.iter().filter(reached))
            .map(String::as_str)
            .collect()
    };
    let (mine, theirs) = (pins(&driver.name), pins(&candidate.name));
    for pin in mine.union(&theirs) {
        match (
            geometry.role(&driver.name, pin),
            geometry.role(&candidate.name, pin),
        ) {
            (_, None) => return Err("a pin the instance connects is missing"),
            (None, Some(_)) => return Err("it would gain a connection the driver does not have"),
            (Some(mine), Some(theirs)) if mine != theirs => {
                return Err("a pin the instance connects has another direction")
            }
            _ => {}
        }
    }
    if geometry.supplies(&driver.name) != geometry.supplies(&candidate.name) {
        return Err("its supply pins differ");
    }
    match (driver.drive_ps_per_ff, candidate.drive_ps_per_ff) {
        (Some(mine), Some(theirs)) if theirs < mine => Ok(()),
        (Some(_), Some(_)) => Err("it is not stronger"),
        _ => Err("its drive or the driver's is not stated"),
    }
}

/// Repairs `design` as the documentation of [`super`] describes.
pub(super) fn run(
    design: &Design,
    technology: &Technology,
    guidance: &Guidance,
    options: &RepairOptions,
) -> Result<Repaired, RepairError> {
    options.validate()?;
    legalize::verify(design, technology).map_err(RepairError::Legalize)?;
    if let Some(component) = design
        .components
        .iter()
        .find(|component| component.placement == Placement::Unplaced)
    {
        return Err(RepairError::UnplacedComponent {
            component: component.name.clone(),
        });
    }
    let geometry = Geometry::build(design, technology, options)?;
    let mut plan = Plan::new(design, guidance, options);
    plan.resolve(&geometry);
    plan.decide(&geometry);
    let (edited, targets) = plan.apply();
    let edited_geometry = Geometry::build(&edited, technology, options)?;
    plan.check_connectivity(&edited, &edited_geometry)?;
    let membership = edited
        .region_membership()
        .map_err(|error| RepairError::Legalize(error.into()))?;
    let legalized = geometry.legalize_holding(design, edited, &plan.resized, |edited| {
        legalize::legalize_with(edited, technology, &targets, &membership)
    })?;
    let verification = legalize::verify(&legalized.design, technology)?;
    if !verification.is_legal() {
        return Err(RepairError::Verify(verification));
    }
    let geometry = Geometry::build(&legalized.design, technology, options)?;
    if let Some(component) = plan.shorted_repeater(&geometry, &legalized.design) {
        return Err(RepairError::RoutingShort { component });
    }
    plan.evaluate(&legalized.design, &geometry);
    Ok(Repaired {
        design: legalized.design,
        report: plan.report(design.name.clone(), legalized.stats),
    })
}

impl<'a> Plan<'a> {
    fn new(design: &'a Design, guidance: &'a Guidance, options: &'a RepairOptions) -> Self {
        let nets = design
            .nets
            .iter()
            .map(|net| NetState {
                endpoints: Vec::with_capacity(net.connections.len()),
                connections: Vec::with_capacity(net.connections.len()),
                ..NetState::empty()
            })
            .collect();
        let special_pins = design
            .special_nets
            .iter()
            .flat_map(|net| &net.connections)
            .filter(|connection| connection.wildcard_pin().is_none())
            .map(Geometry::spelling)
            .collect();
        let net_names = design
            .nets
            .iter()
            .chain(&design.special_nets)
            .map(|net| net.name.as_str())
            .collect();
        Self {
            design,
            guidance,
            options,
            nets,
            pin_nets: HashMap::new(),
            special_pins,
            component_names: design
                .components
                .iter()
                .map(|component| component.name.as_str())
                .collect(),
            net_names,
            taken: HashSet::new(),
            repeaters: Vec::new(),
            buffer: None,
            edits: Items::default(),
            diagnostics: Items::default(),
            net_reports: Items::default(),
            violation_reports: Items::default(),
            origins: vec![None; design.nets.len()],
            resized: HashMap::new(),
            resized_names: HashMap::new(),
            bound: vec![None; guidance.violations().len()],
            pin_limits: HashMap::new(),
        }
    }

    fn note(&mut self, code: Code, subject: impl Into<String>, message: impl Into<String>) {
        self.diagnostics.push(Diagnostic {
            code,
            subject: subject.into(),
            message: message.into(),
        });
    }

    /// Matches the guidance to the design: the endpoints of every net, its
    /// driver, its record and the violations that name its pins.
    fn resolve(&mut self, geometry: &Geometry<'_>) {
        let mut matched = vec![false; self.guidance.records().len()];
        for (index, net) in self.design.nets.iter().enumerate() {
            let mut state = std::mem::replace(&mut self.nets[index], NetState::empty());
            for (at, connection) in net.connections.iter().enumerate() {
                if connection.wildcard_pin().is_some() {
                    state.wildcard = true;
                    continue;
                }
                match geometry.endpoint(connection) {
                    Some(endpoint) => {
                        self.pin_nets
                            .entry(endpoint.spelling.clone())
                            .or_default()
                            .push(index);
                        state.endpoints.push(endpoint);
                        state.connections.push(at);
                    }
                    None => {
                        state.unresolved += 1;
                        self.note(
                            Code::UnknownPin,
                            format!("net {}", net.name),
                            format!(
                                "({}): no placed pin of the design",
                                Geometry::spelling(connection)
                            ),
                        );
                    }
                }
            }
            state.driver = driver_of(&state.endpoints);
            state.outputs = state
                .endpoints
                .iter()
                .filter(|endpoint| endpoint.kind.is_driver())
                .count();
            if let Some((at, record)) = self
                .guidance
                .records()
                .iter()
                .enumerate()
                .find(|(_, record)| record.name == net.name)
            {
                matched[at] = true;
                state.record = Some(record);
            }
            if let Some(named) = state.record.and_then(|record| record.driver_pin.as_deref()) {
                let found = state
                    .endpoints
                    .iter()
                    .find(|endpoint| endpoint.spelling == named);
                let unknown = state.wildcard || state.unresolved > 0;
                match found {
                    Some(endpoint) if endpoint.kind.is_driver() => {}
                    Some(_) => self.note(
                        Code::DriverMismatch,
                        format!("net {}", net.name),
                        format!(
                            "the guidance names {named} as the driver, which LEF does not give \
                             as the net's one output"
                        ),
                    ),
                    None if unknown => {}
                    None => self.note(
                        Code::UnknownPin,
                        format!("net {}", net.name),
                        format!("driver_pin {named} names no connection of the net"),
                    ),
                }
            }
            self.nets[index] = state;
        }
        for (record, &found) in self.guidance.records().iter().zip(&matched) {
            if found {
                continue;
            }
            if self.net_names.contains(record.name.as_str()) {
                if record.overloaded() {
                    self.note(
                        Code::SpecialNet,
                        record.name.clone(),
                        "a SPECIALNETS entry is never edited",
                    );
                }
            } else {
                self.note(
                    Code::UnknownNet,
                    record.name.clone(),
                    "no net of the design has this name",
                );
            }
        }
        if self.guidance.truncated() {
            let unlisted = self
                .nets
                .iter()
                .filter(|state| state.record.is_none())
                .count();
            self.note(
                Code::GuidanceTruncated,
                "nets",
                format!(
                    "the guidance leaves net bits out; {unlisted} regular nets have no record \
                     and are judged by their wire and their violations alone"
                ),
            );
        }
        let guidance = self.guidance;
        for (at, violation) in guidance.violations().iter().enumerate() {
            let pin = violation.pin.clone();
            let nets: HashSet<usize> = self
                .pin_nets
                .get(&pin)
                .map(|nets| nets.iter().copied().collect())
                .unwrap_or_default();
            match nets.len() {
                1 => {
                    let index = *nets.iter().next().expect("one net");
                    let mut pins = self.nets[index]
                        .endpoints
                        .iter()
                        .filter(|endpoint| endpoint.spelling == pin)
                        .map(|endpoint| pin_id(&endpoint.pin));
                    let first = pins.next();
                    let bound = first.filter(|first| pins.all(|other| other == *first));
                    let transition = violation.kind == ViolationKind::MaxTransition;
                    if transition && self.options.slew.is_some() && bound.is_none() {
                        self.note(
                            Code::AmbiguousPin,
                            pin,
                            "a port and an instance pin of the net share this spelling",
                        );
                        continue;
                    }
                    if let Some(bound) = bound {
                        if transition {
                            let limit = self
                                .pin_limits
                                .entry(bound.clone())
                                .or_insert(violation.limit);
                            *limit = limit.min(violation.limit);
                        }
                        self.bound[at] = Some(bound);
                    }
                    self.nets[index].violations.push(at);
                }
                0 if self.special_pins.contains(&pin) => self.note(
                    Code::SpecialNet,
                    pin,
                    "the pin is a connection of a SPECIALNETS entry, which is never edited",
                ),
                0 => self.note(
                    Code::UnknownPin,
                    pin,
                    "no connection of the design has this spelling",
                ),
                _ => self.note(
                    Code::AmbiguousPin,
                    pin,
                    "the pin is a connection of several nets",
                ),
            }
        }
    }

    /// The buffer cell every repeater instantiates: the usable cell of
    /// least drive, or why there is none.
    fn find_buffer(&self, geometry: &Geometry<'_>) -> Result<Buffer, String> {
        let candidates = self.guidance.buffers();
        if candidates.is_empty() {
            return Err("the guidance states no buffer cell".to_owned());
        }
        let mut usable: Vec<(Option<f64>, usize, Buffer)> = Vec::new();
        let mut reasons = Vec::new();
        for (index, candidate) in candidates.iter().enumerate() {
            match self.usable(candidate, geometry) {
                Ok(buffer) => usable.push((candidate.drive_ps_per_ff, index, buffer)),
                Err(reason) => reasons.push(format!("{} ({reason})", candidate.name)),
            }
        }
        if usable.is_empty() {
            return Err(reasons.join(", "));
        }
        // The least drive first, a cell without one last, then the order of
        // the guidance.
        usable.sort_by(|a, b| {
            a.0.is_none()
                .cmp(&b.0.is_none())
                .then_with(|| a.0.partial_cmp(&b.0).expect("finite drives"))
                .then(a.1.cmp(&b.1))
        });
        // With a slew model, a cell it can evaluate is preferred.
        let known = usable
            .iter()
            .position(|(_, _, buffer)| buffer.drive.is_some());
        Ok(usable.remove(known.unwrap_or(0)).2)
    }

    /// Whether `candidate` can be a repeater: its macro once in LEF, with
    /// one signal input and one signal output pin, and the capacitance of
    /// the one and the limit of the other declared.
    fn usable(
        &self,
        candidate: &CellDrive,
        geometry: &Geometry<'_>,
    ) -> Result<Buffer, &'static str> {
        let cell = candidate.name.as_str();
        if !geometry.declares_cell(cell) {
            return Err("the LEF library does not declare its macro once");
        }
        if geometry.unconnected_supply(cell).is_some() {
            return Err("a supply pin of a new instance would be unconnected");
        }
        let Some((input, output)) = geometry.buffer_pins(cell) else {
            return Err("it does not have exactly one signal input and one signal output pin");
        };
        let capacitance = self
            .options
            .pin_capacitance_ff
            .get(&(cell.to_owned(), input.to_owned()))
            .copied()
            .ok_or("the capacitance of its input pin is not declared")?;
        let limit = self
            .options
            .max_capacitance_ff
            .get(cell)
            .copied()
            .ok_or("its limit is not declared")?;
        let input_offset = geometry
            .pin_offset(cell, input)
            .ok_or("its input pin has no shape")?;
        let slew = self.options.slew.as_ref();
        let limit_of = slew.and_then(|slew| slew.configured_limit(Some(cell)));
        Ok(Buffer {
            drive: slew.and_then(|slew| slew.cell_drivers.get(cell).copied()),
            input_transition: limit_of,
            output_transition: limit_of,
            cell: cell.to_owned(),
            input: input.to_owned(),
            output: output.to_owned(),
            input_offset,
            capacitance,
            limit,
        })
    }

    /// The transition limit on a pin: the smaller of the configured one and
    /// the guidance's.
    fn transition_limit(&self, slew: &SlewOptions, endpoint: &Endpoint) -> Option<f64> {
        let configured = configured_limit(slew, &endpoint.pin);
        let stated = self.pin_limits.get(&pin_id(&endpoint.pin)).copied();
        match (configured, stated) {
            (Some(configured), Some(stated)) => Some(configured.min(stated)),
            (configured, stated) => configured.or(stated),
        }
    }

    /// The slew estimate of a net's endpoints.
    fn estimate(
        &self,
        slew: &SlewOptions,
        endpoints: &[Endpoint],
        driver: Option<usize>,
        complete: bool,
    ) -> Judged {
        let limits: Vec<Option<f64>> = endpoints
            .iter()
            .map(|endpoint| self.transition_limit(slew, endpoint))
            .collect();
        slew::judge(endpoints, driver, &limits, complete, self.options, slew)
    }

    /// Whether the endpoints of net `index` name every pin of it.
    fn complete(&self, index: usize) -> bool {
        let state = &self.nets[index];
        let name = &self.design.nets[index].name;
        !state.wildcard
            && state.unresolved == 0
            && !self
                .design
                .special_nets
                .iter()
                .any(|special| special.name == *name && !special.connections.is_empty())
    }

    /// The endpoints of net `index` with the cells the pass has replaced.
    fn current(&self, index: usize, geometry: &Geometry<'_>) -> Vec<Endpoint> {
        let mut endpoints = self.nets[index].endpoints.clone();
        for endpoint in &mut endpoints {
            let Pin::Component { instance, .. } = &endpoint.pin else {
                continue;
            };
            if let Some(to_cell) = self.resized_names.get(instance.as_str()) {
                self.replace_cell(endpoint, to_cell, geometry);
            }
        }
        endpoints
    }

    /// Makes `endpoint`, an instance's pin, the pin of `to_cell` where the
    /// instance now sits: its cell, its point and, for a load, what it
    /// loads.
    fn replace_cell(&self, endpoint: &mut Endpoint, to_cell: &str, geometry: &Geometry<'_>) {
        let Pin::Component {
            instance,
            cell,
            pin,
        } = &mut endpoint.pin
        else {
            return;
        };
        to_cell.clone_into(cell);
        if let Some(position) = geometry.pin_position(instance, to_cell, pin) {
            endpoint.position = position;
        }
        if !endpoint.kind.is_driver() {
            endpoint.capacitance = self
                .options
                .pin_capacitance_ff
                .get(&(to_cell.to_owned(), pin.clone()))
                .copied();
        }
    }

    /// Judges net `index`: whether its load, a violation or the slew model
    /// makes it a candidate, and whether its wire is long.
    fn judge(&mut self, index: usize, geometry: &Geometry<'_>) -> Verdict {
        let state = &self.nets[index];
        let overloaded = state.record.is_some_and(NetRecord::overloaded)
            || state
                .violations
                .iter()
                .any(|&at| self.guidance.violations()[at].kind == ViolationKind::MaxCapacitance);
        let estimate = self.options.slew.as_ref().map(|slew| {
            let endpoints = self.current(index, geometry);
            self.estimate(slew, &endpoints, state.driver, self.complete(index))
        });
        let mut listed = false;
        let cause = if overloaded {
            Some(Cause::Load)
        } else if estimate
            .as_ref()
            .is_some_and(|judged| judged.standing == Standing::Fail)
        {
            Some(Cause::Slew)
        } else if !state.violations.is_empty() {
            if estimate
                .as_ref()
                .is_some_and(|judged| judged.standing == Standing::Pass)
            {
                listed = true;
                None
            } else {
                Some(Cause::Violation)
            }
        } else {
            // A net a limit applies to that the model cannot evaluate is
            // reported, so that its absence is not read as a pass.
            if let (Some(judged), Some(slew)) = (&estimate, &self.options.slew) {
                listed = judged.values.is_none()
                    && self.non_digital(index, geometry).is_none()
                    && (state.wildcard || self.design.nets[index].connections.len() > 1)
                    && self.limited(index, slew);
            }
            None
        };
        let mut long = None;
        let points: Vec<_> = state
            .endpoints
            .iter()
            .map(|endpoint| endpoint.position)
            .collect();
        if let (Some(threshold), Some(driver)) = (self.options.max_wire_length_dbu, state.driver) {
            if state.unresolved == 0 {
                if let Ok(wire) = wire(&points, state.endpoints[driver].position) {
                    long = Some(wire.longest_path_dbu > threshold);
                }
            }
        }
        self.nets[index].cause = cause;
        self.nets[index].long = long;
        if cause.is_some() || long == Some(true) {
            Verdict::Edit
        } else if listed {
            Verdict::List
        } else {
            Verdict::Skip
        }
    }

    /// Whether a transition limit applies to a pin of net `index`, placed
    /// or not.
    fn limited(&self, index: usize, slew: &SlewOptions) -> bool {
        let placed = self.nets[index]
            .endpoints
            .iter()
            .any(|endpoint| self.transition_limit(slew, endpoint).is_some());
        placed
            || self.design.nets[index]
                .connections
                .iter()
                .any(|connection| match connection {
                    Connection::Component { component, .. } => {
                        self.design.components.iter().any(|entry| {
                            entry.name == *component
                                && slew.configured_limit(Some(&entry.model)).is_some()
                        })
                    }
                    Connection::Pin(_) => slew.configured_limit(None).is_some(),
                })
    }

    /// Chooses the edit of each judged net, in `NETS` order.
    fn decide(&mut self, geometry: &Geometry<'_>) {
        let buffer = self.find_buffer(geometry);
        self.buffer = buffer.clone().ok();
        for index in 0..self.nets.len() {
            let verdict = self.judge(index, geometry);
            if verdict == Verdict::Skip {
                continue;
            }
            self.origins[index] = Some(Origin::Untouched);
            if verdict == Verdict::List {
                continue;
            }
            let name = format!("net {}", self.design.nets[index].name);
            let state = &self.nets[index];
            if state.wildcard {
                self.note(
                    Code::WildcardConnection,
                    name,
                    "a ( * pin ) connection may stand for any number of pins; the net is not edited",
                );
                continue;
            }
            if !self.design.nets[index].routes.is_empty() {
                self.note(
                    Code::RoutedNet,
                    name,
                    "the net carries wiring, which an edit would leave stale; the net is not edited",
                );
                continue;
            }
            let physical = &self.design.nets[index].name;
            let special: Vec<_> = self
                .design
                .special_nets
                .iter()
                .filter(|net| net.name == *physical)
                .collect();
            if !special.is_empty() {
                let (code, message) = if special.iter().any(|net| !net.routes.is_empty()) {
                    (
                        Code::RoutedNet,
                        "a SPECIALNETS entry of the net carries wiring; the net is not edited",
                    )
                } else {
                    (
                        Code::SpecialNet,
                        "the net is also a SPECIALNETS entry; the net is not edited",
                    )
                };
                self.note(code, name, message);
                continue;
            }
            if state.unresolved > 0 {
                continue;
            }
            let Some(driver) = state.driver else {
                let several = state.outputs > 1;
                self.note(
                    if several {
                        Code::TwoDrivers
                    } else {
                        Code::NoDriver
                    },
                    name,
                    if several {
                        "the net has several output pins and is not edited"
                    } else {
                        "the net has no output pin to split it from"
                    },
                );
                continue;
            };
            if let Some(why) = self.non_digital(index, geometry) {
                self.note(Code::NonDigitalNet, name, why);
                continue;
            }
            let long = state.long == Some(true);
            // With a slew model, what the net is now says what a
            // replacement must hold.
            let standing = self.options.slew.as_ref().map(|slew| {
                self.estimate(
                    slew,
                    &self.current(index, geometry),
                    Some(driver),
                    self.complete(index),
                )
                .standing
            });
            // With the model, a candidate is judged by its own data, whether
            // or not the driver it replaces has any.
            let by_slew = standing.is_some();
            let overloaded = state.cause == Some(Cause::Load);
            let (upsize, why) = if long {
                (None, None)
            } else {
                self.try_upsize(index, driver, geometry, standing)
            };
            let action = match upsize {
                Some(action) => Some(action),
                None => {
                    let objection = state.endpoints.iter().find_map(Endpoint::split_objection);
                    let action = match (objection, &buffer) {
                        (Some(reason), _) => {
                            self.note(Code::UndirectedPin, name.clone(), reason);
                            None
                        }
                        (None, Ok(buffer)) => {
                            let slow = standing == Some(Standing::Fail);
                            self.split(index, driver, buffer, geometry, slow)
                        }
                        (None, Err(defect)) => {
                            self.note(
                                Code::NoRepeater,
                                name.clone(),
                                format!("no buffer cell can be a repeater: {defect}"),
                            );
                            None
                        }
                    };
                    // An overload is still cured when no edit cures the
                    // slew as well.
                    let action = action.or_else(|| {
                        (by_slew && overloaded && !long)
                            .then(|| self.try_upsize(index, driver, geometry, None).0)
                            .flatten()
                    });
                    if action.is_none() {
                        if let Some(why) = why {
                            self.note(Code::NoCandidate, name, why);
                        }
                    }
                    action
                }
            };
            if let Some(action) = action {
                self.commit(index, action);
            }
        }
    }

    /// Why net `index` is not one a digital buffer or cell swap may touch:
    /// its own `USE`, or that of a port or a LEF pin on it.
    fn non_digital(&self, index: usize, geometry: &Geometry<'_>) -> Option<String> {
        let net = &self.design.nets[index];
        if let Some(purpose) = net.purpose.filter(|&purpose| !is_digital(purpose)) {
            return Some(format!(
                "the net declares USE {}; it is not edited",
                purpose.keyword()
            ));
        }
        net.connections
            .iter()
            .find_map(|connection| geometry.non_digital_use(connection))
            .map(|purpose| {
                format!("a terminal of the net declares USE {purpose}; it is not edited")
            })
    }

    /// Whether a stronger cell can replace the driver of net `index`, and
    /// otherwise why not: `None` for a driver that is a port.
    fn try_upsize(
        &self,
        index: usize,
        driver: usize,
        geometry: &Geometry<'_>,
        standing: Option<Standing>,
    ) -> (Option<Action>, Option<String>) {
        let state = &self.nets[index];
        let Pin::Component { instance, cell, .. } = &state.endpoints[driver].pin else {
            return (None, None);
        };
        let Some(component) = self
            .design
            .components
            .iter()
            .position(|component| component.name == *instance)
        else {
            return (None, None);
        };
        if geometry.wired_components().contains(instance.as_str()) {
            return (
                None,
                Some(format!(
                    "{instance} has a pin on a wired net, which a replacement would leave stale"
                )),
            );
        }
        // A new cell drives and loads every net of the instance.
        let analog = self.design.nets.iter().enumerate().find(|(index, net)| {
            net.connections.iter().any(|connection| {
                matches!(connection, Connection::Component { component, .. } if component == instance)
            }) && self.non_digital(*index, geometry).is_some()
        });
        if let Some((_, net)) = analog {
            return (
                None,
                Some(format!(
                    "{instance} is also on net {}, which is not a digital signal",
                    net.name
                )),
            );
        }
        let groups: Vec<&Vec<CellDrive>> = self
            .guidance
            .groups()
            .iter()
            .filter(|group| group.iter().any(|candidate| candidate.name == *cell))
            .collect();
        let [group] = groups.as_slice() else {
            return (
                None,
                Some(if groups.is_empty() {
                    format!("no cell group of the guidance holds {cell}")
                } else {
                    format!("more than one cell group holds {cell}")
                }),
            );
        };
        let driver_cell = group
            .iter()
            .find(|candidate| candidate.name == *cell)
            .expect("the group was chosen for the driver's cell");
        if self.resized.contains_key(&component) {
            return (
                None,
                Some(format!("{instance} is already replaced for another net")),
            );
        }
        let mut connected = Connected {
            named: BTreeSet::new(),
            wildcard: BTreeSet::new(),
        };
        let records = self.design.nets.iter().chain(&self.design.special_nets);
        for connection in records.flat_map(|net| &net.connections) {
            if let Some(pin) = connection.wildcard_pin() {
                connected.wildcard.insert(pin.to_owned());
            } else if let Connection::Component {
                component: owner,
                pin,
            } = connection
            {
                if owner == instance {
                    connected.named.insert(pin.clone());
                }
            }
        }
        let position = position_of(self.design.components[component].placement);
        let load = load(
            &state.endpoints,
            driver,
            self.options.wire_capacitance_ff_per_dbu,
        )
        .ok()
        .and_then(|(load, _)| load);
        let mut stronger: Vec<&CellDrive> = Vec::new();
        let mut reasons: Vec<String> = Vec::new();
        for candidate in group.iter() {
            if candidate.name == driver_cell.name {
                continue;
            }
            let fit = compatible(driver_cell, candidate, &connected, geometry).and_then(|()| {
                let objection = position.and_then(|at| {
                    geometry.routing_objection(instance, Some((cell, at)), (&candidate.name, at))
                });
                match objection {
                    None => Ok(()),
                    Some(RoutingObjection::LosesSupply) => {
                        Err("its supply pins would lose routed wiring")
                    }
                    Some(RoutingObjection::Short) => {
                        Err("its metal would touch routed wiring of another net")
                    }
                }
            });
            match fit {
                Ok(()) => stronger.push(candidate),
                Err(reason) => reasons.push(format!("{} ({reason})", candidate.name)),
            }
        }
        // The weakest stronger compatible cell whose declared limit holds
        // the load; without any declared limit among them, the weakest.
        // `standing` is the slew model's of the net as it is, or `None`
        // when the choice does not ask the model.
        let slew = standing.and(self.options.slew.as_ref());
        let judge = |candidate: &CellDrive| {
            slew.map(|slew| {
                let mut endpoints = self.current(index, geometry);
                for endpoint in &mut endpoints {
                    if matches!(&endpoint.pin, Pin::Component { instance: owner, .. } if owner == instance)
                    {
                        self.replace_cell(endpoint, &candidate.name, geometry);
                    }
                }
                self.estimate(slew, &endpoints, Some(driver), true).standing
            })
        };
        // Only a net the model can say nothing of, before or after any
        // swap, is left to the capacitance limits alone.
        let blind = standing == Some(Standing::Unverified)
            && stronger
                .iter()
                .all(|candidate| judge(candidate) == Some(Standing::Unverified));
        let holds_slew = |candidate: &CellDrive| {
            blind || judge(candidate).is_none_or(|found| found == Standing::Pass)
        };
        let fits = stronger.iter().find(|candidate| {
            self.options
                .max_capacitance_ff
                .get(&candidate.name)
                .is_some_and(|limit| load.is_none_or(|load| load <= *limit))
                && holds_slew(candidate)
        });
        let any_limit = stronger.iter().any(|candidate| {
            self.options
                .max_capacitance_ff
                .contains_key(&candidate.name)
        });
        let chosen = fits.or_else(|| {
            let unlimited = stronger.iter().find(|candidate| holds_slew(candidate));
            unlimited.filter(|_| !any_limit)
        });
        let Some(candidate) = chosen else {
            let why = if stronger.is_empty() {
                if reasons.is_empty() {
                    format!("no cell of its group is stronger than {cell}")
                } else {
                    format!(
                        "no stronger compatible cell in its group: {}",
                        reasons.join(", ")
                    )
                }
            } else if slew.is_some() {
                "no stronger compatible cell holds the capacitance and transition limits".to_owned()
            } else {
                "no stronger compatible cell has a declared limit that holds the recomputed load"
                    .to_owned()
            };
            return (None, Some(why));
        };
        (
            Some(Action::Upsize {
                component,
                from_cell: cell.clone(),
                to_cell: candidate.name.clone(),
            }),
            None,
        )
    }

    /// The limit the unchanged driver of net `index` is judged against: the
    /// record's, then a capacitance violation's, then the declared limit of
    /// its cell.
    fn driver_limit(&self, index: usize, driver: &Endpoint) -> Option<f64> {
        let state = &self.nets[index];
        let cell = match &driver.pin {
            Pin::Component { cell, .. } => Some(cell.clone()),
            Pin::Port(_) => None,
        };
        let from_record = state.record.and_then(|record| record.max_cap_limit_ff);
        let from_violation = state
            .violations
            .iter()
            .map(|&at| &self.guidance.violations()[at])
            .find(|violation| violation.kind == ViolationKind::MaxCapacitance)
            .map(|violation| violation.limit);
        from_record
            .or(from_violation)
            .or_else(|| cell.and_then(|cell| self.options.max_capacitance_ff.get(&cell).copied()))
    }

    /// The limit a net's driver is judged against after the repair. A
    /// replaced instance is judged by its new cell's declared limit alone,
    /// on every output: the record's described the cell it replaced.
    /// `inserted` names the cell of the repeater that drives an inserted net.
    fn limit_after(
        &self,
        index: Option<usize>,
        driver: &Endpoint,
        inserted: Option<&str>,
    ) -> Option<f64> {
        let declared = |cell: &str| self.options.max_capacitance_ff.get(cell).copied();
        let replaced = |instance: &str| {
            self.resized
                .iter()
                .find(|(&component, _)| self.design.components[component].name == instance)
                .map(|(_, cell)| cell.as_str())
        };
        if let Pin::Component { instance, .. } = &driver.pin {
            if let Some(cell) = replaced(instance) {
                return declared(cell);
            }
        }
        match (index, &driver.pin) {
            (Some(index), _) => self.driver_limit(index, driver),
            (None, Pin::Component { cell, .. }) => declared(cell),
            (None, Pin::Port(_)) => inserted.and_then(declared),
        }
    }

    /// Splits net `index` with repeaters, as the documentation describes, or
    /// `None` with a diagnostic when the guidance and the options do not
    /// say where.
    fn split(
        &mut self,
        index: usize,
        driver: usize,
        buffer: &Buffer,
        geometry: &Geometry<'_>,
        slow: bool,
    ) -> Option<Action> {
        // Without the model, a split is planned on the net as the design
        // states it, whatever the pass has replaced before it.
        let endpoints = &match self.options.slew {
            Some(_) => self.current(index, geometry),
            None => self.nets[index].endpoints.clone(),
        };
        let driver_limit = self.limit_after(Some(index), &endpoints[driver], None);
        let threshold = self.options.max_wire_length_dbu;
        let name = format!("net {}", self.design.nets[index].name);
        let mut sinks: Vec<usize> = (0..endpoints.len()).filter(|&at| at != driver).collect();
        if sinks.is_empty() {
            self.note(
                Code::InsufficientData,
                name,
                "the net has no load to split it into",
            );
            return None;
        }
        if driver_limit.is_none() && threshold.is_none() && !slow {
            self.note(
                Code::InsufficientData,
                name,
                "neither the driver's limit nor the wire limit states where to split the net",
            );
            return None;
        }
        sinks.sort_by(|&a, &b| {
            (endpoints[a].position, &endpoints[a].spelling)
                .cmp(&(endpoints[b].position, &endpoints[b].spelling))
        });
        // Where every endpoint is and what it loads, owned: the pass takes
        // names meanwhile.
        let positions: Vec<(i128, i128)> =
            endpoints.iter().map(|endpoint| endpoint.position).collect();
        let capacitances: Vec<Option<f64>> = endpoints
            .iter()
            .map(|endpoint| endpoint.capacitance)
            .collect();
        // The pins of the net as the slew model reads them, and the driver
        // and the repeater as it drives a stage.
        let options = self.options;
        let slew = options.slew.as_ref();
        let nodes: Vec<Node> = endpoints
            .iter()
            .map(|endpoint| Node {
                position: endpoint.position,
                capacitance: endpoint.capacitance,
                limit: slew.and_then(|slew| self.transition_limit(slew, endpoint)),
            })
            .collect();
        let repeater_input = |position| Node {
            position,
            capacitance: Some(buffer.capacitance),
            limit: buffer.input_transition,
        };
        let too_slow = |drive: Option<SlewDriver>, stage: &[Node]| {
            slew.is_some_and(|slew| slew::breaks(stage, drive, options, slew))
        };
        let mut root = nodes[driver];
        let mut drive = slew.and_then(|slew| slew.driver(&endpoints[driver].pin));
        let repeater_output = |position| Node {
            position,
            capacitance: None,
            limit: buffer.output_transition,
        };
        let fanout = self.options.max_fanout;
        let wire_capacitance = self.options.wire_capacitance_ff_per_dbu;
        // Halfway between two points, in twice DEF database units.
        let midway = |a: (i128, i128), b: (i128, i128)| ((a.0 + b.0) / 2, (a.1 + b.1) / 2);
        let mut segments: Vec<Segment> = Vec::new();
        let mut at = 0;
        // The driver of the segment being grown: where its output is taken
        // to be, and its limit.
        let (mut position, mut limit) = (positions[driver], driver_limit);
        // A first load the driver cannot reach within its limits gets a
        // repeater of its own halfway, ahead of any segment with a load.
        let first = positions[sinks[0]];
        let halfway = midway(position, first);
        if let (Ok(direct), Ok(half)) = (
            wire(&[position, first], position),
            wire(&[position, halfway], position),
        ) {
            let over_long = threshold.is_some_and(|threshold| direct.longest_path_dbu > threshold);
            let over_load = matches!((limit, capacitances[sinks[0]]), (Some(limit), Some(load))
                if load + wire_capacitance * direct.length_dbu > limit
                    && buffer.capacitance + wire_capacitance * half.length_dbu <= limit);
            let over_slew = too_slow(drive, &[root, nodes[sinks[0]]])
                && !too_slow(drive, &[root, repeater_input(halfway)]);
            if over_long || over_load || over_slew {
                segments.push(Segment {
                    sinks: Vec::new(),
                    repeater: Some(self.add_repeater(index, buffer, halfway)),
                });
                position = halfway;
                limit = Some(buffer.limit);
                (root, drive) = (repeater_output(halfway), buffer.drive);
            }
        }
        while at < sinks.len() {
            let mut segment = Segment {
                sinks: vec![sinks[at]],
                repeater: None,
            };
            at += 1;
            while at < sinks.len() {
                let last = at + 1 == sinks.len();
                if let Some(max) = fanout {
                    if segment.sinks.len() + 1 + usize::from(!last) > max {
                        break;
                    }
                }
                // The segment with this load, closed by a repeater halfway
                // between it and the next load.
                let mut points = vec![position];
                let mut capacitance = Some(0.0);
                for sink in segment.sinks.iter().copied().chain(Some(sinks[at])) {
                    points.push(positions[sink]);
                    capacitance = capacitance
                        .zip(capacitances[sink])
                        .map(|(sum, value)| sum + value);
                }
                if !last {
                    points.push(midway(positions[sinks[at]], positions[sinks[at + 1]]));
                    capacitance = capacitance.map(|sum| sum + buffer.capacitance);
                }
                let Ok(wire) = wire(&points, position) else {
                    break;
                };
                let over_load = matches!((limit, capacitance), (Some(limit), Some(capacitance))
                    if capacitance + wire_capacitance * wire.length_dbu > limit);
                let over_long =
                    threshold.is_some_and(|threshold| wire.longest_path_dbu > threshold);
                let mut stage = vec![root];
                stage.extend(
                    segment
                        .sinks
                        .iter()
                        .chain(Some(&sinks[at]))
                        .map(|&sink| nodes[sink]),
                );
                if !last {
                    stage.push(repeater_input(points[points.len() - 1]));
                }
                if over_load || over_long || too_slow(drive, &stage) {
                    break;
                }
                segment.sinks.push(sinks[at]);
                at += 1;
            }
            if at < sinks.len() {
                // Halfway from the last load of this segment to the first
                // load of the next.
                let from = *segment.sinks.last().expect("a segment has a load");
                let target = midway(positions[from], positions[sinks[at]]);
                segment.repeater = Some(self.add_repeater(index, buffer, target));
                position = target;
                limit = Some(buffer.limit);
                (root, drive) = (repeater_output(target), buffer.drive);
            }
            segments.push(segment);
        }
        segments
            .iter()
            .any(|segment| segment.repeater.is_some())
            .then_some(Action::Split { segments })
    }

    /// Plans a repeater of net `index` at `target`, and returns its index
    /// into [`Plan::repeaters`].
    fn add_repeater(&mut self, index: usize, buffer: &Buffer, target: (i128, i128)) -> usize {
        let (name, net) = self.fresh_names(&self.design.nets[index].name);
        self.repeaters.push(Repeater {
            name,
            net,
            cell: buffer.cell.clone(),
            target,
        });
        self.repeaters.len() - 1
    }

    /// The names of a repeater and of the net it drives, which no
    /// component and no net of the design or of this pass has: `base_rep1`
    /// and `base_rep1_out`, `base_rep2` and `base_rep2_out`, ... A net
    /// never takes an instance's name, which a netlist reader refuses.
    fn fresh_names(&mut self, base: &str) -> (String, String) {
        let free = |name: &str| {
            !self.component_names.contains(name)
                && !self.net_names.contains(name)
                && !self.taken.contains(name)
        };
        let mut count = 1;
        loop {
            let (name, net) = (
                format!("{base}_rep{count}"),
                format!("{base}_rep{count}_out"),
            );
            if free(&name) && free(&net) {
                self.taken.insert(name.clone());
                self.taken.insert(net.clone());
                return (name, net);
            }
            count += 1;
        }
    }

    /// Records the edit of net `index`.
    fn commit(&mut self, index: usize, action: Action) {
        let net = self.design.nets[index].name.clone();
        match &action {
            Action::Upsize {
                component,
                from_cell,
                to_cell,
            } => {
                self.edits.push(Edit::Upsizing {
                    component: self.design.components[*component].name.clone(),
                    from_cell: from_cell.clone(),
                    to_cell: to_cell.clone(),
                    net: net.clone(),
                });
                self.resized.insert(*component, to_cell.clone());
                let name = self.design.components[*component].name.as_str();
                self.resized_names.insert(name, to_cell.clone());
                self.origins[index] = Some(Origin::Resized);
            }
            Action::Split { segments } => {
                self.origins[index] = Some(Origin::Split);
                for repeater in segments.iter().filter_map(|segment| segment.repeater) {
                    let repeater = &self.repeaters[repeater];
                    self.edits.push(Edit::Repeater {
                        component: repeater.name.clone(),
                        cell: repeater.cell.clone(),
                        from_net: net.clone(),
                        net: repeater.net.clone(),
                    });
                }
            }
        }
        self.nets[index].action = Some(action);
    }

    /// The edited design before legalization, and the target of each
    /// repeater.
    fn apply(&self) -> (Design, HashMap<String, (f64, f64)>) {
        let mut design = self.design.clone();
        let mut targets = HashMap::new();
        for (component, to_cell) in &self.resized {
            design.components[*component].model = to_cell.clone();
        }
        for (index, state) in self.nets.iter().enumerate() {
            let Some(Action::Split { segments }) = &state.action else {
                continue;
            };
            let buffer = self.buffer.as_ref().expect("a split needs a buffer");
            let driver = state.driver.expect("a split net has a driver");
            let original = &self.design.nets[index];
            // The endpoint of each connection of the net.
            let mut endpoint_of = vec![None; original.connections.len()];
            for (endpoint, (_, &at)) in state.endpoints.iter().zip(&state.connections).enumerate() {
                endpoint_of[at] = Some(endpoint);
            }
            // The connection of each endpoint of the net.
            let connection_of =
                |endpoint: usize| original.connections[state.connections[endpoint]].clone();
            let first: HashSet<usize> = segments[0].sinks.iter().copied().collect();
            let mut connections: Vec<Connection> = (0..original.connections.len())
                .filter_map(|at| endpoint_of[at])
                .filter(|&endpoint| endpoint == driver || first.contains(&endpoint))
                .map(connection_of)
                .collect();
            // The original net keeps its driver, its first segment and the
            // input of the repeater after it.
            if let Some(repeater) = segments[0].repeater.map(|at| &self.repeaters[at]) {
                connections.push(Connection::Component {
                    component: repeater.name.clone(),
                    pin: buffer.input.clone(),
                });
            }
            design.nets[index].connections = connections;
            // Each later segment is the net of the repeater that drives it,
            // with the input of the repeater after it, and that repeater
            // sits at the first load of the segment it drives.
            for (before, current) in segments.iter().zip(&segments[1..]) {
                let repeater = &self.repeaters[before
                    .repeater
                    .expect("every segment but the last has a repeater")];
                let mut wires = vec![Connection::Component {
                    component: repeater.name.clone(),
                    pin: buffer.output.clone(),
                }];
                wires.extend(current.sinks.iter().map(|&sink| connection_of(sink)));
                if let Some(after) = current.repeater.map(|at| &self.repeaters[at]) {
                    wires.push(Connection::Component {
                        component: after.name.clone(),
                        pin: buffer.input.clone(),
                    });
                }
                for connection in &wires {
                    if let Connection::Pin(moved) = connection {
                        for port in design.pins.iter_mut().filter(|port| port.name == *moved) {
                            port.net = repeater.net.clone();
                        }
                    }
                }
                if !design.net_order.is_empty() {
                    design.net_order.push(NetKind::Regular);
                }
                design.nets.push(Net {
                    name: repeater.net.clone(),
                    connections: wires,
                    purpose: original.purpose,
                    non_default_rule: original.non_default_rule.clone(),
                    routes: Vec::new(),
                });
                // The repeater's input lands halfway between the segments.
                let target = (
                    (repeater.target.0 - buffer.input_offset.0) as f64 / 2.0,
                    (repeater.target.1 - buffer.input_offset.1) as f64 / 2.0,
                );
                design.components.push(Component {
                    name: repeater.name.clone(),
                    model: repeater.cell.clone(),
                    placement: Placement::Unplaced,
                    options: Default::default(),
                });
                targets.insert(repeater.name.clone(), target);
            }
        }
        (design, targets)
    }

    /// The first inserted repeater whose placement in `legalized` touches
    /// routed wiring of a net it is not on.
    fn shorted_repeater(&self, geometry: &Geometry<'_>, legalized: &Design) -> Option<String> {
        self.repeaters.iter().find_map(|repeater| {
            let component = legalized
                .components
                .iter()
                .find(|component| component.name == repeater.name)?;
            let at = position_of(component.placement)?;
            geometry
                .shorts(&component.name, &component.model, at)
                .then(|| component.name.clone())
        })
    }

    /// Whether every load of each split net is still driven by its driver
    /// through the repeaters, and no net of the chain has two drivers.
    fn check_connectivity(
        &self,
        edited: &Design,
        geometry: &Geometry<'_>,
    ) -> Result<(), RepairError> {
        let inserted: HashMap<&str, &str> = self
            .repeaters
            .iter()
            .map(|repeater| (repeater.name.as_str(), repeater.net.as_str()))
            .collect();
        for (index, state) in self.nets.iter().enumerate() {
            if !matches!(state.action, Some(Action::Split { .. })) {
                continue;
            }
            let name = self.design.nets[index].name.clone();
            let broken = move || RepairError::Connectivity { net: name.clone() };
            let driver = &state.endpoints[state.driver.expect("a split net has a driver")].spelling;
            let mut expected: Vec<String> = self.design.nets[index]
                .connections
                .iter()
                .filter(|connection| {
                    connection.wildcard_pin().is_none() && Geometry::spelling(connection) != *driver
                })
                .map(Geometry::spelling)
                .collect();
            let mut reached: Vec<String> = Vec::new();
            let mut queue = vec![self.design.nets[index].name.clone()];
            let mut visited = HashSet::new();
            while let Some(name) = queue.pop() {
                if !visited.insert(name.clone()) {
                    return Err(broken());
                }
                let Some(net) = edited.nets.iter().find(|net| net.name == name) else {
                    return Err(broken());
                };
                let mut outputs = 0;
                for connection in &net.connections {
                    if geometry
                        .endpoint_kind(connection)
                        .is_some_and(EndpointKind::is_driver)
                    {
                        outputs += 1;
                        continue;
                    }
                    match connection {
                        Connection::Component { component, .. }
                            if inserted.contains_key(component.as_str()) =>
                        {
                            queue.push(inserted[component.as_str()].to_owned());
                        }
                        _ => reached.push(Geometry::spelling(connection)),
                    }
                }
                if outputs != 1 {
                    return Err(broken());
                }
            }
            expected.sort();
            reached.sort();
            if reached != expected {
                return Err(broken());
            }
        }
        Ok(())
    }

    /// Records what is wrong with a measured net: a broken limit, or a load
    /// the model cannot judge where `asked` says the pass was asked to.
    fn diagnose(
        &mut self,
        measured: &Measured,
        endpoints: &[Endpoint],
        name: &str,
        asked: bool,
        special: Option<(Code, String)>,
    ) {
        if measured.capacitance == Standing::Fail {
            self.note(
                Code::CapacitanceRemaining,
                name,
                format!(
                    "the recomputed load {:.3} fF breaks the limit {:.3} fF",
                    measured.load_ff.unwrap_or_default(),
                    measured.limit_ff.unwrap_or_default()
                ),
            );
        } else if measured.capacitance == Standing::Unverified && asked {
            let (code, message) = special.unwrap_or_else(|| {
                let undeclared = endpoints
                    .iter()
                    .filter(|endpoint| !endpoint.kind.is_driver() && endpoint.capacitance.is_none())
                    .map(|endpoint| endpoint.spelling.clone())
                    .next();
                match undeclared {
                    Some(pin) => (
                        Code::CapacitanceUnverified,
                        format!("the capacitance of {pin} is not declared"),
                    ),
                    None if measured.limit_ff.is_none() => (
                        Code::CapacitanceUnverified,
                        "no limit is declared for the net's driver".to_owned(),
                    ),
                    None if measured.tree.is_none() => (
                        Code::Overflow,
                        "the wire of the net leaves the range the Steiner estimate takes"
                            .to_owned(),
                    ),
                    None => unreachable!("a load and a limit are judged"),
                }
            });
            self.note(code, name, message);
        }
        if measured.wire == Standing::Fail {
            self.note(
                Code::WireRemaining,
                name,
                format!(
                    "the longest branch {:.1} DBU breaks the wire limit {:.1} DBU",
                    measured.max_path_dbu.unwrap_or_default(),
                    self.options.max_wire_length_dbu.unwrap_or_default()
                ),
            );
        }
        if measured.fanout_standing == Standing::Fail {
            self.note(
                Code::FanoutExceeded,
                name,
                format!(
                    "the net has {} loads, more than the fanout limit {}",
                    measured.fanout,
                    self.options.max_fanout.unwrap_or_default()
                ),
            );
        }
    }

    /// The slew estimate of a net of the edited design, with its diagnostic
    /// and the checks of its pins recorded in `checks`.
    fn evaluate_slew(
        &mut self,
        endpoints: &[Endpoint],
        complete: bool,
        name: &str,
        checks: &mut HashMap<PinId, (f64, Option<f64>)>,
    ) -> Option<Judged> {
        let slew = self.options.slew.as_ref()?;
        let judged = self.estimate(slew, endpoints, driver_of(endpoints), complete);
        for (endpoint, &value) in endpoints.iter().zip(judged.values.iter().flatten()) {
            let configured = configured_limit(slew, &endpoint.pin);
            checks.insert(pin_id(&endpoint.pin), (value, configured));
        }
        if let Some(critical) = &judged.estimate.critical {
            if judged.standing == Standing::Fail {
                self.note(
                    Code::SlewRemaining,
                    name,
                    format!(
                        "the modeled transition {:.3} ps at {} breaks the limit {:.3} ps",
                        critical.slew_ps, critical.pin, critical.limit_ps
                    ),
                );
            }
        }
        if let Some(why) = &judged.why {
            self.note(Code::SlewUnverified, name, why.clone());
        }
        Some(judged)
    }

    /// Measures every judged net and every inserted net of the legalized
    /// design, and settles the violations of the guidance.
    fn evaluate(&mut self, design: &Design, geometry: &Geometry<'_>) {
        let resized: HashSet<&str> = self
            .resized
            .keys()
            .map(|&component| self.design.components[component].name.as_str())
            .collect();
        for (index, state) in self.nets.iter().enumerate() {
            let load_resized = state.endpoints.iter().any(|endpoint| match &endpoint.pin {
                Pin::Component { instance, .. } => resized.contains(instance.as_str()),
                Pin::Port(_) => false,
            });
            if self.origins[index].is_none() && load_resized {
                self.origins[index] = Some(Origin::LoadResized);
            }
        }
        // A net of an instance legalization moved or turned has another wire.
        let displaced: HashSet<&str> = self
            .design
            .components
            .iter()
            .zip(&design.components)
            .filter(|(before, after)| position_of(before.placement) != position_of(after.placement))
            .map(|(before, _)| before.name.as_str())
            .collect();
        for (index, state) in self.nets.iter().enumerate() {
            let moved = state.endpoints.iter().any(|endpoint| match &endpoint.pin {
                Pin::Component { instance, .. } => displaced.contains(instance.as_str()),
                Pin::Port(_) => false,
            });
            if self.origins[index].is_none() && moved {
                self.origins[index] = Some(Origin::Displaced);
            }
        }
        let mut outcomes: Vec<Option<Outcome>> = vec![None; self.guidance.violations().len()];
        let judged: Vec<(usize, Origin)> = self
            .origins
            .iter()
            .enumerate()
            .filter_map(|(index, origin)| origin.map(|origin| (index, origin)))
            .collect();
        // The transition and configured limit of each pin the slew model
        // evaluates.
        let mut checks: HashMap<PinId, (f64, Option<f64>)> = HashMap::new();
        for (index, origin) in judged {
            let net = &design.nets[index];
            let endpoints: Vec<Endpoint> = net
                .connections
                .iter()
                .filter_map(|connection| geometry.endpoint(connection))
                .collect();
            let driver = driver_of(&endpoints);
            let limit =
                driver.and_then(|driver| self.limit_after(Some(index), &endpoints[driver], None));
            // A `( * pin )` connection may stand for loads the endpoints
            // do not name, and an unresolved connection is a load the model
            // cannot place: nothing of such a net is judged.
            let resolved = endpoints.len() == net.connections.len();
            // A SPECIALNETS entry of the same name may connect further pins.
            let partial = self
                .design
                .special_nets
                .iter()
                .any(|special| special.name == net.name && !special.connections.is_empty());
            let complete = resolved && !net.names_every_component() && !partial;
            let measured = if !complete {
                measure_with(&endpoints, None, None, limit, self.options, false)
            } else {
                measure(&endpoints, driver, limit, self.options)
            };
            let asked = origin != Origin::Untouched
                || self.nets[index].violations.iter().any(|&at| {
                    self.guidance.violations()[at].kind == ViolationKind::MaxCapacitance
                });
            let name = format!("net {}", net.name);
            // Why a load cannot be judged, where the endpoints cannot say.
            let special = match (complete, driver) {
                (false, _) if partial => Some((
                    Code::CapacitanceUnverified,
                    "a SPECIALNETS entry of the net names further connections, so its load is \
                     incomplete"
                        .to_owned(),
                )),
                (false, _) if !net.names_every_component() => Some((
                    Code::CapacitanceUnverified,
                    "a connection of the net names no placed pin, so its load is incomplete"
                        .to_owned(),
                )),
                (false, _) => Some((
                    Code::CapacitanceUnverified,
                    "a ( * pin ) connection of the net may stand for loads it does not name"
                        .to_owned(),
                )),
                (true, None) => Some((
                    Code::CapacitanceUnverified,
                    "the net has no single driver to judge its load against".to_owned(),
                )),
                (true, Some(_)) => None,
            };
            self.diagnose(&measured, &endpoints, &name, asked, special);
            let slew = self.evaluate_slew(&endpoints, complete, &name, &mut checks);
            let violations = self.nets[index].violations.clone();
            for at in violations {
                let violation = &self.guidance.violations()[at];
                // With a slew model, a transition is settled once every
                // net is evaluated: a split may have moved its pin.
                if violation.kind == ViolationKind::MaxTransition && slew.is_some() {
                    continue;
                }
                outcomes[at] = Some(match violation.kind {
                    ViolationKind::MaxCapacitance => match measured.capacitance {
                        Standing::Pass => Outcome::Repaired,
                        Standing::Fail => Outcome::Remaining,
                        Standing::Unverified => Outcome::Unverified,
                    },
                    ViolationKind::MaxTransition => {
                        self.note(
                            Code::SlewUnverified,
                            violation.pin.clone(),
                            "a slew limit is judged only by a timing analysis of the edited design",
                        );
                        Outcome::Unverified
                    }
                });
            }
            self.net_reports.push(NetReport {
                name: net.name.clone(),
                origin,
                load_ff: measured.load_ff,
                limit_ff: measured.limit_ff,
                capacitance: measured.capacitance,
                max_path_dbu: measured.max_path_dbu,
                wire: measured.wire,
                fanout: measured.fanout,
                fanout_standing: measured.fanout_standing,
                slew: slew
                    .as_ref()
                    .map_or(Standing::Unverified, |slew| slew.standing),
                slew_estimate: slew.map(|slew| slew.estimate),
            });
        }
        let repeaters = self.repeaters.clone();
        for repeater in &repeaters {
            let Some(net) = design.nets.iter().find(|net| net.name == repeater.net) else {
                continue;
            };
            let endpoints: Vec<Endpoint> = net
                .connections
                .iter()
                .filter_map(|connection| geometry.endpoint(connection))
                .collect();
            let driver = driver_of(&endpoints);
            let limit = driver.and_then(|driver| {
                self.limit_after(None, &endpoints[driver], Some(&repeater.cell))
            });
            let measured = measure(&endpoints, driver, limit, self.options);
            let name = format!("net {}", repeater.net);
            self.diagnose(&measured, &endpoints, &name, true, None);
            let complete = endpoints.len() == net.connections.len();
            let slew = self.evaluate_slew(&endpoints, complete, &name, &mut checks);
            self.net_reports.push(NetReport {
                name: repeater.net.clone(),
                origin: Origin::Inserted,
                load_ff: measured.load_ff,
                limit_ff: measured.limit_ff,
                capacitance: measured.capacitance,
                max_path_dbu: measured.max_path_dbu,
                wire: measured.wire,
                fanout: measured.fanout,
                fanout_standing: measured.fanout_standing,
                slew: slew
                    .as_ref()
                    .map_or(Standing::Unverified, |slew| slew.standing),
                slew_estimate: slew.map(|slew| slew.estimate),
            });
        }
        if self.options.slew.is_some() {
            // Each entry is judged against its own limit and the configured
            // one, not the tightest the guidance states on the pin.
            let entries = self.guidance.violations().iter().zip(&self.bound);
            for ((violation, bound), outcome) in entries.zip(&mut outcomes) {
                if violation.kind == ViolationKind::MaxTransition {
                    let check = bound.as_ref().and_then(|bound| checks.get(bound));
                    *outcome = check.map(|&(value, configured)| {
                        let limit = configured.unwrap_or(violation.limit).min(violation.limit);
                        if value <= limit {
                            Outcome::Repaired
                        } else {
                            Outcome::Remaining
                        }
                    });
                }
            }
        }
        let mut returned: HashMap<String, &str> = HashMap::new();
        for net in &design.nets {
            for connection in &net.connections {
                returned
                    .entry(Geometry::spelling(connection))
                    .or_insert(net.name.as_str());
            }
        }
        for (violation, outcome) in self.guidance.violations().iter().zip(outcomes) {
            let net = self
                .pin_nets
                .get(&violation.pin)
                .and_then(|_| returned.get(&violation.pin))
                .map(|&net| net.to_owned());
            self.violation_reports.push(ViolationReport {
                pin: violation.pin.clone(),
                kind: violation.kind,
                net,
                outcome: outcome.unwrap_or(Outcome::Unverified),
            });
        }
    }

    /// The report of the pass.
    fn report(self, design: String, legalization: Stats) -> Report {
        let mut diagnostics = self.guidance.diagnostics().clone();
        diagnostics.extend(self.diagnostics);
        Report {
            design,
            edits: self.edits,
            nets: self.net_reports,
            violations: self.violation_reports,
            diagnostics,
            legalization,
        }
    }
}

/// Whether a net or port of this `USE` carries a digital signal.
fn is_digital(purpose: Use) -> bool {
    matches!(purpose, Use::Signal | Use::Clock | Use::Reset | Use::Scan)
}
