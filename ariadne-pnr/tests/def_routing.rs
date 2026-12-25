use ariadne_pnr::def::{
    self, ComponentSource, GeneratedVia, Orientation, Route, RoutePoint, RouteSegment, RouteStatus,
    Taper, ViaDefinition, ViaGeometry, ViaReference, ViaShape, WriteError,
};
use ariadne_pnr::geometry::Dbu;

const HEADER: &str = "DESIGN r ; UNITS DISTANCE MICRONS 2000 ; ";
/// Wiring of every supported form: repeated coordinates across `NEW`, one
/// via and stacked vias with and without orientations, wires of one point,
/// the three group statuses, special-net widths, and fixed and generated vias.
const SOURCE: &str = "DESIGN r ; UNITS DISTANCE MICRONS 2000 ; \
    VIAS 3 ; \
    - v1 + RECT m1 ( -10 -10 ) ( 10 10 ) + RECT via ( -5 -5 ) ( 5 5 ) \
      + POLYGON m2 ( -10 -10 ) ( 10 -10 ) ( 10 10 ) ( -10 10 ) ; \
    - v2 + RECT m1 ( -20 -20 ) ( 20 20 ) + RECT via ( -3 -3 ) ( 3 3 ) \
      + RECT via ( 6 -3 ) ( 12 3 ) + RECT m2 ( -20 -20 ) ( 20 20 ) ; \
    - v3 + VIARULE gen1 + CUTSIZE 12 14 + LAYERS m1 via m2 + CUTSPACING 30 32 \
      + ENCLOSURE 1 2 3 4 + ROWCOL 3 4 + ORIGIN 3 -4 + OFFSET 1 -2 3 -4 + PATTERN 2_F_1_D ; \
    END VIAS \
    NETS 2 ; \
    - n1 ( u1 a ) + USE SIGNAL \
      + ROUTED m1 ( 1 2 ) ( * 4 ) v1 N \
      NEW m2 ( 1 4 ) ( 3 * ) ( 5 6 ) v1 v2 S \
      + FIXED m1 ( 9 9 ) \
      + COVER m2 ( 8 8 ) v3 ; \
    - n2 ( PIN p ) + ROUTED m1 ( -7 -8 ) ; \
    END NETS \
    SPECIALNETS 1 ; \
    - vdd ( PIN vdd ) + USE POWER \
      + ROUTED m1 30 ( 0 0 ) ( 100 * ) v2 \
      NEW m2 45 ( 100 0 ) ( * 50 ) \
      + FIXED m3 60 ( 7 7 ) ; \
    END SPECIALNETS \
    END DESIGN";

fn wire(
    layer: &str,
    width: Option<Dbu>,
    points: Vec<(Dbu, Dbu)>,
    vias: Vec<(&str, Option<Orientation>)>,
) -> RouteSegment {
    let mut points: Vec<_> = points
        .into_iter()
        .map(|location| RoutePoint {
            location,
            extension: None,
            vias: vec![],
            patches: vec![],
        })
        .collect();
    points.last_mut().unwrap().vias = vias
        .into_iter()
        .map(|(name, orientation)| ViaReference {
            name: name.into(),
            orientation,
        })
        .collect();
    RouteSegment {
        layer: layer.into(),
        width,
        taper: None,
        shape: None,
        points,
    }
}

fn route(status: RouteStatus, segments: Vec<RouteSegment>) -> Route {
    Route { status, segments }
}

