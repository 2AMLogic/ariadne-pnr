//! Analytical global placement of a floorplanned design, and the handoff to
//! row legalization.
//!
//! [`global_place`] moves the standard cells of a [`Design`] to overlapping
//! but evenly spread positions of short wirelength. [`place`] does the same
//! and then legalizes the result with [`legalize()`](crate::legalize::legalize).
//!
//! # Sources
//!
//! The formulation and the Nesterov loop, with its fillers and its `gamma`
//! schedule, follow J. Lu et al., "ePlace: Electrostatics-Based Placement
//! Using Fast Fourier Transform and Nesterov's Method", ACM TODAES 20(2),
//! 2015. The step estimate is that of J. Barzilai and J. Borwein, "Two-point
//! step size gradient methods", IMA Journal of Numerical Analysis, 1988, in
//! its `|dv| / |dg|` form. The diagonal preconditioner, the backtracking
//! that keeps the step below the estimate, and the multiplicative `lambda`
//! update are in the spirit of the same papers; their constants were chosen
//! on the benchmarks in `tests/global_place.rs`.
//!
//! # Model
//!
//! The objective is `W(v) + lambda * D(v)`: the weighted-average wirelength
//! of [`super::wirelength`] over the regular nets, each at the weight its
//! net criticality gives, one without guidance, plus the electrostatic
//! energy of [`super::density`].
//!
//! - Movable components are those `PLACED` or unplaced, as for the
//!   legalizer. `FIXED` and `COVER` components never move.
//! - The density region is the bounding box of the free site intervals of
//!   the rows, as [`legalize::site_intervals`] lists them: the sites inside the die
//!   that no `FIXED` or `COVER` footprint, no placement blockage and no
//!   halo of an immutable component meets. Every part of the region outside
//!   those intervals, such as a macro, a keep-out or a gap between rows, is
//!   a fixed charge, and the fillers fill the free area that is left, less
//!   what the capped rectangles of `PARTIAL` blockages take from it.
//! - A movable pin sits at the centre of its LEF port shapes with the cell
//!   oriented `N`. The legalizer may mirror the cell afterwards.
//! - Fillers of the mean cell width take up `target * free - movable` area,
//!   where a capped rectangle lowers the free area by the share it takes.
//!   A target below the utilization is raised to it. Their number is at most
//!   [`MAX_FILLERS`].
//! - Lengths are divided by the largest power of two not above the row
//!   height, which is exact in binary floating point.
//!
//! The start is a few Gauss-Seidel sweeps that put each cell at the unweighted
//! mean of the centres of its nets, plus a seeded jitter. The loop stops when
//! the overflow is at most the threshold, or at the iteration limit;
//! [`Telemetry::stop`] says which.
//!
//! # Optional terms
//!
//! Both weights are zero by default, and a zero weight changes no byte of a
//! placement or its telemetry.
//!
//! - **Compact placement**, [`GlobalPlaceOptions::periphery_bias`]. The
//!   electrostatic fillers that spread the cells are ePlace's; the bias adds
//!   [`density::periphery`], a potential over the fillers alone, least at
//!   the walls of the density region, so that they crowd the periphery and
//!   the cells draw together. Its softness is the mean bin size and its
//!   gradient, of length at most one, enters the density gradient scaled by
//!   the weight and by `lambda` like the electrostatic force, so that the
//!   fillers' preference keeps its share of their step as `lambda` grows. A
//!   filler therefore feels, in the preconditioned direction, the weight
//!   times the gradient over its area, beside the electrostatic force: the
//!   weight is in the units of the density gradient, and on the benchmark of
//!   `tests/global_place.rs` the fillers pack into a ring from about 0.1.
//!   The local density target and the filler budget are unchanged. No
//!   filler, no force. Each partition has its own potential.
//! - **Group cohesion**, [`GlobalPlaceOptions::cohesion_weight`]. Every
//!   `GROUPS` entry without a `REGION` names its members as
//!   [`Design::unbound_groups`] resolves them: a member without `*` or `%`
//!   is the component of that name and a pattern member every component
//!   whose name matches, `*` any sequence of characters and `%` one; a
//!   component named more than once is one member, and a member naming
//!   nothing contributes nothing. A group with two or more movable members
//!   adds one net over the centres of those members, of the cohesion weight,
//!   to the wirelength objective: the weighted-average span of the group,
//!   smoothed with the nets' `gamma`. So the term moves only the movable
//!   members of eligible groups; an empty or singleton group adds nothing,
//!   a `FIXED` or `COVER` member is no pin, and a component in several
//!   groups is pulled by each. The weight is in the units of a net's, and
//!   one weighs a group like a net. The membership is the one the metrics
//!   report, so `ariadne-metrics` fills and net classes describe the groups
//!   the placer pulled.
//! - **`GUIDE` attraction**, [`GlobalPlaceOptions::guide_weight`], 3 by
//!   default. A region with `+ TYPE GUIDE` adds nothing confining; its
//!   members feel a penalty on the exterior distance of their centres to
//!   each of its rectangles, `s (d/s - ln(1 + d/s))` for the softness `s`,
//!   the mean bin size, joined by a smooth minimum, times the weight: zero
//!   inside the union, a spring within a bin, and beyond it a force that
//!   approaches the weight, the pull of that many nets, so no member is thrown across the die. The force is
//!   bounded in the preconditioner like a net's. On the cones benchmark of
//!   seed 7 with forty members of a guide across the die, the median member
//!   distance to the guide is 23,710 DBU without the guide and 5,502 DBU
//!   with the default weight, at a global-placement HPWL
//!   ([`Telemetry::final_hpwl`]) of 3.53M against 2.17M DBU
//!   (`tests/regions.rs::a_guide_attracts_its_members`, debug build on an
//!   8-vCPU AWS dispatch worker); at weights of 1 and 2 the median stays
//!   above 21,000 DBU.
//! - **Net criticality**, [`GlobalPlaceOptions::guidance`] with
//!   [`GlobalPlaceOptions::critical_net_weight`]. The guidance of
//!   [`super::guidance`] is read from a timing analysis's export, and each
//!   of its records is matched to a net of the design by name before the
//!   placer keeps or drops a net; [`GlobalPlacement::net_weights`] lists
//!   what the kept nets weigh. A net of criticality `c` weighs
//!   `1 + (critical_net_weight - 1) c`, so one of no criticality, one no
//!   record names or one whose record states `null` weighs one, and a more
//!   critical net never weighs less. The weight scales the net's smoothed
//!   span and its gradient in `W`; the start puts a cell at the unweighted
//!   mean of its nets. Two schedules follow it. The `lambda` update judges
//!   the weighted HPWL, the wirelength `W` holds, against the same half
//!   percent, while `hpwl` in the telemetry stays the wirelength as the
//!   pins span it. The diagonal of the preconditioner sums the weights of
//!   the cell's nets beside `lambda` times its area, as it counts pins
//!   without guidance, so a weighted net's larger gradient keeps its share
//!   of the step rather than scaling it. Without guidance every weight is
//!   one and no byte of a placement or its telemetry changes.
//!
//! # Regions
//!
//! Membership comes from [`Design::region_membership`]: the `+ REGION` of a
//! component and of every group that names it, outright or through a
//! pattern, must agree, or the design is refused with
//! [`GlobalPlaceError::Legalize`] holding a
//! [`RegionError`](crate::def::RegionError). A `REGIONS` entry without `+ TYPE`
//! is inclusive: like a `FENCE` for its members, who must lie inside it, and
//! unlike a `FENCE` it keeps no other cell out. This is the three-way reading
//! of the reference's `TYPE {FENCE | GUIDE}` that OpenROAD applies, which
//! `tests/regions.rs` checks against the installed binary.
//!
//! The free site intervals are cut where their region ownership changes
//! ([`legalize::owned_site_intervals`]). A site lies in a region when the
//! union of its rectangles contains it. A site only partly covered by a
//! fence is unusable. Each fence with movable members has its own density
//! field over the sites available to them. Inclusive members and unconfined
//! cells share a field over the sites outside fences, so they compete for
//! the same capacity and attract one set of fillers. Inclusive members
//! are clamped to their own region's envelope within the shared field.
//! Overflow is weighted by movable area across the fields. A region with
//! too few free sites or no compatible run for a member is diagnosed
//! before optimization begins.
//!
//! # Unsupported input
//!
//! Placement blockages and the halos of `FIXED` and `COVER` components are
//! keep-outs, honoured as the legalizer does: they take their sites before
//! the density is built, and the legalizer never places a cell in one. A
//! keep-out the legalizer cannot honour, such as a blockage with
//! `+ PUSHDOWN` or `+ COMPONENT`, or a `HALO` on a movable component, is
//! refused with the legalizer's error in [`GlobalPlaceError::Legalize`].
//! Movable cells must satisfy the legalizer's limits (one row high).
//!
//! A `PLACEMENT + PARTIAL maxDensity` blockage caps the movable area inside
//! each of its rectangles, as the module documentation of
//! [`legalize`](crate::legalize) defines it. In the density field the
//! movable capacity inside a capped rectangle is `min(target, maxDensity /
//! 100)` per unit of its area, the strictest where rectangles overlap and
//! nothing over a keep-out, so a rectangle across a bin edge lowers only
//! the part of each bin it covers; the overflow measures the movable area
//! against what is left. The same share carries fixed charge in the
//! field. Filler area comes from the remaining capacity at the selected
//! target. The placer raises the requested target only if that capacity
//! falls short. Feasibility checks each group's accessible sites against
//! the exact budgets shared by all groups. A proven shortfall gives [`LegalizeError::PartialCapacity`]
//! before any iteration, and the legalizer enforces every cap exactly.
//!
//! # Telemetry schema `ariadne-pnr/global-place/2`
//!
//! [`Telemetry::to_json`] writes one object with these keys, in order.
//! Lengths are DEF database units.
//!
//! - `schema`, `design`;
//! - `seed`, `target_density` (after raising), `overflow_threshold`,
//!   `max_iterations`;
//! - `movable`, `fillers`, `nets`, `bins` (per axis);
//! - `stop`: `"overflow_reached"`, `"iteration_limit"` or
//!   `"no_movable_cells"`;
//! - `iterations`: iterations run; `final_overflow`; `final_hpwl`, the
//!   half-perimeter wirelength of the model's pins at the final positions,
//!   before legalization, whatever the net weights;
//! - `regions`: `null` from [`global_place`], whose targets are not legal,
//!   and from [`place`] the [`Regions`] report of the legalized design
//!   ([`legalize::region_compliance`]): `total`, `returned`, `omitted` and
//!   `items`, one per `REGIONS` entry in order, with `region_name`,
//!   `region_type` (`"fence"`, `"inclusive"` or `"guide"`), `member_count`
//!   (movable members), `member_area_dbu2`, `available_site_area_dbu2`,
//!   `inside_count`, `outside_count` and `max_outside_distance_dbu`, the
//!   floor of the greatest Euclidean distance from a placed outside member
//!   to the region. At most [`legalize::MAX_REGIONS`] items are kept.
//!   Version 2 adds this key; version 1 has no other difference.
//! - `records`: `total`, `returned`, `omitted` and `items`. An item has
//!   `iteration`, `hpwl`, `wirelength` (smoothed), `overflow`, `energy` (in
//!   scaled units, summed over the partitions), `lambda`, `gamma`, `step`
//!   (in scaled units) and `backtracks`, as [`Record`] describes them.
//!   Record 0 is the start. `final_overflow` and `final_hpwl` repeat those
//!   of the last item.
//!
//! The command's verified placement report ([`Placed::report_json`]) uses
//! `ariadne-pnr/global-place/3`. It keeps these fields and appends two objects:
//! `legalization` contains the cell, obstacle, interval, trial and merge counts
//! and both displacement sums from [`legalize::Stats`] (L1 in DBU, squared in
//! DBU²). `verification` contains `legal`, `placed`, `violations` and
//! `overlap_tests` from a post-legalization [`legalize::verify`].
//!
//! `hpwl` and `final_hpwl` are the wirelength as the pins span it, whatever
//! the net weights; the `lambda` update judges the weighted one.
//!
//! At most [`GlobalPlaceOptions::max_records`] items are kept, itself at most
//! [`MAX_RECORDS`]. A longer run keeps the first half and the last half and
//! counts the rest as `omitted`.
//!
//! # Determinism
//!
//! Every sum runs in a fixed order and the only randomness is the seeded
//! generator, so equal inputs give identical results on one platform.

