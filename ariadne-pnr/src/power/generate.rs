//! The stage itself: the geometry, its checks and the DEF records. See the
//! [module documentation](super) for the rules.
use super::{
    Outcome, PowerError, Report, Request, Strap, SupplyReport, MAX_WIRES, UNVERIFIED_LIMIT,
};
use crate::check::area::{self, Island, Metal};
use crate::check::wiring::{
    effective_width, grid_contact, lef_via_shapes, metal_contact, placement_metal, slabs,
    via_stack_components, GridError, PinContact,
};
use crate::def::{
    self, Blockage, BlockagePurpose, Component, Connection, Design, Net, NetKind, Orientation, Pin,
    PinDirection, PinName, PinRule, PinShape, Placement, Port, Position, Route, RoutePoint,
    RouteSegment, RouteStatus, Use, ViaDefinition, ViaGeometry, ViaReference, EVERY_COMPONENT,
};
use crate::geometry::{on_component, polygon_meets_span};
use crate::lef::{Direction, LayerKind, Macro, MacroClass, PinUse, Shape, Technology, ViaRule};
use crate::route::inputs::RoutingSpacing;
use crate::route::{gap, patch_candidates, rect_width, ShapeIndex, ShapeIndexEntry};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// `[x1, y1, x2, y2]` in twice the DEF database units.
type Rect = [i128; 4];

type Result<T> = std::result::Result<T, PowerError>;

/// The greatest magnitude of a requested length.
const MAX_LENGTH: i64 = 1 << 40;

fn unsupported(message: impl Into<String>) -> PowerError {
    PowerError::Unsupported(message.into())
}

fn conflict(message: impl Into<String>) -> PowerError {
    PowerError::Conflict(message.into())
}

/// Positive area in common.
fn overlaps(a: &Rect, b: &Rect) -> bool {
    a[0].max(b[0]) < a[2].min(b[2]) && a[1].max(b[1]) < a[3].min(b[3])
}

fn doubled([x0, y0, x1, y1]: [i64; 4]) -> Rect {
    [x0, y0, x1, y1].map(|v| 2 * i128::from(v))
}

fn bounding(points: impl IntoIterator<Item = (i128, i128)>) -> Option<Rect> {
    points.into_iter().fold(None, |acc, (x, y)| {
        Some(match acc {
            None => [x, y, x, y],
            Some([a, b, c, d]) => [a.min(x), b.min(y), c.max(x), d.max(y)],
        })
    })
}

fn coordinate(value: i128) -> Result<i64> {
    i64::try_from(value).map_err(|_| unsupported("a coordinate exceeds the DEF range"))
}

/// A row as the grid sees it.
struct RowBox {
    name: String,
    x: (i64, i64),
    y: (i64, i64),
    flipped: bool,
    site: String,
}

/// A rail or a strap.
struct Wire {
    /// The index of the supply.
    supply: usize,
    layer: usize,
    horizontal: bool,
    /// The centre line: y of a horizontal wire, x of a vertical one.
    at: i64,
    span: (i64, i64),
    width: i64,
    strap: bool,
    label: String,
}

impl Wire {
    fn metal(&self) -> Metal {
        Metal {
            layer: self.layer,
            net: self.supply,
            rect: self.rect(),
            rule_width: 2 * i128::from(self.width),
            wired: true,
        }
    }

    /// The drawn metal, in doubled units.
    fn rect(&self) -> Rect {
        let at = 2 * i128::from(self.at);
        let half = i128::from(self.width);
        let (low, high) = (2 * i128::from(self.span.0), 2 * i128::from(self.span.1));
        if self.horizontal {
            [low, at - half, high, at + half]
        } else {
            [at - half, low, at + half, high]
        }
    }
}

/// A requested name: a fixed via, or a rule to generate vias from.
struct ViaSource<'a> {
    name: String,
    conductors: (usize, usize),
    form: ViaForm<'a>,
}

enum ViaForm<'a> {
    Fixed(Vec<(usize, Rect)>),
    Rule(&'a ViaRule),
}

/// The most cut rows or columns of a generated via.
const MAX_ARRAY_SIDE: i64 = 64;

/// A via by its two conductor layers, lower first, with the shapes about its
/// origin in doubled units.
struct ViaKind {
    name: String,
    conductors: (usize, usize),
    shapes: Vec<(usize, Rect)>,
    /// The DEF `VIAS` entry of a via generated from a rule.
    definition: Option<def::Via>,
}

/// One via placed in the grid.
struct Placed {
    supply: usize,
    kind: usize,
    at: (i64, i64),
}

struct Obstacle {
    /// `None` obstructs every layer.
    layer: Option<usize>,
    rect: Rect,
    rule_width: i128,
    spacing: i128,
    name: String,
}

impl Obstacle {
    /// Layer blockages keep the greater of explicit and width-dependent
    /// spacing. A macro footprint can still be abutted on every layer.
    fn extent(&self, metal: &Metal, rules: &RoutingSpacing) -> Option<(Rect, i128)> {
        let Some(layer) = self.layer else {
            return Some((self.rect, 0));
        };
        if layer != metal.layer {
            return None;
        }
        let grow = self
            .spacing
            .max(rules.between_widths(metal.rule_width, self.rule_width));
        let [a, b, c, d] = self.rect;
        Some(([a - grow, b - grow, c + grow, d + grow], grow))
    }
}

fn layer_index(technology: &Technology, name: &str) -> Result<usize> {
    technology
        .layers
        .iter()
        .position(|layer| layer.name == name)
        .ok_or_else(|| PowerError::UnknownLayer(name.to_owned()))
}

/// The index, direction and minimum width of a routing layer.
fn routing(technology: &Technology, name: &str) -> Result<(usize, Direction, i64)> {
    let index = layer_index(technology, name)?;
    match &technology.layers[index].kind {
        LayerKind::Routing(routing) => Ok((index, routing.direction, routing.width)),
        _ => Err(PowerError::IncompatibleLayer {
            layer: name.to_owned(),
            reason: "it is not a ROUTING layer",
        }),
    }
}

fn check_width(what: &str, width: i64, minimum: i64) -> Result<()> {
    if width <= 0 || width % 2 != 0 || width < minimum || width > MAX_LENGTH {
        return Err(PowerError::InvalidDimension(format!(
            "{what} width {width} must be even, positive and at least the layer's WIDTH {minimum}"
        )));
    }
    Ok(())
}

/// The requested supplies, checked.
fn check_supplies(request: &Request) -> Result<()> {
    let count = |purpose| {
        request
            .supplies
            .iter()
            .filter(|s| s.purpose == purpose)
            .count()
    };
    if request.supplies.len() != 2 || count(Use::Power) != 1 || count(Use::Ground) != 1 {
        return Err(PowerError::Request(
            "supplies must name one POWER and one GROUND net".to_owned(),
        ));
    }
    if request.supplies[0].net == request.supplies[1].net {
        return Err(PowerError::Request(
            "the two supplies must have different net names".to_owned(),
        ));
    }
    for supply in &request.supplies {
        def::checked_identifier(&supply.net)
            .map_err(|error| PowerError::Request(error.to_string()))?;
    }
    Ok(())
}

fn rows(design: &Design, technology: &Technology) -> Result<Vec<RowBox>> {
    if design.rows.is_empty() {
        return Err(unsupported("the design has no ROW"));
    }
    design
        .rows
        .iter()
        .map(|row| {
            let site = technology
                .sites
                .iter()
                .find(|site| site.name == row.site)
                .ok_or_else(|| {
                    unsupported(format!("row {} uses unknown site {}", row.name, row.site))
                })?;
            let (count, stacked) = row.repeat.map_or((1, 1), |repeat| repeat.count);
            if stacked != 1 || count < 1 {
                return Err(unsupported(format!("row {} is not horizontal", row.name)));
            }
            let flipped = match row.orientation {
                Orientation::N | Orientation::FN => false,
                Orientation::S | Orientation::FS => true,
                _ => {
                    return Err(unsupported(format!("row {} is rotated", row.name)));
                }
            };
            let (width, height) = site.size;
            let step = row
                .repeat
                .and_then(|repeat| repeat.step)
                .map_or(width, |step| step.0);
            if count > 1 && step != width {
                return Err(unsupported(format!(
                    "row {} has a STEP other than its site width",
                    row.name
                )));
            }
            let (x, y) = row.origin;
            let right = coordinate(i128::from(x) + i128::from(count) * i128::from(width))?;
            let top = coordinate(i128::from(y) + i128::from(height))?;
            Ok(RowBox {
                name: row.name.clone(),
                x: (x, right),
                y: (y, top),
                flipped,
                site: row.site.clone(),
            })
        })
        .collect()
}

/// Which supply `use` of a LEF pin belongs to.
fn supply_of(request: &Request, purpose: PinUse) -> Option<usize> {
    let wanted = match purpose {
        PinUse::Power => Use::Power,
        PinUse::Ground => Use::Ground,
        PinUse::Signal | PinUse::Analog | PinUse::Clock => return None,
    };
    request.supplies.iter().position(|s| s.purpose == wanted)
}

