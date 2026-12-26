//! Deterministic physical metrics for a placed DEF design: half-perimeter
//! and rectilinear Steiner wirelength, bin density, how tightly the movable
//! cells sit together, the empty legal sites of the rows, the groups without
//! a `REGION` (their fill and the classes of the nets against them),
//! displacement from a reference placement, directional RUDY congestion and
//! what the placement keep-outs remove, reported as bounded JSON.
//!
//! [`evaluate`] reads a [`Design`], its LEF [`Technology`] and
//! [`MetricsOptions`], and returns a [`Report`] whose integers are exact.
//! Distances are DEF database units (DBU), areas square DEF DBU. A
//! representative point, and every quantity derived from one, may be a half
//! DBU; such values are held exactly as [`HalfDbu`] and printed as a decimal
//! with at most one fractional digit. Only the utilization, displacement
//! mean and RUDY densities are floating point: IEEE 754 results of a fixed
//! operation order, never NaN or infinite. [`Report::total_hpwl`] needs no
//! serialization.
//!
//! # Report schema, version `ariadne-pnr/metrics/4`
//!
//! Every object lists its keys in the order below. Version 2 adds the keys
//! `total_steiner`, `steiner_methods`, `steiner`, `steiner_method` and
//! `steiner_steps` to version 1; version 3 adds `top_groups` to `limits`,
//! the `class` of a listed net, and the `tightness`, `empty_sites` and
//! `groups` objects; version 4 adds the `keep_outs` object. None changes
//! another key.
//!
//! - `schema`: `"ariadne-pnr/metrics/4"`.
//! - `design`: the `DESIGN` name.
//! - `units`: `distance` `"DEF DBU"`, `area` `"DEF DBU^2"`, and the DEF and
//!   LEF `*_dbu_per_micron`. LEF geometry is converted to DEF DBU first.
//! - `envelope`: the closed rectangle evaluated, as `x` and `y` pairs, its
//!   `source` (`"die"` or `"option"`), and `outside` `"clipped"`: geometry
//!   beyond the envelope is cut off and, for footprints, only counted under
//!   `density.outside_envelope_area`.
//! - `grid`: `columns`, `rows`, `bins`; `bin_width` and `bin_height`, the size
//!   of each column and row, so an envelope's unit remainder falls on its
//!   first bins; `order` `"row-major: index = y * columns + x"`, the index of
//!   every per-bin array; and `boundary`: a bin owns `[low, high)` except the
//!   last on an axis, which owns `[low, high]`, so a line on a shared
//!   boundary belongs to the bin above or right of it.
//! - `limits`: the `top_hotspots`, `top_nets` and `top_groups` requested.
//! - `population`: the components `total`, `movable` (`PLACED`), `fixed`,
//!   `cover` and `unplaced`; the `regular_nets` evaluated; the
//!   `special_nets` count, which enter no wirelength or congestion value; and
//!   the top-level `pins`.
//! - `wirelength`: `total_hpwl` and `total_steiner`, the sums over regular
//!   nets of the half perimeter and of the rectilinear Steiner tree estimate
//!   ([`steiner`]); `steiner_methods`, which gives for `exact`,
//!   `iterated_1_steiner` and `spanning_tree` the `point_limit`, the most
//!   distinct endpoint positions the method takes (`null` for the spanning
//!   tree, which takes every larger net), and the `nets` it estimated; and
//!   `nets` with the `total`, `returned` and `omitted` counts of its
//!   `items`, the `top_nets` nets of highest HPWL, ties by ascending name,
//!   each with `name`, `pins`, `hpwl`, `steiner`, `steiner_method`, `class`
//!   (`"intra_group"`, `"cross_boundary"` or `"ungrouped"`; see `groups`)
//!   and `bbox`
//!   (`[x_low, y_low, x_high, y_high]`, `null` for a net without endpoints).
//!   A net's `steiner` is at least its `hpwl`, equal to it up to three
//!   distinct endpoint positions, a minimum under the `exact` method and at
//!   most the net's minimum spanning tree length under every method. A net
//!   without endpoints or with one position has a `steiner` of 0.
//! - `density`: the `movable_area`, `immutable_area` and `occupied_area`
//!   summed over bins, where overlapping footprints each count in full; the
//!   per-bin arrays `bin_area`, `movable`, `immutable`, `occupied` and
//!   `utilization` (`occupied / bin_area`); and `histogram`, the number of
//!   bins in each utilization bucket `[k / 10, (k + 1) / 10)` for `k < 10`
//!   and `[1, infinity)` for `k = 10`.
//! - `tightness`: how tightly the `PLACED` movable footprints sit together:
//!   `footprint_area`, each footprint counted in full wherever it lies and
//!   overlaps counted; `bbox`, `[x_low, y_low, x_high, y_high]` of their
//!   enclosing rectangle, not clipped to the envelope; and `fill`,
//!   `footprint_area / bbox area`, the tightness. Without a placed movable
//!   component the box and the fill are `null` and the area is 0; a box
//!   without area has a `null` fill. Each fill is the ratio of two exact
//!   integers as the nearest double.
//! - `empty_sites`: the legal row sites (inside the die, under no `FIXED`
//!   or `COVER` footprint and under no keep-out) that no `PLACED`
//!   footprint meets, as `vacant_area` and `largest_area`, the area of the
//!   largest connected set of them. Two vacant sites connect through a
//!   shared horizontal or vertical edge of positive length, within or
//!   across rows. Sites under a `PLACED` footprint, under an immutable
//!   one, under a keep-out or outside the die separate; a site under a
//!   `PARTIAL` blockage is vacant like any other, the cap being no
//!   keep-out. The object is `null` when the legalizer cannot read the
//!   rows, the die, the components or a keep-out (for example, an
//!   unsupported or overlapping row). With no vacant site the areas are 0.
//! - `keep_outs`: what the placement keep-outs of the design, its
//!   `PLACEMENT` blockages and the halos of its `FIXED` and `COVER`
//!   components, remove from the rows and which placed cells they hit, in
//!   `DEF DBU^2`. `removed_area` is the area of the row sites that are
//!   free without the keep-outs and not free with them; `blockage_area`
//!   and `halo_area` measure each kind alone against the same rows without
//!   any keep-out, so a site under a blockage and a halo is in both and
//!   once in `removed_area`. A keep-out takes every site it shares area
//!   with, and removes nothing where the sites were already taken by an
//!   immutable footprint or lie outside the die. `overlapping_cells`
//!   counts the `PLACED` components whose footprint, in the placement the
//!   design holds, shares area with a keep-out; it is 0 after
//!   legalization. `detail` holds every keep-out within
//!   [`MAX_KEEP_OUTS`], with `total`, `returned` and `omitted` counts: the
//!   blockage rectangles in `BLOCKAGES` order, then the halos in
//!   `COMPONENTS` order, each with `soft`, `component` (the halo's
//!   component, `null` for a blockage) and `rect`
//!   `[x0, y0, x1, y1]`. A `PARTIAL` blockage is no keep-out and is not
//!   listed; `legalize::partial_occupancy` reports its cap. The object is
//!   `null` whenever `empty_sites` is.
//! - `displacement`: `null` without a reference; otherwise the `count` of
//!   movable components, their `l1_sum`, and `mean`, `p95` (nearest rank) and
//!   `max`, each `null` when the count is zero.
//! - `rudy`: the per-bin `horizontal_demand` and `vertical_demand` (wire
//!   length), `horizontal_supply` and `vertical_supply` (track length), the
//!   four `*_total` sums over bins, `supply` describing the `TRACKS` read, and
//!   `hotspots`: every bin and direction of positive demand, ranked by
//!   `ratio` (`demand / supply`, `null` for a zero-supply bin, which ranks
//!   first), ties by `x`, then `y`, then direction; `total`, `returned` and
//!   `omitted` count them. Supply counts distinct track coordinates per layer
//!   and axis. After clipping, distinct grids are visited in order of start,
//!   step and count. A grid sharing coordinates with 12 or more earlier grids
//!   returns `unsupported_track_overlap`.
//! - `groups`: what the `GROUPS` entries without a `REGION` make of the
//!   design. A group's members are the components it names, each once: a
//!   member without `*` or `%` is the component of that name and a pattern
//!   member is every component whose name matches, `*` standing for any
//!   sequence of characters and `%` for one; a member naming nothing
//!   contributes nothing. `hpwl` splits the regular nets' HPWL into
//!   `intra_group`, `cross_boundary` and `ungrouped`, and `nets` counts
//!   them; every regular net is in exactly one class, so the three sums
//!   equal `wirelength.total_hpwl` and `population.regular_nets`. A net is
//!   intra-group when all its endpoints are component pins whose components
//!   share one eligible group, cross-boundary when it has an endpoint on a
//!   member of an eligible group but no group holds all of them, as a net
//!   to a top-level pin, and ungrouped when no endpoint is on a member.
//!   `total` counts the eligible groups and `mean_fill` is the mean of the
//!   defined fill factors, `null` without one. `detail` holds the
//!   `top_groups` least compact of them with `total`, `returned` and
//!   `omitted` counts: by `fill` ascending, a group without a fill last,
//!   ties by ascending name. An item has `name`, `members` (resolved, any
//!   placement), `movable` (`PLACED` members), `footprint_area`, `bbox` and
//!   `fill`, defined as for `tightness` over the `PLACED` members; without
//!   one the box and the fill are `null` and the areas 0. A group bound to
//!   a `REGION` enters none of this. The aggregates take every eligible
//!   group, whatever the detail limit.
//! - `operations`: the bin visits made for footprints and for net boxes, and
//!   `steiner_steps`, the steps the Steiner estimates took
//!   ([`steiner::Tree::steps`]).
//!
//! # Complexity
//!
//! Evaluation indexes the LEF macros and DEF components and pins once, then
//! resolves `E` net endpoints by name, including the cost of reading their pin
//! geometry, and each `( * pin )` connection against every component and
//! every outright connection of the design. It retains one record per regular
//! net (`N`) and visits only the
//! `V` bins intersected by footprints and net boxes. With `C` components,
//! `B` bins and `A` bins on the larger axis, binning takes
//! `O(B + (C + N) log(1 + A) + V)` time. Deduplicating model names takes
//! `O(C log C)` time, hotspots cost `O(B log B)`, and reporting per-net
//! detail costs `O(N log N)` time. Reference lookups use binary search, and
//! displacement sorts at most `C` values. Storage is linear in the indexed
//! records, converted macro pins, track statements, `C`, `N` and `B`.
//! Track supply compares pairs of grids whose clipped spans overlap. For each
//! grid and row or column, it counts at most `2^11 - 1` subsets of earlier
//! intersections, regardless of how many coordinates each grid defines.
//! The Steiner estimate of a net with `m` resolved endpoints first copies,
//! sorts and deduplicates their positions, in `O(m log m)` time and `O(m)`
//! storage, none of which `steiner_steps` counts. Its `n` distinct positions
//! then cost what [`steiner`] documents: at most `81 (3^8 / 2 + 4 * 2^8)`
//! cell visits up to 9 positions, `O(n^4)` time up to 64 and `O(n log n)`
//! time beyond.
use crate::def::{self, Design};
use crate::geometry::DbuScale;
use crate::lef::Technology;
pub use crate::legalize::KeepOut;
use std::fmt;

