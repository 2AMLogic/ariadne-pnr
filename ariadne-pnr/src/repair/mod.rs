//! Post-placement repair of electrical violations: driver upsizing and
//! repeater insertion, then legalization and verification.
//!
//! [`repair`] reads a placed [`Design`], its LEF library and the timing
//! guidance a Chronos analysis exports ([`Guidance`]), and edits the design
//! where a driver is overloaded, a pin breaks a drive limit or a Steiner
//! branch is long: it swaps the driver for a stronger cell of the same
//! footprint, or splits the net with non-inverting repeaters. The edited
//! design is legalized with [`legalize::legalize`] and verified with
//! [`legalize::verify`]; a failure of either is an error and no partial
//! design comes back. [`hold`] is a separate pass that inserts delay cells
//! where a hold check fails. The input is never modified, `FIXED` and `COVER`
//! components keep their locations, and [`Repaired::report`] states, for
//! every net it touched, what the edited design's electrical model says.
//!
//! # Inputs and units
//!
//! - Capacitance is in femtofarads (fF), slew in picoseconds (ps) and length
//!   in DEF database units (DBU), as the guidance states them.
//! - [`RepairOptions::wire_capacitance_ff_per_dbu`]: the capacitance of a
//!   wire per DBU of Steiner wirelength, in fF/DBU.
//! - [`RepairOptions::pin_capacitance_ff`]: the input capacitance of a pin,
//!   in fF, by `(cell, pin)` of the cell's LEF `MACRO`; it covers the pins of
//!   every instance and of every candidate cell. A top-level port's
//!   capacitance is [`RepairOptions::port_capacitance_ff`], by port name.
//! - [`RepairOptions::max_capacitance_ff`]: the largest load a cell's output
//!   drives, in fF, by cell name, where the guidance states none: a
//!   candidate cell after an upsizing or a repeater.
//! - [`RepairOptions::max_wire_length_dbu`]: a root-to-sink path of a net's
//!   Steiner tree longer than this is a long branch. `None` judges no wire.
//! - [`RepairOptions::max_fanout`]: the most loads a net may have. `None`
//!   judges no fanout.
//! - `drive_ps_per_ff`, as the guidance states it, is a cell's drive
//!   resistance: how much its delay grows per fF of load. A smaller value is
//!   a stronger cell.
//!
//! - [`RepairOptions::slew`]: the slew estimate, off by default.
//!
//! # Slew model
//!
//! With [`RepairOptions::slew`] the pass estimates the 10 % to 90 %
//! transition at every pin of a net, before routing, from the placement
//! alone. It is an estimate, not a timing analysis.
//!
//! - **Driver.** The output transition is
//!   `S = intrinsic_slew_ps + slew_ps_per_ff * C`, `C` the loads' pin
//!   capacitances plus the wire capacitance per DBU times the Steiner tree
//!   length, in fF: the whole capacitance of the net, without the shielding
//!   of wire resistance, which errs on the slow side.
//! - **Wire.** Each edge of the Steiner tree, `l` DBU long, is a π segment
//!   of resistance `r*l` Ω and capacitance `c*l` fF, half at each end. The
//!   Elmore delay to a pin (Elmore, J. Appl. Phys. 19, 1948; Rubinstein,
//!   Penfield and Horowitz, IEEE TCAD 2, 1983) is
//!   `T = Σ r*l * (c*l/2 + D)` over the edges of its path from the driver,
//!   `D` the pin and wire capacitance downstream of the edge. Pins that share
//!   a point each add their capacitance there. 1 Ω·fF is 0.001 ps.
//! - **Pin.** The wire's own step transition is taken as `ln 9 * T`, that of
//!   a single pole (Bakoglu, *Circuits, Interconnections, and Packaging for
//!   VLSI*, 1990), and combined with the driver's by
//!   `sqrt(S² + (ln 9 * T)²)` (PERI: Kashyap et al., TAU 2002). Elmore
//!   overstates the delay of near pins, and rise and fall are one value: give
//!   the slower of the two.
//!
//! **Parameter sources.** `intrinsic_slew_ps` and `slew_ps_per_ff` are a
//! line through a Liberty output transition table of the cell at the input
//! slew and corner of interest, converted to 10 %–90 % (the library's
//! `slew_*_threshold_pct`) when it measures otherwise; a port's are those of
//! what drives it from outside. Wire resistance and capacitance come from the
//! technology's per-length values at the same corner, divided by the DEF
//! units. `drive_ps_per_ff` of the guidance is a delay coefficient and is not
//! used as a slew: it only ranks cells.
//!
//! **Limits.** A pin's limit is the smaller of the configured one — its
//! cell's [`SlewOptions::cell_max_transition_ps`], else
//! [`SlewOptions::max_transition_ps`], which alone applies to a top-level
//! port — and the `limit` of a `max_transition` violation of the guidance
//! that names the pin. A violation is bound to the one pin of the design its
//! spelling resolves to before any edit: a spelling that names none, or both
//! a port and an instance pin, limits nothing and stays `unverified`. Of
//! several violations on a pin, the tightest drives the edits and each one's
//! outcome is judged against its own limit. A driving pin is checked like any other, its
//! transition `S`, so a violation on a driver pin or a limit on a driver's
//! cell is judged. A net is `fail` when a pin is above its limit, `pass`
//! when a limit applies to a pin and every one that does holds, and
//! `unverified` when no limit applies or the estimate lacks data: the
//! driver's parameters, a load's capacitance or the whole set of pins.
//!
//! **Editing by slew.** A net with a pin above its limit is judged like an
//! overloaded one, with or without a violation in the guidance. A net the
//! guidance alone complains of, whose estimate passes, is listed and not
//! edited. Upsizing takes the weakest stronger compatible cell that holds the
//! capacitance limit and every transition limit, each candidate judged with
//! its own parameters and pin geometry whether or not the driver it replaces
//! has parameters; only when neither the net nor any stronger candidate can
//! be evaluated do the capacitance limits alone decide. The guidance's
//! `drive_ps_per_ff` still says which cells are stronger. When none does, the
//! net is split, and each segment also ends
//! before a pin of it would break its limit. The repeater is the buffer cell
//! of least drive, those with slew parameters preferred. At most one repeater
//! per load and one ahead of the first load are inserted, so a gap too long
//! for one stage stays `remaining`. The split assumes its targets; the report
//! measures the legalized design. A net upsized load can push an earlier
//! net of `NETS` above a limit: the report says `fail`, and a second pass
//! judges it. A net with an applicable limit that cannot be evaluated is
//! listed as `unverified`; a net absent from the report was not judged.
//!
//! To check the edited design, extract or estimate its parasitics at the same
//! corner and run a timing analysis on it; `tests/repair_slew_sta.rs` does so
//! with OpenSTA.
//!
//! # Guidance
//!
//! [`Guidance::parse`] reads the document under the compatibility contract
//! `ariadne-pnr/chronos-guidance/1` of [`crate::place::guidance`], which
//! judges the document, its version, `summary.nets_truncated` and the
//! `net_name` and `criticality` of every `nets` record, and refuses it with
//! a [`GuidanceError`] when one is malformed. The electrical members are
//! read under this module's own contract:
//!
//! - A `nets` record's `driver_pin` is `null`, a port name or
//!   `instance/pin`; `total_load_ff` and `max_cap_limit_ff` are `null` or a
//!   finite number of at least zero.
//! - `violations`, when present, is an array of objects whose `pin` is a
//!   string, whose `kind` is `max_capacitance` or `max_transition` and
//!   whose `limit` and `value` are finite numbers; `slack` is not read.
//! - `cell_groups`, when present, is an array of objects whose `cells` is an
//!   array of `{ name, drive_ps_per_ff, footprint }`: `name` a string, the
//!   drive `null` or a finite number of at least zero, the footprint `null`
//!   or a string. `buffer_cells` is such an array, and may be absent.
//! - A member that is not what this reads is a [`Code::MalformedGuidance`]
//!   diagnostic and is left out: the record, violation or cell it belongs
//!   to is used without it, or not at all. Nothing is refused for it.
//!
//! # Load model
//!
//! The load a net's driver sees is the sum of its loads' pin capacitances
//! and the capacitance of its wire, [`metrics::steiner`]'s rectilinear
//! Steiner tree over the driver and the loads, at their representative
//! points: the centre of a pin's LEF port shapes about its placement, or of
//! a top-level pin's shapes. The driver's own pin is no load. A load whose
//! capacitance is not declared makes the load of its net unknown. The
//! longest branch of a net is the longest path of that tree from the driver
//! to a load. A pin drives when LEF gives it `DIRECTION OUTPUT` or
//! `OUTPUT TRISTATE`, and a top-level pin when its `DIRECTION` is `INPUT`,
//! since it feeds the net from outside; a power or ground pin drives
//! nothing. Every other endpoint is a load, an `OUTPUT` pin included.
//!
//! # What is repaired
//!
//! A net of `NETS` is judged when its record states a load above its limit,
//! when a violation names a pin of it, or when its longest branch is long.
//! The limits are the record's `max_cap_limit_ff`, then the limit of a
//! `max_capacitance` violation on the net, then the declared limit of the
//! driver's cell. Each judged net is taken in `NETS` order and, unless a
//! policy below keeps it as it is, repaired by one edit:
//!
//! - **Upsizing**, for an overloaded net that is not long whose driver is an
//!   instance: the driver's cell is replaced by the weakest stronger
//!   compatible cell of its `cell_groups` group whose declared limit, when
//!   it states one, holds the recomputed load; with no declared limit among
//!   the stronger compatible cells, the weakest of them. A candidate is
//!   compatible when its `footprint` and the driver cell's are the same
//!   non-empty string, the LEF library declares its macro once with the
//!   driver cell's `SIZE`, it declares every pin the instance connects with
//!   the same LEF role, it has the same power and ground pins, the routed
//!   wiring that touches the instance's supply pins still would, and its
//!   `drive_ps_per_ff` is below the driver cell's, both stated. A candidate
//!   that cannot be shown compatible is not used. For a driver with several
//!   outputs, the first successful upsize in `NETS` order selects the cell
//!   for all its outputs. Each instance can be upsized once per pass.
//! - **Repeater insertion**, for a long net, and for an overloaded one that
//!   upsizing cannot repair: the loads are taken in order of position, then
//!   spelling, and joined into a chain of segments. The first is driven by
//!   the driver; each later one by a repeater whose input pin is targeted
//!   halfway between the last load of the segment before it and the first
//!   load of its own. A segment grows while it would still hold its
//!   driver's declared load, with the next repeater's input as a load
//!   halfway to the next load, and while its longest branch stays within
//!   the wire limit and its loads, the next repeater's input counted, stay
//!   within the fanout limit. A segment with a load always takes one; when
//!   the driver's path to the first load breaks the wire limit, or its load
//!   breaks a limit a halfway repeater would hold, the driver's segment has
//!   no load and drives one repeater halfway to that load. A net that needs
//!   no repeater is not split. The repeater
//!   is the usable `buffer_cells` cell of least drive: one whose macro the
//!   LEF library declares once with exactly one signal input and one signal
//!   output pin, and whose input capacitance and limit are declared. The
//!   original net keeps its name, its driver and its first segment; each
//!   later segment is a new net `net_rep1_out`, `net_rep2_out`, ..., driven
//!   by the repeater `net_rep1`, `net_rep2`, ..., a name taken by a
//!   component or a net of the design skipped, never an instance's name. The
//!   repeater's cell function is the guidance's declaration: `buffer_cells`
//!   lists non-inverting buffers. The split needs the driver's limit or the
//!   wire limit to place the first repeater ([`Code::InsufficientData`]).
//! - Otherwise the net is left as it is and a diagnostic says why.
//!
//! A net edited by upsizing has its driver's cell replaced in place; the
//! loads of that cell's other pins change with it, so their nets are judged
//! too. After the edits the design is legalized, with a target for each
//!   repeater and the locations of the other movable components as theirs,
//!   and verified. [`RepairError::Legalize`] and [`RepairError::Verify`]
//!   return no design.
//!
//! # Policies
//!
//! - **Connectivity.** Every load of a split net stays driven by its
//!   driver, through the repeaters, and no net gains a second driver; the
//!   pass checks this on the edited design and fails with
//!   [`RepairError::Connectivity`] otherwise.
//! - **Slew.** Without [`RepairOptions::slew`] a `max_transition` violation
//!   is never judged: its outcome is `unverified` and
//!   [`Code::SlewUnverified`] names it, as `slew` is for every judged net.
//!   With it, each violation is judged by the modeled transition and limit of
//!   the pin it names, on the net that pin is on after the edits.
//! - **Fanout.** A declared fanout limit is kept by every segment and
//!   rechecked on every judged net; a net above it is
//!   [`Code::FanoutExceeded`].
//! - **Special nets.** A `SPECIALNETS` entry is never edited: a record
//!   that overloads it or a violation on its pin is [`Code::SpecialNet`];
//!   any other record of it changes nothing.
//! - **`( * pin )` connections.** A net with one may stand for any number
//!   of pins; it is never edited and is [`Code::WildcardConnection`].
//! - **Wiring.** A net with `+ ROUTED`, `+ FIXED` or `+ COVER` wiring, in
//!   `NETS` or in a `SPECIALNETS` entry of the same name, is never edited;
//!   it is [`Code::RoutedNet`]. An instance with a signal pin on a wired net
//!   is neither replaced nor moved by legalization. A net that is also an
//!   unwired `SPECIALNETS` entry is [`Code::SpecialNet`] and not edited.
//! - **Supplies.** A replacement has the same power and ground pins. A
//!   repeater is used only when each of its supply pins is reached by a
//!   `( * pin )` connection, or the design connects no supply pin of that
//!   kind; otherwise [`Code::NoRepeater`]. A pin is connected by name or by
//!   a `( * pin )` connection its cell declares. The replacement must preserve
//!   each connected pin's LEF role. Legalization holds an instance in place if
//!   moving it would lose a supply contact. The contact check uses bounding
//!   rectangles for pin shapes and wires, so a wire in the recess of a
//!   non-convex pin can count as touching it. A via is represented by the wire
//!   width at its location. After a via, the check accepts contact on any layer.
//! - **Repeater direction.** Repeaters require a one-way signal and an
//!   always-enabled driver. Repair leaves the net intact and reports
//!   [`Code::UndirectedPin`] for an `OUTPUT TRISTATE`, `INOUT` or `FEEDTHRU`
//!   pin or a port with no declared direction when a split is needed. A
//!   tristate output still counts as a driver for load evaluation, and
//!   upsizing must preserve its ability to go high impedance.
//! - **Routed metal.** A replaced or moved instance must keep the wiring its
//!   supply pins touch, and may not bring a pin or obstruction onto wiring of
//!   another net: such a candidate is not used and such an instance is held.
//!   A repeater legalized onto another net's wiring is
//!   [`RepairError::RoutingShort`]. Wire ends reach as far as the router's end
//!   extension rule says; `WIREEXTENSION`, via pad sizes and spacing rules are
//!   not read.
//! - **Signal use.** A net is not edited when it, a port or a LEF pin on it
//!   declares `USE ANALOG`, `POWER`, `GROUND` or `TIEOFF`
//!   ([`Code::NonDigitalNet`]).
//! - **Routing rules.** A new segment keeps the net's `NONDEFAULTRULE`.
//! - **Incomplete nets.** A net with a connection that names no placed pin
//!   is not edited, and its limits are `unverified`, as they are for a net
//!   whose `SPECIALNETS` entry of the same name names connections.
//! - **Drivers.** A net with two or more output pins is never edited
//!   ([`Code::TwoDrivers`]); one with none cannot be split
//!   ([`Code::NoDriver`]). A record's `driver_pin` that disagrees with LEF
//!   is [`Code::DriverMismatch`]; LEF decides.
//! - **Unknown pins and nets.** A record naming no net is
//!   [`Code::UnknownNet`]; a `driver_pin` or a violation's `pin` that names
//!   no connection is [`Code::UnknownPin`], one that names connections of
//!   several nets [`Code::AmbiguousPin`].
//! - **Truncated guidance.** A net without a record is judged by its wire
//!   and by its violations alone, and [`Code::GuidanceTruncated`] says that
//!   the guidance leaves net bits out.
//! - **Size.** The guidance is bounded as [`crate::place::guidance`] bounds
//!   it; a split inserts at most one repeater per load.
//!
//! # Report schema `ariadne-pnr/repair/1`
//!
//! [`Report::to_json`] writes one object: `schema` and `design`; `edits`,
//! `violations`, `diagnostics` and `nets`, each `{ total, returned, omitted,
//! items }`, where at most [`MAX_ITEMS`] items are kept in a fixed order
//! and `omitted` counts the rest; and `legalization`, the legalizer's
//! figures. An edit is `{ kind: "upsizing", component, from_cell, to_cell,
//! net }` or `{ kind: "repeater", component, cell, from_net, net }`. A net
//! is `{ net, origin, capacitance: { load_ff, limit_ff, status }, wire: {
//! max_path_dbu, status }, fanout: { sinks, status }, slew: { status } }`, where
//! with [`RepairOptions::slew`] `slew` is `{ worst_ps, critical: { pin,
//! slew_ps, limit_ps }, status }`, `worst_ps` and `critical` `null` where
//! the model states none,
//! its origin `untouched`, `resized`, `load_resized`, `split`, `inserted`
//! or `displaced` (legalization moved a component of it), a status `pass`, `fail` or `unverified`, and a value the
//! model does not state `null`. A violation is `{ pin, kind, net, status }`
//! with status `repaired`, `remaining` or `unverified`. A diagnostic is
//! `{ code, subject, message }`. Equal inputs give byte-identical JSON.
//!
//! # Re-evaluation
//!
//! The report judges capacitance, wire and fanout from the declared pin and
//! wire capacitances, which are a model, and slew not at all or by the
//! estimate of the slew model. To settle the
//! edited nets, run the timing analysis again on the repaired design, write
//! its guidance and either read its `violations`, or pass it to [`repair`]
//! once more: a net the first pass left above its limit or without data is
//! judged again, [`Report::diagnostics`] names each with its code, and a
//! net already repaired needs no further edit. `ariadne-check` on a
//! submission proves the netlist unchanged by `klt equiv`.

