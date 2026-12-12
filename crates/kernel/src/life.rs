//! docs/spec/runtime/kernel.yaml, Freed

use crate::handlers::Handlers;
use remote::{Cause, Wake};
use storage::StorageError;
use value::Time;

use super::{ClientState, Core, Phase, Stop, scheduled};

impl Core {
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn stall(&self) -> Option<String> {
        match &self.client {
            ClientState::Active(client) => Some(client.stall()),
            ClientState::Idle(_) => None,
        }
    }

    /// docs/spec/runtime/kernel.yaml, Freed; docs/spec/storage/owner.yaml, Suspended
    #[cfg(not(target_arch = "wasm32"))]
    pub fn suspend(&self) -> Result<(), StorageError> {
        self.edge()?;
        self.store.suspend()?;
        self.store.maintenance().uncache();
        self.release_pages();
        Ok(())
    }

    /// docs/spec/runtime/kernel.yaml, Freed; docs/spec/storage/end.md, Reopen
    #[cfg(not(target_arch = "wasm32"))]
    pub fn resume(&mut self) -> Result<(), StorageError> {
        self.store.resume()?;
        self.notice();
        Ok(())
    }

    /// docs/spec/runtime/kernel.yaml, Freed
    #[cfg(feature = "counters")]
    pub fn crash(&self) {
        drop(self.store.panicked(&"the reopen gate ended the instance"));
    }

    /// docs/spec/runtime/kernel.yaml, Freed
    #[cfg(feature = "counters")]
    pub fn corrupted(&self) {
        self.store.corrupted();
    }

    /// docs/spec/runtime/kernel.yaml, Freed
    #[cfg(feature = "counters")]
    pub fn unsynced(&self) {
        self.store.unsynced();
    }

    /// docs/spec/runtime/kernel.yaml, Freed
    #[cfg(feature = "counters")]
    pub const fn corrupt_after(&mut self, commits: u32) {
        self.corrupting = Some(commits);
    }

    /// docs/spec/storage/end.md, Unwind
    #[cfg(feature = "counters")]
    pub const fn panic_next(&mut self) {
        self.panics = true;
    }

    /// docs/spec/storage/end.md, Unwind
    #[cfg(feature = "counters")]
    pub(super) fn panicked(&mut self) {
        assert!(
            !std::mem::take(&mut self.panics),
            "the bench's panic outside a store job"
        );
    }

    #[cfg(feature = "counters")]
    pub(super) fn committed(&mut self) {
        if let Some(left) = &mut self.corrupting {
            *left = left.saturating_sub(1);
            if *left == 0 {
                self.corrupting = None;
                self.store.corrupted();
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Freed
    pub fn close(&mut self, now: Time) -> Result<(), StorageError> {
        self.store.clock().write(now);
        self.client = ClientState::default();
        self.calls.clear();
        let stop = match self.phase {
            // docs/spec/runtime/kernel.yaml, Freed
            Phase::Closed(_) => {
                return match self.store.close() {
                    Err(StorageError::Ended) => Ok(()),
                    closed => closed,
                };
            }
            Phase::Open => Stop::Close { ended: false },
            Phase::Halted(stop) | Phase::Fenced(stop) => stop.closed(),
        };
        self.phase = Phase::Closed(stop);
        self.urls.sweep();
        self.store.close()
    }

    /// docs/spec/runtime/kernel.yaml, Woken
    pub(super) fn wake(&mut self, now: Time) -> Result<Option<Wake>, StorageError> {
        let scheduled = [
            self.schedule.wake(now, &self.store)?,
            self.handlers.as_ref().and_then(Handlers::wake),
        ]
        .into_iter()
        .flatten()
        .min_by(f64::total_cmp)
        .map(|at| scheduled(now, at));
        let replication = match &self.client {
            ClientState::Active(client) => client.wake(),
            ClientState::Idle(_) => self.resumes().map(|at| Wake {
                at,
                cause: Cause::Reconnect,
            }),
        };
        Ok(Wake::min(scheduled, replication))
    }
}