mod density;
pub(crate) mod geometry;
pub mod grid;
mod groups;
/// The JSON writer the sibling `ariadne-wasm` crate shares. Not part of the
/// stable API, which is why it is hidden from the documentation.
#[doc(hidden)]
pub mod json;
mod rudy;
pub mod steiner;

pub use density::HISTOGRAM_BUCKETS;
/// The top-level pin box the sibling `ariadne-wasm` crate shares. Not part of
/// the stable API, which is why it is hidden from the documentation.
#[doc(hidden)]
pub use geometry::pin_bounds;

pub use grid::{Envelope, Grid};

use geometry::{by_name, Library, Scale};

/// The schema spelling of every report.
pub const SCHEMA: &str = "ariadne-pnr/metrics/4";

/// The most keep-outs a report lists; the counts stay exact.
pub const MAX_KEEP_OUTS: usize = 256;

/// The default `top_hotspots`, `top_nets` and `top_groups`.
pub const DEFAULT_DETAIL_LIMIT: usize = 100;
/// The largest permitted `top_hotspots`, `top_nets` and `top_groups`.
pub const MAX_DETAIL_LIMIT: usize = 1000;
/// The default number of bins on each axis.
pub const DEFAULT_GRID_AXIS: usize = 16;
/// The largest permitted number of bins on each axis.
pub const MAX_GRID_AXIS: usize = 256;
/// The most diagnostics an error lists; any further are counted only.
pub const MAX_DIAGNOSTICS: usize = 100;

