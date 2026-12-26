//! The problem in exact geometry: the grid, the blocks and their choices,
//! the pre-existing obstacles, the net endpoints and the objective. The
//! documentation of [`super`] states the model and its sources.

use super::{
    Axis, FloorplanError, Infeasible, InputError, Margins, Request, Shape, Strap, Straps, Weights,
    MAX_BLOCKS,
};
use crate::def::{
    self, Blockage, Connection, Design, DieArea, Group, Halo, Orientation, Placement,
    PlacementLimit, Position, Region, RegionKind,
};
use crate::def::{is_pattern, matches};
use crate::geometry::DbuScale;
use crate::lef::{Symmetry, Technology};
use crate::legalize::{self, LegalizeError, RowCapacity, Site, HORIZONTAL, ORIENTATION_MASKS};
use crate::metrics::geometry::{footprint, MacroGeometry, Scale};
use crate::metrics::{is_rectangle, pin_bounds, Code, Envelope};
use std::collections::{HashMap, HashSet};

/// A half-open rectangle in DEF database units, computed in 128 bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Rect {
    pub x0: i128,
    pub y0: i128,
    pub x1: i128,
    pub y1: i128,
}

impl Rect {
    pub fn new(x0: i128, y0: i128, x1: i128, y1: i128) -> Self {
        Self { x0, y0, x1, y1 }
    }

    /// The rectangle of two opposite corners, whichever comes first.
    pub fn of_corners([(ax, ay), (bx, by)]: [(i64, i64); 2]) -> Self {
        Self::new(
            i128::from(ax.min(bx)),
            i128::from(ay.min(by)),
            i128::from(ax.max(bx)),
            i128::from(ay.max(by)),
        )
    }

    pub fn area(&self) -> i128 {
        (self.x1 - self.x0).max(0) * (self.y1 - self.y0).max(0)
    }

    /// Whether the half-open rectangles share positive area.
    pub fn overlaps(&self, other: &Self) -> bool {
        self.x0.max(other.x0) < self.x1.min(other.x1)
            && self.y0.max(other.y0) < self.y1.min(other.y1)
    }

    /// The area the half-open rectangles share.
    pub fn shared(&self, other: &Self) -> i128 {
        let width = self.x1.min(other.x1) - self.x0.max(other.x0);
        let height = self.y1.min(other.y1) - self.y0.max(other.y0);
        width.max(0) * height.max(0)
    }

    /// The rectangle grown by `[x0, y0, x1, y1]` on its four sides.
    pub fn grown(&self, [left, bottom, right, top]: [i64; 4]) -> Self {
        Self::new(
            self.x0 - i128::from(left),
            self.y0 - i128::from(bottom),
            self.x1 + i128::from(right),
            self.y1 + i128::from(top),
        )
    }

    pub(crate) fn include(&mut self, other: &Self) {
        self.x0 = self.x0.min(other.x0);
        self.y0 = self.y0.min(other.y0);
        self.x1 = self.x1.max(other.x1);
        self.y1 = self.y1.max(other.y1);
    }
}

/// The placement of one block: a choice and a grid cell. The derived order
/// is the tie-breaking order of the module documentation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Placed {
    pub choice: usize,
    pub sx: i64,
    pub sy: i64,
}

impl Placed {
    /// The first choice in the first cell, a placeholder before a search
    /// places the block.
    pub const FIRST: Self = Self {
        choice: 0,
        sx: 0,
        sy: 0,
    };
}

/// One way a block may take room, an orientation or a shape, with the grid
/// cells of the core that keep it, halo included, inside and on its straps.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Choice {
    pub orientation: Option<Orientation>,
    pub shape: Option<Shape>,
    /// The extent of the footprint in DBU.
    pub width: i64,
    pub height: i64,
    /// The growth of the halo on `[x0, y0, x1, y1]` in this orientation.
    pub halo: Option<[i64; 4]>,
    pub xs: Positions,
    pub ys: Positions,
}

impl Choice {
    /// The growth of the footprint on every side, the halo included.
    fn growth(&self) -> [i64; 4] {
        self.halo.unwrap_or([0; 4])
    }
}

/// Capacity of a candidate in whole sites, and its largest observed deficit.
#[derive(Default)]
pub(crate) struct FenceSites {
    pub available: i64,
    shortfall: i128,
}

/// Site width and allowed row orientations of one fenced cell.
pub(crate) struct MemberDemand {
    width: i64,
    allowed: usize,
}

pub(crate) enum Kind<'a> {
    Hard {
        component: usize,
        pins: MacroGeometry<'a>,
        halo: Option<Halo>,
    },
    Soft {
        module: usize,
        /// The members' cell area, in squared DBU.
        area: i128,
        /// The least number of available sites the fence must offer.
        need: u128,
        demands: Vec<MemberDemand>,
        /// Width of the smallest member eligible for each row orientation.
        min_width: [Option<i64>; 4],
    },
}

pub(crate) struct Block<'a> {
    pub name: String,
    pub kind: Kind<'a>,
    pub choices: Vec<Choice>,
}

impl Block<'_> {
    /// All cells in tie-breaking order. Skip an empty Cartesian product
    /// before walking either axis, even when the other has billions of cells.
    pub fn placements(&self) -> impl Iterator<Item = Placed> + '_ {
        self.choices
            .iter()
            .enumerate()
            .filter(|(_, c)| !c.xs.is_empty() && !c.ys.is_empty())
            .flat_map(|(choice, c)| {
                c.xs.iter()
                    .flat_map(move |sx| c.ys.iter().map(move |sy| Placed { choice, sx, sy }))
            })
    }
}

/// A horizontal row on the grid, with the sites that pre-existing
/// rectangles take, as half-open ranges of site offsets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GridRow {
    pub sy: i64,
    pub y: i64,
    pub x: i64,
    pub sites: i64,
    /// The index of the row's orientation in [`HORIZONTAL`].
    pub orientation: usize,
    pub blocked: Vec<(i64, i64)>,
}

/// One endpoint of a net; see the module documentation.
pub(crate) enum End<'a> {
    Hard { block: usize, pin: &'a str },
    Soft { block: usize },
    Io { center: (i128, i128) },
}

pub(crate) struct Net<'a> {
    pub name: String,
    pub io: bool,
    pub ends: Vec<End<'a>>,
}

/// The three terms of the objective, before the weights.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Cost {
    /// The envelope area of the blocks, in squared DBU.
    pub area: i128,
    /// The inter-block HPWL, in half DBU.
    pub inter: i128,
    /// The block-to-IO HPWL, in half DBU.
    pub io: i128,
}

impl Cost {
    pub fn total(&self, weights: Weights) -> Result<i128> {
        [
            (self.area, weights.area),
            (self.inter, weights.inter_block),
            (self.io, weights.io),
        ]
        .into_iter()
        .try_fold(0_i128, |sum, (value, weight)| {
            sum.checked_add(value.checked_mul(i128::from(weight))?)
        })
        .ok_or_else(|| overflow("weighted objective").into())
    }
}