//! # Telemetry schema `ariadne-pnr/global-place/1`
//!
//! [`Telemetry::to_json`] writes one object with these keys, in order.
//! Lengths are DEF database units.
//!
//! - `schema`, `design`;
//! - `seed`, `target_density` (after raising), `overflow_threshold`,
//!   `max_iterations`;
//! - `movable`, `fillers`, `nets`, `bins` (per axis);
//! - `stop`: `"overflow_reached"`, `"iteration_limit"` or
//!   `"no_movable_cells"`;
//! - `iterations`: iterations run; `final_overflow`; `final_hpwl`, the
//!   half-perimeter wirelength of the model's pins at the final positions,
//!   before legalization;
//! - `records`: `total`, `returned`, `omitted` and `items`. An item has
//!   `iteration`, `hpwl`, `wirelength` (smoothed), `overflow`, `energy` (in
//!   scaled units), `lambda`, `gamma`, `step` (in scaled units) and
//!   `backtracks`, as [`Record`] describes them. Record 0 is the start.
//!   `final_overflow` and `final_hpwl` repeat those of the last item.
//!
//! At most [`GlobalPlaceOptions::max_records`] items are kept, itself at most
//! [`MAX_RECORDS`]. A longer run keeps the first half and the last half and
//! counts the rest as `omitted`.
//!
//! # Determinism
//!
//! Every sum runs in a fixed order and the only randomness is the seeded
//! generator, so equal inputs give identical results on one platform.

use crate::def::{Connection, Design, Orientation, Placement};
use crate::def::{RegionMembership, RegionType};
use crate::lef::Technology;
use crate::legalize::{
    self, legalize_with, LegalizeError, Legalized, OwnedInterval, RegionSites, Regions,
};
use crate::metrics::json::Writer;
use crate::metrics::{macro_library, pin_bounds, MetricsError};
use crate::place::density::{self, Capped, DensityError, Rect};
use crate::place::detail::Improved;
use crate::place::guidance::{Guidance, GuidanceError};
use crate::place::wirelength::{self, Net, Pin, WirelengthError};
use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::ops::Range;

/// The telemetry schema spelling.
pub const SCHEMA: &str = "ariadne-pnr/global-place/2";
/// The schema of the placement report with post-legalization verification.
pub const REPORT_SCHEMA: &str = "ariadne-pnr/global-place/3";
/// The largest permitted [`GlobalPlaceOptions::max_records`].
pub const MAX_RECORDS: usize = 10_000;
/// How sharply the penalties of a `GUIDE`'s rectangles are joined.
const GUIDE_SHARPNESS: i32 = 4;
/// The largest number of fillers a placement may need. A design that needs
/// more is refused with [`GlobalPlaceError::TooManyFillers`].
pub const MAX_FILLERS: usize = 1 << 22;
/// The default [`GlobalPlaceOptions::critical_net_weight`].
pub const DEFAULT_CRITICAL_NET_WEIGHT: f64 = 2.0;

/// Settings of one global placement.
#[derive(Debug, Clone, PartialEq)]
pub struct GlobalPlaceOptions {
    /// The wanted fill of the free area, in `(0, 1]`.
    pub target_density: f64,
    /// Stop once the density overflow is at most this, in `(0, 1)`.
    pub overflow_threshold: f64,
    /// Stop after this many iterations.
    pub max_iterations: usize,
    /// Seeds the initial jitter and the filler positions.
    pub seed: u64,
    /// Telemetry records to keep, 2 to [`MAX_RECORDS`].
    pub max_records: usize,
    /// The weight of the periphery potential of the fillers, a finite
    /// number of at least zero; zero turns compact placement off. See the
    /// module documentation for the scale.
    pub periphery_bias: f64,
    /// The weight of the within-group cohesion term, a finite number of at
    /// least zero; zero turns it off. One weighs each group like a net.
    pub cohesion_weight: f64,
    /// The weight of the `GUIDE` attraction, a finite number of at least
    /// zero; zero turns it off. See the module documentation for the scale.
    pub guide_weight: f64,
    /// The net criticality of a timing analysis, read by
    /// [`Guidance::parse`]; `None` weighs every net one.
    pub guidance: Option<Guidance>,
    /// The weight of a net of criticality one, a finite number of at least
    /// one: a net of criticality `c` weighs `1 + (critical_net_weight - 1) c`.
    /// See the module documentation.
    pub critical_net_weight: f64,
}

impl Default for GlobalPlaceOptions {
    fn default() -> Self {
        Self {
            target_density: 1.0,
            overflow_threshold: 0.10,
            max_iterations: 1000,
            seed: 1,
            max_records: 1000,
            periphery_bias: 0.0,
            cohesion_weight: 0.0,
            guide_weight: 3.0,
            guidance: None,
            critical_net_weight: DEFAULT_CRITICAL_NET_WEIGHT,
        }
    }
}

/// Why the loop ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopReason {
    OverflowReached,
    IterationLimit,
    NoMovableCells,
}

impl StopReason {
    /// The spelling in the telemetry.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::OverflowReached => "overflow_reached",
            Self::IterationLimit => "iteration_limit",
            Self::NoMovableCells => "no_movable_cells",
        }
    }
}

/// The state after one iteration.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Record {
    /// The iteration, 0 at the start.
    pub iteration: usize,
    /// The half-perimeter wirelength of the model's pins at the returned
    /// positions, in DEF database units.
    pub hpwl: f64,
    /// The smoothed wirelength at the look-ahead positions, in DEF
    /// database units.
    pub wirelength: f64,
    /// The overflow at the returned positions.
    pub overflow: f64,
    /// The electrostatic energy at the look-ahead positions, in scaled
    /// units.
    pub energy: f64,
    /// The density weight the iteration ran with.
    pub lambda: f64,
    /// The smoothing parameter the iteration ran with, in DEF database
    /// units.
    pub gamma: f64,
    /// The step the iteration took, in scaled units.
    pub step: f64,
    /// Step reductions before the iteration was accepted.
    pub backtracks: u32,
}

/// The bounded convergence history of one run.
#[derive(Debug, Clone, PartialEq)]
pub struct Telemetry {
    pub design: String,
    pub seed: u64,
    pub target_density: f64,
    pub overflow_threshold: f64,
    pub max_iterations: usize,
    pub movable: usize,
    pub fillers: usize,
    pub nets: usize,
    pub bins: usize,
    pub stop: StopReason,
    pub iterations: usize,
    pub final_overflow: f64,
    pub final_hpwl: f64,
    /// Records made, kept or not.
    pub total_records: usize,
    /// The kept records in iteration order.
    pub records: Vec<Record>,
    /// The region compliance of the legalized placement, which [`place`]
    /// fills; `None` from [`global_place`], whose targets are not legal.
    pub regions: Option<Regions>,
}

impl Telemetry {
    /// Records dropped to honour the bound.
    pub fn omitted(&self) -> usize {
        self.total_records - self.records.len()
    }

    /// The JSON of the module's schema.
    pub fn to_json(&self) -> String {
        let mut out = String::new();
        let mut w = Writer::new(&mut out);
        w.begin_object();
        w.key("schema");
        w.string(SCHEMA);
        self.write_fields(&mut w, self.regions.as_ref());
        w.end_object();
        out
    }

    fn write_fields(&self, w: &mut Writer<'_>, regions: Option<&Regions>) {
        w.key("design");
        w.string(&self.design);
        w.key("seed");
        w.int(i128::from(self.seed));
        w.key("target_density");
        w.float(self.target_density);
        w.key("overflow_threshold");
        w.float(self.overflow_threshold);
        for (key, value) in [
            ("max_iterations", self.max_iterations),
            ("movable", self.movable),
            ("fillers", self.fillers),
            ("nets", self.nets),
            ("bins", self.bins),
        ] {
            w.key(key);
            w.usize(value);
        }
        w.key("stop");
        w.string(self.stop.as_str());
        w.key("iterations");
        w.usize(self.iterations);
        w.key("final_overflow");
        w.float(self.final_overflow);
        w.key("final_hpwl");
        w.float(self.final_hpwl);
        w.key("regions");
        match regions {
            Some(regions) => w.raw_json(&regions.to_json()),
            None => w.null(),
        }
        w.key("records");
        w.begin_object();
        w.key("total");
        w.usize(self.total_records);
        w.key("returned");
        w.usize(self.records.len());
        w.key("omitted");
        w.usize(self.omitted());
        w.key("items");
        w.begin_array();
        for record in &self.records {
            w.begin_object();
            w.key("iteration");
            w.usize(record.iteration);
            for (key, value) in [
                ("hpwl", record.hpwl),
                ("wirelength", record.wirelength),
                ("overflow", record.overflow),
                ("energy", record.energy),
                ("lambda", record.lambda),
                ("gamma", record.gamma),
                ("step", record.step),
            ] {
                w.key(key);
                w.float(value);
            }
            w.key("backtracks");
            w.int(i128::from(record.backtracks));
            w.end_object();
        }
        w.end_array();
        w.end_object();
    }
}

/// Continuous positions for the movable components, not yet legal.
#[derive(Debug, Clone, PartialEq)]
pub struct GlobalPlacement {
    /// The wanted lower left corner of each movable component in DEF
    /// database units, as [`legalize()`](crate::legalize::legalize) takes them.
    pub targets: HashMap<String, (f64, f64)>,
    /// The wirelength weight of every net the model holds, in `NETS` order:
    /// the name and its weight, one for every net without guidance. A net
    /// the placer drops, of one pin or without a movable one, is not held.
    pub net_weights: Vec<(String, f64)>,
    pub telemetry: Telemetry,
}

/// A global placement and its legalization.
#[derive(Debug, Clone, PartialEq)]
pub struct Placed {
    pub global: GlobalPlacement,
    pub legalized: Legalized,
}

impl Placed {
    /// The design at the global targets rounded to DEF DBU, retaining each
    /// legalized orientation. Fixed and cover components keep their placement.
    pub fn global_design(&self) -> Design {
        let mut design = self.legalized.design.clone();
        for component in &mut design.components {
            if let (Placement::Placed(position), Some(&(x, y))) = (
                &mut component.placement,
                self.global.targets.get(&component.name),
            ) {
                position.location = (x.round() as i64, y.round() as i64);
            }
        }
        design
    }

    /// The version 3 placement report, with `verification` from checking
    /// [`Self::legalized`]'s design against the placement library.
    pub fn report_json(&self, verification: &legalize::Verification) -> String {
        self.write_report(verification, None)
    }

    /// [`Self::report_json`] of a placement that
    /// [`detail::improve`](crate::place::detail::improve) has changed, with
    /// `verification` of the improved design, `regions` of that design and one
    /// more object,
    /// `detailed_placement`: `move_budget`, `window`, `passes`, `stop`
    /// (`"converged"`, `"move_budget"` or `"pass_limit"`), `moves_tried`,
    /// `moves_kept`, and `hpwl_before` and `hpwl_after`, the
    /// `wirelength.total_hpwl` of [`crate::metrics`] in DEF DBU.
    pub fn report_json_with_detail(
        &self,
        verification: &legalize::Verification,
        improved: &Improved,
    ) -> String {
        self.write_report(verification, Some(improved))
    }

    fn write_report(
        &self,
        verification: &legalize::Verification,
        improved: Option<&Improved>,
    ) -> String {
        let stats = &self.legalized.stats;
        let mut out = String::new();
        let mut w = Writer::new(&mut out);
        w.begin_object();
        w.key("schema");
        w.string(REPORT_SCHEMA);
        let regions = match improved {
            Some(improved) => improved.regions.as_ref(),
            None => self.global.telemetry.regions.as_ref(),
        };
        self.global.telemetry.write_fields(&mut w, regions);
        w.key("legalization");
        w.begin_object();
        for (key, value) in [
            ("cells", stats.cells),
            ("obstacles", stats.obstacles),
            ("intervals", stats.intervals),
        ] {
            w.key(key);
            w.usize(value);
        }
        for (key, value) in [
            ("row_trials", stats.row_trials),
            ("interval_trials", stats.interval_trials),
            ("merges", stats.merges),
        ] {
            w.key(key);
            w.int(i128::from(value));
        }
        w.key("squared_displacement");
        w.float(stats.squared_displacement);
        w.key("l1_displacement");
        w.float(stats.l1_displacement);
        w.end_object();
        w.key("verification");
        w.begin_object();
        w.key("legal");
        w.boolean(verification.is_legal());
        w.key("placed");
        w.usize(verification.placed);
        w.key("violations");
        w.int(i128::from(verification.violation_count));
        w.key("overlap_tests");
        w.int(i128::from(verification.overlap_tests));
        w.end_object();
        if let Some(detail) = improved.map(|improved| &improved.stats) {
            w.key("detailed_placement");
            w.begin_object();
            w.key("move_budget");
            w.int(i128::from(detail.move_budget));
            w.key("window");
            w.usize(detail.window);
            w.key("passes");
            w.usize(detail.passes);
            w.key("stop");
            w.string(detail.stop.as_str());
            w.key("moves_tried");
            w.int(i128::from(detail.moves_tried));
            w.key("moves_kept");
            w.int(i128::from(detail.moves_kept));
            w.key("hpwl_before");
            w.half(detail.hpwl_before);
            w.key("hpwl_after");
            w.half(detail.hpwl_after);
            w.end_object();
        }
        w.end_object();
        out
    }
}

