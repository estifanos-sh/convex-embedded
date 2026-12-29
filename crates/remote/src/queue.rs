//! docs/spec/sync/remote.yaml, Turn

use std::collections::{VecDeque, vec_deque};

/// docs/spec/sync/remote.yaml, Turn
pub(crate) struct Queue<T>(VecDeque<T>);

impl<T> Default for Queue<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> Queue<T> {
    pub(crate) const fn new() -> Self {
        Self(VecDeque::new())
    }

    pub(crate) fn push(&mut self, items: impl IntoIterator<Item = T>) {
        self.0.extend(items);
    }

    pub(crate) fn iter(&self) -> vec_deque::Iter<'_, T> {
        self.0.iter()
    }

    pub(crate) const fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn land(&mut self, landed: usize) {
        self.0.drain(..landed.min(self.0.len()));
    }
}
