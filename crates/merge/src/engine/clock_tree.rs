//! The actor clock as one persistent trie: the leaves a context names, and the hash of the
//! actor-clock root over them.
//!
//! It computes exactly what `checkpoint::actor_clock_root` computes over the same leaves: a
//! subtree holding one leaf is that leaf's hash, a subtree holding more is a branch at the first bit
//! that splits them. Nodes are never mutated and each sits at one depth for life, so a version one
//! leaf away from another shares every node off that leaf's path, and a node's hash, taken once
//! when a root is first asked for, is shared too. A context held as a delta of another therefore
//! costs its changed paths in memory and, when verified, in hashing.

use std::sync::{Arc, OnceLock};

use crate::checkpoint::{
    actor_bit, branch_hash, empty_clock, leaf_hash, ActorClockLeaf, ClockRoot,
};

enum Node {
    Single {
        leaf: ActorClockLeaf,
        hash: OnceLock<[u8; 32]>,
    },
    Branch {
        count: usize,
        maximum: u64,
        /// The sum of every leaf's counter beneath.
        total: u128,
        hash: OnceLock<[u8; 32]>,
        left: Option<Arc<Node>>,
        right: Option<Arc<Node>>,
    },
}

impl Node {
    const fn count(&self) -> usize {
        match self {
            Self::Single { .. } => 1,
            Self::Branch { count, .. } => *count,
        }
    }

    const fn maximum(&self) -> u64 {
        match self {
            Self::Single { leaf, .. } => leaf.terminal_height,
            Self::Branch { maximum, .. } => *maximum,
        }
    }

    const fn total(&self) -> u128 {
        match self {
            Self::Single { leaf, .. } => leaf.through_counter as u128,
            Self::Branch { total, .. } => *total,
        }
    }
}

/// A branch with one empty side hashes as the side it holds: the hash is path-compressed, so only
/// a bit where both sides hold leaves branches.
fn digest(node: Option<&Arc<Node>>, depth: usize) -> [u8; 32] {
    match node.map(AsRef::as_ref) {
        None => empty_clock(),
        Some(Node::Single { leaf, hash }) => *hash.get_or_init(|| leaf_hash(leaf)),
        Some(Node::Branch {
            maximum,
            hash,
            left,
            right,
            ..
        }) => *hash.get_or_init(|| match (left, right) {
            (Some(left), Some(right)) => branch_hash(
                depth,
                &digest(Some(left), depth + 1),
                &digest(Some(right), depth + 1),
                *maximum,
            ),
            (Some(only), None) | (None, Some(only)) => digest(Some(only), depth + 1),
            (None, None) => empty_clock(),
        }),
    }
}

fn branch(left: Option<Arc<Node>>, right: Option<Arc<Node>>) -> Arc<Node> {
    let side = |node: &Option<Arc<Node>>| {
        node.as_ref().map_or((0, 0, 0), |node| {
            (node.count(), node.maximum(), node.total())
        })
    };
    let ((left_count, left_maximum, left_total), (right_count, right_maximum, right_total)) =
        (side(&left), side(&right));
    Arc::new(Node::Branch {
        count: left_count + right_count,
        maximum: left_maximum.max(right_maximum),
        total: left_total + right_total,
        hash: OnceLock::new(),
        left,
        right,
    })
}

fn single(leaf: &ActorClockLeaf) -> Arc<Node> {
    Arc::new(Node::Single {
        leaf: *leaf,
        hash: OnceLock::new(),
    })
}

fn with(node: Option<&Arc<Node>>, leaf: &ActorClockLeaf, depth: usize) -> Arc<Node> {
    match node.map(AsRef::as_ref) {
        None => single(leaf),
        Some(Node::Single { leaf: held, .. }) if held.actor == leaf.actor => single(leaf),
        Some(Node::Single { leaf: held, .. }) => {
            let held_node = Some(single(held));
            let (mut left, mut right) = if actor_bit(&held.actor, depth) == 0 {
                (held_node, None)
            } else {
                (None, held_node)
            };
            if actor_bit(&leaf.actor, depth) == 0 {
                left = Some(with(left.as_ref(), leaf, depth + 1));
            } else {
                right = Some(with(right.as_ref(), leaf, depth + 1));
            }
            branch(left, right)
        }
        Some(Node::Branch { left, right, .. }) => {
            if actor_bit(&leaf.actor, depth) == 0 {
                branch(Some(with(left.as_ref(), leaf, depth + 1)), right.clone())
            } else {
                branch(left.clone(), Some(with(right.as_ref(), leaf, depth + 1)))
            }
        }
    }
}

