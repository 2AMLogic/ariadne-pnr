//! Row legalization of standard cells and an independent placement verifier.
//!
//! [`legalize`] moves every movable component of a DEF design, `PLACED` or
//! unplaced, onto legal row sites near continuous target positions. `FIXED`
//! and `COVER` components and every other record stay as they were, and the
//! input is never modified: a failure returns a [`LegalizeError`] and no
//! placement. [`verify`] checks any placement against the same rows. It
//! shares the reading of the inputs with the legalizer, but neither its free
//! intervals nor its assignment, so each can be tested against the other.
//! [`site_intervals`] lists the free sites of the rows, those no immutable
//! footprint and no keep-out meets, and [`empty_site_intervals`] those no
//! placed footprint occupies either.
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
//! # Keep-outs
//!
//! A `PLACEMENT` blockage and the halo of an immutable component are
//! keep-outs: no movable footprint may share area with one, in
//! [`site_intervals`], [`legalize`] and [`verify`] alike. A keep-out takes
//! every site it shares area with, as a footprint does, so one that clips
//! a row or covers part of a site takes that site, and a footprint that
//! only touches one is legal. [`keep_outs`] lists the keep-outs of a design
//! with the row area they remove.
//!
//! - A `PLACEMENT` blockage keeps out each of its `RECT` rectangles, hard
//!   and `SOFT` alike: the flag is kept and reported, but nothing relaxes
//!   a soft keep-out yet. `+ PUSHDOWN` and `+ COMPONENT` are
//!   [`LegalizeError::UnsupportedBlockageOption`]; a `+ PARTIAL` blockage
//!   is no keep-out but a cap, the subject of the next section.
//! - The `HALO` of a `FIXED` or `COVER` component keeps out its footprint
//!   grown by the four margins. The margins are the macro's own, so each
//!   follows its side as the footprint is turned and mirrored; the table
//!   of `halo_rect` gives the eight cases. A `HALO` on a movable component
//!   is [`LegalizeError::UnsupportedHalo`] and a negative margin
//!   [`LegalizeError::NegativeHalo`].
//! - A keep-out may overlap another keep-out or an immutable footprint: a
//!   halo that reaches over a neighbouring macro removes nothing more, and
//!   the sites under two keep-outs count once. Only two immutable
//!   footprints that share area are an error.
//!
//! # Partial blockages
//!
//! A `PLACEMENT + PARTIAL maxDensity` blockage caps the movable area
//! inside each of its `RECT` rectangles; every rectangle is a region of
//! its own. A region's *usable area* is the area it shares with the free
//! row sites, those inside the die under no immutable footprint and no
//! keep-out, and its *capacity* is `maxDensity` percent of that, rounded
//! down to a whole squared DBU. A hard exclusion, a halo or a fixed
//! footprint inside the rectangle therefore lowers the capacity and is
//! never charged against it, and a rectangle over nothing but blocked
//! sites has no capacity. A `PLACED` movable footprint is charged the
//! area it shares with the rectangle, so one that straddles the boundary
//! counts for its part inside only, and two rectangles that overlap are
//! each charged the same area and checked one against the other.
//! [`partial_occupancy`] lists every rectangle with its usable area, its
//! capacity and the area the placed cells fill; [`verify`] reports a
//! [`ViolationKind::PartialDensity`] violation for every placed movable
//! component that shares area with a rectangle whose capacity the cells
//! exceed.
//!
//! The legalizer keeps free runs contiguous through cap boundaries. Each
//! trial charges the overlap of the final on-site footprints, including the
//! cells moved by a cluster merge. If a cap rejects or moves the appended
//! cluster, the trial also tries the gaps between existing clusters and
//! keeps the cheapest. A rectangle of 100 percent leaves the assignment
//! unchanged. Before assignment, filling all free area outside a rectangle,
//! or outside a greedily picked set of disjoint rectangles, gives a lower
//! bound on the area needed inside. If a bound or an assignment exceeds the
//! cap, the error is [`LegalizeError::PartialCapacity`] with the blockage,
//! the required area inside it and its capacity.
//!
//! The percentage uses its exact decimal spelling for the capacity. An
//! invalid in-memory value is [`LegalizeError::InvalidPartialDensity`].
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
//! increase without caps is at least the squared distance from the target
//! to the interval, so farther rows and intervals can be skipped once that
//! lower bound reaches the best cost. With caps, moving an earlier cluster
//! may lower its displacement and trials compare the full cost. Equal
//! costs keep the candidate tried first: the nearer row, the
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
//! and in an uncapped interval the result minimises squared displacement
//! over on-site placements in that order: the optimum of this ordered problem is a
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
//! have enough sites in compatible row orientations for the members, or
//! the result is [`LegalizeError::InsufficientRegionCapacity`]. A member
//! without a compatible run as wide as its footprint yields
//! [`LegalizeError::RegionTooNarrow`]. Rectangles are half-open,
//! so a cell that only shares an edge with a fence lies outside it. A
//! `GUIDE` region changes nothing here. [`verify`] checks a placement
//! against the regions' rectangles alone, and [`region_compliance`] measures
//! it. With no region the intervals, the assignment and their order are as
//! the sections above describe.
//!
//! # Limitations
//!
//! - The row assignment is greedy. Cluster trials keep previously assigned
//!   cells in their intervals. A feasible design can fail when a late cell
//!   needs a wider free run or more of a rectangle's budget than remains.
//! - Movable cells are one row high, a whole number of sites wide, and their
//!   macro names its `SITE`. Taller movable cells are
//!   [`LegalizeError::UnsupportedMultiHeight`]. Tall `FIXED` and `COVER`
//!   components are obstacles.
//! - A die outline that is not a rectangle is
//!   [`LegalizeError::UnsupportedDieArea`]. A rectangle is two opposite
//!   corners, or a ring that follows its perimeter once in either direction.
//! - `COVER` components block sites like `FIXED` ones, and carry their
//!   `HALO` like them.
//! - A soft blockage or halo is enforced like a hard one; the flag is kept
//!   for the reports.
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
//! time and `O(r + k)` space; the keep-outs are obstacles among the rest.
//! Sorting the movable cells is `O(n log n)` comparisons, and assignment
//! uses `O(n log r + R log i + T + C)` arithmetic operations and
//! comparisons. The cost per rational operation depends on the bit lengths
//! of its numerators and denominators. A cell tries rows outward until a
//! row's distance alone rules it out (a row under a cap is still visited,
//! and its capped intervals are not ruled out by distance), so `R` is `O(n r)` and `T` is
//! `O(n i)` in the worst case, which a design with many full intervals near
//! the targets approaches. A trial walks back only through the clusters it
//! merges, and a trial that is not committed leaves them in place, so `C`
//! is `O(T n)` in the worst case. Capped trials also check the rectangles
//! touching their runs and may inspect the gaps between clusters. They
//! find permitted starts from rectangle edges and site pitch without
//! enumerating sites or DBUs.
//!
//! After reading the inputs, [`verify`] sorts the rows in `O(r log r)` time,
//! looks up rows in `O(n log(r + 1))` time and runs the overlap check on all
//! placed footprints. With `q` keep-outs, reading them takes `O(q log q)`
//! time, and [`verify`] and [`keep_outs`] compare each placed movable
//! footprint with those whose `y0` lies within the tallest keep-out height
//! of its bottom edge, in `O(n log(q + 1) + c)` time for `c` candidates;
//! [`keep_outs`] also runs the interval sweep once more per kind of
//! keep-out the design has, and never more than four times.

