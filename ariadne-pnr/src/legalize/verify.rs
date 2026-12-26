//! The placement verifier shares the input geometry and overlap sweep with
//! the legalizer. It checks the placements independently of the free
//! intervals and row assignment, and a footprint's keep-out hits by
//! comparing rectangles rather than through the blocked sites.
use super::regions::{contains, rects, Confinement};
use super::{flipped, occupy, overlap_witnesses, LegalizeError, Model, Rect};
use crate::def::{Design, Placement};
use crate::lef::Technology;

/// The most violations a [`Verification`] lists. The count stays exact.
pub const MAX_VIOLATIONS: usize = 256;

/// What a placement does wrong.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViolationKind {
    /// The component has no location.
    Unplaced,
    /// The footprint is not inside the die.
    OutsideDie,
    /// The footprint is not inside a row that starts at its lower edge.
    OutsideRow,
    /// The row under the footprint uses another site than the macro.
    WrongSite,
    /// The footprint does not start on a site of its row.
    OffSite,
    /// The orientation swaps the power rails of the row, or the macro or
    /// the site does not allow it.
    WrongOrientation,
    /// The footprint shares area with that of another component.
    Overlap,
    /// The footprint of a movable component shares area with a placement
    /// blockage or with the halo of an immutable component. `other` names
    /// the component of the halo, and is absent for a blockage.
    KeepOut,
    /// The footprint of a movable component shares area with a rectangle
    /// of a `PARTIAL` blockage whose capacity the placed cells that lie in
    /// it exceed. `other` names the blockage and the rectangle.
    PartialDensity,
    /// The component is a member of a `FENCE` or inclusive region and its
    /// footprint is not inside it.
    OutsideRegion,
    /// The component is no member of the `FENCE` region and its footprint
    /// shares area with it.
    InsideFence,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Violation {
    pub kind: ViolationKind,
    /// The component at fault. For an overlap, the one declared first.
    pub component: String,
    /// The other component of an overlap, the owner of a halo hit, the
    /// region named in a region violation, or the blockage and rectangle
    /// of a `PARTIAL` blockage whose capacity is exceeded, as
    /// `blockage {i} rect {n}`.
    pub other: Option<String>,
}

/// What [`verify`] found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verification {
    /// Components with a location, whose footprints were compared.
    pub placed: usize,
    /// Every violation found, listed or not.
    pub violation_count: u64,
    /// The first [`MAX_VIOLATIONS`] violations: those of single components
    /// in declaration order, a component's keep-outs in `BLOCKAGES` then
    /// `COMPONENTS` order, then the capped rectangles whose capacity is
    /// exceeded in `BLOCKAGES` then `RECT` order with the placed cells
    /// that share area with each in declaration order, then the overlaps
    /// in order of their pair.
    pub violations: Vec<Violation>,
    /// Footprint comparisons made by the overlap check.
    pub overlap_tests: u64,
}

impl Verification {
    /// Whether the placement is legal: it has no violation.
    pub fn is_legal(&self) -> bool {
        self.violation_count == 0
    }

    fn record(&mut self, kind: ViolationKind, component: &str, other: Option<&str>) {
        self.violation_count += 1;
        if self.violations.len() < MAX_VIOLATIONS {
            self.violations.push(Violation {
                kind,
                component: component.to_owned(),
                other: other.map(str::to_owned),
            });
        }
    }
}

/// Checks the placement of `design` against its rows, its keep-outs and
/// its library.
///
/// A movable component, one that is `PLACED` or has no location, must lie
/// inside the die and inside one row of its macro's site, start on a site
/// of that row, and take an orientation that keeps its power rails on the
/// row's and that its macro and the site allow. No two footprints may share
/// area, whether `PLACED`, `FIXED` or `COVER`. Footprints that share only
/// an edge are legal. A placed movable footprint must share area with no
/// placement blockage and no halo of a `FIXED` or `COVER` component; each
/// keep-out it meets is one violation. `FIXED` and `COVER` components are
/// otherwise taken as they are, and may lie in a keep-out.
///
/// The area a placed movable footprint shares with a rectangle of a
/// `PARTIAL` blockage counts against the rectangle's capacity, the
/// `maxDensity` percent of the area it shares with the free row sites.
/// When the placed cells fill more than that, every placed movable
/// component that shares area with the rectangle is one
/// [`ViolationKind::PartialDensity`] violation naming it.
///
/// An overlap is reported as a pair. Every component whose footprint
/// overlaps another is named in at least one pair, but not every
/// overlapping pair is listed: within a horizontal slab a footprint is
/// paired with the one that reaches farthest right before it.
///
/// A movable cell that is a member of a `FENCE` or inclusive region lies
/// inside the union of its rectangles, and a movable cell shares no area with
/// a `FENCE` it is no member of; rectangles are half-open. `GUIDE`
/// regions require nothing. The membership is [`Design::region_membership`],
/// and a membership that does not resolve is an error.
///
/// A design that the legalizer cannot read is an error here too, including
/// a movable component that is taller than its site and a keep-out the
/// legalizer cannot honour.
pub fn verify(design: &Design, technology: &Technology) -> Result<Verification, LegalizeError> {
    let membership = design.region_membership()?;
    let model = Model::build(design, technology)?;
    verify_with(&model, &membership)
}

