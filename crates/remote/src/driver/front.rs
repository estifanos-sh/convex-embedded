//! The rows lane's interactive class: the scope entries whose first page an application waits on,
//! opened ahead of the hold's own traffic (later pages, re-runs, acknowledgements, closes). The
//! hold still progresses under steady interactive load: an entry goes ahead of the hold only once
//! a hold round trip has answered since it arrived, so the hold sends one request for each batch
//! of entries that arrived while the one before was on the wire, and an entry waits for at most
//! one hold round trip, whether in flight when it arrived or sent after its batch. Every entry
//! that may go goes in the same open (docs/laws/pages.md, Order). Counted by the answers, never by
//! a clock.

use std::collections::{BTreeMap, VecDeque};

#[derive(Default)]
pub(crate) struct Front {
    /// The entries waiting, in arrival order, each with its arrival number and the hold round
    /// trips answered when it arrived. An entry taken out leaves its place stale.
    queue: VecDeque<(String, u64, u64)>,
    /// Each entry waiting, by key, with its arrival number.
    waiting: BTreeMap<String, u64>,
    arrivals: u64,
    /// The hold round trips answered.
    answered: u64,
    /// A hold round trip answered that the next pick counts: the entries a scope write adds in the
    /// same turn, held back by the driver while it was on the wire, waited through it too.
    landing: bool,
}

impl Front {
    /// `key`'s first page waits to open; an entry already waiting keeps its place.
    pub(crate) fn push(&mut self, key: &str) {
        if self.waiting.contains_key(key) {
            return;
        }
        self.arrivals += 1;
        self.waiting.insert(key.to_owned(), self.arrivals);
        self.queue
            .push_back((key.to_owned(), self.arrivals, self.answered));
    }

    /// `key`, taken out but not opened, waits at the front again, as one that already waited
    /// through a hold round trip.
    pub(crate) fn again(&mut self, key: &str) {
        self.arrivals += 1;
        self.waiting.insert(key.to_owned(), self.arrivals);
        self.queue.push_front((key.to_owned(), self.arrivals, 0));
    }

    pub(crate) fn remove(&mut self, key: &str) {
        self.waiting.remove(key);
    }

    pub(crate) fn holds(&self, key: &str) -> bool {
        self.waiting.contains_key(key)
    }

    /// A hold round trip answered.
    pub(crate) const fn held(&mut self) {
        self.landing = true;
    }

    /// Whether an entry waits. A hold round trip answered while none waited is counted now, so
    /// no entry arriving later counts it as one it waited through.
    pub(crate) fn waits(&mut self) -> bool {
        if self.waiting.is_empty() {
            self.queue.clear();
            if std::mem::take(&mut self.landing) {
                self.answered += 1;
            }
            return false;
        }
        true
    }

    /// The next entry to open: the first waiting, once a hold round trip has answered since it
    /// arrived, or at once when `free`, since no hold request waits.
    pub(crate) fn next(&mut self, free: bool) -> Option<String> {
        if std::mem::take(&mut self.landing) {
            self.answered += 1;
        }
        while let Some((key, arrival, answered)) = self.queue.front() {
            if self.waiting.get(key) != Some(arrival) {
                self.queue.pop_front();
                continue;
            }
            if !free && *answered >= self.answered {
                return None;
            }
            let (key, _, _) = self.queue.pop_front()?;
            self.waiting.remove(&key);
            return Some(key);
        }
        None
    }
}
