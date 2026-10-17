//! A log-structured key-value engine.
//!
//! A commit appends one checksummed frame to the log; a durable commit or `flush` syncs it.
//! Maintenance folds the memtable, in bounded steps, into a new immutable sorted segment (and,
//! past a fan-in, merges segments), orders it before a manifest naming it and a fresh log, orders
//! that, and only then deletes what the old manifest named. Recovery reads the newest valid
//! manifest slot and replays the checksum-valid prefix of its log. Reads pin a version and take
//! no lock.

#![feature(vec_push_within_capacity)]
// A failure crosses the binding as the crate's typed error; a panic crosses as nothing.
#![deny(clippy::unwrap_used, clippy::expect_used)]

mod cache;
mod checksum;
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
#[cfg(target_arch = "wasm32")]
mod wasm;

pub use checksum::of as checksum;
pub use engine::{Admit, Batch, Engine, Options, Order, Row, Step, Transaction, STEP};
pub use error::Error;
#[cfg(not(target_arch = "wasm32"))]
pub use fs::FsIo;
pub use io::{File, Io};
pub use maintenance::{Load, Maintenance, Next, Phase, Pressure, Wake};
pub use memory::MemoryIo;
pub use pool::PoolIo;
