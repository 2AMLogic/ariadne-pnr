//! Filler insertion; see [`fill`](super::fill()).

use super::regions::carve;
use super::{orientation_in_row, verify, LegalizeError, Model, Scale, SiteInterval, ViolationKind};
use crate::def::{
    effective_net_uses, is_pattern, matches, Component, ComponentOptions, ComponentSource,
    Connection, Design, Orientation, Placement, Position, RegionType, Use,
};
use crate::lef::{PinUse, Technology};
use crate::metrics::json::Writer;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap, HashSet};
use std::fmt;

/// The schema of [`FillReport::to_json`].
pub const FILL_SCHEMA: &str = "ariadne-pnr/fill/1";

/// The most gaps a [`FillReport`] lists. The counts stay exact.
pub const MAX_GAPS: usize = 256;

/// The widest filler accepted, in sites.
pub const MAX_FILLER_SITES: i64 = 4096;

/// The prefixes of filler names, in order of preference.
const PREFIXES: [&str; 2] = ["FILLER_", "ariadne_filler_"];

/// Why a macro cannot serve as a filler.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Misfit {
    /// It declares no `SIZE`.
    NoSize,
    /// It names no `SITE` of the library.
    NoSite,
    /// No row of the design uses its site.
    NoRowOfSite,
    /// It is not one site high.
    Height,
    /// It is not a positive whole number of sites wide.
    Width,
    /// It is wider than [`MAX_FILLER_SITES`].
    TooWide,
    /// Its `SYMMETRY` allows no orientation of any row of its site.
    Orientation,
}

/// Why [`fill`] added nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FillError {
    /// The list of filler macros is empty.
    NoFillers,
    UnknownMacro {
        model: String,
    },
    /// The library declares the macro more than once.
    DuplicateMacro {
        model: String,
    },
    /// The macro has a pin that is neither `USE POWER` nor `USE GROUND`.
    SignalPin {
        model: String,
        pin: String,
    },
    DoesNotFit {
        model: String,
        misfit: Misfit,
    },
    /// The input placement does not pass [`verify`]; `kind` and `component`
    /// are those of its first violation.
    IllegalPlacement {
        violations: u64,
        kind: ViolationKind,
        component: String,
    },
    /// Groups claim every name a filler could take for a region it cannot
    /// join.
    NameClaimed {
        name: String,
    },
    /// The design cannot be read.
    Legalize(LegalizeError),
}

impl fmt::Display for FillError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoFillers => f.write_str("no filler macro is given"),
            Self::UnknownMacro { model } => write!(f, "unknown filler macro {model}"),
            Self::DuplicateMacro { model } => {
                write!(f, "the library declares macro {model} more than once")
            }
            Self::SignalPin { model, pin } => {
                write!(f, "filler macro {model} has the signal pin {pin}")
            }
            Self::DoesNotFit { model, misfit } => {
                let reason = match misfit {
                    Misfit::NoSize => "it declares no SIZE",
                    Misfit::NoSite => "it names no SITE of the library",
                    Misfit::NoRowOfSite => "no row uses its site",
                    Misfit::Height => "it is not one site high",
                    Misfit::Width => "it is not a whole number of sites wide",
                    Misfit::TooWide => "it is too many sites wide",
                    Misfit::Orientation => "no row takes an orientation it allows",
                };
                write!(f, "filler macro {model} does not fit the rows: {reason}")
            }
            Self::IllegalPlacement {
                violations,
                kind,
                component,
            } => write!(
                f,
                "the input placement has {violations} violations, the first {kind:?} of component {component}"
            ),
            Self::NameClaimed { name } => write!(
                f,
                "a group claims the filler name {name} for a region the filler cannot join"
            ),
            Self::Legalize(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for FillError {}

impl From<LegalizeError> for FillError {
    fn from(error: LegalizeError) -> Self {
        Self::Legalize(error)
    }
}

/// A maximal run of sites that is still empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gap {
    /// The name of the row.
    pub row: String,
    /// The lower left corner of the first empty site, in DEF DBU.
    pub x: i64,
    pub y: i64,
    /// The width of the run.
    pub sites: i64,
}

