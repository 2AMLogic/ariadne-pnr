//! Reader and writer for the DEF 5.8 floorplan and connectivity subset.
//!
//! Grammar follows the *LEF/DEF 5.8 Language Reference*, “DEF Syntax”: the
//! header statements “Version”, “Divider Character”, “Bus Bit Characters”,
//! “Design” and “Units”, then “Die Area”, “Rows”, “Tracks”, the
//! “Components”, “Pins”, “Nets” and “Special Nets” sections. Coordinates are
//! signed DBUs at the file's scale. Keywords are case-insensitive per
//! “Typographic and Syntax Conventions”. Identifiers retain their spelling.
//! The writer emits uppercase keywords and uses the bare component entry for
//! unplaced instances.
//!
//! A pin keeps its net, `SPECIAL` flag, direction, use, `LAYER` rectangles
//! and `POLYGON` points per `PORT`, and placement status. A regular or
//! special net keeps its connections to component pins and top-level pins,
//! and its `USE`. Other pin and net options, including routed wiring, produce
//! a diagnostic.

use crate::geometry::{Dbu, DbuScale};

mod parser;
mod writer;
pub use parser::parse;
pub use writer::{write, WriteError};

/// One DEF file: its header, floorplan records, component placements and
/// connectivity.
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
    pub nets: Vec<Net>,
    pub special_nets: Vec<Net>,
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
    /// with at least one shape.
    pub ports: Vec<Port>,
    /// `Unplaced` when the pin has no status.
    pub placement: Placement,
}

impl Pin {
    /// Whether the pin carries a coordinate, which needs UNITS.
    fn has_coordinates(&self) -> bool {
        !self.ports.is_empty() || self.placement != Placement::Unplaced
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
    /// At least three points.
    Polygon {
        layer: String,
        rule: Option<PinRule>,
        points: Vec<(Dbu, Dbu)>,
    },
}

impl PinShape {
    fn validate(&self) -> Result<(), WriteError> {
        match self {
            Self::Polygon { points, .. } if points.len() < 3 => {
                Err(WriteError::TooFewPolygonPoints)
            }
            _ => Ok(()),
        }
    }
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

/// A `NETS` or `SPECIALNETS` entry and what it connects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Net {
    pub name: String,
    pub connections: Vec<Connection>,
    pub purpose: Option<Use>,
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
