//! The opt-in slew model of the repair pass, on the fixtures of
//! `repair/common.rs`. Expected transitions are computed here from the
//! documented model and the fixture's coordinates, not read from the pass.
//! The per-pin figures of a branched net are checked beside the model, in
//! `src/repair/slew.rs`.
#[path = "repair/common.rs"]
mod common;
#[path = "repair/slew.rs"]
mod fixtures;

use ariadne_pnr::def::Design;
use ariadne_pnr::legalize;
use ariadne_pnr::repair::{
    self, Code, Edit, Guidance, NetReport, Outcome, RepairError, RepairOptions, Repaired,
    SlewDriver, Standing, MAX_ITEMS,
};
use common::*;
use fixtures::*;

fn run(design: &Design, guidance: &str, options: &RepairOptions) -> Repaired {
    let guidance = Guidance::parse(guidance).unwrap();
    repair::repair(design, &library(), &guidance, options).unwrap()
}

fn net<'a>(repaired: &'a Repaired, name: &str) -> &'a NetReport {
    repaired
        .report
        .nets
        .kept
        .iter()
        .find(|net| net.name == name)
        .unwrap_or_else(|| panic!("net {name} is reported"))
}

fn codes(repaired: &Repaired) -> Vec<Code> {
    repaired
        .report
        .diagnostics
        .kept
        .iter()
        .map(|diagnostic| diagnostic.code)
        .collect()
}

fn outcomes(repaired: &Repaired) -> Vec<(&str, Outcome)> {
    repaired
        .report
        .violations
        .kept
        .iter()
        .map(|violation| (violation.pin.as_str(), violation.outcome))
        .collect()
}

fn repeaters(repaired: &Repaired) -> usize {
    repaired
        .report
        .edits
        .kept
        .iter()
        .filter(|edit| matches!(edit, Edit::Repeater { .. }))
        .count()
}

#[test]
fn upsizing_alone_clears_a_slew_the_configured_limit_finds() {
    let design = upsizing_design();
    // No violation and no overload: only the model sees `u4/D` and its
    // siblings. `RBUF_1` drives 7.735 fF at 10 + 20 * 7.735 = 164.7 ps,
    // `RBUF_2` at 87.35 ps.
    let repaired = run(&design, &quiet_guidance(), &upsizing_options(100.0));
    assert_eq!(
        repaired.report.edits.kept,
        [Edit::Upsizing {
            component: "u1".into(),
            from_cell: "RBUF_1".into(),
            to_cell: "RBUF_2".into(),
            net: "n1".into(),
        }]
    );
    let n1 = net(&repaired, "n1");
    assert_eq!(n1.slew, Standing::Pass);
    let estimate = n1.slew_estimate.as_ref().unwrap();
    let critical = estimate.critical.as_ref().unwrap();
    assert_eq!(critical.limit_ps, 100.0);
    assert_eq!(estimate.worst_ps, Some(critical.slew_ps));
    // The wire adds little over the driver's 10 + 10 * 7.735 ps.
    assert!(critical.slew_ps >= 87.35 && critical.slew_ps < 87.5);
    for net in &repaired.report.nets.kept {
        assert_eq!(net.slew, Standing::Pass, "{}", net.name);
    }
    assert!(!codes(&repaired).contains(&Code::SlewRemaining));
    // A limit `RBUF_2` cannot hold takes the next cell: 48.7 ps.
    let tight = run(&design, &quiet_guidance(), &upsizing_options(60.0));
    assert!(matches!(
        &tight.report.edits.kept[..],
        [Edit::Upsizing { to_cell, .. }] if to_cell == "RBUF_4"
    ));
    assert_eq!(net(&tight, "n1").slew, Standing::Pass);
    // The same design and guidance without the model are left alone.
    let without = run(&design, &quiet_guidance(), &options());
    assert_eq!(without.design, design);
    assert!(without.report.edits.kept.is_empty());
}

