//! docs/spec/sync/peers.yaml, Marked, Decided, Withdrawn, Union, Own, Unsigned, Departed

use std::collections::BTreeSet;
use std::ops::Bound::{Excluded, Unbounded};

use sequence::room::{Author, Marks, Reference};

use super::frame::{Motion, Principal, Stage};
use super::key::{CellKey, FrameId, RowKey, UnitKey};
use super::records::Answer;
use super::state::Room;
use super::work::{UNPLACED, count};

impl Room {
    fn restate(&mut self, record: FrameId, from: &Principal, to: Principal) {
        if let Some(frame) = self
            .frames
            .get_mut(&record)
            .filter(|frame| frame.principal == *from)
        {
            frame.principal = to;
        }
    }

    #[must_use]
    pub(super) fn motion(&self, author: Author, turn: u32, op: u32) -> Motion {
        self.frames
            .get(&FrameId::new(author, turn))
            .and_then(|held| {
                let at = held.motions.binary_search_by_key(&op, |(at, _)| *at).ok()?;
                held.motions.get(at).map(|(_, motion)| *motion)
            })
            .unwrap_or_default()
    }

    /// docs/spec/sync/peers.yaml, Departed
    #[must_use]
    pub(super) fn departs(&self, unit: &UnitKey) -> bool {
        let me = self.me;
        self.index
            .range((unit.clone(), me, 0, 0)..=(unit.clone(), me, u32::MAX, u32::MAX))
            .any(|(_, _, turn, op)| self.motion(me, *turn, *op) == Motion::Depart)
    }

    /// docs/spec/sync/peers.yaml, Own
    pub fn answered(&mut self, writer: &[u8; 17], counter: u64) {
        if let Some(id) = self.principals.get(&(*writer, counter)).copied()
            && let Some(held) = self.frames.get_mut(&id)
        {
            if held.principal != Principal::Unnamed {
                held.principal = Principal::Named;
            }
            self.unsettled.insert(id);
        }
    }

    /// docs/spec/sync/peers.yaml, Unproved, Unsigned, Unmade
    pub fn unsign(&mut self, key: (Author, u32), units: Vec<u32>) {
        if let Some(held) = self.frames.get_mut(&FrameId::new(key.0, key.1)) {
            let taken = units.iter().copied().collect();
            held.principal = Principal::Unsigned(units);
            self.withdraw(key, &taken);
        }
    }

    /// docs/spec/sync/peers.yaml, Kept
    pub(super) fn awaits(&self, author: Author, turn: u32) -> Answer {
        match self
            .frames
            .get(&FrameId::new(author, turn))
            .map(|held| &held.principal)
        {
            Some(Principal::Owed) => Answer::Owed,
            Some(Principal::Unsigned(units)) => Answer::Unsigned(units.clone()),
            Some(Principal::Unnamed | Principal::Named) | None => Answer::Heard,
        }
    }

