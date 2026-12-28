//! Places and routes one DEF design with the library's entry points, as a
//! harness for designs no committed fixture covers (#252). No command does
//! this yet (#250); until one does, this is the program a script runs.
//!
//! ```text
//! cargo run -p ariadne-pnr --release --example place_route -- \
//!     --technology TECH.lef --cells CELLS.lef --def IN.def \
//!     --placed OUT.def --routed OUT.def --place-report OUT.json \
//!     --route-report OUT.json
//! ```
//!
//! The design is read with [`def::validate`] against the technology LEF and
//! the cell LEF, placed with [`place::global::place`] at its default options
//! and routed with [`route::flow::route`] at its default options. The placed
//! DEF is written before routing starts, so a design the router refuses still
//! leaves its placement to inspect. A stage that fails prints its typed error
//! to standard error in its `Display` and `Debug` forms and exits 1, writing
//! nothing of its own; a usage error exits 2 and an output that cannot be
//! written exits 3.

use ariadne_pnr::def;
use ariadne_pnr::lef;
use ariadne_pnr::place::global::{self, GlobalPlaceOptions};
use ariadne_pnr::route::flow::{self, Options};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "place_route: place and route one DEF design

Usage: place_route --technology FILE --cells FILE --def FILE --placed FILE
                  --routed FILE --place-report FILE --route-report FILE

  --technology FILE      LEF 5.8 technology
  --cells FILE           LEF 5.8 cell library of the technology
  --def FILE             DEF 5.8 design to place and route
  --placed FILE          write the placed DEF here, before routing
  --routed FILE          write the routed DEF here
  --place-report FILE    write the ariadne-pnr/global-place/2 telemetry here
  --route-report FILE    write the ariadne-pnr/route/1 report here
  --help                 print this text

Exit status: 0 placed and routed, 1 a stage failed (its typed error is on
standard error), 2 usage error, 3 output not written.
";

/// The parsed command line.
struct Args {
    technology: PathBuf,
    cells: PathBuf,
    def: PathBuf,
    placed: PathBuf,
    routed: PathBuf,
    place_report: PathBuf,
    route_report: PathBuf,
}

impl Args {
    /// Parses the arguments, or prints the usage and returns `None`.
    fn parse() -> Option<Self> {
        let mut values: Vec<(&str, Option<PathBuf>)> = vec![
            ("--technology", None),
            ("--cells", None),
            ("--def", None),
            ("--placed", None),
            ("--routed", None),
            ("--place-report", None),
            ("--route-report", None),
        ];
        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            if arg == "--help" {
                eprint!("{USAGE}");
                return None;
            }
            let slot = values
                .iter_mut()
                .find(|(name, _)| *name == arg)
                .filter(|(_, value)| value.is_none());
            let Some(slot) = slot else {
                eprint!("place_route: unknown or repeated argument {arg}\n\n{USAGE}");
                return None;
            };
            match args.next() {
                Some(value) => slot.1 = Some(PathBuf::from(value)),
                None => {
                    eprint!("place_route: {arg} needs a file\n\n{USAGE}");
                    return None;
                }
            }
        }
        let missing: Vec<&str> = values
            .iter()
            .filter(|(_, value)| value.is_none())
            .map(|(name, _)| *name)
            .collect();
        if !missing.is_empty() {
            eprint!("place_route: missing {}\n\n{USAGE}", missing.join(", "));
            return None;
        }
        let mut values = values.into_iter().map(|(_, value)| value.expect("checked"));
        let mut next = || values.next().expect("checked");
        Some(Self {
            technology: next(),
            cells: next(),
            def: next(),
            placed: next(),
            routed: next(),
            place_report: next(),
            route_report: next(),
        })
    }
}

fn read(path: &Path, what: &str) -> Result<String, String> {
    std::fs::read_to_string(path)
        .map_err(|error| format!("cannot read the {what} {}: {error}", path.display()))
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    std::fs::write(path, text).map_err(|error| format!("cannot write {}: {error}", path.display()))
}

fn run(args: &Args) -> Result<(), (u8, String)> {
    let mut library = lef::parse(&read(&args.technology, "technology LEF").map_err(|e| (1, e))?)
        .map_err(|error| (1, format!("the technology LEF does not read: {error}")))?;
    lef::load_cells(
        &read(&args.cells, "cell LEF").map_err(|e| (1, e))?,
        &mut library,
    )
    .map_err(|error| (1, format!("the cell LEF does not read: {error}")))?;
    let design = def::validate(&read(&args.def, "DEF").map_err(|e| (1, e))?, &library)
        .map_err(|error| (1, format!("the DEF does not read: {error}")))?;

    let placed = global::place(&design, &library, &GlobalPlaceOptions::default())
        .map_err(|error| (1, format!("place: {error}\nplace (Debug): {error:?}")))?;
    let placed_text = def::write(&placed.legalized.design)
        .map_err(|error| (1, format!("the placed DEF does not write: {error}")))?;
    write(&args.placed, &format!("{placed_text}\n")).map_err(|e| (3, e))?;
    write(
        &args.place_report,
        &format!("{}\n", placed.global.telemetry.to_json()),
    )
    .map_err(|e| (3, e))?;

    let routed = flow::route(&placed.legalized.design, &library, &Options::default())
        .map_err(|error| (1, format!("route: {error}\nroute (Debug): {error:?}")))?;
    let routed_text = def::write(&routed.design)
        .map_err(|error| (1, format!("the routed DEF does not write: {error}")))?;
    write(&args.routed, &format!("{routed_text}\n")).map_err(|e| (3, e))?;
    write(
        &args.route_report,
        &format!("{}\n", routed.report.to_json()),
    )
    .map_err(|e| (3, e))?;
    eprintln!(
        "place_route: placed {} components, routed {} signal nets, {} unverified",
        placed.legalized.design.components.len(),
        routed.report.nets.len(),
        routed.report.unverified
    );
    Ok(())
}

fn main() -> ExitCode {
    let Some(args) = Args::parse() else {
        return ExitCode::from(2);
    };
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err((code, message)) => {
            eprintln!("place_route: {message}");
            ExitCode::from(code)
        }
    }
}
