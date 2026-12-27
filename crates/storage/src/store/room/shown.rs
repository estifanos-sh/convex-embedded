//! docs/spec/sync/peers.yaml, Overlaid, Switched, Departed, Offered, Committed

use std::collections::{BTreeMap, BTreeSet};

use sequence::room::{Author, Rank};
use value::Value;

use super::frame::Motion;
use super::key::{CellKey, Op, UnitKey};
use super::render::Change;
use crate::StorageError;
use crate::room::Order;

/// docs/spec/sync/peers.yaml, Answered
pub trait Covers {
    fn covers(&self, page: value::QueryKey) -> bool;
}

/// docs/spec/sync/peers.yaml, Waited
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Whose {
    Own,
    Foreign,
}

/// docs/spec/sync/peers.yaml, Switched
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Switched {
    Marked,
    Unmarked,
    Asked,
}

/// docs/spec/sync/peers.yaml, Checked
pub type Tables = BTreeMap<String, BTreeSet<String>>;

/// docs/spec/sync/peers.yaml, Overlaid
#[derive(Clone, Debug, PartialEq)]
pub enum Shown {
    Landed,
    Value(Option<value::Value>),
    Deleted,
    Withheld,
    Summed(i64),
    Held {
        principal: [u8; sequence::chunk::rank::PRINCIPAL],
        placed: Vec<Placed>,
        taken: Vec<(sequence::Writer, i64)>,
        dropped: Vec<(sequence::Writer, i64)>,
    },
}

/// docs/spec/sync/peers.yaml, Ranked, Placed
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placed {
    pub writer: sequence::Writer,
    pub counter: i64,
    pub rank: Rank,
    pub rows: Vec<u8>,
    pub index: Option<u32>,
    pub seed: Option<u128>,
}

/// docs/spec/sync/peers.yaml, Tied, Indexed, Placed
pub type Framed = (sequence::Writer, Option<u32>, Vec<u8>, Option<u128>);

/// docs/spec/sync/peers.yaml, Overlaid
#[derive(Clone, Debug, PartialEq)]
pub struct Render {
    pub table: String,
    pub row: String,
    pub id: String,
    /// docs/spec/sync/peers.yaml, Waited
    pub whose: Whose,
    /// docs/spec/sync/peers.yaml, Released
    pub standing: bool,
    pub cells: Vec<(String, Shown)>,
}

/// docs/spec/sync/peers.yaml, Overlaid
#[derive(Clone, Debug, PartialEq)]
pub struct RowState {
    pub id: String,
    pub switched: bool,
    pub image: Option<value::Value>,
}

/// docs/spec/sync/peers.yaml, Overlaid
type Left = (Op, bool, Option<Value>);

/// docs/spec/sync/peers.yaml, Tied, Indexed
type Record<'a> = (
    sequence::Writer,
    i64,
    &'a Vec<u8>,
    Option<u32>,
    Option<u128>,
);

pub(super) fn record_of(value: Option<&Value>) -> Option<Record<'_>> {
    let Some(Value::Array(record)) = value else {
        return None;
    };
    let [
        Value::Bytes(writer),
        Value::Int64(counter),
        Value::Bytes(rows),
        index,
        seed,
    ] = record.as_slice()
    else {
        return None;
    };
    let index = match index {
        Value::Int64(index) => Some(u32::try_from(*index).ok()?),
        Value::Null => None,
        _ => return None,
    };
    let seed = match seed {
        Value::Bytes(seed) => Some(u128::from_be_bytes(
            <[u8; 16]>::try_from(seed.as_slice()).ok()?,
        )),
        Value::Null => None,
        _ => return None,
    };
    Some((
        sequence::Writer(<[u8; sequence::WRITER]>::try_from(writer.as_slice()).ok()?),
        *counter,
        rows,
        index,
        seed,
    ))
}

fn records(me: Author, key: &Op, value: Option<&Value>) -> bool {
    key.0 != me && record_of(value).is_some()
}

