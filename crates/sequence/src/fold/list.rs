use std::cmp::{Ordering, Reverse};
use std::collections::{BinaryHeap, VecDeque};

use crate::chunk::{Chosen, ChosenSet};
use value::{Reader, Refusal, Value, Writer as Bytes};

use crate::codec::Writers;
use crate::id::Id;

use super::Work;
use super::positions::{Positions, ROOT, Shifts};
use super::row::Side;
use super::rows::{FLOOR, Lens, NONE, Order, Rows, Scope, Seen};

pub(super) type Place = (Option<Id>, Id);

pub(super) type Overlay = Chosen<Id, Option<Place>>;

#[derive(Clone, Copy)]
struct Placement {
    row: u32,
    index: u32,
    key: Id,
    parent: Option<Id>,
    skipped: bool,
}

pub(super) struct Item {
    pub(super) value: Option<Value>,
    placements: Vec<Placement>,
    shown: Vec<Placement>,
    retracts: Vec<u32>,
}

type Time = (u32, u32, u64);

#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
struct Sweep {
    at: usize,
    found: bool,
    end: usize,
    from: Option<Id>,
}

#[derive(Clone)]
pub(super) struct Move {
    row: u32,
    index: u32,
    item: Id,
    key: Id,
    parent: Option<Id>,
    prior: Option<Place>,
    skipped: bool,
}

pub(super) type Spot = (Id, bool, Option<Value>);

#[derive(Default)]
struct Stance {
    places: Overlay,
    shifts: Chosen<Option<Id>, Shifts>,
    log: Vec<Move>,
    start: Option<Order>,
}

/// docs/spec/fields/conflicts.yaml, Placements
pub(super) struct List {
    pub(super) tree: bool,
    sequences: Chosen<Option<Id>, Positions>,
    keys: Chosen<Id, Id>,
    pub(super) items: Chosen<Id, Item>,
    moves: Vec<Move>,
    current: Chosen<Id, Place>,
    touched: Chosen<u32, Vec<Id>>,
    stances: Vec<Stance>,
    dropped: ChosenSet<Id>,
}

fn look<'a>(overlay: &'a Overlay, current: &'a Chosen<Id, Place>, item: &Id) -> Option<&'a Place> {
    match overlay.get(item) {
        Some(place) => place.as_ref(),
        None => current.get(item),
    }
}

impl Stance {
    fn lower(&mut self, rows: &Rows, moves: &[Move], current: &Chosen<Id, Place>, at: usize) {
        let end = self.start.map_or(moves.len(), |start| {
            moves.partition_point(|held| rows.key(held.row, held.index) < start)
        });
        if at >= end {
            return;
        }
        for held in &moves[at..end] {
            self.places
                .entry(held.item)
                .or_insert_with(|| current.get(&held.item).copied());
        }
        self.log.splice(0..0, moves[at..end].iter().cloned());
        self.start = Some(rows.key(moves[at].row, moves[at].index));
    }

    fn rewind(&mut self, at: usize, work: &mut Work) {
        for index in (at..self.log.len()).rev() {
            work.undone += 1;
            let held = &self.log[index];
            if !held.skipped {
                self.places.insert(held.item, held.prior);
            }
        }
    }

    fn replay(&mut self, at: usize, current: &Chosen<Id, Place>, work: &mut Work) {
        for index in at..self.log.len() {
            work.replayed += 1;
            let (item, parent, key) = {
                let held = &self.log[index];
                (held.item, held.parent, held.key)
            };
            let prior = look(&self.places, current, &item).copied();
            let skipped = List::cycles(&self.places, current, &item, parent.as_ref(), work);
            self.places
                .insert(item, if skipped { prior } else { Some((parent, key)) });
            let held = &mut self.log[index];
            held.prior = prior;
            held.skipped = skipped;
        }
    }

    fn position(&self, rows: &Rows, row: u32, index: u32) -> usize {
        self.log.partition_point(|held| {
            rows.order((held.row, held.index), (row, index)) == Ordering::Less
        })
    }
}

impl List {
    pub(super) fn new(tree: bool) -> Self {
        Self {
            tree,
            sequences: Chosen::default(),
            keys: Chosen::default(),
            items: Chosen::default(),
            moves: Vec::new(),
            current: Chosen::default(),
            touched: Chosen::default(),
            stances: Vec::new(),
            dropped: ChosenSet::default(),
        }
    }

    fn standing(&self, parent: Option<Id>, key: &Id) -> Option<Id> {
        let item = self.keys.get(key).copied().unwrap_or(*key);
        (self.current.get(&item) == Some(&(parent, *key))).then_some(item)
    }

    fn written(
        &self,
        item: &Id,
        key: &Id,
        shown: bool,
        out: &mut Bytes,
        ids: &mut Writers,
    ) -> bool {
        out.bool(item == key);
        if item != key {
            ids.id(out, item);
        }
        let value = self
            .items
            .get(item)
            .filter(|_| shown)
            .and_then(|held| held.value.as_ref());
        out.option(value, &mut |out, value| value.write(out));
        let parents = self.tree && self.sequences.contains_key(&Some(*item));
        if self.tree {
            out.bool(parents);
        }
        parents
    }

    /// docs/spec/fields/merge.yaml, Seed
    pub(super) fn stripped(&self, item: &Id) -> bool {
        self.items
            .get(item)
            .is_some_and(|held| held.retracts.contains(&FLOOR))
    }

    /// docs/spec/fields/merge.yaml, Seed
    pub(super) fn retired(&self, item: &Id) -> bool {
        self.items
            .get(item)
            .is_some_and(|held| !held.retracts.is_empty())
    }

