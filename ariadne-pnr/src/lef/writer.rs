use super::*;
use crate::geometry::CoordinateError;
use crate::tokens::valid_name;
use std::collections::HashSet;
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteError {
    InvalidName(String),
    InvalidLefScale(i64),
    InvalidSpacingRange {
        layer: String,
        reason: &'static str,
    },
    InvalidSpacingTable {
        layer: String,
        reason: &'static str,
    },
    DuplicateLayer(String),
    DuplicateSite(String),
    DuplicateMacro(String),
    DuplicatePin(String),
    PinWithoutPort(String),
    EmptyPort(String),
    EmptyLayerGeometry(String),
    NegativeMacroDimension(&'static str),
    ZeroAreaShape(&'static str),
    /// A routing layer with a negative minimum area.
    NegativeArea(String),
    DegeneratePolygon,
    InvalidPolygonEdge,
    OrientationWithoutOrigin,
    Coordinate(CoordinateError),
    NonFiniteResistance,
    InvalidViaGeometry {
        via: String,
        layer: Option<String>,
        reason: &'static str,
    },
    InvalidViaRuleLayer {
        rule: String,
        layer: String,
        reason: &'static str,
    },
    DuplicateViaName(String),
    DuplicateViaRuleName(String),
    DuplicateDefaultViaRule(String),
    /// The library's record of omitted statements is not empty. Holds the
    /// number of statements the text would lack.
    OmittedStatements(usize),
}

impl fmt::Display for WriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidName(name) => write!(f, "invalid LEF identifier {name:?}"),
            Self::InvalidLefScale(scale) => {
                write!(f, "{scale} is not a LEF 5.8 database conversion factor")
            }
            Self::InvalidSpacingRange { layer, reason }
            | Self::InvalidSpacingTable { layer, reason } => write!(f, "layer {layer}: {reason}"),
            Self::DuplicateLayer(name) => write!(f, "duplicate LAYER {name}"),
            Self::DuplicateSite(name) => write!(f, "duplicate SITE {name}"),
            Self::DuplicateMacro(name) => write!(f, "duplicate MACRO {name}"),
            Self::DuplicatePin(name) => write!(f, "duplicate PIN {name}"),
            Self::PinWithoutPort(name) => write!(f, "PIN {name} needs at least one PORT"),
            Self::EmptyPort(name) => write!(f, "a PORT on PIN {name} needs at least one LAYER"),
            Self::EmptyLayerGeometry(name) => {
                write!(f, "LAYER {name} needs at least one RECT or POLYGON")
            }
            Self::NegativeMacroDimension(dimension) => {
                write!(f, "MACRO SIZE {dimension} must be nonnegative")
            }
            Self::ZeroAreaShape(keyword) => write!(f, "{keyword} must enclose a nonzero area"),
            Self::NegativeArea(layer) => write!(f, "layer {layer} has a negative AREA"),
            Self::DegeneratePolygon => write!(f, "a LEF POLYGON needs at least three points"),
            Self::InvalidPolygonEdge => write!(
                f,
                "POLYGON edge must be horizontal, vertical, or 45 degrees"
            ),
            Self::OrientationWithoutOrigin => {
                write!(f, "a LEF FOREIGN orientation needs an origin")
            }
            Self::Coordinate(error) => error.fmt(f),
            Self::NonFiniteResistance => f.write_str("resistance must be a finite number of ohms"),
            Self::InvalidViaGeometry { via, layer, reason } => {
                write!(f, "invalid geometry in via {via:?}")?;
                if let Some(layer) = layer {
                    write!(f, " on layer {layer:?}")?;
                }
                write!(f, ": {reason}")
            }
            Self::InvalidViaRuleLayer {
                rule,
                layer,
                reason,
            } => write!(f, "invalid layer {layer:?} in via rule {rule:?}: {reason}"),
            Self::DuplicateViaName(name) => write!(f, "duplicate VIA {name:?}"),
            Self::DuplicateViaRuleName(name) => write!(f, "duplicate VIARULE {name:?}"),
            Self::DuplicateDefaultViaRule(rule) => {
                write!(
                    f,
                    "via rule {rule:?} repeats the DEFAULT for its layer combination"
                )
            }
            Self::OmittedStatements(statements) => write!(
                f,
                "the library omits {statements} statements that the writer cannot reproduce"
            ),
        }
    }
}

