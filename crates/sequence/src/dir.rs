use std::sync::Arc;

const FAN: usize = 64;

#[derive(Clone, Debug)]
enum Node<C> {
    Leaf(Vec<C>),
    Branch(Vec<(usize, Arc<Node<C>>)>),
}

#[derive(Clone, Debug)]
pub(crate) struct Dir<C> {
    root: Option<Arc<Node<C>>>,
    len: usize,
}

impl<C> Default for Dir<C> {
    fn default() -> Self {
        Self { root: None, len: 0 }
    }
}

impl<C: Clone> Dir<C> {
    pub(crate) const fn len(&self) -> usize {
        self.len
    }

    #[cfg(feature = "counters")]
    pub(crate) fn heap(&self) -> usize {
        if self.root.is_none() {
            return 0;
        }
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

    pub(crate) fn get(&self, index: usize) -> Option<&C> {
        (index < self.len).then(|| self.at(index))
    }

    pub(crate) fn at(&self, mut index: usize) -> &C {
        let Some(mut node) = self.root.as_deref() else {
            return &[][index];
        };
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

    pub(crate) fn at_mut(&mut self, index: usize) -> &mut C {
        Self::slot(Arc::make_mut(self.root.get_or_insert_default()), index)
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

    pub(crate) fn insert(&mut self, index: usize, value: C) {
        let index = index.min(self.len);
        self.len += 1;
        let root = self.root.get_or_insert_default();
        if let Some(right) = Self::put(Arc::make_mut(root), index, value) {
            let left = std::mem::take(root);
            *root = Arc::new(Node::Branch(vec![(self.len - right.0, left), right]));
        }
    }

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

    pub(crate) fn remove(&mut self, index: usize) -> Option<C> {
        if index >= self.len {
            return None;
        }
        let root = self.root.as_mut()?;
        let out = Self::take(Arc::make_mut(root), index);
        self.len -= 1;
        while let Node::Branch(children) = &**root {
            let [(_, only)] = children.as_slice() else {
                break;
            };
            *root = Arc::clone(only);
        }
        if self.len == 0 {
            self.root = None;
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

    pub(crate) fn partition_point(&self, holds: &dyn Fn(&C) -> bool) -> usize {
        let Some(mut node) = self.root.as_deref() else {
            return 0;
        };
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

    fn first(mut node: &Node<C>) -> &C {
        loop {
            match node {
                Node::Leaf(items) => return &items[0],
                Node::Branch(children) => node = &children[0].1,
            }
        }
    }

    pub(crate) fn iter(&self) -> impl DoubleEndedIterator<Item = &C> + '_ {
        let mut leaves = Vec::new();
        if let Some(root) = &self.root {
            Self::leaves(root, &mut leaves);
        }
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
