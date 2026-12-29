use ariadne_pnr::geometry::DbuScale;
use ariadne_pnr::lef::{
    self, AxisValues, Direction, EnclosureCondition, LayerKind, Ohms, Side, Symmetry, Technology,
    ViaShape, WriteError,
};
use std::num::NonZeroU32;

const FIXTURE: &str = include_str!("fixtures/technology.lef");
const VIA_LAYERS: &str = "LAYER Bottom TYPE MASTERSLICE ; END Bottom
                         LAYER Cut TYPE CUT ; END Cut
                         LAYER Top TYPE ROUTING ; DIRECTION VERTICAL ; PITCH 1 ; WIDTH 0.1 ; END Top";

#[test]
fn technology_round_trip() {
    let tech = lef::parse(FIXTURE).unwrap();
    assert_eq!(tech.scale.dbu_per_micron(), 2000);
    assert_eq!(tech.manufacturing_grid, Some(1));
    let site = &tech.sites[0];
    assert_eq!(site.name, "UnitRow");
    assert_eq!(site.symmetry, [Symmetry::X, Symmetry::Y, Symmetry::R90]);
    assert_eq!(site.size, (295, 2480));
    assert_eq!(
        tech.layers
            .iter()
            .map(|l| l.name.as_str())
            .collect::<Vec<_>>(),
        ["Base", "BaseHole", "Wire_A", "Hole", "KeepOut", "Wire_B"]
    );
    assert_eq!(tech.layers[0].kind, LayerKind::Masterslice);
    assert_eq!(tech.layers[4].kind, LayerKind::Overlap);
    let LayerKind::Routing(wire) = &tech.layers[2].kind else {
        panic!("expected wire")
    };
    assert_eq!(wire.direction, Direction::Horizontal);
    assert_eq!(wire.pitch, AxisValues::Two(303, 368));
    assert_eq!(wire.offset, Some(AxisValues::Two(-15, 26)));
    assert_eq!(wire.width, 108);
    assert_eq!(wire.spacing, [126]);
    let LayerKind::Routing(wire) = &tech.layers[5].kind else {
        panic!("expected wire")
    };
    assert_eq!(wire.pitch, AxisValues::One(400));
    assert_eq!(wire.offset, Some(AxisValues::One(38)));
    let LayerKind::Cut(cut) = &tech.layers[3].kind else {
        panic!("expected cut")
    };
    assert_eq!(cut.width, Some(48));
    assert_eq!(cut.spacing.len(), 2);
    assert_eq!(cut.spacing[0].distance, 78);
    assert!(cut.spacing[1].center_to_center && cut.spacing[1].same_net);
    assert_eq!(cut.enclosures.len(), 3);
    assert_eq!(cut.enclosures[0].side, None);
    assert_eq!(cut.enclosures[1].side, Some(Side::Above));
    assert_eq!(cut.enclosures[1].overhang, (23, 24));
    assert_eq!(
        cut.enclosures[1].condition,
        Some(EnclosureCondition::Width {
            min_width: 170,
            except_extra_cut: Some(220)
        })
    );
    assert_eq!(cut.enclosures[2].side, Some(Side::Below));
    assert_eq!(
        cut.enclosures[2].condition,
        Some(EnclosureCondition::Length(510))
    );
    let rule = &tech.via_rules[0];
    assert_eq!(rule.name, "Wire_A_Wire_B");
    assert!(rule.default);
    assert_eq!(
        rule.routing
            .iter()
            .map(|l| l.name.as_str())
            .collect::<Vec<_>>(),
        ["Wire_A", "Wire_B"]
    );
    assert_eq!(rule.routing[0].enclosure, (25, 13));
    assert_eq!(rule.routing[0].width, Some((108, 2480)));
    assert_eq!(rule.routing[1].enclosure, (17, 19));
    assert_eq!(rule.routing[1].width, None);
    assert_eq!(rule.cut.name, "Hole");
    assert_eq!(rule.cut.rect, [(-24, -24), (24, 24)]);
    assert_eq!(rule.cut.spacing, (150, 126));
    assert_eq!(rule.cut.resistance, Some(Ohms(4.25)));
    assert_eq!(
        tech.vias
            .iter()
            .map(|v| v.name.as_str())
            .collect::<Vec<_>>(),
        ["Stitch", "Base_Wire_A"]
    );
    let via = &tech.vias[0];
    assert!(via.default);
    assert_eq!(via.resistance, Some(Ohms(9.5)));
    assert_eq!(
        via.layers
            .iter()
            .map(|l| l.name.as_str())
            .collect::<Vec<_>>(),
        ["Wire_A", "Hole", "Wire_B"]
    );
    assert_eq!(
        via.layers[0].shapes,
        [ViaShape::Rect {
            mask: None,
            corners: [(-61, -29), (61, 29)]
        }]
    );
    assert_eq!(
        via.layers[1].shapes,
        [
            ViaShape::Rect {
                mask: mask(1),
                corners: [(-24, -24), (24, 24)]
            },
            ViaShape::Rect {
                mask: mask(2),
                corners: [(-24, 48), (24, 96)]
            }
        ]
    );
    assert_eq!(
        via.layers[2].shapes,
        [ViaShape::Polygon {
            mask: None,
            points: vec![(-38, -76), (38, -76), (76, -38), (76, 38), (-38, 38)]
        }]
    );
    let via = &tech.vias[1];
    assert!(!via.default);
    assert_eq!(via.resistance, None);
    assert_eq!(
        via.layers
            .iter()
            .map(|l| l.name.as_str())
            .collect::<Vec<_>>(),
        ["Base", "BaseHole", "Wire_A"]
    );
    assert_eq!(
        via.layers[0].shapes,
        [ViaShape::Rect {
            mask: None,
            corners: [(-147, -123), (147, 123)]
        }]
    );
    assert_eq!(
        via.layers[2].shapes,
        [ViaShape::Rect {
            mask: None,
            corners: [(-60, -54), (60, 54)]
        }]
    );
    let emitted = lef::write(&tech).unwrap();
    assert_eq!(lef::parse(&emitted).unwrap(), tech);
}

