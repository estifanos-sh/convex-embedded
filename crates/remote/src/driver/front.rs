//! The rows lane's interactive class (docs/spec/sync/pages.yaml, Order): the scope entries whose
//! first page an application waits on, read beside the hold's own traffic, one read at a time, so
//! the entries that arrive while one is on the wire go in the next.

use std::collections::{BTreeMap, VecDeque};

#[derive(Default)]
pub(crate) struct Front {
    /// The entries waiting, in arrival order, each with its arrival number. An entry taken out
    /// leaves its place stale.
    queue: VecDeque<(String, u64)>,
    /// Each entry waiting, by key, with its arrival number.
    waiting: BTreeMap<String, u64>,
    arrivals: u64,
}

impl Front {
    /// `key`'s first page waits to open; an entry already waiting keeps its place.
    pub(crate) fn push(&mut self, key: &str) {
        if self.waiting.contains_key(key) {
            return;
        }
        self.arrivals += 1;
        self.waiting.insert(key.to_owned(), self.arrivals);
        self.queue.push_back((key.to_owned(), self.arrivals));
    }

    /// `key`, taken out but not opened, waits at the front again.
    pub(crate) fn again(&mut self, key: &str) {
        self.arrivals += 1;
        self.waiting.insert(key.to_owned(), self.arrivals);
        self.queue.push_front((key.to_owned(), self.arrivals));
    }

    pub(crate) fn remove(&mut self, key: &str) {
        self.waiting.remove(key);
    }

    pub(crate) fn holds(&self, key: &str) -> bool {
        self.waiting.contains_key(key)
    }

    pub(crate) fn waits(&mut self) -> bool {
        if self.waiting.is_empty() {
            self.queue.clear();
            return false;
        }
        true
    }

    /// The next entry to open: the first waiting.
    pub(crate) fn next(&mut self) -> Option<String> {
        while let Some((key, arrival)) = self.queue.pop_front() {
            if self.waiting.get(&key) == Some(&arrival) {
                self.waiting.remove(&key);
                return Some(key);
            }
        }
        None
    }
}
