use ariadne_pnr::lef::{
    self, CoreSubclass, EndcapSubclass, Foreign, LayerGeometry, MacroClass, Omissions, Orientation,
    PinDirection, PinUse, Port, Shape, Symmetry, WriteError,
};

const FIXTURE: &str = include_str!("fixtures/macros.lef");
const UNITS: &str = "UNITS DATABASE MICRONS 2000 ; END UNITS ";
const CELL: &str = "MACRO Cell CLASS CORE ; SIZE 1 BY 1 ; ";
const PIN: &str = "PIN p DIRECTION INPUT ; ";

fn geometry(layer: &str, shapes: Vec<Shape>) -> LayerGeometry {
    LayerGeometry {
        layer: layer.into(),
        shapes,
    }
}

fn rect(x1: i64, y1: i64, x2: i64, y2: i64) -> Shape {
    Shape::Rect((x1, y1), (x2, y2))
}

fn foreign(name: &str, origin: Option<(i64, i64)>, orientation: Option<Orientation>) -> Foreign {
    Foreign {
        name: name.into(),
        origin,
        orientation,
    }
}

fn unmarked(source: &str) -> (String, std::ops::Range<usize>) {
    let open = source.find('⟦').expect("an opening mark");
    let close = source.find('⟧').expect("a closing mark");
    let token = &source[open + '⟦'.len_utf8()..close];
    let source = source.replace(['⟦', '⟧'], "");
    let span = open..open + token.len();
    assert_eq!(&source[span.clone()], token);
    (source, span)
}

const CELL_TECHNOLOGY: &str = "\
    UNITS DATABASE MICRONS 1000 ; END UNITS
    MANUFACTURINGGRID 0.005 ;
    SITE Row CLASS CORE ; SIZE 0.5 BY 1 ; END Row
    LAYER Metal TYPE MASTERSLICE ; END Metal
    MACRO Existing SIZE 2 BY 1 ; END Existing
    END LIBRARY";

#[test]
fn cell_loads_use_the_technology_scale_and_append_in_order() {
    let original = lef::parse(CELL_TECHNOLOGY).unwrap();
    let mut library = original.clone();
    let cells = "VERSION 5.8 ; MACRO Small SIZE 0.005 BY 1 ; SITE Row ;
                 PIN A PORT LAYER Metal ; RECT 0 0 0.005 0.01 ; END END A
                 OBS LAYER Metal ; RECT -0.005 0 0 0.01 ; END END Small END LIBRARY";
    lef::load_cells(cells, &mut library).unwrap();
    lef::load_cells(
        "UNITS DATABASE MICRONS 1000 ; END UNITS MACRO Last END Last END LIBRARY",
        &mut library,
    )
    .unwrap();

    let added = library.macros.split_off(original.macros.len());
    assert_eq!(library, original);
    let [small, last] = added.as_slice() else {
        panic!("expected two new macros");
    };
    assert_eq!(small.name, "Small");
    assert_eq!(last.name, "Last");
    assert_eq!(small.size, Some((5, 1000)));
    assert_eq!(small.site.as_deref(), Some("Row"));
    assert_eq!(
        small.pins[0].ports[0].geometry,
        [geometry("Metal", vec![rect(0, 0, 5, 10)])]
    );
    assert_eq!(
        small.obstructions,
        [geometry("Metal", vec![rect(-5, 0, 0, 10)])]
    );
}

#[test]
fn rejected_cell_loads_point_into_the_cell_file_and_preserve_the_library() {
    let mut library = lef::parse(CELL_TECHNOLOGY).unwrap();
    lef::load_cells("MACRO Prior END Prior END LIBRARY", &mut library).unwrap();
    let original = library.clone();
    for (input, message) in [
        ("UNITS DATABASE MICRONS ⟦200⟧ ; END UNITS", "scale"),
        ("MACRO ⟦Prior⟧ END Prior", "duplicate MACRO"),
        ("MACRO New END New MACRO ⟦New⟧ END New", "duplicate MACRO"),
        ("MACRO New SITE ⟦row⟧ ; END New", "site"),
        (
            "MACRO New PIN A PORT LAYER ⟦metal⟧ ; RECT 0 0 1 1 ; END END A END New",
            "layer",
        ),
        (
            "MACRO Good END Good MACRO Bad OBS LAYER ⟦M2⟧ ; RECT 0 0 1 1 ; END END Bad",
            "layer",
        ),
        (
            "MACRO Good END Good ⟦LAYER⟧ Other TYPE CUT ; END Other",
            "cell LEF statement",
        ),
        (
            "MACRO Good END Good END LIBRARY ⟦extra⟧",
            "unexpected input",
        ),
    ] {
        let (source, span) = unmarked(&format!("{input} END LIBRARY"));
        let error = lef::load_cells(&source, &mut library).unwrap_err();
        assert!(error.message.contains(message), "{error}");
        assert_eq!(error.span.start..error.span.end, span, "{error}");
        assert_eq!(library, original);
    }
    lef::load_cells("MACRO Good END Good END LIBRARY", &mut library).unwrap();
    assert!(library.macro_by_name("Good").is_some());
}

