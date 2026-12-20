//! Reader and writer for the LEF 5.8 library subset: technology and macro
//! abstracts.
//!
//! Grammar and units follow the *LEF/DEF 5.8 Language Reference*, “LEF
//! Syntax”, sections “Units”, “Manufacturing Grid”, “Site”, “Layer (Routing)”,
//! “Layer (Nonrouting)”, “Macro”, “Macro Pin”, “Obs” and “Layer Geometries”.
//! Distances in this model are signed DBUs. Routing spacing supports plain
//! SPACING records. Cut spacing additionally supports CENTERTOCENTER and SAMENET.
//! A macro keeps its class, origin, foreign reference, size, symmetry and site.
//! A pin keeps its direction and use. Each `PORT` and `OBS` keeps `RECT` and
//! `POLYGON` geometry on explicit layers. Other rules and attributes produce a diagnostic.

use crate::geometry::{Dbu, DbuScale};

mod parser;
mod writer;
pub use parser::parse;
pub use writer::{write, WriteError};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Technology {
    pub scale: DbuScale,
    pub manufacturing_grid: Option<Dbu>,
    pub layers: Vec<Layer>,
    pub sites: Vec<CoreSite>,
    pub macros: Vec<Macro>,
}

impl Technology {
    /// The macro declared with this name, compared case-sensitively.
    pub fn macro_by_name(&self, name: &str) -> Option<&Macro> {
        self.macros.iter().find(|mac| mac.name == name)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoreSite {
    pub name: String,
    pub symmetry: Vec<Symmetry>,
    pub size: (Dbu, Dbu),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Symmetry {
    X,
    Y,
    R90,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Layer {
    pub name: String,
    pub kind: LayerKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LayerKind {
    Routing(RoutingLayer),
    Cut(CutLayer),
    Masterslice,
    Overlap,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Horizontal,
    Vertical,
    Diag45,
    Diag135,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AxisValues {
    One(Dbu),
    Two(Dbu, Dbu),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoutingLayer {
    pub direction: Direction,
    pub pitch: AxisValues,
    pub width: Dbu,
    pub offset: Option<AxisValues>,
    pub spacing: Vec<Dbu>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CutLayer {
    pub width: Option<Dbu>,
    pub spacing: Vec<CutSpacing>,
    pub enclosures: Vec<Enclosure>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CutSpacing {
    pub distance: Dbu,
    pub center_to_center: bool,
    pub same_net: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Above,
    Below,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EnclosureCondition {
    Width {
        min_width: Dbu,
        except_extra_cut: Option<Dbu>,
    },
    Length(Dbu),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Enclosure {
    pub side: Option<Side>,
    pub overhang: (Dbu, Dbu),
    pub condition: Option<EnclosureCondition>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Macro {
    pub name: String,
    pub class: MacroClass,
    pub origin: (Dbu, Dbu),
    pub foreign: Option<Foreign>,
    pub size: (Dbu, Dbu),
    pub symmetry: Vec<Symmetry>,
    pub site: Option<String>,
    pub pins: Vec<Pin>,
    pub obstructions: Vec<LayerGeometry>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MacroClass {
    Cover,
    Ring,
    Block,
    Core,
    Pad,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Foreign {
    pub name: String,
    pub origin: Option<(Dbu, Dbu)>,
    pub orientation: Option<Orientation>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Orientation {
    N,
    W,
    S,
    E,
    Fn,
    Fw,
    Fs,
    Fe,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pin {
    pub name: String,
    pub direction: PinDirection,
    pub purpose: PinUse,
    pub ports: Vec<Port>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PinDirection {
    Input,
    Output,
    OutputTristate,
    Inout,
    Feedthru,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum PinUse {
    #[default]
    Signal,
    Analog,
    Power,
    Ground,
    Clock,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Port {
    pub geometry: Vec<LayerGeometry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayerGeometry {
    pub layer: String,
    pub shapes: Vec<Shape>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Shape {
    Rect((Dbu, Dbu), (Dbu, Dbu)),
    Polygon(Vec<(Dbu, Dbu)>),
}

fn valid_polygon_edge((x1, y1): (Dbu, Dbu), (x2, y2): (Dbu, Dbu)) -> bool {
    x1 == x2 || y1 == y2 || x1.abs_diff(x2) == y1.abs_diff(y2)
}

// LEF/DEF 5.8, “Units”, table of LEF convert factors. DEF and the shared
// geometry API can have their own constraints on the scale.
fn valid_lef_scale(scale: i64) -> bool {
    matches!(
        scale,
        100 | 200 | 400 | 800 | 1000 | 2000 | 4000 | 8000 | 10000 | 20000
    )
}
