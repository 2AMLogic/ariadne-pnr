//! `ariadne-check`: the place-and-route submission checker as a command.
//!
//! ```text
//! ariadne-check REQUEST [--output FILE]
//! ```
//!
//! `REQUEST` is an `ariadne-pnr/check-request/1` document whose paths are
//! relative to the request file. The report goes to standard output, or to
//! `--output`, and is the same on every run of the same request. The exit
//! status is 0 for `pass`, 1 for `fail`, 3 for `unverified`, 2 for a request
//! that does not read and 4 for a report that could not be written. The
//! schema is documented in the `ariadne_pnr::check` module documentation.

use ariadne_pnr::check::{self, Status};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "ariadne-check: judge a finished place-and-route submission as JSON

Usage: ariadne-check REQUEST [--output FILE]

  REQUEST                an ariadne-pnr/check-request/1 document; its paths are
                         relative to the request file
  --output FILE          write the report here instead of standard output
  --help                 print this text

Exit status: 0 pass, 1 fail, 3 unverified, 2 usage error, 4 report not written.
The schema is documented in the ariadne_pnr::check module documentation.
";

fn main() -> ExitCode {
    let mut request = None;
    let mut output = None;
    let mut arguments = std::env::args_os().skip(1);
    while let Some(flag) = arguments.next() {
        match flag.to_string_lossy().as_ref() {
            "--output" => {
                let Some(value) = arguments.next() else {
                    return usage("--output needs a value");
                };
                output = Some(PathBuf::from(value));
            }
            "--help" | "-h" => return usage(""),
            other if other.starts_with('-') => return usage(&format!("unknown argument {other}")),
            _ if request.is_none() => request = Some(PathBuf::from(flag)),
            other => return usage(&format!("unexpected argument {other}")),
        }
    }
    let Some(path) = request else {
        return usage("a request document is required");
    };
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) => return usage(&format!("cannot read {}: {error}", path.display())),
    };
    let base = PathBuf::from(path.parent().unwrap_or(Path::new("")));
    let request = match check::parse_request(&text, &base) {
        Ok(request) => request,
        Err(message) => return usage(&message),
    };
    let report = check::run(&request);
    let json = report.to_json();
    let verdict = report.verdict();
    let written = match &output {
        Some(path) => std::fs::write(path, format!("{json}\n")),
        None => {
            use std::io::Write;
            std::io::stdout()
                .lock()
                .write_all(format!("{json}\n").as_bytes())
        }
    };
    if let Err(error) = written {
        eprintln!("ariadne-check: cannot write the report: {error}");
        return ExitCode::from(4);
    }
    ExitCode::from(match verdict {
        Status::Pass => 0,
        Status::Fail => 1,
        Status::Unverified => 3,
    })
}

fn usage(message: &str) -> ExitCode {
    if !message.is_empty() {
        eprintln!("ariadne-check: {message}");
    }
    eprint!("{USAGE}");
    ExitCode::from(2)
}
