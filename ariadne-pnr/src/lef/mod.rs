//! Reader and writer for the LEF 5.8 technology subset.
//!
//! Grammar and units follow the *LEF/DEF 5.8 Language Reference*, “LEF
//! Syntax”, sections “Units”, “Manufacturing Grid”, “Site”, “Layer (Routing)”,
//! “Layer (Nonrouting)”, “Via” and “Via Rule Generate”. Distances in this
//! model are signed DBUs. Routing spacing supports plain SPACING records; cut
//! spacing additionally supports CENTERTOCENTER and SAMENET. Other rules
//! produce a diagnostic.
//!
//! A fixed via keeps its RECT and POLYGON shapes per LAYER entry, in file
//! order. As described in “Via” and “Order of LEF Statements”, those entries
//! reference one declared cut layer and two distinct declared routing or
//! masterslice layers. All cut shapes in a fixed via must agree on whether
//! they have a mask. Points may be bare or parenthesized. Sub-statements
//! require semicolons, with one exception for “Via Rule Generate” Example 1-45:
//! the cut layer header may be followed directly by RECT. The writer includes
//! every semicolon. A via carrying VIARULE parameters, a via rule without
//! GENERATE, and PROPERTY statements produce a diagnostic.

use crate::geometry::{Dbu, DbuScale};
use std::collections::HashSet;
use std::num::NonZeroU32;

mod parser;
mod writer;
pub use parser::parse;
pub use writer::{write, WriteError};

#[derive(Debug, Clone, PartialEq)]
pub struct Technology {
    pub scale: DbuScale,
    pub manufacturing_grid: Option<Dbu>,
    pub layers: Vec<Layer>,
    pub sites: Vec<CoreSite>,
    pub vias: Vec<Via>,
    pub via_rules: Vec<ViaRule>,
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

/// A resistance in ohms. “Via” and “Via Rule Generate” type RESISTANCE as a
/// float in ohms: an electrical value that is not scaled to DBUs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Ohms(pub f64);

/// “Via”: a fixed via, its LAYER entries and shapes in file order. Shape
/// coordinates are relative to the via center.
#[derive(Debug, Clone, PartialEq)]
pub struct Via {
    pub name: String,
    pub default: bool,
    /// Lumped resistance of the whole via.
    pub resistance: Option<Ohms>,
    pub layers: Vec<ViaLayer>,
}

struct ViaGeometryError {
    layer: Option<usize>,
    reason: &'static str,
}

impl Via {
    fn validate_geometry(&self, layers: &[Layer]) -> Result<(), ViaGeometryError> {
        let mut seen = HashSet::new();
        let (mut cuts, mut conductors) = (0, 0);
        let mut cut_colored = None;
        for (index, entry) in self.layers.iter().enumerate() {
            let invalid = |reason| ViaGeometryError {
                layer: Some(index),
                reason,
            };
            if entry.shapes.is_empty() {
                return Err(invalid("via layer must have at least one RECT or POLYGON"));
            }
            let layer = layers
                .iter()
                .find(|layer| layer.name == entry.name)
                .ok_or_else(|| invalid("via layer is not declared"))?;
            let distinct = usize::from(seen.insert(entry.name.as_str()));
            let is_cut = match layer.kind {
                LayerKind::Cut(_) => {
                    cuts += distinct;
                    if cuts > 1 {
                        return Err(invalid("fixed via has more than one cut layer"));
                    }
                    true
                }
                LayerKind::Routing(_) | LayerKind::Masterslice => {
                    conductors += distinct;
                    if conductors > 2 {
                        return Err(invalid("fixed via has more than two conductor layers"));
                    }
                    false
                }
                LayerKind::Overlap => {
                    return Err(invalid("via layer must be CUT, ROUTING or MASTERSLICE"));
                }
            };
            for shape in &entry.shapes {
                let colored = match shape {
                    ViaShape::Rect { mask, .. } => mask.is_some(),
                    ViaShape::Polygon { points, .. } if points.len() < 3 => {
                        return Err(invalid("via polygon must have at least three points"));
                    }
                    ViaShape::Polygon { mask, .. } => mask.is_some(),
                };
                if is_cut && *cut_colored.get_or_insert(colored) != colored {
                    return Err(invalid(
                        "fixed via cut shapes must all have masks or all omit them",
                    ));
                }
            }
        }
        if cuts != 1 || conductors != 2 {
            return Err(ViaGeometryError {
                layer: None,
                reason: "fixed via requires one cut layer and two distinct routing or masterslice layers",
            });
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViaLayer {
    pub name: String,
    pub shapes: Vec<ViaShape>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ViaShape {
    /// `RECT [MASK maskNum] pt pt`: two opposite corners.
    Rect {
        /// A positive integer naming a double- or triple-patterning mask.
        mask: Option<NonZeroU32>,
        corners: [(Dbu, Dbu); 2],
    },
    /// `POLYGON [MASK maskNum] pt pt pt ...`: at least three points.
    Polygon {
        mask: Option<NonZeroU32>,
        points: Vec<(Dbu, Dbu)>,
    },
}

/// “Via Rule Generate”: the formula for via arrays between two routing or
/// masterslice layers. The name DEFAULT is reserved.
#[derive(Debug, Clone, PartialEq)]
pub struct ViaRule {
    pub name: String,
    pub default: bool,
    /// The two routing layers in file order.
    pub routing: [ViaRuleRouting; 2],
    pub cut: ViaRuleCut,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViaRuleRouting {
    pub name: String,
    /// `ENCLOSURE overhang1 overhang2`: the metal covers the via on two
    /// opposite sides by at least overhang1 and on the other two by overhang2.
    pub enclosure: (Dbu, Dbu),
    /// `WIDTH minWidth TO maxWidth`: the inclusive wire width range the rule
    /// applies to; all widths when `None`.
    pub width: Option<(Dbu, Dbu)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ViaRuleCut {
    pub name: String,
    /// `RECT pt pt`: the lower left contact cut rectangle.
    pub rect: [(Dbu, Dbu); 2],
    /// `SPACING xSpacing BY ySpacing`: center-to-center.
    pub spacing: (Dbu, Dbu),
    /// `RESISTANCE resistancePerCut`: ohms per cut, the cut layer's
    /// resistance when `None`.
    pub resistance: Option<Ohms>,
}

// LEF/DEF 5.8, “Units”, table of LEF convert factors. DEF and the shared
// geometry API can have their own constraints on the scale.
fn valid_lef_scale(scale: i64) -> bool {
    matches!(
        scale,
        100 | 200 | 400 | 800 | 1000 | 2000 | 4000 | 8000 | 10000 | 20000
    )
}
