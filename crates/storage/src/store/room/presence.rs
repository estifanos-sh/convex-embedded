//! docs/spec/sync/peers.yaml, Departed

use sequence::room::{Author, Marks, Rank, Reference};

use crate::error::StorageError;
use crate::room::{CellKey, Epoch, Facts, Order, Room, Snapshots, UnitKey, UnitLanded};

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
        let room = &*self.room;
        let me = room.me();
        let Some((unit, moves)) = self
            .facts
            .unit(table, row, None, false)
            .and_then(|unit| Some((room.moves().row(&unit)?, unit)))
            .map(|(moves, unit)| (unit, moves))
        else {
            return (Presence::Here(landed), landed);
        };
        let undecided = |author: Author, turn: u32| {
            author == me
                && room.live(author, turn)
                && !room.decided(&unit, author, turn, &mut &self.facts)
        };
        let departed = |epoch: Option<Epoch>| {
            moves.leaving(epoch).any(|(author, turn, _)| {
                #[cfg(feature = "counters")]
                STOOD.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                undecided(author, turn)
            })
        };
        let withdrawn = |epoch: &Epoch| {
            moves
                .withdrawn(&epoch.digest)
                .any(|(author, turn)| *author == epoch.author && room.live(*author, *turn))
        };
        let standing: Vec<(Option<sequence::room::Rank>, Epoch)> = moves
            .arrivals()
            .filter(|((author, turn), epoch)| {
                undecided(*author, *turn) && !withdrawn(epoch) && !departed(Some(*epoch))
            })
            .map(|((author, turn), epoch)| (ranked(room, author, turn, 0), epoch))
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
    pub fn lost(&mut self) -> Vec<[u8; 32]> {
        let me = self.room.me();
        let mut found = Vec::new();
        let contested = self.room.moves_mut().contested();
        let room = &*self.room;
        for row in &contested {
            let Some(moves) = room.moves().row(row) else {
                continue;
            };
            let standing = |author: Author, turn: u32| {
                room.live(author, turn) && !room.decided(row, author, turn, &mut &self.facts)
            };
            for ((author, turn), left, op) in moves.departures() {
                if author != me || !standing(author, turn) {
                    continue;
                }
                let Some(rank) = ranked(room, author, turn, op) else {
                    continue;
                };
                let beaten = moves.leaving(left).any(|(other, at, by)| {
                    standing(other, at)
                        && ranked(room, other, at, by).is_some_and(|held| held > rank)
                });
                if let (true, Some((header, _))) = (beaten, room.header(author, turn)) {
                    found.push(((author, turn), header.digest));
                }
            }
        }
        found
            .into_iter()
            .filter(|(key, _)| self.room.moves_mut().lose(*key))
            .map(|(_, digest)| digest)
            .collect()
    }
}
