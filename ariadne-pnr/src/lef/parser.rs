use super::*;
use crate::diagnostic::{Diagnostic, Span};
use crate::geometry::CoordinateError;
use crate::tokens::{set_once, Token, Tokens};
use std::collections::HashSet;

type Result<T> = std::result::Result<T, Diagnostic>;

/// Read one complete library file. An omitted DATABASE MICRONS uses the LEF default of 100.
///
/// The input must end with `END LIBRARY`. Input that runs out before it is a diagnostic, never
/// a shorter library. Keywords match in any ASCII case. Layer, site, via, via rule and macro
/// names are case-sensitive and unique within their own kind. Pin names are unique within their
/// macro. Reading a partial file would require an explicit opt-in.
///
/// A `VERSION` statement must name 5.6, 5.7 or 5.8. A standard statement outside the model is
/// read through its terminator and counted in [`Technology::omitted`], whose spans are byte
/// ranges of `source`. The module documentation lists those statements. Any other keyword is
/// a diagnostic.
pub fn parse(source: &str) -> Result<Technology> {
    parse_library(source, None, OmissionInput::Technology)
}

/// Append macros from a cell LEF to an existing technology, in declaration order.
///
/// The cell file may contain VERSION, UNITS and MACRO statements and must end
/// with `END LIBRARY`. Distances use the technology's database scale. An explicit
/// DATABASE MICRONS must match it. SITE and geometry LAYER names must refer to
/// declarations in the technology. Macro names must be unique across loads.
/// VERSION must name 5.6, 5.7 or 5.8, as for [`parse`]. The cell file's header may
/// carry the library statements the module documentation lists, and its pins
/// the pin statements there: the reader consumes them through their
/// terminator, as in a technology file. Any other statement, and any UNITS
/// entry but DATABASE MICRONS, is a diagnostic. The statements the cell file
/// omitted are the return value; [`Technology::omitted`] gains them with
/// [`OmissionInput::Cells`] and keeps the technology file's record. On error
/// the library is unchanged and the diagnostic span is in `source`.
pub fn load_cells(source: &str, technology: &mut Technology) -> Result<Omissions> {
    let cells = parse_library(source, Some(technology), OmissionInput::Cells)?;
    technology.macros.extend(cells.macros);
    technology.omitted.absorb(cells.omitted.clone());
    Ok(cells.omitted)
}

fn parse_library(
    source: &str,
    cell_technology: Option<&Technology>,
    input: OmissionInput,
) -> Result<Technology> {
    let mut parser = Parser {
        tokens: Tokens::new(source),
        scale: cell_technology.map_or_else(
            || DbuScale::new(100).expect("positive LEF default scale"),
            |tech| tech.scale,
        ),
        cell_technology,
        input,
        omitted: Omissions::default(),
    };
    let mut layers: Vec<Layer> = Vec::new();
    let mut sites: Vec<CoreSite> = Vec::new();
    let mut vias: Vec<Via> = Vec::new();
    let mut via_rules: Vec<ViaRule> = Vec::new();
    let mut default_stacks = HashSet::new();
    let mut macros: Vec<Macro> = Vec::new();
    let mut macro_names = HashSet::new();
    if let Some(tech) = cell_technology {
        macro_names.extend(tech.macros.iter().map(|mac| mac.name.as_str()));
    }
    let mut manufacturing_grid = None;
    let mut version_seen = false;
    let mut units_seen = false;
    loop {
        let key = parser.tokens.next();
        match key.text.to_ascii_uppercase().as_str() {
            "" => return Err(key.span.error("expected END LIBRARY")),
            "VERSION" if !version_seen => {
                version_seen = true;
                let number = parser.tokens.next();
                if !["5.6", "5.7", "5.8"].contains(&number.text) {
                    return Err(number
                        .span
                        .error("unsupported LEF version: expected 5.6, 5.7 or 5.8"));
                }
                parser.tokens.expect(";")?;
            }
            "UNITS" => {
                if units_seen
                    || manufacturing_grid.is_some()
                    || !layers.is_empty()
                    || !sites.is_empty()
                    || !vias.is_empty()
                    || !via_rules.is_empty()
                    || !macros.is_empty()
                {
                    return Err(key.span.error("UNITS must occur once, before geometry"));
                }
                units_seen = true;
                parser.units()?;
            }
            "MACRO" => {
                let name = parser.tokens.name()?;
                if !macro_names.insert(name.text) {
                    return Err(name
                        .span
                        .error(format_args!("duplicate MACRO {}", name.text)));
                }
                macros.push(parser.macro_abstract(name)?);
            }
            "END" => {
                parser.tokens.expect("LIBRARY")?;
                let trailing = parser.tokens.next();
                if !trailing.text.is_empty() {
                    return Err(trailing.span.error("unexpected input after END LIBRARY"));
                }
                break;
            }
            "MANUFACTURINGGRID" | "LAYER" | "SITE" | "VIA" | "VIARULE"
                if cell_technology.is_some() =>
            {
                return Err(key.span.error("unsupported cell LEF statement"));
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
            "VIA" => {
                let name = parser.tokens.name()?;
                reject_duplicate(vias.iter().map(|v| v.name.as_str()), name, "VIA")?;
                vias.push(parser.via(name, &layers)?);
            }
            "VIARULE" => {
                let name = parser.tokens.name()?;
                reject_duplicate(via_rules.iter().map(|r| r.name.as_str()), name, "VIARULE")?;
                via_rules.push(parser.via_rule(name, &layers, &mut default_stacks)?);
            }
            _ => {
                let unknown = if cell_technology.is_some() {
                    "unsupported cell LEF statement"
                } else {
                    "unsupported technology statement"
                };
                parser.omit(OmissionContext::Library, key, unknown)?
            }
        }
    }
    Ok(Technology {
        scale: parser.scale,
        manufacturing_grid,
        layers,
        sites,
        vias,
        via_rules,
        macros,
        omitted: parser.omitted,
    })
}

struct Parser<'a> {
    tokens: Tokens<'a>,
    scale: DbuScale,
    cell_technology: Option<&'a Technology>,
    input: OmissionInput,
    omitted: Omissions,
}

