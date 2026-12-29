//! `ariadne_pnr::verilog` and `ariadne-verilog`: names, ports, aliases,
//! physical cells and supplies, the refusals and the command's exit statuses,
//! without external tools. `tests/verilog_oracle.rs` checks the netlists with
//! them.
use ariadne_pnr::def::{self, Design};
use ariadne_pnr::lef::{self, Technology};
use ariadne_pnr::verilog::{netlist, CellBuses, Netlist, Options, VerilogError, MAX_DIAGNOSTICS};
use std::path::PathBuf;
use std::process::Command;

const DIR: &str = "tests/fixtures/verilog";

fn library() -> Technology {
    lef::parse(&std::fs::read_to_string(format!("{DIR}/cells.lef")).unwrap()).unwrap()
}

/// A design named `top` of these `COMPONENTS`, `PINS` and `NETS` records.
fn design(header: &str, components: &[&str], pins: &[&str], nets: &[&str]) -> Design {
    let section = |name: &str, records: &[&str]| {
        let body: String = records.iter().map(|r| format!("- {r} ;\n")).collect();
        format!("{name} {} ;\n{body}END {name}\n", records.len())
    };
    let text = format!(
        "VERSION 5.8 ;\n{header}\nDESIGN top ;\nUNITS DISTANCE MICRONS 1000 ;\n{}{}{}END DESIGN\n",
        section("COMPONENTS", components),
        section("PINS", pins),
        section("NETS", nets),
    );
    def::parse(&text).unwrap()
}

fn pin(name: &str, net: &str, direction: &str) -> String {
    format!("{name} + NET {net} + DIRECTION {direction}")
}

/// The bus `D` of `BUS2`, declared from `from` to `to`.
fn buses(from: u32, to: u32) -> CellBuses {
    let mut cells = CellBuses::default();
    cells
        .add_liberty(&format!(
            "library (L) {{ type (T) {{ bit_from : {from}; bit_to : {to}; downto : {}; }}\n\
             cell (BUS2) {{ bus (D) {{ bus_type : T; direction : input; }} }} }}\n",
            from >= to
        ))
        .unwrap();
    cells
}

fn write(design: &Design) -> Netlist {
    netlist(design, &library(), &buses(1, 0), &Options::default()).unwrap()
}

fn refused(design: &Design) -> VerilogError {
    netlist(design, &library(), &buses(1, 0), &Options::default()).unwrap_err()
}

fn codes(written: &Netlist) -> Vec<&'static str> {
    written.report.diagnostics.iter().map(|d| d.code).collect()
}

fn has(written: &Netlist, line: &str) {
    assert!(
        written.verilog.lines().any(|found| found == line),
        "no line {line:?} in\n{}",
        written.verilog
    );
}

#[test]
fn a_name_keeps_every_character_of_its_def_spelling() {
    let written = write(&design(
        "",
        &[
            r"u0/a.b INV",
            r"$abc$12$u1 INV",
            r"genblk1[0].u0 INV",
            r"g\[0\].u INV",
            "wire INV",
        ],
        &[&pin("a", "a", "INPUT")],
        &[
            r"a ( PIN a ) ( u0/a.b A ) ( $abc$12$u1 A ) ( genblk1[0].u0 A )",
            r"n/1.x$y ( u0/a.b Y ) ( g\[0\].u A )",
            r"q\[3\] ( $abc$12$u1 Y ) ( wire A )",
        ],
    ));
    has(&written, r"  wire \n/1.x$y ;");
    has(&written, r"  wire \q\[3\] ;");
    has(&written, r"  INV \u0/a.b  (.A(a), .Y(\n/1.x$y ));");
    has(&written, r"  INV \$abc$12$u1  (.A(a), .Y(\q\[3\] ));");
    has(&written, r"  INV \genblk1[0].u0  (.A(a));");
    has(&written, r"  INV \g\[0\].u  (.A(\n/1.x$y ));");
    has(&written, r"  INV \wire  (.A(\q\[3\] ));");
    assert_eq!(written.report.diagnostics, []);
}

