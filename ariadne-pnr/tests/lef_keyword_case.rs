use ariadne_pnr::lef::{self, CoreSubclass, EndcapSubclass, LayerKind, MacroClass, PinDirection};

const TECHNOLOGY: &str = include_str!("fixtures/technology.lef");
const MACROS: &str = include_str!("fixtures/macros.lef");
const LAYERS: &str = "LAYER Bottom TYPE MASTERSLICE ; END Bottom
                      LAYER Cut TYPE CUT ; END Cut
                      LAYER Top TYPE ROUTING ; DIRECTION VERTICAL ; PITCH 1 ; WIDTH 0.1 ; END Top";
const COMPLEMENT: &str =
    "LAYER Diag45 TYPE ROUTING ; DIRECTION DIAG45 ; PITCH 1 ; WIDTH 0.1 ; END Diag45
    LAYER Diag135 TYPE ROUTING ; DIRECTION DIAG135 ; PITCH 1 ; WIDTH 0.1 ; END Diag135
    MACRO Ring CLASS RING ; SIZE 1 BY 1 ; END Ring
    MACRO Pad CLASS PAD ; SIZE 1 BY 1 ; END Pad
    MACRO Tristate CLASS CORE ; SIZE 1 BY 1 ;
      PIN Q DIRECTION OUTPUT TRISTATE ; USE SIGNAL ;
        PORT LAYER Diag45 ; RECT 0 0 1 1 ; END
      END Q
    END Tristate
    MACRO Turns CLASS CORE ;
      FOREIGN g 0 0 S ; FOREIGN g 0 0 E ; FOREIGN g 0 0 FN ; FOREIGN g 0 0 FS ; FOREIGN g 0 0 FE ;
      SIZE 1 BY 1 ;
    END Turns
    END LIBRARY";
/// The macro classes with a subclass and the statements a cell file omits.
const OMITTED: &str = "LAYER Bottom TYPE MASTERSLICE ; END Bottom
    LAYER Top TYPE ROUTING ; DIRECTION VERTICAL ; PITCH 1 ; WIDTH 0.1 ; END Top
    VERSION 5.7 ;
    NOWIREEXTENSIONATPIN ON ;
    DIVIDERCHAR \"/\" ;
    MACRO Filler CLASS CORE SPACER ; SIZE 1 BY 1 ; END Filler
    MACRO Tap CLASS CORE WELLTAP ; SIZE 1 BY 1 ; END Tap
    MACRO Diode CLASS CORE ANTENNACELL ; SIZE 1 BY 1 ;
      PIN D DIRECTION INPUT ; ANTENNAGATEAREA 0.1 LAYER Top ; ANTENNADIFFAREA 0.2 ; SHAPE ABUTMENT ;
        NETEXPR \"gate D\" ;
        PORT LAYER Top ; RECT 0 0 1 1 ; END
      END D
    END Diode
    MACRO High CLASS CORE TIEHIGH ; SIZE 1 BY 1 ; END High
    MACRO Low CLASS CORE TIELOW ; SIZE 1 BY 1 ; END Low
    MACRO End CLASS ENDCAP PRE ; SIZE 1 BY 1 ; END End
    END LIBRARY";

const COLLIDING: &str = "LAYER Bottom TYPE MASTERSLICE ; END Bottom
    LAYER cut TYPE CUT ; END cut
    LAYER Top TYPE ROUTING ; DIRECTION VERTICAL ; PITCH 1 ; WIDTH 0.1 ; END Top
    SITE core CLASS CORE ; SIZE 1 BY 1 ; END core
    VIA via LAYER Top ; RECT 0 0 1 1 ; LAYER cut ; RECT 0 0 1 1 ; LAYER Bottom ; RECT 0 0 1 1 ; END via
    VIARULE rule GENERATE LAYER Top ; ENCLOSURE 0.1 0.1 ; LAYER Bottom ; ENCLOSURE 0.1 0.1 ; LAYER cut RECT 0 0 1 1 ; SPACING 2 BY 2 ; END rule
    MACRO macro CLASS CORE ; SIZE 1 BY 1 ;
      PIN input DIRECTION INPUT ; PORT LAYER Top ; RECT 0 0 1 1 ; END
    END input
    END macro
    END LIBRARY";