/// Why a design could not be placed.
#[derive(Debug, Clone, PartialEq)]
pub enum GlobalPlaceError {
    /// The named option is out of its range.
    InvalidOption(&'static str),
    /// The design holds a constraint the placer would have to ignore.
    Unsupported(String),
    /// A net names a pin that has no position.
    Connectivity {
        net: String,
        reason: String,
    },
    /// The movable cells need more area than the rows have free.
    InsufficientArea,
    /// The free area is too large for fillers of the mean cell width: more
    /// than [`MAX_FILLERS`] would be needed.
    TooManyFillers,
    /// The rows, cells or macros are outside what legalization supports.
    Legalize(LegalizeError),
    /// The macro library could not be converted.
    Library(MetricsError),
    /// The guidance could not be read or names nets the design lacks.
    Guidance(GuidanceError),
    /// The net weights take the objective past what `f64` holds: lower
    /// `critical_net_weight`.
    ObjectiveOverflow,
    Wirelength(WirelengthError),
    Density(DensityError),
}

impl fmt::Display for GlobalPlaceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidOption(name) => write!(f, "option {name} is out of range"),
            Self::Unsupported(what) => write!(f, "{what} is not supported by placement"),
            Self::Connectivity { net, reason } => write!(f, "net {net}: {reason}"),
            Self::InsufficientArea => f.write_str("movable cells exceed the free row area"),
            Self::TooManyFillers => write!(
                f,
                "more than {MAX_FILLERS} fillers are needed; lower target_density"
            ),
            Self::Legalize(error) => error.fmt(f),
            Self::Library(error) => error.fmt(f),
            Self::Guidance(error) => error.fmt(f),
            Self::ObjectiveOverflow => {
                f.write_str("the weighted objective overflows; lower critical_net_weight")
            }
            Self::Wirelength(error) => error.fmt(f),
            Self::Density(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for GlobalPlaceError {}

impl From<LegalizeError> for GlobalPlaceError {
    fn from(error: LegalizeError) -> Self {
        Self::Legalize(error)
    }
}
impl From<WirelengthError> for GlobalPlaceError {
    fn from(error: WirelengthError) -> Self {
        Self::Wirelength(error)
    }
}
impl From<DensityError> for GlobalPlaceError {
    fn from(error: DensityError) -> Self {
        Self::Density(error)
    }
}
impl From<GuidanceError> for GlobalPlaceError {
    fn from(error: GuidanceError) -> Self {
        Self::Guidance(error)
    }
}

/// Runs [`global_place`] and legalizes its targets.
///
/// # Errors
///
/// As [`global_place`], and [`GlobalPlaceError::Legalize`] when the greedy
/// legalizer cannot assign every cell.
pub fn place(
    design: &Design,
    technology: &Technology,
    options: &GlobalPlaceOptions,
) -> Result<Placed, GlobalPlaceError> {
    // The membership is resolved once, for every step.
    check_options(options)?;
    let membership = membership_of(design)?;
    let mut global = place_globally(design, technology, options, &membership)?;
    let legalized = legalize_with(design, technology, &global.targets, &membership)?;
    if global.telemetry.regions.is_none() && !design.regions.is_empty() {
        // Legalization moves cells and leaves the membership as it was.
        global.telemetry.regions = Some(regions_of(&legalized.design, technology, &membership)?);
    }
    Ok(Placed { global, legalized })
}

fn membership_of(design: &Design) -> Result<RegionMembership, GlobalPlaceError> {
    design
        .region_membership()
        .map_err(|error| GlobalPlaceError::Legalize(error.into()))
}

fn regions_of(
    design: &Design,
    technology: &Technology,
    membership: &RegionMembership,
) -> Result<Regions, GlobalPlaceError> {
    legalize::region_compliance_with(design, technology, membership)
        .map_err(GlobalPlaceError::Legalize)
}

/// Places the movable components of `design` without regard to overlap.
///
/// The input is not modified. A design without movable components gives no
/// targets and [`StopReason::NoMovableCells`].
///
/// # Errors
///
/// Rejects options out of range, the unsupported constraints of the module
/// documentation, whatever [`legalize::verify`] cannot read, a net endpoint
/// without a position, and any error of the two kernels. Guidance that
/// cannot be read, or that names a net the design lacks, is
/// [`GlobalPlaceError::Guidance`].
pub fn global_place(
    design: &Design,
    technology: &Technology,
    options: &GlobalPlaceOptions,
) -> Result<GlobalPlacement, GlobalPlaceError> {
    check_options(options)?;
    place_globally(design, technology, options, &membership_of(design)?)
}

/// [`global_place`] on checked options, with the membership resolved.
fn place_globally(
    design: &Design,
    technology: &Technology,
    options: &GlobalPlaceOptions,
    membership: &RegionMembership,
) -> Result<GlobalPlacement, GlobalPlaceError> {
    // Rejects multi-row movable cells and every other unreadable input.
    let inputs = legalize::Model::build(design, technology)?;
    legalize::verify_with(&inputs, membership)?;
    // Matched by name before the model keeps or drops a net.
    let weights = net_weights(design, options)?;

    let mut telemetry = Telemetry {
        design: design.name.clone(),
        seed: options.seed,
        target_density: options.target_density,
        overflow_threshold: options.overflow_threshold,
        max_iterations: options.max_iterations,
        movable: 0,
        fillers: 0,
        nets: 0,
        bins: 0,
        stop: StopReason::NoMovableCells,
        iterations: 0,
        final_overflow: 0.0,
        final_hpwl: 0.0,
        total_records: 0,
        records: Vec::new(),
        regions: None,
    };
    if design
        .components
        .iter()
        .all(|c| matches!(c.placement, Placement::Fixed(_) | Placement::Cover(_)))
    {
        return Ok(GlobalPlacement {
            targets: HashMap::new(),
            net_weights: Vec::new(),
            telemetry,
        });
    }

    // The rows carved by the regions, and the capacity of each region for
    // its members, checked before any iteration.
    let rows = RegionSites::from_model(inputs)?;
    rows.check_partial_capacity(membership)?;
    // Where regions constrain the rows, a shortfall is named before the
    // model is built over them.
    let constrained = design
        .regions
        .iter()
        .any(|region| region.region_type() != RegionType::Guide);
    if constrained {
        rows.check_capacity(membership)?;
    }
    let model = Model::build(design, technology, &rows, membership, options, &weights)?;
    if !constrained {
        rows.check_capacity(membership)?;
    }
    telemetry.target_density = model.target;
    telemetry.movable = model.names.len();
    telemetry.fillers = model.sizes.len() - model.names.len();
    telemetry.nets = model.nets.len();
    telemetry.bins = model.bins;

    let positions = model.optimize(options, &mut telemetry)?;
    let targets = model
        .names
        .iter()
        .zip(&positions)
        .map(|(name, &(x, y))| {
            (
                name.to_string(),
                (
                    model.origin.0 + x * model.unit,
                    model.origin.1 + y * model.unit,
                ),
            )
        })
        .collect();
    let net_weights = model
        .nets
        .iter()
        .zip(&model.net_names)
        .map(|(net, name)| (name.to_string(), net.weight))
        .collect();
    Ok(GlobalPlacement {
        targets,
        net_weights,
        telemetry,
    })
}

/// The wirelength weight of every net of `design.nets`, in order: what
/// [`Guidance::weights`] matches, or one for each without guidance.
fn net_weights(
    design: &Design,
    options: &GlobalPlaceOptions,
) -> Result<Vec<f64>, GlobalPlaceError> {
    match &options.guidance {
        Some(guidance) => guidance
            .weights(design, options.critical_net_weight)
            .map_err(GlobalPlaceError::Guidance),
        None => Ok(vec![1.0; design.nets.len()]),
    }
}

fn check_options(options: &GlobalPlaceOptions) -> Result<(), GlobalPlaceError> {
    let invalid = GlobalPlaceError::InvalidOption;
    if !(options.target_density > 0.0 && options.target_density <= 1.0) {
        return Err(invalid("target_density"));
    }
    if !(options.overflow_threshold > 0.0 && options.overflow_threshold < 1.0) {
        return Err(invalid("overflow_threshold"));
    }
    if !(2..=MAX_RECORDS).contains(&options.max_records) {
        return Err(invalid("max_records"));
    }
    for (name, weight) in [
        ("periphery_bias", options.periphery_bias),
        ("cohesion_weight", options.cohesion_weight),
        ("guide_weight", options.guide_weight),
    ] {
        if !(weight.is_finite() && weight >= 0.0) {
            return Err(invalid(name));
        }
    }
    if !(options.critical_net_weight.is_finite() && options.critical_net_weight >= 1.0) {
        return Err(invalid("critical_net_weight"));
    }
    Ok(())
}

/// A splitmix64 generator of numbers in `[0, 1)`.
struct Random(u64);

impl Random {
    fn next(&mut self) -> f64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^= z >> 31;
        (z >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// One electrostatic field over its own free sites, fixed charges and
/// fillers. Each occupied `FENCE` has its own field. Unconfined cells
/// and inclusive members share the field outside fences.
struct Partition {
    /// The lower left corner of the field, in scaled units.
    at: (f64, f64),
    /// The field, from its corner.
    region: Rect,
    bins: usize,
    /// The parts of the region that no free site of the partition covers.
    fixed: Vec<Rect>,
    /// The capped rectangles over the free sites of the partition: each
    /// free piece inside a rectangle of a `PARTIAL` blockage, with the
    /// rectangle's density.
    capped: Vec<Capped>,
    /// The softness of the periphery potential, in scaled units: the mean
    /// bin size.
    softness: f64,
    target: f64,
    /// The area of the partition's cells, in scaled units.
    area: f64,
    /// The cells of the partition, in index order.
    cells: Vec<usize>,
    /// The fillers of the partition, in `Model::sizes` order.
    fillers: Range<usize>,
}

/// A `GUIDE` region with its movable members: a soft attraction toward the
/// union of its rectangles.
struct Guide {
    rects: Vec<Rect>,
    members: Vec<usize>,
}

/// The optimizer's view of the design, in scaled units from `origin`.
struct Model<'a> {
    /// The lower left corner of the region in DEF DBU.
    origin: (f64, f64),
    /// DEF DBU per scaled unit: a power of two.
    unit: f64,
    /// The bounding box of the free site intervals.
    region: Rect,
    /// The bins of the first partition per axis, which set the
    /// smoothing scales.
    bins: usize,
    target: f64,
    periphery_bias: f64,
    guide_weight: f64,
    /// The softness of the `GUIDE` attraction, in scaled units: the mean
    /// bin size, which the force approaches.
    softness: f64,
    /// Movable component names, in declaration order.
    names: Vec<&'a str>,
    /// Sizes of the movable cells and then of the fillers.
    sizes: Vec<(f64, f64)>,
    /// Per movable cell, the sum over its kept nets' pins of the weight of
    /// the net: the wire-level scale of [`Model::direction`].
    degrees: Vec<f64>,
    /// Per movable cell, the bound `guide_weight * max(softness, 1)` of its
    /// `GUIDE` force, zero for a cell no guide names.
    guide_bounds: Vec<f64>,
    /// The partition of every cell and filler.
    partition_of: Vec<usize>,
    /// For each movable cell in an inclusive region, its motion envelope
    /// within the shared density field, in the model's coordinates.
    inclusive_bounds: Vec<Option<Rect>>,
    partitions: Vec<Partition>,
    /// The kept regular nets, in `NETS` order, each at its weight.
    nets: Vec<Net>,
    /// The name of each of `nets`, in its order.
    net_names: Vec<&'a str>,
    /// One cohesion net per group of at least two movable members, its
    /// pins at the centres of the members and its weight the cohesion
    /// weight.
    groups: Vec<Net>,
    guides: Vec<Guide>,
}

/// The periphery potential of every partition, and its gradient over every
/// cell and filler.
type Periphery = (f64, Vec<(f64, f64)>);

/// One evaluation of both kernels.
struct Evaluation {
    wirelength: f64,
    energy: f64,
    overflow: f64,
    wire_gradient: Vec<(f64, f64)>,
    density_gradient: Vec<(f64, f64)>,
}

/// The parts of `[0, width] x [0, height]` that no interval covers.
fn blocked(width: f64, height: f64, free: &[Rect]) -> Vec<Rect> {
    let mut edges = vec![0.0, height];
    edges.extend(free.iter().flat_map(|r| [r.y, r.y + r.height]));
    edges.sort_by(f64::total_cmp);
    edges.dedup();
    let mut by_y: Vec<&Rect> = free.iter().collect();
    by_y.sort_by(|a, b| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x)));
    let tallest = free.iter().map(|r| r.height).fold(0.0, f64::max);
    let mut blocked = Vec::new();
    let mut covering: Vec<(f64, f64)> = Vec::new();
    for slab in edges.windows(2) {
        let (low, high) = (slab[0], slab[1]);
        let first = by_y.partition_point(|r| r.y + tallest < high);
        covering.clear();
        covering.extend(
            by_y[first..]
                .iter()
                .take_while(|r| r.y <= low)
                .filter(|r| r.y + r.height >= high)
                .map(|r| (r.x, r.x + r.width)),
        );
        covering.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut at = 0.0;
        for &(from, to) in covering.iter().chain([&(width, width)]) {
            if from > at {
                blocked.push(Rect {
                    x: at,
                    y: low,
                    width: from - at,
                    height: high - low,
                });
            }
            at = f64::max(at, to);
        }
    }
    blocked
}

/// The bounding rectangle of a collection of sites in the model's frame.
fn bounds(mut sites: impl Iterator<Item = Rect>) -> Option<Rect> {
    let first = sites.next()?;
    let (mut left, mut bottom) = (first.x, first.y);
    let (mut right, mut top) = (first.x + first.width, first.y + first.height);
    for site in sites {
        left = left.min(site.x);
        bottom = bottom.min(site.y);
        right = right.max(site.x + site.width);
        top = top.max(site.y + site.height);
    }
    Some(Rect {
        x: left,
        y: bottom,
        width: right - left,
        height: top - bottom,
    })
}

impl<'a> Model<'a> {
    fn build(
        design: &'a Design,
        technology: &'a Technology,
        rows: &RegionSites<'_>,
        membership: &RegionMembership,
        options: &GlobalPlaceOptions,
        net_weights: &[f64],
    ) -> Result<Self, GlobalPlaceError> {
        let owned = &rows.intervals;
        if owned.is_empty() {
            return Err(GlobalPlaceError::InsufficientArea);
        }
        let def_scale = design.scale.ok_or(LegalizeError::MissingUnits)?;
        let library =
            macro_library(design, technology, def_scale).map_err(GlobalPlaceError::Library)?;
        let confinement = legalize::confinement(design, membership);

        let right = |i: &OwnedInterval| i.interval.x + i.interval.sites * i.interval.site_width;
        let x0 = owned.iter().map(|i| i.interval.x).min().unwrap_or(0);
        let y0 = owned.iter().map(|i| i.interval.y).min().unwrap_or(0);
        let x1 = owned.iter().map(right).max().unwrap_or(0);
        let y1 = owned
            .iter()
            .map(|i| i.interval.y + i.interval.site_height)
            .max();
        let y1 = y1.unwrap_or(0);
        let row_height = owned
            .iter()
            .map(|i| i.interval.site_height)
            .min()
            .unwrap_or(1);
        let unit = (1u64 << row_height.max(1).ilog2()) as f64;
        let scaled = |value: i64, from: i64| (i128::from(value) - i128::from(from)) as f64 / unit;
        let region = Rect {
            x: 0.0,
            y: 0.0,
            width: scaled(x1, x0),
            height: scaled(y1, y0),
        };
        // Each carved piece as a rectangle of the scaled frame.
        let pieces: Vec<(Rect, &[usize])> = owned
            .iter()
            .map(|piece| {
                let interval = &piece.interval;
                (
                    Rect {
                        x: scaled(interval.x, x0),
                        y: scaled(interval.y, y0),
                        width: scaled(right(piece), interval.x),
                        height: interval.site_height as f64 / unit,
                    },
                    piece.owners.as_slice(),
                )
            })
            .collect();

        let mut names = Vec::new();
        let mut sizes = Vec::new();
        // Per component name: its movable index, if it moves.
        let mut components = HashMap::with_capacity(design.components.len());
        // The shared field first, then one field per occupied fence, in
        // DEF order. Inclusive memberships only restrict motion.
        let mut members = vec![Vec::new(); 1 + design.regions.len()];
        let mut inclusive_of = Vec::new();
        for (index, component) in design.components.iter().enumerate() {
            let movable = match component.placement {
                Placement::Placed(_) | Placement::Unplaced => {
                    let size = library.macros[component.model.as_str()].size;
                    let size = (size.0 as f64 / unit, size.1 as f64 / unit);
                    if size.0 > region.width || size.1 > region.height {
                        return Err(GlobalPlaceError::InsufficientArea);
                    }
                    names.push(component.name.as_str());
                    sizes.push(size);
                    let region = confinement.confined[index];
                    let fence = region.filter(|&r| confinement.exclusive[r]);
                    members[fence.map_or(0, |r| r + 1)].push(names.len() - 1);
                    inclusive_of.push(region.filter(|&r| !confinement.exclusive[r]));
                    Some(names.len() - 1)
                }
                Placement::Fixed(_) | Placement::Cover(_) => None,
            };
            components.insert(component.name.as_str(), (component, movable));
        }
        let movable_area: f64 = sizes.iter().map(|s| s.0 * s.1).sum();
        let free_area: f64 = pieces
            .iter()
            .map(|(rect, _)| rect.width * rect.height)
            .sum();
        if movable_area > free_area {
            return Err(GlobalPlaceError::InsufficientArea);
        }

        let top: HashMap<&str, &crate::def::Pin> = design
            .pins
            .iter()
            .map(|pin| (pin.name.as_str(), pin))
            .collect();
        let mut nets = Vec::with_capacity(design.nets.len());
        let mut net_names = Vec::with_capacity(design.nets.len());
        let mut degrees = vec![0.0; names.len()];
        for (net, &weight) in design.nets.iter().zip(net_weights) {
            let fail = |reason: String| GlobalPlaceError::Connectivity {
                net: net.name.clone(),
                reason,
            };
            let component_pin = |name: &str, pin: &str| -> Result<Pin, GlobalPlaceError> {
                let &(component, movable) = components
                    .get(name)
                    .ok_or_else(|| fail(format!("no component {name}")))?;
                let (position, orientation) = match component.placement {
                    Placement::Fixed(p) | Placement::Cover(p) => (p.location, p.orientation),
                    Placement::Placed(_) | Placement::Unplaced => ((0, 0), Orientation::N),
                };
                let at = crate::def::Position {
                    location: position,
                    orientation,
                };
                let (x, y) = library.macros[component.model.as_str()]
                    .pin_center(pin, at)
                    .map_err(|code| {
                        if code == crate::metrics::Code::Overflow {
                            fail(format!("pin {pin} of {name} exceeds the half-DBU range"))
                        } else {
                            fail(format!("pin {pin} of {name} has no geometry"))
                        }
                    })?;
                let (x, y) = (x as f64 / 2.0, y as f64 / 2.0);
                Ok(match movable {
                    Some(cell) => Pin::Movable {
                        cell,
                        offset: (x / unit, y / unit),
                    },
                    None => Pin::Fixed {
                        position: ((x - x0 as f64) / unit, (y - y0 as f64) / unit),
                    },
                })
            };
            let mut pins = Vec::with_capacity(net.connections.len());
            for connection in &net.connections {
                if let Some(pin) = connection.wildcard_pin() {
                    let found = design
                        .wildcard_components(pin, |c, p| {
                            library.macros[c.model.as_str()].declares(p)
                        })
                        .ok_or_else(|| fail(format!("no component has pin {pin}")))?;
                    for component in found {
                        pins.push(component_pin(&component.name, pin)?);
                    }
                    continue;
                }
                pins.push(match connection {
                    Connection::Component { component, pin } => component_pin(component, pin)?,
                    Connection::Pin(name) => {
                        let pin = top
                            .get(name.as_str())
                            .ok_or_else(|| fail(format!("no top-level pin {name}")))?;
                        let [a, b, c, d] = pin_bounds(pin)
                            .map_err(|reason| fail(format!("pin {name}: {reason}")))?;
                        Pin::Fixed {
                            position: (
                                ((a + c) as f64 / 2.0 - x0 as f64) / unit,
                                ((b + d) as f64 / 2.0 - y0 as f64) / unit,
                            ),
                        }
                    }
                });
            }
            // A net without a movable pin, or of one pin, cannot change.
            let moves = pins.iter().any(|p| matches!(p, Pin::Movable { .. }));
            if pins.len() > 1 && moves {
                for pin in &pins {
                    if let Pin::Movable { cell, .. } = *pin {
                        degrees[cell] += weight;
                    }
                }
                nets.push(Net { weight, pins });
                net_names.push(net.name.as_str());
            }
        }

        let movable = names.len();
        let admitted = |class: Option<usize>| {
            let confinement = &confinement;
            pieces
                .iter()
                .filter(move |(_, owners)| confinement.admits_class(class, owners))
        };
        let caps: Vec<_> = rows
            .caps()
            .map(|(r, density)| {
                let low = (scaled(r.x0.max(x0), x0), scaled(r.y0.max(y0), y0));
                let high = (scaled(r.x1.min(x1), x0), scaled(r.y1.min(y1), y0));
                (low, high, density)
            })
            .collect();
        let mut limits = vec![None; design.regions.len()];
        let mut inclusive_bounds = Vec::with_capacity(movable);
        for region in inclusive_of {
            let envelope = if let Some(region) = region {
                if limits[region].is_none() {
                    limits[region] = Some(
                        bounds(admitted(Some(region)).map(|(rect, _)| *rect))
                            .ok_or(GlobalPlaceError::InsufficientArea)?,
                    );
                }
                limits[region]
            } else {
                None
            };
            inclusive_bounds.push(envelope);
        }

        let height = row_height as f64 / unit;
        // A multiple of 1/1024, so a filler at the far wall fits exactly.
        let width = sizes[..movable].iter().map(|s| s.0).sum::<f64>() / movable as f64;
        // Never zero, however narrow the cells are beside the row height.
        let width = (width * 1024.0).round().max(1.0) / 1024.0;
        let mut partitions = Vec::new();
        let mut partition_of = vec![0; movable];
        let mut fillers = movable;
        let has_unconfined = members[0]
            .iter()
            .any(|&cell| inclusive_bounds[cell].is_none());
        for (class, cells) in members.into_iter().enumerate() {
            if cells.is_empty() {
                continue;
            }
            let free: Vec<Rect> = if class == 0 && !has_unconfined {
                // With no unconfined cells, only sites that an inclusive
                // member can reach contribute to this shared field.
                pieces
                    .iter()
                    .filter(|(_, owners)| {
                        confinement.admits_class(None, owners)
                            && owners.iter().any(|&owner| limits[owner].is_some())
                    })
                    .map(|(rect, _)| *rect)
                    .collect()
            } else {
                admitted(class.checked_sub(1))
                    .map(|(rect, _)| *rect)
                    .collect()
            };
            let envelope =
                bounds(free.iter().copied()).ok_or(GlobalPlaceError::InsufficientArea)?;
            let at = (envelope.x, envelope.y);
            let region = Rect {
                x: 0.0,
                y: 0.0,
                ..envelope
            };
            let free_area: f64 = free.iter().map(|r| r.width * r.height).sum();
            let area: f64 = cells.iter().map(|&c| sizes[c].0 * sizes[c].1).sum();
            if area > free_area {
                return Err(GlobalPlaceError::InsufficientArea);
            }
            for &cell in &cells {
                partition_of[cell] = partitions.len();
            }
            // About one cell per bin, but no bin much finer than a row: a
            // cell larger than a bin overfills it wherever the target is
            // below one.
            let rows = (region.height / height) as usize;
            let bins = ((cells.len() as f64).sqrt().ceil() as usize)
                .next_power_of_two()
                .min(rows.max(1).next_power_of_two())
                .clamp(16, 256);
            // The field sees each cap clipped to the partition, with the
            // fixed complement of its free sites handled by the kernel.
            let capped: Vec<Capped> = caps
                .iter()
                .filter_map(|&(low, high, density)| {
                    let x = low.0.max(at.0);
                    let y = low.1.max(at.1);
                    let width = (high.0 - x).min(region.width - (x - at.0));
                    let height = (high.1 - y).min(region.height - (y - at.1));
                    (width > 0.0 && height > 0.0).then_some(Capped {
                        rect: Rect {
                            x: x - at.0,
                            y: y - at.1,
                            width,
                            height,
                        },
                        density,
                    })
                })
                .collect();
            let fixed = blocked(
                region.width,
                region.height,
                &free
                    .iter()
                    .map(|r| Rect {
                        x: r.x - at.0,
                        y: r.y - at.1,
                        ..*r
                    })
                    .collect::<Vec<_>>(),
            );
            let capacity = |target| density::capacity(region, &fixed, &capped, target, free_area);
            let mut target = options.target_density.max(area / free_area);
            if !capped.is_empty() && capacity(target) < area {
                // This pointwise model steers the solver. Overlapping exact
                // budgets can admit placements even when it cannot fit them.
                let mut upper = 1.0;
                if capacity(upper) >= area {
                    for _ in 0..f64::MANTISSA_DIGITS {
                        let middle = (target + upper) / 2.0;
                        if capacity(middle) < area {
                            target = middle;
                        } else {
                            upper = middle;
                        }
                    }
                }
                target = upper;
            }
            let width = width.min(region.width);
            let filler_area = capacity(target) - area;
            let count = (filler_area / (width * height)).floor().max(0.0);
            // Judged before the conversion and the allocation.
            if count > (MAX_FILLERS - (fillers - movable)) as f64 {
                return Err(GlobalPlaceError::TooManyFillers);
            }
            let count = count as usize;
            partitions.push(Partition {
                at,
                region,
                bins,
                fixed,
                capped,
                softness: (region.width + region.height) / (2.0 * bins as f64),
                target,
                area,
                cells,
                fillers: fillers..fillers + count,
            });
            sizes.extend(std::iter::repeat_n((width, height), count));
            partition_of.extend(std::iter::repeat_n(partitions.len() - 1, count));
            fillers += count;
        }
        let target = partitions[0].target;
        let bins = partitions[0].bins;

        // Groups without a region: a net over the centres of the movable
        // members, deduplicated by the resolver. Fewer than two pins
        // cannot pull anything together.
        let mut groups = Vec::new();
        if options.cohesion_weight > 0.0 {
            for members in design.unbound_groups() {
                let pins = members
                    .components
                    .iter()
                    .filter_map(|component| {
                        let cell = components.get(component.name.as_str())?.1?;
                        let (width, height) = sizes[cell];
                        Some(Pin::Movable {
                            cell,
                            offset: (width / 2.0, height / 2.0),
                        })
                    })
                    .collect::<Vec<_>>();
                if pins.len() >= 2 {
                    groups.push(Net {
                        weight: options.cohesion_weight,
                        pins,
                    });
                }
            }
        }

        // `GUIDE` regions with a movable member, when they pull.
        let mut guides = Vec::new();
        if options.guide_weight > 0.0 {
            for (index, region) in design.regions.iter().enumerate() {
                if region.region_type() != RegionType::Guide {
                    continue;
                }
                let members: Vec<usize> = membership.members[index]
                    .iter()
                    .filter_map(|&component| {
                        components
                            .get(design.components[component].name.as_str())?
                            .1
                    })
                    .collect();
                if members.is_empty() {
                    continue;
                }
                let rects = region
                    .rects
                    .iter()
                    .map(|&[(ax, ay), (bx, by)]| {
                        let (low_x, high_x) = if ax <= bx { (ax, bx) } else { (bx, ax) };
                        let (low_y, high_y) = if ay <= by { (ay, by) } else { (by, ay) };
                        Rect {
                            x: scaled(low_x, x0),
                            y: scaled(low_y, y0),
                            width: scaled(high_x, low_x),
                            height: scaled(high_y, low_y),
                        }
                    })
                    .collect();
                guides.push(Guide { rects, members });
            }
        }

        let softness = (region.width + region.height) / (2.0 * bins as f64);
        let mut guide_bounds = vec![0.0; movable];
        for guide in &guides {
            for &cell in &guide.members {
                guide_bounds[cell] = options.guide_weight * softness.max(1.0);
            }
        }
        Ok(Self {
            origin: (x0 as f64, y0 as f64),
            unit,
            region,
            bins,
            target,
            softness,
            periphery_bias: options.periphery_bias,
            guide_weight: options.guide_weight,
            names,
            sizes,
            degrees,
            guide_bounds,
            partition_of,
            inclusive_bounds,
            partitions,
            nets,
            net_names,
            groups,
            guides,
        })
    }

