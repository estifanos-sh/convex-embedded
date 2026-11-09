//! The feed lane (docs/spec/fields/log.yaml, Feed): one `embedded:pull` feed read per field the
//! device follows, its answers filed in the store's field log. A field with a capability reads the
//! rows past its cursor up to the capability's bound; a field whose capability holds no row of a
//! row that holds a value asks the deployment to seed it (docs/spec/fields/log.yaml, Seeded).

use std::collections::{BTreeMap, BTreeSet};

use storage::{Cursor, Fed, Follow, Tail, TailRow, WIRE_ENDPOINT_PULL, WIRE_ENDPOINT_PUSH};

use super::{
    ops::Waiter,
    session::{capability_refused, function_result_error, Session},
};
use crate::{
    codec::Object,
    fields::Fields,
    protocol,
    pull::{decode_grant, named},
    sync::{FunctionResult, QueryId, SubscriberId, Value},
    tick::ChangedRow,
    RemoteError, RemoteResult, RemoteTick,
};

/// A held field and what its read stands on.
struct Held {
    follow: Follow,
    read: Option<(SubscriberId, Asked)>,
    /// docs/spec/fields/log.yaml, Feed: an answer naming a record of this replica whose push has
    /// not answered, which applies once it has.
    parked: Option<(Tail, Option<i64>)>,
    opened: bool,
    seeding: bool,
    /// docs/spec/storage/fields/cost.md, Resident
    reading: bool,
    /// docs/spec/fields/log.yaml, Reread
    shown: u64,
}

#[derive(Clone, PartialEq)]
struct Asked {
    cursor: Option<Cursor>,
    cap: Option<String>,
    up_to: Option<i64>,
    own: Option<String>,
}

#[derive(Default)]
pub(crate) struct Feeds {
    held: BTreeMap<String, Held>,
    /// The fields whose read `follow` has yet to bring in line, so a turn costs what moved.
    moved: BTreeSet<String>,
    /// The fields holding an answer a settled push lets go on.
    waiting: BTreeSet<String>,
    stood: Vec<String>,
    queries: BTreeMap<QueryId, String>,
    seen: u64,
    restored: bool,
    /// Each `open` on the wire, by the number it went under, and the fields it names.
    opens: BTreeMap<u32, String>,
    next: u32,
    /// docs/spec/sync/pages.yaml, Closing
    asleep: BTreeSet<String>,
    lingering: BTreeSet<String>,
    lingered: BTreeSet<String>,
    /// docs/spec/fields/sequencer.yaml, Lag
    landing: BTreeSet<String>,
    passed: BTreeSet<String>,
    forwarding: BTreeSet<String>,
    barred: bool,
}

impl Feeds {
    /// The fields a store followed before this driver stood up, or before a `reset`; a field an
    /// `open` on the wire names is not opened again.
    /// docs/spec/sync/pages.yaml, `CatchUp`
    pub(crate) fn restore(
        &mut self,
        session: &Session,
        awake: &dyn Fn(&str) -> bool,
    ) -> RemoteResult<()> {
        if self.restored {
            return Ok(());
        }
        self.restored = true;
        let followed = session.store.read(|store| {
            let fields = store.fields();
            fields.unfollowed_all()?;
            let mut followed = Vec::new();
            for follow in fields.followed()? {
                let pages = fields.disclosers(&follow.table, &follow.row)?;
                let stays = pages.iter().any(|page| awake(page));
                let left = !pages.is_empty() && !stays && !fields.unanswered(&place(&follow))?;
                let owed = stays && fields.owed(&place(&follow))?.is_some();
                followed.push((follow, left, owed));
            }
            Ok(followed)
        })?;
        for (follow, left, owed) in followed {
            let name = follow.name.clone();
            self.track(follow);
            if owed {
                self.landing.insert(name.clone());
            }
            if left {
                self.asleep.insert(name);
            }
        }
        for name in self.opens.values() {
            if let Some(held) = self.held.get_mut(name) {
                held.opened = true;
                held.seeding = true;
                if self.asleep.remove(name) {
                    self.lingering.insert(name.clone());
                }
            }
        }
        Ok(())
    }

