//! docs/spec/storage/durability.md, Marker

use std::collections::{BTreeMap, BTreeSet};

use sequence::room::{Author, Header};
use value::{Digest, Domain, Hasher, Reader, Refusal, Writer};

use crate::error::StorageError;
use crate::room::{CellKey, Frame, Named, Order, Proof, Write};

/// docs/spec/storage/durability.md, Marker
pub const DELETED: u8 = 0;
/// docs/spec/sync/peers.yaml, Forked
pub const PROVED: u8 = 1;

/// docs/spec/sync/peers.yaml, Superseded
pub type Place = (String, String, String);

/// docs/spec/sync/peers.yaml, Withdrawn
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verdict {
    pub units: Vec<u32>,
    pub signature: [u8; 64],
}

impl Verdict {
    pub fn encode(&self, out: &mut Writer) {
        Self::units(out, &self.units);
        out.raw(&self.signature);
    }

    /// docs/spec/sync/peers.yaml, Listed
    pub fn units(out: &mut Writer, units: &[u32]) {
        out.list(units, &mut |out, op| out.u32(*op));
    }

    pub fn decode(input: &mut Reader<'_>) -> Result<Self, Refusal> {
        let at = input.at();
        let units = input.list(&mut Reader::u32)?;
        if units.is_empty() || !units.is_sorted_by(|before, after| before < after) {
            return Err(input.refusal_at(at, "a verdict's units in the frame's order"));
        }
        Ok(Self {
            units,
            signature: input.array::<64>()?,
        })
    }
}

/// docs/spec/sync/peers.yaml, Own, Unsigned
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Answer {
    #[default]
    Heard,
    Owed,
    /// docs/spec/sync/peers.yaml, Listed
    Unsigned(Vec<u32>),
}

/// docs/spec/storage/durability.md, Marker; docs/spec/sync/peers.yaml, Committed
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Kept {
    pub author: u64,
    pub turn: u32,
    pub frame: Option<Vec<u8>>,
    pub verdicts: Vec<Verdict>,
    pub answer: Answer,
}

impl Kept {}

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

/// docs/spec/sync/peers.yaml, Replaced
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Unswitched {
    pub rooms: std::collections::BTreeMap<String, Vec<(String, String)>>,
    pub unheld: Vec<(String, String)>,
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
                        .verdicts
                        .iter()
                        .map(|verdict| 64 + 4 * verdict.units.len())
                        .sum::<usize>()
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

/// docs/spec/storage/durability.md, Marker
pub(crate) fn framed(header: &Header, signature: &[u8; 64], writes: Option<&[Named]>) -> Vec<u8> {
    let mut out = Writer::new();
    signed_encode(&mut out, header, signature);
    out.option(writes.as_ref(), &mut |out, writes| {
        out.count(writes.len());
        for write in *writes {
            write.encode(out);
        }
    });
    out.finish()
}

/// docs/spec/sync/peers.yaml, Forked
pub(crate) fn proved(first: (&Header, &[u8; 64]), second: (&Header, &[u8; 64])) -> Vec<u8> {
    let mut out = Writer::new();
    signed_encode(&mut out, first.0, first.1);
    signed_encode(&mut out, second.0, second.1);
    out.finish()
}

fn signed_decode(input: &mut Reader<'_>, room: &str) -> Result<(Header, [u8; 64]), Refusal> {
    let bytes = input.slice()?;
    let header = Header::decode(bytes, digest(room, bytes))?;
    Ok((header, input.array::<64>()?))
}

/// docs/spec/storage/durability.md, Savepoint
pub type Restored = (BTreeSet<Author>, Vec<((Author, u32), BTreeSet<u32>)>);

/// docs/spec/storage/durability.md, Marker
type Body = (Header, [u8; 64], Option<Vec<Named>>);

fn body_decode(bytes: &[u8], room: &str) -> Result<Body, Refusal> {
    let mut input = Reader::new(bytes);
    let (header, signature) = signed_decode(&mut input, room)?;
    let writes = input.option(&mut |input| input.list(&mut Named::decode))?;
    input.finish()?;
    Ok((header, signature, writes))
}

/// docs/spec/sync/peers.yaml, Effects
pub(crate) fn fielded(
    frame: &[u8],
    room: &str,
) -> Result<impl Iterator<Item = ((String, String), String, bool)>, StorageError> {
    let (_, _, writes) = body_decode(frame, room).map_err(unread)?;
    let writes = writes.unwrap_or_default().into_iter();
    Ok(writes.map(|write| {
        let unset = !write.own && write.value.is_none() && !write.field.is_empty();
        ((write.table, write.row), write.field, unset)
    }))
}

/// docs/spec/sync/peers.yaml, Listed, Unsigned, Unmade
pub(crate) fn listed(
    frame: &[u8],
    room: &str,
    takes: &dyn Fn(&str, &str) -> bool,
) -> Result<Vec<u32>, StorageError> {
    let (_, _, writes) = body_decode(frame, room).map_err(unread)?;
    let writes = writes.unwrap_or_default();
    let mut named = BTreeSet::new();
    Ok(writes
        .iter()
        .enumerate()
        .filter(|(_, write)| takes(&write.table, &write.row))
        .filter(|(_, write)| {
            let field = write.own.then_some(write.field.as_str());
            named.insert((write.table.as_str(), write.row.as_str(), field))
        })
        .filter_map(|(op, _)| u32::try_from(op).ok())
        .collect())
}

fn proof_decode(bytes: &[u8], room: &str) -> Result<Proof, Refusal> {
    let mut input = Reader::new(bytes);
    let first = signed_decode(&mut input, room)?;
    let second = signed_decode(&mut input, room)?;
    input.finish()?;
    Ok(Proof { first, second })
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
    pub fn kept(&self, key: (Author, u32), verdicts: Vec<Verdict>) -> Kept {
        let frame = self
            .room
            .held(key.0, key.1)
            .map(|(header, signature, writes)| {
                framed(
                    header,
                    signature,
                    writes.map(|writes| self.spoken(header, writes)).as_deref(),
                )
            });
        Kept {
            author: key.0.packed(),
            turn: key.1,
            frame,
            verdicts,
            answer: self.room.awaits(key.0, key.1),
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
            let key = (Author::unpacked(kept.author), kept.turn);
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
                Answer::Owed => self.room.owe(key.0, key.1),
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
    pub fn claiming(&mut self, named: &[Named], push: &str) -> Vec<super::Claimed> {
        let mut claimed: BTreeMap<(Author, u32), Vec<(CellKey, &Named)>> = BTreeMap::new();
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
            .filter_map(|(table, row, field)| self.facts.cell((table, row, field), false, false))
            .collect();
        let claimed = writes
            .iter()
            .filter(|write| named.contains(&write.cell))
            .map(|write| (author, turn, write.cell.clone()))
            .collect();
        self.room.claims_mut().claim(push, claimed);
    }

    /// docs/spec/sync/peers.yaml, Superseded
    pub fn reclaimed(&mut self, queued: &[(String, Vec<super::Pushed>)]) {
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
        let units: BTreeSet<&crate::room::UnitKey> =
            self.room.occupied().map(|cell| &cell.unit).collect();
        units
            .into_iter()
            .filter_map(|unit| self.facts.spell(unit))
            .map(|(table, row, _)| (table, row))
            .collect()
    }
}
