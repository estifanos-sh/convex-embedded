//! docs/spec/storage/durability.md, Marker

use std::collections::{BTreeMap, BTreeSet};

use sequence::room::{Author, Header};
use value::{Digest, Domain, Hasher, Reader, Refusal, Writer};

use crate::error::StorageError;
use crate::room::{CellKey, Frame, Motion, Named, Order, Proof, Signed, Write};

/// docs/spec/storage/durability.md, Marker
pub const DELETED: u8 = 0;
/// docs/spec/sync/peers.yaml, Forked
pub const PROVED: u8 = 1;

/// docs/spec/sync/peers.yaml, Superseded
pub type Place = (String, String, String);

/// docs/spec/storage/ids.md, Carried
pub fn places_write(out: &mut Writer, pairs: &[Place]) {
    out.count(pairs.len());
    for (table, minted, hosted) in pairs {
        out.str(table);
        out.str(minted);
        out.str(hosted);
    }
}

/// docs/spec/storage/ids.md, Carried
pub fn places_read(input: &mut Reader<'_>) -> Result<Vec<Place>, Refusal> {
    input.list(&mut |input| Ok((input.str()?, input.str()?, input.str()?)))
}

/// docs/spec/sync/peers.yaml, Released; docs/spec/storage/ids.md, Carried
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    Rejected([u8; 64]),
    Paired(Vec<Place>, [u8; 64]),
}

impl Verdict {
    const REJECTED: u64 = 0;
    const PAIRED: u64 = 1;

    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Writer::with_capacity(66);
        match self {
            Self::Rejected(signature) => {
                out.u64(Self::REJECTED);
                out.raw(signature);
            }
            Self::Paired(pairs, signature) => {
                out.u64(Self::PAIRED);
                out.raw(signature);
                places_write(&mut out, pairs);
            }
        }
        out.finish()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut input = Reader::new(bytes);
        let tag = input.tag(Self::PAIRED + 1)?;
        let signature = input.array::<64>()?;
        let verdict = if tag == Self::REJECTED {
            Self::Rejected(signature)
        } else {
            Self::Paired(places_read(&mut input)?, signature)
        };
        input.finish()?;
        Ok(verdict)
    }
}

/// docs/spec/storage/durability.md, Marker; docs/spec/sync/peers.yaml, Released
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Kept {
    pub author: u64,
    pub turn: u32,
    pub frame: Option<Vec<u8>>,
    pub verdict: Option<Verdict>,
    pub owed: bool,
}

/// docs/spec/storage/durability.md, Marker
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fact {
    pub kind: u8,
    pub key: Vec<u8>,
    pub entry: Option<Vec<u8>>,
}

/// docs/spec/storage/durability.md, Marker
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Keep {
    pub frames: Vec<Kept>,
    pub facts: Vec<Fact>,
}

impl Keep {
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.frames.is_empty() && self.facts.is_empty()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stored {
    pub frames: Vec<Kept>,
    pub facts: Vec<(u8, Vec<u8>)>,
}

impl Stored {
    #[must_use]
    pub const fn records(&self) -> usize {
        self.frames.len() + self.facts.len()
    }