    pub(crate) fn wake(&mut self, session: &Session, subscription: &str) -> RemoteResult<()> {
        if self.asleep.is_empty() {
            return Ok(());
        }
        let names = session
            .store
            .read(|store| Ok(store.fields().disclosed(subscription)?))?;
        for name in names {
            if self.asleep.remove(&name) {
                let owed = self.held.get(&name).map_or(Ok(false), |held| {
                    let place = place(&held.follow);
                    session
                        .store
                        .read(|store| Ok(store.fields().owed(&place)?.is_some()))
                })?;
                if owed {
                    self.landing.insert(name.clone());
                }
                self.moved.insert(name);
            }
        }
        Ok(())
    }

    /// docs/spec/sync/pages.yaml, Closing
    pub(crate) fn lull(
        &mut self,
        session: &mut Session,
        pages: &[String],
        awake: &dyn Fn(&str) -> bool,
    ) -> RemoteResult<()> {
        let (changed, (answered, gone)) = session.store.read(|store| {
            let fields = store.fields();
            Ok((fields.changed()?, fields.ended()?))
        })?;
        let mut named = Vec::with_capacity(changed.len());
        for follow in changed {
            named.push(follow.name.clone());
            self.track(follow);
        }
        for name in gone {
            self.gone(session, &name);
        }
        for name in &answered {
            self.ended(name);
        }
        named.extend(answered);
        let exits = self.land(session, named, awake)?;
        let ended = std::mem::take(&mut self.lingered);
        if (pages.is_empty() && ended.is_empty() && exits.is_empty()) || self.held.is_empty() {
            return Ok(());
        }
        let found = session.store.read(|store| {
            let fields = store.fields();
            let mut found = BTreeMap::new();
            let mut look = |name: String| -> RemoteResult<()> {
                let Some(held) = self.held.get(&name) else {
                    return Ok(());
                };
                if found.contains_key(&name) || self.asleep.contains(&name) {
                    return Ok(());
                }
                let follow = &held.follow;
                let pages = fields.disclosers(&follow.table, &follow.row)?;
                let stays = pages.iter().any(|page| awake(page));
                let owed = !stays && fields.unanswered(&place(follow))?;
                found.insert(name, (stays, owed));
                Ok(())
            };
            for page in pages {
                for name in fields.disclosed(page)? {
                    look(name)?;
                }
            }
            for name in ended {
                look(name)?;
            }
            for name in exits {
                look(name)?;
            }
            Ok(found)
        })?;
        for (name, (stays, owed)) in found {
            if stays {
                self.lingering.remove(&name);
                continue;
            }
            self.landing.remove(&name);
            if owed || self.waits(session, &name) {
                self.lingering.insert(name);
            } else {
                self.lingering.remove(&name);
                self.moved.insert(name.clone());
                self.asleep.insert(name);
            }
        }
        Ok(())
    }

    /// Returns the fields of `names` whose row a held page lists and no page in use does
    /// (docs/spec/sync/pages.yaml, Closing).
    fn land(
        &mut self,
        session: &Session,
        names: Vec<String>,
        awake: &dyn Fn(&str) -> bool,
    ) -> RemoteResult<Vec<String>> {
        if names.is_empty() {
            return Ok(Vec::new());
        }
        let mut left = Vec::new();
        let found = session.store.read(|store| {
            let fields = store.fields();
            let mut found = Vec::with_capacity(names.len());
            for name in names {
                let (owed, loose) = match self.held.get(&name) {
                    Some(held) if !self.asleep.contains(&name) => {
                        let follow = &held.follow;
                        let owes = fields.owed(&place(follow))?.is_some();
                        let pages = fields.disclosers(&follow.table, &follow.row)?;
                        let awake = pages.iter().any(|page| awake(page));
                        if !awake && !pages.is_empty() {
                            left.push(name.clone());
                        }
                        (awake && owes, !awake && owes)
                    }
                    Some(held) => {
                        let owes = fields.owed(&place(&held.follow))?.is_some();
                        (false, owes)
                    }
                    None => (false, false),
                };
                found.push((name, owed, loose));
            }
            Ok(found)
        })?;
        for (name, owed, loose) in found {
            if !owed {
                self.landing.remove(&name);
            } else if self.landing.insert(name.clone()) {
                self.moved.insert(name.clone());
            }
            if self.barred && loose && self.forwarding.insert(name.clone()) {
                self.moved.insert(name);
            }
        }
        Ok(left)
    }

