//! The opt-in clock transition limit of [`super::buffer::insert`]: the
//! pre-route estimate of the 10 % to 90 % transition at a receiving pin, as
//! the planners bound it and as a finished tree is measured.
//!
//! The estimate is the one signal repair uses (see [`crate::repair`]): the
//! driver's output transition `S = intrinsic_slew_ps + slew_ps_per_ff * C`,
//! `C` the whole stage load, combined with the wire's single-pole step
//! transition `ln 9 * T` (Bakoglu, *Circuits, Interconnections, and
//! Packaging for VLSI*, 1990) by `hypot(S, ln 9 * T)` (PERI: Kashyap et al.,
//! TAU 2002). `T` is the Elmore delay from the stage's driver to the pin.
use super::buffer::{BufferError, Kind, Tree};
use crate::repair::SlewDriver;

/// The clock tree counts wire delay in femtoseconds, transitions are in ps.
const PS_PER_FS: f64 = 1e-3;

/// The transition at a pin `delay_fs` of Elmore delay behind `driver`, whose
/// stage loads it with `load_ff`, in ps. Not finite when it overflows.
pub(super) fn transition_ps(driver: SlewDriver, load_ff: f64, delay_fs: f64) -> f64 {
    let output = driver.intrinsic_slew_ps + driver.slew_ps_per_ff * load_ff;
    output.hypot(9f64.ln() * delay_fs * PS_PER_FS)
}

/// The limit as one planning attempt holds it.
#[derive(Debug, Clone, Copy)]
pub(super) struct Bound {
    /// The requested limit, in ps.
    pub limit_ps: f64,
    /// What the plan keeps free under it, after a placed tree exceeded it.
    pub margin_ps: f64,
    /// The source driver's model; without one its stage is not judged.
    pub source: Option<SlewDriver>,
    /// Where the source drives from, in DBU.
    pub source_position: (f64, f64),
}

impl Bound {
    /// Whether `driver` keeps a pin within the planning limit.
    pub(super) fn holds(&self, driver: SlewDriver, load_ff: f64, delay_fs: f64) -> bool {
        transition_ps(driver, load_ff, delay_fs) <= self.limit_ps - self.margin_ps
    }
}

/// A receiving pin of a tree: a sink or the input of a buffer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Received {
    /// The pin's node, and the node that drives its stage.
    pub node: usize,
    pub driver: usize,
    pub transition_ps: f64,
}

/// What the estimate says of a whole tree.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(super) struct Measured {
    /// The slowest modeled receiving pin, the first in the order of the tree
    /// among equals.
    pub worst: Option<Received>,
    /// The receiving pins of the source's stage when it has no model.
    pub unmodeled: usize,
}

/// Measures every receiving pin of `tree`. `buffer` gives the model of a
/// buffer cell by its index into the request, and `delay` the Elmore delay
/// of an edge of a length that drives a capacitance.
pub(super) fn measure(
    tree: &Tree,
    source: Option<SlewDriver>,
    buffer: impl Fn(usize) -> Option<SlewDriver>,
    delay: impl Fn(f64, f64) -> Result<f64, BufferError>,
) -> Result<Measured, BufferError> {
    let mut found = Measured::default();
    // The driver of the stage each node's output is on, and the Elmore delay
    // from it to the node.
    let mut driver = vec![0; tree.nodes.len()];
    let mut reach = vec![0.0; tree.nodes.len()];
    for (index, node) in tree.nodes.iter().enumerate() {
        let Some(parent) = node.parent else {
            continue;
        };
        let from = driver[parent];
        let at = reach[parent] + delay(node.edge_length, tree.seen[index])?;
        (driver[index], reach[index]) = match node.kind {
            Kind::Buffer { .. } => (index, 0.0),
            _ => (from, at),
        };
        if !matches!(node.kind, Kind::Sink { .. } | Kind::Buffer { .. }) {
            continue;
        }
        let model = match tree.nodes[from].kind {
            Kind::Buffer { cell } => buffer(cell),
            _ => source,
        };
        let Some(model) = model else {
            found.unmodeled += 1;
            continue;
        };
        let value = transition_ps(model, tree.load[from], at);
        if !value.is_finite() {
            return Err(BufferError::Tree(super::CtsError::Overflow));
        }
        if found.worst.is_none_or(|worst| value > worst.transition_ps) {
            found.worst = Some(Received {
                node: index,
                driver: from,
                transition_ps: value,
            });
        }
    }
    Ok(found)
}
