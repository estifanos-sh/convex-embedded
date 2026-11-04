use std::collections::BTreeMap;

use rustc_hash::FxHashMap;

use crate::id::{Id, Writer, WRITER};
use crate::shared::Shared;
use crate::tree::{At, Total, Tree, Unit, Write};

use super::row::Side;
use super::rows::NONE;
use super::seat::{seat, Placed};
use super::Work;

pub(super) const ROOT: u32 = 0;

#[derive(Clone)]
pub(super) struct Node {
    pub(super) id: Id,
    pub(super) parent: u32,
    pub(super) side: Side,
    left: u32,
    right: u32,
    next: u32,
    pub(super) row: u32,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Run {
    first: u32,
    len: u32,
    shown: bool,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Count {
    items: u64,
    shown: u64,
}

impl Total for Count {
    const ZERO: Self = Self { items: 0, shown: 0 };

    fn add(&mut self, other: &Self) {
        self.items += other.items;
        self.shown += other.shown;
    }

    fn items(&self) -> u64 {
        self.items
    }
}

impl Unit for Run {
    type Key = u32;
    type Sum = Count;
    type Tag = ();
    type Layout = Shared;
    const CAP: usize = 16;
    const TAGGED: bool = false;

    fn key(&self) -> u32 {
        self.first
    }

    fn last(&self) -> u32 {
        self.first + self.len - 1
    }

    fn len(&self) -> u32 {
        self.len
    }

    fn offset(&self, key: &u32) -> Option<u32> {
        (self.first..self.first + self.len)
            .contains(key)
            .then(|| key - self.first)
    }

    fn split(&mut self, at: u32) -> Self {
        let tail = Self {
            first: self.first + at,
            len: self.len - at,
            shown: self.shown,
        };
        self.len = at;
        tail
    }

    fn continues(&self, next: &Self) -> bool {
        next.first == self.first + self.len && next.shown == self.shown
    }

    fn absorb(&mut self, next: &Self) {
        self.len += next.len;
    }

    fn sum(&self) -> Count {
        Count {
            items: u64::from(self.len),
            shown: if self.shown { u64::from(self.len) } else { 0 },
        }
    }
}

pub(super) struct Shift {
    items: u64,
    shown: u64,
    visible: bool,
    node: u32,
}

/// docs/spec/fields/conflicts.yaml, Origins
pub(super) struct Positions {
    pub(super) nodes: Vec<Node>,
    ids: FxHashMap<Id, u32>,
    order: Tree<Run>,
    free: BTreeMap<u32, Vec<u32>>,
    freeing: (u32, u32),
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
            order: Tree::new(),
            free: BTreeMap::new(),
            freeing: (0, 0),
        }
    }

    fn shelve(&mut self) {
        let (first, len) = std::mem::take(&mut self.freeing);
        if len > 0 {
            self.free.entry(len).or_default().push(first);
        }
    }

    fn claim(&mut self, len: u32) -> u32 {
        self.shelve();
        let found = self
            .free
            .range_mut(len..)
            .next()
            .and_then(|(held, runs)| runs.pop().map(|first| (*held, first)));
        let Some((held, first)) = found else {
            return u32::try_from(self.nodes.len()).unwrap_or(NONE);
        };
        if self.free.get(&held).is_some_and(Vec::is_empty) {
            self.free.remove(&held);
        }
        if held > len {
            self.free.entry(held - len).or_default().push(first + len);
        }
        first
    }

    fn release(&mut self, node: u32) {
        let (first, len) = self.freeing;
        if len > 0 && first == node + 1 {
            self.freeing = (node, len + 1);
        } else {
            self.shelve();
            self.freeing = (node, 1);
        }
    }

    pub(super) fn find(&self, id: &Id) -> Option<u32> {
        self.ids.get(id).copied()
    }

    pub(super) fn len(&self) -> usize {
        self.ids.len()
    }

    fn handle(&self, at: At) -> u32 {
        self.order.span(at).first + at.item
    }

    fn at(&self, node: u32, work: &mut Work) -> Option<At> {
        work.sought += 1;
        self.order.find(node)
    }

    fn start(&self) -> Option<At> {
        self.order.leftmost().map(|leaf| At {
            leaf,
            span: 0,
            item: 0,
        })
    }

    pub(super) fn before(&self, node: u32, work: &mut Work) -> (u64, u64) {
        let Some(at) = self.at(node, work) else {
            return (0, 0);
        };
        let (sum, ()) = self.order.prefix(at);
        let shown = if self.order.span(at).shown {
            u64::from(at.item)
        } else {
            0
        };
        (sum.items + u64::from(at.item), sum.shown + shown)
    }

    pub(super) fn shown(&self, node: u32, work: &mut Work) -> bool {
        self.at(node, work)
            .is_some_and(|at| self.order.span(at).shown)
    }

    pub(super) fn show(&mut self, node: u32, shown: bool, work: &mut Work) {
        let Some(at) = self.at(node, work) else {
            return;
        };
        if self.order.span(at).shown == shown {
            return;
        }
        let (at, _) = self.before(node, work);
        work.sought += 1;
        self.order
            .write(at, at + 1, &mut Write::Change(&mut |run| run.shown = shown));
    }

    pub(super) fn seek(&self, rank: u64, work: &mut Work) -> Option<u32> {
        work.sought += 1;
        let found = self.order.seek(&|sum| sum.shown, rank)?;
        Some(self.handle(found.at))
    }

    pub(super) fn shift(&self, node: u32, visible: bool, work: &mut Work) -> Option<Shift> {
        work.corrected += 1;
        if self.shown(node, work) == visible {
            return None;
        }
        let (items, shown) = self.before(node, work);
        Some(Shift {
            items,
            shown,
            visible,
            node,
        })
    }