/// docs/spec/sync/peers.yaml, Projected
pub fn projected(
    cells: &[(String, Shown)],
    stored: Option<&Value>,
    ours: &dyn Fn(Option<&Value>) -> Result<bool, StorageError>,
) -> Result<bool, StorageError> {
    let inserted = || {
        cells.iter().find_map(|(field, shown)| match shown {
            Shown::Value(Some(image)) if field.is_empty() => Some(image),
            _ => None,
        })
    };
    ours(stored.or_else(inserted))
}

impl Order<'_, '_> {
    /// docs/spec/sync/peers.yaml, Departed
    #[must_use]
    pub fn departed(&self, table: &str, row: &str) -> bool {
        self.facts
            .unit(table, row, None, false)
            .is_some_and(|unit| self.room.departs(&unit))
    }

    /// docs/spec/sync/peers.yaml, Placed, Departed
    #[must_use]
    pub fn inserts(&self, table: &str, row: &str) -> bool {
        self.found((table, row, ""))
            .and_then(|cell| self.room.render(&cell).standing)
            .is_some_and(|(author, turn, op)| self.room.value(author, turn, op).is_some())
    }

    /// docs/spec/sync/peers.yaml, Committed
    #[must_use]
    pub fn rows(&self, again: &BTreeSet<(String, String)>) -> Vec<(String, String)> {
        let mut rows: BTreeSet<(String, String)> = again
            .iter()
            .map(|(table, row)| (table.clone(), self.facts.filed(table, row).into_owned()))
            .collect();
        let units: BTreeSet<&UnitKey> = self.room.changed().map(|cell| &cell.unit).collect();
        for unit in units {
            if let Some((table, row, _)) = self.facts.spell(unit) {
                rows.insert((table, row));
            }
        }
        rows.into_iter().collect()
    }

    /// docs/spec/sync/peers.yaml, Committed, Departed; docs/spec/storage/durability.md, Marker
    pub fn renders(
        &mut self,
        (tables, again): (&Tables, &BTreeSet<(String, String)>),
        switched: &dyn Fn(&str, &str, Switched) -> Result<bool, StorageError>,
        ours: &crate::room::Ours<'_>,
        (seen, walked): (&mut dyn FnMut(&Render), &mut u64),
    ) -> Result<Vec<Render>, StorageError> {
        let again: BTreeSet<(String, String)> = again
            .iter()
            .filter(|(table, id)| self.holding(tables, table, id))
            .cloned()
            .collect();
        let rows = self.rows(&again);
        let states = if rows.is_empty() {
            Vec::new()
        } else {
            self.facts.states(&rows).unwrap_or_default()
        };
        let mut renders = Vec::with_capacity(rows.len());
        for ((table, row), state) in rows.into_iter().zip(states) {
            let Some(state) = state else {
                self.unshowing(&table, &row);
                continue;
            };
            let at = if state.switched {
                Switched::Marked
            } else if self
                .facts
                .unit(&table, &row, None, false)
                .is_some_and(|unit| self.room.fresh(unit.table, &unit.row))
            {
                Switched::Asked
            } else {
                Switched::Unmarked
            };
            let shown = switched(&table, &state.id, at)?;
            let (cells, whose) = self.showing((&table, &row), shown, walked);
            // docs/spec/sync/peers.yaml, Departed
            let left = !shown && self.departed(&table, &row);
            if left
                || !projected(&cells, state.image.as_ref(), &|value| {
                    ours(&table, &state.id, value)
                })?
            {
                self.unshowing(&table, &row);
                continue;
            }
            let standing = !shown && self.stands(&table, &row);
            let render = Render {
                table,
                row,
                id: state.id,
                whose,
                standing,
                cells,
            };
            seen(&render);
            renders.push(render);
        }
        self.room.rendered();
        Ok(renders)
    }

