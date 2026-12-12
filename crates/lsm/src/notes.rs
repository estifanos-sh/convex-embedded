use std::sync::Arc;

/// docs/spec/storage/lsm.yaml, Fragments
#[derive(Clone, Default)]
pub(crate) struct Notes {
    root: Link,
    /// docs/spec/storage/lsm.yaml, Fragments
    seed: u64,
}

type Link = Option<Arc<Node>>;

/// docs/spec/storage/lsm.yaml, Fragments
#[derive(Clone)]
struct Node {
    key: Arc<[u8]>,
    priority: u64,
    left: Link,
    right: Link,
}

/// docs/spec/storage/lsm.yaml, Fragments
fn split(link: Link, key: &[u8]) -> (Link, Link) {
    let Some(mut held) = link else {
        return (None, None);
    };
    let node = Arc::make_mut(&mut held);
    if *node.key < *key {
        let (left, right) = split(node.right.take(), key);
        node.right = left;
        (Some(held), right)
    } else {
        let (left, right) = split(node.left.take(), key);
        node.left = right;
        (left, Some(held))
    }
}

/// docs/spec/storage/lsm.yaml, Fragments
fn join(left: Link, right: Link) -> Link {
    match (left, right) {
        (None, link) | (link, None) => link,
        (Some(mut left), Some(mut right)) => {
            if left.priority >= right.priority {
                let node = Arc::make_mut(&mut left);
                node.right = join(node.right.take(), Some(right));
                Some(left)
            } else {
                let node = Arc::make_mut(&mut right);
                node.left = join(Some(left), node.left.take());
                Some(right)
            }
        }
    }
}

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
        self.seed = self.seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut drawn = self.seed;
        drawn = (drawn ^ (drawn >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        drawn = (drawn ^ (drawn >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        insert(&mut self.root, key, drawn ^ (drawn >> 31));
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
