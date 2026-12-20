use super::*;
use crate::diagnostic::Diagnostic;
use crate::tokens::{Token, Tokens};

type Result<T> = std::result::Result<T, Diagnostic>;

/// Read one design file. VERSION, DIVIDERCHAR and BUSBITCHARS may be omitted
/// and default to 5.8, `/` and `[]`; DESIGN and UNITS must precede the
/// floorplan records.
pub fn parse(source: &str) -> Result<Design> {
    let mut parser = Parser {
        tokens: Tokens::for_def(source),
    };
    let (mut version, mut divider_char, mut busbit_chars) = (None, None, None);
    let (mut name, mut scale) = (None, None);
    let mut die_area = None;
    let mut rows = Vec::new();
    let mut tracks = Vec::new();
    let mut components = None;
    loop {
        let key = parser.tokens.next();
        match key.text.to_ascii_uppercase().as_str() {
            "" => return Err(key.span.error("expected END DESIGN")),
            "VERSION" => {
                set_once(&mut version, key, ())?;
                let token = parser.tokens.next();
                if token.text != "5.8" {
                    return Err(token.span.error("expected DEF version 5.8"));
                }
                parser.tokens.expect(";")?;
            }
            "DIVIDERCHAR" => {
                set_once(&mut divider_char, key, parser.quoted_char()?)?;
                parser.tokens.expect(";")?;
            }
            "BUSBITCHARS" => {
                set_once(&mut busbit_chars, key, parser.busbit_chars()?)?;
                parser.tokens.expect(";")?;
            }
            "DESIGN" => {
                set_once(&mut name, key, parser.tokens.name()?.text.into())?;
                parser.tokens.expect(";")?;
            }
            "UNITS" => {
                set_once(&mut scale, key, parser.units()?)?;
                parser.tokens.expect(";")?;
            }
            "DIEAREA" => {
                require_header(key, &name, &scale)?;
                set_once(&mut die_area, key, parser.die_area()?)?;
            }
            "ROW" => {
                require_header(key, &name, &scale)?;
                rows.push(parser.row()?);
            }
            "TRACKS" => {
                require_header(key, &name, &scale)?;
                tracks.push(parser.tracks()?);
            }
            "COMPONENTS" => {
                if name.is_none() {
                    return Err(key
                        .span
                        .error("COMPONENTS must follow the DESIGN statement"));
                }
                let parsed = parser.components()?;
                if scale.is_none() && parsed.iter().any(|c| c.placement != Placement::Unplaced) {
                    return Err(key
                        .span
                        .error("placed COMPONENTS must follow the UNITS statement"));
                }
                set_once(&mut components, key, parsed)?;
            }
            "END" => {
                parser.tokens.expect("DESIGN")?;
                let trailing = parser.tokens.next();
                if !trailing.text.is_empty() {
                    return Err(trailing.span.error("unexpected input after END DESIGN"));
                }
                let name = name.ok_or_else(|| key.span.error("missing DESIGN statement"))?;
                return Ok(Design {
                    divider_char: divider_char.unwrap_or('/'),
                    busbit_chars: busbit_chars.unwrap_or(('[', ']')),
                    name,
                    scale,
                    die_area,
                    rows,
                    tracks,
                    components: components.unwrap_or_default(),
                });
            }
            _ => return Err(key.span.error("unsupported DEF statement")),
        }
    }
}

struct Parser<'a> {
    tokens: Tokens<'a>,
}

fn set_once<T>(field: &mut Option<T>, key: Token<'_>, value: T) -> Result<()> {
    if field.is_some() {
        return Err(key.span.error(format_args!("duplicate {}", key.text)));
    }
    *field = Some(value);
    Ok(())
}

fn require_header(key: Token<'_>, name: &Option<String>, scale: &Option<DbuScale>) -> Result<()> {
    if name.is_none() || scale.is_none() {
        Err(key.span.error(format_args!(
            "{} must follow the DESIGN and UNITS statements",
            key.text
        )))
    } else {
        Ok(())
    }
}

fn integer(token: Token<'_>) -> Result<Dbu> {
    token.text.parse().map_err(|_| {
        let digits = token.text.strip_prefix(['-', '+']).unwrap_or(token.text);
        if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
            token.span.error("integer exceeds the signed 64-bit range")
        } else {
            token.span.error("expected a 64-bit integer")
        }
    })
}

impl<'a> Parser<'a> {
    fn integer(&mut self) -> Result<Dbu> {
        integer(self.tokens.next())
    }

    fn units(&mut self) -> Result<DbuScale> {
        self.tokens.expect("DISTANCE")?;
        self.tokens.expect("MICRONS")?;
        let token = self.tokens.next();
        let factor = token.text.parse().map_err(|_| {
            token
                .span
                .error("expected a DEF database conversion factor")
        })?;
        if !DEF_CONVERSION_FACTORS.contains(&factor) {
            return Err(token.span.error(
                "DEF database units per micron must be one of 100, 200, 400, 800, 1000, 2000, 4000, 8000, 10000 or 20000",
            ));
        }
        DbuScale::new(factor).map_err(|e| token.span.error(e))
    }

