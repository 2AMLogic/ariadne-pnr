//! The opt-in slew model of the repair pass, on the fixtures of
//! `repair/common.rs`. Expected transitions are computed here from the
//! documented model and the fixture's coordinates, not read from the pass.
//! The per-pin figures of a branched net are checked beside the model, in
//! `src/repair/slew.rs`.
mod builders;
#[path = "repair/common.rs"]
mod common;
#[path = "repair/slew.rs"]
mod fixtures;

use ariadne_pnr::def::{Design, Placement};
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

#[test]
fn without_the_model_an_earlier_swap_does_not_change_a_later_split() {
    let mut design = upsizing_design();
    // `n1` is edited first, so `u1` is already replaced when `in` is split.
    let at = design.nets.iter().position(|net| net.name == "n1").unwrap();
    let n1 = design.nets.remove(at);
    design.nets.insert(0, n1);
    let mut options = options();
    options
        .pin_capacitance_ff
        .insert(("RBUF_2".into(), "A".into()), 8.0);
    let guidance = UPSIZING
        .replacen(r#""total_load_ff": 2.0"#, r#""total_load_ff": 8.0"#, 1)
        .replacen(
            r#""max_cap_limit_ff": null"#,
            r#""max_cap_limit_ff": 5.0"#,
            1,
        )
        .replacen(r#""cap_slack_ff": null"#, r#""cap_slack_ff": -3.0"#, 1);
    let repaired = run(&design, &guidance, &options);
    let upsizing = Edit::Upsizing {
        component: "u1".into(),
        from_cell: "RBUF_1".into(),
        to_cell: "RBUF_2".into(),
        net: "n1".into(),
    };
    assert_eq!(repaired.report.edits.kept, std::slice::from_ref(&upsizing));
    let mut expected = design.clone();
    expected
        .components
        .iter_mut()
        .find(|component| component.name == "u1")
        .unwrap()
        .model = "RBUF_2".into();
    assert_eq!(repaired.design, expected);
}

#[test]
fn a_port_spelled_like_an_instance_pin_takes_no_limit_of_either() {
    let mut design = upsizing_design();
    let mut port = output("u1/Z", (3825, 2975));
    port.net = "n2".into();
    design.pins.push(port);
    let n2 = design.nets.iter_mut().find(|net| net.name == "n2").unwrap();
    n2.connections.push(pin("u1/Z"));
    let guidance = chain_guidance(&[("u1/Z", 100.0)], false);
    let repaired = run(&design, &guidance, &upsizing_options(500.0));
    assert!(repaired.report.edits.kept.is_empty());
    assert_eq!(outcomes(&repaired), [("u1/Z", Outcome::Unverified)]);
    assert!(codes(&repaired).contains(&Code::AmbiguousPin));
}

#[test]
fn a_pin_a_repeater_later_takes_the_name_of_stays_unverified() {
    let guidance = chain_guidance(&[("long_rep1/Z", 1000.0)], true);
    let repaired = run(&chain_design(), &guidance, &chain_options(LIMIT));
    assert!(repaired
        .design
        .components
        .iter()
        .any(|component| component.name == "long_rep1"));
    assert_eq!(outcomes(&repaired), [("long_rep1/Z", Outcome::Unverified)]);
    assert_eq!(repaired.report.violations.kept[0].net, None);
    assert!(codes(&repaired).contains(&Code::UnknownPin));
}

#[test]
fn a_swap_is_judged_with_the_pin_geometry_of_the_new_cell() {
    // `RBUF_2` draws its output at the other end of the cell, farther from
    // the loads: what holds with `RBUF_1`'s point does not with its own.
    let text = lef_text();
    let start = text.find("MACRO RBUF_2 ").unwrap();
    let (head, tail) = text.split_at(start);
    let tail = tail.replacen("RECT 0.750 0.900 0.900", "RECT 0.050 0.900 0.200", 1);
    let library = ariadne_pnr::lef::parse(&format!("{head}{tail}")).unwrap();
    let guidance = Guidance::parse(&quiet_guidance()).unwrap();
    let repaired = repair::repair(
        &upsizing_design(),
        &library,
        &guidance,
        &upsizing_options(87.6),
    )
    .unwrap();
    assert!(matches!(
        &repaired.report.edits.kept[..],
        [Edit::Upsizing { to_cell, .. }] if to_cell == "RBUF_4"
    ));
    assert_eq!(net(&repaired, "n1").slew, Standing::Pass);
}

#[test]
fn a_candidate_is_judged_without_the_parameters_of_the_driver_it_replaces() {
    let mut options = upsizing_options(60.0);
    options.slew.as_mut().unwrap().cell_drivers.remove("RBUF_1");
    let guidance = chain_guidance(&[("u4/D", 60.0)], false);
    let repaired = run(&upsizing_design(), &guidance, &options);
    assert!(matches!(
        &repaired.report.edits.kept[..],
        [Edit::Upsizing { to_cell, .. }] if to_cell == "RBUF_4"
    ));
    assert_eq!(outcomes(&repaired), [("u4/D", Outcome::Repaired)]);
}

#[test]
fn a_net_with_an_unplaced_load_is_reported_unverified() {
    let mut design = far_design(false);
    let port = design.pins.iter_mut().find(|pin| pin.name == "o").unwrap();
    port.ports[0].placement = Placement::Unplaced;
    let repaired = run(&design, &quiet_guidance(), &chain_options(1500.0));
    assert!(codes(&repaired).contains(&Code::UnknownPin));
    assert_eq!(net(&repaired, "o").slew, Standing::Unverified);
}

#[test]
fn each_violation_of_one_pin_is_judged_against_its_own_limit() {
    let mut design = upsizing_design();
    design.components[0].model = "RBUF_2".into();
    let mut options = upsizing_options(150.0);
    options.slew.as_mut().unwrap().cell_drivers.remove("RBUF_4");
    let guidance = chain_guidance(&[("u4/D", 80.0), ("u4/D", 100.0)], false);
    let repaired = run(&design, &guidance, &options);
    assert_eq!(
        outcomes(&repaired),
        [("u4/D", Outcome::Remaining), ("u4/D", Outcome::Repaired)]
    );
}
