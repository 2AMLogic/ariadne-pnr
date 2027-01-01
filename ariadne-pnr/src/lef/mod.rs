//! Reader and writer for the LEF 5.8 library subset: technology and macro
//! abstracts.
//!
//! Grammar and units follow the *LEF/DEF 5.8 Language Reference*, “LEF
//! Syntax”, sections “Units”, “Manufacturing Grid”, “Site”, “Layer (Routing)”,
//! “Layer (Nonrouting)”, “Via”, “Via Rule Generate”, “Macro”, “Macro Pin”, “Obs”
//! and “Layer Geometries”. Distances in this
//! model are signed DBUs. Routing spacing supports bare `SPACING`, simple
//! `SPACING ... RANGE` rules ([`SpacingRange`]) and a
//! SPACINGTABLE of parallel run lengths ([`SpacingTable`]); cut spacing
//! additionally supports CENTERTOCENTER and SAMENET. The other rules listed
//! under “Statements outside the model” are read and counted, not kept. Any
//! further keyword produces a diagnostic.
//!
//! # Versions
//!
//! [`parse`] and [`load_cells`] read a file that declares `VERSION 5.6`,
//! `VERSION 5.7` or `VERSION 5.8`, or no version at all. They apply the one
//! grammar described here to each of them and do not reject a 5.6 or 5.7 file
//! for using a 5.8 addition such as `MASK`.
//! Any other version is a diagnostic at the number: reading one needs
//! fixtures for the grammar that version accepts. [`write`](fn@write) always
//! emits `VERSION 5.8`.
//!
//! # Statements outside the model
//!
//! The reader consumes these standard statements without modelling them. It
//! checks each one against its grammar in the reference, through the
//! statement's own terminator, and counts it in [`Technology::omitted`].
//!
//! | Block | Statements |
//! |---|---|
//! | library | `BUSBITCHARS`, `DIVIDERCHAR`, `CLEARANCEMEASURE`, `NOWIREEXTENSIONATPIN`, `USEMINSPACING`, `PROPERTYDEFINITIONS`, `SPACING` |
//! | `UNITS` | `TIME`, `CAPACITANCE`, `RESISTANCE`, `POWER`, `CURRENT`, `VOLTAGE`, `FREQUENCY` |
//! | routing layer | `SPACING` with qualifiers beyond a single `RANGE`, the `SPACINGTABLE` forms `INFLUENCE`, `TWOWIDTHS` and `ORTHOGONAL`, `MINWIDTH`, `MAXWIDTH`, `MINENCLOSEDAREA`, `MINIMUMCUT`, `HEIGHT`, `RESISTANCE`, `CAPACITANCE`, `EDGECAPACITANCE`, `MINIMUMDENSITY`, `MAXIMUMDENSITY`, `DENSITYCHECKWINDOW`, `DENSITYCHECKSTEP`, `FILLACTIVESPACING`, `ACCURRENTDENSITY`, `DCCURRENTDENSITY`, `PROPERTY` |
//! | cut layer | `SPACING` with a qualifier other than `CENTERTOCENTER` and `SAMENET`, `SPACINGTABLE`, `PREFERENCLOSURE`, `RESISTANCE`, `ACCURRENTDENSITY`, `DCCURRENTDENSITY`, `PROPERTY` |
//! | masterslice layer, overlap layer, fixed via | `PROPERTY` |
//! | macro `PIN` | `SHAPE {ABUTMENT | RING | FEEDTHRU}`; `NETEXPR "netExprPropName defaultNetName"` |
//!
//! # Antenna rules
//!
//! A routing or cut layer keeps `THICKNESS` and every `ANTENNA` statement
//! of “Layer (Routing)” and “Layer (Cut)” in
//! [`antenna`](RoutingLayer::antenna), in declaration order: `ANTENNAMODEL`,
//! `ANTENNAAREARATIO`, `ANTENNADIFFAREARATIO`, `ANTENNACUMAREARATIO`,
//! `ANTENNACUMDIFFAREARATIO`, `ANTENNAAREAFACTOR`,
//! `ANTENNACUMROUTINGPLUSCUT`, `ANTENNAGATEPLUSDIFF`, `ANTENNAAREAMINUSDIFF`
//! and `ANTENNAAREADIFFREDUCEPWL`, and on a routing layer alone
//! `ANTENNASIDEAREARATIO`, `ANTENNADIFFSIDEAREARATIO`,
//! `ANTENNACUMSIDEAREARATIO`, `ANTENNACUMDIFFSIDEAREARATIO` and
//! `ANTENNASIDEAREAFACTOR`. A macro pin keeps `ANTENNAMODEL`,
//! `ANTENNAPARTIALMETALAREA`, `ANTENNAPARTIALMETALSIDEAREA`,
//! `ANTENNAPARTIALCUTAREA`, `ANTENNAGATEAREA` and `ANTENNADIFFAREA`, each `value [LAYER layerName]`,
//! in [`Pin::antenna`]. An `ANTENNAMODEL` statement, `OXIDE1` to `OXIDE32` on
//! a layer and `OXIDE1` to `OXIDE4` on a pin, applies to the statements
//! after it up to the next one; statements before any model belong to
//! `OXIDE1`. A statement repeated for one model is kept, and the last one is
//! the one in force (“Layer (Routing)”, `ANTENNAMODEL`). A pin's partial and
//! diffusion areas do not vary with the model (“Macro Pin”).
//! Ratios and factors are finite nonnegative numbers, areas are in square
//! microns, and none is scaled: the model keeps the number the file
//! states. A diffusion-dependent limit is a number or `PWL` with at least
//! two points. A side-area statement on a cut layer, an oxide model out of
//! range, a negative value and a `PWL` of one point are diagnostics at the
//! offending token.
//!
//! The reference gives the library-level `SPACING` block no statement of its
//! own: “LEF Statement Definitions” has none for it and “Order of LEF
//! Statements” does not list it. It writes the block once, among the
//! statements Appendix B “Optimizing LEF Technology for Place and Route”
//! discusses: `SAMENET layerName layerName minSpace [STACK] ;` entries,
//! closed by `END SPACING`. `SAMENET` is thus the one entry kind the
//! reference gives, and the reader reads exactly that: zero or more
//! `SAMENET layerName layerName minSpacing [STACK] ;` entries, closed by
//! `END SPACING`. A keyword inside the block that is not `SAMENET` is a
//! diagnostic at that keyword; the reference gives no such entry to read.
//! The block counts as one statement whatever its number of entries.
//!
//! A statement in a block the table does not give it, and a keyword outside
//! both the model and the table, is a diagnostic at that keyword. So is a
//! statement, table, block or quoted string that does not close. A property
//! string runs from one double quote to the next, across white space, new
//! lines and semicolons, per “Character Information”. The statement that
//! holds it ends at the semicolon after the closing quote.
//!
//! [`Omissions`] is the record: one entry per keyword, block and input, with
//! its count and the span of its first use, in order of first use. The table
//! of omitted statements bounds the length of the list, so no detail is ever
//! dropped. [`write`](fn@write) reproduces the model alone, so for a library
//! whose record is not empty it returns [`WriteError::OmittedStatements`]. A
//! library whose record is empty round-trips without loss.
//!
//! # Which input a span belongs to
//!
//! A span is a byte range of one input, and [`Omission::input`] names it.
//! The record of the file [`parse`] read holds [`OmissionInput::Technology`]
//! entries, and its spans are byte ranges of that file. [`load_cells`] adds
//! [`OmissionInput::Cells`] entries for the cell file, whose spans are byte
//! ranges of the cell file, and leaves the technology entries as they were.
//! A statement that stands in both files, such as `DIVIDERCHAR`, is listed
//! once per input, so each span is read against the right file. The cell
//! entries aggregate every cell file loaded so far: a kind that several of
//! them omit is listed once, with the span of its first occurrence in the
//! earliest of them. The record [`load_cells`] returns describes that load
//! alone. A cell load that fails with a diagnostic changes neither the
//! macros nor the record.
//!
//! Keywords and enumerated values are case-insensitive per “Typographic and
//! Syntax Conventions” and match in any ASCII case; identifiers retain their
//! spelling. A bare `END` closes a `PORT` or `OBS` block. Both words in
//! `END LIBRARY` and `END UNITS` are keywords. For named blocks, the “LEF
//! Syntax” grammars use `END layerName`, `END siteName`, `END viaName`,
//! `END viaRuleName`, `END macroName` and `END pinName`. In each case the
//! identifier must repeat the declared spelling exactly. The writer emits
//! uppercase keywords and each name as it was read.
//!
//! A fixed via keeps its RECT and POLYGON shapes per LAYER entry, in file
//! order. “Via” writes its RESISTANCE ahead of the LAYER entries. Open PDK
//! technology files also put it after the geometry, so the reader takes it
//! before, between or after the entries, once. The writer emits it first.
//! As described in “Via” and “Order of LEF Statements”, those entries
//! reference one declared cut layer between two distinct declared routing or
//! masterslice layers. Generated rules use the same stack roles and allow
//! one default per layer combination. All cut shapes in a fixed via must
//! agree on whether they have a mask. Polygon edges must be horizontal,
//! vertical, or 45 degrees. Points may be bare or parenthesized. Sub-statements
//! require semicolons, with one exception for “Via Rule Generate” Example 1-45:
//! the cut layer header may be followed directly by RECT. The writer includes
//! every semicolon. A via carrying VIARULE parameters and a via rule without
//! GENERATE produce a diagnostic, as does PROPERTY in a generated rule.
//!
//! A macro keeps its class, origin, foreign references, size, symmetry and site.
//! “Macro” lists `CLASS`, `FOREIGN`, `ORIGIN`, `SIZE`, `SYMMETRY` and `SITE`
//! in that order, before `PIN` and `OBS`, and makes the order mandatory:
//! “The keywords must be specified in the given order. For example if ORIGIN
//! and SITE are both defined, ORIGIN must be specified first.” The reader
//! does not enforce it, a deliberate relaxation. Each of the six states one
//! property on its own, all but `FOREIGN` at most once, so the order does
//! not change what a macro means. The Nangate45 platform writes
//! `CLASS ORIGIN FOREIGN SIZE SYMMETRY SITE` in one of its standard-cell
//! LEFs, `CLASS FOREIGN ORIGIN SYMMETRY SITE SIZE` in its other two, and
//! `FOREIGN SYMMETRY SIZE CLASS` in its memories, none of them the
//! reference's order, so a reader that required the order would refuse all
//! three.
//! Its class keeps the subclass of a `CORE` or `ENDCAP` macro. A pin keeps its
//! direction and use. Each `PORT` keeps `RECT` and `POLYGON` geometry on
//! explicit layers. Geometry from all `OBS` blocks is kept in declaration
//! order. To read a split library, use [`parse`] for the technology file,
//! then [`load_cells`] for each cell file.