fn check_records(design: &def::Design) {
    assert_eq!(design.scale.unwrap().dbu_per_micron(), 2000);
    assert_eq!(design.vias.len(), 3);
    assert_eq!(design.vias[0].name, "v1");
    assert_eq!(
        design.vias[0].definition,
        ViaDefinition::Fixed(vec![
            ViaShape {
                layer: "m1".into(),
                geometry: ViaGeometry::Rect([(-10, -10), (10, 10)])
            },
            ViaShape {
                layer: "via".into(),
                geometry: ViaGeometry::Rect([(-5, -5), (5, 5)])
            },
            ViaShape {
                layer: "m2".into(),
                geometry: ViaGeometry::Polygon(vec![(-10, -10), (10, -10), (10, 10), (-10, 10)])
            },
        ])
    );
    assert_eq!(
        design.vias[1].definition,
        ViaDefinition::Fixed(vec![
            ViaShape {
                layer: "m1".into(),
                geometry: ViaGeometry::Rect([(-20, -20), (20, 20)])
            },
            ViaShape {
                layer: "via".into(),
                geometry: ViaGeometry::Rect([(-3, -3), (3, 3)])
            },
            ViaShape {
                layer: "via".into(),
                geometry: ViaGeometry::Rect([(6, -3), (12, 3)])
            },
            ViaShape {
                layer: "m2".into(),
                geometry: ViaGeometry::Rect([(-20, -20), (20, 20)])
            },
        ])
    );
    assert_eq!(
        design.vias[2].definition,
        ViaDefinition::Generated(Box::new(GeneratedVia {
            rule: "gen1".into(),
            cut_size: (12, 14),
            layers: ["m1".into(), "via".into(), "m2".into()],
            cut_spacing: (30, 32),
            enclosure: [(1, 2), (3, 4)],
            row_col: Some((3, 4)),
            origin: Some((3, -4)),
            offset: Some([(1, -2), (3, -4)]),
            pattern: Some("2_F_1_D".into()),
        }))
    );

    assert_eq!(design.nets.len(), 2);
    let net = &design.nets[0];
    assert_eq!(
        (net.name.as_str(), net.purpose),
        ("n1", Some(def::Use::Signal))
    );
    assert_eq!(net.connections.len(), 1);
    assert_eq!(
        net.routes,
        [
            route(
                RouteStatus::Routed,
                vec![
                    wire(
                        "m1",
                        None,
                        vec![(1, 2), (1, 4)],
                        vec![("v1", Some(Orientation::N))]
                    ),
                    wire(
                        "m2",
                        None,
                        vec![(1, 4), (3, 4), (5, 6)],
                        vec![("v1", None), ("v2", Some(Orientation::S))]
                    ),
                ]
            ),
            route(
                RouteStatus::Fixed,
                vec![wire("m1", None, vec![(9, 9)], vec![])]
            ),
            route(
                RouteStatus::Cover,
                vec![wire("m2", None, vec![(8, 8)], vec![("v3", None)])]
            ),
        ]
    );
    assert_eq!(
        design.nets[1].routes,
        [route(
            RouteStatus::Routed,
            vec![wire("m1", None, vec![(-7, -8)], vec![])]
        )]
    );
    let net = &design.special_nets[0];
    assert_eq!(
        net.routes,
        [
            route(
                RouteStatus::Routed,
                vec![
                    wire("m1", Some(30), vec![(0, 0), (100, 0)], vec![("v2", None)]),
                    wire("m2", Some(45), vec![(100, 0), (100, 50)], vec![]),
                ]
            ),
            route(
                RouteStatus::Fixed,
                vec![wire("m3", Some(60), vec![(7, 7)], vec![])]
            ),
        ]
    );
}

#[test]
fn vias_and_routes_round_trip() {
    let design = def::parse(SOURCE).unwrap();
    check_records(&design);

    let emitted = def::write(&design).unwrap();
    assert_eq!(
        emitted,
        [
            "VERSION 5.8 ;",
            "DIVIDERCHAR \"/\" ;",
            "BUSBITCHARS \"[]\" ;",
            "DESIGN r ;",
            "UNITS DISTANCE MICRONS 2000 ;",
            "VIAS 3 ;",
            "    - v1",
            "      + RECT m1 ( -10 -10 ) ( 10 10 )",
            "      + RECT via ( -5 -5 ) ( 5 5 )",
            "      + POLYGON m2 ( -10 -10 ) ( 10 -10 ) ( 10 10 ) ( -10 10 ) ;",
            "    - v2",
            "      + RECT m1 ( -20 -20 ) ( 20 20 )",
            "      + RECT via ( -3 -3 ) ( 3 3 )",
            "      + RECT via ( 6 -3 ) ( 12 3 )",
            "      + RECT m2 ( -20 -20 ) ( 20 20 ) ;",
            "    - v3",
            "      + VIARULE gen1",
            "      + CUTSIZE 12 14",
            "      + LAYERS m1 via m2",
            "      + CUTSPACING 30 32",
            "      + ENCLOSURE 1 2 3 4",
            "      + ROWCOL 3 4",
            "      + ORIGIN 3 -4",
            "      + OFFSET 1 -2 3 -4",
            "      + PATTERN 2_F_1_D ;",
            "END VIAS",
            "SPECIALNETS 1 ;",
            "    - vdd ( PIN vdd ) + USE POWER",
            "      + ROUTED m1 30 ( 0 0 ) ( 100 0 ) v2",
            "      NEW m2 45 ( 100 0 ) ( 100 50 )",
            "      + FIXED m3 60 ( 7 7 ) ;",
            "END SPECIALNETS",
            "NETS 2 ;",
            "    - n1 ( u1 a ) + USE SIGNAL",
            "      + ROUTED m1 ( 1 2 ) ( 1 4 ) v1 N",
            "      NEW m2 ( 1 4 ) ( 3 4 ) ( 5 6 ) v1 v2 S",
            "      + FIXED m1 ( 9 9 )",
            "      + COVER m2 ( 8 8 ) v3 ;",
            "    - n2 ( PIN p )",
            "      + ROUTED m1 ( -7 -8 ) ;",
            "END NETS",
            "END DESIGN",
            "",
        ]
        .join("\n")
    );

    let reparsed = def::parse(&emitted).unwrap();
    check_records(&reparsed);
    assert_eq!(reparsed, design);
    assert_eq!(def::write(&reparsed).unwrap(), emitted);
}