/// A distance in half DEF DBU: an exact multiple of 0.5 DBU.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct HalfDbu(pub i128);

impl HalfDbu {
    /// The distance in DBU.
    pub fn to_f64(self) -> f64 {
        self.0 as f64 / 2.0
    }

    /// Whether the distance is a whole number of DBU.
    pub fn is_whole(self) -> bool {
        self.0 % 2 == 0
    }
}

impl From<i128> for HalfDbu {
    fn from(dbu: i128) -> Self {
        Self(dbu * 2)
    }
}

impl fmt::Display for HalfDbu {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let magnitude = self.0.unsigned_abs();
        let whole = magnitude / 2;
        if self.0 < 0 {
            f.write_str("-")?;
        }
        write!(f, "{whole}")?;
        if !self.is_whole() {
            f.write_str(".5")?;
        }
        Ok(())
    }
}

/// Why an endpoint, a bin or a whole evaluation could not be measured.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    LimitOutOfRange,
    GridOutOfRange,
    InvalidEnvelope,
    ZeroAreaBin,
    MissingDefScale,
    MissingEnvelope,
    PolygonalDieUnsupported,
    InexactScaleConversion,
    DuplicateComponent,
    DuplicateTopLevelPin,
    DuplicateMacro,
    UnknownMacro,
    MacroWithoutSize,
    UnknownComponent,
    UnplacedComponent,
    UnknownPin,
    UnknownTopLevelPin,
    PinPortUnplaced,
    MissingReference,
    ReferenceScaleMismatch,
    UnsupportedTrackOverlap,
    Overflow,
    /// A file the command-line tool could not read or parse.
    InvalidInput,
}