use crate::geometry::{first_invalid_edge, valid_polygon_edge, Dbu, DbuScale};
use std::collections::HashMap;
use std::num::{NonZeroU32, NonZeroU8};

mod omitted;
mod parser;
mod writer;
pub use crate::geometry::Orientation;
pub use omitted::{Omission, OmissionContext, OmissionInput, Omissions};
pub use parser::{load_cells, parse};
pub use writer::{write, WriteError};

#[derive(Debug, Clone, PartialEq)]
pub struct Technology {
    pub scale: DbuScale,
    pub manufacturing_grid: Option<Dbu>,
    pub layers: Vec<Layer>,
    pub sites: Vec<CoreSite>,
    pub vias: Vec<Via>,
    pub via_rules: Vec<ViaRule>,
    pub macros: Vec<Macro>,
    /// The standard statements the reader consumed without modelling them,
    /// in this file and in every cell file loaded into it. Empty for a
    /// library that holds everything its sources said.
    pub omitted: Omissions,
}

impl Technology {
    /// The macro declared with this name, compared case-sensitively.
    pub fn macro_by_name(&self, name: &str) -> Option<&Macro> {
        self.macros.iter().find(|mac| mac.name == name)
    }

    /// The macros by name, compared case-sensitively, for the stages that
    /// must not let declaration order decide geometry: placement, metrics
    /// and routing supply. A name declared once maps to its macro and a
    /// name declared again to `None`, whatever the order and content of its
    /// declarations. [`HashMap::get`] therefore tells the three cases apart:
    /// `Some(Some(_))` is one macro, `Some(None)` a repeated name and `None`
    /// a name the library does not declare. Unlike [`Technology::macro_by_name`],
    /// the index never returns the first of several macros of one name.
    pub(crate) fn macro_index(&self) -> HashMap<&str, Option<&Macro>> {
        let mut macros = HashMap::with_capacity(self.macros.len());
        for macro_ in &self.macros {
            macros
                .entry(macro_.name.as_str())
                .and_modify(|unique| *unique = None)
                .or_insert(Some(macro_));
        }
        macros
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

#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    pub name: String,
    pub kind: LayerKind,
}

#[derive(Debug, Clone, PartialEq)]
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

#[derive(Debug, Clone, PartialEq)]
pub struct RoutingLayer {
    pub direction: Direction,
    pub pitch: AxisValues,
    pub width: Dbu,
    pub offset: Option<AxisValues>,
    pub spacing: Vec<Dbu>,
    /// Plain `SPACING distance RANGE minWidth maxWidth` rules in declaration order.
    pub spacing_ranges: Vec<SpacingRange>,
    /// The `SPACINGTABLE` of parallel run lengths, when the layer declares
    /// one; the `INFLUENCE`, `TWOWIDTHS` and `ORTHOGONAL` tables are counted
    /// as omitted.
    pub spacing_table: Option<SpacingTable>,
    /// The `AREA` statement, the least area of a piece of metal on the
    /// layer, in *square* database units. The value is exact: a decimal with
    /// no exact square-unit value is refused with a span diagnostic, never
    /// rounded, as are a negative value and one beyond the signed 64-bit
    /// range.
    pub min_area: Option<i64>,
    /// The `THICKNESS` statement, in database units, read like any other
    /// distance. The side-area antenna ratios need it.
    pub thickness: Option<Dbu>,
    /// The `ANTENNA` statements, in declaration order.
    pub antenna: Vec<AntennaRule>,
}

/// *LEF/DEF 5.8 Language Reference*, “Layer (Routing)”, “Using Spacing Rules”.
/// Either shape's width can fall in the inclusive interval. All values are DBU.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpacingRange {
    pub distance: Dbu,
    pub min_width: Dbu,
    pub max_width: Dbu,
}