/// The problem, read and checked.
pub(crate) struct Model<'a> {
    pub design: &'a Design,
    pub request: &'a Request,
    pub core: Rect,
    pub site: &'a str,
    pub site_symmetric_y: bool,
    pub site_width: i64,
    pub row_height: i64,
    pub grid_x: i64,
    pub grid_y: i64,
    /// The core's extent in sites and rows.
    pub cols: i64,
    pub rows: i64,
    pub grid_rows: Vec<GridRow>,
    /// The footprints of the components that are `FIXED` or `COVER` in
    /// the input.
    pub fixed: Vec<Rect>,
    /// The keep-outs of the input: its placement blockages and the halos
    /// of its fixed components.
    pub keep_outs: Vec<Rect>,
    pub blocks: Vec<Block<'a>>,
    pub nets: Vec<Net<'a>>,
    pub weights: Weights,
    pub site_area: i128,
    /// Per soft module in request order, its widest member in sites, which
    /// every shape of the module is at least as wide as.
    pub widest: Vec<i64>,
}

type Result<T> = std::result::Result<T, FloorplanError>;

/// The least `n` with `n * site_area * density >= area`, for a finite
/// `density` in `(0, 1]`, saturating at `u128::MAX`. A float is an exact
/// binary rational, so the comparison is exact.
fn required_sites(area: i128, site_area: i128, density: f64) -> u128 {
    let bits = density.to_bits();
    let biased = i32::try_from((bits >> 52) & 0x7ff).expect("eleven bits");
    let fraction = i128::from(bits & ((1u64 << 52) - 1));
    // density = mantissa * 2^exponent, exactly.
    let (mantissa, exponent) = match biased {
        0 => (fraction, -1074),
        _ => (fraction | (1i128 << 52), biased - 1075),
    };
    if area <= 0 {
        return 0;
    }
    if mantissa == 0 {
        return u128::MAX;
    }
    // Without its trailing zeros the mantissa needs the least shift.
    let zeros = mantissa.trailing_zeros();
    let (mantissa, exponent) = (mantissa >> zeros, exponent + zeros as i32);
    // n * site_area * mantissa >= area * 2^-exponent.
    let shift = exponent.unsigned_abs();
    // `checked_shl` only checks the shift, not the bits shifted out.
    let shifted =
        |value: i128| (shift < 127 && value <= i128::MAX >> shift).then(|| value << shift);
    let (numerator, denominator) = if exponent >= 0 {
        (
            Some(area),
            site_area.checked_mul(mantissa).and_then(shifted),
        )
    } else {
        (shifted(area), site_area.checked_mul(mantissa))
    };
    match (numerator, denominator) {
        // A denominator above `i128::MAX` is above the area.
        (Some(_), None) => 1,
        (Some(numerator), Some(denominator)) if denominator > 0 => {
            let quotient = numerator.div_euclid(denominator);
            let round = i128::from(numerator.rem_euclid(denominator) != 0);
            u128::try_from(quotient + round).unwrap_or(u128::MAX)
        }
        _ => u128::MAX,
    }
}

fn gcd(mut a: i64, mut b: i64) -> i64 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a.abs()
}

/// An arithmetic progression of site or row indices, never materialized.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Positions {
    first: i64,
    step: i64,
    count: u64,
}

impl Positions {
    const NONE: Self = Self {
        first: 0,
        step: 1,
        count: 0,
    };

    pub fn len(&self) -> u64 {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    /// The index at `rank`, which is below [`Self::len`].
    pub fn get(&self, rank: u64) -> i64 {
        dbu(i128::from(self.first) + i128::from(rank) * i128::from(self.step))
    }

    pub fn contains(&self, value: i64) -> bool {
        let offset = i128::from(value) - i128::from(self.first);
        offset >= 0
            && offset % i128::from(self.step) == 0
            && offset / i128::from(self.step) < i128::from(self.count)
    }

    pub fn iter(self) -> impl Iterator<Item = i64> {
        (0..self.count).map(move |rank| self.get(rank))
    }
}

/// The inverse of `value` modulo `modulus`, for coprime arguments.
fn inverse(value: i128, modulus: i128) -> i128 {
    let (mut r0, mut r1) = (modulus, value.rem_euclid(modulus));
    let (mut t0, mut t1) = (0_i128, 1_i128);
    while r1 != 0 {
        let quotient = r0 / r1;
        (r0, r1) = (r1, r0 - quotient * r1);
        (t0, t1) = (t1, t0 - quotient * t1);
    }
    t0.rem_euclid(modulus)
}

/// The site or row indices from `lo` to `hi` whose grid coordinate lies on
/// `strap`; `Err` when no grid coordinate does.
fn positions(
    lo: i64,
    hi: i64,
    origin: i64,
    pitch: i64,
    strap: Option<Strap>,
) -> std::result::Result<Positions, Strap> {
    let (step, residue) = match strap {
        None => (1, 0),
        Some(strap) => {
            let common = gcd(pitch, strap.pitch);
            let offset = i128::from(strap.phase) - i128::from(origin);
            if offset.rem_euclid(i128::from(common)) != 0 {
                return Err(strap);
            }
            // index * pitch = offset (mod strap.pitch), divided by `common`.
            let step = i128::from(strap.pitch / common);
            let reduced = (offset / i128::from(common)).rem_euclid(step);
            let residue = reduced * inverse(i128::from(pitch / common), step) % step;
            (step, residue)
        }
    };
    let start = i128::from(lo) + (residue - i128::from(lo)).rem_euclid(step);
    if start > i128::from(hi) {
        return Ok(Positions::NONE);
    }
    let count = (i128::from(hi) - start) / step + 1;
    Ok(Positions {
        first: dbu(start),
        step: dbu(step),
        count: u64::try_from(count).unwrap_or(u64::MAX),
    })
}

/// The least index whose grid coordinate `origin + index * pitch` is at
/// least `coordinate`, saturating.
fn ceil_index(coordinate: i128, origin: i128, pitch: i128) -> i64 {
    i64::try_from(-((origin - coordinate).div_euclid(pitch))).unwrap_or(i64::MAX)
}

/// The greatest index whose grid coordinate `origin + index * pitch` is at
/// most `coordinate`, saturating.
fn floor_index(coordinate: i128, origin: i128, pitch: i128) -> i64 {
    i64::try_from((coordinate - origin).div_euclid(pitch)).unwrap_or(i64::MAX)
}

/// A coordinate inside the core, which the request gave in 64 bits.
fn dbu(value: i128) -> i64 {
    i64::try_from(value).expect("a coordinate inside the core")
}

/// Combine the input and requested keep-outs in the macro's own axes.
fn effective_halo(
    existing: Option<Halo>,
    requested: Option<Margins>,
    component: &str,
) -> Result<Option<Halo>> {
    let requested = requested.map(|m| Halo {
        soft: false,
        left: m.left,
        bottom: m.bottom,
        right: m.right,
        top: m.top,
    });
    for halo in [existing, requested].into_iter().flatten() {
        if [halo.left, halo.bottom, halo.right, halo.top]
            .iter()
            .any(|&margin| margin < 0)
        {
            return Err(InputError::NegativeHalo {
                component: component.to_owned(),
            }
            .into());
        }
    }
    Ok(match (existing, requested) {
        (Some(a), Some(b)) => Some(Halo {
            soft: false,
            left: a.left.max(b.left),
            bottom: a.bottom.max(b.bottom),
            right: a.right.max(b.right),
            top: a.top.max(b.top),
        }),
        _ => existing.or(requested),
    })
}

impl<'a> Model<'a> {
    /// Reads the design and the request into a problem, or reports the
    /// first input that does not read or the first constraint that is
    /// proven infeasible.
    pub fn build(
        design: &'a Design,
        technology: &'a Technology,
        request: &'a Request,
    ) -> Result<Self> {
        let count = request.hard.len() + request.soft.len();
        if count > MAX_BLOCKS {
            return Err(InputError::TooManyBlocks.into());
        }
        if count == 0 {
            return Err(InputError::NoBlocks.into());
        }
        for (name, weight) in [
            ("area", request.weights.area),
            ("inter_block", request.weights.inter_block),
            ("io", request.weights.io),
        ] {
            if weight < 0 {
                return Err(InputError::Weight { name }.into());
            }
        }
        if request.budget == 0 {
            return Err(InputError::Budget.into());
        }
        let mut model = Self::read(design, technology, request)?;
        model.read_blocks(design, technology)?;
        model.read_nets(design);
        Ok(model)
    }

