//! `bench-store scale <measure>`: the store domain's gates (`scale.rs`), driven by
//! `packages/embedded/bench/run.ts`. Never shipped.
#![expect(clippy::print_stderr, reason = "a harness: its output is its report")]

use std::path::PathBuf;
use std::process::ExitCode;

use bench_store::scale::{block, cipher, lsm, order, outbox, seal, search, store};
use bench_trace::{lines, reverse, stores, verdict};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.split_first() {
        Some((measure, rest)) if measure == "scale" => scale(rest),
        _ => {
            eprintln!(
                "usage: bench-store scale store | sessions | cipher | search | settles | order | commit | bytes | block | seal | lsm | outbox"
            );
            ExitCode::FAILURE
        }
    }
}

fn scale(args: &[String]) -> ExitCode {
    match args.first().map(String::as_str) {
        Some("store") => stores(args, &|dir| store::run(dir, reverse(args))),
        Some("sessions") => stores(args, &|dir| {
            verdict(
                store::sessions(dir),
                "a session's placement or queuing commit is not flat",
            )
        }),
        Some("cipher") => stores(args, &cipher::run),
        Some("search") => stores(args, &search::run),
        Some("settles") => stores(args, &|dir| {
            verdict(store::settles(dir), "a settlement gate is not flat")
        }),
        Some("order") => stores(args, &|dir| {
            verdict(order::run(dir), "the index order is apart from Convex's")
        }),
        Some("commit") => stores(args, &|dir| {
            verdict(store::commit(dir), "a commit gate is not flat")
        }),
        Some("bytes") => stores(args, &|dir| {
            verdict(store::bytes(dir), "a bytes gate is not flat")
        }),
        Some("block") => lines(block::run(&args.get(1).map_or_else(
            || std::env::temp_dir().join("device-harness"),
            PathBuf::from,
        ))),
        Some("seal") => lines(seal::run()),
        Some("lsm") => lsm::run(),
        Some("outbox") => outbox::run(&args[1..]),
        _ => {
            eprintln!(
                "usage: bench-store scale store | sessions | cipher | search | settles | order | commit | bytes | block | seal | lsm | outbox"
            );
            ExitCode::FAILURE
        }
    }
}
