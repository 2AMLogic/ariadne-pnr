use ariadne_pnr::def::{self, Axis, Orientation, Placement, Position, WriteError};
use ariadne_pnr::geometry::Dbu;

const FIXTURE: &str = include_str!("fixtures/floorplan.def");
const HEADER: &str = "DESIGN d ; UNITS DISTANCE MICRONS 1000 ; ";

const ORIENTATIONS: [Orientation; 8] = [
    Orientation::N,
    Orientation::S,
    Orientation::E,
    Orientation::W,
    Orientation::FN,
    Orientation::FS,
    Orientation::FE,
    Orientation::FW,
];
const LOCATIONS: [(Dbu, Dbu); 8] = [
    (-5900, -2480),
    (-4900, -2480),
    (-2950, 0),
    (-1475, 0),
    (0, 0),
    (1475, 0),
    (2950, 0),
    (4425, 0),
];

#[test]
fn floorplan_round_trip() {
    let design = def::parse(FIXTURE).unwrap();
    assert_eq!(design.scale.dbu_per_micron(), 2000);
    assert_eq!(design.divider_char, '/');
    assert_eq!(design.busbit_chars, ('[', ']'));
    assert_eq!(design.name, "AriadneFloorplan");
    assert_eq!(
        design.die_area.as_ref().unwrap().points,
        [(-5900, -4960), (5900, 4960)]
    );

    assert_eq!(design.rows.len(), 4);
    let row = &design.rows[0];
    assert_eq!(
        (row.name.as_str(), row.site.as_str()),
        ("ROW_core_0", "UnitRow")
    );
    assert_eq!(row.origin, (-5900, -2480));
    assert_eq!(row.orientation, Orientation::N);
    assert_eq!(row.count, Some((40, 1)));
    assert_eq!(row.step, Some((295, Some(0))));
    assert_eq!(design.rows[1].step, Some((295, None)));
    assert_eq!(design.rows[1].orientation, Orientation::FS);
    let row = &design.rows[2];
    assert_eq!(row.origin, (-5900, -4960));
    assert_eq!(row.orientation, Orientation::W);
    assert_eq!(row.step, Some((0, Some(2480))));
    let row = &design.rows[3];
    assert_eq!(row.orientation, Orientation::FW);
    assert_eq!(row.count, Some((2, 1)));
    assert_eq!(row.step, None);

    assert_eq!(design.tracks.len(), 2);
    let tracks = &design.tracks[0];
    assert_eq!(
        (tracks.axis, tracks.start, tracks.count, tracks.step),
        (Axis::Y, -2400, 17, 300)
    );
    assert_eq!(tracks.layers, ["Wire_A"]);
    let tracks = &design.tracks[1];
    assert_eq!(
        (tracks.axis, tracks.start, tracks.count, tracks.step),
        (Axis::X, -5700, 20, 600)
    );
    assert_eq!(tracks.layers, ["Wire_B", "Wire_C"]);

    assert_eq!(design.components.len(), 10);
    for (i, component) in design.components.iter().take(8).enumerate() {
        let position = match (i, component.placement) {
            (1 | 4 | 7, Placement::Fixed(position)) => position,
            (_, Placement::Placed(position)) => position,
            _ => panic!("unexpected placement for {}", component.name),
        };
        assert_eq!(position.orientation, ORIENTATIONS[i], "{}", component.name);
        assert_eq!(position.location, LOCATIONS[i], "{}", component.name);
    }
    assert_eq!(design.components[0].model, "InvX1");
    assert_eq!(design.components[7].name, "u_nand3");
    assert_eq!(design.components[8].placement, Placement::Unplaced);
    assert_eq!(design.components[9].placement, Placement::Unplaced);
    assert_eq!(design.components[9].name, "u_buf2");

    let emitted = def::write(&design).unwrap();
    assert_eq!(def::parse(&emitted).unwrap(), design);
}

#[test]
fn placement_statuses_and_separators() {
    let source = format!(
        "{HEADER}COMPONENTS 4 ; \
         - a M COVER ( 1 2 ) N ; \
         - b M + PLACED ( 3 4 ) S ; \
         - c M UNPLACED ; \
         - d M ; \
         END COMPONENTS END DESIGN"
    );
    let design = def::parse(&source).unwrap();
    let placements: Vec<Placement> = design.components.iter().map(|c| c.placement).collect();
    assert_eq!(
        placements,
        [
            Placement::Cover(Position {
                location: (1, 2),
                orientation: Orientation::N
            }),
            Placement::Placed(Position {
                location: (3, 4),
                orientation: Orientation::S
            }),
            Placement::Unplaced,
            Placement::Unplaced
        ]
    );
    let emitted = def::write(&design).unwrap();
    assert!(!emitted.contains("UNPLACED"));
    assert_eq!(def::parse(&emitted).unwrap(), design);
}

