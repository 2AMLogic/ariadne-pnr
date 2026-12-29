//! `antenna_ratios`: the process antenna limits of the LEF, judged at every
//! fabrication step on the wiring of the submitted DEF.
//!
//! The rules are those of the *LEF/DEF 5.8 Language Reference*, Appendix C,
//! “Calculating and Fixing Process Antenna Violations”, with the statements
//! of “Layer (Routing)”, “Layer (Cut)” and “Macro Pin”.
//!
//! # Steps and nodes
//!
//! The steps are the routing and cut layers in the order the LEF declares
//! them, bottom first. At the step of a layer the metal that exists is that of
//! it and the layers below. A node is what that metal connects: shapes of one
//! layer that overlap or share an edge; a cut and the metal of the routing
//! layer next below or above that it overlaps; and the shapes of one pin
//! `PORT`. A connection made through a higher layer does not exist yet. The
//! metal is that of `def_geometry`: wires with their ends, patches, via pads
//! and cuts, and pin shapes.
//!
//! # Ratios
//!
//! For each node that holds a gate, on the layer of the step:
//!
//! ```text
//! PAR = max(0, factor * area * reduce(diff) - minus * diff) / (gate + plus * diff)
//! PSR = sidefactor * side / (gate + plus * diff)
//! ```
//!
//! `area` is the area of the union of the node's shapes on the layer plus the
//! `ANTENNAPARTIALMETALAREA` (on a cut layer `ANTENNAPARTIALCUTAREA`) of its
//! pins. `side` is the perimeter of that union times `THICKNESS`, plus their
//! `ANTENNAPARTIALMETALSIDEAREA`. `gate` and `diff` are the sums of
//! `ANTENNAGATEAREA` and `ANTENNADIFFAREA` over the pins of the node. `factor`,
//! `reduce`, `minus` and `plus` are `ANTENNAAREAFACTOR` (with `DIFFUSEONLY`,
//! 1 while `diff` is zero), `ANTENNAAREADIFFREDUCEPWL`,
//! `ANTENNAAREAMINUSDIFF` and `ANTENNAGATEPLUSDIFF`.
//!
//! The cumulative ratio of a gate is its partial ratio plus its cumulative
//! ratio at the previous layer of the same type, or, on a layer with
//! `ANTENNACUMROUTINGPLUSCUT`, of the other type. The cumulative side ratio
//! adds routing layers alone.
//!
//! A ratio fails when it exceeds its limit; equality passes. While `diff` is
//! zero the limit is the smaller of `ANTENNA…AREARATIO` and, when it is a
//! `PWL` or the layer states `ANTENNAGATEPLUSDIFF`, `ANTENNADIFF…AREARATIO`
//! at zero. With diffusion it is `ANTENNADIFF…AREARATIO` alone.
//!
//! Each oxide model is judged on its own, with the gate areas and the layer
//! statements of that model.
//!
//! # Assumptions
//!
//! Where the reference is silent or unclear: a `PWL` holds its first and last
//! value beyond its points; `reduce` and `minus` are applied to drawn and cut
//! area and not to side area; a pin area with `LAYER` holds from that layer up
//! to the next one named (a partial area holds on its own layer alone), and
//! one without holds on every layer from the pin's own. Supply nets are not
//! judged. A top-level pin brings metal and neither gate nor diffusion.
//! `ANTENNAMAX*CAR` of hierarchical blocks is not read by the LEF reader.

use super::gates::Sides;
use super::wiring::{antenna_nets, metal_contact, touching_pairs, AntennaNet};
use super::{area, Finding, Gate, Part, Status};
use crate::def::{Design, PinName};
use crate::lef::{
    AntennaFactor, AntennaRatio, AntennaRule, LayerKind, OxideModel, Pin, PinAntenna, PinDirection,
    PinUse, Technology,
};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// The slack of a comparison: areas are decimals, the arithmetic binary.
const TOLERANCE: f64 = 1e-9;

type Rect = [i128; 4];

