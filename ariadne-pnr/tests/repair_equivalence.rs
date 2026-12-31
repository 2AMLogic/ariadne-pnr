//! The netlist a repair edits is the one it started from, proven by `klt
//! equiv` on a combinational fixture that exercises both edits: a buffer
//! upsized to the next drive of its footprint, and repeaters inserted into
//! a long net. A copy whose repeater is an inverter is proven different:
//! `klt equiv` reports `status: "counterexample"` with
//! `confirmed_by_simulation: true`, which `ariadne-check` judges
//! `not_equivalent`. `inconclusive` or a skipped run satisfies neither.
//! The test needs `yosys` and `klt` on `PATH`; without them it prints
//! `SKIPPED` and returns, which is not evidence of a verdict. Reproduce
//! with
//!
//! ```text
//! cargo test -p ariadne-pnr --test repair_equivalence -- --nocapture
//! ```
mod builders;
#[path = "repair/common.rs"]
mod common;

use ariadne_pnr::def::{Connection, Design, PinDirection};
use ariadne_pnr::legalize;
use ariadne_pnr::repair::{Edit, Guidance, Origin, SlewDriver, SlewOptions, Standing};
use common::*;
use std::path::PathBuf;
use std::process::Command;

const LIBERTY: &str = include_str!("fixtures/repair/cells.lib");

fn tools() -> bool {
    let ready = [("yosys", "-V"), ("klt", "--version")]
        .into_iter()
        .all(|(tool, flag)| {
            Command::new(tool)
                .arg(flag)
                .output()
                .is_ok_and(|output| output.status.success())
        });
    if !ready {
        eprintln!("SKIPPED: this test needs yosys and klt on PATH and they are not installed");
    }
    ready
}

/// The equivalence fixture, combinational: `a` through the buffer `b0`
/// into `n0`, which loads an inverter, a NAND gate and a second inverter,
/// 6 fF of pins over 5,350 DBU of wire against a limit of 6 fF; `b` into
/// the NAND gate; and the port `p` driving `long` into six inverters 4,000
/// DBU apart. Every output leaves at a port.
fn design() -> Design {
    let mut components = vec![
        cell("b0", "RBUF_1", (1000, 0)),
        cell("i1", "RINV_1", (3000, 0)),
        cell("g1", "RNAND2_1", (5000, 0)),
        cell("i2", "RINV_1", (7000, 0)),
    ];
    let mut pins = vec![
        input("a", (1175, 975)),
        input("b", (5375, 975)),
        input("p", (1825, 975)),
        output("y1", (3825, 975)),
        output("y2", (6225, 975)),
        output("y3", (7825, 975)),
    ];
    let mut nets = vec![
        net("a", vec![pin("a"), comp("b0", "A")]),
        net(
            "n0",
            vec![
                comp("b0", "Z"),
                comp("i1", "A"),
                comp("g1", "A"),
                comp("i2", "A"),
            ],
        ),
        net("b", vec![pin("b"), comp("g1", "B")]),
        net("y1", vec![comp("i1", "ZN"), pin("y1")]),
        net("y2", vec![comp("g1", "Y"), pin("y2")]),
        net("y3", vec![comp("i2", "ZN"), pin("y3")]),
    ];
    let mut long = vec![pin("p")];
    for k in 1..=6 {
        let x = 4000 * k;
        components.push(cell(&format!("s{k}"), "RINV_1", (x, 0)));
        pins.push(output(&format!("z{k}"), (x + 825, 975)));
        long.push(comp(&format!("s{k}"), "A"));
        nets.push(net(
            &format!("z{k}"),
            vec![comp(&format!("s{k}"), "ZN"), pin(&format!("z{k}"))],
        ));
    }
    nets.push(net("long", long));
    common::design("equiv", 1, components, pins, nets)
}

