//! Reader and writer for the DEF 5.8 floorplan and connectivity subset.
//!
//! Grammar follows the *LEF/DEF 5.8 Language Reference*, “DEF Syntax”: the
//! header statements “Version”, “Divider Character”, “Bus Bit Characters”,
//! “Design” and “Units”, then “Die Area”, “Rows”, “Tracks”, the
//! “Components”, “Pins”, “Vias”, “Nets” and “Special Nets” sections. Coordinates are
//! signed DBUs at the file's scale. Keywords are case-insensitive per
//! “Typographic and Syntax Conventions”. Identifiers retain their spelling.
//! The writer emits uppercase keywords and uses the bare component entry for
//! unplaced instances.
//!
//! A pin keeps its net, `SPECIAL` flag, direction, use, `LAYER` rectangles
//! and `POLYGON` points with placement status per `PORT`. The grammar lists
//! a pin's own `PLACED`, `FIXED` or `COVER` before the shapes it places, and
//! writers also emit it after them; both orders are read. A `+ PORT` takes
//! its status after its shapes. A coordinate-bearing status that never meets
//! a shape, alone or ahead of a `+ PORT`, is refused with `pin placement
//! requires port geometry` rather than dropped, as the OpenROAD reader drops
//! it. A regular or special net keeps its connections to component pins and
//! top-level pins, its `USE`, and its `+ ROUTED`, `+ FIXED` and `+ COVER`
//! wiring. Each wire retains the vias at each point. A `*` coordinate takes
//! the previous point's value, including across `NEW` within a route group.
//! The “Vias” production describes fixed shapes and generated-via parameters.
//! Unsupported features include wire-end extensions (the third coordinate of
//! a regular routing point), mask coloring, patch rectangles and `+ SHAPE`.
//! Each produces a diagnostic. `validate` reads a design
//! and checks it against its LEF library.

use crate::geometry::{Dbu, DbuScale};

mod parser;
mod validate;
mod writer;
pub use parser::parse;
pub use validate::validate;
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
    pub components: Vec<Component>,
    pub pins: Vec<Pin>,
    /// The `VIAS` section, in declaration order. Empty when absent.
    pub vias: Vec<Via>,
    pub nets: Vec<Net>,
    pub special_nets: Vec<Net>,
    /// Record order when special-first output would change the last declared
    /// USE of a mixed net. An empty vector means special nets followed by
    /// regular nets. Otherwise each entry consumes one record from the
    /// corresponding vector, in order.
    pub net_order: Vec<NetKind>,
}

/// Database units per micron that DEF 5.8 allows (“Units” table).
const DEF_CONVERSION_FACTORS: [i64; 10] =
    [100, 200, 400, 800, 1000, 2000, 4000, 8000, 10000, 20000];

impl Design {
    /// Whether any record carries a coordinate, which needs UNITS.
    fn has_coordinates(&self) -> bool {
        self.die_area.is_some()
            || !self.rows.is_empty()
            || !self.tracks.is_empty()
            || self
                .components
                .iter()
                .any(|c| !matches!(c.placement, Placement::Unplaced))
            || self.pins.iter().any(Pin::has_coordinates)
            || !self.vias.is_empty()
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
    fn validate(&self) -> Result<(), WriteError> {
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
}

/// A `ROW` statement: a stripe of one site, repeated by `DO` and `STEP`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub name: String,
    pub site: String,
    pub origin: (Dbu, Dbu),
    pub orientation: Orientation,
    /// Positive site counts along x and y. At least one must be 1.
    pub count: Option<(i64, i64)>,
    /// An explicit STEP requires a DO count and both x and y spacings.
    pub step: Option<(Dbu, Option<Dbu>)>,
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

/// The axis a `TRACKS` grid runs along.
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
    fn validate(&self) -> Result<(), WriteError> {
        if let Self::Polygon { points, .. } = self {
            validate_pin_polygon(points)?;
        }
        Ok(())
    }
}

fn validate_pin_polygon(points: &[(Dbu, Dbu)]) -> Result<(), WriteError> {
    if points.len() < 3 {
        return Err(WriteError::TooFewPolygonPoints);
    }
    for (index, (a, b)) in points.iter().zip(points.iter().cycle().skip(1)).enumerate() {
        let dx = a.0.abs_diff(b.0);
        let dy = a.1.abs_diff(b.1);
        if dx != 0 && dy != 0 && dx != dy {
            return Err(WriteError::InvalidPolygonEdge { point: index + 1 });
        }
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

/// One endpoint of a net.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Connection {
    /// `( compName pinName )`: a pin of a component.
    Component { component: String, pin: String },
    /// `( PIN pinName )`: a top-level pin from `PINS`.
    Pin(String),
}

/// Which of the two connectivity sections a net record belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetKind {
    Regular,
    Special,
}

/// A `NETS` or `SPECIALNETS` entry: what it connects and how it is wired.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Net {
    pub name: String,
    pub connections: Vec<Connection>,
    pub purpose: Option<Use>,
    /// The `+ ROUTED`, `+ FIXED` and `+ COVER` wiring groups, in file order.
    pub routes: Vec<Route>,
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
    /// At least one point, in path order.
    pub points: Vec<RoutePoint>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoutePoint {
    pub location: (Dbu, Dbu),
    /// Vias traversed here before the next point, in declaration order.
    pub vias: Vec<ViaReference>,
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

/// Where a component or a pin sits. An unplaced one has no location.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Placement {
    Unplaced,
    Placed(Position),
    Fixed(Position),
    Cover(Position),
}

/// A location and the orientation of what sits there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Position {
    pub location: (Dbu, Dbu),
    pub orientation: Orientation,
}

/// The eight orientations, mirrored (`F`) and rotated about the origin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Orientation {
    N,
    S,
    W,
    E,
    FN,
    FS,
    FE,
    FW,
}