impl SpacingRange {
    pub(crate) fn validate(&self) -> Result<(), &'static str> {
        if self.distance < 0 || self.min_width < 0 || self.max_width < self.min_width {
            return Err(
                "SPACING RANGE needs a nonnegative distance and ordered nonnegative widths",
            );
        }
        Ok(())
    }
}

/// A routing layer's `SPACINGTABLE` of parallel run lengths (*LEF/DEF 5.8
/// Language Reference*, “Layer (Routing)”): the spacing between two wires
/// of a width that run side by side for at least a length.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpacingTable {
    /// The least parallel run length of each column, in increasing order.
    pub run_lengths: Vec<Dbu>,
    /// One `WIDTH` row, in declaration order.
    pub rows: Vec<SpacingRow>,
}

impl SpacingTable {
    /// Check the public model before using the table to emit LEF or route metal.
    pub(crate) fn validate(&self) -> Result<(), &'static str> {
        if self.run_lengths.is_empty() || self.rows.is_empty() {
            return Err("SPACINGTABLE needs at least one run length and one WIDTH row");
        }
        if self.run_lengths[0] < 0 || self.run_lengths.windows(2).any(|w| w[0] >= w[1]) {
            return Err("SPACINGTABLE run lengths must be nonnegative and increasing");
        }
        if self
            .rows
            .windows(2)
            .any(|w| w[0].min_width >= w[1].min_width)
        {
            return Err("SPACINGTABLE WIDTH rows must be in increasing order");
        }
        for row in &self.rows {
            if row.min_width < 0 || row.max_width.is_some_and(|max| max < row.min_width) {
                return Err("SPACINGTABLE widths must be nonnegative and ordered");
            }
            if row.spacings.len() != self.run_lengths.len() {
                return Err("SPACINGTABLE needs one spacing per run length in every WIDTH row");
            }
            if row.spacings.iter().any(|&spacing| spacing < 0) {
                return Err("SPACINGTABLE spacings must be nonnegative");
            }
        }
        Ok(())
    }

    /// The largest spacing of the row that applies to a wire of `width`:
    /// the row with the greatest `min_width` not above it, or the first row
    /// when every row starts above it. The row's greatest value is taken
    /// over its run lengths, the spacing of the longest parallel run.
    ///
    /// The `max_width` of a row is kept and written back but does not
    /// choose the row: a width above every row's `min_width` belongs to the
    /// widest row.
    pub fn spacing(&self, width: Dbu) -> Option<Dbu> {
        let row = self
            .rows
            .iter()
            .rev()
            .find(|row| row.min_width <= width)
            .or(self.rows.first())?;
        row.spacings.iter().copied().max()
    }
}

