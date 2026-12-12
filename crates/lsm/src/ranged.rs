use std::sync::Arc;

use crate::range::{Ranges, Shadow};

/// docs/spec/storage/lsm.yaml, Fragments
#[derive(Clone, Default)]
pub(crate) struct Ranged {
    root: Link,
    /// docs/spec/storage/lsm.yaml, Fragments
    seed: u64,
}

type Link = Option<Arc<Node>>;

struct Node {
    lower: Arc<[u8]>,
    upper: Arc<[u8]>,
    stamp: u64,
    priority: u64,
    left: Link,
    right: Link,
}

impl Node {
    fn with(&self, left: Link, right: Link) -> Arc<Self> {
        Arc::new(Self {
            lower: Arc::clone(&self.lower),
            upper: Arc::clone(&self.upper),
            stamp: self.stamp,
            priority: self.priority,
            left,
            right,
        })
    }
}

/// docs/spec/storage/lsm.yaml, Fragments
fn split(link: &Link, key: &[u8]) -> (Link, Link) {
    let Some(node) = link else {
        return (None, None);
    };
    if *node.lower < *key {
        let (left, right) = split(&node.right, key);
        (Some(node.with(node.left.clone(), left)), right)
    } else {
        let (left, right) = split(&node.left, key);
        (left, Some(node.with(right, node.right.clone())))
    }
}

/// docs/spec/storage/lsm.yaml, Fragments
fn join(left: Link, right: Link) -> Link {
    match (left, right) {
        (None, link) | (link, None) => link,
        (Some(left), Some(right)) => {
            if left.priority >= right.priority {
                Some(left.with(left.left.clone(), join(left.right.clone(), Some(right))))
            } else {
                Some(right.with(join(Some(left), right.left.clone()), right.right.clone()))
            }
        }
    }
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
        self.seed = self.seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut drawn = self.seed;
        drawn = (drawn ^ (drawn >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        drawn = (drawn ^ (drawn >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        Arc::new(Node {
            lower,
            upper,
            stamp,
            priority: drawn ^ (drawn >> 31),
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
        let (mut left, rest) = split(&self.root, &lower);
        let (covered, right) = split(&rest, &upper);
        let mut tail = last(&covered)
            .filter(|node| node.upper > upper)
            .map(|node| (Arc::clone(&node.upper), node.stamp));
        let straddling = last(&left)
            .filter(|node| node.upper > lower)
            .map(|node| (Arc::clone(&node.lower), Arc::clone(&node.upper), node.stamp));
        if let Some((start, end, at)) = straddling {
            let (kept, _) = split(&left, &start);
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
            if *node.lower <= *key {
                below = Some(&**node);
                link = &node.right;
            } else {
                link = &node.left;
            }
        }
        below.filter(|node| key < &*node.upper)
    }

    /// docs/spec/storage/lsm.yaml, Merged
    pub(crate) fn fragment(&self, key: &[u8]) -> Option<(&[u8], &[u8])> {
        self.holding(key).map(|node| (&*node.lower, &*node.upper))
    }

    /// docs/spec/storage/lsm.yaml, Buried
    pub(crate) fn buries(&self, lower: &[u8], upper: &[u8], stamp: u64) -> bool {
        self.holding(lower)
            .is_some_and(|node| upper <= &*node.upper && node.stamp >= stamp)
    }

    /// docs/spec/storage/lsm.yaml, Merged
    pub(crate) fn older(&self, key: &[u8], stamp: u64) -> bool {
        self.holding(key).is_some_and(|node| node.stamp < stamp)
    }

    /// docs/spec/storage/lsm.yaml, Merged
    pub(crate) fn point(&mut self, key: &[u8], stamp: u64) {
        if self.holding(key).is_some_and(|node| *node.lower == *key) {
            return;
        }
        let mut upper = Vec::with_capacity(key.len() + 1);
        upper.extend_from_slice(key);
        upper.push(0);
        self.paint(key, &upper, stamp);
    }

    /// docs/spec/storage/lsm.yaml, Merged
    pub(crate) fn after(&self, key: &[u8], descending: bool) -> Option<&[u8]> {
        let mut link = &self.root;
        let mut found: Option<&Node> = None;
        while let Some(node) = link {
            let past = if descending {
                *node.lower < *key
            } else {
                *node.lower > *key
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
        found.map(|node| &*node.lower)
    }

    /// docs/spec/storage/lsm.yaml, Fragments
    pub(crate) fn hides(&self, key: &[u8], stamp: u64) -> bool {
        self.holding(key).is_some_and(|node| node.stamp > stamp)
    }

    pub(crate) fn touches(&self, lower: &[u8], upper: Option<&[u8]>, stamp: u64) -> bool {
        fn any(link: &Link, lower: &[u8], upper: Option<&[u8]>, stamp: u64) -> bool {
            let Some(node) = link.as_deref() else {
                return false;
            };
            let before = upper.is_none_or(|upper| *node.lower < *upper);
            (before && *node.upper > *lower && node.stamp > stamp)
                || (*node.lower > *lower && any(&node.left, lower, upper, stamp))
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
            ranges.insert((*node.lower).into(), (*node.upper).into());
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
            if *node.lower <= *key {
                below = Some(node);
                link = &node.right;
            } else {
                above = Some(node);
                link = &node.left;
            }
        }
        match below {
            Some(node) if key < &*node.upper => (
                true,
                Some(if descending { &node.lower } else { &node.upper }),
            ),
            Some(node) if descending => (false, Some(&node.upper)),
            _ if descending => (false, None),
            _ => (false, above.map(|node| &*node.lower)),
        }
    }
}