    #[must_use]
    pub fn bytes(&self) -> usize {
        let frames: usize = self
            .frames
            .iter()
            .map(|kept| {
                kept.frame.as_ref().map_or_default(Vec::len)
                    + kept
                        .verdict
                        .as_ref()
                        .map_or_default(|verdict| verdict.encode().len())
            })
            .sum();
        let facts: usize = self.facts.iter().map(|(_, entry)| entry.len()).sum();
        frames + facts
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unread(refusal: Refusal) -> StorageError {
    StorageError::unread("a kept room frame", &refusal)
}

/// docs/spec/sync/peers.yaml, Room
#[must_use]
pub fn digest(room: &str, header: &[u8]) -> Digest {
    let mut hasher = Hasher::new(Domain::ROOM_FRAME);
    hasher.bytes(room.as_bytes()).bytes(header);
    hasher.finish()
}

fn signed_encode(out: &mut Writer, header: &Header, signature: &[u8; 64]) {
    let mut bytes = Writer::new();
    header.encode(&mut bytes);
    out.bytes(&bytes.finish());
    out.raw(signature);
}

fn signed_decode(input: &mut Reader<'_>, room: &str) -> Result<(Header, [u8; 64]), Refusal> {
    let bytes = input.slice()?;
    let header = Header::decode(bytes, digest(room, bytes))?;
    Ok((header, input.array::<64>()?))
}

/// docs/spec/storage/durability.md, Savepoint
pub type Restored = (BTreeSet<Author>, Vec<(Author, u32)>);

/// docs/spec/storage/durability.md, Marker
type Body = (Header, [u8; 64], Option<Vec<Named>>);

fn body_decode(bytes: &[u8], room: &str) -> Result<Body, Refusal> {
    let mut input = Reader::new(bytes);
    let (header, signature) = signed_decode(&mut input, room)?;
    let writes = input.option(&mut |input| input.list(&mut Named::decode))?;
    input.finish()?;
    Ok((header, signature, writes))
}

fn proof_decode(bytes: &[u8], room: &str) -> Result<Proof, Refusal> {
    let mut input = Reader::new(bytes);
    let first = signed_decode(&mut input, room)?;
    let second = signed_decode(&mut input, room)?;
    input.finish()?;
    Ok(Proof { first, second })
}

fn packed(author: Author) -> u64 {
    (u64::from(author.account) << 32) | u64::from(author.device)
}

fn unpacked(author: u64) -> Author {
    Author {
        account: u32::try_from(author >> 32).unwrap_or(u32::MAX),
        device: u32::try_from(author & u64::from(u32::MAX)).unwrap_or(u32::MAX),
    }
}

impl Order<'_, '_> {
    /// docs/spec/sync/peers.yaml, Projected
    #[must_use]
    pub fn spoken(&self, header: &Header, writes: &[Write]) -> Vec<Named> {
        let mut named: Vec<Named> = Vec::with_capacity(writes.len());
        for (op, write) in writes.iter().enumerate() {
            let Some((table, row, unit)) = self.facts.spell(write.unit()) else {
                continue;
            };
            let row = match write.spelling {
                Signed::Filed => row,
                Signed::Hosted => self.facts.wired(&table, &row).into_owned(),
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
                epoch: write.cell.epoch(),
                motion: self.room.motion(header.author, header.turn, op),
                value: self.room.value(header.author, header.turn, op).cloned(),
            });
        }
        let arrived: BTreeSet<(String, String)> = named
            .iter()
            .filter(|name| matches!(name.motion, Motion::Arrive(_)))
            .map(|name| (name.table.clone(), name.row.clone()))
            .collect();
        if !arrived.is_empty() {
            for name in &mut named {
                if arrived.contains(&(name.table.clone(), name.row.clone())) {
                    name.epoch = None;
                }
            }
        }
        named
    }

    /// docs/spec/storage/durability.md, Marker
    #[must_use]
    pub fn kept(&self, key: (Author, u32), verdict: Option<Verdict>) -> Kept {
        let frame = self
            .room
            .held(key.0, key.1)
            .map(|(header, signature, writes)| {
                let mut out = Writer::new();
                signed_encode(&mut out, header, signature);
                out.option(
                    writes.map(|writes| self.spoken(header, writes)).as_ref(),
                    &mut |out, writes| {
                        out.count(writes.len());
                        for write in writes {
                            write.encode(out);
                        }
                    },
                );
                out.finish()
            });
        Kept {
            author: packed(key.0),
            turn: key.1,
            frame,
            verdict,
            owed: self.room.owed(key.0, key.1),
        }
    }

    /// docs/spec/sync/peers.yaml, Forked
    #[must_use]
    pub fn proof_kept(&self, author: Author) -> Fact {
        let entry = self.room.proof(author).map(|proof| {
            let mut out = Writer::new();
            signed_encode(&mut out, &proof.first.0, &proof.first.1);
            signed_encode(&mut out, &proof.second.0, &proof.second.1);
            out.finish()
        });
        Fact {
            kind: PROVED,
            key: packed(author).to_be_bytes().to_vec(),
            entry,
        }
    }

    /// docs/spec/storage/durability.md, Savepoint;
    /// docs/spec/sync/peers.yaml, Room, Forked, Released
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
            let key = (unpacked(kept.author), kept.turn);
            if let Some(frame) = &kept.frame {
                let (header, signature, writes) = body_decode(frame, &name).map_err(unread)?;
                match writes {
                    Some(writes) => {
                        let values = writes.iter().map(|write| write.value.clone()).collect();
                        let Some((writes, motions)) = self.facts.keyed(&header, &writes) else {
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
                        );
                    }
                    None => {
                        self.room.take_header(&header, signature);
                    }
                }
            }
            if kept.owed {
                self.room.owe(key.0, key.1);
            }
            match &kept.verdict {
                Some(Verdict::Rejected(_)) => {
                    verdicts.push(key);
                    if self.room.header(key.0, key.1).is_some() {
                        self.room.reject(key.0, key.1);
                    }
                }
                Some(Verdict::Paired(..)) => verdicts.push(key),
                None => {}
            }
        }
        self.room.proved();
        Ok((proofs, verdicts))
    }

