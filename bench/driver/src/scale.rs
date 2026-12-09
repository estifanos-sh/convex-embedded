//! The replication driver's gates, each counted at `n` and `10n` and printed as the `gate` lines
//! `packages/embedded/bench/run.ts --race scale` reads: the driver's sessions, scopes and owners
//! (`driver.rs`) and the turns, pages and pushes beside it, a field's cost under what the device
//! holds (`fielded.rs`, `exited.rs`, `fold.rs`, `peered.rs`), the counter's limit (`counter.rs`), and
//! a held list of ids written after its inserts settled (`listed.rs`).

#[cfg(not(target_arch = "wasm32"))]
pub mod adopted;
#[cfg(not(target_arch = "wasm32"))]
pub mod alone;
#[cfg(not(target_arch = "wasm32"))]
pub mod batches;
#[cfg(not(target_arch = "wasm32"))]
pub mod behind;
#[cfg(not(target_arch = "wasm32"))]
pub mod blind;
#[cfg(not(target_arch = "wasm32"))]
pub mod cleared;
#[cfg(not(target_arch = "wasm32"))]
pub mod commits;
#[cfg(not(target_arch = "wasm32"))]
pub mod counter;
#[cfg(not(target_arch = "wasm32"))]
pub mod created;
#[cfg(not(target_arch = "wasm32"))]
pub mod driver;
#[cfg(not(target_arch = "wasm32"))]
pub mod edge;
#[cfg(not(target_arch = "wasm32"))]
pub mod exited;
#[cfg(not(target_arch = "wasm32"))]
pub mod fielded;
#[cfg(not(target_arch = "wasm32"))]
pub mod fold;
#[cfg(not(target_arch = "wasm32"))]
pub mod lacked;
#[cfg(not(target_arch = "wasm32"))]
pub mod lagged;
#[cfg(not(target_arch = "wasm32"))]
pub mod late;
#[cfg(not(target_arch = "wasm32"))]
pub mod launch;
#[cfg(not(target_arch = "wasm32"))]
pub mod listed;
#[cfg(not(target_arch = "wasm32"))]
pub mod peered;
#[cfg(not(target_arch = "wasm32"))]
pub mod printed;
#[cfg(not(target_arch = "wasm32"))]
pub mod read;
#[cfg(not(target_arch = "wasm32"))]
pub mod refusal;
#[cfg(not(target_arch = "wasm32"))]
pub mod rekeyed;
#[cfg(not(target_arch = "wasm32"))]
pub mod remoteloss;
#[cfg(not(target_arch = "wasm32"))]
pub mod reopened;
#[cfg(not(target_arch = "wasm32"))]
pub mod rewatch;
#[cfg(not(target_arch = "wasm32"))]
pub mod roomed;
#[cfg(not(target_arch = "wasm32"))]
pub mod stood;
#[cfg(not(target_arch = "wasm32"))]
pub mod stranded;
#[cfg(not(target_arch = "wasm32"))]
pub mod switched;
#[cfg(not(target_arch = "wasm32"))]
pub mod turns;
#[cfg(not(target_arch = "wasm32"))]
pub mod waited;
#[cfg(not(target_arch = "wasm32"))]
pub mod written;

pub use bench_store::scale::{refs, store};
pub use bench_trace::{flat, gate, linear, none, one};
