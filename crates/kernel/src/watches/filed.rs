//! docs/spec/queries/watches.yaml, Publish; docs/spec/queries.yaml, Shown;
//! docs/spec/files/reads.yaml, Uninstalled

use std::collections::BTreeSet;

use value::QueryKey;

use super::{Basis, State, Watch, Watched};

/// docs/spec/runtime/kernel.yaml, Watched
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Key {
    Owes,
    Stored,
    Unrun,
    Ran,
    Uninstalled,
    Query(QueryKey),
    Provider(u32),
}

impl Watched {
    fn keys(&self) -> impl Iterator<Item = Key> + use<> {
        let held = match &self.state {
            State::Landed {
                basis, run, owes, ..
            } => [
                owes.map(|_| Key::Owes),
                matches!(basis, Basis::Unrun).then_some(Key::Unrun),
                run.as_ref().map(|_| Key::Ran),
            ],
            State::Unanswered { owes, .. } | State::Local { owes, .. } => {
                [owes.then_some(Key::Owes), None, None]
            }
            State::Late { .. } => [None; 3],
            State::Uninstalled { stored, .. } => {
                [Some(Key::Uninstalled), stored.then_some(Key::Stored), None]
            }
        };
        held.into_iter()
            .chain([
                self.query.map(Key::Query),
                Some(Key::Provider(self.provider)),
            ])
            .flatten()
    }
}

/// docs/spec/runtime/kernel.yaml, Watched
#[derive(Default)]
pub(super) struct Filed {
    by: BTreeSet<(Key, Watch)>,
}

impl Filed {
    pub(super) fn file(&mut self, watch: Watch, of: &Watched) {
        self.by.extend(of.keys().map(|key| (key, watch)));
    }

    pub(super) fn unfile(&mut self, watch: Watch, of: &Watched) {
        for key in of.keys() {
            self.by.remove(&(key, watch));
        }
    }

    pub(super) fn under(&self, key: Key) -> impl Iterator<Item = Watch> + use<'_> {
        self.by
            .range((key, Watch::MIN)..=(key, Watch::MAX))
            .map(|(_, watch)| *watch)
    }

    pub(super) fn first(&self, key: Key) -> Option<Watch> {
        self.under(key).next()
    }
}
