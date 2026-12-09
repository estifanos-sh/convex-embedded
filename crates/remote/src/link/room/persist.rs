//! What the store keeps of a room: keeping, pruning and restoring, each in the transaction of the
//! event that moved it, and the landings an event reads.

use std::sync::Arc;

use storage::room::{
    CellKey, Event, Fact, Facts, Keep, Kept as Record, Order, Snapshots, UnitKey, UnitLanded,
};

use super::types::{Claim, Deletion, Message, Motion, Named, Place, Principal};
use super::wired::{Wired, digest, header_bytes, undecoded};
use super::{
    Author, BTreeMap, BTreeSet, Deleted, Epoch, Frame, Header, Marks, Pruned, Reader, Reference,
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
    pub(super) fn landing(&self, table: &str, row: &str, unit: &str) -> Option<UnitLanded> {
        let entry = self.0.landing(table, row, unit)?;
        let landed = UnitLanded::decode(&entry).ok();
        if landed.is_none() {
            self.0.fail(undecoded());
        }
        landed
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
    /// docs/spec/storage/durability.md, Marker: a frame this end now holds, its record kept in the
    /// event's transaction.
    pub(super) fn keep(&mut self, frame: &Frame) {
        self.taken.insert((frame.header.author, frame.header.turn));
    }

    /// The records of the frames the event took or wrote, as the store keeps them, written in its
    /// transaction.
    pub(super) fn taken_in(&mut self, order: &Order<'_, '_>) -> Keep {
        let taken = std::mem::take(&mut self.taken);
        Keep {
            frames: taken.iter().map(|key| self.stored(order, *key)).collect(),
            facts: Vec::new(),
        }
    }

    /// docs/spec/sync/peers.yaml, Forked: the frames decided since the last prune let go, each
    /// rewritten in the store as its signed header or dropped with its verdict; one of this
    /// device's own records stays until its answer. A frame that moved rows leaves the undecided
    /// moves and nothing else (Departed).
    pub(super) fn prune(&mut self, order: &mut Order<'_, '_>) {
        for (author, turn, left) in order.room.prune(&mut |_, _| {}) {
            self.kept.frames.insert((author, turn));
            if left == Pruned::Gone {
                self.retire(order, (author, turn));
            }
        }
    }

    /// docs/spec/sync/peers.yaml, Superseded: the foreign records this end holds placed and
    /// undecided at the plain cells `named` writes, a record of another account's each, with the
    /// cells it overwrites, claimed by this device's record whose push is `push`; called at its
    /// commit, before its own frame places. Each foreign cell is claimed once, by the first own
    /// record that overwrote it: a later one claims only what no push claims yet, so a commit
    /// costs the cells it writes and the undecided writes standing there. A collaborative field's
    /// or a count's cell is never claimed, for a record writing an order-free op is never refused.
    /// The deployment makes a claim stand only for a record that overwrote its cell blind, passing
    /// one that stands for none on to the writer's next such record.
    pub fn claims(&mut self, named: &[Named], push: &str) -> Vec<Claim> {
        self.lend(|stream, order| stream.claiming(order, named, push))
            .unwrap_or_default()
    }

    /// [`Self::claims`] in the event under way, on its order.
    pub fn claiming(
        &mut self,
        order: &mut Order<'_, '_>,
        named: &[Named],
        push: &str,
    ) -> Vec<Claim> {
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
            let Some(cell) = order.facts.cell(
                (&write.table, &write.row, &write.field),
                false,
                write.epoch,
                false,
            ) else {
                continue;
            };
            for (author, turn) in order.room.placed(&cell) {
                if author.account != self.me.account
                    && !order.room.claims().holds(&(author, turn, cell.clone()))
                {
                    claimed
                        .entry((author, turn))
                        .or_default()
                        .push((cell.clone(), write));
                }
            }
        }
        if claimed.is_empty() {
            return Vec::new();
        }
        let mut made = Vec::with_capacity(claimed.len());
        let mut held = Vec::new();
        for ((author, turn), cells) in claimed {
            let Some((header, signature)) = order.room.header(author, turn) else {
                continue;
            };
            held.extend(cells.iter().map(|(cell, _)| (author, turn, cell.clone())));
            made.push(Claim {
                principal: Principal::of(header),
                header: header_bytes(header),
                signature: *signature,
                cells: cells
                    .into_iter()
                    .map(|(_, write)| (write.table.clone(), write.row.clone(), write.field.clone()))
                    .collect(),
            });
        }
        order.room.claims_mut().claim(push, held);
        made
    }

    /// docs/spec/sync/peers.yaml, Superseded: the own record whose push is `push` settled; were it
    /// refused, the foreign cells it claimed are free again, and the next own record over each
    /// claims what stands placed there.
    pub fn settled(&mut self, push: &str, rejected: bool) {
        self.order(|room, _| room.claims_mut().settle(push, rejected));
    }

    /// docs/spec/sync/peers.yaml, Superseded: claims the queued push `push` carries, each its
    /// claimed record's signed header over its cells, as a reopen finds them: each cell claimed by
    /// that push again, so a later own record over it claims it no second time; in one event.
    pub fn reclaim(&mut self, push: &str, claims: &[(&[u8], &[Place])]) {
        self.lend(|stream, order| {
            for (header, cells) in claims {
                stream.reclaiming(order, push, header, cells);
            }
        });
    }

    /// [`Self::reclaim`] of every claim the queued pushes `queued` carry in this room.
    fn reclaimed(
        &self,
        order: &mut Order<'_, '_>,
        queued: &[(String, Vec<storage::room::Pushed>)],
    ) {
        let name = Arc::clone(&self.name);
        for (push, frames) in queued {
            for frame in frames.iter().filter(|frame| *frame.room == *name) {
                for claim in &frame.claims {
                    self.reclaiming(order, push, &claim.header, &claim.cells);
                }
            }
        }
    }

    fn reclaiming(&self, order: &mut Order<'_, '_>, push: &str, header: &[u8], cells: &[Place]) {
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
        order.room.claims_mut().claim(
            push,
            claimed
                .into_iter()
                .map(|cell| (author, turn, cell))
                .collect(),
        );
    }

    /// docs/spec/sync/peers.yaml, Superseded: the foreign cells own records claim, each once.
    #[must_use]
    pub fn claimants(&self) -> usize {
        self.room(|room| room.claims().len()).unwrap_or(0)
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
                    writes: writes.map(|writes| Self::spoken(order, header, writes)),
                }
                .encode()
            });
        Record {
            author: packed(key.0),
            turn: key.1,
            frame,
            verdict: self.rejections.get(&key).map(|(signature, _)| *signature),
            owed: order.room.owed(key.0, key.1),
        }
    }

    /// docs/spec/sync/peers.yaml, Forked, Released; docs/spec/storage/durability.md, Marker: the
    /// frames decided since the last render let go, and the records those decisions changed, as
    /// the store keeps them, which the render's commit writes with the rows they moved.
    pub(super) fn kept_in(&mut self, order: &mut Order<'_, '_>) -> Keep {
        self.prune(order);
        self.records(order)
    }

    /// How many undecided moves the room holds resident.
    #[must_use]
    pub fn moves(&self) -> usize {
        self.room(|room| room.moves().resident()).unwrap_or(0)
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

    /// What the store kept of this room, taken again ([`Self::seated`]), in one event of its own.
    /// Answers how many records it read.
    ///
    /// # Errors
    /// The store's, or a record that does not decode; the order stays dropped, and the room's
    /// next event seats it again.
    pub fn restore(&mut self) -> Result<u64, StorageError> {
        let store = Arc::clone(&self.store);
        store.rooms().event(|event| self.seated(event))
    }

    /// docs/spec/storage/durability.md, Savepoint; docs/spec/sync/peers.yaml, Room: the room's
    /// order seated from what the store kept of it, in `event`'s transaction, as a reopen seats
    /// it and as the room's next event seats an order a failed event dropped: its membership
    /// deletes held, withholding their accounts again, and its proofs, convicting again; then its
    /// frames in author and turn order, each decided again by the verdict kept beside it and
    /// placed over the landings the store keeps of the units it writes; then the claims the queued
    /// pushes carry. The room order, its conviction index, its decided frames, its verdicts, its
    /// deletes and this end's own turns stand as they stood; what the stream held beside the
    /// order goes with what the dropped order held. Answers how many records it read.
    pub(super) fn seated(&mut self, event: &Event<'_, '_>) -> Result<u64, StorageError> {
        let stored = event.stored(&self.name)?;
        let queued = event.pushes()?;
        self.kept = super::Kept::default();
        self.taken.clear();
        self.rejections.clear();
        let (handle, name) = (self.order, Arc::clone(&self.name));
        let seated = event.seated(handle);
        let work = |order: &mut Order<'_, '_>| {
            order.room.claims_mut().clear();
            if let Err(error) = self.restoring(order, &stored) {
                order.facts.fail(error);
                return;
            }
            self.reclaimed(order, &queued);
            self.prune(order);
            let keep = self.taken_in(order);
            order.facts.keep(&keep);
        };
        if seated {
            event.order((handle, &name), work)?;
        } else {
            event.reseat((handle, &name), work)?;
        }
        Ok(u64::try_from(stored.records()).unwrap_or(u64::MAX))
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
                        let Some((writes, motions)) =
                            super::departures::keyed(&order.facts, &header, &writes)
                        else {
                            return Ok(());
                        };
                        order.room.take(
                            &Frame {
                                header,
                                signature,
                                writes,
                                motions,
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
            if kept.owed {
                order.room.owe(key.0, key.1);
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

    /// docs/spec/sync/peers.yaml, Released: every row this room holds a cell or a move of, by
    /// table and the id its frames name it by.
    pub fn met(&mut self) -> BTreeSet<(String, String)> {
        self.lend(|_, order| {
            let units: BTreeSet<&UnitKey> = order
                .room
                .occupied()
                .map(|cell| &cell.unit)
                .chain(order.room.moves().rows())
                .collect();
            units
                .into_iter()
                .filter_map(|unit| order.facts.spell(unit))
                .map(|(table, row, _)| (table, row))
                .collect()
        })
        .unwrap_or_default()
    }
}