/// Which horizontal rail rectangles touch this pin shape over area or an edge.
/// The rail rectangles are in doubled DBU relative to the LEF origin.
fn rail_contacts(shape: &Shape, rails: [Rect; 2]) -> [bool; 2] {
    let vertices = || {
        shape
            .vertices()
            .map(|(x, y)| (2 * i128::from(x), 2 * i128::from(y)))
    };
    let Some(bounds) = bounding(vertices()) else {
        return [false; 2];
    };
    rails.map(|rail| {
        if !metal_contact(&bounds, &rail) {
            return false;
        }
        let [left, bottom, right, top] = rail;
        if matches!(shape, Shape::Rect(..))
            || (left <= bounds[0] && bottom <= bounds[1] && right >= bounds[2] && top >= bounds[3])
        {
            return true;
        }
        // A polygon that meets the rail without lying wholly inside it
        // shares positive length with at least one of the rail's edges.
        let points: Vec<_> = vertices().collect();
        polygon_meets_span(&points, bottom, left, right, false)
            || polygon_meets_span(&points, top, left, right, false)
            || polygon_meets_span(&points, left, bottom, top, true)
            || polygon_meets_span(&points, right, bottom, top, true)
    })
}

/// The supply on the bottom edge of an unflipped row, read from the rail-layer
/// supply pins of the cells.
fn bottom_supply(
    design: &Design,
    technology: &Technology,
    request: &Request,
    rows: &[RowBox],
) -> Result<usize> {
    let sites: HashSet<&str> = rows.iter().map(|row| row.site.as_str()).collect();
    let fits = |m: &&Macro| {
        matches!(m.class, MacroClass::Core(_))
            && m.site.as_deref().is_some_and(|s| sites.contains(s))
    };
    let used: HashSet<&str> = design.components.iter().map(|c| c.model.as_str()).collect();
    let mut cells: Vec<&Macro> = technology
        .macros
        .iter()
        .filter(fits)
        .filter(|m| used.contains(m.name.as_str()))
        .collect();
    if cells.is_empty() {
        cells = technology.macros.iter().filter(fits).collect();
    }
    let mut bottom = [false; 2];
    let half_width = i128::from(request.rails.width); // doubled DBU
    for cell in cells {
        let Some(size) = cell.size else {
            continue;
        };
        // Candidate rails across an upright cell in its LEF coordinate system.
        let [ox, oy, width, height] = doubled([cell.origin.0, cell.origin.1, size.0, size.1]);
        let (left, right) = (-ox, width - ox);
        let rails = [-oy, height - oy].map(|y| [left, y - half_width, right, y + half_width]);
        for pin in &cell.pins {
            let Some(supply) = supply_of(request, pin.purpose) else {
                continue;
            };
            for geometry in pin.ports.iter().flat_map(|port| &port.geometry) {
                if geometry.layer != request.rails.layer {
                    continue;
                }
                for shape in &geometry.shapes {
                    let [lower, upper] = rail_contacts(shape, rails);
                    bottom[supply] |= lower;
                    bottom[1 - supply] |= upper;
                }
            }
        }
    }
    match bottom {
        [true, false] => Ok(0),
        [false, true] => Ok(1),
        [true, true] => Err(unsupported(
            "the cells do not agree on which supply is on the bottom edge of a row",
        )),
        [false, false] => Err(unsupported(format!(
            "no cell has a supply pin touching a row edge rail on {}",
            request.rails.layer
        ))),
    }
}

/// A chain of vias stacked at a crossing, and its physical components in
/// coordinates relative to the crossing.
struct ViaChain {
    kinds: Vec<usize>,
    components: Vec<Vec<(usize, Rect)>>,
}

impl ViaChain {
    fn joins(&self, horizontal: &Wire, vertical: &Wire) -> bool {
        let x = 2 * i128::from(vertical.at);
        let y = 2 * i128::from(horizontal.at);
        let relative = |wire: &Wire| {
            let [a, b, c, d] = wire.rect();
            [a - x, b - y, c - x, d - y]
        };
        let h = relative(horizontal);
        let v = relative(vertical);
        self.components.iter().any(|pads| {
            let reaches = |layer: usize, wire: Rect| {
                pads.iter()
                    .any(|(l, pad)| *l == layer && metal_contact(pad, &wire))
            };
            reaches(horizontal.layer, h) && reaches(vertical.layer, v)
        })
    }
}

/// The layer pair of a crossing, lower first, and the x and y extent its
/// wires share: the vertical wire's width and the horizontal wire's.
type Crossing = (usize, usize, i64, i64);

fn crossing(horizontal: &Wire, vertical: &Wire) -> Crossing {
    let (a, b) = (horizontal.layer, vertical.layer);
    (a.min(b), a.max(b), vertical.width, horizontal.width)
}

/// The via chains the request's vias form, and their checks.
struct Vias {
    kinds: Vec<ViaKind>,
    /// The kinds that join the layers of a crossing, stacked from the lower.
    chains: BTreeMap<Crossing, ViaChain>,
}

fn via_sources<'a>(
    design: &Design,
    technology: &'a Technology,
    request: &Request,
) -> Result<Vec<ViaSource<'a>>> {
    let mut sources: Vec<ViaSource> = Vec::new();
    for name in &request.vias {
        let (mut conductors, form) =
            if let Some(via) = technology.vias.iter().find(|via| via.name == *name) {
                if design.vias.iter().any(|via| via.name == *name) {
                    return Err(conflict(format!(
                        "the DEF defines its own via {name}, which would replace the LEF via"
                    )));
                }
                let shapes = lef_via_shapes(via, technology, design.scale)
                    .map_err(|(_, message)| PowerError::IncompatibleVia(message))?;
                let conductors: Vec<usize> = shapes
                    .iter()
                    .map(|&(layer, _)| layer)
                    .filter(|&layer| !matches!(technology.layers[layer].kind, LayerKind::Cut(_)))
                    .collect();
                (conductors, ViaForm::Fixed(shapes))
            } else if let Some(rule) = technology.via_rules.iter().find(|r| r.name == *name) {
                if rule.routing.iter().any(|side| side.width.is_some()) {
                    return Err(PowerError::IncompatibleVia(format!(
                        "{name} has a WIDTH range, which the stage does not apply"
                    )));
                }
                let conductors = rule
                    .routing
                    .iter()
                    .map(|side| layer_index(technology, &side.name))
                    .collect::<Result<_>>()?;
                (conductors, ViaForm::Rule(rule))
            } else {
                return Err(PowerError::UnknownVia(name.clone()));
            };
        conductors.sort_unstable();
        conductors.dedup();
        let &[low, high] = conductors.as_slice() else {
            return Err(PowerError::IncompatibleVia(format!(
                "{name} does not join two conductor layers"
            )));
        };
        if let Some(other) = sources.iter().find(|k| k.conductors == (low, high)) {
            return Err(PowerError::IncompatibleVia(format!(
                "{} and {name} join the same layers",
                other.name
            )));
        }
        sources.push(ViaSource {
            name: name.clone(),
            conductors: (low, high),
            form,
        });
    }
    Ok(sources)
}

/// The cut spacing the `ARRAYSPACING` of a cut layer asks of an array whose
/// shorter side has `cuts` cuts: zero when it governs no such array.
/// `LONGARRAY` and `WIDTH` only narrow where a statement applies, so ignoring
/// them errs towards the wider spacing, as does taking the largest
/// `arraySpacing` for every cut, which also keeps sub-arrays that far apart.
fn array_spacing(layer: &LayerKind, cuts: i64) -> i64 {
    let LayerKind::Cut(layer) = layer else {
        return 0;
    };
    let needed = layer.array_spacing.iter().filter_map(|rule| {
        let governing = rule.arrays.iter().filter(|&&(from, _)| cuts >= from);
        let widest = governing.map(|&(_, spacing)| spacing).max()?;
        Some(widest.max(rule.cut_spacing))
    });
    needed.max().unwrap_or(0)
}

