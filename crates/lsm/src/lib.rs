//! docs/spec/storage/lsm.yaml, Engine

// docs/spec/storage/lsm.yaml, Failures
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
mod notes;
mod pages;
mod pool;
mod range;
mod ranged;
mod segment;
mod sorted;
#[cfg(feature = "counters")]
mod spool;
mod staged;
mod treap;
mod version;

pub use block::{Packer, unpack};
pub use checksum::Accumulator;
pub use checksum::of as checksum;
#[cfg(feature = "counters")]
pub use cipher::bench as bench_key;
pub use cipher::{Cipher, Data, Key, Kind, NONCE, Stream, TAG};
pub use engine::{
    Admit, Batch, Counters, Engine, Options, Order, Point, Row, STEP, Step, Transaction, Visit,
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
pub use staged::Staged;
#[cfg(feature = "counters")]
pub const FOOTER: usize = segment::FOOTER;
pub use staged::{Savepoint, keep};
pub use version::Scratch;
