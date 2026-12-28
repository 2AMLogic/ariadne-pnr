//! `ariadne-cts`: the clock-tree buffer insertion as a command.
//!
//! ```text
//! ariadne-cts --lef FILE [--lef FILE ...] --def FILE --request FILE --def-out FILE
//!             [--output FILE]
//! ```
//!
//! The first `--lef` is the technology LEF and every other one a cell LEF.
//! `--request` is an `ariadne-pnr/cts-request/1` document, read with
//! [`Request::parse_json`], that states every field of the [`Request`]:
//! the clock net, the wire parasitics per DBU, the buffer cells and the
//! sink and port capacitances. `--def-out` takes the buffered DEF and the
//! report, JSON of the schema `ariadne-pnr/cts/1`, goes to standard output
//! or to `--output`. The stage is [`insert`]. A stage that refuses the
//! design goes to standard error as its
//! [`BufferError`](ariadne_pnr::cts::buffer::BufferError), writes nothing
//! and exits 1; a request that does not read goes to standard error as its
//! [`RequestError`](ariadne_pnr::cts::request::RequestError) and exits 1;
//! a usage error exits 2; an output that cannot be written exits 3 and
//! leaves no file of the run behind.

#[path = "cli/mod.rs"]
mod cli;

use ariadne_pnr::cts::buffer::{insert, Request};
use ariadne_pnr::def;
use std::path::PathBuf;
use std::process::ExitCode;

const PROGRAM: &str = "ariadne-cts";
const USAGE: &str = "ariadne-cts: insert clock buffers into a placed DEF design

Usage: ariadne-cts --lef FILE [--lef FILE ...] --def FILE --request FILE --def-out FILE
                   [--output FILE]

  --lef FILE             LEF 5.8 files: the technology first, then the cells
  --def FILE             DEF 5.8 design to buffer, placed
  --request FILE         an ariadne-pnr/cts-request/1 document: the clock net,
                         the wire parasitics per DBU, the buffer cells and the
                         sink and port capacitances; the schema is documented
                         in the ariadne_pnr::cts::request module
  --def-out FILE         write the buffered DEF here
  --output FILE          write the report here instead of standard output
  --help                 print this text

The report is the ariadne-pnr/cts/1 schema of the
ariadne_pnr::cts::buffer module documentation. Exit status: 0 buffered, 1 the
stage refused the design or an input does not read (nothing is written), 2
usage error, 3 an output was not written.
";

/// The parsed command line.
struct Args {
    files: cli::Files,
    request: PathBuf,
}

/// Reads the inputs, inserts the buffers and writes the DEF and the report.
fn run(args: &Args) -> Result<(), cli::Failure> {
    let library = args.files.library()?;
    let design = args.files.design(&library)?;
    let text = cli::read(&args.request)?;
    let request = Request::parse_json(&text)
        .map_err(|error| cli::unreadable(&args.request, &error.to_string()))?;
    let buffered = insert(&design, &library, &request).map_err(cli::stage)?;
    let def = def::write(&buffered.design)
        .map_err(|error| cli::Failure::Output(format!("cannot write the DEF: {error}")))?;
    cli::emit(
        &args.files.def_out,
        &def,
        args.files.output.as_deref(),
        &buffered.report.to_json(),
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
    Ok(Args {
        files: common.finish()?,
        request: request.ok_or("--request is required")?,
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
