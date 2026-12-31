//! The committed clock-tree fixture under `tests/fixtures/cts`: the pass
//! reads it and writes a DEF that reads back legal, with the tree connected
//! from the source through the buffers to every sink and the unrelated nets
//! unchanged; the figures of the report are recomputed here from the final
//! placement by the documented model; and OpenROAD imports the written DEF
//! with the fixture LEFs. Two of the buffers target sites that fixed
//! fillers hold, so legalization moves them: the designed wire loses its
//! balance and the rebalancing restores it.
mod builders;
#[path = "cts/common.rs"]
mod common;

use ariadne_pnr::cts::buffer::{
    insert, BufferReport, Kind, Report, Request, Status, MAX_ITEMS, SKEW_BOUND,
};
use ariadne_pnr::cts::Wire;
use ariadne_pnr::def::{self, Connection, Design, Net, Orientation, Placement};
use ariadne_pnr::lef::{PinDirection, PinUse, Technology};
use ariadne_pnr::legalize;
use common::*;
use std::collections::{HashMap, HashSet};
use std::process::Command;

/// The request of the fixture: a wire of 1 ohm and 1e-4 fF per DBU, clock
/// pins of 2 fF, a small buffer of 1 fF, 1 ohm, 10 fs and a 6 fF limit and
/// a large one of 2 fF, 0.5 ohm, 8 fs and a 20 fF limit.
fn fixture_request() -> Request {
    request(
        "clk",
        Wire {
            resistance: 1.0,
            capacitance: 1e-4,
        },
        vec![
            buffer(6.0, 1.0, 1.0, 10.0),
            strong_buffer(20.0, 2.0, 0.5, 8.0),
        ],
        2.0,
    )
}

fn spelling(connection: &Connection) -> String {
    match connection {
        Connection::Component { component, pin } => format!("{component}/{pin}"),
        Connection::Pin(name) => name.clone(),
    }
}

fn placed(design: &Design, name: &str) -> (def::Position, String) {
    let component = design
        .components
        .iter()
        .find(|entry| entry.name == name)
        .unwrap_or_else(|| panic!("{name} is a component"));
    match component.placement {
        Placement::Placed(at) => (at, component.model.clone()),
        _ => panic!("{name} is not placed"),
    }
}

/// Whether a connection drives its net, by the LEF directions: an `OUTPUT`
/// signal pin of an instance, or an `INPUT` top-level pin.
fn drives(technology: &Technology, design: &Design, connection: &Connection) -> bool {
    match connection {
        Connection::Component { component, pin } => {
            let (_, model) = placed(design, component);
            technology
                .macro_by_name(&model)
                .expect("a macro of the library")
                .pins
                .iter()
                .any(|declared| {
                    declared.name == *pin
                        && !matches!(declared.purpose, PinUse::Power | PinUse::Ground)
                        && declared.direction == PinDirection::Output
                })
        }
        Connection::Pin(name) => {
            design
                .pins
                .iter()
                .find(|pin| pin.name == *name)
                .expect("a top-level pin of the design")
                .direction
                == Some(def::PinDirection::Input)
        }
    }
}

/// The centre of `pin` of `model` placed at `at`, by hand from the
/// library's rectangles and the two orientations of the fixture's rows: `N`
/// adds the pin's offset, `FS` turns the cell upside down, so the offset
/// leaves from the top of the 2.0 micron cell instead of its bottom.
fn placed_pin(model: &str, pin: &str, at: def::Position) -> (f64, f64) {
    let (x, y) = pin_center(model, pin, (0, 0));
    let y = match at.orientation {
        Orientation::N => y,
        Orientation::FS => 2000 - y,
        _ => panic!("the fixture's rows take N and FS only"),
    };
    (
        at.location.0 as f64 + x as f64,
        at.location.1 as f64 + y as f64,
    )
}

