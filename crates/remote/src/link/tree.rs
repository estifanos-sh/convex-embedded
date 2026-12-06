//! docs/spec/sync/peers.yaml, Tree: the minimum spanning forest of the session's open links under
//! `fnv(min(a, b), max(a, b))`, ties broken by the keys, so every end holding one link set holds
//! one tree. A note moves at most one link of the set, so the forest is kept as each link joins or
//! leaves it, never recomputed whole: a joining link replaces the heaviest tree link on the cycle
//! it closes when it is lighter, a leaving tree link is replaced by the lightest link across the
//! cut it opens, and with no ties that is the forest Kruskal's gives the set
//! (`lean/Embedded/Peer.lean`, `kept_kruskal`). Each costs a walk of one tree part, never the set.

use std::collections::{BTreeMap, BTreeSet};

use value::{Domain, Hasher};

pub(super) type Key = [u8; 32];

type Weight = (u64, Key, Key);

/// A link's weight: `fnv(min, max)` in a principal's session, and in a room the first 8 bytes of
/// `digest(room, min, max)` under `sync/room-weight` (docs/spec/sync/peers.yaml, Tree).
fn weight(room: Option<&Key>, a: &Key, b: &Key) -> Weight {
    let (low, high) = if a <= b { (a, b) } else { (b, a) };
    let hash = if let Some(room) = room {
        let mut hasher = Hasher::new(Domain::ROOM_WEIGHT);
        hasher.fixed(room).fixed(low).fixed(high);
        let digest = hasher.finish();
        let mut head = [0; 8];
        head.copy_from_slice(&digest[..8]);
        u64::from_be_bytes(head)
    } else {
        let mut hash = 0xcbf2_9ce4_8422_2325_u64;
        for byte in low.iter().chain(high) {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
        hash
    };
    (hash, *low, *high)
}

/// The link set and its spanning forest, each as every member's neighbours.
#[derive(Default)]
pub(super) struct Forest {
    /// The room whose finger links the set holds, none in a principal's session.
    room: Option<Key>,
    set: BTreeMap<Key, BTreeSet<Key>>,
    tree: BTreeMap<Key, BTreeSet<Key>>,
    /// The members and links the walks visited, for the gates (docs/spec/principles.yaml, Cost).
    pub(super) visits: u64,
    /// Moves each time the tree does.
    pub(super) version: u64,
}

fn join(sides: &mut BTreeMap<Key, BTreeSet<Key>>, a: &Key, b: &Key) -> bool {
    sides.entry(*a).or_default().insert(*b) && sides.entry(*b).or_default().insert(*a)
}

fn part(sides: &mut BTreeMap<Key, BTreeSet<Key>>, a: &Key, b: &Key) -> bool {
    let mut gone = false;
    for (from, to) in [(a, b), (b, a)] {
        if let Some(near) = sides.get_mut(from) {
            gone |= near.remove(to);
            if near.is_empty() {
                sides.remove(from);
            }
        }
    }
    gone
}

impl Forest {
    /// The forest of room `room`'s finger links.
    pub(super) fn room(room: Key) -> Self {
        Self {
            room: Some(room),
            ..Self::default()
        }
    }

    /// Whether the tree holds the link `a`-`b`.
    pub(super) fn spans(&self, a: &Key, b: &Key) -> bool {
        self.tree.get(a).is_some_and(|near| near.contains(b))
    }

    /// The links of `key` in the set.
    pub(super) fn near(&self, key: &Key) -> Vec<Key> {
        self.set
            .get(key)
            .map_or_else(Vec::new, |near| near.iter().copied().collect())
    }

    /// The link `a`-`b` joins the set.
    pub(super) fn insert(&mut self, a: &Key, b: &Key) {
        if a == b || !join(&mut self.set, a, b) {
            return;
        }
        let Some(path) = self.path(a, b) else {
            join(&mut self.tree, a, b);
            self.version += 1;
            return;
        };
        let heaviest = path
            .windows(2)
            .filter_map(|pair| match pair {
                [x, y] => Some(weight(self.room.as_ref(), x, y)),
                _ => None,
            })
            .max();
        if let Some((_, low, high)) =
            heaviest.filter(|heaviest| weight(self.room.as_ref(), a, b) < *heaviest)
        {
            part(&mut self.tree, &low, &high);
            join(&mut self.tree, a, b);
            self.version += 1;
        }
    }

    /// The link `a`-`b` leaves the set.
    pub(super) fn remove(&mut self, a: &Key, b: &Key) {
        if !part(&mut self.set, a, b) || !part(&mut self.tree, a, b) {
            return;
        }
        self.version += 1;
        let ours = self.side(a);
        let theirs = self.side(b);
        let (small, other) = if ours.len() <= theirs.len() {
            (&ours, &theirs)
        } else {
            (&theirs, &ours)
        };
        let mut lightest: Option<Weight> = None;
        for from in small {
            for to in self.set.get(from).into_iter().flatten() {
                self.visits += 1;
                if other.contains(to) {
                    let crossing = weight(self.room.as_ref(), from, to);
                    if lightest.is_none_or(|held| crossing < held) {
                        lightest = Some(crossing);
                    }
                }
            }
        }
        if let Some((_, low, high)) = lightest {
            join(&mut self.tree, &low, &high);
        }
    }

    /// The members the tree's part holding `from` reaches, itself among them.
    fn side(&mut self, from: &Key) -> BTreeSet<Key> {
        let mut seen = BTreeSet::from([*from]);
        let mut next = vec![*from];
        while let Some(at) = next.pop() {
            for far in self.tree.get(&at).into_iter().flatten() {
                self.visits += 1;
                if seen.insert(*far) {
                    next.push(*far);
                }
            }
        }
        seen
    }

    /// The tree's path from `from` to `to`, both ends included, if they are in one part.
    fn path(&mut self, from: &Key, to: &Key) -> Option<Vec<Key>> {
        let mut back: BTreeMap<Key, Key> = BTreeMap::new();
        let mut next = vec![*from];
        while let Some(at) = next.pop() {
            if at == *to {
                let mut path = vec![at];
                let mut at = at;
                while let Some(before) = back.get(&at) {
                    path.push(*before);
                    at = *before;
                }
                return Some(path);
            }
            for far in self.tree.get(&at).into_iter().flatten() {
                self.visits += 1;
                if *far != *from && !back.contains_key(far) {
                    back.insert(*far, at);
                    next.push(*far);
                }
            }
        }
        None
    }

    /// One walk from `from`: each member its tree part reaches, with the neighbour of `from` the
    /// tree's path to it leaves by (`lean/Embedded/Peer.lean`, `hops_toward`).
    pub(super) fn hops(&mut self, from: &Key) -> BTreeMap<Key, Key> {
        let mut first: BTreeMap<Key, Key> = BTreeMap::new();
        let mut next = vec![*from];
        while let Some(at) = next.pop() {
            let hop = first.get(&at).copied();
            for far in self.tree.get(&at).into_iter().flatten() {
                self.visits += 1;
                if *far == *from || first.contains_key(far) {
                    continue;
                }
                first.insert(*far, hop.unwrap_or(*far));
                next.push(*far);
            }
        }
        first
    }
}