#[test]
fn optional_records_and_punctuation() {
    let source = "DESIGN d ;\r\nUNITS DISTANCE MICRONS 1000 ;\r\n# a rectilinear die and an empty section\r\n\
                  DIEAREA (0 0)(10 0)(10 10)(5 10)(5 20)(0 20) ;\r\nCOMPONENTS 0 ;\r\n\
                  END COMPONENTS\r\nEND DESIGN";
    let design = def::parse(source).unwrap();
    assert_eq!(design.divider_char, '/');
    assert_eq!(design.busbit_chars, ('[', ']'));
    assert_eq!(
        design.die_area.as_ref().unwrap().points,
        [(0, 0), (10, 0), (10, 10), (5, 10), (5, 20), (0, 20)]
    );
    assert!(design.rows.is_empty() && design.tracks.is_empty());
    assert!(design.components.is_empty());
    assert_eq!(
        def::write(&design).unwrap(),
        "VERSION 5.8 ;\nDIVIDERCHAR \"/\" ;\nBUSBITCHARS \"[]\" ;\nDESIGN d ;\n\
         UNITS DISTANCE MICRONS 1000 ;\nDIEAREA ( 0 0 ) ( 10 0 ) ( 10 10 ) ( 5 10 ) ( 5 20 ) \
         ( 0 20 ) ;\nEND DESIGN\n"
    );
    assert_eq!(def::parse(&def::write(&design).unwrap()).unwrap(), design);

    let source = format!(
        "{HEADER}COMPONENTS 2 ; - data[3] inv#1 PLACED ( 1 2 ) N ; - a/b c\\d PLACED ( 3 4 ) FS ; \
         END COMPONENTS END DESIGN"
    );
    let design = def::parse(&source).unwrap();
    assert_eq!(
        (
            design.components[0].name.as_str(),
            design.components[0].model.as_str()
        ),
        ("data[3]", "inv#1")
    );
    assert_eq!(
        (
            design.components[1].name.as_str(),
            design.components[1].model.as_str()
        ),
        ("a/b", "c\\d")
    );
    assert_eq!(def::parse(&def::write(&design).unwrap()).unwrap(), design);

    let versioned = format!("VERSION 5.8 ; DIVIDERCHAR \".\" ; {HEADER}END DESIGN");
    let design = def::parse(&versioned).unwrap();
    assert_eq!(design.divider_char, '.');
    assert_eq!(design.busbit_chars, ('[', ']'));
    assert_eq!(def::parse(&def::write(&design).unwrap()).unwrap(), design);
}

#[test]
fn signed_dbu_extrema_round_trip_exactly() {
    let (min, max) = (i64::MIN, i64::MAX);
    let source = format!(
        "{HEADER}DIEAREA ( {min} {max} ) ( 0 -1 ) ( {max} 0 ) ; \
         ROW r s {min} {max} N DO {max} BY 1 STEP {min} ; \
         TRACKS Y {min} DO {max} STEP {max} LAYER m ; \
         COMPONENTS 3 ; \
         - a M PLACED ( {min} {max} ) N ; \
         - b M FIXED ( {min} {min} ) S ; \
         - c M COVER ( {max} {max} ) FW ; \
         END COMPONENTS END DESIGN"
    );
    let design = def::parse(&source).unwrap();
    assert_eq!(
        design.die_area.as_ref().unwrap().points,
        [(min, max), (0, -1), (max, 0)]
    );
    assert_eq!(design.rows[0].origin, (min, max));
    assert_eq!(design.rows[0].count, Some((max, 1)));
    assert_eq!(design.rows[0].step, Some((min, None)));
    assert_eq!(
        (
            design.tracks[0].start,
            design.tracks[0].count,
            design.tracks[0].step
        ),
        (min, max, max)
    );
    let locations: Vec<(Dbu, Dbu)> = design
        .components
        .iter()
        .map(|c| match c.placement {
            Placement::Unplaced => panic!("expected a placed component"),
            Placement::Placed(p) | Placement::Fixed(p) | Placement::Cover(p) => p.location,
        })
        .collect();
    assert_eq!(locations, [(min, max), (min, min), (max, max)]);
    assert_eq!(def::parse(&def::write(&design).unwrap()).unwrap(), design);
}

