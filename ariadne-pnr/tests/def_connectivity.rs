use ariadne_pnr::def::{
    self, Connection, Net, NetKind, Orientation, PinDirection, PinRule, PinShape, Placement, Port,
    Position, Use, WriteError,
};
use ariadne_pnr::geometry::Dbu;
use std::collections::BTreeSet;

const FIXTURE: &str = include_str!("fixtures/connectivity.def");
const HEADER: &str = "DESIGN d ; UNITS DISTANCE MICRONS 1000 ; ";

/// The component (`Some`) or top-level pin (`None`) each connection names.
fn endpoints(net: &Net) -> BTreeSet<(Option<&str>, &str)> {
    net.connections
        .iter()
        .map(|connection| match connection {
            Connection::Component { component, pin } => (Some(component.as_str()), pin.as_str()),
            Connection::Pin(pin) => (None, pin.as_str()),
        })
        .collect()
}

fn at(location: (Dbu, Dbu), orientation: Orientation) -> Position {
    Position {
        location,
        orientation,
    }
}

fn check_records(design: &def::Design) {
    assert_eq!(design.name, "AriadneConnectivity");
    assert_eq!(design.components.len(), 4);

    assert_eq!(design.pins.len(), 8);
    let pin = &design.pins[0];
    assert_eq!((pin.name.as_str(), pin.net.as_str()), ("in_a", "n1"));
    assert!(!pin.special);
    assert_eq!(pin.direction, Some(PinDirection::Input));
    assert_eq!(pin.purpose, Some(Use::Signal));
    assert_eq!(
        pin.ports,
        [Port {
            shapes: vec![PinShape::Rect {
                layer: "Wire_A".into(),
                rule: Some(PinRule::Spacing(20)),
                corners: [(-5900, -4960), (-5700, -4760)]
            }],
            placement: Placement::Placed(at((-5800, -4860), Orientation::N))
        }]
    );

    let pin = &design.pins[1];
    assert_eq!((pin.name.as_str(), pin.net.as_str()), ("out_y", "n2"));
    assert_eq!(pin.direction, Some(PinDirection::Output));
    assert_eq!(
        pin.ports,
        [Port {
            shapes: vec![
                PinShape::Rect {
                    layer: "Wire_B".into(),
                    rule: Some(PinRule::DesignRuleWidth(30)),
                    corners: [(5700, 4760), (5900, 4960)]
                },
                PinShape::Rect {
                    layer: "Wire_B".into(),
                    rule: None,
                    corners: [(-100, 4760), (100, 4960)]
                }
            ],
            placement: Placement::Cover(at((5800, 4860), Orientation::FW))
        }]
    );

    let pin = &design.pins[2];
    assert_eq!((pin.name.as_str(), pin.net.as_str()), ("clk", "clk"));
    assert_eq!(pin.purpose, Some(Use::Clock));
    assert_eq!(
        pin.ports,
        [Port {
            shapes: vec![PinShape::Polygon {
                layer: "Wire_A".into(),
                rule: None,
                points: vec![(-300, -100), (300, -100), (300, 100), (-300, 100)]
            }],
            placement: Placement::Fixed(at((0, 5000), Orientation::FS))
        }]
    );

    let pin = &design.pins[3];
    assert_eq!(
        (pin.name.as_str(), pin.net.as_str(), pin.special),
        ("vdd", "vdd", true)
    );
    assert_eq!((pin.direction, pin.purpose), (None, Some(Use::Power)));
    assert_eq!(
        pin.ports,
        [Port {
            shapes: vec![PinShape::Rect {
                layer: "Wire_C".into(),
                rule: None,
                corners: [(0, 0), (200, 400)]
            }],
            placement: Placement::Fixed(at((-100, 200), Orientation::N))
        }]
    );

    let pin = &design.pins[4];
    assert_eq!((pin.net.as_str(), pin.special), ("vss", true));
    assert_eq!(pin.purpose, Some(Use::Ground));
    assert_eq!(
        pin.ports,
        [Port {
            shapes: vec![PinShape::Rect {
                layer: "Wire_C".into(),
                rule: None,
                corners: [(0, -400), (200, 0)]
            }],
            placement: Placement::Unplaced
        }]
    );

    let pin = &design.pins[5];
    assert_eq!(pin.direction, Some(PinDirection::Inout));
    assert_eq!(pin.purpose, None);
    assert_eq!(
        pin.ports[0].placement,
        Placement::Placed(at((-950, -950), Orientation::W))
    );

    let pin = &design.pins[6];
    assert_eq!((pin.name.as_str(), pin.net.as_str()), ("pad", "pad_net"));
    assert_eq!(pin.direction, Some(PinDirection::Feedthru));
    assert_eq!(
        pin.ports,
        [
            Port {
                shapes: vec![PinShape::Rect {
                    layer: "Wire_A".into(),
                    rule: None,
                    corners: [(-100, -50), (100, 50)]
                }],
                placement: Placement::Fixed(at((10, 20), Orientation::N)),
            },
            Port {
                shapes: vec![PinShape::Rect {
                    layer: "Wire_B".into(),
                    rule: None,
                    corners: [(-50, -100), (50, 100)]
                }],
                placement: Placement::Placed(at((30, 40), Orientation::S)),
            }
        ]
    );

    let pin = &design.pins[7];
    assert_eq!(
        (pin.name.as_str(), pin.net.as_str()),
        ("probe", "probe_net")
    );
    assert_eq!(
        (pin.direction, pin.purpose),
        (Some(PinDirection::Input), None)
    );
    assert!(pin.ports.is_empty());

    let names: Vec<&str> = design.nets.iter().map(|net| net.name.as_str()).collect();
    assert_eq!(names, ["n1", "n2", "clk", "pad_net", "probe_net", "vdd"]);
    assert_eq!(
        endpoints(&design.nets[0]),
        [
            (Some("u_inv1"), "A"),
            (Some("u_nand2"), "B"),
            (None, "in_a")
        ]
        .into_iter()
        .collect()
    );
    assert_eq!(
        endpoints(&design.nets[1]),
        [
            (Some("u_inv1"), "Y"),
            (Some("u_nand2"), "A"),
            (Some("u_ff1"), "D"),
            (None, "out_y"),
            (None, "io_bare")
        ]
        .into_iter()
        .collect()
    );
    assert_eq!(
        design.nets[1].connections,
        [
            Connection::Component {
                component: "u_inv1".into(),
                pin: "Y".into()
            },
            Connection::Component {
                component: "u_nand2".into(),
                pin: "A".into()
            },
            Connection::Component {
                component: "u_ff1".into(),
                pin: "D".into()
            },
            Connection::Pin("out_y".into()),
            Connection::Pin("io_bare".into())
        ]
    );
    assert_eq!(
        endpoints(&design.nets[2]),
        [(None, "clk"), (Some("u_ff1"), "CK")].into_iter().collect()
    );
    assert_eq!(design.nets[2].purpose, Some(Use::Clock));
    assert_eq!(
        endpoints(&design.nets[3]),
        [(None, "pad")].into_iter().collect()
    );
    assert_eq!(design.nets[3].purpose, None);
    assert_eq!(
        endpoints(&design.nets[4]),
        [(None, "probe")].into_iter().collect()
    );
    assert_eq!(
        endpoints(&design.nets[5]),
        [
            (Some("u_inv1"), "VDD"),
            (Some("u_nand2"), "VDD"),
            (Some("u_ff1"), "VDD"),
            (None, "vdd")
        ]
        .into_iter()
        .collect()
    );
    assert_eq!(design.nets[5].purpose, Some(Use::Power));

    let names: Vec<&str> = design
        .special_nets
        .iter()
        .map(|net| net.name.as_str())
        .collect();
    assert_eq!(names, ["vdd", "vss"]);
    assert_eq!(
        endpoints(&design.special_nets[0]),
        [(None, "vdd"), (Some("u_tie0"), "VDD")]
            .into_iter()
            .collect()
    );
    assert_eq!(design.special_nets[0].purpose, Some(Use::Power));
    assert_eq!(
        endpoints(&design.special_nets[1]),
        [(None, "vss"), (Some("u_tie0"), "VSS")]
            .into_iter()
            .collect()
    );
    assert_eq!(design.special_nets[1].purpose, Some(Use::Ground));
}

