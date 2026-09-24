//! The actor-clock trie as a persistent structure, so a clock one leaf away from a hashed one is
//! hashed along that leaf's path alone.
//!
//! It computes exactly what `checkpoint::actor_clock_root` computes over the same leaves: a
//! subtree holding one leaf is that leaf's chain at its depth, a subtree holding more is a branch
//! over both halves. Nodes are never mutated, so every version shares what it did not change.

use std::sync::Arc;

use crate::checkpoint::{actor_bit, empty_subtree, single_leaf_subtree, ActorClockLeaf, ClockRoot};
use crate::hashing::sha256;

enum Node {
    Single {
        leaf: ActorClockLeaf,
        hash: [u8; 32],
    },
    Branch {
        hash: [u8; 32],
        maximum: u64,
        left: Option<Arc<Node>>,
        right: Option<Arc<Node>>,
    },
}

fn digest(node: Option<&Arc<Node>>, depth: usize) -> ([u8; 32], u64) {
    match node.map(AsRef::as_ref) {
        None => (empty_subtree(depth), 0),
        Some(Node::Single { leaf, hash }) => (*hash, leaf.terminal_height),
        Some(Node::Branch { hash, maximum, .. }) => (*hash, *maximum),
    }
}

fn branch(depth: usize, left: Option<Arc<Node>>, right: Option<Arc<Node>>) -> Arc<Node> {
    let (left_hash, left_maximum) = digest(left.as_ref(), depth + 1);
    let (right_hash, right_maximum) = digest(right.as_ref(), depth + 1);
    let maximum = left_maximum.max(right_maximum);
    let level = u8::try_from(depth).unwrap_or(u8::MAX);
    Arc::new(Node::Branch {
        hash: sha256(&[&[1, level], &left_hash, &right_hash, &maximum.to_be_bytes()]),
        maximum,
        left,
        right,
    })
}

fn single(leaf: &ActorClockLeaf, depth: usize) -> Arc<Node> {
    Arc::new(Node::Single {
        leaf: *leaf,
        hash: single_leaf_subtree(leaf, depth),
    })
}

fn with(node: Option<&Arc<Node>>, leaf: &ActorClockLeaf, depth: usize) -> Arc<Node> {
    match node.map(AsRef::as_ref) {
        None => single(leaf, depth),
        Some(Node::Single { leaf: held, .. }) if held.actor == leaf.actor => single(leaf, depth),
        Some(Node::Single { leaf: held, .. }) => {
            let held_node = Some(single(held, depth + 1));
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
            branch(depth, left, right)
        }
        Some(Node::Branch { left, right, .. }) => {
            if actor_bit(&leaf.actor, depth) == 0 {
                branch(
                    depth,
                    Some(with(left.as_ref(), leaf, depth + 1)),
                    right.clone(),
                )
            } else {
                branch(
                    depth,
                    left.clone(),
                    Some(with(right.as_ref(), leaf, depth + 1)),
                )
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
        let (hash, maximum_height) = digest(self.0.as_ref(), 0);
        ClockRoot {
            hash,
            maximum_height,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ClockTree;
    use crate::checkpoint::{actor_clock_root, ActorClockLeaf};

    #[test]
    fn a_tree_built_leaf_by_leaf_has_the_canonical_root() {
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
        }
        assert_eq!(
            ClockTree::default().root(),
            actor_clock_root(&[]).expect("clock")
        );
    }
}