#[test]
fn a_long_net_within_every_other_limit_is_split_until_each_stage_holds() {
    let design = chain_design();
    let options = chain_options(LIMIT);
    // Before: the capacitance, wire and fanout bounds all hold, the far
    // load is far above the slew limit.
    assert!(line_worst(&design, "long", &options) > 2.0 * LIMIT);
    let without = run(&design, &chain_guidance(&[], true), &{
        let mut options = options.clone();
        options.slew = None;
        options
    });
    assert_eq!(without.design, design);
    // Upsizing alone cannot: with no buffer cell the net stays above.
    let upsized = run(&design, &chain_guidance(&[], false), &options);
    assert_eq!(repeaters(&upsized), 0);
    assert_eq!(net(&upsized, "long").slew, Standing::Fail);
    assert!(codes(&upsized).contains(&Code::SlewRemaining));
    // With one, every stage holds, and the report states what the wire of
    // the legalized design gives by hand.
    let repaired = run(&design, &chain_guidance(&[], true), &options);
    assert!(repeaters(&repaired) > 0);
    assert!(legalize::verify(&repaired.design, &library())
        .unwrap()
        .is_legal());
    let stages: Vec<&NetReport> = repaired
        .report
        .nets
        .kept
        .iter()
        .filter(|net| net.name.starts_with("long"))
        .collect();
    assert_eq!(stages.len(), repeaters(&repaired) + 1);
    for stage in stages {
        let by_hand = line_worst(&repaired.design, &stage.name, &options);
        let worst = stage.slew_estimate.as_ref().unwrap().worst_ps.unwrap();
        assert!((worst - by_hand).abs() < 1e-9, "{}: {worst}", stage.name);
        assert!(by_hand <= LIMIT, "{}: {by_hand}", stage.name);
        assert_eq!(stage.slew, Standing::Pass, "{}", stage.name);
    }
    assert!(!codes(&repaired).contains(&Code::SlewRemaining));
    let again = run(&design, &chain_guidance(&[], true), &options);
    assert_eq!(again.report.to_json(), repaired.report.to_json());
    assert_eq!(again.design, repaired.design);
}

#[test]
fn each_violation_takes_the_limit_of_its_pin_on_its_final_net() {
    let design = chain_design();
    // `s1/A` stays on the original net. `s7/A` and `s8/A` move to nets
    // repeaters drive, with limits of their own: one no repeater can reach.
    let violations = [("s1/A", 190.0), ("s7/A", 195.0), ("s8/A", 1.0)];
    let repaired = run(
        &design,
        &chain_guidance(&violations, true),
        &chain_options(LIMIT),
    );
    assert_eq!(
        outcomes(&repaired),
        [
            ("s1/A", Outcome::Repaired),
            ("s7/A", Outcome::Repaired),
            ("s8/A", Outcome::Remaining)
        ]
    );
    let nets: Vec<&str> = repaired
        .report
        .violations
        .kept
        .iter()
        .map(|violation| violation.net.as_deref().unwrap())
        .collect();
    assert_eq!(nets[0], "long");
    assert!(nets[1..].iter().all(|name| name.starts_with("long_rep")));
    let stage = net(&repaired, nets[2]);
    assert_eq!(stage.slew, Standing::Fail);
    let critical = stage.slew_estimate.as_ref().unwrap().critical.as_ref();
    let critical = critical.unwrap();
    assert_eq!((critical.pin.as_str(), critical.limit_ps), ("s8/A", 1.0));
}

