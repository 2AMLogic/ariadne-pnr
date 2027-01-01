use super::*;
use crate::tokens::valid_name;
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteError {
    InvalidName(String),
    InvalidDividerChar(char),
    InvalidBusBitChars(char),
    TooFewDiePoints,
    /// The edge starting at the given one-based point number is diagonal.
    DiagonalDieEdge {
        point: usize,
    },
    InvalidRowCounts,
    InvalidTrackCount,
    /// A `GCELLGRID` has a nonpositive count.
    InvalidGcellGridCount,
    /// The scale is not a DEF conversion factor.
    InvalidScale(i64),
    /// Coordinates are present but there is no scale to declare.
    MissingUnits,
    /// A pin `POLYGON` has fewer than three points.
    TooFewPolygonPoints,
    /// The edge starting at the given one-based point number has an invalid angle.
    InvalidPolygonEdge {
        point: usize,
    },
    /// A pin `PORT` has no shape.
    EmptyPinPort,
    /// A `DESIGNRULEWIDTH` of a pin shape or a blockage is negative.
    NegativeRuleWidth,
    /// Explicit net order does not account for each regular and special record.
    InvalidNetOrder,
    /// A route has no wire, or a wire has no point.
    EmptyRoute,
    /// A regular net wire carries a width.
    RegularNetWidth,
    /// A blockage has no shape.
    EmptyBlockage,
    /// A `REGIONS` entry has no rectangle.
    EmptyRegion,
    /// A `PARTIAL` density is not a percentage.
    InvalidDensity,
    /// A fixed via has no shapes.
    EmptyVia,
    /// A generated via has a nonpositive ROWCOL count.
    InvalidViaArray,
    /// A via `POLYGON` has fewer than three points.
    TooFewViaPolygonPoints,
}

impl fmt::Display for WriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooFewDiePoints => f.write_str("DIEAREA needs at least two points"),
            Self::DiagonalDieEdge { point } => {
                write!(f, "DIEAREA edge following point {point} is diagonal")
            }
            Self::InvalidRowCounts => {
                f.write_str("ROW counts must be positive and at least one must be 1")
            }
            Self::InvalidTrackCount => f.write_str("TRACKS count must be positive"),
            Self::InvalidGcellGridCount => f.write_str("GCELLGRID count must be positive"),
            Self::InvalidScale(n) => {
                write!(f, "{n} is not a DEF database units per micron factor")
            }
            Self::MissingUnits => f.write_str("coordinates require a UNITS statement"),
            Self::TooFewPolygonPoints => f.write_str("a POLYGON needs at least three points"),
            Self::InvalidPolygonEdge { point } => {
                write!(f, "POLYGON edge following point {point} must be horizontal, vertical or 45 degrees")
            }
            Self::InvalidNetOrder => f.write_str("net order does not match the net records"),
            Self::EmptyPinPort => f.write_str("a pin PORT needs at least one shape"),
            Self::NegativeRuleWidth => f.write_str("DESIGNRULEWIDTH must not be negative"),
            Self::EmptyRoute => f.write_str("a route needs a wire and a wire needs a point"),
            Self::RegularNetWidth => f.write_str("a regular net wire has no width"),
            Self::EmptyBlockage => f.write_str("a blockage needs at least one shape"),
            Self::EmptyRegion => f.write_str("a region needs at least one rectangle"),
            Self::InvalidDensity => f.write_str("a PARTIAL density must be from 0 to 100"),
            Self::EmptyVia => f.write_str("a fixed via needs at least one shape"),
            Self::InvalidViaArray => f.write_str("ROWCOL counts must be positive"),
            Self::TooFewViaPolygonPoints => {
                f.write_str("a via POLYGON needs at least three points")
            }
            Self::InvalidName(name) => write!(f, "invalid DEF identifier {name:?}"),
            Self::InvalidDividerChar(c) => {
                write!(f, "{c:?} is not a quotable DEF divider character")
            }
            Self::InvalidBusBitChars(c) => {
                write!(f, "{c:?} is not a quotable DEF bus bit character")
            }
        }
    }
}

