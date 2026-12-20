use ariadne_pnr::def::{
    self, GeneratedVia, Orientation, Route, RouteSegment, RouteStatus, Via, ViaLayer, ViaReference,
    ViaShape, WriteError,
};
use ariadne_pnr::geometry::Dbu;

const HEADER: &str = "DESIGN r ; UNITS DISTANCE MICRONS 2000 ; ";
/// Wiring of every supported form: repeated coordinates across `NEW`, one
/// via and stacked vias with and without orientations, wires of one point,
/// the three group statuses, special-net widths, and vias by geometry, by
/// pattern and by generated parameters.
const SOURCE: &str = "DESIGN r ; UNITS DISTANCE MICRONS 2000 ; \
    VIAS 3 ; \
    - v1 m1 RECT ( -10 -10 ) ( 10 10 ) via RECT ( -5 -5 ) ( 5 5 ) \
      m2 POLYGON ( -10 -10 ) ( 10 -10 ) ( 10 10 ) ( -10 10 ) ; \
    - v2 pattern1 m1 RECT ( -20 -20 ) ( 20 20 ) ; \
    - v3 + VIARULE gen1 + CUTSIZE 12 14 + LAYERS m1 via m2 + CUTSPACING 30 32 \
      + ENCLOSURE 1 2 3 4 + ROWCOL 2 3 + ORIENT + PATTERNNAME grid + PASTE ; \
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
    RouteSegment {
        layer: layer.into(),
        width,
        points,
        vias: vias
            .into_iter()
            .map(|(name, orientation)| ViaReference {
                name: name.into(),
                orientation,
            })
            .collect(),
    }
}

fn route(status: RouteStatus, segments: Vec<RouteSegment>) -> Route {
    Route { status, segments }
}