    /// The nearest position of cell `index` that keeps it in the region of
    /// its partition and keeps its density gradient.
    ///
    /// The density kernel widens a cell narrower than a bin to one bin and
    /// slides that footprint inside the region, so a cell within half the
    /// difference of a wall has no gradient across the wall and would stay
    /// there however crowded it is. Cells are kept just outside that margin.
    fn clamp(&self, index: usize, (x, y): (f64, f64)) -> (f64, f64) {
        let (width, height) = self.sizes[index];
        let partition = &self.partitions[self.partition_of[index]];
        let region = &partition.region;
        let along = |at: f64, size: f64, extent: f64, bins: usize| {
            let margin = (extent / bins as f64 - size) / 2.0;
            let margin = if margin > 0.0 {
                (margin + 1.0 / 4096.0).min((extent - size) / 2.0)
            } else {
                0.0
            };
            at.clamp(margin, extent - size - margin)
        };
        let x = along(x - partition.at.0, width, region.width, partition.bins) + partition.at.0;
        let y = along(y - partition.at.1, height, region.height, partition.bins) + partition.at.1;
        match self.inclusive_bounds.get(index).copied().flatten() {
            Some(bounds) => (
                x.clamp(bounds.x, bounds.x + (bounds.width - width).max(0.0)),
                y.clamp(bounds.y, bounds.y + (bounds.height - height).max(0.0)),
            ),
            None => (x, y),
        }
    }

