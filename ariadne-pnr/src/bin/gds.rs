//! `ariadne-gds`: the route geometry of a DEF design as a GDSII stream.
//!
//! ```text
//! ariadne-gds --lef FILE [--lef FILE ...] --def FILE --layer-map FILE --gds FILE
//!              [--output FILE]
//! ```
//!
//! The first `--lef` is the technology LEF and every other one a cell LEF.
//! `--gds` (or `--out-gds`) takes what [`route_geometry`] and
//! [`Stream::gdsii`](ariadne_pnr::gds::Stream::gdsii) give under the
//! `ariadne-pnr/layer-map/1` document of `--layer-map`, and the
//! `ariadne-pnr/gds/1` report goes to standard output or to `--output`. The
//! command's map may not give two LEF layers one GDSII pair. A failure prints
//! `ariadne-gds: <category>: <reason>` on standard error; see [`USAGE`] for
//! the exit statuses.

#[path = "cli/mod.rs"]
mod cli;

use ariadne_pnr::gds::{route_geometry, LayerMap, Report, StreamError};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const PROGRAM: &str = "ariadne-gds";
const USAGE: &str = "ariadne-gds: stream the route wiring and vias of a DEF design to GDSII

Usage: ariadne-gds --lef FILE [--lef FILE ...] --def FILE --layer-map FILE
                   --gds FILE [--output FILE]

  --lef FILE             LEF 5.8 files: the technology first, then the cells
  --def FILE             DEF 5.8 design whose wiring is drawn
  --layer-map FILE       ariadne-pnr/layer-map/1 JSON: {\"LEF layer\": [layer, datatype]}
  --gds FILE             write the GDSII stream here
  --out-gds FILE         the same as --gds
  --output FILE          write the report here instead of standard output
  --help                 print this text

The report is the ariadne-pnr/gds/1 schema. Exit status: 0 written, 1 an input
does not read or the geometry is refused (nothing is written), 2 usage error,
3 an output was not written.
";

/// The parsed command line.
struct Args {
    inputs: cli::Inputs,
    layer_map: PathBuf,
    gds: PathBuf,
}

/// A failed run: its machine-readable category, the reason and the status.
struct Refusal {
    category: &'static str,
    reason: String,
    status: u8,
}

fn refusal(category: &'static str, reason: String) -> Refusal {
    Refusal {
        category,
        reason,
        status: cli::EXIT_FAILURE,
    }
}

fn input(category: &'static str, error: cli::InputError) -> Refusal {
    refusal(
        category,
        format!("{}: {}", cli::show(&error.path), error.message),
    )
}

/// Reads the layer map of the command: a [`LayerMap`] that gives no GDSII
/// pair to two layers.
fn layer_map(path: &Path) -> Result<LayerMap, Refusal> {
    let text = cli::read(path).map_err(|error| input("layer_map", error))?;
    let refuse = |reason: String| refusal("layer_map", format!("{}: {reason}", cli::show(path)));
    let map = LayerMap::parse_json(&text).map_err(|error| refuse(error.to_string()))?;
    let mut pairs = BTreeMap::new();
    for (name, layer, datatype) in map.entries() {
        if let Some(first) = pairs.insert((layer, datatype), name) {
            return Err(refuse(format!(
                "{first} and {name} are both drawn on GDS pair [{layer}, {datatype}]"
            )));
        }
    }
    Ok(map)
}

/// The refusal of the geometry of the DEF at `path`.
fn geometry(path: &Path, error: StreamError) -> Refusal {
    let category = match error {
        StreamError::UnmappedLayer(_) => "unmapped_layer",
        StreamError::Inexact(..) => "inexact_geometry",
        _ => "unsupported_geometry",
    };
    refusal(category, format!("{}: {error}", cli::show(path)))
}

/// Reads the inputs, draws the stream and writes it and the report.
fn run(args: &Args) -> Result<(), Refusal> {
    let library = cli::library(&args.inputs.lefs).map_err(|error| input("lef", error))?;
    let design = cli::design(&args.inputs.def, &library).map_err(|error| input("def", error))?;
    let map = layer_map(&args.layer_map)?;
    let refuse = |error| geometry(&args.inputs.def, error);
    let stream = route_geometry(&design, &library, &map).map_err(refuse)?;
    let gdsii = stream.gdsii().map_err(refuse)?;
    let report = Report::new(&design, &stream, &gdsii).to_json();
    cli::emit_files(
        vec![(args.gds.clone(), gdsii)],
        args.inputs.output.as_deref(),
        &report,
    )
    .map_err(|failure| match failure {
        cli::Failure::SharedDestination(_) => Refusal {
            category: "usage",
            reason: match args.inputs.output {
                Some(_) => "--gds and --output must name different files",
                None => "--gds and standard output must name different files",
            }
            .to_owned(),
            status: cli::EXIT_USAGE,
        },
        _ => Refusal {
            category: "output",
            reason: failure.to_string(),
            status: cli::EXIT_OUTPUT,
        },
    })
}

fn parse_args() -> Result<Args, String> {
    let mut common = cli::Common::default();
    let (mut layer_map, mut gds) = (None, None);
    let mut arguments = std::env::args_os().skip(1);
    while let Some(flag) = arguments.next() {
        let flag = flag.to_string_lossy().into_owned();
        match flag.as_str() {
            "--layer-map" => layer_map = Some(PathBuf::from(cli::value(&flag, &mut arguments)?)),
            "--gds" | "--out-gds" => gds = Some(PathBuf::from(cli::value(&flag, &mut arguments)?)),
            "--help" | "-h" => return Err(String::new()),
            // The one common flag that is not this command's.
            "--def-out" => return Err(format!("unknown argument {flag}")),
            other => {
                if !common.take(other, &mut arguments)? {
                    return Err(format!("unknown argument {other}"));
                }
            }
        }
    }
    let args = Args {
        inputs: common.inputs()?,
        layer_map: layer_map.ok_or_else(|| cli::missing("--layer-map"))?,
        gds: gds.ok_or_else(|| cli::missing("--gds"))?,
    };
    cli::distinct(
        std::iter::once(("--gds", args.gds.as_path()))
            .chain(args.inputs.output.as_deref().map(|p| ("--output", p))),
    )?;
    Ok(args)
}

fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(args) => args,
        Err(message) if message.is_empty() => return cli::usage(PROGRAM, &message, USAGE),
        Err(message) => return cli::usage(PROGRAM, &format!("usage: {message}"), USAGE),
    };
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(refusal) => {
            eprintln!("{PROGRAM}: {}: {}", refusal.category, refusal.reason);
            ExitCode::from(refusal.status)
        }
    }
}
