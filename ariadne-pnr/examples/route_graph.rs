//! Prints the size of the detailed-routing graph of a placed DEF design,
//! over the whole die and as the guided flow builds it (#271), then runs the
//! detailed search inside the guides. A stage that stops prints its typed
//! error.
//!
//! ```text
//! cargo run -p ariadne-pnr --release --example route_graph -- \
//!     TECH.lef CELLS.lef PLACED.def
//! ```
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
    println!(
        "{build}: {} nets, {} nodes, {} moves, {} shapes, {} different-net pairs, \
         {} same-net pairs",
        inputs.nets.len(),
        c.nodes,
        c.moves,
        c.shapes,
        c.conflicts,
        c.same_net_conflicts
    );
}

fn run(tech: &str, cells: &str, design: &str) -> Result<(), String> {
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
            let options = Options::default().detailed;
            match prepared.inputs.route_guided(&prepared.regions, &options) {
                Ok(routing) => println!(
                    "guided search: success {}, {} iterations",
                    routing.success, routing.iterations
                ),
                Err(error) => println!("guided search: stop: {error:?}"),
            }
        }
        Err(error) => println!("guided: stop: {error:?}"),
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [tech, cells, design] = &args[..] else {
        eprintln!("Usage: route_graph TECH.lef CELLS.lef PLACED.def");
        return ExitCode::from(2);
    };
    match run(tech, cells, design) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("route_graph: {message}");
            ExitCode::from(1)
        }
    }
}