impl std::error::Error for WriteError {}

impl From<CoordinateError> for WriteError {
    fn from(error: CoordinateError) -> Self {
        Self::Coordinate(error)
    }
}

/// Emit canonical LEF 5.8 with explicit units. Layer order is physical stack order.
/// Via rules, vias, sites and macros follow in LEF statement order. Declarations
/// within each kind retain their original order.
///
/// The text holds the model and nothing else, so a library that records omitted
/// statements cannot be reproduced: the result is then
/// [`WriteError::OmittedStatements`] in place of text that silently lacks those
/// rules. To write the modelled subset alone, clear [`Technology::omitted`] first.
pub fn write(tech: &Technology) -> Result<String, WriteError> {
    if !tech.omitted.is_empty() {
        return Err(WriteError::OmittedStatements(tech.omitted.statements()));
    }
    let scale = tech.scale.dbu_per_micron();
    if !valid_lef_scale(scale) {
        return Err(WriteError::InvalidLefScale(scale));
    }
    let mut lines = vec![
        "VERSION 5.8 ;".into(),
        "UNITS".into(),
        format!("  DATABASE MICRONS {scale} ;"),
        "END UNITS".into(),
    ];
    let decimal = |n| tech.scale.format_microns(n);
    if let Some(grid) = tech.manufacturing_grid {
        lines.push(format!("MANUFACTURINGGRID {} ;", decimal(grid)?));
    }
    let mut layer_names = HashSet::new();
    for layer in &tech.layers {
        let name = checked_name(&layer.name)?;
        if !layer_names.insert(name) {
            return Err(WriteError::DuplicateLayer(name.to_owned()));
        }
        lines.push(format!("LAYER {name}"));
        match &layer.kind {
            LayerKind::Routing(wire) => routing(&mut lines, name, wire, tech.scale)?,
            LayerKind::Cut(cut) => cut_layer(&mut lines, cut, tech.scale)?,
            LayerKind::Masterslice => lines.push("  TYPE MASTERSLICE ;".into()),
            LayerKind::Overlap => lines.push("  TYPE OVERLAP ;".into()),
        }
        lines.push(format!("END {name}"));
    }
    let mut default_stacks = HashSet::new();
    let mut rule_names = HashSet::new();
    for rule in &tech.via_rules {
        if !rule_names.insert(rule.name.as_str()) {
            return Err(WriteError::DuplicateViaRuleName(rule.name.clone()));
        }
        via_rule(
            &mut lines,
            rule,
            &tech.layers,
            &mut default_stacks,
            tech.scale,
        )?;
    }
    let mut via_names = HashSet::new();
    for via in &tech.vias {
        if !via_names.insert(via.name.as_str()) {
            return Err(WriteError::DuplicateViaName(via.name.clone()));
        }
        fixed_via(&mut lines, via, &tech.layers, tech.scale)?;
    }
    let mut site_names = HashSet::new();
    for site in &tech.sites {
        let name = checked_name(&site.name)?;
        if !site_names.insert(name) {
            return Err(WriteError::DuplicateSite(name.to_owned()));
        }
        lines.push(format!("SITE {name}"));
        lines.push("  CLASS CORE ;".into());
        if !site.symmetry.is_empty() {
            lines.push(format!(
                "  SYMMETRY {} ;",
                symmetry_keywords(&site.symmetry)
            ));
        }
        let (x, y) = site.size;
        lines.push(format!("  SIZE {} BY {} ;", decimal(x)?, decimal(y)?));
        lines.push(format!("END {name}"));
    }
    let mut macro_names = HashSet::new();
    for mac in &tech.macros {
        if !macro_names.insert(mac.name.as_str()) {
            return Err(WriteError::DuplicateMacro(mac.name.clone()));
        }
        macro_abstract(&mut lines, mac, tech.scale)?;
    }
    lines.push("END LIBRARY\n".into());
    Ok(lines.join("\n"))
}

