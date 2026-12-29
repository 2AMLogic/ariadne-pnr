//! Well-tap insertion; see [`tap`](super::tap()).

use super::abacus::free_intervals;
use super::fill::names::{Names, TAPS};
use super::fill::{read_fillers, runs, FillError, Misfit};
use super::regions::join;
use super::{orientation_fits_row, overlap_witnesses, LegalizeError, Model, Rect, Scale};
use crate::def::{Component, ComponentOptions, ComponentSource, Design, Placement, Position};
use crate::lef::{CoreSubclass, MacroClass, Technology};
use crate::metrics::json::Writer;
use std::collections::{BTreeMap, VecDeque};
use std::fmt;

/// The schema of [`TapReport::to_json`].
pub const TAP_SCHEMA: &str = "ariadne-pnr/tap/1";

/// The most rows a [`TapReport`] lists. The counts stay exact.
pub const MAX_TAP_ROWS: usize = 256;

/// The longest row [`tap`] takes, in sites.
pub const MAX_TAP_ROW_SITES: i64 = 1 << 22;

/// Why [`tap`] added nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TapError {
    /// The maximum distance is not positive.
    InvalidDistance {
        distance: i64,
    },
    UnknownMacro {
        model: String,
    },
    /// The library declares the macro more than once.
    DuplicateMacro {
        model: String,
    },
    /// The macro does not declare `CLASS CORE WELLTAP`.
    NotWellTap {
        model: String,
    },
    /// The macro has a pin that is neither `USE POWER` nor `USE GROUND`.
    SignalPin {
        model: String,
        pin: String,
    },
    DoesNotFit {
        model: String,
        misfit: Misfit,
    },
    /// The row has more than [`MAX_TAP_ROW_SITES`] sites.
    RowTooLong {
        row: String,
    },
    /// No choice of legal tap sites brings every point of the row, from
    /// `x0` to `x1`, within the distance of a tap.
    Uncovered {
        row: String,
        x0: i64,
        x1: i64,
    },
    /// The design cannot be read.
    Legalize(LegalizeError),
}

impl fmt::Display for TapError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidDistance { distance } => {
                write!(f, "the maximum tap distance {distance} is not positive")
            }
            Self::UnknownMacro { model } => write!(f, "unknown tap macro {model}"),
            Self::DuplicateMacro { model } => {
                write!(f, "the library declares macro {model} more than once")
            }
            Self::NotWellTap { model } => {
                write!(f, "tap macro {model} must declare CLASS CORE WELLTAP")
            }
            Self::SignalPin { model, pin } => {
                write!(f, "tap macro {model} has the signal pin {pin}")
            }
            Self::DoesNotFit { model, misfit } => {
                let reason = match misfit {
                    Misfit::NoSize => "it declares no SIZE",
                    Misfit::NoSite => "it names no SITE of the library",
                    Misfit::NoRowOfSite => "no row uses its site",
                    Misfit::Height => "it is not one site high",
                    Misfit::Width => "it is not a whole number of sites wide",
                    Misfit::TooWide => "it is too many sites wide",
                    Misfit::Orientation => "no row takes an orientation it allows",
                };
                write!(f, "tap macro {model} does not fit the rows: {reason}")
            }
            Self::RowTooLong { row } => {
                write!(f, "row {row} has more than {MAX_TAP_ROW_SITES} sites")
            }
            Self::Uncovered { row, x0, x1 } => write!(
                f,
                "row {row} cannot meet the tap distance between x {x0} and {x1}"
            ),
            Self::Legalize(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for TapError {}

impl From<LegalizeError> for TapError {
    fn from(error: LegalizeError) -> Self {
        Self::Legalize(error)
    }
}

impl TapError {
    /// Convert errors from the macro reader shared with [`super::fill()`].
    fn from_macro_error(error: FillError) -> Self {
        match error {
            FillError::UnknownMacro { model } => Self::UnknownMacro { model },
            FillError::DuplicateMacro { model } => Self::DuplicateMacro { model },
            FillError::SignalPin { model, pin } => Self::SignalPin { model, pin },
            FillError::DoesNotFit { model, misfit } => Self::DoesNotFit { model, misfit },
            FillError::Legalize(error) => Self::Legalize(error),
            FillError::NoFillers
            | FillError::IllegalPlacement { .. }
            | FillError::NameClaimed { .. }
            | FillError::WildcardSupplyConflict { .. } => {
                unreachable!("only macros are read")
            }
        }
    }
}

/// The taps of one row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TapRow {
    /// The name of the row.
    pub row: String,
    /// Coverage segments. Each declared row is one continuous segment.
    pub segments: u64,
    /// Taps added to the row.
    pub taps: u64,
}