    /// docs/spec/sync/peers.yaml, Overlaid, Away, Departed, Waited
    pub fn showing(
        &mut self,
        (table, row): (&str, &str),
        switched: bool,
        walked: &mut u64,
    ) -> (Vec<(String, Shown)>, Whose) {
        if self.departed(table, row) {
            let shown = if switched {
                Shown::Landed
            } else {
                Shown::Withheld
            };
            return (vec![(String::new(), shown)], Whose::Own);
        }
        let me = self.room.me();
        let mut shown = Vec::new();
        let mut deleted = None;
        let mut foreign = false;
        for (field, cell, own) in self.named_cells(table, row) {
            if own {
                let at = self.field_shown(&cell, switched, walked);
                shown.push((field, at));
                continue;
            }
            let (standing, sum) = if switched {
                let mine = |author: Author| author.account == me.account;
                (
                    self.room.standing(&cell, &mine),
                    self.room.summed(&cell, &mine),
                )
            } else {
                let rendered = self.room.render(&cell);
                (rendered.standing, rendered.sum)
            };
            let at = match standing {
                None if field.is_empty() => Shown::Landed,
                None => Shown::Summed(sum),
                Some((author, turn, op)) => {
                    let moved = self.room.motion(author, turn, op) != Motion::Stay;
                    let value = self.room.value(author, turn, op).cloned();
                    let at = match (field.is_empty(), moved, value) {
                        (true, true, _) => Shown::Landed,
                        (true, false, Some(image)) => Shown::Value(Some(image)),
                        (true, false, None) => Shown::Deleted,
                        (false, _, value) => Shown::Value(value),
                    };
                    let theirs = author.account != me.account;
                    match at {
                        Shown::Landed => {}
                        Shown::Deleted => deleted = Some(theirs),
                        _ => foreign |= theirs,
                    }
                    at
                }
            };
            shown.push((field, at));
        }
        let whose = if deleted.unwrap_or(foreign) {
            Whose::Foreign
        } else {
            Whose::Own
        };
        (shown, whose)
    }

    /// docs/spec/sync/peers.yaml, Offered, Ranked; docs/spec/fields/conflicts.yaml, Siblings
    fn field_shown(&mut self, cell: &CellKey, switched: bool, walked: &mut u64) -> Shown {
        let me = self.room.me();
        if switched {
            if let Some(shown) = self.held_switched(cell, walked) {
                return shown;
            }
            return Shown::Summed(
                self.room
                    .summed(cell, &|author| author.account == me.account),
            );
        }
        let (placed, left) = match self.room.took(cell) {
            Some(changes) => {
                let mut placed = Vec::new();
                let mut left: Vec<Left> = Vec::new();
                for (key, change) in changes {
                    match change {
                        Change::Placed => placed.push(key),
                        Change::Left { live, value } => left.push((key, live, value)),
                    }
                }
                (placed, left)
            }
            None => (self.room.writes(cell).collect(), Vec::new()),
        };
        *walked += u64::try_from(placed.len() + left.len()).unwrap_or(u64::MAX);
        let room = &*self.room;
        let held = |key: &Op| records(me, key, room.value(key.0, key.1, key.2));
        if placed.iter().any(held)
            || left
                .iter()
                .any(|(key, _, value)| records(me, key, value.as_ref()))
            || room.any_write(cell, &held)
        {
            return self.held_shown(&placed, &left);
        }
        Shown::Summed(room.summed(cell, &|_| true))
    }

    /// docs/spec/sync/peers.yaml, Ranked, Offered
    fn held_shown(&self, placed: &[Op], left: &[Left]) -> Shown {
        let room = &*self.room;
        let me = room.me();
        let placed_records = placed
            .iter()
            .filter(|(author, ..)| *author != me)
            .filter_map(|key| {
                let (writer, counter, rows, index, seed) =
                    record_of(room.value(key.0, key.1, key.2))?;
                Some(Placed {
                    writer,
                    counter,
                    rank: room.header(key.0, key.1)?.0.rank(0),
                    rows: rows.clone(),
                    index,
                    seed,
                })
            })
            .collect();
        let (mut taken, mut dropped) = (Vec::new(), Vec::new());
        for (_, live, value) in left.iter().filter(|((author, ..), ..)| *author != me) {
            if let Some((writer, counter, ..)) = record_of(value.as_ref()) {
                if *live {
                    taken.push((writer, counter));
                } else {
                    dropped.push((writer, counter));
                }
            }
        }
        Shown::Held {
            principal: sequence::chunk::rank::Rank::roomed(self.facts.name()),
            placed: placed_records,
            taken,
            dropped,
        }
    }