/// A supply pin of the inserted fillers that no net could take.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unbound {
    pub model: String,
    pub pin: String,
    /// `POWER` or `GROUND`.
    pub purpose: Use,
    /// The fillers of this macro, each with this pin unconnected.
    pub count: u64,
}

/// What [`fill`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FillReport {
    /// Fillers added.
    pub fillers: u64,
    /// Sites they cover.
    pub sites_filled: i64,
    /// Fillers added per macro, in the order the macros are listed, each
    /// macro once.
    pub cells: Vec<(String, u64)>,
    /// Empty sites held back by the cap of a `PARTIAL` blockage.
    pub capped_sites: i64,
    /// Sites that are empty in the result, the capped ones among them.
    pub empty_sites: i64,
    /// Runs of empty sites in the result.
    pub gap_count: u64,
    /// The first [`MAX_GAPS`] of them, in increasing `(y, x)`.
    pub gaps: Vec<Gap>,
    /// The supply pins left unconnected, by macro in listing order and then
    /// by pin in declaration order.
    pub unbound: Vec<Unbound>,
}

impl FillReport {
    /// Filler supply pins left unconnected.
    pub fn unbound_pins(&self) -> u64 {
        self.unbound.iter().map(|entry| entry.count).sum()
    }

    /// The report as JSON of the schema [`FILL_SCHEMA`].
    pub fn to_json(&self) -> String {
        let mut out = String::new();
        let mut w = Writer::new(&mut out);
        w.begin_object();
        w.key("schema");
        w.string(FILL_SCHEMA);
        w.key("fillers");
        w.int(self.fillers);
        w.key("sites_filled");
        w.int(self.sites_filled);
        w.key("cells");
        w.begin_array();
        for (model, count) in &self.cells {
            w.begin_object();
            w.key("macro");
            w.string(model);
            w.key("count");
            w.int(*count);
            w.end_object();
        }
        w.end_array();
        w.key("capped_sites");
        w.int(self.capped_sites);
        w.key("empty_sites");
        w.int(self.empty_sites);
        w.key("gap_count");
        w.int(self.gap_count);
        w.key("gaps");
        w.begin_array();
        for gap in &self.gaps {
            w.begin_object();
            w.key("row");
            w.string(&gap.row);
            w.key("x");
            w.int(gap.x);
            w.key("y");
            w.int(gap.y);
            w.key("sites");
            w.int(gap.sites);
            w.end_object();
        }
        w.end_array();
        w.key("unbound_supply_pins");
        w.int(self.unbound_pins());
        w.key("unbound");
        w.begin_array();
        for entry in &self.unbound {
            w.begin_object();
            w.key("macro");
            w.string(&entry.model);
            w.key("pin");
            w.string(&entry.pin);
            w.key("use");
            w.string(entry.purpose.keyword());
            w.key("count");
            w.int(entry.count);
            w.end_object();
        }
        w.end_array();
        w.end_object();
        out
    }
}

/// A design with its fillers, and what was done.
#[derive(Debug, Clone, PartialEq)]
pub struct Filled {
    pub design: Design,
    pub report: FillReport,
}

/// A listed macro that fits the rows.
struct Filler<'a> {
    model: &'a str,
    site: usize,
    sites: i64,
    symmetry: [bool; 3],
    supply: Vec<(&'a str, Use)>,
}

impl Filler<'_> {
    fn orientation(&self, model: &Model<'_>, row: Orientation) -> Option<Orientation> {
        orientation_in_row(row, self.symmetry, model.sites[self.site].symmetric_y)
    }
}

