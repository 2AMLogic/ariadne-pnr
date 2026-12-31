//! The netlists of `ariadne-verilog`, judged by external tools: `yosys`
//! loads them under `hierarchy -check`, `ariadne-check`'s
//! `def_netlist_agree` gate compares them with their DEF, and `klt equiv`
//! (`yosys-sequential`) proves the netlist after placement, repair, clock-tree
//! insertion and filling equivalent to the one before. The tests need `yosys`
//! (the chain also `klt`) on `PATH`; where one is absent they print `SKIPPED`
//! and return, which is not evidence of a verdict. Reproduce with
//!
//! ```text
//! cargo test -p ariadne-pnr --test verilog_oracle -- --nocapture
//! ```
mod builders;
#[path = "repair/common.rs"]
mod common;

use ariadne_pnr::check::{self, Status};
use ariadne_pnr::def::{self, Design};
use common::*;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Whether every tool is installed. A tool that is installed and fails its
/// version probe fails the test.
fn present(tools: &[(&str, &str)]) -> bool {
    tools
        .iter()
        .all(|(tool, flag)| match Command::new(tool).arg(flag).output() {
            Ok(output) => {
                assert!(
                    output.status.success(),
                    "{tool} {flag} failed with {}: {}",
                    output.status,
                    String::from_utf8_lossy(&output.stderr)
                );
                true
            }
            Err(error) if error.kind() == ErrorKind::NotFound => {
                eprintln!("SKIPPED: this test needs {tool} on PATH and it is not installed");
                false
            }
            Err(error) => panic!("cannot run {tool}: {error}"),
        })
}

#[test]
fn only_an_absent_tool_is_skipped() {
    assert!(!present(&[("ariadne-no-such-tool", "-V")]));
}