fn check_records(design: &def::Design) {
    assert_eq!(design.scale.unwrap().dbu_per_micron(), 2000);
    assert_eq!(design.vias.len(), 3);
    assert_eq!(
        design.vias[0],
        Via {
            name: "v1".into(),
            pattern: None,
            layers: vec![
                ViaLayer {
                    layer: "m1".into(),
                    shapes: vec![ViaShape::Rect([(-10, -10), (10, 10)])]
                },
                ViaLayer {
                    layer: "via".into(),
                    shapes: vec![ViaShape::Rect([(-5, -5), (5, 5)])]
                },
                ViaLayer {
                    layer: "m2".into(),
                    shapes: vec![ViaShape::Polygon(vec![
                        (-10, -10),
                        (10, -10),
                        (10, 10),
                        (-10, 10)
                    ])]
                },
            ],
            rule: None,
        }
    );
    assert_eq!(design.vias[1].pattern.as_deref(), Some("pattern1"));
    assert_eq!(
        design.vias[1].layers,
        [ViaLayer {
            layer: "m1".into(),
            shapes: vec![ViaShape::Rect([(-20, -20), (20, 20)])]
        }]
    );
    assert_eq!(design.vias[2].layers, []);
    assert_eq!(
        design.vias[2].rule,
        Some(GeneratedVia {
            rule: "gen1".into(),
            cut_size: Some((12, 14)),
            layers: Some(["m1".into(), "via".into(), "m2".into()]),
            cut_spacing: Some((30, 32)),
            enclosure: Some([(1, 2), (3, 4)]),
            row_col: Some((2, 3)),
            orientation: true,
            pattern: Some("grid".into()),
            paste: true,
        })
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
            "      m1 RECT ( -10 -10 ) ( 10 10 )",
            "      via RECT ( -5 -5 ) ( 5 5 )",
            "      m2 POLYGON ( -10 -10 ) ( 10 -10 ) ( 10 10 ) ( -10 10 ) ;",
            "    - v2 pattern1",
            "      m1 RECT ( -20 -20 ) ( 20 20 ) ;",
            "    - v3",
            "      + VIARULE gen1",
            "      + CUTSIZE 12 14",
            "      + LAYERS m1 via m2",
            "      + CUTSPACING 30 32",
            "      + ENCLOSURE 1 2 3 4",
            "      + ROWCOL 2 3",
            "      + ORIENT",
            "      + PATTERNNAME grid",
            "      + PASTE ;",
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
        - Via_A pat_M1k m#1 rect ( 0 0 ) ( 1 1 ) ; \
        - Via_B + viarule Gen_1 + cutsize 3 4 + layers m#1 via m2 + cutspacing 5 6 \
          + enclosure 7 8 9 10 + rowcol 2 1 + orient + patternname Grid_2 + paste ; \
        end vias \
        specialnets 1 ; - N + use power \
          + routed m#1 5 ( 0 0 ) Via_A \
          new m2 ( 0 * ) ( 4 * ) Via_B fs \
          + fixed m2 6 ( 9 9 ) ; \
        end specialnets \
        nets 1 ; - n ( u p ) + fixed m2 ( 1 1 ) Via_A new m2 ( * 2 ) ; end nets \
        end design";
    let design = def::parse(source).unwrap();
    assert_eq!(design.vias[0].pattern.as_deref(), Some("pat_M1k"));
    assert_eq!(design.vias[0].layers[0].layer, "m#1");
    assert_eq!(
        design.vias[1].rule,
        Some(GeneratedVia {
            rule: "Gen_1".into(),
            cut_size: Some((3, 4)),
            layers: Some(["m#1".into(), "via".into(), "m2".into()]),
            cut_spacing: Some((5, 6)),
            enclosure: Some([(7, 8), (9, 10)]),
            row_col: Some((2, 1)),
            orientation: true,
            pattern: Some("Grid_2".into()),
            paste: true,
        })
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
fn generated_via_parameters_may_be_omitted_or_reordered() {
    let design = def::parse(&format!(
        "{HEADER}VIAS 2 ; \
         - a + VIARULE gen ; \
         - b m RECT ( 0 0 ) ( 1 1 ) + VIARULE gen + PASTE + ROWCOL 1 2 + ENCLOSURE 3 4 5 6 \
           + CUTSPACING 7 8 + LAYERS x c y + CUTSIZE 9 10 + ORIENT + PATTERNNAME p ; \
         END VIAS END DESIGN"
    ))
    .unwrap();
    assert_eq!(
        design.vias[0].rule,
        Some(GeneratedVia {
            rule: "gen".into(),
            cut_size: None,
            layers: None,
            cut_spacing: None,
            enclosure: None,
            row_col: None,
            orientation: false,
            pattern: None,
            paste: false,
        })
    );
    let rule = design.vias[1].rule.clone().unwrap();
    assert_eq!(rule.cut_size, Some((9, 10)));
    assert_eq!(rule.row_col, Some((1, 2)));
    assert_eq!(rule.enclosure, Some([(3, 4), (5, 6)]));
    let emitted = def::write(&design).unwrap();
    assert_eq!(
        emitted
            .lines()
            .skip_while(|line| !line.contains("- b"))
            .take(11)
            .collect::<Vec<_>>(),
        [
            "    - b",
            "      m RECT ( 0 0 ) ( 1 1 )",
            "      + VIARULE gen",
            "      + CUTSIZE 9 10",
            "      + LAYERS x c y",
            "      + CUTSPACING 7 8",
            "      + ENCLOSURE 3 4 5 6",
            "      + ROWCOL 1 2",
            "      + ORIENT",
            "      + PATTERNNAME p",
            "      + PASTE ;",
        ]
    );
    assert_eq!(def::parse(&emitted).unwrap(), design);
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
            format!("{HEADER}NETS 1 ; - n + ROUTED m ( 0 0 ) v ( 1 1 ) ; END NETS END DESIGN"),
            "NETS 1 ; - n + ROUTED m ( 0 0 ) v ",
            "a via ends the points of its wire; expected NEW, a via name, ; or +",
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
            format!("{HEADER}NETS 1 ; - n + ROUTED m ( 0 0 0 ) ; END NETS END DESIGN"),
            "NETS 1 ; - n + ROUTED m ( 0 0 ",
            "expected )",
        ),
        (
            format!("{HEADER}NETS 1 ; - n + ROUTED m TAPER t ( 0 0 ) ; END NETS END DESIGN"),
            "NETS 1 ; - n + ROUTED m ",
            "unsupported NETS wiring option \"TAPER\"",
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
            format!(
                "{HEADER}SPECIALNETS 1 ; - n + ROUTED m 20 + SHAPE STRIPE ( 0 0 ) ; END SPECIALNETS END DESIGN"
            ),
            "SPECIALNETS 1 ; - n + ROUTED m 20 ",
            "expected (",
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
            format!("{HEADER}VIAS 1 ; - v m ; END VIAS END DESIGN"),
            "VIAS 1 ; - v m ",
            "a via needs geometry or a VIARULE",
        ),
        (
            format!("{HEADER}VIAS 1 ; - v m POLY ( 0 0 ) ( 1 1 ) ; END VIAS END DESIGN"),
            "VIAS 1 ; - v m POLY ",
            "expected RECT or POLYGON after a via layer",
        ),
        (
            format!("{HEADER}VIAS 1 ; - v m POLYGON ( 0 0 ) ( 1 1 ) ; END VIAS END DESIGN"),
            "VIAS 1 ; - v m ",
            "a via POLYGON needs at least three points",
        ),
        (
            format!("{HEADER}VIAS 1 ; - v m MASK 1 RECT ( 0 0 ) ( 1 1 ) ; END VIAS END DESIGN"),
            "VIAS 1 ; - v m ",
            "expected RECT or POLYGON after a via layer",
        ),
        (
            format!("{HEADER}VIAS 1 ; - v m RECT ( 0 x ) ( 1 1 ) ; END VIAS END DESIGN"),
            "VIAS 1 ; - v m RECT ( 0 ",
            "expected a 64-bit integer",
        ),
        (
            format!("{HEADER}VIAS 1 ; - v + DEFAULT ; END VIAS END DESIGN"),
            "VIAS 1 ; - v + ",
            "unsupported VIAS option \"DEFAULT\"",
        ),
        (
            format!(
                "{HEADER}VIAS 1 ; - v + VIARULE g + CUTSIZE 1 2 + CUTSIZE 3 4 ; END VIAS END DESIGN"
            ),
            "VIAS 1 ; - v + VIARULE g + CUTSIZE 1 2 + ",
            "duplicate CUTSIZE",
        ),
        (
            format!(
                "{HEADER}VIAS 1 ; - v + VIARULE g + PASTE + PASTE ; END VIAS END DESIGN"
            ),
            "VIAS 1 ; - v + VIARULE g + PASTE + ",
            "duplicate PASTE",
        ),
        (
            format!(
                "{HEADER}VIAS 1 ; - v + VIARULE g m RECT ( 0 0 ) ( 1 1 ) ; END VIAS END DESIGN"
            ),
            "VIAS 1 ; - v + VIARULE g ",
            "via geometry must precede its VIARULE",
        ),
        (
            format!(
                "{HEADER}VIAS 1 ; - v m RECT ( 0 0 ) ( 1 1 ) + VIARULE g + VIARULE h ; END VIAS END DESIGN"
            ),
            "VIAS 1 ; - v m RECT ( 0 0 ) ( 1 1 ) + VIARULE g + ",
            "duplicate VIARULE",
        ),
        (
            format!(
                "{HEADER}VIAS 1 ; - v + VIARULE g + LAYERS m1 m2 ; END VIAS END DESIGN"
            ),
            "VIAS 1 ; - v + VIARULE g + LAYERS m1 m2 ",
            "expected a LEF/DEF identifier",
        ),
        (
            format!("{HEADER}VIAS 2 ; - v m RECT ( 0 0 ) ( 1 1 ) ; END VIAS END DESIGN"),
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
            "DESIGN d ; VIAS 1 ; - v m RECT ( 0 0 ) ( 1 1 ) ; END VIAS END DESIGN".to_owned(),
            "DESIGN d ; ",
            "VIAS must follow the UNITS statement",
        ),
        (
            format!("{HEADER}VIAS 1 ; - v m RECT ( 0 0 ) ( 1 1 ) ; END VIAS VIAS 1 ; - w m RECT ( 0 0 ) ( 1 1 ) ; END VIAS END DESIGN"),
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
        "{HEADER}VIAS 1 ; - v m RECT ( 0 0 ) ( 1 1 ) ; END VIAS \
         NETS 1 ; - n + ROUTED m ( 0 0 ) v NEW m2 ( 1 1 ) ; END NETS \
         SPECIALNETS 1 ; - s + ROUTED m 4 ( 0 0 ) ; END SPECIALNETS END DESIGN"
    );
    for (prefix, message) in [
        ("", "expected END DESIGN"),
        (
            "DESIGN r ; UNITS DISTANCE MICRONS 2000 ; VIAS 1 ; - v m RECT ( 0 0 ) ( 1 1 ) ; END VIAS NETS 1 ; - n + ROUTED m ( 0 0 ) v NEW",
            "expected a LEF/DEF identifier",
        ),
        ("DESIGN r ; UNITS DISTANCE MICRONS 2000 ; VIAS 1 ; - v m RECT ( 0 0 ) ( 1 1 ) ; END VIAS NETS 1 ; - n + ROUTED m ( 0 0 ) v NEW m2 (", "expected a 64-bit integer"),
        ("DESIGN r ; UNITS DISTANCE MICRONS 2000 ; VIAS 1 ; - v m RECT ( 0 0 ) ( 1 1 ) ; END VIAS NETS 1 ; - n + ROUTED m ( 0 0 ) v NE", "expected a LEF/DEF identifier"),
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
    broken.nets[0].routes[0].segments[1].points = vec![(1, 4), (3, 4), (5, 6)];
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
    broken.nets[0].routes[0].segments[0].vias[0].name = "(".into();
    assert_eq!(
        def::write(&broken),
        Err(WriteError::InvalidName("(".into()))
    );
    broken.nets[0].routes[0].segments[0].vias[0].name = "v1".into();
    assert_eq!(def::write(&broken).unwrap(), emitted);

    let mut broken = design.clone();
    broken.vias[2].rule = None;
    assert_eq!(def::write(&broken), Err(WriteError::EmptyVia));
    broken.vias[0].layers.clear();
    assert_eq!(def::write(&broken), Err(WriteError::EmptyVia));

    let mut broken = design.clone();
    broken.vias[0].layers[0].shapes.clear();
    assert_eq!(def::write(&broken), Err(WriteError::EmptyVia));

    let mut broken = design.clone();
    broken.vias[0].layers[0].shapes = vec![ViaShape::Polygon(vec![(0, 0), (1, 1)])];
    assert_eq!(def::write(&broken), Err(WriteError::TooFewViaPolygonPoints));

    let mut broken = design.clone();
    broken.vias[1].pattern = Some("two words".into());
    assert_eq!(
        def::write(&broken),
        Err(WriteError::InvalidName("two words".into()))
    );
    broken.vias[1].pattern = None;
    broken.vias[1].name = ";".into();
    assert_eq!(
        def::write(&broken),
        Err(WriteError::InvalidName(";".into()))
    );

    let mut broken = design.clone();
    broken.vias[2].rule.as_mut().unwrap().rule = "gen 1".into();
    assert_eq!(
        def::write(&broken),
        Err(WriteError::InvalidName("gen 1".into()))
    );
    broken.vias[2].rule.as_mut().unwrap().rule = "gen1".into();
    broken.vias[2].rule.as_mut().unwrap().layers = Some(["m1".into(), ")".into(), "m2".into()]);
    assert_eq!(
        def::write(&broken),
        Err(WriteError::InvalidName(")".into()))
    );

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
        "{HEADER}VIAS 1 ; - v m RECT ( {min} {max} ) ( {max} {min} ) ; END VIAS \
         NETS 1 ; - n + ROUTED m ( {min} {max} ) ( {max} * ) ; END NETS \
         SPECIALNETS 1 ; - s + ROUTED m {max} ( {min} {min} ) ; END SPECIALNETS END DESIGN"
    ))
    .unwrap();
    assert_eq!(
        design.vias[0].layers[0].shapes,
        [ViaShape::Rect([(min, max), (max, min)])]
    );
    assert_eq!(
        design.nets[0].routes[0].segments[0].points,
        [(min, max), (max, max)]
    );
    assert_eq!(
        design.special_nets[0].routes[0].segments[0].width,
        Some(max)
    );
    assert_eq!(def::parse(&def::write(&design).unwrap()).unwrap(), design);
}
