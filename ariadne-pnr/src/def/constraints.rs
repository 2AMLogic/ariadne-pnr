//! Component options and the `BLOCKAGES`, `REGIONS` and `GROUPS` records of
//! the *LEF/DEF 5.8 Language Reference*, “DEF Syntax”, and the resolution
//! of group membership.
use super::{Component, Design, PinRule, ViaGeometry, WriteError};
use crate::geometry::Dbu;
use std::collections::{HashMap, HashSet};

/// The options of a `COMPONENTS` entry besides its placement (“Components”).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ComponentOptions {
    /// `+ EEQMASTER`: the macro this one is electrically equivalent to.
    pub eeq_master: Option<String>,
    /// `+ SOURCE`.
    pub source: Option<ComponentSource>,
    /// `+ HALO`: a placement keep-out around the component.
    pub halo: Option<Halo>,
    /// `+ ROUTEHALO`: a routing keep-out around the component.
    pub route_halo: Option<RouteHalo>,
    /// `+ WEIGHT`.
    pub weight: Option<i64>,
    /// `+ REGION`: the `REGIONS` entry the component belongs in.
    pub region: Option<String>,
}

/// The value of a component's `+ SOURCE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComponentSource {
    Netlist,
    Dist,
    User,
    Timing,
}

impl ComponentSource {
    /// The uppercase keyword of `SOURCE`.
    pub(crate) fn keyword(self) -> &'static str {
        match self {
            Self::Netlist => "NETLIST",
            Self::Dist => "DIST",
            Self::User => "USER",
            Self::Timing => "TIMING",
        }
    }
}

/// `+ HALO [SOFT] left bottom right top`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Halo {
    pub soft: bool,
    pub left: Dbu,
    pub bottom: Dbu,
    pub right: Dbu,
    pub top: Dbu,
}

/// `+ ROUTEHALO haloDist minLayer maxLayer`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteHalo {
    pub distance: Dbu,
    pub min_layer: String,
    pub max_layer: String,
}

/// A `BLOCKAGES` entry (“Blockages”).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Blockage {
    Layer(LayerBlockage),
    Placement(PlacementBlockage),
}

/// The geometry of a layer blockage: a rectangle or a polygon.
pub type BlockageShape = ViaGeometry;

/// `- LAYER layerName`: a keep-out on one layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayerBlockage {
    pub layer: String,
    /// `+ SLOTS` or `+ FILLS`.
    pub purpose: Option<BlockagePurpose>,
    pub pushdown: bool,
    pub except_pg_net: bool,
    pub component: Option<String>,
    /// `+ SPACING` or `+ DESIGNRULEWIDTH`.
    pub rule: Option<PinRule>,
    pub mask: Option<u32>,
    /// At least one, in declaration order.
    pub shapes: Vec<BlockageShape>,
}

/// What a layer blockage keeps out, when it is not routing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockagePurpose {
    Slots,
    Fills,
}

/// `- PLACEMENT`: an area to keep cells out of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlacementBlockage {
    /// `+ SOFT` or `+ PARTIAL`. A hard blockage has neither.
    pub limit: Option<PlacementLimit>,
    pub pushdown: bool,
    pub component: Option<String>,
    /// At least one pair of opposite corners, in declaration order.
    pub rects: Vec<[(Dbu, Dbu); 2]>,
}

/// How a placement blockage that is not hard limits placement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlacementLimit {
    Soft,
    /// `+ PARTIAL maxDensity`: a percentage from 0 to 100, spelled as in the
    /// file.
    Partial(String),
}

/// A DEF percentage as a fraction of one, for exact square-DBU budgets.
pub(crate) fn density_fraction(text: &str) -> Option<dashu_ratio::RBig> {
    use dashu_ratio::RBig;

    let (negative, unsigned) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    let (mantissa, exponent) = match unsigned.split_once(['e', 'E']) {
        Some((mantissa, exponent)) => {
            let digits = exponent.strip_prefix(['-', '+']).unwrap_or(exponent);
            if digits.is_empty() || !digits.bytes().all(|digit| digit.is_ascii_digit()) {
                return None;
            }
            let exponent = exponent.parse::<i128>().unwrap_or_else(|_| {
                if exponent.starts_with('-') {
                    i128::MIN
                } else {
                    i128::MAX
                }
            });
            (mantissa, exponent)
        }
        None => (unsigned, 0),
    };
    let (whole, fractional) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    if whole.is_empty() && fractional.is_empty() {
        return None;
    }
    if !whole
        .bytes()
        .chain(fractional.bytes())
        .all(|digit| digit.is_ascii_digit())
    {
        return None;
    }
    let digits = format!("{whole}{fractional}");
    let digits = digits.trim_start_matches('0');
    if digits.is_empty() {
        return Some(RBig::ZERO);
    }
    let order = exponent
        .saturating_sub(fractional.len() as i128)
        .saturating_add(digits.len() as i128);
    if negative || order > 3 {
        return None;
    }
    // Smaller values round to zero both in binary64 and in any signed
    // 128-bit area budget, even before division by 100.
    if order <= -324 {
        return Some(RBig::ZERO);
    }
    let digits = digits.trim_end_matches('0');
    let scale = order - digits.len() as i128 - 2;
    let fraction = RBig::from_str_decimal(&format!("{digits}e{scale}")).ok()?;
    (fraction <= RBig::from(1)).then_some(fraction)
}