#[test]
fn connectivity_round_trip() {
    let design = def::parse(FIXTURE).unwrap();
    check_records(&design);

    let emitted = def::write(&design).unwrap();
    for line in [
        "- in_a + NET n1 + DIRECTION INPUT + USE SIGNAL + LAYER Wire_A SPACING 20 ( -5900 -4960 ) ( -5700 -4760 ) + PLACED ( -5800 -4860 ) N ;",
        "- out_y + NET n2 + DIRECTION OUTPUT + USE SIGNAL + LAYER Wire_B DESIGNRULEWIDTH 30 ( 5700 4760 ) ( 5900 4960 ) + LAYER Wire_B ( -100 4760 ) ( 100 4960 ) + COVER ( 5800 4860 ) FW ;",
        "- clk + NET clk + DIRECTION INPUT + USE CLOCK + POLYGON Wire_A ( -300 -100 ) ( 300 -100 ) ( 300 100 ) ( -300 100 ) + FIXED ( 0 5000 ) FS ;",
        "- vss + NET vss + SPECIAL + USE GROUND + LAYER Wire_C ( 0 -400 ) ( 200 0 ) ;",
        "- pad + NET pad_net + DIRECTION FEEDTHRU + USE SIGNAL + PORT + LAYER Wire_A ( -100 -50 ) ( 100 50 ) + FIXED ( 10 20 ) N + PORT + LAYER Wire_B ( -50 -100 ) ( 50 100 ) + PLACED ( 30 40 ) S ;",
        "- probe + NET probe_net + DIRECTION INPUT ;",
        "- n2 ( u_inv1 Y ) ( u_nand2 A ) ( u_ff1 D ) ( PIN out_y ) ( PIN io_bare ) ;",
        "- clk ( PIN clk ) ( u_ff1 CK ) + USE CLOCK ;",
        "- vdd ( u_tie0 VDD ) ( PIN vdd ) + USE POWER ;",
        "END PINS",
        "END NETS",
        "END SPECIALNETS",
    ] {
        assert!(
            emitted.lines().any(|actual| actual.trim() == line),
            "{line}"
        );
    }
    assert_eq!(
        emitted
            .lines()
            .filter(|line| line.starts_with("PINS ")
                || line.starts_with("NETS ")
                || line.starts_with("SPECIALNETS "))
            .collect::<Vec<_>>(),
        ["PINS 8 ;", "SPECIALNETS 2 ;", "NETS 6 ;"]
    );

    let reparsed = def::parse(&emitted).unwrap();
    check_records(&reparsed);
    assert_eq!(reparsed, design);
}

#[test]
fn pin_status_forms_and_keyword_case() {
    let source = "design d ; units distance microns 1000 ; \
        pins 6 ; \
        - p + net n/p + uSe signal + direction InPuT + layer m#1 spacing 5 (0 0)(10 10) placed (1 2) fN ; \
        - q + net N + POLYGON M DESIGNRULEWIDTH 7 ( 0 0 ) ( 1 0 ) ( 1 1 ) + unplaced ; \
        - r + NET R + LAYER m ( 0 0 ) ( 1 1 ) + fixed ( -1 -2 ) FE ; \
        - s + NET S + LAYER m ( 0 0 ) ( 1 1 ) + COVER ( 3 4 ) s ; \
        - t + NET T unplaced ; \
        - u + NET U + LAYER m ( 0 0 ) ( 1 1 ) + PORT + LAYER m ( 2 2 ) ( 3 3 ) ; \
        eNd pInS \
        nets 1 ; - N ( pin P ) ( u1 a ) + uSe CLOCK ; end nets \
        specialnets 1 ; - N ( PIN q ) ; end specialnets end Design";
    let design = def::parse(source).unwrap();
    assert_eq!(design.pins[0].net, "n/p");
    assert_eq!(design.pins[0].purpose, Some(Use::Signal));
    assert_eq!(design.pins[0].direction, Some(PinDirection::Input));
    assert_eq!(
        design.pins[0].ports[0].placement,
        Placement::Placed(at((1, 2), Orientation::FN))
    );
    assert_eq!(
        design.pins[0].ports[0].shapes,
        [PinShape::Rect {
            layer: "m#1".into(),
            rule: Some(PinRule::Spacing(5)),
            corners: [(0, 0), (10, 10)]
        }]
    );
    assert_eq!(design.pins[1].net, "N");
    assert_eq!(design.pins[1].ports[0].placement, Placement::Unplaced);
    assert_eq!(
        design.pins[2].ports[0].placement,
        Placement::Fixed(at((-1, -2), Orientation::FE))
    );
    assert_eq!(
        design.pins[3].ports[0].placement,
        Placement::Cover(at((3, 4), Orientation::S))
    );
    assert_eq!(design.pins[3].purpose, None);
    assert!(design.pins[4].ports.is_empty());
    assert!(design.pins[5]
        .ports
        .iter()
        .all(|port| port.placement == Placement::Unplaced));
    assert_eq!(design.pins[5].ports.len(), 2);
    assert_eq!(design.nets[0].purpose, Some(Use::Clock));
    assert_eq!(
        design.nets[0].connections,
        [
            Connection::Pin("P".into()),
            Connection::Component {
                component: "u1".into(),
                pin: "a".into()
            }
        ]
    );
    assert_eq!(design.special_nets[0].purpose, None);

    let output = def::write(&design).unwrap();
    for line in [
        "- p + NET n/p + DIRECTION INPUT + USE SIGNAL + LAYER m#1 SPACING 5 ( 0 0 ) ( 10 10 ) + PLACED ( 1 2 ) FN ;",
        "- q + NET N + POLYGON M DESIGNRULEWIDTH 7 ( 0 0 ) ( 1 0 ) ( 1 1 ) ;",
        "- r + NET R + LAYER m ( 0 0 ) ( 1 1 ) + FIXED ( -1 -2 ) FE ;",
        "- s + NET S + LAYER m ( 0 0 ) ( 1 1 ) + COVER ( 3 4 ) S ;",
        "- t + NET T ;",
        "- u + NET U + PORT + LAYER m ( 0 0 ) ( 1 1 ) + PORT + LAYER m ( 2 2 ) ( 3 3 ) ;",
        "- N ( PIN P ) ( u1 a ) + USE CLOCK ;",
        "- N ( PIN q ) ;",
    ] {
        assert!(
            output.lines().any(|actual| actual.trim() == line),
            "{line}"
        );
    }
    assert_eq!(def::parse(&output).unwrap(), design);
}

