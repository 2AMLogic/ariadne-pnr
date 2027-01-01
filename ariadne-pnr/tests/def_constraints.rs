//! `BLOCKAGES`, `REGIONS`, `GROUPS` and component options, on the original
//! `fixtures/constraints.def`. Clauses cited are of the *LEF/DEF 5.8 Language
//! Reference*, “DEF Syntax”.
use ariadne_pnr::def::{self, *};
use ariadne_pnr::lef;
use std::process::Command;

const FIXTURE: &str = include_str!("fixtures/constraints.def");
const HEADER: &str = "DESIGN d ; UNITS DISTANCE MICRONS 1000 ; ";

fn library() -> lef::Technology {
    let mut library =
        lef::parse(include_str!("fixtures/sky130_like/technology.lef")).expect("technology LEF");
    let abstracts = lef::parse(include_str!("fixtures/sky130_like/macros.lef")).expect("macro LEF");
    library.macros.extend(abstracts.macros);
    library
}

fn round_trip(design: &Design) -> String {
    let written = def::write(design).expect("the design writes");
    let read = def::parse(&written).expect("the written file reads");
    assert_eq!(&read, design);
    assert_eq!(def::write(&read).unwrap(), written, "a stable second write");
    written
}

fn rect(x0: i64, y0: i64, x1: i64, y1: i64) -> [(i64, i64); 2] {
    [(x0, y0), (x1, y1)]
}

/// “Components”: every option, in the order of the reference and out of it.
#[test]
fn component_options_read_in_any_order_and_round_trip() {
    let design = def::validate(FIXTURE, &library()).expect("the fixture validates");
    let options: Vec<_> = design.components.iter().map(|c| &c.options).collect();
    assert_eq!(
        *options[0],
        ComponentOptions {
            eeq_master: Some("InvA".into()),
            source: Some(ComponentSource::Netlist),
            halo: Some(Halo {
                soft: false,
                left: 10,
                bottom: 20,
                right: 30,
                top: 40,
            }),
            route_halo: Some(RouteHalo {
                distance: 100,
                min_layer: "Lok".into(),
                max_layer: "S2".into(),
            }),
            weight: Some(3),
            region: Some("core_fence".into()),
        }
    );
    assert_eq!(
        options[1].halo,
        Some(Halo {
            soft: true,
            left: 1,
            bottom: 2,
            right: 3,
            top: 4,
        })
    );
    assert_eq!(options[1].source, Some(ComponentSource::Timing));
    assert_eq!(options[1].region.as_deref(), Some("two_part"));
    assert_eq!(options[1].weight, Some(0));
    assert!(matches!(
        design.components[1].placement,
        Placement::Fixed(_)
    ));
    assert_eq!(options[2].source, Some(ComponentSource::Dist));
    assert_eq!(options[3].source, Some(ComponentSource::User));

    let written = round_trip(&design);
    assert!(
        written.contains(
            "    - u1 InvA + SOURCE TIMING + FIXED ( 3360 0 ) FS + HALO SOFT 1 2 3 4 \
             + WEIGHT 0 + REGION two_part ;"
        ),
        "{written}"
    );
}

