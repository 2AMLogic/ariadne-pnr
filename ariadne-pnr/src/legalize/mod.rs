//! Row legalization of standard cells and an independent placement verifier.
//!
//! [`legalize`] moves every movable component of a DEF design, `PLACED` or
//! unplaced, onto legal row sites near continuous target positions. `FIXED`
//! and `COVER` components and every other record stay as they were, and the
//! input is never modified: a failure returns a [`LegalizeError`] and no
//! placement. [`verify`] checks any placement against the same rows. It
//! shares the reading of the inputs with the legalizer, but neither its free
//! intervals nor its assignment, so each can be tested against the other.
//! [`site_intervals`] lists the free sites of the rows and
//! [`empty_site_intervals`] those no placed footprint occupies.
//!
//! # Sources
//!
//! Row assignment and the cluster recurrence follow P. Spindler,
//! U. Schlichtmann and F. M. Johannes, “Abacus: Fast Legalization of Standard
//! Cell Circuits with Minimal Movement”, International Symposium on Physical
//! Design (ISPD), 2008. Rows, sites, orientations and footprints follow the
//! *LEF/DEF 5.8 Language Reference*: DEF “Rows”, “Components” and “Die Area”;
//! LEF “Site” and “Macro” (`ORIGIN`, `SIZE`, `SYMMETRY`, `SITE`).
//!
//! # Geometry
//!
//! All geometry is exact, in DEF database units. LEF dimensions are converted
//! at the two files' scales, and a dimension without an exact DEF value is
//! [`LegalizeError::InexactScale`]. Rectangles are half-open ([`Rect`]), so
//! footprints that share an edge do not overlap.
//!
//! A component's footprint is its macro's `SIZE` box, shifted by `ORIGIN` so
//! that its lower left corner is at zero, turned by the DEF orientation, and
//! then placed with the lower left corner of the turned box at the DEF
//! location. `ORIGIN` therefore moves the pins inside the box and not the
//! box. The footprint comes from the one orientation transform that the
//! metrics use, so a blocker and a density footprint cannot disagree. A
//! `SIZE` with a negative width or height is [`LegalizeError::NegativeSize`]
//! for every component of that macro, movable or immutable.
//!
//! A row is supported when it is horizontal (`DO n BY 1`), its x `STEP`
//! equals the site width, its orientation is `N`, `FN`, `FS` or `S`, and it
//! shares no area with another row. A row may leave out `STEP`, and without
//! `DO` it is one site. A `STEP` needs its `DO` count and both spacings, as
//! in the DEF syntax. The legal sites of a row are those that lie inside
//! the rectangular die and meet no `FIXED` or `COVER` footprint. An
//! obstacle blocks every site it shares area with, so an off-grid obstacle
//! blocks the sites it cuts into, and a tall one blocks every row it
//! crosses. [`site_intervals`] returns the maximal runs of free sites.
//! If two immutable footprints overlap, [`legalize`] returns
//! [`LegalizeError::OverlappingObstacles`] with both component names.
//!
//! A component names its macro, and a row or a macro names its site. The
//! LEF reader refuses a second declaration of either name, but a library
//! built in memory can hold one, and the two may differ in size. A macro
//! that a component uses, or a site that a row or such a macro uses, is
//! therefore [`LegalizeError::DuplicateMacro`] or
//! [`LegalizeError::DuplicateSite`] when the library declares it more than
//! once, whatever the order of the declarations. A repeated name that
//! nothing in the design uses is not read.
//!
//! # Orientation
//!
//! A macro may take the orientations that its `SYMMETRY` generates from `N`:
//! `X` adds the mirror image `FS`, `Y` adds `FN`, and `R90` adds the quarter
//! turns. In a row of orientation `O` a cell takes `O` when its macro allows
//! it. Otherwise, when the site has `SYMMETRY Y` and the macro allows it, the
//! cell takes `O` mirrored about the y axis (`N` with `FN`, `FS` with `S`).
//! A cell is never turned upside down relative to its row, which would swap
//! its power rails, so site `SYMMETRY X` is not used. Rows that alternate
//! `N` and `FS` therefore give cells that alternate with them.
//!
//! # Objective and algorithm
//!
//! A target is the wanted lower left corner of a cell's footprint, in DEF
//! database units. The objective is the unweighted squared displacement,
//! `sum((x - x_target)^2 + (y - y_target)^2)`. [`Stats`] also reports the L1
//! displacement.
//!
//! Cells are taken in increasing target x, then target y, then name. Each is
//! tried at the end of free intervals of its site, nearest rows first, and
//! committed to the cheapest. The cost of a trial is the squared y distance
//! to the row plus the increase in the interval's optimal squared x
//! displacement, which counts the cells that the new one pushes aside. That
//! increase is at least the squared distance from the target to the
//! interval, so a row is not tried once its y distance alone reaches the
//! best cost, and within a row an interval is not tried once its distance in
//! x does. Equal costs keep the candidate tried first: the nearer row, the
//! lower row at equal distance, then the nearer interval, the left one at
//! equal distance.
//!
//! Within an interval the cells keep their order and abut in clusters, as in
//! Abacus. A cluster of `e` cells stores the sum `q` of their target x
//! coordinates after subtracting each cell's offset in the cluster. Its
//! optimal start is `q / e` clamped to the interval. When clusters overlap,
//! the second starts one first-cluster width `w` after the first, so their
//! merged sum is `q1 + q2 - e2 * w` and their weights add.
//!
//! An append charges the new cell's initial displacement. Each merge adds
//! the change in cost for moving each participating cluster from its current
//! start `s` by `d`, namely `d * (e*d + 2*(e*s - q))`. This follows by
//! expanding the difference of the two squared-displacement objectives.
//!
//! Integer DBUs and finite binary floating-point targets have exact rational
//! representations. Trial costs, cluster sums and bounded starts use these
//! rationals through the final rounding to the nearest site, half a site
//! rounding up. Rounding is monotone, so clusters stay in order and apart,
//! and the result minimises squared displacement over on-site placements of
//! that interval in that order: the optimum of this ordered problem is a
//! maximum over minima of block means, and a monotone rounding commutes with
//! both. Displacement statistics are reported in floating point.
//!
//! # Regions
//!
//! A `FENCE` or inclusive region, one without `+ TYPE`, confines the
//! movable cells assigned to it, by the `+ REGION` of the component or of a
//! group that names them ([`Design::region_membership`](crate::Design::region_membership)).
//! The free site intervals are cut where their ownership changes
//! ([`owned_site_intervals`]): a site lies in a region when the union of its
//! rectangles contains it, a site that a fence only partly covers or a row it
//! cuts across takes no cell, a confined cell is assigned only inside its own
//! region, and no cell inside a fence that is not its own. A footprint may
//! span a change of ownership when every site it takes admits it. The members
//! of each region are assigned in turn, in `REGIONS` order, before the cells
//! no region confines, which then take the sites left over. The rows must
//! have the sites the members need, or the result is
//! [`LegalizeError::InsufficientRegionCapacity`], and a run of them as wide as
//! each member, or it is [`LegalizeError::RegionTooNarrow`]. Rectangles are half-open,
//! so a cell that only shares an edge with a fence lies outside it. A
//! `GUIDE` region changes nothing here. [`verify`] checks a placement
//! against the regions' rectangles alone, and [`region_compliance`] measures
//! it. With no region the intervals, the assignment and their order are as
//! the sections above describe.
//!
//! # Limitations
//!
//! - The row assignment is greedy. A cell is appended after the cells
//!   already in an interval and is never revisited, so the result is optimal
//!   for the chosen assignment and order, not across rows. A feasible design
//!   can fail with [`LegalizeError::Unassigned`] when free sites are too
//!   fragmented for a wide cell that comes late.
//! - Movable cells are one row high, a whole number of sites wide, and their
//!   macro names its `SITE`. Taller movable cells are
//!   [`LegalizeError::UnsupportedMultiHeight`]. Tall `FIXED` and `COVER`
//!   components are obstacles.
//! - A die outline that is not a rectangle is
//!   [`LegalizeError::UnsupportedDieArea`]. A rectangle is two opposite
//!   corners, or a ring that follows its perimeter once in either direction.
//! - `COVER` components block sites like `FIXED` ones.
//!
//! # Complexity
//!
//! Take `n` movable cells, `b` immutable components, `r` rows, `i` free
//! intervals and a library of `l` macros with a bounded number of sites.
//! [`Stats`] counts the row trials `R`, the interval trials `T` and the
//! cluster merges `C` of one run. Each overlap check cuts its input rectangles
//! at their distinct y edges. For `p` rectangles and `s` rectangle/slab
//! entries it takes `O((p + s) log(p + s + 1))` time and `O(p + s)` space.
//! Reading the inputs takes `O(n + b + l + r)` time and space plus this check
//! on the rows. Row/slab entries can be quadratic in `r` even for disjoint rows.
//! Legalization also checks the immutable footprints for overlap.
//! Building intervals visits `k` candidate row/obstacle pairs and sorts the
//! blocked ranges within each row, taking `O((r + b + k) log(r + b + 1))`
//! time and `O(r + k)` space. Sorting the movable cells is
//! `O(n log n)` comparisons, and assignment uses `O(n log r + R log i + T + C)`
//! arithmetic operations and comparisons. The cost per rational operation
//! depends on the bit lengths of its numerators and denominators. A cell
//! tries rows outward until a row's distance alone rules it out, so `R` is
//! `O(n r)` and `T` is `O(n i)` in the worst case, which a design with many
//! full intervals near the targets approaches. A trial walks back only
//! through the clusters it merges, and a trial that is not committed leaves
//! them in place, so `C` is `O(T n)` in the worst case. No step enumerates
//! sites or DBUs.
//!
//! After reading the inputs, [`verify`] sorts the rows in `O(r log r)` time,
//! looks up rows in `O(n log(r + 1))` time and runs the overlap check on all
//! placed footprints.