/// The statements in force on one layer under one oxide model.
#[derive(Default, Clone)]
struct Rules<'a> {
    area: Option<f64>,
    diff_area: Option<&'a AntennaRatio>,
    cum: Option<f64>,
    cum_diff: Option<&'a AntennaRatio>,
    side: Option<f64>,
    diff_side: Option<&'a AntennaRatio>,
    cum_side: Option<f64>,
    cum_diff_side: Option<&'a AntennaRatio>,
    factor: Option<AntennaFactor>,
    side_factor: Option<AntennaFactor>,
    plus_cut: bool,
    plus: Option<f64>,
    minus: f64,
    reduce: Option<&'a [(f64, f64)]>,
}

impl<'a> Rules<'a> {
    fn of(statements: &'a [AntennaRule], model: OxideModel) -> Self {
        let mut rules = Self::default();
        let mut current = OxideModel::OXIDE1;
        for statement in statements {
            if let AntennaRule::Model(next) = statement {
                current = *next;
            }
            if current != model {
                continue;
            }
            match statement {
                AntennaRule::Model(_) => {}
                AntennaRule::AreaRatio(ratio) => match ratio {
                    AntennaRatio::Value(value) => rules.area = Some(*value),
                    // `ANTENNAAREARATIO` takes a number alone; a table in a
                    // hand-built model is read at zero diffusion.
                    AntennaRatio::Piecewise(points) => rules.area = Some(at(points, 0.0)),
                },
                AntennaRule::DiffAreaRatio(ratio) => rules.diff_area = Some(ratio),
                AntennaRule::CumAreaRatio(value) => rules.cum = Some(*value),
                AntennaRule::CumDiffAreaRatio(ratio) => rules.cum_diff = Some(ratio),
                AntennaRule::AreaFactor(factor) => rules.factor = Some(*factor),
                AntennaRule::SideAreaRatio(value) => rules.side = Some(*value),
                AntennaRule::DiffSideAreaRatio(ratio) => rules.diff_side = Some(ratio),
                AntennaRule::CumSideAreaRatio(value) => rules.cum_side = Some(*value),
                AntennaRule::CumDiffSideAreaRatio(ratio) => rules.cum_diff_side = Some(ratio),
                AntennaRule::SideAreaFactor(factor) => rules.side_factor = Some(*factor),
                AntennaRule::CumRoutingPlusCut => rules.plus_cut = true,
                AntennaRule::GatePlusDiff(value) => rules.plus = Some(*value),
                AntennaRule::AreaMinusDiff(value) => rules.minus = *value,
                AntennaRule::AreaDiffReduce(points) => rules.reduce = Some(points),
            }
        }
        rules
    }

    fn has_side_limit(&self) -> bool {
        self.side.is_some()
            || self.diff_side.is_some()
            || self.cum_side.is_some()
            || self.cum_diff_side.is_some()
    }

    fn has_limit(&self) -> bool {
        self.has_side_limit()
            || self.area.is_some()
            || self.diff_area.is_some()
            || self.cum.is_some()
            || self.cum_diff.is_some()
    }

    /// The limit on a ratio at `diff` square microns of diffusion.
    fn limit(&self, plain: Option<f64>, diffused: Option<&AntennaRatio>, diff: f64) -> Option<f64> {
        let diffused_at = |diff| match diffused? {
            AntennaRatio::Value(value) => Some(*value),
            AntennaRatio::Piecewise(points) => Some(at(points, diff)),
        };
        if diff > 0.0 {
            return diffused_at(diff);
        }
        let zero = (matches!(diffused, Some(AntennaRatio::Piecewise(_))) || self.plus.is_some())
            .then(|| diffused_at(0.0))
            .flatten();
        match (plain, zero) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }
}

/// The piecewise-linear value at `x`, held beyond the first and last points.
fn at(points: &[(f64, f64)], x: f64) -> f64 {
    let Some(&(first, value)) = points.first() else {
        return 0.0;
    };
    if x <= first {
        return value;
    }
    for pair in points.windows(2) {
        let [(x0, y0), (x1, y1)] = [pair[0], pair[1]];
        if x <= x1 {
            return if x1 > x0 {
                y0 + (y1 - y0) * (x - x0) / (x1 - x0)
            } else {
                y1
            };
        }
    }
    points[points.len() - 1].1
}