/// One `WIDTH` row of a [`SpacingTable`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpacingRow {
    /// The least wire width the row applies to.
    pub min_width: Dbu,
    /// The greatest wire width the row applies to, when it states one.
    pub max_width: Option<Dbu>,
    /// One spacing per run length of the table.
    pub spacings: Vec<Dbu>,
}

/// `ARRAYSPACING [LONGARRAY] [WIDTH viaWidth] CUTSPACING cutSpacing
/// {ARRAYCUTS arrayCuts SPACING arraySpacing} ...`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArraySpacing {
    pub long_array: bool,
    pub via_width: Option<Dbu>,
    pub cut_spacing: Dbu,
    /// Each `arrayCuts` with its `arraySpacing`.
    pub arrays: Vec<(i64, Dbu)>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct CutLayer {
    pub width: Option<Dbu>,
    pub spacing: Vec<CutSpacing>,
    pub enclosures: Vec<Enclosure>,
    /// The `ARRAYSPACING` statements. The power stage applies their spacings
    /// to the vias it generates; routing and the checks do not, and report
    /// them as unmodelled.
    pub array_spacing: Vec<ArraySpacing>,
    /// The `ANTENNA` statements, in declaration order. A cut layer holds no
    /// side-area rule: the reference gives those to routing layers alone.
    pub antenna: Vec<AntennaRule>,
}