const KEYWORDS: &str = "VERSION UNITS DATABASE MICRONS END LIBRARY MANUFACTURINGGRID \
    LAYER TYPE ROUTING CUT MASTERSLICE OVERLAP DIRECTION HORIZONTAL VERTICAL DIAG45 DIAG135 \
    PITCH WIDTH OFFSET SPACING CENTERTOCENTER SAMENET ENCLOSURE ABOVE BELOW EXCEPTEXTRACUT \
    LENGTH SITE CLASS CORE SIZE BY SYMMETRY X Y R90 VIA DEFAULT RESISTANCE RECT POLYGON MASK \
    VIARULE GENERATE TO MACRO FOREIGN ORIGIN PIN OBS INPUT OUTPUT TRISTATE INOUT FEEDTHRU USE \
    SIGNAL ANALOG POWER GROUND CLOCK PORT COVER RING BLOCK PAD N W S E FN FW FS FE \
    NOWIREEXTENSIONATPIN ON ANTENNAGATEAREA ANTENNADIFFAREA SHAPE ABUTMENT NETEXPR \
    SPACER WELLTAP ANTENNACELL TIEHIGH TIELOW ENDCAP PRE";

fn mixed_case(word: &str) -> String {
    let mut letters = 0;
    word.chars()
        .map(|c| {
            if !c.is_ascii_alphabetic() {
                return c;
            }
            letters += 1;
            if letters % 2 == 1 {
                c.to_ascii_lowercase()
            } else {
                c.to_ascii_uppercase()
            }
        })
        .collect()
}

/// `source` with each keyword re-spelled by `recase`. Every other word keeps
/// its spelling.
fn recase_keywords(source: &str, recase: impl Fn(&str) -> String) -> String {
    source
        .split_inclusive(char::is_whitespace)
        .map(|piece| {
            let word = piece.trim_end();
            if KEYWORDS.split_whitespace().any(|keyword| keyword == word) {
                recase(word) + &piece[word.len()..]
            } else {
                piece.to_string()
            }
        })
        .collect()
}

#[test]
fn every_keyword_appears_in_a_source_that_is_recased() {
    let words: Vec<_> = [TECHNOLOGY, MACROS, COMPLEMENT, COLLIDING, OMITTED]
        .iter()
        .flat_map(|source| source.split_whitespace())
        .collect();
    for keyword in KEYWORDS.split_whitespace() {
        assert!(words.contains(&keyword), "{keyword} is never recased");
    }
}

#[test]
fn keywords_parse_in_any_ascii_case() {
    for source in [TECHNOLOGY, MACROS, COMPLEMENT] {
        let upper = lef::parse(source).unwrap();
        for recased in [
            recase_keywords(source, str::to_ascii_lowercase),
            recase_keywords(source, mixed_case),
        ] {
            assert_ne!(recased, source);
            let tech = lef::parse(&recased).unwrap();
            assert_eq!(tech, upper, "{recased}");
            assert_eq!(lef::write(&tech).unwrap(), lef::write(&upper).unwrap());
            assert_eq!(lef::parse(&lef::write(&tech).unwrap()).unwrap(), tech);
        }
    }
}

#[test]
fn cell_file_keywords_and_classes_parse_in_any_ascii_case() {
    let upper = lef::parse(OMITTED).unwrap();
    assert_eq!(upper.omitted.statements(), 6);
    for recased in [
        recase_keywords(OMITTED, str::to_ascii_lowercase),
        recase_keywords(OMITTED, mixed_case),
    ] {
        assert_ne!(recased, OMITTED);
        let tech = lef::parse(&recased).unwrap();
        assert_eq!(tech, upper, "{recased}");
    }
    let classes: Vec<_> = upper
        .macros
        .iter()
        .map(|mac| (mac.name.as_str(), mac.class))
        .collect();
    assert_eq!(
        classes,
        [
            ("Filler", MacroClass::Core(Some(CoreSubclass::Spacer))),
            ("Tap", MacroClass::Core(Some(CoreSubclass::Welltap))),
            ("Diode", MacroClass::Core(Some(CoreSubclass::Antennacell))),
            ("High", MacroClass::Core(Some(CoreSubclass::Tiehigh))),
            ("Low", MacroClass::Core(Some(CoreSubclass::Tielow))),
            ("End", MacroClass::Endcap(EndcapSubclass::Pre)),
        ]
    );
    for kind in upper.omitted.kinds() {
        assert_eq!(&OMITTED[kind.first.start..kind.first.end], kind.keyword);
    }
}

#[test]
fn lowercase_library_parses_like_its_uppercase_twin() {
    let source = "version 5.8 ;\nunits\n  database microns 2000 ;\nend units\nend library\n";
    let tech = lef::parse(source).unwrap();
    assert_eq!(tech.scale.dbu_per_micron(), 2000);
    assert_eq!(lef::parse(&source.to_ascii_uppercase()).unwrap(), tech);
}