use crate::def::{Design, DieArea, Orientation, Position, RegionError, Row};
use crate::geometry::Dbu;
use crate::lef::{Macro, Symmetry, Technology};
use crate::metrics::geometry::footprint;
use crate::metrics::{is_rectangle, Envelope};
use std::collections::{HashMap, HashSet};
use std::fmt;

mod abacus;
mod regions;
mod verify;

pub(crate) use abacus::legalize_with;
pub use abacus::{empty_site_intervals, legalize, site_intervals, Legalized, SiteInterval, Stats};
pub use regions::{
    check_region_capacity, confinement, owned_site_intervals, region_compliance, Confinement,
    OwnedInterval, RegionCompliance, Regions, MAX_REGIONS,
};
pub(crate) use regions::{check_region_capacity_with, region_compliance_with};
pub(crate) use verify::verify_with;
pub use verify::{verify, Verification, Violation, ViolationKind, MAX_VIOLATIONS};

/// A half-open rectangle in DEF database units: the points with
/// `x0 <= x < x1` and `y0 <= y < y1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x0: Dbu,
    pub y0: Dbu,
    pub x1: Dbu,
    pub y1: Dbu,
}

impl Rect {
    fn is_empty(&self) -> bool {
        self.x0 >= self.x1 || self.y0 >= self.y1
    }

