//! `ariadne-wasm` WASI command entrypoint: reads a framed LEF/DEF request on
//! standard input and writes one `ariadne-pnr/workbench/1` JSON response on
//! standard output.

use std::io::{Read, Write};
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut payload = String::new();
    if let Err(error) = std::io::stdin().read_to_string(&mut payload) {
        eprintln!("ariadne-wasm: failed reading stdin: {error}");
        return ExitCode::FAILURE;
    }
    let response = ariadne_wasm::evaluate_payload(&payload);
    let mut stdout = std::io::stdout().lock();
    if let Err(error) = stdout.write_all(response.as_bytes()) {
        eprintln!("ariadne-wasm: failed writing stdout: {error}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
