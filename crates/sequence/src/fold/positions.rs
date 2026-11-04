use rustc_hash::FxHashMap;

use crate::id::{Id, Writer, WRITER};

use super::row::Side;
use super::rows::NONE;
use super::Work;

pub(super) const ROOT: u32 = 0;

#[derive(Clone)]
pub(super) struct Node {
    pub(super) id: Id,
    pub(super) parent: u32,
    pub(super) side: Side,
    pub(super) left: u32,
    pub(super) right: u32,
    pub(super) next: u32,
    pub(super) row: u32,
}

/// docs/spec/fields/conflicts.yaml, Origins
pub(super) struct Positions {
    pub(super) nodes: Vec<Node>,
    ids: FxHashMap<Id, u32>,
}

impl Positions {
    pub(super) fn new() -> Self {
        Self {
            nodes: vec![Node {
                id: Id {
                    writer: Writer([0; WRITER]),
                    clock: 0,
                },
                parent: NONE,
                side: Side::Right,
                left: NONE,
                right: NONE,
                next: NONE,
                row: NONE,
            }],
            ids: FxHashMap::default(),
        }
    }

    pub(super) fn find(&self, id: &Id) -> Option<u32> {
        self.ids.get(id).copied()
    }

    pub(super) fn len(&self) -> usize {
        self.ids.len()
    }

    /// docs/spec/fields/conflicts.yaml, Siblings
    pub(super) fn insert(
        &mut self,
        parent: u32,
        side: Side,
        id: Id,
        row: u32,
        work: &mut Work,
    ) -> u32 {
        let node = u32::try_from(self.nodes.len()).unwrap_or(NONE);
        let head = match side {
            Side::Left => self.nodes[parent as usize].left,
            Side::Right => self.nodes[parent as usize].right,
        };
        let (mut before, mut at) = (NONE, head);
        while at != NONE && self.nodes[at as usize].id < id {
            work.compares += 1;
            before = at;
            at = self.nodes[at as usize].next;
        }
        self.nodes.push(Node {
            id,
            parent,
            side,
            left: NONE,
            right: NONE,
            next: at,
            row,
        });
        if before == NONE {
            match side {
                Side::Left => self.nodes[parent as usize].left = node,
                Side::Right => self.nodes[parent as usize].right = node,
            }
        } else {
            self.nodes[before as usize].next = node;
        }
        self.ids.insert(id, node);
        node
    }

    /// Takes out a node no other node stands under.
    pub(super) fn unlink(&mut self, node: u32) {
        let Node {
            id,
            parent,
            side,
            next,
            ..
        } = self.nodes[node as usize].clone();
        let head = match side {
            Side::Left => &mut self.nodes[parent as usize].left,
            Side::Right => &mut self.nodes[parent as usize].right,
        };
        if *head == node {
            *head = next;
        } else {
            let mut at = *head;
            while at != NONE && self.nodes[at as usize].next != node {
                at = self.nodes[at as usize].next;
            }
            if at != NONE {
                self.nodes[at as usize].next = next;
            }
        }
        self.ids.remove(&id);
        if node as usize + 1 == self.nodes.len() {
            self.nodes.pop();
        }
    }

    pub(super) fn leaf(&self, node: u32) -> bool {
        let node = &self.nodes[node as usize];
        node.left == NONE && node.right == NONE
    }

    fn leftmost(&self, mut node: u32, work: &mut Work) -> u32 {
        while self.nodes[node as usize].left != NONE {
            work.steps += 1;
            node = self.nodes[node as usize].left;
        }
        node
    }

    pub(super) fn after(&self, node: u32, work: &mut Work) -> u32 {
        work.steps += 1;
        let right = self.nodes[node as usize].right;
        if right == NONE {
            self.up(node, work)
        } else {
            self.leftmost(right, work)
        }
    }

    fn up(&self, mut node: u32, work: &mut Work) -> u32 {
        loop {
            let held = &self.nodes[node as usize];
            if held.parent == NONE {
                return NONE;
            }
            if held.next != NONE {
                return self.leftmost(held.next, work);
            }
            if held.side == Side::Left {
                return held.parent;
            }
            work.steps += 1;
            node = held.parent;
        }
    }

    fn within(&self, mut node: u32, left: u32, work: &mut Work) -> (u32, bool) {
        work.steps += 1;
        let right = self.nodes[node as usize].right;
        if right != NONE {
            return (self.leftmost(right, work), true);
        }
        loop {
            let held = &self.nodes[node as usize];
            if held.next != NONE {
                return (self.leftmost(held.next, work), true);
            }
            if held.side == Side::Left {
                return (held.parent, true);
            }
            work.steps += 1;
            node = held.parent;
            if node == left {
                return (self.up(left, work), false);
            }
        }
    }

    /// docs/spec/fields/conflicts.yaml, Origins
    pub(super) fn origin(
        &self,
        left: u32,
        present: &dyn Fn(u32) -> bool,
        work: &mut Work,
    ) -> (u32, u32, Side) {
        let right = self.nodes[left as usize].right;
        let (mut next, mut inside) = if right == NONE {
            (self.up(left, work), false)
        } else {
            (self.leftmost(right, work), true)
        };
        while next != NONE && !present(next) {
            work.passed += 1;
            if inside {
                (next, inside) = self.within(next, left, work);
            } else {
                next = self.after(next, work);
            }
        }
        let side = if next != NONE && inside {
            Side::Left
        } else {
            Side::Right
        };
        (left, next, side)
    }

    pub(super) fn range(&self, from: u32, to: u32, work: &mut Work, each: &mut dyn FnMut(u32)) {
        let mut at = from;
        while at != NONE {
            work.walked += 1;
            each(at);
            if at == to {
                return;
            }
            at = self.after(at, work);
        }
    }
}

#[cfg(feature = "bench")]
impl Positions {
    pub(super) fn placed(&self) -> Vec<super::seat::Placed> {
        let mut work = Work::default();
        let mut out = Vec::new();
        let mut at = self.after(ROOT, &mut work);
        while at != NONE {
            let node = &self.nodes[at as usize];
            out.push(super::seat::Placed {
                id: node.id,
                anchor: (node.parent != ROOT).then(|| self.nodes[node.parent as usize].id),
                side: node.side,
            });
            at = self.after(at, &mut work);
        }
        out
    }
}