    /// docs/spec/sync/peers.yaml, Switched
    fn held_switched(&mut self, cell: &CellKey, walked: &mut u64) -> Option<Shown> {
        let me = self.room.me();
        let (mut taken, mut dropped) = (Vec::new(), Vec::new());
        for (key, change) in self.room.took(cell).into_iter().flatten() {
            if let (Change::Left { live, value }, true) = (change, key.0 != me)
                && let Some((writer, counter, ..)) = record_of(value.as_ref())
            {
                if live {
                    taken.push((writer, counter));
                } else {
                    dropped.push((writer, counter));
                }
            }
        }
        for key in self
            .room
            .writes(cell)
            .filter(|(author, ..)| author.account != me.account)
        {
            if let Some((writer, counter, ..)) = record_of(self.room.value(key.0, key.1, key.2)) {
                dropped.push((writer, counter));
            }
        }
        self.room.unoffer(cell);
        if taken.is_empty() && dropped.is_empty() {
            return None;
        }
        *walked += u64::try_from(taken.len() + dropped.len()).unwrap_or(u64::MAX);
        Some(Shown::Held {
            principal: sequence::chunk::rank::Rank::roomed(self.facts.name()),
            placed: Vec::new(),
            taken,
            dropped,
        })
    }

    fn named_cells(&self, table: &str, row: &str) -> Vec<(String, CellKey, bool)> {
        let Some(unit) = self.facts.unit(table, row, None, false) else {
            return Vec::new();
        };
        let cells: BTreeSet<&CellKey> = self
            .room
            .row_cells(unit.table, &unit.row)
            .chain(self.room.row_changed(unit.table, &unit.row))
            .collect();
        cells
            .into_iter()
            .filter_map(|cell| {
                let field = self.facts.field(cell)?;
                Some((field, cell.clone(), cell.unit.field.is_some()))
            })
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Released
    fn stands(&self, table: &str, row: &str) -> bool {
        self.facts
            .unit(table, row, None, false)
            .is_some_and(|unit| {
                self.room
                    .row_cells(unit.table, &unit.row)
                    .any(|cell| cell.unit.field.is_some())
            })
    }

    /// docs/spec/sync/peers.yaml, Switched
    pub fn unshowing(&mut self, table: &str, row: &str) {
        let Some(unit) = self.facts.unit(table, row, None, false) else {
            return;
        };
        let cells: Vec<CellKey> = self
            .room
            .row_cells(unit.table, &unit.row)
            .filter(|cell| cell.unit.field.is_some())
            .cloned()
            .collect();
        for cell in &cells {
            self.room.unoffer(cell);
        }
    }

    /// docs/spec/sync/peers.yaml, Departed
    #[must_use]
    pub fn found(&self, (table, row, field): (&str, &str, &str)) -> Option<CellKey> {
        if self.departed(table, row) {
            return None;
        }
        let unit = self.facts.unit(table, row, None, false)?;
        self.room
            .row_cells(unit.table, &unit.row)
            .find(|cell| self.facts.field(cell).is_some_and(|named| named == field))
            .cloned()
    }

    /// docs/spec/sync/peers.yaml, Walked
    #[must_use]
    pub fn holding(&self, tables: &Tables, table: &str, row: &str) -> bool {
        if !tables.contains_key(table) {
            return false;
        }
        // docs/spec/storage/ids.md, First
        let row = self.facts.rowed(table, row);
        self.facts
            .unit_in(table, &row, None, false)
            .is_some_and(|unit| self.room.row_cells(unit.table, &unit.row).next().is_some())
            || self.facts.landed_in(table, &row, "").is_some()
    }
}
