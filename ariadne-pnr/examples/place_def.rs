//! Places a DEF design with `ariadne_pnr::place::global::place`, the library
//! entry point, for the SERV on SKY130 record in
//! `docs/placement-serv-sky130.md`. The example provides the benchmark's
//! global-position DEF, placement timing and verification summary.
//!
//! ```text
//! cargo run --release -p ariadne-pnr --example place_def -- \
//!     --lef tech.lef --lef cells.lef --def floorplan.def --output placed.def \
//!     [--global-output FILE] [--report FILE] [--seed N] [--target-density X]
//!     [--overflow-threshold Y] [--max-iterations N]
//! ```
//!
//! The first `--lef` file is the technology LEF and each further one a cell
//! LEF, as `ariadne-check` reads them. `--output` takes the legalized DEF:
//! `legalize::verify` runs on it and a violation is a failure that writes
//! nothing. `--global-output` takes the input with every movable component
//! `PLACED` at its global position, rounded to database units and with the
//! orientation the legalizer chose, so `ariadne-metrics --reference` measures
//! the legalization displacement. `--report` takes the telemetry of
//! `ariadne-pnr/global-place/2`. Standard output holds one JSON object: the
//! wall time of `place`, the displacement of `Legalized::stats` and the
//! verifier's counts. The placer runs with the default options the flags do
//! not override. Exit status: 0 placed, 1 not placed, 2 usage error, 3 an
//! output failure. The output paths must be distinct. The files are all
//! staged before publishing. If publication fails, the command rolls back
//! published files and reports any restore errors.

use ariadne_pnr::def::{self, Placement, Position};
use ariadne_pnr::lef;
use ariadne_pnr::legalize::{self, Stats, Verification};
use ariadne_pnr::metrics::json::Writer;
use ariadne_pnr::place::global::{self, GlobalPlaceError, GlobalPlaceOptions, Placed};
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

#[path = "place_def/output.rs"]
mod output;

const USAGE: &str = "place_def: place a DEF design with ariadne_pnr::place::global::place

Usage: place_def --lef FILE [--lef FILE]... --def FILE --output FILE [options]

  --lef FILE             the technology LEF; repeat to append a cell LEF
  --def FILE             DEF 5.8 design to place
  --output FILE         write the legalized DEF here
  --global-output FILE   write the design at its global positions here
  --report FILE          write the placement telemetry here
  --seed N               seed of the initial jitter and the fillers (default 1)
  --target-density X     wanted fill of the free area (default 1.0)
  --overflow-threshold Y stop at this density overflow (default 0.10)
  --max-iterations N     stop after this many iterations (default 1000)
  --help                 print this text

Output paths must be distinct. Failed writes preserve previous results.
Exit status: 0 placed, 1 not placed, 2 usage error, 3 output failure.
";

/// The parsed command line.
struct Args {
    lef: Vec<PathBuf>,
    def: PathBuf,
    output: PathBuf,
    global_output: Option<PathBuf>,
    report: Option<PathBuf>,
    options: GlobalPlaceOptions,
}

/// Reads the inputs, places, verifies and writes the outputs.
fn run(args: &Args) -> Result<(), Failure> {
    let library = read_library(&args.lef)?;
    let design = def::parse(&read(&args.def)?)
        .map_err(|diagnostic| Failure::Input(format!("{}: {diagnostic}", show(&args.def))))?;
    let started = Instant::now();
    let placed = global::place(&design, &library, &args.options)?;
    let elapsed = started.elapsed();
    let verification = legalize::verify(&placed.legalized.design, &library)?;
    if !verification.is_legal() {
        return Err(Failure::Violations(verification.violation_count));
    }
    let summary = Summary {
        elapsed,
        placed: &placed,
        verification: &verification,
    };
    let mut outputs: Vec<(&Path, String)> = vec![(
        &args.output,
        format!(
            "{}\n",
            def::write(&placed.legalized.design).map_err(Failure::Def)?
        ),
    )];
    if let Some(path) = &args.global_output {
        outputs.push((
            path,
            format!(
                "{}\n",
                def::write(&global_design(&design, &placed)?).map_err(Failure::Def)?
            ),
        ));
    }
    if let Some(path) = &args.report {
        outputs.push((path, format!("{}\n", placed.global.telemetry.to_json())));
    }
    output::write_all(&outputs).map_err(Failure::Output)?;
    println!("{}", summary.to_json());
    Ok(())
}

