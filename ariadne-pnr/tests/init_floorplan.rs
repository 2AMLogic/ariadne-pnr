//! `init_floorplan` and `ariadne-init-floorplan`: a floorplan DEF from a
//! netlist and LEF.
//!
//! The last test is opt-in, as `lef_installed_pair` is: it needs the SKY130
//! `sky130_fd_sc_hd` files, named by `ARIADNE_LEF_TECHNOLOGY`,
//! `ARIADNE_LEF_CELLS` and `ARIADNE_LIBERTY_CELLS`, and `yosys` on `PATH`.
//! Without the variables it prints a message and returns.

use ariadne_pnr::def::{self, Axis, Connection, Design, Orientation, PinDirection};
use ariadne_pnr::init_floorplan::{init_floorplan, Floorplan, InitError, Options, Outline};
use ariadne_pnr::lef::{self, Technology};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const TECH: &str = "tests/fixtures/init_floorplan/technology.lef";
const CELLS: &str = "tests/fixtures/init_floorplan/cells.lef";
const COUNTER: &str = "tests/fixtures/init_floorplan/counter_mapped.v";

fn read(path: impl AsRef<Path>) -> String {
    std::fs::read_to_string(path).unwrap()
}

fn library() -> Technology {
    let mut library = lef::parse(&read(TECH)).unwrap();
    lef::load_cells(&read(CELLS), &mut library).unwrap();
    library
}

fn utilization(utilization_pct: f64) -> Outline {
    Outline::Utilization {
        utilization_pct,
        aspect_ratio: 1.0,
        core_margin: 5000,
    }
}

fn options(top: &str, outline: Outline) -> Options {
    Options {
        top: top.to_owned(),
        site: "unithd".to_owned(),
        outline,
    }
}

fn run(netlist: &str, outline: Outline) -> Result<Floorplan, InitError> {
    init_floorplan(netlist, &library(), &options("top", outline))
}

fn net<'a>(design: &'a Design, name: &str) -> &'a [Connection] {
    &design
        .nets
        .iter()
        .find(|net| net.name == name)
        .unwrap()
        .connections
}

fn on(component: &str, pin: &str) -> Connection {
    Connection::Component {
        component: component.to_owned(),
        pin: pin.to_owned(),
    }
}

const SMALL: &str = r#"
/* a comment */ (* top = 1, src = "x *) not the end" *)
module top(a, y, spare, \b.c );
  input [2:1] a; // two bits
  wire [2:1] a;
  output y;
  inout spare;
  input \b.c ;
  wire \u0.n ;
  (* keep *) sky130_fd_sc_hd__nor2_1 \u0.g  (
    .A(a[1]), .B(a[2]), .Y(\u0.n )
  );
  sky130_fd_sc_hd__nor2_1 g1 (.A(\u0.n ), .B(\b.c ), .Y(y));
endmodule
"#;

#[test]
fn reads_vectors_and_plain_escaped_names_into_pins_and_nets() {
    let design = run(SMALL, utilization(50.0)).unwrap().design;
    let pins: Vec<_> = design
        .pins
        .iter()
        .map(|pin| (pin.name.as_str(), pin.direction.unwrap()))
        .collect();
    assert_eq!(
        pins,
        [
            ("a[1]", PinDirection::Input),
            ("a[2]", PinDirection::Input),
            ("y", PinDirection::Output),
            ("spare", PinDirection::Inout),
            ("b.c", PinDirection::Input),
        ]
    );
    assert_eq!(
        net(&design, "a[2]"),
        [Connection::Pin("a[2]".into()), on("u0.g", "B")]
    );
    assert_eq!(net(&design, "u0.n"), [on("u0.g", "Y"), on("g1", "A")]);
    assert_eq!(net(&design, "spare"), [Connection::Pin("spare".into())]);
    assert_eq!(design.nets.len(), 6);
    let text = def::write(&design).unwrap();
    assert_eq!(def::validate(&text, &library()).unwrap(), design);
}

#[test]
fn takes_directions_from_an_ansi_header() {
    let netlist = "module top(input wire [1:0] a, output y);
        sky130_fd_sc_hd__nor2_1 g (.A(a[0]), .B(a[1]), .Y(y));
        endmodule";
    let design = run(netlist, utilization(30.0)).unwrap().design;
    let names: Vec<_> = design.pins.iter().map(|pin| pin.name.as_str()).collect();
    assert_eq!(names, ["a[0]", "a[1]", "y"]);
}