use crate::def::Design;
use crate::legalize::{LegalizeError, Stats, Verification};
use crate::metrics::MetricsError;
use crate::place::guidance::GuidanceError;
use std::collections::HashMap;
use std::fmt;

mod edit;
pub(crate) mod electrical;
mod guidance;
pub mod hold;
mod report;
pub mod request;
mod slew;

pub use guidance::{CellDrive, Guidance, NetRecord, Violation, ViolationKind};
pub use slew::{SlewCheck, SlewDriver, SlewEstimate, SlewOptions};

/// The compatibility contract of the reports, as the JSON spells it.
pub const SCHEMA: &str = "ariadne-pnr/repair/1";
/// The most items each list of a report keeps; the counts stay exact.
pub const MAX_ITEMS: usize = 256;

/// The electrical data the guidance does not state, and the limits of the
/// wire and the fanout. See the module documentation for the units.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RepairOptions {
    /// The capacitance of a wire per DBU of Steiner wirelength, in fF/DBU:
    /// a finite number of at least zero.
    pub wire_capacitance_ff_per_dbu: f64,
    /// The input capacitance of a pin, in fF, by `(cell, pin)`. Every value
    /// is a finite number of at least zero.
    pub pin_capacitance_ff: HashMap<(String, String), f64>,
    /// The capacitance of a top-level port, in fF, by name.
    pub port_capacitance_ff: HashMap<String, f64>,
    /// The largest load a cell's output drives, in fF, by cell name: a
    /// finite number above zero.
    pub max_capacitance_ff: HashMap<String, f64>,
    /// The longest root-to-sink path a net's Steiner tree may have, in DBU:
    /// a finite number above zero.
    pub max_wire_length_dbu: Option<f64>,
    /// The most loads a net may have: at least one.
    pub max_fanout: Option<usize>,
    /// The pre-route slew estimate. `None` judges no slew.
    pub slew: Option<SlewOptions>,
}