/// Walks the tree of `read` from the source pin of the clock net through
/// the buffer outputs and inputs to the sinks: every original sink exactly
/// once, no net twice, every buffer passed once, and one driver per net.
fn trace(read: &Design, original: &Design, technology: &Technology, buffers: usize) {
    let clock = original
        .nets
        .iter()
        .find(|net| net.name == "clk")
        .expect("the clock net");
    let source = spelling(&clock.connections[0]);
    let mut expected: Vec<String> = clock.connections[1..].iter().map(spelling).collect();
    expected.sort();
    let mut visited: HashSet<String> = HashSet::new();
    let mut reached: Vec<String> = Vec::new();
    let mut passed: HashSet<String> = HashSet::new();
    let mut queue = vec!["clk".to_owned()];
    while let Some(name) = queue.pop() {
        assert!(
            visited.insert(name.clone()),
            "net {name} is met twice: a cycle"
        );
        let net = read
            .nets
            .iter()
            .find(|net| net.name == name)
            .unwrap_or_else(|| panic!("net {name} is in the written DEF"));
        let drivers: Vec<String> = net
            .connections
            .iter()
            .filter(|connection| drives(technology, read, connection))
            .map(spelling)
            .collect();
        assert_eq!(drivers.len(), 1, "net {name} has {drivers:?} driving it");
        if name == "clk" {
            assert_eq!(drivers[0], source, "the original source drives clk");
        } else {
            assert_eq!(drivers[0], format!("{}/Z", name.trim_end_matches("_out")));
        }
        for connection in &net.connections {
            if drives(technology, read, connection) {
                continue;
            }
            match connection {
                Connection::Component { component, pin }
                    if component.starts_with("clk_buf") && pin == "A" =>
                {
                    assert!(
                        passed.insert(component.clone()),
                        "buffer {component} is met twice"
                    );
                    queue.push(format!("{component}_out"));
                }
                _ => reached.push(spelling(connection)),
            }
        }
    }
    reached.sort();
    assert_eq!(reached, expected);
    assert_eq!(passed.len(), buffers);
}

/// One node of the recomputed tree: its parent, its electrical length, the
/// buffer at its input, if one is there, and the pin at its input.
struct Node {
    parent: Option<usize>,
    length: f64,
    buffer: Option<(String, usize)>,
    pin: Option<(String, (f64, f64))>,
}