#[test]
fn macro_abstracts_round_trip_in_exact_dbus() {
    let tech = lef::parse(FIXTURE).unwrap();
    assert_eq!(tech.scale.dbu_per_micron(), 2000);
    assert!(tech.layers.is_empty());
    assert_eq!(tech.sites[0].name, "UnitRow");
    let names: Vec<_> = tech.macros.iter().map(|m| m.name.as_str()).collect();
    assert_eq!(names, ["Inv", "Mem_Block", "Fill_Tile"]);

    let inv = &tech.macros[0];
    assert_eq!(inv.class, MacroClass::Core(None));
    assert_eq!(inv.origin, (0, 0));
    assert_eq!(
        inv.foreign,
        [
            foreign("Inv_Gate", Some((0, 0)), Some(Orientation::N)),
            foreign("Inv_Alternate", Some((-250, 500)), Some(Orientation::W))
        ]
    );
    assert_eq!(inv.size, Some((1475, 2480)));
    assert_eq!(inv.symmetry, [Symmetry::X, Symmetry::Y]);
    assert_eq!(inv.site.as_deref(), Some("UnitRow"));
    let pins: Vec<_> = inv.pins.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(pins, ["A", "ZN", "VPWR", "VGND"]);

    let a = &inv.pins[0];
    assert_eq!(a.direction, PinDirection::Input);
    assert_eq!(a.purpose, PinUse::Signal);
    assert_eq!(
        a.ports,
        [Port {
            geometry: vec![geometry("Wire_A", vec![rect(-140, 210, 140, 490)])]
        }]
    );

    let zn = &inv.pins[1];
    assert_eq!(zn.direction, PinDirection::Output);
    assert_eq!(zn.purpose, PinUse::Signal);
    assert_eq!(
        zn.ports,
        [
            Port {
                geometry: vec![
                    geometry("Wire_A", vec![rect(1335, 1080, 1615, 1360)]),
                    geometry(
                        "Wire_B",
                        vec![Shape::Polygon(vec![
                            (1435, 1000),
                            (1635, 1200),
                            (1435, 1400),
                            (1235, 1200)
                        ])]
                    )
                ]
            },
            Port {
                geometry: vec![geometry("Wire_B", vec![rect(600, 2200, 800, 2600)])]
            }
        ]
    );
    assert_eq!(inv.pins[2].direction, PinDirection::Inout);
    assert_eq!(inv.pins[2].purpose, PinUse::Power);
    assert_eq!(
        inv.pins[2].ports[0].geometry,
        [geometry("Wire_B", vec![rect(0, 2280, 1475, 2480)])]
    );
    assert_eq!(inv.pins[3].direction, PinDirection::Inout);
    assert_eq!(inv.pins[3].purpose, PinUse::Ground);
    assert_eq!(
        inv.pins[3].ports[0].geometry,
        [geometry("Wire_B", vec![rect(0, 0, 1475, 200)])]
    );
    assert_eq!(
        inv.obstructions,
        [
            geometry("Wire_A", vec![rect(280, 600, 1120, 2080)]),
            geometry("KeepOut", vec![rect(200, 200, 400, 400)])
        ]
    );

    let block = &tech.macros[1];
    assert_eq!(block.class, MacroClass::Block);
    assert_eq!(block.origin, (500, 1000));
    assert_eq!(
        block.foreign,
        [foreign(
            "Mem_Block_Gate",
            Some((-500, 0)),
            Some(Orientation::FW)
        )]
    );
    assert_eq!(block.size, Some((7000, 5500)));
    assert!(block.symmetry.is_empty());
    assert_eq!(block.site, None);
    let pins: Vec<_> = block
        .pins
        .iter()
        .map(|p| (p.name.as_str(), p.direction, p.purpose))
        .collect();
    assert_eq!(
        pins,
        [
            ("CLK", PinDirection::Input, PinUse::Clock),
            ("D", PinDirection::Input, PinUse::Signal),
            ("FEED", PinDirection::Feedthru, PinUse::Analog)
        ]
    );
    assert_eq!(
        block.pins[0].ports[0].geometry,
        [geometry("Wire_A", vec![rect(3400, 5300, 3600, 5500)])]
    );
    assert_eq!(
        block.pins[1].ports[0].geometry,
        [geometry(
            "Wire_B",
            vec![rect(400, 400, 800, 800), rect(400, 1200, 800, 1600)]
        )]
    );
    assert_eq!(
        block.pins[2].ports[0].geometry,
        [geometry("Wire_A", vec![rect(-200, 2000, 7200, 2400)])]
    );
    let obstructions: Vec<_> = block
        .obstructions
        .iter()
        .map(|g| (g.layer.as_str(), g.shapes.clone()))
        .collect();
    assert_eq!(
        obstructions,
        [
            (
                "Wire_A",
                vec![Shape::Polygon(vec![
                    (3000, 1000),
                    (6000, 1000),
                    (6000, 4000)
                ])]
            ),
            ("Wire_B", vec![rect(0, 0, 7000, 5500)]),
            ("KeepOut", vec![rect(0, 0, 7000, 5500)])
        ]
    );

    let filler = &tech.macros[2];
    assert_eq!(filler.class, MacroClass::Cover);
    assert_eq!(filler.size, Some((590, 2480)));
    assert_eq!(filler.symmetry, [Symmetry::Y]);
    assert_eq!(filler.origin, (0, 0));
    assert!(filler.foreign.is_empty());
    assert_eq!(filler.site, None);
    assert!(filler.pins.is_empty());
    assert!(filler.obstructions.is_empty());

    let emitted = lef::write(&tech).unwrap();
    assert_eq!(lef::write(&tech).unwrap(), emitted);
    assert_eq!(lef::parse(&emitted).unwrap(), tech);
}

#[test]
fn written_macros_are_canonical() {
    let emitted = lef::write(&lef::parse(FIXTURE).unwrap()).unwrap();
    assert_eq!(
        emitted,
        "VERSION 5.8 ;
UNITS
  DATABASE MICRONS 2000 ;
END UNITS
SITE UnitRow
  CLASS CORE ;
  SYMMETRY Y ;
  SIZE 0.7375 BY 1.24 ;
END UnitRow
MACRO Inv
  CLASS CORE ;
  FOREIGN Inv_Gate 0 0 N ;
  FOREIGN Inv_Alternate -0.125 0.25 W ;
  ORIGIN 0 0 ;
  SIZE 0.7375 BY 1.24 ;
  SYMMETRY X Y ;
  SITE UnitRow ;
  PIN A
    DIRECTION INPUT ;
    USE SIGNAL ;
    PORT
      LAYER Wire_A ;
        RECT -0.07 0.105 0.07 0.245 ;
    END
  END A
  PIN ZN
    DIRECTION OUTPUT ;
    USE SIGNAL ;
    PORT
      LAYER Wire_A ;
        RECT 0.6675 0.54 0.8075 0.68 ;
      LAYER Wire_B ;
        POLYGON 0.7175 0.5 0.8175 0.6 0.7175 0.7 0.6175 0.6 ;
    END
    PORT
      LAYER Wire_B ;
        RECT 0.3 1.1 0.4 1.3 ;
    END
  END ZN
  PIN VPWR
    DIRECTION INOUT ;
    USE POWER ;
    PORT
      LAYER Wire_B ;
        RECT 0 1.14 0.7375 1.24 ;
    END
  END VPWR
  PIN VGND
    DIRECTION INOUT ;
    USE GROUND ;
    PORT
      LAYER Wire_B ;
        RECT 0 0 0.7375 0.1 ;
    END
  END VGND
  OBS
    LAYER Wire_A ;
      RECT 0.14 0.3 0.56 1.04 ;
    LAYER KeepOut ;
      RECT 0.1 0.1 0.2 0.2 ;
  END
END Inv
MACRO Mem_Block
  CLASS BLOCK ;
  FOREIGN Mem_Block_Gate -0.25 0 FW ;
  ORIGIN 0.25 0.5 ;
  SIZE 3.5 BY 2.75 ;
  PIN CLK
    DIRECTION INPUT ;
    USE CLOCK ;
    PORT
      LAYER Wire_A ;
        RECT 1.7 2.65 1.8 2.75 ;
    END
  END CLK
  PIN D
    DIRECTION INPUT ;
    USE SIGNAL ;
    PORT
      LAYER Wire_B ;
        RECT 0.2 0.2 0.4 0.4 ;
        RECT 0.2 0.6 0.4 0.8 ;
    END
  END D
  PIN FEED
    DIRECTION FEEDTHRU ;
    USE ANALOG ;
    PORT
      LAYER Wire_A ;
        RECT -0.1 1 3.6 1.2 ;
    END
  END FEED
  OBS
    LAYER Wire_A ;
      POLYGON 1.5 0.5 3 0.5 3 2 ;
    LAYER Wire_B ;
      RECT 0 0 3.5 2.75 ;
    LAYER KeepOut ;
      RECT 0 0 3.5 2.75 ;
  END
END Mem_Block
MACRO Fill_Tile
  CLASS COVER ;
  ORIGIN 0 0 ;
  SIZE 0.295 BY 1.24 ;
  SYMMETRY Y ;
END Fill_Tile
END LIBRARY
"
    );
}

#[test]
fn macro_lookup_by_name_returns_the_exact_size() {
    let tech = lef::parse(FIXTURE).unwrap();
    assert_eq!(tech.macro_by_name("Inv").unwrap().size, Some((1475, 2480)));
    assert_eq!(
        tech.macro_by_name("Mem_Block").unwrap().size,
        Some((7000, 5500))
    );
    assert_eq!(
        tech.macro_by_name("Fill_Tile").unwrap().size,
        Some((590, 2480))
    );
    assert_eq!(tech.macro_by_name("inv"), None);
    assert_eq!(tech.macro_by_name("UnitRow"), None);
}