use crate::def::{
    Blockage, Design, DieArea, Halo, Orientation, Placement, PlacementLimit, Position, RegionError,
    Row,
};
use crate::geometry::{Dbu, DbuScale};
use crate::lef::{Macro, Symmetry, Technology};
use crate::metrics::geometry::footprint;
use crate::metrics::{is_rectangle, Envelope};
use dashu_ratio::RBig;
use std::collections::{HashMap, HashSet};
use std::fmt;

mod abacus;
mod regions;
mod verify;

use abacus::free_intervals;
pub(crate) use abacus::legalize_with;
pub use abacus::{empty_site_intervals, legalize, site_intervals, Legalized, SiteInterval, Stats};
pub(crate) use regions::{
    allowed_rows, region_compliance_with, RegionSites, RowCapacity, HORIZONTAL, ORIENTATION_MASKS,
};
pub use regions::{
    check_region_capacity, confinement, owned_site_intervals, region_compliance, Confinement,
    OwnedInterval, RegionCompliance, Regions, MAX_REGIONS,
};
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

    /// Whether the half-open rectangles share positive area.
    fn overlaps(&self, other: &Rect) -> bool {
        self.x0.max(other.x0) < self.x1.min(other.x1)
            && self.y0.max(other.y0) < self.y1.min(other.y1)
    }

    /// The rectangle of two opposite corners, whichever corner comes first.
    fn of_corners([(ax, ay), (bx, by)]: [(Dbu, Dbu); 2]) -> Self {
        Self {
            x0: ax.min(bx),
            y0: ay.min(by),
            x1: ax.max(bx),
            y1: ay.max(by),
        }
    }

    /// The area the rectangle shares with `other`, in squared DBU.
    fn shared_area(&self, other: &Rect) -> i128 {
        (i128::from(self.x1.min(other.x1)) - i128::from(self.x0.max(other.x0))).max(0)
            * (i128::from(self.y1.min(other.y1)) - i128::from(self.y0.max(other.y0))).max(0)
    }

    /// The area the rectangle shares with the sites of `intervals`: every
    /// site of an interval shares the row's height, so the shared area of
    /// an interval is its overlap in x times the row's overlap in y.
    /// `None` where the sum leaves the signed 128-bit range.
    fn usable_area(&self, intervals: &[SiteInterval]) -> Option<i128> {
        intervals.iter().try_fold(0_i128, |sum, interval| {
            let row = Rect {
                x0: interval.x,
                y0: interval.y,
                x1: interval.x + interval.sites * interval.site_width,
                y1: interval.y + interval.site_height,
            };
            sum.checked_add(self.shared_area(&row))
        })
    }
}