    /// docs/spec/fields/merge.yaml, Seed
    pub(super) fn encode(&self, out: &mut Bytes, ids: &mut Writers) {
        out.bool(self.sequences.contains_key(&None));
        let mut queue = VecDeque::from([None]);
        while let Some(parent) = queue.pop_front() {
            let Some(sequence) = self.sequences.get(&parent) else {
                continue;
            };
            sequence.encode(out, ids);
            let mut retired = Vec::new();
            let mut hidden = 0u32;
            for (node, shown) in sequence.ahead() {
                let key = sequence.id(node);
                if shown {
                    let item = self.keys.get(&key).copied().unwrap_or(key);
                    if self.written(&item, &key, true, out, ids) {
                        queue.push_back(Some(item));
                    }
                } else {
                    if let Some(item) = self.standing(parent, &key) {
                        retired.push((hidden, item, key));
                    }
                    hidden += 1;
                }
            }
            out.count(retired.len());
            let mut last = 0;
            for (at, item, key) in retired {
                out.u32(at - last);
                last = at;
                if self.written(&item, &key, false, out, ids) {
                    queue.push_back(Some(item));
                }
            }
        }
    }

    fn read(
        &mut self,
        reader: &mut Reader<'_>,
        ids: &mut Writers,
        (parent, key, index): (Option<Id>, Id, u32),
        retired: bool,
    ) -> Result<Option<Id>, Refusal> {
        let item = if reader.bool()? {
            key
        } else {
            ids.read_id(reader)?
        };
        let value = reader.option(&mut |reader| Value::read(reader))?;
        let placement = Placement {
            row: FLOOR,
            index,
            key,
            parent,
            skipped: !self.tree,
        };
        self.items.insert(
            item,
            Item {
                value,
                placements: vec![placement],
                shown: if placement.skipped {
                    Vec::new()
                } else {
                    vec![placement]
                },
                retracts: if retired { vec![FLOOR] } else { Vec::new() },
            },
        );
        self.keys.insert(key, item);
        self.current.insert(item, (parent, key));
        if !self.tree {
            return Ok(None);
        }
        self.moves.push(Move {
            row: FLOOR,
            index,
            item,
            key,
            parent,
            prior: None,
            skipped: false,
        });
        Ok(reader.bool()?.then_some(item))
    }

    pub(super) fn decode(
        reader: &mut Reader<'_>,
        ids: &mut Writers,
        tree: bool,
    ) -> Result<Self, Refusal> {
        let mut out = Self::new(tree);
        let mut queue = VecDeque::new();
        if reader.bool()? {
            queue.push_back(None);
        }
        let mut index = 0;
        while let Some(parent) = queue.pop_front() {
            let sequence = Positions::decode(reader, ids)?;
            let (mut shown, mut hidden) = (Vec::new(), Vec::new());
            for (node, visible) in sequence.ahead() {
                let key = sequence.id(node);
                if visible {
                    shown.push(key);
                } else {
                    hidden.push(key);
                }
            }
            out.sequences.insert(parent, sequence);
            for key in shown {
                if let Some(item) = out.read(reader, ids, (parent, key, index), false)? {
                    queue.push_back(Some(item));
                }
                index += 1;
            }
            let mut at = 0u32;
            for _ in 0..reader.count()? {
                at = at.saturating_add(reader.u32()?);
                let key = hidden
                    .get(at as usize)
                    .copied()
                    .ok_or_else(|| reader.refusal_at(reader.at(), "a hidden position"))?;
                if let Some(item) = out.read(reader, ids, (parent, key, index), true)? {
                    queue.push_back(Some(item));
                }
                index += 1;
            }
            out.dropped
                .extend(hidden.into_iter().filter(|key| !out.keys.contains_key(key)));
        }
        Ok(out)
    }

    pub(super) fn sequence(&self, parent: Option<&Id>) -> Option<&Positions> {
        self.sequences.get(&parent.copied())
    }

    pub(super) fn holds_key(&self, parent: Option<&Id>, key: &Id) -> bool {
        self.sequences
            .get(&parent.copied())
            .is_some_and(|sequence| sequence.find(key).is_some())
    }

    pub(super) fn fresh(&self, key: &Id) -> bool {
        !self.keys.contains_key(key) && !self.items.contains_key(key) && !self.dropped.contains(key)
    }

    pub(super) fn len(&self) -> usize {
        self.keys.len() + self.dropped.len()
    }

    pub(super) fn forget(&mut self, row: u32) {
        self.touched.remove(&row);
    }

    pub(super) fn blur(&mut self) {
        self.stances.clear();
    }

    pub(super) fn unlens(&mut self, lens: usize) {
        if lens < self.stances.len() {
            self.stances.remove(lens);
        }
    }

    fn stand(&mut self, lenses: usize) {
        while self.stances.len() < lenses {
            self.stances.push(Stance::default());
        }
    }

    fn flag(&mut self, place: &Place, shown: bool, work: &mut Work) {
        if let Some(sequence) = self.sequences.get_mut(&place.0)
            && let Some(node) = sequence.find(&place.1)
        {
            sequence.show(node, shown, work);
        }
    }

    fn set(&mut self, item: &Id, place: Option<Place>, work: &mut Work) {
        let old = match place {
            Some(place) => self.current.insert(*item, place),
            None => self.current.remove(item),
        };
        if old == place {
            return;
        }
        if let Some(old) = old {
            self.flag(&old, false, work);
        }
        let shown = self
            .items
            .get(item)
            .is_some_and(|held| held.retracts.is_empty());
        if let (Some(place), true) = (place, shown) {
            self.flag(&place, true, work);
        }
    }

    fn touch(&mut self, row: u32, item: &Id) {
        let items = self.touched.entry(row).or_default();
        if items.last() != Some(item) {
            items.push(*item);
        }
    }