#[test]
fn an_empty_vias_section_is_read_and_dropped_like_other_empty_sections() {
    let design = def::parse(&format!("{HEADER}VIAS 0 ; END VIAS END DESIGN")).unwrap();
    assert!(design.vias.is_empty());
    let emitted = def::write(&design).unwrap();
    assert!(!emitted.contains("VIAS"));
    assert_eq!(def::parse(&emitted).unwrap(), design);
}

#[test]
fn wiring_keywords_are_case_insensitive_and_names_keep_their_case() {
    let source = "design r ; units distance microns 1000 ; \
        vias 2 ; \
        - Via_A + rect m#1 ( 0 0 ) ( 1 1 ) ; \
        - Via_B + viarule Gen_1 + cutsize 3 4 + layers m#1 via m2 + cutspacing 5 6 \
          + enclosure 7 8 9 10 + rowcol 2 1 + pattern 2_8 ; \
        end vias \
        specialnets 1 ; - N + use power \
          + routed m#1 5 ( 0 0 ) Via_A \
          new m2 ( 0 * ) ( 4 * ) Via_B fs \
          + fixed m2 6 ( 9 9 ) ; \
        end specialnets \
        nets 1 ; - n ( u p ) + fixed m2 ( 1 1 ) Via_A new m2 ( * 2 ) ; end nets \
        end design";
    let design = def::parse(source).unwrap();
    let ViaDefinition::Fixed(shapes) = &design.vias[0].definition else {
        panic!("expected fixed via");
    };
    assert_eq!(shapes[0].layer, "m#1");
    assert_eq!(
        design.vias[1].definition,
        ViaDefinition::Generated(Box::new(GeneratedVia {
            rule: "Gen_1".into(),
            cut_size: (3, 4),
            layers: ["m#1".into(), "via".into(), "m2".into()],
            cut_spacing: (5, 6),
            enclosure: [(7, 8), (9, 10)],
            row_col: Some((2, 1)),
            origin: None,
            offset: None,
            pattern: Some("2_8".into()),
        }))
    );
    assert_eq!(
        design.special_nets[0].routes,
        [
            route(
                RouteStatus::Routed,
                vec![
                    wire("m#1", Some(5), vec![(0, 0)], vec![("Via_A", None)]),
                    wire(
                        "m2",
                        None,
                        vec![(0, 0), (4, 0)],
                        vec![("Via_B", Some(Orientation::FS))]
                    ),
                ]
            ),
            route(
                RouteStatus::Fixed,
                vec![wire("m2", Some(6), vec![(9, 9)], vec![])]
            ),
        ]
    );
    assert_eq!(
        design.nets[0].routes,
        [route(
            RouteStatus::Fixed,
            vec![
                wire("m2", None, vec![(1, 1)], vec![("Via_A", None)]),
                wire("m2", None, vec![(1, 2)], vec![]),
            ]
        )]
    );
    let emitted = def::write(&design).unwrap();
    assert!(emitted
        .contains("      + ROUTED m#1 5 ( 0 0 ) Via_A\n      NEW m2 ( 0 0 ) ( 4 0 ) Via_B FS"));
    assert!(emitted.contains("    - Via_B\n      + VIARULE Gen_1\n      + CUTSIZE 3 4\n"));
    assert_eq!(def::parse(&emitted).unwrap(), design);
}

