//! The stage commands on the committed fixtures. `ariadne-repair` is held to
//! the library on the fixtures of the repair tests, and a flow runs through
//! `place`, `repair`, `cts` and `route`. `ariadne-place`,
//! `ariadne-cts` and `ariadne-route` each read a technology LEF beside a
//! separate cell LEF and a DEF, and write the DEF and the report that the
//! library call writes on the same inputs, byte for byte; a second run
//! repeats them; the flow goes from file to file, `place` then `cts`. A
//! stage that refuses the design prints its typed error, writes nothing and
//! leaves what was there; an output that cannot be written leaves no file
//! of the run; an input that does not read and a usage error are told apart
//! by their exit status.

use ariadne_pnr::cts::buffer::{insert, BufferError, Request};
use ariadne_pnr::cts::request::{RequestError, REQUEST_SCHEMA};
use ariadne_pnr::cts::Wire;
use ariadne_pnr::def::{self, RouteStatus};
use ariadne_pnr::gds::{self, LayerMap};
use ariadne_pnr::lef;
use ariadne_pnr::legalize;
use ariadne_pnr::place::detail::{improve, DetailOptions};
use ariadne_pnr::place::global::{place, GlobalPlaceOptions};
use ariadne_pnr::repair::request::{
    RequestError as RepairRequestError, REQUEST_SCHEMA as REPAIR_SCHEMA,
};
use ariadne_pnr::repair::{repair, Guidance, RepairOptions, SlewDriver, SlewOptions};
use ariadne_pnr::route::detailed::Options as DetailedOptions;
use ariadne_pnr::route::flow::{self, Options as RouteOptions};
use ariadne_pnr::route::global::Schedule;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const CTS_TECH: &str = "tests/fixtures/cts/technology.lef";
const CTS_CELLS: &str = "tests/fixtures/cts/macros.lef";
const CTS_DESIGN: &str = "tests/fixtures/cts/design.def";
const CTS_REQUEST: &str = "tests/fixtures/cts/request.json";
const ROUTED_TECH: &str = "tests/fixtures/sky130_like/technology.lef";
const ROUTED_CELLS: &str = "tests/fixtures/routed/macros.lef";
const ROUTED_DESIGN: &str = "tests/fixtures/routed/design.def";
const ROUTED_TIGHT: &str = "tests/fixtures/routed/tight.def";
const REQUEST: &str = include_str!("fixtures/cts/request.json");

/// The members of the request document, as the fixture spells them, for the
/// cases that replace one whole member. The test holds the fixture to them.
const WIRE: &str = r#""wire": { "resistance_ohm_per_dbu": 1.0, "capacitance_ff_per_dbu": 0.0001 }"#;
const BUFFERS: &str = r#""buffers": [
    {
      "cell": "CtsBuf",
      "input": "A",
      "output": "Z",
      "input_capacitance_ff": 1.0,
      "drive_resistance_ohm": 1.0,
      "intrinsic_delay_fs": 10.0,
      "max_load_ff": 6.0
    },
    {
      "cell": "CtsBufStrong",
      "input": "A",
      "output": "Z",
      "input_capacitance_ff": 2.0,
      "drive_resistance_ohm": 0.5,
      "intrinsic_delay_fs": 8.0,
      "max_load_ff": 20.0
    }
  ]"#;
const PINS: &str = r#""pin_capacitance_ff": [
    { "cell": "CtsFF", "pin": "CK", "capacitance_ff": 2.0 }
  ]"#;
const PORTS: &str = r#""port_capacitance_ff": [
    { "pin": "clk", "capacitance_ff": 2.0 }
  ]"#;

mod builders;
#[path = "cts/common.rs"]
mod common;
#[path = "repair/common.rs"]
mod repairs;

use common::{buffer, strong_buffer};

struct Run {
    status: i32,
    stdout: String,
    stderr: String,
}

/// The command line of one stage on a fixture, flag by flag.
struct CommandLine {
    binary: &'static str,
    args: Vec<PathBuf>,
}

impl CommandLine {
    /// `ariadne-place` on the CTS fixture's two LEFs and its DEF.
    fn place() -> Self {
        Self {
            binary: env!("CARGO_BIN_EXE_ariadne-place"),
            args: lef_def(&[CTS_TECH, CTS_CELLS], CTS_DESIGN),
        }
    }

    /// `ariadne-cts` on the CTS fixture's LEFs, DEF and request.
    fn cts(def: &Path) -> Self {
        Self {
            binary: env!("CARGO_BIN_EXE_ariadne-cts"),
            args: lef_def(&[CTS_TECH, CTS_CELLS], def),
        }
    }

    /// `ariadne-route` on the routing fixture's SKY130-like technology,
    /// its cell LEF and `def`.
    fn route(def: &Path) -> Self {
        Self {
            binary: env!("CARGO_BIN_EXE_ariadne-route"),
            args: lef_def(&[ROUTED_TECH, ROUTED_CELLS], def),
        }
    }

    /// Adds one argument.
    fn arg(mut self, value: impl Into<PathBuf>) -> Self {
        self.args.push(value.into());
        self
    }

    /// Adds a flag with its value.
    fn flag(self, flag: &str, value: impl Into<PathBuf>) -> Self {
        self.arg(flag).arg(value)
    }

    /// Adds `--def-out` and, unless `None`, `--output`.
    fn outputs(self, def_out: &Path, output: Option<&Path>) -> Self {
        let command = self.flag("--def-out", def_out);
        match output {
            Some(output) => command.flag("--output", output),
            None => command,
        }
    }

    fn run(&self) -> Run {
        let args: Vec<&Path> = self.args.iter().map(PathBuf::as_path).collect();
        let output: Output = Command::new(self.binary)
            .args(&args)
            .output()
            .unwrap_or_else(|error| panic!("{}: {error}", self.binary));
        Run {
            status: output
                .status
                .code()
                .unwrap_or_else(|| panic!("{} was killed by a signal", self.binary)),
            stdout: String::from_utf8(output.stdout).expect("stdout is UTF-8"),
            stderr: String::from_utf8(output.stderr).expect("stderr is UTF-8"),
        }
    }
}

