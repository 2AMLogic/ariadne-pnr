use super::*;
use crate::diagnostic::Diagnostic;
use crate::tokens::{Token, Tokens};

type Result<T> = std::result::Result<T, Diagnostic>;

/// Read one complete technology file. An omitted DATABASE MICRONS uses the LEF default of 100.
///
/// The input must end with `END LIBRARY`. Input that runs out before it is a diagnostic, never
/// a shorter library, so a truncated file cannot yield a [`Technology`] with missing layers or
/// sites. `LAYER` and `SITE` names are compared case-sensitively and must be unique within
/// their own kind. Reading a partial file is not a fallback of this function; it would be an
/// explicit opt-in.
pub fn parse(source: &str) -> Result<Technology> {
    let mut parser = Parser {
        tokens: Tokens::new(source),
        scale: DbuScale::new(100).expect("positive LEF default scale"),
    };
    let mut layers: Vec<Layer> = Vec::new();
    let mut sites: Vec<CoreSite> = Vec::new();
    let mut manufacturing_grid = None;
    let mut version_seen = false;
    let mut units_seen = false;
    loop {
        let key = parser.tokens.next();
        match key.text {
            "" => return Err(key.span.error("expected END LIBRARY")),
            "VERSION" if !version_seen => {
                version_seen = true;
                parser.tokens.expect("5.8")?;
                parser.tokens.expect(";")?;
            }
            "UNITS" => {
                if units_seen
                    || manufacturing_grid.is_some()
                    || !layers.is_empty()
                    || !sites.is_empty()
                {
                    return Err(key.span.error("UNITS must occur once, before geometry"));
                }
                units_seen = true;
                parser.units()?;
            }
            "MANUFACTURINGGRID" => {
                set_once(&mut manufacturing_grid, key, parser.distance()?)?;
                parser.tokens.expect(";")?;
            }
            "LAYER" => {
                let name = parser.tokens.name()?;
                reject_duplicate(layers.iter().map(|l| l.name.as_str()), name, "LAYER")?;
                layers.push(parser.layer(name)?);
            }
            "SITE" => {
                let name = parser.tokens.name()?;
                reject_duplicate(sites.iter().map(|s| s.name.as_str()), name, "SITE")?;
                sites.push(parser.site(name)?);
            }
            "END" => {
                parser.tokens.expect("LIBRARY")?;
                let trailing = parser.tokens.next();
                if !trailing.text.is_empty() {
                    return Err(trailing.span.error("unexpected input after END LIBRARY"));
                }
                break;
            }
            _ => return Err(key.span.error("unsupported technology statement")),
        }
    }
    Ok(Technology {
        scale: parser.scale,
        manufacturing_grid,
        layers,
        sites,
    })
}

struct Parser<'a> {
    tokens: Tokens<'a>,
    scale: DbuScale,
}

fn set_once<T>(field: &mut Option<T>, key: Token<'_>, value: T) -> Result<()> {
    if field.is_some() {
        return Err(key.span.error(format_args!("duplicate {}", key.text)));
    }
    *field = Some(value);
    Ok(())
}

fn required<T>(field: Option<T>, key: &str, end: Token<'_>) -> Result<T> {
    field.ok_or_else(|| end.span.error(format_args!("missing {key} before END")))
}

fn reject_duplicate<'a>(
    names: impl IntoIterator<Item = &'a str>,
    name: Token<'_>,
    kind: &str,
) -> Result<()> {
    if names.into_iter().any(|seen| seen == name.text) {
        return Err(name
            .span
            .error(format_args!("duplicate {kind} {}", name.text)));
    }
    Ok(())
}

impl<'a> Parser<'a> {
    fn units(&mut self) -> Result<()> {
        if self.tokens.eat("DATABASE") {
            self.tokens.expect("MICRONS")?;
            let token = self.tokens.next();
            let scale = token
                .text
                .parse::<i64>()
                .ok()
                .filter(|n| valid_lef_scale(*n))
                .ok_or_else(|| {
                    token
                        .span
                        .error("expected a LEF database conversion factor")
                })?;
            self.scale = DbuScale::new(scale).map_err(|e| token.span.error(e))?;
            self.tokens.expect(";")?;
        }
        self.tokens.expect("END")?;
        self.tokens.expect("UNITS")
    }

    fn distance(&mut self) -> Result<Dbu> {
        let token = self.tokens.next();
        self.scale
            .parse_microns(token.text)
            .map_err(|e| token.span.error(e))
    }

    fn axes(&mut self) -> Result<AxisValues> {
        let x = self.distance()?;
        if self.tokens.peek().text == ";" {
            Ok(AxisValues::One(x))
        } else {
            Ok(AxisValues::Two(x, self.distance()?))
        }
    }