/// A `REGIONS` entry (“Regions”).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Region {
    pub name: String,
    /// At least one pair of opposite corners.
    pub rects: Vec<[(Dbu, Dbu); 2]>,
    /// `+ TYPE`.
    pub kind: Option<RegionKind>,
}

/// The value of a region's `+ TYPE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegionKind {
    Fence,
    Guide,
}

/// A `GROUPS` entry (“Groups”).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub name: String,
    /// Component names, or patterns that hold `*` or `%`.
    pub members: Vec<String>,
    /// `+ REGION`.
    pub region: Option<String>,
}

/// Whether a group member is a pattern rather than one component's name.
pub(crate) fn is_pattern(member: &str) -> bool {
    member.contains(['*', '%'])
}

/// Whether `name` matches the member `pattern`. Beside its literal
/// characters, a pattern may hold `*`, which stands for any sequence of
/// characters, including none, and `%`, which stands for any single
/// character. A member without either matches the component of exactly that
/// name.
pub fn matches(pattern: &str, name: &str) -> bool {
    // Greedy matching with the most recent `*` saved as the pattern
    // position after it and the name position it would resume from.
    let pattern: Vec<char> = pattern.chars().collect();
    let name: Vec<char> = name.chars().collect();
    let (mut p, mut n) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while n < name.len() {
        if p < pattern.len() && pattern[p] == '*' {
            star = Some((p + 1, n));
            p += 1;
        } else if p < pattern.len() && (pattern[p] == '%' || pattern[p] == name[n]) {
            p += 1;
            n += 1;
        } else if let Some((resume, from)) = star {
            star = Some((resume, from + 1));
            p = resume;
            n = from + 1;
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|&c| c == '*')
}

/// A `GROUPS` entry without a `REGION` and the components it names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Members<'a> {
    pub group: &'a Group,
    /// Each named component once, in the order the group names it: a literal
    /// member names the components of that name and a pattern every
    /// component whose name matches, both in `COMPONENTS` order. A member
    /// that names nothing contributes nothing.
    pub components: Vec<&'a Component>,
}

/// How a region confines its members and the other cells: the meaning of
/// `+ TYPE`, with the reference's reading of a region without one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegionType {
    /// `+ TYPE FENCE`: every member lies inside the region and no other
    /// movable cell overlaps it.
    Fence,
    /// No `+ TYPE`: every member lies inside the region, and other cells
    /// may enter it.
    Inclusive,
    /// `+ TYPE GUIDE`: members are drawn to the region, and nothing is
    /// required of them.
    Guide,
}

impl RegionType {
    /// The spelling in reports.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Fence => "fence",
            Self::Inclusive => "inclusive",
            Self::Guide => "guide",
        }
    }
}

impl Region {
    /// How the region confines, per its `+ TYPE` and the reference's
    /// reading of a region without one: inclusive.
    pub fn region_type(&self) -> RegionType {
        match self.kind {
            Some(RegionKind::Fence) => RegionType::Fence,
            Some(RegionKind::Guide) => RegionType::Guide,
            None => RegionType::Inclusive,
        }
    }
}

/// Which components belong to which region, from both membership sources.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegionMembership {
    /// Per `REGIONS` entry, the indices in `COMPONENTS` of its members, in
    /// increasing order.
    pub members: Vec<Vec<usize>>,
    /// Per component, the index of its region.
    pub region_of: Vec<Option<usize>>,
}

/// Why a design's region membership does not resolve.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegionError {
    /// A component's or a group's `REGION` names no `REGIONS` entry.
    UnknownRegion { owner: String, region: String },
    /// A component is assigned to two different regions, outright or
    /// through a group; the regions are named in the order met.
    ConflictingMembership {
        component: String,
        first: String,
        second: String,
    },
}

impl std::fmt::Display for RegionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownRegion { owner, region } => {
                write!(f, "{owner} uses unknown region {region}")
            }
            Self::ConflictingMembership {
                component,
                first,
                second,
            } => write!(
                f,
                "component {component} is assigned to regions {first} and {second}"
            ),
        }
    }
}

impl std::error::Error for RegionError {}

