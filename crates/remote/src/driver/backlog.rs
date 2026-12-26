//! docs/spec/sync/remote.yaml, Opened

use std::collections::BTreeMap;
use std::sync::Arc;

/// docs/spec/sync/remote.yaml, Opened
#[derive(Default)]
pub(super) struct Backlog {
    order: BTreeMap<i64, Arc<str>>,
    held: BTreeMap<Arc<str>, i64>,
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

    pub(super) fn holds(&self, page_id: &str) -> bool {
        self.held.contains_key(page_id)
    }

    /// docs/spec/sync/remote.yaml, Opened
    pub(super) fn push_back(&mut self, page_id: Arc<str>) {
        let at = self.order.last_key_value().map_or_default(|(at, _)| at + 1);
        self.push(at, page_id);
    }

    /// docs/spec/sync/remote.yaml, Opened
    pub(super) fn push_front(&mut self, page_id: Arc<str>) {
        let at = self
            .order
            .first_key_value()
            .map_or_default(|(at, _)| at - 1);
        self.push(at, page_id);
    }

    fn push(&mut self, at: i64, page_id: Arc<str>) {
        if !self.held.contains_key(&page_id) {
            self.held.insert(Arc::clone(&page_id), at);
            self.order.insert(at, page_id);
        }
    }

    pub(super) fn pop_front(&mut self) -> Option<Arc<str>> {
        let (_, page_id) = self.order.pop_first()?;
        self.held.remove(&page_id);
        Some(page_id)
    }

    pub(super) fn remove(&mut self, page_id: &str) {
        if let Some(at) = self.held.remove(page_id) {
            self.order.remove(&at);
        }
    }

    pub(super) fn clear(&mut self) {
        self.order.clear();
        self.held.clear();
    }
}
