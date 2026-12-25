//! `bench-store scale <measure>`: the store domain's gates (`scale.rs`), and `bench-store twin`, the
//! growth sweep's device side (`twin/growth.rs`), driven by
//! `packages/embedded/bench/run.ts`. Never shipped.
#![expect(clippy::print_stderr, reason = "a harness: its output is its report")]

use std::process::ExitCode;

use bench_store::scale::{archived, cipher, dropped, lsm, outbox};
use bench_store::twin;
use bench_trace::stores;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.split_first() {
        Some((measure, rest)) if measure == "scale" => scale(rest),
        Some((measure, rest)) if measure == "twin" => twin::run(rest),
        _ => {
            eprintln!(
                "usage: bench-store scale cipher | lsm | archived | dropped | outbox | bench-store twin growth [kind] [axis] | tails [kind] [rounds] | vectors [from] [count]"
            );
            ExitCode::FAILURE
        }
    }
}

fn scale(args: &[String]) -> ExitCode {
    match args.first().map(String::as_str) {
        Some("cipher") => stores(args, &cipher::run),
        Some("lsm") => lsm::run(),
        Some("archived") => archived::run(&std::env::temp_dir().join("device-harness")),
        Some("dropped") => dropped::run(&std::env::temp_dir().join("device-harness")),
        Some("outbox") => outbox::run(&args[1..]),
        _ => {
            eprintln!("usage: bench-store scale cipher | lsm | archived | dropped | outbox ");
            ExitCode::FAILURE
        }
    }
}