    /// Cells at the mean of their nets, fillers uniformly over the region.
    fn start(&self, seed: u64) -> Vec<(f64, f64)> {
        let movable = self.names.len();
        let mut random = Random(seed);
        let centre = (self.region.width / 2.0, self.region.height / 2.0);
        let mut cells = vec![centre; movable];
        // The nets of each cell.
        let mut of_cell = vec![Vec::new(); movable];
        for (net, n) in self.nets.iter().enumerate() {
            for pin in &n.pins {
                if let Pin::Movable { cell, .. } = *pin {
                    of_cell[cell].push(net);
                }
            }
        }
        let position = |pin: &Pin, cells: &[(f64, f64)]| match *pin {
            Pin::Movable { cell, offset } => (cells[cell].0 + offset.0, cells[cell].1 + offset.1),
            Pin::Fixed { position } => position,
        };
        // Running sums of each net's pin positions.
        let mut sums: Vec<(f64, f64)> = self
            .nets
            .iter()
            .map(|net| {
                net.pins.iter().fold((0.0, 0.0), |sum, pin| {
                    let p = position(pin, &cells);
                    (sum.0 + p.0, sum.1 + p.1)
                })
            })
            .collect();
        for _ in 0..20 {
            for cell in 0..movable {
                let (mut x, mut y, mut count) = (0.0, 0.0, 0.0);
                for &net in &of_cell[cell] {
                    let pins = self.nets[net].pins.len() as f64;
                    x += sums[net].0 / pins;
                    y += sums[net].1 / pins;
                    count += 1.0;
                }
                if count == 0.0 {
                    continue;
                }
                let size = self.sizes[cell];
                let next = self.clamp(cell, (x / count - size.0 / 2.0, y / count - size.1 / 2.0));
                for &net in &of_cell[cell] {
                    sums[net].0 += next.0 - cells[cell].0;
                    sums[net].1 += next.1 - cells[cell].1;
                }
                cells[cell] = next;
            }
        }
        let jitter = self.region.width.min(self.region.height) / self.bins as f64;
        for (index, cell) in cells.iter_mut().enumerate() {
            let dx = (random.next() - 0.5) * jitter;
            let dy = (random.next() - 0.5) * jitter;
            *cell = self.clamp(index, (cell.0 + dx, cell.1 + dy));
        }
        for (index, &(width, height)) in self.sizes.iter().enumerate().skip(movable) {
            let partition = &self.partitions[self.partition_of[index]];
            let at = (
                partition.at.0 + random.next() * (partition.region.width - width),
                partition.at.1 + random.next() * (partition.region.height - height),
            );
            cells.push(self.clamp(index, at));
        }
        cells
    }

    /// The within-group cohesion of the movable cells, in scaled units:
    /// the weighted-average span of each group's members, as
    /// [`wirelength::evaluate`] smooths it. Without groups every gradient
    /// is zero.
    fn cohesion(
        &self,
        at: &[(f64, f64)],
        gamma: f64,
    ) -> Result<wirelength::Objective, GlobalPlaceError> {
        if self.groups.is_empty() {
            return Ok(wirelength::Objective {
                value: 0.0,
                gradient: vec![(0.0, 0.0); at.len()],
            });
        }
        Ok(wirelength::evaluate(at, &self.groups, gamma)?)
    }

    /// The `GUIDE` attraction of the movable cells, in scaled units, and
    /// its gradient: for each member, `guide_weight` times the penalty
    ///
    /// ```text
    /// s * (d / s - ln(1 + d / s))
    /// ```
    ///
    /// of the exterior distance `d` from its centre to each rectangle of its
    /// guide, with the softness `s`, joined by the smooth minimum
    /// `(sum p^-k)^(-1/k)` with `k` = [`GUIDE_SHARPNESS`]. One rectangle
    /// gives its own penalty. The result is zero inside the union and has a
    /// continuous gradient everywhere, also between disjoint rectangles,
    /// where it is at most the nearest one's penalty. The derivative of one
    /// penalty, `(d / s) / (1 + d / s)`, grows with the distance near the
    /// rectangle and approaches one far away, so the force is that of a
    /// spring within a bin and at most `guide_weight` beyond, the pull of
    /// that many nets. The gradient points away from the rectangles, so
    /// descent draws the member to them. Without guides every gradient is
    /// zero.
    fn guide(&self, at: &[(f64, f64)]) -> wirelength::Objective {
        let mut gradient = vec![(0.0, 0.0); at.len()];
        let mut value = 0.0;
        let softness = self.softness;
        for guide in &self.guides {
            for &cell in &guide.members {
                let (width, height) = self.sizes[cell];
                let (cx, cy) = (at[cell].0 + width / 2.0, at[cell].1 + height / 2.0);
                // Per rectangle, its penalty without the weight, and that
                // penalty's gradient: the derivative in the distance is
                // `s * r / (1 + r)` for `r = d / s`, along the offsets of
                // the centre beyond the rectangle's edges.
                let terms: Vec<(f64, f64, f64)> = guide
                    .rects
                    .iter()
                    .map(|rect| {
                        let dx = cx - cx.clamp(rect.x, rect.x + rect.width);
                        let dy = cy - cy.clamp(rect.y, rect.y + rect.height);
                        let distance = dx.hypot(dy);
                        if distance == 0.0 {
                            return (0.0, 0.0, 0.0);
                        }
                        let ratio = distance / softness;
                        let slope = ratio / (1.0 + ratio) / distance;
                        (softness * (ratio - ratio.ln_1p()), slope * dx, slope * dy)
                    })
                    .collect();
                let least = terms.iter().map(|t| t.0).fold(f64::INFINITY, f64::min);
                // In some rectangle, or the guide has none.
                if !(least > 0.0 && least.is_finite()) {
                    continue;
                }
                // The smooth minimum `(sum p^-k)^(-1/k)` of the penalties,
                // scaled by the least one so that no power overflows.
                let sum: f64 = terms
                    .iter()
                    .map(|t| (least / t.0).powi(GUIDE_SHARPNESS))
                    .sum();
                let joint = least * sum.powf(-f64::from(GUIDE_SHARPNESS).recip());
                value += self.guide_weight * joint;
                for (penalty, gx, gy) in terms {
                    let share = self.guide_weight * (joint / penalty).powi(GUIDE_SHARPNESS + 1);
                    gradient[cell].0 += share * gx;
                    gradient[cell].1 += share * gy;
                }
            }
        }
        wirelength::Objective { value, gradient }
    }

