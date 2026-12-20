use ariadne_pnr::geometry::DbuScale;
use ariadne_pnr::lef::{
    self, AxisValues, Direction, EnclosureCondition, LayerKind, Side, Symmetry,
};

const FIXTURE: &str = include_str!("fixtures/technology.lef");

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
        ["Base", "Wire_A", "Hole", "KeepOut", "Wire_B"]
    );
    assert_eq!(tech.layers[0].kind, LayerKind::Masterslice);
    assert_eq!(tech.layers[3].kind, LayerKind::Overlap);
    let LayerKind::Routing(wire) = &tech.layers[1].kind else {
        panic!("expected wire")
    };
    assert_eq!(wire.direction, Direction::Horizontal);
    assert_eq!(wire.pitch, AxisValues::Two(303, 368));
    assert_eq!(wire.offset, Some(AxisValues::Two(-15, 26)));
    assert_eq!(wire.width, 108);
    assert_eq!(wire.spacing, [126]);
    let LayerKind::Routing(wire) = &tech.layers[4].kind else {
        panic!("expected wire")
    };
    assert_eq!(wire.pitch, AxisValues::One(400));
    assert_eq!(wire.offset, Some(AxisValues::One(38)));
    let LayerKind::Cut(cut) = &tech.layers[2].kind else {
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
    let emitted = lef::write(&tech).unwrap();
    assert_eq!(lef::parse(&emitted).unwrap(), tech);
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
            "LAYER L TYPE CUT ; SPACING 1 PARALLELOVERLAP ; END L",
            "PARALLELOVERLAP",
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