#[test]
#[should_panic(expected = "failed with")]
fn a_tool_that_fails_its_probe_fails_the_test() {
    present(&[("false", "-V")]);
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "ariadne-verilog-oracle-{}-{name}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Runs a stage command and requires success.
fn stage(binary: &str, args: &[&str]) -> String {
    let output = Command::new(binary).args(args).output().unwrap();
    assert!(
        output.status.success(),
        "{binary}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

/// `ariadne-verilog` on `def`, writing `out` in `dir`.
fn emit(dir: &Path, lefs: &[&str], def: &str, out: &str) -> String {
    let out = dir.join(out);
    let mut args = Vec::new();
    for lef in lefs {
        args.extend(["--lef", lef]);
    }
    args.extend(["--def", def, "--verilog-out", out.to_str().unwrap()]);
    let report = stage(env!("CARGO_BIN_EXE_ariadne-verilog"), &args);
    eprintln!("{report}");
    std::fs::read_to_string(out).unwrap()
}

/// The `def_netlist_agree` gate of `ariadne-check` on the DEF `def` and the
/// netlist `netlist`, both files of `dir` beside `cells.lef` and `cells.lib`.
/// Its status and its report, for a failure message.
fn agreement(dir: &Path, top: &str, lefs: &str, def: &str, netlist: &str) -> (Status, String) {
    let text = format!(
        r#"{{"schema":"ariadne-pnr/check-request/1","top":"{top}",
            "inputs":{{"netlist":"{netlist}","def":"{def}","lef":{lefs},"liberty":["cells.lib"]}},
            "submission":{{"def":"{def}","netlist":"{netlist}"}}}}"#
    );
    let request = check::parse_request(&text, dir).expect("the request reads");
    let report = check::run(&request);
    let gate = report
        .gates
        .iter()
        .find(|gate| gate.name == "def_netlist_agree")
        .unwrap();
    (gate.status(), format!("{gate:#?}"))
}

/// A cell of the escaped-name fixture in Liberty.
fn liberty(cells: &str) -> String {
    format!("library (V) {{\n{cells}}}\n")
}

#[test]
fn escaped_names_and_buses_agree_with_their_def() {
    if !present(&[("yosys", "-V")]) {
        return;
    }
    let dir = scratch("names");
    let lef = "VERSION 5.8 ;\nUNITS DATABASE MICRONS 1000 ; END UNITS\n\
         MACRO INV CLASS CORE ; SIZE 1 BY 2 ;\n\
         PIN A DIRECTION INPUT ; PORT LAYER M1 ; RECT 0.1 0.1 0.2 0.2 ; END END A\n\
         PIN Y DIRECTION OUTPUT ; PORT LAYER M1 ; RECT 0.3 0.1 0.4 0.2 ; END END Y\n\
         END INV\nEND LIBRARY\n";
    std::fs::write(dir.join("cells.lef"), lef).unwrap();
    std::fs::write(
        dir.join("cells.lib"),
        liberty(
            "cell (INV) { area : 1; pin (A) { direction : input; } \
             pin (Y) { direction : output; function : \"A'\"; } }\n",
        ),
    )
    .unwrap();
    // A leading `$` or `\`, a `/`, a `.`, brackets, DEF's backslash escapes,
    // a bus of each form and an alias.
    let def = r#"VERSION 5.8 ;
DIVIDERCHAR "/" ;
BUSBITCHARS "[]" ;
DESIGN top/x ;
UNITS DISTANCE MICRONS 1000 ;
COMPONENTS 8 ;
    - $abc$12$u1 INV ;
    - \$dff$3 INV ;
    - \\lead INV ;
    - genblk1[0].u0 INV ;
    - g\[0\].u/1 INV ;
    - u0/a.b INV ;
    - wire INV ;
    - u1 INV ;
END COMPONENTS
PINS 11 ;
    - d[0] + NET d[0] + DIRECTION INPUT ;
    - d[1] + NET d[1] + DIRECTION INPUT ;
    - d[2] + NET n$2 + DIRECTION INPUT ;
    - q[3] + NET q[3] + DIRECTION OUTPUT ;
    - q[4] + NET q[4] + DIRECTION OUTPUT ;
    - one[0] + NET one[0] + DIRECTION OUTPUT ;
    - g[0] + NET g[0] + DIRECTION OUTPUT ;
    - g[2] + NET g[2] + DIRECTION OUTPUT ;
    - e\[0\] + NET e\[0\] + DIRECTION OUTPUT ;
    - $p + NET $p + DIRECTION INPUT ;
    - thru + NET $p + DIRECTION OUTPUT ;
END PINS
NETS 11 ;
    - d[0] ( PIN d[0] ) ( $abc$12$u1 A ) ;
    - d[1] ( PIN d[1] ) ( \$dff$3 A ) ;
    - n$2 ( PIN d[2] ) ( \\lead A ) ( genblk1[0].u0 A ) ;
    - q[3] ( $abc$12$u1 Y ) ( PIN q[3] ) ;
    - q[4] ( \$dff$3 Y ) ( PIN q[4] ) ;
    - one[0] ( \\lead Y ) ( PIN one[0] ) ;
    - g[0] ( genblk1[0].u0 Y ) ( PIN g[0] ) ( g\[0\].u/1 A ) ;
    - g[2] ( g\[0\].u/1 Y ) ( PIN g[2] ) ( u0/a.b A ) ;
    - e\[0\] ( u0/a.b Y ) ( PIN e\[0\] ) ( wire A ) ;
    - $abc$7 ( wire Y ) ( u1 A ) ;
    - $p ( PIN $p ) ( PIN thru ) ;
END NETS
END DESIGN
"#;
    std::fs::write(dir.join("design.def"), def).unwrap();
    let lef_path = dir.join("cells.lef");
    let netlist = emit(
        &dir,
        &[lef_path.to_str().unwrap()],
        dir.join("design.def").to_str().unwrap(),
        "out.v",
    );
    eprintln!("{netlist}");
    let (status, gate) = agreement(&dir, "top/x", r#"["cells.lef"]"#, "design.def", "out.v");
    assert_eq!(status, Status::Pass, "{gate}");
}

/// The clocked fixture: `d` through the buffer `b0` into `n0`, which loads a
/// flip-flop, an inverter and a NAND gate, more than the 6 fF `b0` may
/// drive; an eight-bit shift register of fixed flip-flops on the clock `clk`,
/// more load than one clock buffer may drive; and the port `p` driving `long`
/// into six fixed inverters 4,000 DBU apart. `b0` and the two gates move.
fn chain() -> Design {
    let mut components = vec![
        cell("b0", "RBUF_1", (1000, 0)),
        cell("i1", "RINV_1", (3000, 0)),
        cell("g1", "RNAND2_1", (5000, 0)),
    ];
    let mut pins = vec![
        input("d", (1175, 975)),
        input("b", (5375, 975)),
        input("clk", (100, 6900)),
        input("p", (100, 100)),
        output("y1", (3825, 975)),
        output("y2", (6225, 975)),
        output("q[0]", (11_000, 4975)),
        output("q[1]", (11_000, 5975)),
    ];
    let mut nets = vec![
        net("d", vec![pin("d"), comp("b0", "A")]),
        net("b", vec![pin("b"), comp("g1", "B")]),
        net("y1", vec![comp("i1", "ZN"), pin("y1")]),
        net("y2", vec![comp("g1", "Y"), pin("y2")]),
    ];
    let mut clock = vec![pin("clk")];
    let mut data = vec![
        comp("b0", "Z"),
        comp("i1", "A"),
        comp("g1", "A"),
        comp("ff0", "D"),
    ];
    for k in 0..8 {
        let name = format!("ff{k}");
        let at = (1000 + 2200 * (k % 4), 4000 + 2000 * (k / 4));
        components.push(fixed(&name, "RDFF_1", at));
        clock.push(comp(&name, "CK"));
        let stem = match k {
            0 => "n0".to_owned(),
            _ => format!("s{}", k - 1),
        };
        if k > 0 {
            data.push(comp(&name, "D"));
        }
        let loads = std::mem::take(&mut data);
        nets.push(net(&stem, loads));
        data = vec![comp(&name, "Q")];
    }
    data.push(pin("q[0]"));
    nets.push(net("q[0]", data));
    nets.push(net("clk", clock));
    let mut long = vec![pin("p")];
    for k in 1..=6 {
        let x = 4000 * k;
        components.push(fixed(&format!("s{k}"), "RINV_1", (x, 2000)));
        pins.push(output(&format!("z{k}"), (x + 825, 2975)));
        long.push(comp(&format!("s{k}"), "A"));
        nets.push(net(
            &format!("z{k}"),
            vec![comp(&format!("s{k}"), "ZN"), pin(&format!("z{k}"))],
        ));
    }
    nets.push(net("long", long));
    // A second output of the register, so that `q` is a bus.
    pins.iter_mut()
        .find(|port| port.name == "q[1]")
        .unwrap()
        .net = "y3".into();
    components.push(cell("i3", "RINV_1", (7000, 0)));
    nets.iter_mut()
        .find(|net| net.name == "s6")
        .unwrap()
        .connections
        .push(comp("i3", "A"));
    nets.push(net("y3", vec![comp("i3", "ZN"), pin("q[1]")]));
    // `+ NET` of a pin names the net that connects it.
    pins.iter_mut().find(|port| port.name == "p").unwrap().net = "long".into();
    common::design("chain", 4, components, pins, nets)
}

/// The netlist of [`chain`], written by hand: the reference of the proof.
fn gold() -> String {
    let mut text = String::from(
        "module chain (d, b, clk, p, y1, y2, q, z1, z2, z3, z4, z5, z6);\n\
         input d, b, clk, p;\noutput y1, y2;\noutput [1:0] q;\n\
         output z1, z2, z3, z4, z5, z6;\n\
         wire n0, w0, w1, w2, w3, w4, w5, w6;\n\
         RBUF_1 b0 (.A(d), .Z(n0));\nRINV_1 i1 (.A(n0), .ZN(y1));\n\
         RNAND2_1 g1 (.A(n0), .B(b), .Y(y2));\nRINV_1 i3 (.A(w6), .ZN(q[1]));\n",
    );
    for k in 0..8 {
        let from = if k == 0 {
            "n0".to_owned()
        } else {
            format!("w{}", k - 1)
        };
        let to = if k == 7 {
            "q[0]".to_owned()
        } else {
            format!("w{k}")
        };
        text += &format!("RDFF_1 ff{k} (.D({from}), .CK(clk), .Q({to}));\n");
    }
    for k in 1..=6 {
        text += &format!("RINV_1 s{k} (.A(p), .ZN(z{k}));\n");
    }
    text + "endmodule\n"
}

/// The cells of the chain: the repair fixture's, a flip-flop and a filler.
fn chain_liberty() -> String {
    let cells = include_str!("fixtures/repair/cells.lib").trim_end();
    let cells = cells.strip_suffix('}').expect("the library closes");
    format!(
        "{cells}  cell (RDFF_1) {{ area : 4.0; ff (IQ, IQN) {{ clocked_on : \"CK\"; next_state : \"D\"; }}\n\
         \x20   pin (D) {{ direction : input; capacitance : 3.0; }}\n\
         \x20   pin (CK) {{ direction : input; capacitance : 2.0; clock : true; }}\n\
         \x20   pin (Q) {{ direction : output; function : \"IQ\"; }} }}\n\
         \x20 cell (RFILL_1) {{ area : 0.4; pg_pin (VPWR) {{ pg_type : primary_power; }}\n\
         \x20   pg_pin (VGND) {{ pg_type : primary_ground; }} }}\n}}\n"
    )
}

fn chain_lef() -> String {
    let filler = "MACRO RFILL_1 CLASS CORE SPACER ; ORIGIN 0 0 ; SIZE 0.2 BY 2.0 ; SYMMETRY X Y ; SITE RCSite ;\n\
         PIN VPWR DIRECTION INOUT ; USE POWER ; PORT LAYER M2 ; RECT 0 0.15 0.2 0.30 ; END END VPWR\n\
         PIN VGND DIRECTION INOUT ; USE GROUND ; PORT LAYER M2 ; RECT 0 1.70 0.2 1.85 ; END END VGND\n\
         END RFILL_1\nEND LIBRARY\n";
    let layers = "LAYER M1 TYPE ROUTING ; DIRECTION HORIZONTAL ; PITCH 0.2 ; WIDTH 0.1 ; END M1\n\
         LAYER M2 TYPE ROUTING ; DIRECTION VERTICAL ; PITCH 0.2 ; WIDTH 0.1 ; END M2\n\
         SITE RCSite";
    lef_text()
        .replacen("SITE RCSite", layers, 1)
        .replace("END LIBRARY\n", filler)
}

const REPAIR: &str = r#"{"schema":"ariadne-pnr/repair-request/1",
  "wire_capacitance_ff_per_dbu":0.0001,
  "pin_capacitance_ff":[
    {"cell":"RBUF_1","pin":"A","capacitance_ff":2},{"cell":"RBUF_2","pin":"A","capacitance_ff":2},
    {"cell":"RBUF_4","pin":"A","capacitance_ff":2},{"cell":"RINV_1","pin":"A","capacitance_ff":2},
    {"cell":"RNAND2_1","pin":"A","capacitance_ff":2},{"cell":"RNAND2_1","pin":"B","capacitance_ff":2},
    {"cell":"RDFF_1","pin":"D","capacitance_ff":3},{"cell":"RDFF_1","pin":"CK","capacitance_ff":2}],
  "max_capacitance_ff":[{"cell":"RBUF_1","capacitance_ff":6},{"cell":"RBUF_2","capacitance_ff":16},
    {"cell":"RBUF_4","capacitance_ff":30}],
  "max_wire_length_dbu":10000}"#;

/// `n0` over its limit, with a violation on `b0/Z`, and the buffer cells.
fn guidance() -> String {
    let buffer = |name: &str, drive: &str| {
        format!(r#"{{"name":"{name}","drive_ps_per_ff":{drive},"footprint":"RBUF"}}"#)
    };
    let cells = [buffer("RBUF_2", "25.0"), buffer("RBUF_4", "12.0")].join(",");
    format!(
        r#"{{"design":"chain","summary":{{"nets_truncated":false}},
            "nets":[{{"net_name":"n0","driver_pin":"b0/Z","sink_count":3,"total_load_ff":7.5,
              "max_cap_limit_ff":6.0,"cap_slack_ff":null,"worst_sink_slew_ps":40.0,
              "max_slew_limit_ps":150.0,"slew_slack_ps":110.0,"worst_setup_slack_ps":25.5,
              "worst_hold_slack_ps":41.25,"criticality":0.5}}],
            "violations":[{{"pin":"b0/Z","kind":"max_capacitance","limit":6.0,"value":7.5,"slack":-1.5}}],
            "cell_groups":[{{"cells":[{},{cells}]}}],
            "buffer_cells":[{cells}]}}"#,
        buffer("RBUF_1", "50.0"),
    )
}