fn symmetry_keywords(axes: &[Symmetry]) -> String {
    axes.iter()
        .map(|axis| match axis {
            Symmetry::X => "X",
            Symmetry::Y => "Y",
            Symmetry::R90 => "R90",
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn checked_name(name: &str) -> Result<&str, WriteError> {
    if !valid_name(name) {
        return Err(WriteError::InvalidName(name.to_owned()));
    }
    Ok(name)
}

fn routing(
    lines: &mut Vec<String>,
    name: &str,
    wire: &RoutingLayer,
    scale: DbuScale,
) -> Result<(), WriteError> {
    let axes = |values| -> Result<String, CoordinateError> {
        match values {
            AxisValues::One(n) => scale.format_microns(n),
            AxisValues::Two(x, y) => Ok(format!(
                "{} {}",
                scale.format_microns(x)?,
                scale.format_microns(y)?
            )),
        }
    };
    let direction = match wire.direction {
        Direction::Horizontal => "HORIZONTAL",
        Direction::Vertical => "VERTICAL",
        Direction::Diag45 => "DIAG45",
        Direction::Diag135 => "DIAG135",
    };
    lines.push("  TYPE ROUTING ;".into());
    lines.push(format!("  DIRECTION {direction} ;"));
    lines.push(format!("  PITCH {} ;", axes(wire.pitch)?));
    lines.push(format!("  WIDTH {} ;", scale.format_microns(wire.width)?));
    if let Some(offset) = wire.offset {
        lines.push(format!("  OFFSET {} ;", axes(offset)?));
    }
    if let Some(area) = wire.min_area {
        if area < 0 {
            return Err(WriteError::NegativeArea(name.to_owned()));
        }
        let dbu = scale.dbu_per_micron();
        let square = dbu
            .checked_mul(dbu)
            .ok_or(CoordinateError::Overflow)
            .and_then(DbuScale::new)?;
        lines.push(format!("  AREA {} ;", square.format_microns(area)?));
    }
    if let Some(thickness) = wire.thickness {
        lines.push(format!(
            "  THICKNESS {} ;",
            scale.format_microns(thickness)?
        ));
    }
    for &spacing in &wire.spacing {
        lines.push(format!("  SPACING {} ;", scale.format_microns(spacing)?));
    }
    for rule in &wire.spacing_ranges {
        rule.validate()
            .map_err(|reason| WriteError::InvalidSpacingRange {
                layer: name.to_owned(),
                reason,
            })?;
        lines.push(format!(
            "  SPACING {} RANGE {} {} ;",
            scale.format_microns(rule.distance)?,
            scale.format_microns(rule.min_width)?,
            scale.format_microns(rule.max_width)?,
        ));
    }
    if let Some(table) = &wire.spacing_table {
        table
            .validate()
            .map_err(|reason| WriteError::InvalidSpacingTable {
                layer: name.to_owned(),
                reason,
            })?;
        let lengths = table
            .run_lengths
            .iter()
            .map(|&n| scale.format_microns(n))
            .collect::<Result<Vec<_>, _>>()?
            .join(" ");
        lines.push(format!("  SPACINGTABLE PARALLELRUNLENGTH {lengths}"));
        let decimal = |n| scale.format_microns(n);
        for (i, row) in table.rows.iter().enumerate() {
            let mut text = format!("    WIDTH {}", decimal(row.min_width)?);
            if let Some(max) = row.max_width {
                text.push_str(&format!(" {}", decimal(max)?));
            }
            for &spacing in &row.spacings {
                text.push_str(&format!(" {}", decimal(spacing)?));
            }
            if i + 1 == table.rows.len() {
                text.push_str(" ;");
            }
            lines.push(text);
        }
    }
    antenna_rules(lines, &wire.antenna);
    Ok(())
}

/// The antenna statements of a layer, each on its own line. A ratio is a
/// number or `PWL ( ( d r ) ... )`; areas are in square microns and ratios
/// have no unit, so neither is scaled.
fn antenna_rules(lines: &mut Vec<String>, rules: &[AntennaRule]) {
    for rule in rules {
        let keyword = rule.keyword();
        let body = match rule {
            AntennaRule::Model(model) => model.keyword(),
            AntennaRule::CumAreaRatio(value)
            | AntennaRule::SideAreaRatio(value)
            | AntennaRule::CumSideAreaRatio(value)
            | AntennaRule::GatePlusDiff(value)
            | AntennaRule::AreaMinusDiff(value) => value.to_string(),
            AntennaRule::AreaRatio(ratio)
            | AntennaRule::DiffAreaRatio(ratio)
            | AntennaRule::CumDiffAreaRatio(ratio)
            | AntennaRule::DiffSideAreaRatio(ratio)
            | AntennaRule::CumDiffSideAreaRatio(ratio) => ratio_text(ratio),
            AntennaRule::AreaFactor(factor) | AntennaRule::SideAreaFactor(factor) => {
                let mut text = factor.value.to_string();
                if factor.diffuse_only {
                    text.push_str(" DIFFUSEONLY");
                }
                text
            }
            AntennaRule::CumRoutingPlusCut => String::new(),
            AntennaRule::AreaDiffReduce(points) => point_list(points),
        };
        lines.push(format!("  {keyword} {body} ;"));
    }
}

fn ratio_text(ratio: &AntennaRatio) -> String {
    match ratio {
        AntennaRatio::Value(value) => value.to_string(),
        AntennaRatio::Piecewise(points) => format!("PWL {}", point_list(points)),
    }
}

/// `( ( x1 y1 ) ( x2 y2 ) ... )`
fn point_list(points: &[(f64, f64)]) -> String {
    let points: Vec<String> = points.iter().map(|(x, y)| format!("( {x} {y} )")).collect();
    format!("( {} )", points.join(" "))
}

fn cut_layer(lines: &mut Vec<String>, cut: &CutLayer, scale: DbuScale) -> Result<(), WriteError> {
    let decimal = |n| scale.format_microns(n);
    lines.push("  TYPE CUT ;".into());
    for rule in &cut.spacing {
        let center = if rule.center_to_center {
            " CENTERTOCENTER"
        } else {
            ""
        };
        let net = if rule.same_net { " SAMENET" } else { "" };
        lines.push(format!(
            "  SPACING {}{center}{net} ;",
            decimal(rule.distance)?
        ));
    }
    if let Some(width) = cut.width {
        lines.push(format!("  WIDTH {} ;", decimal(width)?));
    }
    for rule in &cut.array_spacing {
        let mut line = "  ARRAYSPACING".to_owned();
        if rule.long_array {
            line.push_str(" LONGARRAY");
        }
        if let Some(width) = rule.via_width {
            line += &format!(" WIDTH {}", decimal(width)?);
        }
        line += &format!(" CUTSPACING {}", decimal(rule.cut_spacing)?);
        for &(cuts, spacing) in &rule.arrays {
            line += &format!(" ARRAYCUTS {cuts} SPACING {}", decimal(spacing)?);
        }
        lines.push(line + " ;");
    }
    for rule in &cut.enclosures {
        let side = match rule.side {
            Some(Side::Above) => " ABOVE",
            Some(Side::Below) => " BELOW",
            None => "",
        };
        let (x, y) = rule.overhang;
        let mut line = format!("  ENCLOSURE{side} {} {}", decimal(x)?, decimal(y)?);
        match rule.condition {
            Some(EnclosureCondition::Length(length)) => {
                line.push_str(&format!(" LENGTH {}", decimal(length)?))
            }
            Some(EnclosureCondition::Width {
                min_width,
                except_extra_cut,
            }) => {
                line.push_str(&format!(" WIDTH {}", decimal(min_width)?));
                if let Some(within) = except_extra_cut {
                    line.push_str(&format!(" EXCEPTEXTRACUT {}", decimal(within)?));
                }
            }
            None => {}
        }
        line.push_str(" ;");
        lines.push(line);
    }
    antenna_rules(lines, &cut.antenna);
    Ok(())
}

fn via_rule(
    lines: &mut Vec<String>,
    rule: &ViaRule,
    layers: &[Layer],
    default_stacks: &mut HashSet<[usize; 3]>,
    scale: DbuScale,
) -> Result<(), WriteError> {
    let name = checked_name(&rule.name)?;
    if name.eq_ignore_ascii_case("DEFAULT") {
        return Err(WriteError::InvalidName(name.to_owned()));
    }
    let names = rule.layer_names();
    for layer in names {
        checked_name(layer)?;
    }
    let stack = rule.validate_layers(layers).map_err(|(index, reason)| {
        WriteError::InvalidViaRuleLayer {
            rule: rule.name.clone(),
            layer: names[index].into(),
            reason,
        }
    })?;
    if rule.default && !default_stacks.insert(stack) {
        return Err(WriteError::DuplicateDefaultViaRule(rule.name.clone()));
    }
    let decimal = |n| scale.format_microns(n);
    lines.push(format!(
        "VIARULE {name} GENERATE{}",
        if rule.default { " DEFAULT" } else { "" }
    ));
    for layer in &rule.routing {
        let (overhang1, overhang2) = layer.enclosure;
        lines.push(format!("  LAYER {} ;", layer.name));
        lines.push(format!(
            "    ENCLOSURE {} {} ;",
            decimal(overhang1)?,
            decimal(overhang2)?
        ));
        if let Some((min, max)) = layer.width {
            lines.push(format!(
                "    WIDTH {} TO {} ;",
                decimal(min)?,
                decimal(max)?
            ));
        }
    }
    let (x, y) = rule.cut.spacing;
    lines.push(format!("  LAYER {} ;", rule.cut.name));
    lines.push(format!("    RECT {} ;", points(&rule.cut.rect, scale)?));
    lines.push(format!("    SPACING {} BY {} ;", decimal(x)?, decimal(y)?));
    if let Some(Ohms(resistance)) = rule.cut.resistance {
        lines.push(format!("    RESISTANCE {} ;", checked_ohms(resistance)?));
    }
    lines.push(format!("END {name}"));
    Ok(())
}

fn fixed_via(
    lines: &mut Vec<String>,
    via: &Via,
    layers: &[Layer],
    scale: DbuScale,
) -> Result<(), WriteError> {
    let name = checked_name(&via.name)?;
    for layer in &via.layers {
        checked_name(&layer.name)?;
    }
    via.validate_geometry(layers)
        .map_err(|error| WriteError::InvalidViaGeometry {
            via: via.name.clone(),
            layer: match error.location {
                ViaGeometryLocation::End => None,
                ViaGeometryLocation::Layer(index)
                | ViaGeometryLocation::Shape { layer: index, .. } => {
                    Some(via.layers[index].name.clone())
                }
            },
            reason: error.reason,
        })?;
    lines.push(format!(
        "VIA {name}{}",
        if via.default { " DEFAULT" } else { "" }
    ));
    if let Some(Ohms(resistance)) = via.resistance {
        lines.push(format!("  RESISTANCE {} ;", checked_ohms(resistance)?));
    }
    for layer in &via.layers {
        lines.push(format!("  LAYER {} ;", layer.name));
        for shape in &layer.shapes {
            let (keyword, mask, geometry) = match shape {
                ViaShape::Rect { mask, corners } => ("RECT", mask, points(corners, scale)?),
                ViaShape::Polygon {
                    mask,
                    points: vertices,
                } => ("POLYGON", mask, points(vertices, scale)?),
            };
            let mask = mask.map_or_else(String::new, |mask| format!(" MASK {mask}"));
            lines.push(format!("    {keyword}{mask} {geometry} ;"));
        }
    }
    lines.push(format!("END {name}"));
    Ok(())
}

/// Points in the “Typographic and Syntax Conventions” spelling: `( x y )`.
fn points(points: &[(Dbu, Dbu)], scale: DbuScale) -> Result<String, CoordinateError> {
    let points: Vec<String> = points
        .iter()
        .map(|(x, y)| {
            Ok(format!(
                "( {} {} )",
                scale.format_microns(*x)?,
                scale.format_microns(*y)?
            ))
        })
        .collect::<Result<_, _>>()?;
    Ok(points.join(" "))
}

fn checked_ohms(ohms: f64) -> Result<f64, WriteError> {
    if ohms.is_finite() {
        Ok(ohms)
    } else {
        Err(WriteError::NonFiniteResistance)
    }
}

fn macro_abstract(lines: &mut Vec<String>, mac: &Macro, scale: DbuScale) -> Result<(), WriteError> {
    let decimal = |n| scale.format_microns(n);
    let name = checked_name(&mac.name)?;
    let class = match mac.class {
        MacroClass::Cover => "COVER",
        MacroClass::Ring => "RING",
        MacroClass::Block => "BLOCK",
        MacroClass::Pad => "PAD",
        MacroClass::Core(None) => "CORE",
        MacroClass::Core(Some(CoreSubclass::Spacer)) => "CORE SPACER",
        MacroClass::Core(Some(CoreSubclass::Welltap)) => "CORE WELLTAP",
        MacroClass::Core(Some(CoreSubclass::Antennacell)) => "CORE ANTENNACELL",
        MacroClass::Core(Some(CoreSubclass::Tiehigh)) => "CORE TIEHIGH",
        MacroClass::Core(Some(CoreSubclass::Tielow)) => "CORE TIELOW",
        MacroClass::Endcap(EndcapSubclass::Pre) => "ENDCAP PRE",
        MacroClass::Endcap(EndcapSubclass::Post) => "ENDCAP POST",
        MacroClass::Endcap(EndcapSubclass::Topleft) => "ENDCAP TOPLEFT",
        MacroClass::Endcap(EndcapSubclass::Topright) => "ENDCAP TOPRIGHT",
        MacroClass::Endcap(EndcapSubclass::Bottomleft) => "ENDCAP BOTTOMLEFT",
        MacroClass::Endcap(EndcapSubclass::Bottomright) => "ENDCAP BOTTOMRIGHT",
    };
    lines.push(format!("MACRO {name}"));
    lines.push(format!("  CLASS {class} ;"));
    for foreign in &mac.foreign {
        if foreign.origin.is_none() && foreign.orientation.is_some() {
            return Err(WriteError::OrientationWithoutOrigin);
        }
        let mut line = format!("  FOREIGN {}", checked_name(&foreign.name)?);
        if let Some((x, y)) = foreign.origin {
            line.push_str(&format!(" {} {}", decimal(x)?, decimal(y)?));
            if let Some(orientation) = foreign.orientation {
                line.push_str(&format!(" {}", orientation.keyword()));
            }
        }
        line.push_str(" ;");
        lines.push(line);
    }
    let (x, y) = mac.origin;
    lines.push(format!("  ORIGIN {} {} ;", decimal(x)?, decimal(y)?));
    if let Some((width, height)) = mac.size {
        check_macro_dimension(width, "width")?;
        check_macro_dimension(height, "height")?;
        lines.push(format!(
            "  SIZE {} BY {} ;",
            decimal(width)?,
            decimal(height)?
        ));
    }
    if !mac.symmetry.is_empty() {
        lines.push(format!("  SYMMETRY {} ;", symmetry_keywords(&mac.symmetry)));
    }
    if let Some(site) = &mac.site {
        lines.push(format!("  SITE {} ;", checked_name(site)?));
    }
    let mut pin_names = HashSet::new();
    for pin in &mac.pins {
        if !pin_names.insert(pin.name.as_str()) {
            return Err(WriteError::DuplicatePin(pin.name.clone()));
        }
        write_pin(lines, pin, scale)?;
    }
    if !mac.obstructions.is_empty() {
        lines.push("  OBS".into());
        geometry(lines, &mac.obstructions, scale, "    ")?;
        lines.push("  END".into());
    }
    lines.push(format!("END {name}"));
    Ok(())
}

fn write_pin(lines: &mut Vec<String>, pin: &Pin, scale: DbuScale) -> Result<(), WriteError> {
    if pin.ports.is_empty() {
        return Err(WriteError::PinWithoutPort(pin.name.clone()));
    }
    let direction = match pin.direction {
        PinDirection::Input => "INPUT",
        PinDirection::Output => "OUTPUT",
        PinDirection::OutputTristate => "OUTPUT TRISTATE",
        PinDirection::Inout => "INOUT",
        PinDirection::Feedthru => "FEEDTHRU",
    };
    lines.push(format!("  PIN {}", checked_name(&pin.name)?));
    lines.push(format!("    DIRECTION {direction} ;"));
    lines.push(format!("    USE {} ;", pin.purpose.keyword()));
    for statement in &pin.antenna {
        let keyword = match statement {
            PinAntenna::Model(_) => "ANTENNAMODEL",
            PinAntenna::PartialMetalArea(_) => "ANTENNAPARTIALMETALAREA",
            PinAntenna::PartialMetalSideArea(_) => "ANTENNAPARTIALMETALSIDEAREA",
            PinAntenna::PartialCutArea(_) => "ANTENNAPARTIALCUTAREA",
            PinAntenna::GateArea(_) => "ANTENNAGATEAREA",
            PinAntenna::DiffArea(_) => "ANTENNADIFFAREA",
        };
        let text = match statement.area() {
            None => match statement {
                PinAntenna::Model(model) => model.keyword(),
                _ => unreachable!("an area statement has an area"),
            },
            Some(area) => {
                let mut text = area.value.to_string();
                if let Some(layer) = &area.layer {
                    text.push_str(&format!(" LAYER {}", checked_name(layer)?));
                }
                text
            }
        };
        lines.push(format!("    {keyword} {text} ;"));
    }
    for port in &pin.ports {
        if port.geometry.is_empty() {
            return Err(WriteError::EmptyPort(pin.name.clone()));
        }
        lines.push("    PORT".into());
        geometry(lines, &port.geometry, scale, "      ")?;
        lines.push("    END".into());
    }
    lines.push(format!("  END {}", pin.name));
    Ok(())
}

fn geometry(
    lines: &mut Vec<String>,
    layers: &[LayerGeometry],
    scale: DbuScale,
    indent: &str,
) -> Result<(), WriteError> {
    let point = |(x, y)| -> Result<String, CoordinateError> {
        Ok(format!(
            "{} {}",
            scale.format_microns(x)?,
            scale.format_microns(y)?
        ))
    };
    for geometry in layers {
        geometry.validate_nonempty()?;
        lines.push(format!(
            "{indent}LAYER {} ;",
            checked_name(&geometry.layer)?
        ));
        for shape in &geometry.shapes {
            shape.validate_geometry()?;
            let text = match shape {
                Shape::Rect(first, second) => {
                    format!("RECT {} {}", point(*first)?, point(*second)?)
                }
                Shape::Polygon(points) => {
                    let mut text = String::from("POLYGON");
                    for &vertex in points {
                        text.push(' ');
                        text.push_str(&point(vertex)?);
                    }
                    text
                }
            };
            lines.push(format!("{indent}  {text} ;"));
        }
    }
    Ok(())
}