    fn site(&mut self, name: Token<'a>) -> Result<CoreSite> {
        let (mut class, mut size, mut symmetry) = (None, None, None);
        loop {
            let key = self.tokens.next();
            match key.text {
                "CLASS" => {
                    self.tokens.expect("CORE")?;
                    set_once(&mut class, key, ())?;
                }
                "SIZE" => {
                    let x = self.distance()?;
                    self.tokens.expect("BY")?;
                    set_once(&mut size, key, (x, self.distance()?))?;
                }
                "SYMMETRY" => {
                    let mut axes = Vec::new();
                    loop {
                        let axis = self.tokens.next();
                        axes.push(match axis.text {
                            "X" => Symmetry::X,
                            "Y" => Symmetry::Y,
                            "R90" => Symmetry::R90,
                            _ => return Err(axis.span.error("expected X, Y or R90")),
                        });
                        if self.tokens.peek().text == ";" {
                            break;
                        }
                    }
                    set_once(&mut symmetry, key, axes)?;
                }
                "END" => {
                    required(class, "CLASS", key)?;
                    let size = required(size, "SIZE", key)?;
                    self.tokens.end_name(name.text)?;
                    return Ok(CoreSite {
                        name: name.text.into(),
                        size,
                        symmetry: symmetry.unwrap_or_default(),
                    });
                }
                _ => return Err(key.span.error("expected a site property or END")),
            }
            self.tokens.expect(";")?;
        }
    }

    fn layer(&mut self, name: Token<'a>) -> Result<Layer> {
        self.tokens.expect("TYPE")?;
        let layer_type = self.tokens.next();
        let kind = match layer_type.text {
            "ROUTING" => {
                self.tokens.expect(";")?;
                LayerKind::Routing(self.routing()?)
            }
            "CUT" => {
                self.tokens.expect(";")?;
                LayerKind::Cut(self.cut()?)
            }
            "MASTERSLICE" | "OVERLAP" => {
                self.tokens.expect(";")?;
                if layer_type.text == "MASTERSLICE" {
                    LayerKind::Masterslice
                } else {
                    LayerKind::Overlap
                }
            }
            _ => return Err(layer_type.span.error("unsupported layer type")),
        };
        self.tokens.expect("END")?;
        self.tokens.end_name(name.text)?;
        Ok(Layer {
            name: name.text.into(),
            kind,
        })
    }

    fn routing(&mut self) -> Result<RoutingLayer> {
        let (mut direction, mut pitch, mut width, mut offset) = (None, None, None, None);
        let mut spacing = Vec::new();
        loop {
            let key = self.tokens.peek();
            if key.text == "END" {
                return Ok(RoutingLayer {
                    direction: required(direction, "DIRECTION", key)?,
                    pitch: required(pitch, "PITCH", key)?,
                    width: required(width, "WIDTH", key)?,
                    offset,
                    spacing,
                });
            }
            self.tokens.next();
            match key.text {
                "DIRECTION" => {
                    let token = self.tokens.next();
                    let value = match token.text {
                        "HORIZONTAL" => Direction::Horizontal,
                        "VERTICAL" => Direction::Vertical,
                        "DIAG45" => Direction::Diag45,
                        "DIAG135" => Direction::Diag135,
                        _ => return Err(token.span.error("unsupported routing direction")),
                    };
                    set_once(&mut direction, key, value)?;
                }
                "PITCH" => set_once(&mut pitch, key, self.axes()?)?,
                "WIDTH" => set_once(&mut width, key, self.distance()?)?,
                "OFFSET" => set_once(&mut offset, key, self.axes()?)?,
                "SPACING" => spacing.push(self.distance()?),
                _ => return Err(key.span.error("expected a routing property or END")),
            }
            self.tokens.expect(";")?;
        }
    }

    fn cut(&mut self) -> Result<CutLayer> {
        let mut cut = CutLayer::default();
        while self.tokens.peek().text != "END" {
            let key = self.tokens.next();
            match key.text {
                "WIDTH" => set_once(&mut cut.width, key, self.distance()?)?,
                "SPACING" => cut.spacing.push(CutSpacing {
                    distance: self.distance()?,
                    center_to_center: self.tokens.eat("CENTERTOCENTER"),
                    same_net: self.tokens.eat("SAMENET"),
                }),
                "ENCLOSURE" => cut.enclosures.push(self.enclosure()?),
                _ => return Err(key.span.error("expected a cut property or END")),
            }
            self.tokens.expect(";")?;
        }
        Ok(cut)
    }

    fn enclosure(&mut self) -> Result<Enclosure> {
        let side = if self.tokens.eat("ABOVE") {
            Some(Side::Above)
        } else if self.tokens.eat("BELOW") {
            Some(Side::Below)
        } else {
            None
        };
        let overhang = (self.distance()?, self.distance()?);
        let condition = if self.tokens.eat("WIDTH") {
            let min_width = self.distance()?;
            let except_extra_cut = if self.tokens.eat("EXCEPTEXTRACUT") {
                Some(self.distance()?)
            } else {
                None
            };
            Some(EnclosureCondition::Width {
                min_width,
                except_extra_cut,
            })
        } else if self.tokens.eat("LENGTH") {
            Some(EnclosureCondition::Length(self.distance()?))
        } else {
            None
        };
        Ok(Enclosure {
            side,
            overhang,
            condition,
        })
    }
}