    /// The grid, the core and what the input already fixes.
    fn read(design: &'a Design, technology: &'a Technology, request: &'a Request) -> Result<Self> {
        let scale = design.scale.ok_or(InputError::MissingUnits)?;
        let die = die_rect(design)?;
        let core = Rect::new(
            i128::from(request.core.x0),
            i128::from(request.core.y0),
            i128::from(request.core.x1),
            i128::from(request.core.y1),
        );
        if core.x0 >= core.x1 || core.y0 >= core.y1 {
            return Err(InputError::CoreEmpty.into());
        }
        // The objective, report and overlap penalties use areas bounded by the core.
        (core.x1 - core.x0)
            .checked_mul(core.y1 - core.y0)
            .ok_or_else(|| overflow("core area"))?;
        if core.x0 < die.x0 || core.y0 < die.y0 || core.x1 > die.x1 || core.y1 > die.y1 {
            return Err(InputError::CoreOutsideDie.into());
        }
        if !design.regions.is_empty() || design.groups.iter().any(|g| g.region.is_some()) {
            return Err(InputError::ExistingRegions.into());
        }
        let (site, found, grid_rows) = read_rows(design, technology)?;
        let (site_width, row_height) = (found.width, found.height);
        let (grid_x, grid_y) = design.rows[0].origin;
        for (axis, coordinate) in [
            (Axis::X, request.core.x0),
            (Axis::X, request.core.x1),
            (Axis::Y, request.core.y0),
            (Axis::Y, request.core.y1),
        ] {
            let (origin, pitch) = match axis {
                Axis::X => (grid_x, site_width),
                Axis::Y => (grid_y, row_height),
            };
            if (i128::from(coordinate) - i128::from(origin)).rem_euclid(i128::from(pitch)) != 0 {
                return Err(InputError::CoreOffGrid { axis, coordinate }.into());
            }
        }
        let cols = i64::try_from((core.x1 - core.x0) / i128::from(site_width))
            .map_err(|_| overflow("core columns"))?;
        let rows = i64::try_from((core.y1 - core.y0) / i128::from(row_height))
            .map_err(|_| overflow("core rows"))?;
        let mut model = Self {
            design,
            request,
            core,
            site,
            site_symmetric_y: found.symmetric_y,
            site_width,
            row_height,
            grid_x,
            grid_y,
            cols,
            rows,
            grid_rows,
            fixed: Vec::new(),
            keep_outs: Vec::new(),
            blocks: Vec::with_capacity(request.hard.len() + request.soft.len()),
            nets: Vec::new(),
            weights: request.weights,
            site_area: i128::from(site_width) * i128::from(row_height),
            widest: Vec::new(),
        };
        model.read_fixed(design, technology, scale)?;
        Ok(model)
    }

    /// The pre-existing footprints and keep-outs, and the sites they take.
    fn read_fixed(
        &mut self,
        design: &'a Design,
        technology: &'a Technology,
        scale: DbuScale,
    ) -> Result<()> {
        for (index, blockage) in design.blockages.iter().enumerate() {
            let Blockage::Placement(blockage) = blockage else {
                continue;
            };
            let unsupported = matches!(blockage.limit, Some(PlacementLimit::Partial(_)))
                || blockage.pushdown
                || blockage.component.is_some();
            if unsupported {
                return Err(InputError::BlockageOption { blockage: index }.into());
            }
            self.keep_outs.extend(
                blockage
                    .rects
                    .iter()
                    .map(|&corners| Rect::of_corners(corners)),
            );
        }
        let geometry = Scale::new(scale, technology.scale);
        let macros = technology.macro_index();
        for component in &design.components {
            let position = match component.placement {
                Placement::Fixed(position) | Placement::Cover(position) => position,
                Placement::Placed(_) | Placement::Unplaced => {
                    let hard = self
                        .request
                        .hard
                        .iter()
                        .any(|block| block.component == component.name);
                    if component.options.halo.is_some() && !hard {
                        return Err(InputError::MovableHalo {
                            component: component.name.clone(),
                        }
                        .into());
                    }
                    continue;
                }
            };
            let pins = macro_geometry(&macros, &geometry, &component.name, &component.model)?;
            let rect = footprint_rect(position, pins.size)?;
            self.fixed.push(rect);
            if let Some(halo) = &component.options.halo {
                let grown = legalize::halo_rect(
                    legalize::Rect {
                        x0: dbu(rect.x0),
                        y0: dbu(rect.y0),
                        x1: dbu(rect.x1),
                        y1: dbu(rect.y1),
                    },
                    position.orientation,
                    halo,
                    &component.name,
                )
                .map_err(|error| halo_error(error, &component.name))?;
                self.keep_outs.push(Rect::new(
                    i128::from(grown.x0),
                    i128::from(grown.y0),
                    i128::from(grown.x1),
                    i128::from(grown.y1),
                ));
            }
        }
        self.block_sites();
        Ok(())
    }

    /// Marks, per grid row, the sites that the pre-existing rectangles take:
    /// a site any of them shares area with.
    fn block_sites(&mut self) {
        let width = i128::from(self.site_width);
        let height = i128::from(self.row_height);
        for row in &mut self.grid_rows {
            let y = i128::from(row.y);
            let x = i128::from(row.x);
            let mut ranges: Vec<(i64, i64)> = self
                .fixed
                .iter()
                .chain(&self.keep_outs)
                .filter(|rect| rect.y0 < y + height && y < rect.y1)
                .map(|rect| {
                    let from = floor_index(rect.x0, x, width).max(0);
                    let until = ceil_index(rect.x1, x, width).min(row.sites);
                    (from, until)
                })
                .filter(|&(from, until)| from < until)
                .collect();
            ranges.sort_unstable();
            let mut merged: Vec<(i64, i64)> = Vec::with_capacity(ranges.len());
            for (from, until) in ranges {
                match merged.last_mut() {
                    Some(last) if from <= last.1 => last.1 = last.1.max(until),
                    _ => merged.push((from, until)),
                }
            }
            row.blocked = merged;
        }
    }

