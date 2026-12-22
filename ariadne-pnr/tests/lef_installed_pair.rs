//! Opt-in check of one unmodified technology and cell LEF pair from an
//! installed PDK. No PDK file is part of this repository, so the test reads
//! the two files the environment names:
//!
//! - `ARIADNE_LEF_TECHNOLOGY`: the technology LEF, which holds `UNITS`.
//! - `ARIADNE_LEF_CELLS`: the cell LEF that belongs to it.
//!
//! With neither variable set the test prints a message and returns. With both
//! set it reads the full pair through `lef::parse` and `lef::load_cells`,
//! asserts a nonzero macro count, and prints the macro count and the record of
//! omitted statements with the input each span belongs to. A skipped run does
//! not show that any library reads.
//!
//! A LEF keyword matches in any ASCII case and the record lists it in upper
//! case, so the check compares each span with its keyword without regard to
//! case. `the_pair_check_reads_keywords_in_any_ascii_case` runs the same check
//! on an original pair, which needs no PDK. It prints no report: an
//! `ARIADNE PAIR OK` line stands for the installed pair alone.

use ariadne_pnr::lef::{self, OmissionInput};
use std::collections::BTreeMap;
use std::env;
use std::fs;

/// Read `cells` into the library of `technology` and check the pair: the
/// cell LEF adds at least one macro, and every span of the record reads its
/// keyword in the input it names. Returns the library with the number of
/// macros the cell LEF added.
fn read_pair(technology: &str, cells: &str) -> (lef::Technology, usize) {
    let mut library =
        lef::parse(technology).unwrap_or_else(|error| panic!("technology LEF: {error}"));
    let technology_macros = library.macros.len();
    lef::load_cells(cells, &mut library).unwrap_or_else(|error| panic!("cell LEF: {error}"));
    assert!(!library.macros.is_empty());
    let cell_macros = library.macros.len() - technology_macros;
    assert!(cell_macros > 0);

    for kind in library.omitted.kinds() {
        let source = match kind.input {
            OmissionInput::Technology => technology,
            OmissionInput::Cells => cells,
        };
        let spelled = &source[kind.first.start..kind.first.end];
        assert!(
            spelled.eq_ignore_ascii_case(kind.keyword),
            "the {} bytes {}..{} read {spelled:?}, not {}: {kind:?}",
            input_name(kind.input),
            kind.first.start,
            kind.first.end,
            kind.keyword
        );
    }
    (library, cell_macros)
}

fn input_name(input: OmissionInput) -> &'static str {
    match input {
        OmissionInput::Technology => "technology LEF",
        OmissionInput::Cells => "cell LEF",
    }
}

/// Print the record of omitted statements with the input each span belongs
/// to, the classes of the macros the cell LEF added and the macro count.
fn report(library: &lef::Technology, cell_macros: usize) {
    for kind in library.omitted.kinds() {
        eprintln!(
            "omitted {}: {:?} {} x{} first at bytes {}..{}",
            input_name(kind.input),
            kind.context,
            kind.keyword,
            kind.count,
            kind.first.start,
            kind.first.end
        );
    }
    let mut classes = BTreeMap::new();
    for mac in &library.macros[library.macros.len() - cell_macros..] {
        *classes.entry(format!("{:?}", mac.class)).or_insert(0usize) += 1;
    }
    eprintln!("cell classes: {classes:?}");
    eprintln!(
        "ARIADNE PAIR OK macros={} ({} from the cell LEF) omitted={} unlisted={}",
        library.macros.len(),
        cell_macros,
        library.omitted.statements(),
        library.omitted.unlisted()
    );
}

