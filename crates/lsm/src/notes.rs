use std::sync::Arc;

use crate::treap::{self, join, split};

/// docs/spec/storage/lsm.yaml, Fragments
#[derive(Clone, Default)]
pub(crate) struct Notes {
    root: Link,
    /// docs/spec/storage/lsm.yaml, Fragments
    seed: u64,
}

type Link = treap::Link<()>;
type Node = treap::Node<()>;

/// docs/spec/storage/lsm.yaml, Fragments
fn insert(link: &mut Link, key: &[u8], priority: u64) {
    match link {
        Some(held) if held.priority >= priority => {
            let node = Arc::make_mut(held);
            if *key < *node.key {
                insert(&mut node.left, key, priority);
            } else {
                insert(&mut node.right, key, priority);
            }
        }
        _ => {
            let (left, right) = split(link.take(), key);
            *link = Some(Arc::new(Node {
                key: key.into(),
                value: (),
                priority,
                left,
                right,
            }));
        }
    }
}

impl Notes {
    fn holds(&self, key: &[u8]) -> bool {
        let mut link = &self.root;
        while let Some(node) = link {
            link = match key.cmp(&node.key) {
                std::cmp::Ordering::Less => &node.left,
                std::cmp::Ordering::Greater => &node.right,
                std::cmp::Ordering::Equal => return true,
            };
        }
        false
    }

    /// docs/spec/storage/lsm.yaml, Fragments
    pub(crate) fn note(&mut self, key: &[u8]) {
        if self.holds(key) {
            return;
        }
        insert(&mut self.root, key, treap::drawn(&mut self.seed));
    }

    /// docs/spec/storage/lsm.yaml, Fragments
    pub(crate) fn erase(&mut self, lower: &[u8], upper: &[u8]) {
        let held = self.holds(lower) || self.after(lower, false).is_some_and(|key| key < upper);
        if !held {
            return;
        }
        let (left, rest) = split(self.root.take(), lower);
        let (_, right) = split(rest, upper);
        self.root = join(left, right);
    }

    /// docs/spec/storage/lsm.yaml, Merged
    pub(crate) fn after(&self, key: &[u8], descending: bool) -> Option<&[u8]> {
        let mut link = &self.root;
        let mut found: Option<&Node> = None;
        while let Some(node) = link {
            let past = if descending {
                *node.key < *key
            } else {
                *node.key > *key
            };
            if past {
                found = Some(node);
            }
            link = if past == descending {
                &node.right
            } else {
                &node.left
            };
        }
        found.map(|node| &*node.key)
    }
}
