//! Running the checker's external tools and recording their versions. A tool
//! is run as a program, never linked: Yosys reads each netlist into the
//! structural model of [`super::netlist`] and `klt equiv` proves or refutes
//! equivalence. Every run has a wall-clock bound and a bounded amount of
//! captured output, and every failure is a [`ToolError`] that the gate
//! reports, never a verdict of its own.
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

    /// Whether the version equals the pin. `None` when nothing is pinned.
    pub(crate) fn matches_pin(&self) -> Option<bool> {
        self.pin
            .as_ref()
            .map(|pin| self.version.as_deref() == Some(pin.as_str()))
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
    /// The text of a stream, UTF-8 lossy and cut to its last 500 characters.
    pub(crate) fn text(bytes: &[u8]) -> String {
        let text = String::from_utf8_lossy(bytes).trim().to_owned();
        if text.chars().count() <= 500 {
            text
        } else {
            let skipped = text.chars().count() - 500;
            format!(
                "({skipped} characters omitted) {}",
                text.chars().skip(skipped).collect::<String>()
            )
        }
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
