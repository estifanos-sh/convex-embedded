//! What the store keeps of a room: keeping, pruning, persisting and restoring.

use storage::room::{Fact, Kept as Record};

use super::types::{Deletion, Message, Place};
use super::wired::{LANDED, Landing, Wired, digest, undecoded};
use super::{
    Author, Deleted, EmbeddedStore, Frame, Header, Hold, Pruned, Reader, StorageError, Stream,
    Writer, packed, unpacked,
};

/// The kinds of fact a room keeps, in the order a reopen takes them again: a membership delete
/// by its statement's digest, an author's proof of least cut by the author, and a fold unit's last
/// landing by its row and unit, which lands after the frames it decides.
const DELETED: u8 = 0;
const PROVED: u8 = 1;
const LANDING: u8 = 2;

/// The body of an entry kept as its length, then its body.
fn unframed(bytes: &[u8]) -> Result<&[u8], StorageError> {
    let mut reader = Reader::new(bytes);
    reader
        .count()
        .ok()
        .and_then(|length| bytes.get(reader.at()..reader.at() + length))
        .ok_or_else(undecoded)
}

/// The key a unit's landing is kept under: its row and unit.
pub(super) fn landing_key(table: &str, row: &str, unit: &str) -> Vec<u8> {
    let mut out = Writer::new();
    out.str(table);
    out.str(row);
    out.str(unit);
    out.finish()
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
            if self.offered.contains_key(&(author, turn)) {
                self.spent.insert((author, turn));
            } else {
                self.values.remove(&(author, turn));
            }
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
            let claimed: Vec<(Author, u32, Place)> = self
                .claimants
                .range((author, turn, Place::default())..)
                .map(|(key, _)| key)
                .take_while(|(held, at, _)| *held == author && *at == turn)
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
        let Ok(header) = Header::decode(header, digest(&self.name, header)) else {
            return;
        };
        let held = self.claimed.entry(push.to_owned()).or_default();
        for cell in cells {
            self.claimants
                .insert((header.author, header.turn, cell.clone()), push.to_owned());
            held.push((header.author, header.turn, cell.clone()));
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

    /// docs/spec/storage/durability.md, Marker: the frame records and facts this end changed since
    /// the last keep, each kept in `store` in place under the room's id, in one commit, so a
    /// reopen takes the room again before any of its frames is sent.
    pub fn persist(&mut self, store: &EmbeddedStore) -> Result<(), StorageError> {
        self.prune();
        self.unclaim();
        let kept = std::mem::take(&mut self.kept);
        if kept.frames.is_empty()
            && kept.deletes.is_empty()
            && kept.proofs.is_empty()
            && kept.landings.is_empty()
        {
            return Ok(());
        }
        let frames: Vec<Record> = kept.frames.iter().map(|key| self.stored(*key)).collect();
        let mut facts =
            Vec::with_capacity(kept.deletes.len() + kept.proofs.len() + kept.landings.len());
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
        for (key, entry) in kept.landings {
            facts.push(Fact {
                kind: LANDING,
                key,
                entry: Some(entry),
            });
        }
        store.rooms().keep(&self.name, &frames, &facts)
    }

    /// What `store` kept of this room, taken again: its membership deletes held, withholding
    /// their accounts again, and its proofs, convicting again; then its frames in author and turn
    /// order, each decided again by the verdict kept beside it; then each unit's last landing,
    /// landed again over the frames it decides in the epoch it landed in: the room order, its
    /// conviction index, its decided frames, its verdicts, its deletes and this end's own turns
    /// stand as they stood. Answers how many records it read.
    pub fn restore(&mut self, store: &EmbeddedStore) -> Result<u64, StorageError> {
        let stored = store.rooms().read(&self.name)?;
        let mut landings = Vec::new();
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
                (LANDING, _) => landings.push(body),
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
                        let writes = self.admit(&header, &writes);
                        self.room.take(&Frame {
                            header,
                            signature,
                            writes,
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
        for body in landings {
            let mut tagged = Reader::new(body);
            if !matches!(tagged.u64(), Ok(LANDED)) {
                return Err(undecoded());
            }
            let landing = Landing::decode(&mut tagged).map_err(|_| undecoded())?;
            self.landed(&landing);
        }
        // The proofs taken again are kept already, and each goes to a link whose `hello` names
        // its author.
        self.room.proved();
        Ok(u64::try_from(stored.records()).unwrap_or(u64::MAX))
    }
}
