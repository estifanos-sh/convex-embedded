//! `bench-store scale <measure>`: the store domain's gates (`scale.rs`), and `bench-store twin`, the
//! growth sweep's device side (`twin/growth.rs`), driven by
//! `packages/embedded/bench/run.ts`. Never shipped.
#![expect(
    clippy::print_stderr,
    clippy::print_stdout,
    reason = "a harness: its output is its report"
)]

use std::process::ExitCode;

use bench_store::scale::{
    archived, asks, cipher, lsm, memtable, misheld, order, outbox, returned, seal, search, store,
    tails, vector,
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
                "usage: bench-store scale ingest | idle | cipher | search | order | seal | lsm | memtable | misheld | asks | archived | outbox | tails | bench-store twin growth [kind] [axis] | tails [kind] [rounds] | vectors [from] [count]"
            );
            ExitCode::FAILURE
        }
    }
}

fn scale(args: &[String]) -> ExitCode {
    match args.first().map(String::as_str) {
        Some("ingest") => stores(args, &store::ingest::run),
        Some("idle") => stores(args, &store::idle),
        Some("cipher") => stores(args, &cipher::run),
        Some("search") => stores(args, &search::run),
        Some("vector") if args.get(1).map(String::as_str) == Some("measure") => {
            let number =
                |at: usize, or: usize| args.get(at).and_then(|n| n.parse().ok()).unwrap_or(or);
            let dir = std::env::temp_dir().join("device-harness");
            match vector::measure(
                &dir,
                number(2, 100_000),
                number(3, 1_536),
                number(4, 40),
                args.get(5).map(std::path::Path::new),
            ) {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    eprintln!("{error}");
                    ExitCode::FAILURE
                }
            }
        }
        Some("vector") if args.get(1).map(String::as_str) == Some("aead") => {
            println!(
                "{}",
                vector::aead(args.get(2).and_then(|n| n.parse().ok()).unwrap_or(20_000))
            );
            ExitCode::SUCCESS
        }
        Some("vector") => stores(args, &vector::run),
        Some("order") => stores(args, &|dir| {
            verdict(order::run(dir), "the index order is apart from Convex's")
        }),
        Some("seal") => lines(seal::run()),
        Some("lsm") if args.get(1).map(String::as_str) == Some("sort") => {
            match lsm::unsorted(2_000) {
                Ok(true) => ExitCode::SUCCESS,
                Ok(false) => ExitCode::FAILURE,
                Err(error) => {
                    eprintln!("scale: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        Some("lsm") if args.get(1).map(String::as_str) == Some("built") => {
            match lsm::built(2_000) {
                Ok(true) => ExitCode::SUCCESS,
                Ok(false) => ExitCode::FAILURE,
                Err(error) => {
                    eprintln!("scale: {error}");
                    ExitCode::FAILURE
                }
            }
        }
        Some("lsm") => lsm::run(),
        Some("memtable") => memtable::run(),
        Some("misheld") => misheld::run(),
        Some("asks") => asks::run(),
        Some("archived") => archived::run(&std::env::temp_dir().join("device-harness")),
        Some("returned") => returned::run(),
        Some("tails") => tails::run(),
        Some("outbox") => outbox::run(&args[1..]),
        _ => {
            eprintln!(
                "usage: bench-store scale ingest | idle | cipher | search | order | seal | lsm | memtable | misheld | asks | archived | returned | outbox | tails"
            );
            ExitCode::FAILURE
        }
    }
}
