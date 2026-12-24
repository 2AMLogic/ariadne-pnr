use ariadne_pnr::def::{self, Axis, GcellGrid, Orientation, Placement, Position, WriteError};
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
    assert_eq!(design.scale.unwrap().dbu_per_micron(), 2000);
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
    assert_eq!(design.rows[1].step, Some((295, Some(0))));
    assert_eq!(design.rows[1].orientation, Orientation::FS);
    let row = &design.rows[2];
    assert_eq!(row.origin, (-5900, -4960));
    assert_eq!(row.orientation, Orientation::W);
    assert_eq!(row.step, Some((0, Some(2480))));
    let row = &design.rows[3];
    assert_eq!(row.orientation, Orientation::FW);
    assert_eq!(row.count, Some((1, 2)));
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

    assert_eq!(design.gcell_grids.len(), 2);
    assert_eq!(
        design.gcell_grids[0],
        GcellGrid {
            axis: Axis::X,
            start: -5900,
            count: 20,
            step: 590
        }
    );
    assert_eq!(
        design.gcell_grids[1],
        GcellGrid {
            axis: Axis::Y,
            start: -4960,
            count: 8,
            step: 1240
        }
    );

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
        "{HEADER}COMPONENTS 5 ; \
         - a M + COVER ( 1 2 ) N ; \
         - b M + PLACED ( 3 4 ) S ; \
         - c M + UNPLACED ; \
         - d M ; \
         - e M + FIXED ( 5 6 ) FE ; \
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
            Placement::Unplaced,
            Placement::Fixed(Position {
                location: (5, 6),
                orientation: Orientation::FE
            }),
        ]
    );
    let emitted = def::write(&design).unwrap();
    for line in [
        "- a M + COVER ( 1 2 ) N ;",
        "- b M + PLACED ( 3 4 ) S ;",
        "- c M ;",
        "- d M ;",
        "- e M + FIXED ( 5 6 ) FE ;",
    ] {
        assert!(
            emitted.lines().any(|actual| actual.trim() == line),
            "{line}"
        );
    }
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
    assert!(design.gcell_grids.is_empty());
    assert!(design.components.is_empty());
    assert_eq!(
        def::write(&design).unwrap(),
        "VERSION 5.8 ;\nDIVIDERCHAR \"/\" ;\nBUSBITCHARS \"[]\" ;\nDESIGN d ;\n\
         UNITS DISTANCE MICRONS 1000 ;\nDIEAREA ( 0 0 ) ( 10 0 ) ( 10 10 ) ( 5 10 ) ( 5 20 ) \
         ( 0 20 ) ;\nEND DESIGN\n"
    );
    assert_eq!(def::parse(&def::write(&design).unwrap()).unwrap(), design);

    let source = format!(
        "{HEADER}COMPONENTS 2 ; - data[3] inv#1 + PLACED ( 1 2 ) N ; - a/b c\\d + PLACED ( 3 4 ) FS ; \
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
        "{HEADER}DIEAREA ( {min} {min} ) ( {max} {max} ) ; \
         ROW r s {min} {max} N DO {max} BY 1 STEP {min} {max} ; \
         TRACKS Y {min} DO {max} STEP {max} LAYER m ; \
         COMPONENTS 3 ; \
         - a M + PLACED ( {min} {max} ) N ; \
         - b M + FIXED ( {min} {min} ) S ; \
         - c M + COVER ( {max} {max} ) FW ; \
         END COMPONENTS END DESIGN"
    );
    let design = def::parse(&source).unwrap();
    assert_eq!(
        design.die_area.as_ref().unwrap().points,
        [(min, min), (max, max)]
    );
    assert_eq!(design.rows[0].origin, (min, max));
    assert_eq!(design.rows[0].count, Some((max, 1)));
    assert_eq!(design.rows[0].step, Some((min, Some(max))));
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
        ("DESIGN d ; ROW r s 0 0 N ;".into(), "DESIGN d ; "),
        (
            "DESIGN d ; COMPONENTS 1 ; - u M + PLACED ( 1 2 ) N ; END COMPONENTS END DESIGN".into(),
            "DESIGN d ; ",
        ),
        ("UNITS DISTANCE MICRONS 123 ;".into(), "MICRONS "),
        (format!("{HEADER}END DESIGN extra ;"), "END DESIGN "),
        (format!("{HEADER}END DESIGN ;"), "END DESIGN "),
        (
            format!("{HEADER}PINS 1 ; END PINS END DESIGN"),
            "UNITS DISTANCE MICRONS 1000 ; PINS ",
        ),
        (
            format!("{HEADER}BLOCKAGES 0 ; END BLOCKAGES END DESIGN"),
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
            "ROW r s 0 0 N ",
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
            format!("{HEADER}TRACKS X 0 DO 1 STEP 1 LAYER ;"),
            "TRACKS X 0 DO 1 STEP 1 LAYER ",
        ),
        (
            format!("{HEADER}TRACKS X 0 DO 1 STEP 1 MASK 1 LAYER m ;"),
            "TRACKS X 0 DO 1 STEP 1 ",
        ),
        (
            format!("{HEADER}TRACKS X 0 DO 1 STEP 1 LAYER m"),
            "TRACKS X 0 DO 1 STEP 1 LAYER m",
        ),
        (
            format!("{HEADER}ROW r s 0 0 N DO 3 BY 1 STEP 5 ;"),
            "STEP 5 ",
        ),
        (format!("{HEADER}ROW r s 0 0 N DO 2 BY 2 ;"), "BY "),
        (format!("{HEADER}ROW r s 0 0 N DO 0 BY 1 ;"), "DO "),
        (format!("{HEADER}ROW r s 0 0 N DO 1 BY -2 ;"), "BY "),
        (format!("{HEADER}TRACKS Y -10 DO 0 STEP 10 ;"), "DO "),
        (format!("{HEADER}TRACKS Y -10 DO -1 STEP 10 ;"), "DO "),
        (format!("{HEADER}GCELLGRID ;"), "GCELLGRID "),
        (format!("{HEADER}GCELLGRID Z 0 DO 1 STEP 1 ;"), "GCELLGRID "),
        (format!("{HEADER}GCELLGRID X 0 ;"), "GCELLGRID X 0 "),
        (
            format!("{HEADER}GCELLGRID X 0 DO 0 STEP 1 ;"),
            "GCELLGRID X 0 DO ",
        ),
        (
            format!("{HEADER}GCELLGRID X 0 DO -1 STEP 1 ;"),
            "GCELLGRID X 0 DO ",
        ),
        (
            format!("{HEADER}GCELLGRID X 0 DO 9223372036854775808 STEP 1 ;"),
            "GCELLGRID X 0 DO ",
        ),
        (
            format!("{HEADER}GCELLGRID X 0 DO 1 ;"),
            "GCELLGRID X 0 DO 1 ",
        ),
        (
            format!("{HEADER}GCELLGRID X 0 DO 1 STEP 1.5 ;"),
            "GCELLGRID X 0 DO 1 STEP ",
        ),
        (
            format!("{HEADER}GCELLGRID X 0 DO 1 STEP 1 MASK 1 ;"),
            "GCELLGRID X 0 DO 1 STEP 1 ",
        ),
        (
            format!("{HEADER}GCELLGRID X 0 DO 1 STEP 1 LAYER m ;"),
            "GCELLGRID X 0 DO 1 STEP 1 ",
        ),
        (
            format!("{HEADER}GCELLGRID X 0 DO 1 STEP 1"),
            "GCELLGRID X 0 DO 1 STEP 1",
        ),
        (
            "DESIGN d ; GCELLGRID X 0 DO 1 STEP 1 ;".into(),
            "DESIGN d ; ",
        ),
        ("GCELLGRID X 0 DO 1 STEP 1 ;".into(), ""),
        (
            format!("{HEADER}COMPONENTS 1 ; - a M + ; END COMPONENTS END DESIGN"),
            "M + ",
        ),
        (format!("{HEADER}COMPONENTS 1 ; - a M +"), "M +"),
        (
            format!("{HEADER}COMPONENTS 1 ; - a M PLACED ( 0 0 ) N ;"),
            "M ",
        ),
        (
            format!("{HEADER}DIEAREA ( 0 0 ) ( 1 1 ) ( 1 0 ) ;"),
            "( 0 0 ) ",
        ),
        (
            format!("{HEADER}DIEAREA ( 0 0 ) ( 1 0 ) ( 2 1 ) ;"),
            "( 1 0 ) ",
        ),
        (
            format!("{HEADER}DIEAREA ( 0 0 ) ( 0 1 ) ( 1 1 ) ;"),
            "( 1 1 ) ",
        ),
        (format!("{HEADER}COMPONENTS x ;"), "COMPONENTS "),
        (
            format!("{HEADER}COMPONENTS 7 ; - a M + PLACED ( 1 2 ) N ; END COMPONENTS"),
            "COMPONENTS ",
        ),
        (
            format!("{HEADER}COMPONENTS 1 ; a M ; END COMPONENTS"),
            "COMPONENTS 1 ; ",
        ),
        (
            format!("{HEADER}COMPONENTS 1 ; - a M + PLACED ( 1 2 )"),
            "COMPONENTS 1 ; - a M + PLACED ( 1 2 )",
        ),
        (
            format!("{HEADER}COMPONENTS 1 ; - a M + PLACED ( 1 2 ) NORTH ;"),
            "COMPONENTS 1 ; - a M + PLACED ( 1 2 ) ",
        ),
        (
            format!("{HEADER}COMPONENTS 1 ; - a M + PLACED ( 1 2 N ;"),
            "COMPONENTS 1 ; - a M + PLACED ( 1 2 ",
        ),
        (
            format!("{HEADER}COMPONENTS 1 ; - a M + PLACED ( 1 2 ) N ; END PINS"),
            "COMPONENTS 1 ; - a M + PLACED ( 1 2 ) N ; END ",
        ),
        (
            format!("{HEADER}COMPONENTS 1 ; - a M + PLACED ( 1 2 ) N ;"),
            "COMPONENTS 1 ; - a M + PLACED ( 1 2 ) N ;",
        ),
        (
            format!("{HEADER}COMPONENTS 1 ; - a M + SOURCE NETLIST ;"),
            "COMPONENTS 1 ; - a M + ",
        ),
        (
            format!("{HEADER}COMPONENTS 1 ; - a M + PLACED ( 1 2 ) N"),
            "COMPONENTS 1 ; - a M + PLACED ( 1 2 ) N",
        ),
        (
            format!("{HEADER}COMPONENTS 1 ; - a M + PLACED ( 1.5 2 ) N ; END COMPONENTS"),
            "COMPONENTS 1 ; - a M + PLACED ( ",
        ),
        (
            format!(
                "{HEADER}COMPONENTS 1 ; - a M + PLACED ( 9223372036854775808 2 ) N ; END COMPONENTS"
            ),
            "COMPONENTS 1 ; - a M + PLACED ( ",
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
    let orientation = def::parse(&format!("{HEADER}ROW r s 0 0 X ;")).unwrap_err();
    assert_eq!(orientation.message, "expected N, S, W, E, FN, FS, FE or FW");
    let scale = def::parse("UNITS DISTANCE MICRONS 0 ;").unwrap_err();
    assert!(scale.message.contains("must be one of"), "{scale}");
    let count = def::parse(&format!(
        "{HEADER}COMPONENTS 7 ; - a M + PLACED ( 1 2 ) N ; END COMPONENTS"
    ))
    .unwrap_err();
    assert_eq!(count.message, "declared 7 components, found 1");
    let count = def::parse(&format!("{HEADER}GCELLGRID X 0 DO 0 STEP 1 ;")).unwrap_err();
    assert_eq!(count.message, "GCELLGRID count must be positive");
    let axis = def::parse(&format!("{HEADER}GCELLGRID Z 0 DO 1 STEP 1 ;")).unwrap_err();
    assert_eq!(axis.message, "expected X or Y");
    let header = def::parse("DESIGN d ; GCELLGRID X 0 DO 1 STEP 1 ;").unwrap_err();
    assert_eq!(
        header.message,
        "GCELLGRID must follow the DESIGN and UNITS statements"
    );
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
fn mixed_case_keywords_and_track_layers() {
    let source = r#"vErSion 5.8 ; dividerchar "/" ; busbitchars "[]" ;
        design MixedDesign ; UnIts Distance microns 1000 ;
        diearea (0 0)(10 10) ;
        row Row_1 MySite 0 -2 fN dO 1 bY 4 sTeP 0 3 ;
        row Solo MySite 0 0 s ;
        tracks y -5 do 4 step 10 ;
        tRacks x 0 do 3 Step 9 laYer Metal2 mEtAl1 ;
        components 4 ;
        - U1 MyCell + pLaCeD (0 0) fW ;
        - U2 MyCell + cOvEr (0 0) Fs ;
        - U3 MyCell + FiXeD (0 0) fe ;
        - U4 MyCell + unplaced ;
        eNd cOmPoNeNtS end Design"#;
    let design = def::parse(source).unwrap();
    assert_eq!(design.name, "MixedDesign");
    assert!(design.tracks[0].layers.is_empty());
    assert_eq!(design.tracks[1].layers, ["Metal2", "mEtAl1"]);
    let output = def::write(&design).unwrap();
    for line in [
        "ROW Row_1 MySite 0 -2 FN DO 1 BY 4 STEP 0 3 ;",
        "ROW Solo MySite 0 0 S ;",
        "TRACKS Y -5 DO 4 STEP 10 ;",
        "TRACKS X 0 DO 3 STEP 9 LAYER Metal2 mEtAl1 ;",
        "- U1 MyCell + PLACED ( 0 0 ) FW ;",
    ] {
        assert!(output.lines().any(|actual| actual.trim() == line), "{line}");
    }
    assert_eq!(def::parse(&output).unwrap(), design);
}

#[test]
fn gcell_grid_follows_tracks_and_round_trips() {
    let source = format!(
        "{HEADER}TRACKS X -5700 DO 20 STEP 600 LAYER Wire_B ; \
         GCELLGRID X -5700 DO 20 STEP 590 ; \
         gcellgrid y -4960 do 8 step 1240 ; \
         END DESIGN"
    );
    let design = def::parse(&source).unwrap();
    assert_eq!(
        design.gcell_grids,
        [
            GcellGrid {
                axis: Axis::X,
                start: -5700,
                count: 20,
                step: 590
            },
            GcellGrid {
                axis: Axis::Y,
                start: -4960,
                count: 8,
                step: 1240
            },
        ]
    );
    let emitted = def::write(&design).unwrap();
    assert_eq!(
        emitted
            .lines()
            .skip_while(|line| !line.starts_with("TRACKS"))
            .collect::<Vec<_>>(),
        [
            "TRACKS X -5700 DO 20 STEP 600 LAYER Wire_B ;",
            "GCELLGRID X -5700 DO 20 STEP 590 ;",
            "GCELLGRID Y -4960 DO 8 STEP 1240 ;",
            "END DESIGN",
        ]
    );
    assert_eq!(def::parse(&emitted).unwrap(), design);
}

#[test]
fn gcell_grid_alone_or_ahead_of_tracks_keeps_statement_order() {
    let (min, max) = (i64::MIN, i64::MAX);
    let source = format!(
        "{HEADER}GCELLGRID Y {min} DO {max} STEP {max} ; \
         GCELLGRID Y 7 DO 5 STEP 99 ; \
         GCELLGRID X 0 DO 280 STEP 5700 ; \
         TRACKS Y 140 DO 40 STEP 280 ; \
         END DESIGN"
    );
    let design = def::parse(&source).unwrap();
    assert_eq!(
        design.gcell_grids,
        [
            GcellGrid {
                axis: Axis::Y,
                start: min,
                count: max,
                step: max
            },
            GcellGrid {
                axis: Axis::Y,
                start: 7,
                count: 5,
                step: 99
            },
            GcellGrid {
                axis: Axis::X,
                start: 0,
                count: 280,
                step: 5700
            },
        ]
    );
    let extreme = format!("GCELLGRID Y {min} DO {max} STEP {max} ;");
    assert_eq!(
        def::write(&design)
            .unwrap()
            .lines()
            .skip(5)
            .collect::<Vec<_>>(),
        [
            "TRACKS Y 140 DO 40 STEP 280 ;",
            extreme.as_str(),
            "GCELLGRID Y 7 DO 5 STEP 99 ;",
            "GCELLGRID X 0 DO 280 STEP 5700 ;",
            "END DESIGN",
        ]
    );
    assert_eq!(def::parse(&def::write(&design).unwrap()).unwrap(), design);

    let alone = def::parse(&format!("{HEADER}GCELLGRID X 25 DO 1 STEP 99 ; END DESIGN")).unwrap();
    assert!(alone.tracks.is_empty());
    assert_eq!(
        alone.gcell_grids,
        [GcellGrid {
            axis: Axis::X,
            start: 25,
            count: 1,
            step: 99
        }]
    );
    assert_eq!(def::parse(&def::write(&alone).unwrap()).unwrap(), alone);
}

#[test]
fn writer_checks_public_floorplan_records() {
    let mut design = def::parse(FIXTURE).unwrap();
    for count in [0, -1] {
        design.tracks[0].count = count;
        assert_eq!(def::write(&design), Err(WriteError::InvalidTrackCount));
    }
    design.tracks[0].count = 1;
    for count in [0, -1] {
        design.gcell_grids[0].count = count;
        assert_eq!(def::write(&design), Err(WriteError::InvalidGcellGridCount));
    }
    design.gcell_grids[0].count = 20;
    for (count, step, error) in [
        (None, Some((5, Some(0))), WriteError::InvalidRowStep),
        (Some((4, 1)), Some((5, None)), WriteError::InvalidRowStep),
        (Some((2, 2)), None, WriteError::InvalidRowCounts),
        (Some((0, 1)), None, WriteError::InvalidRowCounts),
    ] {
        design.rows[0].count = count;
        design.rows[0].step = step;
        assert_eq!(def::write(&design), Err(error));
    }
    design.rows.clear();
    for points in [
        vec![],
        vec![(0, 0)],
        vec![(0, 0), (1, 1), (1, 0)],
        vec![(0, 0), (1, 0), (2, 1)],
        vec![(0, 0), (0, 1), (1, 1)],
    ] {
        design.die_area = Some(def::DieArea { points });
        assert!(def::write(&design).is_err(), "{:?}", design.die_area);
    }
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

#[test]
fn units_are_optional_until_a_coordinate_needs_them() {
    for source in [
        "VERSION 5.8 ; DESIGN d ; END DESIGN",
        "DESIGN d ; COMPONENTS 1 ; - u MyCell ; END COMPONENTS END DESIGN",
    ] {
        let design = def::parse(source).unwrap();
        assert_eq!(design.scale, None);
        let written = def::write(&design).unwrap();
        assert!(!written.contains("UNITS"), "{written}");
        assert_eq!(def::parse(&written).unwrap(), design);
    }
    let mut design = def::parse("DESIGN d ; END DESIGN").unwrap();
    design.die_area = Some(def::DieArea {
        points: vec![(0, 0), (1, 1)],
    });
    assert_eq!(def::write(&design), Err(WriteError::MissingUnits));
    let mut design = def::parse("DESIGN d ; END DESIGN").unwrap();
    design.gcell_grids = vec![GcellGrid {
        axis: Axis::X,
        start: 0,
        count: 1,
        step: 1,
    }];
    assert_eq!(def::write(&design), Err(WriteError::MissingUnits));
}

#[test]
fn conversion_factor_is_validated_on_read_and_write() {
    let valid = def::parse("DESIGN d ; UNITS DISTANCE MICRONS 20000 ; END DESIGN").unwrap();
    assert_eq!(def::parse(&def::write(&valid).unwrap()).unwrap(), valid);
    let error = def::parse("DESIGN d ; UNITS DISTANCE MICRONS 123 ; END DESIGN").unwrap_err();
    assert!(error.message.contains("must be one of"), "{error}");
    let mut design = valid;
    design.scale = Some(ariadne_pnr::geometry::DbuScale::new(123).unwrap());
    assert_eq!(def::write(&design), Err(WriteError::InvalidScale(123)));
}
