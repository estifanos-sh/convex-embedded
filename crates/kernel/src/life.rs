//! A core's stalls, suspension, crashes and close.

use crate::handlers::Handlers;
#[cfg(feature = "bench")]
use crate::hosted::Hosted;
#[cfg(feature = "bench")]
use crate::journal::Journal;
#[cfg(feature = "bench")]
use crate::outbox::Outbox;
#[cfg(feature = "bench")]
use crate::replication::Replication;
#[cfg(feature = "bench")]
use crate::scope::Scope;
#[cfg(feature = "bench")]
use crate::watches::Watches;
use remote::{Cause, Wake};
#[cfg(feature = "bench")]
use std::collections::BTreeMap;
#[cfg(feature = "bench")]
use std::collections::VecDeque;
#[cfg(feature = "bench")]
use std::sync::Arc;
use storage::StorageError;
use value::Time;

#[cfg(feature = "bench")]
use super::Part;
#[cfg(feature = "bench")]
use super::fan;
use super::{ClientState, Core, Phase, scheduled};

impl Core {
    #[cfg(feature = "bench")]
    #[must_use]
    pub fn stall(&self) -> Option<String> {
        match &self.client {
            ClientState::Active(client) => Some(client.stall()),
            ClientState::Idle(_) => None,
        }
    }

    #[cfg(feature = "bench")]
    pub fn shed(&mut self, part: Part) {
        match part {
            Part::Answers => self.outbox.fan.shed_answers(),
            Part::Fan => self.outbox.fan = fan::Fan::default(),
            Part::Retained
            | Part::Edits
            | Part::Reads
            | Part::Readers
            | Part::Described
            | Part::Scope
            | Part::Hosts
            | Part::Watched => {
                self.watches.shed(part);
            }
            Part::Handlers => self.handlers = None,
            Part::Remote(part) => {
                if let ClientState::Active(client) = &mut self.client {
                    client.shed(part);
                }
            }
            Part::Client => self.client = ClientState::default(),
            Part::Rest => {
                self.outbox = Outbox::default();
                self.hosted = Hosted::default();
                self.replication = Replication::default();
                self.watches = Watches::new(Arc::clone(&self.store));
                self.scope = Scope::default();
                self.journal = Journal::default();
                self.posted = VecDeque::new();
                self.awaiting = BTreeMap::new();
                self.answers = Vec::new();
            }
        }
    }

    /// Fences the store, then lets its lease go at its process's suspension, the core handed
    /// nothing until [`Self::resume`] (docs/spec/storage/owner.yaml, Suspended).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn suspend(&self) -> Result<(), StorageError> {
        self.fence()?;
        self.store.suspend()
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
    #[cfg(feature = "bench")]
    pub fn crash(&self) {
        drop(self.store.panicked(&"the reopen gate ended the instance"));
    }

    /// Ends the store instance under the core as the engine's finding its bytes corrupt does.
    #[cfg(feature = "bench")]
    pub fn corrupted(&self) {
        self.store.corrupted();
    }

    /// Ends the store instance under the core as a failed durable sync does.
    #[cfg(feature = "bench")]
    pub fn unsynced(&self) {
        self.store.unsynced();
    }

    /// Ends the store instance as `corrupted` does once `commits` more mutations have committed.
    #[cfg(feature = "bench")]
    pub const fn corrupt_after(&mut self, commits: u32) {
        self.corrupting = Some(commits);
    }

    #[cfg(feature = "bench")]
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
        if self.phase == Phase::Closed {
            return Ok(());
        }
        self.phase = Phase::Closed;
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