    fn contains(&self, other: &Rect) -> bool {
        self.x0 <= other.x0 && other.x1 <= self.x1 && self.y0 <= other.y0 && other.y1 <= self.y1
    }
}

/// Why a `ROW` statement is outside the supported layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowDefect {
    /// A `DO` count is not positive.
    InvalidCount,
    /// `DO 1 BY n`: the sites are stacked along y.
    Vertical,
    /// The x `STEP` differs from the site width.
    StepNotSiteWidth,
    /// The orientation turns the site by a quarter.
    Rotated,
    /// The row shares area with a row declared before it.
    Overlapping,
}

/// Why a design cannot be legalized or verified. Each names what it is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LegalizeError {
    /// The design has no `UNITS` statement.
    MissingUnits,
    /// The design has no `DIEAREA` statement.
    MissingDieArea,
    /// The die outline is not a rectangle.
    UnsupportedDieArea,
    /// Empty site intervals are undefined with placement blockages.
    UnsupportedPlacementBlockage,
    /// A LEF dimension of `subject` has no exact value in DEF database units.
    InexactScale {
        subject: String,
    },
    /// Geometry of `subject` leaves the signed 64-bit range.
    Overflow {
        subject: String,
    },
    /// The row names a site the library does not declare.
    UnknownSite {
        row: String,
        site: String,
    },
    /// The library declares the site more than once, and a row or the macro
    /// of a component uses it.
    DuplicateSite {
        site: String,
    },
    /// The site has no area.
    EmptySite {
        site: String,
    },
    UnsupportedRow {
        row: String,
        defect: RowDefect,
    },
    /// Two components share the name, so a target for it is ambiguous.
    DuplicateComponent {
        component: String,
    },
    UnknownMacro {
        component: String,
        model: String,
    },
    /// The library declares the macro more than once, and a component uses
    /// it.
    DuplicateMacro {
        model: String,
    },
    /// The macro declares no `SIZE`.
    MissingSize {
        model: String,
    },
    /// The width or the height of the macro's `SIZE` is negative.
    NegativeSize {
        model: String,
    },
    /// The macro of a movable component names no `SITE` of the library.
    MissingSite {
        component: String,
        model: String,
    },
    /// A movable component is taller than its site.
    UnsupportedMultiHeight {
        component: String,
        model: String,
    },
    /// A movable component is not one site high and a whole number of sites
    /// wide, or the legalizer found no row of its site.
    IncompatibleSite {
        component: String,
        model: String,
    },
    /// The legalizer found no row of the component's site that takes an
    /// orientation its macro allows.
    IncompatibleOrientation {
        component: String,
        model: String,
    },
    /// Two immutable footprints share positive area, in declaration order.
    OverlappingObstacles {
        first: String,
        second: String,
    },
    /// A target names no movable component.
    UnknownTarget {
        component: String,
    },
    /// An unplaced component has no target.
    MissingTarget {
        component: String,
    },
    /// A target is not a finite coordinate in the signed 64-bit range, from
    /// `-2^63` up to but not including `2^63`.
    InvalidTarget {
        component: String,
    },
    /// The movable cells of a site need more sites than the rows leave
    /// free and open to them.
    InsufficientCapacity {
        site: String,
        required: i64,
        available: i64,
    },
    /// The members of the region that are cells of the site need more
    /// sites than the region has free inside it.
    InsufficientRegionCapacity {
        region: String,
        site: String,
        required: i64,
        available: i64,
    },
    /// No run of free sites that the component may take in its region is as
    /// wide as the component.
    RegionTooNarrow {
        component: String,
        region: String,
        site: String,
        /// The width of the component, in sites.
        required: i64,
        /// The width of the widest run, in sites.
        available: i64,
    },
    /// No free interval has room left for the component.
    Unassigned {
        component: String,
    },
    /// No free interval of the component's region has room for it.
    UnassignedInRegion {
        component: String,
        region: String,
    },
    /// The regions' membership does not resolve.
    Region(RegionError),
}

