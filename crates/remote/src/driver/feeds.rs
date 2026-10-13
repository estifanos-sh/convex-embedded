//! The feed lane (protocol §3.4, §3.6): one `embedded:pull` subscription per collaborative field
//! a page discloses, keyed by the `{seq, cap}` it disclosed, whose answers the device's field
//! store applies; and the snapshot a field installs when its feed cannot continue the seq the
//! device holds.

use std::collections::{BTreeMap, BTreeSet};

use sequence::Kind;
use storage::{Fed, Field, FieldAt, WIRE_ENDPOINT_PULL, WIRE_ENDPOINT_PUSH};

use super::{
    dispatch::{local_id_of, PushLane},
    session::{function_result_error, Session},
};
use crate::{
    feed::FeedPage,
    protocol,
    pull::{Capability, PullMerge},
    snapshot::{Opened, Snapshot, SnapshotPage},
    sync::{FunctionResult, QueryId, SubscriberId},
    ChangedRow, RemoteError, RemoteResult, RemoteTick,
};

/// A field as the store's jobs address it: where the store files it, its `fieldRef` and its
/// kind, owned so a job can carry it.
#[derive(Clone)]
struct Place {
    table: String,
    row: String,
    field: String,
    reference: String,
    kind: Kind,
}

impl Place {
    fn field(&self) -> Field<'_> {
        Field::new(
            FieldAt::new(&self.table, &self.row, &self.field),
            self.reference.as_bytes(),
            &self.kind,
        )
    }

    fn changed(&self) -> ChangedRow {
        ChangedRow {
            table: self.table.clone(),
            id: self.row.clone(),
            fields: vec![self.field.clone()],
        }
    }
}

/// One field the device holds: where, the seq it holds, the newest capability a disclosure or
/// answer handed it, and its feed's subscription while it follows it.
struct Feed {
    place: Place,
    seq: u64,
    capability: Capability,
    subscriber: Option<SubscriberId>,
}

/// A field as a page disclosed it, held by the store.
struct Held {
    reference: String,
    feed: Feed,
}

#[derive(Default)]
pub(crate) struct Feeds {
    /// Every field the device holds, by `fieldRef`.
    held: BTreeMap<String, Feed>,
    queries: BTreeMap<QueryId, String>,
    /// The newest result stamp the lane has looked through.
    seen: u64,
    /// The fields whose feed cannot continue the seq the device holds: each installs a snapshot.
    due: BTreeSet<String>,
    installing: bool,
}

impl Feeds {
    /// Whether a snapshot is being installed: no batch is authored meanwhile, since the snapshot
    /// authors the device's pending records again on what it installs (§2.7).
    pub(crate) fn installing(&self) -> bool {
        self.installing
    }

    /// Whether a field waits for its snapshot.
    pub(crate) fn owed(&self) -> bool {
        !self.due.is_empty()
    }

    /// The fields a page that landed discloses: each held in the store at the seq and under the
    /// capability the page disclosed, and followed from the seq the store holds it at. A field
    /// the device holds nothing of while the page discloses a later seq installs a snapshot of
    /// the head rather than read the whole log, a plain text's; any other kind reads its feed.
    pub(crate) fn disclose(
        &mut self,
        session: &mut Session,
        merges: Vec<PullMerge>,
    ) -> RemoteResult<()> {
        let disclosed = merges
            .into_iter()
            .filter_map(|merge| {
                let capability = merge.disclosed.clone()?;
                Some((merge, capability))
            })
            .collect::<Vec<_>>();
        if disclosed.is_empty() {
            return Ok(());
        }
        let held = session.store.write(move |store| {
            disclosed
                .into_iter()
                .map(|(merge, capability)| {
                    let place = Place {
                        row: local_id_of(store, &merge.table, &merge.id)?,
                        kind: store.fields().kind(&merge.table, &merge.field)?,
                        table: merge.table,
                        field: merge.field,
                        reference: merge.reference,
                    };
                    let seq =
                        store
                            .fields()
                            .hold(&place.field(), capability.seq, capability.bytes())?;
                    Ok(Held {
                        reference: place.reference.clone(),
                        feed: Feed {
                            place,
                            seq,
                            capability,
                            subscriber: None,
                        },
                    })
                })
                .collect::<RemoteResult<Vec<_>>>()
        })?;
        for Held { reference, feed } in held {
            if let Some(known) = self.held.get_mut(&reference) {
                if feed.capability.seq > known.capability.seq {
                    known.capability = feed.capability;
                }
                if known.subscriber.is_none() && !self.due.contains(&reference) {
                    self.subscribe(session, &reference)?;
                }
                continue;
            }
            let install =
                feed.seq == 0 && feed.capability.seq > 0 && matches!(feed.place.kind, Kind::Text);
            self.held.insert(reference.clone(), feed);
            if install {
                self.due.insert(reference);
            } else {
                self.subscribe(session, &reference)?;
            }
        }
        Ok(())
    }

