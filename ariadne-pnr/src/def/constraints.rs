//! Component options and the `BLOCKAGES`, `REGIONS` and `GROUPS` records of
//! the *LEF/DEF 5.8 Language Reference*, “DEF Syntax”.
use super::{PinRule, ViaGeometry, WriteError};
use crate::geometry::Dbu;

/// The options of a `COMPONENTS` entry besides its placement (“Components”).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ComponentOptions {
    /// `+ EEQMASTER`: the macro this one is electrically equivalent to.
    pub eeq_master: Option<String>,
    /// `+ SOURCE`.
    pub source: Option<ComponentSource>,
    /// `+ HALO`: a placement keep-out around the component.
    pub halo: Option<Halo>,
    /// `+ ROUTEHALO`: a routing keep-out around the component.
    pub route_halo: Option<RouteHalo>,
    /// `+ WEIGHT`.
    pub weight: Option<i64>,
    /// `+ REGION`: the `REGIONS` entry the component belongs in.
    pub region: Option<String>,
}

/// The value of a component's `+ SOURCE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComponentSource {
    Netlist,
    Dist,
    User,
    Timing,
}

impl ComponentSource {
    /// The uppercase keyword of `SOURCE`.
    pub(crate) fn keyword(self) -> &'static str {
        match self {
            Self::Netlist => "NETLIST",
            Self::Dist => "DIST",
            Self::User => "USER",
            Self::Timing => "TIMING",
        }
    }
}

/// `+ HALO [SOFT] left bottom right top`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Halo {
    pub soft: bool,
    pub left: Dbu,
    pub bottom: Dbu,
    pub right: Dbu,
    pub top: Dbu,
}

/// `+ ROUTEHALO haloDist minLayer maxLayer`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteHalo {
    pub distance: Dbu,
    pub min_layer: String,
    pub max_layer: String,
}

/// A `BLOCKAGES` entry (“Blockages”).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Blockage {
    Layer(LayerBlockage),
    Placement(PlacementBlockage),
}

/// The geometry of a layer blockage: a rectangle or a polygon.
pub type BlockageShape = ViaGeometry;

/// `- LAYER layerName`: a keep-out on one layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayerBlockage {
    pub layer: String,
    /// `+ SLOTS` or `+ FILLS`.
    pub purpose: Option<BlockagePurpose>,
    pub pushdown: bool,
    pub except_pg_net: bool,
    pub component: Option<String>,
    /// `+ SPACING` or `+ DESIGNRULEWIDTH`.
    pub rule: Option<PinRule>,
    pub mask: Option<u32>,
    /// At least one, in declaration order.
    pub shapes: Vec<BlockageShape>,
}

/// What a layer blockage keeps out, when it is not routing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockagePurpose {
    Slots,
    Fills,
}

/// `- PLACEMENT`: an area to keep cells out of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlacementBlockage {
    /// `+ SOFT` or `+ PARTIAL`. A hard blockage has neither.
    pub limit: Option<PlacementLimit>,
    pub pushdown: bool,
    pub component: Option<String>,
    /// At least one pair of opposite corners, in declaration order.
    pub rects: Vec<[(Dbu, Dbu); 2]>,
}

/// How a placement blockage that is not hard limits placement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlacementLimit {
    Soft,
    /// `+ PARTIAL maxDensity`: a percentage from 0 to 100, spelled as in the
    /// file.
    Partial(String),
}

/// The value of a `PARTIAL` density, when it is a percentage.
pub(crate) fn density(text: &str) -> Option<f64> {
    text.parse()
        .ok()
        .filter(|value| (0.0..=100.0).contains(value))
}

/// A `REGIONS` entry (“Regions”).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Region {
    pub name: String,
    /// At least one pair of opposite corners.
    pub rects: Vec<[(Dbu, Dbu); 2]>,
    /// `+ TYPE`.
    pub kind: Option<RegionKind>,
}

/// The value of a region's `+ TYPE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegionKind {
    Fence,
    Guide,
}

/// A `GROUPS` entry (“Groups”).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub name: String,
    /// Component names, or patterns that hold `*` or `%`.
    pub members: Vec<String>,
    /// `+ REGION`.
    pub region: Option<String>,
}

/// Whether a group member is a pattern rather than one component's name.
pub(crate) fn is_pattern(member: &str) -> bool {
    member.contains(['*', '%'])
}

impl Blockage {
    pub(super) fn validate(&self) -> Result<(), WriteError> {
        match self {
            Self::Layer(blockage) => {
                if blockage.shapes.is_empty() {
                    return Err(WriteError::EmptyBlockage);
                }
                for shape in &blockage.shapes {
                    if let ViaGeometry::Polygon(points) = shape {
                        super::validate_pin_polygon(points)?;
                    }
                }
            }
            Self::Placement(blockage) => {
                if blockage.rects.is_empty() {
                    return Err(WriteError::EmptyBlockage);
                }
                if let Some(PlacementLimit::Partial(text)) = &blockage.limit {
                    density(text).ok_or(WriteError::InvalidDensity)?;
                }
            }
        }
        Ok(())
    }
}
