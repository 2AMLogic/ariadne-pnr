//! Prints the size of the detailed-routing graph of a placed DEF design,
//! over the whole die and as the guided flow builds it (#271), then runs the
//! detailed search inside the guides. A stage that stops prints its typed
//! error.
//!
//! ```text
//! cargo run -p ariadne-pnr --release --example route_graph -- \
//!     TECH.lef CELLS.lef PLACED.def [PASSES]
//! ```
//!
//! The guided build's size is also split by layer and cause
//! ([`Inputs::graph_split`]). `PASSES` limits the guided search's iterations;
//! the default is the flow's.
//!
//! `nets` counts the nets the inputs hold: those whose every terminal has
//! access, and the only ones with a guide. The graph counters cover more: the
//! guided build also has moves in the access regions of the placed pins of a
//! net left out. `route::flow::route` refuses a design with such a net.

use ariadne_pnr::route::flow::{self, Options};
use ariadne_pnr::route::inputs::{self, Inputs};
use ariadne_pnr::{def, lef};
use std::process::ExitCode;

fn line(build: &str, inputs: &Inputs) {
    let c = inputs.counts;
    let pairs = c.conflicts.zip(c.same_net_conflicts);
    match pairs.map_or_else(|| inputs.conflict_totals(), Ok) {
        Ok((different, same)) => println!(
            "{build}: {} nets, {} nodes, {} moves, {} shapes, {different} different-net pairs, \
             {same} same-net pairs",
            inputs.nets.len(),
            c.nodes,
            c.moves,
            c.shapes,
        ),
        Err(error) => println!("{build}: conflicts: stop: {error:?}"),
    }
}

/// The size of the guided build by layer and cause, one row each, without the
/// rows that hold nothing.
fn split(prepared: &flow::Prepared) {
    let rows = match prepared.inputs.graph_split(&prepared.guide_area) {
        Ok(rows) => rows.unwrap_or_default(),
        Err(error) => return println!("split: stop: {error:?}"),
    };
    println!("layer cause nodes moves also_pin_access shapes different_net same_net");
    for r in rows.iter().filter(|r| r.nodes + r.moves > 0) {
        println!(
            "{} {:?} {} {} {} {} {} {}",
            prepared.inputs.layer_name(r.layer),
            r.cause,
            r.nodes,
            r.moves,
            r.also_pin_access,
            r.shapes,
            r.conflicts,
            r.same_net_conflicts
        );
    }
}

fn run(tech: &str, cells: &str, design: &str, passes: Option<u32>) -> Result<(), String> {
    let read = |path: &str| std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"));
    let mut library = lef::parse(&read(tech)?).map_err(|e| e.to_string())?;
    lef::load_cells(&read(cells)?, &mut library).map_err(|e| e.to_string())?;
    let design = def::validate(&read(design)?, &library).map_err(|e| e.to_string())?;
    match inputs::derive(&design, &library) {
        Ok(inputs) => line("whole die", &inputs),
        Err(error) => println!("whole die: stop: {error:?}"),
    }
    match flow::guided_inputs(&design, &library, &Options::default()) {
        Ok(prepared) => {
            line("guided", &prepared.inputs);
            split(&prepared);
            let mut options = Options::default().detailed;
            options.max_iterations = passes.unwrap_or(options.max_iterations);
            match prepared.inputs.route_guided(&prepared.regions, &options) {
                Ok(routing) => {
                    println!(
                        "guided search: success {}, {} iterations",
                        routing.success, routing.iterations
                    );
                    if let Some(first) = routing.history.first() {
                        println!(
                            "first pass: {} nets, {} unjoined terminals, {} violations",
                            routing.routes.len(),
                            first.unjoined,
                            first.violations
                        );
                    }
                }
                Err(error) => println!("guided search: stop: {error:?}"),
            }
        }
        Err(error) => println!("guided: stop: {error:?}"),
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (tech, cells, design, passes) = match &args[..] {
        [a, b, c] => (a, b, c, None),
        [a, b, c, n] if n.parse::<u32>().is_ok() => (a, b, c, n.parse().ok()),
        _ => {
            eprintln!("Usage: route_graph TECH.lef CELLS.lef PLACED.def [PASSES]");
            return ExitCode::from(2);
        }
    };
    match run(tech, cells, design, passes) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("route_graph: {message}");
            ExitCode::from(1)
        }
    }
}
