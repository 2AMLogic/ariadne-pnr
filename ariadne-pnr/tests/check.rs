//! The checker on the `tests/fixtures/check` fixture: a clean submission, a
//! seeded fault per gate, and every way a run has too little to judge.
//! Tests that name [`with_tools`] need `yosys` and `klt` on `PATH`; without
//! them they print `SKIPPED` and return, which is not evidence of a verdict.
use ariadne_pnr::check::{self, Gate, Report, Request, Status};
use std::path::{Path, PathBuf};
use std::process::Command;

const FIXTURE: &str = "tests/fixtures/check";
const FILES: [&str; 9] = [
    "cells.lib",
    "technology.lef",
    "cells.lef",
    "bus.lib",
    "bus.lef",
    "floorplan.def",
    "output.def",
    "input.v",
    "output.v",
];

fn with_tools() -> bool {
    let present = |(tool, flag): (&str, &str)| {
        Command::new(tool)
            .arg(flag)
            .output()
            .is_ok_and(|output| output.status.success())
    };
    let ready = [("yosys", "-V"), ("klt", "--version")]
        .into_iter()
        .all(present);
    if !ready {
        eprintln!("SKIPPED: this test needs yosys and klt on PATH and they are not installed");
    }
    ready
}

/// A copy of the fixture in a fresh temporary directory.
fn fixture(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("ariadne-check-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a temporary directory");
    for file in FILES {
        std::fs::copy(format!("{FIXTURE}/{file}"), dir.join(file)).expect("the fixture copies");
    }
    dir
}

/// The fixture's request, with `tools` appended as its `tools` object.
fn request(dir: &Path, tools: &str, max_findings: &str) -> Request {
    request_from(
        dir,
        r#"["technology.lef", "cells.lef"]"#,
        r#"["cells.lib"]"#,
        tools,
        max_findings,
    )
}

/// A request of the fixture's files with these `lef` and `liberty` lists.
fn request_from(dir: &Path, lef: &str, liberty: &str, tools: &str, max_findings: &str) -> Request {
    let text = format!(
        r#"{{ "schema": "ariadne-pnr/check-request/1", "top": "chip",
             "inputs": {{ "netlist": "input.v", "def": "floorplan.def",
                         "lef": {lef}, "liberty": {liberty} }},
             "submission": {{ "def": "output.def", "netlist": "output.v" }}
             {tools} {max_findings} }}"#
    );
    check::parse_request(&text, dir).expect("the request reads")
}

/// Rewrites `file` in `dir` with each `from` replaced by `to`.
fn edit(dir: &Path, file: &str, from: &str, to: &str) {
    let path = dir.join(file);
    let text = std::fs::read_to_string(&path).expect("the fixture file");
    assert!(text.contains(from), "{file} does not contain {from:?}");
    std::fs::write(&path, text.replace(from, to)).expect("the fixture file writes");
}

/// Both buses of the fixture, renumbered from `[1:0]` to `[left:right]` in
/// the netlists and in both DEFs. Bit `i` of a bus is then `right + i`, or
/// `right - i` when the range ascends.
fn renumber(dir: &Path, left: usize, right: usize) {
    let number = |bit: usize| {
        if left < right {
            right - bit
        } else {
            right + bit
        }
    };
    for file in ["input.v", "output.v", "floorplan.def", "output.def"] {
        let path = dir.join(file);
        let mut text = std::fs::read_to_string(&path).expect("the fixture file");
        // Through a placeholder, so that a bit moved to another bit's
        // index is not moved twice.
        for bus in ["d", "q"] {
            for bit in 0..2 {
                let from = format!("{bus}[{bit}]");
                assert!(text.contains(&from), "{file} has no {from}");
                text = text.replace(&from, &format!("{bus}<{bit}>"));
            }
        }
        for bus in ["d", "q"] {
            for bit in 0..2 {
                text = text.replace(&format!("{bus}<{bit}>"), &format!("{bus}[{}]", number(bit)));
            }
        }
        std::fs::write(&path, text).expect("the fixture writes");
    }
    for file in ["input.v", "output.v"] {
        edit(dir, file, "[1:0]", &format!("[{left}:{right}]"));
    }
}

/// The submitted buffer replaced by `LC_BUSAND_1` of `bus.lib`, whose input
/// is the bus `A[4:3]`: the netlist ties both bits to `n1` and the DEF names
/// the pins `names`. The request returns with the cell's two files read
/// beside the cells.
fn bus_cell(dir: &Path, names: [&str; 2]) -> Request {
    edit(
        dir,
        "output.v",
        "LC_BUF_1 u_buf0 (.A(n1), .Y(n2));",
        "LC_BUSAND_1 u_bus0 (.A({n1, n1}), .Y(n2));",
    );
    edit(dir, "output.def", "u_buf0 LC_BUF_1", "u_bus0 LC_BUSAND_1");
    edit(
        dir,
        "output.def",
        "- n_4 ( u_dff1 Q ) ( u_buf0 A ) ;",
        &format!(
            "- n_4 ( u_dff1 Q ) ( u_bus0 {} ) ( u_bus0 {} ) ;",
            names[0], names[1]
        ),
    );
    edit(
        dir,
        "output.def",
        "- n_5 ( u_buf0 Y ) ( u_inv2 A ) ;",
        "- n_5 ( u_bus0 Y ) ( u_inv2 A ) ;",
    );
    request_from(
        dir,
        r#"["technology.lef", "cells.lef", "bus.lef"]"#,
        r#"["cells.lib", "bus.lib"]"#,
        "",
        "",
    )
}