#[test]
fn omitted_macro_size_round_trips_with_geometry() {
    let source = format!(
        "{UNITS}MACRO Cover CLASS COVER ; OBS LAYER m ; RECT 0 0 2 1 ; END END Cover END LIBRARY"
    );
    let tech = lef::parse(&source).unwrap();
    let cover = tech.macro_by_name("Cover").unwrap();
    assert_eq!(cover.size, None);
    assert_eq!(
        cover.obstructions,
        [geometry("m", vec![rect(0, 0, 4000, 2000)])]
    );

    let written = lef::write(&tech).unwrap();
    assert!(!written.contains("SIZE"));
    assert_eq!(lef::parse(&written).unwrap(), tech);
}

#[test]
fn macro_defaults_and_foreign_forms() {
    let source = "MACRO a CLASS RING ; FOREIGN G ; SIZE 0.5 BY 1.5 ; END a \
                  MACRO b CLASS PAD ; FOREIGN H 0.25 -0.5 ; SIZE 1 BY 1 ; END b \
                  MACRO c SIZE 1 BY 1 ; PIN p USE SIGNAL ; \
                  PORT LAYER m ; RECT 0 0 1 1 ; END END p END c \
                  END LIBRARY";
    let tech = lef::parse(source).unwrap();
    assert_eq!(tech.scale.dbu_per_micron(), 100);
    let [a, b, c] = &tech.macros[..] else {
        panic!("expected three macros")
    };
    assert_eq!(a.class, MacroClass::Ring);
    assert_eq!(a.size, Some((50, 150)));
    assert_eq!(a.origin, (0, 0));
    assert_eq!(a.foreign, [foreign("G", None, None)]);
    assert!(a.symmetry.is_empty());
    assert_eq!(a.site, None);
    assert!(a.pins.is_empty());
    assert!(a.obstructions.is_empty());
    assert_eq!(b.class, MacroClass::Pad);
    assert_eq!(b.foreign, [foreign("H", Some((25, -50)), None)]);
    assert_eq!(c.class, MacroClass::Core(None));
    assert_eq!(c.pins[0].direction, PinDirection::Input);
    assert!(c.foreign.is_empty());
    assert_eq!(lef::parse(&lef::write(&tech).unwrap()).unwrap(), tech);

    let source = "MACRO a CLASS CORE ; SIZE 1 BY 1 ; \
                  PIN p DIRECTION INPUT ; PORT \
                  LAYER m ; RECT ( 0 0 ) ( 1 1 ) ; \
                  LAYER n ; POLYGON ( 0 0 ) ( 1 0 ) ( 0 1 ) ; \
                  END END p \
                  OBS LAYER m ; RECT ( 0 0 ) ( 1 1 ) ; LAYER n ; RECT ( 0 0 ) ( 1 1 ) ; END \
                  END a END LIBRARY";
    let tech = lef::parse(source).unwrap();
    assert_eq!(
        tech.macros[0].pins[0].ports[0].geometry,
        [
            geometry("m", vec![rect(0, 0, 100, 100)]),
            geometry("n", vec![Shape::Polygon(vec![(0, 0), (100, 0), (0, 100)])])
        ]
    );
    assert_eq!(
        tech.macros[0].obstructions,
        [
            geometry("m", vec![rect(0, 0, 100, 100)]),
            geometry("n", vec![rect(0, 0, 100, 100)])
        ]
    );
    assert_eq!(lef::parse(&lef::write(&tech).unwrap()).unwrap(), tech);
}

#[test]
fn every_supported_keyword_round_trips() {
    let classes = [
        ("COVER", MacroClass::Cover),
        ("RING", MacroClass::Ring),
        ("BLOCK", MacroClass::Block),
        ("CORE", MacroClass::Core(None)),
        ("CORE SPACER", MacroClass::Core(Some(CoreSubclass::Spacer))),
        (
            "CORE WELLTAP",
            MacroClass::Core(Some(CoreSubclass::Welltap)),
        ),
        (
            "CORE ANTENNACELL",
            MacroClass::Core(Some(CoreSubclass::Antennacell)),
        ),
        (
            "CORE TIEHIGH",
            MacroClass::Core(Some(CoreSubclass::Tiehigh)),
        ),
        ("CORE TIELOW", MacroClass::Core(Some(CoreSubclass::Tielow))),
        ("PAD", MacroClass::Pad),
        ("ENDCAP PRE", MacroClass::Endcap(EndcapSubclass::Pre)),
        ("ENDCAP POST", MacroClass::Endcap(EndcapSubclass::Post)),
        (
            "ENDCAP TOPLEFT",
            MacroClass::Endcap(EndcapSubclass::Topleft),
        ),
        (
            "ENDCAP TOPRIGHT",
            MacroClass::Endcap(EndcapSubclass::Topright),
        ),
        (
            "ENDCAP BOTTOMLEFT",
            MacroClass::Endcap(EndcapSubclass::Bottomleft),
        ),
        (
            "ENDCAP BOTTOMRIGHT",
            MacroClass::Endcap(EndcapSubclass::Bottomright),
        ),
    ];
    let orientations = [
        ("N", Orientation::N),
        ("W", Orientation::W),
        ("S", Orientation::S),
        ("E", Orientation::E),
        ("FN", Orientation::FN),
        ("FW", Orientation::FW),
        ("FS", Orientation::FS),
        ("FE", Orientation::FE),
    ];
    let directions = [
        ("INPUT", PinDirection::Input),
        ("OUTPUT", PinDirection::Output),
        ("OUTPUT TRISTATE", PinDirection::OutputTristate),
        ("INOUT", PinDirection::Inout),
        ("FEEDTHRU", PinDirection::Feedthru),
    ];
    let uses = [
        ("SIGNAL", PinUse::Signal),
        ("ANALOG", PinUse::Analog),
        ("POWER", PinUse::Power),
        ("GROUND", PinUse::Ground),
        ("CLOCK", PinUse::Clock),
    ];
    let mut source = String::from(UNITS);
    for (index, (keyword, _)) in classes.iter().enumerate() {
        source.push_str(&format!(
            "MACRO c{index} CLASS {keyword} ; SIZE 1 BY 1 ; END c{index} "
        ));
    }
    for (keyword, _) in orientations {
        source.push_str(&format!(
            "MACRO o{keyword} CLASS CORE ; FOREIGN g 0.5 -0.5 {keyword} ; SIZE 1 BY 1 ; END o{keyword} "
        ));
    }
    source.push_str("MACRO pins CLASS CORE ; SIZE 1 BY 1 ; ");
    for (index, (direction, _)) in directions.into_iter().enumerate() {
        for (use_keyword, _) in uses {
            source.push_str(&format!(
                "PIN p{index}_{use_keyword} DIRECTION {direction} ; USE {use_keyword} ; \
                 PORT LAYER m ; RECT 0 0 1 1 ; END END p{index}_{use_keyword} "
            ));
        }
    }
    source.push_str("END pins END LIBRARY");
    let tech = lef::parse(&source).unwrap();

    let macros = &tech.macros;
    for (index, (keyword, class)) in classes.into_iter().enumerate() {
        assert_eq!(macros[index].class, class, "{keyword}");
    }
    for (index, (keyword, orientation)) in orientations.into_iter().enumerate() {
        assert_eq!(
            macros[classes.len() + index]
                .foreign
                .first()
                .map(|f| f.orientation),
            Some(Some(orientation)),
            "{keyword}"
        );
    }
    let pins = &macros[classes.len() + orientations.len()].pins;
    for (index, (direction, value)) in directions.into_iter().enumerate() {
        for (offset, (use_keyword, purpose)) in uses.into_iter().enumerate() {
            let pin = &pins[index * uses.len() + offset];
            assert_eq!(pin.name, format!("p{index}_{use_keyword}"));
            assert_eq!(pin.direction, value, "{direction}");
            assert_eq!(pin.purpose, purpose);
        }
    }

    let emitted = lef::write(&tech).unwrap();
    for (keyword, _) in classes {
        assert!(
            emitted.contains(&format!("\n  CLASS {keyword} ;\n")),
            "{keyword}"
        );
    }
    for (keyword, _) in orientations {
        assert!(
            emitted.contains(&format!(" 0.5 -0.5 {keyword} ;\n")),
            "{keyword}"
        );
    }
    for (direction, _) in directions {
        for (use_keyword, _) in uses {
            assert!(
                emitted.contains(&format!(
                    "    DIRECTION {direction} ;\n    USE {use_keyword} ;\n"
                )),
                "{direction} {use_keyword}"
            );
        }
    }
    assert_eq!(lef::parse(&emitted).unwrap(), tech);
}