impl std::error::Error for WriteError {}

/// Emit canonical DEF 5.8. Rows, tracks, g-cell grids, regions, components,
/// pins, blockages, vias, nets, special nets and groups keep model order
/// within their sections, and the g-cell grids follow the tracks. Component
/// options are written in the order of the reference. Special nets precede regular nets
/// unless explicit net order is needed to preserve USE precedence.
/// An unplaced component or port is written without a status, and a pin's
/// ports each get a `+ PORT` when it has more than one. A net's wiring groups
/// and their `NEW` wires each take a continuation line.
pub fn write(design: &Design) -> Result<String, WriteError> {
    let divider = quoted(design.divider_char).map_err(WriteError::InvalidDividerChar)?;
    let open = quoted(design.busbit_chars.0).map_err(WriteError::InvalidBusBitChars)?;
    let close = quoted(design.busbit_chars.1).map_err(WriteError::InvalidBusBitChars)?;
    if let Some(scale) = design.scale {
        let factor = scale.dbu_per_micron();
        if !DEF_CONVERSION_FACTORS.contains(&factor) {
            return Err(WriteError::InvalidScale(factor));
        }
    } else if design.has_coordinates() {
        return Err(WriteError::MissingUnits);
    }
    let mut lines = vec![
        "VERSION 5.8 ;".to_owned(),
        format!("DIVIDERCHAR \"{divider}\" ;"),
        format!("BUSBITCHARS \"{open}{close}\" ;"),
        format!("DESIGN {} ;", checked_name(&design.name)?),
    ];
    if let Some(scale) = design.scale {
        lines.push(format!(
            "UNITS DISTANCE MICRONS {} ;",
            scale.dbu_per_micron()
        ));
    }
    if let Some(area) = &design.die_area {
        area.validate()?;
        let points: Vec<_> = area
            .points
            .iter()
            .map(|(x, y)| format!("( {x} {y} )"))
            .collect();
        lines.push(format!("DIEAREA {} ;", points.join(" ")));
    }
    for row in &design.rows {
        let (x, y) = row.origin;
        let mut line = format!(
            "ROW {} {} {x} {y} {}",
            checked_name(&row.name)?,
            checked_name(&row.site)?,
            row.orientation.keyword()
        );
        if let Some(RowRepeat {
            count: (sites_x, sites_y),
            step,
        }) = row.repeat
        {
            check_row_counts(sites_x, sites_y)?;
            line.push_str(&format!(" DO {sites_x} BY {sites_y}"));
            if let Some((step_x, step_y)) = step {
                line.push_str(&format!(" STEP {step_x} {step_y}"));
            }
        }
        line.push_str(" ;");
        lines.push(line);
    }
    for tracks in &design.tracks {
        if tracks.count <= 0 {
            return Err(WriteError::InvalidTrackCount);
        }
        let mut line = format!(
            "TRACKS {} {} DO {} STEP {}",
            axis_keyword(tracks.axis),
            tracks.start,
            tracks.count,
            tracks.step
        );
        if !tracks.layers.is_empty() {
            line.push_str(" LAYER");
            for layer in &tracks.layers {
                line.push(' ');
                line.push_str(checked_name(layer)?);
            }
        }
        line.push_str(" ;");
        lines.push(line);
    }
    for grid in &design.gcell_grids {
        if grid.count <= 0 {
            return Err(WriteError::InvalidGcellGridCount);
        }
        lines.push(format!(
            "GCELLGRID {} {} DO {} STEP {} ;",
            axis_keyword(grid.axis),
            grid.start,
            grid.count,
            grid.step
        ));
    }
    write_regions(&mut lines, &design.regions)?;
    if !design.components.is_empty() {
        lines.push(format!("COMPONENTS {} ;", design.components.len()));
        for component in &design.components {
            lines.push(component_line(component)?);
        }
        lines.push("END COMPONENTS".to_owned());
    }
    if !design.pins.is_empty() {
        lines.push(format!("PINS {} ;", design.pins.len()));
        for pin in &design.pins {
            let mut line = format!("    - {}", checked_identifier(&pin.name)?);
            line.push_str(&format!(" + NET {}", checked_identifier(&pin.net)?));
            if pin.special {
                line.push_str(" + SPECIAL");
            }
            if let Some(direction) = pin.direction {
                line.push_str(&format!(" + DIRECTION {}", pin_direction(direction)));
            }
            if let Some(purpose) = pin.purpose {
                line.push_str(&format!(" + USE {}", purpose.keyword()));
            }
            for port in &pin.ports {
                if port.shapes.is_empty() {
                    return Err(WriteError::EmptyPinPort);
                }
                if pin.ports.len() > 1 {
                    line.push_str(" + PORT");
                }
                for shape in &port.shapes {
                    shape.validate()?;
                    line.push(' ');
                    line.push_str(&pin_shape(shape)?);
                }
                line.push_str(&placement(port.placement));
            }
            line.push_str(" ;");
            lines.push(line);
        }
        lines.push("END PINS".to_owned());
    }
    write_blockages(&mut lines, &design.blockages)?;
    write_vias(&mut lines, &design.vias)?;
    write_non_default_rules(&mut lines, &design.non_default_rules)?;
    if design.net_order.is_empty() {
        write_nets(&mut lines, "SPECIALNETS", &design.special_nets)?;
        write_nets(&mut lines, "NETS", &design.nets)?;
    } else {
        let mut regular = design.nets.as_slice();
        let mut special = design.special_nets.as_slice();
        for run in design.net_order.chunk_by(|a, b| a == b) {
            let (section, remaining) = match run[0] {
                NetKind::Regular => ("NETS", &mut regular),
                NetKind::Special => ("SPECIALNETS", &mut special),
            };
            let (nets, rest) = remaining
                .split_at_checked(run.len())
                .ok_or(WriteError::InvalidNetOrder)?;
            write_nets(&mut lines, section, nets)?;
            *remaining = rest;
        }
        if !regular.is_empty() || !special.is_empty() {
            return Err(WriteError::InvalidNetOrder);
        }
    }
    write_groups(&mut lines, &design.groups)?;
    lines.push("END DESIGN\n".to_owned());
    Ok(lines.join("\n"))
}

