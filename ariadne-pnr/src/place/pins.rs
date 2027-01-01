//! Placement of the unplaced top-level signal pins on the edge of the die.
//!
//! # Which pins
//!
//! A pin is assigned when none of its ports is placed, it is not `SPECIAL`,
//! and neither its `USE` nor that of its net is `POWER` or `GROUND`. Every
//! other pin is left unchanged. A pin with placed and unplaced ports is
//! refused. An assigned pin gets one `PLACED` port of one rectangle;
//! whatever shapes it declared without a placement are replaced.
//!
//! # Slots
//!
//! `hor_layers` are horizontal routing layers: they serve the left and right
//! edges, on the `TRACKS Y` of each layer. `ver_layers` are vertical routing
//! layers: they serve the bottom and top edges, on `TRACKS X`. A slot is one
//! layer, edge and track. Its rectangle starts on the die edge, is the
//! layer's `WIDTH` across the track and `depth` into the die. Both dimensions
//! round up to the manufacturing grid, and the low side across the track
//! rounds down to it. The default depth is the smallest grid multiple at
//! least as large as the rounded width that meets the layer's minimum `AREA`.
//! An explicit depth must satisfy the same limits after rounding.
//!
//! A slot exists when the rectangle lies inside the die and
//!
//! - clears, by the layer's `SPACING` or `SPACINGTABLE` for the two shapes,
//!   all metal of the layer the design already holds: macro pins and `OBS`
//!   of placed components, placed pins, routing blockages, and regular and
//!   special wiring with its vias. The largest `+ SPACING` or
//!   `+ DESIGNRULEWIDTH` of a blockage or placed pin shape, and the largest
//!   nondefault-rule spacing, apply to all blockages, pins and wiring of the
//!   layer respectively;
//! - overlaps no hard placement blockage (one without `SOFT` or `PARTIAL`);
//! - clears the slots kept before it. Slots are kept in track order along
//!   each layer and edge, which keeps as many as fit.
//!
//! Placement uses the routing `WIDTH` independently of `MINWIDTH`.
//!
//! A slot is checked for clearance, not for routability: metal next to the
//! die edge can leave a legal pin that [`crate::route`] finds no access to.
//!
//! # Assignment
//!
//! The cost of a pin in a slot is the total half-perimeter wirelength of its
//! non-supply nets, over pin centres, as [`crate::metrics`] measures it. The
//! endpoints are the located ones: pins of placed components, and placed
//! top-level pins. A pin of an unplaced component is left out, so a design
//! with some or all cells unplaced is assigned from what is located.
//!
//! - Pins with a located endpoint are assigned together at minimum total
//!   cost (the Hungarian method, H. W. Kuhn, "The Hungarian method for the
//!   assignment problem", 1955). When each net holds at most one pin to
//!   assign, this is the optimum over the slots.
//! - Pins without one cost the same everywhere. They are spread evenly, in
//!   `PINS` order, over the slots left, counterclockwise from the bottom left.
//! - A net with several pins to assign couples their choices. The result
//!   above is then improved by moving one of those pins to a free slot, or
//!   swapping it with another pin, while that lowers the total. This reaches
//!   a local optimum, not necessarily the global one, within
//!   [`MAX_REFINEMENT`] trials.

use crate::def::{Axis, Orientation};
use crate::def::{
    Blockage, BlockagePurpose, Component, Design, PinName, PinRule, PinShape, Placement, Port,
    Position, Tracks, Use,
};
use crate::geometry::Dbu;
use crate::lef::{self, LayerKind, Technology};
use crate::metrics::json::Writer;
use crate::metrics::{macro_library, pin_bounds, MetricsError};
use crate::route::inputs::{self, PlacedMetal, RoutingSpacing, Source};
use std::collections::{HashMap, HashSet};
use std::fmt;

/// The report schema.
pub const SCHEMA: &str = "ariadne-pnr/pin-place/1";
/// The most assigned pins listed in the report.
pub const MAX_REPORT_PINS: usize = 100;
/// The most tracks examined over all layers and edges.
pub const MAX_TRACKS: usize = 1 << 17;
/// The most pins times slots.
pub const MAX_ASSIGNMENT: usize = 1 << 26;
/// The most moves and swaps tried for coupled pins.
pub const MAX_REFINEMENT: usize = 1 << 22;

/// What to place the pins on.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PinPlaceOptions {
    /// Horizontal routing layers, for pins on the left and right edges.
    pub hor_layers: Vec<String>,
    /// Vertical routing layers, for pins on the bottom and top edges.
    pub ver_layers: Vec<String>,
    /// Depth into the die in DEF DBU, rounded up to the manufacturing grid.
    /// `None` uses the smallest grid depth meeting the rounded width and
    /// layer minimum area. A smaller explicit depth is refused after rounding.
    pub depth: Option<Dbu>,
}