#[test]
fn legalization_can_leave_a_planned_stage_above_its_limit() {
    let options = chain_options(60.0);
    let guidance = chain_guidance(&[("s/A", 60.0)], true);
    // With the middle of the row free, the repeater lands halfway and both
    // stages hold.
    let free = run(&far_design(false), &guidance, &options);
    assert_eq!(repeaters(&free), 1);
    assert_eq!(outcomes(&free), [("s/A", Outcome::Repaired)]);
    // Fixed cells there push it off its target: the same plan now fails.
    let blocked = run(&far_design(true), &guidance, &options);
    assert_eq!(repeaters(&blocked), 1);
    assert!(blocked.report.legalization.l1_displacement > 1000.0);
    let failing: Vec<&NetReport> = blocked
        .report
        .nets
        .kept
        .iter()
        .filter(|net| net.slew == Standing::Fail)
        .collect();
    assert_eq!(failing.len(), 1);
    let by_hand = line_worst(&blocked.design, &failing[0].name, &options);
    assert!(by_hand > 60.0, "{by_hand}");
    assert!(codes(&blocked).contains(&Code::SlewRemaining));
    // The stage that drives the load is the failing one.
    assert_eq!(failing[0].name, "far_rep1_out");
    assert_eq!(outcomes(&blocked), [("s/A", Outcome::Remaining)]);
}

#[test]
fn missing_data_is_unverified() {
    let design = chain_design();
    let guidance = chain_guidance(&[("s8/A", LIMIT)], true);
    // No parameters for the port that drives `in`: the net is listed, so
    // its absence is not read as a pass.
    let mut options = chain_options(LIMIT);
    options.slew.as_mut().unwrap().port_drivers.clear();
    let repaired = run(&design, &guidance, &options);
    assert_eq!(net(&repaired, "in").slew, Standing::Unverified);
    assert_eq!(net(&repaired, "in").slew_estimate, Some(Default::default()));
    // No capacitance for one load: nothing of its net is judged, and the
    // violation on another pin of it is unverified.
    let mut options = chain_options(LIMIT);
    options
        .pin_capacitance_ff
        .remove(&("RINV_1".to_owned(), "A".to_owned()));
    let repaired = run(&design, &guidance, &options);
    assert_eq!(net(&repaired, "long").slew, Standing::Unverified);
    assert_eq!(outcomes(&repaired), [("s8/A", Outcome::Unverified)]);
    assert!(codes(&repaired).contains(&Code::SlewUnverified));
    assert!(repaired
        .report
        .to_json()
        .contains(r#""slew":{"worst_ps":null,"critical":null,"status":"unverified"}"#));
}

#[test]
fn refuses_parameters_out_of_range() {
    let design = chain_design();
    let guidance = Guidance::parse(&chain_guidance(&[], true)).unwrap();
    let refused = |edit: &dyn Fn(&mut ariadne_pnr::repair::SlewOptions), name| {
        let mut options = chain_options(LIMIT);
        edit(options.slew.as_mut().unwrap());
        assert_eq!(
            repair::repair(&design, &library(), &guidance, &options),
            Err(RepairError::InvalidOption(name))
        );
    };
    let bad = SlewDriver {
        intrinsic_slew_ps: 1.0,
        slew_ps_per_ff: f64::NAN,
    };
    refused(
        &|slew| slew.wire_resistance_ohm_per_dbu = -1.0,
        "wire_resistance_ohm_per_dbu",
    );
    refused(
        &|slew| {
            slew.cell_drivers.insert("RBUF_1".into(), bad);
        },
        "cell_drivers",
    );
    refused(
        &|slew| {
            slew.port_drivers.insert("in".into(), bad);
        },
        "port_drivers",
    );
    refused(
        &|slew| slew.max_transition_ps = Some(0.0),
        "max_transition_ps",
    );
    refused(
        &|slew| {
            slew.cell_max_transition_ps
                .insert("RINV_1".into(), f64::INFINITY);
        },
        "cell_max_transition_ps",
    );
}

#[test]
fn bounds_the_nets_of_a_report() {
    let count = MAX_ITEMS + 44;
    let design = port_design(count);
    let mut options = chain_options(LIMIT);
    options.slew.as_mut().unwrap().port_drivers.clear();
    let repaired = run(&design, &chain_guidance(&[], false), &options);
    assert_eq!(repaired.report.nets.kept.len(), MAX_ITEMS);
    assert_eq!(repaired.report.nets.omitted, 44);
    assert_eq!(repaired.report.nets.kept[0].name, "i0");
    assert_eq!(repaired.report.diagnostics.total(), count);
    assert_eq!(repaired.report.diagnostics.omitted, 44);
}
