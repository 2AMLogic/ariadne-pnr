//! What the stage commands (`ariadne-place`, `ariadne-cts` and
//! `ariadne-route`) share: the arguments every design takes, the reading of
//! its LEF files and its DEF, and the writing of its outputs as one set.
//! Each command includes it with `#[path = "cli/mod.rs"] mod cli;`, as the
//! tests include their `common.rs`.
#![allow(dead_code)]

use ariadne_pnr::def::{self, Design};
use ariadne_pnr::lef::{self, Technology};
use std::ffi::OsString;
use std::fmt;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::str::FromStr;

/// The exit status of a run whose inputs do not read or whose stage fails.
pub const EXIT_FAILURE: u8 = 1;
/// The exit status of a usage error.
pub const EXIT_USAGE: u8 = 2;
/// The exit status of a run that could not write its outputs.
pub const EXIT_OUTPUT: u8 = 3;

/// Why a run did not finish.
#[derive(Debug)]
pub enum Failure {
    /// A file that cannot be read, or that does not read.
    Input(String),
    /// The stage refused the design: its typed error, as it spells itself.
    Stage(String),
    /// An output that could not be written.
    Output(String),
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Input(message) | Self::Stage(message) | Self::Output(message) => {
                f.write_str(message)
            }
        }
    }
}

impl Failure {
    /// Reports the failure under `program` on standard error and gives its
    /// exit status: 1 for an input and for the stage, 3 for an output.
    pub fn exit(&self, program: &str) -> ExitCode {
        let status = match self {
            Self::Input(_) | Self::Stage(_) => EXIT_FAILURE,
            Self::Output(_) => EXIT_OUTPUT,
        };
        eprintln!("{program}: {self}");
        ExitCode::from(status)
    }
}

/// The failure of a stage, from its typed error.
pub fn stage<E: fmt::Display>(error: E) -> Failure {
    Failure::Stage(error.to_string())
}

/// Reports `message` under `program` and prints `usage`: a usage error.
pub fn usage(program: &str, message: &str, usage: &str) -> ExitCode {
    if !message.is_empty() {
        eprintln!("{program}: {message}");
    }
    eprint!("{usage}");
    ExitCode::from(EXIT_USAGE)
}

/// The common arguments of a stage command while they are parsed.
#[derive(Default)]
pub struct Common {
    lefs: Vec<PathBuf>,
    def: Option<PathBuf>,
    def_out: Option<PathBuf>,
    output: Option<PathBuf>,
}