impl Design {
    /// The members of `group` as [`Members::components`] describes them.
    fn group_components<'a>(
        &'a self,
        group: &'a Group,
        literal: &[&'a Component],
    ) -> Vec<&'a Component> {
        let mut components = Vec::new();
        let mut seen: HashSet<&'a str> = HashSet::new();
        let mut push = |component: &'a Component| {
            if seen.insert(component.name.as_str()) {
                components.push(component);
            }
        };
        for member in &group.members {
            if is_pattern(member) {
                for component in &self.components {
                    if matches(member, &component.name) {
                        push(component);
                    }
                }
            } else {
                // Every component of that name, in declaration order.
                let first = literal.partition_point(|c| c.name.as_str() < member.as_str());
                for component in literal[first..].iter().take_while(|c| c.name == *member) {
                    push(component);
                }
            }
        }
        components
    }

    /// Every group without a `REGION`, in `GROUPS` order, with its members
    /// as [`Members::components`] describes them. A component that a group
    /// names more than once, outright and through a pattern, is one member.
    pub fn unbound_groups<'a>(&'a self) -> Vec<Members<'a>> {
        // Stable, so that components of one name keep their declaration order.
        let mut literal: Vec<&Component> = self.components.iter().collect();
        literal.sort_by(|a, b| a.name.cmp(&b.name));
        self.groups
            .iter()
            .filter(|group| group.region.is_none())
            .map(|group| Members {
                components: self.group_components(group, &literal),
                group,
            })
            .collect()
    }

    /// The first declaration of each region name, as used by membership.
    pub(crate) fn region_indices(&self) -> HashMap<&str, usize> {
        let mut declared = HashMap::with_capacity(self.regions.len());
        for (index, region) in self.regions.iter().enumerate() {
            declared.entry(region.name.as_str()).or_insert(index);
        }
        declared
    }

    /// Which components belong to which region, from the `+ REGION` of a
    /// component and from that of every group that names it, outright or
    /// through a pattern, with the membership of [`Self::unbound_groups`].
    /// A region of a name declared twice is the first one. A component
    /// assigned to two regions is [`RegionError::ConflictingMembership`],
    /// the first in `COMPONENTS` order, then `GROUPS` order.
    pub fn region_membership(&self) -> Result<RegionMembership, RegionError> {
        let declared = self.region_indices();
        let mut members = vec![Vec::new(); self.regions.len()];
        let mut region_of = vec![None; self.components.len()];
        let assign = |component: usize,
                      index: usize,
                      region_of: &mut [Option<usize>],
                      members: &mut [Vec<usize>]|
         -> Result<(), RegionError> {
            match region_of[component] {
                Some(first) if first != index => {
                    return Err(RegionError::ConflictingMembership {
                        component: self.components[component].name.clone(),
                        first: self.regions[first].name.clone(),
                        second: self.regions[index].name.clone(),
                    });
                }
                Some(_) => {}
                None => {
                    region_of[component] = Some(index);
                    members[index].push(component);
                }
            }
            Ok(())
        };
        for (component, entry) in self.components.iter().enumerate() {
            if let Some(region) = &entry.options.region {
                let index = declared.get(region.as_str()).copied().ok_or_else(|| {
                    RegionError::UnknownRegion {
                        owner: format!("component {}", entry.name),
                        region: region.clone(),
                    }
                })?;
                assign(component, index, &mut region_of, &mut members)?;
            }
        }
        // Components by name, in declaration order, for the literal members.
        let mut literal: Vec<(&str, usize)> = self
            .components
            .iter()
            .enumerate()
            .map(|(index, c)| (c.name.as_str(), index))
            .collect();
        literal.sort_by(|a, b| a.0.cmp(b.0));
        for group in &self.groups {
            let Some(region) = &group.region else {
                continue;
            };
            let index = declared.get(region.as_str()).copied().ok_or_else(|| {
                RegionError::UnknownRegion {
                    owner: format!("group {}", group.name),
                    region: region.clone(),
                }
            })?;
            for member in &group.members {
                if is_pattern(member) {
                    for (component, entry) in self.components.iter().enumerate() {
                        if matches(member, &entry.name) {
                            assign(component, index, &mut region_of, &mut members)?;
                        }
                    }
                } else {
                    let first = literal.partition_point(|(name, _)| *name < member.as_str());
                    for (_, component) in literal[first..]
                        .iter()
                        .take_while(|(name, _)| *name == member.as_str())
                    {
                        assign(*component, index, &mut region_of, &mut members)?;
                    }
                }
            }
        }
        for members in &mut members {
            members.sort_unstable();
        }
        Ok(RegionMembership { members, region_of })
    }
}

impl Blockage {
    pub(super) fn validate(&self) -> Result<(), WriteError> {
        match self {
            Self::Layer(blockage) => blockage.validate_geometry(),
            Self::Placement(blockage) => {
                if blockage.rects.is_empty() {
                    return Err(WriteError::EmptyBlockage);
                }
                if let Some(PlacementLimit::Partial(text)) = &blockage.limit {
                    density_fraction(text).ok_or(WriteError::InvalidDensity)?;
                }
                Ok(())
            }
        }
    }
}

impl LayerBlockage {
    pub(crate) fn validate_geometry(&self) -> Result<(), WriteError> {
        if self.shapes.is_empty() {
            return Err(WriteError::EmptyBlockage);
        }
        for shape in &self.shapes {
            if let ViaGeometry::Polygon(points) = shape {
                super::validate_polygon(points)?;
            }
        }
        self.rule.as_ref().map_or(Ok(()), PinRule::validate)
    }
}
