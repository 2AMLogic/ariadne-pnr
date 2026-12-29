//! The SG13G2-like fixture set under `tests/fixtures/ihp_sg13g2_like`: it
//! round-trips, and goes through metrics, global placement, clock-tree
//! buffering, filler insertion and routing. The routed result is judged by
//! `legalize::verify`, two gates of `ariadne-check`, a `klt drc` deck on a
//! stream of its route geometry and an OpenROAD import. The tests that need
//! `openroad`, or `klt` and `klayout`, print `SKIPPED` and return without
//! them, which is not evidence of a verdict.

#[path = "json/mod.rs"]
mod json;

use ariadne_pnr::check::{self, Status};
use ariadne_pnr::cts::buffer::{self, Request};
use ariadne_pnr::def::{self, Design, Placement};
use ariadne_pnr::gds::{self, LayerMap, Stream};
use ariadne_pnr::lef::{self, LayerKind, Technology};
use ariadne_pnr::legalize;
use ariadne_pnr::metrics::{self, MetricsOptions};
use ariadne_pnr::place::global::{self, GlobalPlaceOptions};
use ariadne_pnr::power;
use ariadne_pnr::route::flow;
use json::Json;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

const TECH: &str = include_str!("fixtures/ihp_sg13g2_like/technology.lef");
const CELLS: &str = include_str!("fixtures/ihp_sg13g2_like/macros.lef");
const DEF: &str = include_str!("fixtures/ihp_sg13g2_like/design.def");
const REQUEST: &str = include_str!("fixtures/ihp_sg13g2_like/request.json");
const LAYER_MAP: &str = include_str!("fixtures/ihp_sg13g2_like/layer_map.json");
const RULES: &str = include_str!("fixtures/ihp_sg13g2_like/route.rules");
const DECK: &str = include_str!("fixtures/ihp_sg13g2_like/route.drc");
const IMPORT: &str = include_str!("routed-import.tcl");

const ROUTING: [&str; 7] = [
    "Metal1",
    "Metal2",
    "Metal3",
    "Metal4",
    "Metal5",
    "TopMetal1",
    "TopMetal2",
];
const FILLERS: [&str; 3] = ["SgFill4", "SgFill2", "SgFill1"];

/// The technology with the abstracts of the cell file appended.
fn library() -> Technology {
    let mut library = lef::parse(TECH).expect("the technology LEF reads");
    let cells = lef::parse(CELLS).expect("the cell LEF reads");
    assert_eq!(library.scale, cells.scale);
    library.macros.extend(cells.macros);
    library
}

fn committed() -> Design {
    def::validate(DEF, &library()).expect("the DEF reads against the library")
}

/// The placed, buffered, filled and routed design, computed once. Each stage
/// must succeed and leave a placement `legalize::verify` accepts.
fn routed() -> &'static Design {
    static ROUTED: OnceLock<Design> = OnceLock::new();
    ROUTED.get_or_init(|| {
        let library = library();
        let legal = |design: &Design, stage: &str| {
            let found = legalize::verify(design, &library).expect("verification runs");
            assert!(found.is_legal(), "{stage}: {found:?}");
        };
        let options = GlobalPlaceOptions::default();
        let placed = global::place(&committed(), &library, &options)
            .expect("the design places")
            .legalized
            .design;
        legal(&placed, "placement");
        // Metrics need a location for every component.
        let measured = metrics::evaluate(&placed, &library, &MetricsOptions::default(), None)
            .expect("the placed design measures");
        assert!(measured.to_json().contains("\"schema\""));
        let request = Request::parse_json(REQUEST).expect("the CTS request reads");
        let buffered = buffer::insert(&placed, &library, &request).expect("the clock buffers");
        assert!(buffered.report.summary.buffers > 0);
        legal(&buffered.design, "clock-tree buffering");
        let filled = legalize::fill(&buffered.design, &library, &FILLERS.map(str::to_owned))
            .expect("the rows fill");
        assert_eq!(filled.report.empty_sites, 0);
        assert_eq!(filled.report.unbound_pins(), 0);
        legal(&filled.design, "filler insertion");
        let routed = flow::route(&filled.design, &library, &flow::Options::default())
            .expect("the design routes");
        // No net is left with a same-net spacing gap (#285). Unlike the deck,
        // this needs no external tool.
        let gaps: Vec<_> = routed
            .report
            .findings
            .iter()
            .filter(|finding| finding.contains("same-net spacing"))
            .collect();
        assert!(gaps.is_empty(), "{gaps:?}");
        let routed = routed.design;
        legal(&routed, "routing");
        routed
    })
}

