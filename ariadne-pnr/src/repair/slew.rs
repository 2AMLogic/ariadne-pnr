//! The opt-in pre-route slew estimate: the parameters a caller states, and
//! the transition it gives at each pin of a net. The documentation of
//! [`super`] states the model.
use super::electrical::{elmore, Endpoint, Pin};
use super::{RepairOptions, Standing};
use std::collections::HashMap;

/// `ln 9`: the 10 % to 90 % transition of a single-pole step response, in
/// time constants.
const LN_9: f64 = 2.197_224_577_336_219_6;
/// One Ω·fF in ps.
const PS_PER_OHM_FF: f64 = 1e-3;

/// The output transition of a driving cell or port, linear in its load:
/// `intrinsic_slew_ps + slew_ps_per_ff * load`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SlewDriver {
    /// The 10 % to 90 % output transition without load, in ps: a finite
    /// number of at least zero.
    pub intrinsic_slew_ps: f64,
    /// The growth of the output transition per fF of load, in ps/fF: a
    /// finite number of at least zero.
    pub slew_ps_per_ff: f64,
}

/// The parameters of the slew estimate.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SlewOptions {
    /// The resistance of a wire per DBU of Steiner tree length, in Ω/DBU: a
    /// finite number of at least zero.
    pub wire_resistance_ohm_per_dbu: f64,
    /// The output transition of each driving cell, repeaters included, by
    /// cell name.
    pub cell_drivers: HashMap<String, SlewDriver>,
    /// The output transition of each top-level port that drives a net, by
    /// port name.
    pub port_drivers: HashMap<String, SlewDriver>,
    /// The transition limit of every pin whose cell states none, and of
    /// every top-level port, in ps: a finite number above zero.
    pub max_transition_ps: Option<f64>,
    /// The transition limit of every pin of a cell, by cell name, in ps: a
    /// finite number above zero. It replaces the default for that cell.
    pub cell_max_transition_ps: HashMap<String, f64>,
}

impl SlewOptions {
    /// The name of the first option out of its range.
    pub(super) fn invalid(&self) -> Option<&'static str> {
        let negative = |value: f64| !(value.is_finite() && value >= 0.0);
        let not_positive = |value: f64| !(value.is_finite() && value > 0.0);
        let bad_driver = |driver: &SlewDriver| {
            negative(driver.intrinsic_slew_ps) || negative(driver.slew_ps_per_ff)
        };
        if negative(self.wire_resistance_ohm_per_dbu) {
            Some("wire_resistance_ohm_per_dbu")
        } else if self.cell_drivers.values().any(bad_driver) {
            Some("cell_drivers")
        } else if self.port_drivers.values().any(bad_driver) {
            Some("port_drivers")
        } else if self.max_transition_ps.is_some_and(not_positive) {
            Some("max_transition_ps")
        } else if self
            .cell_max_transition_ps
            .values()
            .any(|&limit| not_positive(limit))
        {
            Some("cell_max_transition_ps")
        } else {
            None
        }
    }

    /// The configured limit of a pin of `cell`, or of a port for `None`.
    pub(super) fn configured_limit(&self, cell: Option<&str>) -> Option<f64> {
        cell.and_then(|cell| self.cell_max_transition_ps.get(cell).copied())
            .or(self.max_transition_ps)
    }

    /// The output transition parameters of a driving pin.
    pub(super) fn driver(&self, pin: &Pin) -> Option<SlewDriver> {
        match pin {
            Pin::Component { cell, .. } => self.cell_drivers.get(cell),
            Pin::Port(name) => self.port_drivers.get(name),
        }
        .copied()
    }
}

/// The modeled transition of one pin against its limit.
#[derive(Debug, Clone, PartialEq)]
pub struct SlewCheck {
    /// `instance/pin`, or the name of a top-level pin.
    pub pin: String,
    pub slew_ps: f64,
    pub limit_ps: f64,
}

