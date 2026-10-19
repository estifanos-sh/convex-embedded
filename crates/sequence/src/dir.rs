//! A sequence its clones share (`Slots`' chunks, `Sorted`'s chunks): its elements in a tree of
//! at most `FAN` children a node, each node behind its own count and each child with the elements
//! it holds. A clone costs one count; a write copies the nodes on the path to what it changes while
//! another clone still holds them (`Arc::make_mut`), so it costs a logarithm of the sequence, never
//! the sequence. A node a removal leaves thin is kept: the tree is never taller than the most it
//! ever held needs.

use std::sync::Arc;

/// Children a node holds at most before it splits.
const FAN: usize = 64;

#[derive(Clone, Debug)]
enum Node<C> {
    Leaf(Vec<C>),
    /// Each child with the elements under it.
    Branch(Vec<(usize, Arc<Node<C>>)>),
}

#[derive(Clone, Debug)]
pub(crate) struct Dir<C> {
    root: Arc<Node<C>>,
    len: usize,
}

impl<C> Default for Dir<C> {
    fn default() -> Self {
        Self {
            root: Arc::new(Node::Leaf(Vec::new())),
            len: 0,
        }
    }
}

impl<C: Clone> Dir<C> {
    pub(crate) const fn len(&self) -> usize {
        self.len
    }

    /// The heap a write to one element copies while a clone still holds the directory: the nodes
    /// on the path to it.
    pub(crate) fn fork(&self) -> usize {
        let mut depth = 1;
        let mut reach = FAN;
        while reach < self.len {
            reach = reach.saturating_mul(FAN);
            depth += 1;
        }
        let node = crate::shared::ARC + size_of::<Node<C>>();
        node * depth
            + self.len.min(FAN) * size_of::<C>()
            + (depth - 1) * FAN * size_of::<(usize, Arc<Node<C>>)>()
    }

    /// The heap the directory holds beside what its elements own: its nodes, the elements in
    /// them and the pointers that name the nodes a branch holds.
    pub(crate) fn heap(&self) -> usize {
        let leaves = self.len.div_ceil(FAN).max(1);
        let branches = if leaves > 1 {
            1 + (leaves - 1) / FAN
        } else {
            0
        };
        (leaves + branches) * (crate::shared::ARC + size_of::<Node<C>>())
            + self.len * size_of::<C>()
            + leaves * size_of::<(usize, Arc<Node<C>>)>()
    }

    pub(crate) const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Element `index`, or none past the end.
    pub(crate) fn get(&self, index: usize) -> Option<&C> {
        (index < self.len).then(|| self.at(index))
    }

    /// Element `index`; past the end it panics, as a slice's index does.
    pub(crate) fn at(&self, mut index: usize) -> &C {
        let mut node = &*self.root;
        loop {
            match node {
                Node::Leaf(items) => return &items[index],
                Node::Branch(children) => {
                    let mut at = 0;
                    while index >= children[at].0 {
                        index -= children[at].0;
                        at += 1;
                    }
                    node = &children[at].1;
                }
            }
        }
    }

    /// Element `index` to change, the path to it copied first where a clone still holds it.
    pub(crate) fn at_mut(&mut self, index: usize) -> &mut C {
        Self::slot(Arc::make_mut(&mut self.root), index)
    }

    fn slot(node: &mut Node<C>, mut index: usize) -> &mut C {
        match node {
            Node::Leaf(items) => &mut items[index],
            Node::Branch(children) => {
                let mut at = 0;
                while index >= children[at].0 {
                    index -= children[at].0;
                    at += 1;
                }
                Self::slot(Arc::make_mut(&mut children[at].1), index)
            }
        }
    }

    pub(crate) fn push(&mut self, value: C) {
        self.insert(self.len, value);
    }

    /// Insert `value` before element `index`, or at the end past it.
    pub(crate) fn insert(&mut self, index: usize, value: C) {
        let index = index.min(self.len);
        self.len += 1;
        if let Some(right) = Self::put(Arc::make_mut(&mut self.root), index, value) {
            let left = std::mem::take(&mut self.root);
            self.root = Arc::new(Node::Branch(vec![(self.len - right.0, left), right]));
        }
    }