fn routed_text() -> String {
    def::write(routed()).expect("the DEF writes")
}

fn map() -> LayerMap {
    LayerMap::parse_json(LAYER_MAP).expect("the layer map reads")
}

fn stream(text: &str) -> Stream {
    let design = def::parse(text).expect("the DEF reads");
    gds::route_geometry(&design, &library(), &map()).expect("the DEF streams")
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ariadne-sg13g2-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a temporary directory");
    dir
}

/// Whether `tool` can be used. Only a tool that no `PATH` directory holds is
/// skipped; one that is there and does not start fails the test.
fn on_path(tool: &str, flag: &str) -> bool {
    let installed = std::env::var_os("PATH").is_some_and(|path| {
        std::env::split_paths(&path).any(|dir| dir.join(tool).symlink_metadata().is_ok())
    });
    if !installed {
        eprintln!("SKIPPED: this test needs {tool} on PATH and it is not installed");
        return false;
    }
    let output = Command::new(tool)
        .arg(flag)
        .output()
        .unwrap_or_else(|why| panic!("{tool} is on PATH and does not start: {why}"));
    assert!(
        output.status.success(),
        "{tool} {flag} failed with {}: {}{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    true
}

/// The exit codes of `klt drc` for a clean layout and for one with violations.
const CLEAN: i32 = 0;
const VIOLATIONS: i32 = 3;

/// Runs `klt drc` with the deck on `layout`, a GDS file of `dir`, and requires
/// the exit code `exit`: a report printed by a run that failed is no verdict.
fn klt_drc(dir: &Path, layout: &str, control: Option<&str>, exit: i32) -> Json {
    std::fs::write(dir.join("route.drc"), DECK).unwrap();
    std::fs::write(dir.join("route.rules"), RULES).unwrap();
    let mut command = Command::new("klt");
    command.args([
        "drc",
        layout,
        "--engine",
        "klayout",
        "--deck-file",
        "route.drc",
        "--expect-rule-categories-file",
        "route.rules",
        "--format",
        "json",
    ]);
    if let Some(control) = control {
        command.args(["--negative-control", control]);
    }
    let output = command.current_dir(dir).output().expect("klt drc runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(
        output.status.code(),
        Some(exit),
        "klt drc {layout} exited with {}: {stdout}{stderr}",
        output.status
    );
    Json::parse(&stdout).unwrap_or_else(|why| panic!("no report ({why}): {stdout}{stderr}"))
}

/// Hand-drawn rectangles, each group far from every other.
#[derive(Default)]
struct Drawing {
    shapes: Vec<gds::Shape>,
    groups: i64,
}

impl Drawing {
    /// Adds rectangles `[x0, y0, x1, y1]`, in nanometres from the group's
    /// own origin, on the named layers.
    fn group(&mut self, rects: &[(&str, [i64; 4])]) {
        let origin = self.groups * 200_000;
        self.groups += 1;
        for &(name, [x0, y0, x1, y1]) in rects {
            let map = map();
            let &(_, layer, datatype) = map
                .entries()
                .iter()
                .find(|(layer, ..)| layer == name)
                .expect("a mapped layer");
            self.shapes.push(gds::Shape {
                layer,
                datatype,
                rect: [x0 + origin, y0, x1 + origin, y1],
                net: String::new(),
            });
        }
    }

    /// Two shapes `length` long and `width` wide, `gap` apart.
    fn pair(&mut self, layer: &str, length: i64, width: i64, gap: i64) {
        let upper = width + gap;
        self.group(&[
            (layer, [0, 0, length, width]),
            (layer, [0, upper, length, upper + width]),
        ]);
    }

    fn write(self, path: PathBuf) {
        let stream = Stream {
            top: "faults".to_owned(),
            dbu_per_micron: 1000,
            shapes: self.shapes,
        };
        std::fs::write(path, stream.gdsii().unwrap()).unwrap();
    }
}

/// Each cut layer with its width and, for the metal below and above it, the
/// two overhangs of its ENCLOSURE, in nanometres.
type Cut = (&'static str, i64, [(&'static str, i64, i64); 2]);
const CUTS: [Cut; 6] = [
    ("Via1", 190, [("Metal1", 10, 50), ("Metal2", 5, 50)]),
    ("Via2", 190, [("Metal2", 5, 50), ("Metal3", 5, 50)]),
    ("Via3", 190, [("Metal3", 5, 50), ("Metal4", 5, 50)]),
    ("Via4", 190, [("Metal4", 5, 50), ("Metal5", 5, 50)]),
    (
        "TopVia1",
        420,
        [("Metal5", 100, 100), ("TopMetal1", 420, 420)],
    ),
    (
        "TopVia2",
        900,
        [("TopMetal1", 500, 500), ("TopMetal2", 500, 500)],
    ),
];