#[test]
fn macro_classes_keep_their_subclass_through_both_readers() {
    let classes = [
        ("CORE", MacroClass::Core(None)),
        ("core Spacer", MacroClass::Core(Some(CoreSubclass::Spacer))),
        (
            "CORE WELLTAP",
            MacroClass::Core(Some(CoreSubclass::Welltap)),
        ),
        (
            "CoRe AnTeNnAcElL",
            MacroClass::Core(Some(CoreSubclass::Antennacell)),
        ),
        (
            "CORE TIEHIGH",
            MacroClass::Core(Some(CoreSubclass::Tiehigh)),
        ),
        ("CORE tielow", MacroClass::Core(Some(CoreSubclass::Tielow))),
        ("ENDCAP PRE", MacroClass::Endcap(EndcapSubclass::Pre)),
        ("ENDCAP POST", MacroClass::Endcap(EndcapSubclass::Post)),
        (
            "ENDCAP TOPLEFT",
            MacroClass::Endcap(EndcapSubclass::Topleft),
        ),
        (
            "endcap TOPRIGHT",
            MacroClass::Endcap(EndcapSubclass::Topright),
        ),
        (
            "ENDCAP BOTTOMLEFT",
            MacroClass::Endcap(EndcapSubclass::Bottomleft),
        ),
        (
            "ENDCAP BOTTOMRIGHT",
            MacroClass::Endcap(EndcapSubclass::Bottomright),
        ),
    ];
    let mut body = String::new();
    for (index, (class, _)) in classes.iter().enumerate() {
        body.push_str(&format!(
            "MACRO m{index} CLASS {class} ; SIZE 1 BY 1 ; END m{index} "
        ));
    }
    body.push_str("MACRO Bare END Bare");
    let units = "UNITS DATABASE MICRONS 1000 ; END UNITS ";
    let single = lef::parse(&format!("{units}{body} END LIBRARY")).unwrap();
    let mut split = lef::parse(CELL_TECHNOLOGY).unwrap();
    lef::load_cells(&format!("{body} END LIBRARY"), &mut split).unwrap();
    let loaded = split.macros.split_off(1);
    assert_eq!(single.macros, loaded);
    assert_eq!(single.omitted, Omissions::default());
    assert_eq!(split.omitted, Omissions::default());
    for (mac, (class, expected)) in single.macros.iter().zip(&classes) {
        assert_eq!(mac.class, *expected, "{class}");
    }
    assert_eq!(single.macros[classes.len()].class, MacroClass::Core(None));

    let emitted = lef::write(&single).unwrap();
    for (class, _) in &classes {
        let canonical = class.to_ascii_uppercase();
        assert!(
            emitted.contains(&format!("\n  CLASS {canonical} ;\n")),
            "{class}"
        );
    }
    assert_eq!(lef::parse(&emitted).unwrap(), single);
}

/// The spellings of “Macro”, written out here: the class tables above read
/// and write one string, so they agree with any spelling the two share.
#[test]
fn the_writer_emits_the_standard_spelling_of_each_endcap_subclass() {
    let mut tech = lef::parse(&format!("{UNITS}{CELL}END Cell END LIBRARY")).unwrap();
    for (subclass, line) in [
        (EndcapSubclass::Pre, "  CLASS ENDCAP PRE ;"),
        (EndcapSubclass::Post, "  CLASS ENDCAP POST ;"),
        (EndcapSubclass::Topleft, "  CLASS ENDCAP TOPLEFT ;"),
        (EndcapSubclass::Topright, "  CLASS ENDCAP TOPRIGHT ;"),
        (EndcapSubclass::Bottomleft, "  CLASS ENDCAP BOTTOMLEFT ;"),
        (EndcapSubclass::Bottomright, "  CLASS ENDCAP BOTTOMRIGHT ;"),
    ] {
        tech.macros[0].class = MacroClass::Endcap(subclass);
        let emitted = lef::write(&tech).unwrap();
        let classes: Vec<_> = emitted
            .lines()
            .filter(|line| line.trim_start().starts_with("CLASS"))
            .collect();
        assert_eq!(classes, [line], "{subclass:?}");
        assert_eq!(lef::parse(&emitted).unwrap(), tech, "{subclass:?}");
    }
}