fn component_line(component: &Component) -> Result<String, WriteError> {
    let mut line = format!(
        "    - {} {}",
        checked_name(&component.name)?,
        checked_name(&component.model)?
    );
    let options = &component.options;
    if let Some(master) = &options.eeq_master {
        line.push_str(&format!(" + EEQMASTER {}", checked_identifier(master)?));
    }
    if let Some(source) = options.source {
        line.push_str(&format!(" + SOURCE {}", source.keyword()));
    }
    line.push_str(&placement(component.placement));
    if let Some(halo) = options.halo {
        let soft = if halo.soft { " SOFT" } else { "" };
        line.push_str(&format!(
            " + HALO{soft} {} {} {} {}",
            halo.left, halo.bottom, halo.right, halo.top
        ));
    }
    if let Some(halo) = &options.route_halo {
        line.push_str(&format!(
            " + ROUTEHALO {} {} {}",
            halo.distance,
            checked_identifier(&halo.min_layer)?,
            checked_identifier(&halo.max_layer)?
        ));
    }
    if let Some(weight) = options.weight {
        line.push_str(&format!(" + WEIGHT {weight}"));
    }
    if let Some(region) = &options.region {
        line.push_str(&format!(" + REGION {}", checked_identifier(region)?));
    }
    line.push_str(" ;");
    Ok(line)
}

fn rect_text([first, second]: &[(Dbu, Dbu); 2]) -> String {
    format!("( {} {} ) ( {} {} )", first.0, first.1, second.0, second.1)
}

