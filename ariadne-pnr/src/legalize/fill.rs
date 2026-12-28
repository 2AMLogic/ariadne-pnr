//! Filler insertion; see [`fill`](super::fill()).

use super::partial::forbidden_starts;
use super::regions::{carve, contains, rects};
use super::{
    orientation_in_row, verify, LegalizeError, Model, Rect, Scale, SiteInterval, ViolationKind,
};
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

/// The most unbound pin details a [`FillReport`] lists. The total stays exact.
pub const MAX_UNBOUND: usize = 256;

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
    /// A wildcard would capture the pin without an unambiguous override.
    WildcardSupplyConflict {
        model: String,
        pin: String,
        purpose: Use,
        net: String,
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
            Self::WildcardSupplyConflict {
                model,
                pin,
                purpose,
                net,
            } => write!(
                f,
                "a wildcard on net {net} claims filler macro {model} pin {pin} without an unambiguous {} connection",
                purpose.keyword()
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
    /// Empty sites held back when the remaining `PARTIAL` capacity is
    /// assigned to the otherwise eligible empty sites in `(y, x)` order.
    pub capped_sites: i64,
    /// Sites that are empty in the result, the capped ones among them.
    pub empty_sites: i64,
    /// Runs of empty sites in the result.
    pub gap_count: u64,
    /// The first [`MAX_GAPS`] of them, in increasing `(y, x)`.
    pub gaps: Vec<Gap>,
    unbound_supply_pins: u64,
    /// The first [`MAX_UNBOUND`] unbound pin details, by macro in listing
    /// order and then by pin in declaration order.
    pub unbound: Vec<Unbound>,
}

impl FillReport {
    /// Filler supply pins left unconnected.
    pub fn unbound_pins(&self) -> u64 {
        self.unbound_supply_pins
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
/// With `W` the largest width, the shortest length for a remainder modulo
/// `W` gives every reachable length of that remainder by adding copies of
/// `W`. For the fewest cells at a fixed length, minimize the deficit
/// `count * W - length`. A width `w` adds `W - w` to it, so a second shortest
/// path over the same remainders gives the minimum deficit.
struct Tiling {
    /// The widths and the filler of each, the widest first.
    widths: Vec<(i64, usize)>,
    shortest: Vec<Option<ResiduePath>>,
    least_deficit: Vec<Option<ResiduePath>>,
    /// Exact minimum counts for lengths shorter than their minimum-deficit
    /// path, computed as needed and shared by all runs of these widths.
    min_count: Vec<u32>,
}

#[derive(Clone, Copy)]
struct ResiduePath {
    cost: i64,
    length: i64,
    last: usize,
}

fn residue_paths(
    widths: &[(i64, usize)],
    largest: i64,
    edge_cost: impl Fn(i64) -> i64,
) -> Vec<Option<ResiduePath>> {
    let mut paths = vec![None; largest as usize];
    paths[0] = Some(ResiduePath {
        cost: 0,
        length: 0,
        last: 0,
    });
    let mut queue = BinaryHeap::from([Reverse((0_i64, 0_i64, 0_i64))]);
    while let Some(Reverse((cost, length, rest))) = queue.pop() {
        if paths[rest as usize].is_some_and(|path| (path.cost, path.length) < (cost, length)) {
            continue;
        }
        for (last, &(width, _)) in widths.iter().enumerate().skip(1) {
            let next = (rest + width) % largest;
            let reached = (cost + edge_cost(width), length + width);
            let slot = &mut paths[next as usize];
            if slot.is_none_or(|path| reached < (path.cost, path.length)) {
                *slot = Some(ResiduePath {
                    cost: reached.0,
                    length: reached.1,
                    last,
                });
                queue.push(Reverse((reached.0, reached.1, next)));
            }
        }
    }
    paths
}

impl Tiling {
    fn new(mut widths: Vec<(i64, usize)>) -> Self {
        widths.sort_by_key(|&(width, _)| Reverse(width));
        widths.dedup_by_key(|&mut (width, _)| width);
        let largest = widths.first().map_or(1, |&(width, _)| width);
        Self {
            shortest: residue_paths(&widths, largest, |width| width),
            least_deficit: residue_paths(&widths, largest, |width| largest - width),
            widths,
            min_count: vec![0],
        }
    }

    /// How many cells of each of `self.widths` cover the most of `length`
    /// sites, the fewest cells among equal coverings.
    fn cover(&mut self, length: i64) -> Vec<i64> {
        let mut counts = vec![0; self.widths.len()];
        let Some(&(largest, _)) = self.widths.first() else {
            return counts;
        };
        // At most W candidates: the nearest multiple of W is always reachable.
        let covered = (length - length % largest..=length)
            .rev()
            .find(|&total| {
                self.shortest[(total % largest) as usize].is_some_and(|path| path.length <= total)
            })
            .expect("a multiple of the largest width is reachable");
        let mut rest = covered % largest;
        let best = self.least_deficit[rest as usize].expect("a reached remainder");
        if best.length > covered {
            // A shortest deficit path visits at most W distinct remainders.
            // Thus this fallback is bounded by (W - 1)^2, even on long rows.
            self.cover_short(covered as usize, &mut counts);
            return counts;
        }
        counts[0] = (covered - best.length) / largest;
        while rest != 0 {
            let index = self.least_deficit[rest as usize]
                .expect("a reached remainder")
                .last;
            counts[index] += 1;
            rest = (rest - self.widths[index].0).rem_euclid(largest);
        }
        counts
    }

    fn cover_short(&mut self, mut length: usize, counts: &mut [i64]) {
        let largest = self.widths[0].0 as usize;
        for target in self.min_count.len()..=length {
            let mut best = u32::MAX;
            let lower_bound = target.div_ceil(largest) as u32;
            for &(width, _) in &self.widths {
                if let Some(rest) = target.checked_sub(width as usize) {
                    best = best.min(self.min_count[rest].saturating_add(1));
                    if best == lower_bound {
                        break;
                    }
                }
            }
            self.min_count.push(best);
        }
        while length != 0 {
            let (index, rest) = self
                .widths
                .iter()
                .enumerate()
                .filter_map(|(index, &(width, _))| {
                    Some((index, length.checked_sub(width as usize)?))
                })
                .find(|&(_, rest)| self.min_count[rest] == self.min_count[length] - 1)
                .expect("a reachable length has a predecessor");
            counts[index] += 1;
            length = rest;
        }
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

/// The area available to new `PLACED` footprints in each `PARTIAL` rectangle.
struct RemainingCapacity<'a, 'design> {
    model: &'a Model<'design>,
    area: Vec<i128>,
}

impl<'a, 'design> RemainingCapacity<'a, 'design> {
    fn new(model: &'a Model<'design>, footprints: &[Rect], owners: &[usize]) -> Self {
        let mut capacity = Self {
            model,
            area: model.partials.iter().map(|cap| cap.capacity).collect(),
        };
        let mut hits = Vec::new();
        for (&footprint, &owner) in footprints.iter().zip(owners) {
            if matches!(
                model.design.components[owner].placement,
                Placement::Placed(_)
            ) {
                capacity.hits(footprint, &mut hits);
                capacity.charge(footprint, &hits);
            }
        }
        capacity
    }

    fn hits(&self, footprint: Rect, hits: &mut Vec<usize>) {
        self.model.partial_hits(footprint, hits);
        hits.retain(|&i| self.model.partials[i].capacity < self.model.partials[i].usable);
    }

    fn charge(&mut self, footprint: Rect, caps: &[usize]) {
        for &i in caps {
            self.area[i] -= footprint.shared_area(&self.model.partials[i].rect);
        }
    }

    fn forbidden(&self, run: &SiteInterval, width: i64, caps: &[usize]) -> Vec<(i128, i128)> {
        let mut ranges: Vec<_> = caps
            .iter()
            .filter_map(|&i| {
                forbidden_starts(run, width, self.model.partials[i].rect, self.area[i])
            })
            .collect();
        ranges.sort_unstable();
        ranges
    }

    /// Find the first start for the narrowest filler, then the longest
    /// affordable prefix at that start. A skipped start cannot take any
    /// filler now or after the remaining capacity decreases.
    fn next_prefix(
        &self,
        run: &SiteInterval,
        mut start: i64,
        narrowest: i64,
        caps: &[usize],
    ) -> Option<(i64, i64)> {
        let last = run.sites - narrowest;
        if start > last {
            return None;
        }
        let fits = |start, width| {
            let footprint = run.footprint(start, width);
            caps.iter()
                .all(|&i| footprint.shared_area(&self.model.partials[i].rect) <= self.area[i])
        };
        if !fits(start, narrowest) {
            let mut candidate = i128::from(start);
            for (first, last) in self.forbidden(run, narrowest, caps) {
                if first <= candidate && candidate <= last {
                    candidate = last + 1;
                }
            }
            if candidate > i128::from(last) {
                return None;
            }
            start = candidate as i64;
        }

        let mut high = run.sites - start;
        if fits(start, high) {
            return Some((start, high));
        }
        let mut low = narrowest;
        // Overlap area can only increase when the prefix grows.
        while low < high {
            let middle = low + (high - low + 1) / 2;
            if fits(start, middle) {
                low = middle;
            } else {
                high = middle - 1;
            }
        }
        Some((start, low))
    }

    fn capped_sites(mut self, free: &[SiteInterval]) -> i64 {
        if self
            .model
            .partials
            .iter()
            .all(|cap| cap.capacity >= cap.usable)
        {
            return 0;
        }
        let mut hits = Vec::new();
        let mut count = 0;
        for (run, _) in runs(self.model.design, free) {
            self.hits(run.footprint(0, run.sites), &mut hits);
            count += run.sites;
            let mut site = 0;
            while let Some((first, length)) = self.next_prefix(&run, site, 1, &hits) {
                self.charge(run.footprint(first, length), &hits);
                site = first + length;
                count -= length;
            }
        }
        count
    }
}

/// Names for the fillers that no component has and no group claims for a
/// region the filler cannot join.
struct Names<'a> {
    design: &'a Design,
    regions: Vec<Vec<Rect>>,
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
        // An existing outright endpoint must keep its meaning when a filler
        // is named, including an endpoint whose component is absent.
        let endpoints = design
            .nets
            .iter()
            .chain(&design.special_nets)
            .flat_map(|net| &net.connections)
            .filter_map(|connection| match connection {
                Connection::Component { component, .. } => Some(component.as_str()),
                Connection::Pin(_) => None,
            });
        Self {
            design,
            regions: design.regions.iter().map(rects).collect(),
            taken: design
                .components
                .iter()
                .map(|c| c.name.as_str())
                .chain(endpoints)
                .collect(),
            literal,
            patterns,
            next: [0; PREFIXES.len()],
        }
    }

    /// A claimed name must give the filler a single compatible membership.
    fn allows(&self, name: &str, fence: Option<usize>, footprint: &Rect) -> bool {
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
                None => match self.design.regions[region].region_type() {
                    RegionType::Guide => true,
                    RegionType::Inclusive => contains(&self.regions[region], footprint),
                    RegionType::Fence => false,
                },
            })
    }

    fn take(&mut self, fence: Option<usize>, footprint: &Rect) -> Result<String, FillError> {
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
            // A refused number stays free for a filler at another site.
            if self.allows(&name, fence, footprint) {
                self.next[index] = number;
                return Ok(name);
            }
            refused = name;
        }
        Err(FillError::NameClaimed { name: refused })
    }
}