/// Which statement of a pin is asked for.
#[derive(Clone, Copy, PartialEq)]
enum Area {
    Gate,
    Diff,
    Metal,
    Side,
    Cut,
}

/// The pin's area statement of one kind with its oxide model. The model
/// matters to gate areas alone.
fn statements(pin: &Pin, kind: Area) -> impl Iterator<Item = (OxideModel, f64, Option<&str>)> {
    let mut model = OxideModel::OXIDE1;
    pin.antenna.iter().filter_map(move |statement| {
        let (found, area) = match statement {
            PinAntenna::Model(next) => {
                model = *next;
                return None;
            }
            PinAntenna::GateArea(area) => (Area::Gate, area),
            PinAntenna::DiffArea(area) => (Area::Diff, area),
            PinAntenna::PartialMetalArea(area) => (Area::Metal, area),
            PinAntenna::PartialMetalSideArea(area) => (Area::Side, area),
            PinAntenna::PartialCutArea(area) => (Area::Cut, area),
        };
        (found == kind).then_some((model, area.value, area.layer.as_deref()))
    })
}

/// The gate or diffusion area in force at `step`: that of the highest layer
/// named at or below it, else the one naming none.
fn connected_area(
    pin: &Pin,
    kind: Area,
    model: Option<OxideModel>,
    step: usize,
    layers: &HashMap<&str, usize>,
) -> f64 {
    let mut best: (Option<usize>, f64) = (None, 0.0);
    for (under, value, layer) in statements(pin, kind) {
        if model.is_some_and(|model| model != under) {
            continue;
        }
        let at = match layer {
            None => None,
            Some(name) => match layers.get(name) {
                Some(&at) if at <= step => Some(at),
                _ => continue,
            },
        };
        if at >= best.0 {
            best = (at, value);
        }
    }
    best.1
}

/// The partial area of the pin on the layer named `name`.
fn partial_area(pin: &Pin, kind: Area, name: &str) -> f64 {
    let last = |wanted: Option<&str>| {
        statements(pin, kind)
            .filter(|(_, _, layer)| *layer == wanted)
            .last()
            .map(|(_, value, _)| value)
    };
    last(Some(name)).or_else(|| last(None)).unwrap_or(0.0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Partial,
    PartialSide,
    Cumulative,
    CumulativeSide,
}

impl Kind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Partial => "partial_area",
            Self::PartialSide => "partial_side_area",
            Self::Cumulative => "cumulative_area",
            Self::CumulativeSide => "cumulative_side_area",
        }
    }
}

/// A violation is told apart by its step, pin, model and kind.
type Key = (usize, String, OxideModel, Kind);

/// What judging one net found.
#[derive(Default)]
struct Judgement {
    /// Each violated key with the worst `(ratio, limit)` of the pin's ports.
    violations: BTreeMap<Key, (f64, f64)>,
    /// What could not be evaluated: code and message.
    unknown: BTreeSet<(&'static str, String)>,
    gates: BTreeSet<String>,
}

/// The cumulative ratios of one gate port under one model. A side ratio is
/// `None` once a layer below could not be measured.
#[derive(Clone, Copy)]
struct History {
    metal: f64,
    cut: f64,
    side: Option<f64>,
}

struct Judge<'a> {
    design: &'a Design,
    technology: &'a Technology,
    layers: HashMap<&'a str, usize>,
    pins: HashMap<(&'a str, &'a str), &'a Pin>,
    models: Vec<OxideModel>,
    /// The rules of each model, one per LEF layer.
    rules: Vec<Vec<Rules<'a>>>,
    /// Database units of the DEF drawing, doubled, per micron.
    per_micron: f64,
}

fn root(sets: &mut [usize], mut at: usize) -> usize {
    while sets[at] != at {
        sets[at] = sets[sets[at]];
        at = sets[at];
    }
    at
}

fn join(sets: &mut [usize], a: usize, b: usize) {
    let (a, b) = (root(sets, a), root(sets, b));
    sets[a.max(b)] = a.min(b);
}