/// The array a rule gives a crossing of `width` by `height`: as many cuts
/// each way as fit with the rule's enclosures on both conductors, and at
/// least one.
fn generated_via(
    rule: &ViaRule,
    technology: &Technology,
    (width, height): (i64, i64),
) -> Result<(def::Via, Vec<(usize, Rect)>)> {
    let invalid = || {
        PowerError::IncompatibleVia(format!(
            "{} gives no cut array: its cut RECT, SPACING or ENCLOSURE cannot be built",
            rule.name
        ))
    };
    let [a, b] = [&rule.routing[0], &rule.routing[1]];
    let (bottom, top) = if layer_index(technology, &a.name)? < layer_index(technology, &b.name)? {
        (a, b)
    } else {
        (b, a)
    };
    let [(x0, y0), (x1, y1)] = rule.cut.rect;
    let cut = (
        x1.checked_sub(x0).ok_or_else(invalid)?.saturating_abs(),
        y1.checked_sub(y0).ok_or_else(invalid)?.saturating_abs(),
    );
    let enclosure = [bottom.enclosure, top.enclosure];
    // The count along one side and the edge-to-edge spacing of its cuts,
    // which is at least `least`.
    let side = |length: i64, cut: i64, pitch: i64, enclosure: i64, least: i64| {
        let sizes = 1..=MAX_LENGTH;
        if !sizes.contains(&cut)
            || !sizes.contains(&pitch)
            || pitch < cut
            || cut % 2 != 0
            || !(0..=MAX_LENGTH).contains(&enclosure)
            || !(0..=MAX_LENGTH).contains(&least)
        {
            return Err(invalid());
        }
        let spare = length - 2 * enclosure - cut;
        let space = (pitch - cut).max(least);
        let count = (spare.max(0) / (cut + space) + 1).min(MAX_ARRAY_SIDE);
        Ok((count, space))
    };
    let sides = |least| -> Result<_> {
        let across = side(
            width,
            cut.0,
            rule.cut.spacing.0,
            enclosure[0].0.max(enclosure[1].0),
            least,
        )?;
        let along = side(
            height,
            cut.1,
            rule.cut.spacing.1,
            enclosure[0].1.max(enclosure[1].1),
            least,
        )?;
        Ok((across, along))
    };
    let cut_layer = layer_index(technology, &rule.cut.name)?;
    let ((mut columns, mut space_x), (mut rows, mut space_y)) = sides(0)?;
    // An array the layer's ARRAYSPACING governs takes its wider spacing,
    // which may leave room for fewer cuts.
    let least = array_spacing(&technology.layers[cut_layer].kind, columns.min(rows));
    if least > 0 {
        ((columns, space_x), (rows, space_y)) = sides(least)?;
    }
    let layers = [&bottom.name, &rule.cut.name, &top.name];
    // Every via of a rule has its cut size and enclosures, so rows, columns
    // and any widened spacing tell two definitions apart.
    let mut name = format!("{}_{rows}x{columns}", rule.name);
    if (space_x, space_y) != (rule.cut.spacing.0 - cut.0, rule.cut.spacing.1 - cut.1) {
        name = format!("{name}_{space_x}x{space_y}");
    }
    let definition = def::Via {
        name,
        definition: ViaDefinition::Generated(Box::new(def::GeneratedVia {
            rule: rule.name.clone(),
            cut_size: cut,
            layers: layers.map(Clone::clone),
            cut_spacing: (space_x, space_y),
            enclosure,
            row_col: Some((rows, columns)),
            origin: None,
            offset: None,
            pattern: None,
        })),
    };
    // Doubled units: the array's half extent is its full extent in DBU.
    let half_x =
        i128::from(columns) * i128::from(cut.0) + i128::from(columns - 1) * i128::from(space_x);
    let half_y = i128::from(rows) * i128::from(cut.1) + i128::from(rows - 1) * i128::from(space_y);
    let mut shapes = Vec::new();
    for row in 0..i128::from(rows) {
        for column in 0..i128::from(columns) {
            let x = -half_x + 2 * column * i128::from(cut.0 + space_x);
            let y = -half_y + 2 * row * i128::from(cut.1 + space_y);
            shapes.push((
                cut_layer,
                [x, y, x + 2 * i128::from(cut.0), y + 2 * i128::from(cut.1)],
            ));
        }
    }
    for (conductor, (ex, ey)) in [bottom, top].into_iter().zip(enclosure) {
        let x = half_x + 2 * i128::from(ex);
        let y = half_y + 2 * i128::from(ey);
        shapes.push((layer_index(technology, &conductor.name)?, [-x, -y, x, y]));
    }
    Ok((definition, shapes))
}

/// The vias that lead from `low` up to `high`, stepping upwards only.
fn chain(sources: &[ViaSource], low: usize, high: usize) -> Option<Vec<usize>> {
    if low == high {
        return Some(Vec::new());
    }
    for (index, source) in sources.iter().enumerate() {
        let (from, to) = source.conductors;
        if from == low && to <= high {
            if let Some(mut rest) = chain(sources, to, high) {
                rest.insert(0, index);
                return Some(rest);
            }
        }
    }
    None
}

impl Vias {
    /// Chains for every crossing of wires of one net.
    fn new(
        sources: &[ViaSource],
        crossings: &BTreeSet<Crossing>,
        design: &Design,
        technology: &Technology,
    ) -> Result<Self> {
        let mut kinds: Vec<ViaKind> = Vec::new();
        let mut names: HashMap<String, usize> = HashMap::new();
        let mut chains = BTreeMap::new();
        let mut used = vec![false; sources.len()];
        for &key in crossings {
            let (low, high, width, height) = key;
            let found = chain(sources, low, high).ok_or_else(|| {
                PowerError::IncompatibleVia(format!(
                    "no chain of the requested vias joins {} and {}",
                    technology.layers[low].name, technology.layers[high].name
                ))
            })?;
            let mut stack = Vec::with_capacity(found.len());
            for index in found {
                used[index] = true;
                let source = &sources[index];
                let (definition, shapes) = match &source.form {
                    ViaForm::Fixed(shapes) => (None, shapes.clone()),
                    ViaForm::Rule(rule) => {
                        let (via, shapes) = generated_via(rule, technology, (width, height))?;
                        (Some(via), shapes)
                    }
                };
                let name = definition
                    .as_ref()
                    .map_or_else(|| source.name.clone(), |via| via.name.clone());
                let kind = match names.get(&name) {
                    Some(&kind) => kind,
                    None => {
                        if definition.is_some()
                            && (design.vias.iter().any(|via| via.name == name)
                                || technology.vias.iter().any(|via| via.name == name))
                        {
                            return Err(conflict(format!(
                                "a via named {name} already exists, so none can be generated"
                            )));
                        }
                        names.insert(name.clone(), kinds.len());
                        kinds.push(ViaKind {
                            name,
                            conductors: source.conductors,
                            shapes,
                            definition,
                        });
                        kinds.len() - 1
                    }
                };
                stack.push(kind);
            }
            let components = via_stack_components(
                stack.iter().map(|&i| kinds[i].shapes.as_slice()),
                technology,
            );
            chains.insert(
                key,
                ViaChain {
                    kinds: stack,
                    components,
                },
            );
        }
        if let Some(index) = used.iter().position(|used| !used) {
            return Err(PowerError::IncompatibleVia(format!(
                "{} joins no layers that the rails and straps need joined",
                sources[index].name
            )));
        }
        Ok(Self { kinds, chains })
    }
}

/// The footprint of a placed component.
fn footprint(technology: &Technology, component: &Component) -> Result<Option<Rect>> {
    let Some(at) = component.placement.position() else {
        return Ok(None);
    };
    let (width, height) = technology
        .macro_by_name(&component.model)
        .and_then(|m| m.size)
        .ok_or_else(|| unsupported(format!("cell {} has no SIZE", component.model)))?;
    let (width, height) = if at.orientation.swaps_axes() {
        (height, width)
    } else {
        (width, height)
    };
    let (x, y) = at.location;
    let right = coordinate(i128::from(x) + i128::from(width))?;
    let top = coordinate(i128::from(y) + i128::from(height))?;
    Ok(Some(doubled([x, y, right, top])))
}

fn is_macro_block(macro_: &Macro) -> bool {
    !matches!(macro_.class, MacroClass::Core(_) | MacroClass::Endcap(_))
}

/// Blockages and macro footprints.
fn obstacles(design: &Design, technology: &Technology) -> Result<Vec<Obstacle>> {
    let mut found = Vec::new();
    for (index, blockage) in design.blockages.iter().enumerate() {
        let Blockage::Layer(blockage) = blockage else {
            continue;
        };
        if blockage.except_pg_net
            || matches!(
                blockage.purpose,
                Some(BlockagePurpose::Slots | BlockagePurpose::Fills)
            )
        {
            continue;
        }
        let layer = layer_index(technology, &blockage.layer)?;
        let grow = match blockage.rule {
            Some(PinRule::Spacing(spacing)) => 2 * i128::from(spacing),
            _ => 0,
        };
        for shape in &blockage.shapes {
            let points: Vec<(i64, i64)> = match shape {
                ViaGeometry::Rect(corners) => corners.to_vec(),
                ViaGeometry::Polygon(points) => points.clone(),
            };
            let points: Vec<_> = points
                .into_iter()
                .map(|(x, y)| (2 * i128::from(x), 2 * i128::from(y)))
                .collect();
            let Some(bounds) = bounding(points.iter().copied()) else {
                continue;
            };
            let parts = match shape {
                ViaGeometry::Polygon(_) => slabs(&points),
                ViaGeometry::Rect(_) => None,
            }
            .unwrap_or_else(|| vec![bounds]);
            found.extend(parts.into_iter().map(|rect| Obstacle {
                layer: Some(layer),
                rect,
                rule_width: effective_width(blockage.rule.as_ref(), rect_width(bounds)),
                spacing: grow,
                name: format!("blockage {index} on {}", blockage.layer),
            }));
        }
    }
    for component in &design.components {
        if technology
            .macro_by_name(&component.model)
            .is_some_and(is_macro_block)
        {
            found.extend(footprint(technology, component)?.map(|rect| Obstacle {
                layer: None,
                rect,
                rule_width: 0,
                spacing: 0,
                name: format!("macro {}", component.name),
            }));
        }
    }
    Ok(found)
}