/// An edge of the die.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edge {
    Bottom,
    Right,
    Top,
    Left,
}

impl Edge {
    /// The lowercase name used in the report.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Bottom => "bottom",
            Self::Right => "right",
            Self::Top => "top",
            Self::Left => "left",
        }
    }
}

/// Where one pin went.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssignedPin {
    pub name: String,
    pub layer: String,
    pub edge: Edge,
    /// The point on the die edge, on the track: the pin's `PLACED` location.
    pub location: (Dbu, Dbu),
}

/// What a run did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PinPlaceReport {
    pub design: String,
    /// The assigned pins, in `PINS` order.
    pub assigned: Vec<AssignedPin>,
    /// Pins left as they were.
    pub unchanged: usize,
    pub slots: usize,
    /// Assigned pins with a located endpoint on their nets.
    pub anchored: usize,
    /// Assigned pins that share a net with another pin to assign.
    pub coupled: usize,
    /// Whether the refinement of coupled pins stopped at [`MAX_REFINEMENT`].
    pub refinement_limited: bool,
    /// Total HPWL of the non-supply nets over the located endpoints and the
    /// assigned pins, in half DBU.
    pub hpwl_half_dbu: i128,
}

impl PinPlaceReport {
    /// The report as JSON of the schema [`SCHEMA`]. At most
    /// [`MAX_REPORT_PINS`] pins are listed; the rest are counted.
    pub fn to_json(&self) -> String {
        let mut out = String::new();
        let mut w = Writer::new(&mut out);
        w.begin_object();
        w.key("schema");
        w.string(SCHEMA);
        w.key("design");
        w.string(&self.design);
        for (key, value) in [
            ("assigned", self.assigned.len()),
            ("unchanged", self.unchanged),
            ("slots", self.slots),
            ("anchored", self.anchored),
            ("coupled", self.coupled),
        ] {
            w.key(key);
            w.usize(value);
        }
        w.key("refinement_limited");
        w.boolean(self.refinement_limited);
        w.key("hpwl_half_dbu");
        w.int(self.hpwl_half_dbu);
        w.key("pins");
        w.begin_array();
        for pin in self.assigned.iter().take(MAX_REPORT_PINS) {
            w.begin_object();
            w.key("name");
            w.string(&pin.name);
            w.key("layer");
            w.string(&pin.layer);
            w.key("edge");
            w.string(pin.edge.as_str());
            w.key("x");
            w.int(i128::from(pin.location.0));
            w.key("y");
            w.int(i128::from(pin.location.1));
            w.end_object();
        }
        w.end_array();
        w.key("dropped_pins");
        w.usize(self.assigned.len().saturating_sub(MAX_REPORT_PINS));
        w.end_object();
        out
    }
}

/// A design with its pins placed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlacedPins {
    pub design: Design,
    pub report: PinPlaceReport,
}

