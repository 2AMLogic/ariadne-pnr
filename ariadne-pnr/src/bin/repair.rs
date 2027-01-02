//! `ariadne-repair`: electrical repair by sizing and repeater insertion, or
//! hold repair by delay insertion, as a command.
//!
//! ```text
//! ariadne-repair --lef FILE [--lef FILE ...] --def FILE --request FILE --guidance FILE
//!                --def-out FILE [--output FILE]
//! ariadne-repair --lef FILE [--lef FILE ...] --def FILE --hold-request FILE --hold-timing FILE
//!                --def-out FILE [--output FILE]
//! ```
//!
//! The first `--lef` is the technology LEF and every other one a cell LEF.
//! `--request` is an `ariadne-pnr/repair-request/1` document, read with
//! [`RepairOptions::parse_json`], that states the [`RepairOptions`], and
//! `--guidance` the timing guidance of Chronos, read with
//! [`Guidance::parse`]. `--def-out` takes the repaired DEF and the report,
//! JSON of the schema `ariadne-pnr/repair/1`, goes to standard output or to
//! `--output`. The stage is [`repair`].
//!
//! With `--hold-request` and `--hold-timing` the command repairs hold alone:
//! the stage is [`repair_hold`], the documents are read with
//! [`HoldOptions::parse_json`] and [`HoldTiming::parse_json`], and the report
//! has the schema `ariadne-pnr/hold-repair/1`. When nothing is edited,
//! `--def-out` takes the bytes of `--def`.
//!
//! A stage that refuses the design goes
//! to standard error as its [`RepairError`](ariadne_pnr::repair::RepairError),
//! writes nothing and exits 1, as does an input that does not read; a usage
//! error exits 2; an output that cannot be written exits 3 and leaves no
//! file of the run behind.

#[path = "cli/mod.rs"]
mod cli;

use ariadne_pnr::def;
use ariadne_pnr::repair::hold::{repair_hold, HoldOptions, HoldTiming};
use ariadne_pnr::repair::{repair, Guidance, RepairOptions};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const PROGRAM: &str = "ariadne-repair";
const USAGE: &str = "ariadne-repair: upsize drivers and insert repeaters in a placed DEF design,
or insert delay cells where it fails hold

Usage: ariadne-repair --lef FILE [--lef FILE ...] --def FILE --request FILE --guidance FILE
                      --def-out FILE [--output FILE]
       ariadne-repair --lef FILE [--lef FILE ...] --def FILE
                      --hold-request FILE --hold-timing FILE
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
  --hold-request FILE    an ariadne-pnr/hold-repair-request/1 document: the
                         hold and setup margins and the delay cells. It
                         selects hold repair, which takes no --request and
                         no --guidance
  --hold-timing FILE     an ariadne-pnr/hold-timing/1 document: the hold and
                         setup slack of the timing endpoints
  --def-out FILE         write the repaired DEF here
  --output FILE          write the report here instead of standard output
  --help                 print this text

The report is the ariadne-pnr/repair/1 schema of the ariadne_pnr::repair
module documentation, or for hold repair the ariadne-pnr/hold-repair/1 schema
of ariadne_pnr::repair::hold. Exit status: 0 the pass ran (the report says what is
left unrepaired), 1 the stage refused the design or an input does not read
(nothing is written), 2 usage error, 3 an output was not written.
";

/// The parsed command line.
struct Args {
    files: cli::Files,
    mode: Mode,
}

/// The pass to run, with its documents.
enum Mode {
    Electrical { request: PathBuf, guidance: PathBuf },
    Hold { request: PathBuf, timing: PathBuf },
}

/// Reads the inputs, repairs the design and writes the DEF and the report.
fn run(args: &Args) -> Result<(), cli::Failure> {
    match &args.mode {
        Mode::Electrical { request, guidance } => electrical(&args.files, request, guidance),
        Mode::Hold { request, timing } => hold(&args.files, request, timing),
    }
}

fn hold(files: &cli::Files, request: &Path, timing: &Path) -> Result<(), cli::Failure> {
    let library = files.library()?;
    let text = cli::read(&files.def)?;
    let design = def::validate(&text, &library)
        .map_err(|diagnostic| cli::unreadable(&files.def, &diagnostic.to_string()))?;
    let options = HoldOptions::parse_json(&cli::read(request)?)
        .map_err(|error| cli::unreadable(request, &error))?;
    let evidence = HoldTiming::parse_json(&cli::read(timing)?)
        .map_err(|error| cli::unreadable(timing, &error))?;
    let repaired = repair_hold(&design, &library, &evidence, &options).map_err(cli::stage)?;
    let report = repaired.report.to_json();
    if repaired.report.edits.total() == 0 {
        // The writer need not spell a DEF as its author did.
        let outputs = vec![(files.def_out.clone(), text)];
        return cli::emit_texts(outputs, files.output.as_deref(), &report);
    }
    cli::emit(
        &[(&files.def_out, &repaired.design)],
        files.output.as_deref(),
        &report,
    )
}

fn electrical(files: &cli::Files, request: &Path, guidance: &Path) -> Result<(), cli::Failure> {
    let library = files.library()?;
    let design = files.design(&library)?;
    let options = RepairOptions::parse_json(&cli::read(request)?)
        .map_err(|error| cli::unreadable(request, &error.to_string()))?;
    let guidance = Guidance::parse(&cli::read(guidance)?)
        .map_err(|error| cli::unreadable(guidance, &error.to_string()))?;
    let repaired = repair(&design, &library, &guidance, &options).map_err(cli::stage)?;
    cli::emit(
        &[(&files.def_out, &repaired.design)],
        files.output.as_deref(),
        &repaired.report.to_json(),
    )
}

fn parse_args() -> Result<Args, String> {
    let mut common = cli::Common::default();
    let mut request = None;
    let mut guidance = None;
    let mut hold_request = None;
    let mut hold_timing = None;
    let mut arguments = std::env::args_os().skip(1);
    while let Some(flag) = arguments.next() {
        let flag = flag.to_string_lossy().into_owned();
        if common.take(&flag, &mut arguments)? {
            continue;
        }
        match flag.as_str() {
            "--request" => request = Some(PathBuf::from(cli::value(&flag, &mut arguments)?)),
            "--guidance" => guidance = Some(PathBuf::from(cli::value(&flag, &mut arguments)?)),
            "--hold-request" => {
                hold_request = Some(PathBuf::from(cli::value(&flag, &mut arguments)?));
            }
            "--hold-timing" => {
                hold_timing = Some(PathBuf::from(cli::value(&flag, &mut arguments)?));
            }
            "--help" | "-h" => return Err(String::new()),
            other => return Err(format!("unknown argument {other}")),
        }
    }
    let files = common.finish(None)?;
    let mode = if hold_request.is_some() || hold_timing.is_some() {
        if request.is_some() || guidance.is_some() {
            return Err("hold repair takes no --request and no --guidance".to_owned());
        }
        Mode::Hold {
            request: hold_request.ok_or("--hold-request is required")?,
            timing: hold_timing.ok_or("--hold-timing is required")?,
        }
    } else {
        Mode::Electrical {
            request: request.ok_or("--request is required")?,
            guidance: guidance.ok_or("--guidance is required")?,
        }
    };
    Ok(Args { files, mode })
}

fn main() -> ExitCode {
    cli::command(PROGRAM, USAGE, parse_args(), run)
}
