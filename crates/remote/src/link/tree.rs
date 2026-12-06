//! docs/spec/sync/peers.yaml, Tree: the minimum spanning forest of the session's open links under
//! `fnv(min(a, b), max(a, b))`, ties broken by the keys, so every end holding one link set holds
//! one tree. A note moves at most one link of the set, so the forest is kept as each link joins or
//! leaves it, never recomputed whole: a joining link replaces the heaviest tree link on the cycle
//! it closes when it is lighter, a leaving tree link is replaced by the lightest link across the
//! cut it opens, and with no ties that is the forest Kruskal's gives the set
//! (`lean/Embedded/Peer.lean`, `kept_kruskal`). The forest is held as link-cut trees, so a joining
//! link finds the heaviest link on its cycle in an amortized logarithm of its part; a leaving tree
//! link walks the smaller of the two sides it leaves, the sides walked in turn.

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

/// No node: the link-cut forest's node 0, never a member's or a link's.
const NIL: u32 = 0;

#[derive(Default)]
struct Node {
    child: [u32; 2],
    /// The splay parent, or for a splay tree's root the path parent.
    parent: u32,
    /// The splay subtree's order is reversed, not yet pushed to its children.
    flip: bool,
    /// The link this node stands for, none for a member.
    weight: Option<Weight>,
    /// The node of the heaviest link in the splay subtree, `NIL` for none.
    heaviest: u32,
}

/// Sleator and Tarjan's link-cut trees over the tree's members and links, each link a node of its
/// own between its ends, so the heaviest link on a path is one splay subtree's maximum and each
/// operation costs an amortized logarithm of the part it touches.
#[derive(Default)]
struct Paths {
    nodes: Vec<Node>,
    free: Vec<u32>,
    /// Scratch for [`Self::splay`]'s push from the splay root down.
    stack: Vec<u32>,
    /// The rotations, path switches and descents taken, for the gates.
    steps: u64,
}

impl Paths {
    fn node(&mut self, weight: Option<Weight>) -> u32 {
        if self.nodes.is_empty() {
            self.nodes.push(Node::default());
        }
        let at = self.free.pop().unwrap_or_else(|| {
            self.nodes.push(Node::default());
            u32::try_from(self.nodes.len() - 1).unwrap_or(NIL)
        });
        let heaviest = if weight.is_some() { at } else { NIL };
        self.nodes[at as usize] = Node {
            weight,
            heaviest,
            ..Node::default()
        };
        at
    }

    fn release(&mut self, at: u32) {
        if at != NIL {
            self.free.push(at);
        }
    }

    fn get(&self, at: u32) -> &Node {
        &self.nodes[at as usize]
    }

    fn at(&mut self, at: u32) -> &mut Node {
        &mut self.nodes[at as usize]
    }

    fn weight(&self, at: u32) -> Option<Weight> {
        if at == NIL { None } else { self.get(at).weight }
    }

    /// Whether `at` is its splay tree's root.
    fn top(&self, at: u32) -> bool {
        let up = self.get(at).parent;
        up == NIL || !self.get(up).child.contains(&at)
    }

    fn push(&mut self, at: u32) {
        if !self.get(at).flip {
            return;
        }
        let node = self.at(at);
        node.flip = false;
        node.child.swap(0, 1);
        let child = node.child;
        for below in child {
            if below != NIL {
                self.at(below).flip ^= true;
            }
        }
    }

    fn heavier(&self, a: u32, b: u32) -> u32 {
        match (self.weight(a), self.weight(b)) {
            (Some(x), Some(y)) if y > x => b,
            (Some(_), _) => a,
            _ => b,
        }
    }

    fn pull(&mut self, at: u32) {
        let node = self.get(at);
        let own = if node.weight.is_some() { at } else { NIL };
        let [left, right] = node.child;
        let heaviest = self.heavier(
            self.heavier(own, self.get(left).heaviest),
            self.get(right).heaviest,
        );
        self.at(at).heaviest = heaviest;
    }

    fn rotate(&mut self, at: u32) {
        self.steps += 1;
        let up = self.get(at).parent;
        let above = self.get(up).parent;
        let side = usize::from(self.get(up).child[1] == at);
        let inner = self.get(at).child[side ^ 1];
        if !self.top(up) {
            let upper = usize::from(self.get(above).child[1] == up);
            self.at(above).child[upper] = at;
        }
        self.at(at).parent = above;
        self.at(up).child[side] = inner;
        if inner != NIL {
            self.at(inner).parent = up;
        }
        self.at(at).child[side ^ 1] = up;
        self.at(up).parent = at;
        self.pull(up);
        self.pull(at);
    }

