//! `ariadne-power`: the supply rails and straps of a design as a command.
//!
//! ```text
//! ariadne-power --lef FILE [--lef FILE ...] --def FILE --request FILE
//!               --def-out FILE [--output FILE]
//! ```
//!
//! The first `--lef` is the technology LEF and every other one a cell LEF.
//! `--def-out` takes the DEF with the supply `SPECIALNETS`, and the report,
//! JSON of the schema `ariadne-pnr/power-report/1`, goes to standard output
//! or to `--output`. A request or design the stage refuses yields its typed
//! error on standard error, no file and exit 1. A usage error exits 2; an
//! output that cannot be written exits 3 and leaves no file of the run
//! behind.

#[path = "cli/mod.rs"]
mod cli;

use ariadne_pnr::def;
use ariadne_pnr::power::{generate, Request};
use std::path::PathBuf;
use std::process::ExitCode;

const PROGRAM: &str = "ariadne-power";
const USAGE: &str = "ariadne-power: add supply rails and straps to a DEF design

Usage: ariadne-power --lef FILE [--lef FILE ...] --def FILE --request FILE
                     --def-out FILE [options]

  --lef FILE             LEF 5.8 files: the technology first, then the cells
  --def FILE             DEF 5.8 design, floorplanned or placed
  --request FILE         ariadne-pnr/power-request/1 document; lengths are in
                         DEF database units
  --def-out FILE         write the wired DEF here
  --output FILE          write the report here instead of standard output
  --help                 print this text

The request and the rules are in the ariadne_pnr::power module documentation.
Exit status: 0 wired, 1 the stage refused the design or an input does not read
(nothing is written), 2 usage error, 3 an output was not written.
";

struct Args {
    files: cli::Files,
    request: PathBuf,
}

fn run(args: &Args) -> Result<(), cli::Failure> {
    let library = args.files.library()?;
    let design = args.files.design(&library)?;
    let request = Request::parse_json(&cli::read(&args.request)?)
        .map_err(|error| cli::unreadable(&args.request, &error.to_string()))?;
    let outcome = generate(&design, &library, &request).map_err(cli::stage)?;
    let def = def::write(&outcome.design)
        .map_err(|error| cli::Failure::Output(format!("cannot write the DEF: {error}")))?;
    cli::emit(
        &args.files.def_out,
        &def,
        args.files.output.as_deref(),
        &outcome.report.to_json(),
    )
}

fn parse_args() -> Result<Args, String> {
    let mut common = cli::Common::default();
    let mut request = None;
    let mut arguments = std::env::args_os().skip(1);
    while let Some(flag) = arguments.next() {
        let flag = flag.to_string_lossy().into_owned();
        if common.take(&flag, &mut arguments)? {
            continue;
        }
        match flag.as_str() {
            "--request" => request = Some(PathBuf::from(cli::value(&flag, &mut arguments)?)),
            "--help" | "-h" => return Err(String::new()),
            other => return Err(format!("unknown argument {other}")),
        }
    }
    let files = common.finish()?;
    Ok(Args {
        files,
        request: request.ok_or_else(|| "--request is required".to_owned())?,
    })
}

fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(args) => args,
        Err(message) => return cli::usage(PROGRAM, &message, USAGE),
    };
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => failure.exit(PROGRAM),
    }
}
