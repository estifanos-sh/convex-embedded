//! docs/spec/sync/peers.yaml, Projected, Room, Keyrings

use super::{
    BTreeMap, BTreeSet, CoreEffect, Delta, Dial, Moved, Outbox, Principal, Reach, Rooms, Scope,
    Seat, StorageError, Stream, Value, Writer, filed, frames, units,
};

/// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/sync/peers.yaml, Released
#[cfg(feature = "counters")]
pub static LANDED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/sync/peers.yaml, Room
#[cfg(feature = "counters")]
pub static VISITED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// docs/spec/sync/peers.yaml, Ranked
type Landed<'a> = (&'a str, &'a str, &'a [remote::link::room::Unit]);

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

    /// docs/spec/sync/peers.yaml, Projected, Departed
    fn concerned(
        &self,
        event: &storage::room::Event<'_, '_>,
        resolve: &remote::link::room::Resolve<'_>,
        pushed: (&storage::push::Push, &storage::Writes),
    ) -> Result<BTreeSet<Scope>, StorageError> {
        remote::link::room::concerned(
            pushed,
            &|table, row, value| {
                let value = value.or_else(|| event.deleted(table, row));
                self.claiming(resolve, (table, row), value)
            },
            &|scope, table| (self.held.get(scope)).is_some_and(|room| room.stream.merges(table)),
            &|table, row| event.moved(table, row),
        )
    }

    /// docs/spec/sync/peers.yaml, Projected
    pub(super) fn projected(
        &mut self,
        event: &storage::room::Event<'_, '_>,
        (push, written): (&storage::push::Push, &storage::Writes),
        replica: storage::Replica,
        removed: bool,
    ) -> Result<(Moved, Delta), StorageError> {
        let principal = self.principal(&replica, push.counter);
        let Some(Seat { seed, me }) = &self.seat else {
            return Ok((Moved::default(), Delta::default()));
        };
        // docs/spec/fields/ids.yaml, Owner
        if replica.key != Some(*me) {
            return Ok((Moved::default(), Delta::default()));
        }
        let mut pushed = Vec::new();
        let resolve =
            once(|table: &str, id: value::RowId<'_>| Ok(event.resolve(table, id)?.filed()));
        let scopes = self.concerned(event, &resolve, (push, written))?;
        let streams: Vec<&Stream> = scopes
            .iter()
            .filter_map(|scope| Some(&self.held.get(scope)?.stream))
            .collect();
        let rules: Vec<_> = streams.iter().map(|stream| stream.rule()).collect();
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
        Ok((moved, Delta(scopes.into_iter().zip(landings).collect())))
    }

    /// docs/spec/sync/peers.yaml, Ranked
    pub(crate) fn land(
        &mut self,
        store: &storage::Step<'_>,
        rows: &[(String, String, Vec<u8>)],
    ) -> Result<Moved, StorageError> {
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
        if self.held.is_empty() {
            return Ok(Moved::default());
        }
        let resolve =
            once(|table: &str, id: value::RowId<'_>| Ok(store.id().resolve(table, id)?.filed()));
        let mut lands: BTreeMap<Scope, Vec<Landed<'_>>> = BTreeMap::new();
        for (table, row, units) in &rows {
            let image = super::stored(store, table, row)?;
            for scope in self.claiming(&resolve, (table, row), image.as_ref())? {
                let landing = (table.as_str(), row.as_str(), units.as_slice());
                lands.entry(scope).or_default().push(landing);
            }
        }
        if lands.is_empty() {
            return Ok(Moved::default());
        }
        let scopes = lands.keys().cloned().collect();
        self.event(store, Some(&scopes), |event, streams, _| {
            let mut moved = Moved::default();
            for (scope, stream) in streams {
                #[cfg(feature = "counters")]
                VISITED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if let Some(rows) = lands.get(scope) {
                    moved.join(stream.land_in(event, rows)?);
                }
            }
            Ok(moved)
        })
    }

    /// docs/spec/sync/peers.yaml, Released
    pub(crate) fn landed(
        &mut self,
        store: &storage::Step<'_>,
        rows: &[(String, String)],
    ) -> Result<Moved, StorageError> {
        if self.held.is_empty() {
            return Ok(Moved::default());
        }
        let resolve =
            once(|table: &str, id: value::RowId<'_>| Ok(store.id().resolve(table, id)?.filed()));
        let mut lands = Vec::new();
        let mut scopes = BTreeSet::new();
        for (table, row) in rows {
            let roomed = match store.table(table) {
                Ok(def) => def.placement == storage::TablePlacement::Replicated,
                Err(StorageError::InvalidIdent(_)) => false,
                Err(error) => return Err(error),
            };
            if !roomed || !store.rooms().stands(table, row)? {
                continue;
            }
            let Some(id) = filed(store, table, row)? else {
                continue;
            };
            // docs/spec/sync/pages.yaml, Applied
            let released = match value::RowId::decode(row) {
                Some(at) => match store.id().resolve(table, at)?.hosted() {
                    Some(hosted) => store.remote().settled().at(table, &hosted)?.is_none(),
                    None => false,
                },
                None => false,
            };
            // docs/spec/sync/peers.yaml, Departed
            let image = super::stored(store, table, row)?;
            let rowing = store.rooms().rowing(table, &id)?;
            let mut claiming = self.claiming(&resolve, (table, row), image.as_ref())?;
            let linked = rowing.iter().filter_map(|name| self.held.named(name));
            claiming.extend(
                linked
                    .map(|(scope, _)| scope.clone())
                    .filter(|scope| matches!(scope, Scope::Audience { .. })),
            );
            let mut rooms: BTreeSet<String> = claiming
                .iter()
                .map(|scope| remote::link::room::named(&scope.ordered()))
                .collect();
            rooms.extend(rowing);
            if rooms.is_empty() {
                continue;
            }
            scopes.extend(claiming.iter().cloned());
            lands.push((
                table,
                row,
                id,
                released,
                claiming,
                rooms.into_iter().collect::<Vec<_>>(),
            ));
        }
        if lands.is_empty() {
            return Ok(Moved::default());
        }
        self.event(store, Some(&scopes), |event, streams, _| {
            let mut moved = Moved::default();
            for (table, row, id, released, claiming, rooms) in &lands {
                let rows = BTreeSet::from([
                    ((*table).clone(), (*row).clone()),
                    ((*table).clone(), id.clone()),
                ]);
                let at: Vec<usize> = claiming
                    .iter()
                    .filter_map(|scope| streams.binary_search_by(|(each, _)| each.cmp(scope)).ok())
                    .collect();
                let mut holds = false;
                for &at in &at {
                    let Some((_, stream)) = streams.get_mut(at) else {
                        continue;
                    };
                    #[cfg(feature = "counters")]
                    LANDED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if *released {
                        for (table, row) in &rows {
                            moved.join(stream.released_in(event, table, row)?);
                        }
                    }
                    let (held, shown) = stream.holds_in(event, table, row)?;
                    holds |= held;
                    moved.join(shown);
                }
                if event.landed(table, id, (holds, rooms))? {
                    for &at in &at {
                        if let Some((_, stream)) = streams.get_mut(at) {
                            moved.join(stream.again_in(event, &rows)?);
                        }
                    }
                }
            }
            Ok(moved)
        })
    }

    /// docs/spec/sync/peers.yaml, Scope, Projected; docs/spec/principles.yaml, Cost
    fn claiming(
        &self,
        resolve: &remote::link::room::Resolve<'_>,
        (table, row): (&str, &str),
        image: Option<&Value>,
    ) -> Result<BTreeSet<Scope>, StorageError> {
        let named = match (image, self.audiences.get(table)) {
            (Some(Value::Object(object)), Some(named)) => match object.get(&named.field) {
                Some(Value::String(id)) => Some((named.table.as_str(), id.as_str())),
                _ => None,
            },
            _ => None,
        };
        let mut scopes: BTreeSet<Scope> = self
            .held
            .accounts()
            .map(|(scope, _)| scope.clone())
            .collect();
        for (owner, id) in std::iter::once((table, row)).chain(named) {
            let hosted = crate::sealer::hosted_in(resolve, owner, id)?;
            scopes.extend(hosted.map(|hosted| Scope::Audience {
                audience: (owner.to_owned(), hosted),
            }));
        }
        let mut claiming = BTreeSet::new();
        for scope in scopes {
            let Some(room) = self.held.get(&scope) else {
                continue;
            };
            #[cfg(feature = "counters")]
            LANDED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if (room.stream.rule())(resolve, table, row, image)? {
                claiming.insert(scope);
            }
        }
        Ok(claiming)
    }

    /// docs/spec/sync/peers.yaml, Released
    pub(crate) fn down(&mut self, store: &storage::Step<'_>) -> Result<Moved, StorageError> {
        if self.held.is_empty() {
            return Ok(Moved::default());
        }
        let rooms: Vec<String> = self
            .held
            .keys()
            .map(|scope| remote::link::room::named(&scope.ordered()))
            .collect();
        self.event(store, None, |event, streams, _| {
            // docs/spec/sync/peers.yaml, Released, Departed
            let mut unswitched = event.unswitch(&rooms)?;
            let mut moved = Moved::default();
            for (scope, stream) in streams.iter_mut() {
                let own = unswitched
                    .rooms
                    .remove(&remote::link::room::named(&scope.ordered()))
                    .unwrap_or_default();
                let rows: BTreeSet<(String, String)> = own.into_iter().collect();
                if !rows.is_empty() {
                    moved.join(stream.again_in(event, &rows)?);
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
            for room in self.held.lend_all().map(|(_, room)| room) {
                room.stream.dial();
            }
        }
        for scope in self.held.due() {
            let Some(room) = self.held.visit(&scope) else {
                continue;
            };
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
            self.held.settle(&scope);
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
        let seen = outbox.sealer.seen();
        let since = self
            .told
            .as_ref()
            .filter(|told| seen.is_some_and(|seen| seen.load == told.load));
        match (&since, &seen) {
            (Some(told), Some(seen)) if told.keeps != seen.keeps => {
                self.untold.extend(outbox.sealer.kept(since));
            }
            (None, seen) if seen.is_some() || self.told.is_some() => {
                self.untold.extend(self.held.values().map(|room| room.root));
            }
            (Some(_) | None, _) => {}
        }
        self.told = seen;
        while let Some(root) = self.untold.first().copied() {
            if let Some(room) = self
                .places
                .ring(&root)
                .and_then(|scope| self.held.lend(scope))
            {
                let tip = outbox.sealer.tip(store, &root)?;
                self.unshown.join(room.stream.keyrings(tip.as_slice())?);
            }
            self.untold.remove(&root);
        }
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
        for audience in self.held.due() {
            let Some(room) = self.held.visit(&audience) else {
                continue;
            };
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
            if let Some(room) = self.held.lend(audience) {
                room.stream.keys(*link, records)?;
                if more && !*reply {
                    self.unshown.join(room.stream.tell(*link, true)?);
                }
            }
            self.unanswered.tips.pop_front();
        }
        while let Some((audience, link, root, ranges)) = self.unanswered.ranges.front() {
            let records = outbox.sealer.ranged(store, root, ranges)?;
            if let (Some(records), Some(room)) = (records, self.held.lend(audience)) {
                room.stream.keys(*link, vec![records])?;
            }
            self.unanswered.ranges.pop_front();
        }
        Ok((keyed, std::mem::take(&mut self.unshown)))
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
