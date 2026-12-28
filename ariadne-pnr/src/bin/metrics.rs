//! `ariadne-metrics`: the metrics evaluator as a command.
//!
//! ```text
//! ariadne-metrics --lef FILE [--lef FILE]... --def FILE [--reference FILE]
//!                 [--grid COLSxROWS] [--envelope X0 Y0 X1 Y1] [--top-hotspots N]
//!                 [--top-nets N] [--top-groups N] [--output FILE]
//! ```
//!
//! The first `--lef` file is the technology LEF and each further one a cell
//! LEF whose macros join the first file's library, the order
//! [`ariadne_pnr::lef::parse`] and [`ariadne_pnr::lef::load_cells`] read and the `lef` list of a check
//! request names them.
//!
//! The report goes to standard output, or to `--output`. A failure goes to
//! standard error as JSON, [`MetricsError::to_json`]: `{"schema":
//! "ariadne-pnr/metrics/4", "error": {"diagnostics": [{"code", "subject",
//! "message"}], "omitted": n}}`. The exit status is 0 for a report, 1 for a
//! failure and 2 for a usage error.

#[path = "cli/mod.rs"]
mod cli;

use ariadne_pnr::def;
use ariadne_pnr::metrics::{self, Code, Envelope, MetricsError, MetricsOptions, Reference};
use cli::show;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

const USAGE: &str = "ariadne-metrics: physical metrics of a placed DEF design as JSON

Usage: ariadne-metrics --lef FILE [--lef FILE]... --def FILE [options]

  --lef FILE             the technology LEF; repeat to append a cell LEF
  --def FILE             DEF 5.8 design to evaluate
  --reference FILE       DEF 5.8 design holding the reference placement
  --grid COLSxROWS       bin grid, 1 to 256 bins per axis (default 16x16)
  --envelope X0 Y0 X1 Y1 closed rectangle to evaluate in DEF DBU
                         (default: a rectangular DIEAREA)
  --top-hotspots N       hotspots to list, 0 to 1000 (default 100)
  --top-nets N           nets to list, 0 to 1000 (default 100)
  --top-groups N         groups to list, 0 to 1000 (default 100)
  --output FILE          write the report here instead of standard output
  --help                 print this text

Distances are DEF DBU, areas square DEF DBU. The schema is documented in the
`ariadne_pnr::metrics` module documentation.
";

/// The parsed command line.
struct Args {
    lef: Vec<PathBuf>,
    def: PathBuf,
    reference: Option<PathBuf>,
    output: Option<PathBuf>,
    options: MetricsOptions,
}

/// Reads the LEF and DEF files, evaluates and writes the report.
fn run(args: &Args) -> Result<(), MetricsError> {
    let started = Instant::now();
    let library = cli::library(&args.lef).map_err(invalid_input)?;
    let design = read_design(&args.def)?;
    let reference = match &args.reference {
        Some(path) => Some(Reference::from_design(&read_design(path)?)?),
        None => None,
    };
    let report = metrics::evaluate(&design, &library, &args.options, reference.as_ref())?;
    let json = report.to_json();
    match &args.output {
        Some(path) => std::fs::write(path, json).map_err(|error| {
            MetricsError::single(Code::InvalidInput, show(path), error.to_string())
        })?,
        None => {
            use std::io::Write;
            let mut stdout = std::io::stdout().lock();
            writeln!(stdout, "{json}").map_err(|error| {
                MetricsError::single(Code::InvalidInput, "stdout", error.to_string())
            })?;
        }
    }
    eprintln!("ariadne-metrics: evaluated in {:?}", started.elapsed());
    Ok(())
}

fn read_design(path: &Path) -> Result<def::Design, MetricsError> {
    let text = cli::read(path).map_err(invalid_input)?;
    def::parse(&text)
        .map_err(|error| MetricsError::single(Code::InvalidInput, show(path), error.to_string()))
}

fn invalid_input(error: cli::InputError) -> MetricsError {
    MetricsError::single(Code::InvalidInput, show(&error.path), error.message)
}

fn parse_args() -> Result<Args, String> {
    let mut lef = Vec::new();
    let mut def = None;
    let mut reference = None;
    let mut output = None;
    let mut options = MetricsOptions::default();
    let mut envelope = None;
    let mut arguments = std::env::args_os().skip(1);
    while let Some(flag) = arguments.next() {
        let flag = flag.to_string_lossy();
        let mut value = || {
            arguments
                .next()
                .ok_or_else(|| format!("{flag} needs a value"))
        };
        let mut text = || {
            value()?
                .into_string()
                .map_err(|_| format!("{flag} needs a UTF-8 value"))
        };
        match flag.as_ref() {
            "--lef" => lef.push(PathBuf::from(value()?)),
            "--def" => def = Some(PathBuf::from(value()?)),
            "--reference" => reference = Some(PathBuf::from(value()?)),
            "--output" => output = Some(PathBuf::from(value()?)),
            "--grid" => {
                let grid = text()?;
                let (columns, rows) = grid
                    .split_once(['x', 'X'])
                    .ok_or("--grid takes COLSxROWS, for example 16x16")?;
                options.columns = bin_count(columns)?;
                options.rows = bin_count(rows)?;
            }
            "--envelope" => {
                let mut coordinate = || {
                    text()?
                        .parse()
                        .map_err(|_| format!("{flag} takes an integer in DEF DBU"))
                };
                envelope = Some(Envelope::new(
                    coordinate()?,
                    coordinate()?,
                    coordinate()?,
                    coordinate()?,
                ));
            }
            "--top-hotspots" => options.top_hotspots = limit(&text()?)?,
            "--top-nets" => options.top_nets = limit(&text()?)?,
            "--top-groups" => options.top_groups = limit(&text()?)?,
            "--help" | "-h" => return Err(USAGE.to_owned()),
            other => return Err(format!("unknown argument {other}\n\n{USAGE}")),
        }
    }
    if lef.is_empty() {
        return Err(format!("--lef is required\n\n{USAGE}"));
    }
    options.envelope = envelope;
    Ok(Args {
        lef,
        def: def.ok_or_else(|| format!("--def is required\n\n{USAGE}"))?,
        reference,
        output,
        options,
    })
}

fn bin_count(text: &str) -> Result<usize, String> {
    text.parse()
        .map_err(|_| format!("--grid takes COLSxROWS bin counts, not {text}"))
}

fn limit(text: &str) -> Result<usize, String> {
    text.parse()
        .map_err(|_| format!("a limit takes a nonnegative integer, not {text}"))
}

fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(args) => args,
        Err(usage) => {
            eprint!("{usage}");
            return ExitCode::from(2);
        }
    };
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{}", error.to_json());
            ExitCode::FAILURE
        }
    }
}