/// Why no pin was placed.
#[derive(Debug)]
pub enum PinPlaceError {
    /// No layer is named for a direction, `"horizontal"` or `"vertical"`.
    NoLayer(&'static str),
    UnknownLayer(String),
    /// The layer is not a routing layer.
    NotRouting(String),
    /// The layer's preferred direction is not the one it is named for.
    WrongDirection {
        layer: String,
        wanted: &'static str,
    },
    /// The layer lacks a positive `WIDTH` or a `SPACING` rule.
    NoRules(String),
    /// No valid `TRACKS` statement gives the layer tracks of its direction.
    MissingTracks(String),
    MissingDie,
    /// The die is not a rectangle with area.
    NonRectangularDie,
    /// `depth` is below the layer's width or does not fit in the die.
    Depth {
        layer: String,
    },
    /// The explicit depth, after rounding, gives less than the layer's `AREA`.
    MinArea {
        layer: String,
        required_depth: i128,
    },
    DuplicatePin(String),
    /// A pin with both placed and unplaced ports.
    PartlyPlacedPin(String),
    /// A net names a pin of a placed component that cannot be located.
    Connection {
        net: String,
        message: String,
    },
    Library(MetricsError),
    /// The existing metal cannot be derived.
    Obstacles(inputs::Error),
    /// Some existing metal cannot be drawn, so it cannot be avoided.
    Undrawn(String),
    TooFewSlots {
        needed: usize,
        available: usize,
    },
    /// Too many tracks, or too many pins for the slots.
    TooLarge(&'static str),
}

impl fmt::Display for PinPlaceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoLayer(direction) => write!(f, "no {direction} pin layer is named"),
            Self::UnknownLayer(layer) => write!(f, "the LEF declares no layer {layer}"),
            Self::NotRouting(layer) => write!(f, "layer {layer} is not a routing layer"),
            Self::WrongDirection { layer, wanted } => {
                write!(f, "layer {layer} is not a {wanted} routing layer")
            }
            Self::NoRules(layer) => write!(
                f,
                "layer {layer} needs a positive WIDTH and a SPACING or SPACINGTABLE"
            ),
            Self::MissingTracks(layer) => write!(
                f,
                "the DEF gives layer {layer} no valid TRACKS across its direction"
            ),
            Self::MissingDie => f.write_str("the design has no DIEAREA"),
            Self::NonRectangularDie => f.write_str(
                "the DIEAREA is not a rectangle; pins are placed on rectangular dies only",
            ),
            Self::Depth { layer } => write!(
                f,
                "the pin depth on {layer} is below the layer width or exceeds the die"
            ),
            Self::MinArea { layer, required_depth } => write!(
                f,
                "pins on {layer} need a depth of at least {required_depth} DBU to meet the layer's minimum AREA"
            ),
            Self::DuplicatePin(pin) => write!(f, "two pins are named {pin}"),
            Self::PartlyPlacedPin(pin) => {
                write!(f, "pin {pin} has both placed and unplaced ports")
            }
            Self::Connection { net, message } => write!(f, "net {net}: {message}"),
            Self::Library(error) => write!(f, "{error}"),
            Self::Obstacles(error) => write!(f, "the existing metal: {error}"),
            Self::Undrawn(message) => {
                write!(f, "existing metal cannot be drawn and avoided: {message}")
            }
            Self::TooFewSlots { needed, available } => write!(
                f,
                "too few pin slots: {needed} needed, {available} available"
            ),
            Self::TooLarge(what) => write!(f, "pin placement is too large: {what}"),
        }
    }
}

impl std::error::Error for PinPlaceError {}

/// The die as `[x0, y0, x1, y1]`.
type Box4 = [i128; 4];

/// One place a pin can take.
struct Slot {
    layer: usize,
    edge: Edge,
    location: (Dbu, Dbu),
    /// In DEF DBU.
    rect: Box4,
}

impl Slot {
    /// Twice the centre of the rectangle.
    fn center(&self) -> (i128, i128) {
        (self.rect[0] + self.rect[2], self.rect[1] + self.rect[3])
    }
}

/// Assigns every unplaced top-level signal pin of `design` to a slot on the
/// die edge. `design` itself is not changed.
pub fn place_pins(
    design: &Design,
    technology: &Technology,
    options: &PinPlaceOptions,
) -> Result<PlacedPins, PinPlaceError> {
    let die = die(design)?;
    let layers = layers(technology, options)?;
    let pending = pending(design)?;

    let slots = slots(design, technology, options, die, &layers)?;
    if pending.len() > slots.len() {
        return Err(PinPlaceError::TooFewSlots {
            needed: pending.len(),
            available: slots.len(),
        });
    }
    if pending.len().saturating_mul(slots.len()) > MAX_ASSIGNMENT {
        return Err(PinPlaceError::TooLarge("pins times slots"));
    }
    let nets = Nets::build(design, technology, &pending)?;
    let (chosen, refinement_limited) = assign(&nets, &slots, pending.len());

    let mut placed = design.clone();
    let mut assigned = Vec::with_capacity(pending.len());
    for (&pin, &slot) in pending.iter().zip(&chosen) {
        let slot = &slots[slot];
        let layer = &technology.layers[slot.layer].name;
        let at = slot.location;
        // The die and the rectangle are within `Dbu`.
        let corner =
            |x: i128, y: i128| ((x - i128::from(at.0)) as Dbu, (y - i128::from(at.1)) as Dbu);
        let [x0, y0, x1, y1] = slot.rect;
        placed.pins[pin].ports = vec![Port {
            shapes: vec![PinShape::Rect {
                layer: layer.clone(),
                rule: None,
                corners: [corner(x0, y0), corner(x1, y1)],
            }],
            placement: Placement::Placed(Position {
                location: at,
                orientation: Orientation::N,
            }),
        }];
        assigned.push(AssignedPin {
            name: design.pins[pin].name.clone(),
            layer: layer.clone(),
            edge: slot.edge,
            location: at,
        });
    }
    let positions: Vec<_> = chosen.iter().map(|&slot| slots[slot].center()).collect();
    let report = PinPlaceReport {
        design: design.name.clone(),
        unchanged: design.pins.len() - assigned.len(),
        assigned,
        slots: slots.len(),
        anchored: (0..pending.len()).filter(|&p| nets.anchored(p)).count(),
        coupled: (0..pending.len()).filter(|&p| nets.coupled(p)).count(),
        refinement_limited,
        hpwl_half_dbu: (0..nets.nets.len())
            .map(|net| nets.cost(net, |pin| positions[pin]))
            .sum(),
    };
    Ok(PlacedPins {
        design: placed,
        report,
    })
}

