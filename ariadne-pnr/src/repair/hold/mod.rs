//! Hold repair: non-inverting delay cells inserted in front of the data
//! endpoints whose hold slack is too small.
//!
//! [`repair_hold`] reads a placed [`Design`], its LEF library, the slack of
//! the timing endpoints ([`HoldTiming`]) and the delay cells it may use
//! ([`HoldOptions`]). It is separate from the electrical repair of
//! [`super::repair`] and shares no input with it. `ariadne-repair` runs it
//! with `--hold-request` and `--hold-timing`.
//!
//! # What is repaired
//!
//! An endpoint is a pin whose arrival a hold check judges: the data pin of a
//! register or an output port. It *fails* when its worst hold slack is below
//! [`HoldOptions::hold_margin_ps`]; the margin is a guard band for timing
//! that is not final and may be zero. A failing endpoint gets a chain of `n`
//! equal delay cells between its net and its pin, so every other load of the
//! net keeps its direct connection and every path through the chain ends at
//! the endpoint. Hence the endpoint's own worst setup slack is the setup
//! margin of the paths the chain delays. With a cell's delay between
//! [`DelayCell::min_delay_ps`] and [`DelayCell::max_delay_ps`], the chain
//! must satisfy
//!
//! ```text
//! hold_slack  + n * min_delay >= hold_margin
//! setup_slack - n * max_delay >= setup_margin
//! ```
//!
//! for `n` up to [`HoldOptions::max_cells_per_endpoint`]. Of the chains that
//! do, the one of least total `SIZE` width is used, then the one with the
//! fewest cells, the least maximum delay and the first in the request. An
//! endpoint without such a chain stays as it was: nothing is half repaired.
//!
//! The estimates leave out what the edit does to its surroundings. The driver
//! of the net sees the input of the first delay cell in place of the
//! endpoint, and the endpoint sees the transition of the last one. Time the
//! edited design again to settle both.
//!
//! # Placement
//!
//! No component of the input moves, so the timing evidence of the other
//! paths keeps its placement. [`legalize::legalize`] puts the new cells on
//! free sites near their endpoints, with every other component an obstacle,
//! and [`legalize::verify`] checks the result. When the chains do not all
//! fit, they are placed one after the other from the worst slack up, and an
//! endpoint whose chain finds no legal sites is skipped. The input must be
//! placed and legal.
//!
//! # Skipped endpoints
//!
//! [`SkipReason`] lists why a failing endpoint is left alone. A clock net, a
//! net with wiring, a `SPECIALNETS` entry, a `( * pin )` connection or a
//! signal that is not digital is never edited, as in [`super`]. The name of a
//! delay cell is a promise that it does not invert: LEF cannot tell.
//!
//! The input is never modified. Without an edit the returned design equals
//! it, and `ariadne-repair` then copies the input DEF byte for byte.
//!
//! # Documents
//!
//! Both are JSON objects in which an unknown key, a repeated key or name and
//! a wrong type is an error. Slack and delay are in picoseconds.
//!
//! ```text
//! {
//!   "schema": "ariadne-pnr/hold-repair-request/1",
//!   "hold_margin_ps": 50.0,
//!   "setup_margin_ps": 100.0,
//!   "max_cells_per_endpoint": 4,
//!   "delay_cells": [ { "cell": "DLY", "min_delay_ps": 300.0, "max_delay_ps": 500.0 } ]
//! }
//! {
//!   "schema": "ariadne-pnr/hold-timing/1",
//!   "design": "top",
//!   "endpoints_omitted": 0,
//!   "endpoints": [ { "endpoint": "ff/D", "startpoint": "in",
//!                    "hold_slack_ps": -80.0, "setup_slack_ps": 9000.0 } ]
//! }
//! ```
//!
//! `endpoint` is `instance/pin` or a port. `startpoint`, the launch of the
//! worst hold path, is carried into the report. `startpoint` and
//! `setup_slack_ps` may be `null` or absent; without the latter a failing
//! endpoint is skipped. `endpoints_omitted` counts the endpoints the analysis
//! left out of the document, which the report repeats. `design` must be the
//! name of the DEF design.
//!
//! # Report schema `ariadne-pnr/hold-repair/1`
//!
//! `schema`, `design`, the request's `hold_margin_ps`, `setup_margin_ps` and
//! `max_cells_per_endpoint`; `evidence`, `{ endpoints, failing, omitted }`;
//! `edits`, `endpoints` and `skipped`, each `{ total, returned, omitted,
//! items }` with at most [`MAX_ITEMS`](super::MAX_ITEMS) items from the worst hold slack up;
//! `unusable_cells`, `{ cell, reason }` for each delay cell that the library
//! or the supplies rule out; and `legalization`, the legalizer's figures, or
//! `null` without an edit. Its `obstacles` include the held components.
//!
//! - An edit is `{ component, cell, from_net, net, endpoint }`, one per
//!   inserted instance, whose input is on `from_net` and which drives `net`.
//! - An endpoint is `{ endpoint, startpoint, net, hold_slack_ps,
//!   setup_slack_ps, target_hold_slack_ps, cell, cells, added_delay_ps: {
//!   min, max }, estimated_hold_slack_ps, estimated_setup_slack_ps }`.
//! - A skipped endpoint is `{ endpoint, startpoint, net, hold_slack_ps,
//!   setup_slack_ps, target_hold_slack_ps, reason, message }`.
//!
//! Equal inputs give byte-identical JSON.
use super::edit::is_digital;
use super::electrical::{EndpointKind, Geometry};
use super::{Items, RepairError, RepairOptions};
use crate::def::{Component, Connection, Design, Net, NetKind, Placement, Use};
use crate::lef::Technology;
use crate::legalize::{self, Stats};
use std::collections::{HashMap, HashSet};