/// The oxide model an antenna rule applies to, `OXIDE1` to `OXIDE32` on a
/// layer and `OXIDE1` to `OXIDE4` on a macro pin (*LEF/DEF 5.8 Language
/// Reference*, “Layer (Routing)” and “Macro Pin”).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct OxideModel(pub NonZeroU8);

impl OxideModel {
    /// `OXIDE1`, the model the antenna statements before any `ANTENNAMODEL`
    /// apply to.
    pub const OXIDE1: Self = Self(NonZeroU8::new(1).expect("one is nonzero"));

    fn keyword(self) -> String {
        format!("OXIDE{}", self.0)
    }
}

/// The last oxide model a layer's `ANTENNAMODEL` names.
pub(crate) const LAYER_OXIDES: u8 = 32;
/// The last oxide model a pin's `ANTENNAMODEL` names: “Macro Pin” lists
/// `OXIDE1` to `OXIDE4`.
pub(crate) const PIN_OXIDES: u8 = 4;

/// An antenna limit: a number, or a piecewise-linear function of the
/// diffusion area on the net, in square microns, whose points are in
/// increasing order of area.
#[derive(Debug, Clone, PartialEq)]
pub enum AntennaRatio {
    Value(f64),
    Piecewise(Vec<(f64, f64)>),
}

/// An antenna area factor, `value [DIFFUSEONLY]`: `diffuse_only` when the
/// factor scales the metal area for the diffusion ratios alone.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AntennaFactor {
    pub value: f64,
    pub diffuse_only: bool,
}

/// One `ANTENNA` statement of a routing or cut layer (*LEF/DEF 5.8 Language
/// Reference*, “Layer (Routing)” and “Layer (Cut)”), in declaration order.
/// The [`AntennaRule::Model`] statement chooses the oxide model of every
/// statement after it up to the next one; statements before any model
/// statement belong to `OXIDE1`. The last of a repeated statement is in force.
#[derive(Debug, Clone, PartialEq)]
pub enum AntennaRule {
    Model(OxideModel),
    AreaRatio(AntennaRatio),
    DiffAreaRatio(AntennaRatio),
    CumAreaRatio(f64),
    CumDiffAreaRatio(AntennaRatio),
    AreaFactor(AntennaFactor),
    SideAreaRatio(f64),
    DiffSideAreaRatio(AntennaRatio),
    CumSideAreaRatio(f64),
    CumDiffSideAreaRatio(AntennaRatio),
    SideAreaFactor(AntennaFactor),
    CumRoutingPlusCut,
    GatePlusDiff(f64),
    AreaMinusDiff(f64),
    /// `ANTENNAAREADIFFREDUCEPWL`: the piecewise-linear factor.
    AreaDiffReduce(Vec<(f64, f64)>),
}

impl AntennaRule {
    /// Whether the statement is legal in a `LAYER` of `TYPE CUT`: the
    /// reference gives the five side-area statements to routing layers.
    pub(crate) fn on_cut_layer(&self) -> bool {
        !matches!(
            self,
            Self::SideAreaRatio(_)
                | Self::DiffSideAreaRatio(_)
                | Self::CumSideAreaRatio(_)
                | Self::CumDiffSideAreaRatio(_)
                | Self::SideAreaFactor(_)
        )
    }