#[test]
fn rows_lie_in_the_core_on_the_site_grid_and_alternate() {
    let made = init_floorplan(
        &read(COUNTER),
        &library(),
        &options("counter", utilization(40.0)),
    )
    .unwrap();
    let report = &made.report;
    let [x0, y0, x1, y1] = report.core;
    assert_eq!((x0, y0), (5000, 5000));
    assert_eq!(report.die, [0, 0, x1 + 5000, y1 + 5000]);
    assert!(!made.design.rows.is_empty());
    for (index, row) in made.design.rows.iter().enumerate() {
        let repeat = row.repeat.unwrap();
        assert_eq!(row.origin, (5060, 5440 + index as i64 * 2720));
        assert!(row.origin.0 + repeat.count.0 * 460 <= x1);
        assert!(row.origin.1 + 2720 <= y1);
        assert_eq!(
            row.orientation,
            [Orientation::N, Orientation::FS][index % 2]
        );
    }
    assert_eq!(report.requested_utilization_pct, Some(40.0));
    let rows = report.rows as i128 * i128::from(report.sites_per_row) * 460 * 2720;
    assert_eq!(report.row_area, rows);
    assert_eq!(
        report.achieved_utilization_pct,
        report.cell_area as f64 * 100.0 / rows as f64
    );
    assert!(report.achieved_utilization_pct >= 40.0);
    assert!(made
        .design
        .components
        .iter()
        .all(|component| component.placement == def::Placement::Unplaced));
    assert_eq!((report.components, report.pins), (50, 21));
}

#[test]
fn tracks_follow_pitch_and_offset_and_default_to_half_the_pitch() {
    let boxes = Outline::Boxes {
        die: [0, 0, 10_000, 10_000],
        core: [0, 0, 10_000, 10_000],
    };
    let tracks = run(SMALL, boxes).unwrap().design.tracks;
    let found: Vec<_> = tracks
        .iter()
        .map(|t| (t.layers[0].as_str(), t.axis, t.start, t.count, t.step))
        .collect();
    assert_eq!(
        found,
        [
            // PITCH 0.46 0.34 ; OFFSET 0.23 0.17
            ("li1", Axis::X, 230, 22, 460),
            ("li1", Axis::Y, 170, 29, 340),
            ("met1", Axis::X, 170, 29, 340),
            ("met1", Axis::Y, 170, 29, 340),
            // PITCH 0.92 0.69, no OFFSET: 0.46 and 0.345
            ("up", Axis::X, 460, 11, 920),
            ("up", Axis::Y, 345, 14, 690),
        ]
    );
}

#[test]
fn tracks_count_from_the_origin_and_stay_wholly_in_the_die() {
    let boxes = Outline::Boxes {
        die: [1000, -1000, 6000, 6000],
        core: [1000, -1000, 6000, 6000],
    };
    let tracks = run(SMALL, boxes).unwrap().design.tracks;
    // Width 0.17: 230 + 2 * 460 = 1150 is the first wire right of 1085.
    assert_eq!((tracks[0].start, tracks[0].count), (1150, 11));
    // Width 0.17: 170 - 3 * 340 = -850 is the first wire above -915.
    assert_eq!((tracks[1].start, tracks[1].count), (-850, 20));
}

fn gate(body: &str) -> String {
    format!("module top(a, y); input a; output y; {body} endmodule")
}