#[test]
fn placement_stays_with_its_own_port() {
    let source = format!(
        "{HEADER}PINS 1 ; - p + NET n \
         + PORT + LAYER m ( 0 0 ) ( 1 1 ) + FIXED ( 10 20 ) N \
         + PORT + LAYER m ( 2 2 ) ( 3 3 ) ; END PINS END DESIGN"
    );
    let design = def::parse(&source).unwrap();
    let written = def::write(&design).unwrap();
    assert!(written.contains("+ FIXED ( 10 20 ) N + PORT + LAYER m"));
    for parsed in [design.clone(), def::parse(&written).unwrap()] {
        let ports = &parsed.pins[0].ports;
        assert_eq!(ports.len(), 2);
        assert_eq!(
            ports[0].placement,
            Placement::Fixed(at((10, 20), Orientation::N))
        );
        assert_eq!(ports[1].placement, Placement::Unplaced);
        assert_eq!(parsed, design);
    }

    for record in [
        "- p + NET n + DIRECTION INPUT + FIXED ( 0 0 ) N ;",
        "- p + NET n + FIXED ( 0 0 ) N + PORT + LAYER m ( 0 0 ) ( 1 1 ) ;",
        "- p + NET n + PORT + FIXED ( 0 0 ) N ;",
        "- p + NET n + PORT + FIXED ( 0 0 ) N + LAYER m ( 0 0 ) ( 1 1 ) ;",
        "- p + NET n + LAYER m ( 0 0 ) ( 1 1 ) + PORT + FIXED ( 0 0 ) N ;",
    ] {
        let source = format!("{HEADER}PINS 1 ; {record} END PINS END DESIGN");
        let error = def::parse(&source).unwrap_err();
        assert_eq!(error.message, "pin placement requires port geometry");
        assert_eq!(&source[error.span.start..error.span.end], "FIXED");
    }
}

#[test]
fn pin_status_may_precede_the_pin_level_geometry() {
    for (record, shapes, placement, line) in [
        (
            "- p + NET n + PLACED ( 0 0 ) N + LAYER M1 ( 0 0 ) ( 10 10 ) ;",
            vec![PinShape::Rect {
                layer: "M1".into(),
                rule: None,
                corners: [(0, 0), (10, 10)],
            }],
            Placement::Placed(at((0, 0), Orientation::N)),
            "- p + NET n + LAYER M1 ( 0 0 ) ( 10 10 ) + PLACED ( 0 0 ) N ;",
        ),
        (
            "- p + NET n + DIRECTION INPUT + FIXED ( 550 550 ) FS \
             + LAYER M1 SPACING 5 ( -50 -50 ) ( 50 50 ) + POLYGON M2 ( 0 0 ) ( 1 0 ) ( 1 1 ) ;",
            vec![
                PinShape::Rect {
                    layer: "M1".into(),
                    rule: Some(PinRule::Spacing(5)),
                    corners: [(-50, -50), (50, 50)],
                },
                PinShape::Polygon {
                    layer: "M2".into(),
                    rule: None,
                    points: vec![(0, 0), (1, 0), (1, 1)],
                },
            ],
            Placement::Fixed(at((550, 550), Orientation::FS)),
            "- p + NET n + DIRECTION INPUT + LAYER M1 SPACING 5 ( -50 -50 ) ( 50 50 ) + POLYGON M2 ( 0 0 ) ( 1 0 ) ( 1 1 ) + FIXED ( 550 550 ) FS ;",
        ),
    ] {
        let source = format!("{HEADER}PINS 1 ; {record} END PINS END DESIGN");
        let design = def::parse(&source).unwrap();
        assert_eq!(
            design.pins[0].ports,
            [Port {
                shapes,
                placement
            }]
        );
        let written = def::write(&design).unwrap();
        assert!(
            written.lines().any(|actual| actual.trim() == line),
            "{written}"
        );
        assert_eq!(def::parse(&written).unwrap(), design);
    }

    let source = format!(
        "{HEADER}PINS 1 ; - p + NET n + PLACED ( 1 2 ) N + LAYER m ( 0 0 ) ( 1 1 ) \
         + PORT + LAYER m ( 2 2 ) ( 3 3 ) + FIXED ( 3 4 ) S ; END PINS END DESIGN"
    );
    let design = def::parse(&source).unwrap();
    assert_eq!(
        design.pins[0].ports,
        [
            Port {
                shapes: vec![PinShape::Rect {
                    layer: "m".into(),
                    rule: None,
                    corners: [(0, 0), (1, 1)]
                }],
                placement: Placement::Placed(at((1, 2), Orientation::N))
            },
            Port {
                shapes: vec![PinShape::Rect {
                    layer: "m".into(),
                    rule: None,
                    corners: [(2, 2), (3, 3)]
                }],
                placement: Placement::Fixed(at((3, 4), Orientation::S))
            }
        ]
    );
    let written = def::write(&design).unwrap();
    assert!(
        written.contains("+ PLACED ( 1 2 ) N + PORT + LAYER m ( 2 2 ) ( 3 3 ) + FIXED ( 3 4 ) S ;"),
        "{written}"
    );
    assert_eq!(def::parse(&written).unwrap(), design);

    let source = format!(
        "{HEADER}PINS 1 ; - p + NET n + UNPLACED + LAYER m ( 0 0 ) ( 1 1 ) ; END PINS END DESIGN"
    );
    let design = def::parse(&source).unwrap();
    assert_eq!(design.pins[0].ports[0].placement, Placement::Unplaced);
    let written = def::write(&design).unwrap();
    assert!(!written.contains("UNPLACED"), "{written}");
    assert_eq!(def::parse(&written).unwrap(), design);
}

