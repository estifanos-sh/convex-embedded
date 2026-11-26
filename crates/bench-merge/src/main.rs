//! `bench-merge merge <measure>`: the merge trace race and the engine parity the TypeScript port is
//! held to (`merge.rs`), and `bench-merge scale engine`, the engine's paths and cost laws
//! (`scale/engine.rs`), driven by `packages/embedded/bench/run.ts`. Never shipped.
#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a harness: its output is its report"
)]
#![expect(
    clippy::unused_result_ok,
    reason = "a harness: its scratch directories and report writes are best effort"
)]

mod merge;
mod scale;

use std::process::ExitCode;

#[cfg(feature = "device")]
use bench_trace::fixture;
use bench_trace::{HEAP, KEY, nested};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.split_first() {
        Some((measure, rest)) if measure == "merge" => merge::run(rest),
        Some((measure, [engine])) if measure == "scale" && engine == "engine" => {
            bench_trace::lines(scale::engine::run())
        }
        _ => {
            eprintln!(
                "usage: bench-merge merge chunk ... | fold ... | named ... | reach <n> | seed ... | scale engine"
            );
            ExitCode::FAILURE
        }
    }
}