fn write_regions(lines: &mut Vec<String>, regions: &[Region]) -> Result<(), WriteError> {
    if regions.is_empty() {
        return Ok(());
    }
    lines.push(format!("REGIONS {} ;", regions.len()));
    for region in regions {
        if region.rects.is_empty() {
            return Err(WriteError::EmptyRegion);
        }
        let mut line = format!("    - {}", checked_identifier(&region.name)?);
        for rect in &region.rects {
            line.push(' ');
            line.push_str(&rect_text(rect));
        }
        match region.kind {
            Some(RegionKind::Fence) => line.push_str(" + TYPE FENCE"),
            Some(RegionKind::Guide) => line.push_str(" + TYPE GUIDE"),
            None => {}
        }
        line.push_str(" ;");
        lines.push(line);
    }
    lines.push("END REGIONS".to_owned());
    Ok(())
}

fn write_blockages(lines: &mut Vec<String>, blockages: &[Blockage]) -> Result<(), WriteError> {
    if blockages.is_empty() {
        return Ok(());
    }
    lines.push(format!("BLOCKAGES {} ;", blockages.len()));
    for blockage in blockages {
        blockage.validate()?;
        let line = match blockage {
            Blockage::Layer(blockage) => layer_blockage(blockage)?,
            Blockage::Placement(blockage) => placement_blockage(blockage)?,
        };
        lines.push(line);
    }
    lines.push("END BLOCKAGES".to_owned());
    Ok(())
}

fn layer_blockage(blockage: &LayerBlockage) -> Result<String, WriteError> {
    let mut line = format!("    - LAYER {}", checked_identifier(&blockage.layer)?);
    match blockage.purpose {
        Some(BlockagePurpose::Slots) => line.push_str(" + SLOTS"),
        Some(BlockagePurpose::Fills) => line.push_str(" + FILLS"),
        None => {}
    }
    if blockage.pushdown {
        line.push_str(" + PUSHDOWN");
    }
    if blockage.except_pg_net {
        line.push_str(" + EXCEPTPGNET");
    }
    if let Some(component) = &blockage.component {
        line.push_str(&format!(" + COMPONENT {}", checked_identifier(component)?));
    }
    match blockage.rule {
        Some(PinRule::Spacing(spacing)) => line.push_str(&format!(" + SPACING {spacing}")),
        Some(PinRule::DesignRuleWidth(width)) => {
            line.push_str(&format!(" + DESIGNRULEWIDTH {width}"))
        }
        None => {}
    }
    if let Some(mask) = blockage.mask {
        line.push_str(&format!(" + MASK {mask}"));
    }
    for shape in &blockage.shapes {
        match shape {
            ViaGeometry::Rect(rect) => line.push_str(&format!(" RECT {}", rect_text(rect))),
            ViaGeometry::Polygon(points) => {
                line.push_str(" POLYGON");
                for (x, y) in points {
                    line.push_str(&format!(" ( {x} {y} )"));
                }
            }
        }
    }
    line.push_str(" ;");
    Ok(line)
}

fn placement_blockage(blockage: &PlacementBlockage) -> Result<String, WriteError> {
    let mut line = "    - PLACEMENT".to_owned();
    match &blockage.limit {
        Some(PlacementLimit::Soft) => line.push_str(" + SOFT"),
        Some(PlacementLimit::Partial(density)) => {
            line.push_str(&format!(" + PARTIAL {}", checked_name(density)?))
        }
        None => {}
    }
    if blockage.pushdown {
        line.push_str(" + PUSHDOWN");
    }
    if let Some(component) = &blockage.component {
        line.push_str(&format!(" + COMPONENT {}", checked_identifier(component)?));
    }
    for rect in &blockage.rects {
        line.push_str(&format!(" RECT {}", rect_text(rect)));
    }
    line.push_str(" ;");
    Ok(line)
}