fn die(design: &Design) -> Result<Box4, PinPlaceError> {
    let die = design.die_area.as_ref().ok_or(PinPlaceError::MissingDie)?;
    let bounds @ [(x0, y0), (x1, y1)] = die
        .bounds()
        .filter(|_| die.points.len() > 1)
        .ok_or(PinPlaceError::NonRectangularDie)?;
    if x0 >= x1 || y0 >= y1 || !die.is_rectangle(bounds) {
        return Err(PinPlaceError::NonRectangularDie);
    }
    Ok([x0, y0, x1, y1].map(i128::from))
}

/// The named layers as indices into the technology, each once, with whether
/// it is horizontal.
fn layers(
    technology: &Technology,
    options: &PinPlaceOptions,
) -> Result<Vec<(usize, bool)>, PinPlaceError> {
    let mut found: Vec<(usize, bool)> = Vec::new();
    for (names, horizontal) in [(&options.hor_layers, true), (&options.ver_layers, false)] {
        let (wanted, direction) = if horizontal {
            ("horizontal", lef::Direction::Horizontal)
        } else {
            ("vertical", lef::Direction::Vertical)
        };
        if names.is_empty() {
            return Err(PinPlaceError::NoLayer(wanted));
        }
        for name in names {
            let at = technology
                .layers
                .iter()
                .position(|layer| layer.name == *name)
                .ok_or_else(|| PinPlaceError::UnknownLayer(name.clone()))?;
            let LayerKind::Routing(routing) = &technology.layers[at].kind else {
                return Err(PinPlaceError::NotRouting(name.clone()));
            };
            if routing.direction != direction {
                return Err(PinPlaceError::WrongDirection {
                    layer: name.clone(),
                    wanted,
                });
            }
            if routing.width <= 0 || RoutingSpacing::from_layer(routing).is_none() {
                return Err(PinPlaceError::NoRules(name.clone()));
            }
            if !found.contains(&(at, horizontal)) {
                found.push((at, horizontal));
            }
        }
    }
    Ok(found)
}

/// The indices of the pins to assign, in `PINS` order.
fn pending(design: &Design) -> Result<Vec<usize>, PinPlaceError> {
    let supply_nets: HashSet<&str> = design
        .physical_nets()
        .iter()
        .filter(|net| net.is_supply())
        .map(|net| net.name)
        .collect();
    let mut names = HashSet::new();
    let mut pending = Vec::new();
    for (index, pin) in design.pins.iter().enumerate() {
        if !names.insert(pin.name.as_str()) {
            return Err(PinPlaceError::DuplicatePin(pin.name.clone()));
        }
        if pin.special
            || matches!(pin.purpose, Some(Use::Power | Use::Ground))
            || supply_nets.contains(pin.net.as_str())
        {
            continue;
        }
        let unplaced = pin
            .ports
            .iter()
            .filter(|port| port.placement == Placement::Unplaced)
            .count();
        if unplaced == pin.ports.len() {
            pending.push(index);
        } else if unplaced > 0 {
            return Err(PinPlaceError::PartlyPlacedPin(pin.name.clone()));
        }
    }
    Ok(pending)
}

/// The sorted track positions of `layer` on `axis`.
fn tracks(design: &Design, layer: &str, axis: Axis) -> Result<Vec<i128>, PinPlaceError> {
    let missing = || PinPlaceError::MissingTracks(layer.to_owned());
    let mut positions = Vec::new();
    let statements = design.tracks.iter().filter(|tracks: &&Tracks| {
        tracks.axis == axis && tracks.layers.iter().any(|name| name == layer)
    });
    for statement in statements {
        if statement.count <= 0 || statement.step <= 0 {
            return Err(missing());
        }
        let count = usize::try_from(statement.count)
            .ok()
            .filter(|&count| count <= MAX_TRACKS - positions.len())
            .ok_or(PinPlaceError::TooLarge("tracks"))?;
        positions.extend(
            (0..count)
                .map(|i| i128::from(statement.start) + i as i128 * i128::from(statement.step)),
        );
    }
    if positions.is_empty() {
        return Err(missing());
    }
    positions.sort_unstable();
    positions.dedup();
    Ok(positions)
}