#[test]
fn refuses_what_it_cannot_floorplan() {
    let refused = |netlist: &str| run(netlist, utilization(50.0)).unwrap_err();
    assert_eq!(
        refused(&gate("BOGUS u (.A(a));")),
        InitError::UnknownCell {
            instance: "u".into(),
            cell: "BOGUS".into()
        }
    );
    for open in [".A(a), .Y(y)", ".A(a), .B(), .Y(y)"] {
        assert_eq!(
            refused(&gate(&format!("sky130_fd_sc_hd__nor2_1 u ({open});"))),
            InitError::UnconnectedInput {
                instance: "u".into(),
                cell: "sky130_fd_sc_hd__nor2_1".into(),
                pin: "B".into()
            }
        );
    }
    let nested = format!(
        "module sub(a); input a; endmodule {}",
        gate("sub u (.a(a));")
    );
    assert_eq!(
        refused(&nested),
        InitError::Hierarchical {
            instance: "u".into(),
            module: "sub".into()
        }
    );
    let fine = gate("sky130_fd_sc_hd__nor2_1 u (.A(a), .B(a), .Y(y));");
    for outline in [
        // Too few sites, a row too narrow, and no row at all.
        utilization(100.0),
        Outline::Boxes {
            die: [0, 0, 1000, 100_000],
            core: [0, 0, 1000, 100_000],
        },
        Outline::Boxes {
            die: [0, 0, 100_000, 2000],
            core: [0, 0, 100_000, 2000],
        },
    ] {
        assert!(matches!(
            run(&fine, outline),
            Err(InitError::CoreTooSmall { .. })
        ));
    }
    assert!(matches!(
        refused(&gate("sky130_fd_sc_hd__nor2_1 u (.Q(a));")),
        InitError::UnknownPin { .. }
    ));
    assert!(matches!(
        refused(&gate("sky130_fd_sc_hd__nor2_1 u (.VPWR(a));")),
        InitError::SupplyConnection { .. }
    ));
    assert!(matches!(
        refused("module other; endmodule"),
        InitError::MissingTop(_)
    ));
}

#[test]
fn refuses_netlist_constructs_rather_than_dropping_them() {
    let nor = "sky130_fd_sc_hd__nor2_1";
    for body in [
        "wire w = a;".to_owned(),
        "supply1 vdd;".to_owned(),
        "always @(*) y = a;".to_owned(),
        "and g (y, a, a);".to_owned(),
        format!("{nor} u (.A(1'b0), .B(a), .Y(y));"),
        format!("{nor} u (.A({{a}}), .B(a), .Y(y));"),
        format!("{nor} u (.A(a), .B(a), .Y(implicit));"),
        format!("{nor} u (a, a, y);"),
        format!("{nor} #(1) u (.A(a));"),
        format!("{nor} u [1:0] (.A(a));"),
        format!("{nor} \\u[0] (.A(a));"),
        format!("wire [1:0] w; {nor} u (.A(w), .B(a), .Y(y));"),
        "assign y = 1'b0;".to_owned(),
        "assign y = a & a;".to_owned(),
        "assign y = {2{a}};".to_owned(),
        "assign w = a;".to_owned(),
    ] {
        let error = run(&gate(&body), utilization(50.0)).unwrap_err();
        assert!(
            matches!(error, InitError::Unsupported { .. }),
            "{body}: {error}"
        );
    }
    for body in [
        format!("wire [1:0] w; {nor} u (.A(w[2]));"),
        format!("{nor} u (.A(a), .A(a));"),
        "wire [1:0] a;".to_owned(),
        "/* open".to_owned(),
        "assign y = {a, a};".to_owned(),
        "assign y[0] = a;".to_owned(),
    ] {
        let error = run(&gate(&body), utilization(50.0)).unwrap_err();
        assert!(matches!(error, InitError::Syntax { .. }), "{body}: {error}");
    }
}

#[test]
fn an_assign_of_nets_alone_ties_their_bits_into_one_net() {
    let netlist = "module top(a, y, z, p); input a; output y, z; output [1:0] p;
        wire n; wire [3:0] bus; wire [3:0] other;
        sky130_fd_sc_hd__nor2_1 u0 (.A(a), .B(a), .Y(n));
        assign y = n;
        assign z = y;
        assign bus[3:2] = {n, a};
        assign other = bus;
        sky130_fd_sc_hd__nor2_1 u1 (.A(bus[3]), .B(other[2]), .Y(p[0]));
        sky130_fd_sc_hd__nor2_1 u2 (.A(other[1]), .B(a), .Y(p[1]));
        endmodule";
    let design = run(netlist, utilization(50.0)).unwrap().design;
    // A port bit names the net; two ports on one net stay two pins.
    let nets: Vec<_> = design.pins.iter().map(|pin| pin.net.as_str()).collect();
    assert_eq!(nets, ["a", "y", "y", "p[0]", "p[1]"]);
    assert_eq!(
        net(&design, "y"),
        [
            Connection::Pin("y".into()),
            Connection::Pin("z".into()),
            on("u0", "Y"),
            on("u1", "A")
        ]
    );
    assert_eq!(
        net(&design, "a"),
        [
            Connection::Pin("a".into()),
            on("u0", "A"),
            on("u0", "B"),
            on("u1", "B"),
            on("u2", "B")
        ]
    );
    // Bits no port names take the smallest of their names.
    assert_eq!(net(&design, "bus[1]"), [on("u2", "A")]);
    assert_eq!(design.nets.len(), 5);
    let text = def::write(&design).unwrap();
    assert_eq!(def::validate(&text, &library()).unwrap(), design);
}

