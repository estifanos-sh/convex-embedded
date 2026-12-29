//! `bench-store twin`, the growth sweep's device side (`twin/growth.rs`), driven by
//! `packages/embedded/bench/run.ts`. Never shipped.
#![expect(clippy::print_stderr, reason = "a harness: its output is its report")]

use std::process::ExitCode;

use bench_store::twin;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.split_first() {
        Some((measure, rest)) if measure == "twin" => twin::run(rest),
        _ => {
            eprintln!(
                "usage: bench-store twin growth [kind] [axis] | tails [kind] [rounds] | rooms | vectors [from] [count] | kept [rows commits seed] | handed"
            );
            ExitCode::FAILURE
        }
    }
}