/// The input design with every target component `PLACED` at its global
/// position, rounded to the nearest DBU, with the orientation the legalizer
/// chose for it. Components are paired by name: `FIXED` and `COVER` ones have
/// no target and stay as they were.
fn global_design(input: &def::Design, placed: &Placed) -> Result<def::Design, Failure> {
    let orientations: HashMap<&str, _> = placed
        .legalized
        .design
        .components
        .iter()
        .filter_map(|component| match component.placement {
            Placement::Placed(position) => Some((component.name.as_str(), position.orientation)),
            Placement::Fixed(_) | Placement::Cover(_) | Placement::Unplaced => None,
        })
        .collect();
    let mut design = input.clone();
    for component in &mut design.components {
        if let Some(&(x, y)) = placed.global.targets.get(&component.name) {
            let orientation = *orientations
                .get(component.name.as_str())
                .ok_or_else(|| Failure::NotLegalized(component.name.clone()))?;
            component.placement = Placement::Placed(Position {
                location: (x.round() as i64, y.round() as i64),
                orientation,
            });
        }
    }
    Ok(design)
}

/// The library of the LEF files: the technology of the first, with the
/// macros of each further one appended.
fn read_library(paths: &[PathBuf]) -> Result<lef::Technology, Failure> {
    let (first, rest) = paths.split_first().expect("--lef is required");
    let mut library = lef::parse(&read(first)?)
        .map_err(|diagnostic| Failure::Input(format!("{}: {diagnostic}", show(first))))?;
    for path in rest {
        lef::load_cells(&read(path)?, &mut library)
            .map_err(|diagnostic| Failure::Input(format!("{}: {diagnostic}", show(path))))?;
    }
    Ok(library)
}

/// What the run measured, as one JSON object.
struct Summary<'a> {
    elapsed: Duration,
    placed: &'a Placed,
    verification: &'a Verification,
}

impl Summary<'_> {
    fn to_json(&self) -> String {
        let mut out = String::new();
        let mut w = Writer::new(&mut out);
        let stats: &Stats = &self.placed.legalized.stats;
        w.begin_object();
        w.key("elapsed_s");
        w.float(self.elapsed.as_secs_f64());
        w.key("movable");
        w.usize(self.placed.global.telemetry.movable);
        w.key("stop");
        w.string(self.placed.global.telemetry.stop.as_str());
        w.key("iterations");
        w.usize(self.placed.global.telemetry.iterations);
        w.key("final_overflow");
        w.float(self.placed.global.telemetry.final_overflow);
        w.key("final_hpwl");
        w.float(self.placed.global.telemetry.final_hpwl);
        w.key("legalization");
        w.begin_object();
        for (key, value) in [("cells", stats.cells), ("intervals", stats.intervals)] {
            w.key(key);
            w.usize(value);
        }
        w.key("row_trials");
        w.int(i128::from(stats.row_trials));
        w.key("interval_trials");
        w.int(i128::from(stats.interval_trials));
        w.key("merges");
        w.int(i128::from(stats.merges));
        w.key("squared_displacement");
        w.float(stats.squared_displacement);
        w.key("l1_displacement");
        w.float(stats.l1_displacement);
        w.end_object();
        w.key("verification");
        w.begin_object();
        w.key("legal");
        w.boolean(self.verification.is_legal());
        w.key("placed");
        w.usize(self.verification.placed);
        w.key("violations");
        w.int(i128::from(self.verification.violation_count));
        w.end_object();
        w.end_object();
        out
    }
}

enum Failure {
    Input(String),
    Place(GlobalPlaceError),
    Legalize(legalize::LegalizeError),
    /// `legalize::verify` found this many violations in the legalized design.
    Violations(u64),
    /// The component of this name has a global target and no legal placement.
    NotLegalized(String),
    Def(def::WriteError),
    Output(String),
}

impl Failure {
    fn message(&self) -> String {
        match self {
            Self::Input(message) => message.clone(),
            Self::Place(error) => error.to_string(),
            Self::Legalize(error) => error.to_string(),
            Self::Violations(count) => {
                format!("legalize::verify found {count} violations in the placement")
            }
            Self::NotLegalized(name) => {
                format!("component {name} has a global position and no legalized one")
            }
            Self::Def(error) => error.to_string(),
            Self::Output(message) => message.clone(),
        }
    }
}

