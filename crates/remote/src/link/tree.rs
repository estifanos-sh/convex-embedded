//! docs/spec/sync/peers.yaml, Tree: the minimum spanning forest of the session's open links under
//! `fnv(min(a, b), max(a, b))`, Kruskal's with union-find, so every end holding one link set
//! computes one tree.

use std::collections::{BTreeMap, BTreeSet};

pub(super) type Key = [u8; 32];

fn weight(a: &Key, b: &Key) -> (u64, Key, Key) {
    let (low, high) = if a <= b { (a, b) } else { (b, a) };
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in low.iter().chain(high) {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    (hash, *low, *high)
}

/// The union-find over the members the links name.
struct Sets(Vec<usize>);

impl Sets {
    fn root(&mut self, mut at: usize) -> usize {
        while let Some(&up) = self.0.get(at) {
            if up == at {
                break;
            }
            let grand = self.0.get(up).copied().unwrap_or(up);
            if let Some(slot) = self.0.get_mut(at) {
                *slot = grand;
            }
            at = up;
        }
        at
    }
}

/// The tree's links, each as its two keys in order, of the open links `links`.
#[must_use]
pub(super) fn span(links: &BTreeSet<(Key, Key)>) -> BTreeSet<(Key, Key)> {
    let mut index: BTreeMap<Key, usize> = BTreeMap::new();
    for (a, b) in links {
        let next = index.len();
        index.entry(*a).or_insert(next);
        let next = index.len();
        index.entry(*b).or_insert(next);
    }
    let mut edges: Vec<(u64, Key, Key)> = links.iter().map(|(a, b)| weight(a, b)).collect();
    edges.sort_unstable();
    edges.dedup();
    let mut sets = Sets((0..index.len()).collect());
    let mut tree = BTreeSet::new();
    for (_, low, high) in edges {
        let (Some(&a), Some(&b)) = (index.get(&low), index.get(&high)) else {
            continue;
        };
        let (a, b) = (sets.root(a), sets.root(b));
        if a == b {
            continue;
        }
        if let Some(slot) = sets.0.get_mut(a) {
            *slot = b;
        }
        tree.insert((low, high));
    }
    tree
}

/// The members `from` reaches over the open links `links`, itself among them.
#[must_use]
pub(super) fn reached(links: &BTreeSet<(Key, Key)>, from: &Key) -> BTreeSet<Key> {
    let mut adjacent: BTreeMap<&Key, Vec<&Key>> = BTreeMap::new();
    for (a, b) in links {
        adjacent.entry(a).or_default().push(b);
        adjacent.entry(b).or_default().push(a);
    }
    let mut seen = BTreeSet::from([*from]);
    let mut next = vec![from];
    while let Some(at) = next.pop() {
        for far in adjacent.get(at).into_iter().flatten() {
            if seen.insert(**far) {
                next.push(far);
            }
        }
    }
    seen
}

/// The member next to `from` on the tree `tree`'s path from `from` to `to`.
#[must_use]
pub(super) fn toward(tree: &BTreeSet<(Key, Key)>, from: &Key, to: &Key) -> Option<Key> {
    let mut adjacent: BTreeMap<&Key, Vec<&Key>> = BTreeMap::new();
    for (a, b) in tree {
        adjacent.entry(a).or_default().push(b);
        adjacent.entry(b).or_default().push(a);
    }
    let mut first: BTreeMap<Key, Key> = BTreeMap::new();
    let mut next = vec![from];
    while let Some(at) = next.pop() {
        for far in adjacent.get(at).into_iter().flatten() {
            if **far == *from || first.contains_key(*far) {
                continue;
            }
            let hop = if at == from { **far } else { *first.get(at)? };
            first.insert(**far, hop);
            next.push(far);
        }
    }
    first.get(to).copied()
}