fn write_groups(lines: &mut Vec<String>, groups: &[Group]) -> Result<(), WriteError> {
    if groups.is_empty() {
        return Ok(());
    }
    lines.push(format!("GROUPS {} ;", groups.len()));
    for group in groups {
        let mut line = format!("    - {}", checked_identifier(&group.name)?);
        for member in &group.members {
            line.push(' ');
            line.push_str(checked_group_member(member)?);
        }
        if let Some(region) = &group.region {
            line.push_str(&format!(" + REGION {}", checked_identifier(region)?));
        }
        line.push_str(" ;");
        lines.push(line);
    }
    lines.push("END GROUPS".to_owned());
    Ok(())
}

fn write_nets(lines: &mut Vec<String>, section: &str, nets: &[Net]) -> Result<(), WriteError> {
    if nets.is_empty() {
        return Ok(());
    }
    lines.push(format!("{section} {} ;", nets.len()));
    for net in nets {
        let mut block = vec![format!("    - {}", checked_identifier(&net.name)?)];
        for connection in &net.connections {
            block[0].push(' ');
            block[0].push_str(&connection_text(connection)?);
        }
        if let Some(purpose) = net.purpose {
            block[0].push_str(&format!(" + USE {}", purpose.keyword()));
        }
        if let Some(rule) = &net.non_default_rule {
            block[0].push_str(&format!(" + NONDEFAULTRULE {}", checked_identifier(rule)?));
        }
        for route in &net.routes {
            write_route(&mut block, section, route)?;
        }
        if let Some(last) = block.last_mut() {
            last.push_str(" ;");
        }
        lines.extend(block);
    }
    lines.push(format!("END {section}"));
    Ok(())
}

fn write_non_default_rules(
    lines: &mut Vec<String>,
    rules: &[NonDefaultRule],
) -> Result<(), WriteError> {
    if rules.is_empty() {
        return Ok(());
    }
    lines.push(format!("NONDEFAULTRULES {} ;", rules.len()));
    for rule in rules {
        let mut line = format!("    - {}", checked_identifier(&rule.name)?);
        if rule.hard_spacing {
            line.push_str("\n      + HARDSPACING");
        }
        for layer in &rule.layers {
            line.push_str(&format!(
                "\n      + LAYER {} WIDTH {}",
                checked_identifier(&layer.layer)?,
                layer.width
            ));
            for (keyword, value) in [
                ("DIAGWIDTH", layer.diag_width),
                ("SPACING", layer.spacing),
                ("WIREEXT", layer.wire_extension),
            ] {
                if let Some(value) = value {
                    line.push_str(&format!(" {keyword} {value}"));
                }
            }
        }
        for via in &rule.vias {
            line.push_str(&format!("\n      + VIA {}", checked_identifier(via)?));
        }
        for via_rule in &rule.via_rules {
            line.push_str(&format!(
                "\n      + VIARULE {}",
                checked_identifier(via_rule)?
            ));
        }
        for (layer, cuts) in &rule.min_cuts {
            line.push_str(&format!(
                "\n      + MINCUTS {} {cuts}",
                checked_identifier(layer)?
            ));
        }
        line.push_str(" ;");
        lines.push(line);
    }
    lines.push("END NONDEFAULTRULES".to_owned());
    Ok(())
}

fn write_vias(lines: &mut Vec<String>, vias: &[Via]) -> Result<(), WriteError> {
    if vias.is_empty() {
        return Ok(());
    }
    lines.push(format!("VIAS {} ;", vias.len()));
    for via in vias {
        let mut line = format!("    - {}", checked_identifier(&via.name)?);
        match &via.definition {
            ViaDefinition::Fixed(shapes) => {
                if shapes.is_empty() {
                    return Err(WriteError::EmptyVia);
                }
                for shape in shapes {
                    line.push_str("\n      + ");
                    line.push_str(&via_shape(shape)?);
                }
            }
            ViaDefinition::Generated(rule) => write_generated_via(&mut line, rule)?,
        }
        line.push_str(" ;");
        lines.push(line);
    }
    lines.push("END VIAS".to_owned());
    Ok(())
}