#[derive(Default)]
struct PinNets<'a> {
    named: BTreeSet<&'a str>,
    wildcards: BTreeSet<&'a str>,
}

/// Connects the supply pins of the fillers of each macro and reports those
/// no net takes; see [`fill`].
fn bind_supplies(
    design: &mut Design,
    fillers: &[Filler<'_>],
    added: &[Vec<String>],
) -> Result<(u64, Vec<Unbound>), FillError> {
    if added.iter().all(Vec::is_empty) {
        return Ok((0, Vec::new()));
    }
    let mut unbound_count = 0;
    let mut unbound = Vec::new();
    // The connections to add, per `(special, record)`.
    let mut additions: BTreeMap<(bool, usize), Vec<Connection>> = BTreeMap::new();
    let uses = effective_net_uses(&design.nets, &design.special_nets, &design.net_order);
    let power: Vec<_> = uses
        .iter()
        .filter_map(|(&net, &use_)| (use_ == Use::Power).then_some(net))
        .collect();
    let ground: Vec<_> = uses
        .iter()
        .filter_map(|(&net, &use_)| (use_ == Use::Ground).then_some(net))
        .collect();
    let mut records = HashMap::new();
    let mut pins: HashMap<_, PinNets<'_>> = fillers
        .iter()
        .zip(added)
        .filter(|(_, names)| !names.is_empty())
        .flat_map(|(filler, _)| {
            filler
                .supply
                .iter()
                .map(|&(pin, _)| (pin, PinNets::default()))
        })
        .collect();
    for (special, nets) in [(true, &design.special_nets), (false, &design.nets)] {
        for (index, net) in nets.iter().enumerate() {
            let name = net.name.as_str();
            records.entry(name).or_insert((special, index));
            for connection in &net.connections {
                if let Connection::Component { pin, .. } = connection {
                    let Some(pin_nets) = pins.get_mut(pin.as_str()) else {
                        continue;
                    };
                    pin_nets.named.insert(name);
                    if connection.wildcard_pin().is_some() {
                        pin_nets.wildcards.insert(name);
                    }
                }
            }
        }
    }
    for (filler, names) in fillers.iter().zip(added) {
        if names.is_empty() {
            continue;
        }
        for &(pin, purpose) in &filler.supply {
            let pin_nets = &pins[pin];
            let mut matching_wildcards = pin_nets
                .wildcards
                .iter()
                .copied()
                .filter(|name| uses.get(name) == Some(&purpose));
            let matching = matching_wildcards.next();
            if pin_nets.wildcards.len() == 1 && matching.is_some() {
                continue;
            }
            let candidates = if purpose == Use::Power {
                &power
            } else {
                &ground
            };
            let mut named = candidates
                .iter()
                .copied()
                .filter(|net| pin_nets.named.contains(net));
            let net = match matching {
                Some(net) if matching_wildcards.next().is_none() => Some(net),
                _ => match named.next() {
                    Some(net) if named.next().is_none() => Some(net),
                    None if candidates.len() == 1 => Some(candidates[0]),
                    _ => None,
                },
            };
            let Some(net) = net else {
                if let Some(&net) = pin_nets.wildcards.first() {
                    return Err(FillError::WildcardSupplyConflict {
                        model: filler.model.to_owned(),
                        pin: pin.to_owned(),
                        purpose,
                        net: net.to_owned(),
                    });
                }
                unbound_count += names.len() as u64;
                if unbound.len() < MAX_UNBOUND {
                    unbound.push(Unbound {
                        model: filler.model.to_owned(),
                        pin: pin.to_owned(),
                        purpose,
                        count: names.len() as u64,
                    });
                }
                continue;
            };
            additions
                .entry(records[net])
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
    Ok((unbound_count, unbound))
}

/// Fills the empty sites of a placed design with the macros `filler_macros`.
///
/// Filler cells go to the empty sites of a placed design, so that wells and
/// supply rails run unbroken along the rows.
///
/// The input must pass [`verify`]. The result is a new design with the
/// fillers appended to `COMPONENTS` as `+ SOURCE DIST + PLACED` entries
/// and with their connections appended to the chosen supply nets.
///
/// # Where fillers go
///
/// The sites to fill are the [`empty_site_intervals`](super::empty_site_intervals()):
/// no component footprint, hard or soft placement blockage or halo meets
/// them. They are cut into runs that one filler may span:
///
/// - A run inside a `FENCE` takes fillers with that `+ REGION`. Sites a
///   fence covers in part, and sites two fences share, take none. A filler
///   claimed by a group for an inclusive region must lie wholly inside it.
///   A `GUIDE` does not constrain a filler's position.
/// - A `PARTIAL` blockage is a cap on `PLACED` area, and a filler is charged
///   like any other placed cell. Runs are processed in increasing `(y, x)`
///   order. At the first site where a filler fits within the remaining
///   capacity, the longest affordable prefix is tiled and only the placed
///   footprints spend capacity. Filling then resumes at the next site.
///
/// Each affordable prefix gets the combination of widths that covers the
/// most sites, using the fewest cells for that coverage. Wider cells go
/// first from the left. A filler takes the row's orientation, or its
/// mirror image about the y axis, as in
/// [legalization](super#orientation); a macro that allows neither is not
/// used in that row. Of several macros of one width, the first listed is
/// used. Unfilled sites are counted in [`FillReport::empty_sites`], with
/// bounded detail in [`FillReport::gaps`].
///
/// Fillers are named `FILLER_<n>`, or `ariadne_filler_<n>` where a group
/// would claim the former for a region the filler cannot join. A generated
/// name is skipped if it already belongs to a component or appears in an
/// explicit net endpoint.
///
/// # Supply pins
///
/// For each `USE POWER` or `GROUND` pin of a filler, a net of the same use
/// must name it. A sole wildcard `( * pin )` on a net of the correct use
/// covers the pin. An explicit `( filler pin )` can override competing or
/// incompatible wildcards. The target is the unique compatible wildcard
/// net, the unique same-use net naming the pin, or the only same-use net.
/// If the target is unclear, a wildcard conflict is an error. A pin without
/// a wildcard or a clear target is counted in [`FillReport::unbound_pins`].
/// An added connection goes to the net's `SPECIALNETS` record if it has one.
/// All records of the same net share its effective `USE`.
///
/// # Errors
///
/// A [`FillError`] for a macro that cannot be a filler, an illegal placement,
/// a conflicting supply wildcard, or a design that cannot be read.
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

    let (footprints, owners) = model.placed_footprints(true)?;
    let mut capacity = RemainingCapacity::new(&model, &footprints, &owners);
    let free = super::abacus::free_intervals(&model, model.takes_sites(&footprints));
    let mut names = Names::new(design);
    // The widths usable in the rows of one site and orientation.
    let mut tilings: HashMap<(usize, usize), Tiling> = HashMap::new();
    let mut components = Vec::new();
    let mut added = vec![Vec::new(); fillers.len()];
    let mut sites_filled = 0;
    let mut hits = Vec::new();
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
        let Some(&(narrowest, _)) = tiling.widths.last() else {
            continue;
        };
        capacity.hits(run.footprint(0, run.sites), &mut hits);
        let mut site = 0;
        while let Some((first, length)) = capacity.next_prefix(&run, site, narrowest, &hits) {
            site = first;
            let counts = tiling.cover(length);
            for (&(width, index), count) in tiling.widths.iter().zip(counts) {
                let filler = &fillers[index];
                for _ in 0..count {
                    let footprint = run.footprint(site, width);
                    let name = names.take(fence, &footprint)?;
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
                }
            }
            let covered = site - first;
            capacity.charge(run.footprint(first, covered), &hits);
            sites_filled += covered;
        }
    }

    let count = components.len() as u64;
    let mut filled = design.clone();
    filled.components.extend(components);
    let (unbound_supply_pins, unbound) = bind_supplies(&mut filled, &fillers, &added)?;

    let left = super::empty_site_intervals(&filled, technology)?;
    let report = FillReport {
        fillers: count,
        sites_filled,
        cells: fillers
            .iter()
            .zip(&added)
            .map(|(filler, names)| (filler.model.to_owned(), names.len() as u64))
            .collect(),
        capped_sites: capacity.capped_sites(&left),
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
        unbound_supply_pins,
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
    fn a_covering_maximizes_width_then_minimizes_cell_count() {
        for mask in 1..1 << 8 {
            let widths: Vec<i64> = (1..=8)
                .filter(|width| mask & (1 << (width - 1)) != 0)
                .collect();
            let mut tiling = Tiling::new(widths.iter().copied().zip(0..).collect());
            // A length-indexed reference, independent of the residue paths.
            let mut optimal = [None; 100];
            optimal[0] = Some(0);
            for length in 1..optimal.len() {
                optimal[length] = widths
                    .iter()
                    .filter_map(|&width| Some(optimal[length.checked_sub(width as usize)?]? + 1))
                    .min();
            }
            for length in 0..optimal.len() {
                let (best_width, best_count) = (0..=length)
                    .rev()
                    .find_map(|l| Some((l as i64, optimal[l]?)))
                    .unwrap();
                let counts = tiling.cover(length as i64);
                let covered: i64 = tiling
                    .widths
                    .iter()
                    .zip(&counts)
                    .map(|(&(width, _), count)| width * count)
                    .sum();
                assert_eq!(
                    (covered, counts.iter().sum()),
                    (best_width, best_count),
                    "{widths:?} over {length}"
                );
            }
        }
        assert_eq!(Tiling::new(Vec::new()).cover(5), Vec::<i64>::new());
    }

    #[test]
    fn two_nearly_widest_cells_beat_the_shortest_base_for_the_remainder() {
        let mut tiling = Tiling::new(vec![(4096, 0), (4095, 1), (1, 2)]);
        assert_eq!(tiling.cover(8190), [0, 2, 0]);
    }
}
