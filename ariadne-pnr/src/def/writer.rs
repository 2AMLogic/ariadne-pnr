use super::*;
use crate::tokens::valid_name;
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteError {
    InvalidName(String),
    InvalidDividerChar(char),
    InvalidBusBitChars(char),
}

impl fmt::Display for WriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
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
    let mut lines = vec![
        "VERSION 5.8 ;".to_owned(),
        format!("DIVIDERCHAR \"{divider}\" ;"),
        format!("BUSBITCHARS \"{open}{close}\" ;"),
        format!("DESIGN {} ;", checked_name(&design.name)?),
        format!("UNITS DISTANCE MICRONS {} ;", design.scale.dbu_per_micron()),
    ];
    if let Some(area) = &design.die_area {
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
            line.push_str(&format!(" DO {sites_x} BY {sites_y}"));
        }
        if let Some((step_x, step_y)) = row.step {
            line.push_str(&format!(" STEP {step_x}"));
            if let Some(step_y) = step_y {
                line.push_str(&format!(" {step_y}"));
            }
        }
        line.push_str(" ;");
        lines.push(line);
    }
    for tracks in &design.tracks {
        let axis = match tracks.axis {
            Axis::X => "X",
            Axis::Y => "Y",
        };
        let mut line = format!(
            "TRACKS {axis} {} DO {} STEP {} ",
            tracks.start, tracks.count, tracks.step
        );
        for layer in &tracks.layers {
            line.push_str("LAYER ");
            line.push_str(checked_name(layer)?);
            line.push(' ');
        }
        line.push(';');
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
        " {status} ( {x} {y} ) {}",
        orientation(position.orientation)
    )
}
