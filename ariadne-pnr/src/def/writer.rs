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
    InvalidRowStep,
    InvalidTrackCount,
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
    /// Explicit net order does not account for each regular and special record.
    InvalidNetOrder,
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
            Self::InvalidRowStep => f.write_str("ROW STEP requires DO and two spacings"),
            Self::InvalidTrackCount => f.write_str("TRACKS count must be positive"),
            Self::InvalidScale(n) => {
                write!(f, "{n} is not a DEF database units per micron factor")
            }
            Self::MissingUnits => f.write_str("coordinates require a UNITS statement"),
            Self::TooFewPolygonPoints => f.write_str("a pin POLYGON needs at least three points"),
            Self::InvalidPolygonEdge { point } => {
                write!(f, "pin POLYGON edge following point {point} must be horizontal, vertical or 45 degrees")
            }
            Self::InvalidNetOrder => f.write_str("net order does not match the net records"),
            Self::EmptyPinPort => f.write_str("a pin PORT needs at least one shape"),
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

/// Emit canonical DEF 5.8. Rows, tracks, components, pins, nets and special
/// nets keep model order within their sections. Special nets precede regular
/// nets unless explicit net order is needed to preserve USE precedence.
/// An unplaced component or port is written without a status, and a pin's
/// ports each get a `+ PORT` when it has more than one.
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
            orientation(row.orientation)
        );
        if let Some((sites_x, sites_y)) = row.count {
            check_row_counts(sites_x, sites_y)?;
            line.push_str(&format!(" DO {sites_x} BY {sites_y}"));
            if let Some((step_x, step_y)) = row.step {
                let step_y = step_y.ok_or(WriteError::InvalidRowStep)?;
                line.push_str(&format!(" STEP {step_x} {step_y}"));
            }
        } else if row.step.is_some() {
            return Err(WriteError::InvalidRowStep);
        }
        line.push_str(" ;");
        lines.push(line);
    }
    for tracks in &design.tracks {
        if tracks.count <= 0 {
            return Err(WriteError::InvalidTrackCount);
        }
        let axis = match tracks.axis {
            Axis::X => "X",
            Axis::Y => "Y",
        };
        let mut line = format!(
            "TRACKS {axis} {} DO {} STEP {}",
            tracks.start, tracks.count, tracks.step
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
    if !design.components.is_empty() {
        lines.push(format!("COMPONENTS {} ;", design.components.len()));
        for component in &design.components {
            lines.push(format!(
                "    - {} {}{} ;",
                checked_name(&component.name)?,
                checked_name(&component.model)?,
                placement(component.placement)
            ));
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
                line.push_str(&format!(" + USE {}", use_keyword(purpose)));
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
    lines.push("END DESIGN\n".to_owned());
    Ok(lines.join("\n"))
}

fn write_nets(lines: &mut Vec<String>, section: &str, nets: &[Net]) -> Result<(), WriteError> {
    if nets.is_empty() {
        return Ok(());
    }
    lines.push(format!("{section} {} ;", nets.len()));
    for net in nets {
        let mut line = format!("    - {}", checked_identifier(&net.name)?);
        for connection in &net.connections {
            line.push(' ');
            line.push_str(&connection_text(connection)?);
        }
        if let Some(purpose) = net.purpose {
            line.push_str(&format!(" + USE {}", use_keyword(purpose)));
        }
        line.push_str(" ;");
        lines.push(line);
    }
    lines.push(format!("END {section}"));
    Ok(())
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

fn checked_identifier(name: &str) -> Result<&str, WriteError> {
    if matches!(name, "(" | ")") {
        return Err(WriteError::InvalidName(name.to_owned()));
    }
    checked_name(name)
}

fn orientation(orientation: Orientation) -> &'static str {
    match orientation {
        Orientation::N => "N",
        Orientation::S => "S",
        Orientation::W => "W",
        Orientation::E => "E",
        Orientation::FN => "FN",
        Orientation::FS => "FS",
        Orientation::FE => "FE",
        Orientation::FW => "FW",
    }
}

fn placement(placement: Placement) -> String {
    let (status, position) = match placement {
        Placement::Unplaced => return String::new(),
        Placement::Placed(position) => ("PLACED", position),
        Placement::Fixed(position) => ("FIXED", position),
        Placement::Cover(position) => ("COVER", position),
    };
    let (x, y) = position.location;
    format!(
        " + {status} ( {x} {y} ) {}",
        orientation(position.orientation)
    )
}

fn pin_direction(direction: PinDirection) -> &'static str {
    match direction {
        PinDirection::Input => "INPUT",
        PinDirection::Output => "OUTPUT",
        PinDirection::Inout => "INOUT",
        PinDirection::Feedthru => "FEEDTHRU",
    }
}

fn use_keyword(purpose: Use) -> &'static str {
    match purpose {
        Use::Signal => "SIGNAL",
        Use::Analog => "ANALOG",
        Use::Power => "POWER",
        Use::Ground => "GROUND",
        Use::Clock => "CLOCK",
        Use::Tieoff => "TIEOFF",
        Use::Reset => "RESET",
        Use::Scan => "SCAN",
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
