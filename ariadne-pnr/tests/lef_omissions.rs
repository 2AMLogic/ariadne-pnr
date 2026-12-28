//! Standard LEF statements outside the model. The reader consumes each one
//! through its own terminator, counts it in `Technology::omitted` and keeps
//! the modelled fields around it. Statement grammar: *LEF/DEF 5.8 Language
//! Reference*, “LEF Syntax”, sections “Bus Bit Characters”, “Clearance
//! Measure”, “Divider Character”, “No Wire Extension At Pin”, “Property
//! Definitions”, “Units”, “Use Min Spacing”, “Version”, “Via”, “Layer (Cut)”,
//! “Layer (Masterslice or Overlap)”, “Layer (Routing)” and “Macro Pin”;
//! quoted strings per “Character Information”.

use ariadne_pnr::diagnostic::Span;
use ariadne_pnr::lef::OmissionContext::{
    CutLayer, Library, MacroPin, MastersliceLayer, OverlapLayer, RoutingLayer, Units, Via,
};
use ariadne_pnr::lef::{
    self, CoreSubclass, EndcapSubclass, LayerGeometry, LayerKind, MacroClass, Ohms, Omission,
    OmissionContext, OmissionInput, Omissions, PinDirection, PinUse, Shape, SpacingRow, WriteError,
};

const RULES: &str = include_str!("fixtures/technology_rules.lef");
const MODELLED: &str = include_str!("fixtures/technology_rules_modelled.lef");

/// `(context, keyword, count, text that opens the first occurrence)`.
type Expected = (OmissionContext, &'static str, usize, &'static str);

fn omission(source: &str, (context, keyword, count, opening): Expected) -> Omission {
    omission_in(
        OmissionInput::Technology,
        source,
        (context, keyword, count, opening),
    )
}

/// The entry the reader lists for `kind` in `input`.
fn omission_in(
    input: OmissionInput,
    source: &str,
    (context, keyword, count, opening): Expected,
) -> Omission {
    assert!(opening.starts_with(keyword), "{opening:?}");
    let start = source
        .find(opening)
        .unwrap_or_else(|| panic!("{opening:?} is not in the source"));
    Omission {
        input,
        context,
        keyword,
        count,
        first: Span {
            start,
            end: start + keyword.len(),
        },
    }
}

/// The entries of `record` that belong to `input`, in its order.
fn input_kinds(record: &Omissions, input: OmissionInput) -> Vec<Omission> {
    record
        .kinds()
        .iter()
        .filter(|kind| kind.input == input)
        .cloned()
        .collect()
}

/// The library with its record of omissions set aside.
fn modelled(mut tech: lef::Technology) -> lef::Technology {
    tech.omitted = Omissions::default();
    tech
}

fn assert_error_at(source: &str, offending: &str) -> String {
    let error = lef::parse(source).unwrap_err();
    let start = if offending.is_empty() {
        source.len()
    } else {
        source
            .find(offending)
            .unwrap_or_else(|| panic!("{offending:?} is not in the source"))
    };
    let token = offending.split_whitespace().next().unwrap_or("");
    assert_eq!(
        error.span.start..error.span.end,
        start..start + token.len(),
        "{source}: {error}"
    );
    error.message
}

/// A complete library with `statement` written in the block `slot` names.
/// Modelled statements follow every slot.
fn library(slot: OmissionContext, statement: &str) -> String {
    let at = |context| if context == slot { statement } else { "" };
    format!(
        "VERSION 5.8 ; {library}
         UNITS {units} DATABASE MICRONS 1000 ; END UNITS
         MANUFACTURINGGRID 0.005 ;
         LAYER Sub TYPE MASTERSLICE ; {masterslice} END Sub
         LAYER Hole TYPE CUT ; {cut} WIDTH 0.2 ; SPACING 0.25 ; ENCLOSURE 0.05 0.1 ; END Hole
         LAYER Wire TYPE ROUTING ; DIRECTION VERTICAL ; PITCH 0.5 ; {routing} WIDTH 0.2 ;
           SPACING 0.2 ; OFFSET 0.25 ; END Wire
         LAYER Over TYPE OVERLAP ; {overlap} END Over
         VIA Link RESISTANCE 2.5 ; LAYER Sub ; RECT 0 0 1 1 ; LAYER Hole ; RECT 0 0 1 1 ;
           LAYER Wire ; RECT 0 0 1 1 ; {via} END Link
         SITE Row CLASS CORE ; SIZE 0.5 BY 4 ; END Row
         MACRO Cell CLASS CORE ; SIZE 0.5 BY 4 ; SITE Row ;
           PIN p DIRECTION INPUT ; USE SIGNAL ; {pin} PORT LAYER Wire ; RECT 0 0 0.1 0.1 ; END
           END p
           OBS LAYER Wire ; RECT 0 0 0.5 4 ; END
         END Cell
         END LIBRARY",
        library = at(Library),
        units = at(Units),
        masterslice = at(MastersliceLayer),
        cut = at(CutLayer),
        routing = at(RoutingLayer),
        overlap = at(OverlapLayer),
        via = at(Via),
        pin = at(MacroPin),
    )
}

const LIBRARY_STATEMENTS: &[&str] = &[
    "BUSBITCHARS \"[]\" ;",
    "DIVIDERCHAR \"/\" ;",
    "CLEARANCEMEASURE MAXXY ;",
    "CLEARANCEMEASURE EUCLIDEAN ;",
    "NOWIREEXTENSIONATPIN ON ;",
    "NOWIREEXTENSIONATPIN OFF ;",
    "USEMINSPACING OBS ON ;",
    "USEMINSPACING OBS OFF ;",
    "PROPERTYDEFINITIONS END PROPERTYDEFINITIONS",
    "PROPERTYDEFINITIONS LAYER Note STRING ; LIBRARY Rev INTEGER 7 ;
       MACRO Mass REAL RANGE 0.5 9.5 ; LIBRARY Title STRING \"a ; b\" ; PIN Load INTEGER ;
       VIA Tilt REAL 0.5 ; VIARULE Kind STRING ; NONDEFAULTRULE Rank INTEGER RANGE 1 4 2 ;
     END PROPERTYDEFINITIONS",
    "SPACING END SPACING",
    "SPACING SAMENET Wire Hole 0.07 ; END SPACING",
    "SPACING samenet wire hole 0.07 stack ; SAMENET Hole Wire 0 ; END SPACING",
];

const UNITS_STATEMENTS: &[&str] = &[
    "TIME NANOSECONDS 1 ;",
    "CAPACITANCE PICOFARADS 1 ;",
    "RESISTANCE OHMS 1 ;",
    "POWER MILLIWATTS 1 ;",
    "CURRENT MILLIAMPS 1 ;",
    "VOLTAGE VOLTS 1 ;",
    "FREQUENCY MEGAHERTZ 1 ;",
];

const PIN_STATEMENTS: &[&str] = &[
    "ANTENNAPARTIALMETALAREA 0.1 ;",
    "ANTENNAPARTIALMETALAREA 0.1 LAYER Wire ;",
    "ANTENNAPARTIALMETALSIDEAREA 0.2 ;",
    "ANTENNAPARTIALMETALSIDEAREA 0.2 LAYER Wire ;",
    "ANTENNAGATEAREA 0.3 ;",
    "ANTENNAGATEAREA 0.3 LAYER Wire ;",
    "ANTENNADIFFAREA 0.4 ;",
    "ANTENNADIFFAREA 0.4 LAYER Wire ;",
    "ANTENNAMODEL OXIDE1 ;",
    "ANTENNAMODEL OXIDE2 ;",
    "ANTENNAMODEL OXIDE3 ;",
    "ANTENNAMODEL OXIDE4 ;",
    "SHAPE ABUTMENT ;",
    "SHAPE RING ;",
    "SHAPE FEEDTHRU ;",
    "NETEXPR \"rail VDD\" ;",
    "NETEXPR \"Rail2 core/VDD[3]\" ;",
];

const ROUTING_STATEMENTS: &[&str] = &[
    "SPACINGTABLE INFLUENCE WIDTH 2 WITHIN 0.4 SPACING 0.4 WIDTH 4 WITHIN 0.8 SPACING 0.8 ;",
    "SPACINGTABLE TWOWIDTHS WIDTH 0 0.2 0.3 WIDTH 1 PRL 0.5 0.3 0.4 ;",
    "SPACING 0.3 RANGE 1 10 ;",
    "SPACING 0.3 RANGE 1 10 USELENGTHTHRESHOLD ;",
    "SPACING 0.3 RANGE 1 10 INFLUENCE 0.5 ;",
    "SPACING 0.3 RANGE 1 10 INFLUENCE 0.5 RANGE 0.2 0.4 ;",
    "SPACING 0.3 RANGE 1 10 RANGE 2 20 ;",
    "SPACING 0.3 LENGTHTHRESHOLD 1.5 ;",
    "SPACING 0.3 LENGTHTHRESHOLD 1.5 RANGE 1 10 ;",
    "SPACING 0.3 ENDOFLINE 0.25 WITHIN 0.1 ;",
    "SPACING 0.3 ENDOFLINE 0.25 WITHIN 0.1 PARALLELEDGE 0.3 WITHIN 0.2 ;",
    "SPACING 0.3 ENDOFLINE 0.25 WITHIN 0.1 PARALLELEDGE 0.3 WITHIN 0.2 TWOEDGES ;",
    "SPACING 0.3 SAMENET ;",
    "SPACING 0.3 SAMENET PGONLY ;",
    "SPACING 0.3 NOTCHLENGTH 0.4 ;",
    "SPACING 0.3 ENDOFNOTCHWIDTH 0.3 NOTCHSPACING 0.35 NOTCHLENGTH 0.5 ;",
    "MINWIDTH 0.18 ;",
    "MAXWIDTH 12 ;",
    "AREA 0.0721 ;",
    "MINENCLOSEDAREA 0.2 ;",
    "MINENCLOSEDAREA 0.3 WIDTH 0.6 ;",
    "MINIMUMCUT 2 WIDTH 0.9 ;",
    "MINIMUMCUT 2 WIDTH 0.9 WITHIN 0.3 ;",
    "MINIMUMCUT 4 WIDTH 1.2 FROMABOVE ;",
    "MINIMUMCUT 4 WIDTH 1.2 FROMBELOW LENGTH 5 WITHIN 2 ;",
    "MINIMUMCUT 3 WIDTH 1 WITHIN 0.3 FROMABOVE LENGTH 5 WITHIN 2 ;",
    "THICKNESS 0.3333 ;",
    "HEIGHT 1.2345 ;",
    "RESISTANCE RPERSQ 0.11 ;",
    "CAPACITANCE CPERSQDIST 2.5E-5 ;",
    "EDGECAPACITANCE 3.5e-5 ;",
    "MINIMUMDENSITY 25 ;",
    "MAXIMUMDENSITY 75 ;",
    "DENSITYCHECKWINDOW 100 80 ;",
    "DENSITYCHECKSTEP 50 ;",
    "FILLACTIVESPACING 0.4 ;",
    "ANTENNAMODEL OXIDE1 ;",
    "ANTENNAMODEL OXIDE32 ;",
    "ANTENNAAREARATIO 300 ;",
    "ANTENNADIFFAREARATIO 900 ;",
    "ANTENNADIFFAREARATIO PWL ( ( 0 300 ) ( 0.1 900 ) ) ;",
    "ANTENNACUMAREARATIO 600 ;",
    "ANTENNACUMDIFFAREARATIO 1800 ;",
    "ANTENNACUMDIFFAREARATIO PWL ( ( 0 600 ) ( 0.2 800 ) ) ;",
    "ANTENNAAREAFACTOR 1.5 ;",
    "ANTENNAAREAFACTOR 1.5 DIFFUSEONLY ;",
    "ANTENNASIDEAREARATIO 400 ;",
    "ANTENNADIFFSIDEAREARATIO 1200 ;",
    "ANTENNADIFFSIDEAREARATIO PWL ( ( 0 400 ) ( 0.1 1200 ) ( 20 9000 ) ) ;",
    "ANTENNACUMSIDEAREARATIO 800 ;",
    "ANTENNACUMDIFFSIDEAREARATIO 2400 ;",
    "ANTENNACUMDIFFSIDEAREARATIO PWL ( ( 0 800 ) ( 0.1 2400 ) ) ;",
    "ANTENNASIDEAREAFACTOR 0.8 ;",
    "ANTENNASIDEAREAFACTOR 0.8 DIFFUSEONLY ;",
    "ANTENNACUMROUTINGPLUSCUT ;",
    "ANTENNAGATEPLUSDIFF 2 ;",
    "ANTENNAAREAMINUSDIFF 1 ;",
    "ANTENNAAREADIFFREDUCEPWL ( ( 0 1 ) ( 0.5 0.8 ) ) ;",
    "PROPERTY Weight 2.5 ;",
    "PROPERTY Note \"a ; b\" ;",
    "ACCURRENTDENSITY PEAK 4 ;",
    "ACCURRENTDENSITY AVERAGE FREQUENCY 1 ; TABLEENTRIES 3 ;",
    "ACCURRENTDENSITY RMS FREQUENCY 10 100 ; WIDTH 0.2 2 ; TABLEENTRIES 5 4 4 3 ;",
    "DCCURRENTDENSITY AVERAGE 2 ;",
    "DCCURRENTDENSITY AVERAGE WIDTH 0.2 2 ; TABLEENTRIES 2 1.5 ;",
];

