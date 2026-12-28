//! The output writer of the stage commands, on the failures a command line
//! cannot bring about: a publication that fails part way, and temporary names
//! that are already taken. `tests/commands.rs` covers it through the binaries.

#[path = "../src/bin/cli/mod.rs"]
mod cli;

use std::io;
use std::path::{Path, PathBuf};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ariadne-outputs-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("a temporary directory");
    dir
}

fn entries(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn pair(dir: &Path) -> [(PathBuf, String); 2] {
    [
        (dir.join("out.def"), "new DEF".to_owned()),
        (dir.join("report.json"), "new report".to_owned()),
    ]
}

/// A rename that fails for the report, after the DEF has taken its name.
fn fail_the_report(from: &Path, to: &Path) -> io::Result<()> {
    if to.ends_with("report.json") {
        return Err(io::Error::other("injected"));
    }
    std::fs::rename(from, to)
}

#[test]
fn a_failed_publication_restores_the_earlier_pair() {
    let dir = scratch("restore");
    std::fs::write(dir.join("out.def"), "old DEF").unwrap();
    std::fs::write(dir.join("report.json"), "old report").unwrap();
    let failure = cli::publish(&pair(&dir), fail_the_report)
        .err()
        .expect("the report is not published");
    assert!(failure.to_string().ends_with("report.json: injected"));
    assert_eq!(entries(&dir), ["out.def", "report.json"]);
    let read = |name| std::fs::read_to_string(dir.join(name)).unwrap();
    assert_eq!(read("out.def"), "old DEF");
    assert_eq!(read("report.json"), "old report");
}

#[test]
fn a_failed_publication_of_a_first_run_leaves_nothing() {
    let dir = scratch("first");
    assert!(cli::publish(&pair(&dir), fail_the_report).is_err());
    assert_eq!(entries(&dir), Vec::<String>::new());
}

#[test]
fn taken_temporary_names_are_left_alone() {
    let dir = scratch("taken");
    let taken = format!(".out.def.{}.0.tmp", std::process::id());
    std::fs::write(dir.join(&taken), "not of this run").unwrap();
    std::fs::write(dir.join("out.def"), "old DEF").unwrap();

    // Through a failure, then through a success.
    assert!(cli::publish(&pair(&dir), fail_the_report).is_err());
    assert_eq!(entries(&dir), [taken.as_str(), "out.def"]);
    cli::publish(&pair(&dir), |from, to| std::fs::rename(from, to))
        .expect("another name is free")
        .commit();
    assert_eq!(entries(&dir), [taken.as_str(), "out.def", "report.json"]);
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap();
    assert_eq!(read(&taken), "not of this run");
    assert_eq!(read("out.def"), "new DEF");
    assert_eq!(read("report.json"), "new report");
}
