use super::*;
use crate::diagnostic::{Diagnostic, Span};
use crate::tokens::{Token, Tokens};
use std::collections::HashMap;

type Result<T> = std::result::Result<T, Diagnostic>;

/// Read one design file. VERSION, DIVIDERCHAR and BUSBITCHARS may be omitted
/// and default to 5.8, `/` and `[]`; DESIGN must precede every record and
/// UNITS every coordinate.
pub fn parse(source: &str) -> Result<Design> {
    read(source).map(|(design, _)| design)
}

/// Read a design file and locate the tokens that `validate` reports against:
/// the UNITS factor, each component's model, the layers of each via and of
/// each wire, each via reference, and the names that component options,
/// blockages and groups refer to.
pub(super) fn read(source: &str) -> Result<(Design, SourceIndex)> {
    let mut parser = Parser {
        tokens: Tokens::for_def(source),
        index: SourceIndex::default(),
    };
    let (mut version, mut divider_char, mut busbit_chars) = (None, None, None);
    let (mut name, mut scale) = (None, None);
    let mut die_area = None;
    let mut rows = Vec::new();
    let mut tracks = Vec::new();
    let mut gcell_grids = Vec::new();
    let mut components = None;
    let mut pins = None;
    let mut vias = None;
    let mut non_default_rules = None;
    let (mut regions, mut blockages, mut groups) = (None, None, None);
    let mut nets = Vec::new();
    let mut special_nets = Vec::new();
    let mut net_order = Vec::new();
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
            "GCELLGRID" => {
                require_header(key, &name, &scale)?;
                gcell_grids.push(parser.gcell_grid()?);
            }
            "COMPONENTS" => {
                if name.is_none() {
                    return Err(key
                        .span
                        .error("COMPONENTS must follow the DESIGN statement"));
                }
                let parsed = parser.components()?;
                if scale.is_none() && parsed.iter().any(Component::has_coordinates) {
                    return Err(key
                        .span
                        .error("placed COMPONENTS must follow the UNITS statement"));
                }
                set_once(&mut components, key, parsed)?;
            }
            "PINS" => {
                if name.is_none() {
                    return Err(key.span.error("PINS must follow the DESIGN statement"));
                }
                let parsed = parser.entries("PINS", "pins", Parser::pin)?;
                if scale.is_none() && parsed.iter().any(Pin::has_coordinates) {
                    return Err(key
                        .span
                        .error("PINS geometry or placement must follow the UNITS statement"));
                }
                set_once(&mut pins, key, parsed)?;
            }
            section @ ("NETS" | "SPECIALNETS") => {
                if name.is_none() {
                    return Err(key
                        .span
                        .error(format_args!("{section} must follow the DESIGN statement")));
                }
                let noun = if section == "NETS" {
                    "nets"
                } else {
                    "special nets"
                };
                let parsed = parser.entries(section, noun, |parser| parser.net(section))?;
                if scale.is_none() && parsed.iter().any(|net| !net.routes.is_empty()) {
                    return Err(key.span.error(format_args!(
                        "routed {section} must follow the UNITS statement"
                    )));
                }
                if section == "NETS" {
                    net_order.resize(net_order.len() + parsed.len(), NetKind::Regular);
                    nets.extend(parsed);
                } else {
                    net_order.resize(net_order.len() + parsed.len(), NetKind::Special);
                    special_nets.extend(parsed);
                }
            }
            "VIAS" => {
                if name.is_none() {
                    return Err(key.span.error("VIAS must follow the DESIGN statement"));
                }
                let parsed = parser.entries("VIAS", "vias", Parser::via)?;
                if scale.is_none() && !parsed.is_empty() {
                    return Err(key.span.error("VIAS must follow the UNITS statement"));
                }
                set_once(&mut vias, key, parsed)?;
            }
            "NONDEFAULTRULES" => {
                require_header(key, &name, &scale)?;
                let parsed =
                    parser.entries("NONDEFAULTRULES", "rules", Parser::non_default_rule)?;
                set_once(&mut non_default_rules, key, parsed)?;
            }
            section @ ("REGIONS" | "BLOCKAGES" | "GROUPS") => {
                if name.is_none() {
                    return Err(key
                        .span
                        .error(format_args!("{section} must follow the DESIGN statement")));
                }
                if section == "GROUPS" {
                    let parsed = parser.entries("GROUPS", "groups", Parser::group)?;
                    set_once(&mut groups, key, parsed)?;
                    continue;
                }
                if scale.is_none() {
                    return Err(key
                        .span
                        .error(format_args!("{section} must follow the UNITS statement")));
                }
                if section == "REGIONS" {
                    let parsed = parser.entries("REGIONS", "regions", Parser::region)?;
                    set_once(&mut regions, key, parsed)?;
                } else {
                    let parsed = parser.entries("BLOCKAGES", "blockages", Parser::blockage)?;
                    set_once(&mut blockages, key, parsed)?;
                }
            }
            "END" => {
                parser.tokens.expect("DESIGN")?;
                let trailing = parser.tokens.next();
                if !trailing.text.is_empty() {
                    return Err(trailing.span.error("unexpected input after END DESIGN"));
                }
                let name = name.ok_or_else(|| key.span.error("missing DESIGN statement"))?;
                // Prefer the recommended special-first order when it keeps the
                // last explicit USE of every net. Otherwise keep source order.
                let mut regular = nets.iter();
                let mut special = special_nets.iter();
                let source_order = net_order.iter().filter_map(|kind| match kind {
                    NetKind::Regular => regular.next(),
                    NetKind::Special => special.next(),
                });
                if effective_uses(source_order) == effective_uses(special_nets.iter().chain(&nets))
                {
                    net_order.clear();
                }
                return Ok((
                    Design {
                        divider_char: divider_char.unwrap_or('/'),
                        busbit_chars: busbit_chars.unwrap_or(('[', ']')),
                        name,
                        scale,
                        die_area,
                        rows,
                        tracks,
                        gcell_grids,
                        components: components.unwrap_or_default(),
                        pins: pins.unwrap_or_default(),
                        regions: regions.unwrap_or_default(),
                        blockages: blockages.unwrap_or_default(),
                        groups: groups.unwrap_or_default(),
                        vias: vias.unwrap_or_default(),
                        non_default_rules: non_default_rules.unwrap_or_default(),
                        nets,
                        special_nets,
                        net_order,
                    },
                    parser.index,
                ));
            }
            _ => {
                return Err(key
                    .span
                    .error(format_args!("unsupported DEF statement {:?}", key.text)))
            }
        }
    }
}