/// What [`tap`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TapReport {
    /// The tap macro.
    pub model: String,
    /// The maximum distance, in DEF DBU.
    pub max_distance: i64,
    /// Taps added.
    pub taps: u64,
    /// Taps of the macro that the input already held on a row site.
    pub existing_taps: u64,
    /// Rows of the design.
    pub row_count: u64,
    /// The first [`MAX_TAP_ROWS`] of them, in `ROW` order.
    pub rows: Vec<TapRow>,
}

impl TapReport {
    /// The report as JSON of the schema [`TAP_SCHEMA`].
    pub fn to_json(&self) -> String {
        let mut out = String::new();
        let mut w = Writer::new(&mut out);
        w.begin_object();
        w.key("schema");
        w.string(TAP_SCHEMA);
        w.key("macro");
        w.string(&self.model);
        w.key("max_distance");
        w.int(self.max_distance);
        w.key("taps");
        w.int(self.taps);
        w.key("existing_taps");
        w.int(self.existing_taps);
        w.key("row_count");
        w.int(self.row_count);
        w.key("rows");
        w.begin_array();
        for row in &self.rows {
            w.begin_object();
            w.key("row");
            w.string(&row.row);
            w.key("segments");
            w.int(row.segments);
            w.key("taps");
            w.int(row.taps);
            w.end_object();
        }
        w.end_array();
        w.end_object();
        out
    }
}

/// A design with its taps, and what was done.
#[derive(Debug, Clone, PartialEq)]
pub struct Tapped {
    pub design: Design,
    pub report: TapReport,
}

/// A site a tap may start on, as an offset from the start of its row.
#[derive(Debug, Clone, Copy)]
struct Start {
    at: i64,
    /// Whether the input already holds a tap there.
    existing: bool,
    /// The `FENCE` a new tap there lies in.
    fence: Option<usize>,
}

/// The fewest new taps that cover the row, as indices into `starts`, which
/// are inside the row in increasing `at`, one per site. Returns `None` if
/// the candidates cannot cover the row.
///
/// A tap of `width` sites at `a` reaches the sites' points from
/// `a + width - reach` to `a + reach`, where `reach` is the distance in
/// sites. So the first tap has `a + width <= reach`, the last
/// `sites - a <= reach`, and two that follow each other have
/// `b + width - a <= span`, where `span` is twice the distance in sites, and
/// `a + width <= b` so that they do not overlap. All three are exact after
/// rounding the distances down to whole sites.
fn cover(starts: &[Start], sites: i64, width: i64, reach: i128, span: i128) -> Option<Vec<usize>> {
    // Per start, the fewest new taps of a chain ending there and its
    // predecessor.
    let mut best: Vec<Option<(u64, Option<usize>)>> = vec![None; starts.len()];
    // Predecessors still in reach, with increasing counts from the front.
    let mut window: VecDeque<(u64, usize)> = VecDeque::new();
    let mut next = 0;
    let mut end: Option<(u64, usize)> = None;
    for (index, start) in starts.iter().enumerate() {
        let at = i128::from(start.at);
        while next < index && starts[next].at + width <= start.at {
            if let Some((count, _)) = best[next] {
                while window.back().is_some_and(|&(other, _)| other >= count) {
                    window.pop_back();
                }
                window.push_back((count, next));
            }
            next += 1;
        }
        while window
            .front()
            .is_some_and(|&(_, q)| at + i128::from(width) - i128::from(starts[q].at) > span)
        {
            window.pop_front();
        }
        let own = u64::from(!start.existing);
        best[index] = if at + i128::from(width) <= reach {
            // Nothing need come before; an earlier existing tap adds nothing.
            Some((own, None))
        } else {
            window.front().map(|&(count, q)| (count + own, Some(q)))
        };
        if let Some((count, _)) = best[index] {
            if i128::from(sites) - at <= reach && end.is_none_or(|(least, _)| count <= least) {
                end = Some((count, index));
            }
        }
    }
    let mut chain = Vec::new();
    let mut at = Some(end?.1);
    while let Some(index) = at {
        chain.push(index);
        at = best[index].expect("a chain member").1;
    }
    chain.reverse();
    Some(chain)
}