#[test]
fn an_assign_pairs_the_bits_of_whole_nets_and_selects_by_position() {
    // A whole vector beside a part select or a concatenation, on a
    // descending and on an ascending range: the left index pairs with the
    // left index.
    let netlist = "module top(a, b, y); input a, b; output [3:0] y;
        wire [1:0] down; wire [0:1] up; wire [4:3] part; wire [5:6] rise;
        assign down = {a, b};
        assign part[4:3] = down;
        assign up = {a, b};
        assign rise[5:6] = up;
        sky130_fd_sc_hd__nor2_1 u0 (.A(part[4]), .B(part[3]), .Y(y[0]));
        sky130_fd_sc_hd__nor2_1 u1 (.A(rise[5]), .B(rise[6]), .Y(y[1]));
        endmodule";
    let design = run(netlist, utilization(50.0)).unwrap().design;
    for (net_of, pins) in [("a", "A"), ("b", "B")] {
        assert_eq!(
            net(&design, net_of),
            [
                Connection::Pin(net_of.into()),
                on("u0", pins),
                on("u1", pins)
            ]
        );
    }
}

#[test]
fn refuses_an_assign_that_is_not_the_only_driver() {
    let nor = "sky130_fd_sc_hd__nor2_1 u (.A(a), .B(a), .Y(z));";
    for assigns in [
        // Two sources for one bit, directly and through a vector.
        "assign y = a; assign y = b;",
        "wire [1:0] w; assign w = {a, b}; assign w[1] = b;",
        // A port that is driven from outside.
        "assign a = b;",
        "assign a = y;",
        "assign io = a;",
        // A cell output on the left side, before or after its instance.
        "assign z = a;",
        "wire n; assign n = a; sky130_fd_sc_hd__nor2_1 v (.A(a), .B(a), .Y(n));",
    ] {
        let netlist = format!(
            "module top(a, b, io, y, z); input a, b; inout io; output y, z;
            {nor} {assigns} endmodule"
        );
        let error = run(&netlist, utilization(50.0)).unwrap_err();
        assert!(
            matches!(error, InitError::Unsupported { .. }),
            "{assigns}: {error}"
        );
    }
    // The same source again adds no driver.
    let same = gate("sky130_fd_sc_hd__nor2_1 u (.A(a), .B(a)); assign y = a; assign y = a;");
    run(&same, utilization(50.0)).unwrap();
}

#[test]
fn refuses_a_part_select_written_against_its_declaration() {
    for (declared, select) in [("[3:0]", "w[0:1]"), ("[0:3]", "w[1:0]")] {
        for assign in [
            format!("assign y = {select};"),
            format!("assign {select} = y;"),
        ] {
            let netlist = format!(
                "module top(a, y); input a; output [1:0] y; wire {declared} w;
                {assign} endmodule"
            );
            let error = run(&netlist, utilization(50.0)).unwrap_err();
            assert!(
                matches!(error, InitError::Syntax { .. }),
                "{declared} {assign}: {error}"
            );
        }
    }
}

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ariadne-init-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn command(program: &str, arguments: &[&str]) -> Output {
    Command::new(program).args(arguments).output().unwrap()
}