    /// The density of each partition at `at`, in its own frame: the cells
    /// and fillers of `partition` as rectangles.
    fn in_frame(&self, partition: &Partition, rects: &[Rect]) -> (Vec<Rect>, Vec<Rect>) {
        let local = |index: usize| Rect {
            x: rects[index].x - partition.at.0,
            y: rects[index].y - partition.at.1,
            ..rects[index]
        };
        (
            partition.cells.iter().map(|&index| local(index)).collect(),
            partition.fillers.clone().map(local).collect(),
        )
    }

    /// The overflow of the cells at `at` without fillers, weighted by the
    /// area of each partition; the partition's own when there is one.
    fn overflow(&self, at: &[(f64, f64)]) -> Result<f64, GlobalPlaceError> {
        let rects = self.rects(at);
        let (mut excess, mut area, mut single) = (0.0, 0.0, 0.0);
        for partition in &self.partitions {
            let (cells, _) = self.in_frame(partition, &rects);
            let density = density::evaluate_capped(
                partition.region,
                (partition.bins, partition.bins),
                &cells,
                &partition.fixed,
                &[],
                &partition.capped,
                partition.target,
            )?;
            excess += density.overflow * partition.area;
            area += partition.area;
            single = density.overflow;
        }
        Ok(if self.partitions.len() == 1 {
            single
        } else {
            excess / area
        })
    }

    /// The periphery potential of the fillers of every partition, in
    /// scaled units, and its gradient over every cell and filler; `None`
    /// without the bias.
    fn periphery(&self, at: &[(f64, f64)]) -> Option<Result<Periphery, GlobalPlaceError>> {
        if self.periphery_bias == 0.0 {
            return None;
        }
        let rects = self.rects(at);
        let mut total = 0.0;
        let mut gradient = vec![(0.0, 0.0); at.len()];
        Some(
            self.partitions
                .iter()
                .try_for_each(|partition| {
                    let (_, fillers) = self.in_frame(partition, &rects);
                    let centres = fillers
                        .iter()
                        .map(|rect| (rect.x + rect.width / 2.0, rect.y + rect.height / 2.0))
                        .collect::<Vec<_>>();
                    let periphery =
                        density::periphery(partition.region, &centres, partition.softness)?;
                    total += periphery.value;
                    for (index, push) in partition.fillers.clone().zip(periphery.gradient) {
                        gradient[index] = push;
                    }
                    Ok::<(), GlobalPlaceError>(())
                })
                .map(|()| (total, gradient)),
        )
    }

    fn rects(&self, at: &[(f64, f64)]) -> Vec<Rect> {
        at.iter()
            .zip(&self.sizes)
            .map(|(&(x, y), &(width, height))| Rect {
                x,
                y,
                width,
                height,
            })
            .collect()
    }

    fn evaluate(&self, at: &[(f64, f64)], gamma: f64) -> Result<Evaluation, GlobalPlaceError> {
        let movable = self.names.len();
        let rects = self.rects(at);
        let wire = wirelength::evaluate(&at[..movable], &self.nets, gamma)?;
        let mut wire_gradient = wire.gradient;
        for (gradient, pull) in wire_gradient
            .iter_mut()
            .zip(self.cohesion(&at[..movable], gamma)?.gradient)
        {
            gradient.0 += pull.0;
            gradient.1 += pull.1;
        }
        for (gradient, pull) in wire_gradient
            .iter_mut()
            .zip(self.guide(&at[..movable]).gradient)
        {
            gradient.0 += pull.0;
            gradient.1 += pull.1;
        }
        wire_gradient.resize(at.len(), (0.0, 0.0));
        let mut density_gradient = vec![(0.0, 0.0); at.len()];
        let (mut energy, mut excess, mut single) = (0.0, 0.0, 0.0);
        for partition in &self.partitions {
            let (cells, fillers) = self.in_frame(partition, &rects);
            let density = density::evaluate_capped(
                partition.region,
                (partition.bins, partition.bins),
                &cells,
                &partition.fixed,
                &fillers,
                &partition.capped,
                partition.target,
            )?;
            // Each field's overflow is relative to its own cells; together
            // they weigh by area, which is the one field's own when alone.
            excess += density.overflow * partition.area;
            single = density.overflow;
            energy += density.energy;
            for (index, gradient) in partition.cells.iter().zip(density.movable_gradient) {
                density_gradient[*index] = gradient;
            }
            for (index, gradient) in partition.fillers.clone().zip(density.filler_gradient) {
                density_gradient[index] = gradient;
            }
        }
        if let Some(periphery) = self.periphery(at) {
            // The bias rides on the density weight: `direction` scales
            // both by lambda, so the fillers' preference for the walls
            // keeps its share of their step as lambda grows.
            for (gradient, push) in density_gradient.iter_mut().zip(periphery?.1) {
                gradient.0 += self.periphery_bias * push.0;
                gradient.1 += self.periphery_bias * push.1;
            }
        }
        // Large net weights overflow: no such value may steer the schedule
        // or reach the telemetry.
        if !((wire.value * self.unit).is_finite()
            && wire_gradient
                .iter()
                .all(|g| g.0.is_finite() && g.1.is_finite())
            && self.degrees.iter().all(|d| d.is_finite()))
        {
            return Err(GlobalPlaceError::ObjectiveOverflow);
        }
        Ok(Evaluation {
            wirelength: wire.value,
            energy,
            overflow: if self.partitions.len() == 1 {
                single
            } else {
                excess / self.partitions.iter().map(|p| p.area).sum::<f64>()
            },
            wire_gradient,
            density_gradient,
        })
    }

    /// The preconditioned gradient of `W + lambda D`. The diagonal holds
    /// the bound of every wire-level force on the cell, the nets' and the
    /// `GUIDE`'s, and `lambda` times its area, so no term's share of the
    /// step grows past one.
    fn direction(&self, evaluation: &Evaluation, lambda: f64) -> Vec<(f64, f64)> {
        evaluation
            .wire_gradient
            .iter()
            .zip(&evaluation.density_gradient)
            .enumerate()
            .map(|(index, (w, d))| {
                let (width, height) = self.sizes[index];
                let degree = self.degrees.get(index).copied().unwrap_or(0.0)
                    + self.guide_bounds.get(index).copied().unwrap_or(0.0);
                let scale = (degree + lambda * width * height).max(1.0);
                ((w.0 + lambda * d.0) / scale, (w.1 + lambda * d.1) / scale)
            })
            .collect()
    }

    /// The half-perimeter wirelength of the nets in DEF DBU: as the pins
    /// span it, and as the wirelength objective weighs it. The two are
    /// equal without guidance.
    fn hpwl(&self, at: &[(f64, f64)]) -> (f64, f64) {
        let (mut total, mut weighted) = (0.0, 0.0);
        for net in &self.nets {
            let mut low = (f64::INFINITY, f64::INFINITY);
            let mut high = (f64::NEG_INFINITY, f64::NEG_INFINITY);
            for pin in &net.pins {
                let (x, y) = match *pin {
                    Pin::Movable { cell, offset } => (at[cell].0 + offset.0, at[cell].1 + offset.1),
                    Pin::Fixed { position } => position,
                };
                low = (low.0.min(x), low.1.min(y));
                high = (high.0.max(x), high.1.max(y));
            }
            let span = high.0 - low.0 + high.1 - low.1;
            total += span;
            weighted += net.weight * span;
        }
        (total * self.unit, weighted * self.unit)
    }

    /// ePlace's schedule: smooth while cells overlap, sharp once spread.
    fn gamma(&self, overflow: f64) -> f64 {
        let bin = (self.region.width + self.region.height) / (2.0 * self.bins as f64);
        let exponent = (overflow.clamp(0.1, 1.0) - 0.1) * 20.0 / 9.0 - 1.0;
        4.0 * bin * 10f64.powf(exponent)
    }

    /// The Nesterov loop. Returns the lower left corners of all cells.
    fn optimize(
        &self,
        options: &GlobalPlaceOptions,
        telemetry: &mut Telemetry,
    ) -> Result<Vec<(f64, f64)>, GlobalPlaceError> {
        // `u` is the solution sequence and `v` the look-ahead one.
        let mut u = self.start(options.seed);
        let mut v = u.clone();
        let mut gamma = self.gamma(1.0);
        let mut at_v = self.evaluate(&v, gamma)?;

        let norm = |g: &[(f64, f64)]| g.iter().map(|g| g.0.abs() + g.1.abs()).sum::<f64>();
        let ratio = norm(&at_v.wire_gradient) / norm(&at_v.density_gradient);
        let mut lambda = if ratio.is_finite() && ratio > 0.0 {
            1e-3 * ratio
        } else {
            1e-3
        };

        // The first step moves the fastest cell by a tenth of a bin.
        let mut g = self.direction(&at_v, lambda);
        let largest = g.iter().fold(0.0, |m, g| f64::max(m, g.0.hypot(g.1)));
        let bin = self.region.width.min(self.region.height) / self.bins as f64;
        let mut step = if largest > 0.0 {
            0.1 * bin / largest
        } else {
            1.0
        };

        let mut records = Records::new(options.max_records);
        let mut momentum: f64 = 1.0;
        let (mut hpwl, mut weighted_hpwl) = self.hpwl(&u);
        if !(weighted_hpwl.is_finite() && lambda.is_finite()) {
            return Err(GlobalPlaceError::ObjectiveOverflow);
        }
        let mut overflow = at_v.overflow;
        records.push(Record {
            iteration: 0,
            hpwl,
            wirelength: at_v.wirelength * self.unit,
            overflow,
            energy: at_v.energy,
            lambda,
            gamma: gamma * self.unit,
            step,
            backtracks: 0,
        });
        let mut iteration = 0;
        // Overflow is judged at `u`, the positions that are returned.
        let mut overflow_u = overflow;
        while overflow_u > options.overflow_threshold && iteration < options.max_iterations {
            iteration += 1;
            let next_momentum = (1.0 + (4.0 * momentum * momentum + 1.0).sqrt()) / 2.0;
            let extrapolation = (momentum - 1.0) / next_momentum;
            let mut backtracks = 0;
            let (next_u, next_v, next_at_v, next_step) = loop {
                let next_u: Vec<_> = v
                    .iter()
                    .zip(&g)
                    .enumerate()
                    .map(|(i, (v, g))| self.clamp(i, (v.0 - step * g.0, v.1 - step * g.1)))
                    .collect();
                let next_v: Vec<_> = next_u
                    .iter()
                    .zip(&u)
                    .enumerate()
                    .map(|(i, (a, b))| {
                        self.clamp(
                            i,
                            (
                                a.0 + extrapolation * (a.0 - b.0),
                                a.1 + extrapolation * (a.1 - b.1),
                            ),
                        )
                    })
                    .collect();
                let next_at_v = self.evaluate(&next_v, gamma)?;
                let next_g = self.direction(&next_at_v, lambda);
                let length = |a: &[(f64, f64)], b: &[(f64, f64)]| {
                    a.iter()
                        .zip(b)
                        .map(|(a, b)| (a.0 - b.0).powi(2) + (a.1 - b.1).powi(2))
                        .sum::<f64>()
                        .sqrt()
                };
                let change = length(&next_g, &g);
                let moved = length(&next_v, &v);
                let estimate = if change > 0.0 && moved > 0.0 {
                    moved / change
                } else {
                    step
                };
                if step <= estimate / 0.95 || backtracks == 3 {
                    break (next_u, next_v, next_at_v, estimate);
                }
                backtracks += 1;
                step = estimate;
            };
            let used = step;
            u = next_u;
            v = next_v;
            at_v = next_at_v;
            step = next_step;
            momentum = next_momentum;
            overflow = at_v.overflow;

            // Overflow is judged at `u`, the positions that are returned.
            overflow_u = self.overflow(&u)?;

            let (next_hpwl, next_weighted) = self.hpwl(&u);
            if !(next_weighted.is_finite() && lambda.is_finite()) {
                return Err(GlobalPlaceError::ObjectiveOverflow);
            }
            // Raise lambda quickly while the wirelength `W` holds, slowly
            // when a raise costs more than half a percent of it.
            let cost = (next_weighted - weighted_hpwl) / (0.005 * weighted_hpwl.max(self.unit));
            let factor = 1.1f64.powf(1.0 - cost).clamp(0.95, 1.1);
            hpwl = next_hpwl;
            weighted_hpwl = next_weighted;
            records.push(Record {
                iteration,
                hpwl,
                wirelength: at_v.wirelength * self.unit,
                overflow: overflow_u,
                energy: at_v.energy,
                lambda,
                gamma: gamma * self.unit,
                step: used,
                backtracks,
            });
            lambda *= factor;
            gamma = self.gamma(overflow);
            g = self.direction(&at_v, lambda);
        }
        telemetry.stop = if overflow_u <= options.overflow_threshold {
            StopReason::OverflowReached
        } else {
            StopReason::IterationLimit
        };
        telemetry.iterations = iteration;
        telemetry.final_overflow = overflow_u;
        telemetry.final_hpwl = hpwl;
        (telemetry.total_records, telemetry.records) = records.finish();
        Ok(u)
    }
}

/// The first and the last records of a run, within a bound.
struct Records {
    head: Vec<Record>,
    tail: VecDeque<Record>,
    head_limit: usize,
    tail_limit: usize,
    total: usize,
}

impl Records {
    fn new(limit: usize) -> Self {
        Self {
            head: Vec::new(),
            tail: VecDeque::new(),
            head_limit: limit / 2,
            tail_limit: limit - limit / 2,
            total: 0,
        }
    }

