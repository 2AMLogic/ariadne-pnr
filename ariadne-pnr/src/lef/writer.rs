use super::*;
use crate::geometry::CoordinateError;
use crate::tokens::valid_name;
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteError {
    InvalidName(String),
    InvalidLefScale(i64),
    Coordinate(CoordinateError),
}

impl fmt::Display for WriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidName(name) => write!(f, "invalid LEF identifier {name:?}"),
            Self::InvalidLefScale(scale) => {
                write!(f, "{scale} is not a LEF 5.8 database conversion factor")
            }
            Self::Coordinate(error) => error.fmt(f),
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
pub fn write(tech: &Technology) -> Result<String, WriteError> {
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
    for layer in &tech.layers {
        let name = checked_name(&layer.name)?;
        lines.push(format!("LAYER {name}"));
        match &layer.kind {
            LayerKind::Routing(wire) => routing(&mut lines, wire, tech.scale)?,
            LayerKind::Cut(cut) => cut_layer(&mut lines, cut, tech.scale)?,
            LayerKind::Masterslice => lines.push("  TYPE MASTERSLICE ;".into()),
            LayerKind::Overlap => lines.push("  TYPE OVERLAP ;".into()),
        }
        lines.push(format!("END {name}"));
    }
    for site in &tech.sites {
        let name = checked_name(&site.name)?;
        lines.push(format!("SITE {name}"));
        lines.push("  CLASS CORE ;".into());
        if !site.symmetry.is_empty() {
            let axes: Vec<_> = site
                .symmetry
                .iter()
                .map(|axis| match axis {
                    Symmetry::X => "X",
                    Symmetry::Y => "Y",
                    Symmetry::R90 => "R90",
                })
                .collect();
            lines.push(format!("  SYMMETRY {} ;", axes.join(" ")));
        }
        let (x, y) = site.size;
        lines.push(format!("  SIZE {} BY {} ;", decimal(x)?, decimal(y)?));
        lines.push(format!("END {name}"));
    }
    lines.push("END LIBRARY\n".into());
    Ok(lines.join("\n"))
}

fn checked_name(name: &str) -> Result<&str, WriteError> {
    if !valid_name(name) {
        return Err(WriteError::InvalidName(name.to_owned()));
    }
    Ok(name)
}

fn routing(
    lines: &mut Vec<String>,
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
    for &spacing in &wire.spacing {
        lines.push(format!("  SPACING {} ;", scale.format_microns(spacing)?));
    }
    Ok(())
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
    Ok(())
}