    /// docs/spec/mutations/online.yaml, Barrier
    pub(crate) fn forward(&mut self, session: &Session) -> RemoteResult<()> {
        let barred = session
            .store
            .read(|store| Ok(store.remote().envelope().barrier()))?
            .is_some();
        if barred == self.barred {
            return Ok(());
        }
        self.barred = barred;
        if !barred {
            self.moved.extend(std::mem::take(&mut self.forwarding));
            return Ok(());
        }
        let deferred = session.store.read(|store| Ok(store.fields().deferred()?))?;
        for name in deferred {
            if self.held.contains_key(&name) && !self.landing.contains(&name) {
                self.forwarding.insert(name.clone());
                self.moved.insert(name);
            }
        }
        Ok(())
    }

    pub(crate) fn unbound(
        &mut self,
        session: &Session,
        awake: &dyn Fn(&str) -> bool,
    ) -> RemoteResult<Vec<(String, String, String)>> {
        let names = std::mem::take(&mut self.passed);
        let mut parked = Vec::new();
        let found = session.store.read(|store| {
            let fields = store.fields();
            let mut found = Vec::new();
            for name in names {
                let Some(held) = self.held.get(&name) else {
                    continue;
                };
                if held.parked.is_some() {
                    parked.push(name);
                    continue;
                }
                let follow = &held.follow;
                if !self.landing.contains(&name) || self.moved.contains(&name) {
                    continue;
                }
                let bare = follow.cap.is_none();
                if !fields
                    .owed(&place(follow))?
                    .is_some_and(|first| bare || first <= held.shown)
                {
                    continue;
                }
                let pages = fields.disclosers(&follow.table, &follow.row)?;
                if let Some(page) = pages.into_iter().find(|page| awake(page)) {
                    let row = fields.hosted(&follow.table, &follow.row)?;
                    found.push((page, follow.table.clone(), row));
                }
            }
            Ok(found)
        })?;
        self.passed.extend(parked);
        Ok(found)
    }

    pub(crate) fn passing(&self) -> bool {
        !self.passed.is_empty()
    }

    fn waits(&self, session: &Session, name: &str) -> bool {
        self.held.get(name).is_some_and(|held| {
            held.seeding
                || held.parked.is_some()
                || held.read.as_ref().is_some_and(|(subscriber, asked)| {
                    asked.cursor != held.follow.cursor
                        || session.base.latest_results().get(subscriber).is_none()
                })
        })
    }

    fn ended(&mut self, name: &str) {
        if self.lingering.remove(name) {
            self.lingered.insert(name.to_owned());
        }
    }

    fn gone(&mut self, session: &mut Session, name: &str) {
        if let Some((subscriber, _)) = self.held.remove(name).and_then(|held| held.read) {
            self.queries.remove(&subscriber.query());
            session.base.unsubscribe(subscriber);
        }
        self.moved.remove(name);
        self.waiting.remove(name);
        self.asleep.remove(name);
        self.lingering.remove(name);
        self.lingered.remove(name);
        self.landing.remove(name);
        self.passed.remove(name);
        self.forwarding.remove(name);
    }

    fn track(&mut self, follow: Follow) {
        let name = follow.name.clone();
        self.moved.insert(name.clone());
        if self.asleep.remove(&name) {
            self.lingering.insert(name.clone());
        }
        match self.held.get_mut(&name) {
            Some(held) => {
                let anew =
                    held.follow.up_to != follow.up_to || held.follow.unlanded != follow.unlanded;
                held.follow = follow;
                if anew && held.follow.cap.is_some() {
                    held.opened = false;
                }
            }
            None => {
                self.held.insert(
                    name,
                    Held {
                        follow,
                        read: None,
                        parked: None,
                        opened: false,
                        seeding: false,
                        reading: false,
                        shown: 0,
                    },
                );
            }
        }
    }

    /// A partition move or a cleared store: the next turn reads what the store follows anew.
    pub(crate) fn reset(&mut self, session: &mut Session) {
        for held in self.held.values_mut() {
            if let Some((subscriber, _)) = held.read.take() {
                session.base.unsubscribe(subscriber);
            }
        }
        self.held.clear();
        self.moved.clear();
        self.waiting.clear();
        self.queries.clear();
        self.asleep.clear();
        self.lingering.clear();
        self.lingered.clear();
        self.landing.clear();
        self.passed.clear();
        self.forwarding.clear();
        self.barred = false;
        self.restored = false;
    }