/// Each layer with a minimum area, that area in square nanometres and a
/// width that divides it.
const AREAS: [(&str, i64, i64); 5] = [
    ("Metal1", 90_000, 200),
    ("Metal2", 144_000, 240),
    ("Metal3", 144_000, 240),
    ("Metal4", 144_000, 240),
    ("Metal5", 144_000, 240),
];

/// A square of side `size` at the origin, grown by `x` and `y` on each side.
fn grown(size: i64, x: i64, y: i64) -> [i64; 4] {
    [-x, -y, size + x, size + y]
}

#[test]
fn the_deck_holds_the_grid_area_every_spacing_tier_cut_width_and_enclosure() {
    if !(on_path("klt", "--version") && on_path("klayout", "-v")) {
        return;
    }
    let (mut legal, mut faults) = (Drawing::default(), Drawing::default());
    let mut expected = BTreeSet::new();

    // (layer, length, width, the spacing its table asks for, a gap the tier
    // below allows, the rule)
    let mut tiers = vec![("TopMetal2", 55_000, 6000, 5000, 3000, 1)];
    for (layer, wide, space, minimum) in [
        ("Metal1", 500, 220, 200),
        ("Metal2", 500, 240, 220),
        ("Metal3", 500, 240, 220),
        ("Metal4", 500, 240, 220),
        ("Metal5", 500, 240, 220),
    ] {
        tiers.push((layer, 2000, wide, space, minimum, 1));
        tiers.push((layer, 12_000, 11_000, 600, 400, 2));
    }
    for (layer, length, width, space, gap, tier) in tiers {
        legal.pair(layer, length, width, space);
        faults.pair(layer, length, width, gap);
        expected.insert(format!("{}.widespace.{tier}", layer.to_lowercase()));
    }

    // Exactly the minimum area is legal; 5 nm less in length is not.
    for (layer, area, width) in AREAS {
        let length = area / width;
        assert_eq!(length * width, area);
        legal.group(&[(layer, [0, 0, width, length])]);
        faults.group(&[(layer, [0, 0, width, length - 5])]);
        expected.insert(format!("{}.area.1", layer.to_lowercase()));
    }

    for (cut, size, metals) in CUTS {
        let lower = cut.to_lowercase();
        // Legal in both orientations.
        for turned in [false, true] {
            let mut rects = vec![(cut, grown(size, 0, 0))];
            for (metal, short, long) in metals {
                let (x, y) = if turned { (short, long) } else { (long, short) };
                let [x0, y0, x1, y1] = grown(size, x, y);
                // A TopMetal pad meets its 2 um width on the far sides only.
                let width = if metal.starts_with("Top") { 2000 } else { 0 };
                // A thinner pad grows in `x` to its layer's minimum area.
                let reach = AREAS
                    .iter()
                    .find(|(layer, ..)| *layer == metal)
                    .map_or(0, |(_, area, _)| (area / (y1 - y0) / 5 + 1) * 5);
                rects.push((
                    metal,
                    [x0, y0, x1.max(x0 + width.max(reach)), y1.max(y0 + width)],
                ));
            }
            legal.group(&rects);
        }
        // A cut 40 nm narrow, under generous pads.
        let pads = metals.map(|(metal, ..)| (metal, grown(size, 1000, 1000)));
        faults.group(&[(cut, grown(size - 40, 0, 0)), pads[0], pads[1]]);
        expected.insert(format!("{lower}.width.1"));
        // One metal at a time falls short, the other is generous.
        for (index, (metal, short, long)) in metals.into_iter().enumerate() {
            let pad = if short < long {
                // The smaller overhang everywhere, the larger on neither axis.
                grown(size, short, short)
            } else {
                // 5 nm short on one side.
                [5 - short, -1000, size + 1000, size + 1000]
            };
            faults.group(&[(cut, grown(size, 0, 0)), (metal, pad), pads[1 - index]]);
            expected.insert(format!("{}.{lower}.enclosure.1", metal.to_lowercase()));
        }
    }

    // One vertex pair 1 nm off the 5 nm grid on each layer, on shapes that
    // are otherwise legal.
    for layer in ROUTING {
        faults.group(&[(layer, [1, 0, 4001, 3000])]);
        expected.insert(format!("{}.grid.1", layer.to_lowercase()));
    }
    for (cut, size, metals) in CUTS {
        let pads = metals.map(|(metal, ..)| (metal, grown(size, 1000, 1000)));
        faults.group(&[(cut, [1, 0, size + 1, size]), pads[0], pads[1]]);
        expected.insert(format!("{}.grid.1", cut.to_lowercase()));
    }

    let dir = temp("deck");
    legal.write(dir.join("legal.gds"));
    faults.write(dir.join("faults.gds"));
    let report = klt_drc(&dir, "legal.gds", Some("faults.gds"), CLEAN);
    assert_eq!(
        report.at("status").str(),
        "clean",
        "{} {}",
        report.at("rule_counts").show(),
        dir.display()
    );
    let report = klt_drc(&dir, "faults.gds", None, VIOLATIONS);
    let found = report.at("rule_counts").show();
    let found: BTreeSet<String> = found
        .trim_matches(['{', '}'])
        .split(',')
        .map(str::to_owned)
        .collect();
    assert_eq!(found, expected, "{}", dir.display());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_library_declares_seven_routing_layers_joined_by_vias() {
    let library = library();
    assert_eq!(library.scale.dbu_per_micron(), 1000);
    assert_eq!(library.sites[0].size, (480, 3780));
    let routing: Vec<&str> = library
        .layers
        .iter()
        .filter(|layer| matches!(layer.kind, LayerKind::Routing(_)))
        .map(|layer| layer.name.as_str())
        .collect();
    assert_eq!(routing, ROUTING);
    for pair in ROUTING.windows(2) {
        assert!(
            library.vias.iter().any(|via| {
                pair.iter()
                    .all(|name| via.layers.iter().any(|layer| layer.name == *name))
            }),
            "no via joins {pair:?}"
        );
    }
}

#[test]
fn the_set_round_trips_to_equal_data_and_identical_bytes() {
    let library = library();
    let design = committed();
    let text = def::write(&design).unwrap();
    let reparsed = def::parse(&text).unwrap();
    assert_eq!(reparsed, design);
    assert_eq!(def::write(&reparsed).unwrap(), text);
    assert_eq!(def::validate(&text, &library).unwrap(), design);

    let parts = [TECH, CELLS].map(|source| lef::parse(source).unwrap());
    for part in parts.iter().chain([&library]) {
        let text = lef::write(part).unwrap();
        assert_eq!(lef::parse(&text).unwrap(), *part);
        assert_eq!(lef::write(&lef::parse(&text).unwrap()).unwrap(), text);
    }
}

#[test]
fn the_flow_is_legal_and_passes_the_wiring_gates() {
    let text = routed_text();
    let design = def::validate(&text, &library()).unwrap();
    assert_eq!(&design, routed());
    assert_eq!(def::write(&design).unwrap(), text);
    assert!(design
        .components
        .iter()
        .all(|component| !matches!(component.placement, Placement::Unplaced)));
    // Every signal net is wired, the buffered clock stages included.
    for net in &design.nets {
        assert!(
            net.connections.len() < 2 || !net.routes.is_empty(),
            "{} is unwired",
            net.name
        );
    }
    assert!(design.nets.len() > committed().nets.len());
    // The supply nets are present, so `power_connected` is not vacuous.
    assert_eq!(design.special_nets.len(), 2);
    for net in &design.special_nets {
        assert!(net.name == "VDD" || net.name == "VSS");
        assert!(!net.routes.is_empty() && !net.connections.is_empty());
    }

    let dir = temp("check");
    std::fs::write(dir.join("technology.lef"), TECH).unwrap();
    std::fs::write(dir.join("macros.lef"), CELLS).unwrap();
    std::fs::write(dir.join("routed.def"), &text).unwrap();
    // The tools are named as absent so that only the DEF checks judge.
    let request = r#"{ "schema":"ariadne-pnr/check-request/1", "top":"AriadneSg13g2",
        "inputs":{"netlist":"none.v","def":"routed.def","lef":["technology.lef","macros.lef"],
                  "liberty":["none.lib"]},
        "submission":{"def":"routed.def","netlist":"none.v"},
        "tools":{"yosys":{"binary":"ariadne-no-yosys"}, "klt":{"binary":"ariadne-no-klt"},
                 "openroad":{"binary":"ariadne-no-openroad"}} }"#;
    let report = check::run(&check::parse_request(request, &dir).expect("the request reads"));
    std::fs::remove_dir_all(&dir).unwrap();
    for name in ["nets_routed", "power_connected"] {
        let gate = report.gates.iter().find(|gate| gate.name == name).unwrap();
        assert!(
            !gate.checks.is_empty() && gate.checks.iter().all(|c| c.status() == Status::Pass),
            "{name}: {gate:?}"
        );
    }
}

