//! `antenna_ratios` on small designs of its own, with every ratio worked out
//! by hand. No external tool is run.
use ariadne_pnr::check::{self, Part, Report, Status};

/// A cell with one gate of 0.1 um2 behind a 0.1 x 0.1 um `M1` pin, a diode
/// with 0.5 um2 of diffusion behind the same shape, and a cell whose input
/// states no antenna area.
const CELLS: &str = "
MACRO GATE SIZE 0.1 BY 0.1 ;
  PIN A DIRECTION INPUT ; ANTENNAGATEAREA 0.1 LAYER M1 ;
    PORT LAYER M1 ; RECT 0 0 0.1 0.1 ; END
  END A
END GATE
MACRO DIODE SIZE 0.1 BY 0.1 ;
  PIN D DIRECTION INPUT ; ANTENNADIFFAREA 0.5 LAYER M1 ;
    PORT LAYER M1 ; RECT 0 0 0.1 0.1 ; END
  END D
END DIODE
MACRO BARE SIZE 0.1 BY 0.1 ;
  PIN A DIRECTION INPUT ; PORT LAYER M1 ; RECT 0 0 0.1 0.1 ; END END A
END BARE
MACRO SLANT SIZE 0.1 BY 0.1 ;
  PIN Z DIRECTION OUTPUT ; PORT LAYER M1 ; POLYGON 0 0 0.1 0 0.1 0.1 ; END END Z
END SLANT
END LIBRARY
";

/// The technology with these statements on `M1`, `V1` and `M2`.
fn technology(m1: &str, v1: &str, m2: &str) -> String {
    format!(
        "VERSION 5.8 ;
UNITS DATABASE MICRONS 1000 ; END UNITS
LAYER M1 TYPE ROUTING ; DIRECTION HORIZONTAL ; PITCH 0.2 ; WIDTH 0.1 ; {m1} END M1
LAYER V1 TYPE CUT ; {v1} END V1
LAYER M2 TYPE ROUTING ; DIRECTION VERTICAL ; PITCH 0.2 ; WIDTH 0.1 ; {m2} END M2
VIA V12 DEFAULT
  LAYER M1 ; RECT -0.05 -0.05 0.05 0.05 ;
  LAYER V1 ; RECT -0.03 -0.03 0.03 0.03 ;
  LAYER M2 ; RECT -0.05 -0.05 0.05 0.05 ;
END V12
"
    )
}

fn run(name: &str, lef: &str, body: &str, extra: &str) -> Report {
    let dir = std::env::temp_dir().join(format!("ariadne-antenna-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("a temporary directory");
    std::fs::write(dir.join("cells.lef"), lef).expect("the LEF writes");
    let def =
        format!("VERSION 5.8 ;\nDESIGN t ;\nUNITS DISTANCE MICRONS 1000 ;\n{body}\nEND DESIGN\n");
    std::fs::write(dir.join("t.def"), def).expect("the DEF writes");
    let request = format!(
        r#"{{ "schema": "ariadne-pnr/check-request/1", "top": "t",
             "inputs": {{ "netlist": "none.v", "def": "none.def",
                         "lef": ["cells.lef"], "liberty": ["none.lib"] }},
             "submission": {{ "def": "t.def", "netlist": "none.v" }},
             "tools": {{ "yosys": {{ "binary": "ariadne-no-yosys" }},
                        "klt": {{ "binary": "ariadne-no-klt" }},
                        "openroad": {{ "binary": "ariadne-no-openroad" }} }}
             {extra} }}"#
    );
    let report = check::run(&check::parse_request(&request, &dir).expect("the request reads"));
    let _ = std::fs::remove_dir_all(dir);
    report
}

