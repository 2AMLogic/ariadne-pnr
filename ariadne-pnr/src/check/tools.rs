//! Running the checker's external tools and recording their versions. A tool
//! is run as a program, never linked: Yosys reads each netlist into the
//! structural model of [`super::netlist`], `klt equiv` proves or refutes
//! equivalence, OpenROAD's `check_placement` judges placement, `klt drc`
//! runs a deck, `klt components` says which component of a layout each
//! probed pin lies on and `klt sta` times the submission with its
//! parasitics. Every
//! run has a wall-clock bound and a bounded amount of captured output, and
//! every failure is a [`ToolError`] that the gate or the metric reports,
//! never a verdict of its own.
use super::json::{self, Value};
use super::Failure;
use crate::metrics::json::Writer;
use std::io::Read;
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

/// An external program the checker runs, with the version it reported.
#[derive(Debug, Clone)]
pub(crate) struct Tool {
    /// The program as named on the command line or found on `PATH`.
    pub binary: String,
    /// The first line of its version output, or `None` when it did not run.
    pub version: Option<String>,
    /// The version the request requires, when it requires one.
    pub pin: Option<String>,
    /// What the request and a finding call the tool.
    name: &'static str,
    /// The flag that asks the program for its version.
    version_flag: &'static str,
}

impl Tool {
    /// Resolves `binary`, or `name` when none is named, and asks it for
    /// its version: `-V` for Yosys, `--version` otherwise.
    pub(crate) fn new(
        binary: Option<&str>,
        pin: Option<&str>,
        name: &'static str,
        version_flag: &'static str,
    ) -> Self {
        let binary = binary.unwrap_or(name).to_owned();
        let version = run(
            Command::new(&binary).arg(version_flag),
            Duration::from_secs(60),
        )
        .ok()
        .filter(|run| run.status.success())
        .and_then(|run| String::from_utf8(run.stdout).ok())
        .map(|text| text.lines().next().unwrap_or_default().trim().to_owned())
        .filter(|line| !line.is_empty());
        Self {
            binary,
            version,
            pin: pin.map(str::to_owned),
            name,
            version_flag,
        }
    }

    /// Why no gate may use this tool, when its version flag did not run or
    /// its version does not start with the pin: `tool_missing` or
    /// `tool_version_mismatch`. `consequence` ends a `tool_missing`
    /// message with what cannot be done without the tool. That message
    /// names `binary`, which the request may give as a path; the mismatch
    /// names the tool.
    pub(crate) fn rejected(&self, consequence: &str) -> Option<Failure> {
        if !self.available() {
            return Some(Failure {
                code: "tool_missing",
                message: format!(
                    "`{} {}` did not run{consequence}",
                    self.binary, self.version_flag
                ),
            });
        }
        if self.matches_pin() == Some(false) {
            return Some(Failure {
                code: "tool_version_mismatch",
                message: format!(
                    "{} reports {} and the request pins {}",
                    self.name,
                    self.reported_version(),
                    self.pinned_version()
                ),
            });
        }
        None
    }

    fn available(&self) -> bool {
        self.version.is_some()
    }

    /// Whether the version starts with the pin. `None` when nothing is pinned.
    fn matches_pin(&self) -> Option<bool> {
        self.pin.as_ref().map(|pin| {
            self.version
                .as_deref()
                .is_some_and(|version| version.starts_with(pin.as_str()))
        })
    }

    /// The version the tool reported, as a finding says it: in quotes, or
    /// that there is none.
    fn reported_version(&self) -> String {
        quoted(self.version.as_deref())
    }

    /// The version the request pins, as [`Self::reported_version`] says it.
    fn pinned_version(&self) -> String {
        quoted(self.pin.as_deref())
    }
}

/// A version in quotes, or `no version` when there is none to quote.
fn quoted(version: Option<&str>) -> String {
    match version {
        Some(version) => format!("{version:?}"),
        None => "no version".to_owned(),
    }
}

