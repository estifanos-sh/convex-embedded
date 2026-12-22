//! `bench-driver scale <measure>`: the replication driver's gates (`scale.rs`), and
//! `bench-driver outcome`, the outcome domain's port of the Lean oracle (`outcome.rs`), driven by
//! `packages/embedded/bench/run.ts`. Never shipped.
#![expect(clippy::print_stderr, reason = "a harness: its output is its report")]

use std::process::ExitCode;

use bench_driver::outcome;
use bench_driver::scale::{counter, driver, edge, read, tails, written};
use bench_trace::{stores, verdict};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.split_first() {
        Some((measure, rest)) if measure == "scale" => scale(rest),
        Some((measure, rest)) if measure == "outcome" => outcome::run(rest),
        _ => {
            eprintln!(
                "usage: bench-driver scale driver | resident | edge | counter | tails | wire | read | written | bench-driver outcome <oracle> <trace.json> [plain]"
            );
            ExitCode::FAILURE
        }
    }
}

fn scale(args: &[String]) -> ExitCode {
    match args.first().map(String::as_str) {
        Some("driver") => driver::run(&args[1..]),
        Some("edge") => edge::run(),
        Some("counter") => counter::run(&args[1..]),
        Some("resident") => driver::resident(),
        Some("tails") => tails::run(&args[1..]),
        Some("read") => stores(args, &|dir| {
            verdict(
                read::run(dir).map_err(storage::StorageError::Invariant),
                "a record's read rows did not fit its call",
            )
        }),
        Some("written") => stores(args, &|dir| {
            verdict(
                written::run(dir).map_err(storage::StorageError::Invariant),
                "a record's inserted rows did not fit its call",
            )
        }),
        _ => {
            eprintln!(
                "usage: bench-driver scale driver | resident | edge | counter | tails | wire | read | written | bench-driver outcome <oracle> <trace.json> [plain]"
            );
            ExitCode::FAILURE
        }
    }
}