/// Components, each a macro at an x in database units, and nets.
fn design(components: &[(&str, &str, i64)], nets: &[&str]) -> String {
    let mut out = format!("COMPONENTS {} ;\n", components.len());
    for (name, model, x) in components {
        out += &format!("- {name} {model} + PLACED ( {x} 0 ) N ;\n");
    }
    out += &format!("END COMPONENTS\nNETS {} ;\n", nets.len());
    out + &nets.join("\n") + "\nEND NETS\n"
}

/// Net `n` on the gate `g` alone: an `M1` wire whose metal is x 0 to 1.1 um,
/// 0.11 um2, with a perimeter of 2.4 um. Its partial area ratio is 1.1.
const LONG: &str = "- n ( g A ) + ROUTED M1 ( 50 50 ) ( 1050 50 ) ;";
/// The same reach with 0.02 um2 on `M1`, a cut of 0.0036 um2 and 0.1 um2 on
/// `M2`: partial ratios 0.2, 0.036 and 1.0.
const JUMP: &str =
    "- n ( g A ) + ROUTED M1 ( 50 50 ) ( 150 50 ) V12 NEW M2 ( 150 50 ) ( 1050 50 ) ;";

fn gate_only(name: &str, lef: &str, net: &str) -> Report {
    let lef = lef.to_owned() + CELLS;
    run(name, &lef, &design(&[("g", "GATE", 0)], &[net]), "")
}

fn antenna(report: &Report) -> &Part {
    let gate = report
        .gates
        .iter()
        .find(|gate| gate.name == "antenna_ratios")
        .expect("the gate");
    &gate.checks[0]
}

fn messages(part: &Part) -> Vec<&str> {
    part.findings.iter().map(|f| f.message.as_str()).collect()
}

fn codes(part: &Part) -> Vec<(Status, &str)> {
    part.findings.iter().map(|f| (f.status, f.code)).collect()
}

fn passes(report: &Report) {
    let part = antenna(report);
    assert_eq!(part.status(), Status::Pass, "{:?}", part.findings);
}

#[track_caller]
fn fails(report: &Report, expected: &[&str]) {
    let part = antenna(report);
    assert_eq!(messages(part), expected);
    assert_eq!(part.status(), Status::Fail);
}

#[test]
fn a_long_lower_wire_fails_and_a_layer_jump_reduces_its_exposure() {
    let tech = technology("ANTENNAAREARATIO 1.0 ;", "", "");
    let report = gate_only("long", &tech, LONG);
    fails(
        &report,
        &["pin g/A on layer M1: partial_area ratio 1.1 exceeds the limit 1 (OXIDE1)"],
    );
    assert_eq!(antenna(&report).findings[0].subject, "n");
    passes(&gate_only("jump", &tech, JUMP));
}

#[test]
fn the_exact_limit_passes_and_just_over_it_fails() {
    passes(&gate_only(
        "exact",
        &technology("ANTENNAAREARATIO 1.1 ;", "", ""),
        LONG,
    ));
    fails(
        &gate_only(
            "over",
            &technology("ANTENNAAREARATIO 1.099999 ;", "", ""),
            LONG,
        ),
        &["pin g/A on layer M1: partial_area ratio 1.1 exceeds the limit 1.099999 (OXIDE1)"],
    );
}

#[test]
fn partial_ratios_pass_while_their_sum_fails() {
    let rules = "ANTENNAAREARATIO 1.05 ; ANTENNACUMAREARATIO 1.15 ;";
    fails(
        &gate_only("cumulative", &technology(rules, "", rules), JUMP),
        &["pin g/A on layer M2: cumulative_area ratio 1.2 exceeds the limit 1.15 (OXIDE1)"],
    );
}

#[test]
fn a_cumulative_ratio_is_reported_only_where_the_node_has_metal() {
    let rules = "ANTENNACUMAREARATIO 1.0 ;";
    fails(
        &gate_only("cum-once", &technology(rules, rules, rules), LONG),
        &["pin g/A on layer M1: cumulative_area ratio 1.1 exceeds the limit 1 (OXIDE1)"],
    );
}

