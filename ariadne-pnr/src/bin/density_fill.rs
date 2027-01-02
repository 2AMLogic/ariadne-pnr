//! `ariadne-density-fill`: dummy rectangles for the density rules of a
//! layout, as a command.
//!
//! ```text
//! ariadne-density-fill --lef FILE [--lef FILE ...] --def FILE --gds FILE
//!                      --request FILE --gds-out FILE [--output FILE]
//! ```
//!
//! [`fill`](ariadne_pnr::density_fill::fill) defines the placement. A layer
//! that stays below its target is a result in the report, not a failure.

#[path = "cli/mod.rs"]
mod cli;

use ariadne_pnr::density_fill::{fill, Request};
use std::path::PathBuf;
use std::process::ExitCode;

const PROGRAM: &str = "ariadne-density-fill";
const USAGE: &str = "ariadne-density-fill: add unconnected dummy rectangles to a full GDSII layout

Usage: ariadne-density-fill --lef FILE [--lef FILE ...] --def FILE --gds FILE
                            --request FILE --gds-out FILE [--output FILE]

  --lef FILE             LEF 5.8 files: the technology first, then the cells
  --def FILE             DEF 5.8 design: its die, blockages and placed cells
  --gds FILE             the merged GDSII layout of that design, cells included
  --request FILE         ariadne-pnr/density-fill-request/1 document; lengths
                         are in nanometres and densities in percent
  --gds-out FILE         write the filled GDSII here
  --output FILE          write the report here instead of standard output
  --help                 print this text

The report is the ariadne-pnr/density-fill/1 schema. It gives the density of
each selected layer before and after, and any shortfall from its target.
Exit status: 0 written, with or without a shortfall, 1 an input does not read
or is refused (nothing is written), 2 usage error, 3 an output was not written.
";

struct Args {
    inputs: cli::Inputs,
    gds: PathBuf,
    request: PathBuf,
    gds_out: PathBuf,
}

fn run(args: &Args) -> Result<(), cli::Failure> {
    let library = cli::library(&args.inputs.lefs)?;
    let design = cli::design(&args.inputs.def, &library)?;
    let request = Request::parse_json(&cli::read(&args.request)?)
        .map_err(|error| cli::unreadable(&args.request, &error.to_string()))?;
    let gdsii = std::fs::read(&args.gds)
        .map_err(|error| cli::unreadable(&args.gds, &format!("cannot read the file: {error}")))?;
    let filled = fill(&design, &library, &gdsii, &request).map_err(cli::stage)?;
    cli::emit_files(
        vec![(args.gds_out.clone(), filled.gdsii)],
        args.inputs.output.as_deref(),
        &filled.report.to_json(),
    )
}

fn parse_args() -> Result<Args, String> {
    let mut common = cli::Common::default();
    let (mut gds, mut request, mut gds_out) = (None, None, None);
    let mut arguments = std::env::args_os().skip(1);
    while let Some(flag) = arguments.next() {
        let flag = flag.to_string_lossy().into_owned();
        let file = match flag.as_str() {
            "--gds" => &mut gds,
            "--request" => &mut request,
            "--gds-out" => &mut gds_out,
            "--help" | "-h" => return Err(String::new()),
            // The one common flag that is not this command's.
            "--def-out" => return Err(format!("unknown argument {flag}")),
            other => {
                if !common.take(other, &mut arguments)? {
                    return Err(format!("unknown argument {other}"));
                }
                continue;
            }
        };
        *file = Some(PathBuf::from(cli::value(&flag, &mut arguments)?));
    }
    let args = Args {
        inputs: common.inputs()?,
        gds: gds.ok_or_else(|| cli::missing("--gds"))?,
        request: request.ok_or_else(|| cli::missing("--request"))?,
        gds_out: gds_out.ok_or_else(|| cli::missing("--gds-out"))?,
    };
    cli::distinct(
        std::iter::once(("--gds-out", args.gds_out.as_path()))
            .chain(args.inputs.output.as_deref().map(|p| ("--output", p))),
    )?;
    Ok(args)
}

fn main() -> ExitCode {
    cli::command(PROGRAM, USAGE, parse_args(), run)
}
