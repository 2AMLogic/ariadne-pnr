//! The legality of standard-cell positions as [`crate::place::detail`] reads
//! it: the same rows, free sites, region runs and `PARTIAL` capacities that
//! the legalizer assigns over and the verifier checks.
use super::regions::{owned_intervals, Confinement};
use super::{LegalizeError, Model, Rect};
use crate::def::{Design, Orientation, Placement, RegionMembership};
use crate::geometry::Dbu;
use crate::lef::Technology;
use std::collections::{BTreeMap, BTreeSet};

/// A row and the site it is made of.
pub(crate) struct ViewRow {
    pub site: usize,
    pub x: Dbu,
    pub y: Dbu,
    pub site_width: Dbu,
    pub site_height: Dbu,
    pub symmetric_y: bool,
    pub orientation: Orientation,
}

/// A movable component as it is placed.
pub(crate) struct ViewCell {
    /// Index in `Design::components`.
    pub component: usize,
    pub site: usize,
    pub width: Dbu,
    pub symmetry: [bool; 3],
    /// The region that confines the cell, if any.
    pub class: Option<usize>,
    pub row: usize,
    pub x: Dbu,
    pub orientation: Orientation,
}

/// Half-open x ranges per row, sorted.
pub(crate) type RowRuns = Vec<Vec<(Dbu, Dbu)>>;

/// Per class of cell, and per row with any, sorted half-open x ranges.
pub(crate) type ClassRuns = BTreeMap<Option<usize>, BTreeMap<usize, Vec<(Dbu, Dbu)>>>;

pub(crate) struct View {
    pub rows: Vec<ViewRow>,
    /// The movable components, in `COMPONENTS` order.
    pub cells: Vec<ViewCell>,
    /// Per row, the maximal runs of sites that any cell may take.
    pub segments: RowRuns,
    /// The runs a cell may take, by the class of the cell and then by row.
    /// Only the classes of movable cells, and rows that have a run, are held.
    pub runs: ClassRuns,
    /// Each `PARTIAL` rectangle and its capacity.
    pub caps: Vec<(Rect, i128)>,
}

/// Reads a design whose placement [`super::verify`] accepts.
pub(crate) fn view(
    design: &Design,
    technology: &Technology,
    membership: &RegionMembership,
) -> Result<View, LegalizeError> {
    let model = Model::build(design, technology)?;
    let confinement = Confinement::with(design, membership);
    let owned = owned_intervals(design, &model)?;
    let rows: Vec<ViewRow> = model
        .rows
        .iter()
        .map(|row| {
            let site = &model.sites[row.site];
            ViewRow {
                site: row.site,
                x: row.x,
                y: row.y,
                site_width: site.width,
                site_height: site.height,
                symmetric_y: site.symmetric_y,
                orientation: row.orientation,
            }
        })
        .collect();

    let per_row = |intervals: &mut dyn Iterator<Item = super::SiteInterval>| {
        let mut runs: BTreeMap<usize, Vec<(Dbu, Dbu)>> = BTreeMap::new();
        for interval in intervals {
            let end = interval.x + interval.sites * interval.site_width;
            runs.entry(interval.row)
                .or_default()
                .push((interval.x, end));
        }
        for row in runs.values_mut() {
            row.sort_unstable();
            row.dedup_by(|next, last| {
                let joins = next.0 <= last.1;
                if joins {
                    last.1 = last.1.max(next.1);
                }
                joins
            });
        }
        runs
    };
    let mut segments: RowRuns = vec![Vec::new(); rows.len()];
    for (row, runs) in per_row(&mut owned.iter().map(|piece| piece.interval)) {
        segments[row] = runs;
    }

    let mut order: Vec<usize> = (0..rows.len()).collect();
    order.sort_unstable_by_key(|&row| (rows[row].y, rows[row].x));
    let mut cells = Vec::new();
    for (index, component) in design.components.iter().enumerate() {
        let Placement::Placed(position) = component.placement else {
            continue;
        };
        let (site, _) = model.movable(index)?;
        let footprint = model.footprint(index, position)?;
        // Rows share no area, so at most one row of this y holds the corner.
        let corner = (footprint.y0, footprint.x0);
        let after = order.partition_point(|&row| (rows[row].y, rows[row].x) <= corner);
        let row = order[after - 1];
        cells.push(ViewCell {
            component: index,
            site,
            width: footprint.x1 - footprint.x0,
            symmetry: model.cells[index].symmetry,
            class: confinement.confined[index],
            row,
            x: footprint.x0,
            orientation: position.orientation,
        });
    }
    let classes: BTreeSet<Option<usize>> = cells.iter().map(|cell| cell.class).collect();
    let runs = classes
        .into_iter()
        .map(|class| {
            let runs = per_row(&mut confinement.runs(&owned, class).into_iter());
            (class, runs)
        })
        .collect();
    let caps = model
        .partials
        .iter()
        .map(|partial| (partial.rect, partial.capacity))
        .collect();
    Ok(View {
        rows,
        cells,
        segments,
        runs,
        caps,
    })
}