fn write_generated_via(line: &mut String, rule: &GeneratedVia) -> Result<(), WriteError> {
    let (cut_x, cut_y) = rule.cut_size;
    let [bottom, cut, top] = &rule.layers;
    let (spacing_x, spacing_y) = rule.cut_spacing;
    let [(bottom_x, bottom_y), (top_x, top_y)] = rule.enclosure;
    line.push_str(&format!(
        "\n      + VIARULE {}",
        checked_identifier(&rule.rule)?
    ));
    line.push_str(&format!("\n      + CUTSIZE {cut_x} {cut_y}"));
    line.push_str(&format!(
        "\n      + LAYERS {} {} {}",
        checked_identifier(bottom)?,
        checked_identifier(cut)?,
        checked_identifier(top)?
    ));
    line.push_str(&format!("\n      + CUTSPACING {spacing_x} {spacing_y}"));
    line.push_str(&format!(
        "\n      + ENCLOSURE {bottom_x} {bottom_y} {top_x} {top_y}"
    ));
    if let Some((rows, columns)) = rule.row_col {
        if rows <= 0 || columns <= 0 {
            return Err(WriteError::InvalidViaArray);
        }
        line.push_str(&format!("\n      + ROWCOL {rows} {columns}"));
    }
    if let Some((x, y)) = rule.origin {
        line.push_str(&format!("\n      + ORIGIN {x} {y}"));
    }
    if let Some([(bx, by), (tx, ty)]) = rule.offset {
        line.push_str(&format!("\n      + OFFSET {bx} {by} {tx} {ty}"));
    }
    if let Some(pattern) = &rule.pattern {
        line.push_str(&format!(
            "\n      + PATTERN {}",
            checked_identifier(pattern)?
        ));
    }
    Ok(())
}

fn via_shape(shape: &ViaShape) -> Result<String, WriteError> {
    let layer = checked_identifier(&shape.layer)?;
    match &shape.geometry {
        ViaGeometry::Rect([first, second]) => Ok(format!(
            "RECT {layer} ( {} {} ) ( {} {} )",
            first.0, first.1, second.0, second.1
        )),
        ViaGeometry::Polygon(points) => {
            if points.len() < 3 {
                return Err(WriteError::TooFewViaPolygonPoints);
            }
            let points: Vec<_> = points.iter().map(|(x, y)| format!("( {x} {y} )")).collect();
            Ok(format!("POLYGON {layer} {}", points.join(" ")))
        }
    }
}

fn write_route(block: &mut Vec<String>, section: &str, route: &Route) -> Result<(), WriteError> {
    let status = match route.status {
        RouteStatus::Routed => "ROUTED",
        RouteStatus::Fixed => "FIXED",
        RouteStatus::Cover => "COVER",
    };
    let (first, rest) = route.segments.split_first().ok_or(WriteError::EmptyRoute)?;
    for (index, segment) in std::iter::once(first).chain(rest).enumerate() {
        let mut line = String::from("      ");
        if index == 0 {
            line.push_str(&format!("+ {status} "));
        } else {
            line.push_str("NEW ");
        }
        line.push_str(&segment_text(section, segment)?);
        block.push(line);
    }
    Ok(())
}

