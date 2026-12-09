//! docs/spec/sync/peers.yaml, Departed

use std::collections::BTreeSet;

use sequence::room::{Author, Marks, Rank, Reference};

use crate::error::StorageError;
use crate::room::{CellKey, Epoch, Facts, Motion, Order, Room, Snapshots, UnitKey, UnitLanded};

/// docs/spec/sync/peers.yaml, Departed
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Presence {
    Here(Option<Epoch>),
    Departed,
    HeldOut,
}

#[cfg(feature = "counters")]
pub static STOOD: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

#[cold]
#[optimize(size)]
#[inline(never)]
fn undecoded() -> StorageError {
    StorageError::IncompatibleStore("a kept room frame does not decode".to_owned())
}

pub(super) fn ranked(room: &Room, author: Author, turn: u32, op: u32) -> Option<Rank> {
    room.header(author, turn).map(|(header, _)| header.rank(op))
}

impl Facts<'_, '_> {
    /// docs/spec/sync/peers.yaml, Ranked
    #[must_use]
    pub fn landed(&self, table: &str, row: &str, unit: &str) -> Option<UnitLanded> {
        let entry = self.landing(table, row, unit)?;
        let landed = UnitLanded::decode(&entry).ok();
        if landed.is_none() {
            self.fail(undecoded());
        }
        landed
    }

    /// docs/spec/sync/peers.yaml, Departed
    #[must_use]
    pub fn epoch(&self, table: &str, row: &str) -> Option<Epoch> {
        self.landed(table, row, "")?.epoch
    }
}

impl Snapshots for &Facts<'_, '_> {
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

    /// docs/spec/sync/peers.yaml, Departed
    #[must_use]
    pub fn lost(&self) -> Vec<[u8; 32]> {
        let room = &*self.room;
        let me = room.me();
        let mut found = Vec::new();
        for (&(author, turn), held) in room.frames.range((me, 0)..=(me, u32::MAX)) {
            let beaten = held.motions.iter().any(|&(op, motion)| {
                let Some(write) = usize::try_from(op).ok().and_then(|at| held.writes.get(at))
                else {
                    return false;
                };
                let placed = room
                    .index
                    .contains(&(write.unit().clone(), author, turn, op));
                let Some(rank) = ranked(room, author, turn, op) else {
                    return false;
                };
                motion == Motion::Depart
                    && placed
                    && room.writes(&write.cell).any(|(other, at, by)| {
                        room.motion(other, at, by) == Motion::Depart
                            && ranked(room, other, at, by).is_some_and(|held| held > rank)
                    })
            });
            if beaten {
                found.push(held.header.digest);
            }
        }
        found
    }
}