fn read_fillers<'a>(
    model: &mut Model<'a>,
    technology: &'a Technology,
    scale: Scale,
    names: &[String],
) -> Result<Vec<Filler<'a>>, FillError> {
    if names.is_empty() {
        return Err(FillError::NoFillers);
    }
    let macros = technology.macro_index();
    let mut listed = HashSet::new();
    let mut fillers = Vec::new();
    for name in names {
        if !listed.insert(name.as_str()) {
            continue;
        }
        let macro_ = macros
            .get(name.as_str())
            .ok_or_else(|| FillError::UnknownMacro {
                model: name.clone(),
            })?
            .ok_or_else(|| FillError::DuplicateMacro {
                model: name.clone(),
            })?;
        let mut supply = Vec::new();
        for pin in &macro_.pins {
            let purpose = match pin.purpose {
                PinUse::Power => Use::Power,
                PinUse::Ground => Use::Ground,
                PinUse::Signal | PinUse::Analog | PinUse::Clock => {
                    return Err(FillError::SignalPin {
                        model: name.clone(),
                        pin: pin.name.clone(),
                    })
                }
            };
            supply.push((pin.name.as_str(), purpose));
        }
        let misfit = |misfit| FillError::DoesNotFit {
            model: name.clone(),
            misfit,
        };
        if macro_.size.is_none() {
            return Err(misfit(Misfit::NoSize));
        }
        let cell = model.cell(macro_, technology, scale)?;
        let site = cell.site.ok_or_else(|| misfit(Misfit::NoSite))?;
        if !model.rows.iter().any(|row| row.site == site) {
            return Err(misfit(Misfit::NoRowOfSite));
        }
        let (width, height) = (model.sites[site].width, model.sites[site].height);
        if cell.size.1 != height {
            return Err(misfit(Misfit::Height));
        }
        if cell.size.0 <= 0 || cell.size.0 % width != 0 {
            return Err(misfit(Misfit::Width));
        }
        if cell.size.0 / width > MAX_FILLER_SITES {
            return Err(misfit(Misfit::TooWide));
        }
        let filler = Filler {
            model: &macro_.name,
            site,
            sites: cell.size.0 / width,
            symmetry: cell.symmetry,
            supply,
        };
        if !model
            .rows
            .iter()
            .any(|row| row.site == site && filler.orientation(model, row.orientation).is_some())
        {
            return Err(misfit(Misfit::Orientation));
        }
        fillers.push(filler);
    }
    Ok(fillers)
}

/// The widest covering of any run by a set of widths.
///
/// With `W` the largest width, `least[r]` is the smallest total of the
/// widths that leaves the remainder `r` modulo `W`, a shortest path over the
/// remainders. Every coverable length is such a total plus a multiple of
/// `W`, so a run of any length needs one look at each remainder.
struct Tiling {
    /// The widths and the filler of each, the widest first.
    widths: Vec<(i64, usize)>,
    /// Per remainder, the smallest total, its number of cells and the width
    /// of the last one.
    least: Vec<Option<(i64, i64, usize)>>,
}

impl Tiling {
    fn new(mut widths: Vec<(i64, usize)>) -> Self {
        widths.sort_by_key(|&(width, _)| Reverse(width));
        widths.dedup_by_key(|&mut (width, _)| width);
        let largest = widths.first().map_or(1, |&(width, _)| width);
        let mut least = vec![None; largest as usize];
        least[0] = Some((0, 0, 0));
        let mut queue = BinaryHeap::from([Reverse((0_i64, 0_i64, 0_i64))]);
        while let Some(Reverse((total, count, rest))) = queue.pop() {
            if least[rest as usize].is_some_and(|(t, c, _)| (t, c) < (total, count)) {
                continue;
            }
            for (index, &(width, _)) in widths.iter().enumerate().skip(1) {
                let next = (rest + width) % largest;
                let reached = (total + width, count + 1);
                let slot = &mut least[next as usize];
                if slot.is_none_or(|(t, c, _)| reached < (t, c)) {
                    *slot = Some((reached.0, reached.1, index));
                    queue.push(Reverse((reached.0, reached.1, next)));
                }
            }
        }
        Self { widths, least }
    }

    /// How many cells of each of `self.widths` cover the most of `length`
    /// sites, the fewest cells among equal coverings.
    fn cover(&self, length: i64) -> Vec<i64> {
        let mut counts = vec![0; self.widths.len()];
        let Some(&(largest, _)) = self.widths.first() else {
            return counts;
        };
        let (_, _, mut rest, total) = self
            .least
            .iter()
            .enumerate()
            .filter_map(|(rest, entry)| {
                let (total, count, _) = (*entry)?;
                (total <= length).then(|| {
                    let more = (length - total) / largest;
                    (total + more * largest, count + more, rest as i64, total)
                })
            })
            .min_by_key(|&(covered, count, rest, _)| (Reverse(covered), count, rest))
            .expect("the empty covering");
        counts[0] = (length - total) / largest;
        while rest != 0 {
            let (_, _, index) = self.least[rest as usize].expect("a reached remainder");
            counts[index] += 1;
            rest = (rest - self.widths[index].0).rem_euclid(largest);
        }
        counts
    }
}