/// What the slew estimate says of a net.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SlewEstimate {
    /// The largest modeled transition of a pin of the net, the driver's
    /// included, in ps.
    pub worst_ps: Option<f64>,
    /// The evaluated check with the least slack, `limit_ps - slew_ps`; the
    /// first in spelling order among equals.
    pub critical: Option<SlewCheck>,
}

/// One pin of a stage: where it is, in twice DEF database units, what it
/// loads and the limit on it. The driver's capacitance is not read.
#[derive(Debug, Clone, Copy)]
pub(super) struct Node {
    pub position: (i128, i128),
    pub capacitance: Option<f64>,
    pub limit: Option<f64>,
}

/// The modeled transition at each node of a stage that node `root` drives,
/// in ps, or `None` when a load's capacitance is not declared or a value
/// leaves the finite range.
pub(super) fn transitions(
    nodes: &[Node],
    root: usize,
    drive: SlewDriver,
    options: &RepairOptions,
    slew: &SlewOptions,
) -> Option<Vec<f64>> {
    let points: Vec<_> = nodes.iter().map(|node| node.position).collect();
    let loads = nodes
        .iter()
        .enumerate()
        .map(|(at, node)| {
            if at == root {
                Some(0.0)
            } else {
                node.capacitance
            }
        })
        .collect::<Option<Vec<f64>>>()?;
    let wire = super::electrical::wire(&points, points[root]).ok()?;
    let total = loads.iter().sum::<f64>() + options.wire_capacitance_ff_per_dbu * wire.length_dbu;
    let output = drive.intrinsic_slew_ps + drive.slew_ps_per_ff * total;
    let delays = elmore(
        &points,
        &loads,
        points[root],
        slew.wire_resistance_ohm_per_dbu,
        options.wire_capacitance_ff_per_dbu,
    )
    .ok()?;
    delays
        .into_iter()
        .map(|delay| Some(output.hypot(LN_9 * delay * PS_PER_OHM_FF)).filter(|v| v.is_finite()))
        .collect()
}

/// Whether the estimate of a stage that node 0 drives puts a node above its
/// limit. A stage that cannot be evaluated does not.
pub(super) fn breaks(
    nodes: &[Node],
    drive: Option<SlewDriver>,
    options: &RepairOptions,
    slew: &SlewOptions,
) -> bool {
    drive
        .and_then(|drive| transitions(nodes, 0, drive, options, slew))
        .is_some_and(|values| {
            values
                .iter()
                .zip(nodes)
                .any(|(&value, node)| node.limit.is_some_and(|limit| value > limit))
        })
}

/// The estimate of one net.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Judged {
    pub standing: Standing,
    pub estimate: SlewEstimate,
    /// The transition of each endpoint, when the net can be evaluated.
    pub values: Option<Vec<f64>>,
    /// Why the standing is [`Standing::Unverified`].
    pub why: Option<String>,
}

