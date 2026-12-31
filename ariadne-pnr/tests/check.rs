//! The checker on the `tests/fixtures/check` fixture: a clean submission, a
//! seeded fault per gate, and every way a run has too little to judge.
//! Tests that name [`with_tools`] need `yosys` and `klt` on `PATH`, those
//! that name [`with_openroad`] need `openroad` too, and those that name
//! [`with_klayout`] a standalone `klayout` application; without them they
//! print `SKIPPED` and return, which is not evidence of a verdict.
use ariadne_pnr::check::{self, Gate, Report, Request, Status};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock, PoisonError};

const FIXTURE: &str = "tests/fixtures/check";
const FILES: [&str; 11] = [
    "cells.lib",
    "technology.lef",
    "cells.lef",
    "bus.lib",
    "bus.lef",
    "floorplan.def",
    "output.def",
    "routed.def",
    "routed_unjoined.def",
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

/// Whether `openroad` answers its version flag, after [`with_tools`].
fn with_openroad() -> bool {
    let ready = with_tools()
        && Command::new("openroad")
            .arg("-version")
            .output()
            .is_ok_and(|output| output.status.success());
    if !ready {
        eprintln!("SKIPPED: this test needs openroad on PATH and it is not installed");
    }
    ready
}

/// Every fixture name [`fixture`] has allocated in this process.
fn allocated() -> &'static Mutex<BTreeSet<String>> {
    static ALLOCATED: OnceLock<Mutex<BTreeSet<String>>> = OnceLock::new();
    ALLOCATED.get_or_init(|| Mutex::new(BTreeSet::new()))
}

/// A copy of the fixture in a fresh temporary directory under `name`, which
/// no earlier [`fixture`] call in this process may have taken: tests run in
/// parallel share the process, so a second copy would overwrite the first's
/// edits.
fn fixture(name: &str) -> PathBuf {
    let fresh = allocated()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(name.to_owned());
    assert!(fresh, "the fixture {name:?} is taken twice in this process");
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
    request_on(dir, "output.def", tools, max_findings)
}

/// [`request`] on the submission DEF `def`.
fn request_on(dir: &Path, def: &str, tools: &str, max_findings: &str) -> Request {
    request_from(
        dir,
        def,
        r#"["technology.lef", "cells.lef"]"#,
        r#"["cells.lib"]"#,
        tools,
        max_findings,
    )
}

/// A request of the fixture's files on the submission DEF `def` with these
/// `lef` and `liberty` lists.
fn request_from(
    dir: &Path,
    def: &str,
    lef: &str,
    liberty: &str,
    tools: &str,
    max_findings: &str,
) -> Request {
    let text = format!(
        r#"{{ "schema": "ariadne-pnr/check-request/1", "top": "chip",
             "inputs": {{ "netlist": "input.v", "def": "floorplan.def",
                         "lef": {lef}, "liberty": {liberty} }},
             "submission": {{ "def": "{def}", "netlist": "output.v" }}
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
        "output.def",
        r#"["technology.lef", "cells.lef", "bus.lef"]"#,
        r#"["cells.lib", "bus.lib"]"#,
        "",
        "",
    )
}

/// A DEF of the fixture rewritten with `open` and `close` as its bus bit
/// characters: `BUSBITCHARS` and every bus bit of the file, so that `d[0]`
/// reads `d<0>` for `('<', '>')`.
fn bus_delims(dir: &Path, file: &str, open: char, close: char) {
    edit(
        dir,
        file,
        "BUSBITCHARS \"[]\"",
        &format!("BUSBITCHARS \"{open}{close}\""),
    );
    for bus in ["d", "q"] {
        for bit in 0..2 {
            edit(
                dir,
                file,
                &format!("{bus}[{bit}]"),
                &format!("{bus}{open}{bit}{close}"),
            );
        }
    }
}

/// The submitted DEF with `VPWR` and `VGND` under `NETS`, each declared by
/// its `USE`.
fn supplies_under_nets(dir: &Path) {
    edit(dir, "output.def", "NETS 8 ;", "NETS 10 ;");
    edit(
        dir,
        "output.def",
        "END NETS",
        "    - VPWR ( u_inv0 VPWR ) ( u_dff0 VPWR ) + USE POWER ;\n    \
         - VGND ( u_inv0 VGND ) ( u_dff0 VGND ) + USE GROUND ;\nEND NETS",
    );
}

