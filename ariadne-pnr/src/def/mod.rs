//! Reader and writer for the DEF 5.8 floorplan and connectivity subset.
//!
//! Grammar follows the *LEF/DEF 5.8 Language Reference*, “DEF Syntax”: the
//! header statements “Version”, “Divider Character”, “Bus Bit Characters”,
//! “Design” and “Units”, then “Die Area”, “Rows”, “Tracks”, “Gcell Grid”, the
//! “Regions”, “Components”, “Pins”, “Blockages”, “Vias”, “Nets”, “Special
//! Nets” and “Groups” sections. Coordinates are
//! signed DBUs at the file's scale. Keywords are case-insensitive per
//! “Typographic and Syntax Conventions”. Identifiers retain their spelling.
//! The writer emits uppercase keywords and uses the bare component entry for
//! unplaced instances.
//!
//! A component keeps its placement and, in [`ComponentOptions`], `EEQMASTER`,
//! `SOURCE`, `HALO`, `ROUTEHALO`, `WEIGHT` and `REGION` (“Components”). The
//! options are read in any order, each at most once, and written in the order
//! of the reference: `EEQMASTER`, `SOURCE`, the placement, `HALO`,
//! `ROUTEHALO`, `WEIGHT`, `REGION`.
//!
//! “Blockages”: a layer blockage keeps `SLOTS` or `FILLS`, `PUSHDOWN`,
//! `EXCEPTPGNET`, `COMPONENT`, `SPACING` or `DESIGNRULEWIDTH`, `MASK` and its
//! rectangles and polygons; a placement blockage keeps `SOFT` or `PARTIAL`,
//! `PUSHDOWN`, `COMPONENT` and its rectangles. “Regions”: the rectangles and
//! `TYPE`. “Groups”: the member names or patterns and `REGION`. The writer
//! emits `REGIONS` before the components, `BLOCKAGES` after the pins and
//! `GROUPS` last. Groups without a `REGION` carry the placer's cohesion
//! term and the metrics' group fill and net split ([`Design::unbound_groups`]);
//! [`Design::region_membership`] resolves which components a region holds,
//! from the `+ REGION` of a component and of the groups that name it, which
//! the placer, the legalizer and the verifier enforce: a `FENCE` confines
//! its members and keeps other cells out, a region without `+ TYPE` confines
//! its members alone ([`RegionType`]), and a `GUIDE` only attracts them.
//! Placement blockages and component halos are the keep-outs of
//! [`crate::legalize`], which the placer honours and the metrics report.
//!
//! A g-cell grid keeps its axis, start, `DO` count and `STEP`. The writer
//! emits the statements after the tracks, in declaration order.
//!
//! A pin keeps its net, `SPECIAL` flag, direction, use, `LAYER` rectangles
//! and `POLYGON` points with placement status per `PORT`. The grammar lists
//! a pin's own `PLACED`, `FIXED` or `COVER` before the shapes it places, and
//! writers also emit it after them; both orders are read. A `+ PORT` takes
//! its status after its shapes. A coordinate-bearing status that never meets
//! a shape, alone or ahead of a `+ PORT`, is refused with `pin placement
//! requires port geometry` rather than dropped, as the OpenROAD reader drops
//! it. A regular or special net keeps its connections to component pins and
//! top-level pins, a `( * pinName )` connection among them, as written, its
//! `USE`, and its `+ ROUTED`, `+ FIXED` and `+ COVER` wiring.
//! [`Design::wildcard_components`] tells which components such a connection
//! stands for. Each wire retains the vias at each point. A `*` coordinate
//! takes the previous point's value, including across `NEW` within a route
//! group.
//! The “Vias” production describes fixed shapes and generated-via parameters.
//!
//! The constructs a routed design from a place-and-route tool carries are
//! kept too: the `NONDEFAULTRULES` section and a net's `+ NONDEFAULTRULE`,
//! `+ SHAPE` and `TAPER` or `TAPERRULE` on a wire, and a routing point's
//! extension value and `RECT` patches. A via after a patch is refused, since
//! the writer puts a point's vias first. Unsupported features include mask
//! coloring of wires and components (`MASKSHIFT`), `STYLE`, `VIRTUAL` points
//! and `+ PROPERTY`. Each produces a diagnostic that names it, as does a
//! statement that is not read. `validate` reads a design and checks it
//! against its LEF library.

