//! The held fields' subscriptions (`arch/writers/wcutover-wire.md`, Pull): the `chunks`,
//! `status` and `markers` reads [`Held::wanted`] names, held open on `embedded:pull`, and each
//! session transition of their answers taken up whole by [`Held::transition`], with the pairs the
//! page answers named of the held fields' rows ([`Paged`]). A query [`Held::wanted`] stops naming
//! closes; one whose arguments change (a chunk answer's control version) goes as a fresh
//! subscription.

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

/// What a transition settled, and what its transaction wrote: the commits that showed the views
/// it moved, and the `rejected` revisions it kept.
pub(crate) type Taken = (Vec<Settled>, storage::Written);

/// Each refused or replaced record of `settled` is kept as a `rejected` revision of its row, in
/// the transaction that answered it (docs/spec/fields/log.yaml, Settled;
/// docs/spec/mutations/revisions.yaml, Archive).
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

/// A held field of a row the page answers name: the row's field, the held name, the digest of
/// what a row without it reads as, and the digest of the value the field's head was seeded from
/// while no started answer laid it (docs/spec/fields/log.yaml, Unlanded).
struct Placed {
    field: String,
    name: String,
    unwritten: u128,
    origin: Option<u128>,
}

/// The page answers' side of the held fields (docs/spec/fields/merge.yaml, Behind): each row a
/// held field's chunks were asked of, by table and the id the read named, and the pair each answer
/// named of a held field since the held state last took them up, the latest kept.
#[derive(Default)]
pub(crate) struct Paged {
    rows: BTreeMap<String, BTreeMap<String, Vec<Placed>>>,
    pages: BTreeMap<String, Page>,
    /// The value each answer named of a held field whose head was seeded from another, beside
    /// its digest, which the held state re-seeds the field from.
    values: BTreeMap<String, (u128, ::value::Value)>,
    /// The pairs taken from page answers, which the gates count.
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

    /// Notes the pair each of `changes` names of a held field of its row: the row's version entry
    /// for the field and its value's digest.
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

/// The 16 B digest of a held value as its row holds it, as the deployment answers it beside a
/// chunk answer's row version.
fn digest(value: &[u8]) -> u128 {
    let mut hasher = Hasher::new(Domain::PLAIN);
    hasher.fixed(value);
    u128::from_be_bytes(hasher.finish().first_chunk().copied().unwrap_or_default())
}

/// One read the held state holds open. A field's chunks are asked as a writer, so a rotation asks
/// them again as the fresh one (docs/spec/sync/reclaim.yaml, Rotate).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Want {
    Chunks(String, Option<(u64, u64)>, [u8; sequence::WRITER]),
    Status([u8; sequence::WRITER], String, Option<u64>),
    Markers([u8; sequence::WRITER]),
}

/// A held row: its table and hosted row id.
type Row = (String, String);

/// The control version the device holds of each held field of a row it follows, by held name.
type Versions = BTreeMap<String, Option<Version>>;

// docs/spec/sync/driver.yaml, Follow
enum Follow {
    Unasked,
    Asked { query: QueryId, versions: Versions },
    Current { query: QueryId, versions: Versions },
    Refused { query: QueryId, versions: Versions },
}

struct Open {
    subscriber: SubscriberId,
    /// The capability a chunks read carried (docs/spec/fields/feeds.yaml, Reasked).
    grant: Option<Grant>,
}

