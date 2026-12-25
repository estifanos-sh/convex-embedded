//! `bench-merge merge <measure>`: the merge trace race and the engine parity the TypeScript port is
//! held to (`merge.rs`), driven by `packages/embedded/bench/run.ts`. Never shipped.
#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a harness: its output is its report"
)]

mod merge;

use std::process::ExitCode;

use bench_trace::{HEAP, nested};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.split_first() {
        Some((measure, rest)) if measure == "merge" => merge::run(rest),
        _ => {
            eprintln!("usage: bench-merge merge chunk ... | fold ...");
            ExitCode::FAILURE
        }
    }
}