#[test]
fn identifiers_keep_their_spelling_when_they_spell_a_keyword() {
    for recased in [
        recase_keywords(COLLIDING, str::to_ascii_lowercase),
        recase_keywords(COLLIDING, mixed_case),
    ] {
        let tech = lef::parse(&recased).unwrap();
        assert_eq!(tech, lef::parse(COLLIDING).unwrap(), "{recased}");
        let layers: Vec<_> = tech.layers.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(layers, ["Bottom", "cut", "Top"]);
        assert!(matches!(tech.layers[1].kind, LayerKind::Cut(_)));
        assert_eq!(tech.sites[0].name, "core");
        assert_eq!(tech.vias[0].name, "via");
        assert_eq!(tech.vias[0].layers[1].name, "cut");
        assert_eq!(tech.via_rules[0].name, "rule");
        assert_eq!(tech.via_rules[0].cut.name, "cut");
        assert_eq!(tech.macros[0].name, "macro");
        assert_eq!(tech.macros[0].pins[0].name, "input");
        assert_eq!(tech.macros[0].pins[0].direction, PinDirection::Input);
        assert_eq!(lef::parse(&lef::write(&tech).unwrap()).unwrap(), tech);
    }
}

#[test]
fn macro_statements_are_read_in_any_order_whatever_the_keyword_case() {
    let source = "MACRO Cell sIzE 1 BY 1 ; origin 0 0 ; END Cell END LIBRARY";
    let tech = lef::parse(source).unwrap();
    assert_eq!(tech.macros[0].size, Some((100, 100)));
    assert_eq!(tech.macros[0].origin, (0, 0));

    // A second statement is still refused, whatever its case: the diagnostic
    // repeats the spelling the source used.
    let source = "MACRO Cell CLASS core ; SIZE 1 BY 1 ; cLaSs BLOCK ; END Cell END LIBRARY";
    let error = lef::parse(source).unwrap_err();
    assert_eq!(error.message, "duplicate cLaSs");
    assert_eq!(&source[error.span.start..error.span.end], "cLaSs");
}

#[test]
fn end_terminators_match_the_keyword_in_any_case_and_names_exactly() {
    for units in ["END UNITS", "end units", "eNd uNiTs"] {
        for library in ["END LIBRARY", "end library", "EnD LiBrArY"] {
            let source = format!("UNITS DATABASE MICRONS 2000 ; {units} {library}");
            assert_eq!(lef::parse(&source).unwrap().scale.dbu_per_micron(), 2000);
        }
    }
    let statements = [
        "LAYER {n} TYPE OVERLAP ; EnD {e}",
        "SITE {n} CLASS CORE ; SIZE 1 BY 1 ; end {e}",
        "VIA {n} LAYER Top ; RECT 0 0 1 1 ; LAYER Cut ; RECT 0 0 1 1 ; LAYER Bottom ; RECT 0 0 1 1 ; eNd {e}",
        "VIARULE {n} GENERATE LAYER Top ; ENCLOSURE 0.1 0.1 ; LAYER Bottom ; ENCLOSURE 0.1 0.1 ; LAYER Cut ; RECT 0 0 1 1 ; SPACING 2 BY 2 ; END {e}",
        "MACRO {n} CLASS CORE ; SIZE 1 BY 1 ; END {e}",
        "MACRO Cell CLASS CORE ; SIZE 1 BY 1 ; PIN {n} PORT LAYER m ; RECT 0 0 1 1 ; END END {e} END Cell",
    ];
    for statement in statements {
        let name = "Mixed_Name";
        let source = format!(
            "{LAYERS} {} END LIBRARY",
            statement.replace("{n}", name).replace("{e}", name)
        );
        assert!(lef::parse(&source).is_ok(), "{source}");
        for other in ["mixed_name", "MIXED_NAME"] {
            let source = format!(
                "{LAYERS} {} END LIBRARY",
                statement.replace("{n}", name).replace("{e}", other)
            );
            let error = lef::parse(&source).unwrap_err();
            assert_eq!(error.message, format!("expected END {name}"), "{source}");
            let end = source.rfind(other).unwrap();
            assert_eq!(error.span.start..error.span.end, end..end + other.len());
        }
    }
}

#[test]
fn the_reserved_via_rule_name_is_reserved_in_any_case() {
    let rule = "VIARULE {n} GENERATE LAYER Top ; ENCLOSURE 0.1 0.1 ; LAYER Bottom ; ENCLOSURE 0.1 0.1 ; LAYER Cut ; RECT 0 0 1 1 ; SPACING 2 BY 2 ; END {n}";
    for name in ["DEFAULT", "default", "Default", "dEfAuLt"] {
        let source = format!("{LAYERS} {} END LIBRARY", rule.replace("{n}", name));
        let error = lef::parse(&source).unwrap_err();
        assert_eq!(error.message, "DEFAULT is reserved for a via rule name");
        let start = source.rfind("VIARULE").unwrap() + "VIARULE ".len();
        assert_eq!(error.span.start..error.span.end, start..start + name.len());
    }
    let source = format!("{LAYERS} {} END LIBRARY", rule.replace("{n}", "Rule"));
    assert_eq!(lef::parse(&source).unwrap().via_rules[0].name, "Rule");
}
