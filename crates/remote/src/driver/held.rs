//! The held fields' subscriptions (`arch/writers/wcutover-wire.md`, Pull): the `chunks`,
//! `status` and `markers` reads [`Held::wanted`] names, held open on `embedded:pull`, and each
//! session transition of their answers taken up whole by [`Held::transition`], with the pairs the
//! page answers named of the held fields' rows ([`Paged`]). A query [`Held::wanted`] stops naming
//! closes; one whose arguments change (a chunk answer's control version) goes as a fresh
//! subscription.

use std::collections::{BTreeMap, BTreeSet};

use sequence::Writer;
use sequence::chunk::map::Map;
use sequence::chunk::router::Router;
use value::{Domain, Hasher, Hex, Reader};

use super::session::Session;
use crate::{
    RemoteError, RemoteResult, RemoteTick,
    codec::Object,
    fields::Spans,
    held::{
        Admission, Admitted, Chunks, Code, Held, Marker, Named, Next, Page, Settled, Shape, Status,
        Transition, Version, Wants,
    },
    pull,
    sync::{FunctionResult, QueryId, SubscriberId, Value},
};

/// What a transition settled, and what its transaction wrote: the commits that showed the views
/// it moved, and the `rejected` revisions it kept.
pub(crate) type Taken = (Vec<Settled>, storage::Written);

/// For the bench alone: the settled records, commits and kept revisions `taken` answers, added
/// to [`crate::TAKEN`]`[at]`; how many.
#[cfg(feature = "counters")]
fn tally(taken: &Taken, at: usize) -> u64 {
    let (settled, written) = taken;
    let count = (settled.len() + written.committed.len() + written.kept.len()) as u64;
    crate::TAKEN[at].fetch_add(count, std::sync::atomic::Ordering::Relaxed);
    count
}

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

struct Open {
    subscriber: SubscriberId,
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
    /// The held fields whose latest chunk read the deployment refused.
    refused: BTreeSet<String>,
    /// The newest result stamp taken up, and the queries opened with a result already held.
    seen: u64,
    unread: BTreeSet<QueryId>,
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
    /// For the bench alone: the page pairs and read answers a transition whose commit failed took
    /// up, which the next one is to take up again ([`crate::STUCK`]).
    #[cfg(feature = "counters")]
    retake: Option<(Vec<String>, Vec<Want>)>,
}

/// For the bench alone: a held field's refusal flag and the digest of the value its page answer
/// last named, none where it is not held ([`Held::refusal`]).
#[cfg(feature = "counters")]
type Refusal = Option<(bool, Option<u128>)>;

/// What taking a transition up moved of the reads' state before its commit, which that commit's
/// failure takes back (docs/spec/storage/durability.md, Cached): the stamp taken up through and the
/// queries opened with a result held as they stood, and each markers read's admission, seal and
/// markers, and each chunk read's refusal, it changed, as it stood. A marker's number stays: the
/// next transition numbers it alike.
#[derive(Default)]
struct Rewind {
    seen: u64,
    unread: BTreeSet<QueryId>,
    admitted: Vec<([u8; sequence::WRITER], bool, Option<Admitted>)>,
    sealed: Vec<([u8; sequence::WRITER], bool)>,
    listed: Vec<([u8; sequence::WRITER], Option<Vec<u8>>)>,
    refused: Vec<(String, bool)>,
    #[cfg(feature = "counters")]
    taken: (Vec<String>, Vec<Want>),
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

