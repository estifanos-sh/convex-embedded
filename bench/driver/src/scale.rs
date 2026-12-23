//! The replication driver's gates, each counted at `n` and `10n` and printed as the `gate` lines
//! `packages/embedded/bench/run.ts --race scale` reads: the driver's sessions, scopes and owners
//! (`driver.rs`), the sync edge's crossings (`edge.rs`), the counter's limit (`counter.rs`), the directory read's refusals (`directory.rs`), a field's tail reads (`tails.rs`), a held page's halves (`halves.rs`), the asks a write carries (`asked.rs`), what turns whose store reads fail tell (`told.rs`) and
//! the Convex limits a record's reads and inserts meet (`read.rs`, `written.rs`).

pub mod asked;
#[cfg(not(target_arch = "wasm32"))]
pub mod counter;
pub mod directory;
pub mod driver;
#[cfg(not(target_arch = "wasm32"))]
pub mod edge;
#[cfg(not(target_arch = "wasm32"))]
pub mod halves;
pub mod later;
#[cfg(not(target_arch = "wasm32"))]
pub mod mapped;
pub mod names;
#[cfg(not(target_arch = "wasm32"))]
pub mod read;
#[cfg(not(target_arch = "wasm32"))]
pub mod tails;
pub mod told;
#[cfg(not(target_arch = "wasm32"))]
pub mod written;

pub use bench_store::scale::store;
pub use bench_trace::{flat, gate, linear, none, one};
