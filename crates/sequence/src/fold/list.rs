use std::cmp::Ordering;

use rustc_hash::{FxHashMap, FxHashSet};
use value::Value;

use crate::id::Id;

use super::positions::{Positions, Shifts, ROOT};
use super::row::Side;
use super::rows::{Lens, Order, Rows, Scope, Seen, NONE};
use super::Work;

pub(super) type Place = (Option<Id>, Id);

pub(super) type Overlay = FxHashMap<Id, Option<Place>>;

pub(super) struct Item {
    pub(super) value: Option<Value>,
    placements: Vec<(u32, u32, Id, Option<Id>)>,
    retracts: Vec<u32>,
}

#[derive(Clone)]
struct Move {
    row: u32,
    index: u32,
    item: Id,
    key: Id,
    parent: Option<Id>,
    prior: Option<Place>,
    skipped: bool,
}

pub(super) type Placing = (Id, bool, Option<Value>);

#[derive(Default)]
struct Stance {
    places: Overlay,
    shifts: FxHashMap<Option<Id>, Shifts>,
    log: Vec<Move>,
    start: Option<Order>,
}

/// docs/spec/fields/conflicts.yaml, Placements
pub(super) struct List {
    pub(super) tree: bool,
    sequences: FxHashMap<Option<Id>, Positions>,
    keys: FxHashMap<Id, Id>,
    pub(super) items: FxHashMap<Id, Item>,
    moves: Vec<Move>,
    current: FxHashMap<Id, Place>,
    touched: FxHashMap<u32, Vec<Id>>,
    stances: Vec<Stance>,
}

fn look<'a>(
    overlay: &'a Overlay,
    current: &'a FxHashMap<Id, Place>,
    item: &Id,
) -> Option<&'a Place> {
    match overlay.get(item) {
        Some(place) => place.as_ref(),
        None => current.get(item),
    }
}

impl Stance {
    fn lower(&mut self, rows: &Rows, moves: &[Move], current: &FxHashMap<Id, Place>, at: usize) {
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

    fn replay(&mut self, at: usize, current: &FxHashMap<Id, Place>, work: &mut Work) {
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
            sequences: FxHashMap::default(),
            keys: FxHashMap::default(),
            items: FxHashMap::default(),
            moves: Vec::new(),
            current: FxHashMap::default(),
            touched: FxHashMap::default(),
            stances: Vec::new(),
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

    pub(super) fn forget(&mut self, row: u32) {
        self.touched.remove(&row);
    }

    pub(super) fn blur(&mut self) {
        self.stances.clear();
    }

    fn stand(&mut self, lenses: usize) {
        while self.stances.len() < lenses {
            self.stances.push(Stance::default());
        }
    }

    fn flag(&mut self, place: &Place, shown: bool, work: &mut Work) {
        if let Some(sequence) = self.sequences.get_mut(&place.0) {
            if let Some(node) = sequence.find(&place.1) {
                sequence.show(node, shown, work);
            }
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
                    .filter(|placement| seen.knows(rows, placement.0))
                    .max_by(|a, b| rows.order((a.0, a.1), (b.0, b.1)))
                    .map(|placement| (placement.3, placement.2))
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
        let retracted = held.retracts.iter().any(|row| seen.knows(rows, *row));
        let at_lens = look(&stance.places, current, item).copied();
        for (_, _, key, parent) in &held.placements {
            let Some(sequence) = sequences.get(parent) else {
                continue;
            };
            let Some(node) = sequence.find(key) else {
                continue;
            };
            let flagged = current.get(item) == Some(&(*parent, *key)) && held.retracts.is_empty();
            let visible = seen.knows(rows, sequence.nodes[node as usize].row)
                && at_lens.is_some_and(|place| place.1 == *key)
                && !retracted;
            let shifts = stance.shifts.entry(*parent).or_insert_with(Shifts::new);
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
            let gone: FxHashSet<u32> = leaving.iter().copied().collect();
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
            if lens.seen.knows(scope.rows, row) {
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
            if !lens.seen.knows(scope.rows, row) {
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

    fn places(&self, from: usize, lenses: usize) -> Vec<(Id, Option<Place>)> {
        if lenses == 0 {
            return Vec::new();
        }
        self.moves[from..]
            .iter()
            .map(|held| (held.item, self.current.get(&held.item).copied()))
            .collect()
    }

    fn changed(&mut self, before: Vec<(Id, Option<Place>)>, scope: &mut Scope<'_>) {
        for (item, place) in before {
            if self.current.get(&item).copied() != place {
                self.refresh(&item, scope);
            }
        }
    }

    pub(super) fn place(
        &mut self,
        (parent, left, right, side): (Option<&Id>, Option<&Id>, Option<&Id>, Side),
        first: &Id,
        placing: Vec<Placing>,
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
        let mut before = Vec::new();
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
                    skipped: false,
                })
                .collect();
            dirty = self.arrive(at, &moved, scope);
            before = self.places(at, scope.lenses.len());
            self.rewind(at, scope.work);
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
                        retracts: Vec::new(),
                    },
                );
            }
            self.keys.insert(key, item);
            if let Some(held) = self.items.get_mut(&item) {
                held.placements.push((row, index, key, parent.copied()));
            }
            self.touch(row, &item);
            if at.is_none() {
                self.newest(rows, &item, scope.work);
            }
            dirty.push(item);
        }
        if let Some(at) = at {
            self.replay(at, scope.work);
        }
        self.changed(before, scope);
        if !scope.lenses.is_empty() {
            for item in &dirty {
                self.refresh(item, scope);
            }
        }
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
                .find(|placement| placement.2 == *key)
                .and_then(|placement| placement.3),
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
        if let Some(held) = self.items.get_mut(&item) {
            held.placements.retain(|placement| placement.2 != *key);
        }
        let mut dirty = Vec::new();
        let mut before = Vec::new();
        if self.tree {
            let (low, high) = self.span(rows, row);
            if let Some(at) = (low..high).rev().find(|at| {
                let held = &self.moves[*at];
                held.index == index && held.key == *key
            }) {
                dirty = self.leave(at, (row, index, key), scope);
                before = self.places(at, scope.lenses.len());
                self.rewind(at, scope.work);
                self.moves.remove(at);
                self.replay(at, scope.work);
            }
        } else {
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
        self.changed(before, scope);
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
                .max_by(|a, b| rows.order((a.0, a.1), (b.0, b.1)))
                .map(|placement| (placement.3, placement.2))
        });
        self.set(item, newest, work);
    }