/// An area that no movable footprint may share: a rectangle of a
/// `PLACEMENT` blockage, or the halo of an immutable component around its
/// footprint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeepOut {
    pub rect: Rect,
    /// The `SOFT` flag of the blockage or of the halo. A soft keep-out is
    /// enforced like a hard one; the flag is kept for the reports.
    pub soft: bool,
    /// The component whose `HALO` this is; `None` for a placement blockage.
    pub halo: Option<String>,
}

/// What the placement keep-outs of a design remove from its rows and which
/// of its placed cells they hit; see [`keep_outs`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeepOuts {
    /// The keep-outs: the placement blockage rectangles in `BLOCKAGES`
    /// order, then the halos in `COMPONENTS` order.
    pub items: Vec<KeepOut>,
    /// The area of the sites that are free without the keep-outs and not
    /// free with them, in squared DEF database units. A site under two
    /// keep-outs counts once, and a keep-out over an immutable footprint or
    /// outside the die removes nothing.
    pub removed_area: i128,
    /// The same, for the placement blockages alone: measured against the
    /// rows without any keep-out, so a site under a blockage and a halo is
    /// in both this and [`KeepOuts::halo_area`], and once in
    /// [`KeepOuts::removed_area`].
    pub blockage_area: i128,
    /// The same, for the halos alone.
    pub halo_area: i128,
    /// The `PLACED` components whose footprint shares area with a keep-out,
    /// in the placement the design holds.
    pub overlapping: usize,
}

/// One rectangle of a `PARTIAL` placement blockage, its capacity and how
/// much of it the placed cells fill; see [`partial_occupancy`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartialOccupancy {
    /// The blockage, zero-based in `BLOCKAGES`.
    pub blockage: usize,
    /// The rectangle, zero-based among the blockage's `RECT`s.
    pub nth: usize,
    pub rect: Rect,
    /// `maxDensity` as written.
    pub max_density: String,
    /// The area the rectangle shares with the free row sites, in squared
    /// DEF database units.
    pub usable_area: i128,
    /// `maxDensity` percent of the usable area, rounded down.
    pub capacity: i128,
    /// The area the `PLACED` movable footprints share with the rectangle,
    /// in the placement the design holds.
    pub occupied_area: i128,
}

impl PartialOccupancy {
    /// The occupied area over the capacity; zero within the cap.
    pub fn excess(&self) -> i128 {
        self.occupied_area.saturating_sub(self.capacity).max(0)
    }

    /// Whether the placed cells fill more than the capacity.
    pub fn is_exceeded(&self) -> bool {
        self.occupied_area > self.capacity
    }
}

/// An option of a `PLACEMENT` blockage that the legalizer cannot honour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockageOption {
    /// `+ PUSHDOWN`.
    Pushdown,
    /// `+ COMPONENT`: the blockage applies to one component only.
    Component,
}

impl BlockageOption {
    /// The uppercase keyword of the option.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pushdown => "PUSHDOWN",
            Self::Component => "COMPONENT",
        }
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
    /// The placement blockage at `blockage`, zero-based in `BLOCKAGES`,
    /// carries an option the legalizer cannot honour.
    UnsupportedBlockageOption {
        blockage: usize,
        option: BlockageOption,
    },
    /// The placement demand exceeds the capacity of a `PARTIAL` rectangle.
    /// `required` is the area needed inside it and `available` its capacity,
    /// both in squared DEF database units.
    PartialCapacity {
        blockage: usize,
        required: i128,
        available: i128,
    },
    /// A `PARTIAL` blockage has an invalid decimal percentage.
    InvalidPartialDensity {
        blockage: usize,
        density: String,
    },
    /// A movable component carries a `HALO`, which only `FIXED` and `COVER`
    /// components may keep out.
    UnsupportedHalo {
        component: String,
    },
    /// The `HALO` of the component has a negative margin.
    NegativeHalo {
        component: String,
    },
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
    /// Members of the region need more sites than the rows have
    /// available to them in compatible orientations.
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
            Self::UnsupportedBlockageOption { blockage, option } => write!(
                f,
                "placement blockage {blockage} has + {}, which is not supported",
                option.as_str()
            ),
            Self::PartialCapacity {
                blockage,
                required,
                available,
            } => write!(
                f,
                "movable cells need {required} square DBU inside partial blockage {blockage}, whose capacity is {available}"
            ),
            Self::InvalidPartialDensity { blockage, density } => write!(
                f,
                "partial blockage {blockage} has invalid density {density:?}; expected a decimal percentage from 0 to 100"
            ),
            Self::UnsupportedHalo { component } => write!(
                f,
                "the HALO of movable component {component} is not supported"
            ),
            Self::NegativeHalo { component } => {
                write!(f, "the HALO of component {component} has a negative margin")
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
pub(crate) struct Site {
    pub(crate) width: Dbu,
    pub(crate) height: Dbu,
    pub(crate) symmetric_y: bool,
}

/// A supported `ROW`: `count` abutting sites from `(x, y)` along x.
pub(crate) struct RowSites {
    pub(crate) site: usize,
    pub(crate) x: Dbu,
    pub(crate) y: Dbu,
    pub(crate) count: i64,
    pub(crate) orientation: Orientation,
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
        orientation_allowed(self.symmetry, orientation)
    }
}