#[test]
fn contiguous_bits_are_one_vector_and_others_are_scalars() {
    let pins: Vec<String> = [
        "d[1]", "d[0]", "d[2]", "s", "one[3]", "z[0]", "g[0]", "g[2]",
    ]
    .iter()
    .map(|name| pin(name, name, "INPUT"))
    .chain([
        pin("m[0]", "m[0]", "INPUT"),
        pin("m[1]", "m[1]", "OUTPUT"),
        pin("x", "x", "INPUT"),
        pin("x[0]", "x[0]", "INPUT"),
        pin("y[a]", "y[a]", "INOUT"),
        pin(r"e\[0\]", r"e\[0\]", "OUTPUT"),
    ])
    .collect();
    let pins: Vec<&str> = pins.iter().map(String::as_str).collect();
    let written = write(&design(
        "",
        &["u INV"],
        &pins,
        &["d[1] ( PIN d[1] ) ( u A )"],
    ));
    for line in [
        "  input [2:0] d;",
        "  input s;",
        "  input [3:3] one;",
        "  input [0:0] z;",
        r"  input \g[0] ;",
        r"  input \g[2] ;",
        r"  input \m[0] ;",
        r"  output \m[1] ;",
        r"  input \x[0] ;",
        r"  inout \y[a] ;",
        r"  output \e\[0\] ;",
        "  INV u (.A(d[1]));",
    ] {
        has(&written, line);
    }
    assert_eq!(codes(&written), ["bus_not_grouped"; 3]);
    let report = &written.report;
    assert_eq!(
        (report.inputs, report.outputs, report.inouts, report.buses),
        (9, 2, 1, 3)
    );
    assert_eq!(report.port_bits, 14);
}

#[test]
fn other_bus_bit_characters_are_read_as_brackets() {
    let written = write(&design(
        r#"BUSBITCHARS "<>" ;"#,
        &["u INV"],
        &[
            &pin("d<0>", "n0", "INPUT"),
            &pin("d<1>", "n1", "INPUT"),
            &pin("g<4>", "g<4>", "INPUT"),
            &pin("g<9>", "g<9>", "INPUT"),
        ],
        &["n1 ( PIN d<1> ) ( u A )"],
    ));
    has(&written, "  input [1:0] d;");
    has(&written, r"  input \g[4] ;");
    has(&written, "  assign n1 = d[1];");
    has(&written, "  INV u (.A(n1));");
}

#[test]
fn a_bus_pin_of_a_cell_is_one_concatenation() {
    let written = write(&design(
        "",
        &["u BUS2", "v BUS2", "w BUS2"],
        &[&pin("a", "a", "INPUT"), &pin("b", "b", "INPUT")],
        &[
            "a ( PIN a ) ( u D[1] ) ( v D[0] )",
            "b ( PIN b ) ( u D[0] )",
        ],
    ));
    has(&written, "  BUS2 u (.D({a, b}));");
    has(&written, "  BUS2 v (.D({1'bz, a}));");
    has(&written, "  BUS2 w ();");
    assert_eq!(codes(&written), ["bus_pin_partially_connected"]);
}

#[test]
fn an_open_bit_of_an_output_bus_is_a_wire_of_its_own() {
    let lef = std::fs::read_to_string(format!("{DIR}/cells.lef")).unwrap();
    for direction in ["OUTPUT", "INOUT"] {
        let mut text = lef.clone();
        for bit in ["D[0]", "D[1]"] {
            text = text.replace(
                &format!("PIN {bit} DIRECTION INPUT"),
                &format!("PIN {bit} DIRECTION {direction}"),
            );
        }
        // A net already has the name the open bit would take.
        let design = design(
            "",
            &["v BUS2", "u INV"],
            &[&pin("a", "a", "OUTPUT")],
            &["a ( PIN a ) ( v D[0] )", "v.D[1]$nc ( u A )"],
        );
        let library = lef::parse(&text).unwrap();
        let written = netlist(&design, &library, &buses(1, 0), &Options::default()).unwrap();
        has(&written, r"  wire \v.D[1]$nc1 ;");
        has(&written, r"  BUS2 v (.D({\v.D[1]$nc1 , a}));");
        assert!(!written.verilog.contains("1'bz"));
        assert_eq!(codes(&written), ["bus_pin_partially_connected"]);
        assert_eq!(written.report.wires, 2);
    }
}