#[test]
fn macro_statements_are_read_in_any_order() {
    let site = "SITE UnitRow CLASS CORE ; SIZE 1 BY 1 ; END UnitRow ";
    let statements = [
        ("CLASS", "CORE ;"),
        ("FOREIGN", "A 0 0 N ;"),
        ("ORIGIN", "0 1 ;"),
        ("SIZE", "2 BY 2 ;"),
        ("SYMMETRY", "X Y ;"),
        ("SITE", "UnitRow ;"),
    ];
    let body = |order: &[usize]| -> String {
        order
            .iter()
            .map(|&index| format!("{} {}", statements[index].0, statements[index].1))
            .collect::<Vec<_>>()
            .join(" ")
    };
    let source = format!(
        "{site}MACRO Cell {} END Cell END LIBRARY",
        body(&[0, 1, 2, 3, 4, 5])
    );
    let tech = lef::parse(&source).unwrap();
    assert_eq!(tech.macros[0].origin, (0, 100));
    assert_eq!(tech.macros[0].size, Some((200, 200)));
    assert_eq!(tech.macros[0].site.as_deref(), Some("UnitRow"));
    assert_eq!(lef::parse(&lef::write(&tech).unwrap()).unwrap(), tech);

    // The reference order reversed, and the two orders the Nangate45
    // platform's standard-cell LEFs write, read the same macro.
    for order in [[5, 4, 3, 2, 1, 0], [0, 2, 1, 3, 4, 5], [0, 1, 2, 4, 5, 3]] {
        let source = format!("{site}MACRO Cell {} END Cell END LIBRARY", body(&order));
        assert_eq!(lef::parse(&source).unwrap(), tech, "{order:?}");
    }
    // A memory of that platform names neither an origin nor a site.
    let source = format!(
        "{site}MACRO Cell {} END Cell END LIBRARY",
        body(&[1, 4, 3, 0])
    );
    let tech = lef::parse(&source).unwrap();
    let macro_ = &tech.macros[0];
    assert_eq!(macro_.origin, (0, 0));
    assert_eq!(macro_.site, None);
    assert_eq!(macro_.size, Some((200, 200)));
    assert_eq!(macro_.symmetry, [Symmetry::X, Symmetry::Y]);
    assert_eq!(lef::parse(&lef::write(&tech).unwrap()).unwrap(), tech);

    // PIN and OBS statements may stand between the properties.
    let pin = "PIN p PORT LAYER m ; RECT 0 0 1 1 ; END END p ";
    let obs = "OBS LAYER m ; RECT 0 0 1 1 ; END ";
    let together = format!(
        "{site}MACRO Cell {} {pin}{obs}END Cell END LIBRARY",
        body(&[0, 1, 2, 3, 4, 5])
    );
    let expected = lef::parse(&together).unwrap();
    assert_eq!(expected.macros[0].pins.len(), 1);
    assert_eq!(expected.macros[0].obstructions.len(), 1);
    let apart = format!(
        "{site}MACRO Cell SIZE 2 BY 2 ; {pin}ORIGIN 0 1 ; {obs}CLASS CORE ; FOREIGN A 0 0 N ; \
         SITE UnitRow ; SYMMETRY X Y ; END Cell END LIBRARY"
    );
    assert_eq!(lef::parse(&apart).unwrap(), expected);

    // Every statement but FOREIGN is refused a second time, wherever it
    // stands; FOREIGN repeats.
    for (keyword, text) in statements
        .iter()
        .filter(|(keyword, _)| *keyword != "FOREIGN")
    {
        let marked = format!(
            "{site}MACRO Cell {keyword} {text}⟦{keyword}⟧ {text}SITE UnitRow ; END Cell END LIBRARY"
        );
        let (source, span) = unmarked(&marked);
        let error = lef::parse(&source).unwrap_err();
        assert_eq!(error.message, format!("duplicate {keyword}"));
        assert_eq!(error.span.start..error.span.end, span, "{keyword}");
    }
    let source = format!(
        "{site}MACRO Cell FOREIGN A 0 0 N ; SIZE 2 BY 2 ; FOREIGN B -0.5 0.5 W ; END Cell \
         END LIBRARY"
    );
    let tech = lef::parse(&source).unwrap();
    assert_eq!(
        tech.macros[0].foreign,
        [
            foreign("A", Some((0, 0)), Some(Orientation::N)),
            foreign("B", Some((-50, 50)), Some(Orientation::W)),
        ]
    );
    assert_eq!(lef::parse(&lef::write(&tech).unwrap()).unwrap(), tech);
}