    fn refreshed(&mut self, rows: &Rows, at: usize, seen: &Seen, item: &Id, work: &mut Work) {
        let Self {
            tree,
            items,
            current,
            sequences,
            stances,
            ..
        } = self;
        let stance = &mut stances[at];
        let held = items.get(item);
        if !*tree {
            let newest = held.and_then(|held| {
                held.placements
                    .iter()
                    .filter(|placement| seen.knows(rows.dot(placement.row)))
                    .max_by(|a, b| rows.order((a.row, a.index), (b.row, b.index)))
                    .map(|placement| (placement.parent, placement.key))
            });
            if newest.as_ref() == current.get(item) {
                stance.places.remove(item);
            } else {
                stance.places.insert(*item, newest);
            }
        }
        let Some(held) = held else {
            return;
        };
        let retracted = held.retracts.iter().any(|row| seen.knows(rows.dot(*row)));
        let at_lens = look(&stance.places, current, item).copied();
        for placement in &held.placements {
            let (parent, key) = (placement.parent, placement.key);
            let Some(sequence) = sequences.get(&parent) else {
                continue;
            };
            let Some(node) = sequence.find(&key) else {
                continue;
            };
            let flagged = current.get(item) == Some(&(parent, key)) && held.retracts.is_empty();
            let visible = seen.knows(rows.dot(sequence.row(node)))
                && at_lens.is_some_and(|place| place.1 == key)
                && !retracted;
            let shifts = stance.shifts.entry(parent).or_insert_with(Shifts::new);
            shifts.set(
                sequence,
                (node, 1),
                (visible != flagged).then_some(visible),
                work,
            );
        }
    }

    fn refresh(&mut self, item: &Id, scope: &mut Scope<'_>) {
        self.stand(scope.lenses.len());
        for (at, lens) in scope.lenses.iter().enumerate() {
            self.refreshed(scope.rows, at, &lens.seen, item, scope.work);
        }
    }

    pub(super) fn absorb(
        &mut self,
        rows: &Rows,
        (at, lens): (usize, &Lens),
        (entering, leaving): (&[u32], &[u32]),
        work: &mut Work,
    ) {
        self.stand(at + 1);
        let mut items: Vec<Id> = Vec::new();
        let spans: Vec<(usize, usize)> = entering
            .iter()
            .chain(leaving)
            .map(|row| self.span(rows, *row))
            .filter(|(low, high)| low < high)
            .collect();
        if let Some(lowest) = spans.iter().map(|(low, _)| *low).min() {
            let Self {
                moves,
                current,
                stances,
                ..
            } = self;
            let stance = &mut stances[at];
            let (row, index) = (moves[lowest].row, moves[lowest].index);
            stance.lower(rows, moves, current, lowest);
            let from = stance.position(rows, row, index);
            stance.rewind(from, work);
            let gone: ChosenSet<u32> = leaving.iter().copied().collect();
            let mut kept = stance.log.split_off(from);
            kept.retain(|held| !gone.contains(&held.row));
            for joining in entering {
                let (low, high) = {
                    let ordered = |held: &Move, index: u32| {
                        rows.order((held.row, held.index), (*joining, index))
                    };
                    (
                        moves.partition_point(|held| ordered(held, 0) == Ordering::Less),
                        moves.partition_point(|held| ordered(held, u32::MAX) != Ordering::Greater),
                    )
                };
                kept.extend_from_slice(&moves[low..high]);
            }
            kept.sort_by(|a, b| rows.order((a.row, a.index), (b.row, b.index)));
            stance.log.append(&mut kept);
            stance.replay(from, current, work);
            items.extend(stance.log[from..].iter().map(|held| held.item));
            let key = rows.key(row, index);
            stance.start = Some(stance.start.map_or(key, |start| start.min(key)));
        }
        for row in entering.iter().chain(leaving) {
            if let Some(held) = self.touched.get(row) {
                items.extend_from_slice(held);
            }
        }
        for item in &items {
            self.refreshed(rows, at, &lens.seen, item, work);
        }
    }

    fn arrive(&mut self, at: usize, moved: &[Move], scope: &mut Scope<'_>) -> Vec<Id> {
        let mut dirty = Vec::new();
        let Self {
            moves,
            current,
            stances,
            ..
        } = self;
        let (row, index) = (moved[0].row, moved[0].index);
        let key = scope.rows.key(row, index);
        for (lens, stance) in scope.lenses.iter().zip(stances.iter_mut()) {
            stance.lower(scope.rows, moves, current, at);
            if lens.seen.knows(scope.rows.dot(row)) {
                let from = stance.position(scope.rows, row, index);
                stance.rewind(from, scope.work);
                stance.log.splice(from..from, moved.iter().cloned());
                stance.replay(from, current, scope.work);
                dirty.extend(stance.log[from..].iter().map(|held| held.item));
            } else {
                for held in moved {
                    stance
                        .places
                        .entry(held.item)
                        .or_insert_with(|| current.get(&held.item).copied());
                }
            }
            stance.start = Some(stance.start.map_or(key, |start| start.min(key)));
        }
        dirty
    }

    fn leave(
        &mut self,
        at: usize,
        (row, index, key): (u32, u32, &Id),
        scope: &mut Scope<'_>,
    ) -> Vec<Id> {
        let mut dirty = Vec::new();
        let Self {
            moves,
            current,
            stances,
            ..
        } = self;
        for (lens, stance) in scope.lenses.iter().zip(stances.iter_mut()) {
            stance.lower(scope.rows, moves, current, at);
            if !lens.seen.knows(scope.rows.dot(row)) {
                continue;
            }
            let from = stance.position(scope.rows, row, index);
            let held = stance.log[from..]
                .iter()
                .take_while(|held| held.row == row && held.index == index)
                .position(|held| held.key == *key);
            if let Some(offset) = held {
                stance.rewind(from, scope.work);
                stance.log.remove(from + offset);
                stance.replay(from, current, scope.work);
                dirty.extend(stance.log[from..].iter().map(|held| held.item));
            }
        }
        dirty
    }

