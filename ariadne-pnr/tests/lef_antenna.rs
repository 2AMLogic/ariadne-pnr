//! The antenna statements and `THICKNESS`: read, kept and written back.
//! Statement grammar: *LEF/DEF 5.8 Language Reference*, “Layer (Cut)”,
//! “Layer (Routing)” and “Macro Pin”.
use ariadne_pnr::lef::{
    self, AntennaFactor, AntennaRatio, AntennaRule, LayerKind, OxideModel, PinAntenna, PinArea,
    Technology,
};
use std::num::NonZeroU8;

const TECH: &str = "version 5.8 ;
Units Database Microns 2000 ; End Units
Layer M1 Type Routing ; Direction Horizontal ; Pitch 0.2 ; Width 0.1 ;
  Thickness 0.35 ;
  AntennaModel oxide2 ;
  antennaAreaRatio 400 ; AntennaDiffAreaRatio Pwl ( ( 0 400 ) ( 0.5 2000 ) ) ;
  AntennaCumAreaRatio 800 ; AntennaCumDiffAreaRatio 900 ;
  AntennaSideAreaRatio 100 ; AntennaDiffSideAreaRatio 200 ;
  AntennaCumSideAreaRatio 300 ; AntennaCumDiffSideAreaRatio pwl ( ( 0 1 ) ( 1 2 ) ) ;
  AntennaAreaFactor 1.5 DiffUseOnly ; AntennaSideAreaFactor 0.5 ;
  AntennaCumRoutingPlusCut ; AntennaGatePlusDiff 2 ; AntennaAreaMinusDiff 3 ;
  AntennaAreaDiffReducePWL ( ( 0 1 ) ( 1 0.25 ) ) ;
End M1
Layer V1 Type Cut ; AntennaAreaRatio 20 ; End V1
End Library
";

/// A cell file of its own, declaring the technology's units.
const CELL: &str = "version 5.8 ;
Units Database Microns 2000 ; End Units
Macro C Size 1 By 1 ;
  Pin A Direction Input ;
    AntennaPartialMetalArea 0.25 Layer M1 ; AntennaPartialMetalSideArea 0.5 ;
    antennaPartialCutArea 0.0625 layer V1 ;
    AntennaModel Oxide4 ; AntennaGateArea 0.126 Layer M1 ;
    AntennaDiffArea 0.434 Layer M1 ;
    Port Layer M1 ; Rect 0 0 0.1 0.1 ; End
  End A
End C
End Library
";

fn read(technology: &str, cells: &str) -> Technology {
    let mut library = lef::parse(technology).expect("the technology reads");
    lef::load_cells(cells, &mut library).expect("the cells read");
    library
}

fn oxide(number: u8) -> OxideModel {
    OxideModel(NonZeroU8::new(number).expect("nonzero"))
}

#[test]
fn separate_files_with_their_own_units_keep_their_values_through_a_write() {
    let library = read(TECH, CELL);
    assert!(library.omitted.is_empty(), "{:?}", library.omitted);
    let LayerKind::Routing(metal) = &library.layers[0].kind else {
        panic!("a routing layer")
    };
    assert_eq!(metal.thickness, Some(700));
    assert_eq!(metal.antenna.len(), 15);
    assert_eq!(metal.antenna[0], AntennaRule::Model(oxide(2)));
    assert_eq!(
        metal.antenna[2],
        AntennaRule::DiffAreaRatio(AntennaRatio::Piecewise(vec![(0.0, 400.0), (0.5, 2000.0)]))
    );
    assert_eq!(
        metal.antenna[9],
        AntennaRule::AreaFactor(AntennaFactor {
            value: 1.5,
            diffuse_only: true
        })
    );
    let area = |value, layer: Option<&str>| PinArea {
        value,
        layer: layer.map(Into::into),
    };
    let pin = &library.macros[0].pins[0];
    assert_eq!(
        pin.antenna,
        [
            PinAntenna::PartialMetalArea(area(0.25, Some("M1"))),
            PinAntenna::PartialMetalSideArea(area(0.5, None)),
            PinAntenna::PartialCutArea(area(0.0625, Some("V1"))),
            PinAntenna::Model(oxide(4)),
            PinAntenna::GateArea(area(0.126, Some("M1"))),
            PinAntenna::DiffArea(area(0.434, Some("M1"))),
        ]
    );
    let written = lef::write(&library).expect("the library writes");
    let again = lef::parse(&written).expect("what was written reads");
    assert_eq!(again.layers, library.layers);
    assert_eq!(again.macros, library.macros);
}

#[test]
fn another_unit_declaration_scales_thickness_and_no_antenna_value() {
    let at_1000 = |text: &str| text.replace("Microns 2000", "Microns 1000");
    let (coarse, fine) = (read(&at_1000(TECH), &at_1000(CELL)), read(TECH, CELL));
    let routing = |library: &Technology| match &library.layers[0].kind {
        LayerKind::Routing(metal) => (metal.thickness, metal.antenna.clone()),
        _ => panic!("a routing layer"),
    };
    assert_eq!(routing(&coarse).0, Some(350));
    assert_eq!(routing(&coarse).1, routing(&fine).1);
    assert_eq!(
        coarse.macros[0].pins[0].antenna,
        fine.macros[0].pins[0].antenna
    );
    // The two files of one library must agree on their units.
    let mut technology = lef::parse(TECH).expect("the technology reads");
    assert!(lef::load_cells(&at_1000(CELL), &mut technology).is_err());
}

#[test]
fn a_malformed_statement_is_a_diagnostic_at_its_token() {
    let technology = lef::parse(TECH).expect("the technology reads");
    let layer = |kind: &str, statement: &str| {
        format!("VERSION 5.8 ; LAYER L TYPE {kind} ; {statement} END L END LIBRARY")
    };
    let routing = "DIRECTION HORIZONTAL ; PITCH 0.2 ; WIDTH 0.1 ;";
    for (kind, statement, offending) in [
        ("CUT", "ANTENNASIDEAREARATIO 1 ;", "ANTENNASIDEAREARATIO"),
        ("CUT", "ANTENNAAREARATIO -4 ;", "-4"),
        ("CUT", "ANTENNAAREARATIO nan ;", "nan"),
        ("CUT", "ANTENNAMODEL OXIDE33 ;", "OXIDE33"),
        (
            "CUT",
            "ANTENNADIFFAREARATIO PWL ( ( 1 2 ) ( 0.25 3 ) ) ;",
            "0.25",
        ),
    ] {
        let source = layer(kind, statement);
        let error = lef::parse(&source).expect_err(statement);
        let span = error.span;
        assert_eq!(&source[span.start..span.end], offending, "{statement}");
    }
    let source = layer("ROUTING", &format!("{routing} ANTENNAAREARATIO x ;"));
    let error = lef::parse(&source).expect_err("not a number");
    assert_eq!(&source[error.span.start..error.span.end], "x");
    for (statement, offending) in [
        ("ANTENNAMODEL OXIDE5 ;", "OXIDE5"),
        ("ANTENNAGATEAREA 1 LAYER Nowhere ;", "Nowhere"),
    ] {
        let source = format!(
            "MACRO C PIN A {statement} PORT LAYER M1 ; RECT 0 0 1 1 ; END END A END C END LIBRARY"
        );
        let error =
            lef::load_cells(&source, &mut technology.clone()).expect_err("a bad pin statement");
        assert_eq!(&source[error.span.start..error.span.end], offending);
    }
}