/// Why a tool run gave no result a gate may use.
#[derive(Debug)]
pub(crate) enum ToolError {
    /// The program is not installed or did not answer its version flag.
    Missing,
    /// It did not end within its bound and was killed.
    TimedOut,
    /// It ended with a status the request cannot use.
    Failed(String),
    /// Its output is not the document the checker expected.
    Unreadable(String),
}

pub(crate) struct Run {
    pub status: ExitStatus,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

/// Runs `command` to the end, or kills it at `timeout`.
pub(crate) fn run(command: &mut Command, timeout: Duration) -> Result<Run, ToolError> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    fn drain<R: Read + Send + 'static>(pipe: Option<R>) -> std::thread::JoinHandle<Vec<u8>> {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_end(&mut bytes);
            }
            bytes
        })
    }
    let mut child = command.spawn().map_err(|_| ToolError::Missing)?;
    let stdout = drain(child.stdout.take());
    let stderr = drain(child.stderr.take());
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(ToolError::TimedOut);
            }
            Err(_) => return Err(ToolError::Failed("cannot wait for the process".to_owned())),
        }
    };
    Ok(Run {
        status,
        stdout: stdout.join().unwrap_or_default(),
        stderr: stderr.join().unwrap_or_default(),
    })
}

impl Run {
    /// The text of a stream, UTF-8 lossy. It is whole: [`bounded`] cuts it
    /// once host paths are out of it.
    pub(crate) fn text(bytes: &[u8]) -> String {
        String::from_utf8_lossy(bytes).trim().to_owned()
    }
}

/// `text` with each `(path, name)` of `hidden` rewritten from the path to the
/// name, then cut to its last 500 characters. Rewriting comes first, so what
/// is kept and the count of what is not do not depend on where the files are.
pub(crate) fn bounded(text: &str, hidden: &[(String, String)]) -> String {
    let mut hidden: Vec<_> = hidden.iter().filter(|(path, _)| !path.is_empty()).collect();
    // The longest first, so a path is not rewritten as a part of another.
    hidden.sort_by_key(|(path, _)| std::cmp::Reverse(path.len()));
    let text = hidden.iter().fold(text.to_owned(), |text, (path, name)| {
        text.replace(path, name)
    });
    let length = text.chars().count();
    if length <= 500 {
        text
    } else {
        let skipped = length - 500;
        format!(
            "({skipped} characters omitted) {}",
            text.chars().skip(skipped).collect::<String>()
        )
    }
}

/// The characters that would end a word of a Yosys script.
const UNSAFE: &str = "\"\\;#*?[]\n\r\t";

/// Reads one Verilog netlist with Yosys, with `liberty` declaring its cells,
/// and writes its design to `output` as JSON.
pub(crate) fn yosys_netlist(
    yosys: &Tool,
    liberty: &[String],
    source: &str,
    top: &str,
    output: &str,
    timeout: Duration,
) -> Result<(), ToolError> {
    let mut script = String::new();
    for file in liberty {
        script.push_str(&format!("read_liberty -lib {};\n", word(file)?));
    }
    script.push_str(&format!(
        "read_verilog {};\nhierarchy -check -top {};\nwrite_json {};\n",
        word(source)?,
        word(top)?,
        word(output)?
    ));
    let run = run(
        Command::new(&yosys.binary).args(["-q", "-p", &script]),
        timeout,
    )?;
    if run.status.success() {
        Ok(())
    } else {
        Err(ToolError::Failed(format!(
            "yosys exited with {}: {}",
            run.status,
            Run::text(&run.stderr)
        )))
    }
}

/// Runs `klt equiv` on `request`, written into `directory`, and returns its
/// JSON report. Exit 3 and 4 are results, as in `klt`: only exit 0, 3 and 4
/// carry one.
pub(crate) fn klt_equiv(
    klt: &Tool,
    request: &Value,
    directory: &Path,
    timeout: Duration,
) -> Result<Value, ToolError> {
    let path = directory.join("equiv-request.json");
    let mut text = String::new();
    request.write(&mut text);
    std::fs::write(&path, text)
        .map_err(|error| ToolError::Failed(format!("cannot write the request: {error}")))?;
    let run = run(
        Command::new(&klt.binary)
            .arg("equiv")
            .arg(&path)
            .args(["--format", "json"]),
        timeout,
    )?;
    let code = run.status.code().unwrap_or(-1);
    if !matches!(code, 0 | 3 | 4) {
        let detail = if run.stderr.is_empty() {
            &run.stdout
        } else {
            &run.stderr
        };
        return Err(ToolError::Failed(format!(
            "klt equiv exited with {code}: {}",
            Run::text(detail)
        )));
    }
    let stdout = String::from_utf8(run.stdout)
        .map_err(|_| ToolError::Unreadable("klt equiv wrote no UTF-8".to_owned()))?;
    json::parse(&stdout)
        .map_err(|error| ToolError::Unreadable(format!("klt equiv wrote no JSON report: {error}")))
}

