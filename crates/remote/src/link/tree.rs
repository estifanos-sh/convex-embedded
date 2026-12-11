//! docs/spec/sync/peers.yaml, Tree

use std::collections::{BTreeMap, BTreeSet};

use value::{Domain, Hasher};

pub(super) type Key = [u8; 32];

type Weight = (u64, Key, Key);

/// docs/spec/sync/peers.yaml, Tree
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

/// docs/spec/sync/link.yaml, Forest
const NIL: u32 = 0;

#[derive(Default)]
struct Node {
    child: [u32; 2],
    /// docs/spec/sync/link.yaml, Forest
    parent: u32,
    /// docs/spec/sync/link.yaml, Forest
    flip: bool,
    /// docs/spec/sync/link.yaml, Forest
    weight: Option<Weight>,
    /// docs/spec/sync/link.yaml, Forest
    heaviest: u32,
}

/// docs/spec/sync/link.yaml, Forest
#[derive(Default)]
struct Paths {
    nodes: Vec<Node>,
    free: Vec<u32>,
    /// docs/spec/sync/link.yaml, Forest
    stack: Vec<u32>,
    /// docs/spec/sync/link.yaml, Counted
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

    /// docs/spec/sync/link.yaml, Forest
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

    /// docs/spec/sync/link.yaml, Forest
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

    /// docs/spec/sync/link.yaml, Forest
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

    /// docs/spec/sync/link.yaml, Forest
    fn cut(&mut self, a: u32, b: u32) {
        self.evert(a);
        self.access(b);
        self.at(b).child[0] = NIL;
        self.at(a).parent = NIL;
        self.pull(b);
    }

    /// docs/spec/sync/link.yaml, Forest
    fn heaviest(&mut self, a: u32, b: u32) -> Option<Weight> {
        self.evert(a);
        self.access(b);
        let heaviest = self.get(b).heaviest;
        self.weight(heaviest)
    }
}

/// docs/spec/sync/peers.yaml, Tree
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

    /// docs/spec/sync/link.yaml, Forest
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

/// docs/spec/sync/link.yaml, Forest
#[derive(Default)]
pub(super) struct Forest {
    /// docs/spec/sync/link.yaml, Forest
    room: Option<Key>,
    set: BTreeMap<Key, BTreeSet<Key>>,
    tree: BTreeMap<Key, BTreeSet<Key>>,
    /// docs/spec/sync/link.yaml, Forest
    members: BTreeMap<Key, u32>,
    /// docs/spec/sync/link.yaml, Forest
    spans: BTreeMap<(Key, Key), u32>,
    paths: Paths,
    /// docs/spec/sync/link.yaml, Counted
    walks: u64,
    /// docs/spec/sync/link.yaml, Forest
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
    /// docs/spec/sync/link.yaml, Forest
    pub(super) fn room(room: Key) -> Self {
        Self {
            room: Some(room),
            ..Self::default()
        }
    }

    /// docs/spec/sync/link.yaml, Counted
    pub(super) const fn visits(&self) -> u64 {
        self.walks + self.paths.steps
    }

    /// docs/spec/sync/link.yaml, Forest
    pub(super) fn spans(&self, a: &Key, b: &Key) -> bool {
        self.tree.get(a).is_some_and(|near| near.contains(b))
    }

    /// docs/spec/sync/link.yaml, Forest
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

    /// docs/spec/sync/link.yaml, Forest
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

    /// docs/spec/sync/link.yaml, Forest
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

    /// docs/spec/sync/link.yaml, Forest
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

    /// docs/spec/sync/link.yaml, Forest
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

    /// docs/spec/sync/link.yaml, Forest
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
