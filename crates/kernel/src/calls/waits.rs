//! docs/spec/runtime/kernel.yaml, Gated, Loaded; docs/spec/principles.yaml, Cost

use std::collections::BTreeSet;

use super::call::{Call, Stage, Until};
use super::{Account, Arrival, CallId, Origin};
use crate::identity::Subject;

/// docs/spec/runtime/kernel.yaml, Gated, Loaded
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Key {
    Turn,
    Account(Subject),
    Loaded,
    On(u32),
    Of(Subject),
}

impl Call {
    /// docs/spec/runtime/kernel.yaml, Gated, Loaded
    fn keys(&self) -> impl Iterator<Item = Key> + use<> {
        let Stage::Waits(until) = &self.stage else {
            return [None, None, None].into_iter().flatten();
        };
        let named = match &self.subject {
            Some(Account::Named(subject)) => Some(subject.clone()),
            _ => None,
        };
        let (own, of) = match until {
            Until::Turn => (Some(Key::Turn), None),
            Until::Account => (named.map(Key::Account), None),
            Until::Loaded(_) | Until::Store => (Some(Key::Loaded), named.map(Key::Of)),
            Until::Source | Until::Gate => (None, None),
        };
        let on = crate::provider_of(&self.request.stand).map(Key::On);
        [own, on, of].into_iter().flatten()
    }
}

/// docs/spec/runtime/kernel.yaml, Gated, Loaded
#[derive(Default)]
pub(super) struct Waits {
    by: BTreeSet<(Key, Arrival, CallId)>,
}

impl Waits {
    pub(super) fn file(&mut self, id: CallId, call: &Call) {
        self.by
            .extend(call.keys().map(|key| (key, call.arrival, id)));
    }

    pub(super) fn unfile(&mut self, id: CallId, call: &Call) {
        for key in call.keys() {
            self.by.remove(&(key, call.arrival, id));
        }
    }

    pub(super) fn under<'a>(&'a self, key: &'a Key) -> impl Iterator<Item = (Arrival, CallId)> {
        let first = (key.clone(), (Origin::Relaunched, 0), CallId::Relaunched(0));
        self.by
            .range(first..)
            .take_while(move |(at, ..)| at == key)
            .map(|(_, arrival, id)| (*arrival, *id))
    }

    /// docs/spec/runtime/kernel.yaml, Gated
    pub(super) fn wake(&self, keys: &[Key]) -> Vec<CallId> {
        let woken: BTreeSet<(Arrival, CallId)> =
            keys.iter().flat_map(|key| self.under(key)).collect();
        woken.into_iter().map(|(_, id)| id).collect()
    }
}