    /// Insert `value` at `index` under `node`; the right half it split off when it overflowed,
    /// with the elements under it.
    fn put(node: &mut Node<C>, mut index: usize, value: C) -> Option<(usize, Arc<Node<C>>)> {
        match node {
            Node::Leaf(items) => {
                items.insert(index, value);
                (items.len() > FAN).then(|| {
                    let tail = items.split_off(items.len() / 2);
                    (tail.len(), Arc::new(Node::Leaf(tail)))
                })
            }
            Node::Branch(children) => {
                let last = children.len() - 1;
                let mut at = 0;
                while at < last && index > children[at].0 {
                    index -= children[at].0;
                    at += 1;
                }
                children[at].0 += 1;
                if let Some((moved, right)) =
                    Self::put(Arc::make_mut(&mut children[at].1), index, value)
                {
                    children[at].0 -= moved;
                    children.insert(at + 1, (moved, right));
                }
                (children.len() > FAN).then(|| {
                    let tail = children.split_off(children.len() / 2);
                    let count = tail.iter().map(|(count, _)| count).sum();
                    (count, Arc::new(Node::Branch(tail)))
                })
            }
        }
    }

    /// Remove element `index`; none past the end.
    pub(crate) fn remove(&mut self, index: usize) -> Option<C> {
        if index >= self.len {
            return None;
        }
        let out = Self::take(Arc::make_mut(&mut self.root), index);
        self.len -= 1;
        if self.len == 0 {
            self.root = Arc::default();
        }
        while let Node::Branch(children) = &*self.root {
            let [(_, only)] = children.as_slice() else {
                break;
            };
            self.root = Arc::clone(only);
        }
        Some(out)
    }

    fn take(node: &mut Node<C>, mut index: usize) -> C {
        match node {
            Node::Leaf(items) => items.remove(index),
            Node::Branch(children) => {
                let mut at = 0;
                while index >= children[at].0 {
                    index -= children[at].0;
                    at += 1;
                }
                children[at].0 -= 1;
                let out = Self::take(Arc::make_mut(&mut children[at].1), index);
                if children[at].0 == 0 {
                    children.remove(at);
                }
                out
            }
        }
    }

    /// The number of leading elements `holds` accepts, of a sequence it accepts a prefix of.
    pub(crate) fn partition_point(&self, holds: &dyn Fn(&C) -> bool) -> usize {
        let mut node = &*self.root;
        let mut before = 0;
        loop {
            match node {
                Node::Leaf(items) => return before + items.partition_point(holds),
                Node::Branch(children) => {
                    let held = children.partition_point(|(_, child)| holds(Self::first(child)));
                    let Some(last) = held.checked_sub(1) else {
                        return before;
                    };
                    before += children[..last]
                        .iter()
                        .map(|(count, _)| count)
                        .sum::<usize>();
                    node = &children[last].1;
                }
            }
        }
    }

    /// A node's first element: every node a tree keeps holds one.
    fn first(mut node: &Node<C>) -> &C {
        loop {
            match node {
                Node::Leaf(items) => return &items[0],
                Node::Branch(children) => node = &children[0].1,
            }
        }
    }

    /// Every element, in order.
    pub(crate) fn iter(&self) -> impl DoubleEndedIterator<Item = &C> + '_ {
        let mut leaves = Vec::new();
        Self::leaves(&self.root, &mut leaves);
        leaves.into_iter().flat_map(|leaf| leaf.iter())
    }

    fn leaves<'a>(node: &'a Node<C>, out: &mut Vec<&'a [C]>) {
        match node {
            Node::Leaf(items) => out.push(items),
            Node::Branch(children) => {
                for (_, child) in children {
                    Self::leaves(child, out);
                }
            }
        }
    }
}

impl<C> Default for Node<C> {
    fn default() -> Self {
        Self::Leaf(Vec::new())
    }
}
