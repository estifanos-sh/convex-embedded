//! Every Rust bench and gate, never shipped. The library holds, built for the browser, the LSM
//! bench's C ABI (`wasm.rs`). The measures themselves are the binary's (`main.rs`).
//!
//! Architecture: `docs/content/architecture/crates/heap-and-bench.md`.

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
mod wasm;