use crate::geometry::{first_invalid_edge, Dbu, DbuScale};
use std::collections::{HashMap, HashSet};

mod constraints;
mod parser;
mod validate;
mod writer;
pub use crate::geometry::Orientation;
pub(crate) use constraints::{density_fraction, is_pattern};
pub use constraints::{
    matches, Blockage, BlockagePurpose, BlockageShape, ComponentOptions, ComponentSource, Group,
    Halo, LayerBlockage, Members, PlacementBlockage, PlacementLimit, Region, RegionError,
    RegionKind, RegionMembership, RegionType, RouteHalo,
};
pub use parser::parse;
pub use validate::validate;
pub(crate) use writer::{checked_group_member, checked_identifier};
pub use writer::{write, WriteError};

/// One DEF file: its header, floorplan records, component placements, pins,
/// via definitions and connectivity with wiring.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Design {
    pub divider_char: char,
    pub busbit_chars: (char, char),
    pub name: String,
    /// `None` when the file has no UNITS statement, which is legal only while
    /// no coordinate is present.
    pub scale: Option<DbuScale>,
    pub die_area: Option<DieArea>,
    pub rows: Vec<Row>,
    pub tracks: Vec<Tracks>,
    /// The `GCELLGRID` statements, in declaration order. Empty when absent.
    pub gcell_grids: Vec<GcellGrid>,
    /// The `REGIONS` section, in declaration order. Empty when absent.
    pub regions: Vec<Region>,
    pub components: Vec<Component>,
    pub pins: Vec<Pin>,
    /// The `BLOCKAGES` section, in declaration order. Empty when absent.
    pub blockages: Vec<Blockage>,
    /// The `GROUPS` section, in declaration order. Empty when absent.
    pub groups: Vec<Group>,
    /// The `VIAS` section, in declaration order. Empty when absent.
    pub vias: Vec<Via>,
    /// The `NONDEFAULTRULES` section, in declaration order. Empty when absent.
    pub non_default_rules: Vec<NonDefaultRule>,
    pub nets: Vec<Net>,
    pub special_nets: Vec<Net>,
    /// Record order when special-first output would change the last declared
    /// USE of a mixed net. An empty vector means special nets followed by
    /// regular nets. Otherwise each entry consumes one record from the
    /// corresponding vector, in order.
    pub net_order: Vec<NetKind>,
}

/// Database units per micron that DEF 5.8 allows (“Units” table).
pub(crate) const DEF_CONVERSION_FACTORS: [i64; 10] =
    [100, 200, 400, 800, 1000, 2000, 4000, 8000, 10000, 20000];

impl Design {
    /// Checks each `DESIGNRULEWIDTH`, for a stage that spaces metal by it.
    pub(crate) fn validate_rule_widths(&self) -> Result<(), WriteError> {
        let blockages = self.blockages.iter().filter_map(|blockage| match blockage {
            Blockage::Layer(blockage) => blockage.rule.as_ref(),
            Blockage::Placement(_) => None,
        });
        self.pins
            .iter()
            .flat_map(|pin| &pin.ports)
            .flat_map(|port| &port.shapes)
            .filter_map(PinShape::rule)
            .chain(blockages)
            .try_for_each(PinRule::validate)
    }

    /// Whether any record carries a coordinate, which needs UNITS.
    fn has_coordinates(&self) -> bool {
        self.die_area.is_some()
            || !self.rows.is_empty()
            || !self.tracks.is_empty()
            || !self.gcell_grids.is_empty()
            || !self.regions.is_empty()
            || !self.blockages.is_empty()
            || self.components.iter().any(Component::has_coordinates)
            || self.pins.iter().any(Pin::has_coordinates)
            || !self.vias.is_empty()
            || !self.non_default_rules.is_empty()
            || self
                .nets
                .iter()
                .chain(&self.special_nets)
                .any(|net| !net.routes.is_empty())
    }
}

