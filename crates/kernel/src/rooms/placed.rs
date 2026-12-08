//! A commit's frames, the answers landed in a room, and what the rooms tell the sealer and the store.

use super::{
    Audience, BTreeMap, BTreeSet, CoreEffect, EmbeddedStore, Image, Listed, Ours, Out, Outbox,
    Principal, Push, Reach, Rooms, StorageError, Stream, Value, Writer, filed, frames, units,
};

impl Rooms {
    /// docs/spec/sync/peers.yaml, Carried: the room frames of another device of this account's
    /// record `counter` of the replica `replica`, each the signed header and signature its author
    /// built in the record's commit, as this end's held rooms took them, for the record's carried
    /// push to send (`y`). Its claims stay its author's own push's.
    pub(crate) fn carried(&self, replica: &[u8; 16], counter: u64) -> Vec<storage::room::Pushed> {
        let principal = Principal::replica(replica, counter);
        self.held
            .iter()
            .filter_map(|((_, room), held)| {
                let (header, signature) = held.stream.carried(principal)?;
                Some(storage::room::Pushed {
                    room: room.clone(),
                    header,
                    signature,
                    claims: Vec::new(),
                })
            })
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Ranked, Superseded: the commit of the record `push`, written by
    /// the replica `replica`, wrote `written`; each room it wrote rows of frames its projection,
    /// signed by the device key in this commit, and claims the foreign records placed undecided
    /// at the cells it overwrote; the store keeps each frame and its claims for the record's push
    /// to carry (`y`, `z`) until its settle. `ours` answers whether a row, given its value where
    /// the record holds it, is the room's.
    pub(crate) fn committed(
        &mut self,
        store: &EmbeddedStore,
        (push, written): (&Push, &storage::Writes),
        replica: [u8; 16],
        ours: Ours<'_>,
    ) -> Result<(), StorageError> {
        self.reported = None;
        let Some(seed) = &self.seed else {
            return Ok(());
        };
        let mut pushed = Vec::new();
        let principal = Principal::replica(&replica, push.counter);
        let audiences: Vec<Audience> = self.held.keys().cloned().collect();
        let mut streams: Vec<&mut Stream> = self
            .held
            .values_mut()
            .map(|room| &mut room.stream)
            .collect();
        let ours = |at: usize, table: &str, row: &str, value: Option<&Value>| {
            audiences
                .get(at)
                .is_some_and(|audience| ours(audience, table, row, value))
        };
        if !streams.is_empty() {
            let rows = touched(push, written);
            for stream in &mut streams {
                stream.recall_rows(store, &rows)?;
            }
        }
        let held = store.rooms().held(&push.held)?;
        let record = (push, written, held.as_slice());
        let mut ranked = Vec::new();
        frames(&mut streams, record, &ours, &mut |at, stream, named| {
            let audience = audiences.get(at).filter(|_| !stream.silenced())?;
            let roomed: Vec<storage::push::HeldRow> = push
                .held
                .iter()
                .filter(|row| {
                    named.iter().any(|write| {
                        write.table == row.table
                            && write.row == row.row_id
                            && write.field == row.name
                    })
                })
                .cloned()
                .collect();
            let claims = stream
                .claims(named, &push.mutation_id)
                .into_iter()
                .map(|claim| storage::room::Claimed {
                    writer: claim.principal.writer,
                    counter: claim.principal.counter,
                    header: claim.header,
                    signature: claim.signature,
                    cells: claim.cells,
                })
                .collect();
            let frame = stream.frame(named, principal, &mut |digest| seed.roomed(digest))?;
            if !roomed.is_empty() {
                ranked.push((roomed, stream.name().to_owned(), frame.header.rank(0)));
            }
            let mut header = Writer::new();
            frame.header.encode(&mut header);
            pushed.push(storage::room::Pushed {
                room: audience.1.clone(),
                header: header.finish(),
                signature: frame.signature,
                claims,
            });
            Some(frame.header.digest)
        });
        for (held, room, rank) in &ranked {
            self.ranked.extend(store.rooms().ranked(held, room, *rank)?);
        }
        if !pushed.is_empty() {
            if let Some(pushing) = &mut self.pushing {
                pushing.insert(push.mutation_id.clone(), principal);
            }
            store.rooms().framed(&push.mutation_id, pushed)?;
        }
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Ranked: the room units an answer carried, each row's kept by
    /// its name, a later answer's unit replacing an earlier one's, and landed whole in every room
    /// `ours` answers the row is as `image` gives it, so the frames its marks decide leave the
    /// offline view in the turn the row stands. A row the store holds no image of yet, or no held
    /// room names, keeps its units until the event that can place them: the row landing
    /// ([`Self::place`]) or a room seated ([`Self::replace`]). Units that do not decode land
    /// nothing and are traced, for the deployment wrote them and no answer of it is malformed.
    pub(crate) fn land(
        &mut self,
        store: &EmbeddedStore,
        bytes: &[u8],
        image: Image<'_>,
        ours: Ours<'_>,
    ) -> Result<(), StorageError> {
        self.reported = None;
        let rows = match units(bytes) {
            Ok(rows) => rows,
            Err(refusal) => {
                self.effects.push(CoreEffect::Trace {
                    span: "rooms.units".to_owned(),
                    error: refusal.to_string(),
                });
                return Ok(());
            }
        };
        for (table, row, units) in rows {
            let kept = self
                .unlanded
                .entry((table.clone(), row.clone()))
                .or_default();
            for unit in units {
                kept.insert(unit.0.clone(), unit);
            }
            self.place(store, &table, &row, image, ours)?;
        }
        Ok(())
    }

    /// The row `(table, row)` landed or moved in the store: the units kept for it land in every
    /// room `ours` answers it is, and go once one took them.
    pub(crate) fn place(
        &mut self,
        store: &EmbeddedStore,
        table: &str,
        row: &str,
        image: Image<'_>,
        ours: Ours<'_>,
    ) -> Result<(), StorageError> {
        self.reported = None;
        let key = (table.to_owned(), row.to_owned());
        let Some(kept) = self.unlanded.get(&key) else {
            return Ok(());
        };
        let value = image(table, row)?;
        let mut landed = false;
        for (audience, room) in &mut self.held {
            if !ours(audience, table, row, value.as_ref()) {
                continue;
            }
            room.stream.recall_rows(store, &[(table, row)])?;
            for (unit, marks, cells) in kept.values() {
                room.stream.land(table, row, unit, cells, marks.clone());
            }
            landed = true;
        }
        if landed {
            self.unlanded.remove(&key);
        }
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Released: the deployment's answer for the row `(table, row)`
    /// landed, so it shows the answer under this device's own writes alone until the device is
    /// offline again, rendered again over that answer this turn. The answer names the row by the id
    /// the store files it under, which a frame may not (its author's minted id, or the hosted id of
    /// a row this device minted), so the row's render state and both names are what find it.
    pub(crate) fn landed(
        &mut self,
        store: &EmbeddedStore,
        table: &str,
        row: &str,
    ) -> Result<(), StorageError> {
        self.reported = None;
        if self.held.is_empty() {
            return Ok(());
        }
        let Some(id) = filed(store, table, row) else {
            return Ok(());
        };
        let mut holds = false;
        for room in self.held.values_mut() {
            room.stream.recall_rows(store, &[(table, row)])?;
            holds |= room.stream.holds(table, row);
        }
        if store.rooms().landed(table, &id, holds)? {
            self.landing.insert((table.to_owned(), row.to_owned()));
            self.landing.insert((table.to_owned(), id));
        }
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Released, Ranked, Departed; docs/spec/storage/durability.md,
    /// Marker: each room's batch taken since its last render, in one commit a room: the frame
    /// records, facts and landings it changed, and every row whose render moved written into the
    /// rows the device's reads see; answers the rows that moved, which the watches reading them
    /// run again over. Online is whether the lane is up: going offline, every row an answer
    /// switched shows its room's frames again. A row a landing wrote renders again over that
    /// answer. The documents are a cache of the landed copies and the frames, kept in the commit
    /// that keeps the frames, so no crash cuts a render off. What the store holds of the rows a
    /// render reads is one read a room. A row renders only in a room `ours` answers it is, given
    /// the image its frames insert or else the one the store holds, so no member's frame reaches
    /// a row of another room (docs/spec/sync/peers.yaml, Projected).
    pub(crate) fn show(
        &mut self,
        store: &EmbeddedStore,
        online: bool,
        ours: Ours<'_>,
    ) -> Result<Vec<(String, String)>, StorageError> {
        if self.held.is_empty() {
            self.landing.clear();
            return Ok(std::mem::take(&mut self.ranked));
        }
        let mut again: BTreeSet<(String, String)> = if !self.offline && !online {
            store.rooms().unswitch()?.into_iter().collect()
        } else {
            BTreeSet::new()
        };
        again.append(&mut self.landing);
        self.offline = !online;
        let mut moved = std::mem::take(&mut self.ranked);
        for (audience, room) in &mut self.held {
            room.stream.recall(store)?;
            let named: Vec<(&str, &str)> = again
                .iter()
                .map(|(table, id)| (table.as_str(), id.as_str()))
                .collect();
            room.stream.recall_rows(store, &named)?;
            let again: BTreeSet<(String, String)> = again
                .iter()
                .filter(|(table, id)| room.stream.holds(table, id))
                .cloned()
                .collect();
            let rows = room.stream.rows(&again);
            let named: Vec<(&str, &str)> = rows
                .iter()
                .map(|(table, id)| (table.as_str(), id.as_str()))
                .collect();
            room.stream.recall_rows(store, &named)?;
            let states = if rows.is_empty() {
                Vec::new()
            } else {
                store.rooms().states(&rows)?
            };
            let mut renders = Vec::with_capacity(rows.len());
            for ((table, row), state) in rows.into_iter().zip(states) {
                let Some(state) = state else {
                    room.stream.unshown(&table, &row);
                    continue;
                };
                let cells = room.stream.row_shown(&table, &row, state.switched);
                let inserted = cells.iter().find_map(|(field, shown)| match shown {
                    storage::room::Shown::Value(Some(image)) if field.is_empty() => Some(image),
                    _ => None,
                });
                if !ours(
                    audience,
                    &table,
                    &state.id,
                    inserted.or(state.image.as_ref()),
                ) {
                    room.stream.unshown(&table, &row);
                    continue;
                }
                renders.push(storage::room::Render {
                    table,
                    id: state.id,
                    cells,
                });
            }
            room.stream.rendered();
            let keep = room.stream.kept(store)?;
            if renders.is_empty() && keep.is_empty() {
                room.stream.evict();
                continue;
            }
            let (rows, rendered) = store.rooms().render(room.stream.name(), &keep, &renders)?;
            room.stream.evict();
            self.pending.extend(rendered.placed);
            self.left.extend(rendered.left);
            moved.extend(rows);
        }
        Ok(moved)
    }

    /// docs/spec/sync/peers.yaml, Released: the room records the renders placed in held fields
    /// since this was last asked, each pending on its author's push.
    pub(crate) fn pending(&mut self) -> Vec<storage::PlacedHeld> {
        std::mem::take(&mut self.pending)
    }

    /// docs/spec/sync/peers.yaml, Ranked: the room records the renders saw leave their held
    /// fields since this was last asked.
    pub(crate) fn left(&mut self) -> Vec<storage::LeftHeld> {
        std::mem::take(&mut self.left)
    }

    /// Rooms seated anew: every row's kept units are offered again.
    pub(crate) fn replace(
        &mut self,
        store: &EmbeddedStore,
        image: Image<'_>,
        ours: Ours<'_>,
    ) -> Result<(), StorageError> {
        self.reported = None;
        let rows: Vec<(String, String)> = self.unlanded.keys().cloned().collect();
        for (table, row) in rows {
            self.place(store, &table, &row, image, ours)?;
        }
        Ok(())
    }

    /// At a turn's end: every frame the rooms took or wrote kept in the store, the store synced
    /// where a stream fenced a burst carrying its own before the bytes queued after the fence
    /// (docs/spec/storage/durability.md, Marker), and each message on its room's stream.
    ///
    /// `endpoint` is the endpoint's relay while it is open; `principal` the session's members,
    /// which the session dials.
    pub(crate) fn drain(
        &mut self,
        store: &EmbeddedStore,
        endpoint: Reach<'_>,
        principal: &BTreeMap<[u8; 32], Listed>,
        outbox: &mut Outbox,
    ) -> Result<(), StorageError> {
        self.tell(outbox)?;
        for effect in self.effects.drain(..) {
            outbox.effect(&effect);
        }
        if matches!(endpoint, Reach::Open(_)) && std::mem::take(&mut self.redial) {
            for room in self.held.values_mut() {
                room.stream.dial();
            }
        }
        self.withdraw(store)?;
        let mut asked = false;
        for room in self.held.values_mut() {
            room.stream.persist(store)?;
            let effects: Vec<Out> = room.stream.effects().collect();
            for effect in effects {
                match effect {
                    Out::Fence => store.replica().fence()?,
                    Out::Send { link, message } => match self.carried.get(&link) {
                        Some(carried) => outbox.effect(&CoreEffect::Transmit {
                            link: carried.link,
                            channel: carried.stream,
                            bytes: room.stream.encode(&message),
                        }),
                        None => self.unsent = self.unsent.saturating_add(1),
                    },
                    Out::Refuse { link } | Out::Fault { link } => {
                        if let Some(carried) = self.carried.get(&link) {
                            outbox.effect(&CoreEffect::Unlink {
                                link: carried.link,
                                refusal: Some("identity".to_owned()),
                            });
                        }
                    }
                    Out::Dial { key } => {
                        self.wanted.insert(key);
                        asked = true;
                    }
                }
            }
        }
        if asked && let Reach::Open(relay) = endpoint {
            self.dial(store, relay, principal, outbox)?;
        }
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Room, Keyrings: tells every room's links its audience's tip when
    /// a keep moved a keyring since they were last told, or a stream opened.
    pub(super) fn tell(&mut self, outbox: &Outbox) -> Result<(), StorageError> {
        let moves = outbox.sealer.moves();
        if self.told == Some(moves) {
            return Ok(());
        }
        self.told = Some(moves);
        let tips = outbox.sealer.tips()?;
        for room in self.held.values_mut() {
            room.stream.keyrings(&tips);
        }
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Room, Keyrings: the key records the rooms' links brought, taken
    /// by the one verifier as the deployment's answers of the same reads, and each link's tips and
    /// sender ranges answered with what it lacks of the room's audience (and with this end's tips
    /// where its log holds what this end lacks and its tips asked no reply); whether a key moved.
    pub(crate) fn keyrings(
        &mut self,
        entropy: &mut seal::Entropy,
        outbox: &mut Outbox,
    ) -> Result<bool, StorageError> {
        let mut asked = Vec::new();
        let mut brought = Vec::new();
        let mut asks = Vec::new();
        for (audience, room) in &mut self.held {
            let (tips, records) = room.stream.asked();
            asked.extend(
                tips.into_iter()
                    .map(|(link, tips, reply)| (audience.clone(), link, tips, reply)),
            );
            for (link, mut records) in records {
                let ranges = std::mem::take(&mut records.ranges);
                if !ranges.is_empty() {
                    asks.push((audience.clone(), link, records.root, ranges));
                }
                brought.push(records);
            }
        }
        let moved = outbox.sealer.linked(entropy, brought)?;
        self.tell(outbox)?;
        for (audience, link, tips, reply) in asked {
            let (records, more) = outbox.sealer.lacks(&tips)?;
            if let Some(room) = self.held.get_mut(&audience) {
                room.stream.keys(link, records);
                if more && !reply {
                    room.stream.tell(link, true);
                }
            }
        }
        for (audience, link, root, ranges) in asks {
            let records = outbox.sealer.ranged(&root, &ranges)?;
            if let (Some(records), Some(room)) = (records, self.held.get_mut(&audience)) {
                room.stream.keys(link, vec![records]);
            }
        }
        Ok(moved)
    }

    /// docs/spec/sync/peers.yaml, Departed: each own departure a room found lost withdraws this
    /// device's arrival naming it, in whichever room holds that arrival.
    pub(super) fn withdraw(&mut self, store: &EmbeddedStore) -> Result<(), StorageError> {
        let Some(seed) = &self.seed else {
            return Ok(());
        };
        let mut lost: Vec<[u8; 32]> = Vec::new();
        for room in self.held.values_mut() {
            room.stream.recall(store)?;
            lost.extend(room.stream.lost());
        }
        for departure in lost {
            for room in self.held.values_mut() {
                room.stream
                    .withdraw(&departure, &mut |digest| seed.roomed(digest));
            }
        }
        Ok(())
    }
}

/// The rows the commit of `push` names, whose decided moves its frames read
/// (docs/spec/sync/peers.yaml, Departed): its after-images, what its run wrote, and its
/// collaborative writes' rows.
fn touched<'a>(push: &'a Push, written: &'a storage::Writes) -> Vec<(&'a str, &'a str)> {
    let mut rows: BTreeSet<(&str, &str)> = BTreeSet::new();
    for image in push.after_images.iter().chain(&written.images) {
        let (storage::push::Image::Value { table, row_id, .. }
        | storage::push::Image::Deleted { table, row_id }) = image;
        rows.insert((table, row_id));
    }
    for field in &push.fields {
        rows.insert((&field.table, &field.row_id));
    }
    for held in &push.held {
        rows.insert((&held.table, &held.row_id));
    }
    rows.into_iter().collect()
}
