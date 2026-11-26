//! The browser benches' module, never shipped: the LSM bench's C ABI (`wasm.rs`), built for
//! `wasm32-unknown-unknown` by `node tools/build.ts bench`.
//!
//! Architecture: `docs/content/architecture/crates/heap-and-bench.md`.

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
mod wasm;
