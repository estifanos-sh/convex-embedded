//! What one engine job occupies the store's thread with, counted rather than timed: the bytes it
//! reads and writes, the syncs it waits on, and the blocks it decodes.

use std::sync::Arc;

use lsm::{Engine, MemoryIo};

/// Work units one sync stands for: on OPFS a sync waits on the device, as writing a block of
/// this size does.
pub(crate) const SYNC: u64 = 4 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Occupancy {
    pub(crate) read: u64,
    pub(crate) written: u64,
    pub(crate) syncs: u64,
    pub(crate) decoded: u64,
}

impl Occupancy {
    /// The job's cost in work units: every byte moved, and each sync at its weight.
    pub(crate) fn units(&self) -> u64 {
        self.read + self.written + SYNC * self.syncs
    }

    fn since(self, before: Self) -> Self {
        Self {
            read: self.read - before.read,
            written: self.written - before.written,
            syncs: self.syncs - before.syncs,
            decoded: self.decoded - before.decoded,
        }
    }
}

/// The counters of one engine's files and cache.
pub(crate) struct Meter {
    pub(crate) io: Arc<MemoryIo>,
}

impl Meter {
    pub(crate) fn new(io: Arc<MemoryIo>) -> Self {
        Self { io }
    }

    fn reading(&self, engine: &Engine) -> Occupancy {
        Occupancy {
            read: self.io.read() as u64,
            written: self.io.written() as u64,
            syncs: self.io.synced() as u64,
            decoded: engine.decoded() as u64,
        }
    }

    /// Runs `job` on `engine` and answers what it occupied.
    pub(crate) fn job<T>(&self, engine: &Engine, job: impl FnOnce() -> T) -> (Occupancy, T) {
        let before = self.reading(engine);
        let out = job();
        (self.reading(engine).since(before), out)
    }

    /// Bytes the engine's logs hold: what an open replays.
    pub(crate) fn logged(&self) -> u64 {
        self.files(".log.")
            .iter()
            .map(|name| {
                lsm::Io::open(self.io.as_ref(), name)
                    .and_then(|file| file.size())
                    .expect("log size")
            })
            .sum()
    }

    /// The engine's files whose names hold `kind`.
    pub(crate) fn files(&self, kind: &str) -> Vec<String> {
        self.io
            .names()
            .into_iter()
            .filter(|name| name.contains(kind))
            .collect()
    }
}