    #[cfg(feature = "bench")]
    pub(crate) fn stall(&self, session: &Session) -> String {
        let shown = self
            .held
            .iter()
            .filter(|(_, held)| held.parked.is_some() || held.read.is_none() || !held.follow.landed)
            .map(|(name, held)| {
                let answer = held.read.as_ref().map_or_else(
                    || "unread".to_owned(),
                    |(subscriber, _)| match session.base.latest_results().get(subscriber) {
                        None => "unanswered".to_owned(),
                        Some(FunctionResult::Value(value)) => decode_answer(value.clone())
                            .and_then(|(tail, _, _)| {
                                let place = (
                                    held.follow.table.clone(),
                                    held.follow.row.clone(),
                                    held.follow.field.clone(),
                                );
                                session
                                    .store
                                    .read(|store| Ok(store.fields().stall_tail(&place, &tail)?))
                            })
                            .unwrap_or_else(|error| format!("unread: {error}")),
                        Some(_) => "refused".to_owned(),
                    },
                );
                format!(
                    "{name} read={} parked={} opened={} cap={} upTo={} landed={} answer[{answer}]",
                    held.read.is_some(),
                    held.parked.is_some(),
                    held.opened,
                    held.follow.cap.is_some(),
                    held.follow.up_to.unwrap_or(-1),
                    held.follow.landed
                )
            })
            .collect::<Vec<_>>();
        format!(
            "held={} reads={} moved={} waiting={} opens={} seen={} [{}]",
            self.held.len(),
            self.held
                .values()
                .filter(|held| held.read.is_some())
                .count(),
            self.moved.len(),
            self.waiting.len(),
            self.opens.len(),
            self.seen,
            shown.join("; ")
        )
    }

    /// How many answers the host still owes a followed field.
    pub(crate) fn owing(&self) -> usize {
        self.opens.len()
    }

    pub(crate) fn landing(&self) -> usize {
        self.landing.len() + self.forwarding.len()
    }

    /// Whether a field the store follows waits on a feed answer with no read on the wire.
    pub(crate) fn follow(&mut self, session: &mut Session) -> RemoteResult<()> {
        let own = if self
            .moved
            .iter()
            .any(|name| self.landing.contains(name) || self.forwarding.contains(name))
        {
            session.store.read(|store| Ok(store.fields().own()?))?
        } else {
            None
        };
        let mut gone = Vec::new();
        let mut capless = Vec::new();
        let mut ended = Vec::new();
        let mut began = Vec::new();
        for name in std::mem::take(&mut self.moved) {
            let Some(held) = self.held.get_mut(&name) else {
                continue;
            };
            let asleep = self.asleep.contains(&name);
            let forwarded = held.follow.cap.is_some() && self.forwarding.contains(&name);
            if !forwarded {
                self.forwarding.remove(&name);
            }
            let want = ((!asleep || forwarded) && held.follow.cap.is_some()).then(|| Asked {
                cursor: held.follow.cursor,
                cap: held.follow.cap.clone(),
                up_to: held.follow.up_to,
                own: own
                    .clone()
                    .filter(|_| forwarded || self.landing.contains(&name)),
            });
            if want.is_none() && std::mem::take(&mut held.reading) {
                ended.push(place(&held.follow));
            }
            if held.read.as_ref().map(|(_, asked)| asked) == want.as_ref() {
                if want.is_none() && !held.opened && !asleep {
                    held.opened = true;
                    capless.push(name);
                } else if held.follow.unlanded {
                    self.stood.push(name);
                }
                continue;
            }
            let stopped = held.read.take().map(|(subscriber, _)| subscriber);
            gone.extend(stopped);
            held.shown = 0;
            let Some(asked) = want else {
                continue;
            };
            let row = hosted(session, &held.follow)?;
            let wire = storage::reference(&held.follow.table, &row, &held.follow.field);
            let subscriber = session.base.subscribe(
                protocol::pull_function()?.into_udf_path(),
                feed_args(session, &wire, &asked),
            );
            self.queries.insert(subscriber.query(), name);
            held.read = Some((subscriber, asked));
            if !std::mem::replace(&mut held.reading, true) {
                began.push(place(&held.follow));
            }
        }
        for subscriber in gone {
            self.queries.remove(&subscriber.query());
            session.base.unsubscribe(subscriber);
        }
        for place in ended {
            session
                .store
                .write(move |store| Ok(store.fields().unfollowed(&place)?))?;
        }
        if !began.is_empty() {
            session
                .store
                .write(move |store| Ok(store.fields().reading(&began)?))?;
        }
        self.unreached(session, capless.iter())
    }