#[test]
fn a_port_on_a_net_of_another_name_is_assigned() {
    let written = write(&design(
        "",
        &["u INV"],
        &[
            &pin("a", "n", "INPUT"),
            &pin("y1", "m", "OUTPUT"),
            &pin("y2", "m", "OUTPUT"),
            &pin("thru_in", "thru_in", "INPUT"),
            &pin("thru_out", "thru_in", "OUTPUT"),
        ],
        &["n ( PIN a ) ( u A )", "m ( u Y ) ( PIN y1 ) ( PIN y2 )"],
    ));
    for line in [
        "  wire n;",
        "  wire m;",
        "  assign n = a;",
        "  assign y1 = m;",
        "  assign y2 = m;",
        "  assign thru_out = thru_in;",
    ] {
        has(&written, line);
    }
    assert_eq!((written.report.wires, written.report.assigns), (2, 4));
    assert_eq!(written.report.diagnostics, []);
}

#[test]
fn an_inout_port_names_its_net_and_shorted_inputs_are_reported() {
    let written = write(&design(
        "",
        &["u INV"],
        &[
            // The output has the net's name; the inout still names the net.
            &pin("n", "n", "OUTPUT"),
            &pin("io", "n", "INOUT"),
            &pin("p", "p", "INPUT"),
            &pin("q", "p", "INPUT"),
            &pin("f", "f", "FEEDTHRU"),
            "h + NET h",
        ],
        &["n ( u A ) ( PIN io )"],
    ));
    has(&written, "  INV u (.A(io));");
    has(&written, "  assign n = io;");
    has(&written, "  assign p = q;");
    has(&written, "  inout f;");
    has(&written, "  inout h;");
    assert_eq!(
        codes(&written),
        ["feedthru_as_inout", "direction_missing", "inputs_shorted"]
    );
}

#[test]
fn two_inout_ports_on_one_net_are_refused() {
    for direction in ["INOUT", "FEEDTHRU"] {
        let pins = [pin("f", "f", direction), pin("g", "f", direction)];
        let error = refused(&design("", &[], &[&pins[0], &pins[1]], &[]));
        assert_eq!(
            error.to_string(),
            "net f joins the inout ports f and g, which assign cannot"
        );
    }
}

#[test]
fn a_cell_bus_is_concatenated_in_its_declared_order() {
    let design = design(
        "",
        &["u BUS2"],
        &[&pin("a", "a", "INPUT"), &pin("b", "b", "INPUT")],
        &["a ( PIN a ) ( u D[0] )", "b ( PIN b ) ( u D[1] )"],
    );
    let run = |cells: &CellBuses| netlist(&design, &library(), cells, &Options::default());
    has(&run(&buses(1, 0)).unwrap(), "  BUS2 u (.D({b, a}));");
    has(&run(&buses(0, 1)).unwrap(), "  BUS2 u (.D({a, b}));");
    // No range, another range, and two that disagree establish no order.
    let mut disagreeing = buses(0, 1);
    disagreeing
        .add_liberty(
            "library (M) { type (T) { bit_from : 1; bit_to : 0; }\n\
             cell (BUS2) { bus (D) { bus_type : T; } } }\n",
        )
        .unwrap();
    for cells in [CellBuses::default(), buses(2, 1), disagreeing] {
        assert_eq!(
            run(&cells).unwrap_err().to_string(),
            "component u needs the Liberty range of the bus D of BUS2"
        );
    }
}

#[test]
fn inputs_shorted_on_a_net_that_no_input_names_are_reported() {
    // A wire, and an output port, name the net of two input ports.
    let written = write(&design(
        "",
        &[],
        &[
            &pin("a", "n", "INPUT"),
            &pin("b", "n", "INPUT"),
            &pin("m", "m", "OUTPUT"),
            &pin("c", "m", "INPUT"),
            &pin("d", "m", "INPUT"),
        ],
        &[],
    ));
    for line in [
        "  assign n = a;",
        "  assign n = b;",
        "  assign m = c;",
        "  assign m = d;",
    ] {
        has(&written, line);
    }
    assert_eq!(codes(&written), ["inputs_shorted"; 2]);
}