/// The die outline: two opposite corners, or the corners of a rectilinear
/// polygon in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DieArea {
    pub points: Vec<(Dbu, Dbu)>,
}

impl DieArea {
    pub(crate) fn validate(&self) -> Result<(), WriteError> {
        match self.points.len() {
            0 | 1 => return Err(WriteError::TooFewDiePoints),
            2 => return Ok(()), // Opposite corners of a rectangle.
            _ => {}
        }
        let next_points = self.points.iter().cycle().skip(1);
        for (index, (a, b)) in self.points.iter().zip(next_points).enumerate() {
            if a.0 != b.0 && a.1 != b.1 {
                return Err(WriteError::DiagonalDieEdge { point: index + 1 });
            }
        }
        Ok(())
    }

    /// The bounding box of the outline: its lower left and its upper right
    /// corner. `None` for an outline without a point. An outline of one
    /// point, or on one line, gives a box without area.
    pub fn bounds(&self) -> Option<[(Dbu, Dbu); 2]> {
        let mut points = self.points.iter().copied();
        let first = points.next()?;
        Some(points.fold([first; 2], |[low, high], point| {
            [
                (low.0.min(point.0), low.1.min(point.1)),
                (high.0.max(point.0), high.1.max(point.1)),
            ]
        }))
    }

    /// Whether the outline is the rectangle `bounds`, as [`Self::bounds`]
    /// gives it: two opposite corners, in either order, or a ring that
    /// follows the perimeter of the box once in either direction.
    ///
    /// The order of a ring matters. The four corners of a box taken across a
    /// diagonal are a crossed outline, not that box. A repeated point or a
    /// point inside an edge leaves the outline as it is. A box without area
    /// passes as well: each reader of the die says what such an outline
    /// means to it.
    pub(crate) fn is_rectangle(&self, [(x0, y0), (x1, y1)]: [(Dbu, Dbu); 2]) -> bool {
        if self.points.len() == 2 {
            return true;
        }
        let (width, height) = (
            i128::from(x1) - i128::from(x0),
            i128::from(y1) - i128::from(y0),
        );
        if width == 0 || height == 0 {
            return true;
        }
        let mut traveled = 0_i128;
        for ((ax, ay), (bx, by)) in self.points.iter().zip(self.points.iter().cycle().skip(1)) {
            let (dx, dy) = (
                i128::from(*bx) - i128::from(*ax),
                i128::from(*by) - i128::from(*ay),
            );
            let edge = match (dx, dy) {
                (0, 0) => continue,
                (_, 0) if *ay == y0 => dx,
                (0, _) if *ax == x1 => dy,
                (_, 0) if *ay == y1 => -dx,
                (0, _) if *ax == x0 => -dy,
                _ => return false,
            };
            if traveled != 0 && traveled.signum() != edge.signum() {
                return false;
            }
            traveled += edge;
        }
        traveled.abs() == 2 * (width + height)
    }
}

/// A `ROW` statement: a stripe of one site, repeated by `DO` and `STEP`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub name: String,
    pub site: String,
    pub origin: (Dbu, Dbu),
    pub orientation: Orientation,
    /// The `DO` clause. A row without one is a single site.
    pub repeat: Option<RowRepeat>,
}

/// The `DO countX BY countY [STEP stepX stepY]` clause of a `ROW` statement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowRepeat {
    /// Positive site counts along x and y. At least one must be 1.
    pub count: (i64, i64),
    /// The x and y spacings of an explicit `STEP`.
    pub step: Option<(Dbu, Dbu)>,
}

fn check_row_counts(x: i64, y: i64) -> Result<(), WriteError> {
    if x > 0 && y > 0 && (x == 1 || y == 1) {
        Ok(())
    } else {
        Err(WriteError::InvalidRowCounts)
    }
}