impl<'a> Judge<'a> {
    fn macro_pin(&self, pin: PinName<'_>) -> Option<&'a Pin> {
        match pin {
            PinName::Top(_) => None,
            PinName::Component(component, pin) => self.pins.get(&(component, pin)).copied(),
        }
    }

    fn net(&self, net: &AntennaNet<'_>) -> Judgement {
        let mut judgement = Judgement::default();
        let pins: Vec<Option<&Pin>> = net
            .pins
            .iter()
            .map(|(pin, _)| self.macro_pin(*pin))
            .collect();
        for ((name, _), pin) in net.pins.iter().zip(&pins) {
            let Some(pin) = pin else { continue };
            if pin.direction == PinDirection::Input
                && !matches!(pin.purpose, PinUse::Power | PinUse::Ground)
                && statements(pin, Area::Gate).next().is_none()
                && statements(pin, Area::Diff).next().is_none()
            {
                judgement.unknown.insert((
                    "gate_area_missing",
                    format!(
                        "the LEF gives the input pin {} no ANTENNAGATEAREA",
                        name.label()
                    ),
                ));
            }
        }
        if !pins
            .iter()
            .flatten()
            .any(|pin| statements(pin, Area::Gate).next().is_some())
        {
            return judgement;
        }

        let mut by_layer: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (at, &(layer, _)) in net.shapes.iter().enumerate() {
            by_layer.entry(layer).or_default().push(at);
        }
        let mut sets: Vec<usize> = (0..net.shapes.len()).collect();
        let mut histories = vec![
            vec![
                History {
                    metal: 0.0,
                    cut: 0.0,
                    side: Some(0.0)
                };
                net.pins.len()
            ];
            self.models.len()
        ];
        // The routing layer below, and the cut layers since it.
        let mut routing_below: Option<usize> = None;
        let mut cuts_below: Vec<usize> = Vec::new();
        let none = Vec::new();
        for (step, layer) in self.technology.layers.iter().enumerate() {
            let is_cut = match layer.kind {
                LayerKind::Routing(_) => false,
                LayerKind::Cut(_) => true,
                _ => continue,
            };
            let here = by_layer.get(&step).unwrap_or(&none);
            let rects: Vec<Rect> = here.iter().map(|&i| net.shapes[i].1).collect();
            touching_pairs(&rects, |a, b| {
                if metal_contact(&rects[a], &rects[b]) {
                    join(&mut sets, here[a], here[b]);
                }
            });
            // Cuts to the routing metal under or over them.
            let across: Vec<usize> = if is_cut {
                routing_below.into_iter().collect()
            } else {
                cuts_below.clone()
            };
            for other in across {
                let other = by_layer.get(&other).unwrap_or(&none);
                let both: Vec<usize> = here.iter().chain(other).copied().collect();
                let rects: Vec<Rect> = both.iter().map(|&i| net.shapes[i].1).collect();
                touching_pairs(&rects, |a, b| {
                    let (a_here, b_here) = (a < here.len(), b < here.len());
                    let (r, s) = (rects[a], rects[b]);
                    if a_here != b_here
                        && r[0].max(s[0]) < r[2].min(s[2])
                        && r[1].max(s[1]) < r[3].min(s[3])
                    {
                        join(&mut sets, both[a], both[b]);
                    }
                });
            }
            if is_cut {
                cuts_below.push(step);
            } else {
                routing_below = Some(step);
                cuts_below.clear();
            }
            // The shapes a port has made so far are one.
            for (_, shapes) in &net.pins {
                let mut made = shapes.iter().filter(|&&i| net.shapes[i].0 <= step);
                if let Some(&first) = made.next() {
                    for &other in made {
                        join(&mut sets, first, other);
                    }
                }
            }
            self.step(
                net,
                &pins,
                step,
                is_cut,
                &mut sets,
                &by_layer,
                &mut histories,
                &mut judgement,
            );
        }
        judgement
    }

    /// Judges every gate that is connected at the step of layer `step`.
    #[allow(clippy::too_many_arguments)]
    fn step(
        &self,
        net: &AntennaNet<'_>,
        pins: &[Option<&Pin>],
        step: usize,
        is_cut: bool,
        sets: &mut [usize],
        by_layer: &BTreeMap<usize, Vec<usize>>,
        histories: &mut [Vec<History>],
        judgement: &mut Judgement,
    ) {
        let layer = &self.technology.layers[step];
        let thickness = match &layer.kind {
            LayerKind::Routing(routing) => routing
                .thickness
                .map(|t| t as f64 / (self.technology.scale.dbu_per_micron() as f64)),
            _ => None,
        };
        // The node of each port that has metal by now.
        let nodes: Vec<Option<usize>> = net
            .pins
            .iter()
            .map(|(_, shapes)| {
                let made = shapes.iter().find(|&&i| net.shapes[i].0 <= step);
                made.map(|&i| root(sets, i))
            })
            .collect();
        let mut metal: HashMap<usize, Vec<Rect>> = HashMap::new();
        for &i in by_layer.get(&step).into_iter().flatten() {
            let node = root(sets, i);
            metal.entry(node).or_default().push(net.shapes[i].1);
        }
        // The ports of each node that carry a macro pin.
        let mut held: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (port, node) in nodes.iter().enumerate() {
            if let Some(node) = node {
                if pins[port].is_some() {
                    held.entry(*node).or_default().push(port);
                }
            }
        }
        for (node, ports) in &held {
            // Each pin once, however many ports it has on the node.
            let found: Vec<&Pin> = ports
                .iter()
                .map(|&port| (net.pins[port].0, port))
                .collect::<BTreeMap<_, _>>()
                .into_values()
                .filter_map(|port| pins[port])
                .collect();
            let diff: f64 = found
                .iter()
                .map(|pin| connected_area(pin, Area::Diff, None, step, &self.layers))
                .sum();
            let partial = |kind| -> f64 {
                found
                    .iter()
                    .map(|pin| partial_area(pin, kind, &layer.name))
                    .sum()
            };
            let rects = metal.get(node).map_or(&[][..], Vec::as_slice);
            let square = self.per_micron * self.per_micron;
            let (covered, perimeter) = area::area_and_perimeter(rects);
            let added = partial(if is_cut { Area::Cut } else { Area::Metal });
            let drawn = covered as f64 / square + added;
            let perimeter = perimeter as f64 / self.per_micron;
            // A node is checked on the layers it has metal on.
            let exposed =
                !rects.is_empty() || added > 0.0 || (!is_cut && partial(Area::Side) > 0.0);
            // `None` when there is a side to measure and no height for it.
            let side = match thickness {
                _ if is_cut => Some(0.0),
                Some(height) => Some(perimeter * height + partial(Area::Side)),
                None if perimeter == 0.0 => Some(partial(Area::Side)),
                None => None,
            };
            for (index, &model) in self.models.iter().enumerate() {
                let gate: f64 = found
                    .iter()
                    .map(|pin| connected_area(pin, Area::Gate, Some(model), step, &self.layers))
                    .sum();
                if gate <= 0.0 {
                    continue;
                }
                let rules = &self.rules[index][step];
                let denominator = gate + rules.plus.unwrap_or(0.0) * diff;
                let factor = |factor: Option<AntennaFactor>| match factor {
                    Some(factor) if !factor.diffuse_only || diff > 0.0 => factor.value,
                    _ => 1.0,
                };
                let reduce = rules.reduce.map_or(1.0, |points| at(points, diff));
                let par = (factor(rules.factor) * drawn * reduce - rules.minus * diff).max(0.0)
                    / denominator;
                let psr = side.map(|side| factor(rules.side_factor) * side / denominator);
                if psr.is_none() && rules.has_side_limit() {
                    judgement.unknown.insert((
                        "thickness_missing",
                        format!(
                            "{} has a side-area limit and metal there needs THICKNESS",
                            layer.name
                        ),
                    ));
                }
                // Every port of the node, so that each keeps its history.
                for &port in ports {
                    let Some(pin) = pins[port] else { continue };
                    if connected_area(pin, Area::Gate, Some(model), step, &self.layers) <= 0.0 {
                        continue;
                    }
                    let name = net.pins[port].0.label();
                    judgement.gates.insert(name.clone());
                    if !exposed {
                        continue;
                    }
                    let history = &mut histories[index][port];
                    let previous = if is_cut != rules.plus_cut {
                        history.cut
                    } else {
                        history.metal
                    };
                    let car = par + previous;
                    if is_cut {
                        history.cut = car;
                    } else {
                        history.metal = car;
                        history.side = psr.zip(history.side).map(|(a, b)| a + b);
                    }
                    let csr = if is_cut { None } else { history.side };
                    let cumulative_side_limit =
                        rules.cum_side.is_some() || rules.cum_diff_side.is_some();
                    if !is_cut && csr.is_none() && psr.is_some() && cumulative_side_limit {
                        judgement.unknown.insert((
                            "thickness_missing",
                            format!(
                                "{} has a cumulative side-area limit and a layer below it \
                                 declares no THICKNESS",
                                layer.name
                            ),
                        ));
                    }
                    let checks = [
                        (Kind::Partial, Some(par), rules.area, rules.diff_area),
                        (Kind::PartialSide, psr, rules.side, rules.diff_side),
                        (Kind::Cumulative, Some(car), rules.cum, rules.cum_diff),
                        (
                            Kind::CumulativeSide,
                            csr,
                            rules.cum_side,
                            rules.cum_diff_side,
                        ),
                    ];
                    for (kind, ratio, plain, diffused) in checks {
                        // A cut layer has no side rules.
                        let Some(ratio) = ratio.filter(|_| {
                            !is_cut || matches!(kind, Kind::Partial | Kind::Cumulative)
                        }) else {
                            continue;
                        };
                        let Some(limit) = rules.limit(plain, diffused, diff) else {
                            continue;
                        };
                        if ratio > limit + TOLERANCE * limit.max(1.0) {
                            let worst = judgement
                                .violations
                                .entry((step, name.clone(), model, kind))
                                .or_insert((ratio, limit));
                            if ratio - limit > worst.0 - worst.1 {
                                *worst = (ratio, limit);
                            }
                        }
                    }
                }
            }
        }
    }
}

/// A number with at most six decimals and no trailing zeros.
fn decimal(value: f64) -> String {
    let text = format!("{value:.6}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

fn layer_statements(kind: &LayerKind) -> &[AntennaRule] {
    match kind {
        LayerKind::Routing(routing) => &routing.antenna,
        LayerKind::Cut(cut) => &cut.antenna,
        _ => &[],
    }
}

/// The oxide models any layer or pin statement is written under.
fn models(technology: &Technology) -> Vec<OxideModel> {
    let mut found = BTreeSet::from([OxideModel::OXIDE1]);
    for layer in &technology.layers {
        for rule in layer_statements(&layer.kind) {
            if let AntennaRule::Model(model) = rule {
                found.insert(*model);
            }
        }
    }
    for pin in technology.macros.iter().flat_map(|m| &m.pins) {
        found.extend(statements(pin, Area::Gate).map(|(model, ..)| model));
    }
    found.into_iter().collect()
}

pub(super) fn antenna_ratios(sides: &Sides<'_>, limit: usize) -> Gate {
    let mut gate = Gate::new("antenna_ratios");
    let mut part = Part::new("process_antenna", limit);
    match (sides.submission, sides.technology) {
        (Ok(design), Ok(technology)) => judge(design, technology, &mut part),
        (Err(failure), _) | (_, Err(failure)) => part.add(Finding::new(
            Status::Unverified,
            failure.code,
            "submission_def",
            failure.message.clone(),
        )),
    }
    gate.check(part);
    gate
}

fn judge(design: &Design, technology: &Technology, part: &mut Part) {
    let unverified = |part: &mut Part, code, subject: &str, message: String| {
        part.add(Finding::new(Status::Unverified, code, subject, message));
    };
    let models = models(technology);
    let rules: Vec<Vec<Rules<'_>>> = models
        .iter()
        .map(|&model| {
            technology
                .layers
                .iter()
                .map(|layer| Rules::of(layer_statements(&layer.kind), model))
                .collect()
        })
        .collect();
    if !rules.iter().flatten().any(Rules::has_limit) {
        let message = "the LEF states no antenna ratio on any layer".to_owned();
        return unverified(part, "antenna_rules_missing", "lef", message);
    }
    let Some(scale) = design.scale else {
        let message = "the submitted DEF declares no UNITS".to_owned();
        return unverified(part, "units_missing", "submission_def", message);
    };
    // A model with gates and no limit anywhere cannot be judged.
    for (model, rules) in models.iter().zip(&rules) {
        let used = technology
            .macros
            .iter()
            .flat_map(|m| &m.pins)
            .any(|pin| statements(pin, Area::Gate).any(|(under, ..)| under == *model));
        if used && !rules.iter().any(Rules::has_limit) {
            let message = format!(
                "pins state gate areas under OXIDE{} and no layer states a ratio for it",
                model.0
            );
            unverified(part, "antenna_rules_missing", "lef", message);
        }
    }
    let macros: HashMap<_, _> = technology
        .macros
        .iter()
        .map(|m| (m.name.as_str(), m))
        .collect();
    let judge = Judge {
        design,
        technology,
        layers: technology
            .layers
            .iter()
            .enumerate()
            .map(|(at, layer)| (layer.name.as_str(), at))
            .collect(),
        pins: design
            .components
            .iter()
            .filter_map(|c| Some((c, macros.get(c.model.as_str())?)))
            .flat_map(|(c, m)| {
                m.pins
                    .iter()
                    .map(move |pin| ((c.name.as_str(), pin.name.as_str()), pin))
            })
            .collect(),
        models,
        rules,
        per_micron: 2.0 * scale.dbu_per_micron() as f64,
    };
    let draw = |bare| antenna_nets(judge.design, technology, part.limit, bare);
    let nets = match draw(false) {
        Ok(nets) => nets,
        Err((code, message)) => return unverified(part, code, "submission_def", message),
    };
    // As `def_geometry` does: under `NOWIREEXTENSIONATPIN` a net is judged
    // with and without the extension at pins.
    let bare = technology
        .omitted
        .kinds()
        .iter()
        .any(|omission| omission.keyword == "NOWIREEXTENSIONATPIN")
        .then(|| draw(true))
        .and_then(Result::ok);
    for (at, net) in nets.iter().enumerate() {
        if net.supply {
            part.count("supply_nets_not_judged", 1);
            continue;
        }
        part.count("nets", 1);
        for finding in &net.unbuilt {
            part.add(finding.clone());
        }
        part.omit(Status::Unverified, net.unbuilt_beyond);
        let judgement = judge.net(net);
        part.count("gate_pins", judgement.gates.len());
        for (code, message) in &judgement.unknown {
            unverified(part, code, net.name, message.clone());
        }
        let doubtful = bare.as_ref().is_some_and(|bare| {
            let other = judge.net(&bare[at]);
            !other.violations.keys().eq(judgement.violations.keys())
        });
        if doubtful {
            let message = "the LEF states NOWIREEXTENSIONATPIN and the net's result depends on \
                           a wire's end extension";
            unverified(part, "wire_extension_at_pin", net.name, message.to_owned());
        }
        // Metal or diffusion left out could change either side of a ratio.
        let status = if net.unbuilt.is_empty() && !doubtful {
            Status::Fail
        } else {
            Status::Unverified
        };
        for ((step, pin, model, kind), (ratio, limit)) in &judgement.violations {
            part.count("violations", 1);
            part.add(Finding::new(
                status,
                "antenna_ratio",
                net.name,
                format!(
                    "pin {pin} on layer {}: {} ratio {} exceeds the limit {} (OXIDE{})",
                    technology.layers[*step].name,
                    kind.as_str(),
                    decimal(*ratio),
                    decimal(*limit),
                    model.0
                ),
            ));
        }
    }
}
