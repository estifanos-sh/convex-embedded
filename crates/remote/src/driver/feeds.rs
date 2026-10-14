//! The feed lane (protocol §3.4, §3.6): one `embedded:pull` subscription per collaborative field
//! a held page discloses, keyed by the `{seq, cap}` it disclosed, whose answers the device's field
//! store applies; the snapshot a field installs when its feed cannot continue the seq the device
//! holds; and the release of a field once no held page discloses it.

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
    pull::{Capability, Disclosed, PullMerge},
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
/// answer handed it, its feed's subscription while it follows it, and how many held pages
/// disclose it.
struct Feed {
    place: Place,
    seq: u64,
    capability: Capability,
    subscriber: Option<SubscriberId>,
    holders: usize,
    /// The oldest seq the field keeps but for pins, as its feed last answered.
    kept: u64,
}

/// A field as a page disclosed it, held by the store.
struct Held {
    reference: String,
    feed: Feed,
}

/// The holder the fields the store held at open stand under until every page it held then has
/// landed again: no page's store subscription is empty.
const RESTORED: &str = "";

/// The feeds a replica follows: a field is held exactly while a held page discloses it (Pages,
/// "Held"), or, past that, while a record of this replica is still pending in it.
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
    /// The fields each page's last landed write discloses, by the page's store subscription.
    pages: BTreeMap<String, BTreeSet<String>>,
    /// The pages the store held at open that have not landed a write since.
    restoring: BTreeSet<String>,
    /// Fields no held page discloses that a record of this replica is still pending in: each
    /// is followed until its records resolve, then released.
    draining: BTreeSet<String>,
    /// The identity partition the feeds were rebuilt in from the store, once they were.
    partition: Option<String>,
    /// The pages to read again: each discloses a field whose feed the deployment refused under
    /// the capability the device holds (its log moved past it), so it discloses a newer one.
    stale: BTreeSet<String>,
    /// The fields whose pin the push lane looks at again: held or released since it last took
    /// them, or whose feed answered a `kept` past the one before.
    pinning: BTreeSet<String>,
    /// The fields whose first pin the deployment refused, with the capability it refused: each is
    /// pinned again once a page discloses it under another.
    redisclosing: BTreeMap<String, Capability>,
    /// The fields whose feed answer, or whose snapshot, waits for the push of a record of this
    /// replica its entries name, or that the snapshot would name, to be answered: whether the
    /// deployment's record under this writer and counter is this store's only the answer tells.
    /// The answer stays unread until then, and the push lane sends meanwhile.
    waiting: BTreeSet<String>,
}

impl Feeds {
    /// Whether a snapshot is being installed: no batch is authored meanwhile, since the snapshot
    /// authors the device's pending records again on what it installs (§2.7).
    pub(crate) fn installing(&self) -> bool {
        self.installing
    }

    /// Whether a field's feed answer or snapshot waits for a record's push to be answered.
    pub(crate) fn waiting(&self) -> bool {
        !self.waiting.is_empty()
    }

    /// Whether the feeds stand rebuilt from what the store holds.
    pub(crate) fn restored(&self) -> bool {
        self.partition.is_some()
    }

    /// The fields whose pin may have moved since the push lane last took them.
    pub(crate) fn pinning(&mut self) -> BTreeSet<String> {
        std::mem::take(&mut self.pinning)
    }

    /// Every field the device holds, for a replica the store took on, which pins none of them.
    pub(crate) fn repin(&mut self) {
        self.pinning.extend(self.held.keys().cloned());
    }

    /// The deployment refused the first pin of each of `refused` under the capability named: each
    /// page that discloses the field is read again, and its pin is looked at once a page discloses
    /// it under another capability, so a refusal costs a page's read, never a pin a turn.
    pub(crate) fn refused(&mut self, refused: BTreeMap<String, Capability>) {
        for (reference, capability) in refused {
            if !self.held.contains_key(&reference) {
                continue;
            }
            self.stale.extend(
                self.pages
                    .iter()
                    .filter(|(_, references)| references.contains(&reference))
                    .map(|(page, _)| page.clone()),
            );
            self.redisclosing.insert(reference, capability);
        }
    }

    /// How many fields' pins wait for the push lane to look at them.
    pub(crate) fn unpinned(&self) -> usize {
        self.pinning.len()
    }