    /// docs/spec/sync/peers.yaml, Unsigned
    #[must_use]
    pub fn unsigned(&self) -> Vec<((Author, u32), Vec<u32>)> {
        self.frames
            .range(FrameId::first(self.me)..=FrameId::last(self.me))
            .filter_map(|(id, held)| match &held.principal {
                Principal::Unsigned(units) => Some(((id.author, id.turn), units.clone())),
                Principal::Unnamed | Principal::Named | Principal::Owed => None,
            })
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Kept
    pub(super) fn owe(&mut self, author: Author, turn: u32) {
        self.restate(
            FrameId::new(author, turn),
            &Principal::Named,
            Principal::Owed,
        );
    }

    pub(super) fn op(&self, reference: &Reference, cell: &CellKey) -> u32 {
        self.cited_frame(&reference.digest)
            .and_then(|(_, held)| held.position(cell))
            .and_then(|op| u32::try_from(op).ok())
            .unwrap_or(0)
    }

    /// docs/spec/sync/peers.yaml, Landed
    pub(super) fn land(
        &mut self,
        unit: &UnitKey,
        cells: &[(CellKey, Option<(Reference, u32)>)],
        marks: Marks,
    ) {
        for (cell, source) in cells {
            if !self.cells.contains_key(cell) {
                if let Some((reference, _)) = source
                    && !self.cut(reference.author, reference.turn)
                {
                    self.tops
                        .entry(reference.era)
                        .or_default()
                        .source(*reference);
                }
                continue;
            }
            self.landed(cell, source.as_ref());
        }
        let mut decided = Vec::new();
        for (author, mark) in marks.iter(&self.scope) {
            decided.extend(
                self.index
                    .range((unit.clone(), author, 0, 0)..(unit.clone(), author, mark, 0))
                    .map(|(_, author, turn, op)| (*author, *turn, *op)),
            );
        }
        self.settle(decided);
        if let Some(held) = self.units.get_mut(unit) {
            *held = marks;
        }
    }

    /// docs/spec/sync/peers.yaml, Frame; docs/spec/sync/pages.yaml, Applied
    pub(super) fn released(&mut self, table: u32, row: &RowKey) {
        let me = self.me;
        let last = Author {
            account: u32::MAX,
            device: u32::MAX,
        };
        let mut decided = Vec::new();
        let mut unit = CellKey::first_of(table, row.clone()).unit;
        loop {
            decided.extend(
                self.index
                    .range((unit.clone(), me, 0, 0)..=(unit.clone(), me, u32::MAX, u32::MAX))
                    .filter(|(_, author, turn, _)| {
                        let held = self.frames.get(&FrameId::new(*author, *turn));
                        held.is_some_and(|held| {
                            held.principal == Principal::Named
                                && matches!(held.stage, Stage::Placed { .. })
                        })
                    })
                    .map(|(_, author, turn, op)| (*author, *turn, *op)),
            );
            let past = (unit, last, u32::MAX, u32::MAX);
            match self.index.range((Excluded(past), Unbounded)).next() {
                Some((next, ..)) if next.of_row(table, row) => {
                    unit = next.clone();
                }
                _ => break,
            }
        }
        self.settle(decided);
    }

    /// docs/spec/sync/peers.yaml, Frame
    fn settle(&mut self, decided: Vec<(Author, u32, u32)>) {
        count(UNPLACED, decided.len());
        for key in decided {
            let Some(held) = self.frames.get_mut(&FrameId::new(key.0, key.1)) else {
                continue;
            };
            if let Stage::Placed { settled } = &mut held.stage {
                *settled = settled.saturating_add(1);
            }
            let Some(cell) = usize::try_from(key.2)
                .ok()
                .and_then(|op| held.writes.get(op))
                .map(|write| write.cell.clone())
            else {
                continue;
            };
            self.out(&cell, key);
        }
    }

    /// docs/spec/sync/peers.yaml, Listed
    #[must_use]
    pub fn units(&self, author: Author, turn: u32) -> Vec<u32> {
        let Some(held) = self.frames.get(&FrameId::new(author, turn)) else {
            return Vec::new();
        };
        let mut named = BTreeSet::new();
        held.writes
            .iter()
            .enumerate()
            .filter(|(_, write)| named.insert(write.unit()))
            .filter_map(|(op, _)| u32::try_from(op).ok())
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Union
    #[must_use]
    pub fn adds(&self, key: (Author, u32), units: &[u32], told: Option<&BTreeSet<u32>>) -> bool {
        let Some(held) = self.frames.get(&FrameId::new(key.0, key.1)) else {
            return false;
        };
        if held.writes.is_empty() {
            return told.is_none_or(|told| units.iter().any(|op| !told.contains(op)));
        }
        let unit = |op: &u32| {
            let write = held.writes.get(usize::try_from(*op).ok()?)?;
            Some(write.unit())
        };
        let told: BTreeSet<&UnitKey> = told.into_iter().flatten().filter_map(unit).collect();
        units
            .iter()
            .filter_map(unit)
            .any(|unit| !told.contains(unit))
    }

    /// docs/spec/sync/peers.yaml, Withdrawn
    pub fn withdraw(&mut self, key: (Author, u32), units: &BTreeSet<u32>) {
        let id = FrameId::new(key.0, key.1);
        let Some(held) = self.frames.get_mut(&id) else {
            return;
        };
        let withdrawn = held.withdrawn.get_or_insert_default();
        withdrawn.extend(units.iter().filter_map(|op| {
            let write = held.writes.get(usize::try_from(*op).ok()?)?;
            Some(write.unit().clone())
        }));
        let decided = held
            .writes
            .iter()
            .enumerate()
            .filter(|(_, write)| withdrawn.contains(write.unit()))
            .filter_map(|(op, write)| Some((write.unit(), u32::try_from(op).ok()?)))
            .filter(|(unit, op)| self.index.contains(&((*unit).clone(), key.0, key.1, *op)))
            .map(|(_, op)| (key.0, key.1, op))
            .collect();
        self.settle(decided);
        self.unsettled.insert(id);
    }
}
