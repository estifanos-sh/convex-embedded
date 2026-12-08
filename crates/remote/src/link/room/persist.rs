//! What the store keeps of a room: keeping, pruning, persisting and restoring, and the landings an
//! event reads.

use storage::room::{CellKey, Fact, Facts, Keep, Kept as Record, Order, Snapshots, UnitKey};

use super::types::{Deletion, Message, Place};
use super::wired::{LANDED, Snapshot, Wired, digest, undecoded};
use super::{
    Author, BTreeSet, Deleted, Epoch, Frame, Header, Marks, Pruned, Reader, Reference,
    StorageError, Stream, packed, unpacked,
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

/// docs/spec/sync/peers.yaml, Ranked, Departed: the landings the store keeps of a room, as an
/// event reads them in its transaction.
pub(super) struct Read<'a, 'o, 't>(pub(super) &'a Facts<'o, 't>);

impl Read<'_, '_, '_> {
    /// The last landing of the unit `unit` (empty for the plain fields) of the row
    /// `(table, row)`; none where none landed. One that does not decode fails the event.
    pub(super) fn landing(&self, table: &str, row: &str, unit: &str) -> Option<Snapshot> {
        let entry = self.0.landing(table, row, unit)?;
        let decoded = unframed(&entry).and_then(|body| {
            let mut tagged = Reader::new(body);
            if !matches!(tagged.u64(), Ok(LANDED)) {
                return Err(undecoded());
            }
            Snapshot::decode(&mut tagged).map_err(|_| undecoded())
        });
        match decoded {
            Ok(landing) => Some(landing),
            Err(error) => {
                self.0.fail(error);
                None
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Departed: the epoch the row's latest landing states, none where
    /// it states none or the row never landed.
    pub(super) fn epoch(&self, table: &str, row: &str) -> Option<Epoch> {
        self.landing(table, row, "")?.epoch
    }
}

impl Snapshots for Read<'_, '_, '_> {
    fn marks(&mut self, unit: &UnitKey) -> Option<Marks> {
        let (table, row, field) = self.0.spell(unit)?;
        Some(
            self.landing(&table, &row, field.as_deref().unwrap_or_default())?
                .marks,
        )
    }

    /// docs/spec/sync/peers.yaml, Departed: a collaborative field's cells land in the epoch the
    /// row's plain unit states, the plain unit's in the epoch its landing states.
    fn source(&mut self, cell: &CellKey) -> Option<(Reference, u32)> {
        let (table, row, field) = self.0.spell(&cell.unit)?;
        let landing = self.landing(&table, &row, field.as_deref().unwrap_or_default())?;
        let epoch = if field.is_some() {
            self.epoch(&table, &row)
        } else {
            landing.epoch
        };
        if epoch != cell.epoch() {
            return None;
        }
        let name = self.0.field(cell)?;
        landing
            .cells
            .iter()
            .find(|(at, _)| *at == name)
            .and_then(|(_, source)| *source)
    }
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
    pub(super) fn prune(&mut self, order: &mut Order<'_, '_>) {
        for (author, turn, left) in order.room.prune(&mut |_, _| {}) {
            self.kept.frames.insert((author, turn));
            self.moved.decide((author, turn));
            if left == Pruned::Gone {
                self.retire(order, (author, turn));
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Superseded: the claims of records decided wherever this end
    /// showed them go, for no later own record claims them, so the claims held number at most
    /// the cells the undecided foreign records write.
    pub(super) fn unclaim(&mut self, order: &mut Order<'_, '_>) {
        for (author, turn) in order.room.left() {
            let claimed: Vec<(Author, u32, CellKey)> = self
                .claimants
                .range((author, turn, CellKey::low())..)
                .map(|(key, _)| key)
                .take_while(|(by, at, _)| (*by, *at) == (author, turn))
                .cloned()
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
        self.lend(|stream, order| stream.reclaiming(order, push, header, cells));
    }

    fn reclaiming(&mut self, order: &Order<'_, '_>, push: &str, header: &[u8], cells: &[Place]) {
        let Ok(header) = Header::decode(header, digest(&self.name, header)) else {
            return;
        };
        let (author, turn) = (header.author, header.turn);
        let Some((_, _, Some(writes))) = order.room.held(author, turn) else {
            return;
        };
        let named: Vec<CellKey> = cells
            .iter()
            .filter_map(|(table, row, field)| {
                order.facts.cell((table, row, field), false, None, false)
            })
            .collect();
        let claimed: Vec<CellKey> = writes
            .iter()
            .filter(|write| {
                named
                    .iter()
                    .any(|cell| write.cell.unit == cell.unit && write.cell.field == cell.field)
            })
            .map(|write| write.cell.clone())
            .collect();
        if claimed.is_empty() {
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
        for cell in claimed {
            self.claimants.insert((author, turn, cell.clone()), *number);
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
    fn stored(&self, order: &Order<'_, '_>, key: (Author, u32)) -> Record {
        let frame = order
            .room
            .held(key.0, key.1)
            .map(|(header, signature, writes)| {
                Wired::Frame {
                    header: header.clone(),
                    signature: *signature,
                    writes: writes.map(|writes| self.spoken(order, header, writes)),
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
    /// and the frame records and facts this end changed since the last keep, each kept in the
    /// store in place under the room's id, in one commit, so a reopen takes the room again before
    /// any of its frames is sent; the landings the turn read let go with it.
    ///
    /// # Errors
    /// The store's, or the failure of an earlier event, whose transaction dropped the order.
    pub fn persist(&mut self) -> Result<(), StorageError> {
        self.lend(|stream, order| {
            let keep = stream.kept_in(order);
            order.facts.keep(&keep);
            order.facts.forget();
        });
        self.fault.take().map_or(Ok(()), Err)
    }

    /// docs/spec/sync/peers.yaml, Released: the frames decided since the last prune let go, and
    /// what the room changed since the store last took it, which the commit of a render keeps.
    pub fn kept(&mut self) -> Keep {
        self.lend(Self::kept_in).unwrap_or_default()
    }

    pub(super) fn kept_in(&mut self, order: &mut Order<'_, '_>) -> Keep {
        self.prune(order);
        self.unclaim(order);
        self.records(order)
    }

    /// How many undecided moves the room holds resident.
    #[must_use]
    pub fn moves(&self) -> usize {
        self.moved.resident()
    }

    /// What the room changed since the store last took it, as the store keeps it.
    fn records(&mut self, order: &Order<'_, '_>) -> Keep {
        let kept = std::mem::take(&mut self.kept);
        let frames: Vec<Record> = kept
            .frames
            .iter()
            .map(|key| self.stored(order, *key))
            .collect();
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
            let entry = order.room.proof(author).map(|proof| {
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
        Keep { frames, facts }
    }

    /// What the store kept of this room, taken again: its membership deletes held, withholding
    /// their accounts again, and its proofs, convicting again; then its frames in author and turn
    /// order, each decided again by the verdict kept beside it and placed over the landings the
    /// store keeps of the units it writes: the room order, its conviction index, its decided
    /// frames, its verdicts, its deletes and this end's own turns stand as they stood. Answers how
    /// many records it read.
    ///
    /// # Errors
    /// The store's, or a record that does not decode.
    pub fn restore(&mut self) -> Result<u64, StorageError> {
        let stored = self.store.rooms().frames(&self.name)?;
        self.lend(|stream, order| {
            if let Err(error) = stream.restoring(order, &stored) {
                order.facts.fail(error);
            }
        });
        self.fault.take().map_or_else(
            || Ok(u64::try_from(stored.records()).unwrap_or(u64::MAX)),
            Err,
        )
    }

    fn restoring(
        &mut self,
        order: &mut Order<'_, '_>,
        stored: &storage::room::Stored,
    ) -> Result<(), StorageError> {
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
                    if !order.room.prove(*proof) {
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
                        let Some(writes) =
                            self.moved.admit(&order.facts, self.me, &header, &writes)
                        else {
                            return Ok(());
                        };
                        order.room.take(
                            &Frame {
                                header,
                                signature,
                                writes,
                                values,
                            },
                            &mut Read(&order.facts),
                        );
                    }
                    None => {
                        order.room.take_header(&header, signature);
                    }
                }
            }
            if let Some(signature) = kept.verdict {
                self.rejections.insert(key, (signature, BTreeSet::new()));
            }
            self.verdicted(order, key.0, key.1);
        }
        // docs/spec/sync/peers.yaml, Released: a verdict kept for a device the logs no longer
        // seat retires as the room opens, as one does when the logs move.
        let verdicts: Vec<(Author, u32)> = self.rejections.keys().copied().collect();
        for key in verdicts {
            self.retire(order, key);
        }
        // The proofs taken again are kept already, and each goes to a link whose `hello` names
        // its author.
        order.room.proved();
        Ok(())
    }

    /// docs/spec/storage/durability.md, Marker; docs/spec/sync/peers.yaml, Forked: a frame of
    /// this end's own a queued push carries, `header` its signed header's bytes, as the room opens:
    /// held as its header where the store kept no record of it, so the own turn resumes past every
    /// frame a push carries, never at one already signed.
    pub fn resume(&mut self, header: &[u8], signature: [u8; 64]) {
        let Ok(header) = Header::decode(header, digest(&self.name, header)) else {
            return;
        };
        let me = self.me;
        self.order(|room, _| {
            if header.author == me && room.header(header.author, header.turn).is_none() {
                room.take_header(&header, signature);
            }
        });
    }

    /// docs/spec/sync/peers.yaml, Forked: this end's own last frame as its signed header alone,
    /// which a store emptied of the room keeps so the own chain resumes past it; nothing before
    /// this end's first own frame.
    #[must_use]
    pub fn anchor(&self) -> Keep {
        let me = self.me;
        self.room(|room| {
            let turn = room.turn().checked_sub(1)?;
            let (header, signature) = room.header(me, turn)?;
            Some(Keep {
                frames: vec![Record {
                    author: packed(me),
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
            })
        })
        .flatten()
        .unwrap_or_default()
    }

    /// docs/spec/sync/peers.yaml, Released: every row this room holds a cell or a move of, by
    /// table and the id its frames name it by.
    pub fn met(&mut self) -> BTreeSet<(String, String)> {
        self.lend(|stream, order| {
            let units: BTreeSet<&UnitKey> = order.room.occupied().map(|cell| &cell.unit).collect();
            units
                .into_iter()
                .filter_map(|unit| order.facts.spell(unit))
                .map(|(table, row, _)| (table, row))
                .chain(stream.moved.rows.keys().cloned())
                .collect()
        })
        .unwrap_or_default()
    }
}