/// The parts of `span` that are free of the obstacles of a rail.
fn cut(wire: &Wire, field: &Field) -> Vec<(i64, i64)> {
    let metal = wire.metal();
    let mut blocked: Vec<(i128, i128)> = field
        .obstacles
        .iter()
        .filter_map(|o| o.extent(&metal, &field.rules[wire.layer]))
        .filter(|(rect, _)| overlaps(&metal.rect, rect))
        .map(|(rect, _)| (rect[0].div_euclid(2), (rect[2] + 1).div_euclid(2)))
        .collect();
    blocked.sort_unstable();
    let mut free = Vec::new();
    let mut low = i128::from(wire.span.0);
    let end = i128::from(wire.span.1);
    for (from, to) in blocked {
        if from > low {
            free.push((low, from.min(end)));
        }
        low = low.max(to);
    }
    if low < end {
        free.push((low, end));
    }
    // Both ends lie within the span, so they fit.
    free.into_iter()
        .filter(|(a, b)| a < b)
        .map(|(a, b)| (a as i64, b as i64))
        .collect()
}

/// The x range a row puts on a rail, and the row's name.
type RowRange<'a> = (i64, i64, &'a str);

fn rail_wires(
    rows: &[RowBox],
    bottom: usize,
    layer: usize,
    request: &Request,
    field: &Field,
) -> Result<Vec<Wire>> {
    let rail = |at, supply, span, names: &str| Wire {
        supply,
        layer,
        horizontal: true,
        at,
        span,
        width: request.rails.width,
        strap: false,
        label: format!("the rail of row {names} at y {at}"),
    };
    // (y, supply) to the row ranges on it, with the rows' names.
    let mut edges: BTreeMap<(i64, usize), Vec<RowRange>> = BTreeMap::new();
    for row in rows {
        let low = if row.flipped { 1 - bottom } else { bottom };
        for (y, supply) in [(row.y.0, low), (row.y.1, 1 - low)] {
            let wire = rail(y, supply, row.x, &row.name);
            let spans = cut(&wire, field);
            if spans.is_empty() {
                return Err(PowerError::Obstructed {
                    net: request.supplies[supply].net.clone(),
                    wire: wire.label,
                    obstacle: "obstructions covering its entire span".to_owned(),
                });
            }
            edges.entry((y, supply)).or_default().extend(
                spans
                    .into_iter()
                    .map(|(low, high)| (low, high, row.name.as_str())),
            );
        }
    }
    let mut wires = Vec::new();
    for ((y, supply), mut ranges) in edges {
        ranges.sort_unstable();
        let mut merged: Vec<(i64, i64, Vec<&str>)> = Vec::new();
        for (low, high, name) in ranges {
            match merged.last_mut() {
                Some(last) if low <= last.1 => {
                    last.1 = last.1.max(high);
                    last.2.push(name);
                }
                _ => merged.push((low, high, vec![name])),
            }
        }
        for (low, high, names) in merged {
            wires.push(rail(y, supply, (low, high), &names.join(", ")));
        }
    }
    Ok(wires)
}

fn strap_wires(
    technology: &Technology,
    request: &Request,
    strap: &Strap,
    rows: Rect,
    die: Rect,
    wires: &mut Vec<Wire>,
) -> Result<()> {
    let supply = request
        .supplies
        .iter()
        .position(|s| s.net == strap.net)
        .ok_or_else(|| {
            PowerError::Request(format!("a strap names {}, which is no supply", strap.net))
        })?;
    let (layer, direction, minimum) = routing(technology, &strap.layer)?;
    if strap.layer == request.rails.layer {
        return Err(PowerError::IncompatibleLayer {
            layer: strap.layer.clone(),
            reason: "straps cannot share the rail layer",
        });
    }
    let horizontal = match direction {
        Direction::Horizontal => true,
        Direction::Vertical => false,
        Direction::Diag45 | Direction::Diag135 => {
            return Err(PowerError::IncompatibleLayer {
                layer: strap.layer.clone(),
                reason: "straps need a horizontal or vertical layer",
            })
        }
    };
    check_width("strap", strap.width, minimum)?;
    let dimension = |message: String| Err(PowerError::InvalidDimension(message));
    if strap.pitch <= strap.width || strap.pitch > MAX_LENGTH {
        return dimension(format!(
            "strap pitch {} must exceed the strap width {}",
            strap.pitch, strap.width
        ));
    }
    if strap.offset < 0 || strap.offset > MAX_LENGTH {
        return dimension(format!(
            "strap offset {} must not be negative",
            strap.offset
        ));
    }
    // The axis the straps are spaced along, and the one they run along.
    let (across, along) = if horizontal { (1, 0) } else { (0, 1) };
    let mut at = rows[across] / 2 + i128::from(strap.offset);
    if at > rows[across + 2] / 2 {
        return dimension(format!(
            "strap offset {} puts no strap of {} over the rows",
            strap.offset, strap.net
        ));
    }
    while at <= rows[across + 2] / 2 {
        if 2 * at - i128::from(strap.width) < die[across]
            || 2 * at + i128::from(strap.width) > die[across + 2]
        {
            return dimension(format!(
                "the {} strap of {} at {at} reaches past the die",
                strap.layer, strap.net
            ));
        }
        let at_dbu = coordinate(at)?;
        let axis = if horizontal { "y" } else { "x" };
        wires.push(Wire {
            supply,
            layer,
            horizontal,
            at: at_dbu,
            span: (coordinate(die[along] / 2)?, coordinate(die[along + 2] / 2)?),
            width: strap.width,
            strap: true,
            label: format!("the {} strap at {axis} {at_dbu}", strap.layer),
        });
        if wires.len() > MAX_WIRES {
            return dimension(format!("the request makes more than {MAX_WIRES} wires"));
        }
        at += i128::from(strap.pitch);
    }
    Ok(())
}

/// Place each required via stack after checking that its metal connects
/// the two particular wires at this crossing.
fn connect(
    wires: &[Wire],
    vias: &Vias,
    request: &Request,
    technology: &Technology,
) -> Result<Vec<Placed>> {
    let mut placed = Vec::new();
    // The via of each supply, layer pair and location, by its place in `placed`.
    let mut seen = HashMap::new();
    let (horizontal, vertical): (Vec<_>, Vec<_>) = wires.iter().partition(|wire| wire.horizontal);
    if horizontal.len().saturating_mul(vertical.len()) > 100 * MAX_WIRES {
        return Err(PowerError::InvalidDimension(
            "the request makes too many crossings".to_owned(),
        ));
    }
    for a in horizontal {
        for b in &vertical {
            let crosses = a.supply == b.supply
                && (a.span.0..=a.span.1).contains(&b.at)
                && (b.span.0..=b.span.1).contains(&a.at);
            if !crosses {
                continue;
            }
            if a.layer == b.layer {
                continue;
            }
            let stack = &vias.chains[&crossing(a, b)];
            if !stack.joins(a, b) {
                let names: Vec<_> = stack
                    .kinds
                    .iter()
                    .map(|&i| vias.kinds[i].name.as_str())
                    .collect();
                return Err(PowerError::Unconnected {
                    net: request.supplies[a.supply].net.clone(),
                    wire: format!(
                        "via {} at {} {} between {} and {}",
                        names.join("/"),
                        b.at,
                        a.at,
                        a.label,
                        b.label
                    ),
                });
            }
            for &kind in &stack.kinds {
                let key = (a.supply, vias.kinds[kind].conductors, b.at, a.at);
                let Some(&index) = seen.get(&key) else {
                    seen.insert(key, placed.len());
                    placed.push(Placed {
                        supply: a.supply,
                        kind,
                        at: (b.at, a.at),
                    });
                    continue;
                };
                // Wires of different widths ask for different arrays here.
                // One array serves both when its metal holds the other's.
                let old: &mut Placed = &mut placed[index];
                if covers(&vias.kinds[kind], &vias.kinds[old.kind]) {
                    old.kind = kind;
                } else if !covers(&vias.kinds[old.kind], &vias.kinds[kind]) {
                    return Err(PowerError::IncompatibleVia(format!(
                        "{} and {} are both needed at {} {}, and neither holds the other",
                        vias.kinds[old.kind].name, vias.kinds[kind].name, b.at, a.at
                    )));
                }
            }
        }
    }
    check_arrays(&placed, &vias.kinds, technology)?;
    Ok(placed)
}

/// Whether every pad of `inner` lies within a pad of `outer` on its layer.
fn covers(outer: &ViaKind, inner: &ViaKind) -> bool {
    let conductor = |layer: usize| layer == inner.conductors.0 || layer == inner.conductors.1;
    inner
        .shapes
        .iter()
        .filter(|&&(layer, _)| conductor(layer))
        .all(|&(layer, b)| {
            outer.shapes.iter().any(|&(other, a)| {
                other == layer && a[0] <= b[0] && a[1] <= b[1] && a[2] >= b[2] && a[3] >= b[3]
            })
        })
}