/// The signed gaps between two rectangles along x and y; negative where
/// they overlap.
fn gaps(a: Box4, b: Box4) -> (i128, i128) {
    (
        (a[0] - b[2]).max(b[0] - a[2]),
        (a[1] - b[3]).max(b[1] - a[3]),
    )
}

/// Whether two shapes of one layer touch or are closer than `spacing`.
fn too_close(a: Box4, b: Box4, spacing: i128) -> bool {
    let (dx, dy) = gaps(a, b);
    (dx <= 0 && dy <= 0) || (dx < spacing && dy < spacing)
}

/// The extra spacing rules of one layer, in doubled DBU.
#[derive(Default)]
struct Extra {
    blockage_spacing: i128,
    blockage_width: i128,
    pin_spacing: i128,
    pin_width: i128,
    wire_spacing: i128,
}

impl Extra {
    fn of(design: &Design, layer: &str) -> Self {
        let mut extra = Self::default();
        let double = |value: Dbu| 2 * i128::from(value);
        let take = |rule: &PinRule, spacing: &mut i128, width: &mut i128| match rule {
            PinRule::Spacing(value) => *spacing = (*spacing).max(double(*value)),
            PinRule::DesignRuleWidth(value) => *width = (*width).max(double(*value)),
        };
        for blockage in &design.blockages {
            if let Blockage::Layer(blockage) = blockage {
                let geometric = matches!(
                    blockage.purpose,
                    Some(BlockagePurpose::Slots | BlockagePurpose::Fills)
                );
                if let Some(rule) = &blockage.rule {
                    if blockage.layer == layer && !geometric {
                        take(rule, &mut extra.blockage_spacing, &mut extra.blockage_width);
                    }
                }
            }
        }
        for shape in design
            .pins
            .iter()
            .flat_map(|pin| &pin.ports)
            .flat_map(|port| &port.shapes)
        {
            let (PinShape::Rect {
                layer: on, rule, ..
            }
            | PinShape::Polygon {
                layer: on, rule, ..
            }) = shape;
            if let Some(rule) = rule.as_ref().filter(|_| on == layer) {
                take(rule, &mut extra.pin_spacing, &mut extra.pin_width);
            }
        }
        extra.wire_spacing = design
            .non_default_rules
            .iter()
            .flat_map(|rule| &rule.layers)
            .filter(|rule| rule.layer == layer)
            .filter_map(|rule| rule.spacing)
            .map(double)
            .max()
            .unwrap_or(0);
        extra
    }

    /// The clearance a pin of doubled width `width` needs from `metal`.
    fn clearance(&self, rules: &RoutingSpacing, width: i128, metal: &PlacedMetal) -> i128 {
        let (spacing, wide) = match metal.source {
            Source::Blockage => (self.blockage_spacing, self.blockage_width),
            Source::Pin => (self.pin_spacing, self.pin_width),
            Source::Wiring => (self.wire_spacing, 0),
            Source::Observation => (0, 0),
        };
        let clearance = rules.between_widths(width, metal.rule_width);
        let clearance = if wide > 0 {
            clearance.max(rules.for_width(wide))
        } else {
            clearance
        };
        clearance.max(spacing)
    }
}