const CUT_STATEMENTS: &[&str] = &[
    "SPACING 0.3 LAYER Other ;",
    "SPACING 0.3 CENTERTOCENTER LAYER Other STACK ;",
    "SPACING 0.3 ADJACENTCUTS 2 WITHIN 0.4 ;",
    "SPACING 0.3 SAMENET ADJACENTCUTS 4 WITHIN 0.4 EXCEPTSAMEPGNET ;",
    "SPACING 0.3 PARALLELOVERLAP ;",
    "SPACING 0.3 CENTERTOCENTER SAMENET AREA 0.09 ;",
    "SPACINGTABLE ORTHOGONAL WITHIN 0.3 SPACING 0.3 WITHIN 0.6 SPACING 0.4 ;",
    "ARRAYSPACING CUTSPACING 0.3 ARRAYCUTS 4 SPACING 0.4 ;",
    "ARRAYSPACING LONGARRAY WIDTH 2 CUTSPACING 0.3 ARRAYCUTS 3 SPACING 0.4 ARRAYCUTS 5 SPACING 0.6 ;",
    "PREFERENCLOSURE 0.1 0.1 ;",
    "PREFERENCLOSURE ABOVE 0.1 0.15 ;",
    "PREFERENCLOSURE BELOW 0.1 0.15 WIDTH 1 ;",
    "RESISTANCE 8.5 ;",
    "PROPERTY Weight 2.5 ;",
    "PROPERTY Note \"a ; b\" ;",
    "ACCURRENTDENSITY PEAK 4 ;",
    "ACCURRENTDENSITY AVERAGE FREQUENCY 1 ; TABLEENTRIES 3 ;",
    "ACCURRENTDENSITY RMS FREQUENCY 10 100 ; CUTAREA 0.04 0.4 ; TABLEENTRIES 5 4 4 3 ;",
    "DCCURRENTDENSITY AVERAGE 2 ;",
    "DCCURRENTDENSITY AVERAGE CUTAREA 0.04 0.4 ; TABLEENTRIES 2 1.5 ;",
    "ANTENNAMODEL OXIDE4 ;",
    "ANTENNAAREARATIO 20 ;",
    "ANTENNADIFFAREARATIO 60 ;",
    "ANTENNADIFFAREARATIO PWL ( ( 0 20 ) ( 0.1 60 ) ) ;",
    "ANTENNACUMAREARATIO 40 ;",
    "ANTENNACUMDIFFAREARATIO 120 ;",
    "ANTENNACUMDIFFAREARATIO PWL ( ( 0 40 ) ( 0.1 120 ) ) ;",
    "ANTENNAAREAFACTOR 1.5 ;",
    "ANTENNAAREAFACTOR 1.5 DIFFUSEONLY ;",
    "ANTENNACUMROUTINGPLUSCUT ;",
    "ANTENNAGATEPLUSDIFF 2 ;",
    "ANTENNAAREAMINUSDIFF 1 ;",
    "ANTENNAAREADIFFREDUCEPWL ( ( 0 1 ) ( 0.5 0.8 ) ) ;",
];

const PROPERTY_STATEMENTS: &[&str] = &["PROPERTY Weight 2.5 ;", "PROPERTY Note \"a ; b\" ;"];

#[test]
fn version_5_6_5_7_and_5_8_read_alike_and_any_other_version_is_a_diagnostic() {
    let body = "MANUFACTURINGGRID 0.01 ; END LIBRARY";
    let unversioned = lef::parse(body).unwrap();
    for version in ["5.6", "5.7", "5.8"] {
        let tech = lef::parse(&format!("VERSION {version} ; {body}")).unwrap();
        assert_eq!(tech, unversioned, "{version}");
        assert!(tech.omitted.is_empty());
        assert!(lef::write(&tech).unwrap().starts_with("VERSION 5.8 ;\n"));
    }
    for version in [
        "5.9", "5.5", "5.4", "5.8.1", "5.70", "5.60", "5", "6.0", "five", ";",
    ] {
        let source = format!("VERSION {version} ; {body}");
        let error = lef::parse(&source).unwrap_err();
        assert_eq!(
            error.message, "unsupported LEF version: expected 5.6, 5.7 or 5.8",
            "{source}"
        );
        assert_eq!(error.span.start..error.span.end, 8..8 + version.len());
    }
    assert_error_at("VERSION", "");
    assert_error_at("VERSION 5.7 END LIBRARY", "END");
    assert_error_at("VERSION 5.7 ; VERSION 5.8 ; END LIBRARY", "VERSION 5.8");
}

#[test]
fn the_open_pdk_header_statements_that_stopped_the_reader_are_read() {
    assert!(lef::parse("VERSION 5.7 ; END LIBRARY")
        .unwrap()
        .omitted
        .is_empty());
    let source = "VERSION 5.8 ; BUSBITCHARS \"[]\" ; END LIBRARY";
    let tech = lef::parse(source).unwrap();
    assert_eq!(
        tech.omitted.kinds(),
        [omission(source, (Library, "BUSBITCHARS", 1, "BUSBITCHARS"))]
    );
}

