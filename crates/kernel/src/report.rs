//! docs/spec/runtime/kernel.yaml, Reported; docs/spec/sync/peers.yaml, Observed; docs/spec/sync/keys.yaml, Observed

use binding::{CoreEffect, KeysReport, PeersHead, PeersReport};
use storage::StorageError;

use crate::outbox::Outbox;
use crate::peers::Peers;
use crate::sealer::Sealer;

/// docs/spec/runtime/kernel.yaml, Reported, Boxed
#[derive(Default)]
enum Observed<T> {
    #[default]
    Off,
    On(Option<Box<T>>),
}

impl<T: PartialEq> Observed<T> {
    fn set(&mut self, on: bool) {
        match (on, &*self) {
            (false, _) => *self = Self::Off,
            (true, Self::Off) => *self = Self::On(None),
            (true, Self::On(_)) => {}
        }
    }

    const fn on(&self) -> bool {
        matches!(self, Self::On(_))
    }

    fn sent(&self) -> Option<&T> {
        match self {
            Self::On(sent) => sent.as_deref(),
            Self::Off => None,
        }
    }

    fn send(&mut self, report: T) {
        *self = Self::On(Some(Box::new(report)));
    }
}

#[derive(Default)]
pub(crate) struct Reports {
    peers: Observed<PeersHead>,
    keys: Observed<KeysReport>,
}

impl Reports {
    /// docs/spec/runtime/kernel.yaml, Reported
    pub(crate) fn observe(&mut self, peers: bool, keys: bool) {
        self.peers.set(peers);
        self.keys.set(keys);
    }

    /// docs/spec/runtime/kernel.yaml, Reopened
    pub(crate) fn follow(&mut self, ended: &Self) {
        self.observe(ended.peers.on(), ended.keys.on());
    }

    /// docs/spec/runtime/kernel.yaml, Reported
    #[inline(never)]
    pub(crate) fn turn(
        &mut self,
        store: &storage::Step<'_>,
        peers: &mut Peers,
        (outbox, sealer): (&mut Outbox, &mut Sealer),
    ) -> Result<(), StorageError> {
        if self.peers.on()
            && let Some(report) = peers.report(store, self.peers.sent())?
        {
            if let PeersReport::Whole { head, .. }
            | PeersReport::Moved {
                head: Some(head), ..
            } = &report
            {
                self.peers.send(head.clone());
            }
            outbox.effect(&CoreEffect::Peers { report });
        }
        if self.keys.on() {
            let report = sealer.report(store.embedded());
            if self.keys.sent().is_none_or(|sent| *sent != report) {
                self.keys.send(report.clone());
                outbox.effect(&CoreEffect::Keys { report });
            }
        }
        Ok(())
    }
}