/// Refuses generated arrays of one cut layer, at different crossings, whose
/// cuts come closer than the widest spacing of any of them, or than the
/// layer's `ARRAYSPACING` asks of any array: neighbours can together make a
/// larger array than either is.
///
/// An array whose own cuts are closer than that `ARRAYSPACING` asks must not
/// become part of a larger one at all. LEF gives no distance within which
/// cuts count as one array, and a DRC deck may group them beyond the spacing
/// (GF180MCU's does up to 0.40 um against 0.36), so twice the spacing is kept.
fn check_arrays(placed: &[Placed], kinds: &[ViaKind], technology: &Technology) -> Result<()> {
    let mut arrays = Vec::new();
    // The clearance along x and y of each cut layer, in doubled units.
    let mut reaches = BTreeMap::new();
    for via in placed {
        let kind = &kinds[via.kind];
        let Some(ViaDefinition::Generated(made)) =
            kind.definition.as_ref().map(|via| &via.definition)
        else {
            continue;
        };
        let cuts = || {
            pads(via, kinds)
                .filter(|&(layer, _)| layer != kind.conductors.0 && layer != kind.conductors.1)
        };
        let Some(layer) = cuts().next().map(|(layer, _)| layer) else {
            continue;
        };
        let Some(extent) = bounding(cuts().flat_map(|(_, r)| [(r[0], r[1]), (r[2], r[3])])) else {
            continue;
        };
        let governed = array_spacing(&technology.layers[layer].kind, i64::MAX);
        let (space_x, space_y) = made.cut_spacing;
        let least = if space_x.min(space_y) < governed {
            2 * governed
        } else {
            governed
        };
        let own = |space: i64| 2 * i128::from(space.max(least));
        let reach = reaches.entry(layer).or_insert((0, 0));
        *reach = (own(space_x).max(reach.0), own(space_y).max(reach.1));
        arrays.push((layer, extent, via));
    }
    arrays.sort_unstable_by_key(|&(layer, extent, _)| (layer, extent));
    for (index, &(layer, a, first)) in arrays.iter().enumerate() {
        let (x, y) = reaches[&layer];
        for &(other, b, second) in &arrays[index + 1..] {
            // Sorted by their left edges: none further on is nearer.
            if other != layer || b[0] >= a[2] + x {
                break;
            }
            if b[1] < a[3] + y && a[1] < b[3] + y {
                return Err(PowerError::IncompatibleVia(format!(
                    "the cuts of {} at {} {} and {} at {} {} are too close",
                    kinds[first.kind].name,
                    first.at.0,
                    first.at.1,
                    kinds[second.kind].name,
                    second.at.0,
                    second.at.1
                )));
            }
        }
    }
    Ok(())
}

/// Metal the grid must keep off, and which supply may touch it.
struct Foreign {
    layer: usize,
    rect: Rect,
    rule_width: i128,
    /// The supply whose metal may touch this.
    allowed: Option<usize>,
    /// Whether contact at an edge is a fault, rather than only overlap.
    conducts: bool,
    name: String,
}

/// The cells' pins and obstructions, and the routes and pins of other nets.
fn foreign(design: &Design, technology: &Technology, request: &Request) -> Result<Vec<Foreign>> {
    let mut found = Vec::new();
    for component in &design.components {
        let (Some(at), Some(macro_)) = (
            component.placement.position(),
            technology.macro_by_name(&component.model),
        ) else {
            continue;
        };
        let size = macro_
            .size
            .ok_or_else(|| unsupported(format!("cell {} has no SIZE", component.model)))?;
        let place = |(x, y): (i64, i64)| {
            on_component(
                at.orientation,
                at.location,
                size,
                macro_.origin,
                (2 * i128::from(x), 2 * i128::from(y)),
            )
        };
        let mut add = |layer: &str, shape: &Shape, allowed, conducts, name: &str| -> Result<()> {
            let layer = layer_index(technology, layer)?;
            let points: Vec<_> = shape.vertices().map(place).collect();
            let Some(bounds) = bounding(points.iter().copied()) else {
                return Ok(());
            };
            let parts = match shape {
                Shape::Polygon(_) => slabs(&points),
                Shape::Rect(..) => None,
            }
            .unwrap_or_else(|| vec![bounds]);
            found.extend(parts.into_iter().map(|rect| Foreign {
                layer,
                rect,
                rule_width: rect_width(bounds),
                allowed,
                conducts,
                name: name.to_owned(),
            }));
            Ok(())
        };
        // A macro footprint blocks overlap, but an exposed pin also conducts
        // along its edge.
        for pin in &macro_.pins {
            let name = format!("pin {}/{}", component.name, pin.name);
            for geometry in pin.ports.iter().flat_map(|port| &port.geometry) {
                for shape in &geometry.shapes {
                    let allowed = supply_of(request, pin.purpose);
                    add(&geometry.layer, shape, allowed, true, &name)?;
                }
            }
        }
        let name = format!("an obstruction of {}", component.name);
        for geometry in &macro_.obstructions {
            for shape in &geometry.shapes {
                add(&geometry.layer, shape, None, false, &name)?;
            }
        }
    }
    // A port that is not placed has shapes and no metal.
    let mut placed = design.clone();
    for pin in &mut placed.pins {
        pin.ports
            .retain(|port| port.placement != Placement::Unplaced);
    }
    let metal = placement_metal(&placed, technology).map_err(|(net, reason)| {
        unsupported(format!("cannot read the metal of {net}: {reason}"))
    })?;
    for shape in metal {
        let layer = layer_index(technology, shape.layer)?;
        let allowed = request.supplies.iter().position(|s| s.net == shape.net);
        for rule_width in std::iter::once(shape.rule_width).chain(shape.other_widths) {
            found.push(Foreign {
                layer,
                rect: shape.rect,
                rule_width,
                allowed,
                conducts: true,
                name: format!("the metal of net {}", shape.net),
            });
        }
    }
    Ok(found)
}

/// Clearance checks shared by the initial grid and its minimum-area patches.
struct Field {
    obstacles: Vec<Obstacle>,
    rules: Vec<RoutingSpacing>,
    /// Per layer: foreign shapes by their lower edge, and the greatest height.
    by_layer: HashMap<usize, (Vec<Foreign>, i128)>,
}

impl Field {
    fn new(design: &Design, technology: &Technology) -> Result<Self> {
        let mut rules = Vec::new();
        for layer in &technology.layers {
            rules.push(match &layer.kind {
                LayerKind::Routing(routing) => {
                    for rule in &routing.spacing_ranges {
                        rule.validate()
                            .map_err(|why| unsupported(format!("{}: {why}", layer.name)))?;
                    }
                    RoutingSpacing::ranges_only(routing)
                }
                _ => RoutingSpacing::default(),
            });
        }
        Ok(Self {
            obstacles: obstacles(design, technology)?,
            rules,
            by_layer: HashMap::new(),
        })
    }

    fn index_foreign(&mut self, foreign: Vec<Foreign>) {
        for shape in foreign {
            let (list, tallest) = self.by_layer.entry(shape.layer).or_default();
            *tallest = (*tallest).max(shape.rect[3] - shape.rect[1]);
            list.push(shape);
        }
        for (list, _) in self.by_layer.values_mut() {
            list.sort_by_key(|shape| shape.rect[1]);
        }
    }

    /// A zero spacing still forbids contact between conductors on different nets.
    fn violated_spacing(
        &self,
        metal: &Metal,
        rect: &Rect,
        width: i128,
        conducts: bool,
    ) -> Option<i128> {
        let spacing = self.rules[metal.layer].between_widths(metal.rule_width, width);
        let (dx, dy) = gap(&metal.rect, rect);
        (dx.max(dy) < spacing.max(i128::from(conducts))).then_some(spacing)
    }

    /// The first obstruction and the clearance it requires in doubled DBU.
    fn blocking(&self, metal: &Metal) -> Option<(&str, i128)> {
        let rules = &self.rules[metal.layer];
        for obstacle in &self.obstacles {
            if let Some((_, spacing)) = obstacle
                .extent(metal, rules)
                .filter(|(r, _)| overlaps(&metal.rect, r))
            {
                return Some((&obstacle.name, spacing));
            }
        }
        let (list, tallest) = self.by_layer.get(&metal.layer)?;
        let reach = rules.radius();
        let first = list.partition_point(|s| s.rect[1] < metal.rect[1] - tallest - reach);
        list[first..]
            .iter()
            .take_while(|s| s.rect[1] <= metal.rect[3] + reach)
            .filter(|other| other.allowed != Some(metal.net))
            .find_map(|other| {
                self.violated_spacing(metal, &other.rect, other.rule_width, other.conducts)
                    .map(|spacing| (other.name.as_str(), spacing))
            })
    }
}

/// The pads and cuts of a placed via, about its crossing.
fn pads<'a>(via: &Placed, kinds: &'a [ViaKind]) -> impl Iterator<Item = (usize, Rect)> + 'a {
    let (x, y) = (2 * i128::from(via.at.0), 2 * i128::from(via.at.1));
    kinds[via.kind]
        .shapes
        .iter()
        .map(move |&(layer, [a, b, c, d])| (layer, [a + x, b + y, c + x, d + y]))
}