/// Whether the `SYMMETRY` flags `[x, y, r90]` of a macro allow the
/// orientation: whether the mirror images and the quarter turn they name
/// generate it from `N`.
pub(crate) fn orientation_allowed([x, y, r90]: [bool; 3], orientation: Orientation) -> bool {
    match orientation {
        Orientation::N => true,
        Orientation::FS => x || (r90 && y),
        Orientation::FN => y || (r90 && x),
        Orientation::S => (x && y) || r90,
        Orientation::W | Orientation::E => r90,
        Orientation::FW | Orientation::FE => r90 && (x || y),
    }
}

/// The orientation a cell of `SYMMETRY` flags `symmetry` takes in a row of
/// orientation `row`: the row's own, or its mirror image about the y axis
/// where the site is symmetric.
pub(crate) fn orientation_in_row(
    row: Orientation,
    symmetry: [bool; 3],
    site_symmetric_y: bool,
) -> Option<Orientation> {
    let mirrored = match row {
        Orientation::N => Orientation::FN,
        Orientation::FN => Orientation::N,
        Orientation::S => Orientation::FS,
        Orientation::FS => Orientation::S,
        quarter_turn => quarter_turn,
    };
    if orientation_allowed(symmetry, row) {
        Some(row)
    } else {
        (site_symmetric_y && orientation_allowed(symmetry, mirrored)).then_some(mirrored)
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
    def: DbuScale,
    lef: DbuScale,
}

impl Scale {
    fn convert(self, value: Dbu, subject: &str) -> Result<Dbu, LegalizeError> {
        let wide = self
            .lef
            .convert_to(self.def, i128::from(value))
            .ok_or_else(|| LegalizeError::InexactScale {
                subject: subject.to_owned(),
            })?;
        Dbu::try_from(wide).map_err(|_| LegalizeError::Overflow {
            subject: subject.to_owned(),
        })
    }
}

/// The sites and rows of `design` as the legalizer reads them, in DEF
/// database units, or the first row it refuses.
pub(crate) fn placement_rows(
    design: &Design,
    technology: &Technology,
) -> Result<(Vec<Site>, Vec<RowSites>), LegalizeError> {
    let scale = Scale {
        def: design.scale.ok_or(LegalizeError::MissingUnits)?,
        lef: technology.scale,
    };
    // Row validation is independent of the die boundary.
    let model = Model::with_rows(design, technology, scale, Rect::of_corners([(0, 0); 2]))?;
    Ok((model.sites, model.rows))
}

/// The inputs as both the legalizer and the verifier read them.
pub(super) struct Model<'a> {
    design: &'a Design,
    die: Rect,
    /// The sites that a row or a macro uses, in order of first use.
    sites: Vec<Site>,
    site_names: Vec<&'a str>,
    /// One per `Design::rows` entry.
    rows: Vec<RowSites>,
    /// One per `Design::components` entry.
    cells: Vec<Cell>,
    /// The keep-outs, as [`KeepOuts::items`] orders them.
    keep_outs: Vec<KeepOut>,
    /// The indices in `keep_outs` of those with area, in increasing
    /// `(y0, x0)` of their rectangles.
    keep_out_order: Vec<usize>,
    /// The greatest height of a keep-out, for `keep_out_hits`.
    tallest_keep_out: i128,
    /// The rectangles of the `PARTIAL` blockages, in `BLOCKAGES` then
    /// `RECT` order.
    partials: Vec<Partial>,
    /// The indices in `partials` of those with area, in increasing
    /// `(y0, x0)` of their rectangles.
    partial_order: Vec<usize>,
    /// The greatest height of such a rectangle.
    tallest_partial: i128,
}

/// A rectangle of a `PARTIAL` placement blockage and the capacity the
/// legalizer enforces in it; see the module documentation.
struct Partial {
    blockage: usize,
    nth: usize,
    rect: Rect,
    /// `maxDensity` as written.
    text: String,
    /// `maxDensity` as a fraction of one.
    fraction: RBig,
    /// The area the rectangle shares with the free row sites.
    usable: i128,
    /// The fraction of the usable area, rounded down.
    capacity: i128,
}