    fn splay(&mut self, at: u32) {
        let mut stack = std::mem::take(&mut self.stack);
        stack.push(at);
        let mut walk = at;
        while !self.top(walk) {
            walk = self.get(walk).parent;
            stack.push(walk);
        }
        while let Some(node) = stack.pop() {
            self.push(node);
        }
        self.stack = stack;
        while !self.top(at) {
            let up = self.get(at).parent;
            if !self.top(up) {
                let above = self.get(up).parent;
                let line = (self.get(above).child[0] == up) == (self.get(up).child[0] == at);
                self.rotate(if line { up } else { at });
            }
            self.rotate(at);
        }
    }

    /// Makes the path from `at`'s root to `at` one splay tree, `at` its root.
    fn access(&mut self, at: u32) {
        let mut below = NIL;
        let mut walk = at;
        while walk != NIL {
            self.steps += 1;
            self.splay(walk);
            self.at(walk).child[1] = below;
            self.pull(walk);
            below = walk;
            walk = self.get(walk).parent;
        }
        self.splay(at);
    }

    /// Makes `at` its tree's root.
    fn evert(&mut self, at: u32) {
        self.access(at);
        self.at(at).flip ^= true;
    }

    fn root(&mut self, at: u32) -> u32 {
        self.access(at);
        let mut walk = at;
        loop {
            self.push(walk);
            let left = self.get(walk).child[0];
            if left == NIL {
                break;
            }
            self.steps += 1;
            walk = left;
        }
        self.splay(walk);
        walk
    }

    fn link(&mut self, a: u32, b: u32) {
        self.evert(a);
        self.at(a).parent = b;
    }

    /// Cuts the tree edge `a`-`b`, which must be one.
    fn cut(&mut self, a: u32, b: u32) {
        self.evert(a);
        self.access(b);
        self.at(b).child[0] = NIL;
        self.at(a).parent = NIL;
        self.pull(b);
    }

    /// The heaviest link on the path `a`-`b`, which must be in one tree.
    fn heaviest(&mut self, a: u32, b: u32) -> Option<Weight> {
        self.evert(a);
        self.access(b);
        let heaviest = self.get(b).heaviest;
        self.weight(heaviest)
    }
}

/// A walk of one side of a cut tree link, a step at a time, so the two sides walk in turn and the
/// smaller one ends the walk (docs/spec/sync/peers.yaml, Tree).
struct Side {
    seen: BTreeSet<Key>,
    next: Vec<Key>,
}

impl Side {
    fn new(from: &Key) -> Self {
        Self {
            seen: BTreeSet::from([*from]),
            next: vec![*from],
        }
    }

    /// Visits one member, answering whether the side is walked whole.
    fn step(&mut self, tree: &BTreeMap<Key, BTreeSet<Key>>, visits: &mut u64) -> bool {
        let Some(at) = self.next.pop() else {
            return true;
        };
        for far in tree.get(&at).into_iter().flatten() {
            *visits += 1;
            if self.seen.insert(*far) {
                self.next.push(*far);
            }
        }
        false
    }
}

/// The link set and its spanning forest, each as every member's neighbours, and the forest as
/// link-cut trees, so a link that closes a cycle finds the heaviest link on it in a logarithm of
/// the part.
#[derive(Default)]
pub(super) struct Forest {
    /// The room whose finger links the set holds, none in a principal's session.
    room: Option<Key>,
    set: BTreeMap<Key, BTreeSet<Key>>,
    tree: BTreeMap<Key, BTreeSet<Key>>,
    /// Each member of the set's node in `paths`.
    members: BTreeMap<Key, u32>,
    /// Each tree link's node in `paths`, by its low and high key.
    spans: BTreeMap<(Key, Key), u32>,
    paths: Paths,
    /// The members and links the side and hop walks visited.
    walks: u64,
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

fn ends(a: &Key, b: &Key) -> (Key, Key) {
    if a <= b { (*a, *b) } else { (*b, *a) }
}

impl Forest {
    /// The forest of room `room`'s finger links.
    pub(super) fn room(room: Key) -> Self {
        Self {
            room: Some(room),
            ..Self::default()
        }
    }