/// A `TRACKS` statement: a regular routing grid on one axis, shared by its
/// layers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tracks {
    pub axis: Axis,
    pub start: Dbu,
    pub count: i64,
    pub step: Dbu,
    pub layers: Vec<String>,
}

/// A `GCELLGRID` statement: the global-routing grid along one axis, without
/// layers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GcellGrid {
    pub axis: Axis,
    pub start: Dbu,
    pub count: i64,
    pub step: Dbu,
}

/// The axis a `TRACKS` or `GCELLGRID` grid runs along.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    X,
    Y,
}

/// A `COMPONENTS` entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Component {
    pub name: String,
    pub model: String,
    pub placement: Placement,
    pub options: ComponentOptions,
}

impl Component {
    /// Whether the component carries a coordinate or distance, which needs
    /// UNITS.
    fn has_coordinates(&self) -> bool {
        self.placement != Placement::Unplaced
            || self.options.halo.is_some()
            || self.options.route_halo.is_some()
    }
}

/// A `PINS` entry: a top-level pin, the net it belongs to and its shapes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pin {
    pub name: String,
    pub net: String,
    pub special: bool,
    pub direction: Option<PinDirection>,
    pub purpose: Option<Use>,
    /// The shapes written before any `+ PORT`, then one per `+ PORT`, each
    /// with at least one shape and its own placement.
    pub ports: Vec<Port>,
}

impl Pin {
    /// Whether the pin carries a coordinate, which needs UNITS.
    fn has_coordinates(&self) -> bool {
        !self.ports.is_empty()
    }
}

/// The direction of a top-level pin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinDirection {
    Input,
    Output,
    Inout,
    Feedthru,
}

/// `USE`: the function of a pin, a regular net or a special net.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Use {
    Signal,
    Analog,
    Power,
    Ground,
    Clock,
    Tieoff,
    Reset,
    Scan,
}

impl Use {
    /// The uppercase keyword of `USE`.
    pub(crate) fn keyword(self) -> &'static str {
        match self {
            Self::Signal => "SIGNAL",
            Self::Analog => "ANALOG",
            Self::Power => "POWER",
            Self::Ground => "GROUND",
            Self::Clock => "CLOCK",
            Self::Tieoff => "TIEOFF",
            Self::Reset => "RESET",
            Self::Scan => "SCAN",
        }
    }
}

/// One `PORT` of a pin: shapes that belong together.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Port {
    pub shapes: Vec<PinShape>,
    /// `Unplaced` when the port has no status.
    pub placement: Placement,
}

/// One `+ LAYER` or `+ POLYGON` statement of a pin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PinShape {
    /// A rectangle by opposite corners.
    Rect {
        layer: String,
        rule: Option<PinRule>,
        corners: [(Dbu, Dbu); 2],
    },
    /// At least three points, with horizontal, vertical or 45-degree edges.
    Polygon {
        layer: String,
        rule: Option<PinRule>,
        points: Vec<(Dbu, Dbu)>,
    },
}

impl PinShape {
    /// The vertices of the shape in DEF DBU, in order: the two stored
    /// opposite corners of a rectangle, or the points of the polygon.
    pub(crate) fn vertices(&self) -> &[(Dbu, Dbu)] {
        match self {
            Self::Rect { corners, .. } => corners,
            Self::Polygon { points, .. } => points,
        }
    }

    fn validate(&self) -> Result<(), WriteError> {
        if let Self::Polygon { points, .. } = self {
            validate_polygon(points)?;
        }
        self.rule().map_or(Ok(()), PinRule::validate)
    }

    pub(crate) fn rule(&self) -> Option<&PinRule> {
        match self {
            Self::Rect { rule, .. } | Self::Polygon { rule, .. } => rule.as_ref(),
        }
    }
}

/// A `POLYGON` of a pin, a blockage or a via, as both readers require it:
/// at least three points, with horizontal, vertical or 45-degree edges.
pub(crate) fn validate_polygon(points: &[(Dbu, Dbu)]) -> Result<(), WriteError> {
    if points.len() < 3 {
        return Err(WriteError::TooFewPolygonPoints);
    }
    if let Some(index) = first_invalid_edge(points) {
        return Err(WriteError::InvalidPolygonEdge { point: index + 1 });
    }
    Ok(())
}

