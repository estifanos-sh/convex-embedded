//! What the store keeps of a room: keeping, pruning, persisting and restoring.

use storage::room::{Fact, Keep, Kept as Record};

use super::types::{Deletion, Message, Place};
use super::wired::{LANDED, Landing, Wired, digest, undecoded};
use super::{
    Author, BTreeSet, Deleted, EmbeddedStore, Frame, Header, Pruned, Reader, StorageError, Stream,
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
    /// rewritten in the store as its signed header or dropped with its verdict; one of this
    /// device's own records stays until its answer. A frame that moved rows leaves the undecided
    /// moves and nothing else (Departed).
    pub(super) fn prune(&mut self) {
        for (author, turn, left) in self.room.prune(&mut |_, _| {}) {
            self.kept.frames.insert((author, turn));
            self.moved.decide(&self.cells, (author, turn));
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
            verdict: self.rejections.get(&key).map(|(signature, _)| *signature),
        }
    }

    /// docs/spec/storage/durability.md, Marker: the frames decided since the last prune let go,
    /// and the frame records and facts this end changed since the last keep, each kept in `store`
    /// in place under the room's id, in one commit, so a reopen takes the room again before any
    /// of its frames is sent; then what the room holds nothing at any more let go.
    pub fn persist(&mut self, store: &EmbeddedStore) -> Result<(), StorageError> {
        let keep = self.kept();
        if !keep.is_empty() {
            store.rooms().keep(&self.name, &keep)?;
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
        self.moved.evict();
        let evicted = self.room.evict();
        self.cells.forget(evicted);
    }

    /// docs/spec/sync/peers.yaml, Departed: the epoch the latest landing of each row of `rows`
    /// states, read once an event names it, so the row stands where its landing left it; a point
    /// read a row of a table the room's frames write not read since the last evict. Answers how
    /// many it read.
    ///
    /// # Errors
    /// The store's, or a landing that does not decode.
    pub fn recall_rows(
        &mut self,
        store: &EmbeddedStore,
        rows: &[(&str, &str)],
    ) -> Result<u64, StorageError> {
        let unread: Vec<(String, String, String)> = rows
            .iter()
            .filter(|(table, row)| {
                self.tables.contains_key(*table) && !self.moved.landed.read(table, row)
            })
            .map(|(table, row)| ((*table).to_owned(), (*row).to_owned(), String::new()))
            .collect();
        if unread.is_empty() {
            return Ok(0);
        }
        let entries = store.rooms().units(&self.name, &unread)?;
        let mut read = 0;
        for ((table, row, _), entry) in unread.into_iter().zip(entries) {
            let epoch = match entry {
                Some(entry) => {
                    read += 1;
                    let mut tagged = Reader::new(unframed(&entry)?);
                    if !matches!(tagged.u64(), Ok(LANDED)) {
                        return Err(undecoded());
                    }
                    Landing::decode(&mut tagged).map_err(|_| undecoded())?.epoch
                }
                None => None,
            };
            self.moved.landed.insert(&table, &row, epoch);
        }
        Ok(read)
    }

    /// How many undecided moves and landed epochs the room holds resident.
    #[must_use]
    pub fn moves(&self) -> usize {
        self.moved.resident()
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
        let keys: BTreeSet<(String, String, String)> = units
            .iter()
            .filter_map(|unit| {
                let (table, row, field) = self.cells.unit_names.get(unit)?;
                Some((
                    table.clone(),
                    row.clone(),
                    field.clone().unwrap_or_default(),
                ))
            })
            .collect();
        let keys: Vec<(String, String, String)> = keys.into_iter().collect();
        // docs/spec/sync/peers.yaml, Departed: a collaborative field's cells land in the epoch
        // the row's plain unit states, so a row recalled without its plain unit reads that first;
        // the keys are sorted, a row's plain unit (the empty name) before its fields.
        let mut rows: Vec<(&str, &str)> = Vec::new();
        let mut plain: Option<(&str, &str)> = None;
        for (table, row, field) in &keys {
            let at = (table.as_str(), row.as_str());
            if field.is_empty() {
                plain = Some(at);
            } else if plain != Some(at) && rows.last() != Some(&at) {
                rows.push(at);
            }
        }
        self.recall_rows(store, &rows)?;
        let entries = store.rooms().units(&self.name, &keys)?;
        let mut read = 0;
        for entry in entries.into_iter().flatten() {
            read += 1;
            let mut tagged = Reader::new(unframed(&entry)?);
            if !matches!(tagged.u64(), Ok(LANDED)) {
                return Err(undecoded());
            }
            let landing = Landing::decode(&mut tagged).map_err(|_| undecoded())?;
            self.landed(&landing);
        }
        Ok(read)
    }

    /// What the room changed since the store last took it, as the store keeps it.
    fn records(&mut self) -> Keep {
        let kept = std::mem::take(&mut self.kept);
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
                self.rejections.insert(key, (signature, BTreeSet::new()));
            }
            self.verdicted(key.0, key.1);
        }
        let recalled = self.recall(store)?;
        // docs/spec/sync/peers.yaml, Released: a verdict kept for a device the logs no longer
        // seat retires as the room opens, as one does when the logs move.
        let verdicts: Vec<(Author, u32)> = self.rejections.keys().copied().collect();
        for key in verdicts {
            self.retire(key);
        }
        // The proofs taken again are kept already, and each goes to a link whose `hello` names
        // its author.
        self.room.proved();
        Ok(u64::try_from(stored.records())
            .unwrap_or(u64::MAX)
            .saturating_add(recalled))
    }

    /// docs/spec/storage/durability.md, Marker; docs/spec/sync/peers.yaml, Forked: a frame of
    /// this end's own a queued push carries, `header` its signed header's bytes, as the room opens:
    /// held as its header where the store kept no record of it, so the own turn resumes past every
    /// frame a push carries, never at one already signed.
    pub fn resume(&mut self, header: &[u8], signature: [u8; 64]) {
        let Ok(header) = Header::decode(header, digest(&self.name, header)) else {
            return;
        };
        if header.author == self.me && self.room.header(header.author, header.turn).is_none() {
            self.room.take_header(&header, signature);
        }
    }

    /// docs/spec/sync/peers.yaml, Forked: this end's own last frame as its signed header alone,
    /// which a store emptied of the room keeps so the own chain resumes past it; nothing before
    /// this end's first own frame.
    #[must_use]
    pub fn anchor(&self) -> Keep {
        let Some(turn) = self.room.turn().checked_sub(1) else {
            return Keep::default();
        };
        let Some((header, signature)) = self.room.header(self.me, turn) else {
            return Keep::default();
        };
        Keep {
            frames: vec![Record {
                author: packed(self.me),
                turn,
                frame: Some(
                    Wired::Frame {
                        header: header.clone(),
                        signature: *signature,
                        writes: None,
                    }
                    .encode(),
                ),
                verdict: None,
            }],
            ..Keep::default()
        }
    }

    /// docs/spec/sync/peers.yaml, Released: every row this room holds a cell or a move of, by
    /// table and the id its frames name it by.
    #[must_use]
    pub fn met(&self) -> BTreeSet<(String, String)> {
        self.cells
            .names
            .values()
            .map(|(table, row, ..)| (table.clone(), row.clone()))
            .chain(self.moved.rows.keys().cloned())
            .chain(
                self.moved
                    .landed
                    .rows()
                    .map(|(table, row)| (table.clone(), row.clone())),
            )
            .collect()
    }
}
