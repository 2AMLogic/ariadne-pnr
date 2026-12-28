//! Well-tap insertion; see [`tap`](super::tap()).

use super::abacus::free_intervals;
use super::fill::names::{Names, TAPS};
use super::fill::{read_fillers, runs, FillError, Misfit};
use super::regions::join;
use super::{flipped, overlap_witnesses, LegalizeError, Model, Rect, Scale, SiteInterval};
use crate::def::{Component, ComponentOptions, ComponentSource, Design, Placement, Position};
use crate::lef::{MacroClass, Technology};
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
    /// No choice of legal tap sites brings every point of this stretch of
    /// the row, from `x0` to `x1`, within the distance of a tap.
    Uncovered {
        row: String,
        x0: i64,
        x1: i64,
    },
    /// Groups claim every name a tap could take for a region it cannot join.
    NameClaimed {
        name: String,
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
            Self::NameClaimed { name } => write!(
                f,
                "a group claims the tap name {name} for a region the tap cannot join"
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

/// The reading of a macro and the naming of cells are shared with [`fill`],
/// whose errors these are.
///
/// [`fill`]: super::fill()
impl From<FillError> for TapError {
    fn from(error: FillError) -> Self {
        match error {
            FillError::UnknownMacro { model } => Self::UnknownMacro { model },
            FillError::DuplicateMacro { model } => Self::DuplicateMacro { model },
            FillError::SignalPin { model, pin } => Self::SignalPin { model, pin },
            FillError::DoesNotFit { model, misfit } => Self::DoesNotFit { model, misfit },
            FillError::NameClaimed { name } => Self::NameClaimed { name },
            FillError::Legalize(error) => Self::Legalize(error),
            FillError::NoFillers
            | FillError::IllegalPlacement { .. }
            | FillError::WildcardSupplyConflict { .. } => {
                unreachable!("only macros are read and names taken")
            }
        }
    }
}

/// The taps of one row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TapRow {
    /// The name of the row.
    pub row: String,
    /// The stretches of the row that were covered one by one.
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

/// The fewest new taps that cover the sites `from..until`, as indices into
/// `starts`, which are in increasing `at`, one per site, and inside the
/// stretch; `None` when no choice covers it.
///
/// A tap of `width` sites at `a` reaches the sites' points from
/// `a + width - reach` to `a + reach`, where `reach` is the distance in
/// sites. So the first tap has `a + width - from <= reach`, the last
/// `until - a <= reach`, and two that follow each other have
/// `b + width - a <= span`, where `span` is twice the distance in sites, and
/// `a + width <= b` so that they do not overlap. All three are exact after
/// rounding the distances down to whole sites.
fn cover(
    starts: &[Start],
    (from, until): (i64, i64),
    width: i64,
    reach: i128,
    span: i128,
) -> Option<Vec<usize>> {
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
        best[index] = if at + i128::from(width) - i128::from(from) <= reach {
            // Nothing need come before; an earlier existing tap adds nothing.
            Some((own, None))
        } else {
            window.front().map(|&(count, q)| (count + own, Some(q)))
        };
        if let Some((count, _)) = best[index] {
            if i128::from(until) - at <= reach && end.is_none_or(|(least, _)| count <= least) {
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

/// Adds well-tap cells of the macro `tap_macro` to the rows of `design`, so
/// that every point of every row a standard cell can take is within
/// `max_distance` DEF database units of a tap.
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
/// A row is covered stretch by stretch. A **stretch** is a maximal run of
/// sites that a standard cell can take or holds: sites inside the die under
/// no macro (a `FIXED` or `COVER` component that is neither `CLASS CORE` nor
/// `ENDCAP`) and no keep-out, plus the sites under the `FIXED` and `COVER`
/// core and end cap cells, keep-out or not. A tap covers points of its own
/// stretch only, since a gap without cells interrupts the wells. Points of a
/// row in no stretch hold no cell and need no tap.
///
/// # Where taps go
///
/// A tap starts on a site of its row and takes the row's orientation or,
/// where the macro's `SYMMETRY` does not allow that, its mirror image about
/// the y axis, as in [legalization](super#orientation). It overlaps no
/// `FIXED` or `COVER` footprint, and shares no area with a placement
/// blockage or a `HALO`, `SOFT` ones included. A `PARTIAL` blockage is a cap
/// on movable cells, which a `FIXED` tap is not: it does not keep taps out,
/// and its capacity, taken over the free sites, shrinks by the sites they
/// hold. A tap lies wholly inside one `FENCE`, whose `+ REGION` it takes, or
/// outside every fence. `PLACED` components are movable and are ignored.
///
/// Each stretch gets the fewest new taps that cover it. A `FIXED` or `COVER`
/// component of `tap_macro` that sits on a site of the row, right side up,
/// counts as a tap, so a second run adds nothing.
///
/// Taps take the first compatible unused suffix of `TAP_<n>`, or
/// `ariadne_tap_<n>`, as fillers do.
///
/// # Errors
///
/// A [`TapError`] for a distance that is not positive, a macro that cannot be
/// a tap, a stretch of a row that no legal taps cover, or a design that
/// cannot be read, including immutable components that overlap.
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
    let mut model = Model::build(design, technology)?;
    let scale = Scale {
        def: design.scale.ok_or(LegalizeError::MissingUnits)?,
        lef: technology.scale,
    };
    let cell = read_fillers(&mut model, technology, scale, &[tap_macro.to_owned()])?
        .pop()
        .expect("one macro was listed");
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
    // The obstacles that hold row cells, and the macros.
    let macros_by_name = technology.macro_index();
    let (mut cells, mut macros) = (Vec::new(), Vec::new());
    for (&footprint, &owner) in obstacles.iter().zip(&owners) {
        let name = design.components[owner].model.as_str();
        let class = macros_by_name
            .get(name)
            .and_then(|&macro_| macro_)
            .expect("the model read every macro")
            .class;
        if name == tap_macro || matches!(class, MacroClass::Core(_) | MacroClass::Endcap(_)) {
            cells.push((footprint, owner));
        } else {
            macros.push(footprint);
        }
    }

    // Site ranges of each row, as offsets from its start.
    let offsets = |interval: &SiteInterval| {
        let from = (interval.x - model.rows[interval.row].x) / interval.site_width;
        (from, from + interval.sites)
    };
    let mut demand = vec![Vec::new(); model.rows.len()];
    let open = model.takes_sites(&macros);
    for interval in free_intervals(&model, open) {
        demand[interval.row].push(offsets(&interval));
    }
    let mut on_die = vec![Vec::new(); model.rows.len()];
    for interval in free_intervals(&model, macros.iter().copied()) {
        on_die[interval.row].push(offsets(&interval));
    }
    let mut existing = vec![BTreeMap::new(); model.rows.len()];
    let mut existing_taps = 0;
    for &(footprint, owner) in &cells {
        for row in 0..model.rows.len() {
            let area = model.row_rect(row);
            if !area.overlaps(&footprint) {
                continue;
            }
            let width = i128::from(model.sites[model.rows[row].site].width);
            let left = i128::from(footprint.x0) - i128::from(area.x0);
            let right = i128::from(footprint.x1) - i128::from(area.x0);
            let held = |x: i128| x.clamp(0, i128::from(model.rows[row].count)) as i64;
            let (from, until) = (
                held(left.div_euclid(width)),
                held(-(-right).div_euclid(width)),
            );
            for &(a, b) in &on_die[row] {
                if from.max(a) < until.min(b) {
                    demand[row].push((from.max(a), until.min(b)));
                }
            }
            let component = &design.components[owner];
            let (Placement::Fixed(position) | Placement::Cover(position)) = component.placement
            else {
                continue;
            };
            if component.model == tap_macro
                && model.rows[row].site == cell.site
                && footprint.y0 == area.y0
                && left >= 0
                && left % width == 0
                && footprint.x1 <= area.x1
                && flipped(position.orientation) == flipped(model.rows[row].orientation)
            {
                existing[row].insert(held(left / width), ());
                existing_taps += 1;
            }
        }
    }

    // The sites a new tap may take.
    let declared = design.region_indices();
    let mut free = vec![Vec::new(); model.rows.len()];
    let taken = free_intervals(&model, model.takes_sites(&obstacles));
    for (run, fence) in runs(design, &declared, &taken) {
        free[run.row].push((offsets(&run), fence));
    }

    let mut names = Names::new(design, &declared, TAPS);
    let mut components = Vec::new();
    let mut rows = Vec::new();
    for (index, row) in model.rows.iter().enumerate() {
        let site = &model.sites[row.site];
        let orientation = (row.site == cell.site)
            .then(|| cell.orientation(&model, row.orientation))
            .flatten();
        let reach = i128::from(max_distance) / i128::from(site.width);
        let span = 2 * i128::from(max_distance) / i128::from(site.width);
        let mut report = TapRow {
            row: design.rows[index].name.clone(),
            segments: 0,
            taps: 0,
        };
        for (from, until) in join(std::mem::take(&mut demand[index])) {
            let mut starts = BTreeMap::new();
            if orientation.is_some() {
                for &((a, b), fence) in &free[index] {
                    for at in a.max(from)..=b.min(until) - cell.sites {
                        starts.insert(at, (false, fence));
                    }
                }
            }
            if from <= until - cell.sites {
                for (&at, ()) in existing[index].range(from..=until - cell.sites) {
                    starts.insert(at, (true, None));
                }
            }
            let starts: Vec<Start> = starts
                .into_iter()
                .map(|(at, (existing, fence))| Start {
                    at,
                    existing,
                    fence,
                })
                .collect();
            let chain =
                cover(&starts, (from, until), cell.sites, reach, span).ok_or_else(|| {
                    TapError::Uncovered {
                        row: report.row.clone(),
                        x0: row.x + from * site.width,
                        x1: row.x + until * site.width,
                    }
                })?;
            report.segments += 1;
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
                    name: names.take(start.fence, &footprint)?,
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
                report.taps += 1;
            }
        }
        if rows.len() < MAX_TAP_ROWS {
            rows.push(report);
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
