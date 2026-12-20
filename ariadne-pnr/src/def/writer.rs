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

/// Emit canonical DEF 5.8. Rows, tracks and components keep model order; an
/// unplaced component is written without a status.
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
    lines.push("END DESIGN\n".to_owned());
    Ok(lines.join("\n"))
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