#[test]
fn a_wire_whose_name_is_taken_is_renamed_and_reported() {
    // A top-level pin moved off the net of its name, as repair does, and an
    // instance with the name of a net.
    let written = write(&design(
        "",
        &["u INV", "v INV"],
        &[&pin("a", "a", "INPUT"), &pin("y", "y_rep", "OUTPUT")],
        &[
            "a ( PIN a ) ( u A )",
            "y ( u Y ) ( v A )",
            "y_rep ( v Y ) ( PIN y )",
            "v",
        ],
    ));
    has(&written, "  wire y$1;");
    has(&written, "  wire v$1;");
    has(&written, "  assign y = y_rep;");
    has(&written, "  INV v (.A(y$1), .Y(y_rep));");
    assert_eq!(codes(&written), ["net_renamed", "net_renamed"]);
}

#[test]
fn a_wildcard_connects_every_cell_that_declares_the_pin() {
    let written = write(&design(
        "",
        &["u INV", "v INV", "b BUS2"],
        &[&pin("a", "a", "INPUT")],
        &["a ( PIN a ) ( * A )", "none ( * NOPE )"],
    ));
    has(&written, "  INV u (.A(a));");
    has(&written, "  INV v (.A(a));");
    has(&written, "  BUS2 b ();");
    assert_eq!(codes(&written), ["wildcard_matches_nothing"]);
}

/// Two logic cells, a filler and a tap from the fill stages, a filler the
/// netlist itself instantiated, and supply nets in both sections.
fn supplied() -> Design {
    let text = std::fs::read_to_string(format!("{DIR}/supplied.def")).unwrap();
    def::parse(&text).unwrap()
}

#[test]
fn physical_cells_and_supplies_are_left_out_unless_asked_for() {
    let run = |include_physical, include_pg| {
        let options = Options {
            include_physical,
            include_pg,
        };
        netlist(&supplied(), &library(), &CellBuses::default(), &options).unwrap()
    };
    let logic = run(false, false);
    assert_eq!(
        logic.verilog,
        "module top (\n  a,\n  y,\n  tie\n);\n  input a;\n  output y;\n  inout tie;\n  \
         wire n;\n  INV u (.A(a), .Y(n));\n  INV v (.A(n), .Y(y));\n  INV t (.A(tie));\n  \
         FILL own ();\n  BARE bare ();\nendmodule\n"
    );
    assert_eq!(logic.report.skipped_physical, 3);
    assert_eq!(logic.report.instances, 5);

    let physical = run(true, false);
    for line in ["  FILL f0 ();", "  TAP t0 ();", "  BARE b0 ();"] {
        has(&physical, line);
    }
    assert_eq!(physical.report.skipped_physical, 0);
    assert!(!physical.verilog.contains("VPWR"));

    let supplies = run(false, true);
    has(&supplies, "  inout vdd;");
    has(&supplies, "  inout vss;");
    has(&supplies, "  INV u (.A(a), .Y(n), .VPWR(vdd), .VGND(vss));");
    has(&supplies, "  FILL own (.VPWR(vdd), .VGND(vss));");
    assert!(!supplies.verilog.contains("f0"));

    let full = run(true, true);
    has(&full, "  FILL f0 (.VPWR(vdd), .VGND(vss));");
    has(&full, "  TAP t0 (.VPWR(vdd), .VGND(vss));");
}

#[test]
fn a_design_that_cannot_be_written_is_refused() {
    let none: &[&str] = &[];
    let a = pin("a", "a", "INPUT");
    for (design, error) in [
        (
            design("", &["u NOPE"], none, none),
            "component u needs exactly one LEF macro NOPE",
        ),
        (
            design("", &["a INV"], &[&a], none),
            "two ports or instances would be named a",
        ),
        (
            design("", &["u INV", "u INV"], none, none),
            "two ports or instances would be named u",
        ),
        (design("", none, &[&a, &a], none), "PINS declares a twice"),
        (
            design("", none, &[&a], &["a ( u A )"]),
            "net a names the unknown component u",
        ),
        (
            design("", &["u INV"], none, &["n ( u Q )"]),
            "the macro of u has no pin Q",
        ),
        (
            design("", none, none, &["n ( PIN q )"]),
            "net n names the unknown top-level pin q",
        ),
        (
            design("", none, &[&a], &["n ( PIN a )"]),
            "PIN a is on both net a and net n",
        ),
        (
            design("", &["u INV"], none, &["n ( u A )", "m ( u A )"]),
            "u A is on both net n and net m",
        ),
    ] {
        assert_eq!(refused(&design).to_string(), error);
    }
    let mut spaced = design("", &["u INV"], none, none);
    spaced.components[0].name = "u 0".into();
    assert!(matches!(
        refused(&spaced),
        VerilogError::UnwritableName { .. }
    ));
}

