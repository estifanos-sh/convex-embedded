//! Every stretch of a rich text's marks, every key at once, by where it starts: a treap ordered by
//! (first rank, key), each subtree holding the farthest rank a stretch in it reaches, so the
//! stretches meeting a range are found by descents that leave every subtree reaching short of it,
//! a logarithm for each stretch found however many keys overlap there. An insert or a removal moves
//! every stretch past it by one pending shift on the subtree split off at it. A clone shares every
//! node, and a change copies the path it walks while another clone still holds it
//! (`Arc::make_mut`). `packages/embedded/src/sequence/v2/spans.ts` keeps the same index.

use std::sync::Arc;

use crate::shared::ARC;

type Link = Option<Arc<Node>>;

#[derive(Clone, Debug)]
struct Node {
    from: u64,
    len: u64,
    key: Arc<str>,
    /// The farthest rank a stretch of the subtree reaches.
    reach: u64,
    /// The shift the children have yet to take, wrapping: a removal's moves them back.
    shift: u64,
    priority: u64,
    left: Link,
    right: Link,
}

/// The stretches of a rich text's marks by (first rank, key).
#[derive(Clone, Debug, Default)]
pub(super) struct Spans {
    root: Link,
    minted: u64,
    count: usize,
    /// The bytes of the keys the stretches name.
    names: usize,
}

/// A pseudo-random priority for the `seed`th node, so the treap's depth is a logarithm whatever
/// order the stretches arrive in (splitmix64).
const fn mix(seed: u64) -> u64 {
    let mut z = seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn reach(link: &Link) -> u64 {
    link.as_ref().map_or(0, |node| node.reach)
}

fn moved(link: &mut Link, by: u64) {
    if let Some(node) = link {
        let node = Arc::make_mut(node);
        node.from = node.from.wrapping_add(by);
        node.reach = node.reach.wrapping_add(by);
        node.shift = node.shift.wrapping_add(by);
    }
}

fn push(node: &mut Node) {
    if node.shift != 0 {
        moved(&mut node.left, node.shift);
        moved(&mut node.right, node.shift);
        node.shift = 0;
    }
}

fn mend(node: &mut Node) {
    node.reach = (node.from + node.len)
        .max(reach(&node.left))
        .max(reach(&node.right));
}

/// `link` cut in two: the stretches `before` accepts, then the rest.
fn split(link: Link, before: &dyn Fn(u64, &str) -> bool) -> (Link, Link) {
    let Some(mut node) = link else {
        return (None, None);
    };
    let held = Arc::make_mut(&mut node);
    push(held);
    if before(held.from, &held.key) {
        let (low, high) = split(held.right.take(), before);
        held.right = low;
        mend(held);
        (Some(node), high)
    } else {
        let (low, high) = split(held.left.take(), before);
        held.left = high;
        mend(held);
        (low, Some(node))
    }
}

/// `low` and then `high`, every stretch of `low` before every one of `high`.
fn merge(low: Link, high: Link) -> Link {
    match (low, high) {
        (None, high) => high,
        (low, None) => low,
        (Some(mut low), Some(mut high)) => {
            if low.priority >= high.priority {
                let held = Arc::make_mut(&mut low);
                push(held);
                held.right = merge(held.right.take(), Some(high));
                mend(held);
                Some(low)
            } else {
                let held = Arc::make_mut(&mut high);
                push(held);
                held.left = merge(Some(low), held.left.take());
                mend(held);
                Some(high)
            }
        }
    }
}

/// The keys of the stretches under `link` meeting ranks `low..high`, `carried` the shift its
/// ancestors hold for it.
fn meeting(link: &Link, carried: u64, (low, high): (u64, u64), out: &mut Vec<Arc<str>>) {
    let Some(node) = link else {
        return;
    };
    if node.reach.wrapping_add(carried) <= low {
        return;
    }
    let inner = carried.wrapping_add(node.shift);
    meeting(&node.left, inner, (low, high), out);
    let from = node.from.wrapping_add(carried);
    if from < high {
        if from + node.len > low {
            out.push(Arc::clone(&node.key));
        }
        meeting(&node.right, inner, (low, high), out);
    }
}

impl Spans {
    /// The heap the stretches hold beside the index's own size.
    #[must_use]
    pub(super) const fn heap(&self) -> usize {
        self.count * (ARC + size_of::<Node>() + ARC) + self.names
    }

    /// Ranks `from..to` hold a stretch under `key`.
    pub(super) fn add(&mut self, from: u64, to: u64, key: &str) {
        self.minted += 1;
        self.count += 1;
        self.names += key.len();
        let node = Node {
            from,
            len: to - from,
            key: Arc::from(key),
            reach: to,
            shift: 0,
            priority: mix(self.minted),
            left: None,
            right: None,
        };
        let (low, high) = split(self.root.take(), &|at, held| (at, held) < (from, key));
        self.root = merge(merge(low, Some(Arc::new(node))), high);
    }

    /// The stretch under `key` starting at rank `from` is gone.
    pub(super) fn remove(&mut self, from: u64, key: &str) {
        let (low, rest) = split(self.root.take(), &|at, held| (at, held) < (from, key));
        let (gone, high) = split(rest, &|at, held| (at, held) <= (from, key));
        if gone.is_some() {
            self.count -= 1;
            self.names -= key.len();
        }
        self.root = merge(low, high);
    }

    /// Every stretch starting at rank `at` or past it moves `by` ranks along, wrapping: a removal
    /// moves them back by its two's complement. No stretch may hold both `at - 1` and `at`.
    pub(super) fn shift(&mut self, at: u64, by: u64) {
        let (low, mut high) = split(self.root.take(), &|from, _| from < at);
        moved(&mut high, by);
        self.root = merge(low, high);
    }

    /// The keys of the stretches meeting ranks `low..high`, in byte order; with `low == high`,
    /// those holding both `low - 1` and `low`.
    #[must_use]
    pub(super) fn meeting(&self, low: u64, high: u64) -> Vec<String> {
        let mut found = Vec::new();
        meeting(&self.root, 0, (low, high), &mut found);
        found.sort_unstable();
        found.dedup();
        found.iter().map(ToString::to_string).collect()
    }
}