    /// The chunks a push answered for the held fields it folded in its write, each by the held
    /// name its wire reference was asked under; a reference no read named is no field held here.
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
            out.push((name.clone(), chunks(value.bytes(), held.writer, None)?));
        }
        Ok(out)
    }

    /// Takes up every answer that moved since the last turn, and the pairs the page answers named,
    /// as one transition, then holds open what the state now names. Answers on `tick` the records
    /// that left pending, and the commits that showed the views the transition moved, before
    /// anything after its commit can fail. A transition whose commit failed transiently is taken
    /// up whole again at the next turn, as the answer of a call whose commit failed is settled
    /// again; a committed one whose gate read failed transiently is told at the next turn
    /// (docs/spec/storage/durability.md, Cached).
    pub(crate) fn turn(
        &mut self,
        session: &mut Session,
        held: &mut Held,
        paged: &mut Paged,
        tick: &mut RemoteTick,
    ) -> RemoteResult<()> {
        let ts = u64::try_from(session.base.version().ts.nanos()).unwrap_or(0);
        match self.take(session, held, paged, ts) {
            Ok(taken) => {
                let taken = taken.unwrap_or_default();
                #[cfg(feature = "counters")]
                let failing = tally(&taken, 1) > 0
                    && crate::TOLD.swap(false, std::sync::atomic::Ordering::Relaxed);
                super::dispatch::told(tick, taken);
                #[cfg(feature = "counters")]
                let told = if failing {
                    Err(storage::StorageError::Owner(std::io::ErrorKind::WouldBlock.into()).into())
                } else {
                    self.told(session, ts)
                };
                #[cfg(not(feature = "counters"))]
                let told = self.told(session, ts);
                match told {
                    Err(error) if error.is_transient() => {}
                    told => told?,
                }
            }
            Err(error) if error.is_transient() => {}
            Err(error) => return Err(error),
        }
        self.hold(session, held, paged)
    }

    /// The markers answers of `answered`: each writer's admission cached, a status answer with a
    /// record of a writer whose admission moved answered again, and the markers that changed
    /// put into `transition`. Whether anything moved, and the own writer's admission if it moved.
    fn admit(
        &mut self,
        session: &mut Session,
        held: &Held,
        (answered, transition): (&mut BTreeMap<Want, SubscriberId>, &mut Transition),
        rewind: &mut Rewind,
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
            if resealed {
                rewind.sealed.push((*writer, !sealed));
            }
            let before = self.admitted.insert(*writer, admission);
            if before != Some(admission) {
                rewind
                    .admitted
                    .push((*writer, before.is_some(), before.flatten()));
            }
            if before != Some(admission) || resealed {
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
                let before = self.listed.insert(*writer, list.to_vec());
                rewind.listed.push((*writer, before));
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
                        && session.base.lift(open.subscriber).is_some() =>
                {
                    Some(name.clone())
                }
                Want::Chunks(..) | Want::Status(..) | Want::Markers(_) => None,
            })
            .collect()
    }

    /// docs/spec/storage/durability.md, Cached: the answers and page pairs a transition takes up
    /// leave the reads' state only with its commit; a commit that fails leaves them, and the
    /// reads' admissions and refusals, as they stood, to be taken up again.
    fn take(
        &mut self,
        session: &mut Session,
        held: &mut Held,
        paged: &mut Paged,
        ts: u64,
    ) -> RemoteResult<Option<Taken>> {
        let mut rewind = Rewind {
            seen: self.seen,
            unread: std::mem::take(&mut self.unread),
            ..Rewind::default()
        };
        let landed = match self.transition(session, held, paged, ts, &mut rewind) {
            Ok(Some((transition, ahead))) => Self::land(session, held, transition, ahead).map(Some),
            Ok(None) => Ok(None),
            Err(error) => Err(error),
        };
        let taken = match landed {
            Ok(taken) => taken,
            Err(error) => {
                #[cfg(feature = "counters")]
                {
                    self.retake = Some(rewind.taken.clone());
                }
                self.rewind(rewind);
                return Err(error);
            }
        };
        paged.pages.clear();
        paged.values.clear();
        if taken.is_some() {
            self.transitions += 1;
        }
        #[cfg(feature = "counters")]
        if let Some(taken) = &taken {
            tally(taken, 0);
        }
        Ok(taken)
    }

    /// Every answer that moved since the last transition, and the pairs the page answers named, as
    /// one transition at `ts`, beside the own writer's admission where it moved; none where
    /// nothing moved. What it moves of the reads' state is kept in `rewind`.
    fn transition(
        &mut self,
        session: &mut Session,
        held: &Held,
        paged: &Paged,
        ts: u64,
        rewind: &mut Rewind,
    ) -> RemoteResult<Option<(Transition, Option<Admitted>)>> {
        let mut transition = Transition {
            ts,
            pages: paged
                .pages
                .iter()
                .map(|(name, page)| (name.clone(), *page))
                .collect(),
            rows: paged
                .values
                .iter()
                .map(|(name, (digest, value))| (name.clone(), *digest, value.clone()))
                .collect(),
            ..Transition::default()
        };
        #[cfg(feature = "counters")]
        crate::SNAPSHOT[1].fetch_add(
            (transition.pages.len() + transition.rows.len()) as u64,
            std::sync::atomic::Ordering::Relaxed,
        );
        let results = session.base.latest_results();
        let latest = results.latest();
        let mut answered: BTreeMap<Want, SubscriberId> = results
            .since(self.seen)
            .chain(rewind.unread.iter().copied())
            .flat_map(|query| self.queries.get(&query).into_iter().flatten())
            .filter_map(|want| Some((want.clone(), self.open.get(want)?.subscriber)))
            .collect();
        self.seen = latest;
        let (markers_moved, ahead) =
            self.admit(session, held, (&mut answered, &mut transition), rewind)?;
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
                    if self.refused.insert(name.clone()) {
                        rewind.refused.push((name.clone(), false));
                    }
                    transition.refused.push(name.clone());
                    continue;
                }
                _ => continue,
            };
            if let Want::Chunks(name, ..) = want
                && self.refused.remove(name)
            {
                rewind.refused.push((name.clone(), true));
            }
            let value = value.bytes();
            match want {
                Want::Chunks(name, _, writer) => {
                    moved = true;
                    transition
                        .chunks
                        .push((name.clone(), chunks(value, Writer(*writer), admission)?));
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
        #[cfg(feature = "counters")]
        self.retaken(&transition, &answered, rewind);
        Ok(moved.then_some((transition, ahead)))
    }

    /// For the bench alone: what `transition` takes up, kept in `rewind`, and how many of the page
    /// pairs and read answers the last failed transition took up it leaves untaken, counted
    /// ([`crate::STUCK`]).
    #[cfg(feature = "counters")]
    fn retaken(
        &mut self,
        transition: &Transition,
        answered: &BTreeMap<Want, SubscriberId>,
        rewind: &mut Rewind,
    ) {
        let pages: Vec<String> = transition
            .pages
            .iter()
            .map(|(name, _)| name.clone())
            .collect();
        if let Some((failed, wants)) = self.retake.take() {
            let untaken = failed.iter().filter(|name| !pages.contains(name)).count()
                + wants
                    .iter()
                    .filter(|want| !answered.contains_key(*want))
                    .count();
            crate::STUCK[2].fetch_add(untaken as u64, std::sync::atomic::Ordering::Relaxed);
        }
        rewind.taken = (pages, answered.keys().cloned().collect());
    }

    /// A transition's commit failed: the reads' state stands as it was before it was taken
    /// ([`Rewind`]), each log replayed newest first, since one held name carries the chunk reads
    /// of several writers and each may have moved its refusal.
    fn rewind(&mut self, rewind: Rewind) {
        let Rewind {
            seen,
            unread,
            admitted,
            sealed,
            listed,
            refused,
            ..
        } = rewind;
        self.seen = seen;
        self.unread.extend(unread);
        for (writer, held, before) in admitted.into_iter().rev() {
            if held {
                self.admitted.insert(writer, before);
            } else {
                self.admitted.remove(&writer);
            }
        }
        for (writer, was) in sealed.into_iter().rev() {
            if was {
                self.sealed.insert(writer);
            } else {
                self.sealed.remove(&writer);
            }
        }
        for (writer, before) in listed.into_iter().rev() {
            match before {
                Some(before) => self.listed.insert(writer, before),
                None => self.listed.remove(&writer),
            };
        }
        for (name, was) in refused.into_iter().rev() {
            if was {
                self.refused.insert(name);
            } else {
                self.refused.remove(&name);
            }
        }
    }

    /// `transition` taken up in one store pass over the held fields it may move, `ahead` the own
    /// writer's admission where it moved; the held state stands as it was should the pass's
    /// commit fail (docs/spec/storage/durability.md, Cached).
    fn land(
        session: &Session,
        held: &mut Held,
        transition: Transition,
        ahead: Option<Admitted>,
    ) -> RemoteResult<Taken> {
        let touched = held.moving(&transition);
        held.heard = session.store.read(|store| Ok(store.fields().heard()?))?;
        let ahead = Self::ahead(held.heard, &transition, ahead.map(|own| (held.writer, own)));
        #[cfg(feature = "counters")]
        let mut probed = None;
        held.begin();
        let taken = session.store.write(|store| {
            if let Some((ready, clock)) = ahead {
                store.fields().ahead(ready, clock)?;
            }
            Ok(store.fields().held(&touched, |holds| {
                #[cfg(feature = "counters")]
                let transition = Self::refusing(held, &touched, holds, transition, &mut probed);
                let settled = held
                    .transition(&mut holds.fields, transition)
                    .map_err(storage::StorageError::from)?;
                #[cfg(feature = "counters")]
                if probed.is_some() {
                    return Err(storage::StorageError::Owner(
                        std::io::ErrorKind::WouldBlock.into(),
                    ));
                }
                reject(holds, &settled);
                Ok(settled)
            })?)
        });
        held.end(taken.is_ok());
        #[cfg(feature = "counters")]
        Self::stuck(held, probed);
        taken
    }

    /// For the bench alone ([`crate::REFUSE`]): `transition`, carrying besides a held field the
    /// store holds that it names nowhere, that field's chunk read refused and its page answer
    /// naming another value; its commit then fails, once that moved the held state. `probed`
    /// keeps the field and its holding as it stood.
    #[cfg(feature = "counters")]
    fn refusing(
        held: &Held,
        touched: &[String],
        holds: &storage::Holds,
        mut transition: Transition,
        probed: &mut Option<(String, Refusal)>,
    ) -> Transition {
        if !crate::REFUSE.load(std::sync::atomic::Ordering::Relaxed) {
            return transition;
        }
        let Some(name) = held
            .names()
            .into_iter()
            .find(|name| !touched.contains(name) && holds.fields.contains_key(name))
        else {
            return transition;
        };
        *probed = Some((name.clone(), held.refusal(&name)));
        transition.refused.push(name.clone());
        transition
            .rows
            .push((name, u128::MAX, ::value::Value::Null));
        transition
    }

    /// For the bench alone: what the failed commit [`Self::refusing`] probed left moved of its
    /// field's holding ([`crate::STUCK`]).
    #[cfg(feature = "counters")]
    fn stuck(held: &Held, probed: Option<(String, Refusal)>) {
        use std::sync::atomic::Ordering::Relaxed;
        let Some((name, before)) = probed else {
            return;
        };
        crate::REFUSE.store(false, Relaxed);
        let after = held.refusal(&name);
        let flag = |probe: Refusal| probe.map(|(refused, _)| refused);
        let row = |probe: Refusal| probe.map(|(_, row)| row);
        if flag(after) != flag(before) {
            crate::STUCK[0].fetch_add(1, Relaxed);
        }
        if row(after) != row(before) {
            crate::STUCK[1].fetch_add(1, Relaxed);
        }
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
                    if self.refused.contains(name) == refused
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
                    continue;
                }
                let args = match &want {
                    Want::Chunks(..) => match next.chunks {
                        Some(version) => {
                            self.chunks_args(session, paged, &name, held.writer, version)?
                        }
                        None => None,
                    },
                    Want::Status(writer, _, record) => self.wired.get(&name).map(|field| {
                        let args = Object::default()
                            .text("kind", "status")
                            .text("writer", &Hex::encode(writer))
                            .text("field", field);
                        match record {
                            Some(record) => {
                                args.number("record", i64::try_from(*record).unwrap_or(i64::MAX))
                            }
                            None => args,
                        }
                    }),
                    Want::Markers(_) => None,
                };
                match args {
                    Some(args) => self.subscribe(session, want, args)?,
                    None => {
                        self.deferred.insert(name.clone());
                    }
                }
            }
            if next != Wants::default() {
                self.asked.insert(name, (held.writer, next));
            }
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
                    self.subscribe(session, want, args)?;
                }
                (false, true) => self.close(session, &want),
                _ => {}
            }
        }
        Ok(())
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
                }
            }
            session.base.unsubscribe(open.subscriber);
        }
    }

    fn subscribe(&mut self, session: &mut Session, want: Want, args: Object) -> RemoteResult<()> {
        let subscriber = session.pull(args.request())?;
        let query = subscriber.query();
        if session.base.latest_results().stamp(&subscriber).is_some() {
            self.unread.insert(query);
        }
        self.queries.entry(query).or_default().insert(want.clone());
        self.open.insert(want, Open { subscriber });
        Ok(())
    }

    /// A `chunks` read of the held field `name`: its table, hosted row, name and wire reference,
    /// the writer asking, the device's control version, and the capability it holds. The row is
    /// placed for the page answers that carry it.
    fn chunks_args(
        &mut self,
        session: &Session,
        paged: &mut Paged,
        name: &str,
        writer: Writer,
        version: Option<Version>,
    ) -> RemoteResult<Option<Object>> {
        let place = session.store.read(|store| {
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
        })?;
        let Some((place, row, grant, unwritten, origin)) = place else {
            return Ok(None);
        };
        paged.place(
            &place.table,
            &row,
            Placed {
                field: place.name.clone(),
                name: name.to_owned(),
                unwritten: digest(&unwritten.as_ref().unwrap_or(&Value::Null).encode()),
                origin,
            },
        );
        let field = storage::reference(&place.table, &row, &place.name);
        self.wired.insert(name.to_owned(), field.clone());
        let mut args = Object::default()
            .text("kind", "chunks")
            .text("table", &place.table)
            .text("rowId", &row)
            .text("name", &place.name)
            .text("field", &field)
            .text("writer", &Hex::encode(&writer.0));
        if let Some(version) = version {
            args = args.value("version", crate::push::version(version));
        }
        if let Some((cap, up_to)) = grant {
            args = args.text("cap", &cap).value("upTo", Value::Int64(up_to));
        }
        Ok(Some(args))
    }
}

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
        ],
    )?;
    let page = page(wire.required("row")?)?;
    let own = wire
        .optional_count("own")?
        .map(|own| u32::try_from(own).map_err(|_| undecoded("own")))
        .transpose()?;
    match wire.string("kind")?.as_str() {
        "unstarted" => Ok(Chunks::Unstarted { page, own }),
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
                containers,
                docs,
                maps,
                raw,
            })
        }
        _ => Err(RemoteError::protocol(
            "embedded:pull chunks answered neither unstarted nor started",
        )),
    }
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