    /// docs/spec/fields/log.yaml, Unlanded: the answers no new one will replace, taken up again.
    pub(crate) fn take_stood(
        &mut self,
        session: &mut Session,
        tick: &mut RemoteTick,
    ) -> RemoteResult<bool> {
        let stood = std::mem::take(&mut self.stood);
        let any = !stood.is_empty();
        for name in stood {
            self.answer(session, tick, &name)?;
        }
        Ok(any)
    }

    /// Takes up each feed read's new answer, and retries those a settled push lets go on.
    pub(crate) fn take_up(
        &mut self,
        session: &mut Session,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        let results = session.base.latest_results();
        let answered = results
            .since(self.seen)
            .filter_map(|query| self.queries.get(&query).cloned())
            .collect::<Vec<_>>();
        self.seen = results.latest();
        for name in answered {
            self.answer(session, tick, &name)?;
        }
        for name in std::mem::take(&mut self.waiting) {
            let Some((tail, up_to)) = self.held.get_mut(&name).and_then(|held| held.parked.take())
            else {
                continue;
            };
            self.apply(session, tick, &name, tail, up_to)?;
        }
        Ok(())
    }

    fn answer(
        &mut self,
        session: &mut Session,
        tick: &mut RemoteTick,
        name: &str,
    ) -> RemoteResult<()> {
        let Some(held) = self.held.get(name) else {
            return Ok(());
        };
        let Some((subscriber, asked)) = &held.read else {
            return Ok(());
        };
        let (subscriber, up_to) = (*subscriber, asked.up_to);
        let Some(result) = session.base.latest_results().get(&subscriber).cloned() else {
            return Ok(());
        };
        let value = match result {
            FunctionResult::Value(value) => value,
            refused => {
                if capability_refused(&refused).is_some() {
                    return self.refused(session, name);
                }
                return Err(function_result_error(WIRE_ENDPOINT_PULL, &refused));
            }
        };
        let (tail, pairs, shown) = decode_answer(value)?;
        if let Some(shown) = shown {
            if let Some(held) = self.held.get_mut(name) {
                held.shown = shown;
                if self.forwarding.contains(name) {
                    let at = place(&held.follow);
                    let through = session
                        .store
                        .read(|store| Ok(store.fields().through(&at)?))?;
                    if through.is_none_or(|last| last <= shown) {
                        self.forwarding.remove(name);
                        self.moved.insert(name.to_owned());
                    }
                }
            }
        }
        if !pairs.is_empty() {
            let (filed, commit) = session
                .store
                .write(move |store| Ok(store.id().name(&pairs)?))?;
            tick.named.extend(filed);
            if let Some(commit) = commit {
                tick.committed(&commit);
            }
        }
        self.apply(session, tick, name, tail, up_to)
    }

    /// docs/spec/fields/disclosure.yaml, Forwarded: a capability the deployment does not take
    /// (a rotated secret, or a replaced identity) is dropped until a page hands another.
    fn refused(&mut self, session: &mut Session, name: &str) -> RemoteResult<()> {
        let Some(held) = self.held.get_mut(name) else {
            return Ok(());
        };
        if let Some((subscriber, _)) = held.read.take() {
            self.queries.remove(&subscriber.query());
            session.base.unsubscribe(subscriber);
        }
        let place = (
            held.follow.table.clone(),
            held.follow.row.clone(),
            held.follow.field.clone(),
        );
        held.follow.cap = None;
        held.follow.up_to = None;
        held.opened = true;
        held.reading = false;
        self.landing.remove(name);
        self.passed.remove(name);
        self.forwarding.remove(name);
        self.ended(name);
        session
            .store
            .write(move |store| Ok(store.fields().ungrant(&place)?))
    }