/// The arrival of every sink and the load of every buffer, recomputed from
/// the final placement in `read` and the electrical lengths the report
/// lists, by the documented model and independently of the module.
fn recompute(read: &Design, request: &Request, report: &Report) {
    // The source is node 0; the item `i` of `wire` ends at node `i + 1`.
    let mut nodes = vec![Node {
        parent: None,
        length: 0.0,
        buffer: None,
        pin: None,
    }];
    let buffers: HashMap<&str, &BufferReport> = report
        .buffers
        .kept
        .iter()
        .map(|buffer| (buffer.component.as_str(), buffer))
        .collect();
    for edge in &report.wire.kept {
        let pin = match &edge.pin {
            Some(pin) if pin.starts_with("clk_buf") => {
                let name = &pin[..pin.find('/').expect("a pin spelling")];
                let (at, model) = placed(read, name);
                let cell_index = request
                    .buffers
                    .iter()
                    .position(|cell| cell.cell == model)
                    .expect("the DEF master identifies the electrical model");
                assert_eq!(buffers[name].cell_index, cell_index);
                (
                    pin.clone(),
                    placed_pin(&model, "A", at),
                    Some((name.to_owned(), cell_index)),
                )
            }
            Some(pin) => {
                let (instance, name) = pin.split_once('/').expect("an instance pin");
                let (at, model) = placed(read, instance);
                (pin.clone(), placed_pin(&model, name, at), None)
            }
            None => (String::new(), edge.to, None),
        };
        assert_eq!(pin.1, edge.to, "the report states where the final pin is");
        nodes.push(Node {
            parent: Some(edge.parent),
            length: edge.wire_dbu,
            buffer: pin.2,
            pin: edge.pin.is_some().then_some((pin.0, pin.1)),
        });
    }
    assert_eq!(nodes.len() - 1, report.wire.total(), "every edge is listed");
    let (at, model) = placed(read, "u_clk");
    assert_eq!(placed_pin(&model, "CK", at), report.wire.kept[0].from);

    let (r, c) = (request.wire.resistance, request.wire.capacitance);
    let count = nodes.len();
    let mut seen = vec![0.0; count];
    let mut stage = vec![0.0; count];
    for index in (0..count).rev() {
        seen[index] = match &nodes[index].buffer {
            Some((_, cell_index)) => request.buffers[*cell_index].input_capacitance_ff,
            None if nodes[index].pin.is_some() => 2.0,
            None => stage[index],
        };
        if let Some(parent) = nodes[index].parent {
            stage[parent] += seen[index] + c * nodes[index].length;
        }
    }
    let mut arrival = vec![0.0; count];
    for index in 0..count {
        let node = &nodes[index];
        let mut at = 0.0;
        if let Some(parent) = node.parent {
            at = arrival[parent] + r * node.length * (c * node.length / 2.0 + seen[index]);
        }
        if let Some((_, cell_index)) = &node.buffer {
            let cell = &request.buffers[*cell_index];
            at += cell.intrinsic_delay_fs + cell.drive_resistance_ohm * stage[index];
        }
        arrival[index] = at;
    }
    let mut sinks: Vec<(String, f64)> = Vec::new();
    let mut largest = f64::NEG_INFINITY;
    for (index, node) in nodes.iter().enumerate().skip(1) {
        match &node.buffer {
            Some((name, cell_index)) => {
                let reported = buffers[name.as_str()];
                let cell = &request.buffers[*cell_index];
                assert!(
                    (reported.load_ff - stage[index]).abs() <= 1e-9 * stage[index],
                    "{name}: {} against {}",
                    reported.load_ff,
                    stage[index]
                );
                assert!(
                    reported.load_ff <= reported.limit_ff,
                    "{name} breaks its limit"
                );
                assert!((reported.limit_ff - cell.max_load_ff).abs() <= 1e-9);
                assert_eq!(reported.status, Status::Pass);
                largest = largest.max(stage[index]);
            }
            None if node.pin.is_some() => {
                sinks.push((node.pin.as_ref().expect("a pin").0.clone(), arrival[index]));
            }
            None => {}
        }
    }
    for (pin, at) in &sinks {
        let reported = report
            .sinks
            .kept
            .iter()
            .find(|sink| &sink.pin == pin)
            .unwrap_or_else(|| panic!("sink {pin} is reported"));
        assert!(
            (reported.arrival_fs[2] - at).abs() <= 1e-9 * at.abs().max(1.0),
            "{pin}: {} against {at}",
            reported.arrival_fs[2]
        );
    }
    let arrivals: Vec<f64> = sinks.iter().map(|(_, at)| *at).collect();
    let latency = arrivals.iter().copied().fold(0.0, f64::max);
    let skew = latency - arrivals.iter().copied().fold(latency, f64::min);
    assert!((report.summary.rebalanced.latency - latency).abs() <= 1e-9 * latency);
    assert!((report.summary.rebalanced.skew - skew).abs() <= 1e-9 * latency);
    assert!(skew <= SKEW_BOUND * latency, "residual skew {skew}");
    let (value, _, _) = report.summary.largest_load.clone().unwrap();
    assert!((value - largest).abs() <= 1e-9 * largest);
    assert_eq!(sinks.len(), 16);
}

