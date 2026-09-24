//! The actor clock as one persistent trie: the leaves a context names, and the hash of the
//! actor-clock root over them.
//!
//! It computes exactly what `checkpoint::actor_clock_root` computes over the same leaves: a
//! subtree holding one leaf is that leaf's chain at its depth, a subtree holding more is a branch
//! over both halves. Nodes are never mutated and each sits at one depth for life, so a version one
//! leaf away from another shares every node off that leaf's path, and a node's hash, taken once
//! when a root is first asked for, is shared too. A context held as a delta of another therefore
//! costs its changed paths in memory and, when verified, in hashing.

use std::sync::{Arc, OnceLock};

use crate::checkpoint::{actor_bit, empty_subtree, single_leaf_subtree, ActorClockLeaf, ClockRoot};
use crate::hashing::sha256;

enum Node {
    Single {
        leaf: ActorClockLeaf,
        hash: OnceLock<[u8; 32]>,
    },
    Branch {
        count: usize,
        maximum: u64,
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
}

fn digest(node: Option<&Arc<Node>>, depth: usize) -> [u8; 32] {
    match node.map(AsRef::as_ref) {
        None => empty_subtree(depth),
        Some(Node::Single { leaf, hash }) => *hash.get_or_init(|| single_leaf_subtree(leaf, depth)),
        Some(Node::Branch {
            maximum,
            hash,
            left,
            right,
            ..
        }) => *hash.get_or_init(|| {
            let level = u8::try_from(depth).unwrap_or(u8::MAX);
            sha256(&[
                &[1, level],
                &digest(left.as_ref(), depth + 1),
                &digest(right.as_ref(), depth + 1),
                &maximum.to_be_bytes(),
            ])
        }),
    }
}

fn branch(left: Option<Arc<Node>>, right: Option<Arc<Node>>) -> Arc<Node> {
    let side = |node: &Option<Arc<Node>>| {
        node.as_ref()
            .map_or((0, 0), |node| (node.count(), node.maximum()))
    };
    let ((left_count, left_maximum), (right_count, right_maximum)) = (side(&left), side(&right));
    Arc::new(Node::Branch {
        count: left_count + right_count,
        maximum: left_maximum.max(right_maximum),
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

/// One version of the trie.
#[derive(Clone, Default)]
pub(super) struct ClockTree(Option<Arc<Node>>);

impl ClockTree {
    /// This trie with `leaf` set for its actor, replacing any leaf that actor held.
    #[must_use]
    pub(super) fn with(&self, leaf: &ActorClockLeaf) -> Self {
        Self(Some(with(self.0.as_ref(), leaf, 0)))
    }

    pub(super) fn root(&self) -> ClockRoot {
        ClockRoot {
            hash: digest(self.0.as_ref(), 0),
            maximum_height: self.0.as_ref().map_or(0, |node| node.maximum()),
        }
    }

    /// The leaf `actor` holds here.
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

    pub(super) fn len(&self) -> usize {
        self.0.as_ref().map_or(0, |node| node.count())
    }

    /// Every leaf, ascending by actor.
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

#[cfg(test)]
mod tests {
    use super::ClockTree;
    use crate::checkpoint::{actor_clock_root, ActorClockLeaf};

    #[test]
    fn a_tree_built_leaf_by_leaf_has_the_canonical_root_and_leaves() {
        let mut tree = ClockTree::default();
        let mut leaves = Vec::new();
        for step in 0u64..300 {
            let mut actor = [0u8; 16];
            actor[0] = u8::try_from(step * 37 % 251).expect("byte");
            actor[15] = u8::try_from(step % 7).expect("byte");
            let leaf = ActorClockLeaf {
                actor,
                through_counter: step,
                terminal_height: step * 3 % 17,
            };
            leaves.retain(|held: &ActorClockLeaf| held.actor != actor);
            leaves.push(leaf);
            tree = tree.with(&leaf);
            assert_eq!(
                tree.root(),
                actor_clock_root(&leaves).expect("clock"),
                "step {step}"
            );
            leaves.sort_by_key(|leaf| leaf.actor);
            assert!(tree.leaves().eq(leaves.iter()), "step {step}");
            assert_eq!(tree.len(), leaves.len());
            assert_eq!(tree.get(&actor), Some(&leaf));
        }
        assert_eq!(
            ClockTree::default().root(),
            actor_clock_root(&[]).expect("clock")
        );
    }
}