/// Whether two nodes are known equal without walking them: one node, or two whose hashes are both
/// already taken and agree.
fn known_equal(left: &Arc<Node>, right: &Arc<Node>) -> bool {
    Arc::ptr_eq(left, right)
        || matches!((hash_of(left), hash_of(right)), (Some(left), Some(right)) if left == right)
}

fn hash_of(node: &Node) -> Option<[u8; 32]> {
    match node {
        Node::Single { hash, .. } | Node::Branch { hash, .. } => hash.get().copied(),
    }
}

fn find(
    mut node: Option<&Arc<Node>>,
    actor: &[u8; 16],
    mut depth: usize,
) -> Option<ActorClockLeaf> {
    loop {
        match node?.as_ref() {
            Node::Single { leaf, .. } => return (leaf.actor == *actor).then_some(*leaf),
            Node::Branch { left, right, .. } => {
                node = if actor_bit(actor, depth) == 0 {
                    left
                } else {
                    right
                }
                .as_ref();
                depth += 1;
            }
        }
    }
}

/// The one leaf of a node holding exactly one.
fn sole(mut node: &Arc<Node>) -> Option<ActorClockLeaf> {
    loop {
        match node.as_ref() {
            Node::Single { leaf, .. } => return Some(*leaf),
            Node::Branch {
                count: 1,
                left,
                right,
                ..
            } => {
                node = left.as_ref().or(right.as_ref())?;
            }
            Node::Branch { .. } => return None,
        }
    }
}

/// Whether every leaf under `small` is held under `large` through at least its counter.
fn within(
    small: Option<&Arc<Node>>,
    large: Option<&Arc<Node>>,
    depth: usize,
    visited: &mut usize,
) -> bool {
    let Some(small) = small else {
        return true;
    };
    let Some(large) = large else {
        return false;
    };
    if known_equal(small, large) {
        return true;
    }
    *visited += 1;
    match (small.as_ref(), large.as_ref()) {
        (Node::Branch { count, .. }, Node::Single { .. }) if *count > 1 => false,
        (
            Node::Branch {
                left: small_left,
                right: small_right,
                ..
            },
            Node::Branch { left, right, .. },
        ) => {
            within(small_left.as_ref(), left.as_ref(), depth + 1, visited)
                && within(small_right.as_ref(), right.as_ref(), depth + 1, visited)
        }
        _ => sole(small).is_some_and(|leaf| {
            find(Some(large), &leaf.actor, depth)
                .is_some_and(|held| held.through_counter >= leaf.through_counter)
        }),
    }
}

/// Whether two nodes hold the same leaves.
fn same(left: Option<&Arc<Node>>, right: Option<&Arc<Node>>, visited: &mut usize) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(left), Some(right)) => {
            if known_equal(left, right) {
                return true;
            }
            *visited += 1;
            if left.count() != right.count() || left.maximum() != right.maximum() {
                return false;
            }
            match (left.as_ref(), right.as_ref()) {
                (
                    Node::Branch {
                        left: a, right: b, ..
                    },
                    Node::Branch {
                        left: c, right: d, ..
                    },
                ) => same(a.as_ref(), c.as_ref(), visited) && same(b.as_ref(), d.as_ref(), visited),
                _ => sole(left) == sole(right),
            }
        }
        _ => false,
    }
}

/// The leaves under `node` that `base` does not hold as they are, at most `limit` of them.
fn changes(
    node: Option<&Arc<Node>>,
    base: Option<&Arc<Node>>,
    depth: usize,
    limit: usize,
    out: &mut Vec<ActorClockLeaf>,
) -> bool {
    let Some(node) = node else {
        return true;
    };
    if let Some(base) = base {
        if known_equal(node, base) {
            return true;
        }
    }
    match (node.as_ref(), base.map(AsRef::as_ref)) {
        (
            Node::Branch { left, right, .. },
            Some(Node::Branch {
                left: base_left,
                right: base_right,
                ..
            }),
        ) => {
            changes(left.as_ref(), base_left.as_ref(), depth + 1, limit, out)
                && changes(right.as_ref(), base_right.as_ref(), depth + 1, limit, out)
        }
        (Node::Branch { left, right, .. }, _) => {
            changes(left.as_ref(), base, depth + 1, limit, out)
                && changes(right.as_ref(), base, depth + 1, limit, out)
        }
        (Node::Single { leaf, .. }, _) => {
            if base.and_then(|base| find(Some(base), &leaf.actor, depth)) != Some(*leaf) {
                out.push(*leaf);
            }
            out.len() <= limit
        }
    }
}