#[test]
fn generated_vias_require_each_geometry_clause_and_allow_reordering() {
    let clauses = [
        "+ ENCLOSURE 1 2 3 4",
        "+ CUTSPACING 7 8",
        "+ LAYERS x c y",
        "+ CUTSIZE 9 10",
    ];
    let make_source = |parameters: &str| {
        format!("{HEADER}VIAS 1 ; - v + VIARULE gen {parameters} ; END VIAS END DESIGN")
    };
    let design = def::parse(&make_source(&clauses.join(" "))).unwrap();
    let ViaDefinition::Generated(rule) = &design.vias[0].definition else {
        panic!("expected generated via");
    };
    assert_eq!(
        (rule.row_col, rule.origin, rule.offset, &rule.pattern),
        (None, None, None, &None)
    );
    let emitted = def::write(&design).unwrap();
    assert_eq!(def::parse(&emitted).unwrap(), design);
    for missing in clauses {
        let parameters = clauses
            .into_iter()
            .filter(|clause| *clause != missing)
            .collect::<Vec<_>>()
            .join(" ");
        let source = make_source(&parameters);
        let error = def::parse(&source).unwrap_err();
        assert_eq!(
            error.message,
            format!(
                "VIARULE requires {}",
                missing.split_whitespace().nth(1).unwrap()
            )
        );
        let end = source.find("; END VIAS").unwrap();
        assert_eq!(error.span.start..error.span.end, end..end + 1);
    }
}

#[test]
fn a_repeated_coordinate_needs_a_previous_point_in_the_same_route_group() {
    for (record, context) in [
        ("- n + ROUTED m ( * 0 ) ;", "NETS 1 ; - n + ROUTED m ( "),
        ("- n + ROUTED m ( 0 * ) ;", "NETS 1 ; - n + ROUTED m ( 0 "),
        (
            "- n + ROUTED m ( 0 0 ) + FIXED m ( * 2 ) ;",
            "NETS 1 ; - n + ROUTED m ( 0 0 ) + FIXED m ( ",
        ),
        (
            "- n + ROUTED m ( 0 0 ) v + ROUTED m ( 1 * ) ;",
            "NETS 1 ; - n + ROUTED m ( 0 0 ) v + ROUTED m ( 1 ",
        ),
    ] {
        let source = format!("{HEADER}NETS 1 ; {record} END NETS END DESIGN");
        let error = def::parse(&source).unwrap_err();
        assert_eq!(
            error.message,
            "a repeated coordinate needs a previous point"
        );
        let start = source.find(context).unwrap() + context.len();
        assert_eq!(
            error.span.start..error.span.end,
            start..start + 1,
            "{source}"
        );
    }
}