/// The reads open for the held fields, and each field's wire reference by its held name.
#[derive(Default)]
pub(crate) struct Watch {
    open: BTreeMap<Want, Open>,
    /// The reads each open query is, to find the ones a transition moved: two reads of one
    /// field under its minted and hosted names ask the same query until the minted one closes
    /// (docs/spec/storage/ids.md, Settled).
    queries: BTreeMap<QueryId, BTreeSet<Want>>,
    /// What each held field last asked for and the writer it asked as, and how many fields read
    /// each writer's status.
    asked: BTreeMap<String, (Writer, Wants)>,
    reading: BTreeMap<Writer, usize>,
    /// The fields with a read that could not be named yet, for want of a place or a wire
    /// reference.
    deferred: BTreeSet<String>,
    /// Each held field's row, and each row's follow.
    rows: BTreeMap<String, Row>,
    follows: BTreeMap<Row, Follow>,
    /// The newest result stamp taken up, and the queries opened with a result already held.
    seen: u64,
    unread: BTreeSet<QueryId>,
    /// docs/spec/fields/merge.yaml, Holds: the chunk reads whose answer waits untaken while its
    /// row waits at a bound below the answer's transition, and the held fields they read.
    back: BTreeSet<QueryId>,
    withheld: BTreeSet<String>,
    wired: BTreeMap<String, String>,
    /// Each marker the deployment named, by the number the held state knows it by.
    marks: BTreeMap<String, u64>,
    named: BTreeMap<u64, String>,
    /// Each open markers read's writer's admission as it last answered, none before its first
    /// push admitted, which every chunk and status answer of that writer at a transition is
    /// paired with (docs/spec/sync/reclaim.yaml, Wait); and its markers' bytes, taken up only as
    /// they move.
    admitted: BTreeMap<[u8; sequence::WRITER], Option<Admitted>>,
    listed: BTreeMap<[u8; sequence::WRITER], Vec<u8>>,
    /// The writers whose markers read names them sealed (docs/spec/sync/reclaim.yaml, Sealed).
    sealed: BTreeSet<[u8; sequence::WRITER]>,
    /// How many transitions the held state took up, which the gates count.
    pub(crate) transitions: u64,
}

impl Watch {
    #[cfg(feature = "counters")]
    pub(crate) fn count(&self) -> usize {
        self.open.len()
    }

    /// The deployment's ids of the markers the held state knows by `ids`.
    pub(crate) fn marked(&self, ids: &[u64]) -> Vec<String> {
        ids.iter()
            .filter_map(|id| self.named.get(id).cloned())
            .collect()
    }

    fn follow(&self, name: &str) -> &Follow {
        self.rows
            .get(name)
            .and_then(|row| self.follows.get(row))
            .unwrap_or(&Follow::Unasked)
    }

    fn refused(&self, name: &str) -> bool {
        matches!(self.follow(name), Follow::Refused { .. })
    }