#[test]
fn klt_drc_passes_the_stream_and_flags_a_seeded_fault() {
    let clean = stream(&routed_text());
    let layers = clean.layers();
    for (name, layer, datatype) in map().entries() {
        assert!(
            layers
                .iter()
                .any(|((l, d), count)| l == layer && d == datatype && *count > 0),
            "no shape on {name}"
        );
    }
    if !(on_path("klt", "--version") && on_path("klayout", "-v")) {
        return;
    }
    // A second TopMetal2 strap 1 um above the lower one, which needs 2 um.
    let text = routed_text();
    let anchor = "+ USE GROUND\n";
    assert_eq!(text.matches(anchor).count(), 1);
    let mut fault = def::parse(&text).unwrap();
    let ground = fault
        .special_nets
        .iter_mut()
        .find(|net| net.name == "VSS")
        .unwrap();
    let mut strap = ground
        .routes
        .iter()
        .flat_map(|route| &route.segments)
        .find(|segment| segment.layer == "TopMetal2" && segment.points.len() == 2)
        .expect("the TopMetal2 strap")
        .clone();
    for point in &mut strap.points {
        point.location.1 += 3000;
    }
    ground.routes[0].segments.push(strap);
    let fault = stream(&def::write(&fault).unwrap());

    let dir = temp("drc");
    std::fs::write(dir.join("clean.gds"), clean.gdsii().unwrap()).unwrap();
    std::fs::write(dir.join("fault.gds"), fault.gdsii().unwrap()).unwrap();
    let report = klt_drc(&dir, "clean.gds", Some("fault.gds"), CLEAN);
    assert_eq!(
        report.at("status").str(),
        "clean",
        "{} {} {}",
        report.at("rule_counts").show(),
        report.at("violations").show(),
        dir.display()
    );
    assert_eq!(report.at("violation_count").int(), 0);
    let coverage = report.at("coverage");
    let checked: BTreeSet<&str> = coverage
        .at("rules_checked")
        .items()
        .map(|rule| rule.str())
        .collect();
    assert_eq!(checked, RULES.lines().collect());
    assert!(coverage.at("skipped").items().next().is_none());
    assert!(coverage.at("rules_skipped").items().next().is_none());
    assert!(coverage.at("known").boolean());
    let faulted = klt_drc(&dir, "fault.gds", None, VIOLATIONS);
    assert_eq!(
        faulted.at("status").str(),
        "violations",
        "{}",
        faulted.show()
    );
    assert!(faulted.at("violation_count").int() > 0);
    assert_eq!(faulted.at("rule_counts").show(), "{topmetal2.space.1}");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// The connections of each net, a `( * pin )` one counted once for every
/// component whose cell declares the pin.
fn connection_counts(design: &Design) -> BTreeMap<String, usize> {
    let library = library();
    design
        .nets
        .iter()
        .chain(&design.special_nets)
        .map(|net| {
            let count = net
                .connections
                .iter()
                .map(|connection| match connection.wildcard_pin() {
                    Some(pin) => design
                        .components
                        .iter()
                        .filter(|component| {
                            let model = library.macro_by_name(&component.model).unwrap();
                            model.pins.iter().any(|declared| declared.name == pin)
                        })
                        .count(),
                    None => 1,
                })
                .sum();
            (net.name.clone(), count)
        })
        .collect()
}

#[test]
fn openroad_imports_the_committed_set_and_the_routed_def() {
    if !on_path("openroad", "-version") {
        return;
    }
    // The committed set: 15 signal nets, and both supply nets on 13 cells.
    let committed_counts = connection_counts(&committed());
    assert_eq!(committed_counts.len(), 17);
    assert_eq!(committed_counts.values().sum::<usize>(), 37 + 2 * 13);
    let cases = [
        ("committed", DEF.to_owned(), committed_counts),
        ("routed", routed_text(), connection_counts(routed())),
    ];
    for (name, text, expected) in cases {
        let dir = temp(&format!("openroad-{name}"));
        std::fs::write(dir.join("technology.lef"), TECH).unwrap();
        std::fs::write(dir.join("macros.lef"), CELLS).unwrap();
        std::fs::write(dir.join("routed.def"), text).unwrap();
        std::fs::write(dir.join("routed-import.tcl"), IMPORT).unwrap();
        let output = Command::new("openroad")
            .current_dir(&dir)
            .args(["-no_init", "-exit", "routed-import.tcl"])
            .output()
            .expect("openroad runs");
        std::fs::remove_dir_all(&dir).unwrap();
        let log = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        println!("{log}");
        assert!(output.status.success(), "{log}");
        assert!(
            !log.lines()
                .any(|line| line.contains("[WARNING") || line.contains("[ERROR")),
            "{name}: {log}"
        );
        let counted: BTreeMap<String, usize> = log
            .lines()
            .filter_map(|line| line.strip_prefix("ARIADNE NET "))
            .map(|line| {
                let words: Vec<&str> = line.split_whitespace().collect();
                (words[0].to_owned(), words[2].parse().unwrap())
            })
            .collect();
        assert_eq!(counted, expected, "{name}");
        let total: usize = expected.values().sum();
        assert!(
            log.contains(&format!("special_nets=2 connections={total}")),
            "{log}"
        );
    }
}

/// The `Min Area` violations OpenROAD's detailed-route DRC finds in `text`.
fn openroad_min_area(name: &str, text: &str) -> usize {
    let dir = temp(name);
    for (file, data) in [
        ("technology.lef", TECH),
        ("macros.lef", CELLS),
        ("routed.def", text),
        ("routed-min-area.tcl", include_str!("routed-min-area.tcl")),
    ] {
        std::fs::write(dir.join(file), data).unwrap();
    }
    let output = Command::new("openroad")
        .current_dir(&dir)
        .args(["-no_init", "-exit", "routed-min-area.tcl"])
        .output()
        .expect("openroad runs");
    let log = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        output.status.success() && log.contains("ARIADNE DRC DONE"),
        "{log}"
    );
    let report = std::fs::read_to_string(dir.join("drc.rpt")).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    report.matches("violation type: Min Area").count()
}

