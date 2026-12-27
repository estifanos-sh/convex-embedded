//! docs/spec/sync/peers.yaml, Overlaid, Ranked, Floored, Walked

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound::{self, Excluded, Unbounded};

use sequence::room::Author;

use super::cell::{Cell, saturate};
use super::key::{CellKey, Op, RowKey, UnitKey};
use super::state::Room;
use super::work::{VISITED, WALKED, count};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rendered {
    pub standing: Option<(Author, u32, u32)>,
    pub sum: i64,
}

/// docs/spec/sync/peers.yaml, Overlaid
#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Placed,
    Left {
        live: bool,
        value: Option<value::Value>,
    },
}

pub(super) fn note(
    changes: &mut BTreeMap<CellKey, BTreeMap<(Author, u32, u32), Change>>,
    cell: &CellKey,
    key: (Author, u32, u32),
    change: Change,
) {
    let changes = match changes.get_mut(cell) {
        Some(changes) => changes,
        None => changes.entry(cell.clone()).or_default(),
    };
    if changes.remove(&key).is_none() {
        changes.insert(key, change);
    }
}

impl Room {
    /// docs/spec/sync/peers.yaml, Walked
    pub(super) fn changed(&self) -> impl Iterator<Item = &CellKey> + '_ {
        self.moved.iter()
    }

    pub(super) fn row_changed<'a>(
        &'a self,
        table: u32,
        row: &'a RowKey,
    ) -> impl Iterator<Item = &'a CellKey> + 'a {
        self.moved
            .range(CellKey::first_of(table, row.clone())..)
            .take_while(move |cell| cell.unit.of_row(table, row))
    }

    /// docs/spec/sync/peers.yaml, Overlaid
    pub(super) fn fresh(&self, table: u32, row: &RowKey) -> bool {
        let low = CellKey::first_of(table, row.clone());
        let mut placed: BTreeSet<(&UnitKey, Op)> = BTreeSet::new();
        for (cell, changes) in self
            .changes
            .range(low.clone()..)
            .take_while(|(cell, _)| cell.unit.of_row(table, row))
        {
            for (key, change) in changes {
                if key.0.account == self.me.account {
                    continue;
                }
                match change {
                    Change::Placed => placed.insert((&cell.unit, *key)),
                    Change::Left { .. } => return false,
                };
            }
        }
        if placed.is_empty() {
            return false;
        }
        let mut from = Bound::Included((low.unit, Author::default(), 0, 0));
        while let Some((unit, author, turn, op)) = self.index.range((from, Unbounded)).next()
            && unit.of_row(table, row)
        {
            from = if author.account == self.me.account {
                let last = Author {
                    account: author.account,
                    device: u32::MAX,
                };
                Excluded((unit.clone(), last, u32::MAX, u32::MAX))
            } else if placed.contains(&(unit, (*author, *turn, *op))) {
                Excluded((unit.clone(), *author, *turn, *op))
            } else {
                return false;
            };
        }
        true
    }

    #[must_use]
    pub fn owes(&self) -> bool {
        !self.moved.is_empty()
    }

    /// docs/spec/sync/peers.yaml, Walked
    pub(super) fn took(&mut self, cell: &CellKey) -> Option<BTreeMap<(Author, u32, u32), Change>> {
        let changes = self.changes.remove(cell).unwrap_or_default();
        if self
            .cells
            .get_mut(cell)
            .is_some_and(|held| std::mem::take(&mut held.reoffer))
        {
            return None;
        }
        count(VISITED, changes.len());
        Some(changes)
    }

    pub(super) fn unoffer(&mut self, cell: &CellKey) {
        if let Some(held) = self.cells.get_mut(cell) {
            held.reoffer = true;
        }
    }

    pub fn rendered(&mut self) {
        self.changes.clear();
        self.moved.clear();
    }

    /// docs/spec/sync/peers.yaml, Released, Waited
    pub fn own(&mut self, cell: &CellKey, key: (Author, u32, u32)) {
        let Some(held) = self.cells.get(cell) else {
            return;
        };
        let (standing, walked) = held.standing(&|_| true);
        count(WALKED, walked);
        let stands = standing.filter(|rank| (rank.author, rank.turn, rank.op) == key);
        if stands.is_some_and(|rank| {
            held.under(rank)
                .is_none_or(|under| under.author.account == self.me.account)
        }) {
            self.moved.remove(cell);
        }
    }

    /// docs/spec/sync/peers.yaml, Projected
    pub(super) fn writes(&self, cell: &CellKey) -> impl Iterator<Item = Op> + '_ {
        self.cells
            .get(cell)
            .map_or_default(Cell::placed)
            .into_iter()
    }

    /// docs/spec/sync/peers.yaml, Walked
    pub(super) fn any_write(&self, cell: &CellKey, passes: &dyn Fn(&Op) -> bool) -> bool {
        self.cells
            .get(cell)
            .is_some_and(|held| held.standing_writes().any(|key| passes(&key)))
    }

    /// docs/spec/sync/peers.yaml, Floored
    #[must_use]
    pub(super) fn summed(&self, cell: &CellKey, counted: &dyn Fn(Author) -> bool) -> i64 {
        let Some(held) = self.cells.get(cell) else {
            return 0;
        };
        let (standing, _) = held.standing(&|_| true);
        let from = standing.map_or(Unbounded, Excluded);
        let sum = held
            .sums
            .amounts
            .range((from, Unbounded))
            .filter(|(rank, _)| counted(rank.author))
            .fold(0, |sum: i128, (_, amount)| sum + i128::from(*amount));
        saturate(sum)
    }

    /// docs/spec/sync/peers.yaml, Overlaid
    pub fn shown(&self) -> impl Iterator<Item = (Author, u32)> + '_ {
        self.frames
            .iter()
            .filter(|(_, held)| held.standing > 0)
            .map(|(id, _)| (id.author, id.turn))
    }

    /// docs/spec/sync/peers.yaml, Floored
    #[must_use]
    pub fn render(&self, cell: &CellKey) -> Rendered {
        let Some(held) = self.cells.get(cell) else {
            return Rendered::default();
        };
        let (standing, walked) = held.standing(&|_| true);
        let mut walked = walked;
        let sum = standing.map_or(held.sums.total, |rank| {
            held.sums.amounts.range((Excluded(rank), Unbounded)).fold(
                0,
                |sum: i128, (_, amount)| {
                    walked += 1;
                    sum + i128::from(*amount)
                },
            )
        });
        let sum = saturate(sum);
        count(WALKED, walked);
        Rendered {
            standing: standing.map(|rank| (rank.author, rank.turn, rank.op)),
            sum,
        }
    }

    /// docs/spec/sync/peers.yaml, Overlaid
    #[must_use]
    pub(super) fn standing(
        &self,
        cell: &CellKey,
        by: &dyn Fn(Author) -> bool,
    ) -> Option<(Author, u32, u32)> {
        let held = self.cells.get(cell)?;
        let (found, walked) = held.standing(by);
        count(WALKED, walked);
        found.map(|rank| (rank.author, rank.turn, rank.op))
    }
}