/// The rule that precedes the points of a pin shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinRule {
    /// `SPACING minSpacing`.
    Spacing(Dbu),
    /// `DESIGNRULEWIDTH effectiveWidth`.
    DesignRuleWidth(Dbu),
}

impl PinRule {
    /// A negative width would match no spacing rule and hide the drawn one.
    pub(crate) fn validate(&self) -> Result<(), WriteError> {
        match self {
            Self::DesignRuleWidth(width) if *width < 0 => Err(WriteError::NegativeRuleWidth),
            Self::DesignRuleWidth(_) | Self::Spacing(_) => Ok(()),
        }
    }
}

/// One endpoint of a net.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Connection {
    /// `( compName pinName )`: a pin of a component. `( * pinName )` reads
    /// as the component [`EVERY_COMPONENT`].
    Component { component: String, pin: String },
    /// `( PIN pinName )`: a top-level pin from `PINS`.
    Pin(String),
}

/// The component name of DEF's `( * pinName )`: that pin of every component
/// that has it.
pub const EVERY_COMPONENT: &str = "*";

impl Connection {
    /// The pin of a `( * pinName )` connection, which stands for that pin of
    /// every component that has it.
    pub fn wildcard_pin(&self) -> Option<&str> {
        match self {
            Self::Component { component, pin } if component == EVERY_COMPONENT => Some(pin),
            _ => None,
        }
    }
}

/// Which of the two connectivity sections a net record belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetKind {
    Regular,
    Special,
}

/// The last explicit USE of each physical net in DEF record order.
/// An empty order uses the canonical special-first order.
pub(crate) fn effective_net_uses<'a>(
    regular: &'a [Net],
    special: &'a [Net],
    order: &[NetKind],
) -> HashMap<&'a str, Use> {
    let mut uses = HashMap::new();
    let mut record_use = |net: &'a Net| {
        if let Some(purpose) = net.purpose {
            uses.insert(net.name.as_str(), purpose);
        }
    };
    let mut regular = regular.iter();
    let mut special = special.iter();
    for kind in order {
        let next = match kind {
            NetKind::Regular => regular.next(),
            NetKind::Special => special.next(),
        };
        if let Some(net) = next {
            record_use(net);
        }
    }
    special.chain(regular).for_each(record_use);
    uses
}

/// A `NETS` or `SPECIALNETS` entry: what it connects and how it is wired.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Net {
    pub name: String,
    pub connections: Vec<Connection>,
    pub purpose: Option<Use>,
    /// `+ NONDEFAULTRULE`, the rule the net is routed under.
    pub non_default_rule: Option<String>,
    /// The `+ ROUTED`, `+ FIXED` and `+ COVER` wiring groups, in file order.
    pub routes: Vec<Route>,
}

impl Net {
    /// Whether a connection is `( * pinName )`, which may stand for any
    /// number of pins.
    pub fn names_every_component(&self) -> bool {
        self.connections
            .iter()
            .any(|connection| connection.wildcard_pin().is_some())
    }
}

/// An endpoint named in a connectivity record or assigned by a top-level pin.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum PinName<'a> {
    Top(&'a str),
    Component(&'a str, &'a str),
}

impl PinName<'_> {
    pub(crate) fn label(self) -> String {
        match self {
            Self::Top(name) => format!("PIN {name}"),
            Self::Component(component, pin) => format!("{component}/{pin}"),
        }
    }
}

impl<'a> From<&'a Connection> for PinName<'a> {
    fn from(connection: &'a Connection) -> Self {
        match connection {
            Connection::Pin(pin) => Self::Top(pin),
            Connection::Component { component, pin } => Self::Component(component, pin),
        }
    }
}