/// The guidance of the fixture, in the shape of the Chronos export: `n0`
/// over its limit with a violation on `b0/Z`, no limit for the port-driven
/// `long`, the buffer cells for repeaters and the buffer group.
fn guidance() -> Guidance {
    let record = |name: &str, driver: &str, load: &str, limit: &str| {
        format!(
            "{{\"net_name\":\"{name}\",\"driver_pin\":\"{driver}\",\"sink_count\":1,\
             \"total_load_ff\":{load},\"max_cap_limit_ff\":{limit},\"cap_slack_ff\":null,\
             \"worst_sink_slew_ps\":40.0,\"max_slew_limit_ps\":150.0,\"slew_slack_ps\":110.0,\
             \"worst_setup_slack_ps\":25.5,\"worst_hold_slack_ps\":41.25,\"criticality\":0.5}}"
        )
    };
    let text = format!(
        concat!(
            "{{\"design\":\"equiv\",\"summary\":{{\"nets_truncated\":false}},\"nets\":[{},{}],",
            "\"violations\":[{{\"pin\":\"b0/Z\",\"kind\":\"max_capacitance\",\"limit\":6.0,\"value\":6.535,\"slack\":-0.535}}],",
            "\"cell_groups\":[{{\"cells\":[{{\"name\":\"RBUF_1\",\"drive_ps_per_ff\":50.0,\"footprint\":\"RBUF\"}},\
             {{\"name\":\"RBUF_2\",\"drive_ps_per_ff\":25.0,\"footprint\":\"RBUF\"}},\
             {{\"name\":\"RBUF_4\",\"drive_ps_per_ff\":12.0,\"footprint\":\"RBUF\"}}]}}],",
            "\"buffer_cells\":[{{\"name\":\"RBUF_2\",\"drive_ps_per_ff\":25.0,\"footprint\":\"RBUF\"}},\
             {{\"name\":\"RBUF_4\",\"drive_ps_per_ff\":12.0,\"footprint\":\"RBUF\"}}]}}"
        ),
        record("n0", "b0/Z", "6.535", "6.0"),
        record("long", "p", "7.0", "null"),
    );
    Guidance::parse(&text).unwrap()
}

/// The Verilog of a design of the fixture: every net of `NETS` a wire or a
/// port, every instance its cell and its connections. `inverter` names an
/// instance to write as an inverter instead, its `Z` a `ZN`.
fn verilog(design: &Design, inverter: &str) -> String {
    let mut text = format!("module {} (", design.name);
    text.push_str(
        &design
            .pins
            .iter()
            .map(|pin| pin.name.as_str())
            .collect::<Vec<_>>()
            .join(", "),
    );
    text.push_str(");\n");
    for pin in &design.pins {
        let direction = match pin.direction {
            Some(PinDirection::Input) => "input",
            _ => "output",
        };
        text.push_str(&format!("  {direction} {};\n", pin.name));
    }
    let ports: Vec<&str> = design.pins.iter().map(|pin| pin.name.as_str()).collect();
    for net in design
        .nets
        .iter()
        .filter(|net| !ports.contains(&net.name.as_str()))
    {
        text.push_str(&format!("  wire {};\n", net.name));
    }
    // A net a top-level pin of another name connects to is joined to it.
    for net in &design.nets {
        for port in net
            .connections
            .iter()
            .filter_map(|connection| match connection {
                Connection::Pin(port) => Some(port),
                Connection::Component { .. } => None,
            })
        {
            if port == &net.name {
                continue;
            }
            let input = design
                .pins
                .iter()
                .find(|pin| pin.name == *port)
                .unwrap()
                .direction
                == Some(PinDirection::Input);
            let (wire, pin) = if input {
                (&net.name, port)
            } else {
                (port, &net.name)
            };
            text.push_str(&format!("  assign {wire} = {pin};\n"));
        }
    }
    for component in &design.components {
        let (cell, renamed) = if component.name == inverter {
            ("RINV_1", ("Z", "ZN"))
        } else {
            (component.model.as_str(), ("", ""))
        };
        let mut connections = Vec::new();
        for net in &design.nets {
            for connection in net
                .connections
                .iter()
                .filter(|connection| match connection {
                    Connection::Component {
                        component: owner, ..
                    } => owner == &component.name,
                    Connection::Pin(_) => false,
                })
            {
                let Connection::Component { pin, .. } = connection else {
                    continue;
                };
                let pin = if pin == renamed.0 { renamed.1 } else { pin };
                connections.push(format!(".{pin}({})", net.name));
            }
        }
        text.push_str(&format!(
            "  {cell} {} ({});\n",
            component.name,
            connections.join(", ")
        ));
    }
    text.push_str("endmodule\n");
    text
}