impl<'a> Model<'a> {
    fn with_rows(
        design: &'a Design,
        technology: &'a Technology,
        scale: Scale,
        die: Rect,
    ) -> Result<Self, LegalizeError> {
        let mut model = Self {
            design,
            die,
            sites: Vec::new(),
            site_names: Vec::new(),
            rows: Vec::with_capacity(design.rows.len()),
            cells: Vec::new(),
            keep_outs: Vec::new(),
            keep_out_order: Vec::new(),
            tallest_keep_out: 0,
            partials: Vec::new(),
            partial_order: Vec::new(),
            tallest_partial: 0,
        };
        model.read_rows(technology, scale)?;
        Ok(model)
    }

    fn build(design: &'a Design, technology: &'a Technology) -> Result<Self, LegalizeError> {
        let scale = Scale {
            def: design.scale.ok_or(LegalizeError::MissingUnits)?,
            lef: technology.scale,
        };
        let die = die_rect(
            design
                .die_area
                .as_ref()
                .ok_or(LegalizeError::MissingDieArea)?,
        )?;
        let mut model = Self::with_rows(design, technology, scale, die)?;
        model.partials = partial_rects(design)?;
        model.cells.reserve(design.components.len());
        let macros = technology.macro_index();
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
        model.keep_outs = model.read_keep_outs()?;
        model.keep_out_order = (0..model.keep_outs.len())
            .filter(|&k| !model.keep_outs[k].rect.is_empty())
            .collect();
        model
            .keep_out_order
            .sort_unstable_by_key(|&k| (model.keep_outs[k].rect.y0, model.keep_outs[k].rect.x0));
        model.tallest_keep_out = model
            .keep_out_order
            .iter()
            .map(|&k| {
                let rect = model.keep_outs[k].rect;
                i128::from(rect.y1) - i128::from(rect.y0)
            })
            .max()
            .unwrap_or(0);
        if !model.partials.is_empty() {
            // The capacity of each rectangle, over the free sites.
            let (obstacles, _) = model.placed_footprints(false)?;
            let free = free_intervals(&model, model.takes_sites(&obstacles));
            for partial in &mut model.partials {
                let subject = || format!("partial blockage {}", partial.blockage);
                partial.usable = partial
                    .rect
                    .usable_area(&free)
                    .ok_or_else(|| LegalizeError::Overflow { subject: subject() })?;
                let scaled = partial.fraction.clone() * RBig::from(partial.usable);
                partial.capacity = i128::try_from(scaled.floor())
                    .map_err(|_| LegalizeError::Overflow { subject: subject() })?;
            }
            model.partial_order = (0..model.partials.len())
                .filter(|&p| !model.partials[p].rect.is_empty())
                .collect();
            model
                .partial_order
                .sort_unstable_by_key(|&p| (model.partials[p].rect.y0, model.partials[p].rect.x0));
            model.tallest_partial = model
                .partial_order
                .iter()
                .map(|&p| {
                    let rect = model.partials[p].rect;
                    i128::from(rect.y1) - i128::from(rect.y0)
                })
                .max()
                .unwrap_or(0);
        }
        Ok(model)
    }

    /// Reads and checks every row; rows that share area are refused.
    fn read_rows(&mut self, technology: &'a Technology, scale: Scale) -> Result<(), LegalizeError> {
        let design = self.design;
        for row in &design.rows {
            let sites = self.row(row, technology, scale)?;
            self.rows.push(sites);
        }
        let rows: Vec<Rect> = (0..self.rows.len()).map(|row| self.row_rect(row)).collect();
        if let Some(&(_, later)) = overlap_witnesses(&rows, &mut 0).first() {
            return Err(LegalizeError::UnsupportedRow {
                row: design.rows[later].name.clone(),
                defect: RowDefect::Overlapping,
            });
        }
        Ok(())
    }

