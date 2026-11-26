//! `bench-driver scale <measure>`: the replication driver's gates (`scale.rs`), driven by
//! `packages/embedded/bench/run.ts`. Never shipped.
#![expect(clippy::print_stderr, reason = "a harness: its output is its report")]

use std::process::ExitCode;

use bench_driver::scale::{
    adopted, alone, batching, blind, counter, driver, fielded, fold, launch, peered, reopened,
};
use bench_trace::{stores, verdict};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.split_first() {
        Some((measure, rest)) if measure == "scale" => scale(rest),
        _ => {
            eprintln!(
                "usage: bench-driver scale fielded | peered | fold | rich | launch | reopened | adopted | alone | batching | blind | driver | counter"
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
        Some("peered") => stores(args, &|dir| {
            verdict(peered::run(dir), "a placed field row broke its rule")
        }),
        Some("fold") => fold::run(&args[1..]),
        Some("rich") => stores(args, &|dir| {
            verdict(fielded::feeds(dir), "a feed gate is not held")
        }),
        Some("launch") => stores(args, &|dir| {
            verdict(
                launch::run(dir).map_err(storage::StorageError::Invariant),
                "a relaunched driver costs what the store holds",
            )
        }),
        Some("reopened") => stores(args, &|dir| {
            verdict(
                reopened::run(dir).map_err(storage::StorageError::Invariant),
                "a followed field's rows and the pages naming them",
            )
        }),
        Some("adopted") => stores(args, &|dir| {
            verdict(
                adopted::run(dir).map_err(storage::StorageError::Invariant),
                "a record's insert a page carries is held beside the device's",
            )
        }),
        Some("alone") => stores(args, &|dir| {
            verdict(
                alone::run(dir).map_err(storage::StorageError::Invariant),
                "a failed call's records cost more calls than its halvings bound",
            )
        }),
        Some("batching") => stores(args, &|dir| {
            verdict(
                batching::run(dir).map_err(storage::StorageError::Invariant),
                "a push's batch depends on turns that are not its lane's",
            )
        }),
        Some("blind") => stores(args, &|dir| {
            verdict(
                blind::run(dir).map_err(storage::StorageError::Invariant),
                "a write its answer does not carry is not kept until released",
            )
        }),
        Some("driver") => driver::run(args),
        Some("counter") => counter::run(&args[1..]),
        _ => {
            eprintln!(
                "usage: bench-driver scale fielded | peered | fold | rich | launch | reopened | adopted | alone | batching | blind | driver | counter"
            );
            ExitCode::FAILURE
        }
    }
}