impl From<def::WriteError> for Failure {
    fn from(error: def::WriteError) -> Self {
        Self::Def(error)
    }
}

impl From<GlobalPlaceError> for Failure {
    fn from(error: GlobalPlaceError) -> Self {
        Self::Place(error)
    }
}

impl From<legalize::LegalizeError> for Failure {
    fn from(error: legalize::LegalizeError) -> Self {
        Self::Legalize(error)
    }
}

fn show(path: &Path) -> String {
    path.display().to_string()
}

fn read(path: &Path) -> Result<String, Failure> {
    std::fs::read_to_string(path)
        .map_err(|error| Failure::Input(format!("cannot read {}: {error}", show(path))))
}

fn parse_args(mut arguments: impl Iterator<Item = OsString>) -> Result<Args, String> {
    let mut lef = Vec::new();
    let mut def = None;
    let mut output = None;
    let mut global_output = None;
    let mut report = None;
    let mut options = GlobalPlaceOptions::default();
    while let Some(flag) = arguments.next() {
        let flag = flag.to_string_lossy();
        let mut value = || {
            arguments
                .next()
                .ok_or_else(|| format!("{flag} needs a value"))
        };
        let mut text = || {
            value()?
                .into_string()
                .map_err(|_| format!("{flag} needs a UTF-8 value"))
        };
        match flag.as_ref() {
            "--lef" => lef.push(PathBuf::from(value()?)),
            "--def" => def = Some(PathBuf::from(value()?)),
            "--output" => output = Some(PathBuf::from(value()?)),
            "--global-output" => global_output = Some(PathBuf::from(value()?)),
            "--report" => report = Some(PathBuf::from(value()?)),
            "--seed" => {
                options.seed = text()?
                    .parse()
                    .map_err(|_| format!("{flag} takes an unsigned integer"))?;
            }
            "--target-density" => {
                options.target_density = number(&text()?, &flag)?;
            }
            "--overflow-threshold" => {
                options.overflow_threshold = number(&text()?, &flag)?;
            }
            "--max-iterations" => {
                options.max_iterations = text()?
                    .parse()
                    .map_err(|_| format!("{flag} takes a nonnegative integer"))?;
            }
            "--help" | "-h" => return Err(String::new()),
            other => return Err(format!("unknown argument {other}")),
        }
    }
    Ok(Args {
        lef: if lef.is_empty() {
            return Err("--lef is required".to_owned());
        } else {
            lef
        },
        def: def.ok_or_else(|| "--def is required".to_owned())?,
        output: output.ok_or_else(|| "--output is required".to_owned())?,
        global_output,
        report,
        options,
    })
}

fn number(text: &str, flag: &str) -> Result<f64, String> {
    text.parse()
        .ok()
        .filter(|value: &f64| value.is_finite())
        .ok_or_else(|| format!("{flag} takes a finite number, not {text}"))
}

fn main() -> ExitCode {
    run_cli(std::env::args_os().skip(1))
}

