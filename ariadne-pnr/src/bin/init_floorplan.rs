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

/// Reads the inputs, makes the floorplan and writes the DEF and the report.
fn run(args: &Args) -> Result<(), cli::Failure> {
    let library = cli::library(&args.lefs)?;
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
        netlist,
        def_out,
        output,
        top: top.ok_or_else(|| missing("--top"))?,
        site: site.ok_or_else(|| missing("--site"))?,
        shape,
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