    fn rewind(&mut self, at: usize, work: &mut Work) {
        for index in (at..self.moves.len()).rev() {
            work.undone += 1;
            let (skipped, item, prior) = {
                let held = &self.moves[index];
                (held.skipped, held.item, held.prior)
            };
            if !skipped {
                self.set(&item, prior, work);
            }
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
            let skipped = Self::cycles(
                &Overlay::default(),
                &self.current,
                &item,
                parent.as_ref(),
                work,
            );
            if !skipped {
                self.set(&item, Some((parent, key)), work);
            }
            let held = &mut self.moves[index];
            held.prior = prior;
            held.skipped = skipped;
        }
    }

    /// docs/spec/fields/conflicts.yaml, Cycle
    fn cycles(
        overlay: &Overlay,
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

    pub(super) fn unlog(&mut self, row: u32, stamp: u64, scope: &mut Scope<'_>) {
        let (low, high) = self.span(scope.rows, row);
        if low == high || scope.lenses.is_empty() {
            return;
        }
        self.stand(scope.lenses.len());
        let (_, writer, counter, _) = scope.rows.key(row, 0);
        let landing: Order = (stamp, writer, counter, 0);
        let into = self
            .moves
            .partition_point(|held| scope.rows.key(held.row, held.index) < landing);
        let Self {
            moves,
            current,
            stances,
            ..
        } = self;
        for (lens, stance) in scope.lenses.iter().zip(stances.iter_mut()) {
            stance.lower(scope.rows, moves, current, into.min(low));
            if lens.seen.knows(scope.rows, row) {
                let from = stance.position(scope.rows, row, 0);
                stance.rewind(from, scope.work);
                let mut kept = stance.log.split_off(from);
                kept.retain(|held| held.row != row);
                stance.log.append(&mut kept);
                stance.replay(from, current, scope.work);
            }
        }
    }

    /// docs/spec/fields/merge.yaml, Pending
    pub(super) fn restamp(&mut self, row: u32, (low, high): (usize, usize), scope: &mut Scope<'_>) {
        let rows = scope.rows;
        if self.tree {
            if low == high {
                return;
            }
            let order = |held: &Move| rows.order((held.row, held.index), (row, 0));
            let before = low.checked_sub(1).map(|at| &self.moves[at]);
            let after = self.moves.get(high);
            if !(before.is_none_or(|held| order(held) == Ordering::Less)
                && after.is_none_or(|held| order(held) == Ordering::Greater))
            {
                let into = self.moves[..low]
                    .partition_point(|held| order(held) == Ordering::Less)
                    .min(low);
                let past =
                    high + self.moves[high..].partition_point(|held| order(held) == Ordering::Less);
                let from = into.min(low);
                let earlier = self.places(from, scope.lenses.len());
                self.rewind(from, scope.work);
                let block: Vec<Move> = self.moves.drain(low..high).collect();
                let landing = if past > high {
                    past - (high - low)
                } else {
                    into
                };
                for (offset, held) in block.into_iter().enumerate() {
                    self.moves.insert(landing + offset, held);
                }
                self.replay(from.min(landing), scope.work);
                self.changed(earlier, scope);
            }
            self.relog(row, scope);
        } else if let Some(items) = self.touched.get(&row).cloned() {
            for item in items {
                self.newest(rows, &item, scope.work);
                self.refresh(&item, scope);
            }
        }
    }

    fn relog(&mut self, row: u32, scope: &mut Scope<'_>) {
        if scope.lenses.is_empty() {
            return;
        }
        let (low, high) = self.span(scope.rows, row);
        if low == high {
            return;
        }
        let mut dirty: Vec<Id> = self.moves[low..high].iter().map(|held| held.item).collect();
        let key = scope.rows.key(row, 0);
        let Self {
            moves,
            current,
            stances,
            ..
        } = self;
        for (lens, stance) in scope.lenses.iter().zip(stances.iter_mut()) {
            stance.start = Some(stance.start.map_or(key, |start| start.min(key)));
            if lens.seen.knows(scope.rows, row) {
                let from = stance.position(scope.rows, row, 0);
                stance.rewind(from, scope.work);
                stance
                    .log
                    .splice(from..from, moves[low..high].iter().cloned());
                stance.replay(from, current, scope.work);
                dirty.extend(stance.log[from..].iter().map(|held| held.item));
            }
        }
        for item in &dirty {
            self.refresh(item, scope);
        }
    }

    pub(super) fn retract(&mut self, items: &[Id], row: u32, scope: &mut Scope<'_>) {
        for item in items {
            let Some(held) = self.items.get_mut(item) else {
                continue;
            };
            held.retracts.push(row);
            if held.retracts.len() == 1 {
                if let Some(place) = self.current.get(item).copied() {
                    self.flag(&place, false, scope.work);
                }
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
            if held.retracts.is_empty() {
                if let Some(place) = self.current.get(item).copied() {
                    self.flag(&place, true, scope.work);
                }
            }
            self.refresh(item, scope);
        }
    }

    /// docs/spec/fields/merge.yaml, Filter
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
                if !seen.knows(rows, held.row) {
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
                            .filter(|placement| seen.knows(rows, placement.0))
                            .max_by(|a, b| rows.order((a.0, a.1), (b.0, b.1)))
                            .map(|placement| (placement.3, placement.2))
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
            .is_none_or(|held| held.retracts.iter().any(|row| seen.knows(rows, *row)))
    }

    /// docs/spec/fields/conflicts.yaml, Retracted
    pub(super) fn gone(
        &self,
        rows: &Rows,
        seen: &Seen,
        overlay: &Overlay,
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
        let shown = seen.knows(rows, sequence.nodes[node as usize].row)
            && look(overlay, &self.current, item).is_some_and(|place| place.1 == *key)
            && !self.retracted(rows, seen, item);
        shown.then_some(*item)
    }

    pub(super) fn reached(&self, rows: &Rows, seen: &Seen, work: &mut Work) -> bool {
        self.sequences
            .get(&None)
            .is_some_and(|root| root.reached(rows, seen, work))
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
        memo: &mut FxHashMap<Id, bool>,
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
            let key = sequence.nodes[node as usize].id;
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
                if held <= rank {
                    rank + 1
                } else {
                    rank
                }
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
        let mut memo = FxHashMap::default();
        let gone = parent.is_some_and(|parent| self.gone(rows, seen, places, parent, &mut memo));
        let left = match rank {
            0 => ROOT,
            _ if gone => return None,
            _ => self.nth(rows, seen, stance, (parent, rank - 1, skip), work)?,
        };
        let Some(sequence) = self.sequences.get(&parent.copied()) else {
            return Some((None, None, Side::Right));
        };
        let known = |node: u32| seen.knows(rows, sequence.nodes[node as usize].row);
        let (left, right, side) = sequence.origin(left, &known, work);
        let id =
            |node: u32| (node != ROOT && node != NONE).then(|| sequence.nodes[node as usize].id);
        Some((id(left), id(right), side))
    }

    /// docs/spec/fields/merge.yaml, Purged
    pub(super) fn purge(&mut self, rows: &Rows, covered: &dyn Fn(u32) -> bool) {
        self.touched.retain(|row, _| !covered(*row));
        if self.tree {
            return;
        }
        for held in self.items.values_mut() {
            let newest = held
                .placements
                .iter()
                .filter(|placement| covered(placement.0))
                .max_by(|a, b| rows.order((a.0, a.1), (b.0, b.1)))
                .map(|placement| (placement.0, placement.1));
            held.placements.retain(|placement| {
                !covered(placement.0) || Some((placement.0, placement.1)) == newest
            });
            if let Some(kept) = held.retracts.iter().copied().find(|row| covered(*row)) {
                held.retracts.retain(|row| *row == kept || !covered(*row));
            }
        }
    }
}

#[cfg(feature = "bench")]
impl List {
    pub(super) fn slots(&self) -> (usize, usize) {
        self.sequences
            .values()
            .fold((0, 0), |(all, used), sequence| {
                let (more, live) = sequence.slots();
                (all + more, used + live)
            })
    }

    pub(super) fn placed(&self, parent: Option<&Id>) -> Vec<super::seat::Placed> {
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
                let node = &sequence.nodes[at as usize];
                out.raw(&node.id.bytes());
                out.raw(&sequence.nodes[node.parent as usize].id.bytes());
                out.bool(node.side == Side::Left);
                dot(out, node.row);
                out.option(self.keys.get(&node.id), &mut |out, id| out.raw(&id.bytes()));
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