/// “Blockages”, “Regions” and “Groups”.
#[test]
fn blockages_regions_and_groups_round_trip() {
    let design = def::parse(FIXTURE).expect("the fixture reads");
    assert_eq!(design.blockages.len(), 9);
    assert_eq!(
        design.blockages[2],
        Blockage::Placement(PlacementBlockage {
            limit: Some(PlacementLimit::Partial("62.5".into())),
            pushdown: true,
            component: None,
            rects: vec![rect(420, 5600, 840, 8400)],
        })
    );
    assert_eq!(
        design.blockages[4],
        Blockage::Layer(LayerBlockage {
            layer: "S1".into(),
            purpose: None,
            pushdown: false,
            except_pg_net: false,
            component: None,
            rule: None,
            mask: None,
            shapes: vec![
                BlockageShape::Rect(rect(0, 0, 500, 500)),
                BlockageShape::Polygon(vec![(1000, 1000), (2000, 1000), (2000, 2000)]),
            ],
        })
    );
    let layers: Vec<_> = design.blockages[5..]
        .iter()
        .map(|blockage| match blockage {
            Blockage::Layer(b) => (b.purpose, b.except_pg_net, b.rule, b.mask),
            Blockage::Placement(_) => panic!("a layer blockage"),
        })
        .collect();
    assert_eq!(
        layers,
        [
            (Some(BlockagePurpose::Slots), false, None, None),
            (Some(BlockagePurpose::Fills), false, None, None),
            (None, true, Some(PinRule::Spacing(140)), None),
            (None, false, Some(PinRule::DesignRuleWidth(200)), Some(1)),
        ]
    );
    assert_eq!(design.regions.len(), 3);
    assert_eq!(design.regions[1].kind, Some(RegionKind::Guide));
    assert_eq!(design.regions[1].rects.len(), 2);
    assert_eq!(design.regions[2].kind, None);
    assert_eq!(design.groups[0].members, ["u0", "u1"]);
    assert_eq!(design.groups[0].region.as_deref(), Some("core_fence"));
    assert_eq!(design.groups[1].members, ["u*"]);

    let written = round_trip(&design);
    let at = |keyword: &str| written.find(keyword).expect("the section is written");
    let order = [
        "\nREGIONS",
        "\nCOMPONENTS",
        "\nBLOCKAGES",
        "\nGROUPS",
        "\nEND DESIGN",
    ];
    assert!(order.windows(2).all(|w| at(w[0]) < at(w[1])), "{written}");
}

#[test]
fn empty_sections_read_and_are_not_written() {
    let source = format!(
        "{HEADER}REGIONS 0 ; END REGIONS BLOCKAGES 0 ; END BLOCKAGES GROUPS 0 ; END GROUPS END DESIGN"
    );
    let design = def::parse(&source).expect("empty sections read");
    assert!(!round_trip(&design).contains("BLOCKAGES"));
}

/// The span of each diagnostic is the `token` that follows `before`.
#[track_caller]
fn assert_diagnostic(before: &str, token: &str, after: &str, message: &str) {
    let source = format!("{HEADER}{before}{token}{after} END DESIGN");
    let error = def::validate(&source, &library()).expect_err(&source);
    let start = HEADER.len() + before.len();
    assert_eq!(
        (error.span.start, &source[error.span.start..error.span.end]),
        (start, token),
        "{error}"
    );
    assert!(error.message.contains(message), "{error}");
}

