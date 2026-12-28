//! `bench-core scale <measure>`: the core's gates over an application's pack (`scale.rs`), and
//! `bench-core standing oracle`, the audience fold held to its model (`standing.rs`), driven by
//! `packages/embedded/bench/run.ts`. Never shipped.
#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a harness: its output is its report"
)]
#![expect(
    clippy::unused_result_ok,
    reason = "a harness: its scratch directories and report writes are best effort"
)]

mod scale;
mod standing;

use std::process::ExitCode;

use bench_trace::KEY;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.split_first() {
        Some((measure, rest)) if measure == "scale" => scale::run(rest),
        Some((measure, rest)) if measure == "standing" => standing::run(rest),
        _ => {
            eprintln!("usage: bench-core scale <measure> | standing oracle <trace.json> [plain]");
            ExitCode::FAILURE
        }
    }
}
