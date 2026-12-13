//! docs/spec/sync/remote.yaml, Transited

use std::collections::{BTreeMap, BTreeSet};

use sequence::Writer;
use sequence::chunk::map::Map;
use sequence::chunk::op::Followed;
use sequence::chunk::router::Router;
use value::{Domain, Hasher, Hex, Reader};

use super::session::Session;
use crate::{
    RemoteError, RemoteResult, RemoteTick,
    codec::Object,
    fields::Spans,
    held::{
        Admission, Admitted, Chunks, Code, Delivery, Held, Kept, Marker, Named, Next, Page,
        Settled, Shape, Status, Transition, Version, Wants,
    },
    pull,
    sync::{FunctionResult, QueryId, SubscriberId, Value},
};

/// docs/spec/sync/remote.yaml, Transited
pub(crate) type Taken = (Vec<Settled>, storage::Written);

/// docs/spec/fields/log.yaml, Settled; docs/spec/mutations/revisions.yaml, Archive
pub(crate) fn reject(holds: &mut storage::Holds, settled: &[Settled]) {
    for settled in settled {
        let (field, shown, mutation, rejection) = match settled {
            Settled::Refused {
                field,
                code,
                shown,
                mutation,
                ..
            } => (field, shown, mutation, Some(code.rejection())),
            Settled::Replaced {
                field,
                shown,
                mutation,
                ..
            } => (field, shown, mutation, None),
            Settled::Folded { .. } => continue,
        };
        holds.reject(storage::Rejected {
            field: field.clone(),
            shown: shown.clone(),
            mutation_id: mutation.id.clone(),
            time: mutation.time,
            rejection,
        });
    }
}

/// docs/spec/fields/log.yaml, Unlanded
struct Placed {
    field: String,
    name: String,
    unwritten: u128,
    origin: Option<u128>,
}

/// docs/spec/fields/merge.yaml, Behind
#[derive(Default)]
pub(crate) struct Paged {
    rows: BTreeMap<String, BTreeMap<String, Vec<Placed>>>,
    pages: BTreeMap<String, Page>,
    /// docs/spec/sync/remote.yaml, Transited
    values: BTreeMap<String, (u128, ::value::Value)>,
    /// docs/spec/sync/remote.yaml, Transited
    pub(crate) taken: u64,
}

impl Paged {
    fn place(&mut self, table: &str, row: &str, placed: Placed) {
        let fields = self
            .rows
            .entry(table.to_owned())
            .or_default()
            .entry(row.to_owned())
            .or_default();
        match fields.iter_mut().find(|held| held.name == placed.name) {
            Some(held) => *held = placed,
            None => fields.push(placed),
        }
    }

    /// docs/spec/sync/remote.yaml, Transited
    pub(crate) fn take(&mut self, changes: &[pull::PullChange]) -> RemoteResult<()> {
        if self.rows.is_empty() {
            return Ok(());
        }
        for change in changes {
            let Some(row) = change.row.row.as_ref() else {
                continue;
            };
            let Some(placed) = self
                .rows
                .get(&change.row.table)
                .and_then(|rows| rows.get(&change.row.id))
            else {
                continue;
            };
            let fields = ::value::Entries::new(row.bytes())
                .map_err(|_| RemoteError::protocol("a pulled row is no object"))?;
            for held in placed {
                let value = fields.clone().find(|(name, _)| *name == held.field);
                let digest = value.map_or(held.unwritten, |(_, value)| digest(value));
                if held.origin.is_some_and(|origin| origin != digest) {
                    let value = match value {
                        Some((_, bytes)) => ::value::Value::decode(bytes)
                            .map_err(|_| RemoteError::protocol("a pulled row's held value"))?,
                        None => ::value::Value::Null,
                    };
                    self.values.insert(held.name.clone(), (digest, value));
                }
                let entry = change
                    .entries
                    .as_ref()
                    .and_then(|entries| entries.get(&held.field))
                    .map(|entry| version(&entry.encode()))
                    .transpose()?;
                self.pages
                    .insert(held.name.clone(), Page { row: entry, digest });
                self.taken += 1;
            }
        }
        Ok(())
    }
}

/// docs/spec/sync/remote.yaml, Transited
fn digest(value: &[u8]) -> u128 {
    let mut hasher = Hasher::new(Domain::PLAIN);
    hasher.fixed(value);
    u128::from_be_bytes(hasher.finish().first_chunk().copied().unwrap_or_default())
}

/// docs/spec/sync/reclaim.yaml, Rotate
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Want {
    Chunks(String, Option<(u64, u64)>, [u8; sequence::WRITER]),
    Status([u8; sequence::WRITER], String, Option<u64>),
    Markers([u8; sequence::WRITER]),
}

/// docs/spec/sync/remote.yaml, Transited
type Row = (String, String);

/// docs/spec/sync/remote.yaml, Transited
type Versions = BTreeMap<String, Option<Version>>;

/// docs/spec/sync/driver.yaml, Follow
#[derive(Default)]
struct RowFollow {
    names: BTreeSet<String>,
    follow: Follow,
}

/// docs/spec/sync/remote.yaml, Transited
#[derive(Default)]
struct Wired {
    wires: BTreeMap<String, String>,
    names: BTreeMap<String, String>,
}

impl Wired {
    fn get(&self, name: &str) -> Option<&String> {
        self.wires.get(name)
    }

    fn name(&self, wire: &str) -> Option<&String> {
        crate::visit(1);
        self.names.get(wire)
    }

    fn insert(&mut self, name: &str, wire: String) {
        if let Some(was) = self.wires.insert(name.to_owned(), wire.clone())
            && was != wire
        {
            self.names.remove(&was);
        }
        self.names.insert(wire, name.to_owned());
    }

    /// docs/spec/storage/ids.md, Settled
    fn rename(&mut self, from: &str, to: &str) {
        let Some(wire) = self.wires.remove(from) else {
            return;
        };
        if self.wires.contains_key(to) {
            self.names.remove(&wire);
        } else {
            self.names.insert(wire.clone(), to.to_owned());
            self.wires.insert(to.to_owned(), wire);
        }
    }
}

// docs/spec/sync/driver.yaml, Follow
#[derive(Default)]
enum Follow {
    #[default]
    Unasked,
    Asked {
        query: QueryId,
        versions: Versions,
    },
    Current {
        query: QueryId,
        versions: Versions,
    },
    Refused {
        query: QueryId,
        versions: Versions,
    },
    /// docs/spec/fields/feeds.yaml, Reasked
    Ungranted {
        row: Row,
        versions: Versions,
    },
    /// docs/spec/fields/feeds.yaml, Reasked
    Unheld {
        row: Row,
    },
}

