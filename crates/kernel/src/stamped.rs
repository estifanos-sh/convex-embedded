//! docs/spec/sync/sealer.yaml, Asked, Needed

use std::collections::BTreeMap;

/// docs/spec/sync/sealer.yaml, Asked
#[derive(Debug)]
pub(crate) struct Stamps<K> {
    of: BTreeMap<K, u64>,
    order: BTreeMap<u64, K>,
    last: u64,
}

impl<K> Default for Stamps<K> {
    fn default() -> Self {
        Self {
            of: BTreeMap::new(),
            order: BTreeMap::new(),
            last: 0,
        }
    }
}

impl<K: Ord + Clone> Stamps<K> {
    pub(crate) fn touch(&mut self, key: &K) {
        self.last += 1;
        if let Some(before) = self.of.insert(key.clone(), self.last) {
            self.order.remove(&before);
        }
        self.order.insert(self.last, key.clone());
    }

    pub(crate) fn forget(&mut self, key: &K) {
        if let Some(before) = self.of.remove(key) {
            self.order.remove(&before);
        }
    }

    pub(crate) const fn last(&self) -> u64 {
        self.last
    }

    pub(crate) fn since(&self, seen: u64) -> impl Iterator<Item = &K> {
        self.order
            .range(seen.saturating_add(1)..)
            .map(|(_, key)| key)
    }
}

/// docs/spec/sync/sealer.yaml, Asked
#[derive(Debug)]
pub(crate) struct Stamped<K, V> {
    held: BTreeMap<K, V>,
    stamps: Stamps<K>,
}

impl<K, V> Default for Stamped<K, V> {
    fn default() -> Self {
        Self {
            held: BTreeMap::new(),
            stamps: Stamps::default(),
        }
    }
}

impl<K: Ord + Clone, V> Stamped<K, V> {
    pub(crate) fn touch(&mut self, key: &K) {
        self.stamps.touch(key);
    }

    pub(crate) fn touch_all(&mut self) {
        for key in self.held.keys() {
            self.stamps.touch(key);
        }
    }

    pub(crate) const fn last(&self) -> u64 {
        self.stamps.last()
    }

    pub(crate) fn since(&self, seen: u64) -> impl Iterator<Item = &K> {
        self.stamps.since(seen)
    }

    pub(crate) fn insert(&mut self, key: K, value: V) {
        self.stamps.touch(&key);
        self.held.insert(key, value);
    }

    pub(crate) fn get_mut(&mut self, key: &K) -> Option<&mut V> {
        let value = self.held.get_mut(key)?;
        self.stamps.touch(key);
        Some(value)
    }

    pub(crate) fn hold(&mut self, key: &K, new: impl FnOnce() -> V) -> &mut V {
        self.stamps.touch(key);
        self.held.entry(key.clone()).or_insert_with(new)
    }

    pub(crate) fn remove(&mut self, key: &K) {
        if self.held.remove(key).is_some() {
            self.stamps.touch(key);
        }
    }
}

impl<K, V> std::ops::Deref for Stamped<K, V> {
    type Target = BTreeMap<K, V>;

    fn deref(&self) -> &BTreeMap<K, V> {
        &self.held
    }
}