fn gate<'a>(report: &'a Report, name: &str) -> &'a Gate {
    report
        .gates
        .iter()
        .find(|gate| gate.name == name)
        .expect("the gate")
}

/// Every finding of a gate, as `(status, code, subject)`.
fn findings(gate: &Gate) -> Vec<(Status, &'static str, &str)> {
    gate.checks
        .iter()
        .flat_map(|check| {
            check
                .findings
                .iter()
                .map(move |finding| (finding.status, finding.code, finding.subject.as_str()))
        })
        .collect()
}

fn has(gate: &Gate, status: Status, code: &str, subject: &str) -> bool {
    findings(gate).contains(&(status, code, subject))
}

fn codes(gate: &Gate, status: Status, code: &str) -> usize {
    findings(gate)
        .iter()
        .filter(|found| found.0 == status && found.1 == code)
        .count()
}

/// `document` with one more member.
fn with(document: &str, member: &str) -> String {
    let body = document
        .trim_end()
        .strip_suffix('}')
        .expect("the document ends in }}");
    format!("{body}, {member}}}")
}

#[test]
fn request_is_validated() {
    let dir = Path::new(".");
    let full = std::fs::read_to_string(format!("{FIXTURE}/request.json")).expect("the request");
    let parsed = check::parse_request(&full, Path::new("/base")).expect("the request reads");
    assert_eq!(parsed.files.len(), 7);
    assert_eq!(parsed.files[0].role, "input_netlist");
    assert_eq!(parsed.files[0].path, PathBuf::from("/base/input.v"));
    assert_eq!(parsed.files[0].name, "input.v");
    assert_eq!(
        (
            parsed.equiv_timeout_s,
            parsed.induction_depth,
            parsed.max_findings
        ),
        (600, 4, 100)
    );
    for (text, complaint) in [
        (full.replace("check-request/1", "check-request/2"), "schema"),
        (full.replace("\"top\": \"chip\"", "\"top\": 1"), "top"),
        (
            full.replace("\"top\": \"chip\",", "\"top\": \"chip\", \"extra\": 1,"),
            "unknown key",
        ),
        (
            full.replace("\"liberty\": [\"cells.lib\"]", "\"liberty\": []"),
            "at least one file",
        ),
        (
            full.replace("\"def\": \"floorplan.def\"", "\"def\": \"\""),
            "must name a file",
        ),
        (format!("{full}\n{{}}"), "not JSON"),
        (with(&full, "\"max_findings\": 0"), "max_findings"),
        (with(&full, "\"max_findings\": 1001"), "max_findings"),
        (with(&full, "\"equiv\": {\"timeout_s\": 0}"), "timeout_s"),
        (
            with(&full, "\"equiv\": {\"induction_depth\": -1}"),
            "induction_depth",
        ),
        (
            with(&full, "\"tools\": {\"klt\": {\"versoin\": \"x\"}}"),
            "unknown key",
        ),
        (
            with(&full, "\"tools\": {\"klt\": {\"binary\": 1}}"),
            "binary must be a string",
        ),
    ] {
        let error = check::parse_request(&text, dir).expect_err(complaint);
        assert!(error.contains(complaint), "{error}");
    }
}

