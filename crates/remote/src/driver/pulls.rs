//! docs/spec/sync/remote.yaml, Turn; docs/spec/sync/status.yaml, Scope

use super::{Answered, Driver, Link, Output};
use crate::{Paused, RemoteResult, RemoteTick, RemoteWork, store::Access::Partition};

/// docs/spec/sync/remote.yaml, Turn
#[derive(Default)]
pub(super) struct Pulls {
    calls: Vec<u64>,
    /// docs/spec/sync/remote.yaml, Turn
    last_observed_pending: Option<RemoteWork>,
}

impl Pulls {
    /// docs/spec/sync/remote.yaml, Turn
    pub(super) fn pulled(&mut self, call: u64) {
        self.calls.push(call);
        self.last_observed_pending = None;
    }

    pub(super) fn take(&mut self) -> Vec<u64> {
        std::mem::take(&mut self.calls)
    }

    /// docs/spec/sync/remote.yaml, Turn
    pub(super) fn answer(&mut self, pending: Option<&RemoteWork>, out: &mut Vec<Output>) {
        for call in self.take() {
            let answer = Ok(Answered::Tick(RemoteTick {
                pending: pending.cloned(),
                ..RemoteTick::default()
            }));
            out.push(Output::Answered { call, answer });
        }
    }

    /// docs/spec/sync/remote.yaml, Turn
    pub(super) fn observes(&mut self, tick: &RemoteTick) -> bool {
        let pending_changed = tick.pending.is_some() && tick.pending != self.last_observed_pending;
        if pending_changed {
            self.last_observed_pending.clone_from(&tick.pending);
        }
        pending_changed || tick.has_observable_progress()
    }
}

impl Driver {
    /// docs/spec/sync/status.yaml, Scope
    pub(super) fn pending_read(&mut self) -> RemoteResult<RemoteWork> {
        let (mutations, uploads) = self
            .session
            .store
            .step(Partition, |store| Ok(store.writes().owed()?))?;
        let lagging = self.pushes.lagging(&self.session, &self.reads.seats)?;
        Ok(RemoteWork {
            inflight: self.pushes.inflight(),
            mutations,
            scope: self.reads.owing(),
            settlements: lagging,
            uploads,
            paused: self.paused(),
        })
    }

    /// docs/spec/sync/status.yaml, Paused
    fn paused(&self) -> Option<Paused> {
        if matches!(self.session.link, Link::Token { .. }) || self.session.ops.asking() {
            Some(Paused::Token)
        } else if self.authenticating() {
            Some(Paused::Identity)
        } else {
            None
        }
    }
}