impl Code {
    /// The stable spelling of the code.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::LimitOutOfRange => "limit_out_of_range",
            Self::GridOutOfRange => "grid_out_of_range",
            Self::InvalidEnvelope => "invalid_envelope",
            Self::ZeroAreaBin => "zero_area_bin",
            Self::MissingDefScale => "missing_def_scale",
            Self::MissingEnvelope => "missing_envelope",
            Self::PolygonalDieUnsupported => "polygonal_die_unsupported",
            Self::InexactScaleConversion => "inexact_scale_conversion",
            Self::DuplicateComponent => "duplicate_component",
            Self::DuplicateTopLevelPin => "duplicate_top_level_pin",
            Self::DuplicateMacro => "duplicate_macro",
            Self::UnknownMacro => "unknown_macro",
            Self::MacroWithoutSize => "macro_without_size",
            Self::UnknownComponent => "unknown_component",
            Self::UnplacedComponent => "unplaced_component",
            Self::UnknownPin => "unknown_pin",
            Self::UnknownTopLevelPin => "unknown_top_level_pin",
            Self::PinPortUnplaced => "pin_port_unplaced",
            Self::MissingReference => "missing_reference",
            Self::ReferenceScaleMismatch => "reference_scale_mismatch",
            Self::UnsupportedTrackOverlap => "unsupported_track_overlap",
            Self::Overflow => "overflow",
            Self::InvalidInput => "invalid_input",
        }
    }
}

/// One defect found while evaluating, and the record it concerns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetricDiagnostic {
    pub code: Code,
    pub subject: String,
    pub message: String,
}

impl MetricDiagnostic {
    pub(crate) fn new(code: Code, subject: String, message: impl Into<String>) -> Self {
        Self {
            code,
            subject,
            message: message.into(),
        }
    }
}

impl fmt::Display for MetricDiagnostic {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} [{}]: {}",
            self.subject,
            self.code.as_str(),
            self.message
        )
    }
}

/// An evaluation that produced no report: every diagnostic found, up to
/// [`MAX_DIAGNOSTICS`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MetricsError {
    pub diagnostics: Vec<MetricDiagnostic>,
    /// Diagnostics beyond [`MAX_DIAGNOSTICS`].
    pub omitted: usize,
}

impl MetricsError {
    /// An error holding one diagnostic.
    pub fn single(code: Code, subject: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            diagnostics: vec![MetricDiagnostic::new(code, subject.into(), message)],
            omitted: 0,
        }
    }
}

impl fmt::Display for MetricsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} diagnostic(s)", self.diagnostics.len() + self.omitted)?;
        for diagnostic in &self.diagnostics {
            write!(f, "\n{diagnostic}")?;
        }
        Ok(())
    }
}

impl std::error::Error for MetricsError {}

/// Gathers diagnostics as the evaluation proceeds.
#[derive(Debug, Default)]
pub(crate) struct Collector {
    error: MetricsError,
}

impl Collector {
    pub(crate) fn push(
        &mut self,
        code: Code,
        subject: impl Into<String>,
        message: impl Into<String>,
    ) {
        self.record(MetricDiagnostic::new(code, subject.into(), message));
    }

    pub(crate) fn record(&mut self, diagnostic: MetricDiagnostic) {
        if self.error.diagnostics.len() < MAX_DIAGNOSTICS {
            self.error.diagnostics.push(diagnostic);
        } else {
            self.error.omitted += 1;
        }
    }

    pub(crate) fn is_clear(&self) -> bool {
        self.error.diagnostics.is_empty()
    }

    pub(crate) fn finish(self) -> Option<MetricsError> {
        (!self.is_clear()).then_some(self.error)
    }
}

/// A reference placement: the location of each placed component, by name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reference {
    locations: Vec<(String, (i64, i64))>,
    scale: Option<DbuScale>,
}

impl Reference {
    /// The reference placement held in `design`, whose DEF DBU must match the
    /// evaluated design's. Placed coordinates require a declared scale and
    /// each placed component name must be unique.
    pub fn from_design(design: &Design) -> Result<Self, MetricsError> {
        let mut locations: Vec<_> = design
            .components
            .iter()
            .filter_map(|component| match component.placement {
                def::Placement::Placed(position)
                | def::Placement::Fixed(position)
                | def::Placement::Cover(position) => {
                    Some((component.name.clone(), position.location))
                }
                def::Placement::Unplaced => None,
            })
            .collect();
        if !locations.is_empty() && design.scale.is_none() {
            return Err(MetricsError::single(
                Code::MissingDefScale,
                "reference",
                "the reference contains placed coordinates but declares no UNITS DISTANCE MICRONS",
            ));
        }
        locations.sort_by(|a, b| a.0.cmp(&b.0));
        if let Some(pair) = locations.windows(2).find(|pair| pair[0].0 == pair[1].0) {
            return Err(MetricsError::single(
                Code::DuplicateComponent,
                pair[0].0.clone(),
                "the reference declares two placed components of this name",
            ));
        }
        Ok(Self {
            locations,
            scale: design.scale,
        })
    }

