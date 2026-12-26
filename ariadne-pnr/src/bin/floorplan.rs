//! `ariadne-floorplan`: the pre-placement floorplanner as a command.
//!
//! ```text
//! ariadne-floorplan --lef FILE --def FILE --request FILE --def-out FILE
//!                    [--output FILE]
//! ```
//!
//! `REQUEST` is an `ariadne-pnr/floorplan-request/1` document, `--def-out`
//! the DEF to write the floorplanned design to, and the report, JSON of the
//! schema `ariadne-pnr/floorplan/1`, goes to standard output or to
//! `--output`. A failure goes to standard error as JSON,
//! [`FloorplanError::to_json`], writes no DEF, and exits 1; a usage error
//! exits 2 and a report or DEF that cannot be written exits 3.

use ariadne_pnr::def;
use ariadne_pnr::floorplan::{self, FloorplanError, InputError, Request};
use ariadne_pnr::lef;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "ariadne-floorplan: place hard macros and fence soft modules before placement

Usage: ariadne-floorplan --lef FILE --def FILE --request FILE --def-out FILE [options]

  --lef FILE             LEF 5.8 technology and macros
  --def FILE             DEF 5.8 design to floorplan
  --request FILE         an ariadne-pnr/floorplan-request/1 document
  --def-out FILE         write the floorplanned DEF here
  --output FILE          write the report here instead of standard output
  --help                 print this text

The report is the ariadne-pnr/floorplan/1 schema of the ariadne_pnr::floorplan
module documentation. Exit status: 0 floorplanned, 1 no floorplan (the error
is JSON on standard error and no DEF is written), 2 usage error, 3 output not
written.
";

/// The parsed command line.
struct Args {
    lef: PathBuf,
    def: PathBuf,
    request: PathBuf,
    def_out: PathBuf,
    output: Option<PathBuf>,
}

/// Reads the inputs, floorplans and writes the DEF, then the report.
fn run(args: &Args) -> Result<(), Failure> {
    let library = lef::parse(&read(&args.lef)?).map_err(|diagnostic| {
        Failure::Input(InputError::Format(format!(
            "{}: {diagnostic}",
            show(&args.lef)
        )))
    })?;
    let design = def::validate(&read(&args.def)?, &library).map_err(|diagnostic| {
        Failure::Input(InputError::Format(format!(
            "{}: {diagnostic}",
            show(&args.def)
        )))
    })?;
    let request = Request::parse_json(&read(&args.request)?).map_err(|error| {
        Failure::Input(InputError::Format(format!(
            "{}: {}",
            show(&args.request),
            error
        )))
    })?;
    let result = floorplan::floorplan(&design, &library, &request).map_err(Failure::Floorplan)?;
    let text = def::write(&result.design)
        .map_err(|error| Failure::Output(format!("cannot write the DEF: {error}")))?;
    write(&args.def_out, &format!("{text}\n"))?;
    let report = format!("{}\n", result.report.to_json());
    match &args.output {
        Some(path) => write(path, &report)?,
        None => {
            use std::io::Write;
            std::io::stdout()
                .lock()
                .write_all(report.as_bytes())
                .map_err(|error| Failure::Output(format!("stdout: {error}")))?
        }
    }
    Ok(())
}

enum Failure {
    Input(InputError),
    Floorplan(FloorplanError),
    Output(String),
}

fn write(path: &Path, text: &str) -> Result<(), Failure> {
    std::fs::write(path, text)
        .map_err(|error| Failure::Output(format!("cannot write {}: {error}", show(path))))
}

fn show(path: &Path) -> String {
    path.display().to_string()
}

fn read(path: &Path) -> Result<String, Failure> {
    std::fs::read_to_string(path).map_err(|error| {
        Failure::Input(InputError::Format(format!(
            "cannot read {}: {error}",
            show(path)
        )))
    })
}

fn parse_args() -> Result<Args, String> {
    let mut paths: [Option<PathBuf>; 4] = [None, None, None, None];
    let mut output = None;
    let mut arguments = std::env::args_os().skip(1);
    while let Some(flag) = arguments.next() {
        let flag = flag.to_string_lossy();
        let slot = match flag.as_ref() {
            "--lef" => &mut paths[0],
            "--def" => &mut paths[1],
            "--request" => &mut paths[2],
            "--def-out" => &mut paths[3],
            "--output" => {
                output = Some(PathBuf::from(
                    arguments.next().ok_or("--output needs a value")?,
                ));
                continue;
            }
            "--help" | "-h" => return Err(String::new()),
            other => return Err(format!("unknown argument {other}")),
        };
        let value = arguments
            .next()
            .ok_or_else(|| format!("{flag} needs a value"))?;
        *slot = Some(PathBuf::from(value));
    }
    let [lef, def, request, def_out] = paths;
    let missing = |flag: &str| format!("{flag} is required");
    Ok(Args {
        lef: lef.ok_or_else(|| missing("--lef"))?,
        def: def.ok_or_else(|| missing("--def"))?,
        request: request.ok_or_else(|| missing("--request"))?,
        def_out: def_out.ok_or_else(|| missing("--def-out"))?,
        output,
    })
}

fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(args) => args,
        Err(usage) => {
            if !usage.is_empty() {
                eprintln!("ariadne-floorplan: {usage}");
            }
            eprint!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => {
            let error = match failure {
                Failure::Input(error) => FloorplanError::Input(error),
                Failure::Floorplan(error) => error,
                Failure::Output(message) => {
                    eprintln!("ariadne-floorplan: {message}");
                    return ExitCode::from(3);
                }
            };
            eprintln!("{}", error.to_json());
            ExitCode::FAILURE
        }
    }
}
