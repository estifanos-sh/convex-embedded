use std::sync::Arc;

/// docs/spec/storage/lsm.yaml, Fragments
pub(crate) type Link<T> = Option<Arc<Node<T>>>;

/// docs/spec/storage/lsm.yaml, Fragments
#[derive(Clone)]
pub(crate) struct Node<T> {
    pub(crate) key: Arc<[u8]>,
    pub(crate) value: T,
    pub(crate) priority: u64,
    pub(crate) left: Link<T>,
    pub(crate) right: Link<T>,
}

/// docs/spec/storage/lsm.yaml, Fragments
pub(crate) fn drawn(seed: &mut u64) -> u64 {
    *seed = seed.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut drawn = *seed;
    drawn = (drawn ^ (drawn >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    drawn = (drawn ^ (drawn >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    drawn ^ (drawn >> 31)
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