impl Common {
    /// Takes `flag` and its value from `arguments` when the flag is one of
    /// the common ones, and says whether it did; a common flag without its
    /// value is a usage error.
    pub fn take(
        &mut self,
        flag: &str,
        arguments: &mut impl Iterator<Item = OsString>,
    ) -> Result<bool, String> {
        match flag {
            "--lef" => self.lefs.push(PathBuf::from(value(flag, arguments)?)),
            "--def" => self.def = Some(PathBuf::from(value(flag, arguments)?)),
            "--def-out" => self.def_out = Some(PathBuf::from(value(flag, arguments)?)),
            "--output" => self.output = Some(PathBuf::from(value(flag, arguments)?)),
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// The common arguments once the command line is read: every one of
    /// them is required but `--output`, and the two outputs must differ.
    pub fn finish(self) -> Result<Files, String> {
        let missing = |flag: &str| format!("{flag} is required");
        if self.lefs.is_empty() {
            return Err(missing("--lef"));
        }
        let files = Files {
            lefs: self.lefs,
            def: self.def.ok_or_else(|| missing("--def"))?,
            def_out: self.def_out.ok_or_else(|| missing("--def-out"))?,
            output: self.output,
        };
        if files.output.as_ref() == Some(&files.def_out) {
            return Err("--def-out and --output must name different files".to_owned());
        }
        Ok(files)
    }
}

/// The files a stage command reads and writes.
pub struct Files {
    /// The `--lef` files: the technology first, then the cell LEFs.
    pub lefs: Vec<PathBuf>,
    /// The `--def` design.
    pub def: PathBuf,
    /// Where the DEF of the result goes.
    pub def_out: PathBuf,
    /// Where the report goes, or `None` for standard output.
    pub output: Option<PathBuf>,
}

impl Files {
    /// The library of the `--lef` files: the technology is read with
    /// [`lef::parse`] and every other file is a cell LEF whose macros
    /// [`lef::load_cells`] appends to it.
    pub fn library(&self) -> Result<Technology, Failure> {
        let mut paths = self.lefs.iter();
        let first = paths.next().expect("--lef is required");
        let mut library = lef::parse(&read(first)?)
            .map_err(|diagnostic| unreadable(first, &diagnostic.to_string()))?;
        for path in paths {
            lef::load_cells(&read(path)?, &mut library)
                .map_err(|diagnostic| unreadable(path, &diagnostic.to_string()))?;
        }
        Ok(library)
    }

    /// The design of `--def`, read with [`def::validate`] against `library`.
    pub fn design(&self, library: &Technology) -> Result<Design, Failure> {
        def::validate(&read(&self.def)?, library)
            .map_err(|diagnostic| unreadable(&self.def, &diagnostic.to_string()))
    }
}

/// A file that does not read, as an input failure.
pub fn unreadable(path: &Path, message: &str) -> Failure {
    Failure::Input(format!("{}: {message}", show(path)))
}

/// The path as the user wrote it.
pub fn show(path: &Path) -> String {
    path.display().to_string()
}

/// Reads a text file, or says it cannot be read.
pub fn read(path: &Path) -> Result<String, Failure> {
    std::fs::read_to_string(path)
        .map_err(|error| unreadable(path, &format!("cannot read the file: {error}")))
}

/// The value of `flag` from the command line; a missing one is a usage
/// error.
pub fn value(
    flag: &str,
    arguments: &mut impl Iterator<Item = OsString>,
) -> Result<OsString, String> {
    arguments
        .next()
        .ok_or_else(|| format!("{flag} needs a value"))
}

/// The value of `flag` parsed as `T`; anything else is a usage error. A
/// number out of its range is the stage's to refuse.
pub fn number<T: FromStr>(
    flag: &str,
    arguments: &mut impl Iterator<Item = OsString>,
) -> Result<T, String> {
    let value = value(flag, arguments)?;
    value
        .to_str()
        .and_then(|text| text.parse().ok())
        .ok_or_else(|| format!("{flag} needs a number, not {}", value.to_string_lossy()))
}

/// Writes the DEF and the report of one run, each with a final newline. The
/// DEF goes to `def_out`; the report goes to `output`, or to standard output
/// without one. With an `--output` the two files are one set, as
/// [`write_all`] writes them; without one the DEF is written first, and a
/// report standard output cannot take leaves it in place and exits 3.
pub fn emit(def_out: &Path, def: &str, output: Option<&Path>, report: &str) -> Result<(), Failure> {
    match output {
        Some(path) => write_all(&[
            (def_out.to_path_buf(), format!("{def}\n")),
            (path.to_path_buf(), format!("{report}\n")),
        ]),
        None => {
            write_all(&[(def_out.to_path_buf(), format!("{def}\n"))])?;
            let mut stdout = std::io::stdout().lock();
            writeln!(stdout, "{report}")
                .map_err(|error| Failure::Output(format!("cannot write the report: {error}")))
        }
    }
}

/// Writes every `(path, text)` as one set. Each text goes first to a
/// temporary file beside its path, so a directory that cannot be written,
/// or a path that is a directory, stops the run before any output exists;
/// then every temporary file takes its path's name. A failure removes the
/// temporary files and names the path. A rename that fails after an earlier
/// one succeeded leaves the files renamed before it.
pub fn write_all(outputs: &[(PathBuf, String)]) -> Result<(), Failure> {
    let staged = outputs
        .iter()
        .enumerate()
        .map(|(index, (path, _))| Ok((temporary(path, index)?, path)))
        .collect::<Result<Vec<_>, Failure>>()?;
    for (index, ((temporary, path), (_, text))) in staged.iter().zip(outputs).enumerate() {
        if let Err(error) = std::fs::write(temporary, text) {
            for (left, _) in &staged[..=index] {
                let _ = std::fs::remove_file(left);
            }
            return Err(cannot_write(path, &error.to_string()));
        }
    }
    for (index, (temporary, path)) in staged.iter().enumerate() {
        if let Err(error) = std::fs::rename(temporary, path) {
            for (left, _) in &staged[index..] {
                let _ = std::fs::remove_file(left);
            }
            return Err(cannot_write(path, &error.to_string()));
        }
    }
    Ok(())
}

fn cannot_write(path: &Path, reason: &str) -> Failure {
    Failure::Output(format!("cannot write {}: {reason}", show(path)))
}

/// A path beside `path`, hidden and named for this process and for `index`,
/// for the text that will replace it; a directory, or not a file path, is
/// refused.
fn temporary(path: &Path, index: usize) -> Result<PathBuf, Failure> {
    if path.is_dir() {
        return Err(cannot_write(path, "it is a directory"));
    }
    let Some(name) = path.file_name() else {
        return Err(cannot_write(path, "not a file path"));
    };
    let mut temporary = OsString::from(".");
    temporary.push(name);
    temporary.push(format!(".{}.{index}.tmp", std::process::id()));
    Ok(path.with_file_name(temporary))
}
