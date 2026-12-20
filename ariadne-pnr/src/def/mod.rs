//! Reader and writer for the DEF 5.8 floorplan subset.
//!
//! Grammar follows the *LEF/DEF 5.8 Language Reference*, “DEF Syntax”: the
//! header statements “Version”, “Divider Character”, “Bus Bit Characters”,
//! “Design” and “Units”, then “Die Area”, “Rows”, “Tracks” and the
//! “Components” section. Coordinates are signed DBUs at the file's scale.
//! Keywords are case-insensitive per “Typographic and Syntax Conventions”.
//! Identifiers retain their spelling. The writer emits uppercase keywords
//! and uses the bare component entry for unplaced instances.

use crate::geometry::{Dbu, DbuScale};

mod parser;
mod writer;
pub use parser::parse;
pub use writer::{write, WriteError};

/// One DEF file: its header, floorplan records and component placements.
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

/// Where a component sits. An unplaced component has no location.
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