#[test]
fn signed_dbu_extrema_round_trip_in_pin_geometry_exactly() {
    let (min, max) = (i64::MIN, i64::MAX);
    let source = format!(
        "{HEADER}PINS 2 ; \
         - p + NET n + LAYER m SPACING {min} ( {min} {max} ) ( {max} {min} ) + FIXED ( {min} {max} ) FW ; \
         - q + NET n + POLYGON M DESIGNRULEWIDTH {max} ( {min} {min} ) ( {max} * ) ( * {max} ) ; \
         END PINS END DESIGN"
    );
    let design = def::parse(&source).unwrap();
    assert_eq!(
        design.pins[0].ports[0].shapes,
        [PinShape::Rect {
            layer: "m".into(),
            rule: Some(PinRule::Spacing(min)),
            corners: [(min, max), (max, min)]
        }]
    );
    assert_eq!(
        design.pins[0].ports[0].placement,
        Placement::Fixed(at((min, max), Orientation::FW))
    );
    assert_eq!(
        design.pins[1].ports[0].shapes,
        [PinShape::Polygon {
            layer: "M".into(),
            rule: Some(PinRule::DesignRuleWidth(max)),
            points: vec![(min, min), (max, min), (max, max)]
        }]
    );
    assert_eq!(def::parse(&def::write(&design).unwrap()).unwrap(), design);
}

#[test]
fn pin_polygons_resolve_stars_and_validate_all_edges() {
    let source = format!(
        "{HEADER}PINS 1 ; - p + NET n + POLYGON M1 ( 0 0 ) ( 10 * ) ( * 10 ) ; END PINS END DESIGN"
    );
    let design = def::parse(&source).unwrap();
    assert_eq!(
        design.pins[0].ports[0].shapes,
        [PinShape::Polygon {
            layer: "M1".into(),
            rule: None,
            points: vec![(0, 0), (10, 0), (10, 10)],
        }]
    );
    let output = def::write(&design).unwrap();
    assert!(output.contains("( 0 0 ) ( 10 0 ) ( 10 10 )"));
    assert_eq!(def::parse(&output).unwrap(), design);

    for coordinates in ["( * 0 ) ( 10 0 ) ( 10 10 )", "( 0 * ) ( 10 0 ) ( 10 10 )"] {
        let source = format!(
            "{HEADER}PINS 1 ; - p + NET n + POLYGON M1 {coordinates} ; END PINS END DESIGN"
        );
        let error = def::parse(&source).unwrap_err();
        assert_eq!(
            error.message,
            "a repeated coordinate needs a previous point"
        );
        assert_eq!(&source[error.span.start..error.span.end], "*");
    }

    let (min, max) = (i64::MIN, i64::MAX);
    for (points, edge) in [
        (vec![(0, 0), (10, 0), (10, 3)], 3),
        (vec![(min, min), (max, min), (max, max - 1)], 3),
        (vec![(min, min), (max, max - 1), (max, min)], 1),
    ] {
        let coordinates = points
            .iter()
            .map(|(x, y)| format!("( {x} {y} )"))
            .collect::<Vec<_>>()
            .join(" ");
        let source = format!(
            "{HEADER}PINS 1 ; - p + NET n + POLYGON M1 {coordinates} ; END PINS END DESIGN"
        );
        let error = def::parse(&source).unwrap_err();
        let expected = WriteError::InvalidPolygonEdge { point: edge };
        assert_eq!(error.message, expected.to_string());
        let start = source.find(&coordinates).unwrap()
            + coordinates
                .match_indices('(')
                .nth(edge % points.len())
                .unwrap()
                .0;
        assert_eq!(error.span.start..error.span.end, start..start + 1);
        let mut broken = design.clone();
        broken.pins[0].ports[0].shapes[0] = PinShape::Polygon {
            layer: "M1".into(),
            rule: None,
            points,
        };
        assert_eq!(def::write(&broken), Err(expected));
    }
}

#[test]
fn pins_need_units_only_for_geometry_or_placement() {
    for pin in ["- p + NET n ;", "- p + NET n + UNPLACED ;"] {
        let design = def::parse(&format!(
            "DESIGN d ; PINS 1 ; {pin} END PINS NETS 1 ; - n ( PIN p ) ; END NETS SPECIALNETS 0 ; END SPECIALNETS END DESIGN"
        ))
        .unwrap();
        assert_eq!(design.scale, None);
        let written = def::write(&design).unwrap();
        assert!(!written.contains("UNITS"), "{written}");
        assert!(!written.contains("SPECIALNETS"), "{written}");
        assert_eq!(def::parse(&written).unwrap(), design);
    }
    for pin in [
        "- p + NET n + LAYER m ( 0 0 ) ( 1 1 ) ;",
        "- p + NET n + POLYGON m ( 0 0 ) ( 1 0 ) ( 1 1 ) ;",
        "- p + NET n + LAYER m ( 0 0 ) ( 1 1 ) + FIXED ( 0 0 ) N ;",
        "- p + NET n + PLACED ( 0 0 ) N + LAYER m ( 0 0 ) ( 10 10 ) ;",
    ] {
        let error =
            def::parse(&format!("DESIGN d ; PINS 1 ; {pin} END PINS END DESIGN")).unwrap_err();
        assert_eq!(
            error.message,
            "PINS geometry or placement must follow the UNITS statement"
        );
    }
    let mut design = def::parse("DESIGN d ; PINS 1 ; - p + NET n ; END PINS END DESIGN").unwrap();
    design.pins[0].ports.push(Port {
        shapes: vec![PinShape::Rect {
            layer: "m".into(),
            rule: None,
            corners: [(0, 0), (1, 1)],
        }],
        placement: Placement::Unplaced,
    });
    assert_eq!(def::write(&design), Err(WriteError::MissingUnits));
    design.pins[0].ports[0].placement = Placement::Fixed(at((0, 0), Orientation::N));
    assert_eq!(def::write(&design), Err(WriteError::MissingUnits));
}

