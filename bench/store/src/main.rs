//! `bench-store scale <measure>`: the store domain's gates (`scale.rs`), and `bench-store trace`,
//! the outbox domain's port of the Lean oracle (`trace.rs`), and `bench-store twin`, the
//! whole-system oracle's device side (`twin.rs`), driven by
//! `packages/embedded/bench/run.ts`. Never shipped.
#![expect(clippy::print_stderr, reason = "a harness: its output is its report")]

use std::process::ExitCode;

use bench_store::scale::{cipher, lsm, order, outbox, seal, search, store};
use bench_store::{trace, twin};
use bench_trace::{lines, stores, verdict};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.split_first() {
        Some((measure, rest)) if measure == "scale" => scale(rest),
        Some((measure, rest)) if measure == "trace" => trace::run(rest),
        Some((measure, rest)) if measure == "twin" => twin::run(rest),
        _ => {
            eprintln!(
                "usage: bench-store scale store | cipher | search | order | seal | lsm | outbox | bench-store trace <trace.json> [plain] | bench-store twin [count] [from] [all] | seed <n> | replay <json>"
            );
            ExitCode::FAILURE
        }
    }
}

fn scale(args: &[String]) -> ExitCode {
    match args.first().map(String::as_str) {
        Some("store") => stores(args, &store::run),
        Some("stamp") => stores(args, &store::stamp::run),
        Some("cipher") => stores(args, &cipher::run),
        Some("search") => stores(args, &search::run),
        Some("order") => stores(args, &|dir| {
            verdict(order::run(dir), "the index order is apart from Convex's")
        }),
        Some("seal") => lines(seal::run()),
        Some("lsm") => lsm::run(),
        Some("outbox") => outbox::run(&args[1..]),
        _ => {
            eprintln!(
                "usage: bench-store scale store | stamp | cipher | search | order | seal | lsm | outbox"
            );
            ExitCode::FAILURE
        }
    }
}
