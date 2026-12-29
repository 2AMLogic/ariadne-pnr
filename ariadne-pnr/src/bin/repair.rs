//! `ariadne-repair`: electrical repair by sizing and repeater insertion as a
//! command.
//!
//! ```text
//! ariadne-repair --lef FILE [--lef FILE ...] --def FILE --request FILE --guidance FILE
//!                --def-out FILE [--output FILE]
//! ```
//!
//! The first `--lef` is the technology LEF and every other one a cell LEF.
//! `--request` is an `ariadne-pnr/repair-request/1` document, read with
//! [`RepairOptions::parse_json`], that states the [`RepairOptions`], and
//! `--guidance` the timing guidance of Chronos, read with
//! [`Guidance::parse`]. `--def-out` takes the repaired DEF and the report,
//! JSON of the schema `ariadne-pnr/repair/1`, goes to standard output or to
//! `--output`. The stage is [`repair`]. A stage that refuses the design goes
//! to standard error as its [`RepairError`](ariadne_pnr::repair::RepairError),
//! writes nothing and exits 1, as does an input that does not read; a usage
//! error exits 2; an output that cannot be written exits 3 and leaves no
//! file of the run behind.

#[path = "cli/mod.rs"]
mod cli;

use ariadne_pnr::repair::{repair, Guidance, RepairOptions};
use std::path::PathBuf;
use std::process::ExitCode;

const PROGRAM: &str = "ariadne-repair";
const USAGE: &str = "ariadne-repair: upsize drivers and insert repeaters in a placed DEF design

Usage: ariadne-repair --lef FILE [--lef FILE ...] --def FILE --request FILE --guidance FILE
                      --def-out FILE [--output FILE]

  --lef FILE             LEF 5.8 files: the technology first, then the cells
  --def FILE             DEF 5.8 design to repair, placed
  --request FILE         an ariadne-pnr/repair-request/1 document: the wire,
                         pin and port capacitances, the cells' load limits,
                         the wire length and fanout limits and the optional
                         slew model; the schema is documented in the
                         ariadne_pnr::repair::request module
  --guidance FILE        the ariadne-pnr/chronos-guidance/1 timing guidance:
                         the net records, violations and cells to use
  --def-out FILE         write the repaired DEF here
  --output FILE          write the report here instead of standard output
  --help                 print this text

The report is the ariadne-pnr/repair/1 schema of the ariadne_pnr::repair
module documentation. Exit status: 0 the pass ran (the report says what is
left unrepaired), 1 the stage refused the design or an input does not read
(nothing is written), 2 usage error, 3 an output was not written.
";

/// The parsed command line.
struct Args {
    files: cli::Files,
    request: PathBuf,
    guidance: PathBuf,
}

/// Reads the inputs, repairs the design and writes the DEF and the report.
fn run(args: &Args) -> Result<(), cli::Failure> {
    let library = args.files.library()?;
    let design = args.files.design(&library)?;
    let options = RepairOptions::parse_json(&cli::read(&args.request)?)
        .map_err(|error| cli::unreadable(&args.request, &error.to_string()))?;
    let guidance = Guidance::parse(&cli::read(&args.guidance)?)
        .map_err(|error| cli::unreadable(&args.guidance, &error.to_string()))?;
    let repaired = repair(&design, &library, &guidance, &options).map_err(cli::stage)?;
    cli::emit(
        &[(&args.files.def_out, &repaired.design)],
        args.files.output.as_deref(),
        &repaired.report.to_json(),
    )
}

fn parse_args() -> Result<Args, String> {
    let mut common = cli::Common::default();
    let mut request = None;
    let mut guidance = None;
    let mut arguments = std::env::args_os().skip(1);
    while let Some(flag) = arguments.next() {
        let flag = flag.to_string_lossy().into_owned();
        if common.take(&flag, &mut arguments)? {
            continue;
        }
        match flag.as_str() {
            "--request" => request = Some(PathBuf::from(cli::value(&flag, &mut arguments)?)),
            "--guidance" => guidance = Some(PathBuf::from(cli::value(&flag, &mut arguments)?)),
            "--help" | "-h" => return Err(String::new()),
            other => return Err(format!("unknown argument {other}")),
        }
    }
    Ok(Args {
        files: common.finish(None)?,
        request: request.ok_or("--request is required")?,
        guidance: guidance.ok_or("--guidance is required")?,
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