#[test]
fn malformed_macros_report_a_source_span() {
    let cases = [
        // Malformed block endings.
        (
            format!("{UNITS}{CELL}END ⟦other⟧ END LIBRARY"),
            "expected END Cell",
        ),
        (
            format!("{UNITS}{CELL}⟦⟧"),
            "expected a macro property or END",
        ),
        (
            format!("{UNITS}{CELL}END⟦⟧"),
            "expected a LEF/DEF identifier",
        ),
        (
            format!("{UNITS}{CELL}⟦MACRO⟧ Cell END LIBRARY"),
            "expected a macro property or END",
        ),
        (
            format!("{UNITS}{CELL}{PIN}PORT LAYER m ; RECT 0 0 1 1 ; END END ⟦q⟧ END Cell END LIBRARY"),
            "expected END p",
        ),
        (
            format!("{UNITS}{CELL}{PIN}⟦⟧"),
            "expected a pin property or END",
        ),
        (
            format!(
                "{UNITS}{CELL}{PIN}PORT LAYER m ; RECT ( 0 0 ) ( 1 1 ) ; END ⟦p⟧ END Cell END LIBRARY"
            ),
            "expected a pin property or END",
        ),
        (
            format!("{UNITS}{CELL}{PIN}PORT LAYER m ; RECT ( 0 0 ) ( 1 1 ) ; ⟦⟧"),
            "expected LAYER or END",
        ),
        (
            format!("{UNITS}{CELL}OBS LAYER m ; RECT ( 0 0 ) ( 1 1 ) ; ⟦⟧"),
            "expected LAYER or END",
        ),
        (
            format!(
                "{UNITS}{CELL}OBS LAYER m ; RECT ( 0 0 ) ( 1 1 ) ; END ⟦n⟧ END Cell END LIBRARY"
            ),
            "expected a macro property or END",
        ),
        (
            format!(
                "{UNITS}{CELL}{PIN}PORT LAYER m ; RECT ( 0 0 ) ( 1 1 ) ; END ⟦m⟧ END END p END Cell END LIBRARY"
            ),
            "expected a pin property or END",
        ),
        // Malformed size.
        (
            format!("{UNITS}MACRO Cell CLASS CORE ; SIZE 1 ⟦B⟧ 1 ; END Cell END LIBRARY"),
            "expected BY",
        ),
        (
            "MACRO Cell SIZE ⟦-1⟧ BY 2 ; END Cell END LIBRARY".into(),
            "MACRO SIZE width must be nonnegative",
        ),
        (
            "MACRO Cell SIZE 1 BY ⟦-2⟧ ; END Cell END LIBRARY".into(),
            "MACRO SIZE height must be nonnegative",
        ),
        // Invalid geometry coordinates.
        (
            format!(
                "{UNITS}{CELL}{PIN}PORT LAYER m ; RECT ( ⟦1..2⟧ 0 ) ( 1 1 ) ; END END p END Cell END LIBRARY"
            ),
            "expected a decimal distance in microns",
        ),
        (
            format!(
                "{UNITS}{CELL}{PIN}PORT LAYER m ; RECT ( ⟦0.00025⟧ 0 ) ( 1 1 ) ; END END p END Cell END LIBRARY"
            ),
            "distance lies between database units",
        ),
        (
            format!(
                "{UNITS}{CELL}OBS LAYER m ; POLYGON ( 0 0 ) ( 1 1 ) ( ⟦word⟧ 1 ) ; END END Cell END LIBRARY"
            ),
            "expected a decimal distance in microns",
        ),
        (
            format!("{UNITS}{CELL}OBS LAYER m ; RECT 0 0 ⟦)⟧ ( 1 1 ) ; END END Cell END LIBRARY"),
            "expected a decimal distance in microns",
        ),
        (
            format!("{UNITS}{CELL}OBS LAYER m ; RECT ( 0 0 ) ⟦;⟧ END END Cell END LIBRARY"),
            "expected a decimal distance in microns",
        ),
        (
            format!("{UNITS}{CELL}OBS LAYER m ; RECT ( 0 0 ) ( 1 1 ⟦END⟧ END Cell END LIBRARY"),
            "expected )",
        ),
        (
            format!("{UNITS}{CELL}OBS LAYER m ; RECT ( 0 0 ) ( 1 1 ) ⟦END⟧ END Cell END LIBRARY"),
            "expected ;",
        ),
        (
            format!(
                "{UNITS}{CELL}OBS LAYER m ; POLYGON ( 0 0 ) ( 1 1 ) ⟦;⟧ END END Cell END LIBRARY"
            ),
            "expected at least three points in a POLYGON",
        ),
        (
            format!("{UNITS}{CELL}OBS LAYER ⟦;⟧ END END Cell END LIBRARY"),
            "expected a LEF/DEF identifier",
        ),
        (
            format!("{UNITS}{CELL}{PIN}PORT LAYER m ; POLYGON 0 0 ⟦2⟧ 1 0 1 ; END END p END Cell END LIBRARY"),
            "POLYGON edge must be horizontal, vertical, or 45 degrees",
        ),
        (
            format!("{UNITS}{CELL}OBS LAYER m ; POLYGON 0 0 2 0 2 1 ⟦;⟧ END END Cell END LIBRARY"),
            "POLYGON closing edge must be horizontal, vertical, or 45 degrees",
        ),
        (
            format!("{UNITS}{CELL}OBS LAYER m ; POLYGON 0 0 2 0 2 ⟦;⟧ END END Cell END LIBRARY"),
            "expected a decimal distance in microns",
        ),
        (
            format!("{CELL}{PIN}PORT LAYER m ; ⟦POLYGON⟧ 0 0 0 0 0 0 ; END END p END Cell END LIBRARY"),
            "POLYGON must enclose a nonzero area",
        ),
        (
            format!("{CELL}OBS LAYER m ; ⟦POLYGON⟧ -1 1 0 0 1 -1 ; END END Cell END LIBRARY"),
            "POLYGON must enclose a nonzero area",
        ),
        (
            format!("{CELL}{PIN}PORT LAYER m ; ⟦RECT⟧ 1 -1 1 1 ; END END p END Cell END LIBRARY"),
            "RECT must enclose a nonzero area",
        ),
        (
            format!("{CELL}OBS LAYER m ; ⟦RECT⟧ -1 1 1 1 ; END END Cell END LIBRARY"),
            "RECT must enclose a nonzero area",
        ),
        // DBU overflow at 2000 DBUs per micron.
        (
            format!(
                "{UNITS}MACRO Cell CLASS CORE ; SIZE ⟦4611686018427387.904⟧ BY 1 ; END Cell END LIBRARY"
            ),
            "distance exceeds the signed 64-bit DBU range",
        ),
        (
            format!("{UNITS}MACRO Cell CLASS CORE ; ORIGIN 0 ⟦9e400⟧ ; SIZE 1 BY 1 ; END Cell END LIBRARY"),
            "distance exceeds the signed 64-bit DBU range",
        ),
        (
            format!(
                "{UNITS}{CELL}OBS LAYER m ; RECT ( ⟦4611686018427387.904⟧ 0 ) ( 1 1 ) ; END END Cell END LIBRARY"
            ),
            "distance exceeds the signed 64-bit DBU range",
        ),
        // Unsupported attributes and values are diagnostics, not silent drops.
        (
            format!("{UNITS}{CELL}⟦SOURCE⟧ USER ; END Cell END LIBRARY"),
            "expected a macro property or END",
        ),
        (
            format!(
                "{UNITS}{CELL}{PIN}PORT LAYER m ; ⟦VIA⟧ v ; END END p END Cell END LIBRARY"
            ),
            "expected RECT or POLYGON",
        ),
        (
            format!(
                "{UNITS}{CELL}{PIN}PORT LAYER m ⟦RECT⟧ ( 0 0 ) ( 1 1 ) ; END END p END Cell END LIBRARY"
            ),
            "expected ;",
        ),
        (
            format!("{UNITS}{CELL}SITE UnitRow ⟦N⟧ ; END Cell END LIBRARY"),
            "expected ;",
        ),
        (
            format!(
                "{UNITS}MACRO Cell CLASS CORE ; FOREIGN g 0 0 ⟦NE⟧ ; SIZE 1 BY 1 ; END Cell END LIBRARY"
            ),
            "unsupported orientation",
        ),
        (
            format!(
                "{UNITS}MACRO Cell CLASS CORE ; FOREIGN g ⟦N⟧ ; SIZE 1 BY 1 ; END Cell END LIBRARY"
            ),
            "expected a decimal distance in microns",
        ),
        (
            format!("{UNITS}MACRO Cell CLASS ⟦FOO⟧ ; SIZE 1 BY 1 ; END Cell END LIBRARY"),
            "unsupported macro class",
        ),
        (
            format!("{UNITS}MACRO Cell CLASS ENDCAP ⟦;⟧ SIZE 1 BY 1 ; END Cell END LIBRARY"),
            "expected PRE, POST, TOPLEFT, TOPRIGHT, BOTTOMLEFT or BOTTOMRIGHT",
        ),
        (
            format!("{UNITS}MACRO Cell CLASS ENDCAP ⟦MIDDLE⟧ ; SIZE 1 BY 1 ; END Cell END LIBRARY"),
            "expected PRE, POST, TOPLEFT, TOPRIGHT, BOTTOMLEFT or BOTTOMRIGHT",
        ),
        (
            format!("{UNITS}MACRO Cell CLASS ENDCAP ⟦BOTLEFT⟧ ; SIZE 1 BY 1 ; END Cell END LIBRARY"),
            "expected PRE, POST, TOPLEFT, TOPRIGHT, BOTTOMLEFT or BOTTOMRIGHT",
        ),
        (
            format!("{UNITS}MACRO Cell CLASS ENDCAP ⟦BOTRIGHT⟧ ; SIZE 1 BY 1 ; END Cell END LIBRARY"),
            "expected PRE, POST, TOPLEFT, TOPRIGHT, BOTTOMLEFT or BOTTOMRIGHT",
        ),
        (
            format!("{UNITS}MACRO Cell CLASS CORE ⟦FOO⟧ ; SIZE 1 BY 1 ; END Cell END LIBRARY"),
            "expected SPACER, WELLTAP, ANTENNACELL, TIEHIGH or TIELOW",
        ),
        (
            format!("{UNITS}MACRO Cell CLASS CORE SPACER ⟦EXTRA⟧ ; SIZE 1 BY 1 ; END Cell END LIBRARY"),
            "expected ;",
        ),
        (
            format!("{UNITS}{CELL}PIN p DIRECTION ⟦NORTH⟧ ; END p END Cell END LIBRARY"),
            "unsupported pin direction",
        ),
        (
            format!("{UNITS}{CELL}PIN p DIRECTION INPUT ; USE ⟦FOO⟧ ; END p END Cell END LIBRARY"),
            "unsupported pin use",
        ),
        (
            format!("{UNITS}{CELL}SYMMETRY ⟦Z⟧ ; END Cell END LIBRARY"),
            "expected X, Y or R90",
        ),
        // Duplicates and ordering.
        (
            format!("{UNITS}{CELL}END Cell MACRO ⟦Cell⟧ CLASS CORE ; SIZE 1 BY 1 ; END Cell END LIBRARY"),
            "duplicate MACRO Cell",
        ),
        (
            format!("{UNITS}{CELL}{PIN}PORT LAYER m ; RECT 0 0 1 1 ; END END p PIN ⟦p⟧ DIRECTION INPUT ; END p END Cell END LIBRARY"),
            "duplicate PIN p",
        ),
        (
            format!("{UNITS}{CELL}OBS LAYER m ; RECT ( 0 0 ) ( 1 1 ) ; END OBS LAYER ⟦;⟧ END END Cell END LIBRARY"),
            "expected a LEF/DEF identifier",
        ),
        (
            format!("{UNITS}MACRO Cell CLASS CORE ; ⟦CLASS⟧ BLOCK ; SIZE 1 BY 1 ; END Cell END LIBRARY"),
            "duplicate CLASS",
        ),
        (
            format!("{UNITS}{CELL}END Cell ⟦UNITS⟧ DATABASE MICRONS 2000 ; END UNITS END LIBRARY"),
            "UNITS must occur once, before geometry",
        ),
        (
            String::from(
                "MACRO Cell CLASS CORE ; SIZE 1 BY 1 ; END Cell ⟦UNITS⟧ DATABASE MICRONS 2000 ; END UNITS END LIBRARY",
            ),
            "UNITS must occur once, before geometry",
        ),
    ];
    let unsupported_uses = ["TIEOFF", "RESET", "SCAN"].map(|purpose| {
        (
            format!("{UNITS}{CELL}PIN p USE ⟦{purpose}⟧ ; END p END Cell END LIBRARY"),
            "unsupported pin use",
        )
    });
    for (marked, message) in cases.into_iter().chain(unsupported_uses) {
        let (source, span) = unmarked(&marked);
        let error = lef::parse(&source).unwrap_err();
        assert_eq!(error.message, message, "{source}");
        assert_eq!(error.span.start..error.span.end, span, "{source}: {error}");
    }
}

