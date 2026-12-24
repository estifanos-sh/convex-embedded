//! `bench-store scale <measure>`: the store domain's gates (`scale.rs`), and `bench-store twin`, the
//! growth sweep's device side (`twin/growth.rs`), driven by
//! `packages/embedded/bench/run.ts`. Never shipped.
#![expect(clippy::print_stderr, reason = "a harness: its output is its report")]

use std::process::ExitCode;

use bench_store::scale::{
    archived, asks, cipher, counted, dropped, late, lsm, memtable, order, outbox, seal, search,
    store, tails, vector, withdrawn,
};
use bench_store::twin;
use bench_trace::{lines, stores, verdict};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.split_first() {
        Some((measure, rest)) if measure == "scale" => scale(rest),
        Some((measure, rest)) if measure == "twin" => twin::run(rest),
        _ => {
            eprintln!(
                "usage: bench-store scale idle | cipher | search | vector | order | seal | lsm [backlog] | memtable | asks | archived | counted | dropped | late | outbox | tails | withdrawn | bench-store twin growth [kind] [axis] | tails [kind] [rounds] | vectors [from] [count]"
            );
            ExitCode::FAILURE
        }
    }
}

fn scale(args: &[String]) -> ExitCode {
    match args.first().map(String::as_str) {
        Some("idle") => stores(args, &store::idle),
        Some("cipher") => stores(args, &cipher::run),
        Some("search") => stores(args, &search::run),
        Some("vector") => stores(args, &vector::run),
        Some("order") => stores(args, &|dir| {
            verdict(order::run(dir), "the index order is apart from Convex's")
        }),
        Some("seal") => lines(seal::run()),
        Some("lsm") => match args.get(1).map(String::as_str) {
            Some("backlog") => lsm::backlog(),
            Some("bound") => lsm::bound(),
            _ => lsm::run(),
        },
        Some("memtable") => memtable::run(),
        Some("asks") => asks::run(),
        Some("archived") => archived::run(&std::env::temp_dir().join("device-harness")),
        Some("counted") => counted::run(&std::env::temp_dir().join("device-harness")),
        Some("dropped") => dropped::run(&std::env::temp_dir().join("device-harness")),
        Some("late") => late::run(&std::env::temp_dir().join("device-harness")),
        Some("tails") => tails::run(),
        Some("withdrawn") => stores(args, &withdrawn::run),
        Some("outbox") => outbox::run(&args[1..]),
        _ => {
            eprintln!(
                "usage: bench-store scale idle | cipher | search | vector | order | seal | lsm [backlog] | memtable | asks | archived | counted | dropped | late | outbox | tails | withdrawn"
            );
            ExitCode::FAILURE
        }
    }
}
