//! docs/spec/sync/peers.yaml, Ranked, Absorbed, Sourced, Snapshot, Frame

use std::ops::Bound::{Excluded, Included, Unbounded};

use sequence::room::{Author, FrameId, Marks, Rank, Reference};

use super::cell::{Cell, Landed};
use super::frame::{Held, Snapshots, Stage};
use super::key::{CellKey, Effect, Op, UnitKey, Write};
use super::render::{Change, note};
use super::state::Room;
use super::work::{FLOORED, PLACED, UNPLACED, count};

impl Room {
    pub(super) fn stage(&mut self, id: FrameId, stage: Stage) {
        let Some(held) = self.frames.get_mut(&id) else {
            return;
        };
        if held.stage.ahead() {
            self.ahead.remove(&held.anchor());
        }
        if stage.ahead() {
            self.ahead.insert(held.anchor());
        }
        held.stage = stage;
    }

    pub(super) fn place(&mut self, id: FrameId, landings: &mut dyn Snapshots) {
        let Some(held) = self
            .frames
            .get(&id)
            .filter(|held| matches!(held.stage, Stage::Placed { .. }))
        else {
            return;
        };
        self.unsettled.insert(id);
        self.tops
            .entry(held.header.era)
            .or_default()
            .offer(held.header.reference());
        let writes: Vec<(Write, Rank)> = held
            .writes
            .iter()
            .enumerate()
            .map(|(op, write)| (write.clone(), held.rank(op)))
            .collect();
        let mut placed = Vec::with_capacity(writes.len());
        let mut settled = 0_u32;
        for (write, rank) in writes {
            if self.withdrawn(write.unit(), id) || self.marked(write.unit(), id, landings) {
                settled = settled.saturating_add(1);
            } else if !self.decided(write.unit(), id, landings) {
                placed.push((write, rank));
            }
        }
        if let Some(held) = self.frames.get_mut(&id)
            && let Stage::Placed { settled: was } = &mut held.stage
        {
            *was = was.saturating_add(settled);
        }
        count(PLACED, placed.len());
        for (write, rank) in placed {
            self.put(&write, rank, landings);
        }
    }

    fn put(&mut self, write: &Write, rank: Rank, landings: &mut dyn Snapshots) {
        self.moved.insert(write.cell.clone());
        self.index
            .insert((write.unit().clone(), rank.author, rank.turn, rank.op));
        let record = FrameId::new(rank.author, rank.turn);
        let absorbed = self.absorbed(record);
        let whole = self
            .frames
            .get(&record)
            .is_some_and(|frame| frame.header.whole);
        if !self.cells.contains_key(&write.cell) {
            self.open(&write.cell, landings);
        }
        let Some(cell) = self.cells.get_mut(&write.cell) else {
            return;
        };
        let key = (rank.author, rank.turn, rank.op);
        let placed = match write.effect {
            Effect::Sum(amount) => cell.sums.put(rank, amount),
            Effect::Reset => cell.resets.insert(rank),
        };
        if !placed {
            return;
        }
        if let Some(frame) = self.frames.get_mut(&record) {
            frame.standing = frame.standing.saturating_add(1);
        }
        if rank.author.account != self.me.account {
            self.claims.placed(&write.cell, record);
        }
        if write.effect == Effect::Reset {
            if !absorbed {
                cell.live.insert(rank);
            }
            if whole {
                cell.whole.insert(rank);
            } else if cell.below(rank) {
                self.shift(record, true);
            }
        }
        if placed {
            note(&mut self.changes, &write.cell, key, Change::Placed);
        }
    }

    /// docs/spec/sync/peers.yaml, Snapshot
    fn open(&mut self, at: &CellKey, landings: &mut dyn Snapshots) {
        if !self.units.contains_key(&at.unit) {
            let marks = landings.marks(&at.unit).unwrap_or_default();
            self.units.insert(at.unit.clone(), marks);
        }
        let source = landings.source(at);
        self.sourced(None, source.as_ref().map(|(reference, _)| reference));
        self.cells.insert(
            at.clone(),
            Cell {
                landed: source.as_ref().map(Landed::of),
                ..Cell::default()
            },
        );
    }