#[test]
fn malformed_wiring_locates_its_token() {
    let cases = [
        (
            format!("{HEADER}NETS 1 ; - n + ROUTED m ( 1 x ) ; END NETS END DESIGN"),
            "NETS 1 ; - n + ROUTED m ( 1 ",
            "expected a 64-bit integer",
        ),
        (
            format!(
                "{HEADER}NETS 1 ; - n + ROUTED m ( 9223372036854775808 1 ) ; END NETS END DESIGN"
            ),
            "NETS 1 ; - n + ROUTED m ( ",
            "integer exceeds the signed 64-bit range",
        ),
        (
            format!("{HEADER}NETS 1 ; - n + ROUTED ( 0 0 ) ; END NETS END DESIGN"),
            "NETS 1 ; - n + ROUTED ",
            "expected a routing layer name",
        ),
        (
            format!("{HEADER}NETS 1 ; - n + ROUTED m ( 0 0 ) NEW ; END NETS END DESIGN"),
            "NETS 1 ; - n + ROUTED m ( 0 0 ) NEW ",
            "NEW needs a layer and a point",
        ),
        (
            format!("{HEADER}NETS 1 ; - n + ROUTED m ( 0 0 ) NEW + USE SIGNAL ; END NETS END DESIGN"),
            "NETS 1 ; - n + ROUTED m ( 0 0 ) NEW ",
            "NEW needs a layer and a point",
        ),
        (
            format!("{HEADER}NETS 1 ; - n + ROUTED m ( 0 0 ) NEW m2 ; END NETS END DESIGN"),
            "NETS 1 ; - n + ROUTED m ( 0 0 ) NEW m2 ",
            "expected a routing point or a wire width",
        ),
        (
            format!("{HEADER}NETS 1 ; - n + ROUTED m ; END NETS END DESIGN"),
            "NETS 1 ; - n + ROUTED m ",
            "expected a routing point or a wire width",
        ),
        (
            format!("{HEADER}NETS 1 ; - n + ROUTED m 20 ( 0 0 ) ; END NETS END DESIGN"),
            "NETS 1 ; - n + ROUTED m ",
            "a regular net wire has no width",
        ),
        (
            format!("{HEADER}NETS 1 ; - n + ROUTED m ( 0 0 ) MASK 1 ; END NETS END DESIGN"),
            "NETS 1 ; - n + ROUTED m ( 0 0 ) ",
            "unsupported NETS wiring option \"MASK\"",
        ),
        (
            format!("{HEADER}SPECIALNETS 1 ; - n + ROUTED m 20 TAPER ( 0 0 ) ; END SPECIALNETS END DESIGN"),
            "SPECIALNETS 1 ; - n + ROUTED m 20 ",
            "unsupported SPECIALNETS wiring option \"TAPER\"",
        ),
        (
            format!("{HEADER}NETS 1 ; - n + ROUTED m ( 0 0 ) RECT ( 0 0 1 1 ) v ; END NETS END DESIGN"),
            "NETS 1 ; - n + ROUTED m ( 0 0 ) RECT ( 0 0 1 1 ) ",
            "a via after a RECT patch is unsupported",
        ),
        (
            format!("{HEADER}NETS 1 ; - n + ROUTED m TAPERULE t ( 0 0 ) ; END NETS END DESIGN"),
            "NETS 1 ; - n + ROUTED m ",
            "unsupported NETS wiring option \"TAPERULE\"",
        ),
        (
            format!("{HEADER}NETS 1 ; - n + ROUTED m STYLE s ( 0 0 ) ; END NETS END DESIGN"),
            "NETS 1 ; - n + ROUTED m ",
            "unsupported NETS wiring option \"STYLE\"",
        ),
        (
            format!("{HEADER}NETS 1 ; - n + ROUTED m RECT ( 0 0 ) ( 1 1 ) ; END NETS END DESIGN"),
            "NETS 1 ; - n + ROUTED m ",
            "unsupported NETS wiring option \"RECT\"",
        ),
        (
            format!("{HEADER}NETS 1 ; - n + ROUTED m ( 0 0 ) VIA v ; END NETS END DESIGN"),
            "NETS 1 ; - n + ROUTED m ( 0 0 ) ",
            "unsupported NETS wiring option \"VIA\"",
        ),
        (
            format!("{HEADER}NETS 1 ; - n + ROUTED m + SHAPE STRIPE ( 0 0 ) ; END NETS END DESIGN"),
            "NETS 1 ; - n + ROUTED m ",
            "expected a routing point or a wire width",
        ),
        (
            format!(
                "{HEADER}SPECIALNETS 1 ; - n + ROUTED m ( * 0 ) ; END SPECIALNETS END DESIGN"
            ),
            "SPECIALNETS 1 ; - n + ROUTED m ( ",
            "a repeated coordinate needs a previous point",
        ),
        (
            format!("{HEADER}NETS 1 ; - n + ROUTED m ( 0 0 ) + NEW m ( 1 1 ) ; END NETS END DESIGN"),
            "NETS 1 ; - n + ROUTED m ( 0 0 ) + ",
            "unsupported NETS option \"NEW\"",
        ),
        (
            format!("{HEADER}VIAS 1 ; - v ; END VIAS END DESIGN"),
            "VIAS 1 ; - v ",
            "a via needs geometry or a VIARULE",
        ),
        (
            format!("{HEADER}VIAS 1 ; - v m RECT ( 0 0 ) ( 1 1 ) ; END VIAS END DESIGN"),
            "VIAS 1 ; - v ",
            "expected +",
        ),
        (
            format!("{HEADER}VIAS 1 ; - v + POLYGON m ( 0 0 ) ( 1 1 ) ; END VIAS END DESIGN"),
            "VIAS 1 ; - v + ",
            "a via POLYGON needs at least three points",
        ),
        (
            format!("{HEADER}VIAS 1 ; - v + RECT m + MASK 1 ( 0 0 ) ( 1 1 ) ; END VIAS END DESIGN"),
            "VIAS 1 ; - v + RECT m ",
            "expected (",
        ),
        (
            format!("{HEADER}VIAS 1 ; - v + RECT m ( 0 x ) ( 1 1 ) ; END VIAS END DESIGN"),
            "VIAS 1 ; - v + RECT m ( 0 ",
            "expected a 64-bit integer",
        ),
        (
            format!("{HEADER}VIAS 1 ; - v + DEFAULT ; END VIAS END DESIGN"),
            "VIAS 1 ; - v + ",
            "expected RECT or POLYGON for a fixed via",
        ),
        (
            format!("{HEADER}VIAS 1 ; - v + VIARULE g + CUTSIZE 1 2 + CUTSIZE 3 4 ; END VIAS END DESIGN"),
            "VIAS 1 ; - v + VIARULE g + CUTSIZE 1 2 + ",
            "duplicate CUTSIZE",
        ),
        (
            format!("{HEADER}VIAS 1 ; - v + VIARULE g + ROWCOL 2 0 ; END VIAS END DESIGN"),
            "VIAS 1 ; - v + VIARULE g + ROWCOL 2 ",
            "ROWCOL counts must be positive",
        ),
        (
            format!("{HEADER}VIAS 1 ; - v + VIARULE g + RECT m ( 0 0 ) ( 1 1 ) ; END VIAS END DESIGN"),
            "VIAS 1 ; - v + VIARULE g + ",
            "unsupported VIARULE option \"RECT\"",
        ),
        (
            format!("{HEADER}VIAS 1 ; - v + RECT m ( 0 0 ) ( 1 1 ) + VIARULE g ; END VIAS END DESIGN"),
            "VIAS 1 ; - v + RECT m ( 0 0 ) ( 1 1 ) + ",
            "expected RECT or POLYGON for a fixed via",
        ),
        (
            format!(
                "{HEADER}VIAS 1 ; - v + VIARULE g + LAYERS m1 m2 ; END VIAS END DESIGN"
            ),
            "VIAS 1 ; - v + VIARULE g + LAYERS m1 m2 ",
            "expected a LEF/DEF identifier",
        ),
        (
            format!("{HEADER}VIAS 2 ; - v + RECT m ( 0 0 ) ( 1 1 ) ; END VIAS END DESIGN"),
            "VIAS ",
            "declared 2 vias, found 1",
        ),
        (
            "DESIGN d ; NETS 1 ; - n + ROUTED m ( 0 0 ) ; END NETS END DESIGN".to_owned(),
            "DESIGN d ; ",
            "routed NETS must follow the UNITS statement",
        ),
        (
            "DESIGN d ; SPECIALNETS 1 ; - n + ROUTED m 1 ( 0 0 ) ; END SPECIALNETS END DESIGN"
                .to_owned(),
            "DESIGN d ; ",
            "routed SPECIALNETS must follow the UNITS statement",
        ),
        (
            "DESIGN d ; VIAS 1 ; - v + RECT m ( 0 0 ) ( 1 1 ) ; END VIAS END DESIGN".to_owned(),
            "DESIGN d ; ",
            "VIAS must follow the UNITS statement",
        ),
        (
            format!("{HEADER}VIAS 1 ; - v + RECT m ( 0 0 ) ( 1 1 ) ; END VIAS VIAS 1 ; - w + RECT m ( 0 0 ) ( 1 1 ) ; END VIAS END DESIGN"),
            "END VIAS ",
            "duplicate VIAS",
        ),
    ];
    for (source, context, message) in &cases {
        let error = def::parse(source).unwrap_err();
        assert_eq!(error.message, *message, "{source}");
        let start = source.find(context).unwrap() + context.len();
        let end = source[start..]
            .find(char::is_whitespace)
            .map_or(source.len(), |len| start + len);
        assert_eq!(
            error.span.start..error.span.end,
            start..end,
            "{source}: {error}"
        );
    }
}

