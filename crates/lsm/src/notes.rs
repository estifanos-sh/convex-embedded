use crate::merge::walked;
use crate::treap::{Treap, join, split};

/// docs/spec/storage/lsm.yaml, Fragments
#[derive(Clone, Default)]
pub(crate) struct Notes(Treap<()>);

impl Notes {
    /// docs/spec/storage/lsm.yaml, Fragments
    pub(crate) fn note(&mut self, key: &[u8]) {
        let (below, _) = self.0.around(|held| held <= key);
        if below.is_some_and(|node| *node.key == *key) {
            return;
        }
        let (left, right) = split(self.0.root.take(), key);
        let node = self.0.node(key.into(), ());
        self.0.root = join(join(left, Some(node)), right);
    }

    /// docs/spec/storage/lsm.yaml, Fragments
    pub(crate) fn erase(&mut self, lower: &[u8], upper: &[u8]) {
        let (_, first) = self.0.around(|held| held < lower);
        if first.is_none_or(|node| *node.key >= *upper) {
            return;
        }
        let (left, rest) = split(self.0.root.take(), lower);
        let (_, right) = split(rest, upper);
        self.0.root = join(left, right);
    }

    /// docs/spec/storage/lsm.yaml, Merged
    pub(crate) fn after(&self, key: &[u8], descending: bool) -> Option<&[u8]> {
        let (below, above) = self
            .0
            .around(|held| held < key || (!descending && held == key));
        let (found, _) = walked(descending, (above, below));
        found.map(|node| &*node.key)
    }
}
