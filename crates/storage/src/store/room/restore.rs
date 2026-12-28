//! docs/spec/storage/durability.md, Marker, Savepoint; docs/spec/sync/peers.yaml, Room, Forked,
//! Committed, Superseded

use std::collections::{BTreeMap, BTreeSet};

use sequence::room::{Author, FrameId, Header};
use value::Writer;

use super::frame::Frame;
use super::key::{CellKey, UnitKey, Write};
use super::named::Named;
use super::own::{Claimed, Pushed};
use super::records::{
    DELETED, Fact, Kept, PROVED, Place, Restored, Stored, Verdict, body_decode, digest, framed,
    proof_decode, proved, unread,
};
use crate::error::StorageError;
use crate::room::{Answer, Order};

impl Order<'_, '_> {
    /// docs/spec/sync/peers.yaml, Projected
    #[must_use]
    pub fn spoken(&self, header: &Header, writes: &[Write]) -> Vec<Named> {
        let mut named: Vec<Named> = Vec::with_capacity(writes.len());
        for (op, write) in writes.iter().enumerate() {
            let Some((table, row, unit)) = self.facts.spell(write.unit()) else {
                continue;
            };
            let field = if let Some(field) = unit {
                field
            } else {
                let Some(field) = self.facts.field(&write.cell) else {
                    continue;
                };
                field
            };
            let op = u32::try_from(op).unwrap_or(u32::MAX);
            named.push(Named {
                table,
                row,
                field,
                own: write.unit().field.is_some(),
                effect: write.effect,
                motion: self.room.motion(header.author, header.turn, op),
                value: self.room.value(header.author, header.turn, op).cloned(),
            });
        }
        named
    }

    /// docs/spec/storage/durability.md, Marker
    #[must_use]
    pub fn kept(&self, key: FrameId, verdicts: Vec<Verdict>) -> Kept {
        let frame = self
            .room
            .held(key.author, key.turn)
            .map(|(header, signature, writes)| {
                framed(
                    header,
                    signature,
                    writes.map(|writes| self.spoken(header, writes)).as_deref(),
                )
            });
        Kept {
            author: key.author.packed(),
            turn: key.turn,
            frame,
            verdicts,
            answer: self.room.awaits(key.author, key.turn),
        }
    }

    /// docs/spec/sync/peers.yaml, Forked
    #[must_use]
    pub fn proof_kept(&self, author: Author) -> Fact {
        let entry = self.room.proof(author).map(|proof| {
            proved(
                (&proof.first.0, &proof.first.1),
                (&proof.second.0, &proof.second.1),
            )
        });
        Fact {
            kind: PROVED,
            key: author.packed().to_be_bytes().to_vec(),
            entry,
        }
    }

    /// docs/spec/storage/durability.md, Savepoint;
    /// docs/spec/sync/peers.yaml, Room, Forked, Committed
    pub fn restore(
        &mut self,
        stored: &Stored,
        deleted: &mut dyn FnMut(&[u8]) -> Result<(), StorageError>,
    ) -> Result<Restored, StorageError> {
        let name = self.facts.name().to_owned();
        let mut proofs = BTreeSet::new();
        let mut verdicts = Vec::new();
        for (kind, entry) in &stored.facts {
            match *kind {
                DELETED => deleted(entry)?,
                PROVED => {
                    let proof = proof_decode(entry, &name).map_err(unread)?;
                    let author = proof.first.0.author;
                    if !self.room.prove(proof) {
                        proofs.insert(author);
                    }
                }
                _ => {
                    return Err(StorageError::corrupt(
                        "a kept room fact",
                        "an unknown kind".to_owned(),
                    ));
                }
            }
        }
        for kept in &stored.frames {
            let key = FrameId::new(Author::unpacked(kept.author), kept.turn);
            if let Some(frame) = &kept.frame {
                let (header, signature, writes) = body_decode(frame, &name).map_err(unread)?;
                match writes {
                    Some(writes) => {
                        let values = writes.iter().map(|write| write.value.clone()).collect();
                        let Some((writes, motions)) = self.facts.keyed(&writes) else {
                            return Ok((proofs, verdicts));
                        };
                        self.room.take(
                            &Frame {
                                header,
                                signature,
                                writes,
                                motions,
                                values,
                            },
                            &mut &self.facts,
                            false,
                        );
                    }
                    None => {
                        self.room.take_header(&header, signature, false);
                    }
                }
            }
            match &kept.answer {
                Answer::Heard => {}
                Answer::Owed => self.room.owe(key.author, key.turn),
                Answer::Unsigned(units) => self.room.unsign(key, units.clone()),
            }
            if !kept.verdicts.is_empty() {
                let units = kept.verdicts.iter().flat_map(|verdict| &verdict.units);
                let units: BTreeSet<u32> = units.copied().collect();
                self.room.withdraw(key, &units);
                verdicts.push((key, units));
            }
        }
        self.room.floor(self.facts.floor());
        self.room.proved();
        Ok((proofs, verdicts))
    }