    pub(super) fn place(
        &mut self,
        (parent, left, right, side): (Option<&Id>, Option<&Id>, Option<&Id>, Side),
        first: &Id,
        placing: Vec<Spot>,
        (row, index): (u32, u32),
        scope: &mut Scope<'_>,
    ) {
        self.stand(scope.lenses.len());
        let rows = scope.rows;
        let sequence = self
            .sequences
            .entry(parent.copied())
            .or_insert_with(Positions::new);
        let left = left.and_then(|id| sequence.find(id)).unwrap_or(ROOT);
        let right = right.and_then(|id| sequence.find(id)).unwrap_or(NONE);
        let len = u32::try_from(placing.len()).unwrap_or(NONE);
        sequence.insert((left, right, side), (first, len), (row, false), scope.work);
        let at = self.tree.then(|| {
            self.moves.partition_point(|held| {
                rows.order((held.row, held.index), (row, index)) == Ordering::Less
            })
        });
        let mut dirty = Vec::new();
        let placing_len = placing.len();
        if let Some(at) = at {
            let moved: Vec<Move> = (0u32..)
                .zip(&placing)
                .map(|(offset, (item, _, _))| Move {
                    row,
                    index,
                    item: *item,
                    key: first.add(offset),
                    parent: parent.copied(),
                    prior: None,
                    skipped: true,
                })
                .collect();
            dirty = self.arrive(at, &moved, scope);
            self.moves.splice(at..at, moved);
        }
        for (offset, (item, fresh, value)) in (0u32..).zip(placing) {
            let key = first.add(offset);
            if fresh {
                self.items.insert(
                    item,
                    Item {
                        value,
                        placements: Vec::new(),
                        shown: Vec::new(),
                        retracts: Vec::new(),
                    },
                );
            }
            self.keys.insert(key, item);
            let placement = Placement {
                row,
                index,
                key,
                parent: parent.copied(),
                skipped: true,
            };
            if let Some(held) = self.items.get_mut(&item) {
                let seat = held
                    .placements
                    .partition_point(|other| Self::earlier(rows, other, Self::timed(&placement)));
                held.placements.insert(seat, placement);
            }
            self.touch(row, &item);
            if at.is_none() {
                self.newest(rows, &item, scope.work);
            }
            dirty.push(item);
        }
        if let Some(at) = at {
            self.reflow(rows, at..at + placing_len, None, &mut dirty, scope.work);
        }
        if !scope.lenses.is_empty() {
            for item in &dirty {
                self.refresh(item, scope);
            }
        }
    }

    pub(super) fn bare(&self, key: &Id, row: u32) -> bool {
        let Some(item) = self.keys.get(key) else {
            return true;
        };
        let parent = self.items.get(item).and_then(|held| {
            held.placements
                .iter()
                .find(|placement| placement.key == *key)
                .and_then(|placement| placement.parent)
        });
        self.sequences.get(&parent).is_some_and(|sequence| {
            sequence
                .find(key)
                .is_some_and(|node| sequence.bare(node, row))
        })
    }

    pub(super) fn unplace(
        &mut self,
        key: &Id,
        (row, index): (u32, u32),
        first: bool,
        scope: &mut Scope<'_>,
    ) -> bool {
        let rows = scope.rows;
        let Some(item) = self.keys.get(key).copied() else {
            return true;
        };
        let parent = match self.items.get(&item) {
            Some(held) => held
                .placements
                .iter()
                .find(|placement| placement.key == *key)
                .and_then(|placement| placement.parent),
            None => None,
        };
        let Some(node) = self
            .sequences
            .get(&parent)
            .and_then(|sequence| sequence.find(key))
        else {
            return false;
        };
        if !self
            .sequences
            .get(&parent)
            .is_some_and(|sequence| sequence.leaf(node))
        {
            return false;
        }
        self.stand(scope.lenses.len());
        for stance in &mut self.stances {
            if let Some(shifts) = stance.shifts.get_mut(&parent) {
                shifts.drop(node);
            }
        }
        let mut dirty = Vec::new();
        if self.tree {
            let (low, high) = self.span(rows, row);
            if let Some(at) = (low..high).rev().find(|at| {
                let held = &self.moves[*at];
                held.index == index && held.key == *key
            }) {
                dirty = self.leave(at, (row, index, key), scope);
                self.reflow(rows, 0..0, Some(at), &mut dirty, scope.work);
                self.moves.remove(at);
            }
        }
        if let Some(held) = self.items.get_mut(&item) {
            held.placements.retain(|placement| placement.key != *key);
            held.shown.retain(|placement| placement.key != *key);
        }
        if !self.tree {
            self.newest(rows, &item, scope.work);
        }
        if first {
            self.set(&item, None, scope.work);
            self.items.remove(&item);
        }
        if let Some(sequence) = self.sequences.get_mut(&parent) {
            sequence.unlink(node, scope.work);
            if sequence.len() == 0 {
                self.sequences.remove(&parent);
                for stance in &mut self.stances {
                    stance.shifts.remove(&parent);
                }
            }
        }
        self.keys.remove(key);
        if !scope.lenses.is_empty() {
            dirty.push(item);
            for item in &dirty {
                self.refresh(item, scope);
            }
        }
        true
    }

    fn newest(&mut self, rows: &Rows, item: &Id, work: &mut Work) {
        let newest = self.items.get(item).and_then(|held| {
            held.placements
                .iter()
                .max_by(|a, b| rows.order((a.row, a.index), (b.row, b.index)))
                .map(|placement| (placement.parent, placement.key))
        });
        self.set(item, newest, work);
    }

    fn timed(placement: &Placement) -> Time {
        (placement.row, placement.index, placement.key.clock)
    }

    fn earlier(rows: &Rows, placement: &Placement, time: Time) -> bool {
        rows.order((placement.row, placement.index), (time.0, time.1))
            .then(placement.key.clock.cmp(&time.2))
            == Ordering::Less
    }

    fn time(&self, at: usize) -> Option<Time> {
        self.moves
            .get(at)
            .map(|held| (held.row, held.index, held.key.clock))
    }

    fn logged(&self, rows: &Rows, time: Time) -> usize {
        self.moves.partition_point(|held| {
            rows.order((held.row, held.index), (time.0, time.1))
                .then(held.key.clock.cmp(&time.2))
                == Ordering::Less
        })
    }

    fn stood(&self, rows: &Rows, item: &Id, time: Option<Time>, work: &mut Work) -> Option<Place> {
        let held = self.items.get(item)?;
        let end = time.map_or(held.placements.len(), |time| {
            held.placements
                .partition_point(|placement| Self::earlier(rows, placement, time))
        });
        let Some(time) = time.filter(|_| end < held.placements.len()) else {
            return self.current.get(item).copied();
        };
        work.climbed += 1;
        let at = held
            .shown
            .partition_point(|placement| Self::earlier(rows, placement, time));
        at.checked_sub(1)
            .map(|at| (held.shown[at].parent, held.shown[at].key))
    }