/// Every wire, port and via pad against the obstructions, the other metal and
/// the other supply. `ports` are the straps of [`port_straps`].
fn check_clear(
    wires: &[Wire],
    placed: &[Placed],
    kinds: &[ViaKind],
    ports: &[&Wire],
    field: &Field,
    request: &Request,
) -> Result<Vec<Metal>> {
    let mut drawn: Vec<_> = wires.iter().map(|w| (w.metal(), w.label.clone())).collect();
    // A port is its strap's rectangle again, as wide as its shorter side. That
    // is the strap's length where the strap is wider than it is long.
    for strap in ports {
        let metal = strap.metal();
        let rule_width = rect_width(metal.rect);
        if rule_width != metal.rule_width {
            let port = Metal {
                rule_width,
                ..metal
            };
            drawn.push((port, format!("the port over {}", strap.label)));
        }
    }
    for via in placed {
        let kind = &kinds[via.kind];
        let label = format!("via {} at {} {}", kind.name, via.at.0, via.at.1);
        // Each part of a compound pad has the spacing width of the whole pad.
        let (low, high) = kind.conductors;
        let widths = [low, high].map(|layer| {
            bounding(
                kind.shapes
                    .iter()
                    .filter(|s| s.0 == layer)
                    .flat_map(|&(_, [a, b, c, d])| [(a, b), (c, d)]),
            )
            .map_or(0, rect_width)
        });
        for (layer, rect) in pads(via, kinds) {
            let rule_width = if layer == low {
                widths[0]
            } else if layer == high {
                widths[1]
            } else {
                rect_width(rect)
            };
            let metal = Metal {
                net: via.supply,
                layer,
                rect,
                rule_width,
                wired: true,
            };
            drawn.push((metal, label.clone()));
        }
    }
    // Preserve drawing order for patch selection while sweeping by left edge.
    let mut order: Vec<_> = drawn.iter().collect();
    order.sort_by_key(|(m, _)| (m.layer, m.rect[0]));
    for (index, &(metal, label)) in order.iter().enumerate() {
        let blocked = |obstacle: String, spacing: i128| {
            let obstacle = if spacing > 0 {
                format!("the {} DBU keepout around {obstacle}", spacing / 2)
            } else {
                obstacle
            };
            Err(PowerError::Obstructed {
                net: request.supplies[metal.net].net.clone(),
                wire: label.clone(),
                obstacle,
            })
        };
        if let Some((obstacle, spacing)) = field.blocking(metal) {
            return blocked(obstacle.to_owned(), spacing);
        }
        let reach = field.rules[metal.layer].radius();
        for &(other, other_label) in &order[index + 1..] {
            if other.layer != metal.layer || other.rect[0] > metal.rect[2] + reach {
                break;
            }
            if other.net == metal.net {
                continue;
            }
            if let Some(spacing) =
                field.violated_spacing(metal, &other.rect, other.rule_width, true)
            {
                return blocked(
                    format!("{other_label} of net {}", request.supplies[other.net].net),
                    spacing,
                );
            }
        }
    }
    Ok(drawn.into_iter().map(|(metal, _)| metal).collect())
}

/// The wires that bring every piece of the grid's metal up to the minimum
/// `AREA` of its layer. See the [module documentation](super), “Minimum area”.
fn area_patches(
    technology: &Technology,
    request: &Request,
    die: Rect,
    metal: &[Metal],
    field: &Field,
) -> Result<Vec<Wire>> {
    let minimum = |layer: usize| match &technology.layers[layer].kind {
        // The DEF and LEF units are the same.
        LayerKind::Routing(routing) => routing
            .min_area
            .map(|least| area::required(least, technology.scale, technology.scale)),
        _ => None,
    };
    let islands = area::small_islands(metal, minimum);
    if islands.is_empty() {
        return Ok(Vec::new());
    }
    // The grid's own metal, to keep the supplies apart. Cells of several
    // wire widths, so a query meets few shapes.
    let step = islands
        .iter()
        .filter_map(|island| match &technology.layers[island.layer].kind {
            LayerKind::Routing(routing) => Some(16 * i128::from(routing.width)),
            _ => None,
        })
        .min()
        .unwrap_or(1);
    let mut index = ShapeIndex::new(step);
    let entry = |m: &Metal| ShapeIndexEntry {
        layer: m.layer,
        rect: m.rect,
        rule_width: m.rule_width,
        net: Some(m.net),
    };
    for m in metal {
        index.push(entry(m));
    }
    let grid = technology
        .manufacturing_grid
        .map_or(1, |grid| i128::from(grid).max(1));
    let mut patches = Vec::new();
    // A patch only adds metal, so one pass over the pieces suffices.
    for island in islands {
        let supply = island.net;
        let reach = field.rules[island.layer].radius();
        let legal = |rect: Rect, rule_width| {
            let patch = Metal {
                net: supply,
                layer: island.layer,
                rect,
                rule_width,
                wired: true,
            };
            rect[0] >= die[0]
                && rect[1] >= die[1]
                && rect[2] <= die[2]
                && rect[3] <= die[3]
                && field.blocking(&patch).is_none()
                && index.near(island.layer, rect, reach).into_iter().all(|i| {
                    let other = &index.shapes[i];
                    other.net == Some(supply)
                        || field
                            .violated_spacing(&patch, &other.rect, other.rule_width, true)
                            .is_none()
                })
        };
        let wire = patch_wire(technology, &island, metal, grid, legal)?.ok_or_else(|| {
            let [x0, y0, x1, y1] = island.bbox;
            PowerError::MinimumArea {
                net: request.supplies[supply].net.clone(),
                layer: technology.layers[island.layer].name.clone(),
                bbox: [
                    x0.div_euclid(2),
                    y0.div_euclid(2),
                    (x1 + 1).div_euclid(2),
                    (y1 + 1).div_euclid(2),
                ],
            }
        })?;
        index.push(entry(&wire.metal()));
        patches.push(wire);
        if patches.len() > MAX_WIRES {
            return Err(PowerError::InvalidDimension(format!(
                "the request makes more than {MAX_WIRES} minimum-area patches"
            )));
        }
    }
    Ok(patches)
}

/// The best legal patch of a piece, as a wire: along the layer's direction
/// before across it, then the least metal, then the most central. The thin
/// candidates are tried before the wide ones.
fn patch_wire(
    technology: &Technology,
    island: &Island,
    metal: &[Metal],
    grid: i128,
    legal: impl Fn(Rect, i128) -> bool,
) -> Result<Option<Wire>> {
    let layer = &technology.layers[island.layer];
    let LayerKind::Routing(routing) = &layer.kind else {
        return Ok(None);
    };
    let preferred = routing.direction != Direction::Vertical;
    // Twice the grid keeps both the edges and the centre line on it.
    let even = 2 * grid;
    let width = (i128::from(routing.width) + even - 1).div_euclid(even) * even;
    let rects: Vec<Rect> = island.members.iter().map(|&i| metal[i].rect).collect();
    let centre = |r: &Rect| (r[0] + r[2], r[1] + r[3]);
    let (cx, cy) = centre(&island.bbox);
    let best = [false, true].into_iter().find_map(|wide| {
        patch_candidates(grid, &[], width, preferred, &rects, island, wide)
            .into_iter()
            .filter(|&(across, _, patch)| {
                // In doubled units: the wire's width is half a side.
                let side = if preferred != across { 1 } else { 0 };
                let width = patch[side + 2] - patch[side];
                width % (2 * even) == 0 && legal(patch, width)
            })
            .min_by_key(|&(across, total, patch)| {
                let (x, y) = centre(&patch);
                (across, total, (x - cx).abs() + (y - cy).abs(), patch)
            })
    });
    let Some((across, _, [x0, y0, x1, y1])) = best else {
        return Ok(None);
    };
    let horizontal = preferred != across;
    let (from, to, low, high) = if horizontal {
        (x0, x1, y0, y1)
    } else {
        (y0, y1, x0, x1)
    };
    Ok(Some(Wire {
        supply: island.net,
        layer: island.layer,
        horizontal,
        at: coordinate((low + high) / 4)?,
        span: (coordinate(from / 2)?, coordinate(to / 2)?),
        width: coordinate((high - low) / 2)?,
        strap: true,
        label: format!("the minimum-area patch on {}", layer.name),
    }))
}

/// The supply connections and records of the output.
struct Records {
    /// One `SPECIALNETS` record per supply.
    supplies: Vec<Net>,
    /// Records of the input that the supply records take in.
    merged: [Vec<usize>; 2],
}