/// The declarations of one physical net, including assignments in PINS.
pub(crate) struct PhysicalNet<'a> {
    pub name: &'a str,
    purpose: Option<Use>,
    pub records: Vec<(&'a Net, NetKind)>,
    assigned_pins: Vec<&'a str>,
}

impl<'a> PhysicalNet<'a> {
    pub fn is_supply(&self) -> bool {
        matches!(self.purpose, Some(Use::Power | Use::Ground))
    }

    /// Distinct endpoint declarations in record order, followed by any added by PINS.
    pub fn connections(&self) -> impl Iterator<Item = PinName<'a>> + '_ {
        let mut seen = HashSet::new();
        self.records
            .iter()
            .flat_map(|(record, _)| record.connections.iter().map(PinName::from))
            .chain(self.assigned_pins.iter().map(|pin| PinName::Top(pin)))
            .filter(move |pin| seen.insert(*pin))
    }
}

impl Design {
    /// Group NETS, SPECIALNETS and PINS by net name, in first-appearance
    /// order across those sections. Keep the parsed records intact for writing.
    pub(crate) fn physical_nets(&self) -> Vec<PhysicalNet<'_>> {
        let uses = effective_net_uses(&self.nets, &self.special_nets, &self.net_order);
        let mut nets = Vec::new();
        let mut indices = HashMap::new();
        let records = self
            .nets
            .iter()
            .map(|net| (net, NetKind::Regular))
            .chain(self.special_nets.iter().map(|net| (net, NetKind::Special)));
        for name in records
            .clone()
            .map(|(net, _)| net.name.as_str())
            .chain(self.pins.iter().map(|pin| pin.net.as_str()))
        {
            indices.entry(name).or_insert_with(|| {
                let index = nets.len();
                nets.push(PhysicalNet {
                    name,
                    purpose: uses.get(name).copied(),
                    records: Vec::new(),
                    assigned_pins: Vec::new(),
                });
                index
            });
        }
        for (net, kind) in records {
            nets[indices[net.name.as_str()]].records.push((net, kind));
        }
        for pin in &self.pins {
            nets[indices[pin.net.as_str()]]
                .assigned_pins
                .push(&pin.name);
        }
        nets
    }

    /// The components that a `( * pin )` connection stands for on a net of
    /// this design, in `COMPONENTS` order: every component whose cell
    /// declares the pin, less one whose pin a net names outright, in `NETS`
    /// or in `SPECIALNETS`. `declares` tells whether the cell of a component
    /// has a pin. `None` when no component's cell declares the pin.
    pub fn wildcard_components<'a>(
        &'a self,
        pin: &str,
        declares: impl Fn(&'a Component, &str) -> bool,
    ) -> Option<Vec<&'a Component>> {
        let mut found: Vec<&'a Component> = self
            .components
            .iter()
            .filter(|component| declares(component, pin))
            .collect();
        if found.is_empty() {
            return None;
        }
        let outright = self.outright_pins();
        found.retain(|component| !outright.contains(&(component.name.as_str(), pin)));
        Some(found)
    }

    /// Every component pin that a net of either connectivity section names
    /// outright, as `( component, pin )`.
    fn outright_pins(&self) -> HashSet<(&str, &str)> {
        self.nets
            .iter()
            .chain(&self.special_nets)
            .flat_map(|net| &net.connections)
            .filter_map(|connection| match connection {
                Connection::Component { component, pin } => {
                    Some((component.as_str(), pin.as_str()))
                }
                Connection::Pin(_) => None,
            })
            .filter(|(component, _)| *component != EVERY_COMPONENT)
            .collect()
    }
}

/// One `+ ROUTED`, `+ FIXED` or `+ COVER` wiring group of a net.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Route {
    pub status: RouteStatus,
    /// The wires joined by `NEW`, in file order.
    pub segments: Vec<RouteSegment>,
}

/// How the wiring of a route group is held in place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouteStatus {
    Routed,
    Fixed,
    Cover,
}