    fn closes(
        &self,
        rows: &Rows,
        item: &Id,
        parent: Option<&Id>,
        time: Time,
        work: &mut Work,
    ) -> bool {
        let mut at = parent.copied();
        while let Some(node) = at {
            work.climbed += 1;
            if node == *item {
                return true;
            }
            at = self
                .stood(rows, &node, Some(time), work)
                .and_then(|place| place.0);
        }
        false
    }

    fn next_event(
        &self,
        rows: &Rows,
        from: Option<Id>,
        (start, end): (usize, usize),
        work: &mut Work,
    ) -> Option<usize> {
        if start >= end {
            return None;
        }
        let time = self.time(start)?;
        let mut best: Option<Time> = None;
        let mut at = from;
        while let Some(node) = at {
            work.climbed += 1;
            if let Some(held) = self.items.get(&node) {
                let next = held
                    .placements
                    .partition_point(|placement| Self::earlier(rows, placement, time));
                if let Some(placement) = held.placements.get(next) {
                    let found = Self::timed(placement);
                    let sooner = best.is_none_or(|known| {
                        rows.order((found.0, found.1), (known.0, known.1))
                            .then(found.2.cmp(&known.2))
                            == Ordering::Less
                    });
                    if sooner {
                        best = Some(found);
                    }
                }
            }
            at = self
                .stood(rows, &node, Some(time), work)
                .and_then(|place| place.0);
        }
        let event = self.logged(rows, best?);
        (event < end).then_some(event)
    }

    fn changed(
        &mut self,
        rows: &Rows,
        item: &Id,
        (from, was, now): (usize, Option<Place>, Option<Place>),
        (sweeps, dirty): (&mut BinaryHeap<Reverse<Sweep>>, &mut Vec<Id>),
        work: &mut Work,
    ) {
        if was == now {
            return;
        }
        let time = self.time(from);
        let next = self.items.get(item).and_then(|held| {
            let first = time.map_or(held.shown.len(), |time| {
                held.shown
                    .partition_point(|placement| Self::earlier(rows, placement, time))
            });
            held.shown.get(first).map(Self::timed)
        });
        let end = if let Some(next) = next {
            let at = self.logged(rows, next);
            self.moves[at].prior = now;
            at
        } else {
            self.set(item, now, work);
            dirty.push(*item);
            self.moves.len()
        };
        let (old, new) = (was.and_then(|place| place.0), now.and_then(|place| place.0));
        if old == new {
            return;
        }
        for parent in [old, new].into_iter().flatten() {
            sweeps.push(Reverse(Sweep {
                at: from,
                found: false,
                end,
                from: Some(parent),
            }));
        }
    }

    /// docs/spec/fields/conflicts.yaml, Reflowed
    fn reflow(
        &mut self,
        rows: &Rows,
        fresh: std::ops::Range<usize>,
        leaving: Option<usize>,
        dirty: &mut Vec<Id>,
        work: &mut Work,
    ) {
        let mut sweeps = BinaryHeap::new();
        for event in fresh {
            sweeps.push(Reverse(Sweep {
                at: event,
                found: true,
                end: event,
                from: None,
            }));
        }
        if let Some(at) = leaving {
            let held = self.moves[at].clone();
            if !held.skipped {
                self.flip(rows, at, true);
                let now = self.stood(rows, &held.item, self.time(at), work);
                self.changed(
                    rows,
                    &held.item,
                    (at + 1, Some((held.parent, held.key)), now),
                    (&mut sweeps, dirty),
                    work,
                );
            }
        }
        let mut last = None;
        while let Some(Reverse(sweep)) = sweeps.pop() {
            if !sweep.found {
                if let Some(at) = self.next_event(rows, sweep.from, (sweep.at, sweep.end), work) {
                    sweeps.push(Reverse(Sweep {
                        at,
                        found: true,
                        ..sweep
                    }));
                }
                continue;
            }
            if last != Some(sweep.at) {
                last = Some(sweep.at);
                work.redone += 1;
                let held = self.moves[sweep.at].clone();
                let time = (held.row, held.index, held.key.clock);
                let skipped = self.closes(rows, &held.item, held.parent.as_ref(), time, work);
                if skipped != held.skipped {
                    let prior = self.stood(rows, &held.item, Some(time), work);
                    let placed = Some((held.parent, held.key));
                    self.flip(rows, sweep.at, skipped);
                    self.moves[sweep.at].prior = prior;
                    let (was, now) = if skipped {
                        (placed, prior)
                    } else {
                        (prior, placed)
                    };
                    self.changed(
                        rows,
                        &held.item,
                        (sweep.at + 1, was, now),
                        (&mut sweeps, dirty),
                        work,
                    );
                }
            }
            if sweep.at + 1 < sweep.end {
                sweeps.push(Reverse(Sweep {
                    at: sweep.at + 1,
                    found: false,
                    ..sweep
                }));
            }
        }
    }

    /// docs/spec/fields/conflicts.yaml, Reflowed
    fn flip(&mut self, rows: &Rows, at: usize, skipped: bool) {
        let (item, key) = (self.moves[at].item, self.moves[at].key);
        let Some(held) = self.items.get_mut(&item) else {
            return;
        };
        let Some(placement) = held
            .placements
            .iter_mut()
            .find(|placement| placement.key == key)
        else {
            return;
        };
        self.moves[at].skipped = skipped;
        placement.skipped = skipped;
        let placement = *placement;
        if skipped {
            held.shown.retain(|shown| shown.key != key);
        } else {
            let seat = held
                .shown
                .partition_point(|other| Self::earlier(rows, other, Self::timed(&placement)));
            held.shown.insert(seat, placement);
        }
    }