fn lef_def(lefs: &[&str], def: impl AsRef<Path>) -> Vec<PathBuf> {
    let mut args: Vec<PathBuf> = Vec::new();
    for lef in lefs {
        args.extend([PathBuf::from("--lef"), PathBuf::from(lef)]);
    }
    args.extend([PathBuf::from("--def"), def.as_ref().to_path_buf()]);
    args
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ariadne-commands-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a temporary directory");
    dir
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// The names in `dir`, sorted.
fn entries(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// A technology LEF beside a cell LEF, as the commands read them.
fn library(technology: &str, cells: &str) -> lef::Technology {
    let mut library = lef::parse(&read(Path::new(technology))).expect("the technology LEF reads");
    lef::load_cells(&read(Path::new(cells)), &mut library).expect("the cell LEF reads");
    library
}

fn cts_library() -> lef::Technology {
    library(CTS_TECH, CTS_CELLS)
}

/// A DEF read with `def::validate`, as the commands read one.
fn read_design(path: impl AsRef<Path>, library: &lef::Technology) -> def::Design {
    def::validate(&read(path.as_ref()), library)
        .unwrap_or_else(|error| panic!("{}: {error}", path.as_ref().display()))
}

fn written(design: &def::Design) -> String {
    format!("{}\n", def::write(design).expect("the DEF writes"))
}

fn cts_request() -> Request {
    Request::parse_json(REQUEST).expect("the request reads")
}

#[test]
fn place_writes_what_the_library_writes_from_a_technology_and_a_cell_lef() {
    let dir = scratch("place");
    let def_out = dir.join("placed.def");
    let output = dir.join("place.json");
    let command = || {
        CommandLine::place()
            .flag("--seed", "7")
            .flag("--target-density", "0.9")
    };
    let global_out = dir.join("global.def");
    let run = command()
        .flag("--global-def-out", &global_out)
        .outputs(&def_out, Some(&output))
        .run();
    assert_eq!(run.status, 0, "{}", run.stderr);
    assert!(run.stdout.is_empty());

    let library = cts_library();
    let options = GlobalPlaceOptions {
        seed: 7,
        target_density: 0.9,
        ..GlobalPlaceOptions::default()
    };
    let placed =
        place(&read_design(CTS_DESIGN, &library), &library, &options).expect("the fixture places");
    assert_eq!(read(&def_out), written(&placed.legalized.design));
    let global = read_design(&global_out, &library);
    assert_eq!(
        global.components.len(),
        placed.legalized.design.components.len()
    );
    for (component, legalized) in global
        .components
        .iter()
        .zip(&placed.legalized.design.components)
    {
        assert_eq!(component.name, legalized.name);
        match (component.placement, legalized.placement) {
            (def::Placement::Placed(pos), def::Placement::Placed(legal)) => {
                let (x, y) = placed.global.targets[&component.name];
                assert_eq!(pos.location, (x.round() as i64, y.round() as i64));
                assert_eq!(pos.orientation, legal.orientation);
            }
            (a, b) => assert_eq!(a, b),
        }
    }
    let checked = legalize::verify(&placed.legalized.design, &library).unwrap();
    let report = format!("{}\n", placed.report_json(&checked));
    assert!(report.starts_with(r#"{"schema":"ariadne-pnr/global-place/3","#));
    assert!(report.contains(r#""legalization":{"cells":17,"obstacles":4,"#));
    let stats = &placed.legalized.stats;
    assert!(report.contains(&format!(
        r#""squared_displacement":{},"l1_displacement":{}"#,
        stats.squared_displacement, stats.l1_displacement
    )));
    assert!(report.contains(r#""verification":{"legal":true,"placed":21,"violations":0,"#));
    assert_eq!(read(&output), report);
    assert!(
        report.contains(r#""seed":7,"target_density":0.9,"#),
        "{report}"
    );

    // The DEF reads back legal, and the same command gives the same bytes.
    let read_back = read_design(&def_out, &library);
    assert!(legalize::verify(&read_back, &library).unwrap().is_legal());
    let again = scratch("place-again");
    let run = command()
        .outputs(&again.join("placed.def"), Some(&again.join("place.json")))
        .run();
    assert_eq!(run.status, 0, "{}", run.stderr);
    assert_eq!(read(&again.join("placed.def")), read(&def_out));
    assert_eq!(read(&again.join("place.json")), report);

    // Without an output the report goes to standard output.
    let run = command().outputs(&again.join("stdout.def"), None).run();
    assert_eq!((run.status, run.stderr.as_str()), (0, ""));
    assert_eq!(run.stdout, report);
    assert_eq!(read(&again.join("stdout.def")), read(&def_out));
}

#[test]
fn place_runs_detailed_placement_only_when_asked() {
    let dir = scratch("place-detail");
    let (def_out, output) = (dir.join("placed.def"), dir.join("place.json"));
    let run = CommandLine::place()
        .arg("--detailed-placement")
        .outputs(&def_out, Some(&output))
        .run();
    assert_eq!(run.status, 0, "{}", run.stderr);

    let library = cts_library();
    let placed = place(
        &read_design(CTS_DESIGN, &library),
        &library,
        &GlobalPlaceOptions::default(),
    )
    .expect("the fixture places");
    let improved = improve(
        &placed.legalized.design,
        &library,
        &DetailOptions::default(),
    )
    .expect("the placement improves");
    assert_eq!(read(&def_out), written(&improved.design));
    let checked = legalize::verify(&improved.design, &library).unwrap();
    let report = read(&output);
    assert_eq!(
        report,
        format!("{}\n", placed.report_json_with_detail(&checked, &improved))
    );
    assert!(report.contains(r#","detailed_placement":{"move_budget":2000000,"window":3,"#));

    // Without the flag the report has no entry of the pass, and is otherwise
    // the one the library writes.
    let run = CommandLine::place()
        .outputs(&dir.join("plain.def"), None)
        .run();
    assert_eq!(run.status, 0, "{}", run.stderr);
    assert!(!run.stdout.contains("detailed_placement"));

    let run = CommandLine::place()
        .flag("--detail-move-budget", "10")
        .outputs(&dir.join("refused.def"), None)
        .run();
    assert_eq!(run.status, 2, "{}", run.stderr);
    assert!(!dir.join("refused.def").exists());

    let run = CommandLine::place()
        .arg("--detailed-placement")
        .flag("--detail-move-budget", "0")
        .outputs(&dir.join("none.def"), None)
        .run();
    assert_eq!(run.status, 0, "{}", run.stderr);
    assert_eq!(
        read(&dir.join("none.def")),
        written(&placed.legalized.design)
    );
    assert!(run
        .stdout
        .contains(r#""stop":"move_budget","moves_tried":0,"#));
}

/// The pass may move a cell out of a `GUIDE` region; the report then counts
/// it where the written DEF has it.
#[test]
fn place_reports_guide_compliance_of_the_detailed_placement() {
    let dir = scratch("place-detail-guide");
    let (tech, cells) = (dir.join("tech.lef"), dir.join("cells.lef"));
    let input = dir.join("input.def");
    std::fs::write(
        &tech,
        "VERSION 5.8 ; UNITS DATABASE MICRONS 1000 ; END UNITS\n\
         LAYER m1 TYPE ROUTING ; DIRECTION HORIZONTAL ; PITCH 0.2 ; WIDTH 0.1 ; END m1\n\
         SITE unit SIZE 0.2 BY 2.0 ; CLASS CORE ; SYMMETRY Y ; END unit\n\
         END LIBRARY\n",
    )
    .unwrap();
    std::fs::write(
        &cells,
        "VERSION 5.8 ;\n\
         MACRO W1 CLASS CORE ; ORIGIN 0 0 ; SIZE 0.2 BY 2.0 ; SYMMETRY X Y ; SITE unit ;\n\
         PIN A DIRECTION INPUT ; PORT LAYER m1 ; RECT 0.0 0.9 0.2 1.1 ; END END A END W1\n\
         END LIBRARY\n",
    )
    .unwrap();
    std::fs::write(
        &input,
        "VERSION 5.8 ; DESIGN top ; UNITS DISTANCE MICRONS 1000 ;\n\
         DIEAREA ( 0 0 ) ( 2200 2000 ) ;\n\
         ROW r0 unit 0 0 N DO 11 BY 1 STEP 200 0 ;\n\
         REGIONS 1 ; - g ( 0 0 ) ( 2000 2000 ) + TYPE GUIDE ; END REGIONS\n\
         COMPONENTS 1 ; - c W1 + UNPLACED + REGION g ; END COMPONENTS\n\
         PINS 1 ; - p + NET p + LAYER m1 ( 0 0 ) ( 2 2 ) + PLACED ( 2099 999 ) N ; END PINS\n\
         NETS 1 ; - p ( PIN p ) ( c A ) ; END NETS\n\
         END DESIGN\n",
    )
    .unwrap();
    let def_out = dir.join("placed.def");
    let (tech, cells) = (tech.to_str().unwrap(), cells.to_str().unwrap());
    let command = CommandLine {
        binary: env!("CARGO_BIN_EXE_ariadne-place"),
        args: lef_def(&[tech, cells], &input),
    };
    let run = command
        .arg("--detailed-placement")
        .outputs(&def_out, None)
        .run();
    assert_eq!(run.status, 0, "{}", run.stderr);
    let library = library(tech, cells);
    let emitted = legalize::region_compliance(&read_design(&def_out, &library), &library).unwrap();
    assert_eq!((emitted.items[0].inside, emitted.items[0].outside), (0, 1));
    assert!(run
        .stdout
        .contains(&format!(r#""regions":{}"#, emitted.to_json())));
}

#[test]
fn cts_writes_what_the_library_writes_from_a_request_file() {
    // The document states every field of the request.
    let expected = Request {
        net: "clk".to_owned(),
        wire: Wire {
            resistance: 1.0,
            capacitance: 1e-4,
        },
        buffers: vec![
            buffer(6.0, 1.0, 1.0, 10.0),
            strong_buffer(20.0, 2.0, 0.5, 8.0),
        ],
        pin_capacitance_ff: [(("CtsFF".to_owned(), "CK".to_owned()), 2.0)]
            .into_iter()
            .collect(),
        port_capacitance_ff: [("clk".to_owned(), 2.0)].into_iter().collect(),
        max_transition_ps: None,
        source_slew: None,
    };
    assert_eq!(cts_request(), expected);

    let dir = scratch("cts");
    let def_out = dir.join("buffered.def");
    let output = dir.join("cts.json");
    let command = || CommandLine::cts(Path::new(CTS_DESIGN)).flag("--request", CTS_REQUEST);
    let run = command().outputs(&def_out, Some(&output)).run();
    assert_eq!(run.status, 0, "{}", run.stderr);
    assert!(run.stdout.is_empty());

    let library = cts_library();
    let design = read_design(CTS_DESIGN, &library);
    let buffered = insert(&design, &library, &expected).expect("the fixture buffers");
    assert_eq!(read(&def_out), written(&buffered.design));
    assert_eq!(read(&output), format!("{}\n", buffered.report.to_json()));
    // The clock port drives the net; its capacitance is never read, and a
    // request without it gives the same tree.
    let without_port = Request {
        port_capacitance_ff: HashMap::new(),
        ..expected.clone()
    };
    assert_eq!(
        written(&insert(&design, &library, &without_port).unwrap().design),
        read(&def_out)
    );
    let read_back = read_design(&def_out, &library);
    assert!(legalize::verify(&read_back, &library).unwrap().is_legal());
    assert_eq!(
        read_back
            .components
            .iter()
            .filter(|component| component.name.starts_with("clk_buf"))
            .count(),
        5
    );

    // A second run repeats both files.
    let again = scratch("cts-again");
    let run = command()
        .outputs(&again.join("buffered.def"), Some(&again.join("cts.json")))
        .run();
    assert_eq!(run.status, 0, "{}", run.stderr);
    assert_eq!(read(&again.join("buffered.def")), read(&def_out));
    assert_eq!(read(&again.join("cts.json")), read(&output));
}

#[test]
fn cts_keeps_the_tree_when_its_source_meets_the_transition_limit() {
    let dir = scratch("cts-source-slew");
    let request = dir.join("request.json");
    let def_out = dir.join("buffered.def");
    let output = dir.join("cts.json");
    let run = |intrinsic| {
        std::fs::write(
            &request,
            format!(
                r#"{{
                    "schema": "{REQUEST_SCHEMA}",
                    "net": "clk",
                    "wire": {{ "resistance_ohm_per_dbu": 0.0001, "capacitance_ff_per_dbu": 0.0001 }},
                    "buffers": [{{
                        "cell": "CtsBuf", "input": "A", "output": "Z",
                        "input_capacitance_ff": 1.0, "drive_resistance_ohm": 1.0,
                        "intrinsic_delay_fs": 10.0, "max_load_ff": 1000.0,
                        "intrinsic_slew_ps": {intrinsic}, "slew_ps_per_ff": 3.0
                    }}],
                    {PINS},
                    "max_transition_ps": 5.0,
                    "source_driver": {{ "intrinsic_slew_ps": 1.0, "slew_ps_per_ff": 0.0 }}
                }}"#,
            ),
        )
        .unwrap();
        let result = CommandLine::cts(Path::new(CTS_DESIGN))
            .flag("--request", &request)
            .outputs(&def_out, Some(&output))
            .run();
        assert_eq!(result.status, 0, "{intrinsic} ps: {}", result.stderr);
        (read(&def_out), read(&output))
    };

    let reference = run(6.0);
    assert!(reference.1.contains("\"buffers\":0"));
    assert_eq!(run(0.0), reference);
}

#[test]
fn cts_transition_keys_are_opt_in_and_refusals_write_nothing() {
    let dir = scratch("cts-slew");
    let run = |name: &str, request: &str| {
        let file = dir.join(format!("{name}-request.json"));
        std::fs::write(&file, request).unwrap();
        let def_out = dir.join(format!("{name}.def"));
        let output = dir.join(format!("{name}.json"));
        let run = CommandLine::cts(Path::new(CTS_DESIGN))
            .flag("--request", &file)
            .outputs(&def_out, Some(&output))
            .run();
        (run, def_out, output)
    };
    let with = |top: &str, cell: &str| {
        REQUEST
            .replace(
                "\"max_load_ff\": 6.0",
                &format!("\"max_load_ff\": 6.0{cell}"),
            )
            .replace(
                "\"max_load_ff\": 20.0",
                &format!("\"max_load_ff\": 20.0{cell}"),
            )
            .replacen('{', &format!("{{{top}"), 1)
    };

    let (plain, plain_def, plain_report) = run("plain", REQUEST);
    assert_eq!(plain.status, 0, "{}", plain.stderr);
    let nulls = with(
        "\"max_transition_ps\": null, \"source_driver\": null,",
        ", \"intrinsic_slew_ps\": null, \"slew_ps_per_ff\": null",
    );
    let (null, null_def, null_report) = run("null", &nulls);
    assert_eq!(null.status, 0, "{}", null.stderr);
    assert_eq!(read(&null_def), read(&plain_def));
    assert_eq!(read(&null_report), read(&plain_report));

    let pair = ", \"intrinsic_slew_ps\": 1.0, \"slew_ps_per_ff\": 0.1";
    let active = with("\"max_transition_ps\": 1000,", pair);
    let (first, first_def, first_report) = run("active", &active);
    assert_eq!(first.status, 0, "{}", first.stderr);
    let (again, again_def, again_report) = run("active-again", &active);
    assert_eq!(again.status, 0, "{}", again.stderr);
    assert_eq!(read(&again_def), read(&first_def));
    assert_eq!(read(&again_report), read(&first_report));
    let library = cts_library();
    let design = read_design(CTS_DESIGN, &library);
    let request = Request::parse_json(&active).unwrap();
    let buffered = insert(&design, &library, &request).unwrap();
    assert_eq!(read(&first_def), written(&buffered.design));
    assert_eq!(
        read(&first_report),
        format!("{}\n", buffered.report.to_json())
    );
    assert!(read(&first_report).contains("\"transition\""));

    let (refused, def_out, output) = run("refused", &with("\"max_transition_ps\": 0.5,", pair));
    assert_eq!(refused.status, 1, "{}", refused.stderr);
    assert!(refused.stderr.contains("transition"), "{}", refused.stderr);
    assert!(!def_out.exists() && !output.exists());
}

#[test]
fn route_writes_what_the_library_writes() {
    let dir = scratch("route");
    let def_out = dir.join("routed.def");
    let output = dir.join("route.json");
    let run = CommandLine::route(Path::new(ROUTED_DESIGN))
        .outputs(&def_out, Some(&output))
        .run();
    assert_eq!(run.status, 0, "{}", run.stderr);
    assert!(run.stdout.is_empty());

    let library = library(ROUTED_TECH, ROUTED_CELLS);
    let design = read_design(ROUTED_DESIGN, &library);
    let routed =
        flow::route(&design, &library, &RouteOptions::default()).expect("the fixture routes");
    let text = read(&def_out);
    assert_eq!(text, written(&routed.design));
    assert_eq!(read(&output), format!("{}\n", routed.report.to_json()));
    assert!(text.contains("+ ROUTED"), "the wiring is written");
    let read_back = read_design(&def_out, &library);
    let wired: Vec<_> = read_back
        .nets
        .iter()
        .filter(|net| net.name != "n5")
        .collect();
    assert_eq!(wired.len(), 4);
    assert!(wired.iter().all(|net| {
        !net.routes.is_empty()
            && net
                .routes
                .iter()
                .all(|route| route.status == RouteStatus::Routed)
    }));

    // A second run repeats both files.
    let repeat = scratch("route-again");
    let run = CommandLine::route(Path::new(ROUTED_DESIGN))
        .outputs(&repeat.join("routed.def"), Some(&repeat.join("route.json")))
        .run();
    assert_eq!(run.status, 0, "{}", run.stderr);
    assert_eq!(read(&repeat.join("routed.def")), text);
    assert_eq!(read(&repeat.join("route.json")), read(&output));

    // Compare the non-default options to the library as well. Different
    // coarse guides can still give the same detailed wiring.
    let with_options = dir.join("options.def");
    let run = CommandLine::route(Path::new(ROUTED_DESIGN))
        .flag("--via-cost", "3")
        .flag("--max-iterations", "1")
        .outputs(&with_options, None)
        .run();
    assert_eq!(run.status, 0, "{}", run.stderr);
    let options = RouteOptions {
        via_cost: 3,
        gcell_size: None,
        global: Schedule {
            max_iterations: 1,
            ..Schedule::default()
        },
        detailed: DetailedOptions {
            max_iterations: 1,
            ..DetailedOptions::default()
        },
    };
    let again = flow::route(&design, &library, &options).expect("one iteration routes");
    assert_eq!(read(&with_options), written(&again.design));
    assert_eq!(run.stdout, format!("{}\n", again.report.to_json()));
}

#[test]
fn route_derives_the_grid_of_a_def_without_one_at_the_given_size() {
    let dir = scratch("route-gcell-size");
    let bare = dir.join("bare.def");
    let text: String = read(Path::new(ROUTED_DESIGN))
        .lines()
        .filter(|line| !line.starts_with("GCELLGRID"))
        .map(|line| format!("{line}\n"))
        .collect();
    std::fs::write(&bare, text).expect("the DEF writes");
    let def_out = dir.join("routed.def");
    let sized = |width: &str, height: &str| {
        CommandLine::route(&bare)
            .flag("--gcell-size", width)
            .arg(height)
            .outputs(&def_out, None)
            .run()
    };
    let run = sized("0", "700");
    assert_eq!(run.status, 1, "{}", run.stderr);
    assert!(
        run.stderr
            .contains("ariadne-route: the GCell grid yields no capacity grid: the GCell size along X is not positive"),
        "{}",
        run.stderr
    );
    assert!(!def_out.exists());
    let run = sized("700", "1050");
    assert_eq!(run.status, 0, "{}", run.stderr);
    let written = read(&def_out);
    assert!(
        written.contains("GCELLGRID X 0 DO 13 STEP 700 ;"),
        "{written}"
    );
    assert!(
        written.contains("GCELLGRID Y 0 DO 7 STEP 1050 ;"),
        "{written}"
    );
    assert!(
        run.stdout.contains("\"source\":\"derived\""),
        "{}",
        run.stdout
    );
}

#[test]
fn route_applies_the_via_cost_and_iteration_limit() {
    let dir = scratch("route-options");
    let def_out = dir.join("routed.def");
    for (fixture, flag, value, diagnostic) in [
        (
            ROUTED_DESIGN,
            "--via-cost",
            "0",
            "ariadne-route: the GCell grid yields no capacity grid: `via_cost` is out of range",
        ),
        (
            ROUTED_TIGHT,
            "--max-iterations",
            "2",
            "ariadne-route: the coarse route did not converge in 2 iterations:",
        ),
    ] {
        let run = CommandLine::route(Path::new(fixture))
            .flag(flag, value)
            .outputs(&def_out, None)
            .run();
        assert_eq!(run.status, 1, "{flag}: {}", run.stderr);
        assert!(run.stderr.starts_with(diagnostic), "{flag}: {}", run.stderr);
        assert!(run.stdout.is_empty());
        assert!(entries(&dir).is_empty());
    }
}

#[test]
fn the_flow_goes_from_file_to_file_through_place_and_cts() {
    let dir = scratch("flow");
    let placed = dir.join("placed.def");
    let buffered = dir.join("buffered.def");
    let run = CommandLine::place()
        .flag("--seed", "7")
        .outputs(&placed, None)
        .run();
    assert_eq!(run.status, 0, "{}", run.stderr);
    let run = CommandLine::cts(&placed)
        .flag("--request", CTS_REQUEST)
        .outputs(&buffered, None)
        .run();
    assert_eq!(run.status, 0, "{}", run.stderr);

    // The library on the same chain gives the same DEF.
    let library = cts_library();
    let options = GlobalPlaceOptions {
        seed: 7,
        ..GlobalPlaceOptions::default()
    };
    let design = read_design(CTS_DESIGN, &library);
    let placed = place(&design, &library, &options).unwrap();
    let buffered_library = insert(&placed.legalized.design, &library, &cts_request()).unwrap();
    assert_eq!(read(&buffered), written(&buffered_library.design));
    let read_back = read_design(&buffered, &library);
    assert!(legalize::verify(&read_back, &library).unwrap().is_legal());
}

#[test]
fn a_refused_stage_prints_its_typed_error_and_writes_nothing() {
    let dir = scratch("refused");
    let def_out = dir.join("out.def");
    let output = dir.join("report.json");
    // What a failed run must leave alone.
    std::fs::write(&def_out, "the DEF of an earlier run").unwrap();
    std::fs::write(&output, "the report of an earlier run").unwrap();

    let run = CommandLine::place()
        .flag("--target-density", "0")
        .outputs(&def_out, Some(&output))
        .run();
    assert_eq!(run.status, 1, "{}", run.stderr);
    assert_eq!(
        run.stderr.trim(),
        "ariadne-place: option target_density is out of range"
    );
    assert!(run.stdout.is_empty());

    let request = dir.join("request.json");
    std::fs::write(
        &request,
        REQUEST.replace(r#""net": "clk""#, r#""net": "nope""#),
    )
    .unwrap();
    let run = CommandLine::cts(Path::new(CTS_DESIGN))
        .flag("--request", &request)
        .outputs(&def_out, Some(&output))
        .run();
    assert_eq!(run.status, 1, "{}", run.stderr);
    assert_eq!(
        run.stderr.trim(),
        "ariadne-cts: no net of the design is named nope"
    );

    let run = CommandLine::route(Path::new(ROUTED_TIGHT))
        .outputs(&def_out, Some(&output))
        .run();
    assert_eq!(run.status, 1, "{}", run.stderr);
    assert!(run
        .stderr
        .contains("ariadne-route: the coarse route did not converge in 50 iterations"));

    assert_eq!(read(&def_out), "the DEF of an earlier run");
    assert_eq!(read(&output), "the report of an earlier run");
    assert_eq!(entries(&dir), ["out.def", "report.json", "request.json"]);
}

#[test]
fn an_output_that_cannot_be_written_leaves_no_file_of_the_run() {
    let dir = scratch("outputs");
    // A report path in a directory that does not exist: no DEF either.
    let def_out = dir.join("out.def");
    let run = CommandLine::place()
        .outputs(&def_out, Some(&dir.join("missing/report.json")))
        .run();
    assert_eq!(run.status, 3, "{}", run.stderr);
    assert!(run.stderr.contains("cannot write"), "{}", run.stderr);
    assert!(run.stdout.is_empty());
    assert_eq!(entries(&dir), Vec::<String>::new());

    // A report path that is a directory.
    let report_dir = dir.join("report.json");
    std::fs::create_dir_all(&report_dir).unwrap();
    let run = CommandLine::place()
        .outputs(&def_out, Some(&report_dir))
        .run();
    assert_eq!(run.status, 3, "{}", run.stderr);
    assert!(!def_out.exists());
    assert_eq!(entries(&report_dir), Vec::<String>::new());

    // A DEF path that is a directory, with a report beside it.
    let def_dir = dir.join("out.dir");
    std::fs::create_dir_all(&def_dir).unwrap();
    let run = CommandLine::place()
        .outputs(&def_dir, Some(&dir.join("report2.json")))
        .run();
    assert_eq!(run.status, 3, "{}", run.stderr);
    assert!(!dir.join("report2.json").exists());
    assert_eq!(entries(&def_dir), Vec::<String>::new());
    assert_eq!(entries(&dir), ["out.dir", "report.json"]);

    // A directory that exists but cannot be written to: no temporary file
    // is left either. A privileged user can write anyway, and the case
    // then shows nothing.
    let locked = dir.join("locked");
    std::fs::create_dir_all(&locked).unwrap();
    let mut permissions = std::fs::metadata(&locked).unwrap().permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(&locked, permissions).unwrap();
    let probe = std::fs::write(locked.join("probe"), "x").is_ok();
    let run = CommandLine::place()
        .outputs(&locked.join("out.def"), Some(&locked.join("report.json")))
        .run();
    if probe {
        eprintln!("SKIPPED: this user writes to a read-only directory");
        assert_eq!(run.status, 0, "{}", run.stderr);
    } else {
        assert_eq!(run.status, 3, "{}", run.stderr);
        assert_eq!(entries(&locked), Vec::<String>::new());
    }
    std::fs::remove_dir_all(&locked).unwrap();
}

#[test]
fn a_failed_rerun_keeps_all_prior_placement_outputs() {
    let dir = scratch("place-rerun");
    let placed = dir.join("placed.def");
    let global = dir.join("global.def");
    let report = dir.join("report.json");
    let command = || CommandLine::place().flag("--global-def-out", &global);
    let first = command().outputs(&placed, Some(&report)).run();
    assert_eq!(first.status, 0, "{}", first.stderr);
    let before = [read(&placed), read(&global), read(&report)];

    let missing = dir.join("missing/report.json");
    for destination in [&placed, &dir.join("new.def")] {
        let run = command()
            .flag("--seed", "7")
            .outputs(destination, Some(&missing))
            .run();
        assert_eq!(run.status, 3, "{}", run.stderr);
        assert!(run.stdout.is_empty());
        assert_eq!([read(&placed), read(&global), read(&report)], before);
        assert_eq!(entries(&dir), ["global.def", "placed.def", "report.json"]);
    }
}

#[test]
fn an_input_that_does_not_read_exits_1() {
    let dir = scratch("inputs");
    let def_out = dir.join("out.def");
    // A missing LEF file.
    let run = CommandLine::place()
        .flag("--lef", "no-such.lef")
        .outputs(&def_out, Some(&dir.join("report.json")))
        .run();
    assert_eq!(run.status, 1, "{}", run.stderr);
    assert!(run
        .stderr
        .contains("ariadne-place: no-such.lef: cannot read the file"));
    assert_eq!(entries(&dir), Vec::<String>::new());

    // A DEF the library cannot check: the cell LEF is missing.
    let command = CommandLine {
        binary: env!("CARGO_BIN_EXE_ariadne-place"),
        args: lef_def(&[CTS_TECH], CTS_DESIGN),
    };
    let run = command.outputs(&def_out, None).run();
    assert_eq!(run.status, 1, "{}", run.stderr);
    assert!(run.stderr.contains("uses unknown macro CtsDrv"));
    assert!(!def_out.exists());

    // A request of another schema, and one of a wrong shape.
    for (text, message) in [
        (
            REQUEST.replace("ariadne-pnr/cts-request/1", "ariadne-pnr/cts-request/2"),
            "the request schema is ariadne-pnr/cts-request/2, not ariadne-pnr/cts-request/1",
        ),
        (
            REQUEST.replace(r#""net": "clk""#, r#""net": "clk", "seed": 1"#),
            "the request does not read: the request: unknown key seed",
        ),
    ] {
        let request = dir.join("request.json");
        std::fs::write(&request, text).unwrap();
        let run = CommandLine::cts(Path::new(CTS_DESIGN))
            .flag("--request", &request)
            .outputs(&def_out, Some(&dir.join("report.json")))
            .run();
        assert_eq!(run.status, 1, "{}", run.stderr);
        assert!(run.stderr.contains(message), "{}", run.stderr);
        assert!(!def_out.exists());
        assert!(!dir.join("report.json").exists());
    }
    assert_eq!(
        Request::parse_json(
            &REQUEST.replace("ariadne-pnr/cts-request/1", "ariadne-pnr/cts-request/2")
        ),
        Err(RequestError::Schema("ariadne-pnr/cts-request/2".to_owned()))
    );
}

#[test]
fn a_usage_error_exits_2() {
    let dir = scratch("usage");
    let def_out = dir.join("out.def");
    let routed = Path::new(ROUTED_DESIGN);
    let placed = Path::new(CTS_DESIGN);
    let route = |args: Vec<PathBuf>| CommandLine {
        binary: env!("CARGO_BIN_EXE_ariadne-route"),
        args,
    };
    let run = CommandLine::route(routed).arg("--help").run();
    assert_eq!(run.status, 2);
    assert!(run
        .stderr
        .starts_with("ariadne-route: route every signal net of a placed DEF design"));
    assert!(run.stdout.is_empty());

    let lef_only = route(vec![
        PathBuf::from("--lef"),
        PathBuf::from(ROUTED_TECH),
        PathBuf::from("--def-out"),
        def_out.clone(),
    ]);
    let def_only = route(vec![
        PathBuf::from("--def"),
        routed.to_path_buf(),
        PathBuf::from("--def-out"),
        def_out.clone(),
    ]);
    for (command, message) in [
        (
            CommandLine::route(routed).flag("--via-cost", "x"),
            "ariadne-route: --via-cost needs a number, not x",
        ),
        (
            CommandLine::route(routed).flag("--bogus", "1"),
            "ariadne-route: unknown argument --bogus",
        ),
        (
            CommandLine::route(routed),
            "ariadne-route: --def-out is required",
        ),
        (lef_only, "ariadne-route: --def is required"),
        (def_only, "ariadne-route: --lef is required"),
        (
            CommandLine::route(routed).arg("--lef"),
            "ariadne-route: --lef needs a value",
        ),
        (
            CommandLine::cts(placed).outputs(&def_out, None),
            "ariadne-cts: --request is required",
        ),
        (
            CommandLine::place().outputs(&def_out, Some(&def_out)),
            "ariadne-place: --def-out and --output must name different files",
        ),
        (
            CommandLine::place()
                .flag("--seed", "x")
                .outputs(&def_out, None),
            "ariadne-place: --seed needs a number, not x",
        ),
    ] {
        let run = command.run();
        assert_eq!(run.status, 2, "{message}: {}", run.stderr);
        assert!(run.stderr.contains(message), "{}", run.stderr);
        assert!(run.stderr.contains("Usage: ariadne-"), "{}", run.stderr);
    }
    assert_eq!(entries(&dir), Vec::<String>::new());
}

#[test]
fn the_request_document_is_read_strictly() {
    let format = |message: &str| RequestError::Format(message.to_owned());
    let schema = REQUEST.replace(REQUEST_SCHEMA, "ariadne-pnr/cts-request/2");
    let double = REQUEST.replace(
        r#""intrinsic_delay_fs": 10.0"#,
        r#""intrinsic_delay_fs": 10.0, "drive_resistance_ohm": 1.0"#,
    );
    for (text, error) in [
        ("", format("unexpected end of the document")),
        ("{}", format("the request: schema must be a string")),
        (schema.as_str(), RequestError::Schema("ariadne-pnr/cts-request/2".to_owned())),
        (
            REQUEST.replace(r#""schema": "ariadne-pnr/cts-request/1""#, r#""schema": 1"#).as_str(),
            format("the request: schema must be a string"),
        ),
        (
            REQUEST.replace(r#""net": "clk""#, r#""net": "clk", "extra": 1"#).as_str(),
            format("the request: unknown key extra"),
        ),
        (
            REQUEST.replace(r#""net": "clk""#, r#""net": "clk", "net": "clk""#).as_str(),
            format("the request: key net appears twice"),
        ),
        (
            REQUEST.replace(r#""net": "clk""#, r#""net": 1"#).as_str(),
            format("the request: net must be a string"),
        ),
        (
            REQUEST.replace(r#""net": "clk","#, "").as_str(),
            format("the request: net must be a string"),
        ),
        (
            REQUEST.replace(WIRE, r#""wire": 1"#).as_str(),
            format("wire must be an object"),
        ),
        (
            REQUEST.replace(&format!("{WIRE},\n"), "").as_str(),
            format("the request: wire is required"),
        ),
        (
            REQUEST.replace(WIRE, r#""wire": { "resistance_ohm_per_dbu": 1.0, "capacitance_ff_per_dbu": 1e999 }"#).as_str(),
            format("wire: capacitance_ff_per_dbu must be a finite number"),
        ),
        (
            REQUEST.replace(WIRE, r#""wire": { "resistance_ohm_per_dbu": 1.0, "capacitance_ff_per_dbu": "x" }"#).as_str(),
            format("wire: capacitance_ff_per_dbu must be a finite number"),
        ),
        (
            REQUEST.replace(WIRE, r#""wire": { "resistance_ohm_per_dbu": 1.0, "resistance_ohm_per_dbu": 1.0, "capacitance_ff_per_dbu": 0.0001 }"#).as_str(),
            format("wire: key resistance_ohm_per_dbu appears twice"),
        ),
        (
            REQUEST.replace(WIRE, r#""wire": { "resistance_ohm_per_dbu": 1.0, "capacitance_ff_per_dbu": 0.0001, "x": 1 }"#).as_str(),
            format("wire: unknown key x"),
        ),
        (double.as_str(), format("a buffer cell: key drive_resistance_ohm appears twice")),
        (
            REQUEST.replace(r#""max_load_ff": 6.0"#, r#""limit_ff": 6.0"#).as_str(),
            format("a buffer cell: unknown key limit_ff"),
        ),
        (
            REQUEST.replace(r#""max_load_ff": 6.0"#, r#""max_load_ff": "6""#).as_str(),
            format("a buffer cell: max_load_ff must be a finite number"),
        ),
        (
            REQUEST.replace(r#""intrinsic_delay_fs": 10.0,
      "max_load_ff": 6.0"#, r#""intrinsic_delay_fs": 10.0"#).as_str(),
            format("a buffer cell: max_load_ff must be a finite number"),
        ),
        (
            REQUEST.replace(r#""cell": "CtsBuf","#, "").as_str(),
            format("a buffer cell: cell must be a string"),
        ),
        (
            REQUEST.replace(r#""cell": "CtsBuf""#, r#""cell": "CtsBuf", "size": 1.0"#).as_str(),
            format("a buffer cell: unknown key size"),
        ),
        (
            REQUEST.replace(BUFFERS, r#""buffers": 1"#).as_str(),
            format("the request: buffers must be an array"),
        ),
        (
            REQUEST.replace(BUFFERS, r#""buffers": [ 1 ]"#).as_str(),
            format("a buffer cell must be an object"),
        ),
        (
            REQUEST.replace(PINS, r#""pin_capacitance_ff": 1"#).as_str(),
            format("the request: pin_capacitance_ff must be an array"),
        ),
        (
            REQUEST.replace(PORTS, r#""port_capacitance_ff": "clk""#).as_str(),
            format("the request: port_capacitance_ff must be an array"),
        ),
        (
            REQUEST.replace(r#"{ "cell": "CtsFF", "pin": "CK", "capacitance_ff": 2.0 }"#, r#""CtsFF/CK""#).as_str(),
            format("a pin capacitance must be an object"),
        ),
        (
            REQUEST.replace(r#"{ "cell": "CtsFF", "pin": "CK", "capacitance_ff": 2.0 }"#, r#"{ "cell": "CtsFF", "pin": "CK" }"#).as_str(),
            format("a pin capacitance: capacitance_ff must be a finite number"),
        ),
        (
            REQUEST.replace(r#"{ "cell": "CtsFF", "pin": "CK", "capacitance_ff": 2.0 }"#, r#"{ "pin": "CK", "capacitance_ff": 2.0 }"#).as_str(),
            format("a pin capacitance: cell must be a string"),
        ),
        (
            REQUEST.replace(r#"{ "cell": "CtsFF", "pin": "CK", "capacitance_ff": 2.0 }"#, r#"{ "cell": "CtsFF", "pin": "CK", "capacitance_ff": 2.0, "cell": "x" }"#).as_str(),
            format("a pin capacitance: key cell appears twice"),
        ),
        (
            REQUEST.replace(r#"{ "cell": "CtsFF", "pin": "CK", "capacitance_ff": 2.0 }"#, r#"{ "cell": "CtsFF", "pin": "CK", "capacitance_ff": 2.0 }, { "cell": "CtsFF", "pin": "CK", "capacitance_ff": 3.0 }"#).as_str(),
            format("a pin capacitance: pin CtsFF/CK is named twice"),
        ),
        (
            REQUEST.replace(PORTS, r#""port_capacitance_ff": [ { "pin": "clk", "capacitance_ff": 2.0 }, { "pin": "clk", "capacitance_ff": 1.0 } ]"#).as_str(),
            format("a port capacitance: pin clk is named twice"),
        ),
        (
            REQUEST.replace(r#"{ "pin": "clk", "capacitance_ff": 2.0 }"#, r#"{ "pin": "clk" }"#).as_str(),
            format("a port capacitance: capacitance_ff must be a finite number"),
        ),
        (
            REQUEST.replace(r#"{ "pin": "clk", "capacitance_ff": 2.0 }"#, r#"{ "pin": "clk", "capacitance_ff": 2.0, "cell": "x" }"#).as_str(),
            format("a port capacitance: unknown key cell"),
        ),
        (
            format!("{REQUEST} trailing").as_str(),
            format(&format!("unexpected text at byte {}", REQUEST.len() + 1)),
        ),
    ] {
        assert_eq!(Request::parse_json(text).as_ref().err(), Some(&error), "{text}");
    }
    // A buffer list that is absent or empty reads; the stage judges it.
    let empty = Request::parse_json(&REQUEST.replace(&format!("{BUFFERS},\n"), "")).unwrap();
    assert!(empty.buffers.is_empty());
    let library = cts_library();
    assert_eq!(
        insert(&read_design(CTS_DESIGN, &library), &library, &empty).unwrap_err(),
        BufferError::InvalidOption("buffers")
    );
    // The refusal is spelled with the document's own words.
    assert_eq!(
        Request::parse_json(&double).unwrap_err().to_string(),
        "the request does not read: a buffer cell: key drive_resistance_ohm appears twice"
    );

    // The two lists may be absent or null, and the ranges of the values are
    // the stage's to judge.
    let minimal = REQUEST
        .replace(PINS, r#""pin_capacitance_ff": null"#)
        .replace(&format!(",\n  {PORTS}"), "")
        .replace(r#""max_load_ff": 6.0"#, r#""max_load_ff": -6.0"#);
    let request = Request::parse_json(&minimal).unwrap();
    assert!(request.pin_capacitance_ff.is_empty());
    assert!(request.port_capacitance_ff.is_empty());
    assert_eq!(request.buffers.len(), 2);
    assert_eq!(request.buffers[0].max_load_ff, -6.0);
    let library = cts_library();
    let design = read_design(CTS_DESIGN, &library);
    assert_eq!(
        insert(&design, &library, &request).unwrap_err(),
        BufferError::InvalidBuffer {
            cell: "CtsBuf".to_owned(),
            field: "max_load_ff"
        }
    );
}

/// The DEF and the report of an earlier run, in `dir`.
fn earlier_pair(dir: &Path) -> (PathBuf, PathBuf) {
    let pair = (dir.join("out.def"), dir.join("report.json"));
    std::fs::write(&pair.0, "old DEF").unwrap();
    std::fs::write(&pair.1, "old report").unwrap();
    pair
}

#[test]
fn a_failed_report_file_keeps_the_earlier_pair() {
    let dir = scratch("report-slash");
    let (def_out, report) = earlier_pair(&dir);
    let run = CommandLine::place()
        .outputs(&def_out, Some(&dir.join("report.json/")))
        .run();
    assert_eq!(run.status, 3, "{}", run.stderr);
    assert_eq!(read(&def_out), "old DEF");
    assert_eq!(read(&report), "old report");
    assert_eq!(entries(&dir), ["out.def", "report.json"]);

    // Nothing is at the report path, and it fails only after the DEF has
    // taken its name.
    let first = scratch("report-slash-first");
    let run = CommandLine::place()
        .outputs(&first.join("out.def"), Some(&first.join("report.json/")))
        .run();
    assert_eq!(run.status, 3, "{}", run.stderr);
    assert_eq!(entries(&first), Vec::<String>::new());
}

#[test]
fn two_spellings_of_one_destination_are_a_usage_error() {
    let dir = scratch("same");
    let name = dir.file_name().unwrap();
    let def_out = dir.join("out.def");
    for other in [
        dir.join("./out.def"),
        dir.join("..").join(name).join("out.def"),
    ] {
        let run = CommandLine::place().outputs(&def_out, Some(&other)).run();
        assert_eq!(run.status, 2, "{}", run.stderr);
        assert!(run.stderr.contains("must name different files"));
        assert_eq!(entries(&dir), Vec::<String>::new());
    }
    // Run the relative-path case from the scratch directory too.
    let package = Path::new(env!("CARGO_MANIFEST_DIR"));
    let run = Command::new(env!("CARGO_BIN_EXE_ariadne-place"))
        .current_dir(&dir)
        .arg("--lef")
        .arg(package.join(CTS_TECH))
        .arg("--lef")
        .arg(package.join(CTS_CELLS))
        .arg("--def")
        .arg(package.join(CTS_DESIGN))
        .args(["--def-out", "out.def", "--output"])
        .arg(dir.canonicalize().unwrap().join("out.def"))
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert_eq!(run.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("must name different files"), "{stderr}");
    assert!(entries(&dir).is_empty());
}

#[test]
fn global_output_must_differ_from_both_other_outputs() {
    let dir = scratch("global-alias");
    let (def_out, report) = earlier_pair(&dir);
    for alias in [&def_out, &report] {
        let run = CommandLine::place()
            .flag("--global-def-out", alias)
            .outputs(&def_out, Some(&report))
            .run();
        assert_eq!(run.status, 2, "{}", run.stderr);
        assert!(run.stderr.contains("must name different files"));
    }
    #[cfg(unix)]
    {
        let alias = dir.join("global.def");
        std::fs::hard_link(&report, &alias).unwrap();
        let run = CommandLine::place()
            .flag("--global-def-out", &alias)
            .outputs(&def_out, Some(&report))
            .run();
        assert_eq!(run.status, 3, "{}", run.stderr);
        assert!(run.stderr.contains("must name different files"));
        assert_eq!(read(&alias), "old report");
        assert_eq!(entries(&dir), ["global.def", "out.def", "report.json"]);
    }
    assert_eq!(read(&def_out), "old DEF");
    assert_eq!(read(&report), "old report");
}

#[cfg(target_os = "linux")]
#[test]
fn a_report_standard_output_refuses_keeps_the_earlier_def() {
    let run = |def_out: &Path| {
        let full = std::fs::OpenOptions::new()
            .write(true)
            .open("/dev/full")
            .unwrap();
        Command::new(env!("CARGO_BIN_EXE_ariadne-place"))
            .args(lef_def(&[CTS_TECH, CTS_CELLS], CTS_DESIGN))
            .arg("--def-out")
            .arg(def_out)
            .arg("--global-def-out")
            .arg(def_out.with_file_name("global.def"))
            .stdout(full)
            .output()
            .unwrap()
    };
    let dir = scratch("full");
    let (def_out, _) = earlier_pair(&dir);
    let output = run(&def_out);
    assert_eq!(output.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&output.stderr).contains("cannot write the report"));
    assert_eq!(read(&def_out), "old DEF");
    assert_eq!(entries(&dir), ["out.def", "report.json"]);

    let first = scratch("full-first");
    assert_eq!(run(&first.join("out.def")).status.code(), Some(3));
    assert_eq!(entries(&first), Vec::<String>::new());
}

#[cfg(unix)]
#[test]
fn a_special_file_is_not_replaced() {
    use std::os::unix::fs::{symlink, FileTypeExt};

    let dir = scratch("special");
    let def_out = dir.join("out.def");
    let fifo = dir.join("fifo");
    assert!(Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap()
        .success());
    let link = dir.join("link");
    symlink("nowhere", &link).unwrap();
    for special in [&fifo, &link] {
        for (def, report) in [(&def_out, special), (special, &def_out)] {
            let run = CommandLine::place().outputs(def, Some(report)).run();
            assert_eq!(run.status, 3, "{}", run.stderr);
            assert!(run.stderr.contains("it is not a regular file"));
            assert_eq!(entries(&dir), ["fifo", "link"]);
        }
    }
    assert!(std::fs::symlink_metadata(&fifo)
        .unwrap()
        .file_type()
        .is_fifo());
    assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());
}

/// A run whose report is stuck on standard output has published its DEF and
/// may still take it back, so no other run may write that path meanwhile.
#[cfg(unix)]
#[test]
fn a_run_cannot_write_what_another_run_may_still_roll_back() {
    use std::io::Write;
    use std::time::{Duration, Instant};

    let dir = scratch("overlap");
    let (def_out, _) = earlier_pair(&dir);
    let report = dir.join("cts.json");

    // A pipe that is already full holds the placement at its report.
    let (reader, writer) = std::io::pipe().unwrap();
    let mut filler = writer.try_clone().unwrap();
    let fill = std::thread::spawn(move || {
        let _ = filler.write_all(&vec![0; 4 << 20]);
    });
    std::thread::sleep(Duration::from_millis(500));
    let mut place = Command::new(env!("CARGO_BIN_EXE_ariadne-place"))
        .args(lef_def(&[CTS_TECH, CTS_CELLS], CTS_DESIGN))
        .arg("--def-out")
        .arg(&def_out)
        .stdout(writer)
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let start = Instant::now();
    while std::fs::read_to_string(&def_out).map_or(true, |text| text == "old DEF") {
        assert!(start.elapsed() < Duration::from_secs(120), "no DEF");
        std::thread::sleep(Duration::from_millis(10));
    }
    let placed = read(&def_out);

    let cts = || {
        CommandLine::cts(Path::new(CTS_DESIGN))
            .flag("--request", Path::new("tests/fixtures/cts/request.json"))
            .outputs(&def_out, Some(&report))
            .run()
    };
    let refused = cts();
    assert_eq!(refused.status, 3, "{}", refused.stderr);
    assert!(refused.stderr.contains("another run is writing it"));
    assert_eq!(read(&def_out), placed);
    assert!(!report.exists());

    drop(reader);
    fill.join().unwrap();
    assert_eq!(place.wait().unwrap().code(), Some(3));
    assert_eq!(read(&def_out), "old DEF");

    let run = cts();
    assert_eq!(run.status, 0, "{}", run.stderr);
    assert!(report.exists());
    assert_eq!(entries(&dir), ["cts.json", "out.def", "report.json"]);
}

#[cfg(unix)]
#[test]
fn a_replaced_file_keeps_its_permissions() {
    use std::os::unix::fs::PermissionsExt;

    let dir = scratch("modes");
    let (def_out, report) = earlier_pair(&dir);
    let mode = |path: &Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    let set = |path: &Path, mode| {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    };
    let run = |def_out: &Path, report: &Path| {
        let status = Command::new("sh")
            .args(["-c", "umask 022; exec \"$@\"", "sh"])
            .arg(env!("CARGO_BIN_EXE_ariadne-place"))
            .args(lef_def(&[CTS_TECH, CTS_CELLS], CTS_DESIGN))
            .arg("--def-out")
            .arg(def_out)
            .arg("--output")
            .arg(report)
            .status()
            .unwrap();
        assert!(status.success());
    };

    set(&def_out, 0o600);
    set(&report, 0o664);
    run(&def_out, &report);
    assert_ne!(read(&def_out), "old DEF");
    assert_eq!(mode(&def_out), 0o600);
    assert_eq!(mode(&report), 0o664);

    // A new file gets what the umask allows.
    let (new_def, new_report) = (dir.join("new.def"), dir.join("new.json"));
    run(&new_def, &new_report);
    assert_eq!(mode(&new_def), 0o644);
    assert_eq!(mode(&new_report), 0o644);
}

const FLOW_DESIGN: &str = "tests/fixtures/flow/design.def";
const FLOW_REPAIR: &str = "tests/fixtures/flow/repair.json";
const FLOW_GUIDANCE: &str = "tests/fixtures/flow/guidance.json";
const FLOW_CTS: &str = "tests/fixtures/flow/cts.json";

impl CommandLine {
    /// `ariadne-repair` on `lefs`, `def`, a request and a guidance document.
    fn repair(lefs: &[&str], def: &Path, request: &Path, guidance: &Path) -> Self {
        Self {
            binary: env!("CARGO_BIN_EXE_ariadne-repair"),
            args: lef_def(lefs, def),
        }
        .flag("--request", request)
        .flag("--guidance", guidance)
    }
}

/// The request document that states `repairs::options()`, and the capacitance
/// of the port `out1`, so that every member is written.
fn repair_request() -> String {
    let options = repairs::options();
    let mut pins: Vec<String> = options
        .pin_capacitance_ff
        .iter()
        .map(|((cell, pin), ff)| {
            format!(r#"{{"cell":"{cell}","pin":"{pin}","capacitance_ff":{ff}}}"#)
        })
        .collect();
    pins.sort();
    let mut limits: Vec<String> = options
        .max_capacitance_ff
        .iter()
        .map(|(cell, ff)| format!(r#"{{"cell":"{cell}","capacitance_ff":{ff}}}"#))
        .collect();
    limits.sort();
    format!(
        r#"{{"schema":"{REPAIR_SCHEMA}","wire_capacitance_ff_per_dbu":{},"pin_capacitance_ff":[{}],"port_capacitance_ff":[{{"pin":"out1","capacitance_ff":1.0}}],"max_capacitance_ff":[{}],"max_wire_length_dbu":{},"max_fanout":8}}"#,
        options.wire_capacitance_ff_per_dbu,
        pins.join(","),
        limits.join(","),
        repairs::MAX_WIRE,
    )
}

/// What [`repair_request`] states.
fn repair_options() -> RepairOptions {
    let mut options = repairs::options();
    options.port_capacitance_ff.insert("out1".to_owned(), 1.0);
    options.max_fanout = Some(8);
    options
}

/// The LEF, DEF, request and guidance of a repair fixture, written to `dir`.
fn repair_inputs(dir: &Path, design: &def::Design, guidance: &str) -> [PathBuf; 4] {
    let paths = ["cells.lef", "design.def", "request.json", "guidance.json"].map(|n| dir.join(n));
    let texts = [
        repairs::lef_text(),
        written(design),
        repair_request(),
        guidance.to_owned(),
    ];
    for (path, text) in paths.iter().zip(texts) {
        std::fs::write(path, text).unwrap();
    }
    paths
}

#[test]
fn repair_writes_what_the_library_writes_from_a_request_file() {
    assert_eq!(
        RepairOptions::parse_json(&repair_request()),
        Ok(repair_options())
    );
    for (name, design, guidance) in [
        ("upsizing", repairs::upsizing_design(), repairs::UPSIZING),
        ("chain", repairs::chain_design(), repairs::CHAIN),
    ] {
        let dir = scratch(&format!("repair-{name}"));
        let [lef, def_in, request, guide] = repair_inputs(&dir, &design, guidance);
        let lefs = [lef.to_str().unwrap()];
        let command = || CommandLine::repair(&lefs, &def_in, &request, &guide);
        let def_out = dir.join("repaired.def");
        let output = dir.join("repair.json");
        let run = command().outputs(&def_out, Some(&output)).run();
        assert_eq!(run.status, 0, "{}", run.stderr);
        assert!(run.stdout.is_empty());

        let library = repairs::library();
        let expected = repair(
            &read_design(&def_in, &library),
            &library,
            &Guidance::parse(guidance).unwrap(),
            &repair_options(),
        )
        .expect("the fixture repairs");
        assert!(expected.report.edits.total() > 0, "{name}");
        assert_eq!(read(&def_out), written(&expected.design));
        let report = format!("{}\n", expected.report.to_json());
        assert_eq!(read(&output), report);

        // Without an output the report goes to standard output.
        let again = dir.join("stdout.def");
        let run = command().outputs(&again, None).run();
        assert_eq!((run.status, run.stderr.as_str()), (0, ""));
        assert_eq!(run.stdout, report);
        assert_eq!(read(&again), read(&def_out));
    }
}

#[test]
fn a_repair_input_that_is_not_accepted_exits_1_and_writes_nothing() {
    let dir = scratch("repair-refused");
    let [lef, def_in, request, guidance] =
        repair_inputs(&dir, &repairs::upsizing_design(), repairs::UPSIZING);
    let lefs = [lef.to_str().unwrap()];
    let outputs = scratch("repair-refused-outputs");
    let good = repair_request();
    let refused = |request_text: &str, guidance_text: &str, message: &str| {
        std::fs::write(&request, request_text).unwrap();
        std::fs::write(&guidance, guidance_text).unwrap();
        let run = CommandLine::repair(&lefs, &def_in, &request, &guidance)
            .outputs(&outputs.join("out.def"), Some(&outputs.join("report.json")))
            .run();
        assert_eq!(run.status, 1, "{message}: {}", run.stderr);
        assert!(run.stderr.contains(message), "{message}: {}", run.stderr);
        assert!(run.stdout.is_empty());
        assert_eq!(entries(&outputs), Vec::<String>::new(), "{message}");
    };
    // Each case replaces the first `from` of the request with `to`.
    let wire = r#""wire_capacitance_ff_per_dbu":0.0001"#;
    let length = r#""max_wire_length_dbu":10000"#;
    let fanout = r#""max_fanout":8"#;
    let port = r#"{"pin":"out1","capacitance_ff":1.0}"#;
    let limit = r#"{"cell":"RBUF_1","capacitance_ff":6}"#;
    let pin = r#"{"cell":"RBUF_1","pin":"A","capacitance_ff":2}"#;
    let cases: &[(&str, &str, &str)] = &[
        (wire, r#""extra":1"#, "unknown key extra"),
        (
            wire,
            r#""wire_capacitance_ff_per_dbu":0,"wire_capacitance_ff_per_dbu":0"#,
            "key wire_capacitance_ff_per_dbu appears twice",
        ),
        (
            r#""max_fanout":8"#,
            r#""max_fanout":"8""#,
            "max_fanout must be a whole number",
        ),
        (
            fanout,
            r#""max_fanout":1.5"#,
            "max_fanout must be a whole number",
        ),
        (
            fanout,
            r#""max_fanout":-1"#,
            "max_fanout must be a whole number",
        ),
        (
            fanout,
            r#""max_fanout":0"#,
            "option max_fanout is out of range",
        ),
        (
            wire,
            r#""wire_capacitance_ff_per_dbu":"1""#,
            "wire_capacitance_ff_per_dbu must be a finite number",
        ),
        (
            wire,
            r#""wire_capacitance_ff_per_dbu":1e999"#,
            "wire_capacitance_ff_per_dbu must be a finite number",
        ),
        (
            wire,
            r#""wire_capacitance_ff_per_dbu":-1"#,
            "option wire_capacitance_ff_per_dbu is out of range",
        ),
        (
            wire,
            r#""wire_capacitance_ff_per_dbu":-1e-400"#,
            "wire_capacitance_ff_per_dbu must not be negative",
        ),
        (
            pin,
            r#"{"cell":"RBUF_1","pin":"A","capacitance_ff":-1e-400}"#,
            "must not be negative",
        ),
        (
            port,
            r#"{"pin":"out1","capacitance_ff":-0.001E-400}"#,
            "port_capacitance_ff[0]: capacitance_ff must not be negative",
        ),
        (
            limit,
            r#"{"cell":"RBUF_1","capacitance_ff":-1e-400}"#,
            "max_capacitance_ff[",
        ),
        (
            length,
            r#""max_wire_length_dbu":true"#,
            "max_wire_length_dbu must be a finite number",
        ),
        (
            length,
            r#""max_wire_length_dbu":0"#,
            "option max_wire_length_dbu is out of range",
        ),
        (
            port,
            r#"{"pin":"out1","capacitance_ff":-1}"#,
            "option port_capacitance_ff is out of range",
        ),
        (
            port,
            r#"{"pin":"out1","capacitance_ff":1e999}"#,
            "port_capacitance_ff[0]: capacitance_ff must be a finite number",
        ),
        (
            port,
            r#"{"pin":"out1","capacitance_ff":1},{"pin":"out1","capacitance_ff":1}"#,
            "port_capacitance_ff[1]: its pin is named twice",
        ),
        (
            limit,
            r#"{"cell":"RBUF_1","capacitance_ff":0}"#,
            "option max_capacitance_ff is out of range",
        ),
        (
            limit,
            r#"{"cell":"RBUF_2","capacitance_ff":6}"#,
            "its cell is named twice",
        ),
        (limit, "7", "max_capacitance_ff[0] must be an object"),
        (
            pin,
            r#"{"cell":"RBUF_1","pin":"A"}"#,
            "capacitance_ff must be a finite number",
        ),
        (
            pin,
            r#"{"cell":"RBUF_1","capacitance_ff":2}"#,
            "pin must be a string",
        ),
        (
            pin,
            r#"{"cell":"RBUF_1","pin":"A","capacitance_ff":-2}"#,
            "option pin_capacitance_ff is out of range",
        ),
        (
            pin,
            r#"{"cell":"RBUF_1","pin":"A","capacitance_ff":2,"x":0}"#,
            "unknown key x",
        ),
    ];
    for (from, to, message) in cases {
        assert!(good.contains(from), "{from}");
        refused(&good.replacen(from, to, 1), repairs::UPSIZING, message);
    }
    refused(
        &format!(r#"{{"schema":"{REPAIR_SCHEMA}"}}"#),
        repairs::UPSIZING,
        "wire_capacitance_ff_per_dbu must be a finite number",
    );
    refused("{}", repairs::UPSIZING, "schema must be a string");
    let later = good.replace("repair-request/1", "repair-request/2");
    refused(
        &later,
        repairs::UPSIZING,
        "the request schema is ariadne-pnr/repair-request/2",
    );
    assert_eq!(
        RepairOptions::parse_json(&later),
        Err(RepairRequestError::Schema(
            "ariadne-pnr/repair-request/2".to_owned()
        ))
    );
    refused(&good, "{", "guidance.json: ");

    // `max_fanout` has the whole range of `usize`, and no more.
    let fanout_of = |text: String| good.replace(fanout, &format!(r#""max_fanout":{text}"#));
    assert_eq!(
        RepairOptions::parse_json(&fanout_of(usize::MAX.to_string()))
            .map(|options| options.max_fanout),
        Ok(Some(usize::MAX))
    );
    refused(
        &fanout_of((usize::MAX as u128 + 1).to_string()),
        repairs::UPSIZING,
        "max_fanout must be a whole number",
    );

    // A zero written with a minus sign is zero.
    for zero in ["-0", "-0.0", "-0e-400", "-0.000E5"] {
        let text =
            format!(r#"{{"schema":"{REPAIR_SCHEMA}","wire_capacitance_ff_per_dbu":{zero}}}"#);
        assert!(RepairOptions::parse_json(&text).is_ok(), "{zero}");
    }

    // The lists and the limits may be absent or `null`.
    let bare = format!(
        r#"{{"schema":"{REPAIR_SCHEMA}","wire_capacitance_ff_per_dbu":0,"pin_capacitance_ff":null,"max_fanout":null}}"#
    );
    assert_eq!(
        RepairOptions::parse_json(&bare),
        Ok(RepairOptions::default())
    );

    // A usage error.
    let run = CommandLine {
        binary: env!("CARGO_BIN_EXE_ariadne-repair"),
        args: lef_def(&lefs, &def_in),
    }
    .flag("--request", &request)
    .outputs(&outputs.join("out.def"), None)
    .run();
    assert_eq!(run.status, 2, "{}", run.stderr);
    assert!(run
        .stderr
        .contains("ariadne-repair: --guidance is required"));
    assert!(run.stderr.contains("Usage: ariadne-repair"));
    let run = CommandLine::repair(&lefs, &def_in, &request, &guidance)
        .arg("--help")
        .run();
    assert_eq!(run.status, 2);
    assert!(run.stderr.starts_with("ariadne-repair: upsize drivers"));

    // An output that cannot be written leaves no file of the run.
    std::fs::write(&request, &good).unwrap();
    std::fs::write(&guidance, repairs::UPSIZING).unwrap();
    let run = CommandLine::repair(&lefs, &def_in, &request, &guidance)
        .outputs(
            &outputs.join("out.def"),
            Some(&outputs.join("missing/report.json")),
        )
        .run();
    assert_eq!(run.status, 3, "{}", run.stderr);
    assert_eq!(entries(&outputs), Vec::<String>::new());
}

#[test]
fn a_design_goes_through_place_repair_cts_and_route() {
    let dir = scratch("four-stages");
    let lefs = [ROUTED_TECH, ROUTED_CELLS];
    let [placed, repaired, buffered, routed] =
        ["placed.def", "repaired.def", "buffered.def", "routed.def"].map(|n| dir.join(n));
    let repair_report = dir.join("repair.json");
    let stages = [
        CommandLine {
            binary: env!("CARGO_BIN_EXE_ariadne-place"),
            args: lef_def(&lefs, FLOW_DESIGN),
        }
        .outputs(&placed, None),
        CommandLine::repair(
            &lefs,
            &placed,
            Path::new(FLOW_REPAIR),
            Path::new(FLOW_GUIDANCE),
        )
        .outputs(&repaired, Some(&repair_report)),
        CommandLine {
            binary: env!("CARGO_BIN_EXE_ariadne-cts"),
            args: lef_def(&lefs, &repaired),
        }
        .flag("--request", FLOW_CTS)
        .outputs(&buffered, None),
        CommandLine::route(&buffered).outputs(&routed, None),
    ];
    for stage in &stages {
        let run = stage.run();
        assert_eq!(run.status, 0, "{}: {}", stage.binary, run.stderr);
    }
    // Repair did insert a repeater, and it survives to the routed design.
    assert!(read(&repair_report).contains(r#""component":"long_rep1""#));
    let routed = read_design(&routed, &library(ROUTED_TECH, ROUTED_CELLS));
    let net = routed
        .nets
        .iter()
        .find(|net| net.name == "long_rep1_out")
        .expect("the repeater's net");
    assert!(!net.routes.is_empty());
}

/// A request without `slew` and one with it `null` write the same bytes; one
/// with it writes what the library writes, and its members are read strictly.
#[test]
fn repair_reads_the_slew_model_of_a_request() {
    let design = repairs::upsizing_design();
    let dir = scratch("repair-slew");
    let [lef, def_in, request, guide] = repair_inputs(&dir, &design, repairs::UPSIZING);
    let lefs = [lef.to_str().unwrap()];
    let base = repair_request();
    let with = |member: &str| format!("{},{member}}}", base.strip_suffix('}').unwrap());
    let run = |text: &str, name: &str| {
        std::fs::write(&request, text).unwrap();
        let def_out = dir.join(format!("{name}.def"));
        let run = CommandLine::repair(&lefs, &def_in, &request, &guide)
            .outputs(&def_out, None)
            .run();
        assert_eq!(run.status, 0, "{}", run.stderr);
        (read(&def_out), run.stdout)
    };
    let legacy = run(&base, "legacy");
    assert_eq!(run(&with(r#""slew":null"#), "null"), legacy);
    assert!(!legacy.1.contains("worst_ps"));

    let slew = r#""slew":{"wire_resistance_ohm_per_dbu":0.001,"cell_drivers":[{"cell":"RBUF_1","intrinsic_slew_ps":10,"slew_ps_per_ff":20},{"cell":"RBUF_2","intrinsic_slew_ps":10,"slew_ps_per_ff":10}],"port_drivers":[{"pin":"in","intrinsic_slew_ps":20,"slew_ps_per_ff":1}],"max_transition_ps":100,"cell_max_transition_ps":[{"cell":"RINV_1","limit_ps":90}]}"#;
    let options = RepairOptions::parse_json(&with(slew)).unwrap();
    let driver = |intrinsic_slew_ps, slew_ps_per_ff| SlewDriver {
        intrinsic_slew_ps,
        slew_ps_per_ff,
    };
    let expected_slew = SlewOptions {
        wire_resistance_ohm_per_dbu: 0.001,
        cell_drivers: [("RBUF_1", 20.0), ("RBUF_2", 10.0)]
            .into_iter()
            .map(|(cell, per_ff)| (cell.to_owned(), driver(10.0, per_ff)))
            .collect(),
        port_drivers: [("in".to_owned(), driver(20.0, 1.0))].into_iter().collect(),
        max_transition_ps: Some(100.0),
        cell_max_transition_ps: [("RINV_1".to_owned(), 90.0)].into_iter().collect(),
    };
    assert_eq!(
        options,
        RepairOptions {
            slew: Some(expected_slew),
            ..repair_options()
        }
    );
    let library = repairs::library();
    let expected = repair(
        &read_design(&def_in, &library),
        &library,
        &Guidance::parse(repairs::UPSIZING).unwrap(),
        &options,
    )
    .unwrap();
    let found = run(&with(slew), "slew");
    assert_eq!(found.0, written(&expected.design));
    assert_eq!(found.1, format!("{}\n", expected.report.to_json()));
    assert!(found.1.contains("worst_ps"));

    for (member, message) in [
        (r#""slew":{}"#, "wire_resistance_ohm_per_dbu"),
        (r#""slew":[]"#, "slew must be an object"),
        (
            r#""slew":{"wire_resistance_ohm_per_dbu":0,"other":1}"#,
            "other",
        ),
        (
            r#""slew":{"wire_resistance_ohm_per_dbu":-1e-400}"#,
            "must not be negative",
        ),
        (
            r#""slew":{"wire_resistance_ohm_per_dbu":0,"cell_drivers":[{"cell":"RBUF_1","intrinsic_slew_ps":1}]}"#,
            "slew_ps_per_ff",
        ),
        (
            r#""slew":{"wire_resistance_ohm_per_dbu":0,"cell_max_transition_ps":[{"cell":"A","limit_ps":1},{"cell":"A","limit_ps":2}]}"#,
            "its cell is named twice",
        ),
    ] {
        let error = RepairOptions::parse_json(&with(member))
            .unwrap_err()
            .to_string();
        assert!(error.contains(message), "{member}: {error}");
    }
}

const ROUTED_MAP: &str = "tests/fixtures/routed/layer_map.json";

/// Regular wiring of all three statuses and special wiring, with one via in
/// each of `a`, `c` and `vdd`. Each via draws two conductors and one cut, so
/// the thirteen rectangles are, by net: `a` 5, `b` 1, `c` 3 and `vdd` 4.
const GDS_DESIGN: &str = "VERSION 5.8 ;
DESIGN AriadneGds ;
UNITS DISTANCE MICRONS 1000 ;
DIEAREA ( 0 0 ) ( 10000 10000 ) ;
NETS 3 ;
    - a + ROUTED S1 ( 1000 1000 ) ( 2000 1000 ) S1_Cut1_S2 ( 2000 2000 ) ;
    - b + FIXED S1 ( 3000 1000 ) ( 4000 1000 ) ;
    - c + COVER S2 ( 5000 5000 ) S2_Cut2_S3 ;
END NETS
SPECIALNETS 1 ;
    - vdd + USE POWER
      + ROUTED S2 140 ( 100 100 ) ( 900 100 )
      NEW S3 300 ( 500 100 ) S2_Cut2_S3 ;
END SPECIALNETS
END DESIGN
";

/// `ariadne-gds` on the routing fixture's LEFs, `def` and `map`.
fn gds_command(def: &Path, map: &Path) -> CommandLine {
    CommandLine {
        binary: env!("CARGO_BIN_EXE_ariadne-gds"),
        args: lef_def(&[ROUTED_TECH, ROUTED_CELLS], def),
    }
    .flag("--layer-map", map)
}

/// The fixture's DEF, written to `dir`.
fn gds_design(dir: &Path, text: &str) -> PathBuf {
    let path = dir.join("design.def");
    std::fs::write(&path, text).unwrap();
    path
}

#[test]
fn gds_writes_the_library_stream_and_reports_it() {
    let dir = scratch("gds");
    let def = gds_design(&dir, GDS_DESIGN);
    let (gds_out, output) = (dir.join("out.gds"), dir.join("report.json"));
    let run = gds_command(&def, Path::new(ROUTED_MAP))
        .flag("--gds", &gds_out)
        .flag("--output", &output)
        .run();
    assert_eq!(run.status, 0, "{}", run.stderr);
    assert!(run.stdout.is_empty());

    let library = library(ROUTED_TECH, ROUTED_CELLS);
    let map = LayerMap::parse_json(&read(Path::new(ROUTED_MAP))).unwrap();
    let stream = gds::route_geometry(&read_design(&def, &library), &library, &map).unwrap();
    let expected = stream.gdsii().unwrap();
    let bytes = std::fs::read(&gds_out).unwrap();
    assert_eq!(bytes, expected);

    // The digest is what `sha256sum` prints for these bytes.
    let report = format!(
        concat!(
            r#"{{"schema":"ariadne-pnr/gds/1","gdsii_bytes":{},"#,
            r#""gdsii_sha256":"{}","#,
            r#""rectangles":13,"vias":3,"layer_limit":256,"layers_truncated":false,"#,
            r#""layers":[{{"layer":3,"datatype":0,"rectangles":3}},"#,
            r#"{{"layer":4,"datatype":0,"rectangles":1}},"#,
            r#"{{"layer":5,"datatype":0,"rectangles":5}},"#,
            r#"{{"layer":6,"datatype":0,"rectangles":2}},"#,
            r#"{{"layer":7,"datatype":0,"rectangles":2}}]}}"#,
            "\n"
        ),
        bytes.len(),
        "9277c39ad562cf9a5d8bc703536e55363954cd471c87eee59f45ea8fb24062f4"
    );
    assert_eq!(read(&output), report);

    // A second run, under the alias and to standard output, repeats both.
    let again = dir.join("again.gds");
    let run = gds_command(&def, Path::new(ROUTED_MAP))
        .flag("--out-gds", &again)
        .run();
    assert_eq!((run.status, run.stderr.as_str()), (0, ""));
    assert_eq!(run.stdout, report);
    assert_eq!(std::fs::read(&again).unwrap(), bytes);
}

#[test]
fn gds_refuses_generated_vias_with_nonpositive_cut_dimensions() {
    let dir = scratch("gds-cutsize");
    let gds = dir.join("out.gds");
    let report = dir.join("report.json");
    std::fs::write(&gds, "old GDS").unwrap();
    std::fs::write(&report, "old report").unwrap();
    let export = |cut_x, cut_y| {
        let def = gds_design(
            &dir,
            &format!(
                "VERSION 5.8 ; DESIGN cutsize ; UNITS DISTANCE MICRONS 1000 ;
                 DIEAREA ( 0 0 ) ( 10000 10000 ) ;
                 VIAS 1 ;
                   - V + VIARULE S1_Cut1_S2 + CUTSIZE {cut_x} {cut_y}
                       + LAYERS S1 Cut1 S2 + CUTSPACING 14 14 + ENCLOSURE 5 5 8 8 ;
                 END VIAS
                 NETS 1 ; - a + FIXED S1 ( 200 200 ) V ; END NETS
                 END DESIGN"
            ),
        );
        gds_command(&def, Path::new(ROUTED_MAP))
            .flag("--gds", &gds)
            .flag("--output", &report)
            .run()
    };

    for (cut_x, cut_y) in [(0, 26), (26, 0), (-26, 26), (26, -26)] {
        let run = export(cut_x, cut_y);
        assert_eq!(run.status, 1, "CUTSIZE {cut_x} {cut_y}: {}", run.stderr);
        assert!(run.stdout.is_empty());
        assert!(run
            .stderr
            .starts_with("ariadne-gds: unsupported_geometry: "));
        assert!(run.stderr.contains("design.def: via V"), "{}", run.stderr);
        let dimensions = format!("CUTSIZE {cut_x} {cut_y}");
        assert!(run.stderr.contains(&dimensions), "{}", run.stderr);
        assert_eq!(std::fs::read(&gds).unwrap(), b"old GDS");
        assert_eq!(read(&report), "old report");
        assert_eq!(entries(&dir), ["design.def", "out.gds", "report.json"]);
    }

    let run = export(26, 26);
    assert_eq!((run.status, run.stderr.as_str()), (0, ""));
    let report = read(&report);
    assert!(report.contains(r#""rectangles":3,"vias":1,"#), "{report}");
    // The fixture maps Cut1 to GDS layer 4.
    assert!(
        report.contains(r#"{"layer":4,"datatype":0,"rectangles":1}"#),
        "{report}"
    );
}

/// Runs a command with the same stdout a shell's `>>path` would provide.
#[cfg(unix)]
fn append_stdout(command: CommandLine, path: &Path) -> Output {
    let file = std::fs::OpenOptions::new().append(true).open(path).unwrap();
    Command::new(command.binary)
        .args(command.args)
        .stdout(file)
        .output()
        .unwrap()
}

#[cfg(unix)]
#[test]
fn gds_refuses_standard_output_appended_to_the_gds_file() {
    let dir = scratch("gds-stdout");
    let def = gds_design(&dir, GDS_DESIGN);
    let gds_out = dir.join("out.gds");
    std::fs::write(&gds_out, "old GDS").unwrap();
    let command = gds_command(&def, Path::new(ROUTED_MAP)).flag("--gds", &gds_out);
    let run = append_stdout(command, &gds_out);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert_eq!(run.status.code(), Some(2), "{stderr}");
    assert!(
        stderr.contains("usage: --gds and standard output must name different files"),
        "{stderr}"
    );
    assert_eq!(read(&gds_out), "old GDS");
    assert_eq!(entries(&dir), ["design.def", "out.gds"]);
}

#[cfg(unix)]
#[test]
fn verilog_refuses_standard_output_appended_to_the_netlist() {
    let dir = scratch("verilog-stdout");
    let netlist = dir.join("out.v");
    std::fs::write(&netlist, "old netlist").unwrap();
    let command = CommandLine {
        binary: env!("CARGO_BIN_EXE_ariadne-verilog"),
        args: lef_def(
            &["tests/fixtures/verilog/cells.lef"],
            "tests/fixtures/verilog/supplied.def",
        ),
    }
    .flag("--verilog-out", &netlist);
    let run = append_stdout(command, &netlist);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert_eq!(run.status.code(), Some(3), "{stderr}");
    assert!(
        stderr.contains("outputs must name different files"),
        "{stderr}"
    );
    assert_eq!(read(&netlist), "old netlist");
    assert_eq!(entries(&dir), ["out.v"]);
}

#[test]
fn gds_refuses_inputs_and_geometry_and_keeps_the_earlier_outputs() {
    let dir = scratch("gds-refused");
    let (gds_out, output) = (dir.join("out.gds"), dir.join("report.json"));
    let map = read(Path::new(ROUTED_MAP));
    let changed = |from: &str, to: &str| {
        let text = map.replacen(from, to, 1);
        assert_ne!(text, map, "{from}");
        text
    };
    let design = |from: &str, to: &str| {
        let text = GDS_DESIGN.replacen(from, to, 1);
        assert_ne!(text, GDS_DESIGN, "{from}");
        text
    };
    let good = GDS_DESIGN.to_owned();
    let polygon = design(
        "NETS 3 ;",
        "VIAS 1 ;\n - poly + POLYGON S1 ( 0 0 ) ( 10 0 ) ( 10 10 ) ( 0 10 )\
         \n + RECT Cut1 ( 0 0 ) ( 10 10 ) + RECT S2 ( 0 0 ) ( 10 10 ) ;\nEND VIAS\nNETS 3 ;",
    )
    .replacen("S1_Cut1_S2", "poly", 1);
    let cases: Vec<(&str, String, String, &[&str])> = vec![
        (
            "def",
            "not a DEF".to_owned(),
            map.clone(),
            &["design.def: "],
        ),
        (
            "layer_map",
            good.clone(),
            "{".to_owned(),
            &["map.json: the layer map does not read"],
        ),
        (
            "layer_map",
            good.clone(),
            "[]".to_owned(),
            &["map.json: ", "not an object"],
        ),
        (
            "layer_map",
            good.clone(),
            changed("[3, 0]", "[3]"),
            &["map.json: ", "S1 is not a [layer, datatype] pair"],
        ),
        (
            "layer_map",
            good.clone(),
            changed("\"S2\"", "\"S1\""),
            &["map.json: the layer map names S1 twice"],
        ),
        (
            "layer_map",
            good.clone(),
            changed("[5, 0]", "[3, 0]"),
            &["map.json: S1 and S2 are both drawn on GDS pair [3, 0]"],
        ),
        (
            "layer_map",
            good.clone(),
            changed("[3, 0]", "[1023, 0]"),
            &["map.json: ", "S1", "1023"],
        ),
        (
            "layer_map",
            good.clone(),
            changed("[3, 0]", "[-1, 0]"),
            &["map.json: ", "S1", "-1"],
        ),
        (
            "layer_map",
            good.clone(),
            changed("[3, 0]", "[3, 256]"),
            &["map.json: ", "S1", "256"],
        ),
        (
            "layer_map",
            good.clone(),
            changed("[3, 0]", "[70000, 0]"),
            &["map.json: ", "S1 is not two small integers"],
        ),
        (
            "unmapped_layer",
            good.clone(),
            changed("\"S3\"", "\"Other\""),
            &["design.def: the layer map does not draw S3"],
        ),
        (
            "unsupported_geometry",
            design("( 4000 1000 )", "( 4000 1200 )"),
            map.clone(),
            &["net b: a wire that is not horizontal or vertical"],
        ),
        (
            "unsupported_geometry",
            polygon,
            map.clone(),
            &["via poly: a polygon of a via"],
        ),
        (
            "unsupported_geometry",
            design("S2 140", "S2 -140"),
            map.clone(),
            &["net vdd", "layer S2", "width", "-140"],
        ),
        (
            "unsupported_geometry",
            design("S2 140", "S2 0"),
            map.clone(),
            &["net vdd", "layer S2", "width", "nonpositive"],
        ),
        (
            "inexact_geometry",
            design("S2 140", "S2 141"),
            map.clone(),
            &["net vdd, layer S2: a rectangle edge has no exact database unit"],
        ),
    ];
    let def = dir.join("design.def");
    let map_path = dir.join("map.json");
    let command = || {
        gds_command(&def, &map_path)
            .flag("--gds", &gds_out)
            .flag("--output", &output)
    };
    for earlier in [false, true] {
        if earlier {
            std::fs::write(&gds_out, "old GDS").unwrap();
            std::fs::write(&output, "old report").unwrap();
        }
        let kept = |run: &Run| {
            assert!(run.stdout.is_empty());
            if earlier {
                assert_eq!(read(&gds_out), "old GDS");
                assert_eq!(read(&output), "old report");
                assert_eq!(
                    entries(&dir),
                    ["design.def", "map.json", "out.gds", "report.json"]
                );
            } else {
                assert_eq!(entries(&dir), ["design.def", "map.json"]);
            }
        };
        for (category, text, layers, messages) in &cases {
            std::fs::write(&def, text).unwrap();
            std::fs::write(&map_path, layers).unwrap();
            let run = command().run();
            assert_eq!(run.status, 1, "{messages:?}: {}", run.stderr);
            let prefix = format!("ariadne-gds: {category}: ");
            assert!(run.stderr.starts_with(&prefix), "{}", run.stderr);
            for message in *messages {
                assert!(run.stderr.contains(message), "{message}: {}", run.stderr);
            }
            kept(&run);
        }

        // Files that are not there.
        std::fs::write(&def, &good).unwrap();
        std::fs::write(&map_path, &map).unwrap();
        for (category, run) in [
            ("lef", command().flag("--lef", "no-such.lef").run()),
            ("def", command().flag("--def", "no-such.def").run()),
            (
                "layer_map",
                command().flag("--layer-map", "no-such.json").run(),
            ),
        ] {
            assert_eq!(run.status, 1, "{}", run.stderr);
            let prefix = format!("ariadne-gds: {category}: no-such.");
            assert!(run.stderr.starts_with(&prefix), "{}", run.stderr);
            assert!(run.stderr.contains("cannot read the file"));
            kept(&run);
        }
    }
}

#[test]
fn gds_usage_errors_exit_2() {
    let dir = scratch("gds-usage");
    let def = gds_design(&dir, GDS_DESIGN);
    let out = dir.join("out.gds");
    let command = || gds_command(&def, Path::new(ROUTED_MAP));
    let bare = |args: &[&str]| CommandLine {
        binary: env!("CARGO_BIN_EXE_ariadne-gds"),
        args: args.iter().map(PathBuf::from).collect(),
    };
    for help in ["--help", "-h"] {
        let run = command().arg(help).run();
        assert_eq!(run.status, 2);
        assert!(run.stderr.starts_with("ariadne-gds: stream the route"));
        assert!(run.stdout.is_empty());
    }
    for (run, message) in [
        (command(), "--gds is required"),
        (bare(&[]), "--lef is required"),
        (bare(&["--lef", "a"]), "--def is required"),
        (
            bare(&["--lef", "a", "--def", "b", "--gds", "c"]),
            "--layer-map is required",
        ),
        (command().arg("--gds"), "--gds needs a value"),
        (command().flag("--bogus", "1"), "unknown argument --bogus"),
        (
            command().flag("--def-out", &out),
            "unknown argument --def-out",
        ),
        (
            command()
                .flag("--gds", &out)
                .flag("--output", dir.join("./out.gds")),
            "--gds and --output must name different files",
        ),
    ] {
        let run = run.run();
        assert_eq!(run.status, 2, "{message}: {}", run.stderr);
        let line = format!("ariadne-gds: usage: {message}\n");
        assert!(run.stderr.starts_with(&line), "{}", run.stderr);
        assert!(run.stderr.contains("Usage: ariadne-gds"), "{}", run.stderr);
    }
    assert_eq!(entries(&dir), ["design.def"]);
}

#[cfg(unix)]
#[test]
fn hard_linked_gds_and_report_are_a_usage_error() {
    let dir = scratch("gds-hard-link");
    let def = gds_design(&dir, GDS_DESIGN);
    let gds = dir.join("out.gds");
    let report = dir.join("report.json");
    std::fs::write(&gds, "earlier contents").unwrap();
    std::fs::hard_link(&gds, &report).unwrap();

    let run = gds_command(&def, Path::new(ROUTED_MAP))
        .flag("--gds", &gds)
        .flag("--output", &report)
        .run();
    assert_eq!(run.status, 2, "{}", run.stderr);
    assert!(
        run.stderr.starts_with("ariadne-gds: usage: "),
        "{}",
        run.stderr
    );
    assert!(
        run.stderr.contains("must name different files"),
        "{}",
        run.stderr
    );
    assert!(run.stdout.is_empty());
    assert_eq!(read(&gds), "earlier contents");
    assert_eq!(read(&report), "earlier contents");
    assert_eq!(entries(&dir), ["design.def", "out.gds", "report.json"]);
}

#[test]
fn a_gds_output_that_cannot_be_written_leaves_the_earlier_outputs() {
    let dir = scratch("gds-output");
    let def = gds_design(&dir, GDS_DESIGN);
    let (gds_out, output) = (dir.join("out.gds"), dir.join("report.json"));
    let command = || gds_command(&def, Path::new(ROUTED_MAP));
    let failed = |run: Run| {
        assert_eq!(run.status, 3, "{}", run.stderr);
        assert!(
            run.stderr.starts_with("ariadne-gds: output: cannot write "),
            "{}",
            run.stderr
        );
    };
    // A report that fails after the GDSII has taken its name, and a GDSII
    // in a directory that is not there.
    let refused = [
        (gds_out.clone(), dir.join("report.json/")),
        (dir.join("missing/out.gds"), output.clone()),
    ];
    for (gds_path, report) in &refused {
        failed(
            command()
                .flag("--gds", gds_path)
                .flag("--output", report)
                .run(),
        );
        assert_eq!(entries(&dir), ["design.def"]);
    }
    std::fs::write(&gds_out, "old GDS").unwrap();
    std::fs::write(&output, "old report").unwrap();
    for (gds_path, report) in &refused {
        failed(
            command()
                .flag("--gds", gds_path)
                .flag("--output", report)
                .run(),
        );
        assert_eq!(read(&gds_out), "old GDS");
        assert_eq!(read(&output), "old report");
        assert_eq!(entries(&dir), ["design.def", "out.gds", "report.json"]);
    }
    #[cfg(target_os = "linux")]
    {
        let full = std::fs::OpenOptions::new()
            .write(true)
            .open("/dev/full")
            .unwrap();
        let mut args = command().flag("--gds", &gds_out).args;
        let run = Command::new(env!("CARGO_BIN_EXE_ariadne-gds"))
            .args(args.drain(..))
            .stdout(full)
            .output()
            .unwrap();
        assert_eq!(run.status.code(), Some(3));
        assert!(String::from_utf8_lossy(&run.stderr).contains("cannot write the report"));
        assert_eq!(read(&gds_out), "old GDS");
        assert_eq!(entries(&dir), ["design.def", "out.gds", "report.json"]);
    }
}