impl RepairOptions {
    fn validate(&self) -> Result<(), RepairError> {
        let invalid = RepairError::InvalidOption;
        if !(self.wire_capacitance_ff_per_dbu.is_finite()
            && self.wire_capacitance_ff_per_dbu >= 0.0)
        {
            return Err(invalid("wire_capacitance_ff_per_dbu"));
        }
        let negative = |value: &f64| !(value.is_finite() && *value >= 0.0);
        if self.pin_capacitance_ff.values().any(negative) {
            return Err(invalid("pin_capacitance_ff"));
        }
        if self.port_capacitance_ff.values().any(negative) {
            return Err(invalid("port_capacitance_ff"));
        }
        if self
            .max_capacitance_ff
            .values()
            .any(|value| !(value.is_finite() && *value > 0.0))
        {
            return Err(invalid("max_capacitance_ff"));
        }
        if self
            .max_wire_length_dbu
            .is_some_and(|length| !(length.is_finite() && length > 0.0))
        {
            return Err(invalid("max_wire_length_dbu"));
        }
        if self.max_fanout.is_some_and(|fanout| fanout == 0) {
            return Err(invalid("max_fanout"));
        }
        if let Some(name) = self.slew.as_ref().and_then(SlewOptions::invalid) {
            return Err(invalid(name));
        }
        Ok(())
    }
}