#[test]
fn routing_plus_cut_accumulates_across_the_layer_types() {
    let m2 = "ANTENNACUMROUTINGPLUSCUT ; ANTENNACUMAREARATIO 1.0 ;";
    // The cut layer keeps its own sum, so M2 adds the cut ratio alone.
    fails(
        &gate_only("plus-cut", &technology("", "", m2), JUMP),
        &["pin g/A on layer M2: cumulative_area ratio 1.036 exceeds the limit 1 (OXIDE1)"],
    );
    // With the statement on the cut layer too, M1 is carried through it.
    fails(
        &gate_only(
            "plus-cut-both",
            &technology("", "ANTENNACUMROUTINGPLUSCUT ;", m2),
            JUMP,
        ),
        &["pin g/A on layer M2: cumulative_area ratio 1.236 exceeds the limit 1 (OXIDE1)"],
    );
}

#[test]
fn a_cut_layer_is_judged_by_its_cut_area() {
    passes(&gate_only(
        "cut-pass",
        &technology("", "ANTENNAAREARATIO 0.036 ;", ""),
        JUMP,
    ));
    fails(
        &gate_only(
            "cut-fail",
            &technology("", "ANTENNAAREAFACTOR 10 ; ANTENNAAREARATIO 0.35 ;", ""),
            JUMP,
        ),
        &["pin g/A on layer V1: partial_area ratio 0.36 exceeds the limit 0.35 (OXIDE1)"],
    );
}

#[test]
fn side_area_is_perimeter_times_thickness() {
    // 2.4 um of perimeter, 0.2 um high, over 0.1 um2 of gate.
    let rules = |limit: &str, factor: &str| {
        technology(
            &format!(
                "THICKNESS 0.2 ; ANTENNAAREARATIO 2 ; ANTENNASIDEAREARATIO {limit} ; {factor}"
            ),
            "",
            "",
        )
    };
    passes(&gate_only("side-exact", &rules("4.8", ""), LONG));
    fails(
        &gate_only("side-over", &rules("4.7", ""), LONG),
        &["pin g/A on layer M1: partial_side_area ratio 4.8 exceeds the limit 4.7 (OXIDE1)"],
    );
    fails(
        &gate_only(
            "side-factor",
            &rules("4.8", "ANTENNASIDEAREAFACTOR 1.5 ;"),
            LONG,
        ),
        &["pin g/A on layer M1: partial_side_area ratio 7.2 exceeds the limit 4.8 (OXIDE1)"],
    );
}

#[test]
fn cumulative_side_area_adds_the_routing_layers() {
    // M1 has a perimeter of 0.6 um and M2 one of 2.2 um.
    let tech = technology(
        "THICKNESS 0.2 ;",
        "",
        "THICKNESS 0.1 ; ANTENNACUMSIDEAREARATIO 3 ;",
    );
    fails(
        &gate_only("cum-side", &tech, JUMP),
        &["pin g/A on layer M2: cumulative_side_area ratio 3.4 exceeds the limit 3 (OXIDE1)"],
    );
}

#[test]
fn a_side_area_rule_without_thickness_is_unverified() {
    for (name, m1, m2) in [
        ("no-height", "ANTENNASIDEAREARATIO 100 ;", ""),
        (
            "no-lower-height",
            "",
            "THICKNESS 0.1 ; ANTENNACUMSIDEAREARATIO 100 ;",
        ),
    ] {
        let report = gate_only(name, &technology(m1, "", m2), JUMP);
        assert_eq!(
            codes(antenna(&report)),
            [(Status::Unverified, "thickness_missing")]
        );
    }
}

/// Net `n` on the gate `g` and the diode `d` at x 1.1 um, with this wiring.
fn with_diode(name: &str, m1: &str, wiring: &str) -> Report {
    let lef = technology(m1, "", "") + CELLS;
    let net = format!("- n ( g A ) ( d D ) + ROUTED {wiring} ;");
    let body = design(&[("g", "GATE", 0), ("d", "DIODE", 1100)], &[&net]);
    run(name, &lef, &body, "")
}