/// Runs `klt sta` on `request`, written into `directory`, and returns its
/// JSON report. A fresh run carries a report only on exit 0: slack and
/// violation counts are data whatever they are, so a failing run is one
/// that did not analyse the design.
pub(crate) fn klt_sta(
    klt: &Tool,
    request: &Value,
    directory: &Path,
    timeout: Duration,
) -> Result<Value, ToolError> {
    let path = directory.join("sta-request.json");
    let mut text = String::new();
    request.write(&mut text);
    std::fs::write(&path, text)
        .map_err(|error| ToolError::Failed(format!("cannot write the request: {error}")))?;
    let run = run(
        Command::new(&klt.binary)
            .arg("sta")
            .arg(&path)
            .arg("--work-dir")
            .arg(directory.join("sta"))
            .args(["--format", "json"]),
        timeout,
    )?;
    let code = run.status.code().unwrap_or(-1);
    if code != 0 {
        return Err(ToolError::Failed(format!(
            "klt sta exited with {code}: {}",
            klt_error(&run)
        )));
    }
    let stdout = String::from_utf8(run.stdout)
        .map_err(|_| ToolError::Unreadable("klt sta wrote no UTF-8".to_owned()))?;
    json::parse(&stdout)
        .map_err(|error| ToolError::Unreadable(format!("klt sta wrote no JSON report: {error}")))
}

/// Runs `klt components` on `layout` with the conductor and via mappings,
/// asking about `probes` in chunks that fit a command line, and returns one
/// report whose `probes` are in the order asked. A component's id is stable
/// across runs of one layout, so the answers of several runs are one answer.
pub(crate) fn klt_components(
    klt: &Tool,
    layout: &str,
    conductors: &str,
    vias: Option<&str>,
    top: &str,
    probes: &[String],
    timeout: Duration,
) -> Result<Value, ToolError> {
    let mut merged: Option<Value> = None;
    for chunk in probes.chunks(super::layout::PROBES_PER_RUN) {
        let mut command = Command::new(&klt.binary);
        command
            .arg("components")
            .arg(layout)
            .arg("--conductors")
            .arg(conductors)
            .arg("--top")
            .arg(top)
            .args(["--format", "json"]);
        if let Some(vias) = vias {
            command.arg("--vias").arg(vias);
        }
        for probe in chunk {
            command.arg("--probe").arg(probe);
        }
        let run = run(&mut command, timeout)?;
        let code = run.status.code().unwrap_or(-1);
        if code != 0 {
            return Err(ToolError::Failed(format!(
                "klt components exited with {code}: {}",
                klt_error(&run)
            )));
        }
        let stdout = String::from_utf8(run.stdout)
            .map_err(|_| ToolError::Unreadable("klt components wrote no UTF-8".to_owned()))?;
        let report = json::parse(&stdout).map_err(|error| {
            ToolError::Unreadable(format!("klt components wrote no JSON report: {error}"))
        })?;
        merged = Some(match merged {
            None => report,
            Some(mut merged) => {
                if merged.get("component_count") != report.get("component_count") {
                    return Err(ToolError::Unreadable(
                        "klt components reported different components of one layout across its runs"
                            .to_owned(),
                    ));
                }
                let answered = report
                    .get("probes")
                    .and_then(Value::as_array)
                    .ok_or_else(|| {
                        ToolError::Unreadable("klt components listed no probes".to_owned())
                    })?
                    .to_vec();
                let Value::Object(entries) = &mut merged else {
                    return Err(ToolError::Unreadable(
                        "klt components wrote no report object".to_owned(),
                    ));
                };
                let Some((_, asked)) = entries.iter_mut().find(|(key, _)| key == "probes") else {
                    return Err(ToolError::Unreadable(
                        "klt components listed no probes".to_owned(),
                    ));
                };
                if let Value::Array(asked) = asked {
                    asked.extend(answered);
                }
                merged
            }
        });
    }
    Ok(merged
        .unwrap_or_else(|| Value::Object(vec![("probes".to_owned(), Value::Array(Vec::new()))])))
}