/// The empty intervals cut into the runs one filler may span, each with the
/// `FENCE` it lies in.
fn runs(design: &Design, free: &[SiteInterval]) -> Vec<(SiteInterval, Option<usize>)> {
    let mut runs: Vec<(SiteInterval, Option<usize>)> = Vec::new();
    for piece in carve(free, design) {
        let mut fences = piece
            .owners
            .iter()
            .copied()
            .filter(|&region| design.regions[region].region_type() == RegionType::Fence);
        let fence = fences.next();
        if fences.next().is_some() {
            continue;
        }
        let next = piece.interval;
        match runs.last_mut() {
            Some((last, owner))
                if *owner == fence
                    && last.row == next.row
                    && last.x + last.sites * last.site_width == next.x =>
            {
                last.sites += next.sites;
            }
            _ => runs.push((next, fence)),
        }
    }
    runs
}

/// The parts of `run` that the remaining capacity of the capped rectangles
/// holds, as `(first site, sites)`. `room[p]` is the capacity left in
/// `model.partials[p]`, and `binding[p]` whether it is enforced.
fn admitted(
    model: &Model<'_>,
    run: &SiteInterval,
    room: &[i128],
    binding: &[bool],
) -> Vec<(i64, i64)> {
    let mut hits = Vec::new();
    model.partial_hits(run.footprint(0, run.sites), &mut hits);
    hits.retain(|&p| binding[p]);
    if hits.is_empty() {
        return vec![(0, run.sites)];
    }
    // Between these cuts every site shares the same area with each
    // rectangle.
    let mut cuts = vec![0, run.sites];
    let pitch = i128::from(run.site_width);
    for &p in &hits {
        let rect = model.partials[p].rect;
        for edge in [rect.x0, rect.x1] {
            let offset = i128::from(edge) - i128::from(run.x);
            for site in [offset.div_euclid(pitch), -(-offset).div_euclid(pitch)] {
                cuts.push(site.clamp(0, i128::from(run.sites)) as i64);
            }
        }
    }
    cuts.sort_unstable();
    cuts.dedup();
    let mut room: Vec<i128> = hits.iter().map(|&p| room[p]).collect();
    let mut parts: Vec<(i64, i64)> = Vec::new();
    for cut in cuts.windows(2) {
        let (from, until) = (cut[0], cut[1]);
        let site = run.footprint(from, 1);
        let charges: Vec<i128> = hits
            .iter()
            .map(|&p| site.shared_area(&model.partials[p].rect))
            .collect();
        let mut take = i128::from(until - from);
        for (&charge, &left) in charges.iter().zip(&room) {
            if charge > 0 {
                take = take.min(left.max(0) / charge);
            }
        }
        for (&charge, left) in charges.iter().zip(&mut room) {
            *left -= charge * take;
        }
        let take = take as i64;
        if take == 0 {
            continue;
        }
        match parts.last_mut() {
            Some(last) if last.0 + last.1 == from => last.1 += take,
            _ => parts.push((from, take)),
        }
    }
    parts
}

/// Names for the fillers that no component has and no group claims for a
/// region the filler cannot join.
struct Names<'a> {
    design: &'a Design,
    taken: HashSet<&'a str>,
    /// The literal members of the groups with a region, with its index.
    literal: HashMap<&'a str, Vec<usize>>,
    patterns: Vec<(&'a str, usize)>,
    next: [u64; PREFIXES.len()],
}