    /// The blocks, their choices and the constraints proven infeasible.
    fn read_blocks(&mut self, design: &'a Design, technology: &'a Technology) -> Result<()> {
        let mut components: HashMap<&str, usize> = HashMap::with_capacity(design.components.len());
        for (index, component) in design.components.iter().enumerate() {
            if components.insert(component.name.as_str(), index).is_some() {
                return Err(InputError::DuplicateComponent {
                    component: component.name.clone(),
                }
                .into());
            }
        }
        let geometry = Scale::new(
            design.scale.ok_or(InputError::MissingUnits)?,
            technology.scale,
        );
        let macros = technology.macro_index();
        // Per component, the block that names it and whether that is a module.
        let mut owner: Vec<Option<(String, bool)>> = vec![None; design.components.len()];
        let mut blocks = Vec::with_capacity(self.request.hard.len() + self.request.soft.len());
        for block in &self.request.hard {
            let component = *components.get(block.component.as_str()).ok_or_else(|| {
                InputError::UnknownComponent {
                    component: block.component.clone(),
                }
            })?;
            claim(
                &mut owner,
                component,
                &block.component,
                &block.component,
                false,
            )?;
            let entry = &design.components[component];
            if !matches!(entry.placement, Placement::Placed(_) | Placement::Unplaced) {
                return Err(InputError::ComponentNotMovable {
                    component: block.component.clone(),
                }
                .into());
            }
            if block.orientations.is_empty() {
                return Err(InputError::NoOrientations {
                    component: block.component.clone(),
                }
                .into());
            }
            let halo = effective_halo(entry.options.halo, block.halo, &block.component)?;
            for (axis, strap) in [(Axis::X, block.strap.x), (Axis::Y, block.strap.y)] {
                if let Some(strap) = strap.filter(|strap| strap.pitch <= 0) {
                    return Err(InputError::StrapPitch {
                        block: block.component.clone(),
                        axis,
                        pitch: strap.pitch,
                    }
                    .into());
                }
            }
            let pins = macro_geometry(&macros, &geometry, &block.component, &entry.model)?;
            let size = (
                i64::try_from(pins.size.0).map_err(|_| overflow(&block.component))?,
                i64::try_from(pins.size.1).map_err(|_| overflow(&block.component))?,
            );
            let mut choices = Vec::with_capacity(block.orientations.len());
            for &orientation in &block.orientations {
                if choices
                    .iter()
                    .any(|choice: &Choice| choice.orientation == Some(orientation))
                {
                    continue;
                }
                let growth = halo
                    .as_ref()
                    .map(|halo| legalize::halo_margins(orientation, halo));
                let (width, height) = if orientation.swaps_axes() {
                    (size.1, size.0)
                } else {
                    size
                };
                choices.push(Choice {
                    orientation: Some(orientation),
                    shape: None,
                    width,
                    height,
                    halo: growth,
                    xs: Positions::NONE,
                    ys: Positions::NONE,
                });
            }
            blocks.push(Block {
                name: block.component.clone(),
                kind: Kind::Hard {
                    component,
                    pins,
                    halo,
                },
                choices,
            });
        }
        for module in &self.request.soft {
            def::checked_identifier(&module.name).map_err(|_| InputError::InvalidIdentifier {
                name: module.name.clone(),
            })?;
            if design.groups.iter().any(|g| g.name == module.name)
                || blocks.iter().any(|block| block.name == module.name)
            {
                return Err(InputError::NameCollision {
                    name: module.name.clone(),
                }
                .into());
            }
            if module.members.is_empty() {
                return Err(InputError::NoMembers {
                    module: module.name.clone(),
                }
                .into());
            }
            if !(module.density.is_finite() && module.density > 0.0 && module.density <= 1.0) {
                return Err(InputError::Density {
                    module: module.name.clone(),
                }
                .into());
            }
            if module.shapes.is_empty() {
                return Err(InputError::NoShapes {
                    module: module.name.clone(),
                }
                .into());
            }
            for shape in &module.shapes {
                if shape.sites <= 0 || shape.rows <= 0 {
                    return Err(InputError::ShapeNotPositive {
                        module: module.name.clone(),
                    }
                    .into());
                }
                if shape.sites.checked_mul(self.site_width).is_none()
                    || shape.rows.checked_mul(self.row_height).is_none()
                    || shape.sites.checked_mul(shape.rows).is_none()
                {
                    return Err(overflow(&module.name).into());
                }
                if shape.sites < module.min_sites || shape.rows < module.min_rows {
                    return Err(InputError::ShapeBelowMinimum {
                        module: module.name.clone(),
                        shape: *shape,
                    }
                    .into());
                }
            }
            let mut area = 0_i128;
            let mut demands = Vec::with_capacity(module.members.len());
            let mut min_width = [None::<i64>; 4];
            let mut widest = 0;
            for member in &module.members {
                def::checked_group_member(member).map_err(|_| InputError::InvalidIdentifier {
                    name: member.clone(),
                })?;
                let component = *components.get(member.as_str()).ok_or_else(|| {
                    InputError::UnknownComponent {
                        component: member.clone(),
                    }
                })?;
                claim(&mut owner, component, member, &module.name, true)?;
                let entry = &design.components[component];
                if !matches!(entry.placement, Placement::Placed(_) | Placement::Unplaced) {
                    return Err(InputError::ComponentNotMovable {
                        component: member.clone(),
                    }
                    .into());
                }
                let macro_ = macros
                    .get(entry.model.as_str())
                    .copied()
                    .flatten()
                    .ok_or_else(|| InputError::UnknownMacro {
                        component: member.clone(),
                        model: entry.model.clone(),
                    })?;
                let pins = macro_geometry(&macros, &geometry, member, &entry.model)?;
                if macro_.site.as_deref() != Some(self.site) {
                    return Err(InputError::MemberSite {
                        module: module.name.clone(),
                        component: member.clone(),
                    }
                    .into());
                }
                if pins.size.1 > i128::from(self.row_height) {
                    return Err(InputError::MemberTooTall {
                        component: member.clone(),
                        model: entry.model.clone(),
                    }
                    .into());
                }
                if pins.size.1 != i128::from(self.row_height)
                    || pins.size.0 <= 0
                    || pins.size.0 % i128::from(self.site_width) != 0
                {
                    return Err(InputError::MemberSize {
                        component: member.clone(),
                        model: entry.model.clone(),
                    }
                    .into());
                }
                let flags =
                    [Symmetry::X, Symmetry::Y, Symmetry::R90].map(|s| macro_.symmetry.contains(&s));
                let width = i64::try_from(pins.size.0 / i128::from(self.site_width))
                    .map_err(|_| overflow(member))?;
                let allowed = legalize::allowed_rows(flags, self.site_symmetric_y);
                demands.push(MemberDemand { width, allowed });
                for (index, minimum) in min_width.iter_mut().enumerate() {
                    if allowed & (1 << index) != 0 {
                        *minimum = Some(minimum.unwrap_or(width).min(width));
                    }
                }
                area = pins
                    .size
                    .0
                    .checked_mul(pins.size.1)
                    .and_then(|cell_area| area.checked_add(cell_area))
                    .ok_or_else(|| overflow(&module.name))?;
                widest = widest.max(width);
            }
            let requested: HashSet<&str> = module.members.iter().map(String::as_str).collect();
            for member in module.members.iter().filter(|member| is_pattern(member)) {
                if let Some(other) = design.components.iter().find(|component| {
                    matches(member, &component.name) && !requested.contains(component.name.as_str())
                }) {
                    return Err(InputError::MemberPattern {
                        component: member.clone(),
                        also: other.name.clone(),
                    }
                    .into());
                }
            }
            if module.area.is_some_and(|declared| declared != area) {
                return Err(InputError::AreaMismatch {
                    module: module.name.clone(),
                    declared: module.area.unwrap_or_default(),
                    members: area,
                }
                .into());
            }
            let need = required_sites(area, self.site_area, module.density);
            let shapes: Vec<Shape> = module
                .shapes
                .iter()
                .copied()
                .filter(|shape| shape.sites >= widest)
                .collect();
            let Some(_) = shapes.iter().map(|shape| shape.sites).max() else {
                return Err(Infeasible::RegionTooNarrow {
                    module: module.name.clone(),
                    required_sites: widest,
                    widest_shape_sites: module.shapes.iter().map(|s| s.sites).max().unwrap_or(0),
                }
                .into());
            };
            let largest = shapes
                .iter()
                .map(|shape| shape.sites * shape.rows)
                .max()
                .unwrap_or(0);
            if (largest as u128) < need {
                return Err(Infeasible::InsufficientCapacity {
                    module: module.name.clone(),
                    required_sites: need,
                    largest_shape_sites: largest,
                }
                .into());
            }
            let choices = shapes
                .iter()
                .map(|&shape| Choice {
                    orientation: None,
                    shape: Some(shape),
                    width: shape.sites * self.site_width,
                    height: shape.rows * self.row_height,
                    halo: None,
                    xs: Positions::NONE,
                    ys: Positions::NONE,
                })
                .collect();
            self.widest.push(widest);
            blocks.push(Block {
                name: module.name.clone(),
                kind: Kind::Soft {
                    module: self.widest.len() - 1,
                    area,
                    need,
                    demands,
                    min_width,
                },
                choices,
            });
        }
        self.blocks = blocks;
        self.grid_positions()
    }