#[test]
fn empty_macro_geometry_reports_where_content_is_missing() {
    let cases = [
        ("PIN p ⟦END⟧ p", "missing PORT before END"),
        ("PIN p PORT ⟦END⟧ END p", "expected LAYER before END"),
        ("OBS ⟦END⟧", "expected LAYER before END"),
        (
            "PIN p PORT LAYER m ; ⟦END⟧ END p",
            "expected RECT or POLYGON",
        ),
        ("OBS LAYER m ; ⟦END⟧", "expected RECT or POLYGON"),
        (
            "OBS LAYER m ; ⟦LAYER⟧ n ; RECT 0 0 1 1 ; END",
            "expected RECT or POLYGON",
        ),
        (
            "OBS LAYER m ; RECT 0 0 1 1 ; END OBS ⟦END⟧",
            "expected LAYER before END",
        ),
    ];
    for (body, message) in cases {
        let (source, span) = unmarked(&format!("{UNITS}{CELL}{body} END Cell END LIBRARY"));
        let error = lef::parse(&source).unwrap_err();
        assert_eq!(error.message, message, "{source}");
        assert_eq!(error.span.start..error.span.end, span, "{source}: {error}");
    }
}

#[test]
fn coordinates_overflow_at_the_declared_scale() {
    let body = "MACRO Cell CLASS CORE ; SIZE 46116860184273879.04 BY 1 ; END Cell END LIBRARY";
    let coarse = lef::parse(&format!("UNITS DATABASE MICRONS 100 ; END UNITS {body}")).unwrap();
    assert_eq!(
        coarse.macros[0].size,
        Some((4_611_686_018_427_387_904, 100))
    );
    let source = format!("UNITS DATABASE MICRONS 2000 ; END UNITS {body}");
    let error = lef::parse(&source).unwrap_err();
    assert_eq!(
        error.message,
        "distance exceeds the signed 64-bit DBU range"
    );
    assert_eq!(
        &source[error.span.start..error.span.end],
        "46116860184273879.04"
    );
}

#[test]
fn every_truncated_macro_fixture_prefix_is_rejected_or_complete() {
    let complete = lef::parse(FIXTURE).unwrap();
    for (end, _) in FIXTURE.char_indices() {
        let prefix = &FIXTURE[..end];
        match lef::parse(prefix) {
            Ok(tech) => assert_eq!(tech, complete),
            Err(error) => assert!(
                prefix.get(error.span.start..error.span.end).is_some(),
                "{error}"
            ),
        }
    }
}

#[test]
fn technology_only_libraries_still_round_trip() {
    let tech = lef::parse(include_str!("fixtures/technology.lef")).unwrap();
    assert!(tech.macros.is_empty());
    let emitted = lef::write(&tech).unwrap();
    let reparsed = lef::parse(&emitted).unwrap();
    assert_eq!(reparsed, tech);
    assert_eq!(lef::write(&reparsed).unwrap(), emitted);
}

#[test]
fn macros_and_technology_vias_share_a_library() {
    let mut tech = lef::parse(include_str!("fixtures/technology.lef")).unwrap();
    tech.macros = lef::parse(FIXTURE).unwrap().macros;
    let emitted = lef::write(&tech).unwrap();
    assert!(emitted.contains("END UnitRow\nMACRO Inv\n"));
    assert_eq!(lef::parse(&emitted).unwrap(), tech);
}

#[test]
fn writer_refuses_models_the_reader_would_reject() {
    let tech = lef::parse(FIXTURE).unwrap();
    for name in ["two words", ";", "#x", ""] {
        let mut broken = tech.clone();
        broken.macros[0].name = name.into();
        assert_eq!(
            lef::write(&broken),
            Err(WriteError::InvalidName(name.into()))
        );
    }
    for index in 1..4 {
        let mut broken = tech.clone();
        broken.macros[0].pins[index].name = "bad pin".into();
        assert_eq!(
            lef::write(&broken),
            Err(WriteError::InvalidName("bad pin".into()))
        );
    }
    let mut broken = tech.clone();
    broken.macros[0].site = Some("bad site".into());
    assert_eq!(
        lef::write(&broken),
        Err(WriteError::InvalidName("bad site".into()))
    );
    let mut broken = tech.clone();
    broken.macros[0].foreign[1].name = "bad cell".into();
    assert_eq!(
        lef::write(&broken),
        Err(WriteError::InvalidName("bad cell".into()))
    );
    let mut broken = tech.clone();
    broken.macros[0].foreign[1].origin = None;
    assert_eq!(
        lef::write(&broken),
        Err(WriteError::OrientationWithoutOrigin)
    );
    let mut broken = tech.clone();
    broken.macros[0].obstructions[1].layer = "bad layer".into();
    assert_eq!(
        lef::write(&broken),
        Err(WriteError::InvalidName("bad layer".into()))
    );
    let mut broken = tech.clone();
    broken.macros[0].pins[1].ports[0].geometry[1].shapes[0] = Shape::Polygon(vec![(0, 0), (1, 1)]);
    assert_eq!(lef::write(&broken), Err(WriteError::DegeneratePolygon));
    let mut broken = tech.clone();
    broken.macros[1].obstructions[0].shapes[0] = Shape::Polygon(vec![]);
    assert_eq!(lef::write(&broken), Err(WriteError::DegeneratePolygon));
    for points in [vec![(0, 0), (2, 1), (0, 1)], vec![(0, 0), (2, 0), (2, 1)]] {
        let mut broken = tech.clone();
        broken.macros[1].obstructions[0].shapes[0] = Shape::Polygon(points);
        assert_eq!(lef::write(&broken), Err(WriteError::InvalidPolygonEdge));
    }
    let mut broken = tech.clone();
    broken.macros.push(tech.macros[0].clone());
    assert_eq!(
        lef::write(&broken),
        Err(WriteError::DuplicateMacro("Inv".into()))
    );

    let mut broken = tech.clone();
    broken.macros[0].pins.push(tech.macros[0].pins[0].clone());
    assert_eq!(
        lef::write(&broken),
        Err(WriteError::DuplicatePin("A".into()))
    );

    let mut valid = tech.clone();
    valid.macros[1].pins.push(tech.macros[0].pins[0].clone());
    assert_eq!(lef::parse(&lef::write(&valid).unwrap()).unwrap(), valid);
}

