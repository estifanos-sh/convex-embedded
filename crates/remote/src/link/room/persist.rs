//! What the store keeps of a room: keeping, pruning, persisting and restoring.

use storage::room::{Fact, Keep, Kept as Record};

use super::types::{Deletion, Message, Place};
use super::wired::{LANDED, Landing, Wired, digest, undecoded};
use super::{
    Author, Deleted, EmbeddedStore, Frame, Header, Hold, Pruned, Reader, StorageError, Stream,
    packed, unpacked,
};

/// The kinds of fact a room keeps: a membership delete by its statement's digest, and an author's
/// proof of least cut by the author.
const DELETED: u8 = 0;
const PROVED: u8 = 1;

/// The body of an entry kept as its length, then its body.
fn unframed(bytes: &[u8]) -> Result<&[u8], StorageError> {
    let mut reader = Reader::new(bytes);
    reader
        .count()
        .ok()
        .and_then(|length| bytes.get(reader.at()..reader.at() + length))
        .ok_or_else(undecoded)
}

impl Stream {
    /// docs/spec/storage/durability.md, Marker: a frame this end now holds, its record kept at
    /// the next persist.
    pub(super) fn keep(&mut self, frame: &Frame) {
        self.kept
            .frames
            .insert((frame.header.author, frame.header.turn));
    }