    /// docs/spec/sync/driver.yaml, Follow
    fn answered<'v>(&mut self, name: &str, value: &'v [u8]) -> RemoteResult<&'v [u8]> {
        let follow = self
            .rows
            .get(name)
            .and_then(|row| self.follows.get_mut(row))
            .ok_or_else(|| RemoteError::protocol("a follow answer of a row not asked"))?;
        let (query, versions) = match std::mem::replace(follow, Follow::Unasked) {
            Follow::Asked { query, versions }
            | Follow::Current { query, versions }
            | Follow::Refused { query, versions } => (query, versions),
            Follow::Unasked => {
                return Err(RemoteError::protocol("a follow answer of a row not asked"));
            }
        };
        let at = versions.keys().position(|held| held == name);
        *follow = Follow::Current { query, versions };
        let at = at.ok_or_else(|| undecoded("follow"))?;
        let wire = Spans::exact(value, "follow answer", &["follow"])?;
        wire.array("follow")?
            .nth(at)
            .ok_or_else(|| undecoded("follow"))
    }

    /// docs/spec/storage/ids.md, Settled: each held field the store refiled, `(minted, hosted)`,
    /// keeps its wire reference under the hosted name unless that name holds its own, so an
    /// answer naming the reference finds the field where the held state holds it.
    pub(crate) fn renamed(&mut self, renamed: &[(String, String)]) {
        for (from, to) in renamed {
            if let Some(wire) = self.wired.remove(from) {
                self.wired.entry(to.clone()).or_insert(wire);
            }
        }
    }

    /// The fields a push held bare, each answered unstarted, by the held name its wire reference
    /// was asked under; a reference no read named is no field held here. A push answers no
    /// started chunks: those land by the field's chunks read alone (docs/spec/fields/merge.yaml,
    /// Holds).
    pub(crate) fn landed(
        &self,
        held: &Held,
        landed: Vec<(String, value::Shared)>,
    ) -> RemoteResult<Vec<(String, Chunks)>> {
        let mut out = Vec::with_capacity(landed.len());
        for (field, value) in landed {
            let Some((name, _)) = self.wired.iter().find(|(_, wired)| **wired == field) else {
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

    /// Takes up every answer that moved since the last turn, and the pairs the page answers named,
    /// as one transition, then holds open what the state now names. Answers on `tick` the records
    /// that left pending, and the commits that showed the views the transition moved, before
    /// anything after its commit can fail: a failure ends the driver, the tick carried
    /// (docs/spec/storage/durability.md, Cached).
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
        self.told(session, ts)?;
        self.hold(session, held, paged)
    }

    /// The markers answers of `answered`: each writer's admission cached, a status answer with a
    /// record of a writer whose admission moved answered again, and the markers that changed
    /// put into `transition`. Whether anything moved, and the own writer's admission if it moved.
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

    /// Whether a chunk answer waits untaken for its row to render.
    pub(crate) fn withholding(&self) -> bool {
        !self.back.is_empty()
    }

    /// docs/spec/fields/merge.yaml, Holds: the chunk answers of `answered` whose row waits at a
    /// bound below `ts` leave it, kept back to be taken in the turn the row renders.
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

    /// The placing fields whose chunks answer this transition left unmoved, still current.
    fn current(
        &self,
        session: &mut Session,
        held: &Held,
        answered: &BTreeMap<Want, SubscriberId>,
    ) -> Vec<String> {
        self.open
            .iter()
            .filter_map(|(want, open)| match want {
                Want::Chunks(name, ..)
                    if held.placing(name)
                        && !answered.contains_key(want)
                        && !self.withheld.contains(name)
                        && session.base.lift(open.subscriber).is_some() =>
                {
                    Some(name.clone())
                }
                Want::Chunks(..) | Want::Status(..) | Want::Markers(_) => None,
            })
            .collect()
    }

    /// Takes up every answer that moved since the last transition, and the pairs the page answers
    /// named, as one transition landed in one store pass; none where nothing moved.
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

    /// Every answer that moved since the last transition, and the pairs the page answers named, as
    /// one transition at `ts`, beside the own writer's admission where it moved; none where
    /// nothing moved.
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
        for (want, subscriber) in &answered {
            let writer = match want {
                Want::Chunks(_, _, writer) | Want::Status(writer, _, Some(_)) => Some(writer),
                Want::Status(_, _, None) | Want::Markers(_) => None,
            };
            let admission = match writer {
                Some(writer) => match self.admitted.get(writer) {
                    Some(admission) => *admission,
                    None if self.open.contains_key(&Want::Markers(*writer)) => {
                        self.unread.insert(subscriber.query());
                        continue;
                    }
                    None => None,
                },
                None => None,
            };
            let value = match (session.base.lift(*subscriber), want) {
                (Some(FunctionResult::Value(value)), _) => value,
                (Some(_), Want::Chunks(name, ..)) => {
                    moved = true;
                    if let Some(follow) = self
                        .rows
                        .get(name)
                        .and_then(|row| self.follows.get_mut(row))
                    {
                        *follow = match std::mem::replace(follow, Follow::Unasked) {
                            Follow::Asked { query, versions }
                            | Follow::Current { query, versions }
                            | Follow::Refused { query, versions } => {
                                Follow::Refused { query, versions }
                            }
                            Follow::Unasked => Follow::Unasked,
                        };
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
                    let answer = self.answered(name, value)?;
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
        transition.current = self.current(session, held, &answered);
        moved |= !transition.current.is_empty() && !transition.status.is_empty();
        Ok(moved.then_some((transition, ahead)))
    }

    /// `transition` taken up in one store pass over the held fields it may move, `ahead` the own
    /// writer's admission where it moved.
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

    /// docs/spec/sync/reclaim.yaml, Ahead: the greatest push the store's writer's markers read
    /// names it admitted past the newest one the device holds an answer for, as it moved this
    /// transition (`moved`) or a chunk answer of that writer landing in it carries it, which the
    /// store moves past when it authored none there, and the greatest clock past the ids those
    /// pushes minted.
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

    /// docs/spec/fields/conflicts.yaml, Front: tells the store the held fields whose chunks the
    /// query set at `ts` answered, only after the landing's commit, whose flush raised the clock
    /// past what the chunks carry, so no stamp a gate opens for is drawn below them. A read the
    /// deployment refused ends the gate's wait too, the frame going as it stands for the
    /// deployment to judge, but only while the store stays open: no chunk raised the clock, so it
    /// is kept nowhere (docs/spec/sync/peers.yaml, Stamp). An answer the transition took up is
    /// still held, by its stamp.
    fn told(&self, session: &mut Session, ts: u64) -> RemoteResult<()> {
        let results = session.base.latest_results();
        let answered = |refused: bool| {
            self.open.iter().filter_map(move |(want, open)| match want {
                Want::Chunks(name, ..)
                    if self.refused(name) == refused
                        && !self.withheld.contains(name)
                        && results.stamp(&open.subscriber).is_some() =>
                {
                    Some(name.as_str())
                }
                _ => None,
            })
        };
        let (mut current, mut refused) = (answered(false), answered(true));
        session.store.read(|store| {
            store.session().current(ts, &mut current)?;
            Ok(store.session().refused(ts, &mut refused)?)
        })?;
        Ok(())
    }

    /// Holds open what the fields whose wants moved ask for, and closes what they no longer ask
    /// for; every field after the held state was replaced or rotated.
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
        let mut refollow = BTreeSet::new();
        for name in names {
            let next = held.wants(&name);
            let (asker, last) = self
                .asked
                .remove(&name)
                .unwrap_or_else(|| (held.writer, Wants::default()));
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
                                self.rows.insert(name.clone(), row.clone());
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
                self.rows.remove(&name);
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

    /// docs/spec/fields/feeds.yaml, Reasked: whether `want`, a chunks read of `name` the
    /// deployment refused, was asked under another capability than the one the store holds now.
    fn regranted(&self, session: &Session, name: &str, want: &Want) -> RemoteResult<bool> {
        let Some(open) = self.open.get(want) else {
            return Ok(false);
        };
        if !matches!(want, Want::Chunks(..)) || !self.refused(name) {
            return Ok(false);
        }
        Ok(Self::placed(session, name)?.and_then(|placed| placed.2) != open.grant)
    }

    /// A `status` read of `writer`'s record `record` of the held field `name`, once it has a
    /// wire reference.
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

    /// The reads a field's wants name.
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
            if let Some(wants) = self.queries.get_mut(&query) {
                wants.remove(want);
                if wants.is_empty() {
                    self.queries.remove(&query);
                    self.back.remove(&query);
                }
            }
            session.base.unsubscribe(open.subscriber);
        }
    }

    fn subscribe(
        &mut self,
        session: &mut Session,
        want: Want,
        args: Object,
        grant: Option<Grant>,
    ) -> RemoteResult<QueryId> {
        let subscriber = session.pull(args.request())?;
        let query = subscriber.query();
        if session.base.latest_results().stamp(&subscriber).is_some() {
            self.unread.insert(query);
        }
        self.queries.entry(query).or_default().insert(want.clone());
        self.open.insert(want, Open { subscriber, grant });
        Ok(query)
    }

    /// The held field `name`'s place, hosted row, the capability the store holds for it, and
    /// the digests a page answer's row is told by; none while it has no place.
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

    /// docs/spec/sync/driver.yaml, Follow: `row` asked again as `writer` from the versions its
    /// fields hold, in one `follow` read every chunks read of the row shares, where they moved
    /// or a read of it closed; none while no field of the row asks for its chunks. Each field is
    /// placed for the page answers that carry its row.
    fn refollow(
        &mut self,
        session: &mut Session,
        paged: &mut Paged,
        writer: Writer,
        row: Row,
    ) -> RemoteResult<()> {
        let versions: Versions = self
            .rows
            .iter()
            .filter(|(_, held)| **held == row)
            .filter_map(|(name, _)| {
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
        let asked = match self.follows.get(&row) {
            Some(
                Follow::Asked { versions: held, .. }
                | Follow::Current { versions: held, .. }
                | Follow::Refused { versions: held, .. },
            ) => *held == versions,
            Some(Follow::Unasked) | None => false,
        };
        if asked && wants.iter().all(|want| self.open.contains_key(want)) {
            return Ok(());
        }
        let stale: Vec<Want> = self
            .open
            .keys()
            .filter(
                |want| matches!(want, Want::Chunks(name, ..) if self.rows.get(name) == Some(&row)),
            )
            .cloned()
            .collect();
        for want in &stale {
            self.close(session, want);
        }
        if versions.is_empty() {
            self.follows.remove(&row);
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
            self.wired.insert(name.clone(), field.clone());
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
        let args = Object::default()
            .text("kind", "follow")
            .text("table", &row.0)
            .text("rowId", &row.1)
            .text("writer", &Hex::encode(&writer.0))
            .value("fields", Value::Array(fields));
        let mut query = None;
        for (want, grant) in wants.into_iter().zip(grants) {
            query = Some(self.subscribe(session, want, args.clone(), grant)?);
        }
        if let Some(query) = query {
            self.follows.insert(row, Follow::Asked { query, versions });
        }
        Ok(())
    }
}

/// A capability a page handed a held field and the version it reaches.
type Grant = (String, i64);

/// What [`Watch::placed`] reads of a held field.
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

/// docs/spec/fields/log.yaml, Follow: a followed answer's folds, in order, each fold's parts as
/// one.
fn folds(wire: &Spans<'_>) -> RemoteResult<Vec<Kept>> {
    let mut folds: Vec<Kept> = Vec::new();
    for fold in wire.array("folds")? {
        let fold = Spans::exact(
            fold,
            "fold",
            &["counter", "nonce", "next", "records", "fronts"],
        )?;
        let counter = u32::try_from(fold.count("counter")?).map_err(|_| undecoded("counter"))?;
        let records = fold.bytes("records")?;
        let fronts = fold.present("fronts").map(shelves).transpose()?;
        let followed = Followed::decode(&[records.as_slice()], fronts.as_deref())
            .map_err(|_| undecoded("records"))?;
        match folds.last_mut() {
            Some(last) if last.counter == counter => {
                last.followed.records.extend(followed.records);
                last.followed.fronts.extend(followed.fronts);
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

/// The containers a started chunks answer carries, the root's first.
fn containers(wire: &Spans<'_>) -> RemoteResult<Vec<Shape>> {
    let router = wire.bytes("router")?;
    let mut containers = vec![Shape {
        address: Vec::new(),
        router: Router::read(&mut Reader::new(&router)).map_err(|_| undecoded("router"))?,
        shelves: wire.present("directory").map(shelves).transpose()?,
    }];
    if wire.present("nested").is_some() {
        for nested in wire.array("nested")? {
            let nested = Spans::exact(
                nested,
                "nested container",
                &["address", "router", "directory"],
            )?;
            let mut address = Vec::new();
            for key in nested.array("address")? {
                let Ok(Value::String(key)) = Value::decode(key) else {
                    return Err(undecoded("address"));
                };
                address.push(key);
            }
            let router = nested.bytes("router")?;
            containers.push(Shape {
                address,
                router: Router::read(&mut Reader::new(&router)).map_err(|_| undecoded("router"))?,
                shelves: nested.present("directory").map(shelves).transpose()?,
            });
        }
    }
    Ok(containers)
}

/// The status, push and index of each member writer a chunks answer names.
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

/// A status answer: the writer's status of the field, and what it names of a member's placed
/// record beside it.
fn status(value: &[u8]) -> RemoteResult<(Option<Status>, Admission)> {
    let wire = Spans::exact(value, "status answer", &["status", "index", "next"])?;
    member_status(&wire)
}

/// The status, push and index a status answer or a chunks answer's member names, and the writer
/// that succeeded it (docs/spec/sync/peers.yaml, Moved).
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

/// The push a status answer's writer is decided through and its index, each where it names one.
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

/// A writer's first unfolded row of a field, none where it has none.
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

/// A markers answer's markers, as bytes to tell a moved list by, its writer's admission, and
/// whether the deployment sealed it (docs/spec/sync/reclaim.yaml, Sealed).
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
    wired: &BTreeMap<String, String>,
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
        let Some(name) = wired
            .iter()
            .find_map(|(name, wire)| (*wire == field).then(|| name.clone()))
        else {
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