#[test]
fn diagnostics_locate_the_offending_token_or_eof() {
    let cases: Vec<(String, &str)> = vec![
        ("VERSION 5.7 ;".into(), "VERSION "),
        ("VERSION 5.8 ; VERSION 5.6 ;".into(), "VERSION 5.8 ; "),
        ("UNITS DISTANCE MICRONS 0 ;".into(), "MICRONS "),
        ("UNITS DISTANCE MICRONS 1000.0 ;".into(), "MICRONS "),
        (
            "UNITS DISTANCE MICRONS 99999999999999999999 ;".into(),
            "MICRONS ",
        ),
        (
            "UNITS DISTANCE MICRONS 1000".into(),
            "UNITS DISTANCE MICRONS 1000",
        ),
        (r#"DIVIDERCHAR "ab" ;"#.into(), "DIVIDERCHAR "),
        (r#"DIVIDERCHAR "/"#.into(), "DIVIDERCHAR "),
        ("DIVIDERCHAR / ;".into(), "DIVIDERCHAR "),
        (
            r#"DIVIDERCHAR "/" ; BUSBITCHARS "[" ;"#.into(),
            "BUSBITCHARS ",
        ),
        ("DESIGN".into(), "DESIGN"),
        ("DESIGN d ; DESIGN e ;".into(), "DESIGN d ; "),
        ("DIEAREA ( 0 0 ) ( 1 1 ) ;".into(), ""),
        ("DESIGN d ; DIEAREA ( 0 0 ) ( 1 1 ) ;".into(), "DESIGN d ; "),
        (
            "UNITS DISTANCE MICRONS 1000 ; END DESIGN".into(),
            "UNITS DISTANCE MICRONS 1000 ; ",
        ),
        ("DESIGN d ; END DESIGN".into(), "DESIGN d ; "),
        (format!("{HEADER}END DESIGN extra ;"), "END DESIGN "),
        (format!("{HEADER}END DESIGN ;"), "END DESIGN "),
        (
            format!("{HEADER}PINS 1 ; END PINS END DESIGN"),
            "UNITS DISTANCE MICRONS 1000 ; ",
        ),
        (HEADER.into(), HEADER),
        (format!("{HEADER}DIEAREA ;"), "DIEAREA "),
        (format!("{HEADER}DIEAREA ( 0 0 ) ;"), "DIEAREA ( 0 0 ) "),
        (
            format!("{HEADER}DIEAREA ( 0 0 ) ( 1.5 1 ) ;"),
            "DIEAREA ( 0 0 ) ( ",
        ),
        (
            format!("{HEADER}DIEAREA ( 0 0 ) ( 9223372036854775808 1 ) ;"),
            "DIEAREA ( 0 0 ) ( ",
        ),
        (
            format!("{HEADER}DIEAREA ( 0 0 ) ( 1 1 ;"),
            "DIEAREA ( 0 0 ) ( 1 1 ",
        ),
        (
            format!("{HEADER}DIEAREA ( 0 0 ) ( 1 1 ) COREAREA ( 0 0 ) ( 1 1 ) ;"),
            "DIEAREA ( 0 0 ) ( 1 1 ) ",
        ),
        (
            format!("{HEADER}DIEAREA ( 0 0 ) ( 1 1 )"),
            "DIEAREA ( 0 0 ) ( 1 1 )",
        ),
        (
            format!("{HEADER}DIEAREA ( 0 0 ) ( λ 1 ) ;"),
            "DIEAREA ( 0 0 ) ( ",
        ),
        (format!("{HEADER}ROW ; s 0 0 N ;"), "ROW "),
        (format!("{HEADER}ROW r s 0 0 X ;"), "ROW r s 0 0 "),
        (
            format!("{HEADER}ROW r s 0 0 N DO 4 ;"),
            "ROW r s 0 0 N DO 4 ",
        ),
        (
            format!("{HEADER}ROW r s 0 0 N STEP 1 2 DO 4 BY 1 ;"),
            "ROW r s 0 0 N STEP 1 2 ",
        ),
        (
            format!("{HEADER}ROW r s 0 0 N DO 4 BY 1 ; ROW t"),
            "ROW r s 0 0 N DO 4 BY 1 ; ROW t",
        ),
        (
            format!("{HEADER}TRACKS Z 0 DO 1 STEP 1 LAYER m ;"),
            "TRACKS ",
        ),
        (
            format!("{HEADER}TRACKS X 0 DO 1 STEP 1 ;"),
            "TRACKS X 0 DO 1 STEP 1 ",
        ),
        (
            format!("{HEADER}TRACKS X 0 DO 1 STEP 1 LAYER m MASK 1 ;"),
            "TRACKS X 0 DO 1 STEP 1 LAYER m ",
        ),
        (
            format!("{HEADER}TRACKS X 0 DO 1 STEP 1 LAYER m"),
            "TRACKS X 0 DO 1 STEP 1 LAYER m",
        ),
        (format!("{HEADER}COMPONENTS x ;"), "COMPONENTS "),
        (
            format!("{HEADER}COMPONENTS 7 ; - a M PLACED ( 1 2 ) N ; END COMPONENTS"),
            "COMPONENTS ",
        ),
        (
            format!("{HEADER}COMPONENTS 1 ; a M ; END COMPONENTS"),
            "COMPONENTS 1 ; ",
        ),
        (
            format!("{HEADER}COMPONENTS 1 ; - a M PLACED ( 1 2 )"),
            "COMPONENTS 1 ; - a M PLACED ( 1 2 )",
        ),
        (
            format!("{HEADER}COMPONENTS 1 ; - a M PLACED ( 1 2 ) NORTH ;"),
            "COMPONENTS 1 ; - a M PLACED ( 1 2 ) ",
        ),
        (
            format!("{HEADER}COMPONENTS 1 ; - a M PLACED ( 1 2 N ;"),
            "COMPONENTS 1 ; - a M PLACED ( 1 2 ",
        ),
        (
            format!("{HEADER}COMPONENTS 1 ; - a M PLACED ( 1 2 ) N ; END PINS"),
            "COMPONENTS 1 ; - a M PLACED ( 1 2 ) N ; END ",
        ),
        (
            format!("{HEADER}COMPONENTS 1 ; - a M PLACED ( 1 2 ) N ;"),
            "COMPONENTS 1 ; - a M PLACED ( 1 2 ) N ;",
        ),
        (
            format!("{HEADER}COMPONENTS 1 ; - a M SOURCE NETLIST ;"),
            "COMPONENTS 1 ; - a M ",
        ),
        (
            format!("{HEADER}COMPONENTS 1 ; - a M PLACED ( 1 2 ) N"),
            "COMPONENTS 1 ; - a M PLACED ( 1 2 ) N",
        ),
        (
            format!("{HEADER}COMPONENTS 1 ; - a M PLACED ( 1.5 2 ) N ; END COMPONENTS"),
            "COMPONENTS 1 ; - a M PLACED ( ",
        ),
        (
            format!(
                "{HEADER}COMPONENTS 1 ; - a M PLACED ( 9223372036854775808 2 ) N ; END COMPONENTS"
            ),
            "COMPONENTS 1 ; - a M PLACED ( ",
        ),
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

    let overflow = def::parse(&cases.last().unwrap().0).unwrap_err();
    assert_eq!(overflow.message, "integer exceeds the signed 64-bit range");
    let non_integer = def::parse(&format!("{HEADER}DIEAREA ( 0 0 ) ( 1.5 1 ) ;")).unwrap_err();
    assert_eq!(non_integer.message, "expected a 64-bit integer");
    let scale = def::parse("UNITS DISTANCE MICRONS 0 ;").unwrap_err();
    assert_eq!(
        scale.message,
        "the number of database units per micron must be positive"
    );
    let count = def::parse(&format!(
        "{HEADER}COMPONENTS 7 ; - a M PLACED ( 1 2 ) N ; END COMPONENTS"
    ))
    .unwrap_err();
    assert_eq!(count.message, "declared 7 components, found 1");
}

#[test]
fn writer_rejects_unrepresentable_output() {
    let design = def::parse(&format!("{HEADER}END DESIGN")).unwrap();
    let mut broken = design.clone();
    broken.divider_char = '"';
    assert_eq!(
        def::write(&broken),
        Err(WriteError::InvalidDividerChar('"'))
    );
    let mut broken = design.clone();
    broken.busbit_chars = ('[', 'é');
    assert_eq!(
        def::write(&broken),
        Err(WriteError::InvalidBusBitChars('é'))
    );
    let mut broken = design;
    broken.name = "two words".into();
    assert_eq!(
        def::write(&broken),
        Err(WriteError::InvalidName("two words".into()))
    );
}

#[test]
fn truncated_fixture_spans_always_slice_the_input() {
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
