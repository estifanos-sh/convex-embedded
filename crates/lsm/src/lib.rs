//! A log-structured key-value engine, the store's.
//!
//! Every unit it writes is sealed with AES-256-GCM under the store's key (`cipher`). A commit
//! appends one sealed frame to the log; a durable commit or `flush` syncs it.
//! Maintenance folds the frozen memtable, in bounded steps, into a new immutable sorted segment
//! (and merges segments until each weighs more than twice all newer ones together), orders it
//! before a manifest naming it and a fresh log, orders that, and only then deletes what the old
//! manifest named. Recovery reads the newest valid manifest slot, replays the frozen log and then
//! the prefix of the live one whose frames open. Reads pin a version and take neither the state lock
//! nor the work lock.
//!
//! Architecture: `docs/content/architecture/crates/lsm.md`.

// A failure crosses the binding as the crate's typed error; a panic crosses as nothing.
#![deny(clippy::unwrap_used, clippy::expect_used)]

mod block;
mod cache;
mod checksum;
mod cipher;
#[cfg(feature = "counters")]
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
mod sorted;
#[cfg(feature = "counters")]
mod spool;
mod staged;
mod version;

pub use block::{Packer, unpack};
pub use checksum::Accumulator;
pub use checksum::of as checksum;
#[cfg(feature = "counters")]
pub use cipher::bench as bench_key;
pub use cipher::{Cipher, Data, Key, Kind, NONCE, Stream, TAG};
pub use engine::{
    Admit, Batch, Counters, Engine, Options, Order, Row, STEP, Step, Transaction, Visit,
};
#[cfg(feature = "counters")]
pub use engine::{Probe, Sorts, probe};
pub use error::Error;
#[cfg(not(target_arch = "wasm32"))]
pub use fs::FsIo;
pub use io::{File, Io};
pub use log::Journal;
pub use maintenance::{Load, Maintenance, Next, Phase, Pressure, Wake};
pub use memory::MemoryIo;
pub use pool::PoolIo;
#[cfg(feature = "counters")]
pub const FOOTER: usize = segment::FOOTER;
pub use staged::{Savepoint, keep};
pub use version::Scratch;