impl fmt::Display for LegalizeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingUnits => f.write_str("the design has no UNITS statement"),
            Self::MissingDieArea => f.write_str("the design has no DIEAREA statement"),
            Self::UnsupportedDieArea => f.write_str("the die outline is not a rectangle"),
            Self::UnsupportedPlacementBlockage => {
                f.write_str("empty site intervals do not support placement blockages")
            }
            Self::InexactScale { subject } => write!(
                f,
                "a LEF dimension of {subject} has no exact value in DEF database units"
            ),
            Self::Overflow { subject } => {
                write!(f, "geometry of {subject} leaves the signed 64-bit range")
            }
            Self::UnknownSite { row, site } => write!(f, "row {row} uses unknown site {site}"),
            Self::DuplicateSite { site } => {
                write!(f, "the library declares site {site} more than once")
            }
            Self::EmptySite { site } => write!(f, "site {site} has no area"),
            Self::UnsupportedRow { row, defect } => {
                let reason = match defect {
                    RowDefect::InvalidCount => "has a DO count that is not positive",
                    RowDefect::Vertical => "is vertical",
                    RowDefect::StepNotSiteWidth => "has a STEP other than its site width",
                    RowDefect::Rotated => "turns its site by a quarter",
                    RowDefect::Overlapping => "overlaps an earlier row",
                };
                write!(f, "row {row} {reason}, which is not supported")
            }
            Self::DuplicateComponent { component } => {
                write!(f, "two components are named {component}")
            }
            Self::UnknownMacro { component, model } => {
                write!(f, "component {component} uses unknown macro {model}")
            }
            Self::DuplicateMacro { model } => {
                write!(f, "the library declares macro {model} more than once")
            }
            Self::MissingSize { model } => write!(f, "macro {model} declares no SIZE"),
            Self::NegativeSize { model } => write!(f, "macro {model} has a negative SIZE"),
            Self::MissingSite { component, model } => write!(
                f,
                "macro {model} of movable component {component} names no SITE of the library"
            ),
            Self::UnsupportedMultiHeight { component, model } => write!(
                f,
                "movable component {component} of macro {model} is taller than its site"
            ),
            Self::IncompatibleSite { component, model } => write!(
                f,
                "movable component {component} of macro {model} does not fit a row of its site"
            ),
            Self::IncompatibleOrientation { component, model } => write!(
                f,
                "no row takes an orientation that macro {model} of component {component} allows"
            ),
            Self::OverlappingObstacles { first, second } => {
                write!(f, "immutable components {first} and {second} overlap")
            }
            Self::UnknownTarget { component } => {
                write!(f, "target {component} names no movable component")
            }
            Self::MissingTarget { component } => {
                write!(f, "unplaced component {component} has no target")
            }
            Self::InvalidTarget { component } => {
                write!(f, "the target of component {component} is not a coordinate")
            }
            Self::InsufficientCapacity {
                site,
                required,
                available,
            } => write!(
                f,
                "movable cells need {required} sites of {site} and {available} are free"
            ),
            Self::InsufficientRegionCapacity {
                region,
                site,
                required,
                available,
            } => write!(
                f,
                "the members of region {region} need {required} sites of {site} and {available} are free inside it"
            ),
            Self::RegionTooNarrow {
                component,
                region,
                site,
                required,
                available,
            } => write!(
                f,
                "component {component} of region {region} needs {required} abutting sites of {site} and the widest run inside it has {available}"
            ),
            Self::Unassigned { component } => {
                write!(f, "no free interval has room for component {component}")
            }
            Self::UnassignedInRegion { component, region } => write!(
                f,
                "no free interval of region {region} has room for component {component}"
            ),
            Self::Region(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for LegalizeError {}

impl From<RegionError> for LegalizeError {
    fn from(error: RegionError) -> Self {
        Self::Region(error)
    }
}

/// A LEF site in DEF database units.
struct Site {
    width: Dbu,
    height: Dbu,
    symmetric_y: bool,
}

/// A supported `ROW`: `count` abutting sites from `(x, y)` along x.
struct RowSites {
    site: usize,
    x: Dbu,
    y: Dbu,
    count: i64,
    orientation: Orientation,
}

/// What placement uses of a macro, in DEF database units.
#[derive(Clone, Copy)]
struct Cell {
    size: (Dbu, Dbu),
    /// Index of the macro's `SITE`, if it names one the library declares.
    site: Option<usize>,
    symmetry: [bool; 3],
}

impl Cell {
    /// Whether the macro's `SYMMETRY` allows the orientation: whether the
    /// mirror images and the quarter turn it names generate it from `N`.
    fn allows(&self, orientation: Orientation) -> bool {
        let [x, y, r90] = self.symmetry;
        match orientation {
            Orientation::N => true,
            Orientation::FS => x || (r90 && y),
            Orientation::FN => y || (r90 && x),
            Orientation::S => (x && y) || r90,
            Orientation::W | Orientation::E => r90,
            Orientation::FW | Orientation::FE => r90 && (x || y),
        }
    }
}

/// Whether the orientation turns a cell upside down, which swaps its power
/// rails. `None` for a quarter turn.
fn flipped(orientation: Orientation) -> Option<bool> {
    match orientation {
        Orientation::N | Orientation::FN => Some(false),
        Orientation::S | Orientation::FS => Some(true),
        _ => None,
    }
}

/// Converts LEF database units into DEF database units, exactly.
#[derive(Clone, Copy)]
struct Scale {
    def: i128,
    lef: i128,
}

impl Scale {
    fn convert(self, value: Dbu, subject: &str) -> Result<Dbu, LegalizeError> {
        let scaled = i128::from(value) * self.def;
        if scaled % self.lef != 0 {
            return Err(LegalizeError::InexactScale {
                subject: subject.to_owned(),
            });
        }
        Dbu::try_from(scaled / self.lef).map_err(|_| LegalizeError::Overflow {
            subject: subject.to_owned(),
        })
    }
}

/// The inputs as both the legalizer and the verifier read them.
struct Model<'a> {
    design: &'a Design,
    die: Rect,
    /// The sites that a row or a macro uses, in order of first use.
    sites: Vec<Site>,
    site_names: Vec<&'a str>,
    /// One per `Design::rows` entry.
    rows: Vec<RowSites>,
    /// One per `Design::components` entry.
    cells: Vec<Cell>,
}