#[test]
fn via_points_and_generated_rule_cut_header_compatibility() {
    let rule = "VIARULE R GENERATE DEFAULT LAYER Top ; ENCLOSURE 0.05 0.02 ; WIDTH 0.1 TO 1 ; \
                LAYER Bottom ; ENCLOSURE 0.05 0.02 ; LAYER Cut ; RECT ( 0 0 ) ( 0.1 0.1 ) ; \
                SPACING 0.2 BY 0.2 ; RESISTANCE 1.5 ; END R";
    let unterminated_cut =
        "VIARULE R GENERATE DEFAULT LAYER Top ; ENCLOSURE 0.05 0.02 ; WIDTH 0.1 TO 1 ; \
                             LAYER Bottom ; ENCLOSURE 0.05 0.02 ; LAYER Cut RECT 0 0 0.1 0.1 ; \
                             SPACING 0.2 BY 0.2 ; RESISTANCE 1.5 ; END R";
    let bare = "VIA V DEFAULT RESISTANCE 2.5 ; LAYER Top ; RECT -0.25 0 0.25 0.5 ; \
                POLYGON 0 0 0.1 0 0.1 0.1 ; LAYER Cut ; RECT MASK 3 -0.1 -0.1 0.1 0.1 ; \
                LAYER Bottom ; RECT -0.2 -0.2 0.2 0.2 ; END V";
    let parenthesised =
        "VIA V DEFAULT RESISTANCE 2.5 ; LAYER Top ; RECT ( -0.25 0 ) ( 0.25 0.5 ) ; \
                         POLYGON ( 0 0 ) ( 0.1 0 ) ( 0.1 0.1 ) ; LAYER Cut ; \
                         RECT MASK 3 ( -0.1 -0.1 ) ( 0.1 0.1 ) ; \
                         LAYER Bottom ; RECT ( -0.2 -0.2 ) ( 0.2 0.2 ) ; END V";
    let tech = lef::parse(&format!("{VIA_LAYERS} {rule} {bare} END LIBRARY")).unwrap();
    assert_eq!(
        lef::parse(&format!(
            "{VIA_LAYERS} {unterminated_cut} {parenthesised} END LIBRARY"
        ))
        .unwrap(),
        tech
    );
    let rule = &tech.via_rules[0];
    assert!(rule.default);
    assert_eq!(
        rule.routing
            .iter()
            .map(|l| l.name.as_str())
            .collect::<Vec<_>>(),
        ["Top", "Bottom"]
    );
    assert_eq!(rule.routing[0].enclosure, (5, 2));
    assert_eq!(rule.routing[0].width, Some((10, 100)));
    assert_eq!(rule.routing[1].width, None);
    assert_eq!(rule.cut.name, "Cut");
    assert_eq!(rule.cut.rect, [(0, 0), (10, 10)]);
    assert_eq!(rule.cut.spacing, (20, 20));
    assert_eq!(rule.cut.resistance, Some(Ohms(1.5)));
    let via = &tech.vias[0];
    assert!(via.default);
    assert_eq!(via.resistance, Some(Ohms(2.5)));
    assert_eq!(
        via.layers
            .iter()
            .map(|l| l.name.as_str())
            .collect::<Vec<_>>(),
        ["Top", "Cut", "Bottom"]
    );
    assert_eq!(
        via.layers[0].shapes,
        [
            ViaShape::Rect {
                mask: None,
                corners: [(-25, 0), (25, 50)]
            },
            ViaShape::Polygon {
                mask: None,
                points: vec![(0, 0), (10, 0), (10, 10)]
            }
        ]
    );
    assert_eq!(
        via.layers[1].shapes,
        [ViaShape::Rect {
            mask: mask(3),
            corners: [(-10, -10), (10, 10)]
        }]
    );
    assert_eq!(lef::parse(&lef::write(&tech).unwrap()).unwrap(), tech);
}

#[test]
fn vias_write_in_canonical_text() {
    fn vias(text: &str) -> &str {
        &text[text.find("VIARULE").unwrap()..text.find("SITE").unwrap()]
    }
    let emitted = lef::write(&lef::parse(FIXTURE).unwrap()).unwrap();
    assert_eq!(vias(&emitted), vias(FIXTURE));
}

#[test]
fn repeated_layer_entries_preserve_order_and_share_cut_mask_validation() {
    let source = format!(
        "{VIA_LAYERS} VIA V LAYER Top ; RECT 0 0 3 3 ; LAYER Cut ; RECT MASK 1 0 0 1 1 ; \
         LAYER Bottom ; RECT 0 0 3 3 ; LAYER Cut ; POLYGON MASK 2 2 2 3 2 3 3 ; END V END LIBRARY"
    );
    let tech = lef::parse(&source).unwrap();
    let layers: Vec<_> = tech.vias[0]
        .layers
        .iter()
        .map(|l| l.name.as_str())
        .collect();
    assert_eq!(layers, ["Top", "Cut", "Bottom", "Cut"]);
    assert_eq!(
        tech.vias[0].layers[3].shapes,
        [ViaShape::Polygon {
            mask: mask(2),
            points: vec![(200, 200), (300, 200), (300, 300)]
        }]
    );
    assert_eq!(lef::parse(&lef::write(&tech).unwrap()).unwrap(), tech);
    let uncolored = lef::parse(&source.replace("MASK 1 ", "").replace("MASK 2 ", "")).unwrap();
    assert_eq!(
        lef::parse(&lef::write(&uncolored).unwrap()).unwrap(),
        uncolored
    );
    for removed in ["MASK 1 ", "MASK 2 "] {
        assert_offending_span(&source.replace(removed, ""), "Cut ; POLYGON");
    }
    assert_offending_span(&FIXTURE.replace("MASK 2 ", ""), "Hole ;\n    RECT MASK 1");
}

