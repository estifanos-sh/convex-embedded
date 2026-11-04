use std::borrow::Cow;
use std::cmp::Ordering;

use rustc_hash::FxHashMap;
use value::Value;

use crate::id::Id;

use super::positions::{Positions, ROOT};
use super::row::Side;
use super::rows::{Rows, Seen, NONE};
use super::Work;

pub(super) type Place = (Option<Id>, Id);

pub(super) struct Item {
    pub(super) value: Option<Value>,
    placements: Vec<(u32, u32, Id, Option<Id>)>,
    retracts: Vec<u32>,
}

struct Move {
    row: u32,
    index: u32,
    item: Id,
    key: Id,
    parent: Option<Id>,
    prior: Option<Place>,
    skipped: bool,
}

/// docs/spec/fields/conflicts.yaml, Placements
pub(super) struct List {
    pub(super) tree: bool,
    sequences: FxHashMap<Option<Id>, Positions>,
    keys: FxHashMap<Id, Id>,
    pub(super) items: FxHashMap<Id, Item>,
    moves: Vec<Move>,
    current: FxHashMap<Id, Place>,
}

impl List {
    pub(super) fn new(tree: bool) -> Self {
        Self {
            tree,
            sequences: FxHashMap::default(),
            keys: FxHashMap::default(),
            items: FxHashMap::default(),
            moves: Vec::new(),
            current: FxHashMap::default(),
        }
    }

    pub(super) fn holds_key(&self, parent: Option<&Id>, key: &Id) -> bool {
        self.sequences
            .get(&parent.copied())
            .is_some_and(|sequence| sequence.find(key).is_some())
    }

    pub(super) fn fresh(&self, key: &Id) -> bool {
        !self.keys.contains_key(key) && !self.items.contains_key(key)
    }