/// What a failed `klt` run said: the `error.message` of the JSON envelope it
/// writes to stderr, without the invocation record that follows it, or else
/// its raw output.
fn klt_error(run: &Run) -> String {
    let text = Run::text(if run.stderr.is_empty() {
        &run.stdout
    } else {
        &run.stderr
    });
    let message = json::parse(&text)
        .ok()
        .and_then(|value| {
            value
                .get("error")
                .and_then(|error| error.get("message"))
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .unwrap_or(text);
    message
        .split(" -- openroad invocation:")
        .next()
        .unwrap_or_default()
        .trim()
        .to_owned()
}

/// A path or name as one word of a Yosys script.
fn word(text: &str) -> Result<String, ToolError> {
    if text.is_empty()
        || text
            .chars()
            .any(|c| c.is_whitespace() || UNSAFE.contains(c))
    {
        Err(ToolError::Failed(format!(
            "cannot pass {text:?} to yosys: it needs a plain path"
        )))
    } else {
        Ok(text.to_owned())
    }
}

/// A path as one brace-quoted word of a Tcl script, which keeps a path with
/// spaces one word. A brace or a line break has no spelling there, and a
/// backslash can escape the closing brace.
fn tcl_path(text: &str) -> Result<String, ToolError> {
    if text.is_empty()
        || text
            .chars()
            .any(|c| matches!(c, '{' | '}' | '\\' | '\n' | '\r'))
    {
        Err(ToolError::Failed(format!(
            "cannot pass {text:?} to openroad: it needs a plain path"
        )))
    } else {
        Ok(format!("{{{text}}}"))
    }
}

/// What `check_placement` returned: the caught status, 0 when every check
/// passed, and OpenROAD's message otherwise.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PlacementRun {
    pub caught: i32,
    pub message: String,
}

/// The prefix of the two lines the script prints for the checker.
const SENTINEL: &str = "ARIADNE_";

/// Reads each LEF and the DEF into OpenROAD and runs `check_placement`,
/// writing its violations to `report`. The script prints the command's
/// caught status and message between two `ARIADNE_` lines; a run that
/// prints none did not reach the check.
pub(crate) fn openroad_check_placement(
    openroad: &Tool,
    lef: &[String],
    def: &str,
    report: &str,
    directory: &Path,
    timeout: Duration,
) -> Result<PlacementRun, ToolError> {
    let mut script = String::new();
    for file in lef {
        script.push_str(&format!("read_lef {}\n", tcl_path(file)?));
    }
    script.push_str(&format!(
        "read_def {}\nset rc [catch {{check_placement -report_file_name {}}} msg]\n",
        tcl_path(def)?,
        tcl_path(report)?
    ));
    script.push_str(
        "puts \"ARIADNE_RC $rc\"\nif {[info exists msg]} { puts \"ARIADNE_MSG [string map [list \\n { }] $msg]\" }\nexit\n",
    );
    let path = directory.join("placement.tcl");
    std::fs::write(&path, script)
        .map_err(|error| ToolError::Failed(format!("cannot write the script: {error}")))?;
    let run = run(
        Command::new(&openroad.binary)
            .args(["-no_init", "-exit"])
            .arg(&path),
        timeout,
    )?;
    let text = format!("{}\n{}", Run::text(&run.stdout), Run::text(&run.stderr));
    let mut status = None;
    let mut message = String::new();
    for line in text.lines().filter(|line| line.starts_with(SENTINEL)) {
        if let Some(value) = line.strip_prefix("ARIADNE_RC ") {
            status = value.trim().parse::<i32>().ok();
        } else if let Some(value) = line.strip_prefix("ARIADNE_MSG ") {
            message = value.trim().to_owned();
        }
    }
    match status {
        Some(caught) => Ok(PlacementRun { caught, message }),
        None => {
            let lines: Vec<&str> = text
                .lines()
                .filter(|line| !line.starts_with("[INFO"))
                .collect();
            Err(ToolError::Failed(format!(
                "openroad did not reach check_placement: {}",
                lines.last().unwrap_or(&"(no output)").trim()
            )))
        }
    }
}

/// Runs `klt drc` on `layout` with `deck`, and returns its report when the
/// run carries one. As in `klt`, exit 0, 3 and 4 carry a report and the
/// `status` inside it decides; exit 1 and 2 are failures.
pub(crate) fn klt_drc(
    klt: &Tool,
    layout: &str,
    deck: &super::layout::Deck,
    top: Option<&str>,
    timeout: Duration,
) -> Result<Value, ToolError> {
    let mut command = Command::new(&klt.binary);
    command.arg("drc").arg(layout).args(["--format", "json"]);
    match deck {
        super::layout::Deck::Curated(name) => {
            command.args(["--deck", name]);
        }
        super::layout::Deck::Native { path, .. } => {
            command.args(["--engine", "klayout", "--deck-file", path]);
        }
    }
    if let Some(top) = top {
        command.args(["--top", top]);
    }
    let run = run(&mut command, timeout)?;
    let code = run.status.code().unwrap_or(-1);
    if !matches!(code, 0 | 3 | 4) {
        let detail = if run.stderr.is_empty() {
            &run.stdout
        } else {
            &run.stderr
        };
        let text = Run::text(detail);
        // A failure the verb documents is a JSON envelope with one message;
        // anything else is quoted as the tool printed it.
        let message = json::parse(&text)
            .ok()
            .and_then(|envelope| {
                envelope
                    .get("error")
                    .and_then(|error| error.get("message"))
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .unwrap_or(text);
        return Err(ToolError::Failed(format!("exited with {code}: {message}")));
    }
    let stdout = String::from_utf8(run.stdout)
        .map_err(|_| ToolError::Unreadable("klt drc wrote no UTF-8".to_owned()))?;
    json::parse(&stdout)
        .map_err(|error| ToolError::Unreadable(format!("klt drc wrote no JSON report: {error}")))
}

impl Value {
    /// Appends the value as JSON text.
    pub(crate) fn write(&self, out: &mut String) {
        let mut w = Writer::new(out);
        write(&mut w, self);
    }
}

fn write(w: &mut Writer<'_>, value: &Value) {
    match value {
        Value::Null => w.null(),
        Value::Bool(value) => w.boolean(*value),
        Value::Int(value) => w.int(*value),
        Value::Float(value) => w.float(*value),
        Value::String(value) => w.string(value),
        Value::Array(items) => {
            w.begin_array();
            for item in items {
                write(w, item);
            }
            w.end_array();
        }
        Value::Object(entries) => {
            w.begin_object();
            for (key, value) in entries {
                w.key(key);
                write(w, value);
            }
            w.end_object();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pin_is_a_prefix_of_the_reported_version() {
        let tool = |version: Option<&str>, pin: Option<&str>| Tool {
            binary: "yosys".to_owned(),
            version: version.map(str::to_owned),
            pin: pin.map(str::to_owned),
            name: "yosys",
            version_flag: "-V",
        };
        let version = Some("Yosys 0.67+post (git sha1 b8e7da6f)");
        assert_eq!(tool(version, Some("Yosys 0.67")).matches_pin(), Some(true));
        assert_eq!(tool(version, version).matches_pin(), Some(true));
        assert_eq!(tool(version, Some("Yosys 0.68")).matches_pin(), Some(false));
        assert_eq!(tool(version, Some("0.67")).matches_pin(), Some(false));
        assert_eq!(tool(None, Some("Yosys")).matches_pin(), Some(false));
        assert_eq!(tool(version, None).matches_pin(), None);
    }

    #[test]
    fn a_version_is_said_in_quotes_or_as_absent() {
        let tool = |version: Option<&str>, pin: Option<&str>| Tool {
            binary: "klt".to_owned(),
            version: version.map(str::to_owned),
            pin: pin.map(str::to_owned),
            name: "klt",
            version_flag: "--version",
        };
        let both = tool(Some("klt 0.0 (stand-in)"), Some("klt 9"));
        assert_eq!(both.reported_version(), "\"klt 0.0 (stand-in)\"");
        assert_eq!(both.pinned_version(), "\"klt 9\"");
        let neither = tool(None, None);
        assert_eq!(neither.reported_version(), "no version");
        assert_eq!(neither.pinned_version(), "no version");
    }

    #[test]
    fn a_tool_that_did_not_run_or_misses_the_pin_is_rejected() {
        let klt = |version: Option<&str>, pin: Option<&str>| Tool {
            binary: "/opt/klt/bin/klt".to_owned(),
            version: version.map(str::to_owned),
            pin: pin.map(str::to_owned),
            name: "klt",
            version_flag: "--version",
        };
        let missing = || Failure {
            code: "tool_missing",
            message: "`/opt/klt/bin/klt --version` did not run".to_owned(),
        };
        assert_eq!(klt(None, Some("klt 0.10")).rejected(""), Some(missing()));
        assert_eq!(klt(None, None).rejected(""), Some(missing()));
        assert_eq!(
            klt(None, None).rejected(", so the submission cannot be timed"),
            Some(Failure {
                code: "tool_missing",
                message:
                    "`/opt/klt/bin/klt --version` did not run, so the submission cannot be timed"
                        .to_owned(),
            })
        );
        assert_eq!(
            klt(Some("klt 0.9 (stand-in)"), Some("klt 0.10")).rejected(""),
            Some(Failure {
                code: "tool_version_mismatch",
                message: "klt reports \"klt 0.9 (stand-in)\" and the request pins \"klt 0.10\""
                    .to_owned(),
            })
        );
        assert_eq!(
            klt(Some("klt 0.10.11"), Some("klt 0.10")).rejected(""),
            None
        );
        assert_eq!(klt(Some("klt 0.0"), None).rejected(""), None);
        let yosys = Tool {
            binary: "/opt/yosys/bin/yosys".to_owned(),
            version: None,
            pin: Some("Yosys 0.67".to_owned()),
            name: "yosys",
            version_flag: "-V",
        };
        assert_eq!(
            yosys.rejected(", so no netlist can be read"),
            Some(Failure {
                code: "tool_missing",
                message: "`/opt/yosys/bin/yosys -V` did not run, so no netlist can be read"
                    .to_owned(),
            })
        );
    }

    #[test]
    fn a_message_is_rewritten_before_it_is_cut() {
        let message = |dir: &str| format!("{dir}/input.v: {}", "x".repeat(495));
        let cut = |dir: &str| {
            let hidden = [(format!("{dir}/input.v"), "input.v".to_owned())];
            bounded(&message(dir), &hidden)
        };
        assert_eq!(cut("/a"), cut("/a/much/longer/directory"));
        assert!(cut("/a").starts_with("(4 characters omitted) "));
    }

    #[cfg(unix)]
    #[test]
    fn a_child_that_fills_both_pipes_is_read_whole() {
        let script =
            "head -c 262144 /dev/zero | tr '\\0' a; head -c 262144 /dev/zero | tr '\\0' b >&2";
        let run = run(
            Command::new("sh").args(["-c", script]),
            Duration::from_secs(60),
        )
        .expect("a child that ends");
        assert!(run.status.success());
        assert_eq!(run.stdout, vec![b'a'; 256 * 1024]);
        assert_eq!(run.stderr, vec![b'b'; 256 * 1024]);
    }

    #[cfg(unix)]
    #[test]
    fn a_child_past_its_bound_is_killed() {
        let run = run(Command::new("sleep").arg("30"), Duration::from_millis(30));
        assert!(matches!(run, Err(ToolError::TimedOut)));
    }
}