/// Binds the supply pins and takes in the existing supply records.
fn records(design: &mut Design, technology: &Technology, request: &Request) -> Result<Records> {
    let macros: HashMap<&str, &Macro> = technology
        .macros
        .iter()
        .map(|m| (m.name.as_str(), m))
        .collect();
    let mut cells: HashMap<&str, &Macro> = HashMap::new();
    for component in &design.components {
        let macro_ = macros.get(component.model.as_str()).ok_or_else(|| {
            unsupported(format!("component {} uses unknown cell", component.name))
        })?;
        cells.insert(&component.name, macro_);
    }
    // The supply each LEF pin of a component belongs to.
    let pin_supply = |component: &str, pin: &str| -> Option<Option<usize>> {
        cells
            .get(component)?
            .pins
            .iter()
            .find(|known| known.name == pin)
            .map(|known| supply_of(request, known.purpose))
    };
    // The supply each top-level pin belongs to.
    let mut ports: HashMap<String, usize> = HashMap::new();
    for pin in &design.pins {
        let named = request.supplies.iter().position(|s| s.net == pin.net);
        let typed = matches!(pin.purpose, Some(Use::Power | Use::Ground));
        match named {
            Some(at)
                if pin
                    .purpose
                    .is_none_or(|p| p == request.supplies[at].purpose) =>
            {
                ports.insert(pin.name.clone(), at);
            }
            Some(_) => {
                return Err(conflict(format!(
                    "pin {} of net {} has another USE",
                    pin.name, pin.net
                )))
            }
            None if typed => {
                return Err(conflict(format!(
                    "supply pin {} is on net {}, which is no requested supply of its use",
                    pin.name, pin.net
                )))
            }
            None => {}
        }
    }
    let mut supplies: Vec<Net> = request
        .supplies
        .iter()
        .map(|s| Net {
            name: s.net.clone(),
            connections: Vec::new(),
            purpose: Some(s.purpose),
            non_default_rule: None,
            routes: Vec::new(),
        })
        .collect();
    let mut merged = [Vec::new(), Vec::new()];
    // Each listed connection as its supply, component (none for a top pin) and pin.
    let mut listed: HashSet<(usize, Option<String>, String)> = HashSet::new();
    let key = |at, connection: &Connection| match connection {
        Connection::Pin(pin) => (at, None, pin.clone()),
        Connection::Component { component, pin } => (at, Some(component.clone()), pin.clone()),
    };
    for (section, nets) in [(0, &design.special_nets), (1, &design.nets)] {
        for (index, net) in nets.iter().enumerate() {
            let supply = request.supplies.iter().position(|s| s.net == net.name);
            if let Some(at) = supply {
                if !net.routes.is_empty() {
                    return Err(conflict(format!(
                        "net {} already has wiring; the stage does not add to a grid",
                        net.name
                    )));
                }
                if net
                    .purpose
                    .is_some_and(|p| p != request.supplies[at].purpose)
                {
                    return Err(conflict(format!("net {} has another USE", net.name)));
                }
                if let Some(rule) = &net.non_default_rule {
                    return Err(conflict(format!(
                        "net {} has NONDEFAULTRULE {rule}, which SPECIALNETS cannot carry",
                        net.name
                    )));
                }
                merged[section].push(index);
            }
            for connection in &net.connections {
                let wrong_owner =
                    |component: &str, pin: &str| pin_supply(component, pin).flatten() != supply;
                let pin_name = PinName::from(connection);
                let mismatch = match pin_name {
                    PinName::Top(pin) => ports.get(pin).copied() != supply,
                    PinName::Component(EVERY_COMPONENT, pin) => design
                        .wildcard_components(pin, |c, pin| pin_supply(&c.name, pin).is_some())
                        .unwrap_or_default()
                        .into_iter()
                        .any(|c| wrong_owner(&c.name, pin)),
                    PinName::Component(component, pin) => wrong_owner(component, pin),
                };
                if mismatch {
                    let text = pin_name.label();
                    return Err(conflict(if supply.is_some() {
                        format!(
                            "net {} names {text}, which is not a pin of its use",
                            net.name
                        )
                    } else {
                        format!("net {} names the supply pin {text}", net.name)
                    }));
                }
                if let Some(at) = supply {
                    if listed.insert(key(at, connection)) {
                        supplies[at].connections.push(connection.clone());
                    }
                }
            }
        }
    }
    for component in &design.components {
        for pin in &cells[component.name.as_str()].pins {
            let Some(at) = supply_of(request, pin.purpose) else {
                continue;
            };
            let named =
                |name: &str| listed.contains(&(at, Some(name.to_owned()), pin.name.clone()));
            if !named(&component.name) && !named(EVERY_COMPONENT) {
                supplies[at].connections.push(Connection::Component {
                    component: component.name.clone(),
                    pin: pin.name.clone(),
                });
            }
        }
    }
    for pin in &mut design.pins {
        if let Some(&at) = ports.get(&pin.name) {
            pin.purpose = Some(request.supplies[at].purpose);
            let connection = Connection::Pin(pin.name.clone());
            if !listed.contains(&key(at, &connection)) {
                supplies[at].connections.push(connection);
            }
        }
    }
    Ok(Records { supplies, merged })
}

/// The strap each supply without a top-level pin gets a port over: the
/// uppermost layer, then the least coordinate. A supply without a strap gets
/// none.
fn port_straps<'a>(design: &Design, request: &Request, wires: &'a [Wire]) -> Vec<&'a Wire> {
    let supplies = request.supplies.iter().enumerate();
    supplies
        .filter(|(_, supply)| design.pins.iter().all(|pin| pin.net != supply.net))
        .filter_map(|(at, _)| {
            wires
                .iter()
                .filter(|w| w.supply == at && w.strap)
                .max_by_key(|w| (w.layer, std::cmp::Reverse(w.at)))
        })
        .collect()
}

/// Gives the supply of each of the [`port_straps`] a top-level pin, named
/// after its net, over the whole strap.
fn add_ports(
    design: &mut Design,
    records: &mut Records,
    technology: &Technology,
    request: &Request,
    straps: &[&Wire],
) -> Result<()> {
    for strap in straps {
        let at = strap.supply;
        let supply = &request.supplies[at];
        if let Some(pin) = design.pins.iter().find(|pin| pin.name == supply.net) {
            return Err(conflict(format!(
                "pin {} is on net {}, so supply net {} cannot have a port of its name",
                pin.name, pin.net, supply.net
            )));
        }
        let (low, high) = strap.span;
        // A span whose length exceeds i64::MAX must cross zero, where its
        // endpoints already fit as offsets.
        let (anchor, from, to) = match high.checked_sub(low) {
            Some(length) => (low, 0, length),
            None => (0, low, high),
        };
        let half = strap.width / 2;
        let (location, corners) = if strap.horizontal {
            ((anchor, strap.at), [(from, -half), (to, half)])
        } else {
            ((strap.at, anchor), [(-half, from), (half, to)])
        };
        design.pins.push(Pin {
            name: supply.net.clone(),
            net: supply.net.clone(),
            special: true,
            direction: Some(PinDirection::Inout),
            purpose: Some(supply.purpose),
            ports: vec![Port {
                shapes: vec![PinShape::Rect {
                    layer: technology.layers[strap.layer].name.clone(),
                    rule: None,
                    corners,
                }],
                placement: Placement::Fixed(Position {
                    location,
                    orientation: Orientation::N,
                }),
            }],
        });
        records.supplies[at]
            .connections
            .push(Connection::Pin(supply.net.clone()));
    }
    Ok(())
}

/// The wiring of one supply: its rails, its straps, its vias, then its
/// minimum-area patches.
fn route(
    technology: &Technology,
    supply: usize,
    wires: &[Wire],
    placed: &[Placed],
    patches: &[Wire],
    vias: &Vias,
) -> Route {
    let point = |location, vias| RoutePoint {
        location,
        extension: None,
        vias,
        patches: Vec::new(),
    };
    let segment = |layer: usize, width, shape: &str, points| RouteSegment {
        layer: technology.layers[layer].name.clone(),
        width: Some(width),
        taper: None,
        shape: Some(shape.to_owned()),
        points,
    };
    let straight = |wire: &Wire| {
        let end = |along| {
            if wire.horizontal {
                (along, wire.at)
            } else {
                (wire.at, along)
            }
        };
        segment(
            wire.layer,
            wire.width,
            if wire.strap { "STRIPE" } else { "FOLLOWPIN" },
            vec![
                point(end(wire.span.0), Vec::new()),
                point(end(wire.span.1), Vec::new()),
            ],
        )
    };
    let own = |wire: &&Wire| wire.supply == supply;
    let mut segments: Vec<_> = wires.iter().filter(own).map(straight).collect();
    for via in placed.iter().filter(|v| v.supply == supply) {
        let kind = &vias.kinds[via.kind];
        let low = kind.conductors.0;
        // A via is written on its lower layer, with that pad's narrower side
        // as the width: positive, and it draws no metal without a stroke.
        let width = kind
            .shapes
            .iter()
            .filter(|(layer, _)| *layer == low)
            .map(|(_, [a, b, c, d])| (c - a).min(d - b) / 2)
            .max()
            .and_then(|w| i64::try_from(w).ok())
            .unwrap_or(0);
        let reference = ViaReference {
            name: kind.name.clone(),
            orientation: None,
        };
        segments.push(segment(
            low,
            width,
            "STRIPE",
            vec![point(via.at, vec![reference])],
        ));
    }
    segments.extend(patches.iter().filter(own).map(straight));
    Route {
        status: RouteStatus::Routed,
        segments,
    }
}

/// Replaces the input's supply records with the generated ones.
fn install(design: &mut Design, records: Records) {
    let [special, regular] = records.merged;
    if !design.net_order.is_empty() {
        let (mut next_regular, mut next_special) = (0, 0);
        design.net_order.retain(|kind| {
            let (next, dropped) = match kind {
                NetKind::Regular => (&mut next_regular, &regular),
                NetKind::Special => (&mut next_special, &special),
            };
            let keep = !dropped.contains(next);
            *next += 1;
            keep
        });
    }
    let keep = |nets: &mut Vec<Net>, dropped: &[usize]| {
        let mut index = 0;
        nets.retain(|_| {
            index += 1;
            !dropped.contains(&(index - 1))
        });
    };
    keep(&mut design.nets, &regular);
    keep(&mut design.special_nets, &special);
    if !design.net_order.is_empty() {
        let added = records.supplies.len();
        design
            .net_order
            .extend(std::iter::repeat_n(NetKind::Special, added));
    }
    design.special_nets.extend(records.supplies);
}