#[test]
fn reserved_entries_stay_unverified_and_bound_the_verdict() {
    let dir = fixture("reserved");
    let report = check::run(&request(
        &dir,
        r#", "tools": {"yosys": {"binary": "ariadne-no-yosys"}, "klt": {"binary": "ariadne-no-klt"}} "#,
        "",
    ));
    assert_eq!(report.verdict(), Status::Unverified);
    let names: Vec<_> = report.gates.iter().map(|gate| gate.name).collect();
    assert_eq!(
        names,
        [
            "inputs_unchanged",
            "def_netlist_agree",
            "equivalence",
            "placement_legal",
            "nets_routed",
            "power_connected",
            "drc_clean"
        ]
    );
    for name in &names[3..] {
        assert_eq!(gate(&report, name).status(), Status::Unverified);
        assert!(has(
            gate(&report, name),
            Status::Unverified,
            "not_implemented",
            name
        ));
    }
    for name in &names[..3] {
        assert_eq!(gate(&report, name).status(), Status::Unverified, "{name}");
        assert!(
            codes(gate(&report, name), Status::Unverified, "tool_missing") > 0,
            "{name}"
        );
        assert_eq!(codes(gate(&report, name), Status::Fail, "tool_missing"), 0);
    }
    assert_eq!(report.metrics.len(), 9);
    for metric in &report.metrics {
        // Area and wirelength need the DEF and LEF only; the rest need a
        // `klt sta` run the request does not ask for.
        if matches!(metric.name, "cell_area_um2" | "routed_wirelength_um") {
            assert!(metric.is_measured(), "{}", metric.name);
        } else {
            assert!(
                !metric.is_measured() && metric.value.is_none(),
                "{}",
                metric.name
            );
        }
    }
    assert_eq!(report.tools["yosys"].version, None);
    assert_eq!(report.files.len(), 7);
    assert!(report.files.iter().all(|file| file.sha256.is_some()));
    assert_eq!(report.files[0].role, "liberty");
    assert!(report.to_json().contains(r#""verdict":"unverified""#));
}

#[test]
fn a_missing_input_is_unverified_never_a_pass() {
    let dir = fixture("missing-input");
    // No Yosys, whatever the host has: the netlist checks stop before they
    // reach the DEF, so `die` and `fixed_instances` report the missing file.
    let text = std::fs::read_to_string(format!("{FIXTURE}/request.json"))
        .expect("the request")
        .replace("floorplan.def", "absent.def");
    let text = with(
        &text,
        r#""tools": {"yosys": {"binary": "ariadne-no-yosys"}}"#,
    );
    let report = check::run(&check::parse_request(&text, &dir).expect("the request reads"));
    let inputs = gate(&report, "inputs_unchanged");
    assert_eq!(inputs.status(), Status::Unverified);
    assert_eq!(codes(inputs, Status::Unverified, "input_unreadable"), 2);
    assert_eq!(codes(inputs, Status::Fail, "input_unreadable"), 0);
    assert!(report
        .files
        .iter()
        .any(|file| file.path.ends_with("absent.def") && file.sha256.is_none()));
}

/// A tool that fails and names the files it was given, as Yosys does on a
/// netlist it cannot read.
#[cfg(unix)]
#[test]
fn a_tool_failure_puts_no_host_path_in_the_report() {
    let script = Path::new(FIXTURE)
        .canonicalize()
        .expect("the fixtures")
        .join("failing-yosys.sh");
    let tools = format!(
        r#", "tools": {{"yosys": {{"binary": "{}"}}, "klt": {{"binary": "ariadne-no-klt"}}}} "#,
        script.display()
    );
    let [first, second] = ["paths", "paths-in-a-longer-directory-name"].map(|name| {
        let dir = fixture(name);
        let report = check::run(&request(&dir, &tools, ""));
        let agree = gate(&report, "def_netlist_agree");
        assert!(codes(agree, Status::Unverified, "tool_failed") > 0);
        let json = report.to_json();
        assert!(json.contains("input.v:1: ERROR"), "{json}");
        assert!(!json.contains(&dir.display().to_string()), "{json}");
        assert!(!json.contains("ariadne-check-"), "{json}");
        json
    });
    assert_eq!(first, second);
}

#[test]
fn a_pinned_version_that_differs_is_unverified() {
    if !with_tools() {
        return;
    }
    let dir = fixture("pin");
    let report = check::run(&request(
        &dir,
        r#", "tools": {"yosys": {"version": "Yosys 0.0"}, "klt": {"version": "klt 0.0"}} "#,
        "",
    ));
    assert_eq!(report.verdict(), Status::Unverified);
    for name in ["inputs_unchanged", "def_netlist_agree", "equivalence"] {
        assert_eq!(gate(&report, name).status(), Status::Unverified, "{name}");
        assert!(
            codes(
                gate(&report, name),
                Status::Unverified,
                "tool_version_mismatch"
            ) > 0,
            "{name}"
        );
    }
    let klt = &report.tools["klt"];
    assert!(klt
        .version
        .as_deref()
        .is_some_and(|version| !version.starts_with(klt.pin.as_deref().unwrap_or(""))));
}

/// A pinned version that differs, in prose: the stand-ins answer their
/// version flag and refuse all else, so no real tool is needed.
#[test]
fn a_version_mismatch_is_reported_in_prose() {
    let scripts = Path::new(FIXTURE)
        .canonicalize()
        .expect("the fixtures")
        .display()
        .to_string();
    let tools = format!(
        r#", "tools": {{"yosys": {{"binary": "{scripts}/failing-yosys.sh", "version": "Yosys 9"}}, "klt": {{"binary": "{scripts}/sta-klt.sh", "version": "klt 9"}}}} "#
    );
    let dir = fixture("pin-prose");
    let report = check::run(&request(&dir, &tools, ""));
    let mismatches = |name: &str| -> Vec<&str> {
        gate(&report, name)
            .checks
            .iter()
            .flat_map(|check| &check.findings)
            .filter(|finding| finding.code == "tool_version_mismatch")
            .map(|finding| finding.message.as_str())
            .collect()
    };
    let yosys = "yosys reports \"Yosys 0.0 (stand-in)\" and the request pins \"Yosys 9\"";
    let klt = "klt reports \"klt 0.0 (stand-in)\" and the request pins \"klt 9\"";
    for name in ["inputs_unchanged", "def_netlist_agree"] {
        let messages = mismatches(name);
        assert!(!messages.is_empty(), "{name}");
        assert!(
            messages.iter().all(|message| *message == yosys),
            "{messages:?}"
        );
    }
    assert_eq!(mismatches("equivalence"), [klt]);
    let json = report.to_json();
    assert!(!json.contains("Some("), "{json}");
}

#[test]
fn a_clean_submission_passes_every_implemented_gate() {
    if !with_tools() {
        return;
    }
    let dir = fixture("clean");
    let report = check::run(&request(&dir, "", ""));
    for name in ["inputs_unchanged", "def_netlist_agree", "equivalence"] {
        assert_eq!(
            gate(&report, name).status(),
            Status::Pass,
            "{name}: {:?}",
            gate(&report, name).checks
        );
    }
    assert_eq!(
        report.verdict(),
        Status::Unverified,
        "reserved gates keep the verdict from passing"
    );
    let cells = &gate(&report, "inputs_unchanged").checks[3];
    assert_eq!(
        cells.counts,
        [("sequential", 2), ("resized", 1)],
        "a resized flip-flop is not a fault"
    );
    assert_eq!(
        gate(&report, "def_netlist_agree").checks[0].counts,
        [("compared", 5), ("physical_only", 2)]
    );
    assert!(report.tools["yosys"]
        .version
        .as_deref()
        .is_some_and(|version| version.starts_with("Yosys ")));
    assert!(report.tools["klt"]
        .version
        .as_deref()
        .is_some_and(|version| version.starts_with("klt ")));
}

#[test]
fn two_runs_give_byte_identical_reports() {
    if !with_tools() {
        return;
    }
    let dir = fixture("twice");
    let first = check::run(&request(&dir, "", "")).to_json();
    let second = check::run(&request(&dir, "", "")).to_json();
    assert_eq!(first, second);
    assert!(
        !first.contains(&dir.display().to_string()),
        "no host path in the report"
    );
}

#[test]
fn a_removed_flip_flop_fails_inputs_unchanged() {
    if !with_tools() {
        return;
    }
    let dir = fixture("no-flop");
    edit(
        &dir,
        "output.v",
        "  LC_DFF_2 u_dff1 (.D(d[1]), .CLK(clk), .Q(n1));\n",
        "",
    );
    edit(
        &dir,
        "output.def",
        "    - u_dff1 LC_DFF_2 + PLACED ( 5000 2000 ) N ;\n",
        "",
    );
    edit(&dir, "output.def", "COMPONENTS 7 ;", "COMPONENTS 6 ;");
    edit(
        &dir,
        "output.def",
        "( u_dff0 CLK ) ( u_dff1 CLK )",
        "( u_dff0 CLK )",
    );
    edit(
        &dir,
        "output.def",
        "- n_3 ( PIN d[1] ) ( u_dff1 D ) ;",
        "- n_3 ( PIN d[1] ) ;",
    );
    edit(
        &dir,
        "output.def",
        "- n_4 ( u_dff1 Q ) ( u_buf0 A ) ;",
        "- n_4 ( u_buf0 A ) ;",
    );
    let report = check::run(&request(&dir, "", ""));
    let inputs = gate(&report, "inputs_unchanged");
    assert_eq!(inputs.status(), Status::Fail);
    assert!(has(
        inputs,
        Status::Fail,
        "sequential_instance_removed",
        "u_dff1"
    ));
    assert_eq!(
        gate(&report, "def_netlist_agree").status(),
        Status::Pass,
        "the DEF and the netlist agree with each other"
    );
    assert_ne!(report.verdict(), Status::Pass);
}

#[test]
fn a_moved_port_fails_inputs_unchanged() {
    if !with_tools() {
        return;
    }
    let dir = fixture("moved-port");
    edit(
        &dir,
        "output.def",
        "+ PLACED ( 2500 8000 ) FS",
        "+ PLACED ( 3500 8000 ) FS",
    );
    let report = check::run(&request(&dir, "", ""));
    let inputs = gate(&report, "inputs_unchanged");
    assert_eq!(inputs.status(), Status::Fail);
    assert!(has(inputs, Status::Fail, "port_moved", "q[1]"));
    assert_eq!(
        gate(&report, "equivalence").status(),
        Status::Pass,
        "a moved port changes no logic"
    );
}

#[test]
fn a_retyped_flip_flop_fails_inputs_unchanged() {
    if !with_tools() {
        return;
    }
    let dir = fixture("retyped");
    edit(&dir, "output.v", "LC_DFF_2 u_dff1", "LC_DFFR_1 u_dff1");
    let report = check::run(&request(&dir, "", ""));
    let inputs = gate(&report, "inputs_unchanged");
    assert_eq!(inputs.status(), Status::Fail);
    assert!(has(
        inputs,
        Status::Fail,
        "sequential_instance_retyped",
        "u_dff1"
    ));
}

#[test]
fn a_changed_logic_function_fails_equivalence() {
    if !with_tools() {
        return;
    }
    let dir = fixture("logic");
    edit(&dir, "output.v", "LC_INV_2 u_inv0", "LC_BUF_1 u_inv0");
    edit(&dir, "output.def", "u_inv0 LC_INV_2", "u_inv0 LC_BUF_1");
    let report = check::run(&request(&dir, "", ""));
    let equivalence = gate(&report, "equivalence");
    assert_eq!(
        equivalence.status(),
        Status::Fail,
        "{:?}",
        equivalence.checks
    );
    assert!(has(equivalence, Status::Fail, "not_equivalent", "top"));
    assert_eq!(gate(&report, "inputs_unchanged").status(), Status::Pass);
    assert_eq!(gate(&report, "def_netlist_agree").status(), Status::Pass);
    assert_eq!(report.verdict(), Status::Fail);
}

#[test]
fn a_def_that_disagrees_with_the_netlist_fails_agreement() {
    if !with_tools() {
        return;
    }
    let dir = fixture("wiring");
    edit(
        &dir,
        "output.def",
        "- n_5 ( u_buf0 Y ) ( u_inv2 A ) ;",
        "- n_5 ( u_buf0 Y ) ( u_inv0 A ) ;",
    );
    let report = check::run(&request(&dir, "", ""));
    let agree = gate(&report, "def_netlist_agree");
    assert_eq!(agree.status(), Status::Fail);
    assert_eq!(codes(agree, Status::Fail, "net_missing_from_netlist"), 1);
    assert_eq!(codes(agree, Status::Fail, "net_missing_from_def"), 1);
    assert_eq!(
        gate(&report, "equivalence").status(),
        Status::Pass,
        "the netlist alone is unchanged"
    );

    let dir = fixture("model");
    edit(&dir, "output.def", "u_inv2 LC_INV_1", "u_inv2 LC_BUF_1");
    let report = check::run(&request(&dir, "", ""));
    let agree = gate(&report, "def_netlist_agree");
    assert_eq!(agree.status(), Status::Fail);
    assert!(has(agree, Status::Fail, "instance_model_differs", "u_inv2"));
}

#[test]
fn a_bus_not_numbered_from_zero_agrees_with_the_def() {
    if !with_tools() {
        return;
    }
    for [left, right] in [[2, 1], [1, 2]] {
        let dir = fixture(&format!("bus-{left}-{right}"));
        renumber(&dir, left, right);
        let report = check::run(&request(&dir, "", ""));
        for name in ["inputs_unchanged", "def_netlist_agree", "equivalence"] {
            let found = gate(&report, name);
            assert_eq!(
                found.status(),
                Status::Pass,
                "[{left}:{right}] {name}: {:?}",
                found.checks
            );
        }
    }
}

#[test]
fn a_miswired_bit_of_a_renumbered_bus_fails_agreement() {
    if !with_tools() {
        return;
    }
    let dir = fixture("bus-miswired");
    renumber(&dir, 2, 1);
    edit(
        &dir,
        "output.def",
        "- n_3 ( PIN d[2] ) ( u_dff1 D ) ;",
        "- n_3 ( PIN d[1] ) ( u_dff1 D ) ;",
    );
    let report = check::run(&request(&dir, "", ""));
    let agree = gate(&report, "def_netlist_agree");
    assert_eq!(agree.status(), Status::Fail);
    assert_eq!(codes(agree, Status::Fail, "net_missing_from_netlist"), 1);
    assert_eq!(codes(agree, Status::Fail, "net_missing_from_def"), 1);
    assert!(has(agree, Status::Fail, "net_missing_from_netlist", "n_3"));
    assert!(has(agree, Status::Fail, "net_missing_from_def", "PIN d[2]"));
    assert_eq!(
        gate(&report, "equivalence").status(),
        Status::Pass,
        "the netlist alone is unchanged"
    );
}

#[test]
fn a_one_bit_port_declared_as_a_range_agrees_with_the_def() {
    if !with_tools() {
        return;
    }
    let dir = fixture("one-bit-range");
    for file in ["input.v", "output.v"] {
        edit(&dir, file, "input clk;", "input [3:3] clk;");
    }
    edit(
        &dir,
        "floorplan.def",
        "- clk + NET clk",
        "- clk[3] + NET clk",
    );
    edit(&dir, "output.def", "- clk + NET clk", "- clk[3] + NET clk");
    edit(&dir, "output.def", "( PIN clk )", "( PIN clk[3] )");
    let report = check::run(&request(&dir, "", ""));
    for name in ["inputs_unchanged", "def_netlist_agree", "equivalence"] {
        let found = gate(&report, name);
        assert_eq!(found.status(), Status::Pass, "{name}: {:?}", found.checks);
    }
}

/// `klt equiv` proves nothing for a cell with a bus pin, so `equivalence`
/// is not judged here.
#[test]
fn a_bus_pin_on_an_instance_keeps_the_indices_it_declares() {
    if !with_tools() {
        return;
    }
    let report = check::run(&bus_cell(&fixture("bus-pin"), ["A[4]", "A[3]"]));
    let agree = gate(&report, "def_netlist_agree");
    assert_eq!(agree.status(), Status::Pass, "{:?}", agree.checks);
    assert_eq!(gate(&report, "inputs_unchanged").status(), Status::Pass);

    let report = check::run(&bus_cell(&fixture("bus-pin-from-zero"), ["A[1]", "A[0]"]));
    let agree = gate(&report, "def_netlist_agree");
    assert_eq!(agree.status(), Status::Fail);
    assert!(has(agree, Status::Fail, "net_missing_from_netlist", "n_4"));
    assert!(has(
        agree,
        Status::Fail,
        "net_missing_from_def",
        "u_bus0 A[3]"
    ));
}

/// `LC_BUSAND_1` with its output a bus too, so that it has no `pin` group: a
/// placed one that the netlist does not instantiate is not physical-only,
/// where the filler and the capacitor are.
#[test]
fn a_placed_bus_only_cell_the_netlist_lacks_fails_agreement() {
    if !with_tools() {
        return;
    }
    let dir = fixture("bus-only");
    edit(
        &dir,
        "bus.lib",
        "pin (Y) { direction : output; function : \"(A[3] A[4])\"; }",
        "bus (Y) { bus_type : LC_BUS2; direction : output; }",
    );
    edit(
        &dir,
        "bus.lef",
        r#"  PIN Y
    DIRECTION OUTPUT ;
    PORT
      LAYER M1 ;
        RECT 0.7 1.0 0.85 1.15 ;
    END
  END Y
"#,
        r#"  PIN Y[3]
    DIRECTION OUTPUT ;
    PORT
      LAYER M1 ;
        RECT 0.55 1.0 0.70 1.15 ;
    END
  END Y[3]
  PIN Y[4]
    DIRECTION OUTPUT ;
    PORT
      LAYER M1 ;
        RECT 0.70 1.0 0.85 1.15 ;
    END
  END Y[4]
"#,
    );
    edit(&dir, "output.def", "COMPONENTS 7 ;", "COMPONENTS 8 ;");
    edit(
        &dir,
        "output.def",
        "    - u_fill0 LC_FILL_1 + PLACED ( 8000 4000 ) N ;\n",
        "    - u_fill0 LC_FILL_1 + PLACED ( 8000 4000 ) N ;\n    - u_busx LC_BUSAND_1 + PLACED ( 9500 6000 ) N ;\n",
    );
    let report = check::run(&request_from(
        &dir,
        r#"["technology.lef", "cells.lef", "bus.lef"]"#,
        r#"["cells.lib", "bus.lib"]"#,
        "",
        "",
    ));
    let agree = gate(&report, "def_netlist_agree");
    assert_eq!(agree.status(), Status::Fail, "{:?}", agree.checks);
    assert!(has(
        agree,
        Status::Fail,
        "component_not_in_netlist",
        "u_busx"
    ));
    assert_eq!(
        agree.checks[0].counts,
        [("compared", 5), ("physical_only", 2)],
        "the filler and the capacitor alone are physical-only"
    );
}

#[test]
fn a_latch_is_unverified_never_a_pass() {
    if !with_tools() {
        return;
    }
    let dir = fixture("latch");
    for file in ["input.v", "output.v"] {
        edit(
            &dir,
            file,
            "LC_DFF_1 u_dff0 (.D(n0), .CLK(clk), .Q(q[0]));",
            "LC_LAT_1 u_dff0 (.D(n0), .EN(clk), .Q(q[0]));",
        );
    }
    edit(&dir, "output.def", "u_dff0 LC_DFF_1", "u_dff0 LC_LAT_1");
    edit(&dir, "output.def", "( u_dff0 CLK )", "( u_dff0 EN )");
    let report = check::run(&request(&dir, "", ""));
    let equivalence = gate(&report, "equivalence");
    assert_eq!(equivalence.status(), Status::Unverified);
    assert!(has(
        equivalence,
        Status::Unverified,
        "unsupported_sequential_cell",
        "klt equiv"
    ));
    assert_eq!(
        gate(&report, "inputs_unchanged").status(),
        Status::Pass,
        "the same latch is kept"
    );
    assert_eq!(report.verdict(), Status::Unverified);
}

/// The fixture's library with every `ff` group an `ff_bank` of one bit.
fn ff_bank(name: &str) -> PathBuf {
    let dir = fixture(name);
    edit(
        &dir,
        "cells.lib",
        "ff (IQ, IQN) {",
        "ff_bank (IQ, IQN, 1) {",
    );
    dir
}

/// The fixture with `u_dff0` a `LC_LAT_1` in both netlists and in the DEF,
/// and every `latch` group of its library a `latch_bank` of one bit.
fn latch_bank(name: &str) -> PathBuf {
    let dir = fixture(name);
    for file in ["input.v", "output.v"] {
        edit(
            &dir,
            file,
            "LC_DFF_1 u_dff0 (.D(n0), .CLK(clk), .Q(q[0]));",
            "LC_LAT_1 u_dff0 (.D(n0), .EN(clk), .Q(q[0]));",
        );
    }
    edit(&dir, "output.def", "u_dff0 LC_DFF_1", "u_dff0 LC_LAT_1");
    edit(&dir, "output.def", "( u_dff0 CLK )", "( u_dff0 EN )");
    edit(
        &dir,
        "cells.lib",
        "latch (IQ, IQN) {",
        "latch_bank (IQ, IQN, 1) {",
    );
    dir
}

/// The request's `tools` member naming the stand-in `klt` of the metrics
/// tests, which answers `--version` and refuses everything else, `equiv`
/// included: `equivalence` comes out `unsupported_sequential_cell` only if
/// `klt equiv` is never asked for.
fn refusing_klt() -> String {
    let script = Path::new(FIXTURE)
        .canonicalize()
        .expect("the fixtures")
        .join("sta-klt.sh");
    format!(
        r#", "tools": {{"klt": {{"binary": "{}"}}}} "#,
        script.display()
    )
}

/// That `sequential_cells` passed on the fixture's two sequential
/// instances, the resize of `u_dff1` included, and that `equivalence`
/// stopped before `klt equiv`.
fn kept_as_banks(report: &Report) {
    let inputs = gate(report, "inputs_unchanged");
    assert_eq!(inputs.status(), Status::Pass, "{:?}", inputs.checks);
    assert_eq!(
        inputs.checks[3].counts,
        [("sequential", 2), ("resized", 1)],
        "both banks are counted and the resize of u_dff1 is not a fault"
    );
    let equivalence = gate(report, "equivalence");
    assert_eq!(equivalence.status(), Status::Unverified);
    assert!(has(
        equivalence,
        Status::Unverified,
        "unsupported_sequential_cell",
        "klt equiv"
    ));
}

/// A flip-flop described by an `ff_bank` group is judged as one described
/// by an `ff` group is.
#[test]
fn an_ff_bank_cell_is_judged_as_sequential() {
    if !with_tools() {
        return;
    }
    let tools = refusing_klt();
    kept_as_banks(&check::run(&request(&ff_bank("ff-bank"), &tools, "")));

    let dir = ff_bank("ff-bank-width");
    edit(
        &dir,
        "cells.lib",
        "area : 6.0;\n    ff_bank (IQ, IQN, 1) {",
        "area : 6.0;\n    ff_bank (IQ, IQN, 2) {",
    );
    let report = check::run(&request(&dir, &tools, ""));
    assert!(has(
        gate(&report, "inputs_unchanged"),
        Status::Fail,
        "sequential_instance_retyped",
        "u_dff1"
    ));

    let dir = ff_bank("ff-bank-retyped");
    edit(&dir, "output.v", "LC_DFF_2 u_dff1", "LC_DFFR_1 u_dff1");
    let report = check::run(&request(&dir, &tools, ""));
    assert!(has(
        gate(&report, "inputs_unchanged"),
        Status::Fail,
        "sequential_instance_retyped",
        "u_dff1"
    ));

    let dir = ff_bank("ff-bank-removed");
    edit(
        &dir,
        "output.v",
        "  LC_DFF_2 u_dff1 (.D(d[1]), .CLK(clk), .Q(n1));\n",
        "",
    );
    let report = check::run(&request(&dir, &tools, ""));
    assert!(has(
        gate(&report, "inputs_unchanged"),
        Status::Fail,
        "sequential_instance_removed",
        "u_dff1"
    ));
}

/// A latch described by a `latch_bank` group is judged as one described by
/// a `latch` group is.
#[test]
fn a_latch_bank_cell_is_judged_as_sequential() {
    if !with_tools() {
        return;
    }
    let tools = refusing_klt();
    kept_as_banks(&check::run(&request(&latch_bank("latch-bank"), &tools, "")));

    // Retyped to a second latch bank, of the inverted function. The DEF
    // still names the first: `sequential_cells` reads neither DEF.
    let dir = latch_bank("latch-bank-retyped");
    edit(
        &dir,
        "cells.lib",
        "  cell (LC_CAP) {",
        "  cell (LC_LAT_X) {
    area : 3.0;
    latch_bank (IQ, IQN, 1) {
      enable : \"EN\";
      data_in : \"!D\";
    }
    pin (EN) { direction : input; }
    pin (D) { direction : input; }
    pin (Q) { direction : output; function : \"IQ\"; }
  }
  cell (LC_CAP) {",
    );
    edit(&dir, "output.v", "LC_LAT_1 u_dff0", "LC_LAT_X u_dff0");
    let report = check::run(&request(&dir, &tools, ""));
    assert!(has(
        gate(&report, "inputs_unchanged"),
        Status::Fail,
        "sequential_instance_retyped",
        "u_dff0"
    ));

    let dir = latch_bank("latch-bank-removed");
    edit(
        &dir,
        "output.v",
        "  LC_LAT_1 u_dff0 (.D(n0), .EN(clk), .Q(q[0]));\n",
        "",
    );
    let report = check::run(&request(&dir, &tools, ""));
    assert!(has(
        gate(&report, "inputs_unchanged"),
        Status::Fail,
        "sequential_instance_removed",
        "u_dff0"
    ));
}

#[test]
fn a_missing_tool_leaves_only_its_gates_unverified() {
    if !with_tools() {
        return;
    }
    let dir = fixture("no-klt");
    let report = check::run(&request(
        &dir,
        r#", "tools": {"klt": {"binary": "ariadne-no-such-klt"}} "#,
        "",
    ));
    assert_eq!(gate(&report, "inputs_unchanged").status(), Status::Pass);
    assert_eq!(gate(&report, "def_netlist_agree").status(), Status::Pass);
    assert_eq!(gate(&report, "equivalence").status(), Status::Unverified);
    assert!(has(
        gate(&report, "equivalence"),
        Status::Unverified,
        "tool_missing",
        "klt equiv"
    ));
}

#[test]
fn findings_are_bounded_and_the_rest_counted() {
    if !with_tools() {
        return;
    }
    let dir = fixture("bounded");
    edit(
        &dir,
        "output.def",
        "- n_5 ( u_buf0 Y ) ( u_inv2 A ) ;",
        "- n_5 ( u_buf0 Y ) ( u_inv0 A ) ;",
    );
    edit(&dir, "output.def", "u_inv2 LC_INV_1", "u_inv2 LC_BUF_1");
    let report = check::run(&request(&dir, "", r#", "max_findings": 1 "#));
    let agree = gate(&report, "def_netlist_agree");
    assert_eq!(agree.status(), Status::Fail);
    assert!(agree.checks.iter().all(|check| check.findings.len() <= 1));
    let omitted: usize = agree.checks.iter().map(|check| check.omitted).sum();
    assert_eq!(
        omitted, 1,
        "the second wiring finding is counted, not listed"
    );
    assert!(agree
        .checks
        .iter()
        .all(|check| check.omitted == 0 || check.findings.len() == 1));
}

#[test]
fn the_command_exit_status_follows_the_verdict() {
    let dir = fixture("command");
    let binary = env!("CARGO_BIN_EXE_ariadne-check");
    let help = Command::new(binary)
        .arg("--help")
        .output()
        .expect("the command runs");
    assert_eq!(help.status.code(), Some(2));
    let absent = Command::new(binary)
        .arg("no-such-request.json")
        .output()
        .expect("the command runs");
    assert_eq!(absent.status.code(), Some(2));
    std::fs::copy(format!("{FIXTURE}/request.json"), dir.join("request.json"))
        .expect("the request copies");
    let output = Command::new(binary)
        .arg(dir.join("request.json"))
        .env("PATH", "/nonexistent")
        .output()
        .expect("the command runs");
    assert_eq!(
        output.status.code(),
        Some(3),
        "no tool on PATH leaves the verdict unverified"
    );
    let stdout = String::from_utf8(output.stdout).expect("the report is UTF-8");
    assert!(
        stdout.contains(r#""schema":"ariadne-pnr/check/1""#)
            && stdout.contains(r#""verdict":"unverified""#)
    );
}

#[cfg(unix)]
#[test]
fn a_missing_scratch_directory_is_reported_in_prose() {
    let dir = fixture("no-scratch");
    let scripts = Path::new(FIXTURE)
        .canonicalize()
        .expect("the fixtures")
        .display()
        .to_string();
    std::fs::write(
        dir.join("request.json"),
        format!(
            r#"{{ "schema": "ariadne-pnr/check-request/1", "top": "chip",
                 "inputs": {{ "netlist": "input.v", "def": "floorplan.def",
                             "lef": ["technology.lef", "cells.lef"], "liberty": ["cells.lib"] }},
                 "submission": {{ "def": "output.def", "netlist": "output.v" }}
                 , "tools": {{"yosys": {{"binary": "{scripts}/failing-yosys.sh"}},
                              "klt": {{"binary": "ariadne-no-klt"}}}} }}"#
        ),
    )
    .expect("the request writes");
    let output = Command::new(env!("CARGO_BIN_EXE_ariadne-check"))
        .arg(dir.join("request.json"))
        .env("TMPDIR", dir.join("no-such-temporary-directory"))
        .output()
        .expect("the command runs");
    assert_eq!(
        output.status.code(),
        Some(3),
        "no scratch directory leaves the verdict unverified"
    );
    let stdout = String::from_utf8(output.stdout).expect("the report is UTF-8");
    for role in ["input_netlist", "submission_netlist"] {
        let finding = format!(
            r#"{{"status":"unverified","code":"tool_failed","subject":"{role}","message":"no scratch directory could be made: No such file or directory (os error 2)"}}"#
        );
        assert!(stdout.contains(&finding), "{stdout}");
    }
    assert!(!stdout.contains("Some("), "{stdout}");
}
