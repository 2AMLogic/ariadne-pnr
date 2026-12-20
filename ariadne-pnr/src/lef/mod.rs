//! Reader and writer for the LEF 5.8 technology subset.
//!
//! Grammar and units follow the *LEF/DEF 5.8 Language Reference*, “LEF
//! Syntax”, sections “Units”, “Manufacturing Grid”, “Site”, “Layer (Routing)”
//! and “Layer (Nonrouting)”. Distances in this model are signed DBUs.
//! Routing spacing supports plain SPACING records; cut spacing additionally
//! supports CENTERTOCENTER and SAMENET. Other rules produce a diagnostic.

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

// LEF/DEF 5.8, “Units”, table of LEF convert factors. DEF and the shared
// geometry API can have their own constraints on the scale.
fn valid_lef_scale(scale: i64) -> bool {
    matches!(
        scale,
        100 | 200 | 400 | 800 | 1000 | 2000 | 4000 | 8000 | 10000 | 20000
    )
}
