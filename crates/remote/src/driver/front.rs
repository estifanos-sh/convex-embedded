//! The rows lane's interactive class (docs/spec/sync/pages.yaml, Order): the scope entries whose
//! page an application waits on, read beside the lane's own requests in the turn they arrive.

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

#[derive(Default)]
pub(crate) struct Front {
    /// The entries waiting, in arrival order, each with its arrival number. An entry taken out
    /// leaves its place stale.
    queue: VecDeque<(Arc<str>, u64)>,
    /// Each entry waiting, by key, with its arrival number.
    waiting: BTreeMap<Arc<str>, u64>,
    arrivals: u64,
}

impl Front {
    /// `key`'s page waits to open; an entry already waiting keeps its place.
    pub(crate) fn push(&mut self, key: &Arc<str>) {
        if self.waiting.contains_key(key) {
            return;
        }
        self.arrivals += 1;
        self.waiting.insert(Arc::clone(key), self.arrivals);
        self.queue.push_back((Arc::clone(key), self.arrivals));
    }

    pub(crate) fn remove(&mut self, key: &str) {
        self.waiting.remove(key);
    }

    pub(crate) fn holds(&self, key: &str) -> bool {
        self.waiting.contains_key(key)
    }

    /// Whether an entry waits; a queue none waits in is let go of whole, so a burst of opens
    /// leaves no capacity resident.
    pub(crate) fn waits(&mut self) -> bool {
        if self.waiting.is_empty() {
            self.queue = VecDeque::new();
            return false;
        }
        true
    }

    /// The next entry to open: the first waiting.
    pub(crate) fn next(&mut self) -> Option<Arc<str>> {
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