    fn push(&mut self, record: Record) {
        self.total += 1;
        if self.head.len() < self.head_limit {
            self.head.push(record);
            return;
        }
        if self.tail.len() == self.tail_limit {
            self.tail.pop_front();
        }
        self.tail.push_back(record);
    }

    fn finish(mut self) -> (usize, Vec<Record>) {
        self.head.extend(self.tail);
        (self.total, self.head)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One partition of `bins` per axis over the 8 by 8 region at the
    /// origin, holding every cell and filler.
    fn model(bins: usize) -> Model<'static> {
        Model {
            origin: (0.0, 0.0),
            unit: 1.0,
            region: Rect {
                x: 0.0,
                y: 0.0,
                width: 8.0,
                height: 8.0,
            },
            bins,
            target: 1.0,
            softness: 1.0,
            periphery_bias: 0.0,
            guide_weight: 0.0,
            names: vec!["a"],
            sizes: vec![(1.0, 1.0)],
            degrees: vec![0.0],
            guide_bounds: Vec::new(),
            partition_of: vec![0],
            inclusive_bounds: Vec::new(),
            partitions: vec![Partition {
                at: (0.0, 0.0),
                region: Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 8.0,
                    height: 8.0,
                },
                bins,
                fixed: Vec::new(),
                capped: Vec::new(),
                softness: 1.0,
                target: 1.0,
                area: 1.0,
                cells: vec![0],
                fillers: 1..1,
            }],
            nets: Vec::new(),
            net_names: Vec::new(),
            groups: Vec::new(),
            guides: Vec::new(),
        }
    }

