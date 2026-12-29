//! What the stage commands (`ariadne-place-pins`, `ariadne-place`,
//! `ariadne-repair`, `ariadne-cts`, `ariadne-route`, `ariadne-fill`,
//! `ariadne-tap`, `ariadne-verilog` and `ariadne-gds`) share: the arguments
//! every design takes, the reading of its LEF files and its DEF, and the
//! writing of its outputs as one set. `ariadne-init-floorplan` reads no DEF
//! and uses the library, output and usage parts.
//! Each command includes it with `#[path = "cli/mod.rs"] mod cli;`, as the
//! tests include their `common.rs`.
#![allow(dead_code)]

use ariadne_pnr::def::{self, Design};
use ariadne_pnr::lef::{self, Technology};
use std::ffi::OsString;
use std::fmt;
use std::fs::{File, Metadata, OpenOptions, TryLockError};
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

/// The endings of the names this module makes beside an output: its staging
/// and backup files, and its lock. No output may be named with one, so none
/// of these files can be a requested destination.
const TEMPORARY: &str = ".ariadne-tmp";
const LOCK: &str = ".ariadne-lock";

/// Why a run did not finish.
#[derive(Debug)]
pub enum Failure {
    /// A file that cannot be read, or that does not read.
    Input(String),
    /// The stage refused the design: its typed error, as it spells itself.
    Stage(String),
    /// An output that could not be written.
    Output(String),
    /// A destination that is the same file as another of the set: a hard link
    /// to it, or the file a report on standard output goes to.
    SharedDestination(PathBuf),
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Input(message) | Self::Stage(message) | Self::Output(message) => {
                f.write_str(message)
            }
            Self::SharedDestination(path) => {
                write!(
                    f,
                    "cannot write {}: outputs must name different files",
                    show(path)
                )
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
            Self::Output(_) | Self::SharedDestination(_) => EXIT_OUTPUT,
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

/// The entry point of a command: runs `run` on the arguments when they
/// parsed, and reports a usage error or the failure of the run under
/// `program`.
pub fn command<A>(
    program: &str,
    help: &str,
    args: Result<A, String>,
    run: impl FnOnce(&A) -> Result<(), Failure>,
) -> ExitCode {
    let args = match args {
        Ok(args) => args,
        Err(message) => return usage(program, &message, help),
    };
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(failure) => failure.exit(program),
    }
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

    /// Checks required inputs and distinct destinations, including the optional
    /// stage-specific output, once every flag has been read.
    pub fn finish(mut self, extra: Option<(&str, &Path)>) -> Result<Files, String> {
        let def_out = self.def_out.take();
        let Inputs { lefs, def, output } = self.inputs()?;
        let files = Files {
            lefs,
            def,
            def_out: def_out.ok_or_else(|| missing("--def-out"))?,
            output,
        };
        distinct(
            std::iter::once(("--def-out", files.def_out.as_path()))
                .chain(files.output.as_deref().map(|p| ("--output", p)))
                .chain(extra),
        )?;
        Ok(files)
    }

    /// The inputs and the report destination alone, for a command whose
    /// artifact is not a DEF. It checks no destination: see [`distinct`].
    pub fn inputs(self) -> Result<Inputs, String> {
        if self.lefs.is_empty() {
            return Err(missing("--lef"));
        }
        Ok(Inputs {
            lefs: self.lefs,
            def: self.def.ok_or_else(|| missing("--def"))?,
            output: self.output,
        })
    }
}

/// What [`Common::inputs`] gives.
pub struct Inputs {
    pub lefs: Vec<PathBuf>,
    pub def: PathBuf,
    pub output: Option<PathBuf>,
}

/// The usage error of a required flag that is absent.
pub fn missing(flag: &str) -> String {
    format!("{flag} is required")
}

/// Checks that each flag's output is a different destination.
pub fn distinct<'a>(outputs: impl IntoIterator<Item = (&'a str, &'a Path)>) -> Result<(), String> {
    let mut names = std::collections::HashMap::new();
    for (flag, path) in outputs {
        if let Some(first) = names.insert(destination(path), flag) {
            return Err(format!("{first} and {flag} must name different files"));
        }
    }
    Ok(())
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
    pub fn library(&self) -> Result<Technology, InputError> {
        library(&self.lefs)
    }

