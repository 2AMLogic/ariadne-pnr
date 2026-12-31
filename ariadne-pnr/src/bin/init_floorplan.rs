//! `ariadne-init-floorplan`: a floorplan DEF from a netlist and LEF.
//!
//! ```text
//! ariadne-init-floorplan --lef FILE [--lef FILE ...] --netlist FILE --top NAME \
//!     --site NAME --def-out FILE (--utilization PCT | --die ... --core ...)
//! ```
//!
//! The first `--lef` is the technology LEF and every other one a cell LEF.
//! `--def-out` takes the DEF and the report, JSON of the schema
//! `ariadne-pnr/init-floorplan/1`, goes to standard output or to `--output`.
//! The stage is [`init_floorplan`]. A refused design goes to standard error
//! as its [`InitError`](ariadne_pnr::init_floorplan::InitError), writes
//! nothing and exits 1; a usage error exits 2; an output that cannot be
//! written exits 3 and leaves no file of the run behind.

#[path = "cli/mod.rs"]
mod cli;

use ariadne_pnr::geometry::{Dbu, DbuScale};
use ariadne_pnr::init_floorplan::{init_floorplan, Options, Outline};
use ariadne_pnr::lef::{AxisValues, LayerKind, Technology};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::process::ExitCode;

const PROGRAM: &str = "ariadne-init-floorplan";
const USAGE: &str = "ariadne-init-floorplan: make a floorplan DEF from a mapped netlist and LEF

Usage: ariadne-init-floorplan --lef FILE [--lef FILE ...] --netlist FILE
                              --top NAME --site NAME --def-out FILE
                              (--utilization PCT [--aspect-ratio R]
                               [--core-margin UM]
                               | --die X0 Y0 X1 Y1 --core X0 Y0 X1 Y1)

  --lef FILE         LEF 5.8 files: the technology first, then the cells
  --tracks FILE      platform track grid, one LAYER X|Y OFFSET PITCH per line (microns)
  --netlist FILE     mapped, flat Verilog netlist
  --top NAME         module of the netlist to floorplan
  --site NAME        LEF SITE of the rows
  --def-out FILE     write the DEF here
  --output FILE      write the report here instead of standard output
  --utilization PCT  percent of the core the cells are to fill
  --aspect-ratio R   core height over core width (default 1)
  --core-margin UM   microns from the core to the die edge (default 0)
  --die X0 Y0 X1 Y1  die box in microns
  --core X0 Y0 X1 Y1 core box in microns
  --help             print this text

The report is the ariadne-pnr/init-floorplan/1 schema of the
ariadne_pnr::init_floorplan module. Exit status: 0 made, 1 the stage refused
the design or an input does not read (nothing is written), 2 usage error, 3 an
output was not written.
";

/// A length as written, in microns: its DBUs depend on the LEF.
type Microns = String;

enum Shape {
    Boxes {
        die: [Microns; 4],
        core: [Microns; 4],
    },
    Utilization {
        utilization_pct: f64,
        aspect_ratio: f64,
        core_margin: Microns,
    },
}

/// The parsed command line.
struct Args {
    lefs: Vec<PathBuf>,
    netlist: PathBuf,
    tracks: Option<PathBuf>,
    def_out: PathBuf,
    output: Option<PathBuf>,
    top: String,
    site: String,
    shape: Shape,
}

fn dbu(scale: DbuScale, flag: &str, text: &str) -> Result<Dbu, cli::Failure> {
    scale
        .parse_microns(text)
        .map_err(|error| cli::Failure::Stage(format!("{flag} {text}: {error}")))
}

/// Override the routing grid for floorplan generation with a platform's tracks.info.
fn platform_tracks(library: &mut Technology, text: &str) -> Result<(), String> {
    let mut seen = BTreeSet::new();
    for (line, raw) in text.lines().enumerate() {
        let mut fields = raw.split('#').next().unwrap_or_default().split_whitespace();
        let Some(name) = fields.next() else { continue };
        let error = |reason: &str| format!("tracks line {}: {reason}", line + 1);
        let (Some(axis @ ("X" | "Y")), Some(offset), Some(pitch), None) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            return Err(error("expected LAYER X|Y OFFSET PITCH"));
        };
        if !seen.insert((name, axis)) {
            return Err(error("duplicate layer and axis"));
        }
        let microns = |s| {
            library
                .scale
                .parse_microns(s)
                .map_err(|e| error(&format!("{e}")))
        };
        let (offset, pitch) = (microns(offset)?, microns(pitch)?);
        if pitch <= 0 {
            return Err(error("pitch must be positive"));
        }
        let Some(LayerKind::Routing(routing)) = library
            .layers
            .iter_mut()
            .find(|l| l.name == name)
            .map(|l| &mut l.kind)
        else {
            return Err(error(&format!("{name} is not a routing layer")));
        };
        let pair = |v| match v {
            AxisValues::One(v) => (v, v),
            AxisValues::Two(x, y) => (x, y),
        };
        let (px, py) = pair(routing.pitch);
        let (ox, oy) = routing.offset.map(pair).unwrap_or((px / 2, py / 2));
        let replace = |x, y, value| {
            if axis == "X" {
                AxisValues::Two(value, y)
            } else {
                AxisValues::Two(x, value)
            }
        };
        routing.pitch = replace(px, py, pitch);
        routing.offset = Some(replace(ox, oy, offset));
    }
    Ok(())
}