impl<'a> Names<'a> {
    fn new(design: &'a Design) -> Self {
        let mut literal: HashMap<&str, Vec<usize>> = HashMap::new();
        let mut patterns = Vec::new();
        for group in &design.groups {
            let Some(region) = group
                .region
                .as_ref()
                .and_then(|name| design.regions.iter().position(|r| &r.name == name))
            else {
                continue;
            };
            for member in &group.members {
                if is_pattern(member) {
                    patterns.push((member.as_str(), region));
                } else {
                    literal.entry(member).or_default().push(region);
                }
            }
        }
        Self {
            design,
            taken: design.components.iter().map(|c| c.name.as_str()).collect(),
            literal,
            patterns,
            next: [0; PREFIXES.len()],
        }
    }

    /// Whether the groups leave a filler of `fence` named `name` legal: one
    /// that claims it names the filler's fence, or a `GUIDE` for a filler in
    /// no fence.
    fn allows(&self, name: &str, fence: Option<usize>) -> bool {
        let claims: BTreeSet<usize> = self
            .literal
            .get(name)
            .into_iter()
            .flatten()
            .copied()
            .chain(
                self.patterns
                    .iter()
                    .filter(|(pattern, _)| matches(pattern, name))
                    .map(|&(_, region)| region),
            )
            .collect();
        claims.len() <= 1
            && claims.iter().all(|&region| match fence {
                Some(fence) => region == fence,
                None => self.design.regions[region].region_type() == RegionType::Guide,
            })
    }

    fn take(&mut self, fence: Option<usize>) -> Result<String, FillError> {
        let mut refused = String::new();
        for (index, prefix) in PREFIXES.iter().enumerate() {
            let mut number = self.next[index];
            let name = loop {
                let name = format!("{prefix}{number}");
                number += 1;
                if !self.taken.contains(name.as_str()) {
                    break name;
                }
            };
            // A refused number stays free for a filler of another fence.
            if self.allows(&name, fence) {
                self.next[index] = number;
                return Ok(name);
            }
            refused = name;
        }
        Err(FillError::NameClaimed { name: refused })
    }
}