struct Open {
    subscriber: SubscriberId,
    /// docs/spec/fields/feeds.yaml, Reasked
    grant: Option<Grant>,
}

/// docs/spec/sync/remote.yaml, Transited
#[derive(Default)]
pub(crate) struct Watch {
    open: BTreeMap<Want, Open>,
    /// docs/spec/storage/ids.md, Settled
    queries: BTreeMap<QueryId, BTreeSet<Want>>,
    /// docs/spec/sync/remote.yaml, Transited
    asked: BTreeMap<String, (Writer, Wants)>,
    reading: BTreeMap<Writer, usize>,
    /// docs/spec/sync/remote.yaml, Transited
    deferred: BTreeSet<String>,
    /// docs/spec/sync/remote.yaml, Transited
    rows: BTreeMap<String, Row>,
    follows: BTreeMap<Row, RowFollow>,
    /// docs/spec/fields/feeds.yaml, Reasked
    waiting: BTreeSet<Row>,
    /// docs/spec/fields/feeds.yaml, Reasked
    reasked: BTreeSet<Row>,
    /// docs/spec/sync/peers.yaml, Ranked
    placing: BTreeSet<String>,
    /// docs/spec/sync/remote.yaml, Transited
    seen: u64,
    unread: BTreeSet<QueryId>,
    /// docs/spec/fields/merge.yaml, Holds
    back: BTreeSet<QueryId>,
    withheld: BTreeSet<String>,
    wired: Wired,
    /// docs/spec/sync/remote.yaml, Transited
    marks: BTreeMap<String, u64>,
    named: BTreeMap<u64, String>,
    /// docs/spec/sync/reclaim.yaml, Wait
    admitted: BTreeMap<[u8; sequence::WRITER], Option<Admitted>>,
    listed: BTreeMap<[u8; sequence::WRITER], Vec<u8>>,
    /// docs/spec/sync/reclaim.yaml, Sealed
    sealed: BTreeSet<[u8; sequence::WRITER]>,
    /// docs/spec/sync/remote.yaml, Transited
    pub(crate) transitions: u64,
    /// docs/spec/queries/watches.yaml, Late
    told: BTreeMap<Row, Vec<String>>,
    /// docs/spec/queries/watches.yaml, Late
    stirred: BTreeSet<Row>,
}

impl Watch {
    #[cfg(feature = "counters")]
    pub(crate) fn count(&self) -> usize {
        self.open.len()
    }

    /// docs/spec/sync/remote.yaml, Transited
    pub(crate) fn marked(&self, ids: &[u64]) -> Vec<String> {
        ids.iter()
            .filter_map(|id| self.named.get(id).cloned())
            .collect()
    }

    fn follow(&self, name: &str) -> &Follow {
        self.rows
            .get(name)
            .and_then(|row| self.follows.get(row))
            .map_or(&Follow::Unasked, |followed| &followed.follow)
    }

    /// docs/spec/sync/driver.yaml, Follow
    fn file(&mut self, name: &str, row: &Row) {
        if let Some(was) = self.rows.insert(name.to_owned(), row.clone())
            && was != *row
            && let Some(followed) = self.follows.get_mut(&was)
        {
            followed.names.remove(name);
        }
        self.follows
            .entry(row.clone())
            .or_default()
            .names
            .insert(name.to_owned());
    }

    /// docs/spec/sync/driver.yaml, Follow
    fn names(&self, row: &Row) -> impl Iterator<Item = &String> {
        self.follows
            .get(row)
            .map(|followed| &followed.names)
            .into_iter()
            .flatten()
    }

    /// docs/spec/sync/driver.yaml, Follow
    fn unfile(&mut self, name: &str) {
        if let Some(row) = self.rows.remove(name)
            && let Some(followed) = self.follows.get_mut(&row)
        {
            followed.names.remove(name);
        }
    }

    fn refused(&self, name: &str) -> bool {
        matches!(self.follow(name), Follow::Refused { .. })
    }

    /// docs/spec/sync/driver.yaml, Follow
    fn answered(&mut self, name: &str) -> RemoteResult<()> {
        let follow = self
            .rows
            .get(name)
            .and_then(|row| self.follows.get_mut(row))
            .map(|followed| &mut followed.follow)
            .ok_or_else(|| RemoteError::protocol("a follow answer of a row not asked"))?;
        if let Some(row) = self.rows.get(name) {
            self.stirred.insert(row.clone());
        }
        *follow = match std::mem::replace(follow, Follow::Unasked) {
            Follow::Asked { query, versions }
            | Follow::Current { query, versions }
            | Follow::Refused { query, versions } => Follow::Current { query, versions },
            Follow::Unasked | Follow::Ungranted { .. } | Follow::Unheld { .. } => {
                return Err(RemoteError::protocol("a follow answer of a row not asked"));
            }
        };
        Ok(())
    }

    /// docs/spec/sync/driver.yaml, Follow
    fn blocked(&self, answered: &BTreeMap<Want, SubscriberId>) -> BTreeSet<SubscriberId> {
        answered
            .iter()
            .filter(|(want, _)| match want {
                Want::Chunks(_, _, writer) | Want::Status(writer, _, Some(_)) => {
                    !self.admitted.contains_key(writer)
                        && self.open.contains_key(&Want::Markers(*writer))
                }
                Want::Status(_, _, None) | Want::Markers(_) => false,
            })
            .map(|(_, subscriber)| *subscriber)
            .collect()
    }

    /// docs/spec/sync/driver.yaml, Follow
    fn lift(
        session: &mut Session,
        answered: &BTreeMap<Want, SubscriberId>,
        blocked: &BTreeSet<SubscriberId>,
    ) -> BTreeMap<SubscriberId, FunctionResult> {
        let mut lifted = BTreeMap::new();
        for (want, subscriber) in answered {
            if !matches!(want, Want::Markers(_))
                && !blocked.contains(subscriber)
                && !lifted.contains_key(subscriber)
                && let Some(result) = session.base.lift(*subscriber)
            {
                lifted.insert(*subscriber, result);
            }
        }
        lifted
    }