#[test]
fn nets_may_lack_connections_and_options() {
    let source = format!(
        "{HEADER}PINS 1 ; - p + NET a ; END PINS \
         NETS 4 ; - a ; - b ( u p ) ; - c ( PIN p ) ; - d + USE SCAN ; END NETS \
         SPECIALNETS 1 ; - e ( u q ) + USE TIEOFF ; END SPECIALNETS END DESIGN"
    );
    let design = def::parse(&source).unwrap();
    assert!(design.nets[0].connections.is_empty() && design.nets[0].purpose.is_none());
    assert_eq!(design.nets[1].purpose, None);
    assert_eq!(design.nets[3].purpose, Some(Use::Scan));
    assert_eq!(design.special_nets[0].purpose, Some(Use::Tieoff));
    for use_value in ["ANALOG", "RESET", "TIEOFF"] {
        let design = def::parse(&format!(
            "{HEADER}PINS 1 ; - p + NET n + USE {use_value} ; END PINS \
             NETS 1 ; - n + USE {use_value} ; END NETS \
             SPECIALNETS 1 ; - n + USE {use_value} ; END SPECIALNETS END DESIGN"
        ))
        .unwrap();
        let expected = match use_value {
            "ANALOG" => Use::Analog,
            "RESET" => Use::Reset,
            _ => Use::Tieoff,
        };
        assert_eq!(design.pins[0].purpose, Some(expected));
        assert_eq!(design.nets[0].purpose, Some(expected));
        assert_eq!(design.special_nets[0].purpose, Some(expected));
        assert_eq!(def::parse(&def::write(&design).unwrap()).unwrap(), design);
    }
}

#[test]
fn a_wildcard_connection_stands_for_the_components_that_have_the_pin() {
    let design = def::parse(&format!(
        "{HEADER}COMPONENTS 4 ; - a M1 ; - b M2 ; - c M1 ; - d M3 ; END COMPONENTS \
         NETS 3 ; - x ( * P ) ( a Q ) ; - y ( c P ) ; - z ( * P ) ; END NETS \
         SPECIALNETS 1 ; - v ( b P ) ; END SPECIALNETS END DESIGN"
    ))
    .unwrap();
    assert_eq!(
        (
            design.nets[0].connections[0].wildcard_pin(),
            design.nets[0].connections[1].wildcard_pin(),
            design.nets[1].connections[0].wildcard_pin(),
            design.special_nets[0].connections[0].wildcard_pin()
        ),
        (Some("P"), None, None, None)
    );
    assert!(design.nets[0].names_every_component() && design.nets[2].names_every_component());
    assert!(!design.nets[1].names_every_component());
    assert_eq!(def::parse(&def::write(&design).unwrap()).unwrap(), design);

    // A cell of each model in `models` declares `pin`: `a` and `c` are M1,
    // `b` is M2 and `d` is M3.
    fn with<'a>(
        models: &'a [&'a str],
        pin: &'a str,
    ) -> impl Fn(&def::Component, &str) -> bool + 'a {
        move |component, named| named == pin && models.contains(&component.model.as_str())
    }
    fn names(found: Option<Vec<&def::Component>>) -> Vec<&str> {
        found
            .expect("some component has the pin")
            .into_iter()
            .map(|component| component.name.as_str())
            .collect()
    }
    assert_eq!(
        names(design.wildcard_components("P", with(&["M1", "M2", "M3"], "P"))),
        ["a", "d"],
        "in COMPONENTS order, without c and b, which are named outright by a regular and by a special net"
    );
    assert_eq!(
        names(design.wildcard_components("P", with(&["M1"], "P"))),
        ["a"]
    );
    assert_eq!(
        names(design.wildcard_components("P", with(&["M3"], "P"))),
        ["d"]
    );
    assert_eq!(
        names(design.wildcard_components("P", with(&["M2"], "P"))),
        Vec::<&str>::new(),
        "the one component that has the pin is named outright"
    );
    assert_eq!(design.wildcard_components("P", with(&[], "P")), None);
    assert_eq!(
        design.wildcard_components("R", with(&["M1", "M2", "M3"], "P")),
        None,
        "no component's cell declares the pin"
    );
}

#[test]
fn repeated_net_sections_preserve_connections_and_effective_use() {
    let source = format!(
        "{HEADER}SPECIALNETS 1 ; - n ( s A ) + USE POWER ; END SPECIALNETS \
         NETS 1 ; - n ( r A ) + USE SIGNAL ; END NETS \
         SPECIALNETS 1 ; - s ( PIN S ) ; END SPECIALNETS \
         NETS 1 ; - r ( PIN R ) ; END NETS END DESIGN"
    );
    let design = def::parse(&source).unwrap();
    assert_eq!(
        design
            .special_nets
            .iter()
            .map(|net| net.name.as_str())
            .collect::<Vec<_>>(),
        ["n", "s"]
    );
    assert_eq!(
        design
            .nets
            .iter()
            .map(|net| net.name.as_str())
            .collect::<Vec<_>>(),
        ["n", "r"]
    );
    assert_eq!(
        endpoints(&design.special_nets[0]),
        [(Some("s"), "A")].into_iter().collect()
    );
    assert_eq!(
        endpoints(&design.special_nets[1]),
        [(None, "S")].into_iter().collect()
    );
    assert_eq!(
        endpoints(&design.nets[0]),
        [(Some("r"), "A")].into_iter().collect()
    );
    assert_eq!(
        endpoints(&design.nets[1]),
        [(None, "R")].into_iter().collect()
    );
    assert_eq!(design.special_nets[0].purpose, Some(Use::Power));
    assert_eq!(design.nets[0].purpose, Some(Use::Signal));
    let written = def::write(&design).unwrap();
    assert_eq!(
        written
            .lines()
            .filter(|line| line.starts_with("NETS ") || line.starts_with("SPECIALNETS "))
            .collect::<Vec<_>>(),
        ["SPECIALNETS 2 ;", "NETS 2 ;"]
    );
    assert!(written.find("USE POWER").unwrap() < written.find("USE SIGNAL").unwrap());
    assert_eq!(def::parse(&written).unwrap(), design);

    // A later special declaration can override the regular one. Keep the
    // interleaving in that case, including another mix with regular precedence.
    let source = format!(
        "{HEADER}NETS 1 ; - n + USE SIGNAL ; END NETS \
         SPECIALNETS 2 ; - n + USE POWER ; - m + USE POWER ; END SPECIALNETS \
         NETS 1 ; - m + USE CLOCK ; END NETS END DESIGN"
    );
    let design = def::parse(&source).unwrap();
    assert_eq!(
        design.net_order,
        [
            NetKind::Regular,
            NetKind::Special,
            NetKind::Special,
            NetKind::Regular
        ]
    );
    let written = def::write(&design).unwrap();
    assert!(written.find("- n + USE SIGNAL").unwrap() < written.find("- n + USE POWER").unwrap());
    assert!(written.find("- m + USE POWER").unwrap() < written.find("- m + USE CLOCK").unwrap());
    assert_eq!(def::parse(&written).unwrap(), design);

    let mut broken = design;
    broken.net_order.pop();
    assert_eq!(def::write(&broken), Err(WriteError::InvalidNetOrder));
    broken
        .net_order
        .extend([NetKind::Special, NetKind::Regular]);
    assert_eq!(def::write(&broken), Err(WriteError::InvalidNetOrder));
}