    /// docs/spec/sync/peers.yaml, Forked: the frames decided since the last prune let go, each
    /// rewritten in the store as its signed header or dropped with its verdict; a frame that moves
    /// a row stays whole (Departed), and one of this device's own records stays until its answer.
    pub(super) fn prune(&mut self) {
        let (motions, owed, me) = (&self.moved.motions, &self.owed, self.me);
        let pruned = self.room.prune(&mut |header| {
            let (author, turn) = (header.author, header.turn);
            if motions
                .range((author, turn, 0)..=(author, turn, u32::MAX))
                .next()
                .is_some()
            {
                Hold::Keep
            } else if author.account == me.account
                && owed.contains(&(header.writer, header.counter))
            {
                Hold::Owe
            } else {
                Hold::Free
            }
        });
        for (author, turn, left) in pruned {
            self.kept.frames.insert((author, turn));
            if left == Pruned::Gone {
                self.retire((author, turn));
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Superseded: the claims of records decided wherever this end
    /// showed them go, for no later own record claims them, so the claims held number at most
    /// the cells the undecided foreign records write.
    pub(super) fn unclaim(&mut self) {
        for (author, turn) in self.room.left() {
            let claimed: Vec<(Author, u32, u32)> = self
                .claimants
                .range((author, turn, 0)..=(author, turn, u32::MAX))
                .map(|(key, _)| *key)
                .collect();
            for key in claimed {
                self.claimants.remove(&key);
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Superseded: a claim the queued push `push` carries, its claimed
    /// record's signed header `header` over `cells`, as a reopen finds it: each cell claimed by
    /// that push again, so a later own record over it claims it no second time.
    pub fn reclaim(&mut self, push: &str, header: &[u8], cells: &[Place]) {
        let Ok(header) = Header::decode(header, digest(&self.name, header)) else {
            return;
        };
        let (author, turn) = (header.author, header.turn);
        let Some((_, _, Some(writes))) = self.room.held(author, turn) else {
            return;
        };
        let numbers: Vec<u32> = writes
            .iter()
            .filter(|write| {
                self.cells
                    .names
                    .get(&write.cell)
                    .is_some_and(|(table, row, field, _, _)| {
                        cells
                            .iter()
                            .any(|cell| cell.0 == *table && cell.1 == *row && cell.2 == *field)
                    })
            })
            .map(|write| write.cell)
            .collect();
        if numbers.is_empty() {
            return;
        }
        let next = self.claiming;
        let (number, held) = self
            .claimed
            .entry(push.to_owned())
            .or_insert_with(|| (next, Vec::new()));
        if *number == next {
            self.claiming = self.claiming.wrapping_add(1);
        }
        for cell in numbers {
            self.claimants.insert((author, turn, cell), *number);
            held.push((author, turn, cell));
        }
    }

    /// docs/spec/sync/peers.yaml, Superseded: the foreign cells own records claim, each once.
    #[must_use]
    pub fn claimants(&self) -> usize {
        self.claimants.len()
    }

    /// The record `key`'s frame keeps now: the frame as this end holds it (its signed header
    /// alone once it holds no body), and the verdict it holds of it.
    fn stored(&self, key: (Author, u32)) -> Record {
        let frame = self
            .room
            .held(key.0, key.1)
            .map(|(header, signature, writes)| {
                Wired::Frame {
                    header: header.clone(),
                    signature: *signature,
                    writes: writes.map(|writes| self.spoken(header, writes)),
                }
                .encode()
            });
        Record {
            author: packed(key.0),
            turn: key.1,
            frame,
            verdict: self.rejections.get(&key).copied(),
        }
    }

    /// docs/spec/storage/durability.md, Marker: the frames decided since the last prune let go,
    /// and the frame records and facts this end changed since the last keep, each kept in `store`
    /// in place under the room's id, in one commit, so a reopen takes the room again before any
    /// of its frames is sent; then what the room holds nothing at any more let go.
    pub fn persist(&mut self, store: &EmbeddedStore) -> Result<(), StorageError> {
        self.prune();
        self.unclaim();
        self.save(store)
    }

    /// What the room changed since the store last took it, kept, then what it holds nothing at
    /// any more let go.
    fn save(&mut self, store: &EmbeddedStore) -> Result<(), StorageError> {
        let keep = self.records();
        if !keep.is_empty() {
            store
                .rooms()
                .keep(&self.name, &keep.frames, &keep.facts, &keep.units)?;
        }
        self.evict();
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Released: the frames decided since the last prune let go, and
    /// what the room changed since the store last took it, which the commit of a render keeps
    /// ([`Self::evict`] once it did).
    pub fn kept(&mut self) -> Keep {
        self.prune();
        self.unclaim();
        self.records()
    }

    /// The cells and units the room holds nothing at any more let go, with their names: called
    /// once the store keeps what the room changed, so a landing it lets go is the store's.
    pub fn evict(&mut self) {
        let evicted = self.room.evict();
        self.cells.forget(evicted);
    }

    /// docs/spec/sync/peers.yaml, Ranked: the last landing the store keeps of each fold unit a
    /// frame newly writes, whose marks and floors the room let go, landed again over it before
    /// it renders, so a frame its unit's marks decided before never shows; one point read a
    /// unit. Answers how many it read.
    pub fn recall(&mut self, store: &EmbeddedStore) -> Result<u64, StorageError> {
        let units = self.room.unrecalled();
        if units.is_empty() {
            return Ok(0);
        }
        let named: Vec<((String, String, String), Option<super::Epoch>)> = units
            .iter()
            .filter_map(|unit| {
                let (table, row, field, epoch) = self.cells.unit_names.get(unit)?;
                Some((
                    (
                        table.clone(),
                        row.clone(),
                        field.clone().unwrap_or_default(),
                    ),
                    *epoch,
                ))
            })
            .collect();
        let keys: Vec<(String, String, String)> =
            named.iter().map(|(key, _)| key.clone()).collect();
        let entries = store.rooms().units(&self.name, &keys)?;
        let mut read = 0;
        for ((_, epoch), entry) in named.iter().zip(entries) {
            let Some(entry) = entry else {
                continue;
            };
            read += 1;
            let mut tagged = Reader::new(unframed(&entry)?);
            if !matches!(tagged.u64(), Ok(LANDED)) {
                return Err(undecoded());
            }
            let landing = Landing::decode(&mut tagged).map_err(|_| undecoded())?;
            if landing.epoch == *epoch {
                self.landed(&landing);
            }
        }
        Ok(read)
    }

    /// What the room changed since the store last took it, as the store keeps it.
    fn records(&mut self) -> Keep {
        let kept = std::mem::take(&mut self.kept);
        if kept.frames.is_empty()
            && kept.deletes.is_empty()
            && kept.proofs.is_empty()
            && kept.landings.is_empty()
        {
            return Keep::default();
        }
        let frames: Vec<Record> = kept.frames.iter().map(|key| self.stored(*key)).collect();
        let mut facts = Vec::with_capacity(kept.deletes.len() + kept.proofs.len());
        for statement in kept.deletes {
            let entry = self.deletes.get(&statement).map(|(_, deletion)| {
                Wired::Message(Message::Delete {
                    deletion: deletion.clone(),
                })
                .encode()
            });
            facts.push(Fact {
                kind: DELETED,
                key: statement.to_vec(),
                entry,
            });
        }
        for author in kept.proofs {
            let entry = self.room.proof(author).map(|proof| {
                Wired::Message(Message::Proof {
                    proof: Box::new(proof.clone()),
                })
                .encode()
            });
            facts.push(Fact {
                kind: PROVED,
                key: packed(author).to_be_bytes().to_vec(),
                entry,
            });
        }
        Keep {
            frames,
            facts,
            units: kept.landings,
        }
    }

    /// What `store` kept of this room, taken again: its membership deletes held, withholding
    /// their accounts again, and its proofs, convicting again; then its frames in author and turn
    /// order, each decided again by the verdict kept beside it; then the last landing of each unit
    /// those frames write, landed again over the frames it decides in the epoch it landed in
    /// ([`Self::recall`]): the room order, its conviction index, its decided frames, its verdicts,
    /// its deletes and this end's own turns stand as they stood, and no landing of a unit no held
    /// frame writes is read. Answers how many records it read.
    pub fn restore(&mut self, store: &EmbeddedStore) -> Result<u64, StorageError> {
        let stored = store.rooms().frames(&self.name)?;
        for (kind, entry) in &stored.facts {
            let body = unframed(entry)?;
            match (*kind, Wired::decode(body, &self.name)) {
                (DELETED, Ok(Wired::Message(Message::Delete { deletion }))) => {
                    if let Deleted::Held | Deleted::Refused = self.held(&deletion) {
                        self.kept.deletes.insert(Deletion::statement(
                            &self.name,
                            &deletion.root,
                            deletion.at,
                            deletion.remover,
                        ));
                    }
                }
                (PROVED, Ok(Wired::Message(Message::Proof { proof }))) => {
                    let author = proof.first.0.author;
                    if !self.room.prove(*proof) {
                        self.kept.proofs.insert(author);
                    }
                }
                _ => return Err(undecoded()),
            }
        }
        for kept in &stored.frames {
            let key = (unpacked(kept.author), kept.turn);
            if let Some(frame) = &kept.frame {
                let Ok(Wired::Frame {
                    header,
                    signature,
                    writes,
                }) = Wired::decode(unframed(frame)?, &self.name)
                else {
                    return Err(undecoded());
                };
                match writes {
                    Some(writes) => {
                        let values = writes.iter().map(|write| write.value.clone()).collect();
                        let writes = self.moved.admit(&mut self.cells, self.me, &header, &writes);
                        self.room.take(&Frame {
                            header,
                            signature,
                            writes,
                            values,
                        });
                    }
                    None => {
                        self.room.take_header(&header, signature);
                    }
                }
            }
            if let Some(signature) = kept.verdict {
                self.rejections.insert(key, signature);
            }
            self.verdicted(key.0, key.1);
        }
        let recalled = self.recall(store)?;
        // The proofs taken again are kept already, and each goes to a link whose `hello` names
        // its author.
        self.room.proved();
        Ok(u64::try_from(stored.records())
            .unwrap_or(u64::MAX)
            .saturating_add(recalled))
    }
}
