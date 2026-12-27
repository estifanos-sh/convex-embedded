//! docs/spec/sync/peers.yaml, Projected, Landed, Switched, Replaced

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use storage::surface::{Changed as _, ChangedRow as _};

use remote::link::room::{Moved, Principal, Resolve, Stream, frames};
use storage::StorageError;
use value::{RowId, Value, Writer};

use super::{Delta, Rooms, Scope};

/// docs/spec/sync/peers.yaml, Landed
type Landed<'a> = (&'a str, &'a str, &'a [remote::link::room::Unit]);

impl Rooms {
    /// docs/spec/sync/peers.yaml, Headed, Superseded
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
        resolve: &Resolve<'_>,
        pushed: (&storage::push::Push, &storage::Writes),
    ) -> Result<BTreeSet<Scope>, StorageError> {
        remote::link::room::concerned(
            pushed,
            &|table, row, value| {
                let value = value.or_else(|| event.deleted(table, row));
                self.claiming(resolve, (table, row), value)
            },
            &|scope: &Scope, table| {
                (self.held.get(scope)).is_some_and(|room| room.stream.merges(table))
            },
            &|table, row| event.moved(table, row),
        )
    }

    /// docs/spec/sync/peers.yaml, Projected, Departed
    fn projected(
        &mut self,
        event: &storage::room::Event<'_, '_>,
        (push, written): (&storage::push::Push, &storage::Writes),
        replica: storage::Replica,
        removed: bool,
    ) -> Result<(Moved, Delta), StorageError> {
        let principal = self.principal(&replica, push.counter);
        let Some(signer) = &self.signer else {
            return Ok((Moved::default(), Delta::default()));
        };
        let (me, seed) = (signer.me(), signer.seed());
        // docs/spec/fields/ids.yaml, Owner
        if replica.key != Some(*me) {
            return Ok((Moved::default(), Delta::default()));
        }
        let resolve = once(|table: &str, id: RowId<'_>| Ok(event.resolve(table, id)?.filed()));
        let mut scopes = self.concerned(event, &resolve, (push, written))?;
        // docs/spec/sync/peers.yaml, Room
        scopes.retain(|scope| self.held.get(scope).is_some_and(|room| room.shared(me)));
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
        let mut pushed = Vec::new();
        let mut ranked = Vec::new();
        let whole = whole(push, removed);
        let (mut moved, landings) = frames(
            event,
            &streams,
            record,
            (&ours, &|table, row| event.moved(table, row)),
            &mut |_, stream, order, named| {
                if order.room.silenced() {
                    return None;
                }
                let writes: BTreeSet<(&str, &str, &str)> = named
                    .iter()
                    .map(|write| {
                        (
                            write.table.as_str(),
                            write.row.as_str(),
                            write.field.as_str(),
                        )
                    })
                    .collect();
                let roomed: Vec<storage::push::HeldRow> = push
                    .held
                    .iter()
                    .filter(|row| {
                        writes.contains(&(
                            row.table.as_str(),
                            row.row_id.as_str(),
                            row.name.as_str(),
                        ))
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
                });
                Some(frame.header.digest)
            },
        )?;
        for (held, room, rank) in &ranked {
            let ranked = event.ranked(held, room, *rank)?;
            moved.rows.extend(ranked.rows().map(|row| {
                let (table, id) = row.name();
                (table.to_owned(), id.to_owned())
            }));
            moved.changed.append(ranked);
        }
        event.framed(&push.mutation_id, pushed)?;
        Ok((moved, Delta(scopes.into_iter().zip(landings).collect())))
    }

    /// docs/spec/sync/peers.yaml, Landed
    pub(crate) fn land(
        &mut self,
        store: &storage::Step<'_>,
        landed: &storage::room::LandedUnits,
    ) -> Result<Moved, StorageError> {
        if self.held.is_empty() {
            return Ok(Moved::default());
        }
        let rows: Vec<(&str, &str, Vec<remote::link::room::Unit>)> = landed
            .iter()
            .map(|(table, row, units)| {
                let units = units
                    .iter()
                    .map(|(unit, landing)| {
                        let cells = landing
                            .cells
                            .iter()
                            .map(|(name, source)| {
                                (name.clone(), source.map(|(reference, _)| reference))
                            })
                            .collect();
                        (unit.clone(), landing.marks.clone(), cells)
                    })
                    .collect();
                (table.as_str(), row.as_str(), units)
            })
            .collect();
        let resolve =
            once(|table: &str, id: RowId<'_>| Ok(store.ids().resolve(table, id)?.filed()));
        let mut lands: BTreeMap<Scope, Vec<Landed<'_>>> = BTreeMap::new();
        for &(table, row, ref units) in &rows {
            let image = stored(store, table, row)?;
            for scope in self.claiming(&resolve, (table, row), image.as_ref())? {
                let landing = (table, row, units.as_slice());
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
                if let Some(rows) = lands.get(scope) {
                    moved.join(stream.land_in(event, rows)?);
                }
            }
            Ok(moved)
        })
    }

    /// docs/spec/sync/peers.yaml, Switched
    pub(crate) fn landed(
        &mut self,
        store: &storage::Step<'_>,
        rows: &[(String, String)],
        release: bool,
    ) -> Result<Moved, StorageError> {
        if self.held.is_empty() {
            return Ok(Moved::default());
        }
        let resolve =
            once(|table: &str, id: RowId<'_>| Ok(store.ids().resolve(table, id)?.filed()));
        let mut lands = Vec::new();
        let mut scopes = BTreeSet::new();
        for (table, row) in rows {
            let roomed = match store.embedded().table(table) {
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
            let released = release
                && match RowId::decode(row) {
                    Some(at) => match store.ids().resolve(table, at)?.hosted() {
                        Some(_) => !applied(store, table, row)?,
                        None => false,
                    },
                    None => false,
                };
            // docs/spec/sync/peers.yaml, Departed
            let image = stored(store, table, row)?;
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
        resolve: &Resolve<'_>,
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
            if (room.stream.rule())(resolve, table, row, image)? {
                claiming.insert(scope);
            }
        }
        Ok(claiming)
    }

    /// docs/spec/sync/peers.yaml, Replaced
    pub(crate) fn down(&mut self, store: &storage::Step<'_>) -> Result<Moved, StorageError> {
        if self.held.is_empty() {
            return Ok(Moved::default());
        }
        let rooms: Vec<String> = self
            .held
            .iter()
            .map(|(scope, _)| remote::link::room::named(&scope.ordered()))
            .collect();
        self.event(store, None, |event, streams, _| {
            // docs/spec/sync/peers.yaml, Replaced, Departed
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
}

/// docs/spec/sync/peers.yaml, Headed, Superseded
fn whole(push: &storage::push::Push, removed: bool) -> bool {
    removed
        || !push.inserts.is_empty()
        || !push.local_schedules.is_empty()
        || push.uploads > 0
        || !push.files.is_empty()
        || !push.held.is_empty()
        || !push.fields.is_empty()
        || push
            .after_images
            .iter()
            .any(|image| matches!(image, storage::push::Image::Deleted { .. }))
}

fn filed(
    store: &storage::Step<'_>,
    table: &str,
    row: &str,
) -> Result<Option<String>, StorageError> {
    RowId::decode(row)
        .map(|id| {
            store
                .ids()
                .resolve(table, id)
                .map(|filing| filing.id().to_owned())
        })
        .transpose()
}

fn applied(store: &storage::Step<'_>, table: &str, row: &str) -> Result<bool, StorageError> {
    let applied = |doc| store.writes().applied(doc).map(Some);
    Ok(crate::handlers::ids::at(store, table, row, applied)? == Some(true))
}

fn stored(
    store: &storage::Step<'_>,
    table: &str,
    row: &str,
) -> Result<Option<Value>, StorageError> {
    filed(store, table, row)?.map_or(Ok(None), |id| {
        crate::handlers::ids::at(store, table, &id, |doc| store.documents().image(doc))
    })
}

/// docs/spec/sync/peers.yaml, Projected
fn once<'a>(
    resolve: impl Fn(&str, RowId<'_>) -> Result<Option<String>, StorageError> + 'a,
) -> impl Fn(&str, RowId<'_>) -> Result<Option<String>, StorageError> + 'a {
    let asked = RefCell::new(BTreeMap::new());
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
