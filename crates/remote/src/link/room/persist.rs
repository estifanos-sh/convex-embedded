//! What the store keeps of a room: keeping, pruning, persisting and restoring.

use super::types::{Message, Place};
use super::wired::{LANDED, Landing, Wired, digest, undecoded};
use super::{
    Author, Deleted, EmbeddedStore, Frame, Header, Hold, Pruned, Reader, StorageError, Stream,
};

impl Stream {
    /// docs/spec/storage/durability.md, Marker: a frame this end now holds, kept in its wire form
    /// for the store.
    pub(super) fn keep(&mut self, frame: &Frame) {
        let wired = Wired::Frame {
            header: frame.header.clone(),
            signature: frame.signature,
            writes: Some(self.spoken(&frame.header, &frame.writes)),
        };
        self.kept
            .frame((frame.header.author, frame.header.turn), wired.encode());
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
            match left {
                Pruned::Header => {
                    if let Some((header, signature)) = self.room.header(author, turn) {
                        let entry = Wired::Frame {
                            header: header.clone(),
                            signature: *signature,
                            writes: None,
                        }
                        .encode();
                        self.kept.headed((author, turn), entry);
                    }
                }
                Pruned::Gone => {
                    self.kept.gone((author, turn));
                    self.retire((author, turn));
                }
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

    /// docs/spec/storage/durability.md, Marker: the frames this end took or wrote since the last
    /// keep, kept in `store` under the room's id in the order this end took them, so a reopen
    /// takes them again in that order before any is sent.
    pub fn persist(&mut self, store: &EmbeddedStore) -> Result<(), StorageError> {
        self.prune();
        self.unclaim();
        if self.kept.written.is_empty() && self.kept.dropped.is_empty() {
            return Ok(());
        }
        let written = std::mem::take(&mut self.kept.written);
        let dropped = std::mem::take(&mut self.kept.dropped);
        store.rooms().keep(&self.name, &written, &dropped)
    }

    /// What `store` kept of this room, taken again in the order this end first took it: its
    /// frames, each `rejected` after its frame, decided again, each membership delete held,
    /// withholding its account again, and each unit's last landing, landed again: the room order,
    /// its conviction index, its decided frames, its verdicts, its deletes and this end's own turns
    /// stand as they stood. Answers how many entries it took.
    pub fn restore(&mut self, store: &EmbeddedStore) -> Result<u64, StorageError> {
        let kept = store.rooms().read(&self.name)?;
        for (at, bytes) in &kept {
            self.kept.read(*at);
            let mut reader = Reader::new(bytes);
            let body = reader
                .count()
                .ok()
                .and_then(|length| bytes.get(reader.at()..reader.at() + length))
                .ok_or_else(undecoded)?;
            let mut tagged = Reader::new(body);
            if matches!(tagged.u64(), Ok(LANDED)) {
                let landing = Landing::decode(&mut tagged).map_err(|_| undecoded())?;
                let unit = (
                    landing.table.clone(),
                    landing.row.clone(),
                    landing.unit.clone(),
                );
                if let Some(before) = self.kept.landings.insert(unit, *at) {
                    self.kept.dropped.push(before);
                }
                self.landed(&landing);
                continue;
            }
            let (header, signature, writes) = match Wired::decode(body, &self.name) {
                Ok(Wired::Frame {
                    header,
                    signature,
                    writes,
                }) => (header, signature, writes),
                Ok(Wired::Message(Message::Rejected {
                    author,
                    turn,
                    signature,
                })) => {
                    self.rejections.insert((author, turn), signature);
                    self.verdicted(author, turn);
                    if let Some(before) = self.kept.verdicts.insert((author, turn), *at) {
                        self.kept.dropped.push(before);
                    }
                    continue;
                }
                Ok(Wired::Message(Message::Delete { deletion })) => {
                    match self.held(&deletion) {
                        Deleted::New(statement) => {
                            self.kept.deletes.insert(statement, *at);
                        }
                        Deleted::Held | Deleted::Refused => self.kept.dropped.push(*at),
                    }
                    continue;
                }
                Ok(Wired::Message(Message::Proof { proof })) => {
                    let author = proof.first.0.author;
                    if self.room.prove(*proof) {
                        if let Some(before) = self.kept.proofs.insert(author, *at) {
                            self.kept.dropped.push(before);
                        }
                    } else {
                        self.kept.dropped.push(*at);
                    }
                    continue;
                }
                _ => return Err(undecoded()),
            };
            self.kept
                .frames
                .entry((header.author, header.turn))
                .or_default()
                .push(*at);
            let key = (header.author, header.turn);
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
            self.verdicted(key.0, key.1);
        }
        // The proofs taken again are kept already, and each goes to a link whose `hello` names
        // its author.
        self.room.proved();
        Ok(kept.len() as u64)
    }
}