/// The tokens of a parsed design that validation reports against, parallel to
/// the model's vectors.
#[derive(Default)]
pub(super) struct SourceIndex {
    /// The UNITS conversion factor.
    pub units: Option<Span>,
    /// The model name of each component.
    pub component_models: Vec<Span>,
    /// Each `VIAS` entry.
    pub vias: Vec<ViaSpans>,
    /// The wiring of the regular nets, then of the special nets.
    pub nets: [Vec<NetSpans>; 2],
    /// The names that component options, blockages and groups refer to, in
    /// file order.
    pub references: Vec<Reference>,
}

/// A name a record refers to, which `validate` looks up.
pub(super) struct Reference {
    pub kind: ReferenceKind,
    pub name: String,
    /// The record that holds the reference, as a diagnostic names it.
    pub owner: String,
    pub span: Span,
}

#[derive(Clone, Copy)]
pub(super) enum ReferenceKind {
    Macro,
    Layer,
    Component,
    Region,
}

#[derive(Default)]
pub(super) struct ViaSpans {
    /// Each fixed shape’s layer, or the generated LAYERS triple.
    pub layers: Vec<Span>,
    /// The `VIARULE` name for a generated via.
    pub rule: Option<Span>,
}

#[derive(Default)]
pub(super) struct NetSpans {
    /// The layer of each wire of the net's routes, in order.
    pub layers: Vec<Span>,
    /// The name of each via reference of the net's routes, in order.
    pub vias: Vec<Span>,
}

fn effective_uses<'a>(nets: impl Iterator<Item = &'a Net>) -> HashMap<&'a str, Use> {
    nets.filter_map(|net| net.purpose.map(|purpose| (net.name.as_str(), purpose)))
        .collect()
}

struct Parser<'a> {
    tokens: Tokens<'a>,
    index: SourceIndex,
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