    /// The grid cells of every choice, and the spans and phases that no
    /// placement can satisfy.
    fn grid_positions(&mut self) -> Result<()> {
        let (origin_x, origin_y) = (self.grid_x, self.grid_y);
        let (width, height) = (self.site_width, self.row_height);
        let core = self.core;
        let core_span = |axis: Axis| {
            i64::try_from(match axis {
                Axis::X => core.x1 - core.x0,
                Axis::Y => core.y1 - core.y0,
            })
            .map_err(|_| overflow("the core"))
        };
        for index in 0..self.blocks.len() {
            let name = self.blocks[index].name.clone();
            let strap = self
                .request
                .hard
                .get(index)
                .map_or(Straps::none(), |block| block.strap);
            for axis in [Axis::X, Axis::Y] {
                let span = self.blocks[index]
                    .choices
                    .iter()
                    .map(|choice| {
                        let growth = choice.growth();
                        match axis {
                            Axis::X => [choice.width, growth[0], growth[2]],
                            Axis::Y => [choice.height, growth[1], growth[3]],
                        }
                        .into_iter()
                        .map(i128::from)
                        .sum::<i128>()
                    })
                    .min()
                    .unwrap_or(0);
                if span
                    > match axis {
                        Axis::X => core.x1 - core.x0,
                        Axis::Y => core.y1 - core.y0,
                    }
                {
                    return Err(Infeasible::SpanExceedsCore {
                        block: name,
                        axis,
                        span: i64::try_from(span).unwrap_or(i64::MAX),
                        core_span: core_span(axis)?,
                    }
                    .into());
                }
            }
            for choice in &mut self.blocks[index].choices {
                let growth = choice.growth();
                let (site_pitch, row_pitch) = (i128::from(width), i128::from(height));
                let lo_x = ceil_index(
                    core.x0 + i128::from(growth[0]),
                    i128::from(origin_x),
                    site_pitch,
                );
                let hi_x = floor_index(
                    core.x1 - i128::from(growth[2]) - i128::from(choice.width),
                    i128::from(origin_x),
                    site_pitch,
                );
                let lo_y = ceil_index(
                    core.y0 + i128::from(growth[1]),
                    i128::from(origin_y),
                    row_pitch,
                );
                let hi_y = floor_index(
                    core.y1 - i128::from(growth[3]) - i128::from(choice.height),
                    i128::from(origin_y),
                    row_pitch,
                );
                let phase = |axis: Axis, strap: Strap| Infeasible::StrapPhase {
                    block: name.clone(),
                    axis,
                    site_pitch: match axis {
                        Axis::X => width,
                        Axis::Y => height,
                    },
                    grid_origin: match axis {
                        Axis::X => origin_x,
                        Axis::Y => origin_y,
                    },
                    strap_pitch: strap.pitch,
                    strap_phase: strap.phase,
                };
                choice.xs = positions(lo_x, hi_x, origin_x, width, strap.x)
                    .map_err(|strap| phase(Axis::X, strap))?;
                choice.ys = positions(lo_y, hi_y, origin_y, height, strap.y)
                    .map_err(|strap| phase(Axis::Y, strap))?;
            }
            for axis in [Axis::X, Axis::Y] {
                let empty = self.blocks[index].choices.iter().all(|choice| match axis {
                    Axis::X => choice.xs.is_empty(),
                    Axis::Y => choice.ys.is_empty(),
                });
                if empty {
                    return Err(Infeasible::NoGridPosition { block: name, axis }.into());
                }
            }
            // The two axes may each fit only in a different choice.
            let choices = &self.blocks[index].choices;
            if choices
                .iter()
                .all(|choice| choice.xs.is_empty() || choice.ys.is_empty())
            {
                let axis = match choices.first() {
                    Some(choice) if choice.xs.is_empty() => Axis::X,
                    _ => Axis::Y,
                };
                return Err(Infeasible::NoGridPosition { block: name, axis }.into());
            }
        }
        Ok(())
    }