    fn location(&self, name: &str) -> Option<(i64, i64)> {
        self.locations
            .binary_search_by(|entry| entry.0.as_str().cmp(name))
            .ok()
            .map(|index| self.locations[index].1)
    }
}

/// What an evaluation measures, and how much of it it reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetricsOptions {
    /// Bins on the x axis, 1 to [`MAX_GRID_AXIS`].
    pub columns: usize,
    /// Bins on the y axis, 1 to [`MAX_GRID_AXIS`].
    pub rows: usize,
    /// The rectangle to evaluate; the rectangular `DIEAREA` when `None`.
    pub envelope: Option<Envelope>,
    /// Hotspots to list, 0 to [`MAX_DETAIL_LIMIT`].
    pub top_hotspots: usize,
    /// Nets to list, 0 to [`MAX_DETAIL_LIMIT`].
    pub top_nets: usize,
    /// Groups to list, 0 to [`MAX_DETAIL_LIMIT`].
    pub top_groups: usize,
}

impl Default for MetricsOptions {
    fn default() -> Self {
        Self {
            columns: DEFAULT_GRID_AXIS,
            rows: DEFAULT_GRID_AXIS,
            envelope: None,
            top_hotspots: DEFAULT_DETAIL_LIMIT,
            top_nets: DEFAULT_DETAIL_LIMIT,
            top_groups: DEFAULT_DETAIL_LIMIT,
        }
    }
}

impl MetricsOptions {
    /// Whether every option lies in its permitted range.
    pub fn validate(&self) -> Result<(), MetricsError> {
        for (name, value) in [
            ("top_hotspots", self.top_hotspots),
            ("top_nets", self.top_nets),
            ("top_groups", self.top_groups),
        ] {
            if value > MAX_DETAIL_LIMIT {
                return Err(MetricsError::single(
                    Code::LimitOutOfRange,
                    format!("--{name}"),
                    format!("the limit must lie between 0 and {MAX_DETAIL_LIMIT}"),
                ));
            }
        }
        Ok(())
    }
}

/// The macros `design` instantiates, converted to DEF DBU, for the placer.
pub(crate) fn macro_library<'a>(
    design: &'a Design,
    technology: &'a Technology,
    def_scale: DbuScale,
) -> Result<Library<'a>, MetricsError> {
    let scale = Scale::new(def_scale, technology.scale);
    let mut collector = Collector::default();
    let library = Library::build(design, technology, &scale, &mut collector);
    match collector.finish() {
        Some(error) => Err(error),
        None => Ok(library),
    }
}

/// Where the envelope came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnvelopeSource {
    /// The `DIEAREA`, a rectangle.
    Die,
    /// [`MetricsOptions::envelope`].
    Option,
}

impl EnvelopeSource {
    fn as_str(self) -> &'static str {
        match self {
            Self::Die => "die",
            Self::Option => "option",
        }
    }
}

/// How a regular net relates to the groups without a `REGION`; see the
/// schema in the module documentation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetClass {
    /// Every endpoint is a component pin, and one eligible group holds all
    /// of their components.
    IntraGroup,
    /// An endpoint is on a member of an eligible group, and no one group
    /// holds all of the endpoints.
    CrossBoundary,
    /// No endpoint is on a member of an eligible group.
    Ungrouped,
}

impl NetClass {
    /// The stable spelling of the class.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::IntraGroup => "intra_group",
            Self::CrossBoundary => "cross_boundary",
            Self::Ungrouped => "ungrouped",
        }
    }

    /// The position of the class in [`GroupSplit`].
    fn index(self) -> usize {
        match self {
            Self::IntraGroup => 0,
            Self::CrossBoundary => 1,
            Self::Ungrouped => 2,
        }
    }
}

/// One regular net's wirelength.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetMetrics {
    pub name: String,
    /// The endpoints the net joins: a `( * pin )` connection counts once for
    /// each component it stands for.
    pub pins: usize,
    pub hpwl: HalfDbu,
    /// The net's relation to the groups; see the schema.
    pub class: NetClass,
    /// The length of the rectilinear Steiner tree estimate of the endpoints.
    pub steiner: HalfDbu,
    /// How [`steiner`] built that tree.
    pub steiner_method: steiner::Method,
    /// `[x_low, y_low, x_high, y_high]` of the endpoints; `None` without any.
    pub bbox: Option<[HalfDbu; 4]>,
}