/// Reads the inputs, makes the floorplan and writes the DEF and the report.
fn run(args: &Args) -> Result<(), cli::Failure> {
    let mut library = cli::library(&args.lefs)?;
    if let Some(path) = &args.tracks {
        platform_tracks(&mut library, &cli::read(path)?).map_err(cli::Failure::Stage)?;
    }
    let netlist = cli::read(&args.netlist)?;
    let scale = library.scale;
    let outline = match &args.shape {
        Shape::Boxes { die, core } => {
            let corners = |flag, text: &[Microns; 4]| {
                let mut out = [0; 4];
                for (out, text) in out.iter_mut().zip(text) {
                    *out = dbu(scale, flag, text)?;
                }
                Ok::<_, cli::Failure>(out)
            };
            Outline::Boxes {
                die: corners("--die", die)?,
                core: corners("--core", core)?,
            }
        }
        Shape::Utilization {
            utilization_pct,
            aspect_ratio,
            core_margin,
        } => Outline::Utilization {
            utilization_pct: *utilization_pct,
            aspect_ratio: *aspect_ratio,
            core_margin: dbu(scale, "--core-margin", core_margin)?,
        },
    };
    let options = Options {
        top: args.top.clone(),
        site: args.site.clone(),
        outline,
    };
    let made = init_floorplan(&netlist, &library, &options).map_err(cli::stage)?;
    cli::emit(
        &[(&args.def_out, &made.design)],
        args.output.as_deref(),
        &made.report.to_json(),
    )
}

fn parse_args() -> Result<Args, String> {
    let mut lefs = Vec::new();
    let (mut netlist, mut def_out, mut output) = (None, None, None);
    let mut tracks = None;
    let (mut top, mut site) = (None, None);
    let (mut die, mut core) = (None, None);
    let (mut utilization_pct, mut aspect_ratio, mut core_margin) = (None, None, None);
    let mut arguments = std::env::args_os().skip(1);
    while let Some(flag) = arguments.next() {
        let flag = flag.to_string_lossy().into_owned();
        let mut text = || {
            cli::value(&flag, &mut arguments)?
                .into_string()
                .map_err(|_| format!("{flag} needs UTF-8 text"))
        };
        match flag.as_str() {
            "--lef" => lefs.push(PathBuf::from(cli::value(&flag, &mut arguments)?)),
            "--tracks" => tracks = Some(PathBuf::from(cli::value(&flag, &mut arguments)?)),
            "--netlist" => netlist = Some(PathBuf::from(cli::value(&flag, &mut arguments)?)),
            "--def-out" => def_out = Some(PathBuf::from(cli::value(&flag, &mut arguments)?)),
            "--output" => output = Some(PathBuf::from(cli::value(&flag, &mut arguments)?)),
            "--top" => top = Some(text()?),
            "--site" => site = Some(text()?),
            "--die" => die = Some([text()?, text()?, text()?, text()?]),
            "--core" => core = Some([text()?, text()?, text()?, text()?]),
            "--core-margin" => core_margin = Some(text()?),
            "--utilization" => utilization_pct = Some(cli::number(&flag, &mut arguments)?),
            "--aspect-ratio" => aspect_ratio = Some(cli::number(&flag, &mut arguments)?),
            "--help" | "-h" => return Err(String::new()),
            other => return Err(format!("unknown argument {other}")),
        }
    }
    let missing = |flag: &str| format!("{flag} is required");
    if lefs.is_empty() {
        return Err(missing("--lef"));
    }
    let netlist = netlist.ok_or_else(|| missing("--netlist"))?;
    let def_out: PathBuf = def_out.ok_or_else(|| missing("--def-out"))?;
    let shape = match (utilization_pct, die, core) {
        (Some(utilization_pct), None, None) => Shape::Utilization {
            utilization_pct,
            aspect_ratio: aspect_ratio.unwrap_or(1.0),
            core_margin: core_margin.unwrap_or_else(|| "0".to_owned()),
        },
        (None, Some(die), Some(core)) if aspect_ratio.is_none() && core_margin.is_none() => {
            Shape::Boxes { die, core }
        }
        _ => {
            return Err(
                "give either --utilization (with --aspect-ratio and --core-margin) \
                        or both --die and --core"
                    .to_owned(),
            )
        }
    };
    cli::distinct(
        std::iter::once(("--def-out", def_out.as_path()))
            .chain(output.as_deref().map(|path| ("--output", path))),
    )?;
    Ok(Args {
        lefs,
        tracks,
        netlist,
        def_out,
        output,
        top: top.ok_or_else(|| missing("--top"))?,
        site: site.ok_or_else(|| missing("--site"))?,
        shape,
    })
}

fn main() -> ExitCode {
    cli::command(PROGRAM, USAGE, parse_args(), run)
}