#[test]
fn truncated_wiring_reports_eof_without_panicking() {
    let source = format!(
        "{HEADER}VIAS 1 ; - v + RECT m ( 0 0 ) ( 1 1 ) ; END VIAS \
         NETS 1 ; - n + ROUTED m ( 0 0 ) v NEW m2 ( 1 1 ) ; END NETS \
         SPECIALNETS 1 ; - s + ROUTED m 4 ( 0 0 ) ; END SPECIALNETS END DESIGN"
    );
    for (prefix, message) in [
        ("", "expected END DESIGN"),
        (
            "DESIGN r ; UNITS DISTANCE MICRONS 2000 ; VIAS 1 ; - v + RECT m ( 0 0 ) ( 1 1 ) ; END VIAS NETS 1 ; - n + ROUTED m ( 0 0 ) v NEW",
            "expected a LEF/DEF identifier",
        ),
        ("DESIGN r ; UNITS DISTANCE MICRONS 2000 ; VIAS 1 ; - v + RECT m ( 0 0 ) ( 1 1 ) ; END VIAS NETS 1 ; - n + ROUTED m ( 0 0 ) v NEW m2 (", "expected a 64-bit integer"),
        ("DESIGN r ; UNITS DISTANCE MICRONS 2000 ; VIAS 1 ; - v + RECT m ( 0 0 ) ( 1 1 ) ; END VIAS NETS 1 ; - n + ROUTED m ( 0 0 ) v NE", "expected a LEF/DEF identifier"),
    ] {
        let error = def::parse(prefix).unwrap_err();
        assert_eq!(error.message, message, "{prefix}");
        assert_eq!(error.span.start..error.span.end, prefix.len()..prefix.len());
    }
    let full = source;
    let cut = full.len() - "END DESIGN".len();
    let error = def::parse(&full[..cut]).unwrap_err();
    assert_eq!(error.message, "expected END DESIGN");
    assert_eq!(error.span.start..error.span.end, cut..cut);
    let error = def::parse(&full[..full.len() - 1]).unwrap_err();
    assert_eq!(error.message, "expected DESIGN");
}