/// `ariadne-init-floorplan` on the counter, then `ariadne-place-pins` and
/// `ariadne-place`. Gives the three DEFs and the floorplan report.
fn flow(dir: &Path, lefs: [&str; 2], layers: [&str; 2]) -> [PathBuf; 4] {
    let [floorplan, pins, placed, report] =
        ["floorplan.def", "pins.def", "placed.def", "report.json"].map(|name| dir.join(name));
    let path = |p: &Path| p.to_str().unwrap().to_owned();
    let lefs = ["--lef", lefs[0], "--lef", lefs[1]];
    let made = command(
        env!("CARGO_BIN_EXE_ariadne-init-floorplan"),
        &[
            &lefs[..],
            &["--netlist", COUNTER, "--top", "counter", "--site", "unithd"],
            &["--utilization", "40", "--core-margin", "5"],
            &["--def-out", &path(&floorplan), "--output", &path(&report)],
        ]
        .concat(),
    );
    assert!(made.status.success(), "{made:?}");
    let pinned = command(
        env!("CARGO_BIN_EXE_ariadne-place-pins"),
        &[
            &lefs[..],
            &["--def", &path(&floorplan), "--def-out", &path(&pins)],
            &["--hor-layer", layers[0], "--ver-layer", layers[1]],
        ]
        .concat(),
    );
    assert!(pinned.status.success(), "{pinned:?}");
    let done = command(
        env!("CARGO_BIN_EXE_ariadne-place"),
        &[
            &lefs[..],
            &["--def", &path(&pins), "--def-out", &path(&placed)],
        ]
        .concat(),
    );
    assert!(done.status.success(), "{done:?}");
    [floorplan, pins, placed, report]
}