    pub(crate) fn keyword(&self) -> &'static str {
        match self {
            Self::Model(_) => "ANTENNAMODEL",
            Self::AreaRatio(_) => "ANTENNAAREARATIO",
            Self::DiffAreaRatio(_) => "ANTENNADIFFAREARATIO",
            Self::CumAreaRatio(_) => "ANTENNACUMAREARATIO",
            Self::CumDiffAreaRatio(_) => "ANTENNACUMDIFFAREARATIO",
            Self::AreaFactor(_) => "ANTENNAAREAFACTOR",
            Self::SideAreaRatio(_) => "ANTENNASIDEAREARATIO",
            Self::DiffSideAreaRatio(_) => "ANTENNADIFFSIDEAREARATIO",
            Self::CumSideAreaRatio(_) => "ANTENNACUMSIDEAREARATIO",
            Self::CumDiffSideAreaRatio(_) => "ANTENNACUMDIFFSIDEAREARATIO",
            Self::SideAreaFactor(_) => "ANTENNASIDEAREAFACTOR",
            Self::CumRoutingPlusCut => "ANTENNACUMROUTINGPLUSCUT",
            Self::GatePlusDiff(_) => "ANTENNAGATEPLUSDIFF",
            Self::AreaMinusDiff(_) => "ANTENNAAREAMINUSDIFF",
            Self::AreaDiffReduce(_) => "ANTENNAAREADIFFREDUCEPWL",
        }
    }
}

/// A macro pin's antenna area in square microns, for the routing layer
/// `layer` names when the statement names one.
#[derive(Debug, Clone, PartialEq)]
pub struct PinArea {
    pub value: f64,
    pub layer: Option<String>,
}

/// One antenna statement of a macro pin (*LEF/DEF 5.8 Language Reference*,
/// “Macro Pin”), in declaration order. A model statement chooses the oxide
/// model of the area statements after it, as on a layer.
#[derive(Debug, Clone, PartialEq)]
pub enum PinAntenna {
    Model(OxideModel),
    PartialMetalArea(PinArea),
    PartialMetalSideArea(PinArea),
    PartialCutArea(PinArea),
    GateArea(PinArea),
    DiffArea(PinArea),
}

impl PinAntenna {
    /// The area statement with its layer and value, or `None` for a model.
    pub fn area(&self) -> Option<&PinArea> {
        match self {
            Self::Model(_) => None,
            Self::PartialMetalArea(area)
            | Self::PartialMetalSideArea(area)
            | Self::PartialCutArea(area)
            | Self::GateArea(area)
            | Self::DiffArea(area) => Some(area),
        }
    }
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
    location: ViaGeometryLocation,
    reason: &'static str,
}

enum ViaGeometryLocation {
    End,
    Layer(usize),
    Shape { layer: usize, shape: usize },
}

impl Via {
    fn validate_geometry(&self, layers: &[Layer]) -> Result<(), ViaGeometryError> {
        let mut cut = None;
        let mut conductors = Vec::with_capacity(2);
        let mut cut_colored = None;
        for (index, entry) in self.layers.iter().enumerate() {
            let invalid = |reason| ViaGeometryError {
                location: ViaGeometryLocation::Layer(index),
                reason,
            };
            if entry.shapes.is_empty() {
                return Err(invalid("via layer must have at least one RECT or POLYGON"));
            }
            let (position, layer) = declared_layer(layers, &entry.name)
                .ok_or_else(|| invalid("via layer is not declared"))?;
            let is_cut = match layer.kind {
                LayerKind::Cut(_) => {
                    if cut.get_or_insert((position, index)).0 != position {
                        return Err(invalid("fixed via has more than one cut layer"));
                    }
                    true
                }
                LayerKind::Routing(_) | LayerKind::Masterslice => {
                    if !conductors.contains(&position) {
                        if conductors.len() == 2 {
                            return Err(invalid("fixed via has more than two conductor layers"));
                        }
                        conductors.push(position);
                    }
                    false
                }
                LayerKind::Overlap => {
                    return Err(invalid("via layer must be CUT, ROUTING or MASTERSLICE"));
                }
            };
            for (shape, geometry) in entry.shapes.iter().enumerate() {
                let colored = match geometry {
                    ViaShape::Rect { mask, .. } => mask.is_some(),
                    ViaShape::Polygon { mask, points } => {
                        validate_polygon(points).map_err(|reason| ViaGeometryError {
                            location: ViaGeometryLocation::Shape {
                                layer: index,
                                shape,
                            },
                            reason,
                        })?;
                        mask.is_some()
                    }
                };
                if is_cut && *cut_colored.get_or_insert(colored) != colored {
                    return Err(invalid(
                        "fixed via cut shapes must all have masks or all omit them",
                    ));
                }
            }
        }
        let (Some((cut, entry)), &[first, second]) = (cut, conductors.as_slice()) else {
            return Err(ViaGeometryError {
                location: ViaGeometryLocation::End,
                reason: "fixed via requires one cut layer and two distinct routing or masterslice layers",
            });
        };
        if via_stack([first, second], cut).is_none() {
            return Err(ViaGeometryError {
                location: ViaGeometryLocation::Layer(entry),
                reason: "cut layer must lie between the conductor layers in the declared stack",
            });
        }
        Ok(())
    }
}