/// Verifies from the output's own geometry that the wiring reaches the pins,
/// and counts them into the report.
fn verify(
    design: &Design,
    technology: &Technology,
    request: &Request,
    rows: &[RowBox],
    wires: &[Wire],
    report: &mut Report,
) -> Result<()> {
    let components: HashMap<&str, &Component> = design
        .components
        .iter()
        .map(|c| (c.name.as_str(), c))
        .collect();
    let physical = design.physical_nets();
    for (at, supply) in request.supplies.iter().enumerate() {
        let net = physical
            .iter()
            .find(|n| n.name == supply.net)
            .expect("the generated supply has a SPECIALNETS record");
        let pins = grid_contact(design, technology, net).map_err(|err| match err {
            GridError::Undrawable(message) => unsupported(format!("net {}: {message}", net.name)),
            GridError::Disconnected { layer, rect } => {
                let wire = wires
                    .iter()
                    .find(|w| w.supply == at && w.layer == layer && w.rect() == rect)
                    .map(|w| w.label.clone())
                    .unwrap_or_else(|| {
                        format!(
                            "via metal on {} at {} {}",
                            technology.layers[layer].name,
                            rect[0] / 2,
                            rect[1] / 2
                        )
                    });
                PowerError::Unconnected {
                    net: supply.net.clone(),
                    wire,
                }
            }
        })?;
        for (pin, contact) in pins {
            let reason = match contact {
                PinContact::Reached => {
                    report.supplies[at].reached_pins += 1;
                    continue;
                }
                PinContact::Unreached => {
                    let position = match pin {
                        PinName::Top(_) => None,
                        PinName::Component(component, _) => components
                            .get(component)
                            .and_then(|c| c.placement.position()),
                    };
                    let row = position.and_then(|p| {
                        rows.iter().find(|row| {
                            let (x, y) = p.location;
                            (row.y.0..row.y.1).contains(&y) && (row.x.0..row.x.1).contains(&x)
                        })
                    });
                    return Err(PowerError::UnreachedPin {
                        net: supply.net.clone(),
                        pin: pin.label(),
                        row: row.map(|r| r.name.clone()),
                    });
                }
                PinContact::WellOnly => "well_only",
                PinContact::NoGeometry => "no_geometry",
                PinContact::Unplaced => "unplaced",
            };
            if report.unverified.len() < UNVERIFIED_LIMIT {
                report.unverified.push((pin.label(), reason));
            } else {
                report.unverified_omitted += 1;
            }
        }
    }
    Ok(())
}

/// Adds the power grid of `request` to `design`. See the
/// [module documentation](super).
pub fn generate(design: &Design, technology: &Technology, request: &Request) -> Result<Outcome> {
    check_supplies(request)?;
    let scale = design
        .scale
        .ok_or_else(|| unsupported("the design declares no UNITS"))?;
    if scale != technology.scale {
        return Err(unsupported("the DEF and LEF database units differ"));
    }
    design
        .validate_rule_widths()
        .map_err(|error| unsupported(error.to_string()))?;
    let die = design
        .die_area
        .as_ref()
        .and_then(|die| die.bounds().filter(|&bounds| die.is_rectangle(bounds)))
        .ok_or_else(|| unsupported("the design needs a rectangular DIEAREA"))?;
    let die = doubled([die[0].0, die[0].1, die[1].0, die[1].1]);
    // Existing records are judged before any geometry is drawn from them.
    let mut output = design.clone();
    let mut records = records(&mut output, technology, request)?;
    let (rail_layer, _, minimum) = routing(technology, &request.rails.layer)?;
    check_width("rail", request.rails.width, minimum)?;
    let rows = rows(design, technology)?;
    let extent = bounding(rows.iter().flat_map(|row| {
        let [a, b, c, d] = doubled([row.x.0, row.y.0, row.x.1, row.y.1]);
        [(a, b), (c, d)]
    }))
    .expect("there is a row");
    let sources = via_sources(design, technology, request)?;
    let mut field = Field::new(design, technology)?;
    let bottom = bottom_supply(design, technology, request, &rows)?;
    let mut wires = rail_wires(&rows, bottom, rail_layer, request, &field)?;
    let rails = wires.len();
    for strap in &request.straps {
        strap_wires(technology, request, strap, extent, die, &mut wires)?;
    }
    let ports = port_straps(design, request, &wires);
    // A cut strap is reported as such, ahead of what it leaves unconnected.
    check_clear(&wires[rails..], &[], &[], &ports, &field, request)?;
    // The crossings of a horizontal and a vertical wire of one supply, by
    // the distinct layers and widths.
    let forms = |horizontal| -> BTreeSet<(usize, usize, i64)> {
        wires
            .iter()
            .filter(|w| w.horizontal == horizontal)
            .map(|w| (w.supply, w.layer, w.width))
            .collect()
    };
    let (flat, upright) = (forms(true), forms(false));
    let crossings: BTreeSet<Crossing> = flat
        .iter()
        .flat_map(|&(supply, a, height)| {
            upright
                .iter()
                .filter(move |&&(other, b, _)| other == supply && a != b)
                .map(move |&(_, b, width)| (a.min(b), a.max(b), width, height))
        })
        .collect();
    let vias = Vias::new(&sources, &crossings, design, technology)?;
    let placed = connect(&wires, &vias, request, technology)?;
    field.index_foreign(foreign(design, technology, request)?);
    let metal = check_clear(&wires, &placed, &vias.kinds, &ports, &field, request)?;
    let patches = area_patches(technology, request, die, &metal, &field)?;
    add_ports(&mut output, &mut records, technology, request, &ports)?;

    let mut report = Report {
        design: design.name.clone(),
        supplies: Vec::new(),
        unverified: Vec::new(),
        unverified_omitted: 0,
    };
    for (supply, net) in records.supplies.iter_mut().enumerate() {
        let count = |strap| {
            wires
                .iter()
                .filter(|w| w.supply == supply && w.strap == strap)
                .count()
        };
        report.supplies.push(SupplyReport {
            net: net.name.clone(),
            rails: count(false),
            straps: count(true),
            vias: placed.iter().filter(|v| v.supply == supply).count(),
            reached_pins: 0,
        });
        let route = route(technology, supply, &wires, &placed, &patches, &vias);
        if !route.segments.is_empty() {
            net.routes.push(route);
        }
    }
    install(&mut output, records);
    // Only the vias the grid places are defined.
    let drawn: BTreeSet<usize> = placed.iter().map(|via| via.kind).collect();
    output.vias.extend(
        drawn
            .iter()
            .filter_map(|&kind| vias.kinds[kind].definition.clone()),
    );
    verify(&output, technology, request, &rows, &wires, &mut report)?;
    Ok(Outcome {
        design: output,
        report,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two routing layers, a cut layer with `ARRAYSPACING` and a rule over it.
    const TECH: &str = "VERSION 5.8 ;\nUNITS DATABASE MICRONS 1000 ; END UNITS\n\
        LAYER M1 TYPE ROUTING ; DIRECTION HORIZONTAL ; PITCH 0.4 ; WIDTH 0.14 ; END M1\n\
        LAYER V1 TYPE CUT ; SPACING 0.04 ;\n\
        ARRAYSPACING CUTSPACING 0.08 ARRAYCUTS 4 SPACING 0.08 ; END V1\n\
        LAYER M2 TYPE ROUTING ; DIRECTION VERTICAL ; PITCH 0.4 ; WIDTH 0.14 ; END M2\n\
        VIARULE G GENERATE\n LAYER M1 ; ENCLOSURE 0.02 0.005 ;\n\
        LAYER M2 ; ENCLOSURE 0.01 0.005 ;\n\
        LAYER V1 ; RECT ( -0.013 -0.013 ) ( 0.013 0.013 ) ; SPACING 0.07 BY 0.08 ;\n\
        END G\nEND LIBRARY\n";

    fn kind(technology: &Technology, size: (i64, i64)) -> ViaKind {
        let (via, shapes) =
            generated_via(&technology.via_rules[0], technology, size).expect("the array builds");
        ViaKind {
            name: via.name.clone(),
            conductors: (0, 2),
            shapes,
            definition: Some(via),
        }
    }

    #[test]
    fn arrays_of_one_shape_and_different_spacing_have_different_names() {
        let technology = crate::lef::parse(TECH).expect("the technology reads");
        // 3x3 at the rule's spacing, and 4x4 widened to 3x3.
        assert_eq!(kind(&technology, (240, 240)).name, "G_3x3");
        assert_eq!(kind(&technology, (300, 280)).name, "G_3x3_80x80");
    }

    #[test]
    fn an_array_between_two_does_not_hide_that_they_are_too_close() {
        let technology = crate::lef::parse(TECH).expect("the technology reads");
        // A small array and a widened one.
        let kinds = [kind(&technology, (100, 100)), kind(&technology, (300, 280))];
        let placed = |kind, at| Placed {
            supply: 0,
            kind,
            at,
        };
        // The outer two have cuts 60 apart, under their 80. The middle one,
        // far off in y, sorts between them and is further than its own 54.
        let outer = [placed(1, (0, 0)), placed(1, (298, 0))];
        assert!(check_arrays(&outer, &kinds, &technology).is_err());
        let all = [
            placed(1, (0, 0)),
            placed(0, (180, 10_000)),
            placed(1, (298, 0)),
        ];
        assert!(check_arrays(&all, &kinds, &technology).is_err());
    }
}