#[test]
fn platform_tracks_override_only_the_named_layer_and_axis() {
    let dir = temp("platform-tracks");
    let tracks = dir.join("tracks.info");
    let output = dir.join("floorplan.def");
    std::fs::write(&tracks, "# offset and pitch, in microns\nup X 0.28 0.56\n").unwrap();
    let make = || {
        command(
            env!("CARGO_BIN_EXE_ariadne-init-floorplan"),
            &[
                "--lef",
                TECH,
                "--lef",
                CELLS,
                "--netlist",
                COUNTER,
                "--top",
                "counter",
                "--site",
                "unithd",
                "--utilization",
                "40",
                "--tracks",
                tracks.to_str().unwrap(),
                "--def-out",
                output.to_str().unwrap(),
            ],
        )
    };
    let made = make();
    assert!(made.status.success(), "{made:?}");
    let text = std::fs::read_to_string(&output).unwrap();
    assert!(text
        .lines()
        .any(|l| l.starts_with("TRACKS X 280 ") && l.ends_with("STEP 560 LAYER up ;")));
    assert!(text
        .lines()
        .any(|l| l.starts_with("TRACKS Y 345 ") && l.ends_with("STEP 690 LAYER up ;")));
    for invalid in [
        "up X 0.28",
        "via X 0.28 0.56",
        "up Y 0 0",
        "up X 0 1\nup X 0 1",
    ] {
        std::fs::write(&tracks, invalid).unwrap();
        assert!(!make().status.success(), "{invalid}");
        assert_eq!(std::fs::read_to_string(&output).unwrap(), text);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn the_counter_goes_through_pins_and_placement_the_same_way_twice() {
    let (first, second) = (temp("first"), temp("second"));
    let outputs = flow(&first, [TECH, CELLS], ["met1", "up"]);
    let again = flow(&second, [TECH, CELLS], ["met1", "up"]);
    for (a, b) in outputs.iter().zip(&again) {
        assert_eq!(read(a), read(b), "{}", a.display());
    }
    assert!(read(&outputs[3]).contains("\"schema\":\"ariadne-pnr/init-floorplan/1\""));
    std::fs::remove_dir_all(first).unwrap();
    std::fs::remove_dir_all(second).unwrap();
}

#[test]
fn the_command_refuses_without_writing() {
    let dir = temp("refusal");
    let out = dir.join("out.def");
    let out = out.to_str().unwrap();
    let base = [
        "--lef",
        TECH,
        "--lef",
        CELLS,
        "--netlist",
        COUNTER,
        "--site",
        "unithd",
        "--def-out",
        out,
    ];
    let status = |extra: &[&str]| {
        command(
            env!("CARGO_BIN_EXE_ariadne-init-floorplan"),
            &[&base[..], extra].concat(),
        )
        .status
        .code()
    };
    // The stage refuses.
    assert_eq!(
        status(&["--top", "nothing", "--utilization", "40"]),
        Some(1)
    );
    assert_eq!(status(&["--top", "counter", "--utilization", "0"]), Some(1));
    // Usage errors.
    assert_eq!(status(&["--top", "counter"]), Some(2));
    assert_eq!(
        status(&[
            "--top",
            "counter",
            "--utilization",
            "40",
            "--die",
            "0",
            "0",
            "1",
            "1"
        ]),
        Some(2)
    );
    assert_eq!(
        status(&["--top", "counter", "--utilization", "40", "--output", out]),
        Some(2)
    );
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    std::fs::remove_dir_all(dir).unwrap();
}

/// What `klt place-and-route` to `floorplan` wrote for the counter at 40 %
/// utilization, aspect ratio 1 and a 5 um margin (klt 0.10.15.dev615,
/// OpenROAD 26Q3-1510, sky130A `sky130_fd_sc_hd`).
fn reference_geometry() -> Vec<String> {
    let mut lines = vec!["DIEAREA ( 0 0 ) ( 41935 41935 ) ;".to_owned()];
    for row in 0..11 {
        let orientation = ["N", "FS"][row % 2];
        let y = 5440 + 2720 * row;
        lines.push(format!(
            "ROW ROW_{row} unithd 5060 {y} {orientation} DO 69 BY 1 STEP 460 0 ;"
        ));
    }
    for (layer, x, y) in [
        ("li1", (230, 91, 460), (170, 123, 340)),
        ("met1", (170, 123, 340), (170, 123, 340)),
        ("met2", (230, 91, 460), (230, 91, 460)),
        ("met3", (340, 61, 680), (340, 61, 680)),
        ("met4", (460, 45, 920), (460, 45, 920)),
        ("met5", (1700, 12, 3400), (1700, 12, 3400)),
    ] {
        for (axis, (start, count, step)) in [("X", x), ("Y", y)] {
            lines.push(format!(
                "TRACKS {axis} {start} DO {count} STEP {step} LAYER {layer} ;"
            ));
        }
    }
    lines
}

#[test]
fn the_installed_sky130_counter_matches_the_reference_and_the_checker() {
    let variables = [
        "ARIADNE_LEF_TECHNOLOGY",
        "ARIADNE_LEF_CELLS",
        "ARIADNE_LIBERTY_CELLS",
    ];
    let [Some(technology), Some(cells), Some(liberty)] =
        variables.map(|name| std::env::var(name).ok())
    else {
        println!("skipped: set {variables:?} to run on the installed PDK");
        return;
    };
    let dir = temp("installed");
    let [floorplan, _, placed, _] = flow(&dir, [&technology, &cells], ["met3", "met2"]);
    let geometry: Vec<_> = read(&floorplan)
        .lines()
        .filter(|line| {
            ["DIEAREA ", "ROW ", "TRACKS "]
                .iter()
                .any(|head| line.starts_with(head))
        })
        .map(str::to_owned)
        .collect();
    assert_eq!(geometry, reference_geometry());

    for (from, to) in [
        (PathBuf::from(&technology), "technology.lef"),
        (PathBuf::from(&cells), "cells.lef"),
        (PathBuf::from(&liberty), "cells.lib"),
        (PathBuf::from(COUNTER), "input.v"),
        (PathBuf::from(COUNTER), "output.v"),
        (placed, "routed.def"),
    ] {
        std::fs::copy(from, dir.join(to)).unwrap();
    }
    std::fs::write(
        dir.join("request.json"),
        read("tests/fixtures/check/request.json").replace("\"chip\"", "\"counter\""),
    )
    .unwrap();
    let checked = Command::new(env!("CARGO_BIN_EXE_ariadne-check"))
        .arg("request.json")
        .current_dir(&dir)
        .output()
        .unwrap();
    // Nothing is routed, so the verdict fails; this gate alone must pass.
    let report = String::from_utf8(checked.stdout).unwrap();
    let report: String = report.split_whitespace().collect();
    assert!(
        report.contains(r#""name":"def_netlist_agree","status":"pass""#),
        "{report}"
    );
    std::fs::remove_dir_all(dir).unwrap();
}