    /// docs/spec/fields/merge.yaml, Filter
    pub(super) fn seek_shifted(
        &self,
        mut shifts: Vec<Shift>,
        rank: u64,
        work: &mut Work,
    ) -> Option<u32> {
        shifts.sort_unstable_by_key(|shift| shift.items);
        let mut offset: i64 = 0;
        let rank = i64::try_from(rank).ok()?;
        for shift in &shifts {
            let before = i64::try_from(shift.shown).ok()? + offset;
            if rank < before {
                break;
            }
            if shift.visible {
                if rank == before {
                    return Some(shift.node);
                }
                offset += 1;
            } else {
                offset -= 1;
            }
        }
        self.seek(u64::try_from(rank - offset).ok()?, work)
    }

    pub(super) fn next(&self, node: u32, work: &mut Work) -> u32 {
        work.steps += 1;
        let place = if node == ROOT {
            self.start()
        } else {
            self.at(node, work).map(|at| self.order.after(at))
        };
        place
            .and_then(|place| self.order.item(place))
            .map_or(NONE, |at| self.handle(at))
    }

    pub(super) fn each(
        &self,
        work: &mut Work,
        visit: &mut dyn FnMut(u32, bool, &mut Work) -> bool,
    ) {
        for run in self.order.spans() {
            for node in run.first..run.first + run.len {
                work.rendered += 1;
                if !visit(node, run.shown, work) {
                    return;
                }
            }
        }
    }

    fn link(&mut self, parent: u32, side: Side, node: u32) {
        let head = match side {
            Side::Left => &mut self.nodes[parent as usize].left,
            Side::Right => &mut self.nodes[parent as usize].right,
        };
        let next = std::mem::replace(head, node);
        self.nodes[node as usize].next = next;
    }

    fn placed_at(&self, node: u32) -> Placed {
        let held = &self.nodes[node as usize];
        Placed {
            id: held.id,
            anchor: (held.parent != ROOT).then(|| self.nodes[held.parent as usize].id),
            side: held.side,
        }
    }

    /// docs/spec/fields/conflicts.yaml, Seat
    pub(super) fn insert(
        &mut self,
        (left, right, side): (u32, u32, Side),
        (first, len): (&Id, u32),
        (row, shown): (u32, bool),
        work: &mut Work,
    ) -> u32 {
        let anchor = match side {
            Side::Left => right,
            Side::Right => left,
        };
        let mut between = Vec::new();
        let mut at = self.next(left, work);
        while at != NONE && at != right {
            between.push(at);
            at = self.next(at, work);
        }
        let placed: Vec<Placed> = between.iter().map(|node| self.placed_at(*node)).collect();
        let anchored = (anchor != ROOT).then(|| self.nodes[anchor as usize].id);
        let after = seat(&placed, anchored.as_ref(), side, first)
            .checked_sub(1)
            .map_or(left, |at| between[at]);
        let start = self.claim(len);
        let (mut parent, mut on) = (anchor, side);
        for offset in 0..len {
            let node = start + offset;
            let id = first.add(offset);
            let held = Node {
                id,
                parent,
                side: on,
                left: NONE,
                right: NONE,
                next: NONE,
                row,
            };
            match self.nodes.get_mut(node as usize) {
                Some(slot) => *slot = held,
                None => self.nodes.push(held),
            }
            self.link(parent, on, node);
            self.ids.insert(id, node);
            (parent, on) = (node, Side::Right);
        }
        let place = if after == ROOT {
            self.start()
        } else {
            self.at(after, work).map(|at| self.order.after(at))
        };
        work.sought += 1;
        if let Some(place) = place {
            self.order.insert(
                place,
                Run {
                    first: start,
                    len,
                    shown,
                },
            );
        }
        start
    }

    pub(super) fn unlink(&mut self, node: u32, work: &mut Work) {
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
        let (at, _) = self.before(node, work);
        work.sought += 1;
        self.order.write(at, at + 1, &mut Write::Remove);
        self.ids.remove(&id);
        self.release(node);
    }

    pub(super) fn leaf(&self, node: u32) -> bool {
        let node = &self.nodes[node as usize];
        node.left == NONE && node.right == NONE
    }

    /// docs/spec/fields/conflicts.yaml, Origins
    pub(super) fn origin(
        &self,
        left: u32,
        known: &dyn Fn(u32) -> bool,
        work: &mut Work,
    ) -> (u32, u32, Side) {
        let mut right = self.next(left, work);
        while right != NONE && !known(right) {
            work.passed += 1;
            right = self.next(right, work);
        }
        let mut child = self.nodes[left as usize].right;
        while child != NONE && !known(child) {
            work.passed += 1;
            child = self.nodes[child as usize].next;
        }
        let side = if child == NONE {
            Side::Right
        } else {
            Side::Left
        };
        (left, right, side)
    }

    pub(super) fn range(&self, from: u32, to: u32, work: &mut Work, each: &mut dyn FnMut(u32)) {
        let mut at = from;
        while at != NONE {
            work.walked += 1;
            each(at);
            if at == to {
                return;
            }
            at = self.next(at, work);
        }
    }

    #[cfg(feature = "bench")]
    pub(super) fn slots(&self) -> (usize, usize) {
        (self.nodes.len() - 1, self.ids.len())
    }

    #[cfg(feature = "bench")]
    pub(super) fn placed(&self) -> Vec<Placed> {
        self.order
            .spans()
            .flat_map(|run| run.first..run.first + run.len)
            .map(|node| self.placed_at(node))
            .collect()
    }

    #[cfg(feature = "bench")]
    pub(super) fn ordered(&self) -> Vec<u32> {
        self.order
            .spans()
            .flat_map(|run| run.first..run.first + run.len)
            .collect()
    }
}