/// Connects the supply pins of the fillers of each macro and lists those no
/// net takes; see [`fill`].
fn bind_supplies(
    design: &mut Design,
    fillers: &[Filler<'_>],
    added: &[Vec<String>],
) -> Vec<Unbound> {
    let mut unbound = Vec::new();
    // The connections to add, per `(special, record)`.
    let mut additions: BTreeMap<(bool, usize), Vec<Connection>> = BTreeMap::new();
    let uses = effective_net_uses(&design.nets, &design.special_nets, &design.net_order);
    let records = || {
        let special = design.special_nets.iter().enumerate();
        let regular = design.nets.iter().enumerate();
        special
            .map(|(index, net)| ((true, index), net))
            .chain(regular.map(|(index, net)| ((false, index), net)))
    };
    for (filler, names) in fillers.iter().zip(added) {
        if names.is_empty() {
            continue;
        }
        for &(pin, purpose) in &filler.supply {
            let mut wildcard = BTreeSet::new();
            let mut naming = BTreeSet::new();
            for (_, net) in records() {
                for connection in &net.connections {
                    if let Connection::Component { pin: named, .. } = connection {
                        if named == pin {
                            naming.insert(net.name.as_str());
                            if connection.wildcard_pin().is_some() {
                                wildcard.insert(net.name.as_str());
                            }
                        }
                    }
                }
            }
            let fits = |name: &str| uses.get(name) == Some(&purpose);
            if wildcard.len() == 1 && wildcard.iter().all(|name| fits(name)) {
                continue;
            }
            let mut candidates: Vec<&str> = Vec::new();
            for (_, net) in records() {
                let name = net.name.as_str();
                if fits(name) && !candidates.contains(&name) {
                    candidates.push(name);
                }
            }
            if candidates.iter().any(|name| naming.contains(name)) {
                candidates.retain(|name| naming.contains(name));
            }
            let &[net] = candidates.as_slice() else {
                unbound.push(Unbound {
                    model: filler.model.to_owned(),
                    pin: pin.to_owned(),
                    purpose,
                    count: names.len() as u64,
                });
                continue;
            };
            let (record, _) = records()
                .find(|(_, entry)| entry.name == net)
                .expect("a candidate has a record");
            additions
                .entry(record)
                .or_default()
                .extend(names.iter().map(|name| Connection::Component {
                    component: name.clone(),
                    pin: pin.to_owned(),
                }));
        }
    }
    for ((special, index), connections) in additions {
        let nets = if special {
            &mut design.special_nets
        } else {
            &mut design.nets
        };
        nets[index].connections.extend(connections);
    }
    unbound
}

/// Fills the empty sites of a placed design with the macros `filler_macros`.
///
/// Filler cells go to the empty sites of a placed design, so that wells and
/// supply rails run unbroken along the rows.
///
/// The input must pass [`verify`]. It is not modified: the
/// result is a new design with the fillers appended to `COMPONENTS` as
/// `+ SOURCE DIST + PLACED` entries, and with the supply connections below.
/// Every record of the input stays as it was.
///
/// # Where fillers go
///
/// The sites to fill are the [`empty_site_intervals`](super::empty_site_intervals()):
/// no component footprint, hard or soft placement blockage or halo meets
/// them. They are cut into runs that one filler may span:
///
/// - A run inside a `FENCE` takes fillers with that `+ REGION`. Sites a
///   fence covers in part, and sites two fences share, take none. Inclusive
///   and `GUIDE` regions ask nothing of a filler.
/// - A `PARTIAL` blockage is a cap on `PLACED` area, and a filler is charged
///   like any other placed cell. Where filling every site would exceed a
///   cap, sites are admitted in increasing `(y, x)` order while the
///   remaining capacity of every rectangle they meet holds them. The sites
///   held back stay empty and are counted in [`FillReport::capped_sites`].
///
/// Each run of admitted sites gets the combination of the filler widths that
/// covers the most sites, the widest cells first from its left. A filler
/// takes the row's orientation, or its mirror image about the y axis, as in
/// [legalization](super#orientation); a macro that allows neither is not
/// used in that row. Of several macros of one width, the first listed is
/// used. Every site left empty is in [`FillReport::gaps`].
///
/// Fillers are named `FILLER_<n>`, or `ariadne_filler_<n>` where a group
/// would claim the former for a region the filler cannot join. Names of
/// existing components are skipped.
///
/// # Supply pins
///
/// For each `USE POWER` or `GROUND` pin of a filler, a net of the same use
/// must name it. A `( * pin )` connection on such a net covers it. Otherwise
/// `( filler pin )` is added to the one net of that use that already names
/// that pin, or, where none does, to the only net of that use. Where there is
/// no such net, or the choice is ambiguous, the pin is left unconnected and
/// counted in [`FillReport::unbound`]. An added connection goes to the
/// net's `SPECIALNETS` record if it has one.
///
/// # Errors
///
/// A [`FillError`] for a macro that cannot be a filler, a placement that
/// does not pass [`verify`], or a design that cannot be read.
pub fn fill(
    design: &Design,
    technology: &Technology,
    filler_macros: &[String],
) -> Result<Filled, FillError> {
    let mut model = Model::build(design, technology)?;
    let scale = Scale {
        def: design.scale.ok_or(LegalizeError::MissingUnits)?,
        lef: technology.scale,
    };
    let fillers = read_fillers(&mut model, technology, scale, filler_macros)?;
    let verification = verify(design, technology)?;
    if let Some(first) = verification.violations.first() {
        return Err(FillError::IllegalPlacement {
            violations: verification.violation_count,
            kind: first.kind,
            component: first.component.clone(),
        });
    }

    // What is left of each capacity, and which rectangles filling could
    // overrun.
    let mut room: Vec<i128> = model.partials.iter().map(|p| p.capacity).collect();
    let binding: Vec<bool> = model
        .partials
        .iter()
        .map(|p| p.capacity < p.usable)
        .collect();
    let mut hits = Vec::new();
    let (footprints, owners) = model.placed_footprints(true)?;
    for (&footprint, &owner) in footprints.iter().zip(&owners) {
        if matches!(design.components[owner].placement, Placement::Placed(_)) {
            model.partial_hits(footprint, &mut hits);
            for &p in &hits {
                room[p] -= footprint.shared_area(&model.partials[p].rect);
            }
        }
    }

    let free = super::abacus::free_intervals(&model, model.takes_sites(&footprints));
    let mut names = Names::new(design);
    // The widths usable in the rows of one site and orientation.
    let mut tilings: HashMap<(usize, usize), Tiling> = HashMap::new();
    let mut components = Vec::new();
    let mut added = vec![Vec::new(); fillers.len()];
    let mut sites_filled = 0;
    let mut capped_sites = 0;
    for (run, fence) in runs(design, &free) {
        let row = &model.rows[run.row];
        let orientation_index = super::regions::HORIZONTAL
            .iter()
            .position(|&o| o == row.orientation)
            .expect("supported row orientation");
        let tiling = tilings
            .entry((row.site, orientation_index))
            .or_insert_with(|| {
                Tiling::new(
                    fillers
                        .iter()
                        .enumerate()
                        .filter(|(_, filler)| {
                            filler.site == row.site
                                && filler.orientation(&model, row.orientation).is_some()
                        })
                        .map(|(index, filler)| (filler.sites, index))
                        .collect(),
                )
            });
        let parts = admitted(&model, &run, &room, &binding);
        capped_sites += run.sites - parts.iter().map(|part| part.1).sum::<i64>();
        for (first, length) in parts {
            let mut site = first;
            for (&(width, index), count) in tiling.widths.iter().zip(tiling.cover(length)) {
                let filler = &fillers[index];
                for _ in 0..count {
                    let footprint = run.footprint(site, width);
                    model.partial_hits(footprint, &mut hits);
                    for &p in &hits {
                        room[p] -= footprint.shared_area(&model.partials[p].rect);
                    }
                    let name = names.take(fence)?;
                    added[index].push(name.clone());
                    components.push(Component {
                        name,
                        model: filler.model.to_owned(),
                        placement: Placement::Placed(Position {
                            location: (footprint.x0, footprint.y0),
                            orientation: filler
                                .orientation(&model, row.orientation)
                                .expect("the tiling holds orientable fillers"),
                        }),
                        options: ComponentOptions {
                            source: Some(ComponentSource::Dist),
                            region: fence.map(|region| design.regions[region].name.clone()),
                            ..ComponentOptions::default()
                        },
                    });
                    site += width;
                    sites_filled += width;
                }
            }
        }
    }

    let count = components.len() as u64;
    let mut filled = design.clone();
    filled.components.extend(components);
    let unbound = bind_supplies(&mut filled, &fillers, &added);

    let left = super::empty_site_intervals(&filled, technology)?;
    let report = FillReport {
        fillers: count,
        sites_filled,
        cells: fillers
            .iter()
            .zip(&added)
            .map(|(filler, names)| (filler.model.to_owned(), names.len() as u64))
            .collect(),
        capped_sites,
        empty_sites: left.iter().map(|interval| interval.sites).sum(),
        gap_count: left.len() as u64,
        gaps: left
            .iter()
            .take(MAX_GAPS)
            .map(|interval| Gap {
                row: design.rows[interval.row].name.clone(),
                x: interval.x,
                y: interval.y,
                sites: interval.sites,
            })
            .collect(),
        unbound,
    };
    Ok(Filled {
        design: filled,
        report,
    })
}

#[cfg(test)]
mod tests {
    use super::Tiling;

    #[test]
    fn a_covering_is_the_widest_any_combination_allows() {
        for widths in [&[4, 3][..], &[7, 5, 3], &[1], &[9, 6, 4], &[12, 8, 5, 2]] {
            let tiling = Tiling::new(widths.iter().copied().zip(0..).collect());
            // Every coverable length up to the limit, by exhaustion.
            let mut coverable = vec![false; 300];
            coverable[0] = true;
            for length in 1..coverable.len() {
                coverable[length] = widths
                    .iter()
                    .any(|&w| w as usize <= length && coverable[length - w as usize]);
            }
            for length in 0..coverable.len() {
                let best = (0..=length).rev().find(|&l| coverable[l]).unwrap();
                let covered: i64 = tiling
                    .widths
                    .iter()
                    .zip(tiling.cover(length as i64))
                    .map(|(&(width, _), count)| width * count)
                    .sum();
                assert_eq!(covered, best as i64, "{widths:?} over {length}");
            }
        }
        assert_eq!(Tiling::new(Vec::new()).cover(5), Vec::<i64>::new());
    }
}