#[test]
fn malformed_sections_are_diagnosed_at_their_token() {
    // Counts.
    assert_diagnostic(
        "BLOCKAGES ",
        "2",
        " ; - PLACEMENT RECT ( 0 0 ) ( 1 1 ) ; END BLOCKAGES",
        "declared 2 blockages, found 1",
    );
    assert_diagnostic("REGIONS ", "1", " ; END REGIONS", "declared 1 regions");
    assert_diagnostic("GROUPS ", "1", " ; END GROUPS", "declared 1 groups");
    // Repeated options.
    let component = "COMPONENTS 1 ; - u InvA ";
    for (first, repeated) in [
        ("+ HALO 1 1 1 1 + ", "HALO"),
        ("+ SOURCE USER + ", "SOURCE"),
        ("+ WEIGHT 1 + ", "WEIGHT"),
        ("+ PLACED ( 0 0 ) N + ", "UNPLACED"),
    ] {
        let value = match repeated {
            "HALO" => " 1 1 1 1",
            "SOURCE" => " USER",
            "WEIGHT" => " 1",
            _ => "",
        };
        assert_diagnostic(
            &format!("{component}{first}"),
            repeated,
            &format!("{value} ; END COMPONENTS"),
            "duplicate",
        );
    }
    assert_diagnostic(
        "BLOCKAGES 1 ; - PLACEMENT + SOFT + ",
        "PARTIAL",
        " 5 RECT ( 0 0 ) ( 1 1 ) ; END BLOCKAGES",
        "duplicate",
    );
    // Empty blockages.
    assert_diagnostic(
        "BLOCKAGES 1 ; - PLACEMENT ",
        ";",
        " END BLOCKAGES",
        "needs a RECT",
    );
    assert_diagnostic(
        "BLOCKAGES 1 ; - LAYER S1 + DESIGNRULEWIDTH ",
        "-1",
        " RECT ( 0 0 ) ( 1 1 ) ; END BLOCKAGES",
        "DESIGNRULEWIDTH must not be negative",
    );
    assert_diagnostic(
        "BLOCKAGES 1 ; - LAYER S1 ",
        ";",
        " END BLOCKAGES",
        "needs a RECT or POLYGON",
    );
    assert_diagnostic(
        "BLOCKAGES 1 ; - PLACEMENT ",
        "POLYGON",
        " ( 0 0 ) ( 1 0 ) ( 1 1 ) ; END BLOCKAGES",
        "expected RECT",
    );
    assert_diagnostic(
        "BLOCKAGES 1 ; - PLACEMENT + PARTIAL ",
        "101",
        " RECT ( 0 0 ) ( 1 1 ) ; END BLOCKAGES",
        "density",
    );
    // Unknown references.
    assert_diagnostic(
        "BLOCKAGES 1 ; - LAYER ",
        "nope",
        " RECT ( 0 0 ) ( 1 1 ) ; END BLOCKAGES",
        "unknown layer nope",
    );
    assert_diagnostic(
        &format!("{component}+ ROUTEHALO 5 S1 "),
        "nope",
        " ; END COMPONENTS",
        "unknown layer nope",
    );
    assert_diagnostic(
        &format!("{component}+ REGION "),
        "nope",
        " ; END COMPONENTS",
        "component u uses unknown region nope",
    );
    assert_diagnostic(
        &format!("{component}+ EEQMASTER "),
        "nope",
        " ; END COMPONENTS",
        "unknown macro nope",
    );
    assert_diagnostic(
        "GROUPS 1 ; - g x* + REGION ",
        "nope",
        " ; END GROUPS",
        "group g uses unknown region nope",
    );
    assert_diagnostic(
        "GROUPS 1 ; - g ",
        "nope",
        " ; END GROUPS",
        "unknown component nope",
    );
    assert_diagnostic(
        "BLOCKAGES 1 ; - PLACEMENT + COMPONENT ",
        "nope",
        " RECT ( 0 0 ) ( 1 1 ) ; END BLOCKAGES",
        "unknown component nope",
    );
    // What is not modelled is named, not dropped.
    for option in ["PROPERTY", "MASKSHIFT"] {
        assert_diagnostic(
            &format!("{component}+ "),
            option,
            " 1 ; END COMPONENTS",
            option,
        );
    }
    assert_diagnostic("", "SLOTS", " 0 ; END SLOTS", "SLOTS");
}

#[test]
fn distances_need_units() {
    for body in [
        "COMPONENTS 1 ; - u M + HALO 1 1 1 1 ; END COMPONENTS",
        "BLOCKAGES 0 ; END BLOCKAGES",
        "REGIONS 0 ; END REGIONS",
    ] {
        let error = def::parse(&format!("DESIGN d ; {body} END DESIGN")).expect_err(body);
        assert!(error.message.contains("UNITS"), "{error}");
    }
}

#[test]
fn writer_rejects_empty_and_out_of_range_records() {
    let design = def::parse(FIXTURE).unwrap();
    let mut broken = design.clone();
    broken.regions[0].rects.clear();
    assert_eq!(def::write(&broken), Err(WriteError::EmptyRegion));
    let mut broken = design.clone();
    let Blockage::Placement(blockage) = &mut broken.blockages[0] else {
        panic!("a placement blockage");
    };
    blockage.limit = Some(PlacementLimit::Partial("200".into()));
    assert_eq!(def::write(&broken), Err(WriteError::InvalidDensity));
    let mut broken = design;
    let Blockage::Placement(blockage) = &mut broken.blockages[0] else {
        panic!("a placement blockage");
    };
    blockage.rects.clear();
    assert_eq!(def::write(&broken), Err(WriteError::EmptyBlockage));
}