    pub(super) fn sourced(&mut self, before: Option<[u8; 32]>, source: Option<&Reference>) {
        if before == source.map(|reference| reference.digest) {
            return;
        }
        if let Some(before) = before
            && let Some(cited) = self.cited.get_mut(&before)
        {
            cited.sourced = cited.sourced.saturating_sub(1);
            self.uncite(&before);
        }
        if let Some(reference) = source {
            let cited = self.cited.entry(reference.digest).or_default();
            cited.sourced = cited.sourced.saturating_add(1);
            if cited.sourced == 1 && !self.cut(reference.author, reference.turn) {
                self.tops
                    .entry(reference.era)
                    .or_default()
                    .source(*reference);
            }
        }
    }

    pub(super) fn out(&mut self, cell: &CellKey, key: Op) -> bool {
        self.moved.insert(cell.clone());
        let id = FrameId::new(key.0, key.1);
        let live = self.live(key.0, key.1) && !self.withdrawn(&cell.unit, id);
        let value = self
            .value(key.0, key.1, key.2)
            .filter(|value| matches!(value, value::Value::Bytes(_) | value::Value::Array(_)))
            .cloned();
        let Some((rank, effect)) = self.frames.get(&id).and_then(|frame| {
            let op = usize::try_from(key.2).ok()?;
            Some((frame.rank(op), frame.writes.get(op)?.effect))
        }) else {
            return false;
        };
        let Some(held) = self.cells.get_mut(cell) else {
            return false;
        };
        let below = held.below(rank);
        match effect {
            Effect::Sum(_) => {
                if !held.sums.out(&rank) {
                    return false;
                }
            }
            Effect::Reset => {
                if !held.resets.remove(&rank) {
                    return false;
                }
                held.live.remove(&rank);
                held.whole.remove(&rank);
            }
        }
        let empty = held.is_empty();
        if key.0.account != self.me.account {
            self.claims.left(cell, id);
        }
        self.index.remove(&(cell.unit.clone(), key.0, key.1, key.2));
        note(&mut self.changes, cell, key, Change::Left { live, value });
        self.unsettled.insert(id);
        if let Some(frame) = self.frames.get_mut(&id) {
            frame.standing = frame.standing.saturating_sub(1);
            if frame.standing == 0 {
                self.claims.unclaim(id);
            }
        }
        if effect == Effect::Reset && below {
            self.shift(id, false);
        }
        if empty {
            self.close(cell);
        }
        true
    }

    fn close(&mut self, cell: &CellKey) {
        let Some(held) = self.cells.remove(cell) else {
            return;
        };
        self.sourced(held.landed.map(|landed| landed.source), None);
        let low = CellKey {
            unit: cell.unit.clone(),
            field: 0,
        };
        let others = self
            .cells
            .range(low..)
            .next()
            .is_some_and(|(other, _)| other.unit == cell.unit);
        if !others {
            self.units.remove(&cell.unit);
        }
    }

    fn shift(&mut self, record: FrameId, below: bool) {
        let Some(frame) = self
            .frames
            .get_mut(&record)
            .filter(|frame| !frame.header.whole)
        else {
            return;
        };
        let was = frame.absorbed();
        frame.under = if below {
            frame.under.saturating_add(1)
        } else {
            frame.under.saturating_sub(1)
        };
        if frame.absorbed() != was {
            self.lodge(record);
        }
    }

    /// docs/spec/sync/peers.yaml, Ranked, Own
    /// docs/spec/sync/peers.yaml, Ranked
    fn lodge(&mut self, record: FrameId) {
        let Some(frame) = self.frames.get(&record) else {
            return;
        };
        let absorbed = frame.absorbed();
        let mut moved = 0;
        for (op, write) in frame.writes.iter().enumerate() {
            if write.effect != Effect::Reset {
                continue;
            }
            let rank = frame.rank(op);
            let Some(cell) = self.cells.get_mut(&write.cell) else {
                continue;
            };
            if !cell.resets.contains(&rank) {
                continue;
            }
            moved += 1;
            if !self.moved.contains(&write.cell) {
                self.moved.insert(write.cell.clone());
            }
            if absorbed {
                cell.live.remove(&rank);
            } else {
                cell.live.insert(rank);
            }
        }
        count(FLOORED, moved);
    }