#[test]
fn writer_refuses_empty_pin_and_obstruction_geometry() {
    let tech = lef::parse(FIXTURE).unwrap();
    let mut broken = tech.clone();
    broken.macros[0].pins[0].ports.clear();
    assert_eq!(
        lef::write(&broken),
        Err(WriteError::PinWithoutPort("A".into()))
    );

    let mut broken = tech.clone();
    broken.macros[0].pins[1].ports[1].geometry.clear();
    assert_eq!(lef::write(&broken), Err(WriteError::EmptyPort("ZN".into())));

    let mut broken = tech.clone();
    let layer = &mut broken.macros[0].pins[0].ports[0].geometry[0];
    layer.shapes.clear();
    let error = WriteError::EmptyLayerGeometry(layer.layer.clone());
    assert_eq!(lef::write(&broken), Err(error));

    let mut broken = tech;
    let layer = &mut broken.macros[0].obstructions[1];
    layer.shapes.clear();
    let error = WriteError::EmptyLayerGeometry(layer.layer.clone());
    assert_eq!(lef::write(&broken), Err(error));
}

#[test]
fn writer_rejects_negative_macro_dimensions() {
    let mut tech = lef::parse("MACRO Cell END Cell END LIBRARY").unwrap();
    for (size, dimension) in [((-1, 2), "width"), ((1, -2), "height")] {
        tech.macros[0].size = Some(size);
        assert_eq!(
            lef::write(&tech),
            Err(WriteError::NegativeMacroDimension(dimension))
        );
    }
}

#[test]
fn writer_rejects_zero_area_macro_shapes() {
    let tech = lef::parse(FIXTURE).unwrap();
    for (shape, keyword) in [
        (rect(-1, 1, 1, 1), "RECT"),
        (rect(1, -1, 1, 1), "RECT"),
        (Shape::Polygon(vec![(0, 0); 3]), "POLYGON"),
        (Shape::Polygon(vec![(-1, 1), (0, 0), (1, -1)]), "POLYGON"),
    ] {
        let mut pin = tech.clone();
        pin.macros[0].pins[0].ports[0].geometry[0].shapes[0] = shape.clone();
        let mut obs = tech.clone();
        obs.macros[0].obstructions[0].shapes[0] = shape;
        for model in [pin, obs] {
            assert_eq!(lef::write(&model), Err(WriteError::ZeroAreaShape(keyword)));
        }
    }
}

#[test]
fn polygon_edges_can_span_the_entire_dbu_range() {
    let mut tech = lef::parse(FIXTURE).unwrap();
    tech.macros[1].obstructions[0].shapes[0] = Shape::Polygon(vec![
        (i64::MIN, i64::MIN),
        (i64::MAX, i64::MIN),
        (i64::MAX, i64::MAX),
    ]);
    assert_eq!(lef::parse(&lef::write(&tech).unwrap()).unwrap(), tech);
}

#[test]
fn polygon_area_is_exact_across_signed_overflow() {
    // This L has area 2^127 DBU². Twice its area wraps to zero in 128 bits.
    let s = 1_i64 << 62;
    let mut vertices = vec![
        (-2 * s, -2 * s),
        (s, -2 * s),
        (s, 0),
        (0, 0),
        (0, s),
        (-2 * s, s),
    ];
    let mut tech = lef::parse(FIXTURE).unwrap();
    for _ in 0..2 {
        tech.macros[0].obstructions[0].shapes[0] = Shape::Polygon(vertices.clone());
        assert_eq!(lef::parse(&lef::write(&tech).unwrap()).unwrap(), tech);
        vertices.reverse();
    }

    // Retracing that same boundary cancels the entire signed area.
    vertices.extend(vertices.clone().into_iter().rev());
    tech.macros[0].obstructions[0].shapes[0] = Shape::Polygon(vertices);
    assert_eq!(lef::write(&tech), Err(WriteError::ZeroAreaShape("POLYGON")));
}

struct Lcg(u64);

impl Lcg {
    fn below(&mut self, bound: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as usize % bound
    }
}

#[test]
fn token_mutations_never_panic_and_preserve_round_trips() {
    let seeds = [
        lef::write(&lef::parse(FIXTURE).unwrap()).unwrap(),
        String::from(
            "MACRO a CLASS CORE ; SIZE 1 BY 1 ; PIN p DIRECTION INPUT ; PORT \
             LAYER m ; RECT ( 0 0 ) ( 1 1 ) ; \
             LAYER n ; POLYGON ( 0 0 ) ( 1 0 ) ( 0 1 ) ; \
             END END p \
             OBS LAYER m ; RECT ( 0 0 ) ( 1 1 ) ; LAYER n ; RECT ( 0 0 ) ( 1 1 ) ; END \
             END a END LIBRARY",
        ),
        String::from(
            "UNITS DATABASE MICRONS 1000 ; END UNITS \
             MACRO a CLASS BLOCK ; FOREIGN g 0.5 -0.5 FS ; ORIGIN 0.25 0.75 ; SIZE 2 BY 3 ; \
             SYMMETRY R90 ; SITE row ; \
             PIN p DIRECTION FEEDTHRU ; USE SIGNAL ; \
             PORT LAYER m ; RECT ( 0 0 ) ( 1 1 ) ; RECT ( 2 2 ) ( 3 3 ) ; END \
             PORT LAYER n ; POLYGON ( 0 0 ) ( 1 0 ) ( 1 1 ) ( 0 1 ) ; END \
             END p \
             OBS LAYER m ; RECT ( -1 -1 ) ( 4 4 ) ; END \
             END a END LIBRARY",
        ),
    ];
    assert!(seeds.iter().all(|seed| lef::parse(seed).is_ok()));
    const VOCAB: [&str; 20] = [
        "MACRO",
        "PIN",
        "PORT",
        "OBS",
        "END",
        "LAYER",
        "RECT",
        "POLYGON",
        "(",
        ")",
        "0",
        ";",
        "CLASS",
        "SIZE",
        "DIRECTION",
        "INPUT",
        "FOREIGN",
        "a",
        "m",
        "1..2",
    ];
    let mut rng = Lcg(0x5eed_1234_5678_9abc);
    let (mut accepted, mut rejected) = (0, 0);
    for _ in 0..5_000 {
        let mut tokens: Vec<&str> = seeds[rng.below(seeds.len())].split_whitespace().collect();
        for _ in 0..rng.below(4) {
            if tokens.is_empty() {
                break;
            }
            match rng.below(6) {
                0 => {
                    tokens.remove(rng.below(tokens.len()));
                }
                1 => {
                    let at = rng.below(tokens.len());
                    tokens.insert(at, tokens[at]);
                }
                2 => {
                    let at = rng.below(tokens.len());
                    tokens[at] = VOCAB[rng.below(VOCAB.len())];
                }
                3 => {
                    let at = rng.below(tokens.len() + 1);
                    tokens.insert(at, VOCAB[rng.below(VOCAB.len())]);
                }
                4 if tokens.len() > 1 => {
                    let at = rng.below(tokens.len() - 1);
                    tokens.swap(at, at + 1);
                }
                _ => {
                    let first = rng.below(tokens.len());
                    let last = (first + 1 + rng.below(5)).min(tokens.len());
                    tokens.drain(first..last);
                }
            }
        }
        let source = tokens.join(" ");
        match lef::parse(&source) {
            Ok(tech) => {
                accepted += 1;
                let emitted = lef::write(&tech).unwrap();
                assert_eq!(lef::parse(&emitted).unwrap(), tech, "{source}");
            }
            Err(error) => {
                rejected += 1;
                assert!(
                    source.get(error.span.start..error.span.end).is_some(),
                    "{error}: {source}"
                );
            }
        }
    }
    assert!(
        accepted > 500 && rejected > 1_000,
        "accepted {accepted}, rejected {rejected}"
    );
}