/// The fixture with its supplies in the netlists too: every cell that has a
/// signal pin declares `VPWR` and `VGND` as signal pins, both netlists
/// connect them, and both DEFs place the two supply pins. The submitted DEF
/// nets the supplies as regular nets. The two physical-only cells keep their
/// `pg_pin`s, or they would no longer be physical-only.
fn powered(dir: &Path) {
    let path = dir.join("cells.lib");
    let mut text = String::new();
    let mut physical_only = false;
    for line in std::fs::read_to_string(&path)
        .expect("the fixture file")
        .lines()
    {
        if let Some(cell) = line.trim().strip_prefix("cell (") {
            physical_only = cell.starts_with("LC_CAP)") || cell.starts_with("LC_FILL_1)");
        }
        let line = if physical_only {
            line.to_owned()
        } else {
            line.replace(
                "pg_pin (VPWR) { pg_type : primary_power; }",
                "pin (VPWR) { direction : inout; }",
            )
            .replace(
                "pg_pin (VGND) { pg_type : primary_ground; }",
                "pin (VGND) { direction : inout; }",
            )
        };
        text.push_str(&line);
        text.push('\n');
    }
    std::fs::write(&path, text).expect("the fixture writes");
    for file in ["input.v", "output.v"] {
        edit(
            dir,
            file,
            "module chip (clk, d, q);",
            "module chip (clk, d, q, VPWR, VGND);",
        );
        edit(
            dir,
            file,
            "  output [1:0] q;\n",
            "  output [1:0] q;\n  inout VPWR;\n  inout VGND;\n",
        );
        edit(dir, file, "(.", "(.VPWR(VPWR), .VGND(VGND), .");
    }
    for file in ["floorplan.def", "output.def"] {
        edit(dir, file, "PINS 5 ;", "PINS 7 ;");
        edit(
            dir,
            file,
            "END PINS",
            "    - VPWR + NET VPWR + DIRECTION INOUT + USE POWER\n      \
             + LAYER M2 ( 13775 -100 ) ( 13825 100 )\n      + PLACED ( 13800 0 ) N ;\n    \
             - VGND + NET VGND + DIRECTION INOUT + USE GROUND\n      \
             + LAYER M2 ( 12775 -100 ) ( 12825 100 )\n      + PLACED ( 12800 0 ) N ;\nEND PINS",
        );
    }
    edit(dir, "output.def", "NETS 8 ;", "NETS 10 ;");
    edit(
        dir,
        "output.def",
        "END NETS",
        "    - VPWR ( PIN VPWR ) ( u_inv0 VPWR ) ( u_dff0 VPWR ) ( u_dff1 VPWR ) \
         ( u_buf0 VPWR ) ( u_inv2 VPWR ) + USE POWER ;\n    \
         - VGND ( PIN VGND ) ( u_inv0 VGND ) ( u_dff0 VGND ) ( u_dff1 VGND ) \
         ( u_buf0 VGND ) ( u_inv2 VGND ) + USE GROUND ;\nEND NETS",
    );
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
fn a_fixture_name_is_allocated_once_per_process() {
    let dir = fixture("allocated-twice");
    edit(&dir, "output.def", "NETS 8 ;", "NETS 9 ;");
    let edited = std::fs::read_to_string(dir.join("output.def")).expect("the edited copy");

    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(|_| {}));
    let again = std::panic::catch_unwind(|| fixture("allocated-twice"));
    std::panic::set_hook(hook);

    let panic = again.expect_err("a second request for the name fails");
    let message = panic.downcast_ref::<String>().expect("a panic message");
    assert!(message.contains("allocated-twice"), "{message}");
    assert_eq!(
        std::fs::read_to_string(dir.join("output.def")).expect("the first copy"),
        edited,
        "the first copy keeps its edit"
    );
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
fn a_floorplan_only_def_fails_routing_and_power() {
    let dir = fixture("floorplan-only");
    let report = check::run(&request(
        &dir,
        r#", "tools": {"yosys": {"binary": "ariadne-no-yosys"}, "klt": {"binary": "ariadne-no-klt"}, "openroad": {"binary": "ariadne-no-openroad"}} "#,
        "",
    ));
    assert_eq!(report.verdict(), Status::Fail);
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
            "antenna_ratios",
            "drc_clean"
        ]
    );
    // The fixture's LEF states no antenna data, so nothing is proven.
    let antenna = gate(&report, "antenna_ratios");
    assert_eq!(antenna.status(), Status::Unverified);
    assert!(has(
        antenna,
        Status::Unverified,
        "antenna_rules_missing",
        "lef"
    ));
    let routed = gate(&report, "nets_routed");
    assert_eq!(routed.status(), Status::Fail);
    assert_eq!(codes(routed, Status::Fail, "net_unrouted"), 8);
    assert_eq!(codes(routed, Status::Unverified, "net_unrouted"), 0);
    let power = gate(&report, "power_connected");
    assert_eq!(power.status(), Status::Fail);
    assert_eq!(
        codes(power, Status::Fail, "power_pin_disconnected"),
        14,
        "seven cells of two supply pins each; the DEF has no top-level supply pin"
    );
    assert!(has(
        power,
        Status::Fail,
        "power_pin_disconnected",
        "u_inv0/VPWR"
    ));
    for name in ["placement_legal", "drc_clean"] {
        assert_eq!(gate(&report, name).status(), Status::Unverified);
        assert!(
            codes(gate(&report, name), Status::Unverified, "tool_missing") > 0
                || codes(gate(&report, name), Status::Unverified, "deck_missing") > 0,
            "{name}"
        );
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
    assert_eq!(report.tools["openroad"].version, None);
    assert_eq!(report.files.len(), 7);
    assert!(report.files.iter().all(|file| file.sha256.is_some()));
    assert_eq!(report.files[0].role, "liberty");
    assert!(report.to_json().contains(r#""verdict":"fail""#));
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
    assert_eq!(codes(inputs, Status::Unverified, "input_unreadable"), 3);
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
    let report = check::run(&request_on(
        &dir,
        "routed.def",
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
fn a_routed_submission_passes_every_gate_that_has_what_it_needs() {
    if !with_openroad() {
        return;
    }
    let dir = fixture("clean");
    let report = check::run(&request_on(&dir, "routed.def", "", ""));
    for name in [
        "inputs_unchanged",
        "def_netlist_agree",
        "equivalence",
        "placement_legal",
        "nets_routed",
        "power_connected",
    ] {
        assert_eq!(
            gate(&report, name).status(),
            Status::Pass,
            "{name}: {:?}",
            gate(&report, name).checks
        );
    }
    assert_eq!(
        gate(&report, "placement_legal").checks[0].counts,
        [("instances", 7)]
    );
    assert_eq!(
        gate(&report, "nets_routed").checks[0].counts,
        [("routed", 8)]
    );
    assert_eq!(
        gate(&report, "power_connected").checks[0].counts,
        [("pins", 16), ("connected", 16)]
    );
    assert_eq!(
        gate(&report, "drc_clean").status(),
        Status::Unverified,
        "no layout and no deck are named"
    );
    assert!(has(
        gate(&report, "drc_clean"),
        Status::Unverified,
        "deck_missing",
        "klt drc"
    ));
    assert_eq!(report.verdict(), Status::Unverified);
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
fn a_changed_logic_function_after_a_register_fails_equivalence() {
    if !with_tools() {
        return;
    }
    let dir = fixture("logic-after-register");
    edit(&dir, "output.v", "LC_INV_1 u_inv2", "LC_BUF_1 u_inv2");
    edit(&dir, "output.def", "u_inv2 LC_INV_1", "u_inv2 LC_BUF_1");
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
fn a_signal_net_written_with_a_wildcard_agrees_with_the_netlist() {
    if !with_tools() {
        return;
    }
    let dir = fixture("signal-wildcard");
    edit(
        &dir,
        "output.def",
        "- clk ( PIN clk ) ( u_dff0 CLK ) ( u_dff1 CLK ) ;",
        "- clk ( PIN clk ) ( * CLK ) ;",
    );
    edit(
        &dir,
        "output.def",
        "- n_0 ( PIN d[0] ) ( u_inv0 A ) ;",
        "- n_0 ( PIN d[0] ) ( * A ) ;",
    );
    let report = check::run(&request(&dir, "", ""));
    let agree = gate(&report, "def_netlist_agree");
    assert_eq!(agree.status(), Status::Pass, "{:?}", agree.checks);
    assert!(findings(agree).is_empty(), "{:?}", agree.checks);
    assert_eq!(
        agree.checks[1].counts,
        [("def_nets", 8), ("netlist_nets", 8)]
    );

    // A pin the net names outright is not joined twice.
    edit(
        &dir,
        "output.def",
        "- clk ( PIN clk ) ( * CLK ) ;",
        "- clk ( PIN clk ) ( u_dff0 CLK ) ( * CLK ) ;",
    );
    let report = check::run(&request(&dir, "", ""));
    assert_eq!(gate(&report, "def_netlist_agree").status(), Status::Pass);
}

#[test]
fn a_wildcard_net_the_netlist_disagrees_with_fails_agreement() {
    if !with_tools() {
        return;
    }
    let dir = fixture("wildcard-mismatch");
    edit(
        &dir,
        "output.def",
        "- clk ( PIN clk ) ( u_dff0 CLK ) ( u_dff1 CLK ) ;",
        "- clk ( PIN clk ) ( * CLK ) ;",
    );
    // The netlist leaves u_dff1's clock off the net: it is a net of its own.
    edit(&dir, "output.v", "  wire n2;\n", "  wire n2;\n  wire n3;\n");
    edit(
        &dir,
        "output.v",
        "LC_DFF_2 u_dff1 (.D(d[1]), .CLK(clk), .Q(n1));",
        "LC_DFF_2 u_dff1 (.D(d[1]), .CLK(n3), .Q(n1));",
    );
    let report = check::run(&request(&dir, "", ""));
    let agree = gate(&report, "def_netlist_agree");
    assert_eq!(agree.status(), Status::Fail);
    assert!(has(agree, Status::Fail, "net_missing_from_netlist", "clk"));
    assert_eq!(codes(agree, Status::Fail, "net_missing_from_netlist"), 1);
    assert_eq!(codes(agree, Status::Fail, "net_missing_from_def"), 2);
    assert!(has(
        agree,
        Status::Fail,
        "net_missing_from_def",
        "u_dff1 CLK"
    ));
}

#[test]
fn a_pin_another_net_names_outright_is_not_added_by_a_wildcard() {
    if !with_tools() {
        return;
    }
    let dir = fixture("wildcard-outright");
    edit(&dir, "output.def", "NETS 8 ;", "NETS 9 ;");
    edit(
        &dir,
        "output.def",
        "- clk ( PIN clk ) ( u_dff0 CLK ) ( u_dff1 CLK ) ;",
        "- clk ( PIN clk ) ( * CLK ) ;\n    - n_7 ( u_dff1 CLK ) ;",
    );
    let report = check::run(&request(&dir, "", ""));
    let agree = gate(&report, "def_netlist_agree");
    assert_eq!(agree.status(), Status::Fail);
    assert_eq!(
        codes(agree, Status::Fail, "net_missing_from_netlist"),
        2,
        "clk without u_dff1, and n_7, which the netlist does not have"
    );
    assert!(has(agree, Status::Fail, "net_missing_from_netlist", "n_7"));
    assert_eq!(codes(agree, Status::Fail, "net_missing_from_def"), 1);
    assert!(has(agree, Status::Fail, "net_missing_from_def", "PIN clk"));
    let joined = agree.checks[1]
        .findings
        .iter()
        .find(|finding| finding.code == "net_missing_from_netlist" && finding.subject == "clk")
        .map(|finding| finding.message.as_str());
    assert_eq!(
        joined,
        Some("the DEF net joins [\"PIN clk\", \"u_dff0 CLK\"] and no netlist net does")
    );
}

#[test]
fn a_wildcard_no_component_has_is_reported() {
    if !with_tools() {
        return;
    }
    let dir = fixture("wildcard-nothing");
    edit(
        &dir,
        "output.def",
        "- n_6 ( u_inv2 Y ) ( PIN q[1] ) ;",
        "- n_6 ( u_inv2 Y ) ( PIN q[1] ) ( * NOPE ) ;",
    );
    let report = check::run(&request(&dir, "", ""));
    let agree = gate(&report, "def_netlist_agree");
    assert_eq!(agree.status(), Status::Unverified, "{:?}", agree.checks);
    assert!(has(
        agree,
        Status::Unverified,
        "wildcard_matches_nothing",
        "n_6"
    ));
    assert_eq!(codes(agree, Status::Fail, "net_missing_from_netlist"), 0);
    assert_eq!(codes(agree, Status::Fail, "net_missing_from_def"), 0);

    // A mistyped pin is reported the same way, beside the mismatch it causes:
    // the net is still held to the endpoints it names.
    edit(
        &dir,
        "output.def",
        "- clk ( PIN clk ) ( u_dff0 CLK ) ( u_dff1 CLK ) ;",
        "- clk ( PIN clk ) ( * CLCK ) ;",
    );
    let report = check::run(&request(&dir, "", ""));
    let agree = gate(&report, "def_netlist_agree");
    assert_eq!(agree.status(), Status::Fail);
    assert!(has(
        agree,
        Status::Unverified,
        "wildcard_matches_nothing",
        "clk"
    ));
    assert!(has(agree, Status::Fail, "net_missing_from_netlist", "clk"));
    assert!(has(agree, Status::Fail, "net_missing_from_def", "PIN clk"));
}

#[test]
fn a_wildcard_over_a_component_of_an_unknown_cell_is_unverified() {
    if !with_tools() {
        return;
    }
    let dir = fixture("wildcard-unknown-cell");
    edit(
        &dir,
        "cells.lib",
        "  cell (LC_NAND2_1) {\n    area : 1.5;\n    pin (A) { direction : input; }\n    \
         pin (B) { direction : input; }\n    pin (Y) { direction : output; function : \"(A B)'\"; }\n    \
         pg_pin (VPWR) { pg_type : primary_power; }\n    pg_pin (VGND) { pg_type : primary_ground; }\n  }\n",
        "",
    );
    edit(&dir, "output.def", "COMPONENTS 7 ;", "COMPONENTS 8 ;");
    edit(
        &dir,
        "output.def",
        "    - u_fill0 LC_FILL_1 + PLACED ( 8000 4000 ) N ;\n",
        "    - u_fill0 LC_FILL_1 + PLACED ( 8000 4000 ) N ;\n    - u_nand0 LC_NAND2_1 + PLACED ( 9000 0 ) N ;\n",
    );
    // With the clock written out, only `instances` has anything to say.
    let report = check::run(&request(&dir, "", ""));
    let agree = gate(&report, "def_netlist_agree");
    assert!(has(agree, Status::Unverified, "cell_unknown", "LC_NAND2_1"));
    assert_eq!(agree.checks[1].status(), Status::Pass);

    edit(
        &dir,
        "output.def",
        "- clk ( PIN clk ) ( u_dff0 CLK ) ( u_dff1 CLK ) ;",
        "- clk ( PIN clk ) ( * CLK ) ;",
    );
    let report = check::run(&request(&dir, "", ""));
    let agree = gate(&report, "def_netlist_agree");
    assert_eq!(
        agree.status(),
        Status::Unverified,
        "never a fail on a cell it cannot read: {:?}",
        agree.checks
    );
    assert!(has(
        agree,
        Status::Unverified,
        "wildcard_cell_unknown",
        "u_nand0"
    ));
    assert_eq!(codes(agree, Status::Fail, "net_missing_from_netlist"), 0);
    assert_eq!(codes(agree, Status::Fail, "net_missing_from_def"), 0);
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

#[test]
fn a_one_bit_port_declared_from_zero_agrees_with_the_def() {
    if !with_tools() {
        return;
    }
    let dir = fixture("one-bit-zero-range");
    for file in ["input.v", "output.v"] {
        edit(&dir, file, "input clk;", "input [0:0] clk;");
    }
    edit(
        &dir,
        "floorplan.def",
        "- clk + NET clk",
        "- clk[0] + NET clk",
    );
    edit(&dir, "output.def", "- clk + NET clk", "- clk[0] + NET clk");
    edit(&dir, "output.def", "( PIN clk )", "( PIN clk[0] )");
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
        "output.def",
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
fn a_def_with_other_bus_bit_characters_agrees_with_the_netlist() {
    if !with_tools() {
        return;
    }
    let pairs = [[('[', ']'), ('<', '>')], [('<', '>'), ('[', ']')]];
    for (case, [reference, submission]) in pairs.into_iter().enumerate() {
        let dir = fixture(&format!("bus-chars-{case}"));
        bus_delims(&dir, "floorplan.def", reference.0, reference.1);
        bus_delims(&dir, "output.def", submission.0, submission.1);
        let report = check::run(&request(&dir, "", ""));
        for name in ["inputs_unchanged", "def_netlist_agree", "equivalence"] {
            let found = gate(&report, name);
            assert_eq!(
                found.status(),
                Status::Pass,
                "reference {:?}, submission {:?}: {name}: {:?}",
                reference,
                submission,
                found.checks
            );
        }
    }
}

#[test]
fn a_moved_bus_port_fails_in_a_def_with_other_bus_bit_characters() {
    if !with_tools() {
        return;
    }
    let dir = fixture("bus-chars-moved");
    bus_delims(&dir, "output.def", '<', '>');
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
}

#[test]
fn a_miswired_bus_bit_fails_in_a_def_with_other_bus_bit_characters() {
    if !with_tools() {
        return;
    }
    let dir = fixture("bus-chars-miswired");
    bus_delims(&dir, "output.def", '<', '>');
    edit(
        &dir,
        "output.def",
        "- n_0 ( PIN d<0> ) ( u_inv0 A ) ;",
        "- n_0 ( PIN d<1> ) ( u_inv0 A ) ;",
    );
    edit(
        &dir,
        "output.def",
        "- n_3 ( PIN d<1> ) ( u_dff1 D ) ;",
        "- n_3 ( PIN d<0> ) ( u_dff1 D ) ;",
    );
    let report = check::run(&request(&dir, "", ""));
    let agree = gate(&report, "def_netlist_agree");
    assert_eq!(agree.status(), Status::Fail);
    assert_eq!(codes(agree, Status::Fail, "net_missing_from_netlist"), 2);
    assert_eq!(codes(agree, Status::Fail, "net_missing_from_def"), 2);
    assert!(has(agree, Status::Fail, "net_missing_from_netlist", "n_0"));
    assert!(has(agree, Status::Fail, "net_missing_from_def", "PIN d[0]"));
}

#[test]
fn supply_nets_under_nets_are_set_aside() {
    if !with_tools() {
        return;
    }
    let dir = fixture("supplies");
    supplies_under_nets(&dir);
    let report = check::run(&request(&dir, "", ""));
    let agree = gate(&report, "def_netlist_agree");
    assert_eq!(agree.status(), Status::Pass, "{:?}", agree.checks);
    assert_eq!(
        agree.checks[1].counts,
        [
            ("def_nets", 10),
            ("netlist_nets", 8),
            ("supply_nets_set_aside", 2)
        ],
        "the report says how many nets were set aside"
    );
    let inputs = gate(&report, "inputs_unchanged");
    assert_eq!(inputs.status(), Status::Pass, "{:?}", inputs.checks);
}

#[test]
fn a_signal_net_still_fails_beside_set_aside_supplies() {
    if !with_tools() {
        return;
    }
    let dir = fixture("supplies-wiring");
    supplies_under_nets(&dir);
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
    assert!(has(agree, Status::Fail, "net_missing_from_netlist", "n_5"));
    assert_eq!(
        agree.checks[1].counts,
        [
            ("def_nets", 10),
            ("netlist_nets", 8),
            ("supply_nets_set_aside", 2)
        ]
    );
}

#[test]
fn a_net_is_set_aside_by_its_use_not_its_name() {
    if !with_tools() {
        return;
    }
    let dir = fixture("supply-unnamed");
    edit(&dir, "output.def", "NETS 8 ;", "NETS 9 ;");
    edit(
        &dir,
        "output.def",
        "END NETS",
        "    - VPWR ( u_inv0 VPWR ) ;\nEND NETS",
    );
    let report = check::run(&request(&dir, "", ""));
    let agree = gate(&report, "def_netlist_agree");
    assert_eq!(agree.status(), Status::Fail, "no USE declares it a supply");
    assert!(has(agree, Status::Fail, "net_missing_from_netlist", "VPWR"));
    assert_eq!(
        agree.checks[1].counts,
        [("def_nets", 9), ("netlist_nets", 8)]
    );
}

/// Both halves judge `def_netlist_agree` alone; `equivalence` is not what a
/// supply net is about.
#[test]
fn supplies_the_netlist_carries_too_are_compared() {
    if !with_tools() {
        return;
    }
    let dir = fixture("powered");
    powered(&dir);
    let report = check::run(&request(&dir, "", ""));
    let agree = gate(&report, "def_netlist_agree");
    assert_eq!(agree.status(), Status::Pass, "{:?}", agree.checks);
    assert_eq!(
        agree.checks[1].counts,
        [("def_nets", 10), ("netlist_nets", 10)],
        "nothing is set aside that the netlist corroborates"
    );

    let dir = fixture("powered-miswired");
    powered(&dir);
    edit(
        &dir,
        "output.def",
        "- VPWR ( PIN VPWR ) ( u_inv0 VPWR )",
        "- VPWR ( u_inv0 VPWR )",
    );
    let report = check::run(&request(&dir, "", ""));
    let agree = gate(&report, "def_netlist_agree");
    assert_eq!(agree.status(), Status::Fail, "{:?}", agree.checks);
    assert!(has(agree, Status::Fail, "net_missing_from_netlist", "VPWR"));
    assert!(has(agree, Status::Fail, "net_missing_from_def", "PIN VPWR"));
    assert_eq!(
        agree.checks[1].counts,
        [("def_nets", 10), ("netlist_nets", 10)],
        "a supply that joins signal pins is compared, not set aside"
    );
}

/// The DEF of the fixture with one more net, a `USE GROUND` one over
/// `connections`.
fn with_ground_net(name: &str, connections: &str) -> PathBuf {
    let dir = fixture(name);
    edit(&dir, "output.def", "NETS 8 ;", "NETS 9 ;");
    edit(
        &dir,
        "output.def",
        "END NETS",
        &format!("    - VGND {connections} + USE GROUND ;\nEND NETS"),
    );
    dir
}

#[test]
fn a_supply_that_shorts_signal_pins_to_ground_fails() {
    if !with_tools() {
        return;
    }
    let dir = with_ground_net("supply-short", "( u_inv0 A ) ( u_inv2 A ) ( u_inv0 VGND )");
    let report = check::run(&request(&dir, "", ""));
    let agree = gate(&report, "def_netlist_agree");
    assert_eq!(agree.status(), Status::Fail, "{:?}", agree.checks);
    assert!(has(agree, Status::Fail, "net_missing_from_netlist", "VGND"));
    assert_eq!(
        agree.checks[1].counts,
        [("def_nets", 9), ("netlist_nets", 8)]
    );
}

#[test]
fn a_supply_that_repeats_the_pins_of_a_signal_net_fails() {
    if !with_tools() {
        return;
    }
    let dir = with_ground_net("supply-repeat", "( u_buf0 Y ) ( u_inv2 A )");
    let report = check::run(&request(&dir, "", ""));
    let agree = gate(&report, "def_netlist_agree");
    assert_eq!(agree.status(), Status::Fail, "{:?}", agree.checks);
    assert!(has(agree, Status::Fail, "supply_net_short", "VGND"));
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
    edit(&dir, "routed.def", "u_dff0 LC_DFF_1", "u_dff0 LC_LAT_1");
    edit(&dir, "routed.def", "( u_dff0 CLK )", "( u_dff0 EN )");
    let report = check::run(&request_on(&dir, "routed.def", "", ""));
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

/// [`request_on`] with the layout `gds` and the `drc` object `drc`, each
/// as a JSON member with its leading comma, or empty.
fn layout_request(dir: &Path, gds: &str, drc: &str, tools: &str) -> Request {
    let text = format!(
        r#"{{ "schema": "ariadne-pnr/check-request/1", "top": "chip",
             "inputs": {{ "netlist": "input.v", "def": "floorplan.def",
                         "lef": ["technology.lef", "cells.lef"], "liberty": ["cells.lib"] }},
             "submission": {{ "def": "routed.def", "netlist": "output.v"{gds} }}
             {drc} {tools} }}"#
    );
    check::parse_request(&text, dir).expect("the request reads")
}

/// The two DRC layouts of the fixture, copied into `dir/layout`.
fn layouts(dir: &Path) {
    std::fs::create_dir_all(dir.join("layout")).expect("the layout directory");
    for file in ["met1_spaced.gds", "met1_crowded.gds"] {
        std::fs::copy(
            format!("{FIXTURE}/layout/{file}"),
            dir.join("layout").join(file),
        )
        .expect("the layout copies");
    }
}

const NO_OPENROAD: &str = r#", "tools": {"openroad": {"binary": "ariadne-no-openroad"}} "#;
const NO_KLT: &str = r#", "tools": {"klt": {"binary": "ariadne-no-klt"}} "#;
const N5_WIRED: &str =
    "    - n_5 ( u_buf0 Y ) ( u_inv2 A )\n      + ROUTED M1 ( 6775 2925 ) ( 6775 3600 ) M1_V1_M2 ( 7175 3600 ) M1_V1_M2 ( 7175 3075 ) ;\n";
const N5_BARE: &str = "    - n_5 ( u_buf0 Y ) ( u_inv2 A ) ;\n";
const INV0: &str = "- u_inv0 LC_INV_2 + PLACED ( 3000 0 ) N ;";

#[test]
fn an_overlapping_cell_fails_placement() {
    if !with_openroad() {
        return;
    }
    let dir = fixture("overlap");
    edit(
        &dir,
        "routed.def",
        INV0,
        "- u_inv0 LC_INV_2 + PLACED ( 4000 0 ) N ;",
    );
    let report = check::run(&request_on(&dir, "routed.def", "", ""));
    let placement = gate(&report, "placement_legal");
    assert_eq!(placement.status(), Status::Fail, "{:?}", placement.checks);
    assert!(has(placement, Status::Fail, "overlap", "u_inv0"));
    assert!(
        findings(placement)
            .iter()
            .all(|found| found.0 == Status::Fail && found.2 == "u_inv0"),
        "{:?}",
        findings(placement)
    );
    let routed = gate(&report, "nets_routed");
    assert_eq!(
        routed.checks[0].status(),
        Status::Pass,
        "the wiring is still there"
    );
    // The wiring stayed where the cell was, so its pins are cut off.
    assert!(has(routed, Status::Fail, "net_open", "n_0"), "{routed:?}");
    assert_eq!(report.verdict(), Status::Fail);
}

#[test]
fn a_cell_outside_the_rows_fails_placement() {
    if !with_openroad() {
        return;
    }
    let dir = fixture("outside");
    edit(
        &dir,
        "routed.def",
        INV0,
        "- u_inv0 LC_INV_2 + PLACED ( 20000 0 ) N ;",
    );
    let report = check::run(&request_on(&dir, "routed.def", "", ""));
    let placement = gate(&report, "placement_legal");
    assert_eq!(placement.status(), Status::Fail);
    assert!(has(placement, Status::Fail, "outside_rows", "u_inv0"));
}

#[test]
fn an_unplaced_cell_fails_placement() {
    if !with_openroad() {
        return;
    }
    let dir = fixture("unplaced");
    edit(&dir, "routed.def", INV0, "- u_inv0 LC_INV_2 ;");
    let report = check::run(&request_on(&dir, "routed.def", "", ""));
    let placement = gate(&report, "placement_legal");
    assert_eq!(placement.status(), Status::Fail);
    assert!(has(placement, Status::Fail, "unplaced", "u_inv0"));
}

/// A cell off its site is a fault a repair pass would snap back. The
/// checker reports it and leaves the file as it found it.
#[test]
fn the_submission_is_judged_as_written_never_repaired() {
    if !with_openroad() {
        return;
    }
    let dir = fixture("as-written");
    edit(
        &dir,
        "routed.def",
        INV0,
        "- u_inv0 LC_INV_2 + PLACED ( 4500 0 ) N ;",
    );
    let before = std::fs::read(dir.join("routed.def")).expect("the submission");
    let report = check::run(&request_on(&dir, "routed.def", "", ""));
    let after = std::fs::read(dir.join("routed.def")).expect("the submission");
    assert_eq!(before, after, "the checker altered the submission");
    let written: Vec<_> = std::fs::read_dir(&dir)
        .expect("the directory")
        .map(|entry| entry.expect("an entry").file_name())
        .collect();
    assert_eq!(
        written.len(),
        FILES.len(),
        "the checker left a file beside the submission: {written:?}"
    );
    let placement = gate(&report, "placement_legal");
    assert_eq!(placement.status(), Status::Fail, "an off-site cell passed");
    assert!(has(placement, Status::Fail, "off_site", "u_inv0"));
    assert!(report
        .files
        .iter()
        .any(|file| file.path == "routed.def" && file.sha256.is_some()));
}

#[test]
fn an_unrouted_net_fails_routing() {
    let dir = fixture("unrouted");
    edit(&dir, "routed.def", N5_WIRED, N5_BARE);
    let report = check::run(&request_on(&dir, "routed.def", NO_OPENROAD, ""));
    let routed = gate(&report, "nets_routed");
    assert_eq!(routed.status(), Status::Fail);
    assert!(has(routed, Status::Fail, "net_unrouted", "n_5"));
    assert_eq!(codes(routed, Status::Fail, "net_unrouted"), 1);
    assert_eq!(
        routed.checks[0].counts,
        [("routed", 7)],
        "every other net still carries wiring"
    );
    assert_eq!(routed.checks[0].omitted, 0);
}

#[test]
fn a_disconnected_power_pin_fails_power() {
    let dir = fixture("power");
    edit(
        &dir,
        "routed.def",
        "( u_buf0 VPWR ) ( u_inv2 VPWR )",
        "( u_buf0 VPWR )",
    );
    let report = check::run(&request_on(&dir, "routed.def", NO_OPENROAD, ""));
    let power = gate(&report, "power_connected");
    assert_eq!(power.status(), Status::Fail);
    assert!(has(
        power,
        Status::Fail,
        "power_pin_disconnected",
        "u_inv2/VPWR"
    ));
    assert_eq!(codes(power, Status::Fail, "power_pin_disconnected"), 1);
    assert_eq!(power.checks[0].counts, [("pins", 16), ("connected", 15)]);
}

#[test]
fn supply_nets_written_with_a_wildcard_connect_every_pin() {
    let dir = fixture("power-wildcard");
    for (pin, port) in [("VPWR", "vdd"), ("VGND", "vss")] {
        let explicit = [
            "u_cap0", "u_inv0", "u_dff0", "u_dff1", "u_buf0", "u_inv2", "u_fill0",
        ]
        .map(|component| format!("( {component} {pin} )"))
        .join(" ");
        edit(
            &dir,
            "routed.def",
            &format!("- {pin} {explicit} ( PIN {port} )"),
            &format!("- {pin} ( * {pin} ) ( PIN {port} )"),
        );
    }
    let report = check::run(&request_on(&dir, "routed.def", NO_OPENROAD, ""));
    let power = gate(&report, "power_connected");
    assert_eq!(power.status(), Status::Pass);
    assert_eq!(power.checks[0].counts, [("pins", 16), ("connected", 16)]);

    // An outright connection to a signal net is not hidden by the wildcard.
    edit(
        &dir,
        "routed.def",
        "    - n_6 ( u_inv2 Y ) ( PIN q[1] )\n",
        "    - n_6 ( u_inv2 Y ) ( PIN q[1] ) ( u_inv2 VPWR )\n",
    );
    let report = check::run(&request_on(&dir, "routed.def", NO_OPENROAD, ""));
    let power = gate(&report, "power_connected");
    assert!(has(
        power,
        Status::Fail,
        "power_pin_wrong_use",
        "u_inv2/VPWR"
    ));
    assert_eq!(power.checks[0].counts, [("pins", 16), ("connected", 15)]);
}

#[test]
fn a_power_pin_on_a_signal_net_fails_power() {
    let dir = fixture("wrong-use");
    edit(
        &dir,
        "routed.def",
        "    - n_6 ( u_inv2 Y ) ( PIN q[1] )\n",
        "    - n_6 ( u_inv2 Y ) ( PIN q[1] ) ( u_inv2 VPWR )\n",
    );
    let report = check::run(&request_on(&dir, "routed.def", NO_OPENROAD, ""));
    let power = gate(&report, "power_connected");
    assert_eq!(power.status(), Status::Fail);
    assert!(has(
        power,
        Status::Fail,
        "power_pin_wrong_use",
        "u_inv2/VPWR"
    ));
    assert_eq!(codes(power, Status::Fail, "power_pin_disconnected"), 0);
}

#[test]
fn without_openroad_the_placement_gate_is_unverified_and_nothing_else_minds() {
    let dir = fixture("no-openroad");
    let report = check::run(&request_on(&dir, "routed.def", NO_OPENROAD, ""));
    let placement = gate(&report, "placement_legal");
    assert_eq!(placement.status(), Status::Unverified);
    assert!(has(
        placement,
        Status::Unverified,
        "tool_missing",
        "check_placement"
    ));
    assert_eq!(report.tools["openroad"].version, None);
    assert_eq!(
        gate(&report, "nets_routed").status(),
        Status::Pass,
        "the DEF gates need no tool"
    );
    assert_eq!(gate(&report, "power_connected").status(), Status::Pass);
    assert_eq!(report.verdict(), Status::Unverified);
}

#[test]
fn an_openroad_version_that_differs_from_its_pin_is_unverified() {
    if !with_openroad() {
        return;
    }
    let dir = fixture("openroad-pin");
    let report = check::run(&request_on(
        &dir,
        "routed.def",
        r#", "tools": {"openroad": {"version": "0.0"}} "#,
        "",
    ));
    let placement = gate(&report, "placement_legal");
    assert_eq!(placement.status(), Status::Unverified);
    assert!(has(
        placement,
        Status::Unverified,
        "tool_version_mismatch",
        "check_placement"
    ));
    assert!(report.tools["openroad"]
        .version
        .as_deref()
        .is_some_and(|version| !version.starts_with("0.0")));
}

#[test]
fn a_missing_layout_or_deck_leaves_drc_unverified() {
    let dir = fixture("no-layout");
    layouts(&dir);
    let deck = r#", "drc": {"deck": "sky130"} "#;
    let spaced = r#", "gds": "layout/met1_spaced.gds""#;
    for (gds, drc, code) in [
        ("", "", "deck_missing"),
        ("", deck, "layout_missing"),
        (spaced, "", "deck_missing"),
        (r#", "gds": "layout/absent.gds""#, deck, "input_unreadable"),
    ] {
        let report = check::run(&layout_request(&dir, gds, drc, ""));
        let drc = gate(&report, "drc_clean");
        assert_eq!(drc.status(), Status::Unverified, "{code}");
        assert!(has(drc, Status::Unverified, code, "klt drc"), "{code}");
        assert_eq!(codes(drc, Status::Fail, "drc_violation"), 0, "{code}");
    }
    let report = check::run(&layout_request(&dir, spaced, deck, NO_KLT));
    assert!(has(
        gate(&report, "drc_clean"),
        Status::Unverified,
        "tool_missing",
        "klt drc"
    ));
    let report = check::run(&layout_request(
        &dir,
        spaced,
        deck,
        r#", "tools": {"klt": {"version": "klt 0.0"}} "#,
    ));
    let drc = gate(&report, "drc_clean");
    assert_eq!(drc.status(), Status::Unverified);
    // With klt installed the pin refuses its version; without it the tool
    // is missing. Either way the gate is not pass.
    assert!(
        has(drc, Status::Unverified, "tool_version_mismatch", "klt drc")
            || has(drc, Status::Unverified, "tool_missing", "klt drc")
    );
    assert!(report
        .files
        .iter()
        .any(|file| file.role == "submission_gds" && file.sha256.is_some()));
}

#[test]
fn a_deck_that_does_not_run_is_unverified() {
    if !with_tools() {
        return;
    }
    let dir = fixture("bad-deck");
    layouts(&dir);
    let report = check::run(&layout_request(
        &dir,
        r#", "gds": "layout/met1_spaced.gds""#,
        r#", "drc": {"deck": "nope"} "#,
        "",
    ));
    let drc = gate(&report, "drc_clean");
    assert_eq!(drc.status(), Status::Unverified);
    assert!(has(drc, Status::Unverified, "tool_failed", "klt drc"));
    let json = report.to_json();
    assert!(json.contains("unknown deck 'nope'"), "{json}");
    assert!(!json.contains(&dir.display().to_string()), "{json}");
}

#[test]
fn drc_judges_the_layout_the_request_names() {
    if !with_tools() {
        return;
    }
    let dir = fixture("drc");
    layouts(&dir);
    let deck = r#", "drc": {"deck": "sky130"} "#;
    let report = check::run(&layout_request(
        &dir,
        r#", "gds": "layout/met1_crowded.gds""#,
        deck,
        "",
    ));
    let drc = gate(&report, "drc_clean");
    assert_eq!(drc.status(), Status::Fail, "{:?}", drc.checks);
    assert!(has(drc, Status::Fail, "drc_violation", "met1.space.1"));
    assert_eq!(
        drc.checks[0].findings[0].message,
        "met1.space.1: met1.drawing in top at (1000 0)-(1050 1000) DBU"
    );
    assert_eq!(drc.checks[0].counts, [("violations", 1)]);
    assert_eq!(report.verdict(), Status::Fail);

    let report = check::run(&layout_request(
        &dir,
        r#", "gds": "layout/met1_spaced.gds""#,
        deck,
        "",
    ));
    let drc = gate(&report, "drc_clean");
    assert_eq!(drc.status(), Status::Pass, "{:?}", drc.checks);
    let details = details(drc);
    for (name, value) in [
        ("deck", "sky130"),
        ("rules_checked", "6"),
        ("rules_skipped", "0"),
        ("layers_without_rules", "0"),
    ] {
        assert!(details.contains(&(name, value)), "{name}: {details:?}");
    }
    // The installed klt deck determines both its release flag and its hash.
    assert!(
        details
            .iter()
            .any(|(name, value)| *name == "deck_released" && matches!(*value, "true" | "false")),
        "deck_released: {details:?}"
    );
    assert!(details.iter().any(|(name, value)| *name == "deck_hash"
        && value.strip_prefix("sha256:").is_some_and(
            |hex| hex.len() == 64 && hex.bytes().all(|byte| byte.is_ascii_hexdigit())
        )));
    assert!(details.iter().any(|(name, _)| *name == "klt_version"));
    assert_ne!(report.verdict(), Status::Fail);
}

/// The four layouts of the routed design, copied into `dir/layout`.
fn routed_layouts(dir: &Path) {
    std::fs::create_dir_all(dir.join("layout")).expect("the layout directory");
    for file in [
        "routed.gds",
        "routed_open.gds",
        "routed_short.gds",
        "routed_power.gds",
    ] {
        std::fs::copy(
            format!("{FIXTURE}/layout/{file}"),
            dir.join("layout").join(file),
        )
        .expect("the layout copies");
    }
}

/// The stack the four layouts of the routed design are drawn in.
const STACK: &str = r#", "stack": { "conductors": [{"name": "M1", "layer": [1, 0]}, {"name": "M2", "layer": [3, 0]}], "vias": [{"name": "V1", "layer": [2, 0], "between": ["M1", "M2"]}] } "#;
const LAYOUT: &str = r#", "gds": "layout/routed.gds""#;

/// A request of the fixture's files on `routed.def` with the stack `stack`
/// and the layout member `gds`, each as JSON text.
fn stack_request(dir: &Path, gds: &str, tools: &str, stack: &str) -> Request {
    let text = format!(
        r#"{{ "schema": "ariadne-pnr/check-request/1", "top": "chip",
             "inputs": {{ "netlist": "input.v", "def": "floorplan.def",
                         "lef": ["technology.lef", "cells.lef"], "liberty": ["cells.lib"] }},
             "submission": {{ "def": "routed.def", "netlist": "output.v"{gds} }}
             {tools} {stack} }}"#
    );
    check::parse_request(&text, dir).expect("the request reads")
}

#[test]
fn a_layout_that_reaches_every_pin_passes_routing_and_power() {
    if !with_tools() {
        return;
    }
    let dir = fixture("layout");
    routed_layouts(&dir);

    // With no stack named, the two gates say what the DEF declares.
    let report = check::run(&request_on(&dir, "routed.def", NO_OPENROAD, ""));
    for name in ["nets_routed", "power_connected"] {
        let gate = gate(&report, name);
        assert_eq!(gate.status(), Status::Pass);
        assert_eq!(gate.checks.len(), 2, "{name}");
    }

    let report = check::run(&stack_request(&dir, LAYOUT, NO_OPENROAD, STACK));
    let routed = gate(&report, "nets_routed");
    assert_eq!(routed.status(), Status::Pass, "{:?}", routed.checks);
    assert_eq!(routed.checks.len(), 3);
    assert_eq!(routed.checks[1].name, "klt_components");
    assert_eq!(
        routed.checks[1].counts,
        [
            ("components", 10),
            ("probes", 33),
            ("found", 33),
            ("nets", 8)
        ]
    );
    let power = gate(&report, "power_connected");
    assert_eq!(power.status(), Status::Pass, "{:?}", power.checks);
    assert_eq!(power.checks[1].name, "klt_components");
    assert_eq!(
        power.checks[1].counts,
        [
            ("components", 10),
            ("probes", 33),
            ("found", 33),
            ("nets", 2),
            ("pins", 16)
        ]
    );
    assert_ne!(report.verdict(), Status::Fail);
}

/// The DEF still carries the wiring of `n_4`; only the layout shows that it
/// stops short of one of its pins.
#[test]
fn a_net_wired_up_to_an_open_fails_routing_on_the_layout() {
    if !with_tools() {
        return;
    }
    let dir = fixture("layout-open");
    routed_layouts(&dir);
    let report = check::run(&stack_request(
        &dir,
        r#", "gds": "layout/routed_open.gds""#,
        NO_OPENROAD,
        STACK,
    ));
    let routed = gate(&report, "nets_routed");
    assert_eq!(routed.status(), Status::Fail);
    assert_eq!(routed.checks[0].status(), Status::Pass);
    assert_eq!(
        routed.checks[1].counts,
        [
            ("components", 11),
            ("probes", 33),
            ("found", 33),
            ("nets", 8),
            ("open", 1)
        ]
    );
    assert!(has(routed, Status::Fail, "net_open", "n_4"));
    assert_eq!(codes(routed, Status::Fail, "net_open"), 1);
    let message = &routed.checks[1].findings[0].message;
    assert!(message.contains("u_buf0/A on chip:"), "{message}");
    assert!(message.ends_with(" and 1 on chip:8"), "{message}");
    assert_eq!(gate(&report, "power_connected").status(), Status::Pass);
    assert_eq!(report.verdict(), Status::Fail);
}

#[test]
fn a_short_between_two_nets_fails_routing_on_the_layout() {
    if !with_tools() {
        return;
    }
    let dir = fixture("layout-short");
    routed_layouts(&dir);
    let report = check::run(&stack_request(
        &dir,
        r#", "gds": "layout/routed_short.gds""#,
        NO_OPENROAD,
        STACK,
    ));
    let routed = gate(&report, "nets_routed");
    assert_eq!(routed.status(), Status::Fail);
    assert!(has(routed, Status::Fail, "net_short", "n_2"));
    assert!(has(routed, Status::Fail, "net_short", "n_3"));
    assert_eq!(codes(routed, Status::Fail, "net_short"), 2);
    assert_eq!(codes(routed, Status::Fail, "net_open"), 0);
    for (net, other) in [("n_2", "n_3"), ("n_3", "n_2")] {
        let finding = routed.checks[1]
            .findings
            .iter()
            .find(|finding| finding.subject == net)
            .expect("a finding per shorted net");
        assert!(
            finding.message.contains(other) && finding.message.contains("chip:"),
            "{}",
            finding.message
        );
    }
    assert_eq!(
        routed.checks[1].counts,
        [
            ("components", 9),
            ("probes", 33),
            ("found", 33),
            ("nets", 8),
            ("shorted", 2)
        ]
    );
    assert_eq!(gate(&report, "power_connected").status(), Status::Pass);
    assert_eq!(report.verdict(), Status::Fail);
}

/// A net still names `u_buf0`'s `VPWR`; in the layout nothing reaches it.
#[test]
fn a_supply_pin_no_wiring_reaches_fails_power_on_the_layout() {
    if !with_tools() {
        return;
    }
    let dir = fixture("layout-power");
    routed_layouts(&dir);
    let report = check::run(&stack_request(
        &dir,
        r#", "gds": "layout/routed_power.gds""#,
        NO_OPENROAD,
        STACK,
    ));
    let power = gate(&report, "power_connected");
    assert_eq!(power.status(), Status::Fail);
    assert_eq!(power.checks[0].status(), Status::Pass);
    assert_eq!(power.checks[0].counts, [("pins", 16), ("connected", 16)]);
    assert!(has(
        power,
        Status::Fail,
        "power_pin_unreached",
        "u_buf0/VPWR"
    ));
    assert_eq!(codes(power, Status::Fail, "power_pin_unreached"), 1);
    assert_eq!(
        power.checks[1].counts,
        [
            ("components", 11),
            ("probes", 33),
            ("found", 33),
            ("nets", 2),
            ("pins", 16),
            ("unreached", 1)
        ]
    );
    assert_eq!(gate(&report, "nets_routed").status(), Status::Pass);
    assert_eq!(report.verdict(), Status::Fail);
}

#[test]
fn supply_nets_written_with_a_wildcard_are_judged_on_the_layout_too() {
    if !with_tools() {
        return;
    }
    let dir = fixture("layout-wildcard");
    routed_layouts(&dir);
    for (pin, port) in [("VPWR", "vdd"), ("VGND", "vss")] {
        let explicit = [
            "u_cap0", "u_inv0", "u_dff0", "u_dff1", "u_buf0", "u_inv2", "u_fill0",
        ]
        .map(|component| format!("( {component} {pin} )"))
        .join(" ");
        edit(
            &dir,
            "routed.def",
            &format!("- {pin} {explicit} ( PIN {port} )"),
            &format!("- {pin} ( * {pin} ) ( PIN {port} )"),
        );
    }
    let report = check::run(&stack_request(&dir, LAYOUT, NO_OPENROAD, STACK));
    let power = gate(&report, "power_connected");
    assert_eq!(power.status(), Status::Pass, "{:?}", power.checks);
    assert_eq!(
        power.checks[1].counts,
        [
            ("components", 10),
            ("probes", 33),
            ("found", 33),
            ("nets", 2),
            ("pins", 16)
        ]
    );
}

#[test]
fn a_layout_check_without_what_it_needs_is_unverified() {
    if !with_tools() {
        return;
    }
    let dir = fixture("layout-unverified");
    routed_layouts(&dir);
    let report = check::run(&stack_request(&dir, "", NO_OPENROAD, STACK));
    for name in ["nets_routed", "power_connected"] {
        let gate = gate(&report, name);
        assert_eq!(gate.status(), Status::Unverified, "{name}");
        assert!(has(
            gate,
            Status::Unverified,
            "layout_missing",
            "klt components"
        ));
    }
    let report = check::run(&stack_request(&dir, LAYOUT, NO_KLT, STACK));
    for name in ["nets_routed", "power_connected"] {
        let gate = gate(&report, name);
        assert_eq!(gate.status(), Status::Unverified, "{name}");
        assert!(has(
            gate,
            Status::Unverified,
            "tool_missing",
            "klt components"
        ));
    }
    let report = check::run(&stack_request(
        &dir,
        LAYOUT,
        r#", "tools": {"klt": {"version": "klt 0.0"}} "#,
        STACK,
    ));
    for name in ["nets_routed", "power_connected"] {
        let gate = gate(&report, name);
        assert_eq!(gate.status(), Status::Unverified, "{name}");
        assert!(has(
            gate,
            Status::Unverified,
            "tool_version_mismatch",
            "klt components"
        ));
    }

    // A pin on a layer the stack does not map is never silently left out.
    let m2_only = r#", "stack": { "conductors": [{"name": "M2", "layer": [3, 0]}] } "#;
    let report = check::run(&stack_request(&dir, LAYOUT, NO_OPENROAD, m2_only));
    for name in ["nets_routed", "power_connected"] {
        let gate = gate(&report, name);
        assert_ne!(gate.status(), Status::Pass, "{name}");
        assert!(
            has(gate, Status::Unverified, "layer_unmapped", "u_inv0/A"),
            "{name}"
        );
    }

    // An unplaced component's pins are at no point to ask about.
    edit(&dir, "routed.def", INV0, "- u_inv0 LC_INV_2 ;");
    let report = check::run(&stack_request(&dir, LAYOUT, NO_OPENROAD, STACK));
    for name in ["nets_routed", "power_connected"] {
        let gate = gate(&report, name);
        assert_ne!(gate.status(), Status::Pass, "{name}");
        assert!(
            has(gate, Status::Unverified, "pin_unplaced", "u_inv0/A"),
            "{name}"
        );
    }
}

#[test]
fn the_layout_is_judged_as_written() {
    if !with_tools() {
        return;
    }
    let dir = fixture("layout-as-written");
    routed_layouts(&dir);
    let before = std::fs::read(dir.join("layout/routed.gds")).expect("the layout");
    let report = check::run(&stack_request(&dir, LAYOUT, NO_OPENROAD, STACK));
    let after = std::fs::read(dir.join("layout/routed.gds")).expect("the layout");
    assert_eq!(before, after, "the checker altered the layout");
    let written: Vec<_> = std::fs::read_dir(dir.join("layout"))
        .expect("the layout directory")
        .map(|entry| entry.expect("an entry").file_name())
        .collect();
    assert_eq!(written.len(), 4, "the checker left a file: {written:?}");
    assert!(report
        .files
        .iter()
        .any(|file| file.role == "submission_gds" && file.sha256.is_some()));
}

#[test]
fn the_stack_is_validated() {
    let dir = Path::new(".");
    let full = std::fs::read_to_string(format!("{FIXTURE}/request.json")).expect("the request");
    let m1 = r#"{"name": "M1", "layer": [1, 0]}"#;
    let parsed = check::parse_request(
        &with(
            &full,
            r#""stack": {"conductors": [{"name": "M1", "layer": [1, 0]}, {"name": "M2", "layer": [3, 0]}], "vias": [{"name": "V1", "layer": [2, 0], "between": ["M1", "M2"]}], "top": "chip", "timeout_s": 10}"#,
        ),
        Path::new("/base"),
    )
    .expect("the request reads");
    let stack = parsed.stack.as_ref().expect("the stack");
    assert_eq!(stack.conductors.len(), 2);
    assert_eq!(stack.conductors[1].name, "M2");
    assert_eq!(stack.conductors[1].layer, [3, 0]);
    assert_eq!(stack.vias[0].between, ["M1".to_owned(), "M2".to_owned()]);
    assert_eq!(stack.vias[0].layer, [2, 0]);
    assert_eq!((stack.top.as_deref(), stack.timeout_s), (Some("chip"), 10));
    assert_eq!(
        check::parse_request(&full, dir)
            .expect("the request reads")
            .stack,
        None
    );
    for (text, complaint) in [
        (
            with(&full, r#""stack": {"conductors": []}"#),
            "at least one layer",
        ),
        (
            with(&full, r#""stack": {"vias": []}"#),
            "at least one layer",
        ),
        (
            with(
                &full,
                r#""stack": {"conductors": [{"name": "M1", "layer": 1}]}"#,
            ),
            "layer and a datatype",
        ),
        (
            with(
                &full,
                r#""stack": {"conductors": [{"name": "M1", "layer": [1, 70000]}]}"#,
            ),
            "0 to 65535",
        ),
        (
            with(
                &full,
                r#""stack": {"conductors": [{"name": "M1", "layer": [1, 0]}, {"name": "M1", "layer": [3, 0]}]}"#,
            ),
            "named twice",
        ),
        (
            with(
                &full,
                r#""stack": {"conductors": [{"name": "M1", "layer": [1, 0]}], "vias": [{"name": "V1", "layer": [2, 0], "between": ["M1", "M3"]}]}"#,
            ),
            "no conductor is named",
        ),
        (
            with(
                &full,
                r#""stack": {"conductors": [{"name": "M1", "layer": [1, 0]}], "vias": [{"name": "V1", "layer": [2, 0], "between": ["M1", "M1"]}]}"#,
            ),
            "to itself",
        ),
        (
            with(
                &full,
                &format!(r#""stack": {{"conductors": [{m1}], "deck": "x"}}"#),
            ),
            "unknown key",
        ),
        (
            with(
                &full,
                &format!(r#""stack": {{"conductors": [{m1}], "timeout_s": 0}}"#),
            ),
            "timeout_s",
        ),
        (
            with(
                &full,
                r#""stack": {"conductors": [{"name": "M,1", "layer": [1, 0]}]}"#,
            ),
            "no comma",
        ),
        (
            with(
                &full,
                r#""stack": {"conductors": [{"name": "", "layer": [1, 0]}]}"#,
            ),
            "non-empty string",
        ),
    ] {
        let error = check::parse_request(&text, dir).expect_err(complaint);
        assert!(error.contains(complaint), "{error}");
    }
}

/// Whether `klt` and a standalone `klayout` answer their version flags, after
/// [`with_tools`]: a deck named by file runs through the application.
fn with_klayout() -> bool {
    let ready = with_tools()
        && Command::new("klayout")
            .arg("-v")
            .output()
            .is_ok_and(|output| output.status.success());
    if !ready {
        eprintln!(
            "SKIPPED: this test needs klt and a standalone klayout on PATH and they are not installed"
        );
    }
    ready
}

/// The default KLayout DRC deck of an installed sky130A, as `klt pdk decks`
/// resolves it, or `None` without one.
fn sky130_deck() -> Option<PathBuf> {
    let output = Command::new("klt")
        .args(["pdk", "decks", "--pdk", "sky130A", "--format", "json"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    // Each deck's `path` is written before its other members, so the text
    // from one path to the next describes one deck. The LVS runset is a
    // default too, so the kind decides.
    text.split("\"path\": \"")
        .skip(1)
        .find(|deck| deck.contains("\"kind\": \"lydrc\"") && deck.contains("\"is_default\": true"))
        .and_then(|deck| deck.split('"').next())
        .map(PathBuf::from)
}

/// The details of a gate's first check, as `(name, value)`.
fn details(gate: &Gate) -> Vec<(&'static str, &str)> {
    gate.checks[0]
        .details
        .iter()
        .map(|(name, value)| (*name, value.as_str()))
        .collect()
}

/// The `drc` member naming the deck `deck` by file, which runs on
/// `--engine klayout`. A PDK deck takes longer than the 300 s default.
fn native_deck(deck: &str) -> String {
    format!(r#", "drc": {{"deck_file": "{deck}", "timeout_s": 600}} "#)
}

#[test]
fn a_deck_file_runs_end_to_end_on_the_klayout_engine() {
    if !with_klayout() {
        return;
    }
    let dir = fixture("deck-file");
    layouts(&dir);
    std::fs::copy(
        format!("{FIXTURE}/layout/met1.drc"),
        dir.join("layout").join("met1.drc"),
    )
    .expect("the deck copies");
    let deck = native_deck("layout/met1.drc");
    let crowded = dir.join("layout").join("met1_crowded.gds");
    let before = std::fs::read(&crowded).expect("the layout");
    let report = check::run(&layout_request(
        &dir,
        r#", "gds": "layout/met1_crowded.gds""#,
        &deck,
        "",
    ));
    let drc = gate(&report, "drc_clean");
    assert_eq!(drc.status(), Status::Fail, "{:?}", drc.checks);
    assert!(has(drc, Status::Fail, "drc_violation", "met1.space.1"));
    assert_eq!(
        drc.checks[0].findings[0].message,
        "met1.space.1: met1.space.1 in top at (1000 0)-(1050 1000) DBU"
    );
    assert_eq!(drc.checks[0].counts, [("violations", 1)]);
    assert_eq!(report.verdict(), Status::Fail);
    assert_eq!(
        before,
        std::fs::read(&crowded).expect("the layout"),
        "the checker altered the layout"
    );
    let left: Vec<_> = std::fs::read_dir(dir.join("layout"))
        .expect("the layout directory")
        .map(|entry| entry.expect("an entry").file_name())
        .collect();
    assert_eq!(left.len(), 3, "a file was left beside the layout: {left:?}");
    let json = report.to_json();
    assert!(!json.contains(&dir.display().to_string()), "{json}");

    // A deck `klt` cannot read says nothing about what it covered, so a run
    // that found nothing leaves the gate unverified.
    let report = check::run(&layout_request(
        &dir,
        r#", "gds": "layout/met1_spaced.gds""#,
        &deck,
        "",
    ));
    let drc = gate(&report, "drc_clean");
    assert_eq!(drc.status(), Status::Unverified, "{:?}", drc.checks);
    assert!(has(drc, Status::Unverified, "coverage_unknown", "klt drc"));
    assert_eq!(codes(drc, Status::Fail, "drc_violation"), 0);
    let found = details(drc);
    for (name, value) in [
        ("deck", "met1.drc"),
        ("deck_released", "false"),
        // The digest of `layout/met1.drc`.
        (
            "deck_hash",
            "sha256:566503fecbaebe92a6b9d0e15873714a028df9f14e580e1590632dd873f9159d",
        ),
        ("rules_checked", "0"),
        ("layers_without_rules", "0"),
    ] {
        assert!(found.contains(&(name, value)), "{name}: {found:?}");
    }
    for name in [
        "klt_version",
        "klayout_version",
        "klayout_module_version",
        "klayout_version_mismatch",
    ] {
        assert!(
            found.iter().any(|(found, _)| *found == name),
            "{name}: {found:?}"
        );
    }
    assert_ne!(report.verdict(), Status::Fail);
}

#[test]
fn a_pdk_drc_deck_runs_end_to_end() {
    if !with_klayout() {
        return;
    }
    let Some(deck) = sky130_deck() else {
        eprintln!("SKIPPED: no sky130A install has a KLayout DRC deck");
        return;
    };
    let dir = fixture("pdk-deck");
    layouts(&dir);
    std::fs::copy(&deck, dir.join("layout").join("sky130A.lydrc")).expect("the PDK deck copies");
    let deck = native_deck("layout/sky130A.lydrc");
    let report = check::run(&layout_request(
        &dir,
        r#", "gds": "layout/met1_crowded.gds""#,
        &deck,
        "",
    ));
    let drc = gate(&report, "drc_clean");
    assert_eq!(drc.status(), Status::Fail, "{:?}", drc.checks);
    assert!(has(drc, Status::Fail, "drc_violation", "m1.2"));
    assert_eq!(drc.checks[0].counts, [("violations", 1)]);
    assert!(details(drc).contains(&("deck", "sky130A.lydrc")));

    let report = check::run(&layout_request(
        &dir,
        r#", "gds": "layout/met1_spaced.gds""#,
        &deck,
        "",
    ));
    let drc = gate(&report, "drc_clean");
    assert_eq!(drc.status(), Status::Unverified, "{:?}", drc.checks);
    assert!(has(drc, Status::Unverified, "coverage_unknown", "klt drc"));
}

#[test]
fn a_deck_file_that_writes_no_report_is_unverified() {
    if !with_klayout() {
        return;
    }
    let dir = fixture("deck-no-report");
    layouts(&dir);
    std::fs::write(
        dir.join("layout").join("silent.drc"),
        "source($input)\ninput(68, 20).space(0.14.um).output(\"met1.space.1\", \"Met1 spacing < 0.14\")\n",
    )
    .expect("the deck writes");
    let report = check::run(&layout_request(
        &dir,
        r#", "gds": "layout/met1_crowded.gds""#,
        &native_deck("layout/silent.drc"),
        "",
    ));
    let drc = gate(&report, "drc_clean");
    assert_eq!(drc.status(), Status::Unverified, "{:?}", drc.checks);
    assert!(has(drc, Status::Unverified, "tool_failed", "klt drc"));
    let message = &drc.checks[0].findings[0].message;
    // `klt` quotes the application's own error, which is what explains
    // why no report was written; the deck is named as the request names it.
    assert!(
        message.contains("silent.drc") && message.contains("TypeError"),
        "{message}"
    );
    assert_eq!(codes(drc, Status::Fail, "drc_violation"), 0);
    assert!(report
        .files
        .iter()
        .any(|file| file.role == "drc_deck" && file.sha256.is_some()));
    let json = report.to_json();
    assert!(!json.contains(&dir.display().to_string()), "{json}");
}

#[test]
fn the_request_names_its_layout_and_deck_or_refuses() {
    let dir = Path::new(".");
    let full = std::fs::read_to_string(format!("{FIXTURE}/request.json")).expect("the request");
    let with_gds = with(&full, r#""drc": {"deck": "sky130"}"#);
    let with_gds = with_gds.replace(
        r#""def": "routed.def""#,
        r#""def": "routed.def", "gds": "layout/met1_spaced.gds""#,
    );
    let parsed = check::parse_request(&with_gds, Path::new("/base")).expect("the request reads");
    assert_eq!(parsed.files.len(), 8);
    assert_eq!(parsed.files[7].role, "submission_gds");
    assert_eq!(
        parsed.files[7].path,
        PathBuf::from("/base/layout/met1_spaced.gds")
    );
    assert!(
        matches!(parsed.drc.as_ref().map(|drc| &drc.deck), Some(check::Deck::Curated(name)) if name == "sky130")
    );
    assert_eq!(parsed.drc.as_ref().map(|drc| drc.timeout_s), Some(300));
    let native = with(
        &full,
        r#""drc": {"deck_file": "deck.drc", "top": "chip", "timeout_s": 10}"#,
    );
    let parsed = check::parse_request(&native, Path::new("/base")).expect("the request reads");
    assert_eq!(parsed.files.len(), 8);
    assert_eq!(parsed.files[7].role, "drc_deck");
    assert!(
        matches!(&parsed.drc.as_ref().expect("drc").deck, check::Deck::Native { path, name } if path == "/base/deck.drc" && name == "deck.drc")
    );
    assert_eq!(
        parsed.drc.as_ref().map(|drc| drc.top.as_deref()),
        Some(Some("chip"))
    );
    for (text, complaint) in [
        (
            with(&full, r#""drc": {"deck": "sky130", "deck_file": "x.drc"}"#),
            "not both",
        ),
        (with(&full, r#""drc": {"top": "chip"}"#), "deck must be"),
        (
            with(&full, r#""drc": {"deck": "sky130", "engien": "klayout"}"#),
            "unknown key",
        ),
        (
            with(&full, r#""drc": {"deck": "sky130", "timeout_s": 0}"#),
            "timeout_s",
        ),
        (
            with(&full, r#""drc": {"deck": "sky130", "top": ""}"#),
            "top must be",
        ),
        (
            full.replace(
                r#""netlist": "output.v""#,
                r#""netlist": "output.v", "gds": """#,
            ),
            "must name a file",
        ),
        (
            with(&full, r#""tools": {"openroad": {"binary": 1}}"#),
            "binary must be a string",
        ),
    ] {
        let error = check::parse_request(&text, dir).expect_err(complaint);
        assert!(error.contains(complaint), "{error}");
    }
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
                 "submission": {{ "def": "routed.def", "netlist": "output.v" }}
                 , "tools": {{"yosys": {{"binary": "{scripts}/failing-yosys.sh"}},
                              "klt": {{"binary": "ariadne-no-klt"}},
                              "openroad": {{"binary": "ariadne-no-openroad"}}}} }}"#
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

/// An instance that drives nothing is still an instance: a DEF that lacks it
/// disagrees with the netlist. An antenna diode is such a cell.
#[test]
fn a_cell_that_drives_nothing_is_still_compared() {
    if !with_tools() {
        return;
    }
    let dir = fixture("dangling");
    edit(
        &dir,
        "output.v",
        "endmodule",
        "  LC_INV_1 u_tail (.A(n2));\nendmodule",
    );
    let report = check::run(&request(&dir, "", ""));
    assert!(has(
        gate(&report, "def_netlist_agree"),
        Status::Fail,
        "instance_missing_from_def",
        "u_tail"
    ));
}

/// Gives every cell of the fixture copy in `dir` the well supply pins `VPB`
/// on `nwell` and `VNB` on `pwell`, netted to `VPWR` and `VGND`. The layouts
/// draw no wells, as `klt components` is never asked about them.
fn well_pins(dir: &Path) {
    edit(
        dir,
        "technology.lef",
        "LAYER M1\n  TYPE ROUTING ;",
        "LAYER nwell\n  TYPE MASTERSLICE ;\nEND nwell\nLAYER pwell\n  TYPE MASTERSLICE ;\nEND pwell\nLAYER M1\n  TYPE ROUTING ;",
    );
    let pin = |name: &str, purpose: &str, layer: &str| {
        format!("  PIN {name}\n    DIRECTION INOUT ;\n    USE {purpose} ;\n    PORT\n      LAYER {layer} ;\n        RECT 0 0 1.0 0.1 ;\n    END\n  END {name}\n")
    };
    edit(
        dir,
        "cells.lef",
        "  PIN VPWR\n",
        &format!(
            "{}{}  PIN VPWR\n",
            pin("VPB", "POWER", "nwell"),
            pin("VNB", "GROUND", "pwell")
        ),
    );
    for (net, well) in [("VPWR", "VPB"), ("VGND", "VNB")] {
        edit(
            dir,
            "routed.def",
            &format!("- {net} ( u_cap0 {net} )"),
            &format!("- {net} ( * {well} ) ( u_cap0 {net} )"),
        );
    }
}

/// [`STACK`] with `wells` as its `wells` member.
fn well_stack(wells: &str) -> String {
    STACK.replace(r#""vias""#, &format!(r#""wells": {wells}, "vias""#))
}

const WELLS: &str = r#"["nwell", "pwell"]"#;

/// The unverified `layer_unmapped` subjects of a gate.
fn unmapped(gate: &Gate) -> Vec<&str> {
    findings(gate)
        .into_iter()
        .filter(|(_, code, _)| *code == "layer_unmapped")
        .map(|(_, _, subject)| subject)
        .collect()
}

/// A count of a gate's layout part.
fn layout_count(gate: &Gate, name: &str) -> Option<usize> {
    let part = &gate.checks[1];
    assert_eq!(part.name, "klt_components");
    part.counts
        .iter()
        .find(|count| count.0 == name)
        .map(|count| count.1)
}

// The three tests below need no tool: which pins get a probe is settled
// before `klt` runs, and its absence is one more finding.

#[test]
fn only_supply_pins_on_named_masterslice_wells_are_set_aside() {
    let dir = fixture("wells-narrow");
    well_pins(&dir);
    let run = |stack: &str| check::run(&stack_request(&dir, LAYOUT, NO_KLT, stack));
    routed_layouts(&dir);

    let report = run(&well_stack(WELLS));
    for name in ["nets_routed", "power_connected"] {
        let gate = gate(&report, name);
        assert!(unmapped(gate).is_empty(), "{:?}", gate.checks);
        assert_eq!(layout_count(gate, "well_pins_set_aside"), Some(14));
        assert_eq!(layout_count(gate, "well_shapes_set_aside"), Some(14));
    }

    // Nothing is set aside that the request does not name.
    let report = run(STACK);
    let power = gate(&report, "power_connected");
    assert!(unmapped(power).contains(&"u_inv0/VPB"));
    assert_eq!(layout_count(power, "well_pins_set_aside"), None);
    let report = run(&well_stack(r#"["nwell"]"#));
    let power = gate(&report, "power_connected");
    assert!(unmapped(power).contains(&"u_inv0/VNB"));
    assert!(!unmapped(power).contains(&"u_inv0/VPB"));

    // A supply pin on unmapped metal, even metal named as a well.
    let m1_only = r#", "stack": { "conductors": [{"name": "M1", "layer": [1, 0]}], "wells": ["nwell", "pwell", "M2"] } "#;
    let report = run(m1_only);
    for name in ["nets_routed", "power_connected"] {
        let gate = gate(&report, name);
        assert_eq!(gate.status(), Status::Unverified);
        assert!(unmapped(gate).contains(&"u_inv0/VPWR"), "{:?}", gate.checks);
    }

    // A signal pin on a well layer: pin `A`, the first of `LC_INV_2`.
    let cells = std::fs::read_to_string(dir.join("cells.lef")).expect("the cells");
    let (before, cell) = cells.split_once("MACRO LC_INV_2").expect("the cell");
    let cell = cell.replacen("LAYER M1 ;", "LAYER nwell ;", 1);
    std::fs::write(
        dir.join("cells.lef"),
        format!("{before}MACRO LC_INV_2{cell}"),
    )
    .expect("the cells write");
    let report = run(&well_stack(WELLS));
    let routed = gate(&report, "nets_routed");
    assert_eq!(routed.status(), Status::Unverified);
    assert_eq!(unmapped(routed), ["u_inv0/A"]);
}

#[test]
fn a_well_pin_no_supply_net_names_still_fails_the_def_check() {
    let dir = fixture("wells-unnamed");
    well_pins(&dir);
    routed_layouts(&dir);
    edit(&dir, "routed.def", "( * VPB ) ", "");
    let report = check::run(&stack_request(&dir, LAYOUT, NO_KLT, &well_stack(WELLS)));
    let power = gate(&report, "power_connected");
    assert_eq!(power.status(), Status::Fail);
    assert!(has(
        power,
        Status::Fail,
        "power_pin_disconnected",
        "u_inv0/VPB"
    ));
    assert_eq!(codes(power, Status::Fail, "power_pin_disconnected"), 7);
}

#[test]
fn a_well_that_is_also_a_conductor_is_refused() {
    let full = std::fs::read_to_string(format!("{FIXTURE}/request.json")).expect("the request");
    for (wells, complaint) in [
        (r#""nwell""#, "must be an array"),
        (r#"[""]"#, "must name LEF layers"),
        (r#"["nwell", "nwell"]"#, "named twice"),
        (r#"["M1"]"#, "both a conductor and a well"),
    ] {
        let text = with(
            &full,
            &format!(
                r#""stack": {{"conductors": [{{"name": "M1", "layer": [1, 0]}}], "wells": {wells}}}"#
            ),
        );
        let error = check::parse_request(&text, Path::new(".")).expect_err(complaint);
        assert!(error.contains(complaint), "{error}");
    }
}

#[test]
fn a_layout_with_well_pins_passes_with_the_wells_set_aside() {
    if !with_tools() {
        return;
    }
    let dir = fixture("wells-pass");
    well_pins(&dir);
    routed_layouts(&dir);
    let request = stack_request(&dir, LAYOUT, NO_OPENROAD, &well_stack(WELLS));
    let report = check::run(&request);
    for name in ["nets_routed", "power_connected"] {
        let gate = gate(&report, name);
        assert_eq!(gate.status(), Status::Pass, "{:?}", gate.checks);
        assert_eq!(layout_count(gate, "well_pins_set_aside"), Some(14));
        assert_eq!(layout_count(gate, "found"), Some(33));
    }
    assert_eq!(report.to_json(), check::run(&request).to_json());
}

#[test]
fn a_pin_with_metal_and_well_shapes_keeps_its_metal_probed() {
    if !with_tools() {
        return;
    }
    let dir = fixture("wells-hybrid");
    well_pins(&dir);
    routed_layouts(&dir);
    // `LC_BUF_1` also draws `VPB` in metal, on its `VPWR` rail.
    let cells = std::fs::read_to_string(dir.join("cells.lef")).expect("the cells");
    let (before, buffer) = cells.split_once("MACRO LC_BUF_1").expect("the cell");
    let buffer = buffer.replacen(
        "LAYER nwell ;\n        RECT 0 0 1.0 0.1 ;\n",
        "LAYER nwell ;\n        RECT 0 0 1.0 0.1 ;\n      LAYER M2 ;\n        RECT 0 0.15 1.0 0.30 ;\n",
        1,
    );
    std::fs::write(
        dir.join("cells.lef"),
        format!("{before}MACRO LC_BUF_1{buffer}"),
    )
    .expect("the cells write");

    let run = |gds: &str| check::run(&stack_request(&dir, gds, NO_OPENROAD, &well_stack(WELLS)));
    let report = run(LAYOUT);
    let power = gate(&report, "power_connected");
    assert_eq!(power.status(), Status::Pass, "{:?}", power.checks);
    assert_eq!(layout_count(power, "probes"), Some(34));
    assert_eq!(layout_count(power, "well_pins_set_aside"), Some(13));
    assert_eq!(layout_count(power, "well_shapes_set_aside"), Some(14));

    let report = run(r#", "gds": "layout/routed_power.gds""#);
    let power = gate(&report, "power_connected");
    assert_eq!(power.status(), Status::Fail);
    for pin in ["u_buf0/VPWR", "u_buf0/VPB"] {
        assert!(
            has(power, Status::Fail, "power_pin_unreached", pin),
            "{pin}"
        );
    }
}

/// The fixture with `+ SOURCE` on a component and a placement blockage away
/// from every cell, in both the floorplan and the submission.
fn blocked(name: &str) -> PathBuf {
    let dir = fixture(name);
    for file in ["floorplan.def", "output.def"] {
        edit(
            &dir,
            file,
            "END DESIGN",
            "BLOCKAGES 1 ;\n    - PLACEMENT RECT ( 0 0 ) ( 10 10 ) ;\nEND BLOCKAGES\nEND DESIGN",
        );
    }
    edit(
        &dir,
        "output.def",
        "LC_INV_2 +",
        "LC_INV_2 + SOURCE TIMING +",
    );
    dir
}

#[test]
fn a_def_with_blockages_and_component_options_is_judged() {
    if !with_tools() {
        return;
    }
    let dir = blocked("blockages");
    let report = check::run(&request(&dir, "", ""));
    for name in ["inputs_unchanged", "def_netlist_agree"] {
        let gate = gate(&report, name);
        assert_eq!(gate.status(), Status::Pass, "{:?}", gate.checks);
    }
}

#[test]
fn a_removed_or_shrunk_blockage_fails_inputs_unchanged() {
    if !with_tools() {
        return;
    }
    for (name, to) in [
        ("blockage-shrunk", "( 0 0 ) ( 10 9 )"),
        ("blockage-softened", "+ SOFT RECT ( 0 0 ) ( 10 10 )"),
    ] {
        let dir = blocked(name);
        let from = if name == "blockage-shrunk" {
            "( 0 0 ) ( 10 10 )"
        } else {
            "RECT ( 0 0 ) ( 10 10 )"
        };
        edit(&dir, "output.def", from, to);
        let report = check::run(&request(&dir, "", ""));
        assert!(
            has(
                gate(&report, "inputs_unchanged"),
                Status::Fail,
                "blockage_missing",
                "PLACEMENT"
            ),
            "{:?}",
            gate(&report, "inputs_unchanged").checks
        );
    }
}

#[test]
fn a_failed_run_is_listed_before_the_pins_that_got_no_probe() {
    // Needs no tool: the stack maps `M2` alone, so every cell pin on `M1`
    // gets no probe, and there is no `klt` to run.
    let dir = fixture("crowded-out");
    routed_layouts(&dir);
    let stack = r#", "stack": { "conductors": [{"name": "M2", "layer": [3, 0]}] } "#;
    let run = |max: usize| {
        let tools = format!(r#"{NO_KLT}, "max_findings": {max} "#);
        check::run(&stack_request(&dir, LAYOUT, &tools, stack))
    };
    let whole = run(1000);
    for name in ["nets_routed", "power_connected"] {
        let part = &gate(&whole, name).checks[1];
        let unprobed = part.findings.len() - 1;
        assert!(unprobed > 1, "{part:?}");
        assert_eq!(part.omitted, 0);
        for max in [1, 2] {
            let report = run(max);
            let short = &gate(&report, name).checks[1];
            assert_eq!(short.findings.len(), max);
            assert_eq!(short.findings[0].code, "tool_missing");
            // Every finding left out is counted, not only the first.
            assert_eq!(short.omitted, unprobed + 1 - max);
            assert_eq!(short.counts, [("pins_unprobed", unprobed)]);
            assert_eq!(short.status(), Status::Unverified);
            assert_eq!(report.to_json(), run(max).to_json());
        }
    }
}

/// Draws the `CLK` pin of `LC_DFF_1` as `copies` rectangles in one place. Its
/// net is the first the DEF writes, so every later probe comes after them.
fn many_shapes(dir: &Path, copies: usize) {
    let path = dir.join("cells.lef");
    let cells = std::fs::read_to_string(&path).expect("the cells");
    let (before, cell) = cells.split_once("MACRO LC_DFF_1").expect("the cell");
    let (head, pin) = cell.split_once("PIN CLK").expect("the pin");
    let (port, rest) = pin.split_once("RECT ").expect("its rectangle");
    let (rect, rest) = rest.split_once(';').expect("the rectangle's end");
    let rects = format!("RECT {rect};\n        ").repeat(copies);
    let text = format!("{before}MACRO LC_DFF_1{head}PIN CLK{port}{rects}RECT {rect};{rest}");
    std::fs::write(&path, text).expect("the cells write");
}

#[test]
fn defects_past_the_twenty_thousandth_probe_are_still_judged() {
    if !with_tools() {
        return;
    }
    let dir = fixture("many-probes");
    routed_layouts(&dir);
    many_shapes(&dir, 20_000);
    let run = |gds: &str| {
        let gds = format!(r#", "gds": "layout/{gds}.gds""#);
        check::run(&stack_request(&dir, &gds, NO_OPENROAD, STACK))
    };

    let report = run("routed");
    for name in ["nets_routed", "power_connected"] {
        let gate = gate(&report, name);
        assert_eq!(gate.status(), Status::Pass, "{:?}", gate.checks);
        let counts = &gate.checks[1].counts;
        assert!(counts.contains(&("probes", 20_033)), "{counts:?}");
        assert!(counts.contains(&("found", 20_033)), "{counts:?}");
    }
    assert_eq!(report.to_json(), run("routed").to_json());

    let report = run("routed_open");
    let routed = gate(&report, "nets_routed");
    assert!(has(routed, Status::Fail, "net_open", "n_4"));
    let report = run("routed_short");
    let routed = gate(&report, "nets_routed");
    assert!(has(routed, Status::Fail, "net_short", "n_2"));
    assert!(has(routed, Status::Fail, "net_short", "n_3"));
    let report = run("routed_power");
    let power = gate(&report, "power_connected");
    assert!(has(
        power,
        Status::Fail,
        "power_pin_unreached",
        "u_buf0/VPWR"
    ));
}

/// The subjects `def_geometry` fails with `code` in the gate `name`.
fn drawn<'a>(report: &'a Report, name: &str, code: &str) -> Vec<&'a str> {
    gate(report, name)
        .checks
        .iter()
        .filter(|part| part.name == "def_geometry")
        .flat_map(|part| &part.findings)
        .filter(|finding| finding.status == Status::Fail && finding.code == code)
        .map(|finding| finding.subject.as_str())
        .collect()
}

#[test]
fn def_wiring_that_names_every_pin_and_does_not_reach_it_fails() {
    let dir = fixture("unjoined");
    let report = check::run(&request_on(&dir, "routed_unjoined.def", NO_OPENROAD, ""));
    for name in ["nets_routed", "power_connected"] {
        assert_eq!(gate(&report, name).checks[0].status(), Status::Pass);
        assert_eq!(gate(&report, name).status(), Status::Fail);
    }
    assert_eq!(drawn(&report, "nets_routed", "net_open"), [""; 0]);
    assert_eq!(
        drawn(&report, "power_connected", "net_open"),
        ["VPWR", "VGND"]
    );
    // Six pairs of nets: clk/n_0, clk/n_3, n_0/n_3, n_2/VPWR, n_2/VGND and
    // n_5/VGND.
    assert_eq!(
        drawn(&report, "nets_routed", "net_short"),
        ["clk", "n_0", "n_2", "n_3", "n_5"]
    );
    assert_eq!(
        drawn(&report, "power_connected", "power_net_short"),
        ["VPWR", "VGND"]
    );
}

#[test]
fn faults_seeded_in_the_repaired_def_fail_the_supplies() {
    // The strap of VPWR stops one unit short of the capacitor's pin.
    let dir = fixture("supply-open");
    edit(&dir, "routed.def", "( 10000 7950 )", "( 9999 7950 )");
    let report = check::run(&request_on(&dir, "routed.def", NO_OPENROAD, ""));
    assert_eq!(drawn(&report, "power_connected", "net_open"), ["VPWR"]);
    assert_eq!(gate(&report, "nets_routed").status(), Status::Pass);

    // A bar of VGND over the via of n_1.
    let dir = fixture("supply-short-routed");
    edit(
        &dir,
        "routed.def",
        "NEW M2 150 ( 3000 675 ) ( 10200 675 )",
        "NEW M2 150 ( 3000 675 ) ( 10200 675 )\n      NEW M2 100 ( 3775 1500 ) ( 3775 675 )",
    );
    let report = check::run(&request_on(&dir, "routed.def", NO_OPENROAD, ""));
    assert!(drawn(&report, "nets_routed", "net_short").contains(&"n_1"));
    assert_eq!(
        drawn(&report, "power_connected", "power_net_short"),
        ["VGND"]
    );
}

#[test]
fn a_supply_wildcard_is_expanded_before_its_metal_is_judged() {
    let dir = fixture("drawn-wildcard");
    let explicit = [
        "u_cap0", "u_inv0", "u_dff0", "u_dff1", "u_buf0", "u_inv2", "u_fill0",
    ]
    .map(|component| format!("( {component} VPWR )"))
    .join(" ");
    edit(&dir, "routed.def", &explicit, "( * VPWR )");
    let report = check::run(&request_on(&dir, "routed.def", NO_OPENROAD, ""));
    assert_eq!(gate(&report, "power_connected").status(), Status::Pass);
    edit(&dir, "routed.def", "( 10000 7950 )", "( 9999 7950 )");
    let report = check::run(&request_on(&dir, "routed.def", NO_OPENROAD, ""));
    assert_eq!(drawn(&report, "power_connected", "net_open"), ["VPWR"]);
}