#[test]
fn point_parentheses_do_not_split_names() {
    let source = format!(
        "LAYER Metal;(2) TYPE MASTERSLICE ; END Metal;(2) {VIA_LAYERS}
         VIA via(1) LAYER Metal;(2) ; RECT(0 0)(1 1); LAYER Cut ; RECT 0 0 1 1 ;
         LAYER Top ; RECT 0 0 1 1 ; END via(1) END LIBRARY"
    );
    let tech = lef::parse(&source).unwrap();
    assert_eq!(tech.vias[0].name, "via(1)");
    assert_eq!(tech.vias[0].layers[0].name, "Metal;(2)");
    assert_eq!(lef::parse(&lef::write(&tech).unwrap()).unwrap(), tech);
}

fn mask(mask: u32) -> Option<NonZeroU32> {
    Some(NonZeroU32::new(mask).unwrap())
}

#[test]
fn via_writer_rejects_what_it_cannot_emit() {
    let mut tech = lef::parse(FIXTURE).unwrap();
    let write_error = |tech: &Technology| lef::write(tech).unwrap_err();
    tech.vias[0].name = "bad name".into();
    assert_eq!(
        write_error(&tech),
        WriteError::InvalidName("bad name".into())
    );
    tech.vias[0].name = "Stitch".into();
    tech.vias[0].layers[0].name = ";".into();
    assert_eq!(write_error(&tech), WriteError::InvalidName(";".into()));
    tech.vias[0].layers[0].name = "Wire_A".into();
    tech.vias[0].resistance = Some(Ohms(f64::NAN));
    assert_eq!(write_error(&tech), WriteError::NonFiniteResistance);
    tech.vias[0].resistance = None;
    for name in ["DEFAULT", "default", "dEfAuLt"] {
        tech.via_rules[0].name = name.into();
        assert_eq!(write_error(&tech), WriteError::InvalidName(name.into()));
    }
    tech.via_rules[0].name = "Wire_A_Wire_B".into();
    tech.via_rules[0].cut.resistance = Some(Ohms(f64::INFINITY));
    assert_eq!(write_error(&tech), WriteError::NonFiniteResistance);
    tech.via_rules[0].cut.resistance = None;
    assert_eq!(lef::parse(&lef::write(&tech).unwrap()).unwrap(), tech);
}

#[test]
fn via_writer_rejects_malformed_geometry() {
    let tech = lef::parse(FIXTURE).unwrap();
    let check = |mutate: fn(&mut lef::Via)| {
        let mut invalid = tech.clone();
        mutate(&mut invalid.vias[0]);
        assert!(matches!(
            lef::write(&invalid),
            Err(WriteError::InvalidViaGeometry { via, .. }) if via == "Stitch"
        ));
    };
    check(|via| via.layers.clear());
    check(|via| via.layers[0].shapes.clear());
    check(|via| {
        via.layers[0].shapes[0] = ViaShape::Polygon {
            mask: None,
            points: vec![(0, 0), (1, 1)],
        };
    });
    check(|via| {
        via.layers.pop();
    });
    check(|via| {
        let ViaShape::Rect { mask, .. } = &mut via.layers[1].shapes[1] else {
            panic!("expected cut rectangle");
        };
        *mask = None;
    });
}

#[test]
fn signed_dbu_limits_round_trip_exactly() {
    let scale = DbuScale::new(2000).unwrap();
    for (decimal, dbu) in [
        ("-4611686018427387.904", i64::MIN),
        ("4611686018427387.9035", i64::MAX),
        ("+.0005000000000000000000000000000000000000000", 1),
        ("-1.50e-3", -3),
        ("-0", 0),
    ] {
        assert_eq!(scale.parse_microns(decimal).unwrap(), dbu);
        assert_eq!(
            scale
                .parse_microns(&scale.format_microns(dbu).unwrap())
                .unwrap(),
            dbu
        );
    }
    for invalid in [
        "4611686018427387.904",
        "-4611686018427387.9045",
        ".00025",
        ".",
        "--1",
        "NaN",
    ] {
        assert!(scale.parse_microns(invalid).is_err(), "{invalid}");
    }
    assert!(DbuScale::new(0).is_err());
    assert!(DbuScale::new(-1).is_err());
    let thirds = DbuScale::new(3).unwrap();
    assert!(thirds.format_microns(1).is_err());
    assert_eq!(thirds.format_microns(3).unwrap(), "1");
}

fn assert_offending_span(source: &str, offending: &str) {
    let error = lef::parse(source).unwrap_err();
    let start = if offending.is_empty() {
        source.len()
    } else {
        source.find(offending).unwrap()
    };
    let token = offending.split_whitespace().next().unwrap_or("");
    assert_eq!(
        error.span.start..error.span.end,
        start..start + token.len(),
        "{source}: {error}"
    );
}