const CTS: &str = r#"{"schema":"ariadne-pnr/cts-request/1","net":"clk",
  "wire":{"resistance_ohm_per_dbu":1.0,"capacitance_ff_per_dbu":0.0001},
  "buffers":[{"cell":"RBUF_4","input":"A","output":"Z","input_capacitance_ff":2.0,
    "drive_resistance_ohm":1.0,"intrinsic_delay_fs":10.0,"max_load_ff":12.0}],
  "pin_capacitance_ff":[{"cell":"RDFF_1","pin":"CK","capacitance_ff":2.0}],
  "port_capacitance_ff":[{"pin":"clk","capacitance_ff":2.0}]}"#;

/// The verdict of `klt equiv` (`yosys-sequential`) on two netlists of `dir`:
/// `equivalent`, `counterexample` when the simulation reproduced one, or the
/// report.
fn equivalence(dir: &Path, gold: &str, gate: &str) -> String {
    let side = |file: &str| {
        format!(
            r#"{{"sources":["{}"],"top":"chain","liberty":"{}"}}"#,
            dir.join(file).display(),
            dir.join("cells.lib").display()
        )
    };
    let request = dir.join("equiv-request.json");
    std::fs::write(
        &request,
        format!(
            r#"{{"gold":{},"gate":{},"engine":"yosys-sequential","timeout_s":300,"induction_depth":4}}"#,
            side(gold),
            side(gate)
        ),
    )
    .unwrap();
    let output = Command::new("klt")
        .arg("equiv")
        .arg(&request)
        .args(["--format", "json"])
        .output()
        .expect("klt runs");
    let report = String::from_utf8(output.stdout).unwrap();
    eprintln!("klt equiv {gold} {gate}: exit {}\n{report}", output.status);
    if report.contains(r#""status": "equivalent""#) {
        "equivalent".to_owned()
    } else if report.contains(r#""status": "counterexample""#)
        && report.contains(r#""confirmed_by_simulation": true"#)
    {
        "counterexample".to_owned()
    } else {
        report
    }
}

#[test]
fn the_netlist_after_every_netlist_editing_stage_is_equivalent() {
    if !present(&[("yosys", "-V"), ("klt", "--version")]) {
        return;
    }
    let dir = scratch("chain");
    let file = |name: &str| dir.join(name).to_str().unwrap().to_owned();
    for (name, text) in [
        ("cells.lef", chain_lef()),
        ("cells.lib", chain_liberty()),
        ("design.def", def::write(&chain()).unwrap() + "\n"),
        ("repair.json", REPAIR.to_owned()),
        ("guidance.json", guidance()),
        ("cts.json", CTS.to_owned()),
        ("gold.v", gold()),
    ] {
        std::fs::write(dir.join(name), text).unwrap();
    }
    let lef = file("cells.lef");
    let run = |binary: &str, input: &str, output: &str, more: &[&str]| {
        let (input, output) = (file(input), file(output));
        let args = [
            &["--lef", &lef, "--def", &input, "--def-out", &output][..],
            more,
        ]
        .concat();
        let report = stage(binary, &args);
        eprintln!("{report}");
        report
    };
    run(
        env!("CARGO_BIN_EXE_ariadne-place"),
        "design.def",
        "placed.def",
        &[],
    );
    let (request, guide, cts) = (file("repair.json"), file("guidance.json"), file("cts.json"));
    run(
        env!("CARGO_BIN_EXE_ariadne-repair"),
        "placed.def",
        "repaired.def",
        &["--request", &request, "--guidance", &guide],
    );
    run(
        env!("CARGO_BIN_EXE_ariadne-cts"),
        "repaired.def",
        "buffered.def",
        &["--request", &cts],
    );
    run(
        env!("CARGO_BIN_EXE_ariadne-fill"),
        "buffered.def",
        "filled.def",
        &["--filler", "RFILL_1"],
    );
    let netlist = emit(&dir, &[&lef], &file("filled.def"), "out.v");
    eprintln!("{netlist}");

    // All three edits happened, and the fillers are left out.
    let instance = |prefix: &str| {
        netlist
            .lines()
            .find(|line| line.contains(&format!(" {prefix}")))
            .unwrap_or_else(|| panic!("no instance {prefix} in\n{netlist}"))
    };
    assert!(!instance("b0 ").contains("RBUF_1"), "b0 is not upsized");
    let repeater = instance("long_rep1 ");
    instance("clk_buf1 ");
    assert!(!netlist.contains("RFILL_1"));

    let (status, gate) = agreement(&dir, "chain", r#"["cells.lef"]"#, "filled.def", "out.v");
    assert_eq!(status, Status::Pass, "{gate}");
    assert_eq!(equivalence(&dir, "gold.v", "out.v"), "equivalent");

    // One repeater replaced by an inverter inverts what is behind it.
    let inverter = format!(
        "  RINV_1{}",
        &repeater[repeater.find(" long_rep1 ").unwrap()..]
    )
    .replace(".Z(", ".ZN(");
    std::fs::write(dir.join("broken.v"), netlist.replace(repeater, &inverter)).unwrap();
    assert_eq!(equivalence(&dir, "gold.v", "broken.v"), "counterexample");
}

/// Cell buses of both orders: the netlist agrees with its DEF, and one with a
/// partly connected output bus still elaborates.
#[test]
fn cell_buses_of_either_order_elaborate_and_agree_with_their_def() {
    if !present(&[("yosys", "-V")]) {
        return;
    }
    let pin = |name: &str, direction: &str| {
        format!(
            "PIN {name} DIRECTION {direction} ; PORT LAYER M1 ; RECT 0.1 0.1 0.2 0.2 ; END END {name}\n"
        )
    };
    let lef = format!(
        "VERSION 5.8 ;\nUNITS DATABASE MICRONS 1000 ; END UNITS\n\
         MACRO SRC CLASS CORE ; SIZE 1 BY 2 ;\n{}{}END SRC\n\
         MACRO DST CLASS CORE ; SIZE 1 BY 2 ;\n{}{}END DST\nEND LIBRARY\n",
        pin("D[0]", "OUTPUT"),
        pin("D[1]", "OUTPUT"),
        pin("A[0]", "INPUT"),
        pin("A[1]", "INPUT"),
    );
    // `partial` adds `w`, whose `D[1]` is open.
    let def = |partial: bool| {
        let (count, component, port, net) = if partial {
            (
                3,
                "- w SRC ;",
                "- c + NET c + DIRECTION OUTPUT ;",
                "- c ( PIN c ) ( w D[0] ) ;",
            )
        } else {
            (2, "", "", "")
        };
        format!(
            "VERSION 5.8 ;\nDESIGN top ;\nUNITS DISTANCE MICRONS 1000 ;\n\
             COMPONENTS {count} ;\n- u SRC ;\n- v DST ;\n{component}\nEND COMPONENTS\n\
             PINS {count} ;\n- a + NET a + DIRECTION OUTPUT ;\n\
             - b + NET b + DIRECTION OUTPUT ;\n{port}\nEND PINS\n\
             NETS {count} ;\n- a ( PIN a ) ( u D[0] ) ( v A[1] ) ;\n\
             - b ( PIN b ) ( u D[1] ) ( v A[0] ) ;\n{net}\nEND NETS\nEND DESIGN\n"
        )
    };
    for (from, to, order) in [(0, 1, "{a, b}"), (1, 0, "{b, a}")] {
        for partial in [false, true] {
            let dir = scratch(&format!("order-{from}-{partial}"));
            let lib = liberty(&format!(
                "type (T) {{ base_type : array; data_type : bit; bit_width : 2; bit_from : {from}; bit_to : {to}; downto : {}; }}\n\
                 cell (SRC) {{ area : 1; bus (D) {{ bus_type : T; direction : output; }} }}\n\
                 cell (DST) {{ area : 1; bus (A) {{ bus_type : T; direction : input; }} }}\n",
                from > to
            ));
            for (name, text) in [
                ("cells.lef", &lef),
                ("cells.lib", &lib),
                ("design.def", &def(partial)),
            ] {
                std::fs::write(dir.join(name), text).unwrap();
            }
            let file = |name: &str| dir.join(name).to_str().unwrap().to_owned();
            let netlist = {
                stage(
                    env!("CARGO_BIN_EXE_ariadne-verilog"),
                    &[
                        "--lef",
                        &file("cells.lef"),
                        "--liberty",
                        &file("cells.lib"),
                        "--def",
                        &file("design.def"),
                        "--verilog-out",
                        &file("out.v"),
                    ],
                );
                std::fs::read_to_string(dir.join("out.v")).unwrap()
            };
            assert!(
                netlist.contains(&format!("SRC u (.D({order}));")),
                "{netlist}"
            );
            let script = format!(
                "read_liberty -lib {}; read_verilog {}; hierarchy -check -top top; proc; check -assert",
                file("cells.lib"),
                file("out.v")
            );
            stage("yosys", &["-q", "-p", &script]);
            if !partial {
                let (status, gate) =
                    agreement(&dir, "top", r#"["cells.lef"]"#, "design.def", "out.v");
                assert_eq!(status, Status::Pass, "{netlist}\n{gate}");
            }
        }
    }
}