mod json;

/// The compatibility contract of the request, of the timing evidence and of
/// the report, as the `schema` key of each spells it.
pub const REQUEST_SCHEMA: &str = "ariadne-pnr/hold-repair-request/1";
pub const TIMING_SCHEMA: &str = "ariadne-pnr/hold-timing/1";
pub const SCHEMA: &str = "ariadne-pnr/hold-repair/1";
/// The most cells a chain may have, and the most delay cells of a request.
pub const MAX_CHAIN: usize = 64;
pub const MAX_DELAY_CELLS: usize = 64;

/// A non-inverting cell with one input and one output that adds delay.
#[derive(Debug, Clone, PartialEq)]
pub struct DelayCell {
    pub cell: String,
    /// The least delay it adds on either edge, above zero: what hold counts on.
    pub min_delay_ps: f64,
    /// The most delay it adds on either edge: what setup has to bear.
    pub max_delay_ps: f64,
}

/// What [`repair_hold`] may do.
#[derive(Debug, Clone, PartialEq)]
pub struct HoldOptions {
    /// The hold slack every endpoint is to have, at least zero.
    pub hold_margin_ps: f64,
    /// The setup slack an edited endpoint must keep, at least zero.
    pub setup_margin_ps: f64,
    /// From one to [`MAX_CHAIN`].
    pub max_cells_per_endpoint: usize,
    /// From one to [`MAX_DELAY_CELLS`] cells, each named once.
    pub delay_cells: Vec<DelayCell>,
}

/// The worst slacks of one timing endpoint.
#[derive(Debug, Clone, PartialEq)]
pub struct EndpointTiming {
    /// `instance/pin`, or the name of a port.
    pub endpoint: String,
    /// Where the worst hold path starts.
    pub startpoint: Option<String>,
    pub hold_slack_ps: f64,
    pub setup_slack_ps: Option<f64>,
}

/// The timing evidence of a design.
#[derive(Debug, Clone, PartialEq)]
pub struct HoldTiming {
    pub design: String,
    /// The endpoints the analysis found and does not list.
    pub endpoints_omitted: usize,
    /// Each endpoint once.
    pub endpoints: Vec<EndpointTiming>,
}