#[test]
fn diagnostics_locate_the_offending_token_or_eof() {
    for (source, offending) in [
        ("UNITS DATABASE MICRONS 0 ; END UNITS", "0"),
        ("UNITS DATABASE MICRONS 150 ; END UNITS", "150"),
        ("UNITS DATABASE MICRONS 3.5 ; END UNITS", "3.5"),
        ("UNITS DATABASE MICRONS -200 ; END UNITS", "-200"),
        ("MANUFACTURINGGRID 0.001 ;", "0.001"),
        (
            "MANUFACTURINGGRID 92233720368547758.08 ;",
            "92233720368547758.08",
        ),
        ("MANUFACTURINGGRID 1..2 ;", "1..2"),
        ("SITE Row CLASS CORE ; SIZE 1 BY 2 ; END row", "row"),
        ("LAYER L TYPE ROUTING ; PITCH 1 2 3 ; END L", "3"),
        ("LAYER L TYPE CUT ; ENCLOSURE ABOVE 1 ; END L", "; END"),
        ("LAYER L TYPE OVERLAP ; WIDTH 2 ; END L", "WIDTH"),
        ("LAYER L TYPE ROUTING ; END L", "END"),
        ("LAYER L TYPE ; END L", ";"),
        (
            "LAYER L TYPE CUT ; SPACING 1 PARALLELOVERLAP SAMENET ; END L",
            "SAMENET",
        ),
        (
            "LAYER L TYPE CUT ; SPACING 1 OVERLAPPING ; END L",
            "OVERLAPPING",
        ),
        (
            "SITE R CLASS CORE ; SIZE 1 BY 2 ; SIZE 3 BY 4 ; END R",
            "SIZE 3",
        ),
        ("# μ\nMANUFACTURINGGRID λ ;", "λ"),
        ("END LIBRARY trailing", "trailing"),
        ("SITE R CLASS CORE ; SIZE 1 BY", ""),
        ("LAYER L TYPE OVERLAP ; END L", ""),
    ] {
        assert_offending_span(source, offending);
    }
}

#[test]
fn via_diagnostics_locate_the_offending_token_or_eof() {
    let via = format!(
        "{VIA_LAYERS} VIA V LAYER Top ; RECT 0 0 1 1 ; LAYER Cut ; RECT 0 0 1 1 ;
                       LAYER Bottom ; RECT 0 0 1 1 ; END V"
    );
    assert_offending_span(&format!("{via} UNITS END UNITS"), "UNITS");
    for (source, offending) in [
        ("VIA", ""),
        ("VIA V DEFAULT", ""),
        ("VIA V DEFAULT END V", "END"),
        ("VIA V VIARULE R ; CUTSIZE 0.1 0.1 ; END V", "VIARULE"),
        ("VIA V TOPOLOGY M2 LAYER M RECT 0 0 1 1 ; END V", "TOPOLOGY"),
        ("VIA V RESISTANCE NaN ; LAYER M RECT 0 0 1 1 ; END V", "NaN"),
        ("VIA V RESISTANCE inf ; LAYER M RECT 0 0 1 1 ; END V", "inf"),
        ("VIA V RESISTANCE 1 ; RESISTANCE 2 ; LAYER M RECT 0 0 1 1 ; END V", "RESISTANCE 2"),
        ("VIA V LAYER M", ""),
        ("VIA V LAYER M END V", "END"),
        ("VIA V LAYER M ; RECT", ""),
        ("VIA V LAYER M ; RECT ( 0.25 0.5 0.75 ) ; END V", "0.75"),
        ("VIA V LAYER M ; RECT 0.25 ( 0.5 ) ; END V", "("),
        ("VIA V LAYER M ; RECT 0.25 0.5 0.75 ) ; END V", ")"),
        ("VIA V LAYER M ; RECT MASK 0 ( 1 1 ) ( 2 2 ) ; END V", "0"),
        ("VIA V LAYER M ; RECT MASK ( 1 1 ) ( 2 2 ) ; END V", "("),
        ("VIA V LAYER M ; POLYGON 0 0 1 1 ; END V", "; END"),
        ("VIA V LAYER M ; POLYGON 0 0 1 1 2 2 JUNK ; END V", "JUNK"),
        ("VIA V LAYER M ; RECT ( -0.00025 0 ) ( 0.25 0.5 ) ; END V", "-0.00025"),
        (
            "UNITS DATABASE MICRONS 2000 ; END UNITS VIA V LAYER M ; RECT ( 0.00025 0 ) ( 0.25 0.5 ) ; END V",
            "0.00025",
        ),
        (
            "VIA V LAYER M ; RECT ( 92233720368547758.08 0 ) ( 0.25 0.5 ) ; END V",
            "92233720368547758.08",
        ),
        ("VIA V LAYER M ; RECT 0 0 1 1 ; END Z", "Z"),
    ] {
        assert_offending_span(source, offending);
    }
}

#[test]
fn fixed_via_requires_three_distinct_layers_of_the_correct_types() {
    let source = format!(
        "{VIA_LAYERS} VIA V LAYER Top ; RECT 0 0 1 1 ;
         LAYER Cut ; RECT 0 0 1 1 ; LAYER Bottom ; RECT 0 0 1 1 ; END V END LIBRARY"
    );
    assert_offending_span(
        &source.replace("LAYER Bottom ; RECT 0 0 1 1 ;", ""),
        "END V END LIBRARY",
    );
    assert_offending_span(
        &source.replace("LAYER Bottom ;", "LAYER Top ;"),
        "END V END LIBRARY",
    );
    assert_offending_span(
        &source.replace("LAYER Bottom ;", "LAYER Unknown ;"),
        "Unknown",
    );
    assert_offending_span(
        &source.replace("TYPE MASTERSLICE", "TYPE OVERLAP"),
        "Bottom ; RECT",
    );
    assert_offending_span(
        &source.replace("TYPE MASTERSLICE", "TYPE CUT"),
        "Bottom ; RECT",
    );
}