    /// The keep-outs of the design, in the order [`KeepOuts::items`]
    /// gives, or the first option or attachment the legalizer cannot
    /// honour.
    fn read_keep_outs(&self) -> Result<Vec<KeepOut>, LegalizeError> {
        let mut keep_outs = Vec::new();
        for (index, blockage) in self.design.blockages.iter().enumerate() {
            let Blockage::Placement(blockage) = blockage else {
                continue;
            };
            let unsupported = |option| LegalizeError::UnsupportedBlockageOption {
                blockage: index,
                option,
            };
            let partial = matches!(&blockage.limit, Some(PlacementLimit::Partial(_)));
            let soft = match &blockage.limit {
                None | Some(PlacementLimit::Partial(_)) => false,
                Some(PlacementLimit::Soft) => true,
            };
            if blockage.pushdown {
                return Err(unsupported(BlockageOption::Pushdown));
            }
            if blockage.component.is_some() {
                return Err(unsupported(BlockageOption::Component));
            }
            if partial {
                // A cap, which [`Model::partials`] holds; no keep-out.
                continue;
            }
            keep_outs.extend(blockage.rects.iter().map(|&corners| KeepOut {
                rect: Rect::of_corners(corners),
                soft,
                halo: None,
            }));
        }
        for (index, component) in self.design.components.iter().enumerate() {
            let Some(halo) = &component.options.halo else {
                continue;
            };
            let position = match component.placement {
                Placement::Fixed(position) | Placement::Cover(position) => position,
                Placement::Placed(_) | Placement::Unplaced => {
                    return Err(LegalizeError::UnsupportedHalo {
                        component: component.name.clone(),
                    });
                }
            };
            let footprint = self.footprint(index, position)?;
            keep_outs.push(KeepOut {
                rect: halo_rect(footprint, position.orientation, halo, &component.name)?,
                soft: halo.soft,
                halo: Some(component.name.clone()),
            });
        }
        Ok(keep_outs)
    }

    /// The footprints of the immutable components, and of the `PLACED` ones
    /// too when `placed_too`, with the indices of their owners.
    fn placed_footprints(
        &self,
        placed_too: bool,
    ) -> Result<(Vec<Rect>, Vec<usize>), LegalizeError> {
        let mut rects = Vec::with_capacity(self.design.components.len());
        let mut owners = Vec::with_capacity(self.design.components.len());
        for (index, component) in self.design.components.iter().enumerate() {
            let position = match component.placement {
                Placement::Fixed(position) | Placement::Cover(position) => Some(position),
                Placement::Placed(position) if placed_too => Some(position),
                Placement::Placed(_) | Placement::Unplaced => None,
            };
            if let Some(position) = position {
                rects.push(self.footprint(index, position)?);
                owners.push(index);
            }
        }
        Ok((rects, owners))
    }

    /// `obstacles` and then the keep-outs: every rectangle that takes
    /// sites from the rows.
    fn takes_sites<'b>(&'b self, obstacles: &'b [Rect]) -> impl Iterator<Item = Rect> + 'b {
        obstacles
            .iter()
            .copied()
            .chain(self.keep_outs.iter().map(|keep_out| keep_out.rect))
    }

    /// Leaves in `hits` the indices in `keep_outs` of the keep-outs that
    /// share area with `rect`, in that order: none if `rect` has no area.
    fn keep_out_hits(&self, rect: Rect, hits: &mut Vec<usize>) {
        hits_in(
            rect,
            &self.keep_out_order,
            |k| self.keep_outs[k].rect,
            self.tallest_keep_out,
            hits,
        );
    }

