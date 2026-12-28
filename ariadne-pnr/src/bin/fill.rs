//! `ariadne-fill`: filler cells for the empty sites of a placed design.
//!
//! ```text
//! ariadne-fill --lef FILE [--lef FILE ...] --def FILE --def-out FILE --filler MACRO [--filler MACRO ...]
//! ```
//!
//! The first `--lef` is the technology LEF and every other one a cell LEF.
//! `--def-out` takes the filled DEF and the report, JSON of the schema
//! `ariadne-pnr/fill/1`, goes to standard output or to `--output`. The stage
//! is [`fill`]. A stage that refuses the design goes to standard error as its
//! [`FillError`](ariadne_pnr::legalize::FillError), writes nothing and exits
//! 1; a usage error exits 2; an output that cannot be written exits 3 and
//! leaves no file of the run behind.

#[path = "cli/mod.rs"]
mod cli;

use ariadne_pnr::def;
use ariadne_pnr::legalize::fill;
use std::process::ExitCode;

const PROGRAM: &str = "ariadne-fill";
const USAGE: &str = "ariadne-fill: fill the empty sites of a placed DEF design with filler cells

Usage: ariadne-fill --lef FILE [--lef FILE ...] --def FILE --def-out FILE \\
                    --filler MACRO [--filler MACRO ...] [--output FILE]

  --lef FILE      LEF 5.8 files: the technology first, then the cells
  --def FILE      placed DEF 5.8 design
  --def-out FILE  write the filled DEF here
  --filler MACRO  a filler cell to use; repeat for each width
  --output FILE   write the report here instead of standard output
  --help          print this text

The report is the ariadne-pnr/fill/1 schema of ariadne_pnr::legalize::fill.
Exit status: 0 filled, 1 the stage refused the design or an input does not
read (nothing is written), 2 usage error, 3 an output was not written.
";

/// The parsed command line.
struct Args {
    files: cli::Files,
    fillers: Vec<String>,
}

/// Reads the inputs, fills and writes the DEF and the report.
fn run(args: &Args) -> Result<(), cli::Failure> {
    let library = args.files.library()?;
    let design = args.files.design(&library)?;
    let filled = fill(&design, &library, &args.fillers).map_err(cli::stage)?;
    let def = def::write(&filled.design)
        .map_err(|error| cli::Failure::Output(format!("cannot write the DEF: {error}")))?;
    cli::emit(
        &args.files.def_out,
        &def,
        args.files.output.as_deref(),
        &filled.report.to_json(),
    )
}

fn parse_args() -> Result<Args, String> {
    let mut common = cli::Common::default();
    let mut fillers = Vec::new();
    let mut arguments = std::env::args_os().skip(1);
    while let Some(flag) = arguments.next() {
        let flag = flag.to_string_lossy().into_owned();
        if common.take(&flag, &mut arguments)? {
            continue;
        }
        match flag.as_str() {
            "--filler" => fillers.push(
                cli::value(&flag, &mut arguments)?
                    .into_string()
                    .map_err(|_| "--filler needs a macro name".to_owned())?,
            ),
            "--help" | "-h" => return Err(String::new()),
            other => return Err(format!("unknown argument {other}")),
        }
    }
    let files = common.finish()?;
    if fillers.is_empty() {
        return Err("--filler is required".to_owned());
    }
    Ok(Args { files, fillers })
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
