//! docs/spec/runtime/dispatch.yaml, Readers

use std::cmp::Ordering;
use std::sync::Arc;

use storage::ColValue;

use crate::handlers::meter::End;
use crate::handlers::tracker::ReadWindow;

use super::readers::Reader;

/// docs/spec/runtime/dispatch.yaml, Readers
pub(super) struct Filed {
    pub(super) reader: Reader,
    pub(super) at: usize,
    pub(super) window: Arc<ReadWindow>,
}

/// docs/spec/runtime/dispatch.yaml, Readers
type Seat<'a> = (&'a End, Reader, usize);

impl Filed {
    fn seat(&self) -> Seat<'_> {
        (&self.window.range.lower, self.reader, self.at)
    }

    fn priority(&self) -> u32 {
        let at = u32::try_from(self.at).unwrap_or(u32::MAX);
        mix(self.reader.wrapping_mul(0x9e37_79b9).wrapping_add(at))
    }
}

struct Node {
    filed: Filed,
    left: Option<Box<Node>>,
    right: Option<Box<Node>>,
    /// docs/spec/runtime/dispatch.yaml, Readers
    reach: Arc<ReadWindow>,
}

#[derive(Default)]
pub(super) struct Intervals {
    root: Option<Box<Node>>,
}

impl Intervals {
    pub(super) const fn is_empty(&self) -> bool {
        self.root.is_none()
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    pub(super) fn add(&mut self, filed: Filed) {
        let node = Box::new(Node {
            reach: Arc::clone(&filed.window),
            filed,
            left: None,
            right: None,
        });
        self.root = Some(insert(self.root.take(), node));
    }

    pub(super) fn delete(&mut self, seat: Seat<'_>) {
        self.root = remove(self.root.take(), seat);
    }

    /// docs/spec/runtime/dispatch.yaml, Readers
    pub(super) fn stab<'a>(&'a self, key: &[ColValue], found: &mut dyn FnMut(&'a Filed)) {
        if let Some(root) = self.root.as_deref() {
            visit(root, key, found);
        }
    }
}

fn visit<'a>(node: &'a Node, key: &[ColValue], found: &mut dyn FnMut(&'a Filed)) {
    if !node.reach.range.upper.follows(key) {
        return;
    }
    if let Some(left) = node.left.as_deref() {
        visit(left, key, found);
    }
    let range = &node.filed.window.range;
    if range.lower.follows(key) {
        return;
    }
    if range.upper.follows(key) {
        found(&node.filed);
    }
    if let Some(right) = node.right.as_deref() {
        visit(right, key, found);
    }
}

/// docs/spec/runtime/dispatch.yaml, Readers
const fn mix(seat: u32) -> u32 {
    let mixed = (seat ^ (seat >> 16)).wrapping_mul(0x045d_9f3b);
    mixed.wrapping_mul(0x045d_9f3b) ^ (mixed >> 16)
}

fn update(mut node: Box<Node>) -> Box<Node> {
    let reach = [node.left.as_deref(), node.right.as_deref()]
        .into_iter()
        .flatten()
        .map(|child| &child.reach)
        .fold(&node.filed.window, |reach, child| {
            if child.range.upper > reach.range.upper {
                child
            } else {
                reach
            }
        });
    node.reach = Arc::clone(reach);
    node
}

fn insert(root: Option<Box<Node>>, node: Box<Node>) -> Box<Node> {
    let Some(mut root) = root else {
        return node;
    };
    if node.filed.seat() < root.filed.seat() {
        let left = insert(root.left.take(), node);
        let lifted = left.filed.priority() > root.filed.priority();
        root.left = Some(left);
        if lifted {
            return rotate_right(root);
        }
    } else {
        let right = insert(root.right.take(), node);
        let lifted = right.filed.priority() > root.filed.priority();
        root.right = Some(right);
        if lifted {
            return rotate_left(root);
        }
    }
    update(root)
}

fn remove(root: Option<Box<Node>>, seat: Seat<'_>) -> Option<Box<Node>> {
    let mut root = root?;
    match seat.cmp(&root.filed.seat()) {
        Ordering::Equal => return join(root.left.take(), root.right.take()),
        Ordering::Less => root.left = remove(root.left.take(), seat),
        Ordering::Greater => root.right = remove(root.right.take(), seat),
    }
    Some(update(root))
}

fn join(left: Option<Box<Node>>, right: Option<Box<Node>>) -> Option<Box<Node>> {
    match (left, right) {
        (None, other) | (other, None) => other,
        (Some(mut left), Some(mut right)) => {
            if left.filed.priority() > right.filed.priority() {
                left.right = join(left.right.take(), Some(right));
                Some(update(left))
            } else {
                right.left = join(Some(left), right.left.take());
                Some(update(right))
            }
        }
    }
}

fn rotate_right(mut node: Box<Node>) -> Box<Node> {
    let Some(mut left) = node.left.take() else {
        return node;
    };
    node.left = left.right.take();
    left.right = Some(update(node));
    update(left)
}

fn rotate_left(mut node: Box<Node>) -> Box<Node> {
    let Some(mut right) = node.right.take() else {
        return node;
    };
    node.right = right.left.take();
    right.left = Some(update(node));
    update(right)
}
