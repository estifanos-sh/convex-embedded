//! A commit's frames, the answers landed in a room, and what the rooms tell the sealer and the store.

use super::{
    Audience, BTreeMap, BTreeSet, CoreEffect, Dial, EmbeddedStore, Image, Listed, Outbox,
    Principal, Reach, Rooms, StorageError, Stream, Value, Writer, filed, frames, units,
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
                let (header, signature, arrivals) = held.stream.carried(principal)?;
                Some(storage::room::Pushed {
                    room: room.clone(),
                    header,
                    signature,
                    claims: Vec::new(),
                    arrivals,
                })
            })
            .collect()
    }

    /// docs/spec/sync/peers.yaml, Ranked, Superseded: the commit of the record `mutation`, whose
    /// run wrote `written`, inside that commit's transaction, `event`: each room it wrote rows of
    /// frames its projection, signed by the device key, and claims the foreign records placed
    /// undecided at the cells it overwrote; the frame's record, the records its own held writes
    /// rank by, and the frames and claims its push carries (`y`, `z`) until its settle, are all
    /// written in that commit. A room whose order failed in it fails the commit.
    pub(crate) fn committed(
        &mut self,
        event: &storage::room::Event<'_, '_>,
        (mutation, written): (&str, storage::Writes),
    ) -> Result<(), StorageError> {
        if !self.framing() {
            return Ok(());
        }
        let Some((push, written)) = event.push(mutation, written)? else {
            return Ok(());
        };
        let replica = event.writer(push.commit_seq)?;
        self.projected(event, (&push, &written), replica)
    }

    /// [`Self::committed`], given the record `push`, what its run wrote, `written`, and the
    /// replica that wrote it.
    pub(super) fn projected(
        &mut self,
        event: &storage::room::Event<'_, '_>,
        (push, written): (&storage::push::Push, &storage::Writes),
        replica: [u8; 16],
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
        let rules: Vec<_> = streams.iter().map(|stream| stream.rule()).collect();
        let ours = |at: usize, table: &str, row: &str, value: Option<&Value>| {
            rules.get(at).is_some_and(|rule| rule(table, row, value))
        };
        let held = event.held(&push.held)?;
        let record = (push, written, held.as_slice());
        let mut ranked = Vec::new();
        frames(
            event,
            &mut streams,
            record,
            &ours,
            &mut |at, stream, order, named| {
                let audience = audiences.get(at).filter(|_| !order.room.silenced())?;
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
                    .claiming(order, named, &push.mutation_id)
                    .into_iter()
                    .map(|claim| storage::room::Claimed {
                        writer: claim.principal.writer,
                        counter: claim.principal.counter,
                        header: claim.header,
                        signature: claim.signature,
                        cells: claim.cells,
                    })
                    .collect();
                let frame =
                    stream.framing(order, named, principal, &mut |digest| seed.roomed(digest))?;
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
                    arrivals: named
                        .iter()
                        .filter(|write| {
                            matches!(write.motion, remote::link::room::Motion::Arrive(_))
                        })
                        .map(|write| (write.table.clone(), write.row.clone()))
                        .collect(),
                });
                Some(frame.header.digest)
            },
        )?;
        for (held, room, rank) in &ranked {
            self.ranked.extend(event.ranked(held, room, *rank)?);
        }
        event.framed(&push.mutation_id, pushed)
    }

    /// docs/spec/sync/peers.yaml, Ranked
    pub(crate) fn land(&mut self, bytes: &[u8], image: Image<'_>) -> Result<(), StorageError> {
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
        let mut images = Vec::with_capacity(rows.len());
        for (table, row, units) in &rows {
            images.push((table, row, units, image(table, row)?));
        }
        for room in self.held.values_mut() {
            let rule = room.stream.rule();
            let lands: Vec<(&str, &str, &[remote::link::room::Unit])> = images
                .iter()
                .filter(|(table, row, _, value)| rule(table, row, value.as_ref()))
                .map(|(table, row, units, _)| (table.as_str(), row.as_str(), units.as_slice()))
                .collect();
            room.stream.land(&lands);
        }
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Released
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
        let rows = BTreeSet::from([
            (table.to_owned(), row.to_owned()),
            (table.to_owned(), id.clone()),
        ]);
        let held = &mut self.held;
        store.rooms().event(|event| {
            let mut holds = false;
            for room in held.values_mut() {
                holds |= room.stream.holds_in(event, table, row)?;
            }
            if event.landed(table, &id, holds)? {
                for room in held.values_mut() {
                    room.stream.again_in(event, &rows)?;
                }
            }
            Ok(())
        })
    }

    /// docs/spec/sync/peers.yaml, Released
    pub(crate) fn show(
        &mut self,
        store: &EmbeddedStore,
        online: bool,
    ) -> Result<Vec<(String, String)>, StorageError> {
        let mut moved = std::mem::take(&mut self.ranked);
        if self.held.is_empty() {
            return Ok(moved);
        }
        if !self.offline && !online {
            let held = &mut self.held;
            store.rooms().event(|event| {
                let again: BTreeSet<(String, String)> = event.unswitch()?.into_iter().collect();
                for room in held.values_mut() {
                    room.stream.again_in(event, &again)?;
                }
                Ok(())
            })?;
        }
        self.offline = !online;
        for room in self.held.values_mut() {
            room.stream.fault()?;
            let (rows, rendered) = room.stream.rendered();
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

    /// At a turn's end: each room's failed event answered, the store synced where a stream fenced
    /// a burst carrying its own before the bytes queued after the fence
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
        if matches!(endpoint, Reach::Open(_)) && std::mem::take(&mut self.redial) {
            for room in self.held.values_mut() {
                room.stream.dial();
            }
        }
        self.withdraw(store)?;
        let mut asked = false;
        for room in self.held.values_mut() {
            let dials = Self::release(
                store,
                &mut room.stream,
                &self.carried,
                (&mut self.effects, &mut self.marker),
                &mut self.unsent,
            )?;
            asked |= !dials.is_empty();
            for key in dials {
                let dial = self.wanted.entry(key).or_insert(Dial::Asked);
                if let Dial::Unasked(link) = *dial {
                    *dial = Dial::Dialed(link);
                }
            }
        }
        for effect in self.effects.drain(..) {
            outbox.effect(&effect);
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
    ///
    /// docs/spec/storage/durability.md, Savepoint: one event, so a departure judged lost is never
    /// committed as judged while its withdrawal failed; the rolled-back rooms are seated again and
    /// judge it again.
    pub(super) fn withdraw(&mut self, store: &EmbeddedStore) -> Result<(), StorageError> {
        let Some(seed) = &self.seed else {
            return Ok(());
        };
        if self.held.is_empty() {
            return Ok(());
        }
        let held = &mut self.held;
        store.rooms().event(|event| {
            let mut lost: Vec<[u8; 32]> = Vec::new();
            for room in held.values_mut() {
                lost.extend(room.stream.lost_in(event)?);
            }
            for departure in lost {
                for room in held.values_mut() {
                    room.stream
                        .withdraw_in(event, &departure, &mut |digest| seed.roomed(digest))?;
                }
            }
            Ok(())
        })
    }
}
