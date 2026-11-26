//! The store domain's gates, each counted at `n` and `10n` and printed as the `gate` lines
//! `packages/embedded/bench/run.ts --race scale` reads: the device store's paths (`store.rs`), the
//! store sealed at rest (`cipher.rs`), the outbox (`outbox.rs`), the LSM (`lsm.rs`), search
//! (`search.rs`), the index order against Convex's (`order.rs`), the carried snapshots' block
//! (`block.rs`) and sealing's acts (`seal.rs`).

#[cfg(not(target_arch = "wasm32"))]
pub mod block;
#[cfg(not(target_arch = "wasm32"))]
pub mod cipher;
#[cfg(not(target_arch = "wasm32"))]
pub mod corrupt;
#[cfg(not(target_arch = "wasm32"))]
pub mod lsm;
#[cfg(not(target_arch = "wasm32"))]
pub mod order;
#[cfg(not(target_arch = "wasm32"))]
pub mod outbox;
#[cfg(not(target_arch = "wasm32"))]
pub mod refs;
#[cfg(not(target_arch = "wasm32"))]
pub mod seal;
#[cfg(not(target_arch = "wasm32"))]
pub mod search;
#[cfg(not(target_arch = "wasm32"))]
pub mod store;

pub use bench_trace::{flat, gate, linear, none, one};