#[test]
fn writer_rejects_unrepresentable_wiring() {
    let design = def::parse(SOURCE).unwrap();
    let emitted = def::write(&design).unwrap();

    let mut broken = design.clone();
    broken.nets[0].routes[0].segments.clear();
    assert_eq!(def::write(&broken), Err(WriteError::EmptyRoute));
    let mut broken = design.clone();
    broken.nets[0].routes[0].segments[1].points.clear();
    assert_eq!(def::write(&broken), Err(WriteError::EmptyRoute));
    broken.nets[0].routes[0].segments[1].points =
        design.nets[0].routes[0].segments[1].points.clone();
    assert_eq!(def::write(&broken).unwrap(), emitted);

    let mut broken = design.clone();
    broken.nets[0].routes[0].segments[0].width = Some(5);
    assert_eq!(def::write(&broken), Err(WriteError::RegularNetWidth));
    broken.nets[0].routes[0].segments[0].width = None;
    assert_eq!(def::write(&broken).unwrap(), emitted);

    let mut broken = design.clone();
    broken.nets[0].routes[0].segments[0].layer = "m 1".into();
    assert_eq!(
        def::write(&broken),
        Err(WriteError::InvalidName("m 1".into()))
    );
    broken.nets[0].routes[0].segments[0].layer = "m1".into();
    broken.nets[0].routes[0].segments[0].points[1].vias[0].name = "(".into();
    assert_eq!(
        def::write(&broken),
        Err(WriteError::InvalidName("(".into()))
    );
    broken.nets[0].routes[0].segments[0].points[1].vias[0].name = "v1".into();
    assert_eq!(def::write(&broken).unwrap(), emitted);

    let mut broken = design.clone();
    broken.vias[0].definition = ViaDefinition::Fixed(vec![]);
    assert_eq!(def::write(&broken), Err(WriteError::EmptyVia));

    let mut broken = design.clone();
    let ViaDefinition::Fixed(shapes) = &mut broken.vias[0].definition else {
        panic!()
    };
    shapes[0].geometry = ViaGeometry::Polygon(vec![(0, 0), (1, 1)]);
    assert_eq!(def::write(&broken), Err(WriteError::TooFewViaPolygonPoints));

    let mut broken = design.clone();
    broken.vias[1].name = ";".into();
    assert_eq!(
        def::write(&broken),
        Err(WriteError::InvalidName(";".into()))
    );

    for (field, value) in [("rule", "gen 1"), ("layer", ")"), ("pattern", "two words")] {
        let mut broken = design.clone();
        let ViaDefinition::Generated(rule) = &mut broken.vias[2].definition else {
            panic!()
        };
        match field {
            "rule" => rule.rule = value.into(),
            "layer" => rule.layers[1] = value.into(),
            _ => rule.pattern = Some(value.into()),
        }
        assert_eq!(
            def::write(&broken),
            Err(WriteError::InvalidName(value.into()))
        );
    }

    let mut broken = design.clone();
    let ViaDefinition::Generated(rule) = &mut broken.vias[2].definition else {
        panic!()
    };
    rule.row_col = Some((-1, 2));
    assert_eq!(def::write(&broken), Err(WriteError::InvalidViaArray));

    let mut broken = design.clone();
    broken.scale = None;
    assert_eq!(def::write(&broken), Err(WriteError::MissingUnits));
    broken.nets.clear();
    broken.special_nets.clear();
    broken.net_order.clear();
    assert_eq!(def::write(&broken), Err(WriteError::MissingUnits));
    broken.vias.clear();
    assert!(def::write(&broken).unwrap().contains("DESIGN r ;"));
}

