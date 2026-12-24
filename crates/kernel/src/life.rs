//! docs/spec/runtime/kernel.yaml, Freed

use crate::handlers::Handlers;
use remote::{Cause, Wake};
use storage::StorageError;
use value::{Mono, Time, Wall};

use super::{ClientState, Core, Phase, scheduled};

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
    pub fn suspend(&mut self) -> Result<(), StorageError> {
        self.edge()?;
        self.store.suspend()?;
        self.store.uncache();
        self.release_pages();
        Ok(())
    }

    /// docs/spec/runtime/kernel.yaml, Freed; docs/spec/storage/end.md, Reopen
    #[cfg(not(target_arch = "wasm32"))]
    pub fn resume(&mut self) -> Result<(), StorageError> {
        self.store.resume()?;
        self.notice();
        if let ClientState::Active(client) = &mut self.client {
            client.resumed();
        }
        Ok(())
    }

    /// docs/spec/queries/watches.yaml, Connected
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn connected(&self) -> bool {
        self.watches.online()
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

    /// docs/spec/storage/outbox.md, Rot
    #[cfg(feature = "counters")]
    pub fn rotted(&self) -> Result<bool, StorageError> {
        self.store.rotted()
    }

    /// docs/spec/storage/outbox.md, Live
    #[cfg(feature = "counters")]
    pub fn live(&self) -> Result<usize, StorageError> {
        self.store.live()
    }

    /// docs/spec/storage/outbox.md, Recovery
    #[cfg(feature = "counters")]
    pub fn unlaid(&self) -> Result<(), StorageError> {
        self.store.unlaid()
    }

    /// docs/spec/sync/sealer.yaml, Stood
    #[cfg(feature = "counters")]
    pub fn unpinned(&self) -> Result<(), StorageError> {
        self.store.unpinned()
    }

    /// docs/spec/sync/auth/partitions.yaml, Principal
    #[cfg(feature = "counters")]
    #[must_use]
    pub fn standing(&self) -> String {
        self.store.standing().key()
    }

    /// docs/spec/runtime/kernel.yaml, Freed
    #[cfg(feature = "counters")]
    pub fn unsynced(&self) {
        self.store.unsynced();
    }

    /// docs/spec/storage/end.md, Sync
    #[cfg(feature = "counters")]
    pub fn fail_sync(&self, fault: storage::outbox::Fault) {
        self.store.fail_sync(fault);
    }

    /// docs/spec/storage/outbox.md, Damaged
    #[cfg(feature = "counters")]
    pub fn rot(&self) -> Result<(), StorageError> {
        self.store.rot()
    }

    /// docs/spec/storage/end.md, Sync
    #[cfg(feature = "counters")]
    pub fn fault(&self) -> storage::outbox::Fault {
        self.store.fault()
    }

    /// docs/spec/runtime/kernel.yaml, Freed
    #[cfg(feature = "counters")]
    pub const fn corrupt_after(&mut self, commits: u32) {
        self.corrupting = Some(commits);
    }

    /// docs/spec/storage/end.md, Watches
    #[cfg(feature = "counters")]
    pub const fn reend(&mut self, end: crate::Reend) {
        self.reending = Some(end);
    }

    /// docs/spec/storage/end.md, Watches
    #[cfg(feature = "counters")]
    pub(super) fn reended(&mut self) {
        match self.reending {
            Some(crate::Reend::Corrupt) => {
                self.reending = None;
                self.store.corrupted();
            }
            Some(crate::Reend::Failed) => {
                self.reending = Some(crate::Reend::Unopened);
                self.store.unsynced();
            }
            Some(crate::Reend::Unopened) | None => {}
        }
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
        if !matches!(self.phase, Phase::Closed(_)) {
            self.closes();
        }
        self.client = ClientState::default();
        self.refuse_calls(now);
        self.send_hosted(now);
        self.fence();
        while matches!(self.phase, Phase::Fenced(_)) {
            self.advance(now);
        }
        match self.store.close() {
            Err(StorageError::Ended) => Ok(()),
            closed => closed,
        }
    }

    /// docs/spec/runtime/kernel.yaml, Woken
    pub(super) fn wake(&mut self, now: Time) -> Option<Wake> {
        let scheduled = [
            self.schedule.wake(now, &self.store, &mut self.broken),
            self.handlers.as_ref().and_then(Handlers::wake),
        ]
        .into_iter()
        .flatten()
        .reduce(Wall::min)
        .map(|at| at.on(now))
        .into_iter()
        .chain(self.peers.wake())
        .reduce(Mono::min)
        .map(scheduled);
        let replication = match &self.client {
            ClientState::Active(client) => client.wake(),
            ClientState::Idle(_) => self.resumes().map(|at| Wake {
                at,
                cause: Cause::Reconnect,
            }),
        };
        Wake::min(scheduled, replication)
    }
}