impl<'a> Model<'a> {
    fn build(design: &'a Design, technology: &'a Technology) -> Result<Self, LegalizeError> {
        let scale = Scale {
            def: design
                .scale
                .ok_or(LegalizeError::MissingUnits)?
                .dbu_per_micron()
                .into(),
            lef: technology.scale.dbu_per_micron().into(),
        };
        let die = die_rect(
            design
                .die_area
                .as_ref()
                .ok_or(LegalizeError::MissingDieArea)?,
        )?;
        let mut model = Self {
            design,
            die,
            sites: Vec::new(),
            site_names: Vec::new(),
            rows: Vec::with_capacity(design.rows.len()),
            cells: Vec::with_capacity(design.components.len()),
        };
        for row in &design.rows {
            let sites = model.row(row, technology, scale)?;
            model.rows.push(sites);
        }
        let rows: Vec<Rect> = (0..model.rows.len())
            .map(|row| model.row_rect(row))
            .collect();
        if let Some(&(_, later)) = overlap_witnesses(&rows, &mut 0).first() {
            return Err(LegalizeError::UnsupportedRow {
                row: design.rows[later].name.clone(),
                defect: RowDefect::Overlapping,
            });
        }

        // The one macro of each name, or `None` for a name declared again.
        let mut macros: HashMap<&str, Option<&Macro>> =
            HashMap::with_capacity(technology.macros.len());
        for macro_ in &technology.macros {
            macros
                .entry(macro_.name.as_str())
                .and_modify(|unique| *unique = None)
                .or_insert(Some(macro_));
        }
        let mut names = HashSet::with_capacity(design.components.len());
        let mut converted: HashMap<&str, Cell> = HashMap::new();
        for component in &design.components {
            if !names.insert(component.name.as_str()) {
                return Err(LegalizeError::DuplicateComponent {
                    component: component.name.clone(),
                });
            }
            let model_name = component.model.as_str();
            let cell = match converted.get(model_name) {
                Some(&cell) => cell,
                None => {
                    let macro_ = macros
                        .get(model_name)
                        .ok_or_else(|| LegalizeError::UnknownMacro {
                            component: component.name.clone(),
                            model: component.model.clone(),
                        })?
                        .ok_or_else(|| LegalizeError::DuplicateMacro {
                            model: component.model.clone(),
                        })?;
                    let cell = model.cell(macro_, technology, scale)?;
                    converted.insert(model_name, cell);
                    cell
                }
            };
            model.cells.push(cell);
        }
        Ok(model)
    }