#[test]
fn vias_and_generated_rules_validate_the_declared_layer_stack() {
    let tech = lef::parse(FIXTURE).unwrap();
    for (header, slot, name) in [
        ("Hole ;\n    RECT", 2, "Typo"),
        ("Hole ;\n    RECT", 2, "Wire_A"),
        ("Hole ;\n    RECT", 2, "BaseHole"),
        ("Wire_B ;\n    ENCLOSURE 0.0085", 1, "Wire_A"),
        ("Wire_B ;\n    ENCLOSURE", 1, "KeepOut"),
        ("Wire_A ;\n    ENCLOSURE", 0, "Typo"),
    ] {
        let (_, suffix) = header.split_once(' ').unwrap();
        let offending = format!("{name} {suffix}");
        assert_offending_span(&FIXTURE.replacen(header, &offending, 1), &offending);

        let mut invalid = tech.clone();
        let rule = &mut invalid.via_rules[0];
        if slot == 2 {
            rule.cut.name = name.into();
        } else {
            rule.routing[slot].name = name.into();
        }
        assert!(matches!(
            lef::write(&invalid),
            Err(WriteError::InvalidViaRuleLayer { rule, layer, .. })
                if rule == "Wire_A_Wire_B" && layer == name
        ));
    }

    assert_offending_span(
        &FIXTURE.replace(
            "LAYER Hole ;\n    RECT MASK",
            "LAYER BaseHole ;\n    RECT MASK",
        ),
        "BaseHole ;\n    RECT MASK",
    );
    let mut invalid = tech;
    invalid.vias[0].layers[1].name = "BaseHole".into();
    assert!(matches!(
        lef::write(&invalid),
        Err(WriteError::InvalidViaGeometry { via, layer: Some(layer), .. })
            if via == "Stitch" && layer == "BaseHole"
    ));
}

#[test]
fn generated_via_defaults_are_unique_per_layer_combination() {
    let second = "VIARULE Second GENERATE DEFAULT
                  LAYER Wire_B ; ENCLOSURE 0.01 0.01 ;
                  LAYER Wire_A ; ENCLOSURE 0.01 0.01 ;
                  LAYER Hole ; RECT 0 0 0.02 0.02 ; SPACING 0.04 BY 0.04 ;
                  END Second";
    let with_second = |rule: &str| FIXTURE.replace("VIA Stitch", &format!("{rule}\nVIA Stitch"));
    let duplicate = with_second(second);
    let error = lef::parse(&duplicate).unwrap_err();
    let start = duplicate.find(second).unwrap() + second.find("DEFAULT").unwrap();
    assert_eq!(error.span.start..error.span.end, start..start + 7);
    assert!(error.message.contains("duplicate DEFAULT"));

    let mut mixed = lef::parse(&with_second(&second.replace(" DEFAULT", ""))).unwrap();
    assert_eq!(lef::parse(&lef::write(&mixed).unwrap()).unwrap(), mixed);
    mixed.via_rules[1].default = true;
    assert_eq!(
        lef::write(&mixed).unwrap_err(),
        WriteError::DuplicateDefaultViaRule("Second".into())
    );

    let other_stack = second
        .replace("LAYER Wire_B", "LAYER Base")
        .replace("LAYER Hole", "LAYER BaseHole");
    let two_defaults = lef::parse(&with_second(&other_stack)).unwrap();
    assert!(two_defaults.via_rules.iter().all(|rule| rule.default));
    assert_eq!(
        lef::parse(&lef::write(&two_defaults).unwrap()).unwrap(),
        two_defaults
    );
}

#[test]
fn duplicate_via_and_rule_names_locate_the_repeated_declaration() {
    let via = "VIA V DEFAULT LAYER Top ; RECT 0 0 1 1 ; LAYER Cut ; RECT 0 0 1 1 ;
               LAYER Bottom ; RECT 0 0 1 1 ; END V";
    let rule = "VIARULE R GENERATE DEFAULT LAYER Top ; ENCLOSURE 0.1 0.1 ;
                LAYER Bottom ; ENCLOSURE 0.1 0.1 ;
                LAYER Cut ; RECT 0 0 1 1 ; SPACING 2 BY 2 ; END R";
    for (original, conflicting, declaration, name) in [
        (
            via,
            via.replace(" DEFAULT", "")
                .replace("RECT 0 0 1 1", "RECT 0 0 2 2"),
            "VIA V",
            "V",
        ),
        (
            rule,
            rule.replace(" DEFAULT", "")
                .replace("SPACING 2 BY 2", "SPACING 4 BY 4"),
            "VIARULE R",
            "R",
        ),
    ] {
        for repeated in [original, conflicting.as_str()] {
            let source = format!("{VIA_LAYERS} {original} {repeated} END LIBRARY");
            let start = source.rfind(declaration).unwrap() + declaration.len() - name.len();
            let error = lef::parse(&source).unwrap_err();
            assert_eq!(error.span.start..error.span.end, start..start + name.len());
            assert_eq!(error.message, format!("duplicate {declaration}"));
        }
    }
}

