//! The pages a turn is to re-run, in the order it takes them up.

use std::collections::{BTreeSet, VecDeque};

/// Each page waiting on a re-run once, in order: whether one waits is a lookup, never a scan.
#[derive(Default)]
pub struct Backlog {
    order: VecDeque<String>,
    held: BTreeSet<String>,
}

impl Backlog {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    /// Queues `page_id` last, unless it already waits.
    pub fn push_back(&mut self, page_id: String) {
        if self.held.insert(page_id.clone()) {
            self.order.push_back(page_id);
        }
    }

    /// Queues `page_id` first, unless it already waits.
    pub fn push_front(&mut self, page_id: String) {
        if self.held.insert(page_id.clone()) {
            self.order.push_front(page_id);
        }
    }

    pub fn pop_front(&mut self) -> Option<String> {
        let page_id = self.order.pop_front()?;
        self.held.remove(&page_id);
        Some(page_id)
    }

    pub fn clear(&mut self) {
        self.order.clear();
        self.held.clear();
    }
}