    /// What the device holds of `reference` for its pin: the seq it holds the field at, the
    /// oldest seq the field keeps but for pins, and the capability that shows a page disclosed it.
    /// Nothing once the field left the device, or while it stands at seq 0, where no floor is
    /// below what it keeps: it is pinned once a page or its feed hands it a later seq.
    pub(crate) fn pin(&self, reference: &str) -> Option<(u64, u64, &Capability)> {
        self.held
            .get(reference)
            .filter(|feed| feed.capability.seq > 0)
            .map(|feed| (feed.seq, feed.kept, &feed.capability))
    }

    /// Whether a field waits for its snapshot.
    pub(crate) fn owed(&self) -> bool {
        !self.due.is_empty()
    }

    /// The pages whose fields' feeds were refused since the last call, by store subscription.
    pub(crate) fn stale(&mut self) -> BTreeSet<String> {
        std::mem::take(&mut self.stale)
    }

    /// Rebuilds the feeds, once per partition, from what the store holds: every field it keeps
    /// under a page's capability is followed again, held until every page the store held at open
    /// has landed again and so disclosed what it still does.
    pub(crate) fn restore(&mut self, session: &mut Session) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        if self.partition.is_some() {
            return Ok(tick);
        }
        let (partition, pages, disclosed) = session.store.read(|store| {
            let pages = store
                .remote()
                .held()
                .list()?
                .into_iter()
                .map(|page| page.subscription)
                .collect::<BTreeSet<_>>();
            Ok((store.identity().key(), pages, store.fields().list()?))
        })?;
        self.partition = Some(partition);
        self.restoring = pages;
        let mut restored = BTreeSet::new();
        for field in disclosed {
            let reference = String::from_utf8_lossy(&field.name).into_owned();
            let feed = Feed {
                place: Place {
                    table: field.table,
                    row: field.row,
                    field: field.field,
                    reference: reference.clone(),
                    kind: field.kind,
                },
                seq: field.seq,
                capability: Capability {
                    seq: field.due,
                    cap: value::Hex::encode(&field.cap),
                },
                subscriber: None,
                holders: 0,
                kept: 0,
            };
            if !self.held.contains_key(&reference) {
                self.pinning.insert(reference.clone());
            }
            self.held.entry(reference.clone()).or_insert(feed);
            restored.insert(reference);
        }
        self.adopt(session, &mut tick, RESTORED, restored)?;
        if self.restoring.is_empty() {
            self.adopt(session, &mut tick, RESTORED, BTreeSet::new())?;
        }
        Ok(tick)
    }

    /// The session's identity negotiation moved the store to `partition`: the feeds of the one it
    /// left end, and are rebuilt from the store in the new one.
    pub(crate) fn moved(&mut self, session: &mut Session, partition: &str) {
        if self
            .partition
            .as_deref()
            .is_none_or(|held| held == partition)
        {
            return;
        }
        for feed in std::mem::take(&mut self.held).into_values() {
            if let Some(subscriber) = feed.subscriber {
                session.base.unsubscribe(subscriber);
            }
        }
        *self = Self {
            seen: self.seen,
            ..Self::default()
        };
    }

    /// A page write under the store subscription `page` landed: the fields it discloses are each
    /// held in the store at the seq and under the capability the page disclosed, and followed
    /// from the seq the store holds it at, and the ones its last landed write disclosed that it
    /// no longer does lose it as a holder. A field the device holds nothing of while the page
    /// discloses a later seq installs a snapshot of the head rather than read the whole log, a
    /// plain text's; any other kind reads its feed. A field at seq 0 is held empty and followed
    /// only while it drains, since its start runs the page again; an unsealed one is held as a
    /// field of a row the device inserts is, until a page discloses it under a capability.
    pub(crate) fn disclose(
        &mut self,
        session: &mut Session,
        page: &str,
        merges: Vec<PullMerge>,
    ) -> RemoteResult<RemoteTick> {
        let mut tick = self.restore(session)?;
        let disclosed = merges
            .into_iter()
            .filter_map(|merge| match merge.disclosed.clone() {
                Disclosed::Lazy => None,
                Disclosed::Unsealed => Some((merge, None)),
                Disclosed::Sealed(capability) => Some((merge, Some(capability))),
            })
            .collect::<Vec<_>>();
        let held = if disclosed.is_empty() {
            Vec::new()
        } else {
            session.store.write(move |store| {
                let mut held = Vec::new();
                for (merge, capability) in disclosed {
                    let place = Place {
                        row: local_id_of(store, &merge.table, &merge.id)?,
                        kind: store.fields().kind(&merge.table, &merge.field)?,
                        table: merge.table,
                        field: merge.field,
                        reference: merge.reference,
                    };
                    let Some(capability) = capability else {
                        store.fields().hold(&place.field(), 0, None)?;
                        continue;
                    };
                    let seq =
                        store
                            .fields()
                            .hold(&place.field(), capability.seq, capability.bytes())?;
                    held.push(Held {
                        reference: place.reference.clone(),
                        feed: Feed {
                            place,
                            seq,
                            capability,
                            subscriber: None,
                            holders: 0,
                            kept: 0,
                        },
                    });
                }
                Ok(held)
            })?
        };
        let mut references = BTreeSet::new();
        for Held { reference, feed } in held {
            references.insert(reference.clone());
            if let Some(known) = self.held.get_mut(&reference) {
                if known.capability.seq == 0 && feed.capability.seq > 0 {
                    self.pinning.insert(reference.clone());
                }
                if feed.capability.seq >= known.capability.seq {
                    known.capability = feed.capability;
                }
                if self
                    .redisclosing
                    .get(&reference)
                    .is_some_and(|refused| *refused != known.capability)
                {
                    self.redisclosing.remove(&reference);
                    self.pinning.insert(reference.clone());
                }
            } else {
                self.pinning.insert(reference.clone());
                self.held.insert(reference, feed);
            }
        }
        self.adopt(session, &mut tick, page, references)?;
        if self.restoring.remove(page) && self.restoring.is_empty() {
            self.adopt(session, &mut tick, RESTORED, BTreeSet::new())?;
        }
        Ok(tick)
    }

    /// `page` now discloses `references`: each it newly discloses gains it as a holder, each it
    /// no longer does loses it, and a field no page holds any more is released. Every field it
    /// discloses that is not followed is followed again: a refused read waits for this.
    fn adopt(
        &mut self,
        session: &mut Session,
        tick: &mut RemoteTick,
        page: &str,
        references: BTreeSet<String>,
    ) -> RemoteResult<()> {
        let before = self.pages.remove(page).unwrap_or_default();
        for reference in &references {
            let Some(feed) = self.held.get_mut(reference) else {
                continue;
            };
            if !before.contains(reference) {
                feed.holders += 1;
                self.draining.remove(reference);
            }
            // A field at seq 0 has nothing to follow: its start runs every page holding its row
            // again, which discloses the seq it reached.
            if feed.subscriber.is_some() || self.due.contains(reference) || feed.capability.seq == 0
            {
                continue;
            }
            if feed.seq == 0 && feed.capability.seq > 0 && matches!(feed.place.kind, Kind::Text) {
                self.due.insert(reference.clone());
            } else {
                self.subscribe(session, reference)?;
            }
        }
        for reference in before.difference(&references) {
            let Some(feed) = self.held.get_mut(reference) else {
                continue;
            };
            feed.holders = feed.holders.saturating_sub(1);
            if feed.holders == 0 {
                self.release(session, tick, reference)?;
            }
        }
        if !references.is_empty() {
            self.pages.insert(page.to_owned(), references);
        }
        Ok(())
    }

    /// A field no held page discloses leaves the device with its feed (the Held law), unless a
    /// record of this replica is still pending in it: that one is followed until its records
    /// resolve, so a merged record's entries still come back.
    fn release(
        &mut self,
        session: &mut Session,
        tick: &mut RemoteTick,
        reference: &str,
    ) -> RemoteResult<()> {
        let Some(feed) = self.held.get(reference) else {
            return Ok(());
        };
        let place = feed.place.clone();
        let released = session
            .store
            .write(move |store| Ok(store.fields().release(&place.field())?))?;
        if !released {
            self.draining.insert(reference.to_owned());
            if feed.subscriber.is_none() && !self.due.contains(reference) {
                self.subscribe(session, reference)?;
            }
            return Ok(());
        }
        self.unsubscribe(session, reference);
        self.due.remove(reference);
        self.draining.remove(reference);
        self.redisclosing.remove(reference);
        self.waiting.remove(reference);
        if let Some(feed) = self.held.remove(reference) {
            self.pinning.insert(reference.to_owned());
            tick.row(feed.place.changed());
        }
        Ok(())
    }

    /// Releases each field held only for its pending records whose records have resolved: after
    /// a push settled records, or a feed or snapshot resolved some of `reference`'s.
    pub(crate) fn drain(
        &mut self,
        session: &mut Session,
        reference: Option<&str>,
    ) -> RemoteResult<RemoteTick> {
        let mut tick = RemoteTick::default();
        let draining = match reference {
            Some(reference) if self.draining.contains(reference) => vec![reference.to_owned()],
            Some(_) => Vec::new(),
            None => self.draining.iter().cloned().collect(),
        };
        for reference in draining {
            self.release(session, &mut tick, &reference)?;
        }
        Ok(tick)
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
        let mut changed = results
            .since(self.seen)
            .filter_map(|query| self.queries.get(&query).cloned())
            .collect::<Vec<_>>();
        self.seen = results.latest();
        for reference in std::mem::take(&mut self.waiting) {
            if !changed.contains(&reference) && !self.due.contains(&reference) {
                changed.push(reference);
            }
        }
        for reference in changed {
            let Some(subscriber) = self.held.get(&reference).and_then(|feed| feed.subscriber)
            else {
                continue;
            };
            let Some(result) = session.base.latest_results().get(&subscriber).cloned() else {
                continue;
            };
            match result {
                FunctionResult::Value(value) => {
                    self.answer(session, &mut tick, &reference, FeedPage::decode(value)?)?;
                    if !self.waiting.contains(&reference) {
                        session.base.settle(subscriber);
                    }
                }
                refused => {
                    session.base.settle(subscriber);
                    tick.diagnostic(function_result_error(WIRE_ENDPOINT_PULL, &refused).describe());
                    self.unsubscribe(session, &reference);
                    self.stale.extend(
                        self.pages
                            .iter()
                            .filter(|(_, references)| references.contains(&reference))
                            .map(|(page, _)| page.clone()),
                    );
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
            if feed.capability.seq == 0 {
                self.pinning.insert(reference.to_owned());
            }
            feed.capability = page.capability;
        }
        if page.kept > feed.kept {
            feed.kept = page.kept;
            self.pinning.insert(reference.to_owned());
        }
        if page.seq <= feed.seq {
            return Ok(());
        }
        let place = feed.place.clone();
        let FeedPage { entries, heads, .. } = page;
        let applied = session
            .store
            .write(move |store| Ok(store.fields().answer(&place.field(), &entries, &heads)?))?;
        match applied {
            Fed::Applied { seq, own } => {
                if seq > feed.seq {
                    feed.seq = seq;
                    tick.row(feed.place.changed());
                    self.subscribe(session, reference)?;
                }
                if !own.is_empty() {
                    tick.merge(self.drain(session, Some(reference))?);
                }
            }
            Fed::Wait(_) => {
                self.waiting.insert(reference.to_owned());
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
        let mut deferred = BTreeSet::new();
        while let Some(reference) = self
            .due
            .iter()
            .find(|reference| !deferred.contains(*reference))
            .cloned()
        {
            if self.unanswered(session, &reference)? {
                self.waiting.insert(reference.clone());
                deferred.insert(reference);
                continue;
            }
            self.waiting.remove(&reference);
            self.installing = true;
            let installed = self.install_one(session, pushes, &reference).await;
            self.installing = false;
            match installed {
                Ok(installed) => {
                    tick.merge(installed);
                    self.due.remove(&reference);
                    self.subscribe(session, &reference)?;
                    tick.merge(self.drain(session, Some(&reference))?);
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

    /// Whether a record of this replica pending in `reference` is one its push has not answered:
    /// a snapshot answers which of the records it names the deployment placed under this writer,
    /// which may be another store's under the same counter until the push answers this one.
    fn unanswered(&self, session: &Session, reference: &str) -> RemoteResult<bool> {
        let Some(feed) = self.held.get(reference) else {
            return Ok(false);
        };
        let place = feed.place.clone();
        session.store.read(move |store| {
            let fields = store.fields();
            let pending = fields.pending(&place.field())?;
            if pending.is_empty() {
                return Ok(false);
            }
            Ok(fields
                .records()?
                .iter()
                .any(|authored| !authored.answered && pending.contains(&authored.record.counter)))
        })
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
        let pending = session.store.read(move |store| {
            let fields = store.fields();
            let base = fields.replica()?.base;
            Ok(fields
                .pending(&held.field())?
                .into_iter()
                .map(|counter| counter.saturating_sub(base))
                .collect::<Vec<_>>())
        })?;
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
