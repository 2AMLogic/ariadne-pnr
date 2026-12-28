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
use std::fs::{File, OpenOptions};
use std::io::{ErrorKind, Write};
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
        let def_out = destination(&files.def_out);
        if files.output.as_deref().map(destination) == Some(def_out) {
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

/// Where `path` would be written: its resolved parent directory and its
/// final name, so that two spellings of one destination compare equal
/// whether or not the file exists. A path that does not resolve (its
/// directory is missing) stays as written; writing it fails later.
fn destination(path: &Path) -> PathBuf {
    let Some(name) = path.file_name() else {
        return path.to_path_buf();
    };
    let parent = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    match parent.canonicalize() {
        Ok(parent) => parent.join(name),
        Err(_) => path.to_path_buf(),
    }
}

/// Writes the DEF and the report of one run, each with a final newline. The
/// DEF goes to `def_out`; the report goes to `output`, or to standard output
/// without one. Either way the outputs are one set: when the report cannot
/// be written, to its file or to standard output, `def_out` is put back as
/// it was before the run.
pub fn emit(def_out: &Path, def: &str, output: Option<&Path>, report: &str) -> Result<(), Failure> {
    let mut outputs = vec![(def_out.to_path_buf(), format!("{def}\n"))];
    if let Some(path) = output {
        outputs.push((path.to_path_buf(), format!("{report}\n")));
    }
    let published = publish(&outputs, |from, to| std::fs::rename(from, to))?;
    if output.is_none() {
        let mut stdout = std::io::stdout().lock();
        if let Err(error) = writeln!(stdout, "{report}").and_then(|()| stdout.flush()) {
            let reason = format!("cannot write the report: {error}");
            return Err(published.roll_back(reason));
        }
    }
    published.commit();
    Ok(())
}

/// One output of a set, and the files this run owns for it.
struct Entry {
    path: PathBuf,
    /// The new text, until it takes the path's name.
    staged: Option<PathBuf>,
    /// What the path held before the run.
    backup: Option<PathBuf>,
    /// Whether the new text is at the path.
    published: bool,
}

/// A set of outputs that can still be taken back.
#[must_use]
pub struct Published(Vec<Entry>);

impl Published {
    /// Keeps the new outputs and drops what they replaced.
    pub fn commit(self) {
        for backup in self.0.into_iter().filter_map(|entry| entry.backup) {
            let _ = std::fs::remove_file(backup);
        }
    }

    /// Puts every path back as it was and removes the files of this run.
    /// The failure says `reason`, and where an earlier file is if it could
    /// not be put back.
    pub fn roll_back(self, mut reason: String) -> Failure {
        for entry in self.0.into_iter().rev() {
            if let Some(staged) = entry.staged {
                let _ = std::fs::remove_file(staged);
            }
            if let Some(backup) = entry.backup {
                if let Err(error) = std::fs::rename(&backup, &entry.path) {
                    reason.push_str(&format!(
                        "; {} could not be restored ({error}): its earlier content is in {}",
                        show(&entry.path),
                        show(&backup)
                    ));
                }
            } else if entry.published {
                if let Err(error) = std::fs::remove_file(&entry.path) {
                    reason.push_str(&format!(
                        "; {} could not be removed: {error}",
                        show(&entry.path)
                    ));
                }
            }
        }
        Failure::Output(reason)
    }
}

/// Writes every `(path, text)` as one set that the caller then commits or
/// rolls back. Every path must be absent or a regular file. Each text goes
/// first to a new temporary file beside its path, so a directory that cannot
/// be written stops the run before any output changes. Then, path by path,
/// an existing file is moved aside and the temporary file takes its name
/// through `rename` (which a test replaces to make this step fail). A
/// failure rolls the whole set back and names the path. A run that is killed
/// during these steps is not rolled back.
pub fn publish(
    outputs: &[(PathBuf, String)],
    mut rename: impl FnMut(&Path, &Path) -> std::io::Result<()>,
) -> Result<Published, Failure> {
    for (path, _) in outputs {
        check(path)?;
    }
    let mut set = Published(Vec::new());
    for (path, text) in outputs {
        let (staged, mut file) = match create_beside(path) {
            Ok(created) => created,
            Err(error) => return Err(set.roll_back(cannot_write(path, &error))),
        };
        set.0.push(Entry {
            path: path.clone(),
            staged: Some(staged),
            backup: None,
            published: false,
        });
        if let Err(error) = file.write_all(text.as_bytes()) {
            return Err(set.roll_back(cannot_write(path, &error)));
        }
    }
    for index in 0..set.0.len() {
        let entry = &mut set.0[index];
        let result = move_aside(&entry.path).and_then(|backup| {
            entry.backup = backup;
            let staged = entry.staged.as_deref().expect("staged above");
            rename(staged, &entry.path)
        });
        if let Err(error) = result {
            let reason = cannot_write(&entry.path, &error);
            return Err(set.roll_back(reason));
        }
        entry.staged = None;
        entry.published = true;
    }
    Ok(set)
}

fn cannot_write(path: &Path, reason: &dyn fmt::Display) -> String {
    format!("cannot write {}: {reason}", show(path))
}

/// Refuses a path that is not a file path, or that holds anything but a
/// regular file: taking its name would replace a FIFO, a device or a
/// symbolic link with a regular file.
fn check(path: &Path) -> Result<(), Failure> {
    let refuse = |reason: &dyn fmt::Display| Err(Failure::Output(cannot_write(path, reason)));
    if path.file_name().is_none() {
        return refuse(&"not a file path");
    }
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => Ok(()),
        Ok(metadata) if metadata.is_dir() => refuse(&"it is a directory"),
        Ok(_) => refuse(&"it is not a regular file"),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => refuse(&error),
    }
}

/// Creates a new hidden file beside `path`, named for it and for this
/// process. A name that is taken is left alone and the next one is tried.
fn create_beside(path: &Path) -> std::io::Result<(PathBuf, File)> {
    let mut attempt = 0u32;
    loop {
        let mut name = OsString::from(".");
        name.push(path.file_name().unwrap_or_default());
        name.push(format!(".{}.{attempt}.tmp", std::process::id()));
        let beside = path.with_file_name(name);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&beside)
        {
            Ok(file) => return Ok((beside, file)),
            Err(error) if error.kind() == ErrorKind::AlreadyExists && attempt < 1000 => {
                attempt += 1
            }
            Err(error) => return Err(error),
        }
    }
}

/// Moves what `path` holds to a new name beside it and gives that name, or
/// `None` when there is nothing at `path`.
fn move_aside(path: &Path) -> std::io::Result<Option<PathBuf>> {
    match std::fs::symlink_metadata(path) {
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
        Ok(_) => {}
    }
    let (backup, _) = create_beside(path)?;
    if let Err(error) = std::fs::rename(path, &backup) {
        let _ = std::fs::remove_file(&backup);
        return Err(error);
    }
    Ok(Some(backup))
}
