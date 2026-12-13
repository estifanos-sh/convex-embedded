//! `bench-driver scale <measure>`: the replication driver's gates (`scale.rs`), and
//! `bench-driver trace` and `bench-driver pages`, the outcome and pages domains' ports of the Lean
//! oracle (`trace.rs`, `pages.rs`), driven by
//! `packages/embedded/bench/run.ts`. Never shipped.
#![expect(clippy::print_stderr, reason = "a harness: its output is its report")]

use std::process::ExitCode;

use bench_driver::scale::{
    behind, counter, created, downloaded, driver, edge, fielded, fold, lagged, listed, printed,
    read, stranded, turns, waited, written,
};
use bench_driver::{pages, trace};
use bench_trace::{stores, verdict};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.split_first() {
        Some((measure, rest)) if measure == "scale" => scale(rest),
        Some((measure, rest)) if measure == "trace" => trace::run(rest),
        Some((measure, rest)) if measure == "pages" => pages::run(rest),
        _ => {
            eprintln!(
                "usage: bench-driver scale fielded | fold | driver | resident | edge | counter | wire | printed | listed | lagged | waited | read | written | created | downloaded | stranded | behind | unread | turns | bench-driver trace <trace.json> [plain] | bench-driver pages <trace.json> [plain]"
            );
            ExitCode::FAILURE
        }
    }
}

fn scale(args: &[String]) -> ExitCode {
    match args.first().map(String::as_str) {
        Some("fielded") => stores(args, &|dir| {
            verdict(fielded::run(dir), "a field gate is not held")
        }),
        Some("fold") => fold::run(&args[1..]),
        Some("driver") => driver::run(&args[1..]),
        Some("edge") => edge::run(),
        Some("counter") => counter::run(&args[1..]),
        Some("wire") => driver::wire(),
        Some("resident") => driver::resident(),
        Some("printed") => printed::run(),
        Some("lagged") => stores(args, &|dir| {
            verdict(
                lagged::run(dir).map_err(storage::StorageError::Invariant),
                "a pushed held record its settle had not folded read idle, or its refusal was lost",
            )
        }),
        Some("waited") => stores(args, &|dir| {
            verdict(
                waited::run(dir).map_err(storage::StorageError::Invariant),
                "a record answered held went again before its row's key was answered, or was lost",
            )
        }),
        Some("read") => stores(args, &|dir| {
            verdict(
                read::run(dir).map_err(storage::StorageError::Invariant),
                "a record's read rows did not fit its call",
            )
        }),
        Some("created") => stores(args, &|dir| {
            verdict(
                created::run(dir).map_err(storage::StorageError::Invariant),
                "a settled insert kept its device's creation time past a page answering it",
            )
        }),
        Some("written") => stores(args, &|dir| {
            verdict(
                written::run(dir).map_err(storage::StorageError::Invariant),
                "a record's inserted rows did not fit its call",
            )
        }),
        Some("unread") => stores(args, &|dir| {
            verdict(
                behind::unread(dir).map_err(storage::StorageError::Invariant),
                "a failed read broke the one held transition or one push gate",
            )
        }),
        Some("behind") => stores(args, &|dir| {
            verdict(
                behind::run(dir).map_err(storage::StorageError::Invariant),
                "a moved page's chunk read broke its bound",
            )
        }),
        Some("turns") => stores(args, &|dir| {
            verdict(
                turns::run(dir).map_err(storage::StorageError::Invariant),
                "a held turn's cost or a moved page's read broke its bound",
            )
        }),
        Some("listed") => stores(args, &|dir| {
            verdict(
                listed::run(dir).map_err(storage::StorageError::Invariant),
                "a held list's write named its rows apart from its view",
            )
        }),
        Some("downloaded") => stores(args, &|dir| {
            verdict(
                downloaded::run(dir).map_err(storage::StorageError::Invariant),
                "a hosted file's GET ran apart from its retry or left its stage open",
            )
        }),
        Some("stranded") => stores(args, &|dir| {
            verdict(
                stranded::run(dir).map_err(storage::StorageError::Invariant),
                "a copied store's held field waited on itself",
            )
        }),
        _ => {
            eprintln!(
                "usage: bench-driver scale fielded | fold | driver | resident | edge | counter | wire | printed | listed | lagged | waited | read | written | created | downloaded | stranded | behind | unread | turns"
            );
            ExitCode::FAILURE
        }
    }
}