#[test]
fn header_delimiters_have_a_fixed_width_on_one_line() {
    let grid = "MANUFACTURINGGRID 0.01 ;";
    for (keyword, value) in [
        ("BUSBITCHARS", "\"()\""),
        ("DIVIDERCHAR", "\"#\""),
        ("DIVIDERCHAR", r#""\\""#),
    ] {
        let source = format!("{keyword} {value} ; {grid} END LIBRARY");
        let tech = lef::parse(&source).unwrap();
        assert_eq!(tech.manufacturing_grid, Some(1));
        assert_eq!(tech.omitted.statements(), 1);
    }

    for (keyword, value) in [
        ("BUSBITCHARS", "\"[\""),
        ("BUSBITCHARS", "\"[x]\""),
        ("DIVIDERCHAR", "\"\""),
        ("DIVIDERCHAR", "\"::\""),
    ] {
        let source = format!("{keyword} {value} ; {grid} END LIBRARY");
        assert_error_at(&source, value);
    }
    for (keyword, value) in [
        ("BUSBITCHARS", "\"[\nMANUFACTURINGGRID 0.01 ;\n]\""),
        ("BUSBITCHARS", "\"[\n\""),
        ("DIVIDERCHAR", "\"\n\""),
    ] {
        let source = format!("{keyword} {value} ; END LIBRARY");
        let error = lef::parse(&source).unwrap_err();
        let quote = source.find('"').unwrap();
        assert_eq!(error.span.start..error.span.end, quote..quote + 1);
    }
}

#[test]
fn antenna_tables_require_at_least_two_points() {
    for context in [CutLayer, RoutingLayer] {
        let mut forms = vec![
            "ANTENNADIFFAREARATIO PWL",
            "ANTENNACUMDIFFAREARATIO PWL",
            "ANTENNAAREADIFFREDUCEPWL",
        ];
        if context == RoutingLayer {
            forms.extend([
                "ANTENNADIFFSIDEAREARATIO PWL",
                "ANTENNACUMDIFFSIDEAREARATIO PWL",
            ]);
        }
        for form in forms {
            let one = library(context, &format!("{form} ( ( 0 1 ) ) ;"));
            assert_eq!(assert_error_at(&one, ") ;"), "expected (");
            let two = library(context, &format!("{form} ( ( 0 1 ) ( 2 3 ) ) ;"));
            assert_eq!(lef::parse(&two).unwrap().omitted.statements(), 1);
        }
    }
}

#[test]
fn every_omitted_kind_is_recorded_once_with_its_count_and_first_span() {
    let expected: &[Expected] = &[
        (Library, "BUSBITCHARS", 1, "BUSBITCHARS \"<>\""),
        (Library, "DIVIDERCHAR", 1, "DIVIDERCHAR \".\""),
        (Units, "TIME", 1, "TIME NANOSECONDS"),
        (Units, "CAPACITANCE", 1, "CAPACITANCE PICOFARADS"),
        (Units, "RESISTANCE", 1, "RESISTANCE OHMS"),
        (Units, "POWER", 1, "POWER MILLIWATTS"),
        (Units, "CURRENT", 1, "CURRENT MILLIAMPS"),
        (Units, "VOLTAGE", 1, "VOLTAGE VOLTS"),
        (Units, "FREQUENCY", 1, "FREQUENCY MEGAHERTZ"),
        (Library, "USEMINSPACING", 1, "USEMINSPACING OBS"),
        (Library, "CLEARANCEMEASURE", 1, "CLEARANCEMEASURE MAXXY"),
        (Library, "PROPERTYDEFINITIONS", 1, "PROPERTYDEFINITIONS"),
        (MastersliceLayer, "PROPERTY", 1, "PROPERTY LEF58_TYPE"),
        (CutLayer, "PREFERENCLOSURE", 3, "PREFERENCLOSURE BELOW"),
        (CutLayer, "RESISTANCE", 2, "RESISTANCE 11.25"),
        (CutLayer, "ANTENNAMODEL", 2, "ANTENNAMODEL OXIDE1"),
        (
            CutLayer,
            "ANTENNADIFFAREARATIO",
            2,
            "ANTENNADIFFAREARATIO PWL ( ( 0 4 )",
        ),
        (
            CutLayer,
            "DCCURRENTDENSITY",
            2,
            "DCCURRENTDENSITY AVERAGE 0.31",
        ),
        (RoutingLayer, "MINWIDTH", 1, "MINWIDTH 0.0601"),
        (RoutingLayer, "MAXWIDTH", 1, "MAXWIDTH 4.2001"),
        (RoutingLayer, "SPACINGTABLE", 2, "SPACINGTABLE INFLUENCE"),
        (RoutingLayer, "SPACING", 9, "SPACING 0.09 ENDOFLINE"),
        (RoutingLayer, "AREA", 1, "AREA 0.01234"),
        (RoutingLayer, "MINENCLOSEDAREA", 2, "MINENCLOSEDAREA 0.031"),
        (RoutingLayer, "MINIMUMCUT", 2, "MINIMUMCUT 2 WIDTH 0.6"),
        (RoutingLayer, "THICKNESS", 1, "THICKNESS 0.123456"),
        (RoutingLayer, "HEIGHT", 1, "HEIGHT 0.654321"),
        (RoutingLayer, "RESISTANCE", 2, "RESISTANCE RPERSQ 0.175"),
        (RoutingLayer, "CAPACITANCE", 1, "CAPACITANCE CPERSQDIST"),
        (RoutingLayer, "EDGECAPACITANCE", 1, "EDGECAPACITANCE"),
        (RoutingLayer, "MINIMUMDENSITY", 1, "MINIMUMDENSITY"),
        (RoutingLayer, "MAXIMUMDENSITY", 1, "MAXIMUMDENSITY"),
        (RoutingLayer, "DENSITYCHECKWINDOW", 1, "DENSITYCHECKWINDOW"),
        (RoutingLayer, "DENSITYCHECKSTEP", 1, "DENSITYCHECKSTEP"),
        (RoutingLayer, "FILLACTIVESPACING", 1, "FILLACTIVESPACING"),
        (
            RoutingLayer,
            "ANTENNAMODEL",
            2,
            "ANTENNAMODEL OXIDE1 ;\n  ANTENNAAREARATIO 310",
        ),
        (RoutingLayer, "ANTENNAAREARATIO", 1, "ANTENNAAREARATIO 310"),
        (
            RoutingLayer,
            "ANTENNADIFFAREARATIO",
            1,
            "ANTENNADIFFAREARATIO 1200",
        ),
        (
            RoutingLayer,
            "ANTENNACUMAREARATIO",
            1,
            "ANTENNACUMAREARATIO 950",
        ),
        (
            RoutingLayer,
            "ANTENNACUMDIFFAREARATIO",
            1,
            "ANTENNACUMDIFFAREARATIO PWL",
        ),
        (
            RoutingLayer,
            "ANTENNAAREAFACTOR",
            1,
            "ANTENNAAREAFACTOR 1.2",
        ),
        (
            RoutingLayer,
            "ANTENNASIDEAREARATIO",
            1,
            "ANTENNASIDEAREARATIO",
        ),
        (
            RoutingLayer,
            "ANTENNADIFFSIDEAREARATIO",
            1,
            "ANTENNADIFFSIDEAREARATIO",
        ),
        (
            RoutingLayer,
            "ANTENNACUMSIDEAREARATIO",
            1,
            "ANTENNACUMSIDEAREARATIO",
        ),
        (
            RoutingLayer,
            "ANTENNACUMDIFFSIDEAREARATIO",
            1,
            "ANTENNACUMDIFFSIDEAREARATIO",
        ),
        (
            RoutingLayer,
            "ANTENNASIDEAREAFACTOR",
            1,
            "ANTENNASIDEAREAFACTOR",
        ),
        (
            RoutingLayer,
            "ANTENNACUMROUTINGPLUSCUT",
            1,
            "ANTENNACUMROUTINGPLUSCUT",
        ),
        (
            RoutingLayer,
            "ANTENNAGATEPLUSDIFF",
            1,
            "ANTENNAGATEPLUSDIFF 1.75",
        ),
        (
            RoutingLayer,
            "ANTENNAAREAMINUSDIFF",
            1,
            "ANTENNAAREAMINUSDIFF 0.5",
        ),
        (
            RoutingLayer,
            "ANTENNAAREADIFFREDUCEPWL",
            1,
            "ANTENNAAREADIFFREDUCEPWL ( ( 0 1 ) ( 0.4 0.85 )",
        ),
        (RoutingLayer, "PROPERTY", 1, "PROPERTY Derate 1.25"),
        (RoutingLayer, "ACCURRENTDENSITY", 2, "ACCURRENTDENSITY PEAK"),
        (
            RoutingLayer,
            "DCCURRENTDENSITY",
            1,
            "DCCURRENTDENSITY AVERAGE\n    WIDTH",
        ),
        (CutLayer, "SPACING", 4, "SPACING 0.0701 ADJACENTCUTS"),
        (CutLayer, "SPACINGTABLE", 1, "SPACINGTABLE ORTHOGONAL"),
        (CutLayer, "ARRAYSPACING", 1, "ARRAYSPACING LONGARRAY"),
        (CutLayer, "PROPERTY", 1, "PROPERTY LEF58_EOLENCLOSURE"),
        (
            CutLayer,
            "ACCURRENTDENSITY",
            2,
            "ACCURRENTDENSITY PEAK\n    FREQUENCY 50 300 ;\n    CUTAREA",
        ),
        (CutLayer, "ANTENNAAREARATIO", 1, "ANTENNAAREARATIO 22"),
        (CutLayer, "ANTENNACUMAREARATIO", 1, "ANTENNACUMAREARATIO 66"),
        (
            CutLayer,
            "ANTENNACUMDIFFAREARATIO",
            1,
            "ANTENNACUMDIFFAREARATIO 88",
        ),
        (CutLayer, "ANTENNAAREAFACTOR", 1, "ANTENNAAREAFACTOR 1.1"),
        (
            CutLayer,
            "ANTENNACUMROUTINGPLUSCUT",
            1,
            "ANTENNACUMROUTINGPLUSCUT ;\n  ANTENNAGATEPLUSDIFF 1.5",
        ),
        (
            CutLayer,
            "ANTENNAGATEPLUSDIFF",
            1,
            "ANTENNAGATEPLUSDIFF 1.5",
        ),
        (
            CutLayer,
            "ANTENNAAREAMINUSDIFF",
            1,
            "ANTENNAAREAMINUSDIFF 0.25",
        ),
        (
            CutLayer,
            "ANTENNAAREADIFFREDUCEPWL",
            1,
            "ANTENNAAREADIFFREDUCEPWL ( ( 0 1 ) ( 0.4 0.9 )",
        ),
        (OverlapLayer, "PROPERTY", 1, "PROPERTY Derate 2 ;"),
        (Via, "PROPERTY", 1, "PROPERTY Reuse 4"),
        (
            Library,
            "SPACING",
            1,
            "SPACING\n  SAMENET Rail_1 Rail_1 0.0007",
        ),
    ];
    let expected: Vec<Omission> = expected.iter().map(|&kind| omission(RULES, kind)).collect();
    let tech = lef::parse(RULES).unwrap();
    assert_eq!(tech.omitted.kinds(), expected);
    assert_eq!(tech.omitted.statements(), 93);
    assert_eq!(
        tech.omitted.statements(),
        expected.iter().map(|kind| kind.count).sum::<usize>()
    );
    // The record is a function of the source alone.
    assert_eq!(lef::parse(RULES).unwrap().omitted, tech.omitted);
}

#[test]
fn modelled_fields_keep_their_values_beside_omitted_statements() {
    let tech = lef::parse(RULES).unwrap();
    let twin = lef::parse(MODELLED).unwrap();
    assert!(twin.omitted.is_empty());
    assert_ne!(tech, twin);
    let subset = modelled(tech);
    assert_eq!(subset, twin);
    assert_eq!(subset.scale.dbu_per_micron(), 2000);
    assert_eq!(subset.manufacturing_grid, Some(1));
    assert_eq!(subset.sites[0].size, (420, 3360));
    let LayerKind::Routing(wire) = &subset.layers[4].kind else {
        panic!("expected Rail_2")
    };
    assert_eq!(wire.width, 160);
    assert_eq!(wire.spacing, [180]);
    let LayerKind::Cut(cut) = &subset.layers[3].kind else {
        panic!("expected Plug_12")
    };
    assert_eq!(cut.width, Some(100));
    assert_eq!(cut.spacing.len(), 2);
    assert!(cut.spacing[1].center_to_center && cut.spacing[1].same_net);
    assert_eq!(cut.enclosures.len(), 2);
    assert_eq!(subset.vias[0].resistance, Some(Ohms(6.75)));
    assert_eq!(subset.via_rules[0].cut.resistance, Some(Ohms(6.75)));
    let text = lef::write(&subset).unwrap();
    assert_eq!(lef::parse(&text).unwrap(), subset);
}

#[test]
fn each_statement_is_omitted_in_its_legal_block_and_changes_nothing_else() {
    let blocks: [(OmissionContext, &[&str]); 8] = [
        (Library, LIBRARY_STATEMENTS),
        (Units, UNITS_STATEMENTS),
        (RoutingLayer, ROUTING_STATEMENTS),
        (CutLayer, CUT_STATEMENTS),
        (MastersliceLayer, PROPERTY_STATEMENTS),
        (OverlapLayer, PROPERTY_STATEMENTS),
        (Via, PROPERTY_STATEMENTS),
        (MacroPin, PIN_STATEMENTS),
    ];
    let baseline = lef::parse(&library(Library, "")).unwrap();
    assert!(baseline.omitted.is_empty());
    assert_eq!(
        lef::parse(&lef::write(&baseline).unwrap()).unwrap(),
        baseline
    );
    for (context, statements) in blocks {
        for statement in statements {
            let keyword = statement.split_whitespace().next().unwrap();
            let source = library(context, statement);
            let tech = lef::parse(&source).unwrap_or_else(|error| panic!("{statement}: {error}"));
            assert_eq!(
                tech.omitted.kinds(),
                [omission(&source, (context, keyword, 1, statement))],
                "{statement}"
            );
            assert_eq!(tech.omitted.statements(), 1);
            assert_eq!(modelled(tech), baseline, "{statement}");

            let twice = library(context, &format!("{statement} {statement}"));
            let tech = lef::parse(&twice).unwrap();
            assert_eq!(
                tech.omitted.kinds(),
                [omission(&twice, (context, keyword, 2, statement))],
                "{statement}"
            );
            assert_eq!(modelled(tech), baseline, "{statement}");
        }
    }
}

#[test]
fn omitted_keywords_match_in_any_ascii_case_and_are_reported_in_upper_case() {
    let upper = lef::parse(RULES).unwrap().omitted;
    let lower = lef::parse(&RULES.to_ascii_lowercase()).unwrap().omitted;
    assert_eq!(lower, upper);
    let source = library(
        RoutingLayer,
        "spacingTable influence width 2 within 0.4 spacing 0.4 ;",
    );
    assert_eq!(
        lef::parse(&source).unwrap().omitted.kinds(),
        [omission(
            &source.to_ascii_uppercase(),
            (RoutingLayer, "SPACINGTABLE", 1, "SPACINGTABLE")
        )]
    );
    // The table of parallel run lengths is modelled in any case.
    let table = library(
        RoutingLayer,
        "spacingTable parallelRunLength 0 width 0 0.2 ;",
    );
    assert!(lef::parse(&table).unwrap().omitted.is_empty());
}

#[test]
fn a_statement_outside_its_block_and_an_unknown_keyword_are_diagnostics() {
    for (slot, statement, offending) in [
        (CutLayer, "THICKNESS 0.3 ;", "THICKNESS"),
        (CutLayer, "MINIMUMDENSITY 20 ;", "MINIMUMDENSITY"),
        (
            CutLayer,
            "ANTENNASIDEAREARATIO 400 ;",
            "ANTENNASIDEAREARATIO",
        ),
        (
            CutLayer,
            "ANTENNASIDEAREAFACTOR 1 ;",
            "ANTENNASIDEAREAFACTOR",
        ),
        (CutLayer, "MINWIDTH 0.2 ;", "MINWIDTH"),
        (
            CutLayer,
            "SPACINGTABLE PARALLELRUNLENGTH 0 WIDTH 0 0.2 ;",
            "PARALLELRUNLENGTH",
        ),
        (
            CutLayer,
            "DCCURRENTDENSITY AVERAGE WIDTH 0.2 ; TABLEENTRIES 2 ;",
            "WIDTH 0.2 ; TABLEENTRIES",
        ),
        (CutLayer, "RESISTANCE RPERSQ 0.1 ;", "RPERSQ"),
        (CutLayer, "SPACING 0.3 RANGE 1 10 ;", "RANGE"),
        (
            CutLayer,
            "SPACING 0.3 ADJACENTCUTS 5 WITHIN 0.4 ;",
            "5 WITHIN",
        ),
        (
            RoutingLayer,
            "ARRAYSPACING CUTSPACING 0.3 ARRAYCUTS 4 SPACING 0.4 ;",
            "ARRAYSPACING",
        ),
        (RoutingLayer, "PREFERENCLOSURE 0.1 0.1 ;", "PREFERENCLOSURE"),
        (RoutingLayer, "ENCLOSURE 0.1 0.1 ;", "ENCLOSURE 0.1 0.1"),
        (
            RoutingLayer,
            "SPACINGTABLE ORTHOGONAL WITHIN 0.3 SPACING 0.3 ;",
            "ORTHOGONAL",
        ),
        (
            RoutingLayer,
            "ACCURRENTDENSITY PEAK FREQUENCY 1 ; CUTAREA 0.1 ; TABLEENTRIES 1 ;",
            "CUTAREA",
        ),
        (RoutingLayer, "RESISTANCE 0.11 ;", "0.11"),
        (RoutingLayer, "CAPACITANCE PICOFARADS 1 ;", "PICOFARADS"),
        (
            RoutingLayer,
            "SPACING 0.3 PARALLELOVERLAP ;",
            "PARALLELOVERLAP",
        ),
        (RoutingLayer, "SPACING 0.3 SAMENET RANGE 1 2 ;", "RANGE"),
        (RoutingLayer, "ANTENNAFOO 1 ;", "ANTENNAFOO"),
        (RoutingLayer, "ANTENNA 1 ;", "ANTENNA"),
        (
            RoutingLayer,
            "ANTENNAINPUTGATEAREA 1 ;",
            "ANTENNAINPUTGATEAREA",
        ),
        (RoutingLayer, "ANTENNAMODEL OXIDE33 ;", "OXIDE33"),
        (RoutingLayer, "ANTENNAMODEL OXIDE0 ;", "OXIDE0"),
        (RoutingLayer, "ANTENNAMODEL OXIDE01 ;", "OXIDE01"),
        (RoutingLayer, "ANTENNAMODEL NITRIDE1 ;", "NITRIDE1"),
        (RoutingLayer, "ANTENNAAREARATIO PWL ( ( 0 1 ) ) ;", "PWL"),
        (RoutingLayer, "ANTENNADIFFAREARATIO PWL ( ) ;", ") ;"),
        (
            RoutingLayer,
            "ANTENNADIFFAREARATIO PWL ( ( 0 ) ) ;",
            ") ) ;",
        ),
        (RoutingLayer, "ANTENNAAREAFACTOR 1 SIDEONLY ;", "SIDEONLY"),
        (RoutingLayer, "THICKNESS thick ;", "thick"),
        (RoutingLayer, "THICKNESS NaN ;", "NaN"),
        (RoutingLayer, "THICKNESS inf ;", "inf"),
        (RoutingLayer, "DENSITYCHECKWINDOW 100 ;", "; WIDTH 0.2"),
        (RoutingLayer, "MINIMUMCUT 2 WITHIN 0.3 ;", "WITHIN"),
        (RoutingLayer, "MINIMUMCUT 1.5 WIDTH 2 ;", "1.5"),
        (RoutingLayer, "BUSBITCHARS \"[]\" ;", "BUSBITCHARS"),
        (RoutingLayer, "PROPERTY Weight ;", "; WIDTH 0.2"),
        (RoutingLayer, "PROPERTY Weight heavy ;", "heavy"),
        (MastersliceLayer, "WIDTH 0.2 ;", "WIDTH"),
        (MastersliceLayer, "ANTENNAMODEL OXIDE1 ;", "ANTENNAMODEL"),
        (OverlapLayer, "RESISTANCE 1 ;", "RESISTANCE"),
        (Via, "THICKNESS 1 ;", "THICKNESS"),
        (Library, "TIME NANOSECONDS 1 ;", "TIME"),
        (Library, "PROPERTY Note 1 ;", "PROPERTY"),
        (Library, "THICKNESS 1 ;", "THICKNESS"),
        (Library, "NAMESCASESENSITIVE ON ;", "NAMESCASESENSITIVE"),
        (Library, "CLEARANCEMEASURE MANHATTAN ;", "MANHATTAN"),
        (Library, "USEMINSPACING PIN ON ;", "PIN"),
        (Library, "USEMINSPACING OBS MAYBE ;", "MAYBE"),
        (Library, "BUSBITCHARS [] ;", "[]"),
        (Library, "DIVIDERCHAR / ;", "/"),
        (
            Library,
            "PROPERTYDEFINITIONS CELL Note STRING ; END PROPERTYDEFINITIONS",
            "CELL",
        ),
        (
            Library,
            "PROPERTYDEFINITIONS LAYER Note TEXT ; END PROPERTYDEFINITIONS",
            "TEXT",
        ),
        (
            Library,
            "PROPERTYDEFINITIONS LAYER Note STRING RANGE 1 2 ; END PROPERTYDEFINITIONS",
            "RANGE",
        ),
        (Units, "USEMINSPACING OBS ON ;", "USEMINSPACING"),
        (Units, "TIME SECONDS 1 ;", "SECONDS"),
        (Units, "TIME NANOSECONDS ;", "; DATABASE"),
        (Units, "DISTANCE MICRONS 1000 ;", "DISTANCE"),
        (Library, "NOWIREEXTENSIONATPIN MAYBE ;", "MAYBE"),
        (Library, "NOWIREEXTENSIONATPIN ON OFF ;", "OFF"),
        (Library, "BUSBITCHARS \"[]\" ; SHAPE ABUTMENT ;", "SHAPE"),
        (MacroPin, "THICKNESS 0.3 ;", "THICKNESS"),
        (MacroPin, "ANTENNAAREARATIO 300 ;", "ANTENNAAREARATIO"),
        (
            MacroPin,
            "ANTENNACUMROUTINGPLUSCUT ;",
            "ANTENNACUMROUTINGPLUSCUT",
        ),
        (MacroPin, "ANTENNAGATEPLUSDIFF 1 ;", "ANTENNAGATEPLUSDIFF"),
        (MacroPin, "ANTENNAMODEL OXIDE5 ;", "OXIDE5"),
        (MacroPin, "ANTENNAMODEL OXIDE32 ;", "OXIDE32"),
        (MacroPin, "ANTENNAMODEL OXIDE33 ;", "OXIDE33"),
        (MacroPin, "ANTENNAMODEL OXIDE0 ;", "OXIDE0"),
        (MacroPin, "ANTENNAMODEL OXIDE04 ;", "OXIDE04"),
        (MacroPin, "ANTENNAGATEAREA wide ;", "wide"),
        (MacroPin, "ANTENNAGATEAREA 0.1 Ghost ;", "Ghost"),
        (MacroPin, "SHAPE ROUNDED ;", "ROUNDED"),
        (MacroPin, "NETEXPR VDD ;", "VDD"),
        (MacroPin, "NETEXPR \"VDD\" ;", "\"VDD\""),
        (MacroPin, "NETEXPR \"rail VDD\" PINITNAME ;", "PINITNAME"),
    ] {
        assert_error_at(&library(slot, statement), offending);
    }
    let source = library(RoutingLayer, "ANTENNAFOO 1 ;");
    assert_eq!(
        assert_error_at(&source, "ANTENNAFOO"),
        "expected a routing property or END"
    );
    assert_eq!(
        assert_error_at(&library(Library, "FIXEDMASK ;"), "FIXEDMASK"),
        "unsupported technology statement"
    );
}

/// “Macro Pin” lists `OXIDE1` to `OXIDE4` for a pin's `ANTENNAMODEL`.
#[test]
fn a_pin_names_one_of_four_oxide_models() {
    for model in 1..=4 {
        let source = library(MacroPin, &format!("ANTENNAMODEL OXIDE{model} ;"));
        let tech = lef::parse(&source).unwrap_or_else(|error| panic!("OXIDE{model}: {error}"));
        assert_eq!(
            tech.omitted.kinds(),
            [omission(
                &source,
                (MacroPin, "ANTENNAMODEL", 1, "ANTENNAMODEL")
            )],
            "OXIDE{model}"
        );
    }
    for model in [
        "OXIDE0", "OXIDE5", "OXIDE6", "OXIDE31", "OXIDE32", "OXIDE33",
    ] {
        let source = library(MacroPin, &format!("ANTENNAMODEL {model} ;"));
        assert_eq!(
            assert_error_at(&source, model),
            "expected OXIDE1 to OXIDE4",
            "{model}"
        );
    }
    // The layer statement has a row of its own, with its own range.
    for model in ["OXIDE4", "OXIDE5", "OXIDE32"] {
        let source = library(RoutingLayer, &format!("ANTENNAMODEL {model} ;"));
        let tech = lef::parse(&source).unwrap_or_else(|error| panic!("{model}: {error}"));
        assert_eq!(tech.omitted.statements(), 1, "{model}");
    }
    assert_eq!(
        assert_error_at(&library(CutLayer, "ANTENNAMODEL OXIDE33 ;"), "OXIDE33"),
        "expected OXIDE1 to OXIDE32"
    );
}

/// “Macro Pin”: `NETEXPR "netExprPropName defaultNetName" ;`. Both names
/// stand inside the quotes and the semicolon follows them.
#[test]
fn a_pin_net_expression_holds_a_property_name_and_a_default_net_name() {
    for expression in [
        "\"rail VDD\"",
        "\"Rail2 core/VDD[3]\"",
        "\" rail  VDD \"",
        "\"rail\n             VDD\"",
    ] {
        let source = library(MacroPin, &format!("NETEXPR {expression} ;"));
        let tech = lef::parse(&source).unwrap_or_else(|error| panic!("{expression}: {error}"));
        assert_eq!(
            tech.omitted.kinds(),
            [omission(&source, (MacroPin, "NETEXPR", 1, "NETEXPR"))],
            "{expression}"
        );
    }
    // The diagnostic covers the whole quoted string.
    for expression in [
        // No default net name, or no name at all.
        "\"VDD\"",
        "\"rail \"",
        "\"\"",
        // A third name.
        "\"rail VDD VSS\"",
        "\"rail VDD PINITNAME\"",
        // The property name is alphanumeric and does not open with a digit.
        "\"2rail VDD\"",
        "\"rail$ VDD\"",
        "\"rail_1 VDD\"",
    ] {
        let source = library(MacroPin, &format!("NETEXPR {expression} ;"));
        let error = lef::parse(&source).unwrap_err();
        let start = source.find(expression).unwrap();
        assert_eq!(
            error.message,
            "expected an alphanumeric property name and a default net name in the quotes",
            "{expression}"
        );
        assert_eq!(
            error.span.start..error.span.end,
            start..start + expression.len(),
            "{expression}"
        );
    }
    // Nothing stands between the closing quote and the semicolon.
    for (statement, offending) in [
        ("NETEXPR \"rail VDD\" PINITNAME ;", "PINITNAME"),
        ("NETEXPR \"rail VDD\" \"VSS\" ;", "\"VSS\""),
        ("NETEXPR \"rail VDD\" VSS ;", "VSS ;"),
    ] {
        assert_eq!(
            assert_error_at(&library(MacroPin, statement), offending),
            "expected ;",
            "{statement}"
        );
    }
    assert_eq!(
        assert_error_at(&library(MacroPin, "NETEXPR rail VDD ;"), "rail"),
        "expected a quoted string"
    );
}

#[test]
fn a_named_block_ends_at_its_own_end_statement() {
    let block = "PROPERTYDEFINITIONS LAYER Note STRING ; LIBRARY Rev INTEGER 7 ;";
    let closed = library(Library, &format!("{block} END PROPERTYDEFINITIONS"));
    let tech = lef::parse(&closed).unwrap();
    assert_eq!(tech.omitted.statements(), 1);
    assert_eq!(tech.scale.dbu_per_micron(), 1000);
    assert_eq!(tech.manufacturing_grid, Some(5));

    // Without its END the block runs into the statement after it.
    assert_eq!(
        assert_error_at(&library(Library, block), "UNITS"),
        "expected END"
    );
    assert_eq!(assert_error_at(block, ""), "expected END");
    assert_eq!(
        assert_error_at(&format!("{block} END"), ""),
        "expected PROPERTYDEFINITIONS"
    );
    assert_error_at(
        &library(Library, &format!("{block} END LIBRARY")),
        "LIBRARY\n",
    );
    assert_error_at(
        &library(Library, &format!("{block} END PROPERTY")),
        "PROPERTY\n",
    );
    // An entry needs its own terminator before the next one starts.
    assert_error_at(
        &library(
            Library,
            "PROPERTYDEFINITIONS LAYER Note STRING LIBRARY Rev INTEGER 7 ; END PROPERTYDEFINITIONS",
        ),
        "LIBRARY Rev",
    );
    // The UNITS block likewise.
    assert_eq!(
        assert_error_at("UNITS TIME NANOSECONDS 1 ; END LIBRARY", "LIBRARY"),
        "expected UNITS"
    );
    assert_error_at("UNITS TIME NANOSECONDS 1 ;", "");
    assert_error_at(
        "UNITS DATABASE MICRONS 1000 ; DATABASE MICRONS 2000 ; END UNITS END LIBRARY",
        "DATABASE MICRONS 2000",
    );
}

#[test]
fn the_library_spacing_block_reads_its_entries_and_ends_at_its_own_end() {
    let block = "SPACING SAMENET Wire Hole 0.07 STACK ; SAMENET Hole Wire 0 ; END SPACING";
    let closed = library(Library, block);
    let tech = lef::parse(&closed).unwrap();
    assert_eq!(
        tech.omitted.kinds(),
        [omission(
            &closed,
            (Library, "SPACING", 1, "SPACING SAMENET")
        )]
    );
    assert_eq!(modelled(tech), lef::parse(&library(Library, "")).unwrap());
    // Two blocks are two statements, with the span of the first.
    let twice = library(Library, &format!("{block} {block}"));
    assert_eq!(
        lef::parse(&twice).unwrap().omitted.kinds(),
        [omission(&twice, (Library, "SPACING", 2, "SPACING SAMENET"))]
    );

    for (statement, offending, message) in [
        (
            "SPACING SAMENET Wire ; END SPACING",
            "; END SPACING",
            "expected a LEF/DEF identifier",
        ),
        (
            "SPACING SAMENET Wire Hole ; END SPACING",
            "; END SPACING",
            "expected a number",
        ),
        (
            "SPACING SAMENET Wire Hole 0.07 STACK EXTRA ; END SPACING",
            "EXTRA",
            "expected ;",
        ),
        // An entry needs its semicolon and the block its END: without either
        // the block runs into the statement after it.
        ("SPACING SAMENET Wire Hole 0.07", "UNITS", "expected ;"),
        ("SPACING SAMENET Wire Hole 0.07 ;", "UNITS", "expected END"),
        (
            "SPACING PGONLY Wire 0.1 ; END SPACING",
            "PGONLY",
            "expected END",
        ),
        (
            "SPACING SAMENET Wire Hole 0.07 ; END LIBRARY",
            "LIBRARY\n",
            "expected SPACING",
        ),
    ] {
        assert_eq!(
            assert_error_at(&library(Library, statement), offending),
            message,
            "{statement}"
        );
    }
    assert_eq!(
        assert_error_at("SPACING SAMENET Wire Hole 0.07 ;", ""),
        "expected END"
    );
    assert_eq!(
        assert_error_at(
            &library(Library, "SPACING SAMENET Wire Hole 0.07 ; END SPACING ;"),
            ";\n"
        ),
        "unsupported technology statement"
    );

    // The header of a cell file may carry the block, listed under that input.
    let technology = lef::parse(&library(Library, "")).unwrap();
    let cells = "VERSION 5.6 ; SPACING SAMENET Wire Hole 0.07 ; END SPACING \
                 MACRO New END New END LIBRARY";
    let mut with = technology.clone();
    let record = lef::load_cells(cells, &mut with).unwrap();
    assert_eq!(
        record.kinds(),
        [omission_in(
            OmissionInput::Cells,
            cells,
            (Library, "SPACING", 1, "SPACING SAMENET")
        )]
    );
    assert_eq!(with.macros.len(), technology.macros.len() + 1);
    assert_eq!(with.macros.last().unwrap().name, "New");
}

#[test]
fn a_table_ends_at_its_last_semicolon_and_not_at_an_inner_one() {
    // The inner `WIDTH 0.2 2 ;` is a table heading. The layer's own WIDTH
    // statement follows the table and keeps its value.
    let table = "ACCURRENTDENSITY RMS FREQUENCY 10 100 ; WIDTH 0.2 2 ; TABLEENTRIES 5 4 4 3";
    let tech = lef::parse(&library(RoutingLayer, &format!("{table} ;"))).unwrap();
    assert_eq!(tech.omitted.statements(), 1);
    let LayerKind::Routing(wire) = &tech.layers[2].kind else {
        panic!("expected a routing layer")
    };
    assert_eq!(wire.width, 200);
    assert_eq!(wire.spacing, [200]);

    // Left open, each table stops at the token that cannot continue it.
    assert_eq!(
        assert_error_at(&library(RoutingLayer, table), "WIDTH 0.2 ;\n"),
        "expected ;"
    );
    for (slot, open, offending) in [
        (
            RoutingLayer,
            "DCCURRENTDENSITY AVERAGE WIDTH 0.2 2 ; TABLEENTRIES 2 1.5",
            "WIDTH 0.2 ;\n",
        ),
        (
            RoutingLayer,
            "DCCURRENTDENSITY AVERAGE WIDTH 0.2 2 TABLEENTRIES 2 1.5 ;",
            "TABLEENTRIES",
        ),
        (
            RoutingLayer,
            "ACCURRENTDENSITY RMS FREQUENCY 10 100 ; TABLEENTRIES ;",
            "; WIDTH 0.2",
        ),
        (
            RoutingLayer,
            "SPACINGTABLE PARALLELRUNLENGTH 0 1 WIDTH 0 0.2 0.2 OFFSET",
            "OFFSET",
        ),
        (
            RoutingLayer,
            "SPACINGTABLE TWOWIDTHS WIDTH 0 PRL ;",
            "; WIDTH 0.2",
        ),
        (
            CutLayer,
            "SPACINGTABLE ORTHOGONAL WITHIN 0.3 SPACING 0.3",
            "WIDTH 0.2",
        ),
        (
            CutLayer,
            "ARRAYSPACING CUTSPACING 0.3 ARRAYCUTS 4 SPACING 0.4",
            "WIDTH 0.2",
        ),
        (
            CutLayer,
            "ACCURRENTDENSITY PEAK FREQUENCY 1 ; CUTAREA 0.04 ; TABLEENTRIES 3",
            "WIDTH 0.2",
        ),
        (
            RoutingLayer,
            "ANTENNADIFFAREARATIO PWL ( ( 0 300 ) ( 0.1 900 ) ;",
            "; WIDTH 0.2",
        ),
        (RoutingLayer, "THICKNESS 0.3", "WIDTH 0.2 ;\n"),
    ] {
        assert_error_at(&library(slot, open), offending);
    }
    // A keyword that opens a table row reads as one: the layer's WIDTH
    // statement is taken for the next row and fails as a row.
    let source = library(
        RoutingLayer,
        "SPACINGTABLE INFLUENCE WIDTH 2 WITHIN 0.4 SPACING 0.4",
    );
    let error = lef::parse(&source).unwrap_err();
    assert_eq!(error.message, "expected WITHIN");
    assert_eq!(&source[error.span.start..error.span.end], ";");
    assert!(source[..error.span.start].ends_with("SPACING 0.4 WIDTH 0.2 "));
    // At the end of the input the span is empty and at the end.
    assert_error_at(
        "LAYER L TYPE ROUTING ; SPACINGTABLE PARALLELRUNLENGTH 0 WIDTH 0 0.2",
        "",
    );
}

#[test]
fn a_quoted_property_ends_at_the_semicolon_after_its_closing_quote() {
    let value = "PROPERTY Note \"a ; b\n  END Wire ; # not a comment\n  say \\\"c\\\" ;\" ;";
    for slot in [RoutingLayer, CutLayer, MastersliceLayer, OverlapLayer, Via] {
        let source = library(slot, value);
        let tech = lef::parse(&source).unwrap();
        assert_eq!(
            tech.omitted.kinds(),
            [omission(&source, (slot, "PROPERTY", 1, value))]
        );
        assert_eq!(modelled(tech), lef::parse(&library(Library, "")).unwrap());
    }
    let block = "PROPERTYDEFINITIONS LIBRARY Title STRING \"a ; END PROPERTYDEFINITIONS ; b\" ;
                 END PROPERTYDEFINITIONS";
    assert_eq!(
        lef::parse(&library(Library, block))
            .unwrap()
            .omitted
            .statements(),
        1
    );

    // No closing quote: the diagnostic marks where the string opened.
    let open = library(RoutingLayer, "PROPERTY Note \"a ; b ;");
    let error = lef::parse(&open).unwrap_err();
    let quote = open.find('"').unwrap();
    assert_eq!(error.span.start..error.span.end, quote..quote + 1);
    assert_eq!(error.message, "unterminated quoted string");
    let escaped = library(RoutingLayer, "PROPERTY Note \"a \\\" ;");
    assert_eq!(
        lef::parse(&escaped).unwrap_err().message,
        "unterminated quoted string"
    );
    // A closing quote with no semicolon after it.
    assert_eq!(
        assert_error_at(
            &library(RoutingLayer, "PROPERTY Note \"a ; b\""),
            "WIDTH 0.2 ;\n"
        ),
        "expected ;"
    );
    assert_eq!(
        assert_error_at(&library(Library, "BUSBITCHARS \"[]\""), "UNITS"),
        "expected ;"
    );
    let open = library(Library, "DIVIDERCHAR \"/ ;");
    let error = lef::parse(&open).unwrap_err();
    let quote = open.find('"').unwrap();
    assert_eq!(error.span.start..error.span.end, quote..quote + 1);
}

/// A `SPACINGTABLE` of parallel run lengths is kept with its rows, in any
/// ASCII case, with or without each row's greatest width, and written back
/// so the library reads the same. Its spacing for a wire is the row's
/// greatest value, taken from the row of the wire's width.
#[test]
fn a_spacingtable_of_parallel_run_lengths_is_kept_and_written_back() {
    let source = "VERSION 5.8 ; UNITS DATABASE MICRONS 1000 ; END UNITS
        LAYER M1 TYPE ROUTING ; DIRECTION HORIZONTAL ; PITCH 0.34 ; WIDTH 0.14 ;
          spacingTable
            PARALLELRUNLENGTH 0 0.4 2.2
            WIDTH 0 0.14 0.14 0.2
            WIDTH 0.5 1.4 0.2 0.3 0.4
            WIDTH 1.5 0.3 0.4 0.5 ;
          SPACING 0.1 ; END M1
        END LIBRARY";
    let tech = lef::parse(source).unwrap();
    assert!(tech.omitted.is_empty());
    let LayerKind::Routing(wire) = &tech.layers[0].kind else {
        panic!("a routing layer");
    };
    let table = wire.spacing_table.as_ref().expect("the table");
    assert_eq!(table.run_lengths, [0, 400, 2200]);
    assert_eq!(
        table.rows,
        [
            SpacingRow {
                min_width: 0,
                max_width: None,
                spacings: vec![140, 140, 200]
            },
            SpacingRow {
                min_width: 500,
                max_width: Some(1400),
                spacings: vec![200, 300, 400]
            },
            SpacingRow {
                min_width: 1500,
                max_width: None,
                spacings: vec![300, 400, 500]
            },
        ]
    );
    assert_eq!(wire.spacing, [100]);
    // The row of the width, and its longest run; the first row below every row.
    assert_eq!(table.spacing(140), Some(200));
    assert_eq!(table.spacing(500), Some(400));
    assert_eq!(table.spacing(1600), Some(500));
    assert_eq!(table.spacing(0), Some(200));
    // sky130's own form: one run length, two widths, the commented plain rules.
    let sky130 = lef::parse(
        "VERSION 5.8 ; UNITS DATABASE MICRONS 1000 ; END UNITS
        LAYER met2 TYPE ROUTING ; DIRECTION VERTICAL ; PITCH 0.46 ; WIDTH 0.14 ;
          SPACINGTABLE PARALLELRUNLENGTH 0 WIDTH 0 0.14 WIDTH 3 0.28 ; END met2
        END LIBRARY",
    )
    .unwrap();
    let LayerKind::Routing(met2) = &sky130.layers[0].kind else {
        panic!("a routing layer");
    };
    assert_eq!(
        met2.spacing_table.as_ref().unwrap().spacing(met2.width),
        Some(140)
    );
    assert_eq!(
        met2.spacing_table.as_ref().unwrap().spacing(3000),
        Some(280)
    );
    let text = lef::write(&tech).unwrap();
    assert!(text.contains("  SPACING 0.1 ;\n  SPACINGTABLE PARALLELRUNLENGTH 0 0.4 2.2\n    WIDTH 0 0.14 0.14 0.2\n    WIDTH 0.5 1.4 0.2 0.3 0.4\n    WIDTH 1.5 0.3 0.4 0.5 ;\n"), "{text}");
    let back = lef::parse(&text).unwrap();
    assert_eq!(back, tech);
    assert_eq!(lef::write(&back).unwrap(), text);
    // The other tables stay omitted, beside a modelled one.
    let other = source.replace(
        "SPACING 0.1 ; END M1",
        "SPACING 0.1 ; SPACINGTABLE TWOWIDTHS WIDTH 0 0.2 0.3 ; SPACINGTABLE INFLUENCE WIDTH 2 WITHIN 0.4 SPACING 0.4 ; END M1",
    );
    let tech = lef::parse(&other).unwrap();
    assert_eq!(
        tech.omitted.kinds(),
        [omission(
            &other,
            (RoutingLayer, "SPACINGTABLE", 2, "SPACINGTABLE TWOWIDTHS")
        )]
    );
    assert!(matches!(&tech.layers[0].kind, LayerKind::Routing(w) if w.spacing_table.is_some()));
    // A table with no run length, or a row with too few spacings, is a
    // diagnostic at the keyword that stands where a number should.
    assert_error_at(
        &source.replace("PARALLELRUNLENGTH 0 0.4 2.2", "PARALLELRUNLENGTH"),
        "WIDTH 0 0.14",
    );
    assert_error_at(
        &source.replace("WIDTH 0 0.14 0.14 0.2", "WIDTH 0 0.14"),
        "WIDTH 0.5 1.4",
    );
    // A second table on the layer is refused.
    assert_error_at(
        &source.replace(
            "SPACING 0.1 ; END M1",
            "SPACING 0.1 ; SPACINGTABLE PARALLELRUNLENGTH 0 WIDTH 0 0.2 ; END M1",
        ),
        "SPACINGTABLE PARALLELRUNLENGTH 0 WIDTH 0 0.2",
    );
}

#[test]
fn invalid_spacing_tables_are_rejected_in_lef_text_and_public_models() {
    let text = library(
        RoutingLayer,
        "SPACINGTABLE PARALLELRUNLENGTH 0 WIDTH 0 0.2 ;",
    );
    for bad in [
        "PARALLELRUNLENGTH -1 WIDTH 0 0.2",
        "PARALLELRUNLENGTH 1 0 WIDTH 0 0.2 0.2",
        "PARALLELRUNLENGTH 0 WIDTH -1 0.2",
        "PARALLELRUNLENGTH 0 WIDTH 1 0.5 0.2",
        "PARALLELRUNLENGTH 0 WIDTH 1 0.2 WIDTH 0 0.1",
        "PARALLELRUNLENGTH 0 WIDTH 0 -2",
    ] {
        let error = lef::parse(&text.replace("PARALLELRUNLENGTH 0 WIDTH 0 0.2", bad)).unwrap_err();
        assert!(error.message.contains("SPACINGTABLE"), "{error:?}");
    }

    let valid = lef::parse(&text).unwrap();
    for (lengths, widths) in [
        (vec![0], vec![]),
        (vec![], vec![vec![]]),
        (vec![0], vec![vec![]]),
        (vec![0], vec![vec![10, 20]]),
        (vec![0, 10], vec![vec![10, -2]]),
    ] {
        let mut tech = valid.clone();
        let layer = tech
            .layers
            .iter_mut()
            .find(|layer| layer.name == "Wire")
            .unwrap();
        let LayerKind::Routing(wire) = &mut layer.kind else {
            panic!("routing layer")
        };
        wire.spacing_table = Some(lef::SpacingTable {
            run_lengths: lengths,
            rows: widths
                .into_iter()
                .map(|spacings| SpacingRow {
                    min_width: 0,
                    max_width: None,
                    spacings,
                })
                .collect(),
        });
        assert!(
            matches!(lef::write(&tech), Err(WriteError::InvalidSpacingTable { layer, .. }) if layer == "Wire")
        );
    }
}

#[test]
fn modelled_spacing_and_resistance_forms_are_kept_and_not_counted() {
    // Routing sheet resistance is outside the model. The lumped resistance
    // of a fixed via and the per-cut resistance of a generated rule are in it.
    let source = "LAYER Low TYPE ROUTING ; DIRECTION HORIZONTAL ; PITCH 1 ; WIDTH 0.5 ;
                    RESISTANCE RPERSQ 0.08 ; SPACING 0.5 ; END Low
                  LAYER Hole TYPE CUT ; SPACING 0.5 ; SPACING 0.6 CENTERTOCENTER ;
                    SPACING 0.7 SAMENET ; SPACING 0.8 CENTERTOCENTER SAMENET ; END Hole
                  LAYER High TYPE ROUTING ; DIRECTION VERTICAL ; PITCH 1 ; WIDTH 0.5 ; END High
                  VIARULE Gen GENERATE LAYER Low ; ENCLOSURE 0.1 0.1 ; LAYER High ;
                    ENCLOSURE 0.1 0.1 ; LAYER Hole ; RECT 0 0 0.5 0.5 ; SPACING 1 BY 1 ;
                    RESISTANCE 1.5 ; END Gen
                  VIA Fixed RESISTANCE 2.5 ; LAYER Low ; RECT 0 0 1 1 ; LAYER Hole ;
                    RECT 0 0 1 1 ; LAYER High ; RECT 0 0 1 1 ; END Fixed
                  END LIBRARY";
    let tech = lef::parse(source).unwrap();
    assert_eq!(
        tech.omitted.kinds(),
        [omission(
            source,
            (RoutingLayer, "RESISTANCE", 1, "RESISTANCE RPERSQ")
        )]
    );
    assert_eq!(tech.vias[0].resistance, Some(Ohms(2.5)));
    assert_eq!(tech.via_rules[0].cut.resistance, Some(Ohms(1.5)));
    let LayerKind::Routing(low) = &tech.layers[0].kind else {
        panic!("expected a routing layer")
    };
    assert_eq!(low.spacing, [50]);
    let LayerKind::Cut(hole) = &tech.layers[1].kind else {
        panic!("expected a cut layer")
    };
    let spacing: Vec<_> = hole
        .spacing
        .iter()
        .map(|rule| (rule.distance, rule.center_to_center, rule.same_net))
        .collect();
    assert_eq!(
        spacing,
        [
            (50, false, false),
            (60, true, false),
            (70, false, true),
            (80, true, true)
        ]
    );
}

#[test]
fn a_fixed_via_keeps_its_resistance_before_between_or_after_its_layers() {
    // “Via” writes RESISTANCE ahead of the LAYER entries. Technology files
    // also put it after the geometry, so the reader takes it in either place.
    let via = |before: &str, between: &str, after: &str| {
        format!(
            "LAYER Low TYPE ROUTING ; DIRECTION HORIZONTAL ; PITCH 1 ; WIDTH 0.5 ; END Low
             LAYER Hole TYPE CUT ; SPACING 0.5 ; END Hole
             LAYER High TYPE ROUTING ; DIRECTION VERTICAL ; PITCH 1 ; WIDTH 0.5 ; END High
             VIA Fixed {before} LAYER Low ; RECT 0 0 1 1 ; {between} LAYER Hole ;
               RECT 0 0 1 1 ; LAYER High ; RECT 0 0 1 1 ; RECT 1 0 2 1 ; {after} END Fixed
             END LIBRARY"
        )
    };
    let first = lef::parse(&via("RESISTANCE 4.5 ;", "", "")).unwrap();
    assert_eq!(first.vias[0].resistance, Some(Ohms(4.5)));
    assert_eq!(first.vias[0].layers[2].shapes.len(), 2);
    assert!(first.omitted.is_empty());
    for source in [
        via("", "RESISTANCE 4.5 ;", ""),
        via("", "", "RESISTANCE 4.5 ;"),
        via("", "", "resistance 4.5 ;"),
    ] {
        assert_eq!(lef::parse(&source).unwrap(), first, "{source}");
    }

    // The writer emits it ahead of the layers, and that text reads back.
    let text = lef::write(&first).unwrap();
    let written = &text[text.find("VIA Fixed").unwrap()..];
    assert!(written.find("RESISTANCE 4.5 ;").unwrap() < written.find("LAYER").unwrap());
    assert_eq!(lef::parse(&text).unwrap(), first);

    // A property on either side of it is counted and changes nothing else.
    for after in [
        "RESISTANCE 4.5 ; PROPERTY Reuse 4 ;",
        "PROPERTY Reuse 4 ; RESISTANCE 4.5 ;",
    ] {
        let source = via("", "", after);
        let tech = lef::parse(&source).unwrap();
        assert_eq!(
            tech.omitted.kinds(),
            [omission(&source, (Via, "PROPERTY", 1, "PROPERTY Reuse"))]
        );
        assert_eq!(modelled(tech), first);
    }

    // It is still one value, once, with its semicolon.
    for (source, offending, message) in [
        (
            via("RESISTANCE 1 ;", "", "RESISTANCE 2 ;"),
            "RESISTANCE 2",
            "duplicate RESISTANCE",
        ),
        (
            via("", "RESISTANCE 1 ;", "RESISTANCE 2 ;"),
            "RESISTANCE 2",
            "duplicate RESISTANCE",
        ),
        (
            via("", "", "RESISTANCE ;"),
            "; END Fixed",
            "expected a resistance in ohms",
        ),
        (via("", "", "RESISTANCE 4.5"), "END Fixed", "expected ;"),
        (
            via("", "", "RESISTANCE RPERSQ 4.5 ;"),
            "RPERSQ",
            "expected a resistance in ohms",
        ),
    ] {
        assert_eq!(assert_error_at(&source, offending), message, "{source}");
    }
    // A layer still needs a shape before anything else follows it.
    assert_eq!(
        assert_error_at(
            &via("", "", "LAYER Low ; RESISTANCE 4.5 ;"),
            "RESISTANCE 4.5"
        ),
        "expected RECT or POLYGON"
    );
}

/// `source` with the marks `⟦` and `⟧` removed, and the byte range of the
/// text they enclosed.
fn unmarked(source: &str) -> (String, std::ops::Range<usize>) {
    let open = source.find('⟦').expect("an opening mark");
    let close = source.find('⟧').expect("a closing mark");
    let token = &source[open + '⟦'.len_utf8()..close];
    let source = source.replace(['⟦', '⟧'], "");
    let span = open..open + token.len();
    assert_eq!(&source[span.clone()], token);
    (source, span)
}

/// An original cell file in the shape the open PDKs ship: the header of a
/// technology file, a macro of every class those libraries use, and pins
/// with antenna areas, a shape and a net expression.
const CELLS: &str = "\
    VERSION 5.7 ;
    NOWIREEXTENSIONATPIN ON ;
    DIVIDERCHAR \"/\" ;
    BUSBITCHARS \"[]\" ;
    MACRO Tape
      CLASS CORE SPACER ;
      FOREIGN Tape_Gate 0 0 N ;
      ORIGIN 0 0 ;
      SIZE 0.21 BY 1.68 ;
      SYMMETRY X Y ;
      SITE Stripe ;
      OBS
        LAYER Rail_1 ;
          RECT 0 0 0.21 1.68 ;
      END
    END Tape
    MACRO Tap
      CLASS CORE WELLTAP ;
      SIZE 0.21 BY 1.68 ;
      SITE Stripe ;
      PIN VPWR
        DIRECTION INOUT ; USE POWER ; SHAPE ABUTMENT ;
        ANTENNAGATEAREA 0.126 ;
        PORT LAYER Rail_1 ; RECT 0 0 0.21 0.2 ; END
      END VPWR
      PIN VGND
        DIRECTION INOUT ; USE GROUND ; SHAPE ABUTMENT ;
        ANTENNAGATEAREA 0.126 ;
        PORT LAYER Rail_1 ; RECT 0 1.48 0.21 1.68 ; END
      END VGND
    END Tap
    MACRO Diode
      CLASS CORE ANTENNACELL ;
      SIZE 0.21 BY 1.68 ;
      SITE Stripe ;
      PIN DIODE
        DIRECTION INOUT ; USE SIGNAL ; SHAPE ABUTMENT ;
        ANTENNAGATEAREA 0.2475 ;
        ANTENNADIFFAREA 0.429 ;
        PORT LAYER Rail_1 ; RECT 0 0.2 0.21 1.48 ; END
      END DIODE
    END Diode
    MACRO Tie
      CLASS CORE TIEHIGH ;
      SIZE 0.42 BY 1.68 ;
      SITE Stripe ;
      PIN Z
        DIRECTION OUTPUT ; USE SIGNAL ; NETEXPR \"rail VDD\" ;
        ANTENNAMODEL OXIDE2 ;
        ANTENNAGATEAREA 0.495 LAYER Rail_1 ;
        ANTENNADIFFAREA 0.891 LAYER Rail_1 ;
        PORT LAYER Rail_2 ; RECT 0.19 1.19 0.23 1.23 ; END
      END Z
    END Tie
    MACRO Edge
      CLASS ENDCAP PRE ;
      SIZE 0.21 BY 1.68 ;
      SITE Stripe ;
    END Edge
    END LIBRARY";

const CELL_KINDS: [Expected; 8] = [
    (
        Library,
        "NOWIREEXTENSIONATPIN",
        1,
        "NOWIREEXTENSIONATPIN ON",
    ),
    (Library, "DIVIDERCHAR", 1, "DIVIDERCHAR \"/\""),
    (Library, "BUSBITCHARS", 1, "BUSBITCHARS \"[]\""),
    (MacroPin, "SHAPE", 3, "SHAPE ABUTMENT"),
    (MacroPin, "ANTENNAGATEAREA", 4, "ANTENNAGATEAREA 0.126"),
    (MacroPin, "ANTENNADIFFAREA", 2, "ANTENNADIFFAREA 0.429"),
    (MacroPin, "NETEXPR", 1, "NETEXPR \"rail VDD\""),
    (MacroPin, "ANTENNAMODEL", 1, "ANTENNAMODEL OXIDE2"),
];

#[test]
fn a_cell_load_records_each_omitted_statement_with_its_count_and_first_span() {
    let technology = lef::parse(RULES).unwrap();
    let mut library = technology.clone();
    let record = lef::load_cells(CELLS, &mut library).unwrap();
    let expected: Vec<Omission> = CELL_KINDS
        .iter()
        .map(|&kind| omission_in(OmissionInput::Cells, CELLS, kind))
        .collect();
    assert_eq!(record.kinds(), expected);
    assert_eq!(record.statements(), 14);
    assert!(record
        .kinds()
        .iter()
        .all(|kind| kind.input == OmissionInput::Cells));
    // The library holds the technology record, then the cell record.
    let mut combined = technology.omitted.kinds().to_vec();
    combined.extend(record.kinds().iter().cloned());
    assert_eq!(library.omitted.kinds(), combined);
    assert_eq!(
        library.omitted.statements(),
        technology.omitted.statements() + record.statements()
    );
    assert_eq!(
        input_kinds(&library.omitted, OmissionInput::Technology),
        technology.omitted.kinds()
    );

    // The modelled data around the omitted statements is intact.
    let names: Vec<_> = library
        .macros
        .iter()
        .skip(technology.macros.len())
        .map(|mac| mac.name.as_str())
        .collect();
    assert_eq!(names, ["Tape", "Tap", "Diode", "Tie", "Edge"]);
    let [tape, tap, diode, tie, edge] = &library.macros[technology.macros.len()..] else {
        panic!("expected the five cells")
    };
    assert_eq!(tape.class, MacroClass::Core(Some(CoreSubclass::Spacer)));
    assert_eq!(tap.class, MacroClass::Core(Some(CoreSubclass::Welltap)));
    assert_eq!(
        diode.class,
        MacroClass::Core(Some(CoreSubclass::Antennacell))
    );
    assert_eq!(tie.class, MacroClass::Core(Some(CoreSubclass::Tiehigh)));
    assert_eq!(edge.class, MacroClass::Endcap(EndcapSubclass::Pre));
    assert_eq!(tape.size, Some((420, 3360)));
    assert_eq!(
        tape.obstructions,
        [LayerGeometry {
            layer: "Rail_1".into(),
            shapes: vec![Shape::Rect((0, 0), (420, 3360))]
        }]
    );
    assert_eq!(tap.pins[0].direction, PinDirection::Inout);
    assert_eq!(tap.pins[0].purpose, PinUse::Power);
    assert_eq!(
        tap.pins[0].ports[0].geometry,
        [LayerGeometry {
            layer: "Rail_1".into(),
            shapes: vec![Shape::Rect((0, 0), (420, 400))]
        }]
    );
    assert_eq!(
        tie.pins[0].ports[0].geometry,
        [LayerGeometry {
            layer: "Rail_2".into(),
            shapes: vec![Shape::Rect((380, 2380), (460, 2460))]
        }]
    );
}

#[test]
fn a_keyword_in_both_files_is_listed_once_per_input() {
    let technology = lef::parse(RULES).unwrap();
    let technology_offset = RULES.find("DIVIDERCHAR").unwrap();
    let cell_offset = CELLS.find("DIVIDERCHAR").unwrap();
    assert_ne!(technology_offset, cell_offset);
    let mut library = technology.clone();
    lef::load_cells(CELLS, &mut library).unwrap();
    let listed: Vec<_> = library
        .omitted
        .kinds()
        .iter()
        .filter(|kind| kind.keyword == "DIVIDERCHAR")
        .map(|kind| (kind.input, kind.count, kind.first.start, kind.first.end))
        .collect();
    assert_eq!(
        listed,
        [
            (
                OmissionInput::Technology,
                1,
                technology_offset,
                technology_offset + "DIVIDERCHAR".len()
            ),
            (
                OmissionInput::Cells,
                1,
                cell_offset,
                cell_offset + "DIVIDERCHAR".len()
            )
        ]
    );
    // Each span reads the keyword in the input it names.
    for kind in library.omitted.kinds() {
        let source = match kind.input {
            OmissionInput::Technology => RULES,
            OmissionInput::Cells => CELLS,
        };
        assert_eq!(
            &source[kind.first.start..kind.first.end],
            kind.keyword,
            "{kind:?}"
        );
    }
}

#[test]
fn a_cell_load_reads_all_three_versions_and_a_rejected_load_changes_nothing() {
    let technology = lef::parse(RULES).unwrap();
    assert!(!technology.omitted.is_empty());
    let mut library = technology.clone();
    for (version, name) in [("5.6", "Early"), ("5.7", "Mid"), ("5.8", "Late")] {
        let cells = format!("VERSION {version} ; MACRO {name} END {name} END LIBRARY");
        let record = lef::load_cells(&cells, &mut library).unwrap();
        assert!(record.is_empty());
    }
    let names: Vec<_> = library.macros.iter().map(|mac| mac.name.as_str()).collect();
    assert_eq!(&names[names.len() - 3..], ["Early", "Mid", "Late"]);
    // Loads that omitted nothing leave the technology record as it was.
    assert_eq!(library.omitted, technology.omitted);
    lef::load_cells(CELLS, &mut library).unwrap();
    let loaded = library.clone();

    let port = "PORT LAYER Rail_1 ; RECT 0 0 0.1 0.1 ; END END p END New END LIBRARY";
    for (input, message) in [
        (
            "VERSION ⟦5.5⟧ ; MACRO New END New END LIBRARY",
            "unsupported LEF version: expected 5.6, 5.7 or 5.8",
        ),
        (
            "UNITS ⟦TIME⟧ NANOSECONDS 1 ; END UNITS MACRO New END New END LIBRARY",
            "unsupported cell LEF statement",
        ),
        (
            "UNITS DATABASE MICRONS 2000 ; ⟦CURRENT⟧ MILLIAMPS 1 ; END UNITS END LIBRARY",
            "unsupported cell LEF statement",
        ),
        (
            "⟦LAYER⟧ Other TYPE CUT ; END Other END LIBRARY",
            "unsupported cell LEF statement",
        ),
        (
            "⟦SITE⟧ Other CLASS CORE ; SIZE 1 BY 1 ; END Other END LIBRARY",
            "unsupported cell LEF statement",
        ),
        (
            "⟦MANUFACTURINGGRID⟧ 0.005 ; MACRO New END New END LIBRARY",
            "unsupported cell LEF statement",
        ),
        (
            "⟦SOURCE⟧ USER ; MACRO New END New END LIBRARY",
            "unsupported cell LEF statement",
        ),
        (
            "NOWIREEXTENSIONATPIN ⟦;⟧ MACRO New END New END LIBRARY",
            "expected ON or OFF",
        ),
        (
            "MACRO New PIN p DIRECTION INPUT ; ANTENNAGATEAREA 0.1 LAYER ⟦;⟧ {port}",
            "expected a LEF/DEF identifier",
        ),
        (
            "MACRO New PIN p DIRECTION INPUT ; ANTENNAGATEAREA ⟦wide⟧ ; {port}",
            "expected a number",
        ),
        (
            "MACRO New PIN p DIRECTION INPUT ; NETEXPR ⟦VDD⟧ ; {port}",
            "expected a quoted string",
        ),
        (
            "MACRO New PIN p DIRECTION INPUT ; NETEXPR ⟦\"VDD\"⟧ ; {port}",
            "expected an alphanumeric property name and a default net name in the quotes",
        ),
        (
            "MACRO New PIN p DIRECTION INPUT ; NETEXPR \"rail VDD\" ⟦PINITNAME⟧ ; {port}",
            "expected ;",
        ),
        (
            "MACRO New PIN p DIRECTION INPUT ; ANTENNAMODEL ⟦OXIDE5⟧ ; {port}",
            "expected OXIDE1 to OXIDE4",
        ),
        (
            "MACRO New PIN p DIRECTION INPUT ; ⟦THICKNESS⟧ 0.3 ; {port}",
            "expected a pin property or END",
        ),
        (
            "MACRO New PIN p DIRECTION INPUT ; ANTENNAGATEAREA ⟦;⟧ {port}",
            "expected a number",
        ),
        (
            "MACRO New PIN p DIRECTION INPUT ; SHAPE ⟦;⟧ {port}",
            "expected ABUTMENT or RING or FEEDTHRU",
        ),
        (
            "MACRO New ⟦SHAPE⟧ ABUTMENT ; END New END LIBRARY",
            "expected a macro property or END",
        ),
        (
            "MACRO New PIN p DIRECTION INPUT ; ⟦PROPERTY⟧ Note 1 ; {port}",
            "expected a pin property or END",
        ),
    ] {
        let marked = input.replace("{port}", port);
        let (source, span) = unmarked(&marked);
        let error = lef::load_cells(&source, &mut library).unwrap_err();
        assert_eq!(error.message, message, "{source}");
        assert_eq!(error.span.start..error.span.end, span, "{source}: {error}");
        assert_eq!(library, loaded, "{source}");
    }

    // A later load adds to the record of the earlier one.
    let second = String::from(
        "MACRO Later PIN q DIRECTION INPUT ; SHAPE ABUTMENT ; NETEXPR \"gate Q\" ; \
         PORT LAYER Rail_1 ; RECT 0 0 0.1 0.1 ; END END q END Later END LIBRARY",
    );
    let record = lef::load_cells(&second, &mut library).unwrap();
    assert_eq!(
        record.kinds(),
        [
            omission_in(
                OmissionInput::Cells,
                &second,
                (MacroPin, "SHAPE", 1, "SHAPE ABUTMENT")
            ),
            omission_in(
                OmissionInput::Cells,
                &second,
                (MacroPin, "NETEXPR", 1, "NETEXPR \"gate Q\"")
            )
        ]
    );
    let combined: Vec<_> = library
        .omitted
        .kinds()
        .iter()
        .filter(|kind| kind.keyword == "SHAPE" || kind.keyword == "NETEXPR")
        .map(|kind| (kind.input, kind.keyword, kind.count, kind.first.start))
        .collect();
    assert_eq!(
        combined,
        [
            (
                OmissionInput::Cells,
                "SHAPE",
                4,
                CELLS.find("SHAPE").unwrap()
            ),
            (
                OmissionInput::Cells,
                "NETEXPR",
                2,
                CELLS.find("NETEXPR").unwrap()
            ),
        ]
    );
}

#[test]
fn the_modelled_cells_equal_a_twin_without_the_omitted_statements() {
    let mut stripped = CELLS.to_string();
    for statement in [
        "NOWIREEXTENSIONATPIN ON ;",
        "DIVIDERCHAR \"/\" ;",
        "BUSBITCHARS \"[]\" ;",
        "SHAPE ABUTMENT ;",
        "ANTENNAGATEAREA 0.126 ;",
        "ANTENNAGATEAREA 0.2475 ;",
        "ANTENNADIFFAREA 0.429 ;",
        "NETEXPR \"rail VDD\" ;",
        "ANTENNAMODEL OXIDE2 ;",
        "ANTENNAGATEAREA 0.495 LAYER Rail_1 ;",
        "ANTENNADIFFAREA 0.891 LAYER Rail_1 ;",
    ] {
        assert!(stripped.contains(statement), "{statement}");
        stripped = stripped.replace(statement, "");
    }
    assert_ne!(stripped, CELLS);
    let technology = lef::parse(MODELLED).unwrap();
    let mut with = technology.clone();
    let record = lef::load_cells(CELLS, &mut with).unwrap();
    let mut without = technology.clone();
    assert!(lef::load_cells(&stripped, &mut without).unwrap().is_empty());
    assert_eq!(modelled(with), without);
    assert_eq!(lef::parse(&lef::write(&without).unwrap()).unwrap(), without);
    assert_eq!(record.statements(), 14);
}

#[test]
fn the_writer_reports_a_loss_that_lies_in_the_cell_file_alone() {
    let technology = lef::parse(MODELLED).unwrap();
    assert!(technology.omitted.is_empty());
    let mut library = technology.clone();
    let record = lef::load_cells(CELLS, &mut library).unwrap();
    assert_eq!(record.statements(), 14);
    assert_eq!(lef::write(&library), Err(WriteError::OmittedStatements(14)));
    // Setting the record aside writes the modelled subset, which is lossless.
    library.omitted = Omissions::default();
    let text = lef::write(&library).unwrap();
    assert!(text.contains("\n  CLASS CORE SPACER ;\n"));
    assert!(text.contains("\n  CLASS ENDCAP PRE ;\n"));
    assert_eq!(lef::parse(&text).unwrap(), library);
    assert_eq!(lef::write(&lef::parse(&text).unwrap()).unwrap(), text);
}

#[test]
fn omitted_values_are_read_as_numbers_and_not_scaled_to_database_units() {
    // 0.0001 microns is off the 100 DBU grid: a diagnostic where the model
    // holds the distance, and accepted where it does not.
    let layer = |statement: &str| {
        format!(
            "LAYER L TYPE ROUTING ; DIRECTION VERTICAL ; PITCH 1 ; WIDTH 1 ; {statement} END L
             END LIBRARY"
        )
    };
    assert_error_at(&layer("SPACING 0.0001 ;"), "0.0001");
    for statement in [
        "SPACING 0.0001 SAMENET ;",
        "MINWIDTH 0.0001 ;",
        "THICKNESS 1e-4 ;",
        "AREA +.0001 ;",
    ] {
        let tech = lef::parse(&layer(statement)).unwrap();
        assert_eq!(tech.omitted.statements(), 1, "{statement}");
    }
}

#[test]
fn a_minimum_cut_count_is_an_integer_beside_a_width_of_any_number() {
    let layer = |statement: &str| {
        format!(
            "VERSION 5.8 ;
             LAYER M1 TYPE ROUTING ; DIRECTION HORIZONTAL ; PITCH 1 ; WIDTH 1 ; {statement} END M1
             END LIBRARY"
        )
    };
    for count in ["1.5", "2.0", "2e0"] {
        let source = layer(&format!("MINIMUMCUT {count} WIDTH 2 ;"));
        assert_eq!(
            assert_error_at(&source, count),
            "expected an integer",
            "{count}"
        );
    }
    let source = layer("MINIMUMCUT 2 WIDTH 0.9 ;");
    let tech = lef::parse(&source).unwrap();
    assert_eq!(
        tech.omitted.kinds(),
        [omission(
            &source,
            (RoutingLayer, "MINIMUMCUT", 1, "MINIMUMCUT")
        )]
    );
    assert_eq!(lef::write(&tech), Err(WriteError::OmittedStatements(1)));
}

#[test]
fn writer_reports_that_omitted_statements_cannot_be_reproduced() {
    let tech = lef::parse(RULES).unwrap();
    assert_eq!(
        lef::write(&tech),
        Err(WriteError::OmittedStatements(tech.omitted.statements()))
    );
    assert_eq!(
        WriteError::OmittedStatements(94).to_string(),
        "the library omits 94 statements that the writer cannot reproduce"
    );
    let one = lef::parse("USEMINSPACING OBS ON ; END LIBRARY").unwrap();
    assert_eq!(lef::write(&one), Err(WriteError::OmittedStatements(1)));

    // Setting the record aside writes the modelled subset, which is lossless.
    let subset = modelled(tech.clone());
    let text = lef::write(&subset).unwrap();
    assert_eq!(lef::parse(&text).unwrap(), subset);
    assert_eq!(lef::write(&lef::parse(&text).unwrap()).unwrap(), text);
    assert_ne!(subset, tech);
}

#[test]
fn fully_modelled_libraries_have_an_empty_record() {
    for source in [
        include_str!("fixtures/technology.lef"),
        include_str!("fixtures/macros.lef"),
        MODELLED,
    ] {
        let tech = lef::parse(source).unwrap();
        assert!(tech.omitted.is_empty());
        assert_eq!(tech.omitted, Omissions::default());
        assert_eq!(tech.omitted.kinds(), []);
        assert_eq!(tech.omitted.statements(), 0);
        assert_eq!(lef::parse(&lef::write(&tech).unwrap()).unwrap(), tech);
    }
}
