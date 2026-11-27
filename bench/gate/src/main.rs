//! `bench-gate <pack> <icu>`: the compatibility gate's engine runner (`gate.rs`), driven by
//! `packages/embedded/bench/compat/gate.ts`. Never shipped.
#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a harness: its output is its report"
)]
#![expect(
    clippy::unused_result_ok,
    reason = "a harness: its scratch directories and report writes are best effort"
)]

mod gate;

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [measure, pack, icu] if measure == "gate" => {
            gate::serve(std::path::Path::new(pack), icu);
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("usage: bench-gate gate <pack> <icu>");
            ExitCode::FAILURE
        }
    }
}