fn run_cli(arguments: impl Iterator<Item = OsString>) -> ExitCode {
    let args = match parse_args(arguments) {
        Ok(args) => args,
        Err(usage) => {
            if !usage.is_empty() {
                eprintln!("place_def: {usage}");
            }
            eprint!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            let status = if matches!(failure, Failure::Output(_)) {
                3
            } else {
                1
            };
            eprintln!("place_def: {}", failure.message());
            ExitCode::from(status)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const DESIGN: &str = "VERSION 5.8 ;
DESIGN fixed_first ;
UNITS DISTANCE MICRONS 1000 ;
DIEAREA ( 0 0 ) ( 6720 11200 ) ;
ROW ROW_0 LokRow 0 0 N DO 16 BY 1 STEP 420 0 ;
ROW ROW_1 LokRow 0 2800 FS DO 16 BY 1 STEP 420 0 ;
ROW ROW_2 LokRow 0 5600 N DO 16 BY 1 STEP 420 0 ;
ROW ROW_3 LokRow 0 8400 S DO 16 BY 1 STEP 420 0 ;
COMPONENTS 5 ;
    - u_bank0 BankA + FIXED ( 2940 2800 ) N ;
    - u_inv0 InvA + PLACED ( 0 0 ) N ;
    - u_inv1 InvA + PLACED ( 420 0 ) N ;
    - u_inv2 InvA + UNPLACED ;
    - u_inv3 InvA + PLACED ( 1260 5600 ) N ;
END COMPONENTS
END DESIGN
";

    pub(super) fn scratch(name: &str) -> PathBuf {
        let directory =
            std::env::temp_dir().join(format!("ariadne-place-def-{name}-{}", std::process::id()));
        fs::create_dir(&directory).unwrap();
        directory
    }

    fn place_files(directory: &Path, output: &Path, report: &Path) -> ExitCode {
        let lef = directory.join("test.lef");
        let def = directory.join("floorplan.def");
        let tech = include_str!("../tests/fixtures/sky130_like/technology.lef");
        let cells = include_str!("../tests/fixtures/sky130_like/macros.lef");
        let (tech, _) = tech.rsplit_once("END LIBRARY").unwrap();
        let (_, macros) = cells.split_once("MACRO InvA").unwrap();
        fs::write(&lef, format!("{tech}MACRO InvA{macros}")).unwrap();
        fs::write(&def, DESIGN).unwrap();
        run_cli(
            [
                "--lef".as_ref(),
                lef.as_os_str(),
                "--def".as_ref(),
                def.as_os_str(),
                "--output".as_ref(),
                output.as_os_str(),
                "--report".as_ref(),
                report.as_os_str(),
            ]
            .into_iter()
            .map(OsString::from),
        )
    }

    #[test]
    fn failed_cli_rerun_preserves_previous_outputs_and_leaves_no_new_files() {
        let directory = scratch("rerun");
        let output = directory.join("placed.def");
        let report = directory.join("report.json");
        assert_eq!(place_files(&directory, &output, &report), ExitCode::SUCCESS);
        let previous_def = fs::read(&output).unwrap();
        let previous_report = fs::read(&report).unwrap();

        let bad_report = directory.join("missing/report.json");
        assert_eq!(
            place_files(&directory, &output, &bad_report),
            ExitCode::from(3)
        );
        assert_eq!(fs::read(&output).unwrap(), previous_def);
        assert_eq!(fs::read(&report).unwrap(), previous_report);

        let fresh_def = directory.join("fresh.def");
        assert_eq!(
            place_files(&directory, &fresh_def, &bad_report),
            ExitCode::from(3)
        );
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 4);
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn the_cli_rejects_aliased_output_paths() {
        let directory = scratch("duplicate");
        let output = directory.join("placed.def");
        let alias = directory.join("./placed.def");
        assert_eq!(place_files(&directory, &output, &alias), ExitCode::from(3));
        assert!(!output.exists());
        assert_eq!(fs::read_dir(&directory).unwrap().count(), 2);

        #[cfg(unix)]
        {
            let alias = directory.join("hard-link.json");
            fs::write(&output, "previous result").unwrap();
            fs::hard_link(&output, &alias).unwrap();
            assert_eq!(place_files(&directory, &output, &alias), ExitCode::from(3));
            assert_eq!(fs::read_to_string(&output).unwrap(), "previous result");
            assert_eq!(fs::read_to_string(&alias).unwrap(), "previous result");
            assert_eq!(fs::read_dir(&directory).unwrap().count(), 4);
        }
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn global_positions_are_paired_by_name_around_a_fixed_component() {
        let mut library = lef::parse(include_str!("../tests/fixtures/sky130_like/technology.lef"))
            .expect("technology LEF");
        let abstracts = lef::parse(include_str!("../tests/fixtures/sky130_like/macros.lef"))
            .expect("macro LEF");
        library.macros.extend(abstracts.macros);
        let input = def::parse(DESIGN).expect("DEF");
        let Ok(placed) = global::place(&input, &library, &GlobalPlaceOptions::default()) else {
            panic!("the design places");
        };

        let Ok(design) = global_design(&input, &placed) else {
            panic!("every target has a legalized placement");
        };

        assert_eq!(design.components[0], input.components[0]);
        assert_eq!(placed.global.targets.len(), 4);
        for (component, legal) in
            std::iter::zip(&design.components, &placed.legalized.design.components).skip(1)
        {
            assert_eq!(component.name, legal.name);
            let (x, y) = placed.global.targets[&component.name];
            let Placement::Placed(legal) = legal.placement else {
                panic!("{} is not placed", component.name);
            };
            assert_eq!(
                component.placement,
                Placement::Placed(Position {
                    location: (x.round() as i64, y.round() as i64),
                    orientation: legal.orientation,
                })
            );
        }
    }
}