/// A list of a report: the first [`MAX_ITEMS`] items, and how many more
/// were made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Items<T> {
    /// The items kept, in the order made.
    pub kept: Vec<T>,
    /// The items beyond [`MAX_ITEMS`].
    pub omitted: usize,
}

impl<T> Default for Items<T> {
    fn default() -> Self {
        Self {
            kept: Vec::new(),
            omitted: 0,
        }
    }
}

impl<T> Items<T> {
    fn push(&mut self, item: T) {
        if self.kept.len() < MAX_ITEMS {
            self.kept.push(item);
        } else {
            self.omitted += 1;
        }
    }

    /// The items made, kept or not.
    pub fn total(&self) -> usize {
        self.kept.len() + self.omitted
    }

    fn extend(&mut self, other: Self) {
        for item in other.kept {
            self.push(item);
        }
        self.omitted += other.omitted;
    }
}

/// One edit of the design.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Edit {
    /// `component` now instantiates `to_cell` instead of `from_cell`, and
    /// still drives `net`.
    Upsizing {
        component: String,
        from_cell: String,
        to_cell: String,
        net: String,
    },
    /// The new `component` of `cell` takes its input from `from_net` and
    /// drives the new `net`.
    Repeater {
        component: String,
        cell: String,
        from_net: String,
        net: String,
    },
}