#[test]
fn openroad_finds_no_min_area_violation_in_the_routed_def() {
    if !on_path("openroad", "-version") {
        return;
    }
    // OpenROAD's detailed router takes one GCELLGRID pattern per axis, and
    // the derived grid ends each axis with a second one. The grid only
    // divides its work, so it is dropped here.
    let mut text = routed_text();
    for last in [
        "GCELLGRID X 31680 DO 2 STEP 1920 ;\n",
        "GCELLGRID Y 31500 DO 2 STEP 2100 ;\n",
    ] {
        assert!(text.contains(last), "{text}");
        text = text.replace(last, "");
    }
    assert_eq!(openroad_min_area("min-area", &text), 0);
    // The control: a lone under-area pad in the left margin is reported.
    let mut seeded = def::parse(&text).unwrap();
    let mut probe = seeded.nets[0].clone();
    probe.name = "probe".to_owned();
    probe.connections.clear();
    probe.routes.truncate(1);
    probe.routes[0].segments.truncate(1);
    let segment = &mut probe.routes[0].segments[0];
    segment.layer = "Metal3".to_owned();
    segment.points.truncate(1);
    segment.points[0].location = (6000, 5040);
    segment.points[0].vias.clear();
    segment.points[0].patches = vec![[-100, -100, 100, 100]];
    seeded.nets.push(probe);
    seeded.net_order.clear();
    let seeded = def::write(&seeded).unwrap();
    assert_eq!(openroad_min_area("min-area-control", &seeded), 1);
}