/// The usable slots, counterclockwise from the bottom left.
fn slots(
    design: &Design,
    technology: &Technology,
    options: &PinPlaceOptions,
    die: Box4,
    layers: &[(usize, bool)],
) -> Result<Vec<Slot>, PinPlaceError> {
    let (metal, undrawn) =
        inputs::placed_metal(design, technology).map_err(PinPlaceError::Obstacles)?;
    if let Some(finding) = undrawn {
        return Err(PinPlaceError::Undrawn(finding.message));
    }
    let keep_outs: Vec<Box4> = design
        .blockages
        .iter()
        .filter_map(|blockage| match blockage {
            Blockage::Placement(blockage) if blockage.limit.is_none() => Some(&blockage.rects),
            _ => None,
        })
        .flatten()
        .map(|&[(ax, ay), (bx, by)]| {
            [ax.min(bx), ay.min(by), ax.max(bx), ay.max(by)].map(i128::from)
        })
        .collect();
    let grid = i128::from(technology.manufacturing_grid.unwrap_or(1).max(1));
    let down = |value: i128| value.div_euclid(grid) * grid;
    let up = |value: i128| down(value + grid - 1);
    let [x0, y0, x1, y1] = die;
    let doubled = |rect: Box4| rect.map(|value| 2 * value);

    let mut slots = Vec::new();
    let mut examined = 0_usize;
    for edge in [Edge::Bottom, Edge::Right, Edge::Top, Edge::Left] {
        let horizontal = matches!(edge, Edge::Left | Edge::Right);
        let first = slots.len();
        for &(at, _) in layers.iter().filter(|(_, h)| *h == horizontal) {
            let layer = &technology.layers[at];
            let LayerKind::Routing(routing) = &layer.kind else {
                unreachable!("checked to be routing");
            };
            let rules = RoutingSpacing::from_layer(routing).expect("checked to have spacing");
            let extra = Extra::of(design, &layer.name);
            let width = up(i128::from(routing.width));
            let area = i128::from(routing.min_area.unwrap_or(0));
            let min_depth = width.max(up((area + width - 1) / width));
            let depth = options
                .depth
                .map_or(min_depth, |depth| up(i128::from(depth)));
            let extent = if horizontal { x1 - x0 } else { y1 - y0 };
            if depth < width || depth > extent {
                return Err(PinPlaceError::Depth {
                    layer: layer.name.clone(),
                });
            }
            if depth < min_depth {
                return Err(PinPlaceError::MinArea {
                    layer: layer.name.clone(),
                    required_depth: min_depth,
                });
            }
            let axis = if horizontal { Axis::Y } else { Axis::X };
            let positions = tracks(design, &layer.name, axis)?;
            examined += positions.len();
            if examined > MAX_TRACKS {
                return Err(PinPlaceError::TooLarge("tracks"));
            }

            // Only the metal near the strip the pins of this edge take.
            let strip = match edge {
                Edge::Bottom => [x0, y0, x1, y0 + depth],
                Edge::Right => [x1 - depth, y0, x1, y1],
                Edge::Top => [x0, y1 - depth, x1, y1],
                Edge::Left => [x0, y0, x0 + depth, y1],
            };
            let near: Vec<(&PlacedMetal, i128)> = metal
                .iter()
                .filter(|metal| metal.layer == at)
                .map(|metal| (metal, extra.clearance(&rules, 2 * width, metal)))
                .filter(|(metal, spacing)| too_close(doubled(strip), metal.rect, *spacing))
                .collect();
            // Between two new pins.
            let spacing = rules.for_width(2 * width);
            let mut previous: Option<Box4> = None;
            for track in positions {
                let low = down(track - (width + 1) / 2);
                let high = low + width;
                let rect = match edge {
                    Edge::Bottom => [low, y0, high, y0 + depth],
                    Edge::Right => [x1 - depth, low, x1, high],
                    Edge::Top => [low, y1 - depth, high, y1],
                    Edge::Left => [x0, low, x0 + depth, high],
                };
                let inside = rect[0] >= x0 && rect[1] >= y0 && rect[2] <= x1 && rect[3] <= y1;
                let clear = |other: Box4| !too_close(doubled(rect), doubled(other), spacing);
                if !inside
                    || previous.is_some_and(|other| !clear(other))
                    // Another edge can reach here only on a narrow die.
                    || slots[..first]
                        .iter()
                        .any(|other: &Slot| other.layer == at && !clear(other.rect))
                    || near
                        .iter()
                        .any(|(metal, spacing)| too_close(doubled(rect), metal.rect, *spacing))
                    || keep_outs.iter().any(|&area| {
                        let (dx, dy) = gaps(rect, area);
                        dx < 0 && dy < 0
                    })
                {
                    continue;
                }
                previous = Some(rect);
                let coordinate = |value: i128| value as Dbu;
                let location = match edge {
                    Edge::Bottom => (coordinate(track), coordinate(y0)),
                    Edge::Right => (coordinate(x1), coordinate(track)),
                    Edge::Top => (coordinate(track), coordinate(y1)),
                    Edge::Left => (coordinate(x0), coordinate(track)),
                };
                slots.push(Slot {
                    layer: at,
                    edge,
                    location,
                    rect,
                });
            }
        }
        // Along the ring: x rises on the bottom and falls on the top, y
        // rises on the right and falls on the left.
        let along = |slot: &Slot| {
            let (x, y) = slot.location;
            match edge {
                Edge::Bottom => i128::from(x),
                Edge::Right => i128::from(y),
                Edge::Top => -i128::from(x),
                Edge::Left => -i128::from(y),
            }
        };
        slots[first..].sort_by_key(|slot| (along(slot), slot.layer));
    }
    Ok(slots)
}