/// How a net relates to the edits: its `origin` in the report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// Judged and not edited.
    Untouched,
    /// Its driver's cell was replaced.
    Resized,
    /// A load of it was replaced, so its load changed.
    LoadResized,
    /// Repeaters were inserted; the net kept its driver and first segment.
    Split,
    /// Created by a split: a repeater drives it.
    Inserted,
    /// Legalization moved or turned a component of it.
    Displaced,
}

impl Origin {
    /// The spelling in the report.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Untouched => "untouched",
            Self::Resized => "resized",
            Self::LoadResized => "load_resized",
            Self::Split => "split",
            Self::Inserted => "inserted",
            Self::Displaced => "displaced",
        }
    }
}

/// Whether a limit holds in the edited design's model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// The model states the value and the limit, and the value holds.
    Pass,
    /// The model states the value and the limit, and the value breaks it.
    Fail,
    /// The model does not state the value, the limit or both.
    Unverified,
}

impl Standing {
    /// The spelling in the report.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Fail => "fail",
            Self::Unverified => "unverified",
        }
    }
}

/// The standing of a violation of the guidance after the repair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The model of the edited design holds the limit.
    Repaired,
    /// The model of the edited design still breaks the limit.
    Remaining,
    /// The model does not judge the limit: every slew limit without
    /// [`RepairOptions::slew`].
    Unverified,
}