    /// The design of `--def`, read with [`def::validate`] against `library`.
    pub fn design(&self, library: &Technology) -> Result<Design, InputError> {
        design(&self.def, library)
    }
}

/// Reads a DEF with [`def::validate`] against `library`.
pub fn design(path: &Path, library: &Technology) -> Result<Design, InputError> {
    def::validate(&read(path)?, library)
        .map_err(|diagnostic| unreadable(path, &diagnostic.to_string()))
}

/// Reads one technology LEF and appends the macros from each subsequent LEF.
pub fn library(paths: &[PathBuf]) -> Result<Technology, InputError> {
    let mut paths = paths.iter();
    let first = paths.next().expect("--lef is required");
    let mut library = lef::parse(&read(first)?)
        .map_err(|diagnostic| unreadable(first, &diagnostic.to_string()))?;
    for path in paths {
        lef::load_cells(&read(path)?, &mut library)
            .map_err(|diagnostic| unreadable(path, &diagnostic.to_string()))?;
    }
    Ok(library)
}

/// A path and its diagnostic, for either a stage message or a metrics JSON error.
#[derive(Debug)]
pub struct InputError {
    pub path: PathBuf,
    pub message: String,
}

impl From<InputError> for Failure {
    fn from(error: InputError) -> Self {
        Self::Input(format!("{}: {}", show(&error.path), error.message))
    }
}

pub fn unreadable(path: &Path, message: &str) -> InputError {
    InputError {
        path: path.to_owned(),
        message: message.to_owned(),
    }
}

/// The path as the user wrote it.
pub fn show(path: &Path) -> String {
    path.display().to_string()
}