/// Wirelength over the regular nets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wirelength {
    /// The HPWL summed over the nets.
    pub total: HalfDbu,
    /// The Steiner estimates summed over the nets.
    pub total_steiner: HalfDbu,
    /// The HPWL and the count of the regular nets per [`NetClass`], in the
    /// order `intra_group`, `cross_boundary`, `ungrouped`.
    pub by_class: GroupSplit,
    /// Every regular net, in `NETS` order.
    pub nets: Vec<NetMetrics>,
}

/// The regular nets of one design split by their [`NetClass`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GroupSplit {
    /// The HPWL of each class, in the order `intra_group`,
    /// `cross_boundary`, `ungrouped`.
    pub hpwl: [HalfDbu; 3],
    /// The nets of each class, in the same order.
    pub nets: [usize; 3],
}

/// How tightly placed footprints sit together.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tightness {
    /// The footprint area, each footprint counted in full.
    pub footprint_area: i128,
    /// `[x_low, y_low, x_high, y_high]` of the enclosing rectangle; `None`
    /// without a footprint.
    pub bbox: Option<[HalfDbu; 4]>,
    /// `footprint_area / bbox area`; `None` without a box of positive area.
    pub fill: Option<f64>,
}

impl Tightness {
    /// The tightness without a footprint.
    pub const EMPTY: Self = Self {
        footprint_area: 0,
        bbox: None,
        fill: None,
    };
}

/// The empty legal sites of the rows, in square DEF DBU.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EmptySites {
    /// Every vacant legal site.
    pub vacant_area: i128,
    /// The largest connected set of vacant legal sites.
    pub largest_area: i128,
}

/// What the placement keep-outs of the design remove and hit; see the
/// schema in the module documentation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeepOuts {
    /// The area of the row sites free without the keep-outs and not with
    /// them.
    pub removed_area: i128,
    /// The same for the placement blockages alone.
    pub blockage_area: i128,
    /// The same for the halos alone.
    pub halo_area: i128,
    /// The `PLACED` components whose footprint shares area with a keep-out.
    pub overlapping_cells: usize,
    /// Every keep-out of the design.
    pub total: usize,
    /// The first [`MAX_KEEP_OUTS`] of them.
    pub items: Vec<KeepOut>,
}

/// One group's compactness.
#[derive(Debug, Clone, PartialEq)]
pub struct GroupMetrics {
    pub name: String,
    /// The components the group names, each once.
    pub members: usize,
    /// The `PLACED` members.
    pub movable: usize,
    /// The footprint area of the `PLACED` members, each counted in full.
    pub footprint_area: i128,
    /// The enclosing rectangle of the `PLACED` members' footprints; `None`
    /// without one.
    pub bbox: Option<[HalfDbu; 4]>,
    /// The fill factor: `footprint_area / bbox area`; `None` without a box
    /// of positive area.
    pub fill: Option<f64>,
}

/// The groups without a `REGION` and the regular nets' relation to them.
#[derive(Debug, Clone, PartialEq)]
pub struct Groups {
    /// The eligible groups.
    pub total: usize,
    /// The mean of the defined fill factors; `None` without one.
    pub mean_fill: Option<f64>,
    /// The regular nets by [`NetClass`].
    pub split: GroupSplit,
    /// The listed groups; see the schema.
    pub items: Vec<GroupMetrics>,
}

/// The footprint area in one bin, in square DEF DBU.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BinDensity {
    /// The bin's own area.
    pub area: i128,
    pub movable: i128,
    pub immutable: i128,
}

impl BinDensity {
    /// `movable + immutable`, so overlapping footprints each count in full.
    pub fn occupied(&self) -> i128 {
        self.movable + self.immutable
    }

    /// `occupied / area`.
    pub fn utilization(&self) -> f64 {
        self.occupied() as f64 / self.area as f64
    }
}

/// Footprint area per bin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Density {
    /// Every bin in grid order.
    pub bins: Vec<BinDensity>,
    /// Footprint area of movable and of immutable components beyond the
    /// envelope.
    pub outside_movable: i128,
    pub outside_immutable: i128,
    /// Bin counts per utilization bucket; see the schema.
    pub histogram: Vec<usize>,
}

/// L1 displacement of the movable components from a reference placement.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Displacement {
    pub count: usize,
    pub l1_sum: i128,
    pub mean: Option<f64>,
    pub p95: Option<i128>,
    pub max: Option<i128>,
}

/// A wire or track direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Direction {
    Horizontal,
    Vertical,
}

impl Direction {
    /// The stable spelling of the direction.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Horizontal => "horizontal",
            Self::Vertical => "vertical",
        }
    }
}