/// One wire, beginning on `layer` and continuing through each point's vias.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteSegment {
    pub layer: String,
    /// The explicit width of a special-net wire. `None` on a regular net.
    pub width: Option<Dbu>,
    /// `TAPER` or `TAPERRULE`, on a regular net only.
    pub taper: Option<Taper>,
    /// `+ SHAPE`, on a special net only, as written.
    pub shape: Option<String>,
    /// At least one point, in path order.
    pub points: Vec<RoutePoint>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoutePoint {
    pub location: (Dbu, Dbu),
    /// How far the wire reaches past this point, when the file says.
    pub extension: Option<Dbu>,
    /// Vias traversed here before the next point, in declaration order.
    pub vias: Vec<ViaReference>,
    /// `RECT` patches as `( dx1 dy1 dx2 dy2 )` offsets from the point, on the
    /// layer the wire is on after the vias. Regular nets only.
    pub patches: Vec<[Dbu; 4]>,
}

impl RoutePoint {
    /// The explicit extension at the start of the next stroke. A via ends
    /// the run on this point's layer. Its far side starts a new run with
    /// that layer's default extension (DEF 5.8, NETS regular wiring).
    pub(crate) fn outgoing_extension(&self) -> Option<Dbu> {
        if self.vias.is_empty() {
            self.extension
        } else {
            None
        }
    }
}

/// The width rule a regular wire names after its layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Taper {
    /// `TAPER`: the layer's default rule.
    Default,
    /// `TAPERRULE name`.
    Rule(String),
}

/// A `NONDEFAULTRULES` entry. `PROPERTY` is refused.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NonDefaultRule {
    pub name: String,
    pub hard_spacing: bool,
    pub layers: Vec<RuleLayer>,
    pub vias: Vec<String>,
    pub via_rules: Vec<String>,
    /// `+ MINCUTS cutLayerName numCuts`.
    pub min_cuts: Vec<(String, i64)>,
}

/// One `+ LAYER` of a nondefault rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleLayer {
    pub layer: String,
    pub width: Dbu,
    pub diag_width: Option<Dbu>,
    pub spacing: Option<Dbu>,
    pub wire_extension: Option<Dbu>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViaReference {
    pub name: String,
    pub orientation: Option<Orientation>,
}

/// A named entry in the DEF `VIAS` section.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Via {
    pub name: String,
    pub definition: ViaDefinition,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ViaDefinition {
    /// One shape per `+ RECT` or `+ POLYGON`, in declaration order.
    Fixed(Vec<ViaShape>),
    Generated(Box<GeneratedVia>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViaShape {
    pub layer: String,
    pub geometry: ViaGeometry,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ViaGeometry {
    Rect([(Dbu, Dbu); 2]),
    Polygon(Vec<(Dbu, Dbu)>),
}

/// Parameters of a DEF via generated from a LEF via rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneratedVia {
    pub rule: String,
    pub cut_size: (Dbu, Dbu),
    /// The bottom routing layer, the cut layer and the top routing layer.
    pub layers: [String; 3],
    pub cut_spacing: (Dbu, Dbu),
    /// The bottom and top enclosure distances, each in x and y.
    pub enclosure: [(Dbu, Dbu); 2],
    /// The number of cut rows followed by the number of cut columns.
    pub row_col: Option<(i64, i64)>,
    /// Translation of the entire via in x and y.
    pub origin: Option<(Dbu, Dbu)>,
    /// Additional translations of the bottom and top metal shapes.
    pub offset: Option<[(Dbu, Dbu); 2]>,
    /// Encoded cut pattern, retained verbatim.
    pub pattern: Option<String>,
}

/// An axis-aligned rectangle `[left, low, right, high]` in doubled database units.
type DoubledRect = [i128; 4];

impl GeneratedVia {
    /// The metal pads, bottom then top, and the cuts in row-major order of
    /// a `rows` by `columns` array, relative to the via origin in doubled
    /// database units, which keep the centred array exact. PATTERN is not
    /// interpreted.
    ///
    /// The cuts are made only as they are drawn, so reading the pads alone
    /// costs the same for any array. The caller checks that `rows` and
    /// `columns` are positive, and bounds them before enumerating cuts.
    pub(crate) fn rectangles(
        &self,
        rows: i64,
        columns: i64,
    ) -> ([DoubledRect; 2], impl Iterator<Item = DoubledRect>) {
        let double = |(x, y): (Dbu, Dbu)| (2 * i128::from(x), 2 * i128::from(y));
        let (cx, cy) = double(self.cut_size);
        let (sx, sy) = double(self.cut_spacing);
        let (ox, oy) = double(self.origin.unwrap_or((0, 0)));
        let offset = self.offset.unwrap_or([(0, 0); 2]);
        let width = i128::from(columns) * cx + i128::from(columns - 1) * sx;
        let height = i128::from(rows) * cy + i128::from(rows - 1) * sy;
        // `cx` and `sx` are even, so half the array is exact.
        let (left, low) = (ox - width / 2, oy - height / 2);
        let pads = [0, 1].map(|side| {
            let (ex, ey) = double(self.enclosure[side]);
            let (dx, dy) = double(offset[side]);
            [
                left - ex + dx,
                low - ey + dy,
                left + width + ex + dx,
                low + height + ey + dy,
            ]
        });
        let cuts = (0..i128::from(rows)).flat_map(move |row| {
            (0..i128::from(columns)).map(move |column| {
                let (x, y) = (left + column * (cx + sx), low + row * (cy + sy));
                [x, y, x + cx, y + cy]
            })
        });
        (pads, cuts)
    }
}

/// Where a component or a pin sits. An unplaced one has no location.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    Unplaced,
    Placed(Position),
    Fixed(Position),
    Cover(Position),
}

impl Placement {
    pub(crate) fn position(self) -> Option<Position> {
        match self {
            Self::Unplaced => None,
            Self::Placed(position) | Self::Fixed(position) | Self::Cover(position) => {
                Some(position)
            }
        }
    }
}

/// A location and the orientation of what sits there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Position {
    pub location: (Dbu, Dbu),
    pub orientation: Orientation,
}

