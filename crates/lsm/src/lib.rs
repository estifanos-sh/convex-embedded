//! A log-structured key-value engine, the store's.
//!
//! A commit appends one checksummed frame to the log; a durable commit or `flush` syncs it.
//! Maintenance folds the frozen memtable, in bounded steps, into a new immutable sorted segment
//! (and merges segments until each weighs more than twice all newer ones together), orders it
//! before a manifest naming it and a fresh log, orders that, and only then deletes what the old
//! manifest named. Recovery reads the newest valid manifest slot, replays the frozen log and then
//! the checksum-valid prefix of the live one. Reads pin a version and take neither the state lock
//! nor the work lock.
//!
//! Architecture: `docs/content/architecture/crates/lsm.md`.

#![feature(vec_push_within_capacity)]
// A failure crosses the binding as the crate's typed error; a panic crosses as nothing.
#![deny(clippy::unwrap_used, clippy::expect_used)]

mod block;
mod cache;
mod checksum;
#[cfg(feature = "bench")]
pub mod counted;
mod engine;
mod error;
mod filter;
mod frame;
#[cfg(not(target_arch = "wasm32"))]
mod fs;
mod index;
mod io;
mod log;
mod maintenance;
mod manifest;
mod memory;
mod memtable;
mod merge;
mod pages;
mod pool;
mod range;
mod ranged;
mod segment;
mod version;

pub use checksum::of as checksum;
pub use checksum::Running;
pub use engine::{
    Admit, Batch, Counters, Engine, Options, Order, Row, Step, Transaction, Visit, STEP,
};
pub use error::Error;
#[cfg(not(target_arch = "wasm32"))]
pub use fs::FsIo;
pub use io::{File, Io};
pub use maintenance::{Load, Maintenance, Next, Phase, Pressure, Wake};
pub use memory::MemoryIo;
pub use pool::PoolIo;