    /// docs/spec/sync/peers.yaml, Superseded
    pub fn claiming(&mut self, named: &[Named], push: &str) -> Vec<Claimed> {
        let mut claimed: BTreeMap<FrameId, Vec<(CellKey, &Named)>> = BTreeMap::new();
        for write in named {
            if write.own || write.field.is_empty() {
                continue;
            }
            let Some(cell) =
                self.facts
                    .cell((&write.table, &write.row, &write.field), false, false)
            else {
                continue;
            };
            for id in self.room.claims.open(&cell) {
                claimed.entry(id).or_default().push((cell.clone(), write));
            }
        }
        if claimed.is_empty() {
            return Vec::new();
        }
        let mut made = Vec::with_capacity(claimed.len());
        let mut held = Vec::new();
        for (id, cells) in claimed {
            let Some((header, signature)) = self.room.header(id.author, id.turn) else {
                continue;
            };
            held.extend(cells.iter().map(|(cell, _)| (id, cell.clone())));
            let mut bytes = Writer::new();
            header.encode(&mut bytes);
            made.push(Claimed {
                writer: header.writer,
                commit: header.commit,
                counter: header.counter,
                header: bytes.finish(),
                signature: *signature,
                cells: cells
                    .into_iter()
                    .map(|(_, write)| (write.table.clone(), write.row.clone(), write.field.clone()))
                    .collect(),
            });
        }
        self.room.claims.claim(push, held);
        made
    }

    /// docs/spec/sync/peers.yaml, Superseded
    pub fn reclaim(&mut self, push: &str, header: &[u8], cells: &[Place]) {
        let Ok(header) = Header::decode(header, digest(self.facts.name(), header)) else {
            return;
        };
        let (author, turn) = (header.author, header.turn);
        let Some((_, _, Some(writes))) = self.room.held(author, turn) else {
            return;
        };
        let named: Vec<CellKey> = cells
            .iter()
            .filter_map(|(table, row, field)| self.facts.cell((table, row, field), false, false))
            .collect();
        let id = FrameId::new(author, turn);
        let claimed = writes
            .iter()
            .filter(|write| named.contains(&write.cell))
            .map(|write| (id, write.cell.clone()))
            .collect();
        self.room.claims.claim(push, claimed);
    }

    /// docs/spec/sync/peers.yaml, Superseded
    pub fn reclaimed(&mut self, queued: &[(String, Vec<Pushed>)]) {
        for (push, frames) in queued {
            for frame in frames {
                for claim in &frame.claims {
                    self.reclaim(push, &claim.header, &claim.cells);
                }
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Committed
    #[must_use]
    pub fn met(&self) -> BTreeSet<(String, String)> {
        let units: BTreeSet<&UnitKey> = self.room.occupied().map(|cell| &cell.unit).collect();
        units
            .into_iter()
            .filter_map(|unit| self.facts.spell(unit))
            .map(|(table, row, _)| (table, row))
            .collect()
    }
}
