//! Every Rust bench and gate, one binary: `bench <measure> [arguments]`, driven by
//! `packages/embedded/bench/run.ts` and `tools/`. Never shipped.
//!
//! - `scale`: the quadratics gates and cost laws at `n` and `10n` (`scale.rs`);
//! - `merge`: the merge trace race and the engine parity the TypeScript port is held to
//!   (`merge.rs`);
//! - `memory`: what a device holds resident and peaks at (`memory.rs`);
//! - `gate <pack> <icu>`: the compatibility gate's engine runner (`gate.rs`, the `runtime` feature);
//! - `derive`: the contract derivations `tools/generate.ts` digests (`derive.rs`);
//! - `sign`: what verifying a pack's manifest costs and the refusals a changed one meets
//!   (`sign.rs`, the `sign` feature).
#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a harness: its output is its report"
)]

mod derive;
#[cfg(not(target_arch = "wasm32"))]
mod fixture;
#[cfg(all(feature = "runtime", not(target_arch = "wasm32")))]
mod gate;
#[cfg(not(target_arch = "wasm32"))]
mod memory;
mod merge;
mod scale;
#[cfg(all(feature = "sign", not(target_arch = "wasm32")))]
mod sign;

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
        #[cfg(all(feature = "sign", not(target_arch = "wasm32")))]
        Some((measure, [])) if measure == "sign" => sign::run(),
        #[cfg(all(feature = "runtime", not(target_arch = "wasm32")))]
        Some((measure, [pack, icu])) if measure == "gate" => {
            gate::serve(std::path::Path::new(pack), icu);
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!(
                "usage: bench scale | merge | memory [dir] | derive | gate <pack> <icu> | sign"
            );
            ExitCode::FAILURE
        }
    }
}