/// One version of the trie.
#[derive(Clone, Default)]
#[cfg_attr(feature = "testkit", visibility::make(pub))]
pub(super) struct ClockTree(Option<Arc<Node>>);

impl ClockTree {
    /// This trie with `leaf` set for its actor, replacing any leaf that actor held.
    #[must_use]
    #[cfg_attr(feature = "testkit", visibility::make(pub))]
    pub(super) fn with(&self, leaf: &ActorClockLeaf) -> Self {
        Self(Some(with(self.0.as_ref(), leaf, 0)))
    }

    #[must_use]
    #[cfg_attr(feature = "testkit", visibility::make(pub))]
    pub(super) fn root(&self) -> ClockRoot {
        ClockRoot {
            hash: digest(self.0.as_ref(), 0),
            maximum_height: self.0.as_ref().map_or(0, |node| node.maximum()),
        }
    }

    /// The leaf `actor` holds here.
    #[must_use]
    #[cfg_attr(feature = "testkit", visibility::make(pub))]
    pub(super) fn get(&self, actor: &[u8; 16]) -> Option<&ActorClockLeaf> {
        let mut node = self.0.as_ref()?;
        let mut depth = 0;
        loop {
            match node.as_ref() {
                Node::Single { leaf, .. } => return (leaf.actor == *actor).then_some(leaf),
                Node::Branch { left, right, .. } => {
                    node = if actor_bit(actor, depth) == 0 {
                        left
                    } else {
                        right
                    }
                    .as_ref()?;
                    depth += 1;
                }
            }
        }
    }

    #[must_use]
    #[cfg_attr(
        feature = "testkit",
        expect(
            clippy::len_without_is_empty,
            reason = "public only to tests/ through the testkit feature"
        )
    )]
    #[cfg_attr(feature = "testkit", visibility::make(pub))]
    pub(super) fn len(&self) -> usize {
        self.0.as_ref().map_or(0, |node| node.count())
    }

    /// The sum of every leaf's counter: for two tries one holds pointwise below the other, equal
    /// totals and lengths are equal tries, read without walking either.
    #[must_use]
    pub(super) fn total(&self) -> u128 {
        self.0.as_ref().map_or(0, |node| node.total())
    }

    /// The greatest terminal height among the leaves.
    #[must_use]
    pub(super) fn maximum(&self) -> u64 {
        self.0.as_ref().map_or(0, |node| node.maximum())
    }

    /// A leaf at the greatest height: the group placed highest.
    #[must_use]
    pub(super) fn highest(&self) -> Option<ActorClockLeaf> {
        let mut node = self.0.as_ref()?;
        loop {
            match node.as_ref() {
                Node::Single { leaf, .. } => return Some(*leaf),
                Node::Branch {
                    maximum,
                    left,
                    right,
                    ..
                } => {
                    node = [left, right]
                        .into_iter()
                        .flatten()
                        .find(|child| child.maximum() == *maximum)?;
                }
            }
        }
    }

    /// Whether every leaf here is held by `other` through at least its counter, counting the
    /// nodes compared; subtrees the two share are skipped.
    pub(super) fn within(&self, other: &Self, visited: &mut usize) -> bool {
        within(self.0.as_ref(), other.0.as_ref(), 0, visited)
    }

    /// Whether this trie holds exactly the leaves `other` does, counting the nodes compared.
    pub(super) fn same(&self, other: &Self, visited: &mut usize) -> bool {
        same(self.0.as_ref(), other.0.as_ref(), visited)
    }

    /// The leaves here that `base` does not hold as they are, ascending by actor; `None` when
    /// there are more than `limit`. Subtrees the two share are skipped.
    pub(super) fn changes(&self, base: &Self, limit: usize) -> Option<Vec<ActorClockLeaf>> {
        let mut out = Vec::new();
        changes(self.0.as_ref(), base.0.as_ref(), 0, limit, &mut out).then_some(out)
    }

    /// Every leaf, ascending by actor.
    #[cfg_attr(feature = "testkit", visibility::make(pub))]
    pub(super) fn leaves(&self) -> impl Iterator<Item = &ActorClockLeaf> {
        let mut stack: Vec<&Arc<Node>> = self.0.iter().collect();
        std::iter::from_fn(move || loop {
            match stack.pop()?.as_ref() {
                Node::Single { leaf, .. } => return Some(leaf),
                Node::Branch { left, right, .. } => {
                    stack.extend(right.iter());
                    stack.extend(left.iter());
                }
            }
        })
    }
}