/// Runs `klt equiv` on the two netlists and returns its verdict:
/// `equivalent`, `not_equivalent` for a counterexample the simulation
/// reproduced, or the status it reached.
fn equivalent(gold: &str, gate: &str, name: &str) -> String {
    let dir: PathBuf = std::env::temp_dir().join(format!(
        "ariadne-repair-equiv-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("gold.v"), gold).unwrap();
    std::fs::write(dir.join("gate.v"), gate).unwrap();
    std::fs::write(dir.join("cells.lib"), LIBERTY).unwrap();
    let path = dir.join("equiv-request.json");
    let liberty = dir.join("cells.lib");
    std::fs::write(
        &path,
        format!(
            concat!(
                "{{\"gold\":{{\"sources\":[{}],\"top\":\"equiv\",\"liberty\":{}}},",
                "\"gate\":{{\"sources\":[{}],\"top\":\"equiv\",\"liberty\":{}}},",
                "\"engine\":\"yosys-sequential\",\"timeout_s\":120,\"induction_depth\":4}}"
            ),
            quoted(dir.join("gold.v").to_str().unwrap()),
            quoted(liberty.to_str().unwrap()),
            quoted(dir.join("gate.v").to_str().unwrap()),
            quoted(liberty.to_str().unwrap()),
        ),
    )
    .unwrap();
    let output = Command::new("klt")
        .arg("equiv")
        .arg(&path)
        .args(["--format", "json"])
        .output()
        .expect("klt runs");
    let report = String::from_utf8(output.stdout).unwrap();
    eprintln!(
        "klt equiv on {name}: exit {}\n{}\n{}",
        output.status,
        report,
        String::from_utf8_lossy(&output.stderr)
    );
    let status = ["equivalent", "counterexample", "inconclusive", "error"]
        .into_iter()
        .find(|status| report.contains(&format!("\"status\": \"{status}\"")))
        .unwrap_or("unreadable");
    // As `ariadne-check` reads it: a counterexample its simulation
    // reproduced is `not_equivalent`, one nobody reproduced proves nothing.
    match status {
        "counterexample" if report.contains("\"confirmed_by_simulation\": true") => {
            "not_equivalent".to_owned()
        }
        "counterexample" => "counterexample_unconfirmed".to_owned(),
        other => other.to_owned(),
    }
}

/// A file path as a JSON string.
fn quoted(path: &str) -> String {
    format!("\"{path}\"")
}

#[test]
fn the_edited_netlist_is_equivalent_and_a_broken_copy_is_not() {
    if !tools() {
        return;
    }
    let design = design();
    let gold = verilog(&design, "");
    let repaired =
        ariadne_pnr::repair::repair(&design, &library(), &guidance(), &options()).unwrap();
    // Both edits: the buffer takes the next drive, two repeaters split the
    // long net, and every judged net holds its limits.
    assert_eq!(model(&repaired.design, "b0"), "RBUF_2");
    let repeaters: Vec<&str> = repaired
        .report
        .edits
        .kept
        .iter()
        .filter_map(|edit| match edit {
            Edit::Repeater { component, .. } => Some(component.as_str()),
            Edit::Upsizing { .. } => None,
        })
        .collect();
    assert_eq!(repeaters, ["long_rep1", "long_rep2"]);
    assert!(legalize::verify(&repaired.design, &library())
        .unwrap()
        .is_legal());
    // `a`, the load of the resized buffer, and the port-driven `long` have
    // no limit declared; every net with one holds it, and no wire is long.
    assert_eq!(net_report(&repaired, "a").capacitance, Standing::Unverified);
    assert_eq!(
        net_report(&repaired, "long").capacitance,
        Standing::Unverified
    );
    for net in repaired.report.nets.kept.iter() {
        if net.limit_ff.is_some() {
            assert_eq!(net.capacitance, Standing::Pass, "{}", net.name);
        }
        assert_eq!(net.wire, Standing::Pass, "{}", net.name);
    }
    assert_eq!(net_report(&repaired, "n0").origin, Origin::Resized);
    assert_eq!(net_report(&repaired, "long").origin, Origin::Split);
    let gold_status = equivalent(&gold, &verilog(&repaired.design, ""), "repaired");
    eprintln!("RESULT repaired: {gold_status}");
    assert_eq!(gold_status, "equivalent");
    // A repeater written as an inverter inverts every output behind it.
    let broken = equivalent(&gold, &verilog(&repaired.design, "long_rep2"), "broken");
    eprintln!("RESULT broken: {broken}");
    assert_eq!(broken, "not_equivalent");
    // The original netlist against itself is the control.
    assert_eq!(equivalent(&gold, &gold, "control"), "equivalent");
}

/// The same proof for edits the slew model alone asks for: the guidance
/// states no violation and no overload, and a transition limit drives both
/// the upsizing and the repeaters.
#[test]
fn a_netlist_edited_for_slew_is_equivalent() {
    if !tools() {
        return;
    }
    let design = design();
    let mut options = options();
    let driver = |slew_ps_per_ff| SlewDriver {
        intrinsic_slew_ps: 10.0,
        slew_ps_per_ff,
    };
    options.max_wire_length_dbu = None;
    options.slew = Some(SlewOptions {
        wire_resistance_ohm_per_dbu: 1.0,
        cell_drivers: [("RBUF_1", 20.0), ("RBUF_2", 2.0), ("RBUF_4", 1.0)]
            .into_iter()
            .map(|(cell, per_ff)| (cell.to_owned(), driver(per_ff)))
            .collect(),
        port_drivers: [("p".to_owned(), driver(1.0))].into_iter().collect(),
        max_transition_ps: Some(120.0),
        ..SlewOptions::default()
    });
    let text = concat!(
        "{\"design\":\"equiv\",\"summary\":{\"nets_truncated\":false},\"nets\":[],",
        "\"violations\":[],",
        "\"cell_groups\":[{\"cells\":[{\"name\":\"RBUF_1\",\"drive_ps_per_ff\":50.0,\"footprint\":\"RBUF\"},",
        "{\"name\":\"RBUF_2\",\"drive_ps_per_ff\":25.0,\"footprint\":\"RBUF\"}]}],",
        "\"buffer_cells\":[{\"name\":\"RBUF_2\",\"drive_ps_per_ff\":25.0,\"footprint\":\"RBUF\"}]}"
    );
    let guidance = Guidance::parse(text).unwrap();
    let repaired = ariadne_pnr::repair::repair(&design, &library(), &guidance, &options).unwrap();
    assert_eq!(model(&repaired.design, "b0"), "RBUF_2");
    assert!(repaired
        .report
        .edits
        .kept
        .iter()
        .any(|edit| matches!(edit, Edit::Repeater { .. })));
    let status = equivalent(
        &verilog(&design, ""),
        &verilog(&repaired.design, ""),
        "slew",
    );
    eprintln!("RESULT slew: {status}");
    assert_eq!(status, "equivalent");
}

fn model<'a>(design: &'a Design, component: &str) -> &'a str {
    &design
        .components
        .iter()
        .find(|entry| entry.name == component)
        .unwrap()
        .model
}

fn net_report<'a>(
    repaired: &'a ariadne_pnr::repair::Repaired,
    name: &str,
) -> &'a ariadne_pnr::repair::NetReport {
    repaired
        .report
        .nets
        .kept
        .iter()
        .find(|net| net.name == name)
        .unwrap()
}