#[test]
fn a_diode_counts_only_once_its_diffusion_is_connected() {
    let rules = "ANTENNAAREARATIO 0.9 ; ANTENNADIFFAREARATIO PWL ( ( 0 0.9 ) ( 0.5 10 ) ) ;";
    passes(&with_diode("on-m1", rules, "M1 ( 50 50 ) ( 1150 50 )"));
    // The diode hangs from M2: at the M1 step the 0.1 um2 on the gate has
    // nowhere to discharge.
    fails(
        &with_diode(
            "through-m2",
            rules,
            "M1 ( 50 50 ) ( 950 50 ) V12 NEW M2 ( 950 50 ) ( 1150 50 ) V12",
        ),
        &["pin g/A on layer M1: partial_area ratio 1 exceeds the limit 0.9 (OXIDE1)"],
    );
}

#[test]
fn a_scalar_limit_holds_still_and_a_table_follows_the_diffusion() {
    let wire = "M1 ( 50 50 ) ( 1150 50 )";
    // 0.12 um2 over 0.1 um2 of gate, with 0.5 um2 of diffusion.
    fails(
        &with_diode("scalar", "ANTENNADIFFAREARATIO 1.15 ;", wire),
        &["pin g/A on layer M1: partial_area ratio 1.2 exceeds the limit 1.15 (OXIDE1)"],
    );
    passes(&with_diode(
        "table",
        "ANTENNADIFFAREARATIO PWL ( ( 0 1.0 ) ( 1.0 1.4 ) ) ;",
        wire,
    ));
    fails(
        &with_diode(
            "table-over",
            "ANTENNADIFFAREARATIO PWL ( ( 0 1.0 ) ( 1.0 1.38 ) ) ;",
            wire,
        ),
        &["pin g/A on layer M1: partial_area ratio 1.2 exceeds the limit 1.19 (OXIDE1)"],
    );
}

#[test]
fn the_diffusion_modifiers_and_factors_enter_the_ratio() {
    // (0.12 * reduce 0.75 - 0.1 * 0.5) / (0.1 + 0.2 * 0.5) = 0.2
    let modifiers = "ANTENNAAREADIFFREDUCEPWL ( ( 0 1 ) ( 1 0.5 ) ) ; \
                     ANTENNAAREAMINUSDIFF 0.1 ; ANTENNAGATEPLUSDIFF 0.2 ; \
                     ANTENNADIFFAREARATIO 0.19 ;";
    fails(
        &with_diode("modifiers", modifiers, "M1 ( 50 50 ) ( 1150 50 )"),
        &["pin g/A on layer M1: partial_area ratio 0.2 exceeds the limit 0.19 (OXIDE1)"],
    );
    // A DIFFUSEONLY factor leaves metal without diffusion alone.
    let factor = "ANTENNAAREAFACTOR 3 DIFFUSEONLY ; ANTENNAAREARATIO 1.1 ;";
    passes(&gate_only(
        "diffuse-only",
        &technology(factor, "", ""),
        LONG,
    ));
    // Stated again, the last statement is in force.
    let factor = "ANTENNAAREAFACTOR 3 DIFFUSEONLY ; ANTENNAAREAFACTOR 2 ; ANTENNAAREARATIO 2 ;";
    fails(
        &gate_only("factor", &technology(factor, "", ""), LONG),
        &["pin g/A on layer M1: partial_area ratio 2.2 exceeds the limit 2 (OXIDE1)"],
    );
}