    /// The index of site `name`, converted on first use, if the library has
    /// it. A name the library declares more than once is an error.
    fn site(
        &mut self,
        name: &str,
        technology: &'a Technology,
        scale: Scale,
    ) -> Result<Option<usize>, LegalizeError> {
        if let Some(index) = self.site_names.iter().position(|&known| known == name) {
            return Ok(Some(index));
        }
        let mut declared = technology.sites.iter().filter(|site| site.name == name);
        let Some(site) = declared.next() else {
            return Ok(None);
        };
        if declared.next().is_some() {
            return Err(LegalizeError::DuplicateSite {
                site: site.name.clone(),
            });
        }
        let width = scale.convert(site.size.0, &site.name)?;
        let height = scale.convert(site.size.1, &site.name)?;
        if width <= 0 || height <= 0 {
            return Err(LegalizeError::EmptySite {
                site: site.name.clone(),
            });
        }
        self.sites.push(Site {
            width,
            height,
            symmetric_y: site.symmetry.contains(&Symmetry::Y),
        });
        self.site_names.push(&site.name);
        Ok(Some(self.sites.len() - 1))
    }

    fn row(
        &mut self,
        row: &Row,
        technology: &'a Technology,
        scale: Scale,
    ) -> Result<RowSites, LegalizeError> {
        let unsupported = |defect| LegalizeError::UnsupportedRow {
            row: row.name.clone(),
            defect,
        };
        let site =
            self.site(&row.site, technology, scale)?
                .ok_or_else(|| LegalizeError::UnknownSite {
                    row: row.name.clone(),
                    site: row.site.clone(),
                })?;
        let (count, stacked) = row.repeat.map_or((1, 1), |repeat| repeat.count);
        if count < 1 || stacked < 1 {
            return Err(unsupported(RowDefect::InvalidCount));
        }
        if stacked != 1 {
            return Err(unsupported(RowDefect::Vertical));
        }
        let Site { width, height, .. } = self.sites[site];
        let step = row.repeat.and_then(|repeat| repeat.step);
        if count > 1 && step.is_some_and(|(step, _)| step != width) {
            return Err(unsupported(RowDefect::StepNotSiteWidth));
        }
        if flipped(row.orientation).is_none() {
            return Err(unsupported(RowDefect::Rotated));
        }
        let (x, y) = row.origin;
        let fits = count
            .checked_mul(width)
            .and_then(|span| x.checked_add(span))
            .and(y.checked_add(height));
        if fits.is_none() {
            return Err(LegalizeError::Overflow {
                subject: row.name.clone(),
            });
        }
        Ok(RowSites {
            site,
            x,
            y,
            count,
            orientation: row.orientation,
        })
    }