    /// Four cells, a net over the first two, and three fillers. The group
    /// joins cells 1 and 2, so cell 0 is in the net but not in the group
    /// and cell 3 is in neither.
    fn populated(periphery_bias: f64, cohesion: f64) -> Model<'static> {
        let centre = |cell: usize| Pin::Movable {
            cell,
            offset: (0.5, 0.5),
        };
        Model {
            softness: 3.5,
            periphery_bias,
            region: Rect {
                x: 0.0,
                y: 0.0,
                width: 16.0,
                height: 12.0,
            },
            names: vec!["a", "b", "c", "d"],
            sizes: vec![(1.0, 1.0); 7],
            degrees: vec![1.0, 1.0, 0.0, 0.0],
            guide_bounds: Vec::new(),
            partition_of: vec![0; 7],
            partitions: vec![Partition {
                at: (0.0, 0.0),
                region: Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 16.0,
                    height: 12.0,
                },
                bins: 4,
                fixed: Vec::new(),
                capped: Vec::new(),
                softness: 3.5,
                target: 1.0,
                area: 4.0,
                cells: vec![0, 1, 2, 3],
                fillers: 4..7,
            }],
            nets: vec![Net {
                weight: 1.0,
                pins: vec![centre(0), centre(1)],
            }],
            net_names: vec!["n0"],
            groups: (cohesion > 0.0)
                .then(|| Net {
                    weight: cohesion,
                    pins: vec![centre(1), centre(2)],
                })
                .into_iter()
                .collect(),
            guides: Vec::new(),
            ..model(4)
        }
    }

    /// Interior positions off the medial axes of `populated`.
    fn positions() -> Vec<(f64, f64)> {
        vec![
            (1.3, 2.1),
            (4.2, 7.7),
            (9.1, 3.4),
            (12.5, 9.8),
            (2.6, 5.9),
            (8.3, 1.2),
            (13.4, 6.6),
        ]
    }

    #[test]
    fn kernel_errors_are_surfaced() {
        let at = [(1.0, 1.0)];
        assert!(matches!(
            model(3).evaluate(&at, 1.0),
            Err(GlobalPlaceError::Density(DensityError::InvalidGrid))
        ));
        assert!(matches!(
            model(4).evaluate(&at, 0.0),
            Err(GlobalPlaceError::Wirelength(
                WirelengthError::NonPositiveGamma
            ))
        ));
        let mut biased = model(4);
        biased.periphery_bias = 1.0;
        biased.partitions[0].softness = 0.0;
        assert!(matches!(
            biased.evaluate(&at, 1.0),
            Err(GlobalPlaceError::Density(DensityError::InvalidSoftness))
        ));
    }

    #[test]
    fn periphery_term_moves_only_fillers() {
        let at = positions();
        let plain = populated(0.0, 0.0).evaluate(&at, 2.0).unwrap();
        let region = Rect {
            x: 0.0,
            y: 0.0,
            width: 16.0,
            height: 12.0,
        };
        let centres = |at: &[(f64, f64)]| -> Vec<(f64, f64)> {
            at[4..].iter().map(|&(x, y)| (x + 0.5, y + 0.5)).collect()
        };
        for bias in [0.5, 40.0] {
            let biased = populated(bias, 0.0).evaluate(&at, 2.0).unwrap();
            assert_eq!(biased.wire_gradient, plain.wire_gradient);
            assert_eq!(biased.energy, plain.energy);
            assert_eq!(biased.overflow, plain.overflow);
            let kernel = density::periphery(region, &centres(&at), 3.5).unwrap();
            for (index, (plain, biased)) in plain
                .density_gradient
                .iter()
                .zip(&biased.density_gradient)
                .enumerate()
            {
                if index < 4 {
                    assert_eq!(plain, biased, "cell {index} moved");
                } else {
                    let push = kernel.gradient[index - 4];
                    assert!(((biased.0 - plain.0) - bias * push.0).abs() < 1e-9);
                    assert!(((biased.1 - plain.1) - bias * push.1).abs() < 1e-9);
                    assert_ne!(plain, biased, "filler {index} did not move");
                }
            }
            // The term itself: a central difference of the kernel's value
            // along each filler matches the gradient the model adds.
            let value = |at: &[(f64, f64)]| {
                bias * density::periphery(region, &centres(at), 3.5).unwrap().value
            };
            let h = 1e-5;
            for index in 4..at.len() {
                for axis in [0, 1] {
                    let mut plus = at.clone();
                    let mut minus = at.clone();
                    if axis == 0 {
                        plus[index].0 += h;
                        minus[index].0 -= h;
                    } else {
                        plus[index].1 += h;
                        minus[index].1 -= h;
                    }
                    let difference = (value(&plus) - value(&minus)) / (2.0 * h);
                    let added = if axis == 0 {
                        biased.density_gradient[index].0 - plain.density_gradient[index].0
                    } else {
                        biased.density_gradient[index].1 - plain.density_gradient[index].1
                    };
                    assert!(
                        (added - difference).abs() < 1e-8 * difference.abs().max(1.0),
                        "filler {index}, axis {axis}: {added} vs {difference}"
                    );
                }
            }
        }
        // No fillers: the term is empty rather than absent.
        let none = Model {
            names: vec!["a"],
            sizes: vec![(1.0, 1.0)],
            partition_of: vec![0],
            partitions: vec![Partition {
                cells: vec![0],
                fillers: 1..1,
                area: 1.0,
                ..populated(2.0, 0.0).partitions.into_iter().next().unwrap()
            }],
            ..populated(2.0, 0.0)
        };
        let empty = none.periphery(&[(1.0, 1.0)]).unwrap().unwrap();
        assert_eq!((empty.0, empty.1), (0.0, vec![(0.0, 0.0)]));
        assert_eq!(populated(0.0, 0.0).periphery(&positions()), None);
    }

    #[test]
    fn cohesion_term_moves_only_group_members() {
        let at = positions();
        let plain = populated(0.0, 0.0).evaluate(&at, 2.0).unwrap();
        for weight in [0.25, 5.0] {
            let model = populated(0.0, weight);
            let bound = model.evaluate(&at, 2.0).unwrap();
            assert_eq!(bound.density_gradient, plain.density_gradient);
            assert_eq!(bound.wirelength, plain.wirelength);
            for (index, (plain, bound)) in plain
                .wire_gradient
                .iter()
                .zip(&bound.wire_gradient)
                .enumerate()
            {
                if index == 1 || index == 2 {
                    assert_ne!(plain, bound, "member {index} did not move");
                } else {
                    assert_eq!(plain, bound, "cell {index} moved");
                }
            }
            // The term itself, by central differences at the members.
            let value = |at: &[(f64, f64)]| model.cohesion(at, 2.0).unwrap().value;
            let term = model.cohesion(&at[..4], 2.0).unwrap();
            let h = 1e-5;
            for index in [1, 2] {
                for axis in [0, 1] {
                    let mut plus = at[..4].to_vec();
                    let mut minus = at[..4].to_vec();
                    if axis == 0 {
                        plus[index].0 += h;
                        minus[index].0 -= h;
                    } else {
                        plus[index].1 += h;
                        minus[index].1 -= h;
                    }
                    let difference = (value(&plus) - value(&minus)) / (2.0 * h);
                    let added = if axis == 0 {
                        bound.wire_gradient[index].0 - plain.wire_gradient[index].0
                    } else {
                        bound.wire_gradient[index].1 - plain.wire_gradient[index].1
                    };
                    assert!(
                        (added - difference).abs() < 1e-9 * difference.abs().max(1.0),
                        "member {index}, axis {axis}: {added} vs {difference}"
                    );
                    let direct = if axis == 0 {
                        term.gradient[index].0
                    } else {
                        term.gradient[index].1
                    };
                    assert!((added - direct).abs() <= 1e-12 * direct.abs().max(1.0));
                }
            }
            for index in [0, 3] {
                assert_eq!(term.gradient[index], (0.0, 0.0));
            }
        }
        // No eligible groups, or a zero weight: no force anywhere.
        for empty in [
            populated(0.0, 0.0),
            Model {
                groups: Vec::new(),
                ..populated(0.0, 3.0)
            },
        ] {
            let term = empty.cohesion(&at[..4], 2.0).unwrap();
            assert_eq!(term.value, 0.0);
            assert!(term.gradient.iter().all(|&g| g == (0.0, 0.0)));
        }
    }

    /// A net's weight scales its smoothed span, its gradient and the
    /// degree the preconditioner counts for it, and nothing else.
    #[test]
    fn net_weights_scale_the_objective_its_gradient_and_the_degree() {
        let at = positions();
        let unit = populated(0.0, 0.0);
        let plain = unit.evaluate(&at, 2.0).unwrap();
        let h = 1e-6;
        for weight in [0.5, 2.0, 5.0] {
            let mut model = populated(0.0, 0.0);
            model.nets[0].weight = weight;
            model.degrees = vec![weight, weight, 0.0, 0.0];
            let weighted = model.evaluate(&at, 2.0).unwrap();
            // The objective and the gradient of the two cells of the net
            // scale with the weight; the rest is untouched.
            assert!(
                (weighted.wirelength - weight * plain.wirelength).abs()
                    <= 1e-12 * weighted.wirelength,
                "{weight}"
            );
            for (index, (w, u)) in weighted
                .wire_gradient
                .iter()
                .zip(&plain.wire_gradient)
                .enumerate()
            {
                if index < 2 {
                    assert!(
                        (w.0 - weight * u.0).abs() <= 1e-12 * u.0.abs().max(1.0)
                            && (w.1 - weight * u.1).abs() <= 1e-12 * u.1.abs().max(1.0),
                        "{weight}, cell {index}: {w:?} against {u:?}"
                    );
                    assert_ne!(w, u, "the net pulls its cells");
                } else {
                    assert_eq!(w, u, "cell {index} is in no net");
                }
            }
            assert_eq!(weighted.energy, plain.energy);
            assert_eq!(weighted.overflow, plain.overflow);
            assert_eq!(weighted.density_gradient, plain.density_gradient);
            // The gradient is that of the weighted objective, by central
            // differences, and what the kernel states for the weighted net.
            let value = |at: &[(f64, f64)]| model.evaluate(at, 2.0).unwrap().wirelength;
            for index in [0, 1] {
                for axis in [0, 1] {
                    let mut plus = at.clone();
                    let mut minus = at.clone();
                    if axis == 0 {
                        plus[index].0 += h;
                        minus[index].0 -= h;
                    } else {
                        plus[index].1 += h;
                        minus[index].1 -= h;
                    }
                    let difference = (value(&plus) - value(&minus)) / (2.0 * h);
                    let analytic = if axis == 0 {
                        weighted.wire_gradient[index].0
                    } else {
                        weighted.wire_gradient[index].1
                    };
                    assert!(
                        (analytic - difference).abs() <= 1e-7 * difference.abs().max(1.0),
                        "{weight}, cell {index}, axis {axis}: {analytic} vs {difference}"
                    );
                }
            }
            let direct = wirelength::evaluate(&at[..4], &model.nets, 2.0).unwrap();
            assert_eq!(direct.value, weighted.wirelength);
            assert_eq!(direct.gradient[..4], weighted.wire_gradient[..4]);
            // The preconditioner: the diagonal counts the weight per pin.
            let lambda = 0.75;
            let direction = model.direction(&weighted, lambda);
            assert_eq!(direction.len(), at.len());
            for (index, d) in direction.iter().enumerate() {
                let degree = model.degrees.get(index).copied().unwrap_or(0.0);
                let scale = (degree + lambda).max(1.0);
                let w = weighted.wire_gradient[index];
                let g = weighted.density_gradient[index];
                assert_eq!(
                    *d,
                    ((w.0 + lambda * g.0) / scale, (w.1 + lambda * g.1) / scale),
                    "cell {index}, weight {weight}"
                );
            }
        }
        // A weight of one is the unweighted model, bit for bit.
        let mut one = populated(0.0, 0.0);
        one.nets[0].weight = 1.0;
        let same = one.evaluate(&at, 2.0).unwrap();
        assert_eq!(same.wirelength, plain.wirelength);
        assert_eq!(same.wire_gradient, plain.wire_gradient);
        assert_eq!(same.density_gradient, plain.density_gradient);
        assert_eq!(one.hpwl(&at).1, one.hpwl(&at).0);
    }

    /// The two half-perimeter wirelengths of [`Model::hpwl`]: the one the
    /// pins span, which the telemetry reports, and the weighted one the
    /// `lambda` schedule judges.
    #[test]
    fn hpwl_weighs_the_spans_for_the_schedule() {
        let at = positions();
        let centre = |cell: usize| Pin::Movable {
            cell,
            offset: (0.5, 0.5),
        };
        let mut model = populated(0.0, 0.0);
        model.nets.push(Net {
            weight: 3.0,
            pins: vec![centre(2), centre(3)],
        });
        model.net_names = vec!["a", "b"];
        let span = |pins: &[Pin]| {
            let (mut low, mut high) = (
                (f64::INFINITY, f64::INFINITY),
                (f64::NEG_INFINITY, f64::NEG_INFINITY),
            );
            for pin in pins {
                let Pin::Movable { cell, offset } = *pin else {
                    panic!("movable")
                };
                let (x, y) = (at[cell].0 + offset.0, at[cell].1 + offset.1);
                low = (low.0.min(x), low.1.min(y));
                high = (high.0.max(x), high.1.max(y));
            }
            high.0 - low.0 + high.1 - low.1
        };
        let (plain, weighted) = model.hpwl(&at);
        assert_eq!(
            plain,
            (span(&model.nets[0].pins) + span(&model.nets[1].pins)) * model.unit
        );
        assert_eq!(
            weighted,
            (span(&model.nets[0].pins) + 3.0 * span(&model.nets[1].pins)) * model.unit
        );
        // Without weights the two are one sum.
        let unit = populated(0.0, 0.0);
        assert_eq!(unit.hpwl(&at).0, unit.hpwl(&at).1);
        assert_eq!(
            model.hpwl(&at).0,
            unit.hpwl(&at).0 + span(&model.nets[1].pins)
        );
    }

    #[test]
    fn blocked_is_the_complement_of_the_free_intervals() {
        let rect = |x, y, width, height| Rect {
            x,
            y,
            width,
            height,
        };
        // Two rows with a gap above them, the upper one cut by a macro.
        let free = [
            rect(0.0, 0.0, 8.0, 2.0),
            rect(0.0, 2.0, 3.0, 2.0),
            rect(5.0, 2.0, 3.0, 2.0),
        ];
        assert_eq!(
            blocked(8.0, 6.0, &free),
            [rect(3.0, 2.0, 2.0, 2.0), rect(0.0, 4.0, 8.0, 2.0)]
        );
    }

    /// A model whose cell `a` of size 2 by 2 is drawn to the guide `rect`
    /// with weight 1 and softness 1, over a 16 by 12 region of 4 bins.
    fn guided(rect: Rect) -> Model<'static> {
        let mut model = populated(0.0, 0.0);
        model.sizes[0] = (2.0, 2.0);
        model.softness = 1.0;
        model.guide_weight = 1.0;
        model.guide_bounds = vec![1.0, 0.0, 0.0, 0.0];
        model.guides = vec![Guide {
            rects: vec![rect],
            members: vec![0],
        }];
        model
    }

    /// The gradient stays that of the penalty at another softness, and with
    /// disjoint rectangles, also midway between them.
    #[test]
    fn guide_gradient_holds_for_any_softness_and_disjoint_rectangles() {
        let rect = |x| Rect {
            x,
            y: 4.0,
            width: 2.0,
            height: 2.0,
        };
        for softness in [1.0, 2.0, 3.5] {
            let mut model = guided(rect(0.0));
            model.softness = softness;
            model.guides[0].rects.push(rect(8.0));
            // Centres midway between the boxes, then off the middle and off
            // the axis; the other cells of the model stay where they are.
            for (cx, cy) in [(5.0, 5.0), (4.0, 5.0), (6.5, 7.0), (12.0, 5.0)] {
                let at = |dx: f64, dy: f64| {
                    let mut at = vec![(1.0, 1.0); model.sizes.len()];
                    at[0] = (cx - 1.0 + dx, cy - 1.0 + dy);
                    at
                };
                let h = 1e-6;
                let value = |dx, dy| model.guide(&at(dx, dy)).value;
                let numeric = (
                    (value(h, 0.0) - value(-h, 0.0)) / (2.0 * h),
                    (value(0.0, h) - value(0.0, -h)) / (2.0 * h),
                );
                let gradient = model.guide(&at(0.0, 0.0)).gradient[0];
                assert!(
                    (gradient.0 - numeric.0).abs() < 1e-6 && (gradient.1 - numeric.1).abs() < 1e-6,
                    "softness {softness} at ({cx}, {cy}): {gradient:?} vs {numeric:?}"
                );
            }
        }
    }

    /// The `GUIDE` penalty is zero inside the rectangle, grows smoothly
    /// from zero at its boundary, and its gradient matches central
    /// differences at interior, boundary and exterior centres, including
    /// the softness where the force saturates and the exterior of a corner.
    #[test]
    fn guide_gradient_matches_finite_differences() {
        let rect = Rect {
            x: 3.0,
            y: 4.0,
            width: 5.0,
            height: 2.0,
        };
        let model = guided(rect);
        // The lower left corner of the 2 by 2 cell for each centre.
        let centre = |cx: f64, cy: f64| (cx - 1.0, cy - 1.0);
        let at = |cell: (f64, f64)| {
            vec![
                cell,
                (4.2, 7.7),
                (9.1, 3.4),
                (12.5, 9.8),
                (2.6, 5.9),
                (8.3, 1.2),
                (13.4, 6.6),
            ]
        };
        // Interior: no penalty and no force.
        for cell in [
            centre(5.0, 5.0),
            centre(3.0, 4.0),
            centre(8.0, 6.0),
            centre(7.0, 5.0),
        ] {
            let term = model.guide(&at(cell));
            assert_eq!(
                (term.value, term.gradient[0]),
                (0.0, (0.0, 0.0)),
                "{cell:?}"
            );
            assert!(term.gradient[1..].iter().all(|&g| g == (0.0, 0.0)));
        }
        // The penalty grows with the distance and is smooth at the softness.
        let far = |cell: (f64, f64)| model.guide(&at(cell)).value;
        assert!(far(centre(10.0, 5.0)) < far(centre(11.0, 5.0)));
        // Two softnesses below the rectangle: `2 - ln 3`.
        assert!((far(centre(3.0, 2.0)) - (2.0 - 3.0f64.ln())).abs() < 1e-12);
        // Boundary, exterior within the softness, beyond it, and beyond a
        // corner: the analytic gradient against central differences.
        let h = 1e-6;
        for cell in [
            centre(8.0, 5.0),
            centre(3.0, 6.0),
            centre(3.0, 4.0),
            centre(8.5, 5.0),
            centre(8.0, 7.25),
            centre(3.0, 2.0),
            centre(12.0, 5.0),
            centre(10.5, 8.0),
            centre(1.5, 2.5),
        ] {
            let term = model.guide(&at(cell));
            for axis in [0, 1] {
                let mut plus = at(cell);
                let mut minus = at(cell);
                if axis == 0 {
                    plus[0].0 += h;
                    minus[0].0 -= h;
                } else {
                    plus[0].1 += h;
                    minus[0].1 -= h;
                }
                let difference = (model.guide(&plus).value - model.guide(&minus).value) / (2.0 * h);
                let analytic = if axis == 0 {
                    term.gradient[0].0
                } else {
                    term.gradient[0].1
                };
                assert!(
                    (analytic - difference).abs() <= 1e-6 * difference.abs().max(1.0),
                    "{cell:?}, axis {axis}: {analytic} vs {difference}"
                );
            }
        }
        // The gradient points away from the rectangle, so descent draws
        // the cell to it, and is bounded by the weight times the softness.
        let term = model.guide(&at(centre(12.0, 5.0)));
        assert!(term.gradient[0].0 > 0.0 && term.gradient[0].1 == 0.0);
        assert!(term.gradient[0].0 <= 1.0);
        let term = model.guide(&at(centre(1.5, 2.5)));
        assert!(term.gradient[0].0 < 0.0 && term.gradient[0].1 < 0.0);
        assert!(term.gradient[0].0.hypot(term.gradient[0].1) <= 1.0);
        let term = model.guide(&at(centre(10.5, 8.0)));
        assert!(term.gradient[0].0 > 0.0 && term.gradient[0].1 > 0.0);
        // No guide, or a zero weight: no force anywhere.
        let plain = populated(0.0, 0.0);
        let term = plain.guide(&positions());
        assert_eq!(term.value, 0.0);
        assert!(term.gradient.iter().all(|&g| g == (0.0, 0.0)));
        let mut off = guided(rect);
        off.guide_weight = 0.0;
        let term = off.guide(&at(centre(12.0, 5.0)));
        assert_eq!((term.value, term.gradient[0]), (0.0, (0.0, 0.0)));
    }
}