/// Why a failing endpoint is left as it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipReason {
    /// No connection of a regular net has this spelling.
    UnknownPin,
    /// More than one connection has it.
    AmbiguousPin,
    /// The pin is not a plain load of its net.
    NotALoad,
    /// The net or the pin belongs to a clock.
    ClockNet,
    /// The net is also a `SPECIALNETS` entry.
    SpecialNet,
    /// The net has a `( * pin )` connection.
    WildcardConnection,
    /// The net carries wiring.
    RoutedNet,
    /// A connection of the net names no placed pin.
    UnresolvedNet,
    /// The net does not have exactly one driver.
    NoSingleDriver,
    /// The net, or a pin on it, declares a `USE` that is not digital.
    NonDigitalNet,
    /// The evidence states no setup slack.
    MissingSetupSlack,
    /// A chain would repair the hold slack and break the setup margin.
    SetupMargin,
    /// No chain of usable delay cells is long enough.
    NoDelayCell,
    /// The chain finds no legal sites.
    NoLegalSites,
}

impl SkipReason {
    /// The spelling in the report.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::UnknownPin => "unknown_pin",
            Self::AmbiguousPin => "ambiguous_pin",
            Self::NotALoad => "not_a_load",
            Self::ClockNet => "clock_net",
            Self::SpecialNet => "special_net",
            Self::WildcardConnection => "wildcard_connection",
            Self::RoutedNet => "routed_net",
            Self::UnresolvedNet => "unresolved_net",
            Self::NoSingleDriver => "no_single_driver",
            Self::NonDigitalNet => "non_digital_net",
            Self::MissingSetupSlack => "missing_setup_slack",
            Self::SetupMargin => "setup_margin",
            Self::NoDelayCell => "no_delay_cell",
            Self::NoLegalSites => "no_legal_sites",
        }
    }
}

/// One inserted delay cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DelayEdit {
    pub component: String,
    pub cell: String,
    /// The net on its input, and the new net it drives.
    pub from_net: String,
    pub net: String,
    pub endpoint: String,
}

/// An endpoint with a chain in front of it.
#[derive(Debug, Clone, PartialEq)]
pub struct EditedEndpoint {
    pub timing: EndpointTiming,
    /// The net the endpoint was on.
    pub net: String,
    pub cell: String,
    pub cells: usize,
    pub min_delay_ps: f64,
    pub max_delay_ps: f64,
}

/// A failing endpoint that was left as it was.
#[derive(Debug, Clone, PartialEq)]
pub struct SkippedEndpoint {
    pub timing: EndpointTiming,
    pub net: Option<String>,
    pub reason: SkipReason,
    pub message: String,
}

/// What the pass did.
#[derive(Debug, Clone, PartialEq)]
pub struct HoldReport {
    pub design: String,
    pub hold_margin_ps: f64,
    pub setup_margin_ps: f64,
    pub max_cells_per_endpoint: usize,
    /// The endpoints of the evidence, those that fail and those it omits.
    pub endpoints: usize,
    pub failing: usize,
    pub endpoints_omitted: usize,
    pub edits: Items<DelayEdit>,
    pub edited: Items<EditedEndpoint>,
    pub skipped: Items<SkippedEndpoint>,
    /// The delay cells that cannot be used, and why.
    pub unusable_cells: Vec<(String, String)>,
    pub legalization: Option<Stats>,
}

/// A design after hold repair, and its report.
#[derive(Debug, Clone, PartialEq)]
pub struct HoldRepaired {
    pub design: Design,
    pub report: HoldReport,
}

impl HoldOptions {
    fn validate(&self) -> Result<(), RepairError> {
        let margin = |value: f64| value.is_finite() && value >= 0.0;
        let bounds = |cell: &DelayCell| {
            cell.min_delay_ps.is_finite()
                && cell.min_delay_ps > 0.0
                && cell.max_delay_ps.is_finite()
                && cell.max_delay_ps >= cell.min_delay_ps
        };
        let mut names = HashSet::new();
        let name = if !margin(self.hold_margin_ps) {
            "hold_margin_ps"
        } else if !margin(self.setup_margin_ps) {
            "setup_margin_ps"
        } else if !(1..=MAX_CHAIN).contains(&self.max_cells_per_endpoint) {
            "max_cells_per_endpoint"
        } else if !(1..=MAX_DELAY_CELLS).contains(&self.delay_cells.len())
            || !self.delay_cells.iter().all(bounds)
            || !self.delay_cells.iter().all(|cell| names.insert(&cell.cell))
        {
            "delay_cells"
        } else {
            return Ok(());
        };
        Err(RepairError::InvalidOption(name))
    }
}

