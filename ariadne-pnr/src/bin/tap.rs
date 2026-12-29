//! `ariadne-tap`: well-tap cells in the rows of a floorplanned design.
//!
//! ```text
//! ariadne-tap --lef FILE [--lef FILE ...] --def FILE --def-out FILE --tap MACRO --max-distance DBU
//! ```
//!
//! The first `--lef` is the technology LEF and every other one a cell LEF.
//! `--def-out` takes the DEF with the taps and the report, JSON of the schema
//! `ariadne-pnr/tap/1`, goes to standard output or to `--output`. The stage
//! is [`tap`]. A stage that refuses the design goes to standard error as its
//! [`TapError`](ariadne_pnr::legalize::TapError), writes nothing and exits
//! 1; a usage error exits 2; an output that cannot be written exits 3 and
//! leaves no file of the run behind.

#[path = "cli/mod.rs"]
mod cli;

use ariadne_pnr::legalize::tap;
use std::process::ExitCode;

const PROGRAM: &str = "ariadne-tap";
const USAGE: &str = "ariadne-tap: add well-tap cells to the rows of a DEF design

Usage: ariadne-tap --lef FILE [--lef FILE ...] --def FILE --def-out FILE \\
                   --tap MACRO --max-distance DBU [--output FILE]

  --lef FILE          LEF 5.8 files: the technology first, then the cells
  --def FILE          floorplanned DEF 5.8 design
  --def-out FILE      write the DEF with the taps here
  --tap MACRO         the CLASS CORE WELLTAP cell
  --max-distance DBU  the farthest a point of a row may be from a tap, in DEF
                      database units, along the row to the tap's farther edge
  --output FILE       write the report here instead of standard output
  --help              print this text

The report is the ariadne-pnr/tap/1 schema of ariadne_pnr::legalize::tap.
Exit status: 0 tapped, 1 the stage refused the design or an input does not
read (nothing is written), 2 usage error, 3 an output was not written.
";

/// The parsed command line.
struct Args {
    files: cli::Files,
    tap: String,
    max_distance: i64,
}

/// Reads the inputs, adds the taps and writes the DEF and the report.
fn run(args: &Args) -> Result<(), cli::Failure> {
    let library = args.files.library()?;
    let design = args.files.design(&library)?;
    let tapped = tap(&design, &library, &args.tap, args.max_distance).map_err(cli::stage)?;
    cli::emit(
        &[(&args.files.def_out, &tapped.design)],
        args.files.output.as_deref(),
        &tapped.report.to_json(),
    )
}

fn parse_args() -> Result<Args, String> {
    let mut common = cli::Common::default();
    let mut tap = None;
    let mut max_distance = None;
    let mut arguments = std::env::args_os().skip(1);
    while let Some(flag) = arguments.next() {
        let flag = flag.to_string_lossy().into_owned();
        if common.take(&flag, &mut arguments)? {
            continue;
        }
        match flag.as_str() {
            "--tap" => {
                tap = Some(
                    cli::value(&flag, &mut arguments)?
                        .into_string()
                        .map_err(|_| "--tap needs a macro name".to_owned())?,
                )
            }
            "--max-distance" => max_distance = Some(cli::number(&flag, &mut arguments)?),
            "--help" | "-h" => return Err(String::new()),
            other => return Err(format!("unknown argument {other}")),
        }
    }
    let files = common.finish(None)?;
    Ok(Args {
        files,
        tap: tap.ok_or_else(|| "--tap is required".to_owned())?,
        max_distance: max_distance.ok_or_else(|| "--max-distance is required".to_owned())?,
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
