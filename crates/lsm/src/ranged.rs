use std::sync::Arc;

use crate::range::{Ranges, Shadow};
use crate::treap::{self, join, split};

/// docs/spec/storage/lsm.yaml, Fragments
#[derive(Clone, Default)]
pub(crate) struct Ranged {
    root: Link,
    /// docs/spec/storage/lsm.yaml, Fragments
    seed: u64,
}

type Link = treap::Link<Span>;
type Node = treap::Node<Span>;

/// docs/spec/storage/lsm.yaml, Fragments
#[derive(Clone)]
struct Span {
    upper: Arc<[u8]>,
    stamp: u64,
}

fn last(link: &Link) -> Option<&Node> {
    let mut node = link.as_deref()?;
    while let Some(right) = node.right.as_deref() {
        node = right;
    }
    Some(node)
}

impl Ranged {
    pub(crate) const EMPTY: Self = Self {
        root: None,
        seed: 0,
    };

    fn node(&mut self, lower: Arc<[u8]>, upper: Arc<[u8]>, stamp: u64) -> Arc<Node> {
        Arc::new(Node {
            key: lower,
            value: Span { upper, stamp },
            priority: treap::drawn(&mut self.seed),
            left: None,
            right: None,
        })
    }

    /// docs/spec/storage/lsm.yaml, Fragments
    pub(crate) fn paint(&mut self, lower: &[u8], upper: &[u8], stamp: u64) {
        if lower >= upper {
            return;
        }
        let (lower, upper): (Arc<[u8]>, Arc<[u8]>) = (lower.into(), upper.into());
        let (mut left, rest) = split(self.root.take(), &lower);
        let (covered, right) = split(rest, &upper);
        let mut tail = last(&covered)
            .filter(|node| node.value.upper > upper)
            .map(|node| (Arc::clone(&node.value.upper), node.value.stamp));
        let straddling = last(&left)
            .filter(|node| node.value.upper > lower)
            .map(|node| {
                (
                    Arc::clone(&node.key),
                    Arc::clone(&node.value.upper),
                    node.value.stamp,
                )
            });
        if let Some((start, end, at)) = straddling {
            let (kept, _) = split(left, &start);
            if end > upper {
                tail = Some((end, at));
            }
            let trimmed = self.node(start, Arc::clone(&lower), at);
            left = join(kept, Some(trimmed));
        }
        let painted = Some(self.node(Arc::clone(&lower), Arc::clone(&upper), stamp));
        let tail = tail.map(|(end, at)| self.node(upper, end, at));
        self.root = join(join(join(left, painted), tail), right);
    }

    /// docs/spec/storage/lsm.yaml, Fragments
    fn holding(&self, key: &[u8]) -> Option<&Node> {
        let mut link = &self.root;
        let mut below = None;
        while let Some(node) = link {
            if *node.key <= *key {
                below = Some(&**node);
                link = &node.right;
            } else {
                link = &node.left;
            }
        }
        below.filter(|node| key < &*node.value.upper)
    }

    /// docs/spec/storage/lsm.yaml, Merged
    pub(crate) fn fragment(&self, key: &[u8]) -> Option<(&[u8], &[u8])> {
        self.holding(key)
            .map(|node| (&*node.key, &*node.value.upper))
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

    /// docs/spec/storage/lsm.yaml, Fragments
    pub(crate) fn hides(&self, key: &[u8], stamp: u64) -> bool {
        self.holding(key)
            .is_some_and(|node| node.value.stamp > stamp)
    }

    pub(crate) fn touches(&self, lower: &[u8], upper: Option<&[u8]>, stamp: u64) -> bool {
        fn any(link: &Link, lower: &[u8], upper: Option<&[u8]>, stamp: u64) -> bool {
            let Some(node) = link.as_deref() else {
                return false;
            };
            let before = upper.is_none_or(|upper| *node.key < *upper);
            (before && *node.value.upper > *lower && node.value.stamp > stamp)
                || (*node.key > *lower && any(&node.left, lower, upper, stamp))
                || (before && any(&node.right, lower, upper, stamp))
        }
        any(&self.root, lower, upper, stamp)
    }

    pub(crate) fn covers(&self, key: &[u8]) -> bool {
        self.holding(key).is_some()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.root.is_none()
    }

    /// docs/spec/storage/lsm.yaml, Fragments
    pub(crate) fn fill(&self, ranges: &mut Ranges) {
        let mut stack: Vec<&Node> = Vec::new();
        let mut link = self.root.as_deref();
        loop {
            while let Some(node) = link {
                stack.push(node);
                link = node.left.as_deref();
            }
            let Some(node) = stack.pop() else {
                return;
            };
            ranges.insert((*node.key).into(), (*node.value.upper).into());
            link = node.right.as_deref();
        }
    }
}

impl Shadow for Ranged {
    fn edge(&self, key: &[u8], descending: bool) -> (bool, Option<&[u8]>) {
        let mut link = &self.root;
        let mut below: Option<&Node> = None;
        let mut above: Option<&Node> = None;
        while let Some(node) = link {
            if *node.key <= *key {
                below = Some(node);
                link = &node.right;
            } else {
                above = Some(node);
                link = &node.left;
            }
        }
        match below {
            Some(node) if key < &*node.value.upper => (
                true,
                Some(if descending {
                    &node.key
                } else {
                    &node.value.upper
                }),
            ),
            Some(node) if descending => (false, Some(&node.value.upper)),
            _ if descending => (false, None),
            _ => (false, above.map(|node| &*node.key)),
        }
    }
}