    fn apply(
        &mut self,
        session: &mut Session,
        tick: &mut RemoteTick,
        name: &str,
        tail: Tail,
        up_to: Option<i64>,
    ) -> RemoteResult<()> {
        let Some(held) = self.held.get(name) else {
            return Ok(());
        };
        let bound = !tail.more
            && held
                .read
                .as_ref()
                .is_some_and(|(_, asked)| asked.own.is_some());
        let place = (
            held.follow.table.clone(),
            held.follow.row.clone(),
            held.follow.field.clone(),
        );
        let (fed, commits, flipped) = session
            .store
            .write(|store| Ok(store.fields().feed(&place, &tail, up_to)?))?;
        tick.revisions(flipped);
        let mut named = false;
        for row in commits.iter().flat_map(|commit| &commit.rows) {
            let own = row.table == place.0 && row.document_id == place.1;
            named |= own;
            tick.row(ChangedRow {
                table: row.table.clone(),
                id: row.document_id.clone(),
                fields: if own {
                    vec![place.2.clone()]
                } else {
                    Vec::new()
                },
                paged: false,
            });
        }
        if !named && matches!(fed, Fed::Applied { moved: true, .. }) {
            let (table, id, field) = place;
            tick.row(ChangedRow {
                table,
                id,
                fields: vec![field],
                paged: false,
            });
        }
        match fed {
            Fed::Wait(_) => {
                if let Some(held) = self.held.get_mut(name) {
                    held.parked = Some((tail, up_to));
                    self.waiting.insert(name.to_owned());
                }
            }
            Fed::Unseeded => {
                let owed = self.held.get_mut(name).is_some_and(|held| {
                    let owed = !held.seeding && (held.follow.unlanded || !held.opened);
                    held.opened |= owed;
                    owed
                });
                if owed {
                    self.open(session, name)?;
                }
            }
            Fed::Applied {
                next: Some(cursor), ..
            } => {
                if let Some(held) = self.held.get_mut(name) {
                    held.follow.cursor = Some(cursor);
                    self.moved.insert(name.to_owned());
                }
                return Ok(());
            }
            Fed::Applied { .. } => {
                if bound {
                    self.passed.insert(name.to_owned());
                }
            }
        }
        self.ended(name);
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Seeded: `embedded:push open` of `name`, naming the digest of the
    /// value the device holds as its proof.
    fn open(&mut self, session: &mut Session, name: &str) -> RemoteResult<()> {
        let Some(epoch) = session.epoch()? else {
            if let Some(held) = self.held.get_mut(name) {
                held.opened = false;
                self.moved.insert(name.to_owned());
            }
            return Ok(());
        };
        let Some(held) = self.held.get_mut(name) else {
            return Ok(());
        };
        let follow = &held.follow;
        let at = place(follow);
        let digest = session.store.read(|store| Ok(store.fields().proof(&at)?))?;
        let row = hosted(session, follow)?;
        let mut field = Object::default()
            .text("table", &follow.table)
            .text("rowId", &row)
            .text("field", &follow.field)
            .text("digest", &digest);
        if let (Some(cap), Some(up_to)) = (&follow.cap, follow.up_to) {
            field = field.text("cap", cap).value("upTo", Value::Int64(up_to));
        }
        let args = Object::default()
            .text("kind", "open")
            .value("runtime", session.config.runtime.value())
            .value("epoch", crate::push::epoch(&epoch))
            .value("fields", Value::Array(vec![field.finish()]))
            .request();
        held.seeding = true;
        let number = self.next;
        self.next = self.next.wrapping_add(1);
        self.opens.insert(number, name.to_owned());
        session.mutation(
            Waiter::Seed { open: number },
            protocol::push_function()?,
            args,
        )?;
        Ok(())
    }

    /// The deployment answered the `open` under `number`: each grant replaces the one the device
    /// holds and ends the read asked before it (docs/spec/fields/log.yaml, Seeded). A refusal
    /// leaves the field to the next page's capability.
    pub(crate) fn opened(
        &mut self,
        session: &mut Session,
        number: u32,
        result: FunctionResult,
    ) -> RemoteResult<()> {
        let Some(name) = self.opens.remove(&number) else {
            return Ok(());
        };
        if let Some(held) = self.held.get_mut(&name) {
            held.seeding = false;
        }
        self.ended(&name);
        let value = match result {
            FunctionResult::Value(value) => value,
            refused => {
                if capability_refused(&refused).is_some() {
                    return self.unreached(session, [&name]);
                }
                return Err(function_result_error(WIRE_ENDPOINT_PUSH, &refused));
            }
        };
        let mut answer = Fields::exact(value, "open answer", &["fields"])?;
        let mut grants = Vec::new();
        let mut answered = false;
        for grant in answer.array("fields")? {
            let (granted, cap, up_to) = decode_grant(grant)?;
            answered |= granted == name;
            if let Some(held) = self.held.get_mut(&granted) {
                if let Some((subscriber, _)) = held.read.take() {
                    self.queries.remove(&subscriber.query());
                    session.base.unsubscribe(subscriber);
                }
                self.moved.insert(granted);
                grants.push((
                    held.follow.table.clone(),
                    held.follow.row.clone(),
                    held.follow.field.clone(),
                    cap,
                    up_to,
                ));
            }
        }
        if !grants.is_empty() {
            session
                .store
                .write(move |store| Ok(store.fields().grant_all(&grants)?))?;
        }
        if answered {
            return Ok(());
        }
        self.unreached(session, [&name])
    }

    fn unreached<'a>(
        &self,
        session: &mut Session,
        names: impl IntoIterator<Item = &'a String>,
    ) -> RemoteResult<()> {
        for name in names {
            if let Some(held) = self.held.get(name) {
                let place = (
                    held.follow.table.clone(),
                    held.follow.row.clone(),
                    held.follow.field.clone(),
                );
                session
                    .store
                    .write(move |store| Ok(store.fields().unreached(&place)?))?;
            }
        }
        Ok(())
    }
}

