//! `ariadne-place`: the global placer with its legalization as a command.
//!
//! ```text
//! ariadne-place --lef FILE [--lef FILE ...] --def FILE --def-out FILE [options]
//! ```
//!
//! The first `--lef` is the technology LEF and every other one a cell LEF.
//! `--def-out` takes the placed DEF and the report, JSON of the schema
//! `ariadne-pnr/global-place/3`, goes to standard output or to `--output`.
//! `--global-def-out` adds the pre-legalization positions for displacement
//! measurement. [`legalize::verify`] checks the final placement before any
//! outputs are published. The stage is [`place`], and the options are [`GlobalPlaceOptions`] under
//! flags of their names. A stage that refuses the design goes to standard
//! error as its
//! [`GlobalPlaceError`](ariadne_pnr::place::global::GlobalPlaceError),
//! writes nothing and exits 1; a usage
//! error exits 2; an output that cannot be written exits 3 and leaves no
//! file of the run behind.

#[path = "cli/mod.rs"]
mod cli;

use ariadne_pnr::legalize;
use ariadne_pnr::place::global::{place, GlobalPlaceOptions};
use ariadne_pnr::place::guidance::Guidance;
use std::path::PathBuf;
use std::process::ExitCode;

const PROGRAM: &str = "ariadne-place";
const USAGE: &str = "ariadne-place: globally place and legalize a DEF design

Usage: ariadne-place --lef FILE [--lef FILE ...] --def FILE --def-out FILE [options]

  --lef FILE             LEF 5.8 files: the technology first, then the cells
  --def FILE             DEF 5.8 design to place
  --def-out FILE         write the placed DEF here
  --global-def-out FILE  write global positions rounded to DEF database units
  --output FILE          write the verified placement report here instead of standard output
  --seed N               seed of the jitter and the fillers (default 1)
  --target-density F     wanted fill of the free area (default 1.0)
  --overflow-threshold F stop at this density overflow (default 0.10)
  --max-iterations N     stop after N iterations (default 1000)
  --max-records N        telemetry records to keep, 2 to 10000 (default 1000)
  --periphery-bias F     weight of compact placement (default 0)
  --cohesion-weight F    weight of group cohesion (default 0)
  --guide-weight F       weight of the GUIDE attraction (default 3)
  --critical-net-weight F  weight of a net of criticality one (default 2)
  --guidance FILE        the net criticality of a timing analysis, an
                         ariadne-pnr/chronos-guidance/1 document
  --help                 print this text

The report is the ariadne-pnr/global-place/3 schema of the
ariadne_pnr::place::global module documentation. Exit status: 0 placed, 1 the
stage refused the design or an input does not read (nothing is written), 2
usage error, 3 an output was not written.
";

/// The parsed command line.
struct Args {
    files: cli::Files,
    options: GlobalPlaceOptions,
    guidance: Option<PathBuf>,
    global_def_out: Option<PathBuf>,
}

/// Reads the inputs, places and writes the DEF and the report.
fn run(args: &Args) -> Result<(), cli::Failure> {
    let library = args.files.library()?;
    let design = args.files.design(&library)?;
    let mut options = args.options.clone();
    if let Some(path) = &args.guidance {
        let text = cli::read(path)?;
        options.guidance = Some(Guidance::parse(&text).map_err(|error| {
            cli::unreadable(path, &format!("the guidance does not read: {error}"))
        })?);
    }
    let placed = place(&design, &library, &options).map_err(cli::stage)?;
    let verification = legalize::verify(&placed.legalized.design, &library).map_err(cli::stage)?;
    if !verification.is_legal() {
        return Err(cli::Failure::Stage(format!(
            "placement verification failed (violation count: {})",
            verification.violation_count
        )));
    }
    let mut designs = vec![(args.files.def_out.as_path(), &placed.legalized.design)];
    let global;
    if let Some(path) = args.global_def_out.as_deref() {
        global = placed.global_design();
        designs.push((path, &global));
    }
    cli::emit(
        &designs,
        args.files.output.as_deref(),
        &placed.report_json(&verification),
    )
}

fn parse_args() -> Result<Args, String> {
    let mut common = cli::Common::default();
    let mut options = GlobalPlaceOptions::default();
    let mut guidance = None;
    let mut global_def_out = None;
    let mut arguments = std::env::args_os().skip(1);
    while let Some(flag) = arguments.next() {
        let flag = flag.to_string_lossy().into_owned();
        if common.take(&flag, &mut arguments)? {
            continue;
        }
        match flag.as_str() {
            "--seed" => options.seed = cli::number(&flag, &mut arguments)?,
            "--target-density" => options.target_density = cli::number(&flag, &mut arguments)?,
            "--overflow-threshold" => {
                options.overflow_threshold = cli::number(&flag, &mut arguments)?
            }
            "--max-iterations" => options.max_iterations = cli::number(&flag, &mut arguments)?,
            "--max-records" => options.max_records = cli::number(&flag, &mut arguments)?,
            "--periphery-bias" => options.periphery_bias = cli::number(&flag, &mut arguments)?,
            "--cohesion-weight" => options.cohesion_weight = cli::number(&flag, &mut arguments)?,
            "--guide-weight" => options.guide_weight = cli::number(&flag, &mut arguments)?,
            "--critical-net-weight" => {
                options.critical_net_weight = cli::number(&flag, &mut arguments)?
            }
            "--global-def-out" => {
                global_def_out = Some(PathBuf::from(cli::value(&flag, &mut arguments)?))
            }
            "--guidance" => guidance = Some(PathBuf::from(cli::value(&flag, &mut arguments)?)),
            "--help" | "-h" => return Err(String::new()),
            other => return Err(format!("unknown argument {other}")),
        }
    }
    Ok(Args {
        files: common.finish(
            global_def_out
                .as_deref()
                .map(|path| ("--global-def-out", path)),
        )?,
        global_def_out,
        options,
        guidance,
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