#[test]
fn oxide_models_layer_qualifiers_and_partial_areas_are_told_apart() {
    let cell = "MACRO GATE SIZE 0.1 BY 0.1 ;
  PIN A DIRECTION INPUT ;
    ANTENNAPARTIALMETALAREA 0.09 LAYER M1 ;
    ANTENNAGATEAREA 0.1 LAYER M1 ; ANTENNAGATEAREA 0.4 LAYER M2 ;
    ANTENNAMODEL OXIDE2 ; ANTENNAGATEAREA 0.2 ;
    PORT LAYER M1 ; RECT 0 0 0.1 0.1 ; END
  END A
END GATE
END LIBRARY";
    let rules = "ANTENNAAREARATIO 0.2 ; ANTENNAMODEL OXIDE2 ; ANTENNAAREARATIO 0.6 ;";
    let lef = technology(rules, "", rules) + cell;
    let report = run("models", &lef, &design(&[("g", "GATE", 0)], &[JUMP]), "");
    // M1 holds 0.02 + 0.09 um2 and M2 0.1 um2, over 0.1 and 0.4 um2 of
    // OXIDE1 gate and 0.2 um2 of OXIDE2 gate.
    fails(
        &report,
        &[
            "pin g/A on layer M1: partial_area ratio 1.1 exceeds the limit 0.2 (OXIDE1)",
            "pin g/A on layer M2: partial_area ratio 0.25 exceeds the limit 0.2 (OXIDE1)",
        ],
    );
}

#[test]
fn missing_data_leaves_the_gate_unverified() {
    let report = gate_only("no-rules", &technology("THICKNESS 0.1 ;", "", ""), LONG);
    assert_eq!(
        codes(antenna(&report)),
        [(Status::Unverified, "antenna_rules_missing")]
    );
    let lef = technology("ANTENNAAREARATIO 100 ;", "", "") + CELLS;
    let body = design(&[("g", "BARE", 0)], &[LONG]);
    let report = run("no-gate-area", &lef, &body, "");
    assert_eq!(
        codes(antenna(&report)),
        [(Status::Unverified, "gate_area_missing")]
    );
    // Wiring that cannot be drawn: what exceeds a limit is not proven either.
    let lef = technology("ANTENNAAREARATIO 1.0 ;", "", "") + CELLS;
    let net = "- n ( g A ) ( s Z ) + ROUTED M1 ( 50 50 ) ( 1050 50 ) ;";
    let body = design(&[("g", "GATE", 0), ("s", "SLANT", 3000)], &[net]);
    let report = run("unbuilt", &lef, &body, "");
    let part = antenna(&report);
    assert_eq!(part.status(), Status::Unverified);
    assert_eq!(
        codes(part),
        [
            (Status::Unverified, "shape_unsupported"),
            (Status::Unverified, "antenna_ratio")
        ]
    );
}

#[test]
fn the_list_is_ordered_bounded_and_still_fails_when_full() {
    let lef = technology("ANTENNAAREARATIO 1.0 ;", "", "") + CELLS;
    // Net `a` cannot be judged in full; `b` and `c` violate.
    let body = design(
        &[("g", "BARE", 0), ("h", "GATE", 3000), ("i", "GATE", 6000)],
        &[
            "- a ( g A ) ;",
            "- b ( h A ) + ROUTED M1 ( 3050 50 ) ( 4050 50 ) ;",
            "- c ( i A ) + ROUTED M1 ( 6050 50 ) ( 7050 50 ) ;",
        ],
    );
    let report = run("bounded", &lef, &body, r#", "max_findings": 1"#);
    let part = antenna(&report);
    assert_eq!(part.status(), Status::Fail);
    assert_eq!(part.omitted, 2);
    assert_eq!(codes(part), [(Status::Fail, "antenna_ratio")]);
    assert_eq!(part.findings[0].subject, "b");
    assert_eq!(report.verdict(), Status::Fail);

    let full = run("unbounded", &lef, &body, "");
    let subjects: Vec<_> = antenna(&full)
        .findings
        .iter()
        .map(|f| f.subject.as_str())
        .collect();
    assert_eq!(subjects, ["a", "b", "c"]);
    assert_eq!(full.to_json(), run("again", &lef, &body, "").to_json());
}