/// docs/spec/fields/lineage.yaml, `FieldRef`
fn hosted(session: &Session, follow: &Follow) -> RemoteResult<String> {
    session
        .store
        .read(|store| Ok(store.fields().hosted(&follow.table, &follow.row)?))
}

fn place(follow: &Follow) -> (String, String, String) {
    (
        follow.table.clone(),
        follow.row.clone(),
        follow.field.clone(),
    )
}

fn feed_args(session: &Session, name: &str, asked: &Asked) -> crate::ConvexArgs {
    let cursor = asked.cursor.map_or(Value::Null, |cursor| {
        Object::default()
            .value("ts", Value::Int64(cursor.ts))
            .value(
                "seq",
                Value::Float64(crate::codec::Number::encode(cursor.seq)),
            )
            .finish()
    });
    let mut field = Object::default()
        .text("field", name)
        .value("cursor", cursor);
    if let (Some(cap), Some(up_to)) = (&asked.cap, asked.up_to) {
        field = field.text("cap", cap).value("upTo", Value::Int64(up_to));
    }
    if let Some(own) = &asked.own {
        field = field.text("own", own);
    }
    Object::default()
        .text("kind", "feed")
        .value("runtime", session.config.runtime.value())
        .value("fields", Value::Array(vec![field.finish()]))
        .request()
}

type Answered = (Tail, Vec<storage::RemoteIdMapping>, Option<u64>);

fn decode_answer(value: Value) -> RemoteResult<Answered> {
    let mut answer = Fields::exact(value, "feed answer", &["tails"])?;
    let Some(tail) = answer.array("tails")?.into_iter().next() else {
        return Err(RemoteError::protocol("a feed answer holds no tail"));
    };
    let mut tail = Fields::exact(
        tail,
        "feed tail",
        &["rows", "cursor", "more", "named", "diverged", "shown"],
    )?;
    // docs/spec/sync/drift.yaml, Diverged
    if tail.optional_boolean("diverged")?.unwrap_or(false) {
        return Err(RemoteError::Epoch);
    }
    let rows = tail
        .array("rows")?
        .into_iter()
        .map(|row| {
            let mut row = Fields::exact(row, "feed row", &["row", "refused"])?;
            Ok(TailRow {
                row: row.bytes("row")?,
                refused: row.optional_boolean("refused")?.unwrap_or(false),
            })
        })
        .collect::<RemoteResult<Vec<_>>>()?;
    let cursor = match tail.required("cursor")? {
        Value::Null => None,
        cursor => {
            let mut cursor = Fields::exact(cursor, "feed cursor", &["ts", "seq"])?;
            Some(Cursor {
                ts: cursor.integer("ts")?,
                seq: cursor.integer("seq")?,
            })
        }
    };
    let more = tail.boolean("more")?;
    let pairs = named(tail.array("named")?)?;
    let shown = tail.optional_count("shown")?;
    Ok((Tail { rows, cursor, more }, pairs, shown))
}
