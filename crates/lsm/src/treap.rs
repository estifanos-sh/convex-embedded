use std::sync::Arc;

/// docs/spec/storage/lsm.yaml, Fragments
pub(crate) type Link<T> = Option<Arc<Node<T>>>;

/// docs/spec/storage/lsm.yaml, Fragments
#[derive(Clone)]
pub(crate) struct Node<T> {
    pub(crate) key: Arc<[u8]>,
    pub(crate) value: T,
    priority: u64,
    left: Link<T>,
    right: Link<T>,
}

/// The next priority of the sequence `seed` walks.
pub(crate) fn drawn(seed: &mut u64) -> u64 {
    *seed = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut drawn = *seed;
    drawn = (drawn ^ (drawn >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    drawn = (drawn ^ (drawn >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    drawn ^ (drawn >> 31)
}

/// docs/spec/storage/lsm.yaml, Fragments
#[derive(Clone)]
pub(crate) struct Treap<T> {
    pub(crate) root: Link<T>,
    seed: u64,
}

impl<T> Default for Treap<T> {
    fn default() -> Self {
        Self::EMPTY
    }
}

impl<T> Treap<T> {
    pub(crate) const EMPTY: Self = Self {
        root: None,
        seed: 0,
    };

    pub(crate) fn node(&mut self, key: Arc<[u8]>, value: T) -> Arc<Node<T>> {
        Arc::new(Node {
            key,
            value,
            priority: drawn(&mut self.seed),
            left: None,
            right: None,
        })
    }

    /// The last node whose key `before` holds for and the first whose key it does not; `before`
    /// holds for a prefix of the keys.
    pub(crate) fn around(
        &self,
        before: impl Fn(&[u8]) -> bool,
    ) -> (Option<&Node<T>>, Option<&Node<T>>) {
        let mut link = &self.root;
        let (mut below, mut above) = (None, None);
        while let Some(node) = link {
            link = if before(&node.key) {
                below = Some(&**node);
                &node.right
            } else {
                above = Some(&**node);
                &node.left
            };
        }
        (below, above)
    }
}

/// Whether `test` holds for a node whose key is in `lower..upper`, or for one passed on the way
/// there.
pub(crate) fn any<T>(
    node: Option<&Node<T>>,
    lower: &[u8],
    upper: Option<&[u8]>,
    test: &mut dyn FnMut(&Node<T>) -> bool,
) -> bool {
    node.is_some_and(|node| {
        test(node)
            || (*node.key > *lower && any(node.left.as_deref(), lower, upper, test))
            || (upper.is_none_or(|upper| *node.key < *upper)
                && any(node.right.as_deref(), lower, upper, test))
    })
}

/// docs/spec/storage/lsm.yaml, Fragments
pub(crate) fn split<T: Clone>(link: Link<T>, key: &[u8]) -> (Link<T>, Link<T>) {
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
pub(crate) fn join<T: Clone>(left: Link<T>, right: Link<T>) -> Link<T> {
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