    pub(super) fn landed(&mut self, cell: &CellKey, source: Option<&(Reference, u32)>) {
        let Some(held) = self.cells.get_mut(cell) else {
            return;
        };
        let landed = source.map(Landed::of);
        let before = std::mem::replace(&mut held.landed, landed);
        self.sourced(
            before.map(|before| before.source),
            source.map(|(reference, _)| reference),
        );
        let (old, floor) = (
            before.map(|before| before.floor),
            landed.map(|landed| landed.floor),
        );
        if old == floor {
            return;
        }
        let Some(held) = self.cells.get(cell) else {
            return;
        };
        let (below, low, high) = match (old, floor) {
            (None, Some(high)) => (true, None, Some(high)),
            (Some(high), None) => (false, None, Some(high)),
            (Some(old), Some(new)) if old < new => (true, Some(old), Some(new)),
            (Some(old), Some(new)) => (false, Some(new), Some(old)),
            (None, None) => return,
        };
        let crossed: Vec<FrameId> = held
            .resets
            .range((
                low.map_or(Unbounded, Included),
                high.map_or(Unbounded, Excluded),
            ))
            .map(|rank| FrameId::new(rank.author, rank.turn))
            .collect();
        self.moved.insert(cell.clone());
        count(FLOORED, crossed.len());
        for record in crossed {
            self.shift(record, below);
        }
    }

    pub(super) fn unplace(&mut self, id: FrameId) {
        let Some(held) = self.frames.get(&id) else {
            return;
        };
        let writes: Vec<(CellKey, Rank)> = held
            .writes
            .iter()
            .enumerate()
            .map(|(op, write)| (write.cell.clone(), held.rank(op)))
            .collect();
        for (cell, rank) in writes {
            if self.out(&cell, (rank.author, rank.turn, rank.op)) {
                count(UNPLACED, 1);
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Stands
    pub(super) fn counts(&self, id: FrameId) -> bool {
        !self.gone(id.author)
            && !self.cut(id.author, id.turn)
            && self.frames.get(&id).is_some_and(|held| !held.stage.ahead())
    }

    /// docs/spec/sync/peers.yaml, Stands
    pub(super) fn stand(&mut self, id: FrameId, landings: &mut dyn Snapshots) {
        let Some(record) = self.frames.get(&id).and_then(|held| held.header.record()) else {
            return;
        };
        let stands = self.naming(record).find(|id| self.counts(*id));
        let outranked = self
            .naming(record)
            .find(|id| Some(*id) != stands && self.staged(*id).is_some_and(Stage::placed));
        if let Some(id) = outranked {
            self.stage(id, Stage::Shadowed);
            self.unplace(id);
            // docs/spec/sync/peers.yaml, Stands
            self.unsettled.insert(id);
        }
        if let Some(id) = stands.filter(|id| self.staged(*id) == Some(Stage::Shadowed)) {
            self.stage(id, Stage::Placed { settled: 0 });
            self.place(id, landings);
        }
    }

    pub(super) fn staged(&self, id: FrameId) -> Option<Stage> {
        self.frames.get(&id).map(|held| held.stage)
    }

    /// docs/spec/sync/peers.yaml, Departed, Stands
    #[must_use]
    pub fn live(&self, author: Author, turn: u32) -> bool {
        self.staged(FrameId::new(author, turn))
            .is_some_and(|stage| stage.bodied() && stage != Stage::Shadowed)
            && !self.gone(author)
            && !self.cut(author, turn)
    }

    /// docs/spec/sync/peers.yaml, Withdrawn
    pub(super) fn withdrawn(&self, unit: &UnitKey, id: FrameId) -> bool {
        self.frames
            .get(&id)
            .and_then(|held| held.withdrawn.as_ref())
            .is_some_and(|units| units.contains(unit))
    }

    fn decided(&self, unit: &UnitKey, id: FrameId, landings: &mut dyn Snapshots) -> bool {
        self.withdrawn(unit, id) || self.gone(id.author) || self.marked(unit, id, landings)
    }

    fn marked(&self, unit: &UnitKey, id: FrameId, landings: &mut dyn Snapshots) -> bool {
        let decides = |marks: &Marks| marks.decides(&self.scope, id.author, id.turn);
        match self.units.get(unit) {
            Some(marks) => decides(marks),
            None => landings.marks(unit).is_some_and(|marks| decides(&marks)),
        }
    }

    fn absorbed(&self, id: FrameId) -> bool {
        self.frames.get(&id).is_some_and(Held::absorbed)
    }
}