/// Judges the endpoints of a net against `limits`, one per endpoint.
/// `complete` is false when the endpoints do not name every pin of the net.
pub(super) fn judge(
    endpoints: &[Endpoint],
    driver: Option<usize>,
    limits: &[Option<f64>],
    complete: bool,
    options: &RepairOptions,
    slew: &SlewOptions,
) -> Judged {
    let values = || -> Result<Vec<f64>, String> {
        if !complete {
            return Err("the net's pins are not all known".to_owned());
        }
        let driver = driver.ok_or("the net has no single driver")?;
        let drive = slew.driver(&endpoints[driver].pin).ok_or_else(|| {
            format!(
                "no slew parameters are declared for the driver {}",
                endpoints[driver].spelling
            )
        })?;
        if let Some((_, endpoint)) = endpoints
            .iter()
            .enumerate()
            .find(|(at, endpoint)| *at != driver && endpoint.capacitance.is_none())
        {
            return Err(format!(
                "the capacitance of {} is not declared",
                endpoint.spelling
            ));
        }
        let nodes: Vec<Node> = endpoints
            .iter()
            .zip(limits)
            .map(|(endpoint, &limit)| Node {
                position: endpoint.position,
                capacitance: endpoint.capacitance,
                limit,
            })
            .collect();
        transitions(&nodes, driver, drive, options, slew)
            .ok_or_else(|| "the estimate leaves the range it can be computed in".to_owned())
    };
    let (values, why) = match values() {
        Ok(values) => (Some(values), None),
        Err(why) => (None, Some(why)),
    };
    let mut estimate = SlewEstimate::default();
    for ((endpoint, &value), limit) in endpoints.iter().zip(values.iter().flatten()).zip(limits) {
        estimate.worst_ps = Some(estimate.worst_ps.map_or(value, |worst| worst.max(value)));
        let Some(limit) = *limit else { continue };
        let better = estimate.critical.as_ref().is_none_or(|critical| {
            (limit - value)
                .total_cmp(&(critical.limit_ps - critical.slew_ps))
                .then_with(|| endpoint.spelling.cmp(&critical.pin))
                .is_lt()
        });
        if better {
            estimate.critical = Some(SlewCheck {
                pin: endpoint.spelling.clone(),
                slew_ps: value,
                limit_ps: limit,
            });
        }
    }
    let (standing, why) = match &estimate.critical {
        Some(critical) if critical.slew_ps > critical.limit_ps => (Standing::Fail, None),
        Some(_) => (Standing::Pass, None),
        None => (
            Standing::Unverified,
            why.or_else(|| Some("no transition limit applies to a pin of the net".to_owned())),
        ),
    };
    Judged {
        standing,
        estimate,
        values,
        why,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A driver at the origin, a trunk of 2,000 DBU to a Steiner point, one
    /// arm of 2,000 DBU on to two loads that share a point (2 fF and 4 fF)
    /// and one of 2,000 DBU up to a third (2 fF). With 10 Ω/DBU and
    /// 0.001 fF/DBU every edge is 20,000 Ω and 2 fF.
    ///
    /// By hand, in Ω·fF: the trunk has 2 + 4 + 2 fF of pins and 4 fF of arm
    /// wire below it, 12 fF, so 20,000 * (1 + 12) = 260,000, 260 ps. The arm
    /// to the pair adds 20,000 * (1 + 6) = 140 ps, the other 20,000 * (1 + 2)
    /// = 60 ps. The net is 6,000 DBU and 8 fF of pins, 14 fF, so the driver
    /// of 100 ps + 10 ps/fF gives 240 ps.
    #[test]
    fn a_branched_net_matches_the_hand_calculation() {
        let node = |x: i128, y: i128, capacitance| Node {
            position: (2 * x, 2 * y),
            capacitance,
            limit: None,
        };
        // The driver's own capacitance is not read.
        let nodes = [
            node(0, 0, None),
            node(4000, 0, Some(2.0)),
            node(4000, 0, Some(4.0)),
            node(2000, 2000, Some(2.0)),
        ];
        let options = RepairOptions {
            wire_capacitance_ff_per_dbu: 0.001,
            ..RepairOptions::default()
        };
        let slew = SlewOptions {
            wire_resistance_ohm_per_dbu: 10.0,
            ..SlewOptions::default()
        };
        let drive = SlewDriver {
            intrinsic_slew_ps: 100.0,
            slew_ps_per_ff: 10.0,
        };
        let found = transitions(&nodes, 0, drive, &options, &slew).unwrap();
        let pin = |elmore_ps: f64| (240.0_f64.powi(2) + (9.0_f64.ln() * elmore_ps).powi(2)).sqrt();
        let expected = [240.0, pin(400.0), pin(400.0), pin(320.0)];
        for (found, expected) in found.iter().zip(expected) {
            assert!((found - expected).abs() < 1e-9, "{found} != {expected}");
        }
        // Without one load's capacitance nothing of the net is known.
        let mut unknown = nodes;
        unknown[2].capacitance = None;
        assert_eq!(transitions(&unknown, 0, drive, &options, &slew), None);
    }
}