    /// docs/spec/sync/peers.yaml, Superseded
    pub fn claiming(&mut self, named: &[Named], push: &str) -> Vec<super::Claimed> {
        let mut claimed: BTreeMap<(Author, u32), Vec<(CellKey, &Named)>> = BTreeMap::new();
        let arrived: BTreeSet<(&str, &str)> = named
            .iter()
            .filter(|write| matches!(write.motion, Motion::Arrive(_)))
            .map(|write| (write.table.as_str(), write.row.as_str()))
            .collect();
        for write in named {
            if write.own
                || write.field.is_empty()
                || arrived.contains(&(write.table.as_str(), write.row.as_str()))
            {
                continue;
            }
            let Some(cell) = self.facts.cell(
                (&write.table, &write.row, &write.field),
                false,
                write.epoch,
                false,
            ) else {
                continue;
            };
            for (author, turn) in self.room.claims().open(&cell) {
                claimed
                    .entry((author, turn))
                    .or_default()
                    .push((cell.clone(), write));
            }
        }
        if claimed.is_empty() {
            return Vec::new();
        }
        let mut made = Vec::with_capacity(claimed.len());
        let mut held = Vec::new();
        for ((author, turn), cells) in claimed {
            let Some((header, signature)) = self.room.header(author, turn) else {
                continue;
            };
            held.extend(cells.iter().map(|(cell, _)| (author, turn, cell.clone())));
            let mut bytes = Writer::new();
            header.encode(&mut bytes);
            made.push(super::Claimed {
                writer: header.writer,
                counter: header.counter,
                header: bytes.finish(),
                signature: *signature,
                cells: cells
                    .into_iter()
                    .map(|(_, write)| (write.table.clone(), write.row.clone(), write.field.clone()))
                    .collect(),
            });
        }
        self.room.claims_mut().claim(push, held);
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
            .filter_map(|(table, row, field)| {
                self.facts.cell((table, row, field), false, None, false)
            })
            .collect();
        let claimed = writes
            .iter()
            .filter(|write| {
                named
                    .iter()
                    .any(|cell| write.cell.unit == cell.unit && write.cell.field == cell.field)
            })
            .map(|write| (author, turn, write.cell.clone()))
            .collect();
        self.room.claims_mut().claim(push, claimed);
    }

    /// docs/spec/sync/peers.yaml, Superseded
    pub fn reclaimed(&mut self, queued: &[(String, Vec<super::Pushed>)]) {
        let name = self.facts.name().to_owned();
        for (push, frames) in queued {
            for frame in frames.iter().filter(|frame| frame.room == name) {
                for claim in &frame.claims {
                    self.reclaim(push, &claim.header, &claim.cells);
                }
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Released
    #[must_use]
    pub fn met(&self) -> BTreeSet<(String, String)> {
        let units: BTreeSet<&crate::room::UnitKey> =
            self.room.occupied().map(|cell| &cell.unit).collect();
        units
            .into_iter()
            .filter_map(|unit| self.facts.spell(unit))
            .map(|(table, row, _)| (table, row))
            .collect()
    }
}