    /// The same for the indices in `partials` of the `PARTIAL` rectangles.
    fn partial_hits(&self, rect: Rect, hits: &mut Vec<usize>) {
        hits_in(
            rect,
            &self.partial_order,
            |p| self.partials[p].rect,
            self.tallest_partial,
            hits,
        );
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

/// Leaves in `hits` the indices, in `order`, of the rectangles that share
/// area with `rect`, in that order: none if `rect` has no area. `order`
/// sorts them by increasing `(y0, x0)` and `tallest` is the greatest
/// height among them.
fn hits_in(
    rect: Rect,
    order: &[usize],
    rectangle: impl Fn(usize) -> Rect,
    tallest: i128,
    hits: &mut Vec<usize>,
) {
    hits.clear();
    if rect.is_empty() {
        return;
    }
    // A rectangle that starts the tallest height or more below the
    // footprint ends at or below it.
    let lowest = i128::from(rect.y0) - tallest;
    let first = order.partition_point(|&k| i128::from(rectangle(k).y0) <= lowest);
    for &k in &order[first..] {
        let other = rectangle(k);
        if other.y0 >= rect.y1 {
            break;
        }
        if rect.overlaps(&other) {
            hits.push(k);
        }
    }
    hits.sort_unstable();
}

/// The rectangles of the `PARTIAL` placement blockages of `design`, in
/// `BLOCKAGES` then `RECT` order, each with `maxDensity` as a fraction
/// of one.
fn partial_rects(design: &Design) -> Result<Vec<Partial>, LegalizeError> {
    let mut partials = Vec::new();
    for (blockage, entry) in design.blockages.iter().enumerate() {
        let Blockage::Placement(entry) = entry else {
            continue;
        };
        let Some(PlacementLimit::Partial(text)) = &entry.limit else {
            continue;
        };
        let fraction = crate::def::density_fraction(text).ok_or_else(|| {
            LegalizeError::InvalidPartialDensity {
                blockage,
                density: text.clone(),
            }
        })?;
        for (nth, &corners) in entry.rects.iter().enumerate() {
            partials.push(Partial {
                blockage,
                nth,
                rect: Rect::of_corners(corners),
                text: text.clone(),
                fraction: fraction.clone(),
                usable: 0,
                capacity: 0,
            });
        }
    }
    Ok(partials)
}

/// Proves a shortfall when even filling all free area outside a rectangle,
/// or outside a set of disjoint rectangles, leaves more demand inside than
/// the caps allow. The sets are picked greedily, so this is a sufficient
/// proof of infeasibility, not a complete one.
fn check_partial_capacity(model: &Model<'_>, free: &[SiteInterval]) -> Result<(), LegalizeError> {
    let capped = |partial: &&Partial| partial.capacity < partial.usable;
    let mut caps = model.partials.iter().filter(capped);
    let Some(first) = caps.next() else {
        return Ok(());
    };
    let overflow = || LegalizeError::Overflow {
        subject: format!("partial blockage {}", first.blockage),
    };
    let free_area = model.die.usable_area(free).ok_or_else(overflow)?;
    let mut movable_area = 0_i128;
    for (component, cell) in model.design.components.iter().zip(&model.cells) {
        if matches!(
            component.placement,
            Placement::Placed(_) | Placement::Unplaced
        ) {
            movable_area = movable_area
                .checked_add(i128::from(cell.size.0) * i128::from(cell.size.1))
                .ok_or_else(overflow)?;
        }
    }
    for partial in std::iter::once(first).chain(caps) {
        let required = movable_area - (free_area - partial.usable);
        if required > partial.capacity {
            return Err(LegalizeError::PartialCapacity {
                blockage: partial.blockage,
                required,
                available: partial.capacity,
            });
        }
    }
    // Disjoint rectangles share no cell area, so their shortfalls add up.
    // Try the largest reductions first, then the leftmost right edges.
    let mut by_reduction: Vec<usize> = (0..model.partials.len())
        .filter(|&p| capped(&&model.partials[p]))
        .collect();
    let mut by_edge = by_reduction.clone();
    by_reduction
        .sort_by_key(|&p| std::cmp::Reverse(model.partials[p].usable - model.partials[p].capacity));
    by_edge.sort_by_key(|&p| (model.partials[p].rect.x1, model.partials[p].rect.y1));
    for order in [by_reduction, by_edge] {
        let mut chosen: Vec<usize> = Vec::new();
        for p in order {
            let rect = &model.partials[p].rect;
            if chosen
                .iter()
                .all(|&c| !model.partials[c].rect.overlaps(rect))
            {
                chosen.push(p);
            }
        }
        // Disjoint usable areas sum to no more than the free area.
        let reduction: i128 = chosen
            .iter()
            .map(|&p| model.partials[p].usable - model.partials[p].capacity)
            .sum();
        let shortfall = movable_area - (free_area - reduction);
        if shortfall > 0 {
            if let Some(&p) = chosen.iter().min() {
                let partial = &model.partials[p];
                // What it must hold with every other chosen cap full.
                return Err(LegalizeError::PartialCapacity {
                    blockage: partial.blockage,
                    required: partial.capacity + shortfall,
                    available: partial.capacity,
                });
            }
        }
    }
    Ok(())
}

/// Adds the area `footprint` shares with `partial` to `occupied`. Placed
/// cells may overlap each other, so the sum has no geometric bound.
fn occupy(occupied: &mut i128, partial: &Partial, footprint: Rect) -> Result<(), LegalizeError> {
    *occupied = occupied
        .checked_add(footprint.shared_area(&partial.rect))
        .ok_or_else(|| LegalizeError::Overflow {
            subject: format!("partial blockage {}", partial.blockage),
        })?;
    Ok(())
}

/// What the `PARTIAL` placement blockages of `design` cap, and how much
/// of it the placed cells fill: one item per `RECT`, in `BLOCKAGES` then
/// `RECT` order; see the module documentation.
///
/// # Errors
///
/// Whatever [`site_intervals`] returns.
pub fn partial_occupancy(
    design: &Design,
    technology: &Technology,
) -> Result<Vec<PartialOccupancy>, LegalizeError> {
    let model = Model::build(design, technology)?;
    let mut occupied = vec![0_i128; model.partials.len()];
    let mut hits = Vec::new();
    for (index, component) in design.components.iter().enumerate() {
        if let Placement::Placed(position) = component.placement {
            let footprint = model.footprint(index, position)?;
            model.partial_hits(footprint, &mut hits);
            for &p in &hits {
                occupy(&mut occupied[p], &model.partials[p], footprint)?;
            }
        }
    }
    Ok(model
        .partials
        .into_iter()
        .zip(occupied)
        .map(|(partial, occupied_area)| PartialOccupancy {
            blockage: partial.blockage,
            nth: partial.nth,
            rect: partial.rect,
            max_density: partial.text,
            usable_area: partial.usable,
            capacity: partial.capacity,
            occupied_area,
        })
        .collect())
}

/// What the placement keep-outs of `design` remove from its rows and which
/// of its placed cells they hit; see [`KeepOuts`].
///
/// # Errors
///
/// Whatever [`site_intervals`] returns, including a keep-out the legalizer
/// cannot honour.
pub fn keep_outs(design: &Design, technology: &Technology) -> Result<KeepOuts, LegalizeError> {
    let model = Model::build(design, technology)?;
    let (obstacles, _) = model.placed_footprints(false)?;
    // The free site area with the keep-outs `select` names, in squared DBU.
    let free = |select: &[usize]| -> Result<i128, LegalizeError> {
        let blocked = obstacles
            .iter()
            .copied()
            .chain(select.iter().map(|&k| model.keep_outs[k].rect));
        free_intervals(&model, blocked)
            .iter()
            .try_fold(0_i128, |sum, interval| {
                let area = i128::from(interval.sites)
                    .checked_mul(i128::from(interval.site_width))
                    .and_then(|area| area.checked_mul(i128::from(interval.site_height)))
                    .and_then(|area| sum.checked_add(area));
                area.ok_or_else(|| LegalizeError::Overflow {
                    subject: "the free site area".to_owned(),
                })
            })
    };
    let of_kind = |halo: bool| -> Vec<usize> {
        (0..model.keep_outs.len())
            .filter(|&k| model.keep_outs[k].halo.is_some() == halo)
            .collect()
    };
    let (blockages, halos) = (of_kind(false), of_kind(true));
    let without = free(&[])?;
    // What `select` removes, measured against the rows without any
    // keep-out; nothing when there is nothing of that kind.
    let removed = |select: &[usize]| -> Result<i128, LegalizeError> {
        Ok(if select.is_empty() {
            0
        } else {
            without - free(select)?
        })
    };
    let every: Vec<usize> = (0..model.keep_outs.len()).collect();
    let (removed_area, blockage_area, halo_area) =
        (removed(&every)?, removed(&blockages)?, removed(&halos)?);
    let mut hits = Vec::new();
    let mut overlapping = 0;
    for (index, component) in design.components.iter().enumerate() {
        if let Placement::Placed(position) = component.placement {
            model.keep_out_hits(model.footprint(index, position)?, &mut hits);
            overlapping += usize::from(!hits.is_empty());
        }
    }
    Ok(KeepOuts {
        items: model.keep_outs,
        removed_area,
        blockage_area,
        halo_area,
        overlapping,
    })
}

/// The growth on each side of a halo placed with `orientation`.
///
/// The margins are the macro's own, so each follows its side as the
/// footprint is turned and mirrored. The table gives the growth of the box
/// `(x0, y0, x1, y1)` on each side, from the margins `left`, `bottom`,
/// `right` and `top` of an `N` instance; the orientation's map takes the
/// macro's x axis to the side its right margin grows towards, and its y
/// axis to the side its top margin grows towards:
///
/// | Orientation | x0 | y0 | x1 | y1 |
/// |-------------|------|-------|------|-------|
/// | `N` | left | bottom | right | top |
/// | `S` | right | top | left | bottom |
/// | `W` | top | left | bottom | right |
/// | `E` | bottom | right | top | left |
/// | `FN` | right | bottom | left | top |
/// | `FS` | left | top | right | bottom |
/// | `FW` | bottom | left | top | right |
/// | `FE` | top | right | bottom | left |
///
/// `tests/legalize.rs` checks the eight against OpenROAD as a black-box
/// oracle.
pub(crate) fn halo_margins(orientation: Orientation, halo: &Halo) -> [Dbu; 4] {
    let Halo {
        left,
        bottom,
        right,
        top,
        ..
    } = *halo;
    match orientation {
        Orientation::N => [left, bottom, right, top],
        Orientation::S => [right, top, left, bottom],
        Orientation::W => [top, left, bottom, right],
        Orientation::E => [bottom, right, top, left],
        Orientation::FN => [right, bottom, left, top],
        Orientation::FS => [left, top, right, bottom],
        Orientation::FW => [bottom, left, top, right],
        Orientation::FE => [top, right, bottom, left],
    }
}

pub(crate) fn halo_rect(
    rect: Rect,
    orientation: Orientation,
    halo: &Halo,
    component: &str,
) -> Result<Rect, LegalizeError> {
    let margins = halo_margins(orientation, halo);
    if margins.iter().any(|&margin| margin < 0) {
        return Err(LegalizeError::NegativeHalo {
            component: component.to_owned(),
        });
    }
    let coordinate = |value: i128| {
        Dbu::try_from(value).map_err(|_| LegalizeError::Overflow {
            subject: component.to_owned(),
        })
    };
    Ok(Rect {
        x0: coordinate(i128::from(rect.x0) - i128::from(margins[0]))?,
        y0: coordinate(i128::from(rect.y0) - i128::from(margins[1]))?,
        x1: coordinate(i128::from(rect.x1) + i128::from(margins[2]))?,
        y1: coordinate(i128::from(rect.y1) + i128::from(margins[3]))?,
    })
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