    /// docs/spec/fields/conflicts.yaml, Cycle
    fn cycles(
        overlay: &Overlay,
        current: &Chosen<Id, Place>,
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
            at = look(overlay, current, &node).and_then(|place| place.0);
        }
        false
    }

    pub(super) fn span(&self, rows: &Rows, row: u32) -> (usize, usize) {
        if !self.tree {
            return (0, 0);
        }
        let low = self
            .moves
            .partition_point(|held| rows.order((held.row, held.index), (row, 0)) == Ordering::Less);
        let high = self.moves.partition_point(|held| {
            rows.order((held.row, held.index), (row, u32::MAX)) != Ordering::Greater
        });
        (low, high)
    }

    pub(super) fn unlog(
        &mut self,
        row: u32,
        stamp: u64,
        scope: &mut Scope<'_>,
    ) -> (Vec<Move>, Vec<Id>) {
        let rows = scope.rows;
        let (low, high) = self.span(rows, row);
        let mut dirty = Vec::new();
        if low == high {
            return (Vec::new(), dirty);
        }
        let (_, writer, counter, _) = rows.key(row, 0);
        let landing: Order = (stamp, writer, counter, 0);
        let into = self
            .moves
            .partition_point(|held| rows.key(held.row, held.index) < landing);
        if !scope.lenses.is_empty() {
            self.stand(scope.lenses.len());
            let Self {
                moves,
                current,
                stances,
                ..
            } = self;
            for (lens, stance) in scope.lenses.iter().zip(stances.iter_mut()) {
                stance.lower(rows, moves, current, into.min(low));
                if lens.seen.knows(rows.dot(row)) {
                    let from = stance.position(rows, row, 0);
                    stance.rewind(from, scope.work);
                    let mut kept = stance.log.split_off(from);
                    kept.retain(|held| held.row != row);
                    stance.log.append(&mut kept);
                    stance.replay(from, current, scope.work);
                }
            }
        }
        if into == low || into == high {
            return (Vec::new(), dirty);
        }
        let block = self.moves[low..high].to_vec();
        for at in (low..high).rev() {
            self.reflow(rows, 0..0, Some(at), &mut dirty, scope.work);
            let held = self.moves.remove(at);
            if let Some(item) = self.items.get_mut(&held.item) {
                item.placements
                    .retain(|placement| placement.key != held.key);
                item.shown.retain(|placement| placement.key != held.key);
            }
        }
        (block, dirty)
    }

    /// docs/spec/fields/merge.yaml, Unsettled
    pub(super) fn restamp(
        &mut self,
        row: u32,
        (block, mut dirty): (Vec<Move>, Vec<Id>),
        scope: &mut Scope<'_>,
    ) {
        let rows = scope.rows;
        if self.tree {
            if !block.is_empty() {
                let at = self.moves.partition_point(|held| {
                    rows.order((held.row, held.index), (row, 0)) == Ordering::Less
                });
                let len = block.len();
                for held in &block {
                    let placement = Placement {
                        row: held.row,
                        index: held.index,
                        key: held.key,
                        parent: held.parent,
                        skipped: true,
                    };
                    if let Some(item) = self.items.get_mut(&held.item) {
                        let seat = item.placements.partition_point(|other| {
                            Self::earlier(rows, other, Self::timed(&placement))
                        });
                        item.placements.insert(seat, placement);
                    }
                }
                self.moves.splice(
                    at..at,
                    block.into_iter().map(|held| Move {
                        prior: None,
                        skipped: true,
                        ..held
                    }),
                );
                self.reflow(rows, at..at + len, None, &mut dirty, scope.work);
            }
            self.relog(row, &mut dirty, scope);
        } else if let Some(items) = self.touched.get(&row).cloned() {
            for item in items {
                self.newest(rows, &item, scope.work);
                self.refresh(&item, scope);
            }
        }
    }

    fn relog(&mut self, row: u32, dirty: &mut Vec<Id>, scope: &mut Scope<'_>) {
        if scope.lenses.is_empty() {
            return;
        }
        let (low, high) = self.span(scope.rows, row);
        dirty.extend(self.moves[low..high].iter().map(|held| held.item));
        if low < high {
            let key = scope.rows.key(row, 0);
            let Self {
                moves,
                current,
                stances,
                ..
            } = self;
            for (lens, stance) in scope.lenses.iter().zip(stances.iter_mut()) {
                stance.start = Some(stance.start.map_or(key, |start| start.min(key)));
                if lens.seen.knows(scope.rows.dot(row)) {
                    let from = stance.position(scope.rows, row, 0);
                    stance.rewind(from, scope.work);
                    stance
                        .log
                        .splice(from..from, moves[low..high].iter().cloned());
                    stance.replay(from, current, scope.work);
                    dirty.extend(stance.log[from..].iter().map(|held| held.item));
                }
            }
        }
        for item in dirty.iter() {
            self.refresh(item, scope);
        }
    }

    pub(super) fn placer(&self, item: &Id) -> Option<u32> {
        self.items
            .get(item)?
            .placements
            .iter()
            .find(|placement| placement.key == *item)
            .map(|placement| placement.row)
    }

    pub(super) fn minter(&self, parent: Option<&Id>, id: &Id) -> Option<u32> {
        let sequence = self.sequences.get(&parent.copied())?;
        sequence.find(id).map(|node| sequence.row(node))
    }

    pub(super) fn unseat(
        &mut self,
        parent: Option<&Id>,
        first: &Id,
        len: u32,
        work: &mut Work,
    ) -> bool {
        let Some(sequence) = self.sequences.get_mut(&parent.copied()) else {
            return false;
        };
        for offset in (0..len).rev() {
            let Some(node) = sequence.find(&first.add(offset)) else {
                return false;
            };
            if !sequence.leaf(node) {
                return false;
            }
            for stance in &mut self.stances {
                if let Some(shifts) = stance.shifts.get_mut(&parent.copied()) {
                    shifts.drop(node);
                }
            }
            sequence.unseat(node, work);
        }
        true
    }

    pub(super) fn reseat(
        &mut self,
        (parent, left, right, side): (Option<&Id>, Option<&Id>, Option<&Id>, Side),
        first: &Id,
        len: u32,
        scope: &mut Scope<'_>,
    ) {
        self.stand(scope.lenses.len());
        let Some(sequence) = self.sequences.get_mut(&parent.copied()) else {
            return;
        };
        let left = left.and_then(|id| sequence.find(id)).unwrap_or(ROOT);
        let right = right.and_then(|id| sequence.find(id)).unwrap_or(NONE);
        sequence.reseat((left, right, side), first, len, false, scope.work);
        for offset in 0..len {
            let key = first.add(offset);
            let Some(item) = self.keys.get(&key).copied() else {
                continue;
            };
            let shown = self.current.get(&item) == Some(&(parent.copied(), key))
                && self
                    .items
                    .get(&item)
                    .is_some_and(|held| held.retracts.is_empty());
            if shown {
                self.flag(&(parent.copied(), key), true, scope.work);
            }
            self.refresh(&item, scope);
        }
    }

    pub(super) fn retract(&mut self, items: &[Id], row: u32, scope: &mut Scope<'_>) {
        for item in items {
            let Some(held) = self.items.get_mut(item) else {
                continue;
            };
            held.retracts.push(row);
            if held.retracts.len() == 1
                && let Some(place) = self.current.get(item).copied()
            {
                self.flag(&place, false, scope.work);
            }
            self.touch(row, item);
            self.refresh(item, scope);
        }
    }

    pub(super) fn unretract(&mut self, items: &[Id], row: u32, scope: &mut Scope<'_>) {
        for item in items {
            let Some(held) = self.items.get_mut(item) else {
                continue;
            };
            held.retracts.retain(|by| *by != row);
            if held.retracts.is_empty()
                && let Some(place) = self.current.get(item).copied()
            {
                self.flag(&place, true, scope.work);
            }
            self.refresh(item, scope);
        }
    }

    /// docs/spec/fields/merge.yaml, Positioned
    pub(super) fn places(&self, lens: usize) -> Option<&Overlay> {
        self.stances.get(lens).map(|stance| &stance.places)
    }

    pub(super) fn overlay(&self, rows: &Rows, seen: &Seen, work: &mut Work) -> Overlay {
        let mut overlay = Overlay::default();
        if seen.whole() {
            return overlay;
        }
        if self.tree {
            let start = seen
                .unknown
                .iter()
                .map(|row| self.span(rows, *row))
                .filter(|(low, high)| low < high)
                .map(|(low, _)| low)
                .min();
            let Some(start) = start else {
                return overlay;
            };
            for held in self.moves[start..].iter().rev() {
                work.undone += 1;
                if !held.skipped {
                    overlay.insert(held.item, held.prior);
                }
            }
            for held in &self.moves[start..] {
                if !seen.knows(rows.dot(held.row)) {
                    continue;
                }
                work.replayed += 1;
                if !Self::cycles(
                    &overlay,
                    &self.current,
                    &held.item,
                    held.parent.as_ref(),
                    work,
                ) {
                    overlay.insert(held.item, Some((held.parent, held.key)));
                }
            }
        } else {
            for row in &seen.unknown {
                for item in self.touched.get(row).map_or(&[][..], Vec::as_slice) {
                    work.corrected += 1;
                    let newest = self.items.get(item).and_then(|held| {
                        held.placements
                            .iter()
                            .filter(|placement| seen.knows(rows.dot(placement.row)))
                            .max_by(|a, b| rows.order((a.row, a.index), (b.row, b.index)))
                            .map(|placement| (placement.parent, placement.key))
                    });
                    overlay.insert(*item, newest);
                }
            }
        }
        overlay
    }

    fn retracted(&self, rows: &Rows, seen: &Seen, item: &Id) -> bool {
        self.items
            .get(item)
            .is_none_or(|held| held.retracts.iter().any(|row| seen.knows(rows.dot(*row))))
    }

    /// docs/spec/fields/conflicts.yaml, Retracted
    pub(super) fn gone(
        &self,
        rows: &Rows,
        seen: &Seen,
        overlay: &Overlay,
        item: &Id,
        memo: &mut Chosen<Id, bool>,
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
            if self.retracted(rows, seen, &node) {
                gone = true;
                break;
            }
            at = if self.tree {
                look(overlay, &self.current, &node).and_then(|place| place.0)
            } else {
                None
            };
        }
        for node in chain {
            memo.insert(node, gone);
        }
        gone
    }

    fn shows(
        &self,
        rows: &Rows,
        seen: &Seen,
        overlay: &Overlay,
        (node, key): (u32, &Id),
        sequence: &Positions,
    ) -> Option<Id> {
        let item = self.keys.get(key)?;
        let shown = seen.knows(rows.dot(sequence.row(node)))
            && look(overlay, &self.current, item).is_some_and(|place| place.1 == *key)
            && !self.retracted(rows, seen, item);
        shown.then_some(*item)
    }

    pub(super) fn reached(&self, rows: &Rows, seen: &Seen, work: &mut Work) -> bool {
        self.sequences
            .get(&None)
            .is_some_and(|root| root.reached(&|node| seen.knows(rows.dot(root.row(node))), work))
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "one walk of a sequence at a view"
    )]
    pub(super) fn rendered(
        &self,
        rows: &Rows,
        seen: &Seen,
        overlay: &Overlay,
        parent: Option<&Id>,
        memo: &mut Chosen<Id, bool>,
        work: &mut Work,
        each: &mut dyn FnMut(&Id) -> bool,
    ) {
        if parent.is_some_and(|parent| self.gone(rows, seen, overlay, parent, memo)) {
            return;
        }
        let Some(sequence) = self.sequences.get(&parent.copied()) else {
            return;
        };
        let whole = seen.whole();
        sequence.each(work, &mut |node, flagged, _| {
            let key = sequence.id(node);
            let item = if whole {
                flagged.then(|| self.keys.get(&key).copied()).flatten()
            } else {
                self.shows(rows, seen, overlay, (node, &key), sequence)
            };
            item.is_none_or(|item| each(&item))
        });
    }

    fn nth(
        &self,
        rows: &Rows,
        seen: &Seen,
        stance: Option<&Stance>,
        (parent, rank, skip): (Option<&Id>, u64, Option<&Id>),
        work: &mut Work,
    ) -> Option<u32> {
        let sequence = self.sequences.get(&parent.copied())?;
        let shifts = stance.and_then(|stance| stance.shifts.get(&parent.copied()));
        let empty = Overlay::default();
        let places = stance.map_or(&empty, |stance| &stance.places);
        let skipped = skip.and_then(|item| {
            let place = look(places, &self.current, item)?;
            if place.0.as_ref() != parent {
                return None;
            }
            let node = sequence.find(&place.1)?;
            self.shows(rows, seen, places, (node, &place.1), sequence)?;
            Some(node)
        });
        let rank = match skipped {
            Some(node) => {
                let held = match shifts {
                    Some(shifts) => shifts.rank(sequence, node, work),
                    None => sequence.before(node, work).1,
                };
                if held <= rank { rank + 1 } else { rank }
            }
            None => rank,
        };
        match shifts {
            Some(shifts) => shifts.seek(sequence, rank, work),
            None => sequence.seek(rank, work),
        }
    }

    /// docs/spec/fields/conflicts.yaml, Origins
    pub(super) fn origin(
        &self,
        rows: &Rows,
        (seen, lens): (&Seen, Option<usize>),
        (parent, rank, skip): (Option<&Id>, u64, Option<&Id>),
        work: &mut Work,
    ) -> Option<(Option<Id>, Option<Id>, Side)> {
        let stance = lens.and_then(|at| self.stances.get(at));
        let empty = Overlay::default();
        let places = stance.map_or(&empty, |stance| &stance.places);
        let mut memo = Chosen::default();
        let gone = parent.is_some_and(|parent| self.gone(rows, seen, places, parent, &mut memo));
        let left = match rank {
            0 => ROOT,
            _ if gone => return None,
            _ => self.nth(rows, seen, stance, (parent, rank - 1, skip), work)?,
        };
        let Some(sequence) = self.sequences.get(&parent.copied()) else {
            return Some((None, None, Side::Right));
        };
        let known = |node: u32| seen.knows(rows.dot(sequence.row(node)));
        let (left, right, side) = sequence.origin(left, &known, work);
        let id = |node: u32| (node != ROOT && node != NONE).then(|| sequence.id(node));
        Some((id(left), id(right), side))
    }

    /// docs/spec/fields/merge.yaml, Purged
    pub(super) fn purge(&mut self, rows: &Rows, covered: &dyn Fn(u32) -> bool, work: &mut Work) {
        let mut touched = Vec::new();
        self.touched.retain(|row, items| {
            let keep = !covered(*row);
            if !keep {
                touched.append(items);
            }
            keep
        });
        if self.tree {
            let covered_prefix = self
                .moves
                .iter()
                .take_while(|held| covered(held.row))
                .count();
            work.walked += u64::try_from(covered_prefix).unwrap_or(u64::MAX);
            self.moves.drain(..covered_prefix);
            return;
        }
        touched.sort_unstable();
        touched.dedup();
        for item in touched {
            work.walked += 1;
            let Some(held) = self.items.get_mut(&item) else {
                continue;
            };
            let newest = held
                .placements
                .iter()
                .filter(|placement| covered(placement.row))
                .max_by(|a, b| rows.order((a.row, a.index), (b.row, b.index)))
                .map(|placement| (placement.row, placement.index));
            held.placements.retain(|placement| {
                !covered(placement.row) || Some((placement.row, placement.index)) == newest
            });
            if let Some(kept) = held.retracts.iter().copied().find(|row| covered(*row)) {
                held.retracts.retain(|row| *row == kept || !covered(*row));
            }
        }
    }
}