#[cfg(test)]
mod tests {
    use super::{GeneratedVia, Orientation, Placement, Position};

    #[test]
    fn placement_position() {
        let position = Position {
            location: (-13, 27),
            orientation: Orientation::FE,
        };
        assert_eq!(Placement::Placed(position).position(), Some(position));
        assert_eq!(Placement::Fixed(position).position(), Some(position));
        assert_eq!(Placement::Cover(position).position(), Some(position));
        assert_eq!(Placement::Unplaced.position(), None);
    }

    fn generated() -> GeneratedVia {
        GeneratedVia {
            rule: "r".into(),
            cut_size: (5, 7),
            layers: ["M1".into(), "V1".into(), "M2".into()],
            cut_spacing: (2, 3),
            enclosure: [(2, 1), (1, 3)],
            row_col: Some((2, 3)),
            origin: Some((-3, 4)),
            offset: Some([(1, -2), (-2, 1)]),
            pattern: None,
        }
    }

    /// Hand-computed in doubled units: cuts of 10 by 14 spaced 4 by 6 make
    /// an array of 38 by 34 about (-6, 8).
    #[test]
    fn generated_via_rectangles_are_centred_offset_and_row_major() {
        let (pads, cuts) = generated().rectangles(2, 3);
        assert_eq!(pads, [[-27, -15, 19, 23], [-31, -13, 11, 33]]);
        assert_eq!(
            cuts.collect::<Vec<_>>(),
            [
                [-25, -9, -15, 5],
                [-11, -9, -1, 5],
                [3, -9, 13, 5],
                [-25, 11, -15, 25],
                [-11, 11, -1, 25],
                [3, 11, 13, 25],
            ]
        );

        let plain = GeneratedVia {
            row_col: None,
            origin: None,
            offset: None,
            ..generated()
        };
        let (pads, cuts) = plain.rectangles(1, 1);
        assert_eq!(pads, [[-9, -9, 9, 9], [-7, -13, 7, 13]]);
        assert_eq!(cuts.collect::<Vec<_>>(), [[-5, -7, 5, 7]]);
    }
}