#[test]
fn the_generated_supply_stacks_meet_the_minimum_area() {
    // The committed supply stripes are in the side margins, where
    // `ariadne-power` places no strap, so the grid is generated anew here with
    // a `TopMetal1` strap of each net over the rows.
    let mut input = committed();
    for net in &mut input.special_nets {
        net.routes.clear();
    }
    let request = power::Request::parse_json(
        r#"{ "schema": "ariadne-pnr/power-request/1",
          "supplies": [ { "net": "VDD", "use": "POWER" }, { "net": "VSS", "use": "GROUND" } ],
          "rails": { "layer": "Metal1", "width": 440 },
          "straps": [
            { "net": "VDD", "layer": "TopMetal1", "width": 1640, "pitch": 30000, "offset": 3000 },
            { "net": "VSS", "layer": "TopMetal1", "width": 1640, "pitch": 30000, "offset": 12000 }
          ],
          "vias": ["SgVia1", "SgVia2", "SgVia3", "SgVia4", "SgTopVia1"] }"#,
    )
    .expect("the power request reads");
    let outcome = power::generate(&input, &library(), &request).expect("the grid builds");
    let text = def::write(&outcome.design).expect("the DEF writes");
    // The first crossing of `VDD` has the bars the committed stacks have.
    for bar in [
        "Metal2 200 + SHAPE STRIPE ( 10200 10980 ) ( 10200 11700 )",
        "Metal3 200 + SHAPE STRIPE ( 9840 11340 ) ( 10560 11340 )",
        "Metal4 200 + SHAPE STRIPE ( 10200 10980 ) ( 10200 11700 )",
    ] {
        assert!(text.contains(bar), "{bar} in\n{text}");
    }

    let geometry = |name: &str, text: &str| {
        let dir = temp(name);
        std::fs::write(dir.join("technology.lef"), TECH).unwrap();
        std::fs::write(dir.join("macros.lef"), CELLS).unwrap();
        std::fs::write(dir.join("power.def"), text).unwrap();
        let request = r#"{ "schema":"ariadne-pnr/check-request/1", "top":"AriadneSg13g2",
            "inputs":{"netlist":"none.v","def":"power.def",
                      "lef":["technology.lef","macros.lef"], "liberty":["none.lib"]},
            "submission":{"def":"power.def","netlist":"none.v"},
            "tools":{"yosys":{"binary":"ariadne-no-yosys"}, "klt":{"binary":"ariadne-no-klt"},
                     "openroad":{"binary":"ariadne-no-openroad"}} }"#;
        let report = check::run(&check::parse_request(request, &dir).expect("the request reads"));
        std::fs::remove_dir_all(&dir).unwrap();
        report
            .gates
            .iter()
            .find(|gate| gate.name == "power_connected")
            .and_then(|gate| gate.checks.iter().find(|part| part.name == "def_geometry"))
            .expect("the check")
            .findings
            .iter()
            .map(|finding| finding.code)
            .collect::<BTreeSet<_>>()
    };
    // The cells are unplaced, which leaves their pins unverified and nothing
    // else to report.
    assert_eq!(geometry("power", &text), BTreeSet::from(["pin_unplaced"]));
    // The control: without the bars the stacks are under the minimum.
    let mut bare = outcome.design.clone();
    for net in &mut bare.special_nets {
        for route in &mut net.routes {
            route.segments.retain(|segment| {
                !matches!(segment.layer.as_str(), "Metal2" | "Metal3" | "Metal4")
                    || segment.points.len() == 1
            });
        }
    }
    let bare = def::write(&bare).expect("the DEF writes");
    assert_eq!(
        geometry("power-bare", &bare),
        BTreeSet::from(["min_area", "pin_unplaced"])
    );
}
