//! `ariadne-route`: the routing flow of a placed design as a command.
//!
//! ```text
//! ariadne-route --lef FILE [--lef FILE ...] --def FILE --def-out FILE [--via-cost N]
//!                [--gcell-size X Y] [--max-iterations N] [--output FILE]
//! ```
//!
//! The first `--lef` is the technology LEF and every other one a cell LEF.
//! `--def-out` takes the routed DEF, with the `+ ROUTED` wiring of every
//! signal net, and the report, JSON of the schema `ariadne-pnr/route/1`,
//! goes to standard output or to `--output`. The stage is [`route`] under
//! the [`Options`] the flags set, and a design it cannot route yields its
//! typed [`Error`](ariadne_pnr::route::flow::Error) on standard error,
//! no file and exit 1. A usage error exits 2; an output that cannot be
//! written exits 3 and leaves no file of the run behind.

#[path = "cli/mod.rs"]
mod cli;

use ariadne_pnr::def;
use ariadne_pnr::route::flow::{route, Options};
use std::process::ExitCode;

const PROGRAM: &str = "ariadne-route";
const USAGE: &str = "ariadne-route: route every signal net of a placed DEF design

Usage: ariadne-route --lef FILE [--lef FILE ...] --def FILE --def-out FILE [options]

  --lef FILE             LEF 5.8 files: the technology first, then the cells
  --def FILE             DEF 5.8 design to route, placed
  --def-out FILE         write the routed DEF here
  --via-cost N           cost of a via edge of the coarse grid, in wire edges
                         (default 1)
  --gcell-size X Y       GCell width and height in DEF database units, for a
                         DEF without a GCELLGRID, which gets one from its
                         DIEAREA (default: 3 steps of the finest TRACKS on
                         each axis, the height at most the row pitch). A DEF
                         with a GCELLGRID keeps it
  --max-iterations N     iteration limit of the coarse and the detailed route
                         (default 50)
  --output FILE          write the report here instead of standard output
  --help                 print this text

The report is the ariadne-pnr/route/1 schema of the
ariadne_pnr::route::flow module documentation. Exit status: 0 routed, 1 the
stage refused the design or an input does not read (nothing is written), 2
usage error, 3 an output was not written.
";

/// The parsed command line.
struct Args {
    files: cli::Files,
    options: Options,
}

/// Reads the inputs, routes and writes the DEF and the report.
fn run(args: &Args) -> Result<(), cli::Failure> {
    let library = args.files.library()?;
    let design = args.files.design(&library)?;
    let routed = route(&design, &library, &args.options).map_err(cli::stage)?;
    let def = def::write(&routed.design)
        .map_err(|error| cli::Failure::Output(format!("cannot write the DEF: {error}")))?;
    cli::emit(
        &args.files.def_out,
        &def,
        args.files.output.as_deref(),
        &routed.report.to_json(),
    )
}

fn parse_args() -> Result<Args, String> {
    let mut common = cli::Common::default();
    let mut options = Options::default();
    let mut arguments = std::env::args_os().skip(1);
    while let Some(flag) = arguments.next() {
        let flag = flag.to_string_lossy().into_owned();
        if common.take(&flag, &mut arguments)? {
            continue;
        }
        match flag.as_str() {
            "--via-cost" => options.via_cost = cli::number(&flag, &mut arguments)?,
            "--gcell-size" => {
                let width = cli::number(&flag, &mut arguments)?;
                let height = cli::number(&flag, &mut arguments)?;
                options.gcell_size = Some((width, height));
            }
            "--max-iterations" => {
                let limit = cli::number::<u32>(&flag, &mut arguments)?;
                options.global.max_iterations = limit;
                options.detailed.max_iterations = limit;
            }
            "--help" | "-h" => return Err(String::new()),
            other => return Err(format!("unknown argument {other}")),
        }
    }
    Ok(Args {
        files: common.finish()?,
        options,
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