impl Outcome {
    /// The spelling in the report.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Repaired => "repaired",
            Self::Remaining => "remaining",
            Self::Unverified => "unverified",
        }
    }
}

/// What the model says of one judged net.
#[derive(Debug, Clone, PartialEq)]
pub struct NetReport {
    pub name: String,
    pub origin: Origin,
    /// The recomputed load in fF, and the limit it is judged against.
    pub load_ff: Option<f64>,
    pub limit_ff: Option<f64>,
    pub capacitance: Standing,
    /// The longest root-to-sink path of the Steiner tree, in DBU.
    pub max_path_dbu: Option<f64>,
    pub wire: Standing,
    /// The loads of the net in the edited design.
    pub fanout: usize,
    pub fanout_standing: Standing,
    pub slew: Standing,
    /// The modeled transitions; `None` without [`RepairOptions::slew`].
    pub slew_estimate: Option<SlewEstimate>,
}

/// A violation of the guidance and its standing after the repair.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViolationReport {
    pub pin: String,
    pub kind: ViolationKind,
    /// The net the pin belongs to, or `None` when the pin names none.
    pub net: Option<String>,
    pub outcome: Outcome,
}

/// The kind of a diagnostic, as the JSON spells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    /// The guidance leaves net bits out.
    GuidanceTruncated,
    /// A record names no net of the design.
    UnknownNet,
    /// A pin names no connection of the design, or of the net it should
    /// belong to.
    UnknownPin,
    /// A pin names connections of more than one net.
    AmbiguousPin,
    /// The net is a `SPECIALNETS` entry and is never edited.
    SpecialNet,
    /// The net has a `( * pin )` connection and is never edited.
    WildcardConnection,
    /// The net carries wiring and is never edited.
    RoutedNet,
    /// The net has two or more output pins and is never edited.
    TwoDrivers,
    /// The net has no output pin and cannot be split.
    NoDriver,
    /// A pin has an uncertain direction or can go high impedance, so a
    /// one-way repeater cannot preserve the signal.
    UndirectedPin,
    /// A net, or a port or pin on it, declares a `USE` that is not a
    /// digital signal, so no cell is swapped or inserted on it.
    NonDigitalNet,
    /// A record's `driver_pin` disagrees with the LEF directions.
    DriverMismatch,
    /// No stronger compatible cell can replace the driver.
    NoCandidate,
    /// No buffer cell can be a repeater.
    NoRepeater,
    /// Neither the driver's limit nor the wire limit says where to split.
    InsufficientData,
    /// A member of the guidance is not what the contract reads.
    MalformedGuidance,
    /// The recomputed load breaks the limit.
    CapacitanceRemaining,
    /// A limit the guidance states for the net cannot be judged: a load or
    /// the limit is not declared.
    CapacitanceUnverified,
    /// The longest branch of the net still breaks the wire limit.
    WireRemaining,
    /// The net has more loads than the fanout limit allows.
    FanoutExceeded,
    /// A slew limit is not judged: there is no slew model, or it lacks data.
    SlewUnverified,
    /// The modeled transition of a pin of the net breaks its limit.
    SlewRemaining,
    /// A length leaves the range the Steiner estimate takes.
    Overflow,
}