/// Adds well-tap cells of the macro `tap_macro` to `design` so that every
/// point of every declared row is within `max_distance` DEF database units
/// of a tap.
///
/// The input is a floorplan; the taps are appended to `COMPONENTS` as
/// `+ SOURCE DIST + FIXED` entries, so every later stage keeps them in
/// place. Nothing else changes: the supply pins of the taps are connected by
/// the supply-rail stage, [`crate::power::generate`].
///
/// # The distance
///
/// It is measured **along the row**, and only the taps of the same `ROW`
/// count, even where another `ROW` abuts it or lies above or below it. From a
/// point at `x` to a tap over `[a, b]` it is `max(|x - a|, |x - b|)`: the
/// distance to the tap's **farther edge**. LEF does not say where in the cell
/// the well contact is, so this holds wherever it is.
///
/// The requirement extends across each declared row from end to end,
/// including points in blockages, halos and under fixed components. Each
/// declared fragment of a cut row needs coverage from taps in that fragment.
///
/// # Where taps go
///
/// The macro must declare `CLASS CORE WELLTAP`. A new tap starts on a site
/// inside the die and takes the row's orientation or its mirror image about
/// the y axis, as allowed by the macro and site [symmetry](super#orientation).
/// It overlaps no `FIXED` or `COVER` footprint and shares no area with a placement
/// blockage or a `HALO`, `SOFT` ones included. A `PARTIAL` blockage is a cap
/// on movable cells, which a `FIXED` tap is not: it does not keep taps out,
/// and its capacity, taken over the free sites, shrinks by the sites they
/// hold. A new tap lies wholly inside one `FENCE`, whose `+ REGION` it
/// takes, or outside every fence. `PLACED` components are movable and are
/// ignored.
///
/// Each row gets the fewest new taps that cover it. A `FIXED` or `COVER`
/// component of `tap_macro` counts if it fits on the row grid inside the die
/// with an orientation allowed by the row, site and macro. A second run adds
/// no taps.
///
/// Taps take the first compatible unused suffix of `TAP_<n>`, or
/// `ariadne_tap_<n>`, as fillers do.
///
/// # Errors
///
/// A [`TapError`] for a distance that is not positive, a macro that cannot be
/// a tap, a row that no legal taps cover, or an invalid design, including
/// immutable components that overlap.
pub fn tap(
    design: &Design,
    technology: &Technology,
    tap_macro: &str,
    max_distance: i64,
) -> Result<Tapped, TapError> {
    if max_distance <= 0 {
        return Err(TapError::InvalidDistance {
            distance: max_distance,
        });
    }
    design.region_membership().map_err(LegalizeError::from)?;
    let mut model = Model::build(design, technology)?;
    let scale = Scale {
        def: design.scale.ok_or(LegalizeError::MissingUnits)?,
        lef: technology.scale,
    };
    let cell = read_fillers(&mut model, technology, scale, &[tap_macro.to_owned()])
        .map_err(TapError::from_macro_error)?
        .pop()
        .expect("one macro was listed");
    if cell.macro_.class != MacroClass::Core(Some(CoreSubclass::Welltap)) {
        return Err(TapError::NotWellTap {
            model: tap_macro.to_owned(),
        });
    }
    if let Some(row) = (0..model.rows.len()).find(|&r| model.rows[r].count > MAX_TAP_ROW_SITES) {
        return Err(TapError::RowTooLong {
            row: design.rows[row].name.clone(),
        });
    }

    let (obstacles, owners) = model.placed_footprints(false)?;
    if let Some(&(first, second)) = overlap_witnesses(&obstacles, &mut 0).first() {
        let name = |obstacle: usize| design.components[owners[obstacle]].name.clone();
        return Err(LegalizeError::OverlappingObstacles {
            first: name(first),
            second: name(second),
        }
        .into());
    }
    // Rows share no area. The closest origin at this height and at or left
    // of the tap is the only row that can contain its footprint.
    let origins: BTreeMap<_, _> = model
        .rows
        .iter()
        .enumerate()
        .map(|(index, row)| ((row.y, row.x), index))
        .collect();
    let mut candidates = vec![Vec::new(); model.rows.len()];
    let mut existing_taps = 0;
    for (&footprint, &owner) in obstacles.iter().zip(&owners) {
        let component = &design.components[owner];
        if component.model != tap_macro || !model.die.contains(&footprint) {
            continue;
        }
        let (Placement::Fixed(position) | Placement::Cover(position)) = component.placement else {
            continue;
        };
        let Some((_, &index)) = origins.range(..=(footprint.y0, footprint.x0)).next_back() else {
            continue;
        };
        let row = &model.rows[index];
        let site = &model.sites[row.site];
        if row.site == cell.site
            && row.y == footprint.y0
            && model.row_rect(index).contains(&footprint)
            && (footprint.x0 - row.x) % site.width == 0
            && orientation_fits_row(
                row.orientation,
                position.orientation,
                cell.symmetry,
                site.symmetric_y,
            )
        {
            candidates[index].push(Start {
                at: (footprint.x0 - row.x) / site.width,
                existing: true,
                fence: None,
            });
            existing_taps += 1;
        }
    }

    // Keep-outs and occupied sites restrict placement within each row.
    let declared = design.region_indices();
    let mut free = vec![Vec::new(); model.rows.len()];
    let open = free_intervals(&model, model.takes_sites(&obstacles));
    for (run, fence) in runs(design, &declared, &open) {
        if run.sites >= cell.sites {
            free[run.row].push((run, fence));
        }
    }

    let mut names = Names::new(design, &declared, TAPS);
    let mut components = Vec::new();
    let mut rows = Vec::new();
    for (index, (row, mut starts)) in model.rows.iter().zip(candidates).enumerate() {
        let site = &model.sites[row.site];
        let orientation = (row.site == cell.site)
            .then(|| cell.orientation(&model, row.orientation))
            .flatten();
        let reach = i128::from(max_distance) / i128::from(site.width);
        let span = 2 * i128::from(max_distance) / i128::from(site.width);
        let uncovered = || TapError::Uncovered {
            row: design.rows[index].name.clone(),
            x0: row.x,
            x1: row.x + row.count * site.width,
        };
        if orientation.is_some() {
            for &(run, fence) in &free[index] {
                let Ok(spans) = names.spans(&run, fence) else {
                    continue;
                };
                let offset = (run.x - row.x) / site.width;
                // A tap must fit wholly inside one compatible region or
                // have an unbound name. Merge overlapping start ranges
                // only after accounting for the full tap width.
                let start_ranges = spans
                    .into_iter()
                    .map(|(from, until)| (from, until - cell.sites + 1))
                    .collect();
                for (from, until) in join(start_ranges) {
                    starts.extend((from..until).map(|at| Start {
                        at: offset + at,
                        existing: false,
                        fence,
                    }));
                }
            }
        }
        starts.sort_unstable_by_key(|start| start.at);
        let chain = cover(&starts, row.count, cell.sites, reach, span).ok_or_else(uncovered)?;
        let before = components.len();
        for start in chain.into_iter().map(|index| starts[index]) {
            if start.existing {
                continue;
            }
            let x = row.x + start.at * site.width;
            let footprint = Rect {
                x0: x,
                y0: row.y,
                x1: x + cell.sites * site.width,
                y1: row.y + site.height,
            };
            components.push(Component {
                name: names
                    .take(start.fence, &footprint)
                    .map_err(|_| uncovered())?,
                model: tap_macro.to_owned(),
                placement: Placement::Fixed(Position {
                    location: (x, row.y),
                    orientation: orientation.expect("new starts have an orientation"),
                }),
                options: ComponentOptions {
                    source: Some(ComponentSource::Dist),
                    region: start
                        .fence
                        .map(|region| design.regions[region].name.clone()),
                    ..ComponentOptions::default()
                },
            });
        }
        if rows.len() < MAX_TAP_ROWS {
            rows.push(TapRow {
                row: design.rows[index].name.clone(),
                segments: 1,
                taps: (components.len() - before) as u64,
            });
        }
    }

    let report = TapReport {
        model: tap_macro.to_owned(),
        max_distance,
        taps: components.len() as u64,
        existing_taps,
        row_count: model.rows.len() as u64,
        rows,
    };
    let mut tapped = design.clone();
    tapped.components.extend(components);
    Ok(Tapped {
        design: tapped,
        report,
    })
}