    /// The nets that count, with their endpoints.
    fn read_nets(&mut self, design: &'a Design) {
        let mut block_of: HashMap<&str, usize> = HashMap::new();
        for (index, block) in self.blocks.iter().enumerate() {
            match &block.kind {
                Kind::Hard { component, .. } => {
                    block_of.insert(design.components[*component].name.as_str(), index);
                }
                Kind::Soft { module, .. } => {
                    for member in &self.request.soft[*module].members {
                        block_of.insert(member.as_str(), index);
                    }
                }
            }
        }
        let mut pins: HashMap<&str, &def::Pin> = HashMap::with_capacity(design.pins.len());
        for pin in &design.pins {
            pins.entry(pin.name.as_str()).or_insert(pin);
        }
        for net in &design.nets {
            let mut ends = Vec::new();
            for connection in &net.connections {
                match connection {
                    Connection::Component { component, pin } => {
                        let Some(&block) = block_of.get(component.as_str()) else {
                            continue;
                        };
                        match &self.blocks[block].kind {
                            Kind::Hard { pins, .. } => {
                                if pins.has_pin_geometry(pin) {
                                    ends.push(End::Hard {
                                        block,
                                        pin: pin.as_str(),
                                    });
                                }
                            }
                            Kind::Soft { .. } => ends.push(End::Soft { block }),
                        }
                    }
                    Connection::Pin(name) => {
                        if let Some(&pin) = pins.get(name.as_str()) {
                            if let Ok([x0, y0, x1, y1]) = pin_bounds(pin) {
                                ends.push(End::Io {
                                    center: (x0 + x1, y0 + y1),
                                });
                            }
                        }
                    }
                }
            }
            let blocks = ends
                .iter()
                .filter(|end| !matches!(end, End::Io { .. }))
                .count();
            let io = blocks != ends.len();
            if blocks == 0 || (!io && blocks < 2) {
                continue;
            }
            self.nets.push(Net {
                name: net.name.clone(),
                io,
                ends,
            });
        }
    }

    /// The lower left corner of a placed block, in DBU.
    pub fn location(&self, placed: Placed) -> (i128, i128) {
        (
            i128::from(self.grid_x) + i128::from(placed.sx) * i128::from(self.site_width),
            i128::from(self.grid_y) + i128::from(placed.sy) * i128::from(self.row_height),
        )
    }

    /// The footprint of block `block` placed at `placed`.
    pub fn block_rect(&self, block: usize, placed: Placed) -> Rect {
        let (x, y) = self.location(placed);
        let choice = &self.blocks[block].choices[placed.choice];
        Rect::new(
            x,
            y,
            x + i128::from(choice.width),
            y + i128::from(choice.height),
        )
    }

    /// The halo of block `block` placed at `placed`, when it has one.
    pub fn halo_rect(&self, block: usize, placed: Placed) -> Option<Rect> {
        self.blocks[block].choices[placed.choice]
            .halo
            .map(|growth| self.block_rect(block, placed).grown(growth))
    }

    /// Capacity and unmet demand in sites for a candidate fence. Only free
    /// runs wide enough for a member allowed in that orientation contribute.
    pub fn fence_sites(&self, block: usize, rect: Rect) -> FenceSites {
        let Kind::Soft {
            demands,
            min_width,
            need,
            ..
        } = &self.blocks[block].kind
        else {
            return FenceSites::default();
        };
        let width = i128::from(self.site_width);
        let height = i128::from(self.row_height);
        let first = ceil_index(rect.y0, i128::from(self.grid_y), height);
        let end = floor_index(rect.y1, i128::from(self.grid_y), height);
        let start = self.grid_rows.partition_point(|row| row.sy < first);
        let stop = self.grid_rows.partition_point(|row| row.sy < end);
        let mut capacity = RowCapacity::default();
        for row in &self.grid_rows[start..stop] {
            let Some(minimum) = min_width[row.orientation] else {
                continue;
            };
            let x = i128::from(row.x);
            let mut cursor = ceil_index(rect.x0, x, width).clamp(0, row.sites);
            let hi = floor_index(rect.x1, x, width).clamp(0, row.sites);
            let mut add = |sites: i64| {
                if sites >= minimum {
                    capacity.add_run(row.orientation, sites);
                }
            };
            for &(from, until) in &row.blocked {
                if cursor >= hi || from >= hi {
                    break;
                }
                add(from - cursor);
                cursor = cursor.max(until);
            }
            add(hi - cursor);
        }
        let available = capacity.available(ORIENTATION_MASKS - 1);
        // Every retained shape's site count, and therefore its demand, fits i64.
        let mut missing =
            (i128::try_from(*need).expect("shape holds demand") - i128::from(available)).max(0);
        let mut counts = [0_i64; ORIENTATION_MASKS];
        for member in demands {
            let mask = capacity.fitting(member.allowed, member.width);
            counts[mask] += member.width;
        }
        if counts[0] > 0 {
            missing = missing.max(i128::from(counts[0]));
        } else if let Some((required, available)) = capacity.shortfall(&counts) {
            missing = missing.max(i128::from(required - available));
        }
        FenceSites {
            available,
            shortfall: missing,
        }
    }

    /// Whether block `block` placed at `placed` is fine on its own: away
    /// from the fixed footprints and the keep-outs, and a fence with room
    /// for its members.
    pub fn alone(&self, block: usize, placed: Placed) -> bool {
        let rect = self.block_rect(block, placed);
        let grown = self.halo_rect(block, placed).unwrap_or(rect);
        self.fixed.iter().all(|taken| !taken.overlaps(&grown))
            && self.keep_outs.iter().all(|taken| !taken.overlaps(&rect))
            && self.fence_sites(block, rect).shortfall == 0
    }

    /// Whether blocks `i` and `j`, so placed, share no area and neither
    /// meets the other's halo.
    pub fn pair_ok(&self, i: usize, pi: Placed, j: usize, pj: Placed) -> bool {
        let (a, b) = (self.block_rect(i, pi), self.block_rect(j, pj));
        !a.overlaps(&b)
            && self.halo_rect(i, pi).is_none_or(|halo| !halo.overlaps(&b))
            && self.halo_rect(j, pj).is_none_or(|halo| !halo.overlaps(&a))
    }

    /// Whether block `last` fits with the blocks below it.
    pub fn prefix_ok(&self, state: &[Placed], last: usize) -> bool {
        (0..last).all(|other| self.pair_ok(last, state[last], other, state[other]))
    }

    /// The objective terms of the blocks below `upto`, and of their nets.
    pub fn cost(&self, state: &[Placed], upto: usize) -> Result<Cost> {
        self.cost_with(state, |block| block < upto)
    }

    /// The half-perimeter of the bounding box of the endpoints of `net`
    /// that `included` lets count, in half DBU; `None` below two endpoints.
    pub fn net_half_perimeter(
        &self,
        net: &Net<'_>,
        state: &[Placed],
        included: impl Fn(usize) -> bool,
    ) -> Result<Option<i128>> {
        let (mut low, mut high) = ((i128::MAX, i128::MAX), (i128::MIN, i128::MIN));
        let mut ends = 0;
        for end in &net.ends {
            let point = match end {
                End::Hard { block, pin } => {
                    if !included(*block) {
                        continue;
                    }
                    let Kind::Hard { pins, .. } = &self.blocks[*block].kind else {
                        continue;
                    };
                    pins.pin_center(pin, self.position(*block, state[*block]))
                        .map_err(|_| overflow(&net.name))?
                }
                End::Soft { block } => {
                    if !included(*block) {
                        continue;
                    }
                    let rect = self.block_rect(*block, state[*block]);
                    (rect.x0 + rect.x1, rect.y0 + rect.y1)
                }
                End::Io { center } => *center,
            };
            low = (low.0.min(point.0), low.1.min(point.1));
            high = (high.0.max(point.0), high.1.max(point.1));
            ends += 1;
        }
        if ends < 2 {
            return Ok(None);
        }
        let span = high
            .0
            .checked_sub(low.0)
            .and_then(|dx| dx.checked_add(high.1.checked_sub(low.1)?))
            .ok_or_else(|| overflow(&net.name))?;
        Ok(Some(span))
    }

