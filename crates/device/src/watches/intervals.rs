//! Ranges over index keys and the readers filed under them, so a written row's key reaches the
//! readers whose range holds it in a logarithmic factor of their number plus those it reaches: a
//! treap ordered by lower end, each node knowing the highest upper end beneath it.

use std::cmp::Ordering;

use storage::ColValue;

use super::order;

/// One end of a range: a key prefix and the side of every key extending it that the end stands
/// on. A lower end that includes its prefix stands before every key extending it, one that
/// excludes it after them all; an upper end the other way round. An end never equals a key, so a
/// key is inside a range or outside it. The empty prefix stands before every key, or after them
/// all: an unbounded end.
#[derive(Clone, Debug)]
pub(crate) struct End {
    pub(crate) key: Vec<ColValue>,
    pub(crate) after: bool,
}

impl End {
    pub(crate) const fn first() -> Self {
        Self {
            key: Vec::new(),
            after: false,
        }
    }

    pub(crate) const fn last() -> Self {
        Self {
            key: Vec::new(),
            after: true,
        }
    }

    /// Whether this end stands after `key`.
    pub(crate) fn follows(&self, key: &[ColValue]) -> bool {
        for (at, part) in self.key.iter().enumerate() {
            let held = key.get(at).unwrap_or(&ColValue::Undefined);
            match order::compare(part, held) {
                Ordering::Equal => {}
                compared => return compared == Ordering::Greater,
            }
        }
        self.after
    }

    /// Where this end stands against `other`: ends with equal keys and sides compare equal.
    fn compare(&self, other: &Self) -> Ordering {
        for (left, right) in self.key.iter().zip(&other.key) {
            match order::compare(left, right) {
                Ordering::Equal => {}
                compared => return compared,
            }
        }
        match self.key.len().cmp(&other.key.len()) {
            Ordering::Less => side(self.after),
            Ordering::Greater => side(other.after).reverse(),
            Ordering::Equal => self.after.cmp(&other.after),
        }
    }
}

fn side(after: bool) -> Ordering {
    if after {
        Ordering::Greater
    } else {
        Ordering::Less
    }
}

struct Node<T> {
    lower: End,
    upper: End,
    reader: T,
    id: u64,
    priority: u32,
    left: Option<Box<Node<T>>>,
    right: Option<Box<Node<T>>>,
    /// The highest upper end in the subtree.
    reach: End,
}

pub(crate) struct Intervals<T> {
    root: Option<Box<Node<T>>>,
    next: u64,
    len: usize,
}

impl<T> Default for Intervals<T> {
    fn default() -> Self {
        Self {
            root: None,
            next: 0,
            len: 0,
        }
    }
}

impl<T> Intervals<T> {
    pub(crate) const fn len(&self) -> usize {
        self.len
    }

    /// Files `reader` under `[lower, upper]`; the id returned removes it.
    pub(crate) fn add(&mut self, reader: T, lower: Option<End>, upper: Option<End>) -> u64 {
        self.next += 1;
        let upper = upper.unwrap_or_else(End::last);
        let node = Box::new(Node {
            lower: lower.unwrap_or_else(End::first),
            reach: upper.clone(),
            upper,
            reader,
            id: self.next,
            priority: mix(self.next),
            left: None,
            right: None,
        });
        let id = node.id;
        self.root = Some(insert(self.root.take(), node));
        self.len += 1;
        id
    }

    pub(crate) fn delete(&mut self, id: u64, lower: Option<&End>) {
        let first = End::first();
        let lower = lower.unwrap_or(&first);
        let (root, removed) = remove(self.root.take(), id, lower);
        self.root = root;
        if removed {
            self.len -= 1;
        }
    }

    /// Calls `found` with every reader whose range holds `key`.
    pub(crate) fn stab<'a>(&'a self, key: &[ColValue], found: &mut dyn FnMut(&'a T)) {
        let mut pending: Vec<&'a Node<T>> = self.root.as_deref().into_iter().collect();
        while let Some(node) = pending.pop() {
            if !node.reach.follows(key) {
                continue;
            }
            if let Some(left) = node.left.as_deref() {
                pending.push(left);
            }
            if node.lower.follows(key) {
                continue;
            }
            if node.upper.follows(key) {
                found(&node.reader);
            }
            if let Some(right) = node.right.as_deref() {
                pending.push(right);
            }
        }
    }
}

/// A deterministic priority: the id's bits mixed, so the treap's shape is a function of ids.
fn mix(id: u64) -> u32 {
    let id = u32::try_from(id & u64::from(u32::MAX)).unwrap_or(u32::MAX);
    let mixed = (id ^ (id >> 16)).wrapping_mul(0x045d_9f3b);
    mixed.wrapping_mul(0x045d_9f3b) ^ (mixed >> 16)
}

fn before<T>(lower: &End, id: u64, node: &Node<T>) -> bool {
    match lower.compare(&node.lower) {
        Ordering::Equal => id < node.id,
        compared => compared == Ordering::Less,
    }
}

fn update<T>(mut node: Box<Node<T>>) -> Box<Node<T>> {
    let mut reach = node.upper.clone();
    for child in [node.left.as_deref(), node.right.as_deref()]
        .into_iter()
        .flatten()
    {
        if child.reach.compare(&reach) == Ordering::Greater {
            reach = child.reach.clone();
        }
    }
    node.reach = reach;
    node
}

fn insert<T>(root: Option<Box<Node<T>>>, node: Box<Node<T>>) -> Box<Node<T>> {
    let Some(mut root) = root else {
        return node;
    };
    if before(&node.lower, node.id, &root) {
        let left = insert(root.left.take(), node);
        let lifted = left.priority > root.priority;
        root.left = Some(left);
        if lifted {
            return rotate_right(root);
        }
    } else {
        let right = insert(root.right.take(), node);
        let lifted = right.priority > root.priority;
        root.right = Some(right);
        if lifted {
            return rotate_left(root);
        }
    }
    update(root)
}

fn remove<T>(root: Option<Box<Node<T>>>, id: u64, lower: &End) -> (Option<Box<Node<T>>>, bool) {
    let Some(mut root) = root else {
        return (None, false);
    };
    if root.id == id {
        return (join(root.left.take(), root.right.take()), true);
    }
    let removed = if before(lower, id, &root) {
        let (left, removed) = remove(root.left.take(), id, lower);
        root.left = left;
        removed
    } else {
        let (right, removed) = remove(root.right.take(), id, lower);
        root.right = right;
        removed
    };
    (Some(update(root)), removed)
}

fn join<T>(left: Option<Box<Node<T>>>, right: Option<Box<Node<T>>>) -> Option<Box<Node<T>>> {
    match (left, right) {
        (None, other) | (other, None) => other,
        (Some(mut left), Some(mut right)) => {
            if left.priority > right.priority {
                left.right = join(left.right.take(), Some(right));
                Some(update(left))
            } else {
                right.left = join(Some(left), right.left.take());
                Some(update(right))
            }
        }
    }
}

fn rotate_right<T>(mut node: Box<Node<T>>) -> Box<Node<T>> {
    let Some(mut left) = node.left.take() else {
        return node;
    };
    node.left = left.right.take();
    left.right = Some(update(node));
    update(left)
}

fn rotate_left<T>(mut node: Box<Node<T>>) -> Box<Node<T>> {
    let Some(mut right) = node.right.take() else {
        return node;
    };
    node.right = right.left.take();
    right.left = Some(update(node));
    update(right)
}
