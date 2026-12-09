//! A core's stalls, suspension, crashes and close.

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

    /// Fences the store, then lets its lease go at its process's suspension, the core handed
    /// nothing until [`Self::resume`] (docs/spec/storage/owner.yaml, Suspended).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn suspend(&self) -> Result<(), StorageError> {
        self.edge()?;
        self.store.suspend()?;
        self.store.maintenance().uncache();
        self.release_pages();
        Ok(())
    }

    /// Takes the store's lease again, waiting for any holder. When another open took it
    /// meanwhile, the instance ends here and the core reopens the path, carrying what it was asked
    /// (docs/spec/storage/end.md, Reopen).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn resume(&mut self) -> Result<(), StorageError> {
        self.store.resume()?;
        self.notice();
        Ok(())
    }

    /// Ends the store instance under the core as a panicking store job does, which the reopen
    /// gates drive the core's reopen with.
    #[cfg(feature = "counters")]
    pub fn crash(&self) {
        drop(self.store.panicked(&"the reopen gate ended the instance"));
    }

    /// Ends the store instance under the core as the engine's finding its bytes corrupt does.
    #[cfg(feature = "counters")]
    pub fn corrupted(&self) {
        self.store.corrupted();
    }

    /// Ends the store instance under the core as a failed durable sync does.
    #[cfg(feature = "counters")]
    pub fn unsynced(&self) {
        self.store.unsynced();
    }

    /// Ends the store instance as `corrupted` does once `commits` more mutations have committed.
    #[cfg(feature = "counters")]
    pub const fn corrupt_after(&mut self, commits: u32) {
        self.corrupting = Some(commits);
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

    /// Frees a core whose host asked no `Close`, or never saw it answered: the client ends with
    /// it, its effects never performed, and the store closes here to its end, in the units a
    /// `Close` takes. A core whose `Close` was answered is already closed.
    pub fn close(&mut self, now: Time) -> Result<(), StorageError> {
        self.store.clock().write(now);
        self.client = ClientState::default();
        self.calls.clear();
        let stop = match self.phase {
            // A close whose unit failed short of its end left the store fenced: it goes on here.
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

    /// The earliest instant the core must be woken at: a scheduled job's run time, a finished job's
    /// expiry, an action's own time,
    /// the replication client's clocks, or the reconnect backoff a wanted start waits for. A wall
    /// instant is read against `now`'s monotonic one, and the host re-arms at every idle turn, so
    /// a wall-clock step is corrected at the next.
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
