//! Every Rust bench and gate, one binary: `bench <measure> [arguments]`, driven by
//! `packages/embedded/bench/run.ts` and `tools/`. Never shipped.
//!
//! - `scale`: the quadratics gates and cost laws at `n` and `10n` (`scale.rs`);
//! - `merge`: the merge trace race and the engine parity the TypeScript port is held to
//!   (`merge.rs`);
//! - `memory`: what a device holds resident and peaks at (`memory.rs`);
//! - `gate <pack> <icu>`: the compatibility gate's engine runner (`gate.rs`, the `runtime` feature);
//! - `derive`: the contract derivations `tools/generate.ts` digests (`derive.rs`);
//! - `endpoint gate`: the vendored iroh endpoint against stock iroh and `iroh-relay`
//!   (`endpoint.rs`, the `endpoint` feature);
//! - `book gate`: what one DNS-SD report costs the address book (`book.rs`, the `endpoint`
//!   feature);
//! - `mdns probe`: the Linux endpoint's Multicast DNS responder on hostile packets (`mdns.rs`, the
//!   `endpoint` feature).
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
#[cfg(all(feature = "endpoint", not(target_arch = "wasm32")))]
mod mdns;
#[cfg(not(target_arch = "wasm32"))]
mod memory;
mod merge;
#[cfg(not(target_arch = "wasm32"))]
mod nested;
mod scale;

/// The store key every store the bench opens is sealed under (docs/spec/storage/cipher.md, Key),
/// but the slot race's, which opens copies under keys of their own.
const KEY: [u8; 32] = [5; 32];

#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;
use std::process::ExitCode;

#[cfg_attr(
    not(all(feature = "device", not(target_arch = "wasm32"))),
    global_allocator
)]
static HEAP: heap::Heap = heap::Heap::new();

#[cfg(all(feature = "device", not(target_arch = "wasm32")))]
#[global_allocator]
static TRACED: scale::floor::Traced = scale::floor::Traced(&HEAP);

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.split_first() {
        Some((measure, rest)) if measure == "scale" => scale::run(rest),
        Some((measure, rest)) if measure == "merge" => merge::run(rest),
        #[cfg(all(feature = "device", not(target_arch = "wasm32")))]
        Some((measure, rest)) if measure == "core" => scale::floor::run(rest),
        #[cfg(not(target_arch = "wasm32"))]
        Some((measure, rest)) if measure == "memory" => memory::run(&rest.first().map_or_else(
            || std::env::temp_dir().join("device-harness"),
            PathBuf::from,
        )),
        Some((measure, rest)) if measure == "derive" => derive::run(rest),
        #[cfg(all(feature = "endpoint", not(target_arch = "wasm32")))]
        Some((measure, rest)) if measure == "endpoint" => endpoint::run(rest),
        #[cfg(all(feature = "endpoint", not(target_arch = "wasm32")))]
        Some((measure, rest)) if measure == "book" => book::run(rest),
        #[cfg(all(feature = "endpoint", not(target_arch = "wasm32")))]
        Some((measure, rest)) if measure == "mdns" => mdns::run(rest),
        #[cfg(all(feature = "runtime", not(target_arch = "wasm32")))]
        Some((measure, [pack, icu])) if measure == "gate" => {
            gate::serve(std::path::Path::new(pack), icu);
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!(
                "usage: bench scale | merge | memory [dir] | derive | gate <pack> <icu> | core <pack> [dir] | endpoint gate [rounds] | book gate | mdns probe"
            );
            ExitCode::FAILURE
        }
    }
}