#[test]
fn malformed_pin_and_connection_records_locate_the_offending_token_or_eof() {
    let cases: Vec<(String, &str)> = vec![
        (format!("{HEADER}PINS x ; END PINS END DESIGN"), "MICRONS 1000 ; PINS "),
        (
            format!("{HEADER}PINS 2 ; - p + NET n ; END PINS END DESIGN"),
            "MICRONS 1000 ; PINS ",
        ),
        (format!("{HEADER}PINS 1"), "PINS 1"),
        (
            format!("{HEADER}PINS 1 ; p + NET n ; END PINS END DESIGN"),
            "PINS 1 ; ",
        ),
        (
            format!("{HEADER}PINS 1 ; - p + NET n ; END NETS END DESIGN"),
            "PINS 1 ; - p + NET n ; END ",
        ),
        (
            format!("{HEADER}PINS 0 ; END PINS PINS 0 ; END PINS END DESIGN"),
            "PINS 0 ; END PINS ",
        ),
        (
            "UNITS DISTANCE MICRONS 1000 ; PINS 0 ; END PINS END DESIGN".into(),
            "MICRONS 1000 ; ",
        ),
        (
            format!("{HEADER}PINS 1 ; - p + NET n + ROUTED m ; END PINS END DESIGN"),
            "+ NET n + ",
        ),
        (
            format!("{HEADER}PINS 1 ; - p + NET n ; END PINS NETS 1 ; END NETS END DESIGN"),
            "END PINS NETS ",
        ),
        (
            format!("{HEADER}PINS 1 ; - p + NET n ; END PINS PINS 1 ; - p + NET n ; END PINS END DESIGN"),
            "PINS 1 ; - p + NET n ; END PINS ",
        ),
        (
            format!("{HEADER}PINS 1 ; - p NET n ; END PINS END DESIGN"),
            "PINS 1 ; - p ",
        ),
        (format!("{HEADER}PINS 1 ; - p +"), "PINS 1 ; - p +"),
        (format!("{HEADER}PINS 1 ; - p + ;"), "- p + "),
        (format!("{HEADER}PINS 1 ; - ;"), "PINS 1 ; - "),
        (format!("{HEADER}PINS 1 ; - p + NET ;"), "- p + NET "),
        (format!("{HEADER}PINS 1 ; - p + NET n +"), "- p + NET n +"),
        (
            format!("{HEADER}PINS 1 ; - p + NET n + NET m ; END PINS END DESIGN"),
            "+ NET n + ",
        ),
        (
            format!("{HEADER}PINS 1 ; - p + NET n + DIRECTION UP ; END PINS END DESIGN"),
            "+ NET n + DIRECTION ",
        ),
        (
            format!("{HEADER}PINS 1 ; - p + NET n + DIRECTION OUTPUT TRISTATE ; END PINS END DESIGN"),
            "+ DIRECTION OUTPUT ",
        ),
        (
            format!("{HEADER}PINS 1 ; - p + NET n + USE TEST ; END PINS END DESIGN"),
            "+ NET n + USE ",
        ),
        (
            format!("{HEADER}PINS 1 ; - p + NET n + SPECIAL + SPECIAL ; END PINS END DESIGN"),
            "+ SPECIAL + ",
        ),
        (
            format!("{HEADER}PINS 1 ; - p + NET n + DIRECTION INPUT + DIRECTION OUTPUT ; END PINS END DESIGN"),
            "+ DIRECTION INPUT + ",
        ),
        (
            format!("{HEADER}PINS 1 ; - p + NET n + NETEXPR \"x\" ; END PINS END DESIGN"),
            "+ NET n + ",
        ),
        (
            format!("{HEADER}PINS 1 ; - p + NET n + CAPACITANCE 1 ; END PINS END DESIGN"),
            "+ NET n + ",
        ),
        (
            format!("{HEADER}PINS 1 ; - p + NET n + VIA v ( 0 0 ) ; END PINS END DESIGN"),
            "+ NET n + ",
        ),
        (
            format!("{HEADER}PINS 1 ; - p + NET n + LAYER ; END PINS END DESIGN"),
            "+ NET n + LAYER ",
        ),
        (
            format!("{HEADER}PINS 1 ; - p + NET n + LAYER ( 0 0 ) ; END PINS END DESIGN"),
            "+ NET n + LAYER ",
        ),
        (
            format!("{HEADER}PINS 1 ; - p + NET n + LAYER m ; END PINS END DESIGN"),
            "+ NET n + LAYER m ",
        ),
        (
            format!("{HEADER}PINS 1 ; - p + NET n + LAYER m SPACING ; END PINS END DESIGN"),
            "+ LAYER m SPACING ",
        ),
        (
            format!("{HEADER}PINS 1 ; - p + NET n + LAYER m SPACING 1.5 ; END PINS END DESIGN"),
            "+ LAYER m SPACING ",
        ),
        (
            format!("{HEADER}PINS 1 ; - p + NET n + LAYER m SPACING 5 DESIGNRULEWIDTH 6 ( 0 0 ) ( 1 1 ) ; END PINS END DESIGN"),
            "+ LAYER m SPACING 5 ",
        ),
        (
            format!("{HEADER}PINS 1 ; - p + NET n + LAYER m DESIGNRULEWIDTH -1 ( 0 0 ) ( 1 1 ) ; END PINS END DESIGN"),
            "+ LAYER m DESIGNRULEWIDTH ",
        ),
        (
            format!("{HEADER}PINS 1 ; - p + NET n + LAYER m ( 0 0 ) ; END PINS END DESIGN"),
            "+ LAYER m ( 0 0 ) ",
        ),
        (
            format!("{HEADER}PINS 1 ; - p + NET n + LAYER m ( 0 0 ) ( 1 1 ) ( 2 2 ) ( 3 3 ) ; END PINS END DESIGN"),
            "+ LAYER m ( 0 0 ) ( 1 1 ) ",
        ),
        (
            format!("{HEADER}PINS 1 ; - p + NET n + LAYER m ( 0 0 ) ( 1 ; END PINS END DESIGN"),
            "+ LAYER m ( 0 0 ) ( 1 ",
        ),
        (
            format!("{HEADER}PINS 1 ; - p + NET n + POLYGON m ( 0 0 ) ; END PINS END DESIGN"),
            "+ POLYGON m ( 0 0 ) ",
        ),
        (
            format!("{HEADER}PINS 1 ; - p + NET n + POLYGON m ( 0 0 ) ( 1 1 ) ; END PINS END DESIGN"),
            "+ POLYGON m ( 0 0 ) ( 1 1 ) ",
        ),
        (
            format!("{HEADER}PINS 1 ; - p + NET n + LAYER m ( 0 0 ) ( 1 1 ) EXTRA ; END PINS END DESIGN"),
            "+ LAYER m ( 0 0 ) ( 1 1 ) ",
        ),
        (
            format!("{HEADER}PINS 1 ; - p + NET n + PLACED ( 1 2 ) NORTH ; END PINS END DESIGN"),
            "+ PLACED ( 1 2 ) ",
        ),
        (
            format!("{HEADER}PINS 1 ; - p + NET n + LAYER m ( 0 0 ) ( 1 1 ) + FIXED ( 1 2 ) N + COVER ( 3 4 ) S ; END PINS END DESIGN"),
            "( 1 2 ) N + ",
        ),
        (
            format!("{HEADER}PINS 1 ; - p + NET n + FIXED ( 1 2 ) N + PLACED ( 3 4 ) S + LAYER m ( 0 0 ) ( 1 1 ) ; END PINS END DESIGN"),
            "( 1 2 ) N + ",
        ),
        (
            format!("{HEADER}PINS 1 ; - p + NET n + LAYER m ( 0 0 ) ( 1 1 ) + FIXED ( 1 2 ) N PLACED ( 3 4 ) N ; END PINS END DESIGN"),
            "( 1 2 ) N ",
        ),
        (
            format!("{HEADER}PINS 1 ; - p + NET n + LAYER m ( 0 0 ) ( 1 1 ) PLACED ( 1 2 ) N PLACED ( 3 4 ) N ; END PINS END DESIGN"),
            "( 1 2 ) N ",
        ),
        (
            format!("{HEADER}PINS 1 ; - p + NET n + UNPLACED ( 0 0 ) N ; END PINS END DESIGN"),
            "+ UNPLACED ",
        ),
        (format!("{HEADER}PINS 1 ; - p + NET n + PLACED ( 1 2"), "+ PLACED ( 1 2"),
        (
            format!("{HEADER}PINS 1 ; - p + NET n"),
            "PINS 1 ; - p + NET n",
        ),
        (format!("{HEADER}NETS x ; END NETS END DESIGN"), "MICRONS 1000 ; NETS "),
        (
            format!("{HEADER}NETS 2 ; - n ( u p ) ; END NETS END DESIGN"),
            "MICRONS 1000 ; NETS ",
        ),
        (
            format!("{HEADER}SPECIALNETS 2 ; - n ; END SPECIALNETS END DESIGN"),
            "MICRONS 1000 ; SPECIALNETS ",
        ),
        (
            format!("{HEADER}NETS 1 ; n ( u p ) ; END NETS END DESIGN"),
            "NETS 1 ; ",
        ),
        (
            "UNITS DISTANCE MICRONS 1000 ; NETS 0 ; END NETS END DESIGN".into(),
            "MICRONS 1000 ; ",
        ),
        (
            format!("{HEADER}NETS 0 ; END NETS NETS 1 ; END NETS END DESIGN"),
            "NETS 0 ; END NETS NETS ",
        ),
        (
            format!("{HEADER}SPECIALNETS 0 ; END SPECIALNETS SPECIALNETS 1 ; END SPECIALNETS END DESIGN"),
            "SPECIALNETS 0 ; END SPECIALNETS SPECIALNETS ",
        ),
        (
            format!("{HEADER}NETS 1 ; - n ( u p ) ; END NETS NETS 1 ; END NETS END DESIGN"),
            "NETS 1 ; - n ( u p ) ; END NETS NETS ",
        ),
        (
            format!("{HEADER}NETS 1 ; - n ( u p ) ; END SPECIALNETS END DESIGN"),
            "NETS 1 ; - n ( u p ) ; END ",
        ),
        (
            format!("{HEADER}SPECIALNETS 1 ; - n ( u p ) ; END NETS END DESIGN"),
            "SPECIALNETS 1 ; - n ( u p ) ; END ",
        ),
        (format!("{HEADER}NETS 1 ; - n ( ; END NETS END DESIGN"), "NETS 1 ; - n ( "),
        (format!("{HEADER}NETS 1 ; - n ( ) ; END NETS END DESIGN"), "NETS 1 ; - n ( "),
        (
            format!("{HEADER}NETS 1 ; - n ( u ) ; END NETS END DESIGN"),
            "NETS 1 ; - n ( u ",
        ),
        (
            format!("{HEADER}NETS 1 ; - n ( PIN ) ; END NETS END DESIGN"),
            "NETS 1 ; - n ( PIN ",
        ),
        (
            format!("{HEADER}NETS 1 ; - n ( u p q ) ; END NETS END DESIGN"),
            "NETS 1 ; - n ( u p ",
        ),
        (format!("{HEADER}NETS 1 ; - n ( u p"), "NETS 1 ; - n ( u p"),
        (
            format!("{HEADER}NETS 1 ; - n ( u p ) ) ; END NETS END DESIGN"),
            "NETS 1 ; - n ( u p ) ",
        ),
        (
            format!("{HEADER}NETS 1 ; - n u p ) ; END NETS END DESIGN"),
            "NETS 1 ; - n ",
        ),
        (
            format!("{HEADER}NETS 1 ; - n ( u p ) + ROUTED m ; END NETS END DESIGN"),
            "NETS 1 ; - n ( u p ) + ROUTED m ",
        ),
        (
            format!("{HEADER}NETS 1 ; - n ( u p ) + ROUTED m ( 0 0 ) NEW ; END NETS END DESIGN"),
            "NETS 1 ; - n ( u p ) + ROUTED m ( 0 0 ) NEW ",
        ),
        (
            format!("{HEADER}NETS 1 ; - n ( u p ) + USE SIGNAL + USE POWER ; END NETS END DESIGN"),
            "+ USE SIGNAL + ",
        ),
        (
            format!("{HEADER}NETS 1 ; - n ( u p ) + USE TEST ; END NETS END DESIGN"),
            "NETS 1 ; - n ( u p ) + USE ",
        ),
        (
            format!("{HEADER}SPECIALNETS 1 ; - n ( PIN p ) + WEIGHT 2 ; END SPECIALNETS END DESIGN"),
            "SPECIALNETS 1 ; - n ( PIN p ) + ",
        ),
        (format!("{HEADER}NETS 1 ; - n ( u p ) +"), "NETS 1 ; - n ( u p ) +"),
        (
            format!("{HEADER}NETS 1 ; - n ( u p ) ;"),
            "NETS 1 ; - n ( u p ) ;",
        ),
        (format!("{HEADER}NETS 1 ; - n ;"), "NETS 1 ; - n ;"),
    ];
    for (source, context) in &cases {
        let error = def::parse(source).unwrap_err();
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

    let message = |source: &str| def::parse(source).unwrap_err().message;
    assert_eq!(
        message(&format!(
            "{HEADER}PINS 2 ; - p + NET n ; END PINS END DESIGN"
        )),
        "declared 2 pins, found 1"
    );
    assert_eq!(
        message(&format!("{HEADER}NETS 2 ; - n ; END NETS END DESIGN")),
        "declared 2 nets, found 1"
    );
    assert_eq!(
        message(&format!(
            "{HEADER}SPECIALNETS 2 ; - n ; END SPECIALNETS END DESIGN"
        )),
        "declared 2 special nets, found 1"
    );
    assert_eq!(
        message(&format!(
            "{HEADER}PINS 1 ; - p + NET n + NETEXPR \"x\" ; END PINS END DESIGN"
        )),
        "unsupported PINS option \"NETEXPR\""
    );
    assert_eq!(
        message(&format!(
            "{HEADER}NETS 1 ; - n ( u p ) + SHIELDNET s ; END NETS END DESIGN"
        )),
        "unsupported NETS option \"SHIELDNET\""
    );
    assert_eq!(
        message(&format!(
            "{HEADER}NETS 1 ; - n ( u p ) + ROUTED m ; END NETS END DESIGN"
        )),
        "expected a routing point or a wire width"
    );
    assert_eq!(
        message(&format!(
            "{HEADER}SPECIALNETS 1 ; - n ( u p ) + WEIGHT 2 ; END SPECIALNETS END DESIGN"
        )),
        "unsupported SPECIALNETS option \"WEIGHT\""
    );
    assert_eq!(
        message("DESIGN d ; PINS 1 ; - p + NET n + FIXED ( 0 0 ) N ; END PINS END DESIGN"),
        "pin placement requires port geometry"
    );
    assert_eq!(
        message("UNITS DISTANCE MICRONS 1000 ; NETS 0 ; END NETS END DESIGN"),
        "NETS must follow the DESIGN statement"
    );
    assert_eq!(
        message(&format!(
            "{HEADER}PINS 1 ; - p + NET n + USE TEST ; END PINS END DESIGN"
        )),
        "expected SIGNAL, ANALOG, POWER, GROUND, CLOCK, TIEOFF, RESET or SCAN"
    );
    assert_eq!(
        message(&format!(
            "{HEADER}PINS 1 ; - p + NET n + DIRECTION UP ; END PINS END DESIGN"
        )),
        "expected INPUT, OUTPUT, INOUT or FEEDTHRU"
    );
    assert_eq!(
        message(&format!("{HEADER}NETS 1 ; - n ( u ) ; END NETS END DESIGN")),
        "expected a pin name"
    );
}

#[test]
fn writer_rejects_unrepresentable_connectivity() {
    let design = def::parse(FIXTURE).unwrap();
    let mut broken = design.clone();
    broken.pins[0].net = "two words".into();
    assert_eq!(
        def::write(&broken),
        Err(WriteError::InvalidName("two words".into()))
    );
    let mut broken = design.clone();
    broken.pins[0].name = "in a".into();
    assert_eq!(
        def::write(&broken),
        Err(WriteError::InvalidName("in a".into()))
    );
    let mut broken = design.clone();
    broken.pins[6].ports[0].shapes[0] = PinShape::Rect {
        layer: "m x".into(),
        rule: None,
        corners: [(0, 0), (1, 1)],
    };
    assert_eq!(
        def::write(&broken),
        Err(WriteError::InvalidName("m x".into()))
    );
    let mut broken = design.clone();
    broken.pins[2].ports[0].shapes[0] = PinShape::Polygon {
        layer: "m".into(),
        rule: None,
        points: vec![(0, 0), (1, 1)],
    };
    assert_eq!(def::write(&broken), Err(WriteError::TooFewPolygonPoints));
    let mut broken = design.clone();
    broken.pins[6].ports.push(Port {
        shapes: Vec::new(),
        placement: Placement::Fixed(at((0, 0), Orientation::N)),
    });
    assert_eq!(def::write(&broken), Err(WriteError::EmptyPinPort));
    let mut broken = design.clone();
    broken.nets[0].connections[0] = Connection::Component {
        component: "u 1".into(),
        pin: "A".into(),
    };
    assert_eq!(
        def::write(&broken),
        Err(WriteError::InvalidName("u 1".into()))
    );
    broken.nets[0].connections[0] = Connection::Pin("in a".into());
    assert_eq!(
        def::write(&broken),
        Err(WriteError::InvalidName("in a".into()))
    );
    broken.nets[0].connections.clear();
    broken.nets[0].name = "n 1".into();
    assert_eq!(
        def::write(&broken),
        Err(WriteError::InvalidName("n 1".into()))
    );
    let mut broken = design;
    broken.special_nets[0].name = "v dd".into();
    assert_eq!(
        def::write(&broken),
        Err(WriteError::InvalidName("v dd".into()))
    );
}

#[test]
fn writer_preserves_connection_identity_or_rejects_ambiguous_names() {
    let mut design = def::parse(FIXTURE).unwrap();
    for component in ["PIN", "pin", "pIn", "(", ")"] {
        design.nets[0].connections[0] = Connection::Component {
            component: component.into(),
            pin: "A".into(),
        };
        assert_eq!(
            def::write(&design),
            Err(WriteError::InvalidName(component.into()))
        );
    }
    design.nets[0].connections[0] = Connection::Component {
        component: "pin(1)".into(),
        pin: "PIN".into(),
    };
    design.nets[0].connections[1] = Connection::Pin("PIN".into());
    assert_eq!(def::parse(&def::write(&design).unwrap()).unwrap(), design);

    for name in ["(", ")"] {
        let mut broken = design.clone();
        broken.pins[0].name = name.into();
        assert_eq!(
            def::write(&broken),
            Err(WriteError::InvalidName(name.into()))
        );
        let mut broken = design.clone();
        broken.pins[0].net = name.into();
        assert_eq!(
            def::write(&broken),
            Err(WriteError::InvalidName(name.into()))
        );
        let mut broken = design.clone();
        broken.nets[0].connections[0] = Connection::Pin(name.into());
        assert_eq!(
            def::write(&broken),
            Err(WriteError::InvalidName(name.into()))
        );
        let mut broken = design.clone();
        broken.special_nets[0].name = name.into();
        assert_eq!(
            def::write(&broken),
            Err(WriteError::InvalidName(name.into()))
        );
        let mut broken = design.clone();
        broken.pins[0].ports[0].shapes[0] = PinShape::Rect {
            layer: name.into(),
            rule: None,
            corners: [(0, 0), (1, 1)],
        };
        assert_eq!(
            def::write(&broken),
            Err(WriteError::InvalidName(name.into()))
        );
    }
}

#[test]
fn truncated_connectivity_fixture_spans_always_slice_the_input() {
    for (end, _) in FIXTURE.char_indices() {
        let prefix = &FIXTURE[..end];
        if let Err(error) = def::parse(prefix) {
            assert!(
                prefix.get(error.span.start..error.span.end).is_some(),
                "{error}"
            );
        }
    }
}
