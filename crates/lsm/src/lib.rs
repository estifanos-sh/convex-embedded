//! A log-structured key-value engine.
//!
//! A commit appends one checksummed frame to the log; a durable commit or `flush` syncs it.
//! Maintenance folds the memtable, in bounded steps, into a new immutable sorted segment (and,
//! past a fan-in, merges segments), syncs it, publishes a manifest naming it and a fresh log,
//! syncs that, and only then deletes what the old manifest named. Recovery reads the newest valid manifest slot and replays
//! the checksum-valid prefix of its log.

#![feature(optimize_attribute, vec_push_within_capacity)]
// A failure crosses the binding as the crate's typed error; a panic crosses as nothing.
#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]

mod cache;
mod checksum;
mod codec;
mod engine;
mod error;
mod filter;
mod frame;
#[cfg(not(target_arch = "wasm32"))]
mod fs;
mod io;
mod log;
mod maintenance;
mod manifest;
mod memory;
mod merge;
mod pages;
mod pool;
mod range;
mod segment;
#[cfg(target_arch = "wasm32")]
mod wasm;

pub use engine::{Batch, Engine, Options, Order, Row, Step, Transaction};
#[cfg(feature = "testkit")]
pub use engine::{Memory, Stored};
pub use error::Error;
#[cfg(not(target_arch = "wasm32"))]
pub use fs::FsIo;
pub use io::{File, Io};
pub use maintenance::{Load, Maintenance, Next, Phase, Pressure, Wake};
pub use memory::{Cut, MemoryIo};
pub use pool::PoolIo;