    /// The members and links the forest's walks visited, and the link-cut trees' steps, for the
    /// gates (docs/spec/principles.yaml, Cost).
    pub(super) const fn visits(&self) -> u64 {
        self.walks + self.paths.steps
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

    fn member(&mut self, key: &Key) -> u32 {
        if let Some(at) = self.members.get(key) {
            return *at;
        }
        let at = self.paths.node(None);
        self.members.insert(*key, at);
        at
    }

    /// A member that left the set leaves the link-cut forest, where it stands alone.
    fn forget(&mut self, key: &Key) {
        if !self.set.contains_key(key)
            && let Some(at) = self.members.remove(key)
        {
            self.paths.release(at);
        }
    }

    fn span(&mut self, weight: Weight) {
        let (_, low, high) = weight;
        join(&mut self.tree, &low, &high);
        let (a, b) = (self.member(&low), self.member(&high));
        let at = self.paths.node(Some(weight));
        self.paths.link(a, at);
        self.paths.link(at, b);
        self.spans.insert((low, high), at);
    }

    fn unspan(&mut self, low: &Key, high: &Key) -> bool {
        let Some(at) = self.spans.remove(&(*low, *high)) else {
            return false;
        };
        part(&mut self.tree, low, high);
        let (a, b) = (self.member(low), self.member(high));
        self.paths.cut(a, at);
        self.paths.cut(at, b);
        self.paths.release(at);
        true
    }

    /// The link `a`-`b` joins the set: it joins the tree when its ends are in two parts, and
    /// otherwise replaces the heaviest link on the cycle it closes when it is lighter.
    pub(super) fn insert(&mut self, a: &Key, b: &Key) {
        if a == b || !join(&mut self.set, a, b) {
            return;
        }
        let weight = weight(self.room.as_ref(), a, b);
        let (x, y) = (self.member(a), self.member(b));
        if self.paths.root(x) != self.paths.root(y) {
            self.span(weight);
            self.version += 1;
            return;
        }
        if let Some((_, low, high)) = self
            .paths
            .heaviest(x, y)
            .filter(|heaviest| weight < *heaviest)
        {
            self.unspan(&low, &high);
            self.span(weight);
            self.version += 1;
        }
    }

    /// The link `a`-`b` leaves the set: a tree link is replaced by the lightest link across the
    /// cut it opens, found among the links of the smaller side, the two sides walked in turn.
    pub(super) fn remove(&mut self, a: &Key, b: &Key) {
        if !part(&mut self.set, a, b) {
            return;
        }
        let (low, high) = ends(a, b);
        if self.unspan(&low, &high) {
            self.version += 1;
            let small = self.smaller(a, b);
            let mut lightest: Option<Weight> = None;
            for from in &small {
                for to in self.set.get(from).into_iter().flatten() {
                    self.walks += 1;
                    if !small.contains(to) {
                        let crossing = weight(self.room.as_ref(), from, to);
                        if lightest.is_none_or(|held| crossing < held) {
                            lightest = Some(crossing);
                        }
                    }
                }
            }
            if let Some(lightest) = lightest {
                self.span(lightest);
            }
        }
        self.forget(a);
        self.forget(b);
    }

    /// The members of the smaller of the tree's parts holding `a` and `b`.
    fn smaller(&mut self, a: &Key, b: &Key) -> BTreeSet<Key> {
        let mut ours = Side::new(a);
        let mut theirs = Side::new(b);
        loop {
            if ours.step(&self.tree, &mut self.walks) {
                return ours.seen;
            }
            if theirs.step(&self.tree, &mut self.walks) {
                return theirs.seen;
            }
        }
    }

    /// One walk from `from`: each member its tree part reaches, with the neighbour of `from` the
    /// tree's path to it leaves by (`lean/Embedded/Peer.lean`, `hops_toward`).
    pub(super) fn hops(&mut self, from: &Key) -> BTreeMap<Key, Key> {
        let mut first: BTreeMap<Key, Key> = BTreeMap::new();
        let mut next = vec![*from];
        while let Some(at) = next.pop() {
            let hop = first.get(&at).copied();
            for far in self.tree.get(&at).into_iter().flatten() {
                self.walks += 1;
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