/// One net: the box of its located endpoints and the pins to assign on it.
struct Net {
    fixed: Option<Box4>,
    pins: Vec<usize>,
}

/// The nets that hold a pin to assign, and every other net's fixed length.
struct Nets {
    nets: Vec<Net>,
    /// Per pin to assign, its nets.
    of_pin: Vec<Vec<usize>>,
}

fn include(area: &mut Option<Box4>, (x, y): (i128, i128)) {
    *area = Some(match *area {
        None => [x, y, x, y],
        Some([x0, y0, x1, y1]) => [x0.min(x), y0.min(y), x1.max(x), y1.max(y)],
    });
}

impl Nets {
    /// Coordinates are doubled DBU throughout.
    fn build(
        design: &Design,
        technology: &Technology,
        pending: &[usize],
    ) -> Result<Self, PinPlaceError> {
        let scale = design
            .scale
            .ok_or(PinPlaceError::Obstacles(inputs::Error::Units {
                lef: technology.scale.dbu_per_micron(),
                def: None,
            }))?;
        let library = macro_library(design, technology, scale).map_err(PinPlaceError::Library)?;
        let components: HashMap<&str, &Component> = design
            .components
            .iter()
            .map(|component| (component.name.as_str(), component))
            .collect();
        let pins: HashMap<&str, usize> = design
            .pins
            .iter()
            .enumerate()
            .map(|(index, pin)| (pin.name.as_str(), index))
            .collect();
        let movable: HashMap<usize, usize> = pending
            .iter()
            .enumerate()
            .map(|(order, &index)| (index, order))
            .collect();

        let mut this = Self {
            nets: Vec::new(),
            of_pin: vec![Vec::new(); pending.len()],
        };
        for physical in design.physical_nets() {
            if physical.is_supply() {
                continue;
            }
            let fail = |message: String| PinPlaceError::Connection {
                net: physical.name.to_owned(),
                message,
            };
            let mut net = Net {
                fixed: None,
                pins: Vec::new(),
            };
            let locate = |component: &Component, pin: &str, net: &mut Net| {
                let Some(position) = component.placement.position() else {
                    return Ok(());
                };
                let center = library
                    .macros
                    .get(component.model.as_str())
                    .and_then(|macro_| macro_.pin_center(pin, position).ok())
                    .ok_or_else(|| {
                        fail(format!("cannot locate pin {pin} of {}", component.name))
                    })?;
                include(&mut net.fixed, center);
                Ok(())
            };
            for connection in physical.connections() {
                match connection {
                    PinName::Top(name) => {
                        let &index = pins
                            .get(name)
                            .ok_or_else(|| fail(format!("no top-level pin {name}")))?;
                        if let Some(&order) = movable.get(&index) {
                            net.pins.push(order);
                        } else if let Ok([x0, y0, x1, y1]) = pin_bounds(&design.pins[index]) {
                            include(&mut net.fixed, (x0 + x1, y0 + y1));
                        }
                    }
                    PinName::Component(crate::def::EVERY_COMPONENT, pin) => {
                        let declares = |component: &Component, pin: &str| {
                            library
                                .macros
                                .get(component.model.as_str())
                                .is_some_and(|macro_| macro_.declares(pin))
                        };
                        for component in design
                            .wildcard_components(pin, declares)
                            .ok_or_else(|| fail(format!("no component has a pin {pin}")))?
                        {
                            locate(component, pin, &mut net)?;
                        }
                    }
                    PinName::Component(component, pin) => {
                        let component = components
                            .get(component)
                            .ok_or_else(|| fail(format!("no component {component}")))?;
                        locate(component, pin, &mut net)?;
                    }
                }
            }
            for &pin in &net.pins {
                this.of_pin[pin].push(this.nets.len());
            }
            this.nets.push(net);
        }
        Ok(this)
    }

    /// The half-perimeter of `net` with its pins where `at` puts them.
    fn cost(&self, net: usize, at: impl Fn(usize) -> (i128, i128)) -> i128 {
        let net = &self.nets[net];
        let mut area = net.fixed;
        for &pin in &net.pins {
            include(&mut area, at(pin));
        }
        area.map_or(0, |[x0, y0, x1, y1]| x1 - x0 + y1 - y0)
    }

    /// The cost of `pin` at `position` with its nets' other pins to assign
    /// left out.
    fn alone(&self, pin: usize, position: (i128, i128)) -> i128 {
        self.of_pin[pin]
            .iter()
            .map(|&net| {
                let mut area = self.nets[net].fixed;
                include(&mut area, position);
                area.map_or(0, |[x0, y0, x1, y1]| x1 - x0 + y1 - y0)
            })
            .sum()
    }