    fn cell(
        &mut self,
        macro_: &Macro,
        technology: &'a Technology,
        scale: Scale,
    ) -> Result<Cell, LegalizeError> {
        let (width, height) = macro_.size.ok_or_else(|| LegalizeError::MissingSize {
            model: macro_.name.clone(),
        })?;
        // A box turned inside out is an empty footprint, which would block
        // no site and overlap nothing. The scales are positive, so the sign
        // is the same in DEF database units.
        if width < 0 || height < 0 {
            return Err(LegalizeError::NegativeSize {
                model: macro_.name.clone(),
            });
        }
        let site = match &macro_.site {
            Some(name) => self.site(name, technology, scale)?,
            None => None,
        };
        Ok(Cell {
            size: (
                scale.convert(width, &macro_.name)?,
                scale.convert(height, &macro_.name)?,
            ),
            site,
            symmetry: [Symmetry::X, Symmetry::Y, Symmetry::R90]
                .map(|symmetry| macro_.symmetry.contains(&symmetry)),
        })
    }

    /// The site of movable component `index` and its width in sites, if it
    /// is a cell this module places: one site high, whole sites wide.
    fn movable(&self, index: usize) -> Result<(usize, i64), LegalizeError> {
        let named = || {
            let component = &self.design.components[index];
            (component.name.clone(), component.model.clone())
        };
        let cell = &self.cells[index];
        let Some(site) = cell.site else {
            let (component, model) = named();
            return Err(LegalizeError::MissingSite { component, model });
        };
        let Site { width, height, .. } = self.sites[site];
        if cell.size.1 > height {
            let (component, model) = named();
            return Err(LegalizeError::UnsupportedMultiHeight { component, model });
        }
        if cell.size.1 != height || cell.size.0 <= 0 || cell.size.0 % width != 0 {
            let (component, model) = named();
            return Err(LegalizeError::IncompatibleSite { component, model });
        }
        Ok((site, cell.size.0 / width))
    }