/// OpenROAD as a black box reads what the writer emits, without a warning.
/// Version 26Q3-1510-g6cb3f2b704 rejects `EEQMASTER`, `ROUTEHALO` and blockage
/// `MASK` as unsupported, so those three are taken out first.
#[test]
fn openroad_reads_a_written_file() {
    let version = Command::new("openroad").arg("-version").output();
    let Ok(version) = version else {
        eprintln!("SKIPPED: this test needs openroad on PATH and it is not installed");
        return;
    };
    println!("openroad {}", String::from_utf8_lossy(&version.stdout));
    let mut design = def::parse(FIXTURE).unwrap();
    for component in &mut design.components {
        component.options.eeq_master = None;
        component.options.route_halo = None;
    }
    for blockage in &mut design.blockages {
        if let Blockage::Layer(layer) = blockage {
            layer.mask = None;
        }
    }
    let dir = std::env::temp_dir().join(format!("ariadne-constraints-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("design.def"), def::write(&design).unwrap()).unwrap();
    // Everything sits in the working directory, which is all a containerised
    // `openroad` is sure to see.
    let technology = include_str!("fixtures/sky130_like/technology.lef");
    let macros = include_str!("fixtures/sky130_like/macros.lef");
    std::fs::write(dir.join("technology.lef"), technology).unwrap();
    std::fs::write(dir.join("macros.lef"), macros).unwrap();
    let script =
        "read_lef technology.lef\nread_lef macros.lef\nread_def design.def\nputs ARIADNE-READ\n";
    std::fs::write(dir.join("read.tcl"), script).unwrap();
    let output = Command::new("openroad")
        .args(["-no_splash", "-exit", "read.tcl"])
        .current_dir(&dir)
        .output()
        .expect("openroad runs");
    let log = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(output.status.success(), "{log}");
    assert!(log.contains("ARIADNE-READ"), "{log}");
    assert!(!log.contains("WARNING") && !log.contains("ERROR"), "{log}");
}

/// “Groups”: the patterns a member may hold, and the components each group
/// without a `REGION` names.
#[test]
fn group_members_resolve_patterns_and_deduplicate() {
    // `*` stands for any run of characters, `%` for one; the rest is literal.
    for (pattern, name) in [
        ("u*", "u12"),
        ("u*", "u"),
        ("u*", "u*buf"),
        ("u*buf", "u**buf"),
        ("*1", "u1"),
        ("u%", "u3"),
        ("%%", "u7"),
        ("*u*", "abu"),
        ("u[1]*", "u[1]"),
        ("**", "anything"),
        ("", ""),
    ] {
        assert!(matches(pattern, name), "{pattern} should match {name}");
    }
    for (pattern, name) in [
        ("u%", "u12"),
        ("u%", "u"),
        ("%%", "u"),
        ("u1", "u12"),
        ("*1", "u2"),
        ("u", ""),
        ("", "u"),
    ] {
        assert!(!matches(pattern, name), "{pattern} should not match {name}");
    }

    let mut design = def::parse(FIXTURE).expect("the fixture reads");
    let listed = |design: &Design| -> Vec<(String, Vec<String>)> {
        design
            .unbound_groups()
            .into_iter()
            .map(|members| {
                (
                    members.group.name.clone(),
                    members
                        .components
                        .into_iter()
                        .map(|component| component.name.clone())
                        .collect(),
                )
            })
            .collect()
    };
    // The region-bound group is not eligible; a pattern takes the components
    // in `COMPONENTS` order.
    assert_eq!(
        listed(&design),
        [
            (
                "globbed".into(),
                vec!["u0".into(), "u1".into(), "u2".into(), "u3".into()]
            ),
            ("loose".into(), vec!["u2".into(), "u3".into()]),
        ]
    );
    // A component named more than once, outright and through a pattern, is
    // one member at its first mention. The wildcard also matches a name
    // containing a literal asterisk.
    design.components[0].name = "u*buf".into();
    design.groups = vec![Group {
        name: "twice".into(),
        members: vec![
            "u3".into(),
            "u*".into(),
            "u3".into(),
            "u1".into(),
            "nosuch".into(),
            "z%".into(),
        ],
        region: None,
    }];
    assert_eq!(
        listed(&design),
        [(
            "twice".into(),
            vec!["u3".into(), "u*buf".into(), "u1".into(), "u2".into()]
        )]
    );
}
