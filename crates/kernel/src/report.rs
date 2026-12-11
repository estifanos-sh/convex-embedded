//! docs/spec/runtime/kernel.yaml, Reported; docs/spec/sync/peers.yaml, Observed; docs/spec/sync/keys.yaml, Observed

use binding::{CoreEffect, KeysReport, PeersReport};
use storage::{EmbeddedStore, StorageError};

use crate::outbox::Outbox;
use crate::peers::Peers;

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

    /// docs/spec/runtime/kernel.yaml, Reported
    fn moved(&mut self, report: &T) -> bool
    where
        T: Clone,
    {
        match self {
            Self::On(Some(sent)) if **sent == *report => false,
            Self::On(sent) => {
                *sent = Some(Box::new(report.clone()));
                true
            }
            Self::Off => false,
        }
    }
}

#[derive(Default)]
pub(crate) struct Reports {
    peers: Observed<PeersReport>,
    keys: Observed<KeysReport>,
}

impl Reports {
    /// docs/spec/runtime/kernel.yaml, Reported
    pub(crate) fn observe(&mut self, peers: bool, keys: bool) {
        self.peers.set(peers);
        self.keys.set(keys);
    }

    /// docs/spec/runtime/kernel.yaml, Reported
    #[inline(never)]
    pub(crate) fn turn(
        &mut self,
        store: &EmbeddedStore,
        peers: &mut Peers,
        outbox: &mut Outbox,
    ) -> Result<(), StorageError> {
        if self.peers.on() {
            let report = peers.report(store)?;
            if self.peers.moved(&report) {
                outbox.effect(&CoreEffect::Peers { report });
            }
        }
        if self.keys.on() {
            let report = outbox.sealer.report();
            if self.keys.moved(&report) {
                outbox.effect(&CoreEffect::Keys { report });
            }
        }
        Ok(())
    }
}