    pub(super) fn len(&self) -> usize {
        self.keys.len()
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "one placement: where, what, and the row and op it is of"
    )]
    pub(super) fn place(
        &mut self,
        rows: &Rows,
        (parent, origin, side): (Option<&Id>, Option<&Id>, Side),
        key: &Id,
        item: &Id,
        (fresh, value): (bool, Option<Value>),
        (row, index): (u32, u32),
        work: &mut Work,
    ) {
        let sequence = self
            .sequences
            .entry(parent.copied())
            .or_insert_with(Positions::new);
        let at = origin.and_then(|id| sequence.find(id)).unwrap_or(ROOT);
        sequence.insert(at, side, *key, row, work);
        if fresh {
            self.items.insert(
                *item,
                Item {
                    value,
                    placements: Vec::new(),
                    retracts: Vec::new(),
                },
            );
        }
        self.keys.insert(*key, *item);
        if let Some(held) = self.items.get_mut(item) {
            held.placements.push((row, index, *key, parent.copied()));
        }
        if self.tree {
            let at = self.moves.partition_point(|held| {
                rows.order((held.row, held.index), (row, index)) == Ordering::Less
            });
            self.rewind(at, work);
            self.moves.insert(
                at,
                Move {
                    row,
                    index,
                    item: *item,
                    key: *key,
                    parent: parent.copied(),
                    prior: None,
                    skipped: false,
                },
            );
            self.replay(at, work);
        } else {
            self.newest(rows, item);
        }
    }

    pub(super) fn unplace(
        &mut self,
        rows: &Rows,
        key: &Id,
        (row, index): (u32, u32),
        first: bool,
        work: &mut Work,
    ) -> bool {
        let Some(item) = self.keys.get(key).copied() else {
            return true;
        };
        let parent = match self.items.get(&item) {
            Some(held) => held
                .placements
                .iter()
                .find(|placement| placement.2 == *key)
                .and_then(|placement| placement.3),
            None => None,
        };
        let Some(sequence) = self.sequences.get_mut(&parent) else {
            return false;
        };
        let Some(node) = sequence.find(key) else {
            return false;
        };
        if !sequence.leaf(node) {
            return false;
        }
        sequence.unlink(node);
        if sequence.len() == 0 {
            self.sequences.remove(&parent);
        }
        self.keys.remove(key);
        if let Some(held) = self.items.get_mut(&item) {
            held.placements.retain(|placement| placement.2 != *key);
        }
        if self.tree {
            if let Some(at) = self
                .moves
                .iter()
                .position(|held| held.row == row && held.index == index && held.key == *key)
            {
                self.rewind(at, work);
                self.moves.remove(at);
                self.replay(at, work);
            }
        } else {
            self.newest(rows, &item);
        }
        if first {
            self.items.remove(&item);
            self.current.remove(&item);
        }
        true
    }

    fn newest(&mut self, rows: &Rows, item: &Id) {
        let newest = self.items.get(item).and_then(|held| {
            held.placements
                .iter()
                .max_by(|a, b| rows.order((a.0, a.1), (b.0, b.1)))
                .map(|placement| (placement.3, placement.2))
        });
        match newest {
            Some(place) => self.current.insert(*item, place),
            None => self.current.remove(item),
        };
    }

    fn rewind(&mut self, at: usize, work: &mut Work) {
        for held in self.moves[at..].iter().rev() {
            work.undone += 1;
            if held.skipped {
                continue;
            }
            match held.prior {
                Some(place) => self.current.insert(held.item, place),
                None => self.current.remove(&held.item),
            };
        }
    }

    fn replay(&mut self, at: usize, work: &mut Work) {
        for index in at..self.moves.len() {
            work.redone += 1;
            let (item, parent, key) = {
                let held = &self.moves[index];
                (held.item, held.parent, held.key)
            };
            let prior = self.current.get(&item).copied();
            let skipped = Self::cycles(&self.current, &item, parent.as_ref(), work);
            if !skipped {
                self.current.insert(item, (parent, key));
            }
            let held = &mut self.moves[index];
            held.prior = prior;
            held.skipped = skipped;
        }
    }

    /// docs/spec/fields/conflicts.yaml, Cycle
    fn cycles(
        current: &FxHashMap<Id, Place>,
        item: &Id,
        parent: Option<&Id>,
        work: &mut Work,
    ) -> bool {
        let mut at = parent.copied();
        while let Some(node) = at {
            work.climbed += 1;
            if node == *item {
                return true;
            }
            at = current.get(&node).and_then(|place| place.0);
        }
        false
    }

    pub(super) fn restamp(&mut self, rows: &Rows, touched: &dyn Fn(u32) -> bool, work: &mut Work) {
        if self.tree {
            let Some(first) = self.moves.iter().position(|held| touched(held.row)) else {
                return;
            };
            let earliest = self.moves[first..]
                .iter()
                .filter(|held| touched(held.row))
                .min_by(|a, b| rows.order((a.row, a.index), (b.row, b.index)))
                .map(|held| (held.row, held.index));
            let at = earliest.map_or(first, |earliest| {
                self.moves[..first].partition_point(|held| {
                    rows.order((held.row, held.index), earliest) == Ordering::Less
                })
            });
            self.rewind(at, work);
            self.moves[at..].sort_by(|a, b| rows.order((a.row, a.index), (b.row, b.index)));
            self.replay(at, work);
        } else {
            let items: Vec<Id> = self
                .items
                .iter()
                .filter(|(_, held)| held.placements.iter().any(|placement| touched(placement.0)))
                .map(|(id, _)| *id)
                .collect();
            for item in items {
                self.newest(rows, &item);
            }
        }
    }

    pub(super) fn retract(&mut self, items: &[Id], row: u32) {
        for item in items {
            if let Some(held) = self.items.get_mut(item) {
                held.retracts.push(row);
            }
        }
    }

    pub(super) fn unretract(&mut self, items: &[Id], row: u32) {
        for item in items {
            if let Some(held) = self.items.get_mut(item) {
                held.retracts.retain(|by| *by != row);
            }
        }
    }

    /// docs/spec/fields/merge.yaml, Filter
    pub(super) fn places(
        &self,
        rows: &Rows,
        seen: &Seen,
        work: &mut Work,
    ) -> Cow<'_, FxHashMap<Id, Place>> {
        if seen.whole() {
            return Cow::Borrowed(&self.current);
        }
        let mut current = FxHashMap::default();
        if self.tree {
            for held in &self.moves {
                if !seen.knows(rows, held.row) {
                    continue;
                }
                work.replayed += 1;
                if !Self::cycles(&current, &held.item, held.parent.as_ref(), work) {
                    current.insert(held.item, (held.parent, held.key));
                }
            }
        } else {
            for (id, held) in &self.items {
                let newest = held
                    .placements
                    .iter()
                    .filter(|placement| seen.knows(rows, placement.0))
                    .max_by(|a, b| rows.order((a.0, a.1), (b.0, b.1)));
                if let Some(placement) = newest {
                    current.insert(*id, (placement.3, placement.2));
                }
            }
        }
        Cow::Owned(current)
    }

    /// docs/spec/fields/conflicts.yaml, Retracted
    pub(super) fn gone(
        &self,
        rows: &Rows,
        seen: &Seen,
        current: &FxHashMap<Id, Place>,
        item: &Id,
        memo: &mut FxHashMap<Id, bool>,
    ) -> bool {
        let mut chain = Vec::new();
        let mut at = Some(*item);
        let mut gone = false;
        while let Some(node) = at {
            if let Some(known) = memo.get(&node) {
                gone = *known;
                break;
            }
            chain.push(node);
            if self
                .items
                .get(&node)
                .is_none_or(|held| held.retracts.iter().any(|row| seen.knows(rows, *row)))
            {
                gone = true;
                break;
            }
            at = if self.tree {
                current.get(&node).and_then(|place| place.0)
            } else {
                None
            };
        }
        for node in chain {
            memo.insert(node, gone);
        }
        gone
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "one walk of a sequence at a view"
    )]
    pub(super) fn rendered(
        &self,
        rows: &Rows,
        seen: &Seen,
        current: &FxHashMap<Id, Place>,
        parent: Option<&Id>,
        skip: Option<&Id>,
        memo: &mut FxHashMap<Id, bool>,
        work: &mut Work,
        each: &mut dyn FnMut(u32, &Id) -> bool,
    ) {
        let Some(sequence) = self.sequences.get(&parent.copied()) else {
            return;
        };
        let mut at = sequence.after(ROOT, work);
        while at != NONE {
            let node = &sequence.nodes[at as usize];
            if let Some(item) = self.keys.get(&node.id) {
                let shown = seen.knows(rows, node.row)
                    && skip != Some(item)
                    && current.get(item).is_some_and(|place| place.1 == node.id)
                    && !self.gone(rows, seen, current, item, memo);
                if shown && !each(at, item) {
                    return;
                }
            }
            at = sequence.after(at, work);
        }
    }

    /// docs/spec/fields/conflicts.yaml, Origins
    pub(super) fn origin(
        &self,
        rows: &Rows,
        seen: &Seen,
        parent: Option<&Id>,
        rank: u64,
        skip: Option<&Id>,
        work: &mut Work,
    ) -> Option<(Option<Id>, Option<Id>, Side)> {
        let current = self.places(rows, seen, work);
        let mut memo = FxHashMap::default();
        let mut left = ROOT;
        if rank > 0 {
            let mut count = 0;
            let mut found = NONE;
            self.rendered(
                rows,
                seen,
                &current,
                parent,
                skip,
                &mut memo,
                work,
                &mut |node, _| {
                    count += 1;
                    if count == rank {
                        found = node;
                        return false;
                    }
                    true
                },
            );
            if found == NONE {
                return None;
            }
            left = found;
        }
        let Some(sequence) = self.sequences.get(&parent.copied()) else {
            return Some((None, None, Side::Right));
        };
        let present = |node: u32| seen.knows(rows, sequence.nodes[node as usize].row);
        let (left, right, side) = sequence.origin(left, &present, work);
        let id =
            |node: u32| (node != ROOT && node != NONE).then(|| sequence.nodes[node as usize].id);
        Some((id(left), id(right), side))
    }
}