/// [`verify`] over the model of the design that the caller has built, with
/// the region membership already resolved.
pub(crate) fn verify_with(
    model: &Model<'_>,
    membership: &crate::def::RegionMembership,
) -> Result<Verification, LegalizeError> {
    let design = model.design;
    let confinement = Confinement::with(design, membership);
    let regions: Vec<Vec<Rect>> = design.regions.iter().map(rects).collect();
    let mut rows: Vec<(Rect, usize)> = (0..model.rows.len())
        .map(|row| (model.row_rect(row), row))
        .collect();
    rows.sort_unstable_by_key(|(rect, _)| (rect.y0, rect.x0));

    let mut result = Verification {
        placed: 0,
        violation_count: 0,
        violations: Vec::new(),
        overlap_tests: 0,
    };
    let mut footprints = Vec::with_capacity(design.components.len());
    let mut owners = Vec::with_capacity(design.components.len());
    let mut hits = Vec::new();
    // The area the placed cells fill in each `PARTIAL` rectangle, and
    // the placed cells that share area with one.
    let mut occupied = vec![0_i128; model.partials.len()];
    let mut capped: Vec<(usize, Vec<usize>)> = Vec::new();
    for (index, component) in design.components.iter().enumerate() {
        let name = component.name.as_str();
        let position = match component.placement {
            Placement::Unplaced => None,
            Placement::Fixed(position) | Placement::Cover(position) => {
                footprints.push(model.footprint(index, position)?);
                owners.push(index);
                continue;
            }
            Placement::Placed(position) => Some(position),
        };
        let (site, _) = model.movable(index)?;
        let Some(position) = position else {
            result.record(ViolationKind::Unplaced, name, None);
            continue;
        };
        let footprint = model.footprint(index, position)?;
        footprints.push(footprint);
        owners.push(index);
        model.keep_out_hits(footprint, &mut hits);
        for &keep_out in &hits {
            result.record(
                ViolationKind::KeepOut,
                name,
                model.keep_outs[keep_out].halo.as_deref(),
            );
        }
        if !model.partials.is_empty() {
            let mut inside = Vec::new();
            model.partial_hits(footprint, &mut inside);
            for &partial in &inside {
                occupy(&mut occupied[partial], &model.partials[partial], footprint)?;
            }
            capped.push((index, inside));
        }
        let own = confinement.confined[index];
        if let Some(region) = own {
            if !contains(&regions[region], &footprint) {
                result.record(
                    ViolationKind::OutsideRegion,
                    name,
                    Some(&design.regions[region].name),
                );
            }
        }
        for fence in (0..regions.len()).filter(|&r| confinement.exclusive[r] && own != Some(r)) {
            if regions[fence].iter().any(|rect| rect.overlaps(&footprint)) {
                result.record(
                    ViolationKind::InsideFence,
                    name,
                    Some(&design.regions[fence].name),
                );
            }
        }
        if !model.die.contains(&footprint) {
            result.record(ViolationKind::OutsideDie, name, None);
        }
        // Rows share no area, so at most one row of this y holds the corner.
        let corner = (footprint.y0, footprint.x0);
        let after = rows.partition_point(|(rect, _)| (rect.y0, rect.x0) <= corner);
        let under = after
            .checked_sub(1)
            .map(|before| rows[before])
            .filter(|(rect, _)| rect.y0 == footprint.y0 && footprint.x0 < rect.x1);
        let Some((rect, row)) = under else {
            result.record(ViolationKind::OutsideRow, name, None);
            continue;
        };
        let row = &model.rows[row];
        if row.site != site {
            result.record(ViolationKind::WrongSite, name, None);
            continue;
        }
        if !rect.contains(&footprint) {
            result.record(ViolationKind::OutsideRow, name, None);
        }
        let site = &model.sites[site];
        if (footprint.x0 - rect.x0) % site.width != 0 {
            result.record(ViolationKind::OffSite, name, None);
        }
        // The rails stay on the row's when the cell is upside down exactly
        // when the row is. Of the two orientations that do so, the one that
        // is not the row's own is its mirror image about the y axis.
        let orientation = position.orientation;
        let rails = flipped(orientation).is_some_and(|cell| Some(cell) == flipped(row.orientation));
        let allowed = model.cells[index].allows(orientation)
            && (orientation == row.orientation || site.symmetric_y);
        if !(rails && allowed) {
            result.record(ViolationKind::WrongOrientation, name, None);
        }
    }
    result.placed = footprints.len();
    for (partial, region) in model.partials.iter().enumerate() {
        if occupied[partial] <= region.capacity {
            continue;
        }
        let other = format!("blockage {} rect {}", region.blockage, region.nth);
        for &(index, ref inside) in &capped {
            if inside.contains(&partial) {
                result.record(
                    ViolationKind::PartialDensity,
                    &design.components[index].name,
                    Some(&other),
                );
            }
        }
    }
    for (first, second) in overlap_witnesses(&footprints, &mut result.overlap_tests) {
        let name = |footprint: usize| design.components[owners[footprint]].name.as_str();
        result.record(ViolationKind::Overlap, name(first), Some(name(second)));
    }
    Ok(result)
}