/// OpenROAD as a black box reads the written DEF with the fixture LEFs
/// through the import recipe `tests/openroad-import.tcl`, copied into a
/// temporary tree whose default inputs are the fixture LEFs and the written
/// DEF: no warning, no error, and the connection count of every net as the
/// tree has it. The recipe finds its inputs relative to its own file, and a
/// containerised `openroad` sees only the working directory and the
/// temporary directory, so the tree grows there.
fn openroad_imports(def_text: &str, read: &Design, technology: &Technology) {
    let version = Command::new("openroad").arg("-version").output();
    let Ok(version) = version else {
        eprintln!("SKIPPED: this test needs openroad on PATH and it is not installed");
        return;
    };
    println!(
        "openroad {}",
        String::from_utf8_lossy(&version.stdout).trim()
    );
    let dir = std::env::temp_dir().join(format!("ariadne-cts-{}", std::process::id()));
    let inputs = dir.join("tests/fixtures/sky130_like");
    std::fs::create_dir_all(&inputs).unwrap();
    std::fs::write(
        dir.join("tests/openroad-import.tcl"),
        include_str!("openroad-import.tcl"),
    )
    .unwrap();
    std::fs::write(inputs.join("technology.lef"), TECHNOLOGY).unwrap();
    std::fs::write(inputs.join("macros.lef"), MACROS).unwrap();
    std::fs::write(inputs.join("design.def"), def_text).unwrap();
    let output = Command::new("openroad")
        .args(["-no_init", "-exit", "tests/openroad-import.tcl"])
        .current_dir(&dir)
        .output()
        .expect("openroad runs");
    let log = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    std::fs::remove_dir_all(&dir).unwrap();
    println!("{log}");
    assert!(output.status.success(), "{log}");
    assert!(log.contains("ARIADNE IMPORT OK"), "{log}");
    assert!(
        !log.lines()
            .any(|line| line.contains("WARNING") || line.contains("ERROR")),
        "{log}"
    );
    let mut counted: HashMap<String, usize> = HashMap::new();
    for line in log.lines() {
        if let Some(rest) = line.strip_prefix("ARIADNE NET ") {
            let words: Vec<&str> = rest.split_whitespace().collect();
            assert!(matches!(words[1], "regular" | "special"), "{line}");
            counted.insert(words[0].to_owned(), words[2].parse().expect("a count"));
        }
    }
    // Every net is imported, with a connection per pin it names; a `( *
    // pin )` connection reaches every instance whose cell declares the pin,
    // the inserted buffers included.
    let nets: Vec<&Net> = read.nets.iter().chain(&read.special_nets).collect();
    assert_eq!(counted.len(), nets.len(), "{log}");
    for net in nets {
        let expected: usize = net
            .connections
            .iter()
            .map(|connection| match connection.wildcard_pin() {
                Some(pin) => read
                    .components
                    .iter()
                    .filter(|component| {
                        technology
                            .macro_by_name(&component.model)
                            .expect("a macro of the library")
                            .pins
                            .iter()
                            .any(|declared| declared.name == pin)
                    })
                    .count(),
                None => 1,
            })
            .sum();
        assert_eq!(counted.get(&net.name), Some(&expected), "net {}", net.name);
    }
}