#[cfg(feature = "bench")]
impl List {
    pub(super) fn placed(&self, parent: Option<&Id>) -> Vec<super::seat::Placed> {
        self.sequences
            .get(&parent.copied())
            .map_or_else(Vec::new, Positions::placed)
    }

    pub(super) fn shape(
        &self,
        rows: &Rows,
        out: &mut value::Writer,
        work: &mut Work,
        dot: &dyn Fn(&mut value::Writer, u32),
    ) {
        let mut parents: Vec<&Option<Id>> = self.sequences.keys().collect();
        parents.sort_unstable();
        for parent in parents {
            out.option(parent.as_ref(), &mut |out, id| out.raw(&id.bytes()));
            let Some(sequence) = self.sequences.get(parent) else {
                continue;
            };
            let mut at = sequence.after(ROOT, work);
            while at != NONE {
                let node = &sequence.nodes[at as usize];
                out.raw(&node.id.bytes());
                out.raw(&sequence.nodes[node.parent as usize].id.bytes());
                out.bool(node.side == Side::Left);
                dot(out, node.row);
                out.option(self.keys.get(&node.id), &mut |out, id| out.raw(&id.bytes()));
                at = sequence.after(at, work);
            }
        }
        let mut items: Vec<(&Id, &Item)> = self.items.iter().collect();
        items.sort_unstable_by_key(|(id, _)| **id);
        for (id, item) in items {
            out.raw(&id.bytes());
            out.option(item.value.as_ref(), &mut |out, value| value.write(out));
            let mut retracts: Vec<_> = item.retracts.iter().map(|row| rows.dot(*row)).collect();
            retracts.sort_unstable();
            for (writer, counter) in retracts {
                out.raw(&writer.0);
                out.u64(counter);
            }
            let place = self.current.get(id);
            out.option(place, &mut |out, (parent, key)| {
                out.option(parent.as_ref(), &mut |out, id| out.raw(&id.bytes()));
                out.raw(&key.bytes());
            });
        }
        for held in &self.moves {
            dot(out, held.row);
            out.u32(held.index);
            out.raw(&held.key.bytes());
            out.bool(held.skipped);
        }
    }
}