/// The branch bodies a store files under their hashes, and the subtrees already opened from them
/// at each depth, so tries that share a stored subtree share its nodes here too.
#[derive(Default)]
pub(super) struct Stored<'a> {
    bodies: crate::hash::HashMap<[u8; 32], &'a [u8]>,
    opened: crate::hash::HashMap<([u8; 32], usize), Arc<Node>>,
    /// Stored nodes opened: the work an install spends on the clock.
    pub(super) visits: usize,
}

impl<'a> Stored<'a> {
    /// A store of `bodies`, each a branch's bit and its two children's summaries, filed under
    /// the branch hash they digest to; `None` when one does not spell a branch.
    pub(super) fn new(bodies: impl IntoIterator<Item = &'a [u8]>) -> Option<Self> {
        let mut stored = Self::default();
        for body in bodies {
            let mut reader = crate::bytes::Reader::new(body);
            let at = usize::from(reader.byte()?);
            let left = summary(&mut reader)?;
            let right = summary(&mut reader)?;
            if !reader.rest().is_empty() {
                return None;
            }
            let hash = branch_hash(
                at,
                &left.hash(),
                &right.hash(),
                left.maximum().max(right.maximum()),
            );
            stored.bodies.insert(hash, body);
        }
        Some(stored)
    }
}

/// A stored summary: a leaf whole, or a branch by its bit, hash and the actor beneath it.
enum Summary {
    Leaf(ActorClockLeaf),
    Branch {
        at: usize,
        hash: [u8; 32],
        actor: [u8; 16],
        maximum: u64,
    },
}

impl Summary {
    fn hash(&self) -> [u8; 32] {
        match self {
            Self::Leaf(leaf) => leaf_hash(leaf),
            Self::Branch { hash, .. } => *hash,
        }
    }

    const fn maximum(&self) -> u64 {
        match self {
            Self::Leaf(leaf) => leaf.terminal_height,
            Self::Branch { maximum, .. } => *maximum,
        }
    }
}

fn summary(reader: &mut crate::bytes::Reader<'_>) -> Option<Summary> {
    let actor = |reader: &mut crate::bytes::Reader<'_>| -> Option<[u8; 16]> {
        reader.take(16)?.try_into().ok()
    };
    match reader.byte()? {
        0x00 => {
            let actor = actor(reader)?;
            Some(Summary::Leaf(ActorClockLeaf {
                actor,
                through_counter: reader.vu64().ok()?,
                terminal_height: reader.vu64().ok()?,
            }))
        }
        0x01 => {
            let at = usize::from(reader.byte()?);
            let hash = reader.take(32)?.try_into().ok()?;
            let actor = actor(reader)?;
            let maximum = reader.vu64().ok()?;
            reader.vu64().ok()?;
            reader.vu64().ok()?;
            Some(Summary::Branch {
                at,
                hash,
                actor,
                maximum,
            })
        }
        _ => None,
    }
}

/// The subtree a stored summary names, opened at `depth`: the branches a path-compressed store
/// skips are the single-sided branches this trie keeps on the way to the bit where it splits.
fn open(node: &Summary, depth: usize, stored: &mut Stored<'_>) -> Option<Arc<Node>> {
    let (at, hash, actor) = match node {
        Summary::Leaf(leaf) => return Some(single(leaf)),
        Summary::Branch {
            at, hash, actor, ..
        } => (*at, *hash, *actor),
    };
    if depth > at {
        return None;
    }
    if let Some(opened) = stored.opened.get(&(hash, depth)) {
        return Some(Arc::clone(opened));
    }
    let node = if depth < at {
        let child = open(node, depth + 1, stored);
        if actor_bit(&actor, depth) == 0 {
            branch(child, None)
        } else {
            branch(None, child)
        }
    } else {
        stored.visits += 1;
        let body = *stored.bodies.get(&hash)?;
        let mut reader = crate::bytes::Reader::new(body);
        if usize::from(reader.byte()?) != at {
            return None;
        }
        let left = summary(&mut reader)?;
        let right = summary(&mut reader)?;
        if !reader.rest().is_empty() {
            return None;
        }
        let left = open(&left, at + 1, stored)?;
        let right = open(&right, at + 1, stored)?;
        branch(Some(left), Some(right))
    };
    stored.opened.insert((hash, depth), Arc::clone(&node));
    Some(node)
}