/// Refuse a status still waiting for the shapes of the port it would place,
/// unless it is `UNPLACED`, which has no coordinate to lose.
fn require_port_geometry(pending: Option<(Token<'_>, Placement)>) -> Result<()> {
    match pending {
        Some((key, placement)) if placement != Placement::Unplaced => {
            Err(key.span.error("pin placement requires port geometry"))
        }
        _ => Ok(()),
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
        self.index.units = Some(token.span);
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
        Orientation::from_keyword(token.text)
            .ok_or_else(|| token.span.error("expected N, S, W, E, FN, FS, FE or FW"))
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
        let mut repeat = None;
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
            let step = if self.tokens.eat("STEP") {
                Some((self.integer()?, self.integer()?))
            } else {
                None
            };
            repeat = Some(RowRepeat {
                count: (sites_x, sites_y),
                step,
            });
        }
        self.tokens.expect(";")?;
        Ok(Row {
            name: name.into(),
            site: site.into(),
            origin,
            orientation,
            repeat,
        })
    }

    fn axis(&mut self) -> Result<Axis> {
        let token = self.tokens.next();
        match token.text.to_ascii_uppercase().as_str() {
            "X" => Ok(Axis::X),
            "Y" => Ok(Axis::Y),
            _ => Err(token.span.error("expected X or Y")),
        }
    }

    fn tracks(&mut self) -> Result<Tracks> {
        let axis = self.axis()?;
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

    fn gcell_grid(&mut self) -> Result<GcellGrid> {
        let axis = self.axis()?;
        let start = self.integer()?;
        self.tokens.expect("DO")?;
        let count_token = self.tokens.next();
        let count = integer(count_token)?;
        if count <= 0 {
            return Err(count_token.span.error(WriteError::InvalidGcellGridCount));
        }
        self.tokens.expect("STEP")?;
        let step = self.integer()?;
        self.tokens.expect(";")?;
        Ok(GcellGrid {
            axis,
            start,
            count,
            step,
        })
    }

    /// Read `count ;`, one `-` entry per record up to `END section`, and
    /// check the declared count.
    fn entries<T>(
        &mut self,
        section: &str,
        noun: &str,
        mut entry: impl FnMut(&mut Self) -> Result<T>,
    ) -> Result<Vec<T>> {
        let token = self.tokens.next();
        let declared = integer(token)?;
        self.tokens.expect(";")?;
        let mut entries = Vec::new();
        loop {
            let key = self.tokens.next();
            match key.text {
                "-" => entries.push(entry(self)?),
                word if word.eq_ignore_ascii_case("END") => break,
                _ => return Err(key.span.error(format_args!("expected - or END {section}"))),
            }
        }
        self.tokens.expect(section)?;
        if declared != entries.len() as i64 {
            return Err(token.span.error(format_args!(
                "declared {declared} {noun}, found {}",
                entries.len()
            )));
        }
        Ok(entries)
    }

    fn components(&mut self) -> Result<Vec<Component>> {
        self.entries("COMPONENTS", "components", Self::component)
    }

    fn component(&mut self) -> Result<Component> {
        let name = self.tokens.name()?.text;
        let model = self.tokens.name()?;
        self.index.component_models.push(model.span);
        let owner = format!("component {name}");
        let mut placement = None;
        let mut options = ComponentOptions::default();
        while self.tokens.eat("+") {
            let key = self.tokens.next();
            match key.text.to_ascii_uppercase().as_str() {
                "PLACED" | "FIXED" | "COVER" | "UNPLACED" => {
                    let status = self.status(key)?;
                    set_once(&mut placement, key, status)?;
                }
                "EEQMASTER" => {
                    let master = self.reference(ReferenceKind::Macro, &owner)?;
                    set_once(&mut options.eeq_master, key, master)?;
                }
                "SOURCE" => {
                    let source = self.component_source()?;
                    set_once(&mut options.source, key, source)?;
                }
                "HALO" => {
                    let halo = Halo {
                        soft: self.tokens.eat("SOFT"),
                        left: self.integer()?,
                        bottom: self.integer()?,
                        right: self.integer()?,
                        top: self.integer()?,
                    };
                    set_once(&mut options.halo, key, halo)?;
                }
                "ROUTEHALO" => {
                    let route_halo = RouteHalo {
                        distance: self.integer()?,
                        min_layer: self.reference(ReferenceKind::Layer, &owner)?,
                        max_layer: self.reference(ReferenceKind::Layer, &owner)?,
                    };
                    set_once(&mut options.route_halo, key, route_halo)?;
                }
                "WEIGHT" => {
                    let weight = self.integer()?;
                    set_once(&mut options.weight, key, weight)?;
                }
                "REGION" => {
                    let region = self.reference(ReferenceKind::Region, &owner)?;
                    set_once(&mut options.region, key, region)?;
                }
                _ => {
                    return Err(key
                        .span
                        .error(format_args!("unsupported COMPONENTS option {:?}", key.text)))
                }
            }
        }
        self.tokens.expect(";")?;
        Ok(Component {
            name: name.into(),
            model: model.text.into(),
            placement: placement.unwrap_or(Placement::Unplaced),
            options,
        })
    }

    /// A name that `validate` looks up, recorded with its span.
    fn reference(&mut self, kind: ReferenceKind, owner: &str) -> Result<String> {
        let token = self.identifier("a name")?;
        self.index.references.push(Reference {
            kind,
            name: token.text.into(),
            owner: owner.into(),
            span: token.span,
        });
        Ok(token.text.into())
    }

    fn component_source(&mut self) -> Result<ComponentSource> {
        let token = self.tokens.next();
        match token.text.to_ascii_uppercase().as_str() {
            "NETLIST" => Ok(ComponentSource::Netlist),
            "DIST" => Ok(ComponentSource::Dist),
            "USER" => Ok(ComponentSource::User),
            "TIMING" => Ok(ComponentSource::Timing),
            _ => Err(token.span.error("expected NETLIST, DIST, USER or TIMING")),
        }
    }

    fn rect(&mut self) -> Result<[(Dbu, Dbu); 2]> {
        Ok([self.point()?, self.point()?])
    }

    fn region(&mut self) -> Result<Region> {
        let name = self.identifier("a region name")?.text;
        let mut rects = Vec::new();
        while self.tokens.peek().text == "(" {
            rects.push(self.rect()?);
        }
        if rects.is_empty() {
            return Err(self.tokens.peek().span.error("a region needs a rectangle"));
        }
        let mut kind = None;
        while self.tokens.eat("+") {
            let key = self.tokens.next();
            if !key.is_keyword("TYPE") {
                return Err(key
                    .span
                    .error(format_args!("unsupported REGIONS option {:?}", key.text)));
            }
            let value = self.tokens.next();
            let value = match value.text.to_ascii_uppercase().as_str() {
                "FENCE" => RegionKind::Fence,
                "GUIDE" => RegionKind::Guide,
                _ => return Err(value.span.error("expected FENCE or GUIDE")),
            };
            set_once(&mut kind, key, value)?;
        }
        self.tokens.expect(";")?;
        Ok(Region {
            name: name.into(),
            rects,
            kind,
        })
    }

    fn group(&mut self) -> Result<Group> {
        let name = self.identifier("a group name")?.text;
        let owner = format!("group {name}");
        let mut members = Vec::new();
        while !matches!(self.tokens.peek().text, "+" | ";" | "") {
            let token = self.identifier("a component name or pattern")?;
            if !is_pattern(token.text) {
                self.index.references.push(Reference {
                    kind: ReferenceKind::Component,
                    name: token.text.into(),
                    owner: owner.clone(),
                    span: token.span,
                });
            }
            members.push(token.text.into());
        }
        let mut region = None;
        while self.tokens.eat("+") {
            let key = self.tokens.next();
            if !key.is_keyword("REGION") {
                return Err(key
                    .span
                    .error(format_args!("unsupported GROUPS option {:?}", key.text)));
            }
            let value = self.reference(ReferenceKind::Region, &owner)?;
            set_once(&mut region, key, value)?;
        }
        self.tokens.expect(";")?;
        Ok(Group {
            name: name.into(),
            members,
            region,
        })
    }

    fn blockage(&mut self) -> Result<Blockage> {
        let kind = self.tokens.next();
        match kind.text.to_ascii_uppercase().as_str() {
            "LAYER" => self.layer_blockage().map(Blockage::Layer),
            "PLACEMENT" => self.placement_blockage().map(Blockage::Placement),
            _ => Err(kind.span.error("expected LAYER or PLACEMENT")),
        }
    }

    fn layer_blockage(&mut self) -> Result<LayerBlockage> {
        let layer = self.reference(ReferenceKind::Layer, "a blockage")?;
        let owner = format!("a blockage on {layer}");
        let (mut purpose, mut pushdown, mut except_pg_net) = (None, None, None);
        let (mut component, mut rule, mut mask) = (None, None, None);
        while self.tokens.eat("+") {
            let key = self.tokens.next();
            match key.text.to_ascii_uppercase().as_str() {
                "SLOTS" => set_once(&mut purpose, key, BlockagePurpose::Slots)?,
                "FILLS" => set_once(&mut purpose, key, BlockagePurpose::Fills)?,
                "PUSHDOWN" => set_once(&mut pushdown, key, true)?,
                "EXCEPTPGNET" => set_once(&mut except_pg_net, key, true)?,
                "COMPONENT" => {
                    let name = self.reference(ReferenceKind::Component, &owner)?;
                    set_once(&mut component, key, name)?;
                }
                "SPACING" => {
                    let spacing = PinRule::Spacing(self.integer()?);
                    set_once(&mut rule, key, spacing)?;
                }
                "DESIGNRULEWIDTH" => {
                    let width = PinRule::DesignRuleWidth(self.integer()?);
                    set_once(&mut rule, key, width)?;
                }
                "MASK" => {
                    let token = self.tokens.next();
                    let number = token
                        .text
                        .parse()
                        .ok()
                        .filter(|&number: &u32| number > 0)
                        .ok_or_else(|| token.span.error("expected a positive mask number"))?;
                    set_once(&mut mask, key, number)?;
                }
                _ => {
                    return Err(key.span.error(format_args!(
                        "unsupported LAYER blockage option {:?}",
                        key.text
                    )))
                }
            }
        }
        let mut shapes = Vec::new();
        loop {
            let keyword = self.tokens.next();
            match keyword.text.to_ascii_uppercase().as_str() {
                "RECT" => shapes.push(ViaGeometry::Rect(self.rect()?)),
                "POLYGON" => shapes.push(ViaGeometry::Polygon(self.polygon(keyword)?)),
                ";" if !shapes.is_empty() => break,
                ";" => {
                    return Err(keyword
                        .span
                        .error("a LAYER blockage needs a RECT or POLYGON"))
                }
                _ => return Err(keyword.span.error("expected RECT, POLYGON or ;")),
            }
        }
        Ok(LayerBlockage {
            layer,
            purpose,
            pushdown: pushdown.is_some(),
            except_pg_net: except_pg_net.is_some(),
            component,
            rule,
            mask,
            shapes,
        })
    }

    fn placement_blockage(&mut self) -> Result<PlacementBlockage> {
        let (mut limit, mut pushdown, mut component) = (None, None, None);
        while self.tokens.eat("+") {
            let key = self.tokens.next();
            match key.text.to_ascii_uppercase().as_str() {
                "SOFT" => set_once(&mut limit, key, PlacementLimit::Soft)?,
                "PARTIAL" => {
                    let token = self.tokens.next();
                    if density_fraction(token.text).is_none() {
                        return Err(token.span.error("expected a density from 0 to 100"));
                    }
                    set_once(&mut limit, key, PlacementLimit::Partial(token.text.into()))?;
                }
                "PUSHDOWN" => set_once(&mut pushdown, key, true)?,
                "COMPONENT" => {
                    let name = self.reference(ReferenceKind::Component, "a placement blockage")?;
                    set_once(&mut component, key, name)?;
                }
                _ => {
                    return Err(key.span.error(format_args!(
                        "unsupported PLACEMENT blockage option {:?}",
                        key.text
                    )))
                }
            }
        }
        let mut rects = Vec::new();
        loop {
            let keyword = self.tokens.next();
            match keyword.text.to_ascii_uppercase().as_str() {
                "RECT" => rects.push(self.rect()?),
                ";" if !rects.is_empty() => break,
                ";" => return Err(keyword.span.error("a PLACEMENT blockage needs a RECT")),
                _ => return Err(keyword.span.error("expected RECT or ;")),
            }
        }
        Ok(PlacementBlockage {
            limit,
            pushdown: pushdown.is_some(),
            component,
            rects,
        })
    }

    fn non_default_rule(&mut self) -> Result<NonDefaultRule> {
        let mut rule = NonDefaultRule {
            name: self.identifier("a rule name")?.text.into(),
            ..NonDefaultRule::default()
        };
        while self.tokens.eat("+") {
            let key = self.tokens.next();
            match key.text.to_ascii_uppercase().as_str() {
                "HARDSPACING" => rule.hard_spacing = true,
                "LAYER" => {
                    let layer = self.identifier("a layer name")?.text;
                    self.tokens.expect("WIDTH")?;
                    let width = self.integer()?;
                    let (mut diag_width, mut spacing, mut wire_extension) = (None, None, None);
                    loop {
                        let word = self.tokens.peek();
                        let field = match word.text.to_ascii_uppercase().as_str() {
                            "DIAGWIDTH" => &mut diag_width,
                            "SPACING" => &mut spacing,
                            "WIREEXT" => &mut wire_extension,
                            _ => break,
                        };
                        self.tokens.next();
                        set_once(field, word, self.integer()?)?;
                    }
                    rule.layers.push(RuleLayer {
                        layer: layer.into(),
                        width,
                        diag_width,
                        spacing,
                        wire_extension,
                    });
                }
                "VIA" => rule.vias.push(self.identifier("a via name")?.text.into()),
                "VIARULE" => rule
                    .via_rules
                    .push(self.identifier("a via rule name")?.text.into()),
                "MINCUTS" => {
                    let layer = self.identifier("a cut layer name")?.text.into();
                    rule.min_cuts.push((layer, self.integer()?));
                }
                _ => {
                    return Err(key.span.error(format_args!(
                        "unsupported NONDEFAULTRULES option {:?}",
                        key.text
                    )))
                }
            }
        }
        self.tokens.expect(";")?;
        Ok(rule)
    }

    /// A `PLACED`, `FIXED`, `COVER` or `UNPLACED` keyword and its position.
    fn status(&mut self, key: Token<'_>) -> Result<Placement> {
        match key.text.to_ascii_uppercase().as_str() {
            "PLACED" => Ok(Placement::Placed(self.position()?)),
            "FIXED" => Ok(Placement::Fixed(self.position()?)),
            "COVER" => Ok(Placement::Cover(self.position()?)),
            "UNPLACED" => Ok(Placement::Unplaced),
            _ => Err(key.span.error("expected PLACED, FIXED, COVER or UNPLACED")),
        }
    }

    /// An identifier, which a lone parenthesis never is.
    fn identifier(&mut self, expected: &str) -> Result<Token<'a>> {
        let token = self.tokens.name()?;
        match token.text {
            "(" | ")" => Err(token.span.error(format_args!("expected {expected}"))),
            _ => Ok(token),
        }
    }

    fn pin(&mut self) -> Result<Pin> {
        let name = self.identifier("a pin name")?.text;
        self.tokens.expect("+")?;
        self.tokens.expect("NET")?;
        let net = self.identifier("a net name")?.text;
        let (mut special, mut direction, mut purpose) = (None, None, None);
        let mut ports: Vec<Port> = Vec::new();
        let mut placement_seen = false;
        let mut pending_status: Option<(Token<'a>, Placement)> = None;
        loop {
            let key = if self.tokens.eat("+") {
                self.tokens.next()
            } else if matches!(
                self.tokens.peek().text.to_ascii_uppercase().as_str(),
                "PLACED" | "COVER" | "FIXED" | "UNPLACED"
            ) {
                // Also accept a status without a leading "+".
                self.tokens.next()
            } else {
                break;
            };
            match key.text.to_ascii_uppercase().as_str() {
                "SPECIAL" => set_once(&mut special, key, true)?,
                "DIRECTION" => set_once(&mut direction, key, self.pin_direction()?)?,
                "USE" => set_once(&mut purpose, key, self.use_value()?)?,
                "PORT" => {
                    require_port_geometry(pending_status.take())?;
                    ports.push(Port {
                        shapes: Vec::new(),
                        placement: Placement::Unplaced,
                    });
                    placement_seen = false;
                }
                "LAYER" | "POLYGON" => {
                    let shape = self.pin_shape(key)?;
                    match ports.last_mut() {
                        Some(port) => port.shapes.push(shape),
                        None => ports.push(Port {
                            shapes: vec![shape],
                            placement: pending_status
                                .take()
                                .map_or(Placement::Unplaced, |(_, placement)| placement),
                        }),
                    }
                }
                "PLACED" | "COVER" | "FIXED" | "UNPLACED" => {
                    let placement = self.status(key)?;
                    if placement_seen {
                        return Err(key.span.error(format_args!("duplicate {}", key.text)));
                    }
                    placement_seen = true;
                    match ports.last_mut() {
                        Some(port) if !port.shapes.is_empty() => port.placement = placement,
                        Some(_) => require_port_geometry(Some((key, placement)))?,
                        None => pending_status = Some((key, placement)),
                    }
                }
                _ => {
                    return Err(key
                        .span
                        .error(format_args!("unsupported PINS option {:?}", key.text)))
                }
            }
        }
        self.tokens.expect(";")?;
        require_port_geometry(pending_status)?;
        ports.retain(|port| !port.shapes.is_empty());
        Ok(Pin {
            name: name.into(),
            net: net.into(),
            special: special.unwrap_or(false),
            direction,
            purpose,
            ports,
        })
    }

    fn pin_direction(&mut self) -> Result<PinDirection> {
        let token = self.tokens.next();
        match token.text.to_ascii_uppercase().as_str() {
            "INPUT" => Ok(PinDirection::Input),
            "OUTPUT" => Ok(PinDirection::Output),
            "INOUT" => Ok(PinDirection::Inout),
            "FEEDTHRU" => Ok(PinDirection::Feedthru),
            _ => Err(token
                .span
                .error("expected INPUT, OUTPUT, INOUT or FEEDTHRU")),
        }
    }

    fn use_value(&mut self) -> Result<Use> {
        let token = self.tokens.next();
        match token.text.to_ascii_uppercase().as_str() {
            "SIGNAL" => Ok(Use::Signal),
            "ANALOG" => Ok(Use::Analog),
            "POWER" => Ok(Use::Power),
            "GROUND" => Ok(Use::Ground),
            "CLOCK" => Ok(Use::Clock),
            "TIEOFF" => Ok(Use::Tieoff),
            "RESET" => Ok(Use::Reset),
            "SCAN" => Ok(Use::Scan),
            _ => Err(token
                .span
                .error("expected SIGNAL, ANALOG, POWER, GROUND, CLOCK, TIEOFF, RESET or SCAN")),
        }
    }

    fn pin_shape(&mut self, keyword: Token<'_>) -> Result<PinShape> {
        let layer = self.identifier("a layer name")?.text;
        let key = self.tokens.peek();
        let rule = match key.text.to_ascii_uppercase().as_str() {
            "SPACING" => {
                self.tokens.next();
                Some(PinRule::Spacing(self.integer()?))
            }
            "DESIGNRULEWIDTH" => {
                self.tokens.next();
                Some(PinRule::DesignRuleWidth(self.integer()?))
            }
            _ => None,
        };
        if keyword.text.eq_ignore_ascii_case("POLYGON") {
            Ok(PinShape::Polygon {
                layer: layer.into(),
                rule,
                points: self.polygon(keyword)?,
            })
        } else {
            Ok(PinShape::Rect {
                layer: layer.into(),
                rule,
                corners: [self.point()?, self.point()?],
            })
        }
    }

    /// The points of a `POLYGON` with horizontal, vertical or 45-degree edges.
    fn polygon(&mut self, keyword: Token<'_>) -> Result<Vec<(Dbu, Dbu)>> {
        let mut points = Vec::new();
        let mut point_starts = Vec::new();
        while points.len() < 3 || self.tokens.peek().text == "(" {
            point_starts.push(self.tokens.peek().span);
            points.push(self.polygon_point(points.last().copied())?);
        }
        validate_pin_polygon(&points).map_err(|error| {
            let span = match error {
                WriteError::InvalidPolygonEdge { point } => point_starts[point % points.len()],
                _ => keyword.span,
            };
            span.error(error)
        })?;
        Ok(points)
    }

    fn polygon_point(&mut self, previous: Option<(Dbu, Dbu)>) -> Result<(Dbu, Dbu)> {
        self.tokens.expect("(")?;
        let x = point_coordinate(self.tokens.next(), previous.map(|p| p.0))?;
        let y = point_coordinate(self.tokens.next(), previous.map(|p| p.1))?;
        self.tokens.expect(")")?;
        Ok((x, y))
    }

    fn net(&mut self, section: &str) -> Result<Net> {
        let name = self.identifier("a net name")?.text;
        let mut connections = Vec::new();
        let mut purpose = None;
        let mut non_default_rule = None;
        let mut routes = Vec::new();
        let mut spans = NetSpans::default();
        loop {
            if self.tokens.peek().text == "(" {
                connections.push(self.connection()?);
            } else if self.tokens.eat("+") {
                let key = self.tokens.next();
                match key.text.to_ascii_uppercase().as_str() {
                    "USE" => set_once(&mut purpose, key, self.use_value()?)?,
                    "NONDEFAULTRULE" if section == "NETS" => set_once(
                        &mut non_default_rule,
                        key,
                        self.identifier("a rule name")?.text.into(),
                    )?,
                    keyword @ ("ROUTED" | "FIXED" | "COVER") => {
                        routes.push(self.route(section, keyword, &mut spans)?)
                    }
                    _ => {
                        return Err(key
                            .span
                            .error(format_args!("unsupported {section} option {:?}", key.text)))
                    }
                }
            } else {
                break;
            }
        }
        self.tokens.expect(";")?;
        self.index.nets[usize::from(section == "SPECIALNETS")].push(spans);
        Ok(Net {
            name: name.into(),
            connections,
            purpose,
            non_default_rule,
            routes,
        })
    }

    /// The wires of one `+ ROUTED`, `+ FIXED` or `+ COVER` group, in path
    /// order and joined by `NEW`. Only a special net wire has a width.
    fn route(&mut self, section: &str, keyword: &str, spans: &mut NetSpans) -> Result<Route> {
        let status = match keyword {
            "ROUTED" => RouteStatus::Routed,
            "FIXED" => RouteStatus::Fixed,
            _ => RouteStatus::Cover,
        };
        let mut segments = Vec::new();
        let mut previous = None;
        loop {
            let layer = self.identifier("a routing layer name")?;
            spans.layers.push(layer.span);
            let key = self.tokens.peek();
            let width = if is_integer(key.text) {
                self.tokens.next();
                let width = integer(key)?;
                if section != "SPECIALNETS" {
                    return Err(key.span.error("a regular net wire has no width"));
                }
                Some(width)
            } else {
                None
            };
            let (mut taper, mut shape) = (None, None);
            let key = self.tokens.peek();
            match key.text.to_ascii_uppercase().as_str() {
                "(" => {}
                "+" if section == "SPECIALNETS" => {
                    self.tokens.next();
                    self.tokens.expect("SHAPE")?;
                    shape = Some(self.identifier("a wire shape")?.text.into());
                }
                "TAPER" if section == "NETS" => {
                    self.tokens.next();
                    taper = Some(Taper::Default);
                }
                "TAPERRULE" if section == "NETS" => {
                    self.tokens.next();
                    let rule = self.identifier("a rule name")?.text;
                    taper = Some(Taper::Rule(rule.into()));
                }
                "TAPER" | "TAPERRULE" | "TAPERULE" | "STYLE" | "MASK" | "RECT" => {
                    return Err(unsupported_wiring(section, key));
                }
                _ => return Err(key.span.error("expected a routing point or a wire width")),
            }
            let mut points = Vec::new();
            loop {
                let (location, extension) = self.route_point(previous)?;
                previous = Some(location);
                let mut vias = Vec::new();
                let mut patches = Vec::new();
                while !matches!(self.tokens.peek().text, "(" | ";" | "+")
                    && !self.tokens.peek().text.eq_ignore_ascii_case("NEW")
                {
                    let via = self.identifier("a via name")?;
                    match via.text.to_ascii_uppercase().as_str() {
                        "RECT" if section == "NETS" => {
                            self.tokens.expect("(")?;
                            patches.push([
                                self.integer()?,
                                self.integer()?,
                                self.integer()?,
                                self.integer()?,
                            ]);
                            self.tokens.expect(")")?;
                        }
                        "MASK" | "RECT" | "TAPER" | "TAPERRULE" | "TAPERULE" | "STYLE" | "VIA"
                        | "VIRTUAL" => {
                            return Err(unsupported_wiring(section, via));
                        }
                        _ if !patches.is_empty() => {
                            return Err(via.span.error("a via after a RECT patch is unsupported"));
                        }
                        _ => {
                            spans.vias.push(via.span);
                            vias.push(ViaReference {
                                name: via.text.into(),
                                orientation: self.optional_orientation()?,
                            });
                        }
                    }
                }
                points.push(RoutePoint {
                    location,
                    extension,
                    vias,
                    patches,
                });
                if self.tokens.peek().text != "(" {
                    break;
                }
            }
            segments.push(RouteSegment {
                layer: layer.text.into(),
                width,
                taper,
                shape,
                points,
            });
            if !self.tokens.eat("NEW") {
                break;
            }
            if matches!(self.tokens.peek().text, ";" | "+") {
                return Err(self
                    .tokens
                    .peek()
                    .span
                    .error("NEW needs a layer and a point"));
            }
        }
        Ok(Route { status, segments })
    }

    /// `( x y [ext] )`, where a `*` repeats the previous coordinate.
    fn route_point(&mut self, previous: Option<(Dbu, Dbu)>) -> Result<((Dbu, Dbu), Option<Dbu>)> {
        self.tokens.expect("(")?;
        let x = point_coordinate(self.tokens.next(), previous.map(|point| point.0))?;
        let y = point_coordinate(self.tokens.next(), previous.map(|point| point.1))?;
        let extension = if is_integer(self.tokens.peek().text) {
            Some(self.integer()?)
        } else {
            None
        };
        self.tokens.expect(")")?;
        Ok(((x, y), extension))
    }

    fn optional_orientation(&mut self) -> Result<Option<Orientation>> {
        if Orientation::from_keyword(self.tokens.peek().text).is_some() {
            Ok(Some(self.orientation()?))
        } else {
            Ok(None)
        }
    }

    /// DEF 5.8 “Vias”: either explicit shapes or a generated via rule.
    fn via(&mut self) -> Result<Via> {
        let name = self.identifier("a via name")?.text.into();
        let mut spans = ViaSpans::default();
        if self.tokens.peek().text == ";" {
            return Err(self
                .tokens
                .peek()
                .span
                .error("a via needs geometry or a VIARULE"));
        }
        self.tokens.expect("+")?;
        let definition = if self.tokens.eat("VIARULE") {
            ViaDefinition::Generated(Box::new(self.generated_via(&mut spans)?))
        } else {
            let mut shapes = Vec::new();
            loop {
                let keyword = self.tokens.next();
                let polygon = match keyword.text.to_ascii_uppercase().as_str() {
                    "RECT" => false,
                    "POLYGON" => true,
                    _ => {
                        return Err(keyword
                            .span
                            .error("expected RECT or POLYGON for a fixed via"))
                    }
                };
                let layer = self.identifier("a via layer name")?;
                spans.layers.push(layer.span);
                let geometry = if polygon {
                    let mut points = Vec::new();
                    while self.tokens.peek().text == "(" {
                        points.push(self.polygon_point(points.last().copied())?);
                    }
                    if points.len() < 3 {
                        return Err(keyword
                            .span
                            .error("a via POLYGON needs at least three points"));
                    }
                    ViaGeometry::Polygon(points)
                } else {
                    ViaGeometry::Rect([self.point()?, self.point()?])
                };
                shapes.push(ViaShape {
                    layer: layer.text.into(),
                    geometry,
                });
                if !self.tokens.eat("+") {
                    break;
                }
            }
            ViaDefinition::Fixed(shapes)
        };
        self.tokens.expect(";")?;
        self.index.vias.push(spans);
        Ok(Via { name, definition })
    }

    fn integer_pair(&mut self) -> Result<(Dbu, Dbu)> {
        Ok((self.integer()?, self.integer()?))
    }

    fn positive_count(&mut self) -> Result<i64> {
        let token = self.tokens.next();
        let n = integer(token)?;
        if n <= 0 {
            return Err(token.span.error(WriteError::InvalidViaArray));
        }
        Ok(n)
    }

    fn generated_via(&mut self, spans: &mut ViaSpans) -> Result<GeneratedVia> {
        let rule = self.identifier("a via rule name")?;
        spans.rule = Some(rule.span);
        let (mut cut_size, mut layers, mut cut_spacing, mut enclosure) = (None, None, None, None);
        let (mut row_col, mut origin, mut offset, mut pattern) = (None, None, None, None);
        while self.tokens.eat("+") {
            let key = self.tokens.next();
            match key.text.to_ascii_uppercase().as_str() {
                "CUTSIZE" => set_once(&mut cut_size, key, self.integer_pair()?)?,
                "LAYERS" => {
                    let bottom = self.identifier("a routing layer name")?;
                    let cut = self.identifier("a cut layer name")?;
                    let top = self.identifier("a routing layer name")?;
                    set_once(
                        &mut layers,
                        key,
                        [bottom.text.into(), cut.text.into(), top.text.into()],
                    )?;
                    spans.layers.extend([bottom.span, cut.span, top.span]);
                }
                "CUTSPACING" => set_once(&mut cut_spacing, key, self.integer_pair()?)?,
                "ENCLOSURE" => set_once(
                    &mut enclosure,
                    key,
                    [self.integer_pair()?, self.integer_pair()?],
                )?,
                "ROWCOL" => {
                    let rows = self.positive_count()?;
                    let columns = self.positive_count()?;
                    set_once(&mut row_col, key, (rows, columns))?;
                }
                "ORIGIN" => set_once(&mut origin, key, self.integer_pair()?)?,
                "OFFSET" => set_once(
                    &mut offset,
                    key,
                    [self.integer_pair()?, self.integer_pair()?],
                )?,
                "PATTERN" => set_once(
                    &mut pattern,
                    key,
                    self.identifier("a cut pattern")?.text.into(),
                )?,
                _ => {
                    return Err(key
                        .span
                        .error(format_args!("unsupported VIARULE option {:?}", key.text)))
                }
            }
        }
        let missing = |name| {
            self.tokens
                .peek()
                .span
                .error(format_args!("VIARULE requires {name}"))
        };
        Ok(GeneratedVia {
            rule: rule.text.into(),
            cut_size: cut_size.ok_or_else(|| missing("CUTSIZE"))?,
            layers: layers.ok_or_else(|| missing("LAYERS"))?,
            cut_spacing: cut_spacing.ok_or_else(|| missing("CUTSPACING"))?,
            enclosure: enclosure.ok_or_else(|| missing("ENCLOSURE"))?,
            row_col,
            origin,
            offset,
            pattern,
        })
    }

    /// `( compName pinName )` or `( PIN pinName )`.
    fn connection(&mut self) -> Result<Connection> {
        self.tokens.expect("(")?;
        let first = self.identifier("a component name or PIN")?;
        let connection = if first.text.eq_ignore_ascii_case("PIN") {
            Connection::Pin(self.identifier("a top-level pin name")?.text.into())
        } else {
            Connection::Component {
                component: first.text.into(),
                pin: self.identifier("a pin name")?.text.into(),
            }
        };
        self.tokens.expect(")")?;
        Ok(connection)
    }
}

fn point_coordinate(token: Token<'_>, previous: Option<Dbu>) -> Result<Dbu> {
    if token.text == "*" {
        previous.ok_or_else(|| {
            token
                .span
                .error("a repeated coordinate needs a previous point")
        })
    } else {
        integer(token)
    }
}

fn is_integer(text: &str) -> bool {
    let digits = text.strip_prefix(['-', '+']).unwrap_or(text);
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
}

fn unsupported_wiring(section: &str, key: Token<'_>) -> Diagnostic {
    key.span.error(format_args!(
        "unsupported {section} wiring option {:?}",
        key.text
    ))
}