impl Code {
    /// The spelling in the report.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::GuidanceTruncated => "guidance_truncated",
            Self::UnknownNet => "unknown_net",
            Self::UnknownPin => "unknown_pin",
            Self::AmbiguousPin => "ambiguous_pin",
            Self::SpecialNet => "special_net",
            Self::WildcardConnection => "wildcard_connection",
            Self::RoutedNet => "routed_net",
            Self::TwoDrivers => "two_drivers",
            Self::NoDriver => "no_driver",
            Self::UndirectedPin => "undirected_pin",
            Self::NonDigitalNet => "non_digital_net",
            Self::DriverMismatch => "driver_mismatch",
            Self::NoCandidate => "no_candidate",
            Self::NoRepeater => "no_repeater",
            Self::InsufficientData => "insufficient_data",
            Self::MalformedGuidance => "malformed_guidance",
            Self::CapacitanceRemaining => "capacitance_remaining",
            Self::CapacitanceUnverified => "capacitance_unverified",
            Self::WireRemaining => "wire_remaining",
            Self::FanoutExceeded => "fanout_exceeded",
            Self::SlewUnverified => "slew_unverified",
            Self::SlewRemaining => "slew_remaining",
            Self::Overflow => "overflow",
        }
    }
}

/// What could not be done or judged, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub code: Code,
    /// The net, pin, cell or member it concerns.
    pub subject: String,
    pub message: String,
}