    /// docs/spec/sync/driver.yaml, Follow
    fn zipped<'v>(
        &self,
        answered: &BTreeMap<Want, SubscriberId>,
        lifted: &'v BTreeMap<SubscriberId, FunctionResult>,
    ) -> RemoteResult<BTreeMap<String, &'v [u8]>> {
        let mut rows: BTreeMap<&Row, SubscriberId> = BTreeMap::new();
        for (want, subscriber) in answered {
            if let Want::Chunks(name, ..) = want
                && let Some(row) = self.rows.get(name)
            {
                rows.entry(row).or_insert(*subscriber);
            }
        }
        let mut zipped = BTreeMap::new();
        for (row, subscriber) in rows {
            let (
                Some(FunctionResult::Value(value)),
                Some(
                    Follow::Asked { versions, .. }
                    | Follow::Current { versions, .. }
                    | Follow::Refused { versions, .. },
                ),
            ) = (
                lifted.get(&subscriber),
                self.follows.get(row).map(|followed| &followed.follow),
            )
            else {
                continue;
            };
            let wire = Spans::exact(value.bytes(), "follow answer", &["follow"])?;
            let mut items = wire.array("follow")?;
            for name in versions.keys() {
                crate::visit(1);
                let item = items.next().ok_or_else(|| undecoded("follow"))?;
                zipped.insert(name.clone(), item);
            }
        }
        Ok(zipped)
    }

    /// docs/spec/storage/ids.md, Settled
    pub(crate) fn renamed(&mut self, renamed: &[(String, String)]) {
        for (from, to) in renamed {
            self.wired.rename(from, to);
        }
    }

    /// docs/spec/fields/merge.yaml, Holds
    pub(crate) fn landed(
        &self,
        held: &Held,
        landed: Vec<(String, value::Shared)>,
    ) -> RemoteResult<Vec<(String, Chunks)>> {
        let mut out = Vec::with_capacity(landed.len());
        for (field, value) in landed {
            let Some(name) = self.wired.name(&field) else {
                continue;
            };
            let chunks = chunks(value.bytes(), held.writer, None)?;
            if matches!(chunks, Chunks::Started { .. }) {
                return Err(RemoteError::protocol(
                    "a push answered a held field's started chunks",
                ));
            }
            out.push((name.clone(), chunks));
        }
        Ok(out)
    }

    /// docs/spec/storage/durability.md, Cached
    pub(crate) fn turn(
        &mut self,
        session: &mut Session,
        held: &mut Held,
        paged: &mut Paged,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        let ts = u64::try_from(session.base.version().ts.nanos()).unwrap_or(0);
        if let Some(taken) = self.take(session, held, paged, ts)? {
            super::dispatch::told(tick, taken);
        }
        self.hold(session, held, paged)?;
        self.tell(session, tick)
    }

    /// docs/spec/queries/watches.yaml, Late
    fn tell(&mut self, session: &Session, tick: &mut RemoteTick) -> RemoteResult<()> {
        for row in std::mem::take(&mut self.stirred) {
            let asked = matches!(
                self.follows.get(&row).map(|followed| &followed.follow),
                Some(Follow::Asked { .. })
            );
            let key = |row: &Row| storage::RowKey {
                table: row.0.clone(),
                document_id: row.1.clone(),
            };
            if asked && !self.told.contains_key(&row) {
                let mut fields = Vec::new();
                for name in self.names(&row) {
                    if let Some((place, ..)) = Self::placed(session, name)? {
                        fields.push(place.name);
                    }
                }
                tick.events
                    .push(crate::TickEvent::Behind(key(&row), fields.clone()));
                self.told.insert(row, fields);
            } else if !asked && let Some(fields) = self.told.remove(&row) {
                tick.events
                    .push(crate::TickEvent::Caught(key(&row), fields));
            }
        }
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Transited
    fn admit(
        &mut self,
        session: &mut Session,
        held: &Held,
        answered: &mut BTreeMap<Want, SubscriberId>,
        transition: &mut Transition,
    ) -> RemoteResult<(bool, Option<Admitted>)> {
        let mut moved = false;
        let mut ahead = None;
        let mut members = Vec::new();
        for (want, subscriber) in answered.iter() {
            let Want::Markers(writer) = want else {
                continue;
            };
            let Some(FunctionResult::Value(value)) = session.base.lift(*subscriber) else {
                continue;
            };
            let value = value.bytes();
            let (list, admission, sealed) = listed(value)?;
            let resealed = if sealed {
                self.sealed.insert(*writer)
            } else {
                self.sealed.remove(writer)
            };
            if self.admitted.insert(*writer, admission) != Some(admission) || resealed {
                if Writer(*writer) == held.writer {
                    moved = true;
                    ahead = admission;
                }
                members.extend(
                    self.open
                        .iter()
                        .filter(|(other, _)| {
                            matches!(other, Want::Status(member, _, Some(_)) if member == writer)
                        })
                        .map(|(other, open)| (other.clone(), open.subscriber)),
                );
            }
            if self.listed.get(writer).map(Vec::as_slice) != Some(list) {
                self.listed.insert(*writer, list.to_vec());
                moved = true;
                let ids = (&mut self.marks, &mut self.named);
                transition
                    .markers
                    .extend(markers(value, Writer(*writer), &self.wired, ids)?);
            }
        }
        for (want, subscriber) in members {
            answered.entry(want).or_insert(subscriber);
        }
        Ok((moved, ahead))
    }

    /// docs/spec/sync/remote.yaml, Transited
    pub(crate) fn withholding(&self) -> bool {
        !self.back.is_empty()
    }

    /// docs/spec/fields/merge.yaml, Holds
    fn withhold(
        &mut self,
        session: &Session,
        answered: &mut BTreeMap<Want, SubscriberId>,
        ts: u64,
    ) -> RemoteResult<()> {
        self.withheld.clear();
        let names: Vec<String> = answered
            .keys()
            .filter_map(|want| match want {
                Want::Chunks(name, ..) => Some(name.clone()),
                Want::Status(..) | Want::Markers(_) => None,
            })
            .collect();
        if names.is_empty() {
            return Ok(());
        }
        let ts = i64::try_from(ts).unwrap_or(i64::MAX);
        self.withheld = session
            .store
            .read(|store| Ok(store.fields().waiting(&names, ts)?))?;
        if self.withheld.is_empty() {
            return Ok(());
        }
        let withheld = &self.withheld;
        let back = &mut self.back;
        answered.retain(|want, subscriber| match want {
            Want::Chunks(name, ..) if withheld.contains(name) => {
                back.insert(subscriber.query());
                false
            }
            Want::Chunks(..) | Want::Status(..) | Want::Markers(_) => true,
        });
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Transited
    fn current(
        &self,
        session: &mut Session,
        held: &Held,
        answered: &BTreeMap<Want, SubscriberId>,
    ) -> Vec<String> {
        let every = if held.dirtied().is_none() {
            held.names()
        } else {
            Vec::new()
        };
        let candidates: BTreeSet<&String> = self
            .placing
            .iter()
            .chain(held.dirtied().into_iter().flatten())
            .chain(&every)
            .collect();
        let mut current = Vec::new();
        for name in candidates {
            crate::visit(1);
            if !held.placing(name) || self.withheld.contains(name) {
                continue;
            }
            let results = session.base.latest_results();
            let stands = self.chunks_of(name).any(|(want, open)| {
                !answered.contains_key(want) && results.stamp(&open.subscriber).is_some()
            });
            if stands {
                current.push(name.clone());
            }
        }
        current
    }

    fn chunks_of(&self, name: &str) -> impl Iterator<Item = (&Want, &Open)> {
        let from = Want::Chunks(name.to_owned(), None, [0; sequence::WRITER]);
        let to = Want::Chunks(
            name.to_owned(),
            Some((u64::MAX, u64::MAX)),
            [u8::MAX; sequence::WRITER],
        );
        self.open.range(from..=to)
    }

    /// docs/spec/sync/remote.yaml, Transited
    fn take(
        &mut self,
        session: &mut Session,
        held: &mut Held,
        paged: &mut Paged,
        ts: u64,
    ) -> RemoteResult<Option<Taken>> {
        let Some((transition, ahead)) = self.transition(session, held, paged, ts)? else {
            return Ok(None);
        };
        self.transitions += 1;
        Self::land(session, held, transition, ahead).map(Some)
    }

    /// docs/spec/sync/remote.yaml, Transited
    fn transition(
        &mut self,
        session: &mut Session,
        held: &Held,
        paged: &mut Paged,
        ts: u64,
    ) -> RemoteResult<Option<(Transition, Option<Admitted>)>> {
        let mut transition = Transition {
            ts,
            pages: std::mem::take(&mut paged.pages).into_iter().collect(),
            rows: std::mem::take(&mut paged.values)
                .into_iter()
                .map(|(name, (digest, value))| (name, digest, value))
                .collect(),
            ..Transition::default()
        };
        let results = session.base.latest_results();
        let latest = results.latest();
        let unread = std::mem::take(&mut self.unread);
        let back = std::mem::take(&mut self.back);
        let mut answered: BTreeMap<Want, SubscriberId> = results
            .since(self.seen)
            .chain(unread)
            .chain(back)
            .flat_map(|query| self.queries.get(&query).into_iter().flatten())
            .filter_map(|want| Some((want.clone(), self.open.get(want)?.subscriber)))
            .collect();
        self.seen = latest;
        self.withhold(session, &mut answered, ts)?;
        let (markers_moved, ahead) = self.admit(session, held, &mut answered, &mut transition)?;
        let mut moved = !transition.pages.is_empty() || markers_moved;
        let blocked = self.blocked(&answered);
        let lifted = Self::lift(session, &answered, &blocked);
        let zipped = self.zipped(&answered, &lifted)?;
        for (want, subscriber) in &answered {
            if blocked.contains(subscriber) {
                self.unread.insert(subscriber.query());
                continue;
            }
            let admission = match want {
                Want::Chunks(_, _, writer) | Want::Status(writer, _, Some(_)) => {
                    self.admitted.get(writer).copied().flatten()
                }
                Want::Status(_, _, None) | Want::Markers(_) => None,
            };
            let value = match (lifted.get(subscriber), want) {
                (Some(FunctionResult::Value(value)), _) => value,
                (Some(_), Want::Chunks(name, ..)) => {
                    moved = true;
                    if let Some(follow) = self
                        .rows
                        .get(name)
                        .and_then(|row| self.follows.get_mut(row))
                        .map(|followed| &mut followed.follow)
                    {
                        *follow = match std::mem::replace(follow, Follow::Unasked) {
                            Follow::Asked { query, versions }
                            | Follow::Current { query, versions }
                            | Follow::Refused { query, versions } => {
                                Follow::Refused { query, versions }
                            }
                            unasked @ (Follow::Unasked
                            | Follow::Ungranted { .. }
                            | Follow::Unheld { .. }) => unasked,
                        };
                    }
                    if let Some(row) = self.rows.get(name) {
                        self.stirred.insert(row.clone());
                    }
                    transition.refused.push(name.clone());
                    continue;
                }
                _ => continue,
            };
            let value = value.bytes();
            match want {
                Want::Chunks(name, _, writer) => {
                    moved = true;
                    self.answered(name)?;
                    let answer = zipped.get(name).ok_or_else(|| undecoded("follow"))?;
                    transition
                        .chunks
                        .push((name.clone(), chunks(answer, Writer(*writer), admission)?));
                }
                Want::Status(writer, name, record) => {
                    moved = true;
                    let (status, mut answer) = status(value)?;
                    if record.is_some() {
                        answer.ready = admission.map(|admitted| admitted.ready);
                        answer.sealed = self.sealed.contains(writer);
                    }
                    transition
                        .status
                        .push((Writer(*writer), name.clone(), status, answer));
                }
                Want::Markers(_) => {}
            }
        }
        moved |= self.unheld(session, &mut transition);
        if !moved {
            return Ok(None);
        }
        transition.current = self.current(session, held, &answered);
        Ok(Some((transition, ahead)))
    }

    /// docs/spec/fields/feeds.yaml, Reasked
    pub(crate) fn handed(&mut self, granted: Vec<(String, String, String)>) {
        for (table, local, hosted) in granted {
            for row in [(table.clone(), local), (table, hosted)] {
                let unheld = matches!(
                    self.follows.get(&row),
                    Some(RowFollow {
                        follow: Follow::Unheld { .. },
                        ..
                    })
                );
                if self.waiting.remove(&row) || unheld {
                    self.reasked.insert(row);
                }
            }
        }
    }

    /// docs/spec/fields/feeds.yaml, Reasked
    fn unheld(&mut self, session: &Session, transition: &mut Transition) -> bool {
        if !session.offline() || self.waiting.is_empty() {
            return false;
        }
        for row in std::mem::take(&mut self.waiting) {
            self.stirred.insert(row.clone());
            if let Some(RowFollow { follow, .. }) = self.follows.get_mut(&row)
                && let Follow::Ungranted { row, versions } = follow
            {
                transition
                    .refused
                    .extend(std::mem::take(versions).into_keys());
                *follow = Follow::Unheld {
                    row: std::mem::take(row),
                };
            }
        }
        true
    }

    /// docs/spec/sync/remote.yaml, Transited
    fn land(
        session: &Session,
        held: &mut Held,
        transition: Transition,
        ahead: Option<Admitted>,
    ) -> RemoteResult<Taken> {
        let touched = held.moving(&transition);
        held.heard = session.store.read(|store| Ok(store.fields().heard()?))?;
        let ahead = Self::ahead(held.heard, &transition, ahead.map(|own| (held.writer, own)));
        let ts = i64::try_from(transition.ts).unwrap_or(i64::MAX);
        session.store.write(|store| {
            if let Some((ready, clock)) = ahead {
                store.fields().ahead(ready, clock)?;
            }
            Ok(store.fields().transition(&touched, ts, |holds| {
                let settled = held
                    .transition(&mut holds.fields, transition)
                    .map_err(storage::StorageError::from)?;
                reject(holds, &settled);
                Ok(settled)
            })?)
        })
    }

    /// docs/spec/sync/reclaim.yaml, Ahead
    fn ahead(
        heard: Option<(Writer, u64)>,
        transition: &Transition,
        moved: Option<(Writer, Admitted)>,
    ) -> Option<(u64, u64)> {
        let (current, heard) = heard?;
        transition
            .chunks
            .iter()
            .filter_map(|(_, chunks)| match chunks {
                Chunks::Started {
                    writer,
                    admitted: Some(admitted),
                    ..
                } => Some((*writer, **admitted)),
                _ => None,
            })
            .chain(moved)
            .filter(|(writer, admitted)| *writer == current && admitted.ready >= heard)
            .map(|(_, admitted)| (admitted.ready, admitted.clock))
            .reduce(|(ready, clock), (other, minted)| (ready.max(other), clock.max(minted)))
    }

    /// docs/spec/sync/remote.yaml, Transited
    #[expect(clippy::too_many_lines, reason = "docs/spec/fields/log.yaml, Follow")]
    fn hold(
        &mut self,
        session: &mut Session,
        held: &mut Held,
        paged: &mut Paged,
    ) -> RemoteResult<()> {
        let mut names = std::mem::take(&mut self.deferred);
        let mut writers = BTreeSet::from([held.writer]);
        if let Some(changed) = held.changed() {
            names.extend(changed);
        } else {
            names.extend(held.names());
            names.extend(self.asked.keys().cloned());
            writers.extend(self.reading.keys().copied());
            writers.extend(self.open.keys().filter_map(|want| match want {
                Want::Markers(writer) => Some(Writer(*writer)),
                _ => None,
            }));
        }
        // docs/spec/fields/feeds.yaml, Reasked
        let mut refollow = std::mem::take(&mut self.reasked);
        for name in names {
            if held.placing(&name) {
                self.placing.insert(name.clone());
            } else {
                self.placing.remove(&name);
            }
            let mut next = held.wants(&name);
            let (asker, last) = self
                .asked
                .remove(&name)
                .unwrap_or_else(|| (held.writer, Wants::default()));
            // docs/spec/sync/driver.yaml, Follow
            if next.chunks.is_none() && last.chunks.is_some() && asker == held.writer {
                next.chunks = held.control(&name);
            }
            let asks = Self::reads(&name, &next, held.writer);
            for want in Self::reads(&name, &last, asker) {
                if !asks.contains(&want) {
                    self.close(session, &want);
                    if let (Want::Chunks(..), Some(row)) = (&want, self.rows.get(&name)) {
                        refollow.insert(row.clone());
                    }
                }
            }
            for writer in last
                .status
                .keys()
                .filter(|writer| !next.status.contains_key(writer))
            {
                writers.insert(*writer);
                if let Some(count) = self.reading.get_mut(writer) {
                    *count -= 1;
                    if *count == 0 {
                        self.reading.remove(writer);
                    }
                }
            }
            for writer in next
                .status
                .keys()
                .filter(|writer| !last.status.contains_key(writer))
            {
                writers.insert(*writer);
                *self.reading.entry(*writer).or_default() += 1;
            }
            for want in asks {
                if self.open.contains_key(&want) {
                    if !self.regranted(session, &name, &want)? {
                        continue;
                    }
                    self.close(session, &want);
                }
                let args = match &want {
                    Want::Chunks(..) => {
                        match Self::placed(session, &name)? {
                            Some((place, row, ..)) => {
                                let row = (place.table, row);
                                self.file(&name, &row);
                                refollow.insert(row);
                            }
                            None => {
                                self.deferred.insert(name.clone());
                            }
                        }
                        continue;
                    }
                    Want::Status(writer, _, record) => self.status_args(&name, writer, *record),
                    Want::Markers(_) => None,
                };
                match args {
                    Some(args) => {
                        self.subscribe(session, want, args, None)?;
                    }
                    None => {
                        self.deferred.insert(name.clone());
                    }
                }
            }
            if next == Wants::default() {
                self.unfile(&name);
            } else {
                self.asked.insert(name, (held.writer, next));
            }
        }
        for row in refollow {
            self.refollow(session, paged, held.writer, row)?;
        }
        for writer in writers {
            let want = Want::Markers(writer.0);
            let wanted =
                self.reading.contains_key(&writer) || (writer == held.writer && held.occupied());
            match (wanted, self.open.contains_key(&want)) {
                (true, false) => {
                    let args = Object::default()
                        .text("kind", "markers")
                        .text("writer", &Hex::encode(&writer.0));
                    self.subscribe(session, want, args, None)?;
                }
                (false, true) => self.close(session, &want),
                _ => {}
            }
        }
        Ok(())
    }

    /// docs/spec/fields/feeds.yaml, Reasked
    fn regranted(&self, session: &Session, name: &str, want: &Want) -> RemoteResult<bool> {
        let Some(open) = self.open.get(want) else {
            return Ok(false);
        };
        if !matches!(want, Want::Chunks(..)) || !self.refused(name) {
            return Ok(false);
        }
        Ok(Self::placed(session, name)?.and_then(|placed| placed.2) != open.grant)
    }

    /// docs/spec/sync/remote.yaml, Transited
    fn status_args(
        &self,
        name: &str,
        writer: &[u8; sequence::WRITER],
        record: Option<u64>,
    ) -> Option<Object> {
        self.wired.get(name).map(|field| {
            let args = Object::default()
                .text("kind", "status")
                .text("writer", &Hex::encode(writer))
                .text("field", field);
            match record {
                Some(record) => args.number("record", i64::try_from(record).unwrap_or(i64::MAX)),
                None => args,
            }
        })
    }

    /// docs/spec/sync/remote.yaml, Transited
    fn reads(name: &str, wants: &Wants, writer: Writer) -> Vec<Want> {
        let chunks = wants.chunks.map(|version| {
            Want::Chunks(
                name.to_owned(),
                version.map(|v| (v.counter, v.nonce)),
                writer.0,
            )
        });
        chunks
            .into_iter()
            .chain(
                wants
                    .status
                    .iter()
                    .map(|(writer, record)| Want::Status(writer.0, name.to_owned(), *record)),
            )
            .collect()
    }

    fn close(&mut self, session: &mut Session, want: &Want) {
        if let Want::Markers(writer) = want {
            self.admitted.remove(writer);
            self.listed.remove(writer);
            self.sealed.remove(writer);
        }
        if let Some(open) = self.open.remove(want) {
            let query = open.subscriber.query();
            let last = self.queries.get_mut(&query).is_none_or(|wants| {
                wants.remove(want);
                wants.is_empty()
            });
            // docs/spec/sync/driver.yaml, Follow
            if last {
                self.queries.remove(&query);
                self.back.remove(&query);
                session.base.unsubscribe(open.subscriber);
            }
        }
    }

    fn subscribe(
        &mut self,
        session: &mut Session,
        want: Want,
        args: Object,
        grant: Option<Grant>,
    ) -> RemoteResult<QueryId> {
        self.subscribe_all(session, vec![(want, grant)], args)
    }

    /// docs/spec/sync/driver.yaml, Follow
    fn subscribe_all(
        &mut self,
        session: &mut Session,
        wants: Vec<(Want, Option<Grant>)>,
        args: Object,
    ) -> RemoteResult<QueryId> {
        let subscriber = session.pull(args.request())?;
        let query = subscriber.query();
        if session.base.latest_results().stamp(&subscriber).is_some() {
            self.unread.insert(query);
        }
        let reads = self.queries.entry(query).or_default();
        for (want, grant) in wants {
            reads.insert(want.clone());
            self.open.insert(want, Open { subscriber, grant });
        }
        Ok(query)
    }

    /// docs/spec/sync/remote.yaml, Transited
    fn placed(session: &Session, name: &str) -> RemoteResult<Option<Placement>> {
        session.store.read(|store| {
            let (place, _) = store.fields().held(&[], |holds| {
                Ok(holds.places.get(name).cloned().map(|place| {
                    let field = holds.fields.get(name);
                    let unwritten = field.and_then(storage::held::Field::unwritten);
                    let origin = field.and_then(storage::held::Field::origin);
                    (place, unwritten, origin)
                }))
            })?;
            let Some((place, unwritten, origin)) = place else {
                return Ok(None);
            };
            let row = super::dispatch::hosted_id_of(store, &place.table, &place.row)?
                .unwrap_or_else(|| place.row.clone());
            let grant = store
                .fields()
                .grant(&place.table, &place.row, &place.name)?;
            Ok(Some((place, row, grant, unwritten, origin)))
        })
    }

    /// docs/spec/fields/feeds.yaml, Reasked
    fn ungranted(&mut self, row: Row, versions: Versions) {
        let followed = self.follows.entry(row.clone()).or_default();
        if let Follow::Unheld { row: unheld } = &followed.follow
            && *unheld == row
        {
            return;
        }
        self.waiting.insert(row.clone());
        self.stirred.insert(row.clone());
        followed.follow = Follow::Ungranted { row, versions };
    }

    /// docs/spec/sync/driver.yaml, Follow
    fn refollow(
        &mut self,
        session: &mut Session,
        paged: &mut Paged,
        writer: Writer,
        row: Row,
    ) -> RemoteResult<()> {
        let versions: Versions = self
            .names(&row)
            .inspect(|_| crate::visit(1))
            .filter_map(|name| {
                let (_, wants) = self.asked.get(name)?;
                Some((name.clone(), wants.chunks?))
            })
            .collect();
        let wants: Vec<Want> = versions
            .iter()
            .map(|(name, version)| {
                Want::Chunks(
                    name.clone(),
                    version.map(|v| (v.counter, v.nonce)),
                    writer.0,
                )
            })
            .collect();
        let asked = match self.follows.get(&row).map(|followed| &followed.follow) {
            Some(
                Follow::Asked { versions: held, .. }
                | Follow::Current { versions: held, .. }
                | Follow::Refused { versions: held, .. },
            ) => *held == versions,
            Some(Follow::Unasked | Follow::Ungranted { .. } | Follow::Unheld { .. }) | None => {
                false
            }
        };
        if asked && wants.iter().all(|want| self.open.contains_key(want)) {
            return Ok(());
        }
        let stale: Vec<Want> = self
            .names(&row)
            .flat_map(|name| self.chunks_of(name).map(|(want, _)| want.clone()))
            .collect();
        for want in &stale {
            self.close(session, want);
        }
        self.stirred.insert(row.clone());
        if versions.is_empty() {
            if let Some(followed) = self.follows.get_mut(&row) {
                followed.follow = Follow::Unasked;
                if followed.names.is_empty() {
                    self.follows.remove(&row);
                }
            }
            self.waiting.remove(&row);
            return Ok(());
        }
        let mut fields = Vec::with_capacity(versions.len());
        let mut grants = Vec::with_capacity(versions.len());
        for (name, version) in &versions {
            let Some((place, hosted, grant, unwritten, origin)) = Self::placed(session, name)?
            else {
                self.deferred.insert(name.clone());
                return Ok(());
            };
            paged.place(
                &place.table,
                &hosted,
                Placed {
                    field: place.name.clone(),
                    name: name.clone(),
                    unwritten: digest(&unwritten.as_ref().unwrap_or(&Value::Null).encode()),
                    origin,
                },
            );
            let field = storage::reference(&place.table, &hosted, &place.name);
            self.wired.insert(name, field.clone());
            let mut asked = Object::default()
                .text("name", &place.name)
                .text("field", &field);
            if let Some(version) = version {
                asked = asked.value("version", crate::push::version(*version));
            }
            if let Some((cap, up_to)) = &grant {
                asked = asked.text("cap", cap).value("upTo", Value::Int64(*up_to));
            }
            fields.push(asked.finish());
            grants.push(grant);
        }
        if grants.iter().any(Option::is_none) {
            self.ungranted(row, versions);
            return Ok(());
        }
        self.waiting.remove(&row);
        let args = Object::default()
            .text("kind", "follow")
            .text("table", &row.0)
            .text("rowId", &row.1)
            .text("writer", &Hex::encode(&writer.0))
            .value("fields", Value::Array(fields));
        let query = self.subscribe_all(session, wants.into_iter().zip(grants).collect(), args)?;
        self.follows.entry(row).or_default().follow = Follow::Asked { query, versions };
        Ok(())
    }
}

/// docs/spec/sync/remote.yaml, Transited
type Grant = (String, i64);

/// docs/spec/sync/remote.yaml, Transited
type Placement = (
    storage::HeldPlace,
    String,
    Option<Grant>,
    Option<Value>,
    Option<u128>,
);

fn version(value: &[u8]) -> RemoteResult<Version> {
    let wire = Spans::exact(value, "held version", &["counter", "nonce"])?;
    let counter = wire.count("counter")?;
    let nonce = u64::from_str_radix(&wire.string("nonce")?, 16).map_err(|_| {
        RemoteError::protocol("embedded:pull held version nonce is not 16 hex digits")
    })?;
    Ok(Version { counter, nonce })
}

fn page(value: &[u8]) -> RemoteResult<Page> {
    let wire = Spans::exact(value, "held row", &["version", "digest"])?;
    let row = wire.present("version").map(version).transpose()?;
    let digest = u128::from_str_radix(&wire.string("digest")?, 16)
        .map_err(|_| RemoteError::protocol("embedded:pull held digest is not hex"))?;
    Ok(Page { row, digest })
}

fn chunks(value: &[u8], writer: Writer, admitted: Option<Admitted>) -> RemoteResult<Chunks> {
    let wire = Spans::exact(
        value,
        "chunks answer",
        &[
            "kind",
            "control",
            "seed",
            "seeded",
            "row",
            "router",
            "directory",
            "nested",
            "chunks",
            "maps",
            "members",
            "own",
            "status",
            "raw",
            "folds",
        ],
    )?;
    let page = page(wire.required("row")?)?;
    let own = wire
        .optional_count("own")?
        .map(|own| u32::try_from(own).map_err(|_| undecoded("own")))
        .transpose()?;
    let kind = wire.string("kind")?;
    match kind.as_str() {
        "unstarted" => Ok(Chunks::Unstarted { page, own }),
        "followed" => Ok(Chunks::Started {
            control: version(wire.required("control")?)?,
            seed: u128::from_str_radix(&wire.string("seed")?, 16).map_err(|_| undecoded("seed"))?,
            seeded: wire.present("seeded").map(version).transpose()?,
            page,
            writer,
            own,
            members: members(&wire)?,
            status: counted(wire.required("status")?)?,
            admitted: admitted.map(Box::new),
            landing: Delivery::Folds(folds(&wire)?),
        }),
        "started" => {
            let control = version(wire.required("control")?)?;
            let seed =
                u128::from_str_radix(&wire.string("seed")?, 16).map_err(|_| undecoded("seed"))?;
            let containers = containers(&wire)?;
            let mut docs = Vec::new();
            for chunk in wire.array("chunks")? {
                let chunk = Spans::exact(chunk, "chunk", &["inc", "chunk"])?;
                let inc = u32::try_from(chunk.count("inc")?).map_err(|_| undecoded("inc"))?;
                docs.push((inc, chunk.bytes("chunk")?));
            }
            let mut maps = Vec::new();
            if wire.present("maps").is_some() {
                for map in wire.array("maps")? {
                    let Ok(Value::Bytes(bytes)) = Value::decode(map) else {
                        return Err(undecoded("map"));
                    };
                    maps.push(Map::read(&mut Reader::new(&bytes)).map_err(|_| undecoded("map"))?);
                }
            }
            let members = members(&wire)?;
            let status = counted(wire.required("status")?)?;
            let admitted = admitted.map(Box::new);
            let raw = wire
                .present("raw")
                .map(|raw| {
                    Value::decode(raw)
                        .map(Box::new)
                        .map_err(|_| undecoded("raw"))
                })
                .transpose()?;
            Ok(Chunks::Started {
                control,
                seed,
                seeded: wire.present("seeded").map(version).transpose()?,
                page,
                writer,
                own,
                members,
                status,
                admitted,
                landing: Delivery::Chunks {
                    containers,
                    docs,
                    maps,
                    raw,
                },
            })
        }
        _ => Err(RemoteError::protocol(
            "embedded:pull chunks answered neither unstarted, started nor followed",
        )),
    }
}

/// docs/spec/fields/log.yaml, Follow
fn folds(wire: &Spans<'_>) -> RemoteResult<Vec<Kept>> {
    let mut folds: Vec<Kept> = Vec::new();
    for fold in wire.array("folds")? {
        let fold = Spans::exact(fold, "fold", &["counter", "nonce", "next", "records"])?;
        let counter = u32::try_from(fold.count("counter")?).map_err(|_| undecoded("counter"))?;
        let records = fold.bytes("records")?;
        let followed = Followed::decode(&[records.as_slice()]).map_err(|_| undecoded("records"))?;
        match folds.last_mut() {
            Some(last) if last.counter == counter => {
                last.followed.records.extend(followed.records);
            }
            _ => folds.push(Kept {
                counter,
                next: u32::try_from(fold.count("next")?).map_err(|_| undecoded("next"))?,
                followed,
            }),
        }
    }
    Ok(folds)
}

/// docs/spec/sync/remote.yaml, Transited
fn containers(wire: &Spans<'_>) -> RemoteResult<Vec<Shape>> {
    let router = wire.bytes("router")?;
    let mut containers = vec![Shape {
        address: Vec::new(),
        router: Router::read(&mut Reader::new(&router)).map_err(|_| undecoded("router"))?,
        shelves: wire.present("directory").map(shelves).transpose()?,
        docs: Vec::new(),
        maps: Vec::new(),
    }];
    if wire.present("nested").is_some() {
        for nested in wire.array("nested")? {
            let nested = Spans::exact(
                nested,
                "nested container",
                &["address", "router", "directory", "docs", "maps"],
            )?;
            let mut address = Vec::new();
            for key in nested.array("address")? {
                let Ok(Value::String(key)) = Value::decode(key) else {
                    return Err(undecoded("address"));
                };
                address.push(key);
            }
            let router = nested.bytes("router")?;
            // docs/spec/fields/kinds.yaml, Composed
            let mut docs = Vec::new();
            if nested.present("docs").is_some() {
                for doc in nested.array("docs")? {
                    let doc = Spans::exact(doc, "chunk", &["inc", "chunk"])?;
                    let inc = u32::try_from(doc.count("inc")?).map_err(|_| undecoded("inc"))?;
                    docs.push((inc, doc.bytes("chunk")?));
                }
            }
            let mut maps = Vec::new();
            if nested.present("maps").is_some() {
                for map in nested.array("maps")? {
                    let Ok(Value::Bytes(bytes)) = Value::decode(map) else {
                        return Err(undecoded("map"));
                    };
                    maps.push(Map::read(&mut Reader::new(&bytes)).map_err(|_| undecoded("map"))?);
                }
            }
            containers.push(Shape {
                address,
                router: Router::read(&mut Reader::new(&router)).map_err(|_| undecoded("router"))?,
                shelves: nested.present("directory").map(shelves).transpose()?,
                docs,
                maps,
            });
        }
    }
    Ok(containers)
}

/// docs/spec/sync/remote.yaml, Transited
fn members(wire: &Spans<'_>) -> RemoteResult<Vec<Named>> {
    let mut named = Vec::new();
    if wire.present("members").is_some() {
        for member in wire.array("members")? {
            let member = Spans::exact(
                member,
                "member",
                &["writer", "status", "ready", "index", "next", "sealed"],
            )?;
            let writer = member.string("writer")?;
            let (status, admission) = member_status(&member)?;
            named.push(Named {
                writer,
                status,
                admission,
            });
        }
    }
    Ok(named)
}

fn shelves(value: &[u8]) -> RemoteResult<Vec<u8>> {
    match Value::decode(value) {
        Ok(Value::Bytes(bytes)) => Ok(bytes),
        _ => Err(undecoded("shelves")),
    }
}

/// docs/spec/sync/remote.yaml, Transited
fn status(value: &[u8]) -> RemoteResult<(Option<Status>, Admission)> {
    let wire = Spans::exact(value, "status answer", &["status", "index", "next"])?;
    member_status(&wire)
}

/// docs/spec/sync/peers.yaml, Moved
fn member_status(wire: &Spans<'_>) -> RemoteResult<(Option<Status>, Admission)> {
    let (ready, index) = admitted(wire)?;
    let next = match wire.present("next") {
        Some(next) => {
            let next = Spans::exact(
                next,
                "successor",
                &["writer", "from", "status", "ready", "index"],
            )?;
            let writer = Hex::array(&next.string("writer")?).ok_or_else(unsucceeded)?;
            let from = u64::try_from(next.integer("from")?).map_err(|_| unsucceeded())?;
            let (ready, index) = admitted(&next)?;
            Some(Next {
                writer: Writer(writer),
                from,
                status: next.present("status").map(counted).transpose()?.flatten(),
                ready,
                index,
            })
        }
        None => None,
    };
    Ok((
        wire.present("status").map(counted).transpose()?.flatten(),
        Admission {
            ready,
            index,
            next,
            sealed: wire.optional_boolean("sealed")? == Some(true),
        },
    ))
}

/// docs/spec/sync/remote.yaml, Transited
fn admitted(wire: &Spans<'_>) -> RemoteResult<(Option<u64>, Option<u32>)> {
    let ready = if wire.present("ready").is_some() {
        Some(u64::try_from(wire.integer("ready")?).map_err(|_| unready())?)
    } else {
        None
    };
    let index = if wire.present("index").is_some() {
        Some(u32::try_from(wire.integer("index")?).map_err(|_| unindexed())?)
    } else {
        None
    };
    Ok((ready, index))
}

/// docs/spec/sync/remote.yaml, Transited
fn counted(status: &[u8]) -> RemoteResult<Option<Status>> {
    if status == [value::Tag::NULL] {
        return Ok(None);
    }
    let status = Spans::exact(status, "status", &["counter", "through"])?;
    let through = if status.present("through").is_some() {
        Some(status.integer("through")?)
    } else {
        None
    };
    Ok(Some(Status {
        counter: status.integer("counter")?,
        through,
    }))
}

/// docs/spec/sync/reclaim.yaml, Sealed
fn listed(value: &[u8]) -> RemoteResult<(&[u8], Option<Admitted>, bool)> {
    let wire = Spans::exact(
        value,
        "markers answer",
        &["markers", "ready", "clock", "sealed"],
    )?;
    let admitted = wire
        .optional_count("ready")?
        .map(|ready| {
            Ok::<_, RemoteError>(Admitted {
                ready,
                clock: wire.count("clock")?,
            })
        })
        .transpose()?;
    Ok((
        wire.required("markers")?,
        admitted,
        wire.optional_boolean("sealed")? == Some(true),
    ))
}

fn markers(
    value: &[u8],
    writer: Writer,
    wired: &Wired,
    (marks, named): (&mut BTreeMap<String, u64>, &mut BTreeMap<u64, String>),
) -> RemoteResult<Vec<Marker>> {
    let wire = Spans::exact(
        value,
        "markers answer",
        &["markers", "ready", "clock", "sealed"],
    )?;
    let mut out = Vec::new();
    for marker in wire.array("markers")? {
        let marker = Spans::exact(marker, "marker", &["id", "field", "flipped"])?;
        let wire = marker.string("id")?;
        let next = u64::try_from(marks.len()).unwrap_or(u64::MAX);
        let id = *marks.entry(wire.clone()).or_insert(next);
        named.entry(id).or_insert(wire);
        let field = marker.string("field")?;
        let Some(name) = wired.name(&field).cloned() else {
            continue;
        };
        let mut flipped = Vec::new();
        for flip in marker.array("flipped")? {
            let flip = Spans::exact(flip, "flipped record", &["counter", "code"])?;
            let counter = flip.integer("counter")?;
            let code = Code::decode(&flip.string("code")?).unwrap_or(Code::Rejected);
            flipped.push((counter, code));
        }
        out.push(Marker {
            id,
            writer,
            field: name,
            flipped,
        });
    }
    Ok(out)
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn undecoded(what: &str) -> RemoteError {
    RemoteError::protocol(&format!(
        "embedded:pull held answer's {what} does not decode"
    ))
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unindexed() -> RemoteError {
    RemoteError::protocol("a status answer's index")
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unready() -> RemoteError {
    RemoteError::protocol("a status answer's ready")
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unsucceeded() -> RemoteError {
    RemoteError::protocol("a status answer's successor")
}