#[test]
fn writer_rejects_duplicate_via_and_rule_names() {
    let tech = lef::parse(FIXTURE).unwrap();
    let mut invalid = tech.clone();
    let mut via = tech.vias[0].clone();
    via.default = false;
    via.layers[0].shapes[0] = ViaShape::Rect {
        mask: None,
        corners: [(-61, -29), (180, 180)],
    };
    invalid.vias.push(via);
    assert_eq!(
        lef::write(&invalid).unwrap_err(),
        WriteError::DuplicateViaName("Stitch".into())
    );
    *invalid.vias.last_mut().unwrap() = tech.vias[0].clone();
    assert_eq!(
        lef::write(&invalid).unwrap_err(),
        WriteError::DuplicateViaName("Stitch".into())
    );

    let mut invalid = tech.clone();
    let mut rule = tech.via_rules[0].clone();
    rule.default = false;
    rule.cut.spacing = (400, 400);
    invalid.via_rules.push(rule);
    assert_eq!(
        lef::write(&invalid).unwrap_err(),
        WriteError::DuplicateViaRuleName("Wire_A_Wire_B".into())
    );
    *invalid.via_rules.last_mut().unwrap() = tech.via_rules[0].clone();
    assert_eq!(
        lef::write(&invalid).unwrap_err(),
        WriteError::DuplicateViaRuleName("Wire_A_Wire_B".into())
    );
}

#[test]
fn via_and_rule_names_are_case_sensitive_and_independent() {
    let via = "VIA Shared LAYER Top ; RECT 0 0 1 1 ; LAYER Cut ; RECT 0 0 1 1 ;
               LAYER Bottom ; RECT 0 0 1 1 ; END Shared";
    let rule = "VIARULE Shared GENERATE LAYER Top ; ENCLOSURE 0.1 0.1 ;
                LAYER Bottom ; ENCLOSURE 0.1 0.1 ;
                LAYER Cut ; RECT 0 0 1 1 ; SPACING 2 BY 2 ; END Shared";
    let alternate_via = via.replace("Shared", "shared");
    let alternate_rule = rule.replace("Shared", "shared");
    let source = format!("{VIA_LAYERS} {rule} {alternate_rule} {via} {alternate_via} END LIBRARY");
    let tech = lef::parse(&source).unwrap();
    assert_eq!(tech.vias.len(), 2);
    assert_eq!(tech.via_rules.len(), 2);
    assert_eq!(lef::parse(&lef::write(&tech).unwrap()).unwrap(), tech);
}

#[test]
fn fixed_via_polygons_validate_every_edge_in_exact_dbus() {
    let invalid = FIXTURE.replace("( -0.019 0.019 )", "( -0.018 0.019 )");
    assert_offending_span(&invalid, "POLYGON");

    let mut tech = lef::parse(FIXTURE).unwrap();
    let ViaShape::Polygon { points, .. } = &mut tech.vias[0].layers[2].shapes[0] else {
        panic!("expected via polygon");
    };
    points[4].0 += 2;
    let check_invalid_edge = |tech: &Technology| {
        assert!(matches!(
            lef::write(tech),
            Err(WriteError::InvalidViaGeometry { via, layer: Some(layer), reason })
                if via == "Stitch" && layer == "Wire_B" && reason.contains("45 degrees")
        ));
    };
    check_invalid_edge(&tech);

    let ViaShape::Polygon { points, .. } = &mut tech.vias[0].layers[2].shapes[0] else {
        panic!("expected via polygon");
    };
    *points = vec![
        (i64::MIN, i64::MIN),
        (i64::MAX, i64::MIN),
        (i64::MAX, i64::MAX),
    ];
    assert_eq!(lef::parse(&lef::write(&tech).unwrap()).unwrap(), tech);
    let ViaShape::Polygon { points, .. } = &mut tech.vias[0].layers[2].shapes[0] else {
        panic!("expected via polygon");
    };
    points[2].1 -= 1;
    check_invalid_edge(&tech);
}

#[test]
fn missing_via_terminators_locate_the_offending_token_or_eof() {
    for (prefix, next) in [
        ("VIA V RESISTANCE 1", "LAYER"),
        ("VIA V LAYER Top", "RECT"),
        ("VIA V LAYER Top ; RECT 0 0 1 1", "LAYER Cut"),
        ("VIA V LAYER Top ; POLYGON 0 0 1 0 1 1", "END V"),
        ("VIARULE R GENERATE LAYER Top", "ENCLOSURE"),
        (
            "VIARULE R GENERATE LAYER Top ; ENCLOSURE 0.1 0.1 ; LAYER Bottom",
            "ENCLOSURE 0.2",
        ),
        (
            "VIARULE R GENERATE LAYER Top ; ENCLOSURE 0.1 0.1 ; \
             LAYER Bottom ; ENCLOSURE 0.2 0.2 ; LAYER Cut",
            "SPACING",
        ),
    ] {
        let partial = format!("{VIA_LAYERS} {prefix}");
        let error = lef::parse(&partial).unwrap_err();
        assert_eq!(&partial[error.span.start..error.span.end], "");
        assert_eq!(error.span.start, partial.len());
        assert_eq!(error.message, "expected ;");
        let source = format!("{partial} {next}");
        let error = lef::parse(&source).unwrap_err();
        let keyword = next.split_whitespace().next().unwrap();
        assert_eq!(error.span.start, partial.len() + 1);
        assert_eq!(&source[error.span.start..error.span.end], keyword);
        assert_eq!(error.message, "expected ;");
    }
}