    /// Follow `reference`'s feed from the seq the device holds, under its newest capability.
    fn subscribe(&mut self, session: &mut Session, reference: &str) -> RemoteResult<()> {
        let Some(feed) = self.held.get_mut(reference) else {
            return Ok(());
        };
        if let Some(old) = feed.subscriber.take() {
            self.queries.remove(&old.query());
            session.base.unsubscribe(old);
        }
        let args = FeedPage::args(
            &session.config.runtime,
            reference,
            feed.seq,
            &feed.capability,
        );
        let subscriber = session
            .base
            .subscribe(protocol::pull_function()?.into_udf_path(), args);
        self.queries
            .insert(subscriber.query(), reference.to_owned());
        feed.subscriber = Some(subscriber);
        Ok(())
    }

    fn unsubscribe(&mut self, session: &mut Session, reference: &str) {
        if let Some(old) = self
            .held
            .get_mut(reference)
            .and_then(|feed| feed.subscriber.take())
        {
            self.queries.remove(&old.query());
            session.base.unsubscribe(old);
        }
    }

    /// Apply each feed answer that arrived since the lane last looked: the entries past the seq
    /// the device holds, then the feed again from the seq they reach. A page that does not
    /// continue what the device holds installs a snapshot. A refused read (a capability the log
    /// has outgrown) is reported, and the feed waits for the page that discloses the field again.
    pub(crate) fn take_up(&mut self, session: &mut Session) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        let results = session.base.latest_results();
        let changed = results
            .since(self.seen)
            .filter_map(|query| self.queries.get(&query).cloned())
            .collect::<Vec<_>>();
        self.seen = results.latest();
        for reference in changed {
            let Some(subscriber) = self.held.get(&reference).and_then(|feed| feed.subscriber)
            else {
                continue;
            };
            let Some(result) = session.base.latest_results().get(&subscriber).cloned() else {
                continue;
            };
            session.base.settle(subscriber);
            match result {
                FunctionResult::Value(value) => {
                    self.answer(session, &mut tick, &reference, FeedPage::decode(value)?)?;
                }
                refused => {
                    tick.diagnostic(function_result_error(WIRE_ENDPOINT_PULL, &refused).describe());
                    self.unsubscribe(session, &reference);
                }
            }
        }
        Ok(tick)
    }

    fn answer(
        &mut self,
        session: &mut Session,
        tick: &mut RemoteTick,
        reference: &str,
        page: FeedPage,
    ) -> RemoteResult<()> {
        let Some(feed) = self.held.get_mut(reference) else {
            return Ok(());
        };
        if page.capability.seq > feed.capability.seq {
            feed.capability = page.capability;
        }
        if page.seq <= feed.seq {
            return Ok(());
        }
        let place = feed.place.clone();
        let entries = page.entries;
        let applied = session
            .store
            .write(move |store| Ok(store.fields().answer(&place.field(), &entries)?))?;
        match applied {
            Fed::Applied { seq, .. } => {
                if seq > feed.seq {
                    feed.seq = seq;
                    tick.row(feed.place.changed());
                    self.subscribe(session, reference)?;
                }
            }
            Fed::Gap { .. } => {
                self.unsubscribe(session, reference);
                self.due.insert(reference.to_owned());
            }
            Fed::Mismatch(what) => {
                tick.diagnostic(format!(
                    "field {reference}: {what}; installing its snapshot"
                ));
                self.unsubscribe(session, reference);
                self.due.insert(reference.to_owned());
            }
        }
        Ok(())
    }

    /// Install each field that waits for its snapshot, one at a time. No batch is authored while
    /// one installs, and the next waits until the feeds reach the deployment's state at its
    /// close.
    pub(crate) async fn install(
        &mut self,
        session: &mut Session,
        pushes: &mut PushLane,
    ) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        while let Some(reference) = self.due.first().cloned() {
            self.installing = true;
            let installed = self.install_one(session, pushes, &reference).await;
            self.installing = false;
            match installed {
                Ok(installed) => {
                    tick.merge(installed);
                    self.due.remove(&reference);
                    self.subscribe(session, &reference)?;
                }
                Err(error) if error.is_transient() => return Ok(tick),
                Err(error) => {
                    session.carry_tick(tick);
                    return Err(error);
                }
            }
        }
        Ok(tick)
    }

    /// One snapshot (§3.4): `open` names the device's pending records in the field, each answer
    /// page is staged in a transaction of its own, the last checks the root and installs it, and
    /// `close` releases the hold. Every request goes on the session the replica's pushes go on,
    /// in order, so `open` answers each pending record whose push went before it exactly (f.39).
    async fn install_one(
        &mut self,
        session: &mut Session,
        pushes: &mut PushLane,
        reference: &str,
    ) -> RemoteResult<RemoteTick> {
        self.unsubscribe(session, reference);
        let Some(feed) = self.held.get(reference) else {
            return Ok(RemoteTick::default());
        };
        let place = feed.place.clone();
        let capability = feed.capability.clone();
        let held = place.clone();
        let pending = session
            .store
            .read(move |store| Ok(store.fields().pending(&held.field())?))?;
        let replica = session.replica()?;
        let runtime = session.config.runtime.clone();
        let deployment = session.config.deployment_url.origin().to_owned();
        let snapshot = Snapshot {
            runtime: &runtime,
            field: reference,
        };
        let (opened, mut tick, _) = session
            .mutation_at(
                pushes,
                protocol::push_function()?,
                snapshot.open(&deployment, &replica, &pending, &capability),
            )
            .await?;
        let FunctionResult::Value(opened) = opened else {
            return Err(function_result_error(WIRE_ENDPOINT_PUSH, &opened));
        };
        let opened = Opened::decode(opened)?;
        let installed = Self::stage(session, pushes, &mut tick, &snapshot, &opened, &place).await?;
        let (closed, closing, at_close) = session
            .mutation_at(
                pushes,
                protocol::push_function()?,
                snapshot.close(&opened.hold, &opened.capability.cap),
            )
            .await?;
        tick.merge(closing);
        if !matches!(closed, FunctionResult::Value(_)) {
            return Err(function_result_error(WIRE_ENDPOINT_PUSH, &closed));
        }
        pushes.wait_for(at_close);
        if let Err(what) = installed {
            tick.diagnostic(format!(
                "field {reference}: its snapshot's root did not check: {what}"
            ));
        }
        let seq = session
            .store
            .read(move |store| Ok(store.fields().seq(&place.field())?))?;
        if let Some(feed) = self.held.get_mut(reference) {
            feed.seq = seq;
            if opened.capability.seq > feed.capability.seq {
                feed.capability = opened.capability;
            }
            tick.row(feed.place.changed());
        }
        Ok(tick)
    }

    /// Reads the snapshot `opened` holds a page at a time, each staged in a transaction of its
    /// own; the last checks the root and installs it, answering the records it holds, or what did
    /// not check.
    async fn stage(
        session: &mut Session,
        pushes: &mut PushLane,
        tick: &mut RemoteTick,
        snapshot: &Snapshot<'_>,
        opened: &Opened,
        place: &Place,
    ) -> RemoteResult<Result<Option<Vec<u64>>, String>> {
        let mut after = 0;
        loop {
            let (page, read) = session
                .query(
                    pushes,
                    protocol::pull_function()?,
                    snapshot.read(&opened.hold, after, &opened.capability.cap),
                )
                .await?;
            tick.merge(read);
            let FunctionResult::Value(page) = page else {
                return Err(function_result_error(WIRE_ENDPOINT_PULL, &page));
            };
            let SnapshotPage { pages, next, done } = SnapshotPage::decode(page)?;
            if !done && next <= after {
                return Err(RemoteError::protocol(
                    "a snapshot page that does not move on",
                ));
            }
            after = next;
            let place = place.clone();
            let (seq, root) = (opened.seq, opened.root);
            let held = if done {
                opened.held.clone()
            } else {
                Vec::new()
            };
            let answer = opened.hold.as_bytes().to_vec();
            let staged = session.store.write(move |store| {
                Ok(store.fields().stage(
                    &place.field(),
                    &answer,
                    seq,
                    &pages,
                    done.then_some(root),
                    &held,
                )?)
            })?;
            if done {
                return Ok(staged);
            }
        }
    }
}
