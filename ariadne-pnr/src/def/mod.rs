//! Reader and writer for the DEF 5.8 floorplan subset.
//!
//! Grammar follows the *LEF/DEF 5.8 Language Reference*, “DEF Syntax”: the
//! header statements “Version”, “Divider Character”, “Bus Bit Characters”,
//! “Design” and “Units”, then “Die Area”, “Row”, “Tracks” and the
//! “COMPONENTS” section. Distances are signed DBUs at the file's scale and
//! are never rescaled. A component carries a name, a model and a placement
//! status; an explicit UNPLACED and a `+` separator are read but not written,
//! and other sections and component properties produce a diagnostic. Keywords
//! are matched as written, in the uppercase every DEF writer uses.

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
    pub scale: DbuScale,
    pub die_area: Option<DieArea>,
    pub rows: Vec<Row>,
    pub tracks: Vec<Tracks>,
    pub components: Vec<Component>,
}

/// The die outline: two opposite corners, or the corners of a rectilinear
/// polygon in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DieArea {
    pub points: Vec<(Dbu, Dbu)>,
}

/// A `ROW` statement: a stripe of one site, repeated by `DO` and `STEP`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub name: String,
    pub site: String,
    pub origin: (Dbu, Dbu),
    pub orientation: Orientation,
    /// Site counts along x and y.
    pub count: Option<(i64, i64)>,
    /// Site steps along x, and along y when written.
    pub step: Option<(Dbu, Option<Dbu>)>,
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
