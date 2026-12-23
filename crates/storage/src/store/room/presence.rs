//! docs/spec/sync/peers.yaml, Departed

use std::collections::BTreeSet;

use sequence::room::{Author, Marks, Rank, Reference};

use crate::error::StorageError;
use crate::room::{
    CellKey, Epoch, Facts, Motion, Order, Room, Rowed, Snapshots, UnitKey, UnitLanded,
};

/// docs/spec/sync/peers.yaml, Departed
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Presence {
    Here(Option<Epoch>),
    Departed,
    HeldOut,
}

#[cfg(feature = "counters")]
pub static STOOD: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub(super) fn ranked(room: &Room, author: Author, turn: u32, op: u32) -> Option<Rank> {
    room.header(author, turn).map(|(header, _)| header.rank(op))
}

impl Facts<'_, '_> {
    /// docs/spec/sync/peers.yaml, Ranked
    #[must_use]
    pub fn landed(&self, table: &str, row: &str, unit: &str) -> Option<UnitLanded> {
        self.unit_landed(&self.landing(table, row, unit)?)
    }

    /// docs/spec/sync/peers.yaml, Ranked; docs/spec/storage/ids.md, First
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

    /// docs/spec/sync/peers.yaml, Departed
    #[must_use]
    pub fn epoch(&self, table: &str, row: &str) -> Option<Epoch> {
        self.landed(table, row, "")?.epoch
    }

    /// docs/spec/sync/peers.yaml, Departed; docs/spec/storage/ids.md, First
    #[must_use]
    pub(crate) fn epoch_in(&self, table: &str, row: &Rowed<'_>) -> Option<Epoch> {
        self.landed_in(table, row, "")?.epoch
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

    /// docs/spec/sync/peers.yaml, Departed
    fn source(&mut self, cell: &CellKey) -> Option<(Reference, u32)> {
        let (table, row, field) = self.spell(&cell.unit)?;
        let landing = self.landed(&table, &row, field.as_deref().unwrap_or_default())?;
        let epoch = if field.is_some() {
            self.epoch(&table, &row)
        } else {
            landing.epoch
        };
        if epoch != cell.epoch() {
            return None;
        }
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
    pub fn stands(&self, table: &str, row: &str) -> (Presence, Option<Epoch>) {
        let landed = self.facts.epoch(table, row);
        let Some(unit) = self.facts.unit(table, row, None, false) else {
            return (Presence::Here(landed), landed);
        };
        let room = &*self.room;
        let mut arrivals = Vec::new();
        let mut left = BTreeSet::new();
        let mut withdrawn = BTreeSet::new();
        for (turn, op, motion, epoch) in room.motions(&unit) {
            match (motion, epoch) {
                (Motion::Arrive(_), Some(epoch)) => arrivals.push((turn, op, epoch)),
                (Motion::Depart, left_epoch) => {
                    left.insert(left_epoch);
                }
                (Motion::Withdraw(arrival), _) => {
                    withdrawn.insert(arrival);
                }
                (Motion::Arrive(_) | Motion::Stay, _) => {}
            }
        }
        let departed = |epoch: Option<Epoch>| {
            let hit = left.contains(&epoch);
            #[cfg(feature = "counters")]
            STOOD.fetch_add(u64::from(hit), std::sync::atomic::Ordering::Relaxed);
            hit
        };
        let standing: Vec<(Option<Rank>, Epoch)> = arrivals
            .into_iter()
            .filter(|(.., epoch)| !withdrawn.contains(&epoch.digest) && !departed(Some(*epoch)))
            .map(|(turn, op, epoch)| (ranked(room, room.me(), turn, op), epoch))
            .collect();
        match standing[..] {
            [(_, epoch)] => (Presence::Here(Some(epoch)), Some(epoch)),
            [_, _, ..] => {
                let newest = standing.iter().max_by_key(|(rank, _)| *rank);
                (Presence::HeldOut, newest.map(|(_, epoch)| *epoch))
            }
            [] if departed(landed) => (Presence::Departed, None),
            [] => (Presence::Here(landed), landed),
        }
    }

    /// docs/spec/sync/peers.yaml, Placed, Departed
    #[must_use]
    pub fn inserts(&self, table: &str, row: &str) -> bool {
        self.found((table, row, ""))
            .and_then(|cell| self.room.render(&cell).standing)
            .is_some_and(|(author, turn, op)| self.room.value(author, turn, op).is_some())
    }
}