    /// The objective terms of the blocks `included` names, and of their
    /// nets; an endpoint of a block left out does not count.
    pub fn cost_with(&self, state: &[Placed], included: impl Fn(usize) -> bool) -> Result<Cost> {
        let mut cost = Cost::default();
        let mut envelope: Option<Rect> = None;
        for (block, &placed) in state.iter().enumerate() {
            if !included(block) {
                continue;
            }
            let rect = self.block_rect(block, placed);
            match &mut envelope {
                None => envelope = Some(rect),
                Some(box_) => box_.include(&rect),
            }
        }
        if let Some(envelope) = envelope {
            cost.area = envelope.area();
        }
        for net in &self.nets {
            if let Some(hpwl) = self.net_half_perimeter(net, state, &included)? {
                let sum = if net.io {
                    &mut cost.io
                } else {
                    &mut cost.inter
                };
                *sum = sum
                    .checked_add(hpwl)
                    .ok_or_else(|| overflow("total HPWL"))?;
            }
        }
        Ok(cost)
    }

    /// The `Position` of hard block `block` placed at `placed`.
    pub fn position(&self, block: usize, placed: Placed) -> Position {
        let (x, y) = self.location(placed);
        Position {
            location: (dbu(x), dbu(y)),
            orientation: self.blocks[block].choices[placed.choice]
                .orientation
                .unwrap_or(Orientation::N),
        }
    }

    /// What the placement violates, as an area in squared DBU: the area the
    /// blocks share, with each other, with a fixed footprint, a keep-out or
    /// another block's halo; and the site area a
    /// fence lacks for its members. Zero exactly when the placement is
    /// feasible.
    pub fn penalty(&self, state: &[Placed]) -> Result<i128> {
        let rects: Vec<Rect> = state
            .iter()
            .enumerate()
            .map(|(block, &placed)| self.block_rect(block, placed))
            .collect();
        let halos: Vec<Option<Rect>> = state
            .iter()
            .enumerate()
            .map(|(block, &placed)| self.halo_rect(block, placed))
            .collect();
        let mut penalty = 0_i128;
        for (i, rect) in rects.iter().enumerate() {
            let grown = halos[i].unwrap_or(*rect);
            let mut add = |area| -> Result<()> {
                penalty = penalty
                    .checked_add(area)
                    .ok_or_else(|| overflow("overlap penalty"))?;
                Ok(())
            };
            for taken in &self.fixed {
                add(grown.shared(taken))?;
            }
            for taken in self.keep_outs.iter().chain(&rects[..i]) {
                add(rect.shared(taken))?;
            }
            for (other, halo) in halos.iter().enumerate() {
                if other != i {
                    if let Some(halo) = halo {
                        add(halo.shared(rect))?;
                    }
                }
            }
            let missing = self.fence_sites(i, *rect).shortfall;
            add(missing
                .checked_mul(self.site_area)
                .ok_or_else(|| overflow("capacity penalty"))?)?;
        }
        Ok(penalty)
    }

    /// The design with the placement applied; see [`super::floorplan`].
    pub fn apply(&self, state: &[Placed]) -> Design {
        let mut design = self.design.clone();
        for (index, block) in self.blocks.iter().enumerate() {
            let placed = state[index];
            let rect = self.block_rect(index, placed);
            let location = (dbu(rect.x0), dbu(rect.y0));
            match &block.kind {
                Kind::Hard {
                    component, halo, ..
                } => {
                    let entry = &mut design.components[*component];
                    entry.placement = Placement::Fixed(self.position(index, placed));
                    entry.options.halo = *halo;
                }
                Kind::Soft { module, .. } => {
                    let name = &self.request.soft[*module].name;
                    design.regions.push(Region {
                        name: name.clone(),
                        rects: vec![[location, (dbu(rect.x1), dbu(rect.y1))]],
                        kind: Some(RegionKind::Fence),
                    });
                    design.groups.push(Group {
                        name: name.clone(),
                        members: self.request.soft[*module].members.clone(),
                        region: Some(name.clone()),
                    });
                }
            }
        }
        design
    }

    /// The number of grid cells of block `block` over its choices.
    pub fn cells(&self, block: usize) -> u128 {
        self.blocks[block]
            .choices
            .iter()
            .map(|choice| u128::from(choice.xs.len()) * u128::from(choice.ys.len()))
            .fold(0_u128, u128::saturating_add)
    }

    /// The number of prefixes of a placement over all blocks, the nodes of
    /// the exhaustive search's tree, saturating.
    pub fn nodes(&self) -> u128 {
        let mut nodes = 1_u128;
        let mut level = 1_u128;
        for block in 0..self.blocks.len() {
            level = level.saturating_mul(self.cells(block));
            nodes = nodes.saturating_add(level);
        }
        nodes
    }
}

/// The die as a rectangle.
fn die_rect(design: &Design) -> Result<Rect> {
    let die = design.die_area.as_ref().ok_or(InputError::UnsupportedDie)?;
    let Some(envelope) = envelope_of(die) else {
        return Err(InputError::UnsupportedDie.into());
    };
    let rectangular = match die.points.len() {
        2 => true,
        _ => is_rectangle(&die.points, envelope),
    };
    if !rectangular {
        return Err(InputError::UnsupportedDie.into());
    }
    Ok(Rect::new(
        i128::from(envelope.x0),
        i128::from(envelope.y0),
        i128::from(envelope.x1),
        i128::from(envelope.y1),
    ))
}

fn envelope_of(die: &DieArea) -> Option<Envelope> {
    let x0 = die.points.iter().map(|p| p.0).min()?;
    let x1 = die.points.iter().map(|p| p.0).max()?;
    let y0 = die.points.iter().map(|p| p.1).min()?;
    let y1 = die.points.iter().map(|p| p.1).max()?;
    Some(Envelope::new(x0, y0, x1, y1))
}

/// The one site the rows name, in DEF database units, and the rows on the
/// grid in order of row index then x, read and checked as the legalizer
/// reads them.
fn read_rows<'a>(
    design: &'a Design,
    technology: &'a Technology,
) -> Result<(&'a str, Site, Vec<GridRow>)> {
    let site = design
        .rows
        .first()
        .map(|row| row.site.as_str())
        .ok_or(InputError::MixedRowSites)?;
    if design.rows.iter().any(|row| row.site != site) {
        return Err(InputError::MixedRowSites.into());
    }
    let (mut sites, placed) =
        legalize::placement_rows(design, technology).map_err(|error| row_error(error, site))?;
    let found = sites.pop().ok_or(InputError::MixedRowSites)?;
    let (site_width, row_height) = (found.width, found.height);
    let (grid_x, grid_y) = design.rows[0].origin;
    let mut rows = Vec::with_capacity(placed.len());
    for (row, read) in design.rows.iter().zip(placed) {
        debug_assert_eq!(read.site, 0);
        let Some(orientation) = HORIZONTAL.iter().position(|&o| o == read.orientation) else {
            return Err(InputError::RowUnsupported {
                row: row.name.clone(),
            }
            .into());
        };
        let dx = i128::from(read.x) - i128::from(grid_x);
        let dy = i128::from(read.y) - i128::from(grid_y);
        if dx % i128::from(site_width) != 0 || dy % i128::from(row_height) != 0 {
            return Err(InputError::RowOffGrid {
                row: row.name.clone(),
            }
            .into());
        }
        rows.push(GridRow {
            sy: i64::try_from(dy / i128::from(row_height)).map_err(|_| overflow(&row.name))?,
            y: read.y,
            x: read.x,
            sites: read.count,
            orientation,
            blocked: Vec::new(),
        });
    }
    rows.sort_unstable_by_key(|row| (row.sy, row.x));
    Ok((site, found, rows))
}