/// Whether `key` opens an `ANTENNA` statement of a routing or cut layer.
fn is_layer_antenna(key: &Token<'_>) -> bool {
    const KEYWORDS: &[&str] = &[
        "ANTENNAMODEL",
        "ANTENNAAREARATIO",
        "ANTENNADIFFAREARATIO",
        "ANTENNACUMAREARATIO",
        "ANTENNACUMDIFFAREARATIO",
        "ANTENNAAREAFACTOR",
        "ANTENNASIDEAREARATIO",
        "ANTENNADIFFSIDEAREARATIO",
        "ANTENNACUMSIDEAREARATIO",
        "ANTENNACUMDIFFSIDEAREARATIO",
        "ANTENNASIDEAREAFACTOR",
        "ANTENNACUMROUTINGPLUSCUT",
        "ANTENNAGATEPLUSDIFF",
        "ANTENNAAREAMINUSDIFF",
        "ANTENNAAREADIFFREDUCEPWL",
    ];
    KEYWORDS.iter().any(|keyword| key.is_keyword(keyword))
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
    /// Consume the standard statement `key` opens in `context`, which the model does not hold,
    /// through its terminator, and count it. A keyword the reference does not give that block
    /// is the diagnostic `unknown`.
    fn omit(&mut self, context: OmissionContext, key: Token<'a>, unknown: &str) -> Result<()> {
        let statement = omitted::find(context, key).ok_or_else(|| key.span.error(unknown))?;
        statement.consume(&mut self.tokens)?;
        self.omitted
            .record(self.input, context, statement.keyword, key.span);
        Ok(())
    }

    /// Whether the SPACING statement at the cursor is the modelled form: one value, any of
    /// `modifiers` in their order, and the semicolon.
    fn modelled_spacing(&self, modifiers: &[&str]) -> bool {
        let mut ahead = self.tokens.clone();
        ahead.next();
        for modifier in modifiers {
            ahead.eat(modifier);
        }
        ahead.peek().text == ";"
    }

    /// Look through the bounds before scaling anything. Further qualifiers
    /// put the entire rule in the omitted grammar, even for off-grid values.
    fn plain_spacing_range(&self) -> bool {
        let mut ahead = self.tokens.clone();
        ahead.next();
        if !ahead.eat("RANGE") {
            return false;
        }
        ahead.next();
        ahead.next();
        ahead.peek().text == ";"
    }

    fn spacing_range(&mut self) -> Result<SpacingRange> {
        let start = self.tokens.peek().span;
        let distance = self.distance()?;
        self.tokens.expect("RANGE")?;
        let low = self.tokens.peek().span;
        let min_width = self.distance()?;
        let high = self.tokens.peek().span;
        let max_width = self.distance()?;
        let rule = SpacingRange {
            distance,
            min_width,
            max_width,
        };
        let span = if distance < 0 {
            start
        } else if min_width < 0 {
            low
        } else {
            high
        };
        rule.validate().map_err(|reason| span.error(reason))?;
        Ok(rule)
    }

    /// An `ARRAYSPACING` statement after its keyword, up to its terminator.
    fn array_spacing(&mut self) -> Result<ArraySpacing> {
        let long_array = self.tokens.eat("LONGARRAY");
        let via_width = if self.tokens.eat("WIDTH") {
            Some(self.distance()?)
        } else {
            None
        };
        self.tokens.expect("CUTSPACING")?;
        let cut_spacing = self.distance()?;
        let mut arrays = Vec::new();
        while self.tokens.eat("ARRAYCUTS") {
            let token = self.tokens.next();
            let cuts = token
                .text
                .parse()
                .map_err(|_| token.span.error("ARRAYCUTS needs a whole number"))?;
            self.tokens.expect("SPACING")?;
            arrays.push((cuts, self.distance()?));
        }
        Ok(ArraySpacing {
            long_array,
            via_width,
            cut_spacing,
            arrays,
        })
    }

    /// “SPACINGTABLE PARALLELRUNLENGTH lengths WIDTH rows ;”: at least one
    /// run length, then one `WIDTH` row or more, each of a least width, an
    /// optional greatest width and one spacing per run length. The optional
    /// greatest width is the one number more than the run lengths before
    /// the row ends.
    fn spacing_table(&mut self) -> Result<SpacingTable> {
        self.tokens.expect("PARALLELRUNLENGTH")?;
        let mut run_lengths = Vec::new();
        while !self.tokens.peek().is_keyword("WIDTH") {
            run_lengths.push(self.distance()?);
        }
        if run_lengths.is_empty() {
            return Err(self.tokens.peek().span.error("no parallel run length"));
        }
        let mut rows = Vec::new();
        while self.tokens.eat("WIDTH") {
            let min_width = self.distance()?;
            let mut spacings = Vec::new();
            while !self.tokens.peek().is_keyword("WIDTH") && self.tokens.peek().text != ";" {
                spacings.push(self.distance()?);
            }
            let max_width = match spacings.len().checked_sub(run_lengths.len()) {
                Some(0) => None,
                Some(1) => Some(spacings.remove(0)),
                _ => return Err(self.tokens.peek().span.error(
                    "SPACINGTABLE needs one spacing per run length after the row width or width range",
                )),
            };
            rows.push(SpacingRow {
                min_width,
                max_width,
                spacings,
            });
        }
        Ok(SpacingTable { run_lengths, rows })
    }

    /// “Units”: the entries in any order. DATABASE MICRONS sets the scale. The other units
    /// have fixed convert factors, which the model does not hold.
    fn units(&mut self) -> Result<()> {
        let mut database = None;
        loop {
            let key = self.tokens.next();
            if key.is_keyword("END") {
                return self.tokens.expect("UNITS");
            }
            if !key.is_keyword("DATABASE") {
                if self.cell_technology.is_some() {
                    return Err(key.span.error("unsupported cell LEF statement"));
                }
                self.omit(OmissionContext::Units, key, "expected a UNITS entry or END")?;
                continue;
            }
            set_once(&mut database, key, ())?;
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
            let scale = DbuScale::new(scale).map_err(|e| token.span.error(e))?;
            if self.cell_technology.is_some_and(|tech| tech.scale != scale) {
                return Err(token.span.error(format_args!(
                    "cell database scale {} conflicts with technology scale {}",
                    scale.dbu_per_micron(),
                    self.scale.dbu_per_micron()
                )));
            }
            self.scale = scale;
            self.tokens.expect(";")?;
        }
    }

    fn distance(&mut self) -> Result<Dbu> {
        let token = self.tokens.next();
        self.scale
            .parse_microns(token.text)
            .map_err(|e| token.span.error(e))
    }

    /// An area in square microns, exactly in square database units.
    fn area(&mut self) -> Result<i64> {
        let token = self.tokens.next();
        let dbu = self.scale.dbu_per_micron();
        let square = dbu
            .checked_mul(dbu)
            .ok_or(CoordinateError::Overflow)
            .and_then(DbuScale::new)
            .map_err(|e| token.span.error(e))?;
        let area = square
            .parse_microns(token.text)
            .map_err(|e| token.span.error(e))?;
        if area < 0 {
            return Err(token.span.error("AREA must be nonnegative"));
        }
        Ok(area)
    }

    fn macro_dimension(&mut self, dimension: &'static str) -> Result<Dbu> {
        let span = self.tokens.peek().span;
        check_macro_dimension(self.distance()?, dimension).map_err(|error| span.error(error))
    }

    fn axes(&mut self) -> Result<AxisValues> {
        let x = self.distance()?;
        if self.tokens.peek().text == ";" {
            Ok(AxisValues::One(x))
        } else {
            Ok(AxisValues::Two(x, self.distance()?))
        }
    }

    fn symmetry(&mut self) -> Result<Vec<Symmetry>> {
        let mut axes = Vec::new();
        loop {
            let axis = self.tokens.next();
            axes.push(match axis.text.to_ascii_uppercase().as_str() {
                "X" => Symmetry::X,
                "Y" => Symmetry::Y,
                "R90" => Symmetry::R90,
                _ => return Err(axis.span.error("expected X, Y or R90")),
            });
            if self.tokens.peek().text == ";" {
                return Ok(axes);
            }
        }
    }

    fn site(&mut self, name: Token<'a>) -> Result<CoreSite> {
        let (mut class, mut size, mut symmetry) = (None, None, None);
        loop {
            let key = self.tokens.next();
            match key.text.to_ascii_uppercase().as_str() {
                "CLASS" => {
                    self.tokens.expect("CORE")?;
                    set_once(&mut class, key, ())?;
                }
                "SIZE" => {
                    let x = self.distance()?;
                    self.tokens.expect("BY")?;
                    set_once(&mut size, key, (x, self.distance()?))?;
                }
                "SYMMETRY" => set_once(&mut symmetry, key, self.symmetry()?)?,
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

    fn macro_abstract(&mut self, name: Token<'a>) -> Result<Macro> {
        let (mut class, mut origin, mut size, mut symmetry, mut site) =
            (None, None, None, None, None);
        let mut foreign = Vec::new();
        let mut obstructions = Vec::new();
        let mut pins: Vec<Pin> = Vec::new();
        // LEF/DEF 5.8, “Macro”, requires CLASS, FOREIGN, ORIGIN, SIZE,
        // SYMMETRY and SITE in that order. The reader relaxes it, for the
        // reason the module documentation gives, and takes them in any order:
        // each stands on its own. All but FOREIGN at most once; FOREIGN, PIN
        // and OBS as written.
        loop {
            let key = self.tokens.next();
            let keyword = key.text.to_ascii_uppercase();
            match keyword.as_str() {
                "CLASS" => set_once(&mut class, key, self.macro_class()?)?,
                "FOREIGN" => foreign.push(self.foreign()?),
                "ORIGIN" => set_once(&mut origin, key, self.point()?)?,
                "SIZE" => {
                    let width = self.macro_dimension("width")?;
                    self.tokens.expect("BY")?;
                    let height = self.macro_dimension("height")?;
                    set_once(&mut size, key, (width, height))?;
                }
                "SYMMETRY" => set_once(&mut symmetry, key, self.symmetry()?)?,
                "SITE" => {
                    let name = self.tokens.name()?;
                    if self
                        .cell_technology
                        .is_some_and(|tech| !tech.sites.iter().any(|site| site.name == name.text))
                    {
                        return Err(name
                            .span
                            .error(format_args!("undeclared site {}", name.text)));
                    }
                    set_once(&mut site, key, name.text.into())?;
                }
                "PIN" => {
                    let pin = self.tokens.name()?;
                    reject_duplicate(pins.iter().map(|p| p.name.as_str()), pin, "PIN")?;
                    pins.push(self.pin(pin)?);
                    continue;
                }
                "OBS" => {
                    obstructions.extend(self.geometry_block()?);
                    continue;
                }
                "END" => {
                    self.tokens.end_name(name.text)?;
                    return Ok(Macro {
                        name: name.text.into(),
                        class: class.unwrap_or(MacroClass::Core(None)),
                        origin: origin.unwrap_or((0, 0)),
                        foreign,
                        size,
                        symmetry: symmetry.unwrap_or_default(),
                        site,
                        pins,
                        obstructions,
                    });
                }
                _ => return Err(key.span.error("expected a macro property or END")),
            }
            self.tokens.expect(";")?;
        }
    }

    // LEF/DEF 5.8, “Macro”: CLASS {COVER | RING | BLOCK | CORE [subclass] |
    // PAD | ENDCAP subclass}. CORE takes its subclass or nothing; ENDCAP
    // requires one.
    fn macro_class(&mut self) -> Result<MacroClass> {
        let token = self.tokens.next();
        let class = match token.text.to_ascii_uppercase().as_str() {
            "COVER" => MacroClass::Cover,
            "RING" => MacroClass::Ring,
            "BLOCK" => MacroClass::Block,
            "PAD" => MacroClass::Pad,
            "CORE" => MacroClass::Core(self.core_subclass()?),
            "ENDCAP" => MacroClass::Endcap(self.endcap_subclass()?),
            _ => return Err(token.span.error("unsupported macro class")),
        };
        Ok(class)
    }

    fn core_subclass(&mut self) -> Result<Option<CoreSubclass>> {
        let subclass = self.tokens.peek();
        if subclass.text == ";" {
            return Ok(None);
        }
        self.tokens.next();
        Ok(Some(match subclass.text.to_ascii_uppercase().as_str() {
            "SPACER" => CoreSubclass::Spacer,
            "WELLTAP" => CoreSubclass::Welltap,
            "ANTENNACELL" => CoreSubclass::Antennacell,
            "TIEHIGH" => CoreSubclass::Tiehigh,
            "TIELOW" => CoreSubclass::Tielow,
            _ => {
                return Err(subclass
                    .span
                    .error("expected SPACER, WELLTAP, ANTENNACELL, TIEHIGH or TIELOW"))
            }
        }))
    }

    fn endcap_subclass(&mut self) -> Result<EndcapSubclass> {
        let subclass = self.tokens.next();
        Ok(match subclass.text.to_ascii_uppercase().as_str() {
            "PRE" => EndcapSubclass::Pre,
            "POST" => EndcapSubclass::Post,
            "TOPLEFT" => EndcapSubclass::Topleft,
            "TOPRIGHT" => EndcapSubclass::Topright,
            "BOTTOMLEFT" => EndcapSubclass::Bottomleft,
            "BOTTOMRIGHT" => EndcapSubclass::Bottomright,
            _ => {
                return Err(subclass
                    .span
                    .error("expected PRE, POST, TOPLEFT, TOPRIGHT, BOTTOMLEFT or BOTTOMRIGHT"))
            }
        })
    }

    fn foreign(&mut self) -> Result<Foreign> {
        let name = self.tokens.name()?;
        let origin = if self.tokens.peek().text == ";" {
            None
        } else {
            Some(self.point()?)
        };
        let orientation = if origin.is_some() && self.tokens.peek().text != ";" {
            Some(self.orientation()?)
        } else {
            None
        };
        Ok(Foreign {
            name: name.text.into(),
            origin,
            orientation,
        })
    }

    fn orientation(&mut self) -> Result<Orientation> {
        let token = self.tokens.next();
        Orientation::from_keyword(token.text)
            .ok_or_else(|| token.span.error("unsupported orientation"))
    }

    fn pin(&mut self, name: Token<'a>) -> Result<Pin> {
        let (mut direction, mut purpose) = (None, None);
        let (mut ports, mut antenna) = (Vec::new(), Vec::new());
        loop {
            let key = self.tokens.next();
            match key.text.to_ascii_uppercase().as_str() {
                "DIRECTION" => {
                    let token = self.tokens.next();
                    let value = match token.text.to_ascii_uppercase().as_str() {
                        "INPUT" => PinDirection::Input,
                        "OUTPUT" if self.tokens.eat("TRISTATE") => PinDirection::OutputTristate,
                        "OUTPUT" => PinDirection::Output,
                        "INOUT" => PinDirection::Inout,
                        "FEEDTHRU" => PinDirection::Feedthru,
                        _ => return Err(token.span.error("unsupported pin direction")),
                    };
                    set_once(&mut direction, key, value)?;
                }
                "USE" => {
                    let token = self.tokens.next();
                    let value = match token.text.to_ascii_uppercase().as_str() {
                        "SIGNAL" => PinUse::Signal,
                        "ANALOG" => PinUse::Analog,
                        "POWER" => PinUse::Power,
                        "GROUND" => PinUse::Ground,
                        "CLOCK" => PinUse::Clock,
                        _ => return Err(token.span.error("unsupported pin use")),
                    };
                    set_once(&mut purpose, key, value)?;
                }
                "PORT" => {
                    ports.push(Port {
                        geometry: self.geometry_block()?,
                    });
                    continue;
                }
                "ANTENNAMODEL"
                | "ANTENNAPARTIALMETALAREA"
                | "ANTENNAPARTIALMETALSIDEAREA"
                | "ANTENNAPARTIALCUTAREA"
                | "ANTENNAGATEAREA"
                | "ANTENNADIFFAREA" => {
                    antenna.push(self.pin_antenna(key)?);
                }
                "END" => {
                    if ports.is_empty() {
                        return Err(key.span.error("missing PORT before END"));
                    }
                    self.tokens.end_name(name.text)?;
                    return Ok(Pin {
                        name: name.text.into(),
                        direction: direction.unwrap_or(PinDirection::Input),
                        purpose: purpose.unwrap_or_default(),
                        ports,
                        antenna,
                    });
                }
                _ => {
                    self.omit(
                        OmissionContext::MacroPin,
                        key,
                        "expected a pin property or END",
                    )?;
                    continue;
                }
            }
            self.tokens.expect(";")?;
        }
    }

    fn geometry_block(&mut self) -> Result<Vec<LayerGeometry>> {
        let mut geometry = Vec::new();
        loop {
            let key = self.tokens.next();
            match key.text.to_ascii_uppercase().as_str() {
                "LAYER" => geometry.push(self.layer_geometry()?),
                "END" if geometry.is_empty() => {
                    return Err(key.span.error("expected LAYER before END"));
                }
                "END" => return Ok(geometry),
                _ => return Err(key.span.error("expected LAYER or END")),
            }
        }
    }

    fn layer_geometry(&mut self) -> Result<LayerGeometry> {
        let layer = self.tokens.name()?;
        if self
            .cell_technology
            .is_some_and(|tech| declared_layer(&tech.layers, layer.text).is_none())
        {
            return Err(layer
                .span
                .error(format_args!("undeclared layer {}", layer.text)));
        }
        self.tokens.expect(";")?;
        let mut shapes = Vec::new();
        loop {
            let keyword = self.tokens.peek();
            let shape = match keyword.text.to_ascii_uppercase().as_str() {
                "RECT" => {
                    self.tokens.next();
                    self.rect()?
                }
                "POLYGON" => {
                    self.tokens.next();
                    self.macro_polygon()?
                }
                _ => break,
            };
            self.tokens.expect(";")?;
            shape
                .validate_area()
                .map_err(|error| keyword.span.error(error))?;
            shapes.push(shape);
        }
        if shapes.is_empty() {
            return Err(self.tokens.peek().span.error("expected RECT or POLYGON"));
        }
        Ok(LayerGeometry {
            layer: layer.text.into(),
            shapes,
        })
    }

    fn rect(&mut self) -> Result<Shape> {
        let first = self.point()?;
        Ok(Shape::Rect(first, self.point()?))
    }

    fn macro_polygon(&mut self) -> Result<Shape> {
        let mut points = Vec::new();
        while self.tokens.peek().text != ";" {
            let start = self.tokens.peek().span;
            let vertex = self.point()?;
            if let Some(&prev) = points.last() {
                if !valid_polygon_edge(prev, vertex) {
                    return Err(
                        start.error("POLYGON edge must be horizontal, vertical, or 45 degrees")
                    );
                }
            }
            points.push(vertex);
        }
        if points.len() < 3 {
            return Err(self
                .tokens
                .peek()
                .span
                .error("expected at least three points in a POLYGON"));
        }
        if !valid_polygon_edge(points[points.len() - 1], points[0]) {
            return Err(self
                .tokens
                .peek()
                .span
                .error("POLYGON closing edge must be horizontal, vertical, or 45 degrees"));
        }
        Ok(Shape::Polygon(points))
    }

    fn layer(&mut self, name: Token<'a>) -> Result<Layer> {
        self.tokens.expect("TYPE")?;
        let layer_type = self.tokens.next();
        let kind = match layer_type.text.to_ascii_uppercase().as_str() {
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
                let (kind, context) = if layer_type.is_keyword("MASTERSLICE") {
                    (LayerKind::Masterslice, OmissionContext::MastersliceLayer)
                } else {
                    (LayerKind::Overlap, OmissionContext::OverlapLayer)
                };
                while !self.tokens.peek().is_keyword("END") {
                    let key = self.tokens.next();
                    self.omit(context, key, "expected a layer property or END")?;
                }
                kind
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
        let (mut spacing, mut spacing_table) = (Vec::new(), None);
        let mut spacing_ranges = Vec::new();
        let (mut min_area, mut thickness) = (None, None);
        let mut antenna = Vec::new();
        loop {
            let key = self.tokens.peek();
            if key.is_keyword("END") {
                return Ok(RoutingLayer {
                    direction: required(direction, "DIRECTION", key)?,
                    pitch: required(pitch, "PITCH", key)?,
                    width: required(width, "WIDTH", key)?,
                    offset,
                    spacing,
                    spacing_ranges,
                    spacing_table,
                    min_area,
                    thickness,
                    antenna,
                });
            }
            self.tokens.next();
            match key.text.to_ascii_uppercase().as_str() {
                "DIRECTION" => {
                    let token = self.tokens.next();
                    let value = match token.text.to_ascii_uppercase().as_str() {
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
                "AREA" => set_once(&mut min_area, key, self.area()?)?,
                "THICKNESS" => set_once(&mut thickness, key, self.distance()?)?,
                "SPACING" if self.modelled_spacing(&[]) => spacing.push(self.distance()?),
                "SPACING" if self.plain_spacing_range() => {
                    spacing_ranges.push(self.spacing_range()?)
                }
                "SPACINGTABLE" if self.tokens.peek().is_keyword("PARALLELRUNLENGTH") => {
                    let table = self.spacing_table()?;
                    table.validate().map_err(|reason| key.span.error(reason))?;
                    set_once(&mut spacing_table, key, table)?
                }
                _ if is_layer_antenna(&key) => antenna.push(self.antenna_rule(key, false)?),
                _ => {
                    let unknown = "expected a routing property or END";
                    self.omit(OmissionContext::RoutingLayer, key, unknown)?;
                    continue;
                }
            }
            self.tokens.expect(";")?;
        }
    }

    fn cut(&mut self) -> Result<CutLayer> {
        let mut cut = CutLayer::default();
        while !self.tokens.peek().is_keyword("END") {
            let key = self.tokens.next();
            match key.text.to_ascii_uppercase().as_str() {
                "WIDTH" => set_once(&mut cut.width, key, self.distance()?)?,
                "SPACING" if self.modelled_spacing(&["CENTERTOCENTER", "SAMENET"]) => {
                    cut.spacing.push(CutSpacing {
                        distance: self.distance()?,
                        center_to_center: self.tokens.eat("CENTERTOCENTER"),
                        same_net: self.tokens.eat("SAMENET"),
                    })
                }
                "ENCLOSURE" => cut.enclosures.push(self.enclosure()?),
                "ARRAYSPACING" => cut.array_spacing.push(self.array_spacing()?),
                _ if is_layer_antenna(&key) => cut.antenna.push(self.antenna_rule(key, true)?),
                _ => {
                    let unknown = "expected a cut property or END";
                    self.omit(OmissionContext::CutLayer, key, unknown)?;
                    continue;
                }
            }
            self.tokens.expect(";")?;
        }
        Ok(cut)
    }

    /// One `ANTENNA` statement of a layer after its keyword. A side-area
    /// statement on a cut layer is a diagnostic.
    fn antenna_rule<'b>(&mut self, key: Token<'b>, cut: bool) -> Result<AntennaRule> {
        let keyword = key.text.to_ascii_uppercase();
        let rule = match keyword.as_str() {
            "ANTENNAMODEL" => AntennaRule::Model(self.oxide_model(LAYER_OXIDES)?),
            "ANTENNAAREARATIO" => AntennaRule::AreaRatio(self.antenna_ratio()?),
            "ANTENNADIFFAREARATIO" => AntennaRule::DiffAreaRatio(self.antenna_ratio()?),
            "ANTENNACUMAREARATIO" => AntennaRule::CumAreaRatio(self.antenna_number()?),
            "ANTENNACUMDIFFAREARATIO" => AntennaRule::CumDiffAreaRatio(self.antenna_ratio()?),
            "ANTENNAAREAFACTOR" => AntennaRule::AreaFactor(self.antenna_factor()?),
            "ANTENNASIDEAREARATIO" => AntennaRule::SideAreaRatio(self.antenna_number()?),
            "ANTENNADIFFSIDEAREARATIO" => AntennaRule::DiffSideAreaRatio(self.antenna_ratio()?),
            "ANTENNACUMSIDEAREARATIO" => AntennaRule::CumSideAreaRatio(self.antenna_number()?),
            "ANTENNACUMDIFFSIDEAREARATIO" => {
                AntennaRule::CumDiffSideAreaRatio(self.antenna_ratio()?)
            }
            "ANTENNASIDEAREAFACTOR" => AntennaRule::SideAreaFactor(self.antenna_factor()?),
            "ANTENNACUMROUTINGPLUSCUT" => AntennaRule::CumRoutingPlusCut,
            "ANTENNAGATEPLUSDIFF" => AntennaRule::GatePlusDiff(self.antenna_number()?),
            "ANTENNAAREAMINUSDIFF" => AntennaRule::AreaMinusDiff(self.antenna_number()?),
            "ANTENNAAREADIFFREDUCEPWL" => AntennaRule::AreaDiffReduce(self.pwl()?),
            _ => return Err(key.span.error("expected a layer antenna statement")),
        };
        if cut && !rule.on_cut_layer() {
            return Err(key.span.error("expected a cut property or END"));
        }
        Ok(rule)
    }

    /// One antenna statement of a macro pin after its keyword.
    fn pin_antenna<'b>(&mut self, key: Token<'b>) -> Result<PinAntenna> {
        Ok(match key.text.to_ascii_uppercase().as_str() {
            "ANTENNAMODEL" => PinAntenna::Model(self.oxide_model(PIN_OXIDES)?),
            "ANTENNAPARTIALMETALAREA" => PinAntenna::PartialMetalArea(self.pin_area()?),
            "ANTENNAPARTIALMETALSIDEAREA" => PinAntenna::PartialMetalSideArea(self.pin_area()?),
            "ANTENNAPARTIALCUTAREA" => PinAntenna::PartialCutArea(self.pin_area()?),
            "ANTENNAGATEAREA" => PinAntenna::GateArea(self.pin_area()?),
            "ANTENNADIFFAREA" => PinAntenna::DiffArea(self.pin_area()?),
            _ => return Err(key.span.error("expected a pin antenna statement")),
        })
    }

    /// `value [LAYER layerName]`: a pin's antenna area, for one routing
    /// layer when `LAYER` is named.
    fn pin_area(&mut self) -> Result<PinArea> {
        let value = self.antenna_number()?;
        let layer = if self.tokens.eat("LAYER") {
            let name = self.tokens.name()?;
            if self
                .cell_technology
                .is_some_and(|tech| declared_layer(&tech.layers, name.text).is_none())
            {
                return Err(name
                    .span
                    .error(format_args!("undeclared layer {}", name.text)));
            }
            Some(name.text.into())
        } else {
            None
        };
        Ok(PinArea { value, layer })
    }

    /// An antenna ratio: a number, or `PWL ( ( d1 r1 ) ( d2 r2 ) ... )`
    /// with at least two points.
    fn antenna_ratio(&mut self) -> Result<AntennaRatio> {
        if self.tokens.eat("PWL") {
            Ok(AntennaRatio::Piecewise(self.pwl()?))
        } else {
            Ok(AntennaRatio::Value(self.antenna_number()?))
        }
    }

    fn antenna_factor(&mut self) -> Result<AntennaFactor> {
        let value = self.antenna_number()?;
        Ok(AntennaFactor {
            value,
            diffuse_only: self.tokens.eat("DIFFUSEONLY"),
        })
    }

    fn pwl(&mut self) -> Result<Vec<(f64, f64)>> {
        self.tokens.expect("(")?;
        let mut points = Vec::new();
        while self.tokens.peek().text == "(" {
            self.tokens.next();
            let at = self.tokens.peek();
            let first = self.antenna_number()?;
            if points.last().is_some_and(|&(last, _)| first < last) {
                return Err(at.span.error("PWL points must be in ascending order"));
            }
            let second = self.antenna_number()?;
            self.tokens.expect(")")?;
            points.push((first, second));
        }
        if points.len() < 2 {
            return Err(self.tokens.peek().span.error("expected ("));
        }
        self.tokens.expect(")")?;
        Ok(points)
    }

    /// A finite, nonnegative number: an antenna ratio, factor or area.
    fn antenna_number(&mut self) -> Result<f64> {
        let token = self.tokens.next();
        let number = token
            .text
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite())
            .ok_or_else(|| token.span.error("expected a number"))?;
        if number < 0.0 {
            return Err(token.span.error("antenna values must be nonnegative"));
        }
        Ok(number)
    }

    /// `OXIDE1` to `OXIDE` and `last`, with no leading zero.
    fn oxide_model(&mut self, last: u8) -> Result<OxideModel> {
        let token = self.tokens.next();
        token
            .text
            .split_at_checked(5)
            .filter(|(head, number)| {
                head.eq_ignore_ascii_case("OXIDE") && !number.starts_with(['0', '+'])
            })
            .and_then(|(_, number)| number.parse::<u8>().ok())
            .filter(|n| (1..=last).contains(n))
            .and_then(NonZeroU8::new)
            .map(OxideModel)
            .ok_or_else(|| {
                token
                    .span
                    .error(format_args!("expected OXIDE1 to OXIDE{last}"))
            })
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

    fn via(&mut self, name: Token<'a>, declared_layers: &[Layer]) -> Result<Via> {
        let default = self.tokens.eat("DEFAULT");
        let (mut resistance, mut layers) = (None, Vec::new());
        let mut layer_spans = Vec::new();
        loop {
            let key = self.tokens.next();
            match key.text.to_ascii_uppercase().as_str() {
                "RESISTANCE" => {
                    set_once(&mut resistance, key, self.ohms()?)?;
                    self.tokens.expect(";")?;
                }
                "LAYER" => {
                    let name = self.tokens.name()?;
                    let (layer, shape_spans) = self.via_layer(name.text)?;
                    layers.push(layer);
                    layer_spans.push((name.span, shape_spans));
                }
                "END" => {
                    self.tokens.end_name(name.text)?;
                    let via = Via {
                        name: name.text.into(),
                        default,
                        resistance,
                        layers,
                    };
                    via.validate_geometry(declared_layers).map_err(|error| {
                        let span = match error.location {
                            ViaGeometryLocation::End => key.span,
                            ViaGeometryLocation::Layer(index) => layer_spans[index].0,
                            ViaGeometryLocation::Shape { layer, shape } => {
                                layer_spans[layer].1[shape]
                            }
                        };
                        span.error(error.reason)
                    })?;
                    return Ok(via);
                }
                "VIARULE" => return Err(key.span.error("unsupported generated via")),
                _ => self.omit(OmissionContext::Via, key, "expected a via property or END")?,
            }
        }
    }

    fn via_layer(&mut self, name: &str) -> Result<(ViaLayer, Vec<Span>)> {
        self.tokens.expect(";")?;
        let mut shapes = Vec::new();
        let mut shape_spans = Vec::new();
        loop {
            let key = self.tokens.peek();
            let shape = match key.text.to_ascii_uppercase().as_str() {
                "RECT" => {
                    self.tokens.next();
                    let mask = self.mask()?;
                    let corners = [self.point()?, self.point()?];
                    self.tokens.expect(";")?;
                    ViaShape::Rect { mask, corners }
                }
                "POLYGON" => {
                    self.tokens.next();
                    self.polygon()?
                }
                "LAYER" | "END" | "PROPERTY" | "RESISTANCE" if !shapes.is_empty() => break,
                _ => return Err(key.span.error("expected RECT or POLYGON")),
            };
            shapes.push(shape);
            shape_spans.push(key.span);
        }
        Ok((
            ViaLayer {
                name: name.into(),
                shapes,
            },
            shape_spans,
        ))
    }

    fn polygon(&mut self) -> Result<ViaShape> {
        let mask = self.mask()?;
        let mut points = vec![self.point()?, self.point()?, self.point()?];
        while self
            .tokens
            .peek()
            .text
            .starts_with(|c: char| matches!(c, '(' | '+' | '-' | '.' | '0'..='9'))
        {
            points.push(self.point()?);
        }
        self.tokens.expect(";")?;
        Ok(ViaShape::Polygon { mask, points })
    }

    fn mask(&mut self) -> Result<Option<NonZeroU32>> {
        if !self.tokens.eat("MASK") {
            return Ok(None);
        }
        let token = self.tokens.next();
        token
            .text
            .parse()
            .map(Some)
            .map_err(|_| token.span.error("expected a positive mask number"))
    }

    fn point(&mut self) -> Result<(Dbu, Dbu)> {
        let parenthesised = self.tokens.eat("(");
        let point = (self.distance()?, self.distance()?);
        if parenthesised {
            self.tokens.expect(")")?;
        }
        Ok(point)
    }

    fn ohms(&mut self) -> Result<Ohms> {
        let token = self.tokens.next();
        token
            .text
            .parse::<f64>()
            .ok()
            .filter(|ohms| ohms.is_finite())
            .map(Ohms)
            .ok_or_else(|| token.span.error("expected a resistance in ohms"))
    }

    fn via_rule(
        &mut self,
        name: Token<'a>,
        layers: &[Layer],
        default_stacks: &mut HashSet<[usize; 3]>,
    ) -> Result<ViaRule> {
        if name.is_keyword("DEFAULT") {
            return Err(name.span.error("DEFAULT is reserved for a via rule name"));
        }
        self.tokens.expect("GENERATE")?;
        let default_span = self.tokens.peek().span;
        let default = self.tokens.eat("DEFAULT");
        let (first, first_span) = self.rule_routing()?;
        let (second, second_span) = self.rule_routing()?;
        let (cut, cut_span) = self.rule_cut()?;
        self.tokens.expect("END")?;
        self.tokens.end_name(name.text)?;
        let rule = ViaRule {
            name: name.text.into(),
            default,
            routing: [first, second],
            cut,
        };
        let spans = [first_span, second_span, cut_span];
        let stack = rule
            .validate_layers(layers)
            .map_err(|(index, reason)| spans[index].error(reason))?;
        if rule.default && !default_stacks.insert(stack) {
            return Err(default_span.error("duplicate DEFAULT via rule for this layer combination"));
        }
        Ok(rule)
    }

    fn rule_routing(&mut self) -> Result<(ViaRuleRouting, Span)> {
        self.tokens.expect("LAYER")?;
        let name = self.tokens.name()?;
        self.tokens.expect(";")?;
        self.tokens.expect("ENCLOSURE")?;
        let enclosure = (self.distance()?, self.distance()?);
        self.tokens.expect(";")?;
        let width = if self.tokens.eat("WIDTH") {
            let min = self.distance()?;
            self.tokens.expect("TO")?;
            let width = (min, self.distance()?);
            self.tokens.expect(";")?;
            Some(width)
        } else {
            None
        };
        Ok((
            ViaRuleRouting {
                name: name.text.into(),
                enclosure,
                width,
            },
            name.span,
        ))
    }

    fn rule_cut(&mut self) -> Result<(ViaRuleCut, Span)> {
        self.tokens.expect("LAYER")?;
        let name = self.tokens.name()?;
        // Example 1-45 puts RECT directly after the cut layer name.
        if !self.tokens.peek().is_keyword("RECT") {
            self.tokens.expect(";")?;
        }
        self.tokens.expect("RECT")?;
        let rect = [self.point()?, self.point()?];
        self.tokens.expect(";")?;
        self.tokens.expect("SPACING")?;
        let x = self.distance()?;
        self.tokens.expect("BY")?;
        let spacing = (x, self.distance()?);
        self.tokens.expect(";")?;
        let resistance = if self.tokens.eat("RESISTANCE") {
            let resistance = self.ohms()?;
            self.tokens.expect(";")?;
            Some(resistance)
        } else {
            None
        };
        Ok((
            ViaRuleCut {
                name: name.text.into(),
                rect,
                spacing,
                resistance,
            },
            name.span,
        ))
    }
}
