//! Every Rust bench and gate, one binary: `bench <measure> [arguments]`, driven by
//! `packages/embedded/bench/run.ts` and the scripts. Never shipped.
//!
//! - `scale`: the quadratics gates and cost laws at `n` and `10n` (`scale.rs`);
//! - `merge`: the merge trace race and the engine parity the TypeScript port is held to
//!   (`merge.rs`);
//! - `memory`: what a device holds resident and peaks at (`memory.rs`);
//! - `gate <pack>`: the compatibility gate's engine runner (`gate.rs`, the `runtime` feature);
//! - `derive`: the contract derivations `scripts/generate.ts` digests (`derive.rs`);
//! - `migrate`: the core's schema migration, its refusal, cut, cost and resumption (`migrate.rs`).
#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a harness: its output is its report"
)]

mod derive;
#[cfg(not(target_arch = "wasm32"))]
mod fixture;
#[cfg(all(feature = "floor", target_os = "macos"))]
mod floor;
#[cfg(all(feature = "runtime", not(target_arch = "wasm32")))]
mod gate;
#[cfg(not(target_arch = "wasm32"))]
mod memory;
mod merge;
#[cfg(all(feature = "floor", not(target_arch = "wasm32")))]
mod migrate;
#[cfg(all(feature = "runtime", not(target_arch = "wasm32")))]
mod modules;
mod scale;

#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;
use std::process::ExitCode;

#[global_allocator]
static HEAP: heap::Heap = heap::Heap::new();

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.split_first() {
        Some((measure, rest)) if measure == "scale" => scale::run(rest),
        Some((measure, rest)) if measure == "merge" => merge::run(rest),
        #[cfg(not(target_arch = "wasm32"))]
        Some((measure, rest)) if measure == "memory" => memory::run(&rest.first().map_or_else(
            || std::env::temp_dir().join("device-harness"),
            PathBuf::from,
        )),
        Some((measure, rest)) if measure == "derive" => derive::run(rest),
        #[cfg(all(feature = "floor", target_os = "macos"))]
        Some((measure, rest)) if measure == "floor" => floor::run(rest),
        #[cfg(all(feature = "floor", not(target_arch = "wasm32")))]
        Some((measure, rest)) if measure == "migrate" => migrate::run(rest),
        #[cfg(all(feature = "runtime", not(target_arch = "wasm32")))]
        Some((measure, rest)) if measure == "gate" && !rest.is_empty() => {
            gate::serve(std::path::Path::new(&rest[0]));
            ExitCode::SUCCESS
        }
        #[cfg(all(feature = "runtime", not(target_arch = "wasm32")))]
        Some((measure, rest)) if measure == "modules" => modules::run(rest),
        _ => {
            eprintln!("usage: bench scale | merge | memory [dir] | derive | gate <pack> | modules <js> <icu>");
            ExitCode::FAILURE
        }
    }
}
