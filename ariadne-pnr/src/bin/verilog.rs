//! `ariadne-verilog`: the structural Verilog netlist of a DEF design.
//!
//! ```text
//! ariadne-verilog --lef FILE [--lef FILE ...] --def FILE --verilog-out FILE
//!                 [--liberty FILE ...] [--output FILE]
//!                 [--include-physical] [--include-pg]
//! ```
//!
//! The first `--lef` is the technology LEF and every other one a cell LEF.
//! Each `--liberty` gives the declared ranges of cell bus pins
//! ([`CellBuses`]). `--verilog-out` takes the netlist and the report, JSON of the schema
//! `ariadne-pnr/verilog/1`, goes to standard output or to `--output`. The
//! writer is [`netlist`]. A design it refuses goes to standard error as its
//! [`VerilogError`](ariadne_pnr::verilog::VerilogError), writes nothing and
//! exits 1; a usage error exits 2; an output that cannot be written exits 3
//! and leaves no file of the run behind.

#[path = "cli/mod.rs"]
mod cli;

use ariadne_pnr::def;
use ariadne_pnr::verilog::{netlist, CellBuses, Options};
use std::path::PathBuf;
use std::process::ExitCode;

const PROGRAM: &str = "ariadne-verilog";
const USAGE: &str = "ariadne-verilog: write the structural Verilog netlist of a DEF design

Usage: ariadne-verilog --lef FILE [--lef FILE ...] --def FILE --verilog-out FILE \\
                       [--liberty FILE ...] [--output FILE] \\
                       [--include-physical] [--include-pg]

  --lef FILE          LEF 5.8 files: the technology first, then the cells
  --def FILE          DEF 5.8 design
  --liberty FILE      Liberty of the cells, for the bit order of bus pins
  --verilog-out FILE  write the netlist here
  --output FILE       write the report here instead of standard output
  --include-physical  instantiate SOURCE DIST cells that have only supply pins
  --include-pg        connect supply pins and keep the supply ports
  --help              print this text

The report is the ariadne-pnr/verilog/1 schema of ariadne_pnr::verilog.
Exit status: 0 written, 1 the design is refused or an input does not read
(nothing is written), 2 usage error, 3 an output was not written.
";

/// The parsed command line.
struct Args {
    lefs: Vec<PathBuf>,
    liberty: Vec<PathBuf>,
    def: PathBuf,
    verilog: PathBuf,
    output: Option<PathBuf>,
    options: Options,
}

/// Reads the inputs and writes the netlist and the report.
fn run(args: &Args) -> Result<(), cli::Failure> {
    let library = cli::library(&args.lefs)?;
    let design = def::validate(&cli::read(&args.def)?, &library)
        .map_err(|diagnostic| cli::unreadable(&args.def, &diagnostic.to_string()))?;
    let mut cells = CellBuses::default();
    for path in &args.liberty {
        cells
            .add_liberty(&cli::read(path)?)
            .map_err(|message| cli::unreadable(path, &message))?;
    }
    let written = netlist(&design, &library, &cells, &args.options).map_err(cli::stage)?;
    cli::emit_texts(
        vec![(args.verilog.clone(), written.verilog)],
        args.output.as_deref(),
        &written.report.to_json(),
    )
}

fn parse_args() -> Result<Args, String> {
    let (mut lefs, mut def, mut verilog, mut output) = (Vec::new(), None, None, None);
    let mut options = Options::default();
    let mut liberty = Vec::new();
    let mut arguments = std::env::args_os().skip(1);
    while let Some(flag) = arguments.next() {
        let flag = flag.to_string_lossy().into_owned();
        let mut path = || cli::value(&flag, &mut arguments).map(PathBuf::from);
        match flag.as_str() {
            "--lef" => lefs.push(path()?),
            "--liberty" => liberty.push(path()?),
            "--def" => def = Some(path()?),
            "--verilog-out" => verilog = Some(path()?),
            "--output" => output = Some(path()?),
            "--include-physical" => options.include_physical = true,
            "--include-pg" => options.include_pg = true,
            "--help" | "-h" => return Err(String::new()),
            other => return Err(format!("unknown argument {other}")),
        }
    }
    if lefs.is_empty() {
        return Err("--lef is required".to_owned());
    }
    let def = def.ok_or("--def is required")?;
    let verilog = verilog.ok_or("--verilog-out is required")?;
    cli::distinct(
        std::iter::once(("--verilog-out", verilog.as_path()))
            .chain(output.as_deref().map(|path| ("--output", path))),
    )?;
    Ok(Args {
        lefs,
        liberty,
        def,
        verilog,
        output,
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