#[test]
fn via_rule_diagnostics_locate_the_offending_token_or_eof() {
    for (source, offending) in [
        (
            "VIARULE R LAYER Top ; DIRECTION HORIZONTAL ; END R",
            "LAYER",
        ),
        ("VIARULE DEFAULT GENERATE LAYER Top ;", "DEFAULT"),
        ("VIARULE R GENERATE", ""),
        (
            "VIARULE R GENERATE LAYER Top ; ENCLOSURE 0.1 0.3 ; END R",
            "END",
        ),
        (
            "VIARULE R GENERATE LAYER Top ; ENCLOSURE 0.1 0.3 ; LAYER Cut ; RECT 0 0 1 1 ; END R",
            "RECT",
        ),
        (
            "VIARULE R GENERATE LAYER Top ; ENCLOSURE 0.1 0.3 WIDTH",
            "WIDTH",
        ),
        (
            "VIARULE R GENERATE LAYER Top ; ENCLOSURE 0.1 0.3 ; WIDTH 0.05 0.2",
            "0.2",
        ),
        (
            "VIARULE R GENERATE LAYER Top ; ENCLOSURE 0.1 0.3 ; WIDTH 0.05 TO",
            "",
        ),
        (
            "VIARULE R GENERATE LAYER Top ; ENCLOSURE 0.0015 0.3 ;",
            "0.0015",
        ),
        (
            "VIARULE R GENERATE LAYER Top ; ENCLOSURE 0.1 0.3 ; WIDTH 0.0015 TO 0.4 ;",
            "0.0015",
        ),
        ("VIARULE R GENERATE LAYER Top", ""),
    ] {
        assert_offending_span(source, offending);
    }
    let head = "VIARULE R GENERATE LAYER Top ; ENCLOSURE 0.1 0.3 ; LAYER Bottom ; \
                ENCLOSURE 0.1 0.3 ; ";
    for (tail, offending) in [
        ("LAYER Cut ; RECT 0 0 1 1 ; END R", "END R"),
        ("LAYER Cut ; RECT 0 0 1 1 ; SPACING 0.2 BY TO ; END R", "TO"),
        ("LAYER Cut ; RECT 0 0 1 1 ; SPACING 0.2 0.4 ; END R", "0.4"),
        (
            "LAYER Cut ; RECT 0 0 1 1 ; SPACING 0.0015 BY 0.2 ; END R",
            "0.0015",
        ),
        (
            "LAYER Cut ; RECT 0 0 1 1 ; SPACING 0.2 BY 0.2 ; RESISTANCE NaN ; END R",
            "NaN",
        ),
        (
            "LAYER Cut ; RECT 0 0 1 1 ; SPACING 0.2 BY 0.2 ; RESISTANCE 1 ; RESISTANCE 2 ; END R",
            "RESISTANCE 2",
        ),
        (
            "LAYER Cut ; RECT 0 0 1 1 ; SPACING 0.2 BY 0.2 ; END R UNITS END UNITS",
            "UNITS",
        ),
    ] {
        assert_offending_span(&format!("{VIA_LAYERS} {head}{tail}"), offending);
    }
    let valid = format!(
        "{VIA_LAYERS} {head}LAYER Cut ; RECT 0 0 1 1 ; SPACING 0.2 BY 0.2 ; END R END LIBRARY"
    );
    assert!(lef::parse(&valid).is_ok());
    assert_offending_span(
        &valid.replace("END R END LIBRARY", "END Z END LIBRARY"),
        "Z",
    );
}

#[test]
fn default_scale_and_optional_fields() {
    let source =
        "LAYER metal#1 TYPE ROUTING ; DIRECTION DIAG135 ; PITCH .25 ; WIDTH .1 ; END metal#1
                  SITE U CLASS CORE ; SIZE 1 BY 2 ; END U
                  END LIBRARY";
    let tech = lef::parse(source).unwrap();
    assert_eq!(tech.scale.dbu_per_micron(), 100);
    assert!(tech.sites[0].symmetry.is_empty());
    let LayerKind::Routing(wire) = &tech.layers[0].kind else {
        panic!("expected wire")
    };
    assert_eq!(wire.offset, None);
    assert_eq!(wire.direction, Direction::Diag135);
    assert_eq!(lef::parse(&lef::write(&tech).unwrap()).unwrap(), tech);
}

#[test]
fn every_lef_scale_preserves_dbu_extrema() {
    for factor in [100, 200, 400, 800, 1000, 2000, 4000, 8000, 10000, 20000] {
        let source = format!("UNITS DATABASE MICRONS {factor} ; END UNITS END LIBRARY");
        let tech = lef::parse(&source).unwrap();
        assert_eq!(tech.scale.dbu_per_micron(), factor);
        for value in [i64::MIN, -1, 0, 1, i64::MAX] {
            let text = tech.scale.format_microns(value).unwrap();
            assert_eq!(tech.scale.parse_microns(&text).unwrap(), value);
        }
    }
    let binary_scale = DbuScale::new(1 << 62).unwrap();
    let smallest_step = binary_scale.format_microns(1).unwrap();
    assert_eq!(smallest_step.len(), 64);
    assert_eq!(binary_scale.parse_microns(&smallest_step).unwrap(), 1);
}

#[test]
fn missing_end_library_is_rejected_at_end_of_input() {
    let cut = FIXTURE.find("LAYER Hole").unwrap();
    let without_terminator = FIXTURE.replace("END LIBRARY", "");
    for source in [&FIXTURE[..cut], without_terminator.as_str(), ""] {
        let error = lef::parse(source).unwrap_err();
        assert_eq!(error.message, "expected END LIBRARY", "{source:?}");
        assert_eq!(error.span.start..error.span.end, source.len()..source.len());
    }
}

