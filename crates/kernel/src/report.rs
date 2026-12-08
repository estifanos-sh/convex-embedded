//! The reports a host observes (docs/spec/sync/peers.yaml, Observed; docs/spec/sync/keys.yaml,
//! Observed): each is walked and sent only while its host observes it, whole when it moved, so a
//! host that observes neither costs the core nothing.

use binding::{CoreEffect, KeysReport, PeersReport};
use storage::{EmbeddedStore, StorageError};

use crate::outbox::Outbox;
use crate::peers::Peers;

/// One report as its host observes it: unobserved, or observed with what was last sent, none
/// until the first turn after the host asked; boxed, so the core that holds it stays small
/// whatever a report carries.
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

    /// Whether `report` moved from what was last sent, kept as sent when it did.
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
    /// The host observes each report, or no longer does.
    pub(crate) fn observe(&mut self, peers: bool, keys: bool) {
        self.peers.set(peers);
        self.keys.set(keys);
    }

    /// At the end of an open turn: each observed report, read from what holds it, sent when it
    /// moved.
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