fn declared_layer<'a>(layers: &'a [Layer], name: &str) -> Option<(usize, &'a Layer)> {
    layers
        .iter()
        .enumerate()
        .find(|(_, layer)| layer.name == name)
}

// Canonicalize the physical combination without changing via entry order.
fn via_stack([first, second]: [usize; 2], cut: usize) -> Option<[usize; 3]> {
    let (lower, upper) = (first.min(second), first.max(second));
    (lower < cut && cut < upper).then_some([lower, cut, upper])
}

fn validate_polygon(points: &[(Dbu, Dbu)]) -> Result<(), &'static str> {
    if points.len() < 3 {
        return Err("via polygon must have at least three points");
    }
    if first_invalid_edge(points).is_some() {
        return Err("via polygon edges must be horizontal, vertical, or 45 degrees");
    }
    Ok(())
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
/// masterslice layers. The name DEFAULT is reserved, whatever its case.
#[derive(Debug, Clone, PartialEq)]
pub struct ViaRule {
    pub name: String,
    pub default: bool,
    /// The two routing layers in file order.
    pub routing: [ViaRuleRouting; 2],
    pub cut: ViaRuleCut,
}

impl ViaRule {
    fn layer_names(&self) -> [&str; 3] {
        [&self.routing[0].name, &self.routing[1].name, &self.cut.name]
    }

    fn validate_layers(&self, layers: &[Layer]) -> Result<[usize; 3], (usize, &'static str)> {
        let mut positions = [0; 3];
        for (index, name) in self.layer_names().into_iter().enumerate() {
            let (position, layer) =
                declared_layer(layers, name).ok_or((index, "via rule layer is not declared"))?;
            match (index, &layer.kind) {
                (2, LayerKind::Cut(_)) => {}
                (2, _) => return Err((index, "via rule cut layer must have type CUT")),
                (_, LayerKind::Routing(_) | LayerKind::Masterslice) => {}
                _ => {
                    return Err((
                        index,
                        "via rule conductor layer must be ROUTING or MASTERSLICE",
                    ))
                }
            }
            positions[index] = position;
        }
        let [first, second, cut] = positions;
        if first == second {
            return Err((1, "via rule requires two distinct conductor layers"));
        }
        via_stack([first, second], cut).ok_or((
            2,
            "cut layer must lie between the conductor layers in the declared stack",
        ))
    }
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

#[derive(Debug, Clone, PartialEq)]
pub struct Macro {
    pub name: String,
    pub class: MacroClass,
    pub origin: (Dbu, Dbu),
    /// All FOREIGN references, in declaration order.
    pub foreign: Vec<Foreign>,
    /// Nonnegative width and height in DBUs, if the macro declares SIZE.
    pub size: Option<(Dbu, Dbu)>,
    pub symmetry: Vec<Symmetry>,
    pub site: Option<String>,
    pub pins: Vec<Pin>,
    /// Layer geometry from every OBS block, in declaration order.
    pub obstructions: Vec<LayerGeometry>,
}

pub(crate) fn check_macro_dimension(
    value: Dbu,
    dimension: &'static str,
) -> Result<Dbu, WriteError> {
    if value < 0 {
        Err(WriteError::NegativeMacroDimension(dimension))
    } else {
        Ok(value)
    }
}

/// “Macro”: `CLASS {COVER | RING | BLOCK | CORE | PAD | ENDCAP}`.
///
/// `CORE` takes one optional subclass and `ENDCAP` requires one, per the
/// reference's class list. A macro that declares no CLASS reads as `CORE`
/// without a subclass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MacroClass {
    Cover,
    Ring,
    Block,
    Pad,
    /// `CLASS CORE [subclass]`.
    Core(Option<CoreSubclass>),
    /// `CLASS ENDCAP subclass`.
    Endcap(EndcapSubclass),
}

