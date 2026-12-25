//! The store domain's gates, each printed as the `gate` lines
//! `packages/embedded/bench/run.ts --race gates` reads: the device store's paths (`store.rs`), the
//! store sealed at rest (`cipher.rs`), the outbox (`outbox.rs`), the LSM (`lsm.rs`),
//! the index order against Convex's, and sealing's acts (`seal.rs`).

#[cfg(not(target_arch = "wasm32"))]
pub mod archived;
#[cfg(not(target_arch = "wasm32"))]
pub mod cipher;
#[cfg(not(target_arch = "wasm32"))]
pub mod corrupt;
#[cfg(not(target_arch = "wasm32"))]
pub mod counted;
#[cfg(not(target_arch = "wasm32"))]
pub mod dropped;
#[cfg(not(target_arch = "wasm32"))]
pub mod late;
#[cfg(not(target_arch = "wasm32"))]
pub mod lsm;
#[cfg(not(target_arch = "wasm32"))]
pub mod order;
#[cfg(not(target_arch = "wasm32"))]
pub mod outbox;
#[cfg(not(target_arch = "wasm32"))]
pub mod seal;
#[cfg(not(target_arch = "wasm32"))]
pub mod store;
#[cfg(not(target_arch = "wasm32"))]
pub mod withdrawn;

pub use bench_trace::{flat, gate, linear, none, one};
