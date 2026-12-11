//! docs/spec/sync/pages.yaml, Order

use std::collections::{BTreeMap, VecDeque};

use super::scope::Key;

#[derive(Default)]
pub(crate) struct Front {
    /// docs/spec/sync/remote.yaml, Opened
    queue: VecDeque<(Key, u64)>,
    /// docs/spec/sync/remote.yaml, Opened
    waiting: BTreeMap<Key, u64>,
    arrivals: u64,
}

impl Front {
    /// docs/spec/sync/remote.yaml, Opened
    pub(crate) fn push(&mut self, key: &Key) {
        if self.waiting.contains_key(key) {
            return;
        }
        self.arrivals += 1;
        self.waiting.insert(key.clone(), self.arrivals);
        self.queue.push_back((key.clone(), self.arrivals));
    }

    pub(crate) fn remove(&mut self, key: &Key) {
        self.waiting.remove(key);
    }

    pub(crate) fn holds(&self, key: &Key) -> bool {
        self.waiting.contains_key(key)
    }

    /// docs/spec/sync/remote.yaml, Opened
    pub(crate) fn waits(&mut self) -> bool {
        if self.waiting.is_empty() {
            self.queue = VecDeque::new();
            return false;
        }
        true
    }

    /// docs/spec/sync/remote.yaml, Opened
    pub(crate) fn next(&mut self) -> Option<Key> {
        while let Some((key, arrival)) = self.queue.pop_front() {
            if self.waiting.get(&key) == Some(&arrival) {
                self.waiting.remove(&key);
                if self.queue.is_empty() {
                    self.queue = VecDeque::new();
                }
                return Some(key);
            }
        }
        self.queue = VecDeque::new();
        None
    }
}