/// One bin and direction with positive demand.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hotspot {
    pub x: usize,
    pub y: usize,
    pub direction: Direction,
    pub demand: f64,
    pub supply: i128,
    /// `demand / supply`; `None` for a zero-supply bin.
    pub ratio: Option<f64>,
}

/// A `TRACKS` layer entry that supplies no track.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnsupportedTracks {
    /// The zero-based `TRACKS` statement.
    pub statement: usize,
    pub layer: String,
    pub reason: &'static str,
}

/// Directional RUDY per bin.
#[derive(Debug, Clone, PartialEq)]
pub struct Rudy {
    pub horizontal_demand: Vec<f64>,
    pub vertical_demand: Vec<f64>,
    pub horizontal_demand_total: f64,
    pub vertical_demand_total: f64,
    pub horizontal_supply: Vec<i128>,
    pub vertical_supply: Vec<i128>,
    pub horizontal_supply_total: i128,
    pub vertical_supply_total: i128,
    /// The `TRACKS` statements read.
    pub track_statements: usize,
    /// The layer entries on them.
    pub layer_entries: usize,
    /// The first entries that supply no track; see the schema.
    pub unsupported: Vec<UnsupportedTracks>,
    pub unsupported_omitted: usize,
    /// Bin and direction pairs of positive demand.
    pub hotspot_total: usize,
    /// The `top_hotspots` of them; see the schema.
    pub hotspots: Vec<Hotspot>,
}

/// What the design holds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Population {
    pub components: usize,
    pub movable: usize,
    pub fixed: usize,
    pub cover: usize,
    pub unplaced: usize,
    pub regular_nets: usize,
    pub special_nets: usize,
    pub top_level_pins: usize,
}

/// How much work an evaluation did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Operations {
    /// Bins entered by component footprints.
    pub footprint_bin_visits: u128,
    /// Bins entered by net boxes.
    pub net_box_bin_visits: u128,
    /// Steps taken by the Steiner estimates; see [`steiner::Tree::steps`].
    pub steiner_steps: u128,
}

/// The result of an evaluation; see the schema in the module documentation.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub design: String,
    pub def_dbu_per_micron: i64,
    pub lef_dbu_per_micron: i64,
    pub envelope: Envelope,
    pub envelope_source: EnvelopeSource,
    pub grid: Grid,
    pub top_hotspots: usize,
    pub top_nets: usize,
    pub top_groups: usize,
    pub population: Population,
    pub wirelength: Wirelength,
    pub density: Density,
    pub tightness: Tightness,
    pub empty_sites: Option<EmptySites>,
    pub keep_outs: Option<KeepOuts>,
    pub displacement: Option<Displacement>,
    pub rudy: Rudy,
    pub groups: Groups,
    pub operations: Operations,
}

impl Report {
    /// The HPWL summed over the regular nets.
    pub fn total_hpwl(&self) -> HalfDbu {
        self.wirelength.total
    }

    /// The rectilinear Steiner estimate summed over the regular nets.
    pub fn total_steiner(&self) -> HalfDbu {
        self.wirelength.total_steiner
    }

    /// The report as JSON, in the schema of the module documentation.
    pub fn to_json(&self) -> String {
        let mut out = String::new();
        self.write_json(&mut out);
        out
    }
}