#[test]
fn an_installed_technology_and_cell_pair_reads_into_one_library() {
    let (technology, cells) = match (
        env::var_os("ARIADNE_LEF_TECHNOLOGY"),
        env::var_os("ARIADNE_LEF_CELLS"),
    ) {
        (None, None) => {
            eprintln!(
                "ARIADNE_LEF_TECHNOLOGY and ARIADNE_LEF_CELLS are not set; \
                 the installed PDK pair check is skipped"
            );
            return;
        }
        (Some(technology), Some(cells)) => (technology, cells),
        (Some(_), None) => panic!("ARIADNE_LEF_CELLS is not set; the pair check needs both files"),
        (None, Some(_)) => {
            panic!("ARIADNE_LEF_TECHNOLOGY is not set; the pair check needs both files")
        }
    };
    let technology = fs::read_to_string(technology).expect("read the technology LEF");
    let cells = fs::read_to_string(cells).expect("read the cell LEF");
    let (library, cell_macros) = read_pair(&technology, &cells);
    report(&library, cell_macros);
}

/// The committed technology fixture, whose keywords are in upper case.
const UPPER_TECHNOLOGY: &str = include_str!("fixtures/technology_rules.lef");

/// An original technology whose keywords are in lower and mixed case.
const MIXED_TECHNOLOGY: &str = "\
    version 5.8 ;
    BusBitChars \"<>\" ;
    dividerchar \".\" ;
    units database microns 2000 ; end units
    ManufacturingGrid 0.0005 ;
    site Stripe class core ; size 0.21 by 1.68 ; end Stripe
    layer Rail_1 type routing ; direction horizontal ; pitch 0.34 ; width 0.14 ;
      Thickness 0.1 ;
    end Rail_1
    end library";

/// An original cell file for either technology, in lower and mixed case: the
/// header statements a cell file carries, a filler and a pin with omitted
/// statements.
const MIXED_CELLS: &str = "\
    version 5.7 ;
    dividerchar \"/\" ;
    BusBitChars \"[]\" ;
    nowireextensionatpin on ;
    macro Fill
      class core spacer ;
      size 0.21 by 1.68 ;
      site Stripe ;
      pin VPWR
        direction inout ; use power ; shape abutment ;
        AntennaGateArea 0.126 ;
        NetExpr \"rail VPWR\" ;
        port layer Rail_1 ; rect 0 0 0.21 0.2 ; end
      end VPWR
    end Fill
    end library";

/// What each span of `input` reads in `source`, beside the keyword the record
/// lists for it.
fn spelled<'a>(
    library: &lef::Technology,
    input: OmissionInput,
    source: &'a str,
) -> Vec<(&'static str, &'a str)> {
    library
        .omitted
        .kinds()
        .iter()
        .filter(|kind| kind.input == input)
        .map(|kind| (kind.keyword, &source[kind.first.start..kind.first.end]))
        .collect()
}

#[test]
fn the_pair_check_reads_keywords_in_any_ascii_case() {
    let cell_keywords = [
        ("DIVIDERCHAR", "dividerchar"),
        ("BUSBITCHARS", "BusBitChars"),
        ("NOWIREEXTENSIONATPIN", "nowireextensionatpin"),
        ("SHAPE", "shape"),
        ("ANTENNAGATEAREA", "AntennaGateArea"),
        ("NETEXPR", "NetExpr"),
    ];
    // The cell file alone departs from upper case.
    let (library, cell_macros) = read_pair(UPPER_TECHNOLOGY, MIXED_CELLS);
    assert_eq!(cell_macros, 1);
    assert_eq!(
        spelled(&library, OmissionInput::Cells, MIXED_CELLS),
        cell_keywords
    );
    for (keyword, text) in spelled(&library, OmissionInput::Technology, UPPER_TECHNOLOGY) {
        assert_eq!(text, keyword);
    }

    // Both files do.
    let (library, cell_macros) = read_pair(MIXED_TECHNOLOGY, MIXED_CELLS);
    assert_eq!(cell_macros, 1);
    assert_eq!(
        spelled(&library, OmissionInput::Technology, MIXED_TECHNOLOGY),
        [
            ("BUSBITCHARS", "BusBitChars"),
            ("DIVIDERCHAR", "dividerchar"),
            ("THICKNESS", "Thickness"),
        ]
    );
    assert_eq!(
        spelled(&library, OmissionInput::Cells, MIXED_CELLS),
        cell_keywords
    );
}
