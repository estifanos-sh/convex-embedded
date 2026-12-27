//! docs/spec/storage/end.md, Failed

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

/// docs/spec/principles.yaml, Cost
#[derive(Default)]
pub(super) struct Changes<K, V> {
    cleared: bool,
    changed: BTreeMap<K, Option<V>>,
}

impl<K: Ord + Copy, V: Clone> Changes<K, V> {
    pub(super) const fn cleared() -> Self {
        Self {
            cleared: true,
            changed: BTreeMap::new(),
        }
    }

    pub(super) fn clear(&mut self) {
        self.cleared = true;
        self.changed.clear();
    }

    pub(super) fn is_empty(&self) -> bool {
        !self.cleared && self.changed.is_empty()
    }

    pub(super) fn get<'a>(&'a self, held: &'a BTreeMap<K, V>, key: &K) -> Option<&'a V> {
        match self.changed.get(key) {
            Some(value) => value.as_ref(),
            None if self.cleared => None,
            None => held.get(key),
        }
    }

    pub(super) fn get_mut(&mut self, held: &BTreeMap<K, V>, key: &K) -> Option<&mut V> {
        match self.changed.entry(*key) {
            Entry::Occupied(changed) => changed.into_mut().as_mut(),
            Entry::Vacant(unchanged) => {
                let value = held.get(key).filter(|_| !self.cleared)?.clone();
                unchanged.insert(Some(value)).as_mut()
            }
        }
    }

    pub(super) fn insert(&mut self, key: K, value: V) {
        self.changed.insert(key, Some(value));
    }

    pub(super) fn remove(&mut self, key: K) {
        self.changed.insert(key, None);
    }

    pub(super) fn iter<'a>(
        &'a self,
        held: &'a BTreeMap<K, V>,
    ) -> impl Iterator<Item = (&'a K, &'a V)> {
        (!self.cleared)
            .then_some(held)
            .into_iter()
            .flatten()
            .filter(|(key, _)| !self.changed.contains_key(key))
            .chain(
                self.changed
                    .iter()
                    .filter_map(|(key, value)| Some((key, value.as_ref()?))),
            )
    }

    pub(super) fn apply(self, held: &mut BTreeMap<K, V>) {
        if self.cleared {
            held.clear();
        }
        for (key, value) in self.changed {
            match value {
                Some(value) => {
                    held.insert(key, value);
                }
                None => {
                    held.remove(&key);
                }
            }
        }
    }
}

impl<K: Ord + Copy> Changes<K, ()> {
    pub(super) fn contains(&self, held: &BTreeSet<K>, key: &K) -> bool {
        match self.changed.get(key) {
            Some(change) => change.is_some(),
            None => !self.cleared && held.contains(key),
        }
    }

    pub(super) fn below<'a>(
        &'a self,
        held: &'a BTreeSet<K>,
        end: K,
    ) -> impl Iterator<Item = K> + 'a {
        (!self.cleared)
            .then(|| held.range(..end))
            .into_iter()
            .flatten()
            .filter(|key| !self.changed.contains_key(key))
            .chain(
                self.changed
                    .range(..end)
                    .filter(|(_, change)| change.is_some())
                    .map(|(key, _)| key),
            )
            .copied()
    }

    pub(super) fn apply_set(self, held: &mut BTreeSet<K>) {
        if self.cleared {
            held.clear();
        }
        for (key, change) in self.changed {
            if change.is_some() {
                held.insert(key);
            } else {
                held.remove(&key);
            }
        }
    }
}