#[test]
fn signed_dbu_extrema_round_trip_in_wiring_exactly() {
    let (min, max) = (i64::MIN, i64::MAX);
    let design = def::parse(&format!(
        "{HEADER}VIAS 1 ; - v + RECT m ( {min} {max} ) ( {max} {min} ) ; END VIAS \
         NETS 1 ; - n + ROUTED m ( {min} {max} ) ( {max} * ) ; END NETS \
         SPECIALNETS 1 ; - s + ROUTED m {max} ( {min} {min} ) ; END SPECIALNETS END DESIGN"
    ))
    .unwrap();
    let ViaDefinition::Fixed(shapes) = &design.vias[0].definition else {
        panic!()
    };
    assert_eq!(
        shapes[0].geometry,
        ViaGeometry::Rect([(min, max), (max, min)])
    );
    assert_eq!(
        design.nets[0].routes[0].segments[0]
            .points
            .iter()
            .map(|point| point.location)
            .collect::<Vec<_>>(),
        [(min, max), (max, max)]
    );
    assert_eq!(
        design.special_nets[0].routes[0].segments[0].width,
        Some(max)
    );
    assert_eq!(def::parse(&def::write(&design).unwrap()).unwrap(), design);
}

/// The constructs of a routed design, as place-and-route tools write them,
/// are read and written back unchanged.
#[test]
fn routed_design_constructs_round_trip() {
    let source = format!(
        "{HEADER}NONDEFAULTRULES 1 ; - r + HARDSPACING + LAYER m WIDTH 140 SPACING 400 WIREEXT 70 + VIA v + VIARULE g + MINCUTS c 2 ; END NONDEFAULTRULES \
         COMPONENTS 1 ; - u M + SOURCE DIST + FIXED ( 0 0 ) N ; END COMPONENTS \
         SPECIALNETS 1 ; - p + ROUTED m 20 + SHAPE STRIPE ( 0 0 ) ( 5 0 ) NEW m 0 + SHAPE FOLLOWPIN ( 5 0 ) v ; END SPECIALNETS \
         NETS 1 ; - n + NONDEFAULTRULE r + ROUTED m TAPERRULE r ( 0 0 7 ) ( 5 * ) v RECT ( -1 -2 3 4 ) NEW m TAPER ( 0 0 ) ( * 5 0 ) ; END NETS END DESIGN"
    );
    let design = def::parse(&source).unwrap();
    assert_eq!(
        design.components[0].options.source,
        Some(ComponentSource::Dist)
    );
    assert_eq!(design.non_default_rules[0].layers[0].spacing, Some(400));
    assert_eq!(design.nets[0].non_default_rule.as_deref(), Some("r"));
    let segments = &design.nets[0].routes[0].segments;
    assert_eq!(segments[0].taper, Some(Taper::Rule("r".into())));
    assert_eq!(segments[0].points[0].extension, Some(7));
    assert_eq!(segments[0].points[1].location, (5, 0));
    assert_eq!(segments[0].points[1].patches, [[-1, -2, 3, 4]]);
    assert_eq!(segments[1].taper, Some(Taper::Default));
    assert_eq!(
        design.special_nets[0].routes[0].segments[1]
            .shape
            .as_deref(),
        Some("FOLLOWPIN")
    );
    let written = def::write(&design).unwrap();
    assert_eq!(def::parse(&written).unwrap(), design);
}