/// The subclass of a `CLASS CORE` macro: a filler, a well tap, an antenna
/// diode, or a cell that ties a net to logic 1 or logic 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoreSubclass {
    Spacer,
    Welltap,
    Antennacell,
    Tiehigh,
    Tielow,
}

/// The subclass of a `CLASS ENDCAP` macro: the corner or edge of the row it
/// closes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndcapSubclass {
    Pre,
    Post,
    Topleft,
    Topright,
    Bottomleft,
    Bottomright,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Foreign {
    pub name: String,
    pub origin: Option<(Dbu, Dbu)>,
    pub orientation: Option<Orientation>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pin {
    pub name: String,
    pub direction: PinDirection,
    pub purpose: PinUse,
    pub ports: Vec<Port>,
    /// The pin's antenna statements, in declaration order.
    pub antenna: Vec<PinAntenna>,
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

impl PinUse {
    /// The uppercase keyword of `USE`.
    pub(crate) fn keyword(self) -> &'static str {
        match self {
            Self::Signal => "SIGNAL",
            Self::Analog => "ANALOG",
            Self::Power => "POWER",
            Self::Ground => "GROUND",
            Self::Clock => "CLOCK",
        }
    }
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

impl LayerGeometry {
    pub(crate) fn validate_nonempty(&self) -> Result<(), WriteError> {
        if self.shapes.is_empty() {
            return Err(WriteError::EmptyLayerGeometry(self.layer.clone()));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Shape {
    Rect((Dbu, Dbu), (Dbu, Dbu)),
    Polygon(Vec<(Dbu, Dbu)>),
}

impl Shape {
    /// The vertices of the shape in LEF DBU, in order: the two stored
    /// opposite corners of a rectangle, or the points of the polygon.
    pub(crate) fn vertices(&self) -> impl Iterator<Item = (Dbu, Dbu)> + '_ {
        let (first, rest) = match self {
            Self::Rect(first, second) => (Some(*first), std::slice::from_ref(second)),
            Self::Polygon(points) => (points.first().copied(), points.get(1..).unwrap_or_default()),
        };
        first.into_iter().chain(rest.iter().copied())
    }

    pub(crate) fn validate_geometry(&self) -> Result<(), WriteError> {
        self.validate_area()?;
        let Self::Polygon(points) = self else {
            return Ok(());
        };
        if first_invalid_edge(points).is_some() {
            return Err(WriteError::InvalidPolygonEdge);
        }
        Ok(())
    }

    fn validate_area(&self) -> Result<(), WriteError> {
        match self {
            Self::Rect((x1, y1), (x2, y2)) if x1 == x2 || y1 == y2 => {
                Err(WriteError::ZeroAreaShape("RECT"))
            }
            Self::Polygon(points) if points.len() < 3 => Err(WriteError::DegeneratePolygon),
            Self::Polygon(points) if !polygon_has_area(points) => {
                Err(WriteError::ZeroAreaShape("POLYGON"))
            }
            _ => Ok(()),
        }
    }
}

fn polygon_has_area(points: &[(Dbu, Dbu)]) -> bool {
    // The shoelace sum is twice the signed area. Each determinant of two
    // i64 points fits in i128, but their sum can exceed it in either direction.
    // Each signed overflow contributes ±2^128; there is at most one per edge.
    let mut sum = 0_i128;
    let mut wraps = 0_i128;
    for (&(x1, y1), &(x2, y2)) in points.iter().zip(points.iter().cycle().skip(1)) {
        let cross = i128::from(x1) * i128::from(y2) - i128::from(x2) * i128::from(y1);
        let (next, overflow) = sum.overflowing_add(cross);
        if overflow {
            wraps += cross.signum();
        }
        sum = next;
    }
    sum != 0 || wraps != 0
}

// LEF/DEF 5.8, “Units”, table of LEF convert factors. DEF and the shared
// geometry API can have their own constraints on the scale.
pub(crate) fn valid_lef_scale(scale: i64) -> bool {
    matches!(
        scale,
        100 | 200 | 400 | 800 | 1000 | 2000 | 4000 | 8000 | 10000 | 20000
    )
}