#[test]
fn every_truncated_fixture_prefix_is_rejected_or_complete() {
    let complete = lef::parse(FIXTURE).unwrap();
    for (end, _) in FIXTURE.char_indices() {
        let prefix = &FIXTURE[..end];
        if let Ok(tech) = lef::parse(prefix) {
            assert_eq!(tech, complete);
        }
    }
}

#[test]
fn duplicate_layer_and_site_names_locate_the_repeated_declaration() {
    for (source, repeated, message) in [
        (
            "LAYER M TYPE OVERLAP ; END M LAYER M TYPE OVERLAP ; END M END LIBRARY",
            "LAYER M",
            "duplicate LAYER M",
        ),
        (
            "SITE S CLASS CORE ; SIZE 1 BY 2 ; END S \
             SITE S CLASS CORE ; SIZE 1 BY 2 ; END S END LIBRARY",
            "SITE S",
            "duplicate SITE S",
        ),
        (
            "LAYER A TYPE OVERLAP ; END A LAYER B TYPE OVERLAP ; END B \
             LAYER A TYPE OVERLAP ; END A END LIBRARY",
            "LAYER A",
            "duplicate LAYER A",
        ),
    ] {
        let error = lef::parse(source).unwrap_err();
        assert_eq!(error.message, message, "{source}");
        let name = repeated.split_whitespace().nth(1).unwrap();
        let start = source.rfind(repeated).unwrap() + repeated.len() - name.len();
        assert_eq!(&source[error.span.start..error.span.end], name, "{source}");
        assert_eq!(error.span.start, start, "{source}");
    }
}

#[test]
fn writer_rejects_duplicate_site_names() {
    let mut tech = lef::parse(FIXTURE).unwrap();
    let mut repeated = tech.sites[0].clone();
    repeated.size = (2, 1);
    tech.sites.push(repeated);
    assert_eq!(
        lef::write(&tech),
        Err(WriteError::DuplicateSite("UnitRow".into()))
    );
}

#[test]
fn writer_rejects_duplicate_layer_names() {
    let mut tech = lef::parse(FIXTURE).unwrap();
    tech.layers.push(tech.layers[0].clone());
    assert_eq!(
        lef::write(&tech),
        Err(WriteError::DuplicateLayer("Base".into()))
    );
}

#[test]
fn layer_and_site_names_are_case_sensitive_and_independent() {
    let source = "LAYER S TYPE OVERLAP ; END S \
                  LAYER s TYPE OVERLAP ; END s \
                  SITE S CLASS CORE ; SIZE 1 BY 2 ; END S \
                  SITE s CLASS CORE ; SIZE 1 BY 2 ; END s \
                  END LIBRARY";
    let tech = lef::parse(source).unwrap();
    let layers: Vec<_> = tech.layers.iter().map(|l| l.name.as_str()).collect();
    let sites: Vec<_> = tech.sites.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(layers, ["S", "s"]);
    assert_eq!(sites, ["S", "s"]);
    assert_eq!(lef::parse(&lef::write(&tech).unwrap()).unwrap(), tech);
}

#[test]
fn truncated_fixture_spans_always_slice_the_input() {
    for (end, _) in FIXTURE.char_indices() {
        let prefix = &FIXTURE[..end];
        if let Err(error) = lef::parse(prefix) {
            assert!(
                prefix.get(error.span.start..error.span.end).is_some(),
                "{error}"
            );
        }
    }
}

/// A library of one routing layer with `statement` in it.
fn with_area(units: &str, statement: &str) -> String {
    format!(
        "{units}LAYER M1 TYPE ROUTING ; DIRECTION VERTICAL ; PITCH 1 ; WIDTH 1 ; {statement} END M1
         END LIBRARY"
    )
}

fn min_area(technology: &ariadne_pnr::lef::Technology) -> Option<i64> {
    match &technology.layers[0].kind {
        ariadne_pnr::lef::LayerKind::Routing(routing) => routing.min_area,
        other => panic!("not a routing layer: {other:?}"),
    }
}

#[test]
fn a_routing_area_is_held_exactly_in_square_database_units_and_written_back() {
    let units = "UNITS DATABASE MICRONS 1000 ; END UNITS\n";
    for (value, square) in [
        ("0.144", 144_000),
        ("4", 4_000_000),
        ("0.000001", 1),
        ("0", 0),
    ] {
        let read = ariadne_pnr::lef::parse(&with_area(units, &format!("AREA {value} ;"))).unwrap();
        assert_eq!(min_area(&read), Some(square), "{value}");
        assert!(read.omitted.is_empty());
        let text = ariadne_pnr::lef::write(&read).unwrap();
        assert!(text.contains(&format!("\n  AREA {value} ;\n")), "{text}");
        assert_eq!(ariadne_pnr::lef::parse(&text).unwrap(), read);
    }
    let without = ariadne_pnr::lef::parse(&with_area(units, "")).unwrap();
    assert_eq!(min_area(&without), None);
}

#[test]
fn a_routing_area_that_is_not_an_exact_count_of_square_units_is_refused_at_its_value() {
    let units = "UNITS DATABASE MICRONS 1000 ; END UNITS\n";
    // Negative, not a number, finer than a square unit, and past `i64`.
    for value in ["-0.1", "wide", "0.0000001", "1e14"] {
        let source = with_area(units, &format!("AREA {value} ;"));
        let error = ariadne_pnr::lef::parse(&source).unwrap_err();
        assert_eq!(&source[error.span.start..error.span.end], value, "{error}");
    }
    let twice = with_area(units, "AREA 1 ; AREA 2 ;");
    assert!(ariadne_pnr::lef::parse(&twice)
        .unwrap_err()
        .message
        .contains("duplicate"));
}