#[cfg(feature = "counters")]
impl List {
    pub(super) fn audit(&self) -> bool {
        let mut places: Chosen<Id, Place> = self.current.clone();
        for held in self.moves.iter().rev().filter(|held| !held.skipped) {
            match held.prior {
                Some(place) => places.insert(held.item, place),
                None => places.remove(&held.item),
            };
        }
        let mut work = Work::default();
        for held in &self.moves {
            let prior = places.get(&held.item).copied();
            let skipped = Self::cycles(
                &Overlay::default(),
                &places,
                &held.item,
                held.parent.as_ref(),
                &mut work,
            );
            if skipped != held.skipped || (!skipped && prior != held.prior) {
                return false;
            }
            if !skipped {
                places.insert(held.item, (held.parent, held.key));
            }
        }
        !self.tree || places == self.current
    }

    pub(super) fn slots(&self) -> (usize, usize) {
        self.sequences
            .values()
            .fold((0, 0), |(all, used), sequence| {
                let (more, live) = sequence.slots();
                (all + more, used + live)
            })
    }

    pub(super) fn placed(&self, parent: Option<&Id>) -> Vec<super::Placed> {
        self.sequences
            .get(&parent.copied())
            .map_or_else(Vec::new, Positions::placed)
    }

    pub(super) fn shape(
        &self,
        rows: &Rows,
        out: &mut value::Writer,
        dot: &dyn Fn(&mut value::Writer, u32),
    ) {
        let mut parents: Vec<&Option<Id>> = self.sequences.keys().collect();
        parents.sort_unstable();
        for parent in parents {
            out.option(parent.as_ref(), &mut |out, id| out.raw(&id.bytes()));
            let Some(sequence) = self.sequences.get(parent) else {
                continue;
            };
            for at in sequence.ordered() {
                let (parent, side) = sequence.parent(at);
                let id = sequence.id(at);
                out.raw(&id.bytes());
                out.raw(&sequence.id(parent).bytes());
                out.bool(side == Side::Left);
                dot(out, sequence.row(at));
                out.option(self.keys.get(&id), &mut |out, id| out.raw(&id.bytes()));
            }
        }
        let mut items: Vec<(&Id, &Item)> = self.items.iter().collect();
        items.sort_unstable_by_key(|(id, _)| **id);
        for (id, item) in items {
            out.raw(&id.bytes());
            out.option(item.value.as_ref(), &mut |out, value| value.write(out));
            let mut retracts: Vec<_> = item
                .retracts
                .iter()
                .map(|row| rows.name(rows.dot(*row)))
                .collect();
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