impl fmt::Display for Diagnostic {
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

/// What the pass did and what the edited design's model says.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    /// The name of the design.
    pub design: String,
    /// The edits in the order made: net by net in `NETS` order, the
    /// repeaters of a split after one another.
    pub edits: Items<Edit>,
    /// The judged nets: those of `NETS` in order, then the inserted nets.
    pub nets: Items<NetReport>,
    /// The violations of the guidance, in its order.
    pub violations: Items<ViolationReport>,
    /// The diagnostics, in the order made.
    pub diagnostics: Items<Diagnostic>,
    /// The figures of the legalization of the edited design.
    pub legalization: Stats,
}

/// An edited design and its report.
#[derive(Debug, Clone, PartialEq)]
pub struct Repaired {
    /// The edited design, legalized and verified.
    pub design: Design,
    pub report: Report,
}

/// Why a design could not be repaired.
#[derive(Debug, Clone, PartialEq)]
pub enum RepairError {
    /// The named option is out of its range.
    InvalidOption(&'static str),
    /// The hold timing is of another design than the DEF.
    TimingDesign { design: String, timing: String },
    /// A component of the input has no location.
    UnplacedComponent { component: String },
    /// The guidance cannot be read under the contract.
    Guidance(GuidanceError),
    /// The macro library could not be converted.
    Library(MetricsError),
    /// The input cannot be read, or the edited design could not be
    /// legalized. No design comes back.
    Legalize(LegalizeError),
    /// The legalized design is not legal. No design comes back.
    Verify(Verification),
    /// An edit would break the connectivity it must keep. No design comes
    /// back.
    Connectivity { net: String },
    /// Legalization put an inserted repeater on routed wiring of another
    /// net. No design comes back.
    RoutingShort { component: String },
}

impl fmt::Display for RepairError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidOption(name) => write!(f, "option {name} is out of range"),
            Self::TimingDesign { design, timing } => {
                write!(f, "the hold timing is of design {timing}, not {design}")
            }
            Self::UnplacedComponent { component } => {
                write!(f, "component {component} is not placed")
            }
            Self::Guidance(error) => error.fmt(f),
            Self::Library(error) => error.fmt(f),
            Self::Legalize(error) => error.fmt(f),
            Self::Verify(found) => write!(
                f,
                "the legalized design has {} placement violation(s), {} listed",
                found.violation_count,
                found.violations.len()
            ),
            Self::RoutingShort { component } => write!(
                f,
                "inserted repeater {component} would touch routed wiring of another net"
            ),
            Self::Connectivity { net } => write!(
                f,
                "the edit of net {net} would leave a load undriven or a net with two drivers"
            ),
        }
    }
}

impl std::error::Error for RepairError {}

impl From<GuidanceError> for RepairError {
    fn from(error: GuidanceError) -> Self {
        Self::Guidance(error)
    }
}

impl From<MetricsError> for RepairError {
    fn from(error: MetricsError) -> Self {
        Self::Library(error)
    }
}

impl From<LegalizeError> for RepairError {
    fn from(error: LegalizeError) -> Self {
        Self::Legalize(error)
    }
}

/// Repairs the electrical violations of a placed `design` that its
/// `guidance` states, as the module documentation describes, and legalizes
/// and verifies the edited design.
///
/// # Errors
///
/// [`RepairError::InvalidOption`] for an option out of range,
/// [`RepairError::Guidance`] for a document the contract refuses,
/// [`RepairError::RoutingShort`] for a repeater that would short routing,
/// [`RepairError::Legalize`] for an input the legalizer cannot read or an
/// edited design it cannot legalize, [`RepairError::Verify`] when the
/// legalized design is not legal and [`RepairError::Connectivity`] when an
/// edit would break the connectivity of a net. Each returns no design.
pub fn repair(
    design: &Design,
    technology: &crate::lef::Technology,
    guidance: &Guidance,
    options: &RepairOptions,
) -> Result<Repaired, RepairError> {
    edit::run(design, technology, guidance, options)
}
