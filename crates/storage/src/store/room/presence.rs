//! docs/spec/sync/peers.yaml, Departed

use sequence::room::{Author, Marks, Rank, Reference};

use crate::error::StorageError;
use crate::room::{CellKey, Facts, Order, Room, Rowed, Snapshots, UnitKey, UnitLanded};

pub(super) fn ranked(room: &Room, author: Author, turn: u32, op: u32) -> Option<Rank> {
    room.header(author, turn).map(|(header, _)| header.rank(op))
}

impl Facts<'_, '_> {
    /// docs/spec/sync/peers.yaml, Landed
    #[must_use]
    pub fn landed(&self, table: &str, row: &str, unit: &str) -> Option<UnitLanded> {
        self.unit_landed(&self.landing(table, row, unit)?)
    }

    /// docs/spec/sync/peers.yaml, Landed; docs/spec/storage/ids.md, First
    #[must_use]
    pub(crate) fn landed_in(&self, table: &str, row: &Rowed<'_>, unit: &str) -> Option<UnitLanded> {
        self.unit_landed(&self.landing_in(table, row, unit)?)
    }

    fn unit_landed(&self, entry: &[u8]) -> Option<UnitLanded> {
        match UnitLanded::decode(entry) {
            Ok(landed) => Some(landed),
            Err(refusal) => {
                self.fail(StorageError::unread("a kept room landing", &refusal));
                None
            }
        }
    }
}

impl Snapshots for &Facts<'_, '_> {
    /// docs/spec/fields/ids.yaml, Prefix
    fn rowed(&mut self, cell: &CellKey) -> bool {
        cell.unit.field.is_none() && self.field(cell).is_some_and(|field| field.is_empty())
    }

    fn marks(&mut self, unit: &UnitKey) -> Option<Marks> {
        let (table, row, field) = self.spell(unit)?;
        Some(
            self.landed(&table, &row, field.as_deref().unwrap_or_default())?
                .marks,
        )
    }

    /// docs/spec/sync/peers.yaml, Sourced
    fn source(&mut self, cell: &CellKey) -> Option<(Reference, u32)> {
        let (table, row, field) = self.spell(&cell.unit)?;
        let landing = self.landed(&table, &row, field.as_deref().unwrap_or_default())?;
        let name = self.field(cell)?;
        landing
            .cells
            .iter()
            .find(|(at, _)| *at == name)
            .and_then(|(_, source)| *source)
    }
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
}