/// A delay cell that can be inserted.
struct Usable<'a> {
    delay: &'a DelayCell,
    input: &'a str,
    output: &'a str,
    /// Twice the point of the output pin from the cell's corner.
    output_offset: (i128, i128),
    width: i128,
}

/// The chain of one endpoint.
#[derive(Clone)]
struct Chain<'a> {
    timing: &'a EndpointTiming,
    net: usize,
    connection: Connection,
    /// Twice the point of the endpoint.
    position: (i128, i128),
    cell: usize,
    cells: usize,
}

/// A skip before it has its endpoint.
type Skip = (SkipReason, String);

/// A legal placement of some chains.
struct Placed {
    design: Design,
    edits: Vec<DelayEdit>,
    stats: Stats,
}

struct Pass<'a> {
    design: &'a Design,
    technology: &'a Technology,
    options: &'a HoldOptions,
    geometry: Geometry<'a>,
    usable: Vec<Usable<'a>>,
    unusable: Vec<(String, String)>,
    /// The net and the connection of each pin spelling.
    pins: HashMap<String, Vec<(usize, usize)>>,
}

/// Inserts delay cells in front of the endpoints of `timing` that fail hold,
/// as the module documentation describes.
///
/// # Errors
///
/// [`RepairError::InvalidOption`] for an option or slack out of range,
/// [`RepairError::TimingDesign`] for evidence of another design,
/// [`RepairError::UnplacedComponent`] and [`RepairError::Verify`] for an
/// input that is not placed and legal, [`RepairError::Legalize`] and
/// [`RepairError::Library`] for one that cannot be read, and
/// [`RepairError::Connectivity`] when an edit would change what a net
/// connects. Each returns no design.
pub fn repair_hold(
    design: &Design,
    technology: &Technology,
    timing: &HoldTiming,
    options: &HoldOptions,
) -> Result<HoldRepaired, RepairError> {
    options.validate()?;
    let mut names = HashSet::new();
    for entry in &timing.endpoints {
        let finite = entry.hold_slack_ps.is_finite()
            && entry.setup_slack_ps.is_none_or(|slack| slack.is_finite());
        if !finite || !names.insert(&entry.endpoint) {
            return Err(RepairError::InvalidOption("endpoints"));
        }
    }
    if timing.design != design.name {
        return Err(RepairError::TimingDesign {
            design: design.name.clone(),
            timing: timing.design.clone(),
        });
    }
    let unplaced = |component: &&Component| component.placement == Placement::Unplaced;
    if let Some(component) = design.components.iter().find(unplaced) {
        return Err(RepairError::UnplacedComponent {
            component: component.name.clone(),
        });
    }
    let verification = legalize::verify(design, technology)?;
    if !verification.is_legal() {
        return Err(RepairError::Verify(verification));
    }

    let electrical = RepairOptions::default();
    let pass = Pass::new(design, technology, options, &electrical)?;
    let mut failing: Vec<&EndpointTiming> = timing
        .endpoints
        .iter()
        .filter(|entry| entry.hold_slack_ps < options.hold_margin_ps)
        .collect();
    failing.sort_by(|a, b| {
        a.hold_slack_ps
            .total_cmp(&b.hold_slack_ps)
            .then_with(|| a.endpoint.cmp(&b.endpoint))
    });
    let mut decisions: Vec<(&EndpointTiming, Result<Chain<'_>, Skip>)> = failing
        .iter()
        .map(|entry| (*entry, pass.decide(entry)))
        .collect();
    let placed = pass.place_chains(&mut decisions)?;

    let mut report = HoldReport {
        design: design.name.clone(),
        hold_margin_ps: options.hold_margin_ps,
        setup_margin_ps: options.setup_margin_ps,
        max_cells_per_endpoint: options.max_cells_per_endpoint,
        endpoints: timing.endpoints.len(),
        failing: failing.len(),
        endpoints_omitted: timing.endpoints_omitted,
        edits: Items::default(),
        edited: Items::default(),
        skipped: Items::default(),
        unusable_cells: pass.unusable.clone(),
        legalization: placed.as_ref().map(|placed| placed.stats.clone()),
    };
    for (entry, decision) in decisions {
        match decision {
            Ok(chain) => {
                let delay = pass.usable[chain.cell].delay;
                report.edited.push(EditedEndpoint {
                    timing: entry.clone(),
                    net: design.nets[chain.net].name.clone(),
                    cell: delay.cell.clone(),
                    cells: chain.cells,
                    min_delay_ps: chain.cells as f64 * delay.min_delay_ps,
                    max_delay_ps: chain.cells as f64 * delay.max_delay_ps,
                });
            }
            Err((reason, message)) => report.skipped.push(SkippedEndpoint {
                timing: entry.clone(),
                net: match pass.pins.get(&entry.endpoint).map(Vec::as_slice) {
                    Some(&[(net, _)]) => Some(design.nets[net].name.clone()),
                    _ => None,
                },
                reason,
                message,
            }),
        }
    }
    let design = match placed {
        Some(placed) => {
            placed
                .edits
                .into_iter()
                .for_each(|edit| report.edits.push(edit));
            placed.design
        }
        None => design.clone(),
    };
    Ok(HoldRepaired { design, report })
}

impl<'a> Pass<'a> {
    fn new(
        design: &'a Design,
        technology: &'a Technology,
        options: &'a HoldOptions,
        electrical: &'a RepairOptions,
    ) -> Result<Self, RepairError> {
        let geometry = Geometry::build(design, technology, electrical)?;
        let mut usable = Vec::new();
        let mut unusable = Vec::new();
        for delay in &options.delay_cells {
            match usable_cell(delay, &geometry) {
                Ok(cell) => usable.push(cell),
                Err(reason) => unusable.push((delay.cell.clone(), reason.to_owned())),
            }
        }
        let mut pins: HashMap<String, Vec<(usize, usize)>> = HashMap::new();
        for (net, record) in design.nets.iter().enumerate() {
            for (at, connection) in record.connections.iter().enumerate() {
                if connection.wildcard_pin().is_none() {
                    pins.entry(Geometry::spelling(connection))
                        .or_default()
                        .push((net, at));
                }
            }
        }
        Ok(Self {
            design,
            technology,
            options,
            geometry,
            usable,
            unusable,
            pins,
        })
    }

    /// The chain a failing endpoint needs, or why it gets none.
    fn decide(&self, timing: &'a EndpointTiming) -> Result<Chain<'a>, Skip> {
        let skip = |reason, message: &str| Err((reason, message.to_owned()));
        let (net, at) = match self.pins.get(&timing.endpoint).map(Vec::as_slice) {
            None | Some([]) => {
                return skip(
                    SkipReason::UnknownPin,
                    "no connection of a regular net has this spelling",
                )
            }
            Some(&[found]) => found,
            Some(_) => {
                return skip(
                    SkipReason::AmbiguousPin,
                    "several connections have this spelling",
                )
            }
        };
        let record = &self.design.nets[net];
        let connection = &record.connections[at];
        if self.geometry.endpoint_kind(connection) != Some(EndpointKind::Load) {
            return skip(
                SkipReason::NotALoad,
                "the pin may drive its net, or names no signal pin of the library",
            );
        }
        if record.purpose == Some(Use::Clock) || self.geometry.is_clock_pin(connection) {
            return skip(SkipReason::ClockNet, "the net or the pin has USE CLOCK");
        }
        let special: Vec<&Net> = self
            .design
            .special_nets
            .iter()
            .filter(|special| special.name == record.name)
            .collect();
        if !record.routes.is_empty() || special.iter().any(|net| !net.routes.is_empty()) {
            return skip(
                SkipReason::RoutedNet,
                "the net carries wiring, which an edit would leave stale",
            );
        }
        if !special.is_empty() {
            return skip(
                SkipReason::SpecialNet,
                "the net is also a SPECIALNETS entry",
            );
        }
        if record.names_every_component() {
            return skip(
                SkipReason::WildcardConnection,
                "a ( * pin ) connection may stand for any number of pins",
            );
        }
        if record.purpose.is_some_and(|purpose| !is_digital(purpose))
            || record
                .connections
                .iter()
                .any(|connection| self.geometry.non_digital_use(connection).is_some())
        {
            return skip(
                SkipReason::NonDigitalNet,
                "the net or a pin on it declares a USE that is not a digital signal",
            );
        }
        let Some(endpoints) = record
            .connections
            .iter()
            .map(|connection| self.geometry.endpoint(connection))
            .collect::<Option<Vec<_>>>()
        else {
            return skip(
                SkipReason::UnresolvedNet,
                "a connection of the net names no placed pin",
            );
        };
        if endpoints.iter().filter(|end| end.kind.is_driver()).count() != 1 {
            return skip(
                SkipReason::NoSingleDriver,
                "the net does not have exactly one driver",
            );
        }
        let Some(setup) = timing.setup_slack_ps else {
            return skip(
                SkipReason::MissingSetupSlack,
                "the evidence states no setup slack for the endpoint",
            );
        };
        let (cell, cells) = self.choose(timing.hold_slack_ps, setup)?;
        Ok(Chain {
            timing,
            net,
            connection: connection.clone(),
            position: endpoints[at].position,
            cell,
            cells,
        })
    }

    /// The delay cell and the length of the chain for an endpoint with these
    /// slacks.
    fn choose(&self, hold: f64, setup: f64) -> Result<(usize, usize), Skip> {
        let options = self.options;
        if self.usable.is_empty() {
            return Err((
                SkipReason::NoDelayCell,
                "no delay cell of the request can be used".to_owned(),
            ));
        }
        // The shortest chain of each cell that reaches the target.
        let reaching: Vec<(usize, usize)> = self
            .usable
            .iter()
            .enumerate()
            .filter_map(|(index, cell)| {
                (1..=options.max_cells_per_endpoint)
                    .find(|&n| hold + n as f64 * cell.delay.min_delay_ps >= options.hold_margin_ps)
                    .map(|n| (index, n))
            })
            .collect();
        let most = |&(index, n): &(usize, usize)| n as f64 * self.usable[index].delay.max_delay_ps;
        let Some(least) = reaching.iter().map(most).min_by(f64::total_cmp) else {
            return Err((
                SkipReason::NoDelayCell,
                format!(
                    "no usable delay cell adds the {:.3} ps needed with at most {} cells",
                    options.hold_margin_ps - hold,
                    options.max_cells_per_endpoint
                ),
            ));
        };
        reaching
            .into_iter()
            .filter(|chain| setup - most(chain) >= options.setup_margin_ps)
            .min_by(|a, b| {
                let width = |&(index, n): &(usize, usize)| n as i128 * self.usable[index].width;
                width(a)
                    .cmp(&width(b))
                    .then(a.1.cmp(&b.1))
                    .then(most(a).total_cmp(&most(b)))
            })
            .ok_or_else(|| {
                (
                    SkipReason::SetupMargin,
                    format!(
                        "the repair would add up to {least:.3} ps, and a setup slack of \
                         {setup:.3} ps with a margin of {:.3} ps does not bear it",
                        options.setup_margin_ps
                    ),
                )
            })
    }

    /// Places the chains of `decisions`, and turns the decision of each that
    /// does not fit into a skip. `None` when no chain is left.
    fn place_chains(
        &self,
        decisions: &mut [(&'a EndpointTiming, Result<Chain<'a>, Skip>)],
    ) -> Result<Option<Placed>, RepairError> {
        let mut chains: Vec<Chain<'a>> = decisions
            .iter()
            .filter_map(|(_, decision)| decision.as_ref().ok().cloned())
            .collect();
        if chains.is_empty() {
            return Ok(None);
        }
        if let Ok(placed) = self.place(&chains)? {
            return Ok(Some(placed));
        }
        chains.clear();
        let mut kept = None;
        for (_, decision) in decisions {
            let Ok(chain) = decision else {
                continue;
            };
            chains.push(chain.clone());
            match self.place(&chains)? {
                Ok(placed) => kept = Some(placed),
                Err(why) => {
                    chains.pop();
                    *decision = Err((
                        SkipReason::NoLegalSites,
                        format!("the delay cells find no legal sites with the design held: {why}"),
                    ));
                }
            }
        }
        Ok(kept)
    }

    /// Applies `chains`, places the new cells on free sites with every other
    /// component held, and verifies the result. The inner error says why
    /// they do not fit.
    fn place(&self, chains: &[Chain<'a>]) -> Result<Result<Placed, String>, RepairError> {
        let (mut edited, targets, edits) = self.apply(chains);
        self.check_connectivity(&edited, &edits)?;
        let held = self.design.components.len();
        let mut obstacles = edited.clone();
        for component in &mut obstacles.components[..held] {
            if let Placement::Placed(at) = component.placement {
                component.placement = Placement::Fixed(at);
            }
        }
        // The input is readable and legal, so a refusal concerns the new cells.
        let legalized = match legalize::legalize(&obstacles, self.technology, &targets) {
            Ok(legalized) => legalized,
            Err(error) => return Ok(Err(error.to_string())),
        };
        for (component, placed) in edited.components[held..]
            .iter_mut()
            .zip(&legalized.design.components[held..])
        {
            component.placement = placed.placement;
        }
        let verification = legalize::verify(&edited, self.technology)?;
        if !verification.is_legal() {
            return Ok(Err(RepairError::Verify(verification).to_string()));
        }
        let electrical = RepairOptions::default();
        let geometry = Geometry::build(&edited, self.technology, &electrical)?;
        let shorted = edited.components[held..].iter().find(|component| {
            component
                .placement
                .position()
                .is_some_and(|at| geometry.shorts(&component.name, &component.model, at))
        });
        if let Some(component) = shorted {
            let component = component.name.clone();
            return Ok(Err(RepairError::RoutingShort { component }.to_string()));
        }
        Ok(Ok(Placed {
            design: edited,
            edits,
            stats: legalized.stats,
        }))
    }

    /// The design with the cells and nets of `chains`, not placed, and the
    /// target of each new cell: its output pin on the endpoint.
    #[allow(clippy::type_complexity)]
    fn apply(&self, chains: &[Chain<'a>]) -> (Design, HashMap<String, (f64, f64)>, Vec<DelayEdit>) {
        let mut design = self.design.clone();
        let mut targets = HashMap::new();
        let mut edits = Vec::new();
        let mut taken: HashSet<String> = design
            .components
            .iter()
            .map(|component| &component.name)
            .chain(design.nets.iter().map(|net| &net.name))
            .chain(design.special_nets.iter().map(|net| &net.name))
            .chain(design.pins.iter().map(|pin| &pin.name))
            .cloned()
            .collect();
        for chain in chains {
            let cell = &self.usable[chain.cell];
            let original = &self.design.nets[chain.net];
            let mut source = chain.net;
            let mut end = chain.connection.clone();
            for _ in 0..chain.cells {
                let (component, net) = fresh_names(&original.name, &mut taken);
                let input = Connection::Component {
                    component: component.clone(),
                    pin: cell.input.to_owned(),
                };
                let output = Connection::Component {
                    component: component.clone(),
                    pin: cell.output.to_owned(),
                };
                edits.push(DelayEdit {
                    component: component.clone(),
                    cell: cell.delay.cell.clone(),
                    from_net: design.nets[source].name.clone(),
                    net: net.clone(),
                    endpoint: chain.timing.endpoint.clone(),
                });
                // The new cell takes the place of the endpoint on its net.
                let slot = design.nets[source]
                    .connections
                    .iter_mut()
                    .find(|connection| **connection == end)
                    .expect("the endpoint is on the net before it");
                end = std::mem::replace(slot, input);
                if !design.net_order.is_empty() {
                    design.net_order.push(NetKind::Regular);
                }
                design.nets.push(Net {
                    name: net,
                    connections: vec![output, end.clone()],
                    purpose: original.purpose,
                    non_default_rule: original.non_default_rule.clone(),
                    routes: Vec::new(),
                });
                source = design.nets.len() - 1;
                let at = |position: i128, offset: i128| (position - offset) as f64 / 2.0;
                targets.insert(
                    component.clone(),
                    (
                        at(chain.position.0, cell.output_offset.0),
                        at(chain.position.1, cell.output_offset.1),
                    ),
                );
                design.components.push(Component {
                    name: component,
                    model: cell.delay.cell.clone(),
                    placement: Placement::Unplaced,
                    options: Default::default(),
                });
            }
            if let Connection::Pin(name) = &chain.connection {
                let net = design.nets[source].name.clone();
                for port in design.pins.iter_mut().filter(|port| port.name == *name) {
                    port.net.clone_from(&net);
                }
            }
        }
        (design, targets, edits)
    }

    /// Checks that `edited`, with each delay cell replaced by a wire, has the
    /// connections of the input.
    fn check_connectivity(&self, edited: &Design, edits: &[DelayEdit]) -> Result<(), RepairError> {
        let source: HashMap<&str, &str> = edits
            .iter()
            .map(|edit| (edit.net.as_str(), edit.from_net.as_str()))
            .collect();
        let inserted: HashSet<&str> = edits.iter().map(|edit| edit.component.as_str()).collect();
        let is_inserted = |connection: &Connection| {
            matches!(connection, Connection::Component { component, .. }
                if inserted.contains(component.as_str()))
        };
        let mut found: HashMap<&str, Vec<String>> = HashMap::new();
        for net in &edited.nets {
            let mut root = net.name.as_str();
            while let Some(&from) = source.get(root) {
                root = from;
            }
            found.entry(root).or_default().extend(
                net.connections
                    .iter()
                    .filter(|connection| !is_inserted(connection))
                    .map(Geometry::spelling),
            );
        }
        for net in &self.design.nets {
            let mut before: Vec<String> = net.connections.iter().map(Geometry::spelling).collect();
            let mut after = found.remove(net.name.as_str()).unwrap_or_default();
            before.sort();
            after.sort();
            if before != after {
                return Err(RepairError::Connectivity {
                    net: net.name.clone(),
                });
            }
        }
        Ok(())
    }
}

/// Whether `delay` can be inserted, and otherwise why not.
fn usable_cell<'a>(
    delay: &'a DelayCell,
    geometry: &Geometry<'a>,
) -> Result<Usable<'a>, &'static str> {
    let cell = delay.cell.as_str();
    if !geometry.declares_cell(cell) {
        return Err("the LEF library does not declare its macro once");
    }
    let (input, output) = geometry
        .buffer_pins(cell)
        .ok_or("it does not have exactly one signal input and one signal output pin")?;
    if geometry.unconnected_supply(cell).is_some() {
        return Err("a supply pin of a new instance would be unconnected");
    }
    Ok(Usable {
        delay,
        input,
        output,
        output_offset: geometry
            .pin_offset(cell, output)
            .ok_or("its output pin has no shape")?,
        width: geometry.size(cell).ok_or("its SIZE is not stated")?.0,
    })
}

/// An instance and a net name made from the net `base` that nothing in
/// `taken` has. Characters with a meaning in DEF or Verilog become `_`.
fn fresh_names(base: &str, taken: &mut HashSet<String>) -> (String, String) {
    let base: String = base
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    let mut count = 1;
    loop {
        let component = format!("{base}_hold{count}");
        let net = format!("{component}_out");
        if !taken.contains(&component) && !taken.contains(&net) {
            taken.insert(component.clone());
            taken.insert(net.clone());
            return (component, net);
        }
        count += 1;
    }
}