    fn anchored(&self, pin: usize) -> bool {
        self.of_pin[pin]
            .iter()
            .any(|&net| self.nets[net].fixed.is_some())
    }

    fn coupled(&self, pin: usize) -> bool {
        self.of_pin[pin]
            .iter()
            .any(|&net| self.nets[net].pins.len() > 1)
    }
}

/// The slot of each pin, and whether the refinement hit its limit. There are
/// at least as many slots as pins.
fn assign(nets: &Nets, slots: &[Slot], pins: usize) -> (Vec<usize>, bool) {
    let centers: Vec<_> = slots.iter().map(Slot::center).collect();
    let (anchored, free): (Vec<usize>, Vec<usize>) = (0..pins).partition(|&pin| nets.anchored(pin));
    let mut chosen = vec![0; pins];
    let mut holder: Vec<Option<usize>> = vec![None; slots.len()];
    let columns = hungarian(anchored.len(), slots.len(), |row, column| {
        nets.alone(anchored[row], centers[column])
    });
    for (&pin, slot) in anchored.iter().zip(columns) {
        chosen[pin] = slot;
        holder[slot] = Some(pin);
    }
    let open: Vec<usize> = (0..slots.len()).filter(|&s| holder[s].is_none()).collect();
    for (order, &pin) in free.iter().enumerate() {
        let slot = open[(2 * order + 1) * open.len() / (2 * free.len())];
        chosen[pin] = slot;
        holder[slot] = Some(pin);
    }

    let coupled: Vec<usize> = (0..pins).filter(|&pin| nets.coupled(pin)).collect();
    let mut trials = 0;
    let mut improved = true;
    while improved {
        improved = false;
        for &pin in &coupled {
            for slot in 0..slots.len() {
                if slot == chosen[pin] {
                    continue;
                }
                if trials == MAX_REFINEMENT {
                    return (chosen, true);
                }
                trials += 1;
                let from = chosen[pin];
                let other = holder[slot];
                let mut touched = nets.of_pin[pin].clone();
                if let Some(other) = other {
                    touched.extend(&nets.of_pin[other]);
                    touched.sort_unstable();
                    touched.dedup();
                }
                let total = |chosen: &[usize]| -> i128 {
                    touched
                        .iter()
                        .map(|&net| nets.cost(net, |p| centers[chosen[p]]))
                        .sum()
                };
                let before = total(&chosen);
                chosen[pin] = slot;
                if let Some(other) = other {
                    chosen[other] = from;
                }
                if total(&chosen) < before {
                    holder[slot] = Some(pin);
                    holder[from] = other;
                    improved = true;
                } else {
                    chosen[pin] = from;
                    if let Some(other) = other {
                        chosen[other] = slot;
                    }
                }
            }
        }
    }
    (chosen, false)
}

/// A minimum-cost assignment of `rows` to distinct columns, `rows <=
/// columns`, by shortest augmenting paths with potentials.
fn hungarian(rows: usize, columns: usize, cost: impl Fn(usize, usize) -> i128) -> Vec<usize> {
    // Indices are one-based; column 0 is the source of each path.
    let mut row_potential = vec![0_i128; rows + 1];
    let mut column_potential = vec![0_i128; columns + 1];
    let mut matched = vec![0_usize; columns + 1];
    let mut way = vec![0_usize; columns + 1];
    let mut least = vec![0_i128; columns + 1];
    let mut used = vec![false; columns + 1];
    for row in 1..=rows {
        matched[0] = row;
        let mut column = 0;
        least.fill(i128::MAX);
        used.fill(false);
        while matched[column] != 0 {
            used[column] = true;
            let current = matched[column];
            let mut delta = i128::MAX;
            let mut next = 0;
            for j in 1..=columns {
                if used[j] {
                    continue;
                }
                let reduced =
                    cost(current - 1, j - 1) - row_potential[current] - column_potential[j];
                if reduced < least[j] {
                    least[j] = reduced;
                    way[j] = column;
                }
                if least[j] < delta {
                    delta = least[j];
                    next = j;
                }
            }
            for j in 0..=columns {
                if used[j] {
                    row_potential[matched[j]] += delta;
                    column_potential[j] -= delta;
                } else {
                    least[j] -= delta;
                }
            }
            column = next;
        }
        while column != 0 {
            matched[column] = matched[way[column]];
            column = way[column];
        }
    }
    let mut chosen = vec![0; rows];
    for column in 1..=columns {
        if matched[column] != 0 {
            chosen[matched[column] - 1] = column - 1;
        }
    }
    chosen
}