/// Reads a text file, or says it cannot be read.
pub fn read(path: &Path) -> Result<String, InputError> {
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

/// Publishes the DEFs and report as one set. If the report goes to stdout
/// and that write fails, restores every DEF to its pre-run state.
pub fn emit(
    designs: &[(&Path, &Design)],
    output: Option<&Path>,
    report: &str,
) -> Result<(), Failure> {
    let mut outputs = Vec::new();
    for (path, design) in designs {
        let def = def::write(design)
            .map_err(|error| Failure::Output(format!("cannot write the DEF: {error}")))?;
        outputs.push((path.to_path_buf(), format!("{def}\n")));
    }
    emit_texts(outputs, output, report)
}

/// [`emit`] on texts already made: each is written as it stands.
pub fn emit_texts(
    outputs: Vec<(PathBuf, String)>,
    output: Option<&Path>,
    report: &str,
) -> Result<(), Failure> {
    let files = outputs
        .into_iter()
        .map(|(path, text)| (path, text.into_bytes()))
        .collect();
    emit_files(files, output, report)
}

/// [`emit`] for artifacts that are already bytes. A report bound for standard
/// output must not go to a file that an output replaces.
pub fn emit_files(
    mut outputs: Vec<(PathBuf, Vec<u8>)>,
    output: Option<&Path>,
    report: &str,
) -> Result<(), Failure> {
    if let Some(path) = output {
        outputs.push((path.to_path_buf(), format!("{report}\n").into_bytes()));
    } else if let Some((path, _)) = outputs.iter().find(|(path, _)| is_stdout(path)) {
        // Replacing the file would take the report away with what it held.
        return Err(Failure::SharedDestination(path.clone()));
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

/// Whether standard output is the regular file that `path` itself names.
#[cfg(unix)]
fn is_stdout(path: &Path) -> bool {
    use std::os::fd::AsFd;
    use std::os::unix::fs::MetadataExt;

    let stdout = std::io::stdout().as_fd().try_clone_to_owned();
    let Ok(stdout) = stdout.and_then(|fd| File::from(fd).metadata()) else {
        return false;
    };
    stdout.is_file()
        && matches!(metadata(path), Ok(Some(named))
            if (named.dev(), named.ino()) == (stdout.dev(), stdout.ino()))
}

#[cfg(not(unix))]
fn is_stdout(_: &Path) -> bool {
    false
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

/// A set of outputs that can still be taken back. Its paths stay locked
/// against other runs until it is committed or rolled back, so a rollback
/// never touches what another run wrote.
#[must_use]
pub struct Published {
    entries: Vec<Entry>,
    locks: Vec<Lock>,
}

impl Published {
    /// Keeps the new outputs and drops what they replaced.
    pub fn commit(self) {
        for backup in self.entries.into_iter().filter_map(|entry| entry.backup) {
            let _ = std::fs::remove_file(backup);
        }
    }

    /// Puts every path back as it was and removes the files of this run.
    /// The failure says `reason`, and where an earlier file is if it could
    /// not be put back.
    pub fn roll_back(self, mut reason: String) -> Failure {
        // The locks are held until every path is back.
        let Self {
            entries,
            locks: _locks,
        } = self;
        for entry in entries.into_iter().rev() {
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

/// Writes every `(path, contents)` as one set that the caller then commits or
/// rolls back. Every path must be absent or a regular file, and is locked for
/// as long as the set lives; a path another run holds stops this one before
/// anything changes. Each output goes first to a new temporary file beside its
/// path, so a directory that cannot be written stops the run before any
/// output changes, and a file that replaces another takes its permissions.
/// Then, path by path, an existing file is moved aside and the temporary file
/// takes its name through `rename` (which a test replaces to make this step
/// fail). A failure rolls the whole set back and names the path. A run that
/// is killed during these steps is not rolled back.
pub fn publish<T: AsRef<[u8]>>(
    outputs: &[(PathBuf, T)],
    mut rename: impl FnMut(&Path, &Path) -> std::io::Result<()>,
) -> Result<Published, Failure> {
    for (path, _) in outputs {
        check(path)?;
    }
    let mut set = Published {
        entries: Vec::new(),
        locks: Vec::new(),
    };
    for (path, _) in outputs {
        match Lock::take(path) {
            Ok(Some(lock)) => set.locks.push(lock),
            Ok(None) => {
                return Err(Failure::Output(cannot_write(
                    path,
                    &"another run is writing it",
                )))
            }
            Err(error) => return Err(Failure::Output(cannot_write(path, &error))),
        }
    }
    // Separate directory entries can still refer to the same existing file.
    // Check while holding the destination locks and before changing any file.
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let mut files = std::collections::HashSet::new();
        for (path, _) in outputs {
            let existing = metadata(path).map_err(|e| Failure::Output(cannot_write(path, &e)))?;
            if existing.is_some_and(|m| !files.insert((m.dev(), m.ino()))) {
                return Err(Failure::SharedDestination(path.clone()));
            }
        }
    }
    for (path, contents) in outputs {
        if let Err(error) = stage_output(&mut set, path, contents.as_ref()) {
            return Err(set.roll_back(cannot_write(path, &error)));
        }
    }
    for index in 0..set.entries.len() {
        let entry = &mut set.entries[index];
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

/// Writes `contents` to a new temporary file beside `path` and adds it to `set`.
/// When `path` holds a file, the temporary one is private while it is written
/// and then takes that file's permissions.
fn stage_output(set: &mut Published, path: &Path, contents: &[u8]) -> std::io::Result<()> {
    let earlier = metadata(path)?;
    let (staged, mut file) = create_beside(path, earlier.is_some())?;
    set.entries.push(Entry {
        path: path.to_path_buf(),
        staged: Some(staged),
        backup: None,
        published: false,
    });
    file.write_all(contents)?;
    match earlier {
        Some(earlier) => keep_access(&file, &earlier),
        None => Ok(()),
    }
}

/// Gives `file` the access of the file it replaces: its permission bits and
/// its group. Where the group cannot be given, the group and everyone else
/// get only what both of them had.
#[cfg(unix)]
fn keep_access(file: &File, earlier: &Metadata) -> std::io::Result<()> {
    use std::os::unix::fs::{fchown, MetadataExt, PermissionsExt};

    let mut mode = earlier.mode() & 0o777;
    if file.metadata()?.gid() != earlier.gid() && fchown(file, None, Some(earlier.gid())).is_err() {
        let common = (mode >> 3) & mode & 0o7;
        mode = (mode & 0o700) | (common << 3) | common;
    }
    file.set_permissions(std::fs::Permissions::from_mode(mode))
}

#[cfg(not(unix))]
fn keep_access(file: &File, earlier: &Metadata) -> std::io::Result<()> {
    file.set_permissions(earlier.permissions())
}

fn cannot_write(path: &Path, reason: &dyn fmt::Display) -> String {
    format!("cannot write {}: {reason}", show(path))
}

/// What is at `path` itself, or `None` when there is nothing.
fn metadata(path: &Path) -> std::io::Result<Option<Metadata>> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// Refuses a path that is not a file path, that is named like a file of this
/// module, or that holds anything but a regular file: taking its name would
/// replace a FIFO, a device or a symbolic link with a regular file.
fn check(path: &Path) -> Result<(), Failure> {
    let refuse = |reason: &dyn fmt::Display| Err(Failure::Output(cannot_write(path, reason)));
    let Some(name) = path.file_name() else {
        return refuse(&"not a file path");
    };
    let name = name.to_string_lossy().to_ascii_lowercase();
    if name.ends_with(TEMPORARY) || name.ends_with(LOCK) {
        return refuse(&"the name is reserved for temporary files");
    }
    match metadata(path) {
        Ok(Some(metadata)) if metadata.is_dir() => refuse(&"it is a directory"),
        Ok(Some(metadata)) if !metadata.is_file() => refuse(&"it is not a regular file"),
        Ok(_) => Ok(()),
        Err(error) => refuse(&error),
    }
}

/// The hidden name beside `path` that is its final name between a dot and
/// `ending`.
fn beside(path: &Path, ending: &str) -> PathBuf {
    let mut name = OsString::from(".");
    name.push(path.file_name().unwrap_or_default());
    name.push(ending);
    path.with_file_name(name)
}

/// The claim of one run on one output path: an advisory lock on a file
/// beside it, which is removed when the claim is dropped. The system releases
/// the lock of a run that is killed, so a file it leaves behind claims
/// nothing.
struct Lock {
    path: PathBuf,
    _file: File,
}

impl Lock {
    /// Claims `output`, or gives `None` when another run holds it. It does
    /// not wait: a run blocked on its report must not block the others.
    fn take(output: &Path) -> std::io::Result<Option<Self>> {
        let path = beside(output, LOCK);
        loop {
            if metadata(&path)?.is_some_and(|metadata| !metadata.is_file()) {
                return Err(std::io::Error::other(format!(
                    "{} is not a regular file",
                    show(&path)
                )));
            }
            let file = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(&path)?;
            match file.try_lock() {
                Ok(()) => {}
                Err(TryLockError::WouldBlock) => return Ok(None),
                Err(TryLockError::Error(error)) => return Err(error),
            }
            // The holder before may have removed the name after it was
            // opened here; a lock on a removed file claims nothing.
            if still_names(&path, &file)? {
                return Ok(Some(Self { path, _file: file }));
            }
        }
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        // Removed while still locked. Without the identity check of
        // `still_names` the file has to stay.
        if cfg!(unix) {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

#[cfg(unix)]
fn still_names(path: &Path, file: &File) -> std::io::Result<bool> {
    use std::os::unix::fs::MetadataExt;

    let open = file.metadata()?;
    Ok(metadata(path)?.is_some_and(|named| (named.dev(), named.ino()) == (open.dev(), open.ino())))
}

#[cfg(not(unix))]
fn still_names(_: &Path, _: &File) -> std::io::Result<bool> {
    Ok(true)
}

/// Creates a new hidden file beside `path`, named for it and for this
/// process, readable by its owner alone when `private`. A name that is taken
/// is left alone and the next one is tried.
fn create_beside(path: &Path, private: bool) -> std::io::Result<(PathBuf, File)> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    if private {
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    }
    let mut attempt = 0u32;
    loop {
        let ending = format!(".{}.{attempt}{TEMPORARY}", std::process::id());
        let temporary = beside(path, &ending);
        match options.open(&temporary) {
            Ok(file) => return Ok((temporary, file)),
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
    if metadata(path)?.is_none() {
        return Ok(None);
    }
    let (backup, _) = create_beside(path, true)?;
    if let Err(error) = std::fs::rename(path, &backup) {
        let _ = std::fs::remove_file(&backup);
        return Err(error);
    }
    Ok(Some(backup))
}
