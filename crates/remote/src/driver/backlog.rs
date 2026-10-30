//! The pages a turn is to re-run, in the order it takes them up.

use std::collections::{BTreeSet, VecDeque};
use std::sync::Arc;

/// Each page waiting on a re-run once, in order: whether one waits is a lookup, never a scan.
#[derive(Default)]
pub(super) struct Backlog {
    order: VecDeque<Arc<str>>,
    held: BTreeSet<Arc<str>>,
}

impl Backlog {
    #[must_use]
    pub(super) fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    #[must_use]
    pub(super) fn len(&self) -> usize {
        self.order.len()
    }

    /// Queues `page_id` last, unless it already waits.
    pub(super) fn push_back(&mut self, page_id: Arc<str>) {
        if self.held.insert(Arc::clone(&page_id)) {
            self.order.push_back(page_id);
        }
    }

    /// Queues `page_id` first, unless it already waits.
    pub(super) fn push_front(&mut self, page_id: Arc<str>) {
        if self.held.insert(Arc::clone(&page_id)) {
            self.order.push_front(page_id);
        }
    }

    pub(super) fn pop_front(&mut self) -> Option<Arc<str>> {
        let page_id = self.order.pop_front()?;
        self.held.remove(&page_id);
        Some(page_id)
    }

    pub(super) fn clear(&mut self) {
        self.order.clear();
        self.held.clear();
    }
}
