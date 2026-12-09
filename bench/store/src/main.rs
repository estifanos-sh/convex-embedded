//! `bench-store scale <measure>`: the store domain's gates (`scale.rs`), and `bench-store twin`, the
//! whole-system oracle's device side (`twin.rs`), driven by
//! `packages/embedded/bench/run.ts`. Never shipped.
#![expect(clippy::print_stderr, reason = "a harness: its output is its report")]

use std::process::ExitCode;

use bench_store::scale::{cipher, lsm, memtable, misheld, order, outbox, seal, search, store};
use bench_store::twin;
use bench_trace::{lines, stores, verdict};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.split_first() {
        Some((measure, rest)) if measure == "scale" => scale(rest),
        Some((measure, rest)) if measure == "twin" => twin::run(rest),
        _ => {
            eprintln!(
                "usage: bench-store scale store | cipher | search | order | seal | lsm | outbox | bench-store twin [count] [from] [all] | seed <n> | replay <json> | cases"
            );
            ExitCode::FAILURE
        }
    }
}

fn scale(args: &[String]) -> ExitCode {
    match args.first().map(String::as_str) {
        Some("store") => stores(args, &store::run),
        Some("stamp") => stores(args, &store::stamp::run),
        Some("born") => stores(args, &store::born::run),
        Some("ingest") => stores(args, &store::ingest::run),
        Some("cipher") => stores(args, &cipher::run),
        Some("search") => stores(args, &search::run),
        Some("order") => stores(args, &|dir| {
            verdict(order::run(dir), "the index order is apart from Convex's")
        }),
        Some("seal") => lines(seal::run()),
        Some("lsm") => lsm::run(),
        Some("memtable") => memtable::run(),
        Some("misheld") => misheld::run(),
        Some("outbox") => outbox::run(&args[1..]),
        _ => {
            eprintln!(
                "usage: bench-store scale store | stamp | born | ingest | cipher | search | order | seal | lsm | memtable | misheld | outbox"
            );
            ExitCode::FAILURE
        }
    }
}