/// A subtree as a stored summary names it: its one leaf, or the branch at the first bit where its
/// leaves split, which the in-memory trie reaches through single-sided branches the store skips.
enum Stood<'a> {
    Leaf(&'a ActorClockLeaf),
    Split {
        at: usize,
        node: &'a Arc<Node>,
        left: &'a Arc<Node>,
        right: &'a Arc<Node>,
    },
}

fn stood(mut node: &Arc<Node>, mut depth: usize) -> Option<Stood<'_>> {
    loop {
        match node.as_ref() {
            Node::Single { leaf, .. } => return Some(Stood::Leaf(leaf)),
            Node::Branch {
                left: Some(left),
                right: Some(right),
                ..
            } => {
                return Some(Stood::Split {
                    at: depth,
                    node,
                    left,
                    right,
                })
            }
            Node::Branch {
                left: Some(only),
                right: None,
                ..
            }
            | Node::Branch {
                left: None,
                right: Some(only),
                ..
            } => {
                node = only;
                depth += 1;
            }
            Node::Branch {
                left: None,
                right: None,
                ..
            } => return None,
        }
    }
}

/// The actor of the leftmost leaf beneath `node`, which a stored branch summary names.
fn leftmost(mut node: &Arc<Node>) -> Option<[u8; 16]> {
    loop {
        match node.as_ref() {
            Node::Single { leaf, .. } => return Some(leaf.actor),
            Node::Branch { left, right, .. } => node = left.as_ref().or(right.as_ref())?,
        }
    }
}

/// A summary as `encodeSummary` in `packages/embedded/src/merge/clock.ts` writes it.
fn write_summary(stood: &Stood<'_>, out: &mut Vec<u8>) -> Option<()> {
    match stood {
        Stood::Leaf(leaf) => {
            out.push(0x00);
            out.extend_from_slice(&leaf.actor);
            crate::bytes::write_varint(leaf.through_counter, out);
            crate::bytes::write_varint(leaf.terminal_height, out);
        }
        Stood::Split { at, node, .. } => {
            out.push(0x01);
            out.push(u8::try_from(*at).ok()?);
            out.extend_from_slice(&digest(Some(node), *at));
            out.extend_from_slice(&leftmost(node)?);
            crate::bytes::write_varint(node.maximum(), out);
            crate::bytes::write_varint(u64::try_from(node.count()).ok()?, out);
            crate::bytes::write_varint(u64::try_from(node.total()).ok()?, out);
        }
    }
    Some(())
}

impl ClockTree {
    /// This trie as a store files it: its root's summary, and the body of every branch beneath, as
    /// `Paths.encode` in `packages/embedded/src/merge/clock.ts` writes them, so a learner opens it
    /// from the bytes the deployment would have filed. `None` for a trie no store can spell.
    #[must_use]
    #[cfg_attr(feature = "testkit", visibility::make(pub))]
    pub(super) fn stored_form(&self) -> Option<(Vec<u8>, Vec<Vec<u8>>)> {
        let Some(root) = self.0.as_ref() else {
            return Some((Vec::new(), Vec::new()));
        };
        let top = stood(root, 0)?;
        let mut summary = Vec::new();
        write_summary(&top, &mut summary)?;
        let mut bodies = Vec::new();
        let mut stack = vec![top];
        while let Some(next) = stack.pop() {
            if let Stood::Split {
                at, left, right, ..
            } = next
            {
                let left = stood(left, at + 1)?;
                let right = stood(right, at + 1)?;
                let mut body = vec![u8::try_from(at).ok()?];
                write_summary(&left, &mut body)?;
                write_summary(&right, &mut body)?;
                bodies.push(body);
                stack.push(left);
                stack.push(right);
            }
        }
        Some((summary, bodies))
    }

    /// The trie a stored summary names, its branches opened from `stored`; `None` when a body it
    /// reaches is not stored or does not spell a branch. The caller checks the root it digests to.
    pub(super) fn stored(bytes: &[u8], stored: &mut Stored<'_>) -> Option<Self> {
        if bytes.is_empty() {
            return Some(Self(None));
        }
        let mut reader = crate::bytes::Reader::new(bytes);
        let node = summary(&mut reader)?;
        if !reader.rest().is_empty() {
            return None;
        }
        Some(Self(Some(open(&node, 0, stored)?)))
    }
}
