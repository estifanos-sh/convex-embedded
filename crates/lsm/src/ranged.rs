use std::sync::Arc;

use crate::range::{Ranges, Shadow};
use crate::treap::{self, Treap, join, split};

/// docs/spec/storage/lsm.yaml, Fragments
#[derive(Clone, Default)]
pub(crate) struct Ranged(Treap<Span>);

type Node = treap::Node<Span>;

/// docs/spec/storage/lsm.yaml, Fragments
#[derive(Clone)]
struct Span {
    upper: Arc<[u8]>,
    stamp: u64,
}

impl Ranged {
    pub(crate) const EMPTY: Self = Self(Treap::EMPTY);

    /// docs/spec/storage/lsm.yaml, Fragments
    pub(crate) fn paint(&mut self, lower: &[u8], upper: &[u8], stamp: u64) {
        if lower >= upper {
            return;
        }
        let (lower, upper): (Arc<[u8]>, Arc<[u8]>) = (lower.into(), upper.into());
        // The fragments are disjoint, so only one reaches across each bound.
        let head = self
            .reaching(&lower)
            .map(|node| (Arc::clone(&node.key), node.value.stamp));
        let tail = self
            .reaching(&upper)
            .map(|node| (Arc::clone(&node.value.upper), node.value.stamp));
        let from = head.as_ref().map_or(&lower, |(start, _)| start);
        let (left, rest) = split(self.0.root.take(), from);
        let (_, right) = split(rest, &upper);
        let head = head.map(|(start, at)| self.fragment(start, Arc::clone(&lower), at));
        let painted = Some(self.fragment(lower, Arc::clone(&upper), stamp));
        let tail = tail.map(|(end, at)| self.fragment(upper, end, at));
        self.0.root = join(join(join(join(left, head), painted), tail), right);
    }

    fn fragment(&mut self, lower: Arc<[u8]>, upper: Arc<[u8]>, stamp: u64) -> Arc<Node> {
        self.0.node(lower, Span { upper, stamp })
    }

    /// The fragment starting before `key` that ends past it.
    fn reaching(&self, key: &[u8]) -> Option<&Node> {
        let (below, _) = self.0.around(|held| held < key);
        below.filter(|node| *key < *node.value.upper)
    }

    /// docs/spec/storage/lsm.yaml, Fragments
    fn holding(&self, key: &[u8]) -> Option<&Node> {
        let (below, _) = self.0.around(|held| held <= key);
        below.filter(|node| key < &*node.value.upper)
    }

    /// docs/spec/storage/lsm.yaml, Buried
    pub(crate) fn buries(&self, lower: &[u8], upper: &[u8], stamp: u64) -> bool {
        self.holding(lower)
            .is_some_and(|node| upper <= &*node.value.upper && node.value.stamp >= stamp)
    }

    /// docs/spec/storage/lsm.yaml, Merged
    pub(crate) fn older(&self, key: &[u8], stamp: u64) -> bool {
        self.holding(key)
            .is_some_and(|node| node.value.stamp < stamp)
    }

    /// The bounds of the fragment that hides an entry of `key` stamped `stamp`.
    ///
    /// docs/spec/storage/lsm.yaml, Fragments
    pub(crate) fn hiding(&self, key: &[u8], stamp: u64) -> Option<(&[u8], &[u8])> {
        self.holding(key)
            .filter(|node| node.value.stamp > stamp)
            .map(|node| (&*node.key, &*node.value.upper))
    }

    pub(crate) fn hides(&self, key: &[u8], stamp: u64) -> bool {
        self.hiding(key, stamp).is_some()
    }

    pub(crate) fn touches(&self, lower: &[u8], upper: Option<&[u8]>, stamp: u64) -> bool {
        treap::any(self.0.root.as_deref(), lower, upper, &mut |node| {
            upper.is_none_or(|upper| *node.key < *upper)
                && *node.value.upper > *lower
                && node.value.stamp > stamp
        })
    }

    pub(crate) fn covers(&self, key: &[u8]) -> bool {
        self.holding(key).is_some()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.root.is_none()
    }

    /// docs/spec/storage/lsm.yaml, Fragments
    pub(crate) fn fill(&self, ranges: &mut Ranges) {
        treap::any(self.0.root.as_deref(), &[], None, &mut |node| {
            ranges.insert((*node.key).into(), (*node.value.upper).into());
            false
        });
    }
}

impl Shadow for Ranged {
    fn below(&self, key: &[u8]) -> Option<(&[u8], &[u8])> {
        let (below, _) = self.0.around(|held| held <= key);
        below.map(|node| (&*node.key, &*node.value.upper))
    }

    fn above(&self, key: &[u8]) -> Option<&[u8]> {
        let (_, above) = self.0.around(|held| held <= key);
        above.map(|node| &*node.key)
    }
}
