//! Every Rust bench and gate, one binary: `bench <measure> [arguments]`, driven by
//! `packages/embedded/bench/run.ts` and `tools/`. Never shipped.
//!
//! - `scale`: the quadratics gates and cost laws at `n` and `10n` (`scale.rs`);
//! - `merge`: the merge trace race and the engine parity the TypeScript port is held to
//!   (`merge.rs`);
//! - `gate <pack> <icu>`: the compatibility gate's engine runner (`gate.rs`, the `runtime` feature);
//! - `derive`: the contract derivations `tools/generate.ts` digests (`derive.rs`);
//! - `endpoint peer|target|relay`: the stock iroh and `iroh-relay` processes the `nearby` check runs
//!   (`endpoint.rs`, the `endpoint` feature);
//! - `book lay|members`: the address book the `nearby` check's devices open (`book.rs`, the `endpoint`
//!   feature).
#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a harness: its output is its report"
)]
#![cfg_attr(
    not(target_arch = "wasm32"),
    expect(
        clippy::unused_result_ok,
        reason = "a harness: its scratch directories and report writes are best effort"
    )
)]

#[cfg(all(feature = "endpoint", not(target_arch = "wasm32")))]
mod book;
mod derive;
#[cfg(all(feature = "endpoint", not(target_arch = "wasm32")))]
mod endpoint;
#[cfg(not(target_arch = "wasm32"))]
mod fixture;
#[cfg(all(feature = "runtime", not(target_arch = "wasm32")))]
mod gate;
mod merge;
#[cfg(not(target_arch = "wasm32"))]
mod nested;
mod scale;

/// The store key every store the bench opens is sealed under (docs/spec/storage/cipher.md, Key),
/// but the slot race's, which opens copies under keys of their own.
const KEY: [u8; 32] = [5; 32];

use std::process::ExitCode;

#[global_allocator]
static HEAP: heap::Heap = heap::Heap::new();

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.split_first() {
        Some((measure, rest)) if measure == "scale" => scale::run(rest),
        Some((measure, rest)) if measure == "merge" => merge::run(rest),
        Some((measure, rest)) if measure == "derive" => derive::run(rest),
        #[cfg(all(feature = "endpoint", not(target_arch = "wasm32")))]
        Some((measure, rest)) if measure == "endpoint" => endpoint::run(rest),
        #[cfg(all(feature = "endpoint", not(target_arch = "wasm32")))]
        Some((measure, rest)) if measure == "book" => book::run(rest),
        #[cfg(all(feature = "runtime", not(target_arch = "wasm32")))]
        Some((measure, [pack, icu])) if measure == "gate" => {
            gate::serve(std::path::Path::new(pack), icu);
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!(
                "usage: bench scale | merge | derive | gate <pack> <icu> | endpoint peer | target | relay | book lay | members"
            );
            ExitCode::FAILURE
        }
    }
}
