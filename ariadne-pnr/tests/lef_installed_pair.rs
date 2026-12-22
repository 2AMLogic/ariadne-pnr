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

use ariadne_pnr::lef::{self, OmissionInput};
use std::collections::BTreeMap;
use std::env;
use std::fs;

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

    let mut library =
        lef::parse(&technology).unwrap_or_else(|error| panic!("technology LEF: {error}"));
    let technology_macros = library.macros.len();
    lef::load_cells(&cells, &mut library).unwrap_or_else(|error| panic!("cell LEF: {error}"));
    assert!(!library.macros.is_empty());
    let cell_macros = library.macros.len() - technology_macros;
    assert!(cell_macros > 0);

    for kind in library.omitted.kinds() {
        let (input, source) = match kind.input {
            OmissionInput::Technology => ("technology LEF", &technology),
            OmissionInput::Cells => ("cell LEF", &cells),
        };
        assert_eq!(
            &source[kind.first.start..kind.first.end],
            kind.keyword,
            "{kind:?}"
        );
        eprintln!(
            "omitted {input}: {:?} {} x{} first at bytes {}..{}",
            kind.context, kind.keyword, kind.count, kind.first.start, kind.first.end
        );
    }
    let mut classes = BTreeMap::new();
    for mac in &library.macros[technology_macros..] {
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