    fn quoted(&mut self) -> Result<Token<'a>> {
        let token = self.tokens.next();
        match token.text.strip_prefix('"') {
            Some(_) if token.text.len() >= 2 && token.text.ends_with('"') => Ok(token),
            Some(_) => Err(token.span.error("unterminated string")),
            None => Err(token.span.error("expected a quoted string")),
        }
    }

    fn quoted_char(&mut self) -> Result<char> {
        let token = self.quoted()?;
        let mut chars = token.text[1..token.text.len() - 1].chars();
        match (chars.next(), chars.next()) {
            (Some(c), None) if c.is_ascii_graphic() => Ok(c),
            _ => Err(token.span.error("expected one quoted ASCII character")),
        }
    }

    fn busbit_chars(&mut self) -> Result<(char, char)> {
        let token = self.quoted()?;
        let mut chars = token.text[1..token.text.len() - 1].chars();
        match (chars.next(), chars.next(), chars.next()) {
            (Some(open), Some(close), None)
                if open.is_ascii_graphic() && close.is_ascii_graphic() =>
            {
                Ok((open, close))
            }
            _ => Err(token.span.error("expected two quoted ASCII characters")),
        }
    }

    fn point(&mut self) -> Result<(Dbu, Dbu)> {
        self.tokens.expect("(")?;
        let x = self.integer()?;
        let y = self.integer()?;
        self.tokens.expect(")")?;
        Ok((x, y))
    }

    fn orientation(&mut self) -> Result<Orientation> {
        let token = self.tokens.next();
        match token.text.to_ascii_uppercase().as_str() {
            "N" => Ok(Orientation::N),
            "S" => Ok(Orientation::S),
            "W" => Ok(Orientation::W),
            "E" => Ok(Orientation::E),
            "FN" => Ok(Orientation::FN),
            "FS" => Ok(Orientation::FS),
            "FE" => Ok(Orientation::FE),
            "FW" => Ok(Orientation::FW),
            _ => Err(token.span.error("expected N, S, W, E, FN, FS, FE or FW")),
        }
    }

    fn position(&mut self) -> Result<Position> {
        Ok(Position {
            location: self.point()?,
            orientation: self.orientation()?,
        })
    }

    fn die_area(&mut self) -> Result<DieArea> {
        let mut points = Vec::new();
        let mut point_starts = Vec::new();
        let end = loop {
            let token = self.tokens.peek();
            match token.text {
                "(" => {
                    point_starts.push(token.span);
                    points.push(self.point()?);
                }
                ";" => break self.tokens.next(),
                _ => return Err(token.span.error("expected ( or ; in DIEAREA")),
            }
        };
        let area = DieArea { points };
        area.validate().map_err(|error| {
            let span = match error {
                WriteError::DiagonalDieEdge { point } => {
                    point_starts.get(point).unwrap_or(&end.span)
                }
                _ => &end.span,
            };
            span.error(error)
        })?;
        Ok(area)
    }

    fn row(&mut self) -> Result<Row> {
        let name = self.tokens.name()?.text;
        let site = self.tokens.name()?.text;
        let origin = (self.integer()?, self.integer()?);
        let orientation = self.orientation()?;
        let mut count = None;
        let mut step = None;
        if self.tokens.eat("DO") {
            let x = self.tokens.next();
            let sites_x = integer(x)?;
            if sites_x <= 0 {
                return Err(x.span.error(WriteError::InvalidRowCounts));
            }
            self.tokens.expect("BY")?;
            let y = self.tokens.next();
            let sites_y = integer(y)?;
            check_row_counts(sites_x, sites_y).map_err(|e| y.span.error(e))?;
            count = Some((sites_x, sites_y));
            if self.tokens.eat("STEP") {
                step = Some((self.integer()?, Some(self.integer()?)));
            }
        }
        self.tokens.expect(";")?;
        Ok(Row {
            name: name.into(),
            site: site.into(),
            origin,
            orientation,
            count,
            step,
        })
    }

    fn tracks(&mut self) -> Result<Tracks> {
        let token = self.tokens.next();
        let axis = match token.text.to_ascii_uppercase().as_str() {
            "X" => Axis::X,
            "Y" => Axis::Y,
            _ => return Err(token.span.error("expected X or Y")),
        };
        let start = self.integer()?;
        self.tokens.expect("DO")?;
        let count_token = self.tokens.next();
        let count = integer(count_token)?;
        if count <= 0 {
            return Err(count_token.span.error(WriteError::InvalidTrackCount));
        }
        self.tokens.expect("STEP")?;
        let step = self.integer()?;
        let mut layers = Vec::new();
        if self.tokens.eat("LAYER") {
            loop {
                layers.push(self.tokens.name()?.text.into());
                if self.tokens.at_name_list_end() {
                    break;
                }
            }
        }
        self.tokens.expect(";")?;
        Ok(Tracks {
            axis,
            start,
            count,
            step,
            layers,
        })
    }

    fn components(&mut self) -> Result<Vec<Component>> {
        let token = self.tokens.next();
        let declared = integer(token)?;
        self.tokens.expect(";")?;
        let mut components = Vec::new();
        loop {
            let key = self.tokens.next();
            match key.text {
                "-" => components.push(self.component()?),
                word if word.eq_ignore_ascii_case("END") => break,
                _ => return Err(key.span.error("expected - or END COMPONENTS")),
            }
        }
        self.tokens.expect("COMPONENTS")?;
        if declared != components.len() as i64 {
            return Err(token.span.error(format_args!(
                "declared {declared} components, found {}",
                components.len()
            )));
        }
        Ok(components)
    }

    fn component(&mut self) -> Result<Component> {
        let name = self.tokens.name()?.text;
        let model = self.tokens.name()?.text;
        let placement = if self.tokens.eat("+") {
            let key = self.tokens.next();
            match key.text.to_ascii_uppercase().as_str() {
                "PLACED" => Placement::Placed(self.position()?),
                "FIXED" => Placement::Fixed(self.position()?),
                "COVER" => Placement::Cover(self.position()?),
                "UNPLACED" => Placement::Unplaced,
                _ => return Err(key.span.error("expected PLACED, FIXED, COVER or UNPLACED")),
            }
        } else {
            Placement::Unplaced
        };
        self.tokens.expect(";")?;
        Ok(Component {
            name: name.into(),
            model: model.into(),
            placement,
        })
    }
}
