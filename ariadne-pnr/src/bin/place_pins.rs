//! `ariadne-place-pins`: top-level pin placement as a command.
//!
//! ```text
//! ariadne-place-pins --lef FILE [--lef FILE ...] --def FILE --def-out FILE \
//!     --hor-layer NAME --ver-layer NAME [options]
//! ```
//!
//! The first `--lef` is the technology LEF and every other one a cell LEF.
//! `--def-out` takes the DEF and the report, JSON of the schema
//! `ariadne-pnr/pin-place/1`, goes to standard output or to `--output`. The
//! stage is [`place_pins`]. A refused design goes to standard error as its
//! [`PinPlaceError`](ariadne_pnr::place::pins::PinPlaceError), writes nothing
//! and exits 1; a usage error exits 2; an output that cannot be written exits
//! 3 and leaves no file of the run behind.

#[path = "cli/mod.rs"]
mod cli;

use ariadne_pnr::def;
use ariadne_pnr::place::pins::{place_pins, PinPlaceOptions};
use std::process::ExitCode;

const PROGRAM: &str = "ariadne-place-pins";
const USAGE: &str = "ariadne-place-pins: place the unplaced top-level signal pins on the die edge

Usage: ariadne-place-pins --lef FILE [--lef FILE ...] --def FILE --def-out FILE
                          --hor-layer NAME --ver-layer NAME [options]

  --lef FILE         LEF 5.8 files: the technology first, then the cells
  --def FILE         DEF 5.8 design
  --def-out FILE     write the DEF with its pins placed here
  --output FILE      write the report here instead of standard output
  --hor-layer NAME   horizontal layer for the left and right edges (repeatable)
  --ver-layer NAME   vertical layer for the bottom and top edges (repeatable)
  --depth N          DEF units a pin reaches into the die (default: layer width)
  --help             print this text

The report is the ariadne-pnr/pin-place/1 schema of the
ariadne_pnr::place::pins module. Exit status: 0 placed, 1 the stage refused
the design or an input does not read (nothing is written), 2 usage error, 3 an
output was not written.
";

/// The parsed command line.
struct Args {
    files: cli::Files,
    options: PinPlaceOptions,
}

/// Reads the inputs, places the pins and writes the DEF and the report.
fn run(args: &Args) -> Result<(), cli::Failure> {
    let library = args.files.library()?;
    let design = args.files.design(&library)?;
    let placed = place_pins(&design, &library, &args.options).map_err(cli::stage)?;
    let def = def::write(&placed.design)
        .map_err(|error| cli::Failure::Output(format!("cannot write the DEF: {error}")))?;
    cli::emit(
        &args.files.def_out,
        &def,
        args.files.output.as_deref(),
        &placed.report.to_json(),
    )
}

fn parse_args() -> Result<Args, String> {
    let mut common = cli::Common::default();
    let mut options = PinPlaceOptions::default();
    let mut arguments = std::env::args_os().skip(1);
    while let Some(flag) = arguments.next() {
        let flag = flag.to_string_lossy().into_owned();
        if common.take(&flag, &mut arguments)? {
            continue;
        }
        let mut layer = |layers: &mut Vec<String>| {
            let value = cli::value(&flag, &mut arguments)?;
            layers.push(value.to_string_lossy().into_owned());
            Ok::<(), String>(())
        };
        match flag.as_str() {
            "--hor-layer" => layer(&mut options.hor_layers)?,
            "--ver-layer" => layer(&mut options.ver_layers)?,
            "--depth" => options.depth = Some(cli::number(&flag, &mut arguments)?),
            "--help" | "-h" => return Err(String::new()),
            other => return Err(format!("unknown argument {other}")),
        }
    }
    let files = common.finish()?;
    for (given, flag) in [
        (&options.hor_layers, "--hor-layer"),
        (&options.ver_layers, "--ver-layer"),
    ] {
        if given.is_empty() {
            return Err(format!("{flag} is required"));
        }
    }
    Ok(Args { files, options })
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
