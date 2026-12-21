//! docs/spec/sync/peers.yaml, Projected, Room, Keyrings

use super::{
    BTreeMap, BTreeSet, CoreEffect, Delta, Dial, Moved, Outbox, Principal, Reach, Rooms, Scope,
    Seat, StorageError, Stream, Value, Writer, filed, frames, units,
};

impl Rooms {
    /// docs/spec/sync/peers.yaml, Ranked, Superseded
    pub(crate) fn committed(
        &mut self,
        event: &storage::room::Event<'_, '_>,
        (mutation, written): (&str, storage::Writes),
        removed: bool,
    ) -> Result<(Moved, Delta), StorageError> {
        if !self.framing() {
            return Ok((Moved::default(), Delta::default()));
        }
        let Some((push, written)) = event.push(mutation, written)? else {
            return Ok((Moved::default(), Delta::default()));
        };
        let replica = event.writer(push.commit_seq)?;
        self.projected(event, (&push, &written), replica, removed)
    }

    /// docs/spec/sync/peers.yaml, Ranked
    #[cfg_attr(
        not(feature = "counters"),
        expect(
            clippy::unused_self,
            reason = "docs/spec/runtime/dispatch.yaml, Harness"
        )
    )]
    fn principal(&mut self, replica: &storage::Replica, counter: u64) -> Principal {
        #[cfg_attr(
            not(feature = "counters"),
            expect(unused_mut, reason = "docs/spec/runtime/dispatch.yaml, Harness")
        )]
        let mut principal = Principal::replica(replica, counter);
        // docs/spec/runtime/dispatch.yaml, Harness
        #[cfg(feature = "counters")]
        if let Some(commit) = self.miswritten.take() {
            principal.commit = commit;
        }
        principal
    }

    /// docs/spec/sync/peers.yaml, Projected
    pub(super) fn projected(
        &mut self,
        event: &storage::room::Event<'_, '_>,
        (push, written): (&storage::push::Push, &storage::Writes),
        replica: storage::Replica,
        removed: bool,
    ) -> Result<(Moved, Delta), StorageError> {
        self.reported = None;
        let principal = self.principal(&replica, push.counter);
        let Some(Seat { seed, me }) = &self.seat else {
            return Ok((Moved::default(), Delta::default()));
        };
        // docs/spec/fields/ids.yaml, Owner
        if replica.key != Some(*me) {
            return Ok((Moved::default(), Delta::default()));
        }
        let mut pushed = Vec::new();
        let streams: Vec<&Stream> = self.held.values().map(|room| &room.stream).collect();
        let rules: Vec<_> = streams.iter().map(|stream| stream.rule()).collect();
        let resolve =
            once(|table: &str, id: value::RowId<'_>| Ok(event.resolve(table, id)?.filed()));
        let ours = |at: usize, table: &str, row: &str, value: Option<&Value>| {
            let value = value.or_else(|| event.deleted(table, row));
            rules
                .get(at)
                .map_or(Ok(false), |rule| rule(&resolve, table, row, value))
        };
        let held = event.held(&push.held)?;
        let record = (push, written, held.as_slice());
        let mut ranked = Vec::new();
        // docs/spec/sync/peers.yaml, Ranked, Superseded
        let whole = removed
            || !push.inserts.is_empty()
            || !push.local_schedules.is_empty()
            || push.uploads > 0
            || !push.files.is_empty()
            || !push.held.is_empty()
            || !push.fields.is_empty()
            || push
                .after_images
                .iter()
                .any(|image| matches!(image, storage::push::Image::Deleted { .. }));
        let (mut moved, landings) = frames(
            event,
            &streams,
            record,
            (&ours, &|table, row| event.moved(table, row)),
            &mut |_, stream, order, named| {
                if order.room.silenced() {
                    return None;
                }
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
                        commit: claim.principal.commit,
                        counter: claim.principal.counter,
                        header: claim.header,
                        signature: claim.signature,
                        cells: claim.cells,
                    })
                    .collect();
                let frame = stream.framing(order, (named, whole), principal, &mut |digest| {
                    seed.roomed(digest)
                })?;
                if !roomed.is_empty() {
                    ranked.push((roomed, stream.name().to_owned(), frame.header.rank(0)));
                }
                let mut header = Writer::new();
                frame.header.encode(&mut header);
                pushed.push(storage::room::Pushed {
                    room: stream.name().to_owned(),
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
            moved.rows.extend(event.ranked(held, room, *rank)?);
        }
        event.framed(&push.mutation_id, pushed)?;
        Ok((
            moved,
            Delta(self.held.keys().cloned().zip(landings).collect()),
        ))
    }

    /// docs/spec/sync/peers.yaml, Ranked
    pub(crate) fn land(
        &mut self,
        store: &storage::Step<'_>,
        rows: &[(String, String, Vec<u8>)],
    ) -> Result<Moved, StorageError> {
        self.reported = None;
        let rows = match units(
            rows.iter()
                .map(|(table, row, units)| (table.as_str(), row.as_str(), units.as_slice())),
        ) {
            Ok(rows) => rows,
            Err(refusal) => {
                self.effects.push(CoreEffect::Trace {
                    span: "rooms.units".to_owned(),
                    failure: binding::Failure::coded(
                        "EMBEDDED_PROTOCOL_MISMATCH",
                        refusal.to_string(),
                    ),
                });
                return Ok(Moved::default());
            }
        };
        let mut images = Vec::with_capacity(rows.len());
        for (table, row, units) in &rows {
            images.push((table, row, units, super::stored(store, table, row)?));
        }
        if self.held.is_empty() {
            return Ok(Moved::default());
        }
        self.event(store, |event, streams, _| {
            let resolve =
                once(|table: &str, id: value::RowId<'_>| Ok(event.resolve(table, id)?.filed()));
            let mut moved = Moved::default();
            for (_, stream) in streams {
                let rule = stream.rule();
                let mut lands: Vec<(&str, &str, &[remote::link::room::Unit])> = Vec::new();
                for (table, row, units, value) in &images {
                    if rule(&resolve, table, row, value.as_ref())? {
                        lands.push((table.as_str(), row.as_str(), units.as_slice()));
                    }
                }
                moved.join(stream.land_in(event, &lands)?);
            }
            Ok(moved)
        })
    }

    /// docs/spec/sync/peers.yaml, Released
    pub(crate) fn landed(
        &mut self,
        store: &storage::Step<'_>,
        table: &str,
        row: &str,
    ) -> Result<Moved, StorageError> {
        self.reported = None;
        let roomed = match store.table(table) {
            Ok(def) => def.placement == storage::TablePlacement::Replicated,
            Err(StorageError::InvalidIdent(_)) => false,
            Err(error) => return Err(error),
        };
        if self.held.is_empty() || !roomed {
            return Ok(Moved::default());
        }
        let Some(id) = filed(store, table, row)? else {
            return Ok(Moved::default());
        };
        // docs/spec/sync/pages.yaml, Applied
        let released = match value::RowId::decode(row) {
            Some(at) => match store.id().resolve(table, at)?.hosted() {
                Some(hosted) => store.remote().settled().at(table, &hosted)?.is_none(),
                None => false,
            },
            None => false,
        };
        let rows = BTreeSet::from([
            (table.to_owned(), row.to_owned()),
            (table.to_owned(), id.clone()),
        ]);
        // docs/spec/sync/peers.yaml, Departed
        let image = super::stored(store, table, row)?;
        let resolve =
            once(|table: &str, id: value::RowId<'_>| Ok(store.id().resolve(table, id)?.filed()));
        let mut claiming = BTreeSet::new();
        for (scope, room) in &self.held {
            if (room.stream.rule())(&resolve, table, row, image.as_ref())? {
                claiming.insert(scope.clone());
            }
        }
        let every = claiming.is_empty();
        self.event(store, |event, streams, _| {
            let mut holds = false;
            let mut moved = Moved::default();
            let mut streams = streams
                .iter_mut()
                .filter(|(scope, _)| every || claiming.contains(scope))
                .collect::<Vec<_>>();
            for (_, stream) in &mut streams {
                if released {
                    for (table, row) in &rows {
                        moved.join(stream.released_in(event, table, row)?);
                    }
                }
                let (held, shown) = stream.holds_in(event, table, row)?;
                holds |= held;
                moved.join(shown);
            }
            if event.landed(table, &id, holds)? {
                for (_, stream) in streams {
                    moved.join(stream.again_in(event, &rows)?);
                }
            }
            Ok(moved)
        })
    }

    /// docs/spec/sync/peers.yaml, Released
    pub(crate) fn down(&mut self, store: &storage::Step<'_>) -> Result<Moved, StorageError> {
        if self.held.is_empty() {
            return Ok(Moved::default());
        }
        let rules: Vec<_> = self
            .held
            .iter()
            .map(|(scope, room)| (scope.clone(), room.stream.rule()))
            .collect();
        self.event(store, |event, streams, _| {
            // docs/spec/sync/peers.yaml, Released, Departed
            let resolve =
                once(|table: &str, id: value::RowId<'_>| Ok(event.resolve(table, id)?.filed()));
            let mut again: BTreeMap<Scope, BTreeSet<(String, String)>> = BTreeMap::new();
            for (table, row) in event.unswitch()? {
                let image = super::stored(store, &table, &row)?;
                let mut claimed = false;
                for (scope, rule) in &rules {
                    if rule(&resolve, &table, &row, image.as_ref())? {
                        claimed = true;
                        again
                            .entry(scope.clone())
                            .or_default()
                            .insert((table.clone(), row.clone()));
                    }
                }
                if !claimed {
                    for (scope, _) in &rules {
                        again
                            .entry(scope.clone())
                            .or_default()
                            .insert((table.clone(), row.clone()));
                    }
                }
            }
            let mut moved = Moved::default();
            for (scope, stream) in streams {
                if let Some(rows) = again.get(scope) {
                    moved.join(stream.again_in(event, rows)?);
                }
            }
            Ok(moved)
        })
    }

    /// docs/spec/storage/durability.md, Marker
    pub(crate) fn drain(
        &mut self,
        store: &storage::Step<'_>,
        endpoint: Reach<'_>,
        outbox: &mut Outbox,
    ) -> Result<Moved, StorageError> {
        self.tell(store, outbox)?;
        if matches!(endpoint, Reach::Open(_)) && std::mem::take(&mut self.redial) {
            for room in self.held.values_mut() {
                room.stream.dial();
            }
        }
        let withdrawn = self.withdraw(store)?;
        self.unshown.join(withdrawn);
        for room in self.held.values_mut() {
            let dials = Self::release(
                store,
                &mut room.stream,
                &self.carried,
                (&mut self.effects, &mut self.fenced),
                &mut self.unsent,
            )?;
            self.dials_owed |= !dials.is_empty();
            for key in dials {
                let dial = self.wanted.entry(key).or_insert(Dial::Asked);
                if let Dial::Unasked(link) = *dial {
                    *dial = Dial::Dialed(link);
                }
            }
        }
        if let Some((sends, fence)) = self.fenced.take() {
            outbox.mark(sends, fence);
        }
        for effect in self.effects.drain(..) {
            if let CoreEffect::Unlink {
                refusal: Some(refusal),
                ..
            } = &effect
            {
                self.refusal = Some(if refusal == "limit" {
                    "limit"
                } else {
                    "identity"
                });
            }
            outbox.effect(&effect);
        }
        if self.dials_owed
            && let Reach::Open(relay) = endpoint
        {
            self.dial(store, relay, outbox)?;
        }
        self.dials_owed = false;
        Ok(std::mem::take(&mut self.unshown))
    }

    /// docs/spec/sync/peers.yaml, Room, Keyrings
    pub(super) fn tell(
        &mut self,
        store: &storage::Step<'_>,
        outbox: &Outbox,
    ) -> Result<(), StorageError> {
        let keeps = outbox.sealer.moves();
        if self.told == Some(keeps) {
            return Ok(());
        }
        let tips = outbox.sealer.tips(store)?;
        for room in self.held.values_mut() {
            self.unshown.join(room.stream.keyrings(&tips)?);
        }
        self.told = Some(keeps);
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Room, Keyrings
    pub(crate) fn keyrings(
        &mut self,
        store: &storage::Step<'_>,
        entropy: &mut seal::Entropy,
        outbox: &mut Outbox,
    ) -> Result<(bool, Moved), StorageError> {
        let mut brought = Vec::new();
        for (audience, room) in &mut self.held {
            let (tips, records) = room.stream.asked();
            self.unanswered.tips.extend(
                tips.into_iter()
                    .map(|(link, tips, reply)| (audience.clone(), link, tips, reply)),
            );
            for (link, mut records) in records {
                let ranges = std::mem::take(&mut records.ranges);
                if !ranges.is_empty() {
                    self.unanswered.ranges.push_back((
                        audience.clone(),
                        link,
                        records.root,
                        ranges,
                    ));
                }
                brought.push(records);
            }
        }
        let keyed = outbox.sealer.linked(store, entropy, brought)?;
        self.tell(store, outbox)?;
        while let Some((audience, link, tips, reply)) = self.unanswered.tips.front() {
            let (records, more) = outbox.sealer.lacks(store, tips)?;
            if let Some(room) = self.held.get_mut(audience) {
                room.stream.keys(*link, records)?;
                if more && !*reply {
                    self.unshown.join(room.stream.tell(*link, true)?);
                }
            }
            self.unanswered.tips.pop_front();
        }
        while let Some((audience, link, root, ranges)) = self.unanswered.ranges.front() {
            let records = outbox.sealer.ranged(store, root, ranges)?;
            if let (Some(records), Some(room)) = (records, self.held.get_mut(audience)) {
                room.stream.keys(*link, vec![records])?;
            }
            self.unanswered.ranges.pop_front();
        }
        Ok((keyed, std::mem::take(&mut self.unshown)))
    }

    /// docs/spec/sync/peers.yaml, Departed; docs/spec/storage/durability.md, Savepoint
    pub(super) fn withdraw(&mut self, store: &storage::Step<'_>) -> Result<Moved, StorageError> {
        if self.held.is_empty() {
            return Ok(Moved::default());
        }
        self.event(store, |event, streams, seed| {
            let Some(seed) = seed else {
                return Ok(Moved::default());
            };
            let mut lost: Vec<[u8; 32]> = Vec::new();
            let mut moved = Moved::default();
            for (_, stream) in streams.iter_mut() {
                let (found, shown) = stream.lost_in(event)?;
                lost.extend(found);
                moved.join(shown);
            }
            for departure in lost {
                for (_, stream) in streams.iter_mut() {
                    moved.join(
                        stream
                            .withdraw_in(event, &departure, &mut |digest| seed.roomed(digest))?
                            .1,
                    );
                }
            }
            Ok(moved)
        })
    }
}

/// docs/spec/sync/peers.yaml, Projected
fn once<'a>(
    resolve: impl Fn(&str, value::RowId<'_>) -> Result<Option<String>, StorageError> + 'a,
) -> impl Fn(&str, value::RowId<'_>) -> Result<Option<String>, StorageError> + 'a {
    let asked = std::cell::RefCell::new(std::collections::BTreeMap::new());
    move |table, id| {
        let key = (table.to_owned(), id.text().to_owned());
        if let Some(hosted) = asked.borrow().get(&key) {
            return Ok(Option::clone(hosted));
        }
        let hosted = resolve(table, id)?;
        asked.borrow_mut().insert(key, hosted.clone());
        Ok(hosted)
    }
}
