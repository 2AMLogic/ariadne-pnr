//! Running the checker's external tools and recording their versions. A tool
//! is run as a program, never linked: Yosys reads each netlist into the
//! structural model of [`super::netlist`], `klt equiv` proves or refutes
//! equivalence, and `klt sta` times the submission with its parasitics.
//! Every run has a wall-clock bound and a bounded amount of
//! captured output, and every failure is a [`ToolError`] that the gate or the
//! metric reports, never a verdict of its own.
use super::json::{self, Value};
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
}

impl Tool {
    /// Resolves `binary`, or `default` when none is named, and asks it for
    /// its version: `-V` for Yosys, `--version` otherwise.
    pub(crate) fn new(
        binary: Option<&str>,
        pin: Option<&str>,
        default: &'static str,
        version_flag: &'static str,
    ) -> Self {
        let binary = binary.unwrap_or(default).to_owned();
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
        }
    }

    pub(crate) fn available(&self) -> bool {
        self.version.is_some()
    }

    /// Whether the version starts with the pin. `None` when nothing is pinned.
    pub(crate) fn matches_pin(&self) -> Option<bool> {
        self.pin.as_ref().map(|pin| {
            self.version
                .as_deref()
                .is_some_and(|version| version.starts_with(pin.as_str()))
        })
    }

    /// The version the tool reported, as a finding says it: in quotes, or
    /// that there is none.
    pub(crate) fn reported_version(&self) -> String {
        quoted(self.version.as_deref())
    }

    /// The version the request pins, as [`Self::reported_version`] says it.
    pub(crate) fn pinned_version(&self) -> String {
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
    let mut child = command.spawn().map_err(|_| ToolError::Missing)?;
    let drain = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_end(&mut bytes);
            }
            bytes
        })
    };
    let stdout = drain(child.stdout.take().map(boxed));
    let stderr = drain(child.stderr.take().map(boxed));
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

fn boxed(pipe: impl Read + Send + 'static) -> Box<dyn Read + Send> {
    Box::new(pipe)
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
        "read_verilog {};\nhierarchy -check -top {};\nopt_clean;\nwrite_json {};\n",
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
        };
        let both = tool(Some("klt 0.0 (stand-in)"), Some("klt 9"));
        assert_eq!(both.reported_version(), "\"klt 0.0 (stand-in)\"");
        assert_eq!(both.pinned_version(), "\"klt 9\"");
        let neither = tool(None, None);
        assert_eq!(neither.reported_version(), "no version");
        assert_eq!(neither.pinned_version(), "no version");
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
}