#[test]
fn a_long_diagnostic_list_is_truncated_and_the_output_repeats() {
    let count = MAX_DIAGNOSTICS + 5;
    let pins: Vec<String> = (0..count).map(|i| format!("p{i} + NET p{i}")).collect();
    let pins: Vec<&str> = pins.iter().map(String::as_str).collect();
    let design = design("", &[], &pins, &[]);
    let written = write(&design);
    assert_eq!(written.report.diagnostics.len(), MAX_DIAGNOSTICS);
    assert_eq!(written.report.omitted, 5);
    let json = written.report.to_json();
    assert!(json.starts_with(r#"{"schema":"ariadne-pnr/verilog/1","design":"top","#));
    assert!(json.contains(&format!(
        r#""diagnostics":{{"total":{count},"returned":{MAX_DIAGNOSTICS},"omitted":5,"truncated":true,"#
    )));
    let again = write(&design);
    assert_eq!(again, written);
    assert_eq!(again.report.to_json(), json);
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ariadne-verilog-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn the_command_writes_both_outputs_and_keeps_its_exit_statuses() {
    let dir = scratch("cli");
    let lef = format!("{DIR}/cells.lef");
    let source = format!("{DIR}/supplied.def");
    let out = dir.join("out.v");
    let report = dir.join("report.json");
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_ariadne-verilog"))
            .args(args)
            .output()
            .unwrap()
    };
    let (out_text, report_text) = (out.to_str().unwrap(), report.to_str().unwrap());
    let good = ["--lef", &lef, "--def", &source, "--verilog-out", out_text];

    let done = run(&[&good[..], &["--output", report_text]].concat());
    assert_eq!(done.status.code(), Some(0), "{done:?}");
    assert!(done.stdout.is_empty());
    let cells = CellBuses::default();
    let expected = netlist(&supplied(), &library(), &cells, &Options::default()).unwrap();
    assert_eq!(std::fs::read_to_string(&out).unwrap(), expected.verilog);
    let json = format!("{}\n", expected.report.to_json());
    assert_eq!(std::fs::read_to_string(&report).unwrap(), json);

    // To standard output, with both options, twice with the same bytes.
    let flags = [&good[..], &["--include-physical", "--include-pg"]].concat();
    let first = run(&flags);
    let text = std::fs::read(&out).unwrap();
    let second = run(&flags);
    assert_eq!(first.stdout, second.stdout);
    assert_eq!(std::fs::read(&out).unwrap(), text);
    assert!(String::from_utf8_lossy(&first.stdout).contains(r#""include_pg":true"#));

    std::fs::remove_file(&out).unwrap();
    std::fs::remove_file(&report).unwrap();
    let bad = dir.join("bad.def");
    std::fs::write(&bad, "VERSION 5.8 ;\nDESIGN top ;\n").unwrap();
    let unknown = dir.join("unknown.def");
    std::fs::write(
        &unknown,
        "VERSION 5.8 ;\nDESIGN top ;\nNETS 1 ;\n- n ( u A ) ;\nEND NETS\nEND DESIGN\n",
    )
    .unwrap();
    for input in [&bad, &unknown, &dir.join("absent.def")] {
        let done = run(&[
            "--lef",
            &lef,
            "--def",
            input.to_str().unwrap(),
            "--verilog-out",
            out_text,
            "--output",
            report_text,
        ]);
        assert_eq!(done.status.code(), Some(1), "{done:?}");
        assert!(!out.exists() && !report.exists());
    }
    for usage in [
        &["--lef", &lef, "--def", &source][..],
        &["--def-out", out_text],
        &[&good[..], &["--output", out_text]].concat(),
    ] {
        assert_eq!(run(usage).status.code(), Some(2), "{usage:?}");
        assert!(!out.exists());
    }
    let missing = dir.join("absent/report.json");
    let done = run(&[&good[..], &["--output", missing.to_str().unwrap()]].concat());
    assert_eq!(done.status.code(), Some(3), "{done:?}");
    assert!(!out.exists());
}