/// The legalizer's refusal of a row or of the rows' `site`.
fn row_error(error: LegalizeError, site: &str) -> FloorplanError {
    match error {
        LegalizeError::MissingUnits => InputError::MissingUnits,
        LegalizeError::UnsupportedRow { row, .. } => InputError::RowUnsupported { row },
        LegalizeError::UnknownSite { site, .. } => InputError::UnknownSite { site },
        LegalizeError::DuplicateSite { site } => InputError::DuplicateSite { site },
        LegalizeError::EmptySite { site } => InputError::EmptySite { site },
        LegalizeError::InexactScale { subject } => InputError::InexactScale { subject },
        _ => overflow(site),
    }
    .into()
}

fn footprint_rect(position: Position, size: (i128, i128)) -> Result<Rect> {
    let [low, high] = footprint(position.location, position.orientation, size);
    let coordinate = |value: i128| i64::try_from(value).map_err(|_| overflow("a footprint"));
    Ok(Rect::new(
        i128::from(coordinate(low.0)?),
        i128::from(coordinate(low.1)?),
        i128::from(coordinate(high.0)?),
        i128::from(coordinate(high.1)?),
    ))
}

fn macro_geometry<'a>(
    macros: &HashMap<&str, Option<&'a crate::lef::Macro>>,
    scale: &Scale,
    component: &str,
    model: &str,
) -> Result<MacroGeometry<'a>> {
    let macro_ = macros
        .get(model)
        .copied()
        .flatten()
        .ok_or_else(|| InputError::UnknownMacro {
            component: component.to_owned(),
            model: model.to_owned(),
        })?;
    scale.macro_geometry(macro_).map_err(|diagnostic| {
        if diagnostic.code == Code::MacroWithoutSize {
            InputError::MacroWithoutSize {
                model: model.to_owned(),
            }
            .into()
        } else {
            InputError::InexactScale {
                subject: diagnostic.subject,
            }
            .into()
        }
    })
}

fn halo_error(error: LegalizeError, component: &str) -> FloorplanError {
    match error {
        LegalizeError::NegativeHalo { .. } => InputError::NegativeHalo {
            component: component.to_owned(),
        }
        .into(),
        _ => overflow(component).into(),
    }
}

fn overflow(subject: &str) -> InputError {
    InputError::Overflow {
        subject: subject.to_owned(),
    }
}

/// Records that `block` names `component`, or reports who named it first.
fn claim(
    owner: &mut [Option<(String, bool)>],
    component: usize,
    name: &str,
    block: &str,
    module: bool,
) -> Result<()> {
    match &owner[component] {
        Some((_, false)) => {
            return Err(InputError::DuplicateBlock {
                component: name.to_owned(),
            }
            .into());
        }
        Some((first, true)) => {
            return Err(InputError::MemberTwice {
                component: name.to_owned(),
                first: first.clone(),
                second: block.to_owned(),
            }
            .into());
        }
        None => owner[component] = Some((block.to_owned(), module)),
    }
    Ok(())
}

impl Straps {
    fn none() -> Self {
        Self { x: None, y: None }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn required_sites_is_exact() {
        let site = 400_000_i128;
        assert_eq!(required_sites(400_000, site, 1.0), 1);
        assert_eq!(required_sites(400_001, site, 1.0), 2);
        // 0.7 is not a binary fraction: it is a hair below 7/10, so three
        // sites fall short of 840000 and two fall short of 560000.
        assert_eq!(required_sites(800_001, site, 0.7), 3);
        assert_eq!(required_sites(840_000, site, 0.7), 4);
        assert_eq!(required_sites(839_999, site, 0.7), 3);
        assert_eq!(required_sites(560_000, site, 0.7), 3);
        assert_eq!(required_sites(559_999, site, 0.7), 2);
        // 0.75 is exact.
        assert_eq!(required_sites(600_000, site, 0.75), 2);
        assert_eq!(required_sites(600_001, site, 0.75), 3);
        assert_eq!(required_sites(1, site, 1e-300), u128::MAX);
        assert_eq!(required_sites(0, site, 0.5), 0);
        // The shift must not drop the numerator's high bits.
        let tiny = 2.0_f64.powi(-70);
        assert_eq!(required_sites(800_000, site, tiny), 1 << 71);
        assert_eq!(required_sites(800_000, site, tiny * tiny), u128::MAX);
    }

    #[test]
    fn positions_follow_the_strap() {
        // A grid 200 apart from 0 and straps 1000 apart from 200 share the
        // coordinates 200, 1200, 2200, ...: sites 1, 6, 11, 16.
        let strap = Some(Strap {
            pitch: 1000,
            phase: 200,
        });
        let positions = |lo, hi, origin, pitch, strap| {
            super::positions(lo, hi, origin, pitch, strap)
                .map(|found| found.iter().collect::<Vec<_>>())
        };
        assert_eq!(positions(0, 6, 0, 200, strap), Ok(vec![1, 6]));
        assert_eq!(positions(0, 20, 0, 200, strap), Ok(vec![1, 6, 11, 16]));
        // Straps 600 apart from 200 share 200 and -400 with the grid.
        let odd = Some(Strap {
            pitch: 600,
            phase: 200,
        });
        assert_eq!(positions(-2, 3, 0, 200, odd), Ok(vec![-2, 1]));
        // Straps 300 apart from 50 never meet a coordinate of the grid.
        let clash = Some(Strap {
            pitch: 300,
            phase: 50,
        });
        assert!(positions(0, 10, 0, 200, clash).is_err());
        // A strap whose pitch is the site pitch meets every site.
        let every = Some(Strap {
            pitch: 200,
            phase: 1600,
        });
        assert_eq!(positions(0, 3, 1600, 200, every), Ok(vec![0, 1, 2, 3]));
        assert_eq!(positions(3, 2, 0, 200, None), Ok(vec![]));
    }
}