    /// The footprint of component `index` at `position`.
    fn footprint(&self, index: usize, position: Position) -> Result<Rect, LegalizeError> {
        let (width, height) = self.cells[index].size;
        let [low, high] = footprint(
            position.location,
            position.orientation,
            (width.into(), height.into()),
        );
        let coordinate = |value: i128| {
            Dbu::try_from(value).map_err(|_| LegalizeError::Overflow {
                subject: self.design.components[index].name.clone(),
            })
        };
        Ok(Rect {
            x0: coordinate(low.0)?,
            y0: coordinate(low.1)?,
            x1: coordinate(high.0)?,
            y1: coordinate(high.1)?,
        })
    }

    /// The area of row `index`.
    fn row_rect(&self, index: usize) -> Rect {
        let row = &self.rows[index];
        let site = &self.sites[row.site];
        // `Self::row` checked that both sums fit.
        Rect {
            x0: row.x,
            y0: row.y,
            x1: row.x + row.count * site.width,
            y1: row.y + site.height,
        }
    }
}

/// The die as a rectangle: two opposite corners, or a ring that follows the
/// perimeter of its bounding box once in either direction.
///
/// The order of a ring matters. The four corners of a box taken across a
/// diagonal are a crossed outline, not that box. The ring is judged by the
/// check the metrics use, so both read the same outlines as rectangles: a
/// repeated point or a point inside an edge is allowed, and a ring without
/// area is an empty rectangle, which contains no site.
fn die_rect(die: &DieArea) -> Result<Rect, LegalizeError> {
    let xs = die.points.iter().map(|point| point.0);
    let ys = die.points.iter().map(|point| point.1);
    let (Some(x0), Some(x1), Some(y0), Some(y1)) =
        (xs.clone().min(), xs.max(), ys.clone().min(), ys.max())
    else {
        return Err(LegalizeError::UnsupportedDieArea);
    };
    let rectangular = match die.points.len() {
        0 | 1 => false,
        2 => true,
        _ => is_rectangle(&die.points, Envelope::new(x0, y0, x1, y1)),
    };
    if !rectangular {
        return Err(LegalizeError::UnsupportedDieArea);
    }
    Ok(Rect { x0, y0, x1, y1 })
}

/// Pairs of rectangles that share area, as indices in increasing order.
///
/// The rectangles are cut into the horizontal slabs between their distinct
/// y edges. Within a slab they are taken in increasing `x0`, and each one
/// that starts left of the farthest right edge so far is paired with the
/// rectangle that reaches it. Every rectangle that overlaps an earlier one
/// in a slab is therefore reported with one that it overlaps, though not
/// with all of them, and the result is empty exactly when no two rectangles
/// share area. `tests` counts the comparisons.
fn overlap_witnesses(rects: &[Rect], tests: &mut u64) -> Vec<(usize, usize)> {
    let solid = || {
        rects
            .iter()
            .enumerate()
            .filter(|(_, rect)| !rect.is_empty())
    };
    let mut edges: Vec<Dbu> = solid().flat_map(|(_, rect)| [rect.y0, rect.y1]).collect();
    edges.sort_unstable();
    edges.dedup();
    let mut slabs = vec![Vec::new(); edges.len().saturating_sub(1)];
    for (index, rect) in solid() {
        let first = edges.partition_point(|&edge| edge < rect.y0);
        let end = edges.partition_point(|&edge| edge < rect.y1);
        for slab in &mut slabs[first..end] {
            slab.push(index);
        }
    }
    let mut pairs = Vec::new();
    for slab in &mut slabs {
        slab.sort_unstable_by_key(|&index| (rects[index].x0, index));
        let mut reach: Option<usize> = None;
        for &index in slab.iter() {
            *tests += 1;
            match reach {
                Some(other) if rects[index].x0 < rects[other].x1 => {
                    pairs.push((index.min(other), index.max(other)));
                    if rects[index].x1 > rects[other].x1 {
                        reach = Some(index);
                    }
                }
                _ => reach = Some(index),
            }
        }
    }
    pairs.sort_unstable();
    pairs.dedup();
    pairs
}