fn segment_text(section: &str, segment: &RouteSegment) -> Result<String, WriteError> {
    if segment.points.is_empty() {
        return Err(WriteError::EmptyRoute);
    }
    if section == "NETS" && segment.width.is_some() {
        return Err(WriteError::RegularNetWidth);
    }
    let mut text = checked_identifier(&segment.layer)?.to_owned();
    if let Some(width) = segment.width {
        text.push_str(&format!(" {width}"));
    }
    match &segment.taper {
        None => {}
        Some(Taper::Default) => text.push_str(" TAPER"),
        Some(Taper::Rule(rule)) => {
            text.push_str(&format!(" TAPERRULE {}", checked_identifier(rule)?));
        }
    }
    if let Some(shape) = &segment.shape {
        text.push_str(&format!(" + SHAPE {}", checked_identifier(shape)?));
    }
    for point in &segment.points {
        let (x, y) = point.location;
        match point.extension {
            None => text.push_str(&format!(" ( {x} {y} )")),
            Some(extension) => text.push_str(&format!(" ( {x} {y} {extension} )")),
        }
        for via in &point.vias {
            text.push(' ');
            text.push_str(checked_identifier(&via.name)?);
            if let Some(via_orientation) = via.orientation {
                text.push(' ');
                text.push_str(via_orientation.keyword());
            }
        }
        for [dx1, dy1, dx2, dy2] in &point.patches {
            text.push_str(&format!(" RECT ( {dx1} {dy1} {dx2} {dy2} )"));
        }
    }
    Ok(text)
}

fn axis_keyword(axis: Axis) -> &'static str {
    match axis {
        Axis::X => "X",
        Axis::Y => "Y",
    }
}

fn quoted(c: char) -> Result<char, char> {
    if c.is_ascii_graphic() && c != '"' {
        Ok(c)
    } else {
        Err(c)
    }
}

fn checked_name(name: &str) -> Result<&str, WriteError> {
    if !valid_name(name) {
        return Err(WriteError::InvalidName(name.to_owned()));
    }
    Ok(name)
}

pub(crate) fn checked_identifier(name: &str) -> Result<&str, WriteError> {
    if matches!(name, "(" | ")") {
        return Err(WriteError::InvalidName(name.to_owned()));
    }
    checked_name(name)
}

pub(crate) fn checked_group_member(name: &str) -> Result<&str, WriteError> {
    if name == "+" {
        return Err(WriteError::InvalidName(name.to_owned()));
    }
    checked_identifier(name)
}

fn placement(placement: Placement) -> String {
    let (status, position) = match placement {
        Placement::Unplaced => return String::new(),
        Placement::Placed(position) => ("PLACED", position),
        Placement::Fixed(position) => ("FIXED", position),
        Placement::Cover(position) => ("COVER", position),
    };
    let (x, y) = position.location;
    format!(" + {status} ( {x} {y} ) {}", position.orientation.keyword())
}

fn pin_direction(direction: PinDirection) -> &'static str {
    match direction {
        PinDirection::Input => "INPUT",
        PinDirection::Output => "OUTPUT",
        PinDirection::Inout => "INOUT",
        PinDirection::Feedthru => "FEEDTHRU",
    }
}

fn pin_shape(shape: &PinShape) -> Result<String, WriteError> {
    let (keyword, layer, rule, points) = match shape {
        PinShape::Rect {
            layer,
            rule,
            corners,
        } => ("LAYER", layer, *rule, corners.iter().collect::<Vec<_>>()),
        PinShape::Polygon {
            layer,
            rule,
            points,
        } => ("POLYGON", layer, *rule, points.iter().collect()),
    };
    let rule = match rule {
        None => String::new(),
        Some(PinRule::Spacing(spacing)) => format!(" SPACING {spacing}"),
        Some(PinRule::DesignRuleWidth(width)) => format!(" DESIGNRULEWIDTH {width}"),
    };
    let points: Vec<_> = points.iter().map(|(x, y)| format!("( {x} {y} )")).collect();
    Ok(format!(
        "+ {keyword} {}{rule} {}",
        checked_identifier(layer)?,
        points.join(" ")
    ))
}

fn connection_text(connection: &Connection) -> Result<String, WriteError> {
    match connection {
        Connection::Component { component, pin } => {
            if component.eq_ignore_ascii_case("PIN") {
                return Err(WriteError::InvalidName(component.to_owned()));
            }
            Ok(format!(
                "( {} {} )",
                checked_identifier(component)?,
                checked_identifier(pin)?
            ))
        }
        Connection::Pin(pin) => Ok(format!("( PIN {} )", checked_identifier(pin)?)),
    }
}