#[test]
fn the_fixture_reads_back_legal_connected_and_imports() {
    let design = fixture();
    let technology = library();
    let request = fixture_request();
    let buffered = insert(&design, &technology, &request).unwrap();
    let report = &buffered.report;
    assert_eq!(report.summary.sinks, 16);
    assert_eq!(report.summary.buffers, 5);
    assert_eq!(report.summary.stages, 6);
    assert_eq!(report.sinks.omitted, 0);
    assert_eq!(report.wire.total(), buffered.trees[2].nodes.len() - 1);
    assert!(report.wire.total() < MAX_ITEMS);

    // The written DEF reads back unchanged and legal.
    let text = def::write(&buffered.design).unwrap();
    let read = def::validate(&text, &technology).unwrap();
    assert_eq!(read, buffered.design);
    let verification = legalize::verify(&read, &technology).unwrap();
    assert!(verification.is_legal(), "{verification:?}");

    // The tree, and the records the pass does not touch.
    trace(&read, &design, &technology, report.summary.buffers);
    for name in [
        "clk_in", "d0", "d1", "d2", "d3", "q0", "q1", "q2", "q3", "vdd", "vss",
    ] {
        assert_eq!(
            connections(&read, name),
            connections(&design, name),
            "{name}"
        );
    }
    assert_eq!(read.components.len(), design.components.len() + 5);
    assert_eq!(read.nets.len(), design.nets.len() + 5);
    for (before, after) in design.components.iter().zip(&read.components) {
        assert_eq!(before, after, "{}", before.name);
    }
    for (before, after) in design.pins.iter().zip(&read.pins) {
        assert_eq!(before, after, "{}", before.name);
    }
    for net in &read.nets[..design.nets.len()] {
        let before = design
            .nets
            .iter()
            .find(|entry| entry.name == net.name)
            .unwrap();
        assert_eq!(net.purpose, before.purpose);
        assert_eq!(net.non_default_rule, before.non_default_rule);
        assert!(net.routes.is_empty());
    }
    for net in &read.nets[design.nets.len()..] {
        assert_eq!(net.purpose, design.nets[1].purpose);
        assert!(net.routes.is_empty());
    }
    // Every buffer is placed as the report says, and the two whose target
    // sites the fillers hold have moved.
    let moved: Vec<&str> = report
        .buffers
        .kept
        .iter()
        .filter(|buffer| buffer.displacement > 0.0)
        .map(|buffer| buffer.component.as_str())
        .collect();
    assert_eq!(moved, ["clk_buf2", "clk_buf3"]);
    for buffer in &report.buffers.kept {
        let (at, _) = placed(&read, &buffer.component);
        assert_eq!(
            (at.location, at.orientation),
            (buffer.location, buffer.orientation)
        );
        assert_eq!(buffer.orientation, Orientation::FS);
    }

    // The three phases: balanced as designed, displaced by legalization,
    // balanced again.
    assert!(report.summary.designed.skew <= SKEW_BOUND * report.summary.designed.latency);
    assert!(
        report.summary.legalized.skew > 1000.0,
        "{}",
        report.summary.legalized.skew
    );
    assert!(report.summary.rebalanced.skew <= SKEW_BOUND * report.summary.rebalanced.latency);
    assert!(report.summary.rebalanced.wirelength >= report.summary.designed.wirelength);
    // The large cell drives the heaviest load, under its limit; the small
    // cells the others.
    let (largest, name, limit) = report.summary.largest_load.clone().unwrap();
    assert_eq!((name.as_str(), limit), ("clk_buf1", 20.0));
    assert!(largest > 6.0);
    for buffer in &report.buffers.kept {
        assert_eq!(buffer.status, Status::Pass);
        assert!(buffer.load_ff <= buffer.limit_ff);
    }
    // The stages: the source drives four sinks and one buffer; every sink
    // and every buffer input is on exactly one stage.
    // The source drives the buffer at the top merge alone; that buffer
    // drives the four buffers of the column pairs, at depth 2, and each of
    // them drives four sinks through junctions. Every load is over the
    // small cell's limit, so every buffer is the large cell: the small one
    // sets where buffering starts.
    let stages = &report.stages.kept;
    assert_eq!(stages.len(), 6);
    let source = &stages[0];
    assert_eq!(source.net, "clk");
    assert_eq!(source.driver, "u_clk/CK");
    assert_eq!(source.status, Status::Unverified);
    assert_eq!((source.sinks, source.buffers, source.depth), (0, 1, 0));
    assert_eq!(
        (stages[1].sinks, stages[1].buffers, stages[1].depth),
        (0, 4, 1)
    );
    for stage in &stages[2..] {
        assert_eq!((stage.sinks, stage.buffers, stage.depth), (4, 0, 2));
    }
    // Every sink is on a stage, and so is every buffer's input.
    let sinks: usize = stages.iter().map(|stage| stage.sinks).sum();
    let inputs: usize = stages.iter().map(|stage| stage.buffers).sum();
    assert_eq!((sinks, inputs), (16, 5));
    assert_eq!(source.cell, None);
    assert!(stages[1..]
        .iter()
        .all(|stage| stage.cell.as_deref() == Some("CtsBufStrong")));
    assert!(stages[1..].iter().all(|stage| stage.component.is_some()));

    // The figures, recomputed from the final placement.
    recompute(&read, &request, report);

    // The same request gives the same DEF and JSON.
    let again = insert(&design, &technology, &request).unwrap();
    assert_eq!(def::write(&again.design).unwrap(), text);
    assert_eq!(again.report.to_json(), report.to_json());
    assert!(report
        .to_json()
        .contains("\"schema\":\"ariadne-pnr/cts/1\""));

    // OpenROAD reads it.
    openroad_imports(&text, &read, &technology);
}

#[test]
fn the_stages_of_the_fixture_match_its_tree() {
    let design = fixture();
    let request = fixture_request();
    let buffered = insert(&design, &library(), &request).unwrap();
    let rebalanced = &buffered.trees[2];
    let count = |kind: Kind| {
        rebalanced
            .nodes
            .iter()
            .filter(|node| node.kind == kind)
            .count()
    };
    // Every load at a merge is over the small cell's 6 fF limit, so all
    // five buffers are the large cell: it holds 9.3 and 11.5 fF. The nodes
    // are the source, sixteen sinks, ten junctions and five buffers.
    assert_eq!(count(Kind::Buffer { cell: 0 }), 0);
    assert_eq!(count(Kind::Buffer { cell: 1 }), 5);
    assert_eq!(count(Kind::Junction), 10);
    assert_eq!(rebalanced.nodes.len(), 1 + 16 + 10 + 5);
    assert!(buffered
        .report
        .buffers
        .kept
        .iter()
        .any(|b| b.cell_index == 1));
    assert!(buffered
        .report
        .wire
        .kept
        .iter()
        .all(|edge| edge.wire_dbu >= 0.0));
}