/// Measures `design` against `library`.
///
/// Geometry and reference defects are collected in a [`MetricsError`].
/// An evaluation with any error produces no report. The DEF `UNITS` scale is
/// required, as is a rectangular envelope: the option, or a `DIEAREA` that is
/// a rectangle.
pub fn evaluate(
    design: &Design,
    library: &Technology,
    options: &MetricsOptions,
    reference: Option<&Reference>,
) -> Result<Report, MetricsError> {
    options.validate()?;
    let def_scale = design.scale.ok_or_else(|| {
        MetricsError::single(
            Code::MissingDefScale,
            "UNITS",
            "the DEF design declares no UNITS DISTANCE MICRONS, so DEF DBU is undefined",
        )
    })?;
    if let Some(reference) = reference {
        if reference.scale.is_some_and(|scale| scale != def_scale) {
            return Err(MetricsError::single(
                Code::ReferenceScaleMismatch,
                "reference",
                "the reference declares another UNITS DISTANCE MICRONS than the design",
            ));
        }
    }
    let (envelope, envelope_source) = match options.envelope {
        Some(envelope) => (envelope, EnvelopeSource::Option),
        None => (die_envelope(design)?, EnvelopeSource::Die),
    };
    let grid = Grid::new(envelope, options.columns, options.rows)?;
    let mut collector = Collector::default();
    let scale = Scale::new(def_scale, library.scale);
    let lef_dbu_per_micron = library.scale.dbu_per_micron();
    let index = Library::build(design, library, &scale, &mut collector);
    let components = by_name(
        design.components.iter().map(|c| c.name.as_str()),
        Code::DuplicateComponent,
        &mut collector,
    );
    let pins = by_name(
        design.pins.iter().map(|p| p.name.as_str()),
        Code::DuplicateTopLevelPin,
        &mut collector,
    );
    let mut operations = Operations::default();
    let members = design.unbound_groups();
    let membership = groups::membership(&members);
    let wirelength = geometry::wirelength(
        design,
        &index,
        &components,
        &pins,
        &membership,
        &mut collector,
        &mut operations,
    );
    let density = density::density(design, &index, &grid, &mut operations);
    let tightness = groups::tightness(design, &index);
    let empty_sites = groups::empty_sites(design, library);
    let keep_outs = groups::keep_outs(design, library);
    let groups = groups::groups(&members, &index);
    let displacement = reference.map(|r| density::displacement(design, r, &mut collector));
    let rudy = rudy::rudy(
        &rudy::RudyInput {
            design,
            technology: library,
            grid: &grid,
            wirelength: &wirelength,
            top_hotspots: options.top_hotspots,
        },
        &mut operations,
    );
    if let Some(error) = collector.finish() {
        return Err(error);
    }
    let density = density?;
    let rudy = rudy?;
    let tightness = tightness?;
    let empty_sites = empty_sites?;
    let mut groups = groups?;
    groups.split = wirelength.by_class;
    groups.truncate(options.top_groups);
    let population = population(design);
    Ok(Report {
        design: design.name.clone(),
        def_dbu_per_micron: def_scale.dbu_per_micron(),
        lef_dbu_per_micron,
        envelope,
        envelope_source,
        grid,
        top_hotspots: options.top_hotspots,
        top_nets: options.top_nets,
        top_groups: options.top_groups,
        population,
        wirelength,
        density,
        tightness,
        empty_sites,
        keep_outs,
        displacement,
        rudy,
        groups,
        operations,
    })
}

/// What `design` holds, by placement status.
fn population(design: &Design) -> Population {
    let mut population = Population {
        components: design.components.len(),
        regular_nets: design.nets.len(),
        special_nets: design.special_nets.len(),
        top_level_pins: design.pins.len(),
        ..Population::default()
    };
    for component in &design.components {
        match component.placement {
            def::Placement::Placed(_) => population.movable += 1,
            def::Placement::Fixed(_) => population.fixed += 1,
            def::Placement::Cover(_) => population.cover += 1,
            def::Placement::Unplaced => population.unplaced += 1,
        }
    }
    population
}

/// The `DIEAREA`, when it is a rectangle.
fn die_envelope(design: &Design) -> Result<Envelope, MetricsError> {
    let Some(die) = &design.die_area else {
        return Err(MetricsError::single(
            Code::MissingEnvelope,
            "DIEAREA",
            "the design declares no DIEAREA; supply an envelope",
        ));
    };
    let points = &die.points;
    let rectangle = match points.as_slice() {
        [a, b] => Some(Envelope::new(a.0, a.1, b.0, b.1)),
        _ => {
            let x0 = points.iter().map(|p| p.0).min().unwrap_or(0);
            let x1 = points.iter().map(|p| p.0).max().unwrap_or(0);
            let y0 = points.iter().map(|p| p.1).min().unwrap_or(0);
            let y1 = points.iter().map(|p| p.1).max().unwrap_or(0);
            let envelope = Envelope::new(x0, y0, x1, y1);
            is_rectangle(points, envelope).then_some(envelope)
        }
    };
    rectangle.ok_or_else(|| {
        MetricsError::single(
            Code::PolygonalDieUnsupported,
            "DIEAREA",
            "the die is not a rectangle; supply a rectangular envelope",
        )
    })
}

/// A rectangular ring follows the box's perimeter once in either direction.
/// The legalizer reads the die with the same check.
pub(crate) fn is_rectangle(points: &[(i64, i64)], envelope: Envelope) -> bool {
    let (width, height) = envelope.size();
    if width == 0 || height == 0 {
        return true; // Each caller handles a box without area itself.
    }
    let mut traveled = 0_i128;
    for ((ax, ay), (bx, by)) in points.iter().zip(points.iter().cycle().skip(1)) {
        let (dx, dy) = (
            i128::from(*bx) - i128::from(*ax),
            i128::from(*by) - i128::from(*ay),
        );
        let edge = match (dx, dy) {
            (0, 0) => continue,
            (_, 0) if *ay == envelope.y0 => dx,
            (0, _) if *ax == envelope.x1 => dy,
            (_, 0) if *ay == envelope.y1 => -dx,
            (0, _) if *ax == envelope.x0 => -dy,
            _ => return false,
        };
        if traveled != 0 && traveled.signum() != edge.signum() {
            return false;
        }
        traveled += edge;
    }
    traveled.abs() == 2 * (width + height)
}
