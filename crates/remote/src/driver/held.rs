//! docs/spec/sync/remote.yaml, Transited

use crate::store::Access::Partition;
use std::collections::{BTreeMap, BTreeSet};

use sequence::Writer;
use sequence::chunk::key::Inc;
use sequence::chunk::map::Map;
use sequence::chunk::op::Followed;
use sequence::chunk::router::Router;
use value::{Domain, Hasher, Hex, Reader};

use super::session::Session;
use crate::{
    RemoteError, RemoteResult, RemoteTick,
    codec::Object,
    fields::{Items, Spans},
    held::{
        Admission, Admitted, Chunks, Code, Delivery, Held, Kept, Marker, Named, Next, Page,
        Settled, Shape, Transition, Version, Wants,
    },
    pull,
    sync::{FunctionResult, QueryId, SubscriberId, Value},
};

/// docs/spec/sync/remote.yaml, Transited
pub(crate) type Taken = (Vec<Settled>, storage::Written);

/// docs/spec/fields/log.yaml, Settled; docs/spec/mutations/revisions.yaml, Archive;
/// docs/spec/errors/redaction.yaml, Settlement
pub(crate) fn rejected(
    settled: &[Settled],
    data: Option<&std::sync::Arc<::value::Value>>,
) -> Vec<storage::Rejected> {
    let mut rejected = Vec::new();
    for settled in settled {
        let (field, shown, mutation, archived) = match settled {
            Settled::Refused {
                field,
                code,
                shown,
                mutation,
                ..
            } => (
                field,
                shown,
                mutation,
                storage::Archived::Refused(code.rejection(), data.map(std::sync::Arc::clone)),
            ),
            Settled::Replaced {
                field,
                shown,
                mutation,
                ..
            } => (field, shown, mutation, storage::Archived::Replaced),
            Settled::Folded { .. } => continue,
        };
        rejected.push(storage::Rejected {
            field: field.clone(),
            shown: shown.clone(),
            mutation_id: mutation.id.clone(),
            time: mutation.time,
            archived,
        });
    }
    rejected
}

/// docs/spec/sync/remote.yaml, Transited
#[derive(Clone, Copy, Debug, Eq)]
struct Name([u8; 32]);

impl PartialEq for Name {
    fn eq(&self, other: &Self) -> bool {
        #[cfg(feature = "counters")]
        crate::NAMES_COMPARED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.0 == other.0
    }
}

impl Ord for Name {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        #[cfg(feature = "counters")]
        crate::NAMES_COMPARED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.0.cmp(&other.0)
    }
}

impl PartialOrd for Name {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Name {
    fn decode(text: &str) -> RemoteResult<Self> {
        Hex::array(text)
            .map(Self)
            .ok_or_else(|| undecoded("held field name"))
    }

    fn text(self) -> value::Spelled {
        Hex::spelled(&self.0)
    }

    fn owned(self) -> String {
        self.text().to_owned()
    }
}

/// docs/spec/fields/log.yaml, Unlanded
struct Placed {
    field: String,
    unwritten: u128,
    origin: Option<u128>,
}

/// docs/spec/fields/merge.yaml, Behind
#[derive(Default)]
pub(crate) struct Paged {
    rows: BTreeMap<String, BTreeMap<String, BTreeMap<Name, Placed>>>,
    pages: BTreeMap<Name, Page>,
    /// docs/spec/sync/remote.yaml, Transited
    values: crate::held::Rows,
    /// docs/spec/sync/remote.yaml, Transited
    pub(crate) taken: u64,
    /// docs/spec/sync/driver.yaml, Follow
    pub(crate) moved: BTreeSet<String>,
    /// docs/spec/fields/feeds.yaml, Unrevoked
    pub(crate) ungranted: super::tails::Ungranted,
}

impl Paged {
    fn place(&mut self, (table, row): (&str, &str), name: Name, placed: Placed) {
        self.rows
            .entry(table.to_owned())
            .or_default()
            .entry(row.to_owned())
            .or_default()
            .insert(name, placed);
    }

    /// docs/spec/sync/link.yaml, Folded
    fn names(&self, row: &Row) -> impl Iterator<Item = Name> {
        let (table, row) = &**row;
        self.rows
            .get(table)
            .and_then(|rows| rows.get(row))
            .into_iter()
            .flat_map(BTreeMap::keys)
            .copied()
    }

    /// docs/spec/sync/driver.yaml, Follow; docs/spec/sync/link.yaml, Folded
    fn unplace(&mut self, held: &mut Held, row: &Row) {
        let (table, row) = &**row;
        if let Some(rows) = self.rows.get_mut(table) {
            for name in rows.remove(row).iter().flat_map(BTreeMap::keys) {
                held.unseated(&name.text());
            }
            if rows.is_empty() {
                self.rows.remove(table);
            }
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
                .get(&*change.row.table)
                .and_then(|rows| rows.get(&*change.row.id))
            else {
                continue;
            };
            let fields = sorted(
                ::value::Entries::new(row.bytes())
                    .map_err(|_| RemoteError::protocol("a pulled row is no object"))?,
            );
            let embedded = sorted(
                change
                    .embedded
                    .as_ref()
                    .and_then(|embedded| ::value::Entries::new(embedded.bytes()).ok())
                    .into_iter()
                    .flatten(),
            );
            for (name, held) in placed {
                let value = entry(&fields, &held.field);
                // docs/spec/fields/sealed.yaml, Unindexed
                if value.is_some_and(|(_, value)| value.first() == Some(&::value::Tag::BYTES)) {
                    continue;
                }
                let digest = value.map_or(held.unwritten, |(_, value)| digest(value));
                if held.origin.is_some_and(|origin| origin != digest) {
                    let value = match value {
                        Some((_, bytes)) => ::value::Value::decode(bytes)
                            .map_err(|_| RemoteError::protocol("a pulled row's held value"))?,
                        None => ::value::Value::Null,
                    };
                    self.values
                        .insert(name.owned(), (digest, std::sync::Arc::new(value)));
                }
                let entry = entry(&embedded, &held.field)
                    .map(|(_, entry)| version(entry))
                    .transpose()?;
                self.pages.insert(*name, Page { row: entry, digest });
                self.taken += 1;
            }
        }
        Ok(())
    }
}

/// docs/spec/sync/remote.yaml, Transited
#[cfg(feature = "counters")]
pub struct Statuses(u32);

#[cfg(feature = "counters")]
impl Statuses {
    #[must_use]
    pub const fn new(count: u32) -> Self {
        Self(count)
    }

    /// docs/spec/sync/remote.yaml, Transited
    #[must_use]
    pub fn compared(&self) -> Option<u64> {
        let name = Name([0; 32]);
        let asker = Writer([u8::MAX; sequence::WRITER]);
        let mut wants = Wants {
            chunks: Some(None),
            ..Wants::default()
        };
        for at in 0..self.0 {
            let mut writer = [0; sequence::WRITER];
            if let Some(head) = writer.first_chunk_mut::<4>() {
                *head = at.to_be_bytes();
            }
            wants.status.insert(Writer(writer), Some(1));
        }
        let watch = Watch::default();
        let asks = Watch::reads(name, &wants, asker);
        let before = crate::ASKS_COMPARED.load(std::sync::atomic::Ordering::Relaxed);
        let unasked = watch.unasked(name, &wants, asker, &wants, &asks);
        let compared = crate::ASKS_COMPARED.load(std::sync::atomic::Ordering::Relaxed) - before;
        let first = *wants.status.keys().next()?;
        let mut next = wants.clone();
        next.status.insert(first, Some(2));
        let moved = watch.unasked(
            name,
            &wants,
            asker,
            &next,
            &Watch::reads(name, &next, asker),
        );
        (unasked.is_empty() && moved == [Want::Status(first.0, name, Some(1))])
            .then(|| compared / u64::from(self.0.max(1)))
    }
}

/// docs/spec/sync/remote.yaml, Transited
#[cfg(feature = "counters")]
pub struct Wide(u32);

#[cfg(feature = "counters")]
impl Wide {
    #[must_use]
    pub const fn new(width: u32) -> Self {
        Self(width)
    }

    fn named(at: u32) -> Name {
        let mut name = [0; 32];
        if let Some(head) = name.first_chunk_mut::<4>() {
            *head = at.to_be_bytes();
        }
        Name(name)
    }

    /// docs/spec/fields/log.yaml, Unlanded
    #[must_use]
    pub fn placed(&self) -> u64 {
        let mut paged = Paged::default();
        let before = crate::NAMES_COMPARED.load(std::sync::atomic::Ordering::Relaxed);
        for at in 0..self.0 {
            let placed = Placed {
                field: format!("f{at}"),
                unwritten: 0,
                origin: None,
            };
            paged.place(("t", "r"), Self::named(at), placed);
        }
        let compared = crate::NAMES_COMPARED.load(std::sync::atomic::Ordering::Relaxed) - before;
        compared / u64::from(self.0.max(1))
    }

    /// docs/spec/sync/remote.yaml, Transited
    #[must_use]
    pub fn taken(&self) -> Option<u64> {
        let mut paged = Paged::default();
        let (mut row, mut embedded) = (::value::Object::new(), ::value::Object::new());
        for at in 0..self.0 {
            paged.place(
                ("t", "r"),
                Self::named(at),
                Placed {
                    field: format!("f{at}"),
                    unwritten: 0,
                    origin: None,
                },
            );
            row.insert(format!("f{at}"), Value::Float64(f64::from(at)));
            let mut version = ::value::Object::new();
            version.insert("counter", Value::Float64(1.0));
            version.insert("nonce", Value::String("0000000000000001".to_owned()));
            embedded.insert(format!("f{at}"), Value::Object(version));
        }
        let change = pull::PullChange {
            row: pull::Pulled {
                table: "t".into(),
                id: "r".into(),
                row: Some(::value::Shared::new(Value::Object(row).encode())),
            },
            plain: Hasher::new(Domain::PLAIN).finish(),
            fingerprint: storage::Fingerprint::new(b"t", b"r", "", None, (None, None)),
            caps: Box::default(),
            embedded: Some(::value::Shared::new(Value::Object(embedded).encode())),
            lineage: None,
            pairs: storage::Packed::default(),
            units: None,
        };
        let before = ::value::WALKED.load(std::sync::atomic::Ordering::Relaxed);
        paged.take(std::slice::from_ref(&change)).ok()?;
        let walked = ::value::WALKED.load(std::sync::atomic::Ordering::Relaxed) - before;
        (paged.taken == u64::from(self.0)).then(|| walked / u64::from(self.0.max(1)))
    }
}

/// docs/spec/sync/remote.yaml, Transited
fn sorted<'a>(entries: impl Iterator<Item = (&'a str, &'a [u8])>) -> Vec<(&'a str, &'a [u8])> {
    let mut entries: Vec<_> = entries.collect();
    entries.sort_by_key(|(name, _)| *name);
    entries
}

/// docs/spec/sync/remote.yaml, Transited
fn entry<'a>(entries: &[(&'a str, &'a [u8])], field: &str) -> Option<(&'a str, &'a [u8])> {
    entries
        .binary_search_by(|(name, _)| (*name).cmp(field))
        .ok()
        .and_then(|at| entries.get(at).copied())
}

/// docs/spec/sync/remote.yaml, Transited
fn digest(value: &[u8]) -> u128 {
    let mut hasher = Hasher::new(Domain::PLAIN);
    hasher.fixed(value);
    u128::from_be_bytes(hasher.finish().first_chunk().copied().unwrap_or_default())
}

/// docs/spec/sync/reclaim.yaml, Rotate
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Want {
    Chunks(Name, Option<(u64, u64)>, [u8; sequence::WRITER]),
    Status([u8; sequence::WRITER], Name, Option<u64>),
    Markers([u8; sequence::WRITER], Of),
}

/// docs/spec/sync/reclaim.yaml, Ahead
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Of {
    Current,
    Member,
}

/// docs/spec/sync/remote.yaml, Transited
type Row = std::sync::Arc<(String, String)>;

/// docs/spec/sync/remote.yaml, Transited
type Versions = Vec<(Name, Basis)>;

/// docs/spec/sync/remote.yaml, Transited; docs/spec/sync/peers.yaml, Placed
#[derive(Clone, PartialEq, Eq)]
struct Basis {
    version: Option<Version>,
    members: BTreeSet<Writer>,
}

/// docs/spec/sync/driver.yaml, Follow
#[derive(Default)]
struct RowFollow {
    names: Vec<Name>,
    follow: Follow,
    cost: Option<Cost>,
}

/// docs/spec/sync/driver.yaml, Follow
type Cost = [u64; 3];

/// docs/spec/sync/remote.yaml, Keyless
pub(crate) enum Unhanded<'a> {
    Asks,
    Waits(Row, &'a mut Waits),
}

/// docs/spec/sync/remote.yaml, Keyless
#[derive(Debug, Default)]
pub(crate) enum Waits {
    /// docs/spec/sync/remote.yaml, Keyless
    #[default]
    Unwaited,
    /// docs/spec/sync/driver.yaml, Follow
    Owed(u64),
    /// docs/spec/sync/driver.yaml, Follow
    Reasked(u64),
    /// docs/spec/sync/driver.yaml, Follow
    Spent,
}

/// docs/spec/sync/driver.yaml, Follow
struct Zipped<'v> {
    items: BTreeMap<Name, &'v [u8]>,
    costs: BTreeMap<QueryId, Cost>,
}

/// docs/spec/sync/remote.yaml, Transited
#[derive(Default)]
struct Wired {
    wires: BTreeMap<Name, Name>,
    names: BTreeMap<Name, Name>,
}

impl Wired {
    fn get(&self, name: Name) -> Option<Name> {
        self.wires.get(&name).copied()
    }

    fn name(&self, wire: &str) -> Option<Name> {
        crate::visit(1);
        self.names.get(&Name::decode(wire).ok()?).copied()
    }

    fn insert(&mut self, name: Name, wire: Name) {
        if let Some(was) = self.wires.insert(name, wire)
            && was != wire
        {
            self.names.remove(&was);
        }
        self.names.insert(wire, name);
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
    /// docs/spec/fields/feeds.yaml, Unrevoked
    Refused {
        query: QueryId,
        versions: Versions,
        waits: Waits,
    },
    /// docs/spec/fields/feeds.yaml, Renewed
    Renewed {
        query: QueryId,
        versions: Versions,
        waits: Waits,
    },
    /// docs/spec/sync/driver.yaml, Follow
    Queued {
        push: (Name, i64),
    },
    /// docs/spec/fields/feeds.yaml, Reasked
    Ungranted {
        row: Row,
        waits: Waits,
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
    /// docs/spec/sync/driver.yaml, Follow
    asks: BTreeMap<QueryId, Vec<Row>>,
    /// docs/spec/sync/remote.yaml, Transited
    asked: BTreeMap<Name, (Writer, Wants)>,
    reading: BTreeMap<Writer, usize>,
    /// docs/spec/sync/remote.yaml, Transited
    deferred: BTreeSet<Name>,
    /// docs/spec/sync/remote.yaml, Transited
    rows: BTreeMap<Name, Row>,
    follows: BTreeMap<Row, RowFollow>,
    /// docs/spec/fields/feeds.yaml, Reasked
    reasked: BTreeSet<Row>,
    /// docs/spec/fields/feeds.yaml, Reasked
    pub(crate) granted: Vec<(String, String)>,
    /// docs/spec/sync/driver.yaml, Follow
    unreached: BTreeSet<Row>,
    /// docs/spec/sync/peers.yaml, Enrolled
    placing: BTreeSet<Name>,
    /// docs/spec/sync/remote.yaml, Transited
    seen: u64,
    unread: BTreeSet<QueryId>,
    /// docs/spec/fields/merge.yaml, Holds
    back: BTreeSet<QueryId>,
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
    told: BTreeMap<Row, (storage::RowKey, Vec<String>)>,
    /// docs/spec/queries/watches.yaml, Late
    stirred: BTreeSet<Row>,
    /// docs/spec/sync/driver.yaml, Follow
    owing: BTreeSet<Row>,
}

#[derive(Default)]
struct Changes {
    seen: u64,
    unread: BTreeSet<QueryId>,
    back: BTreeSet<QueryId>,
    withheld: BTreeSet<Name>,
    admissions: BTreeMap<Writer, (Option<Admitted>, bool)>,
    listed: BTreeMap<[u8; sequence::WRITER], Vec<u8>>,
    marks: BTreeMap<String, u64>,
    follows: BTreeMap<Row, Response>,
    costs: BTreeMap<QueryId, Cost>,
    lifted: BTreeSet<SubscriberId>,
}

enum Response {
    Current,
    Refused,
    /// docs/spec/fields/feeds.yaml, Renewed
    Renewed,
    /// docs/spec/sync/driver.yaml, Follow
    Unreached,
}

impl Response {
    /// docs/spec/sync/driver.yaml, Follow
    fn follow(&self, query: QueryId, versions: Versions, waits: Waits) -> Follow {
        match self {
            Self::Current => Follow::Current { query, versions },
            Self::Refused => Follow::Refused {
                query,
                versions,
                waits,
            },
            Self::Renewed => Follow::Renewed {
                query,
                versions,
                waits,
            },
            Self::Unreached => Follow::Unasked,
        }
    }
}

/// docs/spec/sync/driver.yaml, Follow
type Read<'a> = (Name, &'a [u8], Writer, Option<(u64, u64)>);

#[derive(Default)]
struct Plan<'a> {
    edits: Transition,
    chunks: Vec<Read<'a>>,
}

impl Watch {
    /// docs/spec/sync/driver.yaml, Follow; docs/spec/sync/remote.yaml, Counted
    #[cfg(feature = "counters")]
    pub(crate) fn follows(&self) -> usize {
        self.follows.len()
    }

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

    fn follow(&self, name: Name) -> &Follow {
        self.rows
            .get(&name)
            .and_then(|row| self.follows.get(row))
            .map_or(&Follow::Unasked, |followed| &followed.follow)
    }

    /// docs/spec/sync/driver.yaml, Follow; docs/spec/fields/base.yaml, Trailed
    pub(crate) fn followed(&self, name: &str) -> bool {
        Name::decode(name).is_ok_and(|name| !matches!(self.follow(name), Follow::Unasked))
    }

    /// docs/spec/fields/sequencer.yaml, Lag
    pub(crate) fn listed(&self, name: &str, seats: &super::rows::Seats) -> bool {
        Name::decode(name)
            .is_ok_and(|name| self.rows.get(&name).is_some_and(|row| seats.holds(row)))
    }

    /// docs/spec/sync/driver.yaml, Follow
    fn standing(&self, name: Name, asks: &mut [Want]) {
        if !matches!(self.follow(name), Follow::Current { .. }) {
            return;
        }
        for ask in asks {
            if let Want::Chunks(_, _, writer) = *ask
                && let Some(open) = self.opened(name, writer)
            {
                *ask = open;
            }
        }
    }

    /// docs/spec/sync/driver.yaml, Follow
    fn opened(&self, name: Name, writer: [u8; sequence::WRITER]) -> Option<Want> {
        self.chunks_of(name)
            .map(|(want, _)| *want)
            .find(|want| matches!(want, Want::Chunks(_, _, open) if *open == writer))
    }

    fn row(&self, row: Row) -> Row {
        self.follows
            .get_key_value(&row)
            .map_or(row, |(held, _)| std::sync::Arc::clone(held))
    }

    /// docs/spec/sync/peers.yaml, Placed
    pub(crate) fn rejoin(&mut self, name: &str) {
        if let Some(row) = Name::decode(name)
            .ok()
            .and_then(|name| self.rows.get(&name))
        {
            self.reasked.insert(std::sync::Arc::clone(row));
        }
    }

    /// docs/spec/sync/driver.yaml, Follow
    fn file(&mut self, name: Name, row: Row) {
        let row = self.row(row);
        if let Some(was) = self.rows.insert(name, std::sync::Arc::clone(&row))
            && was != row
            && let Some(followed) = self.follows.get_mut(&was)
            && let Ok(at) = followed.names.binary_search(&name)
        {
            followed.names.remove(at);
        }
        let names = &mut self.follows.entry(row).or_default().names;
        if let Err(at) = names.binary_search(&name) {
            names.insert(at, name);
        }
    }

    /// docs/spec/sync/driver.yaml, Follow
    fn names(&self, row: &Row) -> impl Iterator<Item = Name> {
        self.follows
            .get(row)
            .map(|followed| &followed.names)
            .into_iter()
            .flatten()
            .copied()
    }

    /// docs/spec/sync/driver.yaml, Follow
    fn unfile(&mut self, name: Name) {
        if let Some(row) = self.rows.remove(&name)
            && let Some(followed) = self.follows.get_mut(&row)
            && let Ok(at) = followed.names.binary_search(&name)
        {
            followed.names.remove(at);
            if followed.names.is_empty() {
                self.reasked.insert(row);
            }
        }
    }

    /// docs/spec/fields/feeds.yaml, Reasked, Renewed
    fn spent(&self, name: Name) -> bool {
        matches!(
            self.follow(name),
            Follow::Refused { .. } | Follow::Renewed { .. }
        )
    }

    /// docs/spec/fields/feeds.yaml, Reasked
    fn outrun(&self, name: Name, moved: &BTreeSet<String>) -> bool {
        matches!(self.follow(name), Follow::Asked { .. }) && moved.contains(&*name.text())
    }

    /// docs/spec/sync/driver.yaml, Follow
    fn apply(
        &mut self,
        session: &mut Session,
        held: &mut Held,
        paged: &mut Paged,
        changes: Changes,
        delta: Option<crate::held::Delta>,
    ) {
        if let Some(delta) = delta {
            held.apply(delta);
            self.transitions += 1;
        }
        paged.pages.clear();
        paged.values.clear();
        self.seen = changes.seen;
        self.unread = changes.unread;
        self.back = changes.back;
        self.listed.extend(changes.listed);
        for (writer, (admission, sealed)) in changes.admissions {
            self.admitted.insert(writer.0, admission);
            if sealed {
                self.sealed.insert(writer.0);
            } else {
                self.sealed.remove(&writer.0);
            }
        }
        for (wire, id) in changes.marks {
            self.named.insert(id, wire.clone());
            self.marks.insert(wire, id);
        }
        for subscriber in changes.lifted {
            drop(session.base.lift(subscriber));
        }
        for (row, response) in changes.follows {
            if let Some(RowFollow { follow, cost, .. }) = self.follows.get_mut(&row)
                && let Follow::Asked { query, .. } | Follow::Current { query, .. } = follow
                && let Some(answered) = changes.costs.get(query)
            {
                *cost = Some(*answered);
            }
            if matches!(response, Response::Unreached) {
                self.carry(session, &row);
                continue;
            }
            if let Some(RowFollow { follow, .. }) = self.follows.get_mut(&row) {
                *follow = match std::mem::take(follow) {
                    Follow::Asked { query, versions } | Follow::Current { query, versions } => {
                        response.follow(query, versions, Waits::Unwaited)
                    }
                    Follow::Refused {
                        query,
                        versions,
                        waits,
                    }
                    | Follow::Renewed {
                        query,
                        versions,
                        waits,
                    } => response.follow(query, versions, waits),
                    other => other,
                };
            }
            // docs/spec/sync/driver.yaml, Follow
            if matches!(response, Response::Refused | Response::Renewed) {
                if let Some(RowFollow {
                    follow: Follow::Refused { waits, .. } | Follow::Renewed { waits, .. },
                    ..
                }) = self.follows.get_mut(&row)
                    && let Waits::Owed(_) | Waits::Spent = waits
                {
                    *waits = Waits::Unwaited;
                }
                self.owing.insert(std::sync::Arc::clone(&row));
            }
            // docs/spec/fields/feeds.yaml, Unrevoked
            if matches!(response, Response::Refused) {
                let names: Vec<Name> = self.names(&row).collect();
                self.deferred.extend(names);
            }
            // docs/spec/fields/feeds.yaml, Renewed
            if matches!(response, Response::Renewed) {
                let names: Vec<Name> = self.names(&row).collect();
                self.deferred.extend(names);
                self.reasked.insert(std::sync::Arc::clone(&row));
            }
            self.stirred.insert(row);
        }
    }

    /// docs/spec/sync/driver.yaml, Follow
    fn blocked(
        &self,
        answered: &BTreeMap<Want, SubscriberId>,
        changes: &Changes,
    ) -> BTreeSet<SubscriberId> {
        answered
            .iter()
            .filter(|(want, _)| match want {
                Want::Status(writer, _, Some(_)) => {
                    !self.admitted.contains_key(writer)
                        && !changes.admissions.contains_key(&Writer(*writer))
                        && self.open.contains_key(&Want::Markers(*writer, Of::Member))
                }
                Want::Chunks(..) | Want::Status(_, _, None) | Want::Markers(..) => false,
            })
            .map(|(_, subscriber)| *subscriber)
            .collect()
    }

    /// docs/spec/sync/driver.yaml, Follow
    fn answers<'a>(
        session: &'a Session,
        answered: &BTreeMap<Want, SubscriberId>,
        blocked: &BTreeSet<SubscriberId>,
    ) -> BTreeMap<SubscriberId, &'a FunctionResult> {
        let mut lifted = BTreeMap::new();
        for (want, subscriber) in answered {
            if !matches!(want, Want::Markers(..))
                && !blocked.contains(subscriber)
                && !lifted.contains_key(subscriber)
                && let Some(result) = session.base.latest_results().get(subscriber)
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
        lifted: &BTreeMap<SubscriberId, &'v FunctionResult>,
    ) -> RemoteResult<Zipped<'v>> {
        let mut queries = BTreeSet::new();
        for (want, subscriber) in answered {
            if let Want::Chunks(..) = want {
                queries.insert(*subscriber);
            }
        }
        let mut zipped = BTreeMap::new();
        let mut costs = BTreeMap::new();
        for subscriber in queries {
            let (Some(FunctionResult::Value(value)), Some(rows)) = (
                lifted.get(&subscriber).copied(),
                self.asks.get(&subscriber.query()),
            ) else {
                continue;
            };
            let wire = Spans::exact(value.bytes(), "follow answer", &["follow", "cost"])?;
            let cost = Spans::open(wire.required("cost")?, "follow cost")?;
            costs.insert(
                subscriber.query(),
                [
                    cost.count("databaseQueries")?,
                    cost.count("documentsRead")?,
                    cost.count("bytesRead")?,
                ],
            );
            let mut answers = wire.array("follow")?;
            for row in rows {
                let answer = answers.next().ok_or_else(|| undecoded("follow"))?;
                let Some(
                    Follow::Asked { query, versions }
                    | Follow::Current { query, versions }
                    | Follow::Refused {
                        query, versions, ..
                    }
                    | Follow::Renewed {
                        query, versions, ..
                    },
                ) = self.follows.get(row).map(|followed| &followed.follow)
                else {
                    continue;
                };
                if *query != subscriber.query() {
                    continue;
                }
                if answer.first() == Some(&value::Tag::NULL) {
                    zipped.extend(versions.iter().map(|(name, _)| (*name, answer)));
                    continue;
                }
                let mut items = Items::decode(answer).ok_or_else(|| undecoded("follow"))?;
                for (name, _) in versions {
                    crate::visit(1);
                    let item = items.next().ok_or_else(|| undecoded("follow"))?;
                    zipped.insert(*name, item);
                }
            }
        }
        Ok(Zipped {
            items: zipped,
            costs,
        })
    }

    /// docs/spec/fields/merge.yaml, Holds
    pub(crate) fn landed(
        &self,
        held: &Held,
        landed: &[(String, value::Shared)],
    ) -> RemoteResult<Vec<(String, Chunks)>> {
        let mut out = Vec::with_capacity(landed.len());
        for (field, value) in landed {
            let Some(name) = self.wired.name(field) else {
                continue;
            };
            let chunks = chunks(value.bytes(), held.writer)?;
            if matches!(chunks, Chunks::Started { .. }) {
                return Err(RemoteError::protocol(
                    "a push answered a held field's started chunks",
                ));
            }
            out.push((name.owned(), chunks));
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
        seats: &mut super::rows::Seats,
    ) -> RemoteResult<()> {
        let ts = u64::try_from(session.base.version().ts.nanos()).unwrap_or(0);
        if let Some(taken) = self.take(session, held, paged, ts)? {
            super::dispatch::told(tick, taken);
        }
        #[cfg(feature = "counters")]
        let _resolutions = crate::Resolutions::open();
        let mut placements = self.hold(session, held, paged, seats)?;
        self.tell(session, tick, &mut placements)
    }

    /// docs/spec/queries/watches.yaml, Late
    fn tell(
        &mut self,
        session: &Session,
        tick: &mut RemoteTick,
        placements: &mut Placements,
    ) -> RemoteResult<()> {
        if self.stirred.is_empty() {
            return Ok(());
        }
        session.store.step(Partition, |store| {
            while let Some(row) = self.stirred.first().cloned() {
                // docs/spec/fields/feeds.yaml, Renewed; docs/spec/queries/watches.yaml, Late
                let asked = match self.follows.get(&row).map(|followed| &followed.follow) {
                    Some(Follow::Asked { .. } | Follow::Queued { .. }) => true,
                    Some(Follow::Renewed { waits, .. } | Follow::Refused { waits, .. }) => {
                        !matches!(waits, Waits::Spent)
                    }
                    _ => false,
                };
                if asked && !self.told.contains_key(&row) {
                    let mut stored = None;
                    let mut fields = Vec::new();
                    for name in self.names(&row) {
                        if let Some(place) = Self::located(store, placements, name)? {
                            stored.get_or_insert_with(|| storage::RowKey {
                                table: place.table.clone(),
                                document_id: place.row.clone(),
                            });
                            fields.push(place.name);
                        }
                    }
                    if let Some(stored) = stored {
                        tick.events
                            .push(crate::TickEvent::Behind(stored.clone(), fields.clone()));
                        self.told.insert(row, (stored, fields));
                    }
                } else if !asked && let Some((stored, fields)) = self.told.remove(&row) {
                    tick.events.push(crate::TickEvent::Caught(stored, fields));
                }
                self.stirred.pop_first();
            }
            Ok(())
        })
    }

    /// docs/spec/sync/driver.yaml, Follow
    pub(crate) fn spend(
        &mut self,
        session: &Session,
        newest: Option<u64>,
        answered: &dyn Fn(u64) -> bool,
    ) -> RemoteResult<bool> {
        let mut spent = false;
        for row in std::mem::take(&mut self.owing) {
            let landed = match self.follows.get(&row).map(|followed| &followed.follow) {
                Some(Follow::Refused { waits, .. } | Follow::Renewed { waits, .. }) => {
                    match waits {
                        Waits::Unwaited => newest.is_some_and(answered),
                        Waits::Owed(through) => answered(*through),
                        Waits::Reasked(_) | Waits::Spent => false,
                    }
                }
                _ => continue,
            };
            let spent_now = landed && !self.waited(session, &row)?;
            let Some(RowFollow {
                follow: Follow::Refused { waits, .. } | Follow::Renewed { waits, .. },
                ..
            }) = self.follows.get_mut(&row)
            else {
                continue;
            };
            if spent_now {
                *waits = Waits::Spent;
            } else if let (Waits::Unwaited, Some(newest)) = (&waits, newest) {
                *waits = Waits::Owed(newest);
            }
            if let Waits::Spent = waits {
                self.stirred.insert(row);
                spent = true;
            } else {
                self.owing.insert(row);
            }
        }
        Ok(spent)
    }

    /// docs/spec/queries/watches.yaml, Late
    pub(crate) fn reconnected(&mut self) {
        self.stirred
            .extend(std::mem::take(&mut self.told).into_keys());
    }

    /// docs/spec/sync/remote.yaml, Transited
    fn admit(
        &self,
        session: &Session,
        answered: &mut BTreeMap<Want, SubscriberId>,
        transition: &mut Transition,
        changes: &mut Changes,
    ) -> RemoteResult<bool> {
        let mut moved = false;
        let mut members = Vec::new();
        for (want, subscriber) in answered.iter() {
            let Want::Markers(writer, of) = want else {
                continue;
            };
            changes.lifted.insert(*subscriber);
            let Some(FunctionResult::Value(value)) = session.base.latest_results().get(subscriber)
            else {
                continue;
            };
            let value = value.bytes();
            let (list, admission, sealed) = listed(value)?;
            if *of == Of::Member
                && (self.admitted.get(writer) != Some(&admission)
                    || self.sealed.contains(writer) != sealed)
            {
                changes
                    .admissions
                    .insert(Writer(*writer), (admission, sealed));
                members.extend(
                    self.open
                        .iter()
                        .filter(|(other, _)| {
                            matches!(other, Want::Status(member, _, Some(_)) if member == writer)
                        })
                        .map(|(other, open)| (*other, open.subscriber)),
                );
            }
            if self.listed.get(writer).map(Vec::as_slice) != Some(list) {
                changes.listed.insert(*writer, list.to_vec());
                moved = true;
                let ids = (&self.marks, &mut changes.marks);
                transition
                    .markers
                    .extend(markers(value, Writer(*writer), &self.wired, ids)?);
            }
        }
        for (want, subscriber) in members {
            answered.entry(want).or_insert(subscriber);
        }
        Ok(moved)
    }

    /// docs/spec/sync/remote.yaml, Transited
    pub(crate) fn withholding(&self) -> bool {
        !self.back.is_empty()
    }

    /// docs/spec/fields/merge.yaml, Holds
    fn withhold(
        changes: &mut Changes,
        session: &Session,
        answered: &mut BTreeMap<Want, SubscriberId>,
        ts: u64,
    ) -> RemoteResult<()> {
        let names: Vec<String> = answered
            .keys()
            .filter_map(|want| match want {
                Want::Chunks(name, ..) => Some(name.owned()),
                Want::Status(..) | Want::Markers(..) => None,
            })
            .collect();
        if names.is_empty() {
            return Ok(());
        }
        let ts = i64::try_from(ts).unwrap_or(i64::MAX);
        changes.withheld = session
            .store
            .step(Partition, |store| Ok(store.fields().waiting(&names, ts)?))?
            .iter()
            .map(|name| Name::decode(name))
            .collect::<RemoteResult<_>>()?;
        if changes.withheld.is_empty() {
            return Ok(());
        }
        let (withheld, back) = (&mut changes.withheld, &mut changes.back);
        // docs/spec/sync/driver.yaml, Follow
        for (want, subscriber) in answered.iter() {
            if let Want::Chunks(name, ..) = want
                && withheld.contains(name)
            {
                back.insert(subscriber.query());
            }
        }
        answered.retain(|want, subscriber| match want {
            Want::Chunks(name, ..) if back.contains(&subscriber.query()) => {
                withheld.insert(*name);
                false
            }
            Want::Chunks(..) | Want::Status(..) | Want::Markers(..) => true,
        });
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Transited
    fn current(
        &self,
        session: &Session,
        held: &Held,
        answered: &BTreeMap<Want, SubscriberId>,
        changes: &Changes,
    ) -> RemoteResult<Vec<String>> {
        let every = if held.dirtied().is_none() {
            held.names()
        } else {
            Vec::new()
        };
        let mut candidates: BTreeSet<Name> = self.placing.clone();
        for name in held.dirtied().into_iter().flatten().chain(&every) {
            candidates.insert(Name::decode(name)?);
        }
        let mut current = Vec::new();
        for name in candidates {
            crate::visit(1);
            if !held.placing(&name.text()) || changes.withheld.contains(&name) {
                continue;
            }
            let results = session.base.latest_results();
            let stands = self.chunks_of(name).any(|(want, open)| {
                !answered.contains_key(want) && results.stamp(&open.subscriber).is_some()
            });
            if stands {
                current.push(name.owned());
            }
        }
        Ok(current)
    }

    fn chunks_of(&self, name: Name) -> impl Iterator<Item = (&Want, &Open)> {
        let from = Want::Chunks(name, None, [0; sequence::WRITER]);
        let to = Want::Chunks(
            name,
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
        let (changes, plan) = self.transition(session, held, paged, ts)?;
        let landed = plan
            .map(|plan| Self::land(session, held, paged, &plan))
            .transpose()?;
        let (taken, delta) = landed.unzip();
        self.apply(session, held, paged, changes, delta);
        Ok(taken)
    }

    /// docs/spec/sync/remote.yaml, Transited
    fn transition<'a>(
        &self,
        session: &'a Session,
        held: &Held,
        paged: &Paged,
        ts: u64,
    ) -> RemoteResult<(Changes, Option<Plan<'a>>)> {
        let mut changes = Changes::default();
        let mut reads = Vec::new();
        let mut transition = Transition {
            ts,
            pages: paged
                .pages
                .iter()
                .map(|(name, page)| (name.owned(), *page))
                .collect(),
            ..Transition::default()
        };
        let results = session.base.latest_results();
        let latest = results.latest();
        let mut answered: BTreeMap<Want, SubscriberId> = results
            .since(self.seen)
            .chain(self.unread.iter().copied())
            .chain(self.back.iter().copied())
            .flat_map(|query| self.queries.get(&query).into_iter().flatten())
            .filter_map(|want| Some((*want, self.open.get(want)?.subscriber)))
            .collect();
        changes.seen = latest;
        Self::withhold(&mut changes, session, &mut answered, ts)?;
        let markers_moved = self.admit(session, &mut answered, &mut transition, &mut changes)?;
        let mut moved = !transition.pages.is_empty() || markers_moved;
        let blocked = self.blocked(&answered, &changes);
        let lifted = Self::answers(session, &answered, &blocked);
        changes.lifted.extend(lifted.keys().copied());
        let Zipped {
            items: zipped,
            costs,
        } = self.zipped(&answered, &lifted)?;
        changes.costs = costs;
        for (want, subscriber) in &answered {
            if blocked.contains(subscriber) {
                changes.unread.insert(subscriber.query());
                continue;
            }
            let admission = match want {
                Want::Status(writer, _, Some(_)) => {
                    changes.admissions.get(&Writer(*writer)).map_or_else(
                        || self.admitted.get(writer).copied().flatten(),
                        |entry| entry.0,
                    )
                }
                Want::Chunks(..) | Want::Status(_, _, None) | Want::Markers(..) => None,
            };
            let value = match (lifted.get(subscriber), want) {
                (Some(FunctionResult::Value(value)), _) => value,
                (Some(_), Want::Chunks(name, ..)) => {
                    moved = true;
                    if let Some(row) = self.rows.get(name) {
                        changes
                            .follows
                            .insert(std::sync::Arc::clone(row), Response::Refused);
                    }
                    transition.refused.push(name.owned());
                    continue;
                }
                _ => continue,
            };
            let value = value.bytes();
            match want {
                Want::Chunks(name, from, writer) => {
                    moved = true;
                    let answer = zipped.get(name).ok_or_else(|| undecoded("follow"))?;
                    if self.took(*name, answer, &mut changes, &mut transition)? {
                        reads.push((*name, *answer, Writer(*writer), *from));
                    }
                }
                Want::Status(writer, name, record) => {
                    moved = true;
                    let mut answer = status(value)?;
                    if record.is_some() {
                        answer.ready = admission.map(|admitted| admitted.ready);
                        answer.sealed = changes
                            .admissions
                            .get(&Writer(*writer))
                            .map_or_else(|| self.sealed.contains(writer), |entry| entry.1);
                    }
                    transition
                        .status
                        .push((Writer(*writer), name.owned(), answer));
                }
                Want::Markers(..) => {}
            }
        }
        if !moved {
            return Ok((changes, None));
        }
        transition.current = self.current(session, held, &answered, &changes)?;
        Ok((
            changes,
            Some(Plan {
                edits: transition,
                chunks: reads,
            }),
        ))
    }

    /// docs/spec/sync/driver.yaml, Follow; docs/spec/fields/feeds.yaml, `CapabilityRefused`
    fn took(
        &self,
        name: Name,
        answer: &[u8],
        changes: &mut Changes,
        transition: &mut Transition,
    ) -> RemoteResult<bool> {
        let row = self.rows.get(&name).ok_or_else(|| undecoded("follow"))?;
        if answer.first() == Some(&value::Tag::NULL) {
            changes
                .follows
                .insert(std::sync::Arc::clone(row), Response::Unreached);
            return Ok(false);
        }
        match Spans::open(answer, "follow answer")?.word("kind")? {
            "refused" => {
                changes
                    .follows
                    .insert(std::sync::Arc::clone(row), Response::Refused);
                transition.refused.push(name.owned());
                Ok(false)
            }
            // docs/spec/fields/feeds.yaml, Renewed
            "renew" => {
                let response = changes
                    .follows
                    .entry(std::sync::Arc::clone(row))
                    .or_insert(Response::Renewed);
                if matches!(response, Response::Current) {
                    *response = Response::Renewed;
                }
                Ok(false)
            }
            _ => {
                changes
                    .follows
                    .entry(std::sync::Arc::clone(row))
                    .or_insert(Response::Current);
                Ok(true)
            }
        }
    }

    /// docs/spec/fields/feeds.yaml, Reasked
    pub(crate) fn handed(&mut self, hosted: Vec<Option<String>>) {
        for ((table, local), hosted) in std::mem::take(&mut self.granted).into_iter().zip(hosted) {
            let hosted = hosted.unwrap_or_else(|| local.clone());
            for row in [(table.clone(), local), (table, hosted)] {
                let Some(followed) = self.follows.get_mut(&row) else {
                    continue;
                };
                match std::mem::take(&mut followed.follow) {
                    Follow::Ungranted { row, .. } => {
                        self.reasked.insert(row);
                    }
                    follow => followed.follow = follow,
                }
            }
        }
    }

    /// docs/spec/sync/remote.yaml, Transited
    fn land(
        session: &Session,
        held: &Held,
        paged: &Paged,
        plan: &Plan<'_>,
    ) -> RemoteResult<(Taken, crate::held::Delta)> {
        let heard = session
            .store
            .step(Partition, |store| Ok(store.fields().heard()?))?;
        let mut touched = held.moving(&plan.edits, heard);
        touched.extend(plan.chunks.iter().map(|read| read.0.owned()));
        touched.sort_unstable();
        touched.dedup();
        let ts = i64::try_from(plan.edits.ts).unwrap_or(i64::MAX);
        session.store.step(Partition, |store| {
            let ((settled, delta), written) = store.fields().transition(&touched, ts, |holds| {
                let mut transition = plan.edits.clone();
                for (name, bytes, writer, from) in &plan.chunks {
                    let at = held.control(&name.text()).flatten();
                    let from = from.map(|(counter, nonce)| Version { counter, nonce });
                    if let Some(landed) = chunks(bytes, *writer)?.connect(from, at) {
                        transition.chunks.push((name.owned(), landed));
                    }
                }
                let (settled, delta) =
                    held.transition(&mut holds.fields, transition, &paged.values, heard)?;
                let passed = storage::Passed {
                    rejected: rejected(&settled, None),
                    unborn: Held::unborn(&delta, &holds.fields),
                };
                Ok(((settled, delta), passed))
            })?;
            Ok(((settled, written), delta))
        })
    }

    /// docs/spec/sync/remote.yaml, Transited
    #[expect(clippy::too_many_lines, reason = "docs/spec/fields/log.yaml, Follow")]
    fn hold(
        &mut self,
        session: &mut Session,
        held: &mut Held,
        paged: &mut Paged,
        seats: &mut super::rows::Seats,
    ) -> RemoteResult<Placements> {
        #[cfg(feature = "counters")]
        crate::PLACED.with_borrow_mut(|placed| placed.0.clear());
        let mut names = self.deferred.clone();
        let mut writers = BTreeSet::from([held.writer]);
        if let Some(changed) = held.dirtied() {
            for name in changed {
                names.insert(Name::decode(name)?);
            }
        } else {
            names.extend(self.asked.keys());
            writers.extend(self.reading.keys().copied());
            writers.extend(self.open.keys().filter_map(|want| match want {
                Want::Markers(writer, _) => Some(Writer(*writer)),
                _ => None,
            }));
            for name in held.names() {
                names.insert(Name::decode(&name)?);
            }
        }
        self.drained(session, &names)?;
        for name in &paged.moved {
            names.insert(Name::decode(name)?);
        }
        // docs/spec/fields/feeds.yaml, Renewed; docs/spec/sync/driver.yaml, Follow
        for name in &names {
            if let Some(row) = self.rows.get(name)
                && self.renewed(row)
            {
                self.reasked.insert(std::sync::Arc::clone(row));
            }
        }
        // docs/spec/sync/driver.yaml, Follow
        for row in seats.turned() {
            let seated = seats.holds(&row);
            // docs/spec/sync/link.yaml, Folded
            if !seated {
                for name in paged.names(&row) {
                    held.unseated(&name.text());
                    names.insert(name);
                }
            }
            let Some((row, followed)) = self.follows.get_key_value(&row) else {
                continue;
            };
            // docs/spec/fields/sequencer.yaml, Lag
            for name in &followed.names {
                held.turned(name.owned());
            }
            if followed.names.is_empty() && !seated {
                self.reasked.insert(std::sync::Arc::clone(row));
            }
        }
        // docs/spec/fields/feeds.yaml, Reasked
        let (stored, plain): (Vec<Name>, Vec<Name>) = names.into_iter().partition(|name| {
            let text = name.text();
            held.holds(&text) || paged.moved.contains(&*text)
        });
        let mut plans = Vec::with_capacity(stored.len() + plain.len());
        let mut placements = Placements::default();
        if !stored.is_empty() {
            session.store.step(Partition, |store| {
                // docs/spec/sync/driver.yaml, Follow; docs/spec/fields/merge.yaml, Holds
                let unheld = stored
                    .iter()
                    .map(|name| name.text().to_string())
                    .filter(|name| !held.holds(name))
                    .collect::<Vec<_>>();
                for name in store.fields().listed(unheld)? {
                    held.hold(&name);
                }
                for name in stored {
                    let text = name.text();
                    let next = held.wants(&text);
                    let mut asks = Self::reads(name, &next, held.writer);
                    self.standing(name, &mut asks);
                    let outrun = self.outrun(name, &paged.moved);
                    let placement = if asks.iter().any(|want| {
                        matches!(want, Want::Chunks(..))
                            && (!self.open.contains_key(want) || self.spent(name) || outrun)
                    }) {
                        Self::placing(store, &mut placements, name)?
                    } else {
                        None
                    };
                    plans.push((name, next, asks, placement, outrun));
                }
                Ok(())
            })?;
        }
        for name in plain {
            let next = held.wants(&name.text());
            let asks = Self::reads(name, &next, held.writer);
            plans.push((name, next, asks, None, false));
        }
        plans.sort_unstable_by_key(|plan| plan.0);
        held.changed();
        self.deferred.clear();
        paged.moved.clear();
        for (name, next, asks, mut placement, outrun) in plans {
            if held.placing(&name.text()) {
                self.placing.insert(name);
            } else {
                self.placing.remove(&name);
            }
            let (asker, last) = self
                .asked
                .remove(&name)
                .unwrap_or_else(|| (held.writer, Wants::default()));
            for want in self.unasked(name, &last, asker, &next, &asks) {
                self.close(session, &want);
                if let (Want::Chunks(..), Some(row)) = (&want, self.rows.get(&name)) {
                    self.reasked.insert(std::sync::Arc::clone(row));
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
                if let Some(open) = self.open.get(&want) {
                    if matches!(want, Want::Chunks(..))
                        && matches!(self.follow(name), Follow::Refused { .. })
                        && let Some((place, _, Some(grant), ..)) = &placement
                        && open.grant.as_ref() == Some(grant)
                    {
                        paged.ungranted.insert(
                            (place.table.clone(), place.row.clone(), place.name.clone()),
                            grant.clone(),
                        );
                    }
                    let granted = placement.as_ref().and_then(|placed| placed.2.as_ref());
                    if !matches!(want, Want::Chunks(..))
                        || !(self.spent(name) || outrun && granted.is_some())
                        || granted == open.grant.as_ref()
                    {
                        continue;
                    }
                    self.close(session, &want);
                }
                let args = match &want {
                    Want::Chunks(..) => {
                        match placement.take() {
                            Some((place, row, ..)) => {
                                let row = std::sync::Arc::new((place.table, row));
                                self.file(name, row);
                                if let Some(row) = self.rows.get(&name) {
                                    self.reasked.insert(std::sync::Arc::clone(row));
                                }
                            }
                            None => {
                                self.deferred.insert(name);
                            }
                        }
                        continue;
                    }
                    Want::Status(writer, _, record) => self.status_args(name, writer, *record),
                    Want::Markers(..) => None,
                };
                match args {
                    Some(args) => {
                        self.subscribe(session, want, args, None)?;
                    }
                    None => {
                        self.deferred.insert(name);
                    }
                }
            }
            if next == Wants::default() {
                self.unfile(name);
            } else {
                self.asked.insert(name, (held.writer, next));
            }
        }
        for writer in writers {
            // docs/spec/sync/reclaim.yaml, Ahead
            let of = if writer == held.writer {
                Of::Current
            } else {
                Of::Member
            };
            let other = match of {
                Of::Current => Of::Member,
                Of::Member => Of::Current,
            };
            if self.open.contains_key(&Want::Markers(writer.0, other)) {
                self.close(session, &Want::Markers(writer.0, other));
            }
            let want = Want::Markers(writer.0, of);
            let wanted =
                self.reading.contains_key(&writer) || (writer == held.writer && held.occupied());
            match (wanted, self.open.contains_key(&want)) {
                (true, false) => {
                    let args = Object::default().text("kind", "markers").text(
                        match of {
                            Of::Current => "current",
                            Of::Member => "member",
                        },
                        &Hex::encode(&writer.0),
                    );
                    self.subscribe(session, want, args, None)?;
                }
                (false, true) => self.close(session, &want),
                _ => {}
            }
        }
        // docs/spec/sync/driver.yaml, Follow
        let mut disclosed: BTreeMap<(Option<String>, bool), Vec<Ask>> = BTreeMap::new();
        while let Some(row) = self.reasked.first().map(std::sync::Arc::clone) {
            // docs/spec/fields/base.yaml, Trailed
            for name in self.names(&row) {
                held.turned(name.owned());
            }
            let unreached = self.unreached.remove(&row);
            if let Some(asking) = self.refollow(
                session,
                paged,
                held,
                std::sync::Arc::clone(&row),
                &mut placements,
                seats,
            )? {
                disclosed
                    .entry((asking.page.clone(), unreached))
                    .or_default()
                    .push(asking);
            }
            self.reasked.remove(&row);
        }
        for ((page, unreached), asked) in disclosed {
            if page.is_some() || unreached {
                self.ask(session, held.writer, asked)?;
            } else {
                for asking in asked {
                    self.ask(session, held.writer, vec![asking])?;
                }
            }
        }
        Ok(placements)
    }

    /// docs/spec/sync/remote.yaml, Transited
    fn status_args(
        &self,
        name: Name,
        writer: &[u8; sequence::WRITER],
        record: Option<u64>,
    ) -> Option<Object> {
        self.wired.get(name).map(|field| {
            let args = Object::default()
                .text("kind", "status")
                .text("writer", &Hex::encode(writer))
                .text("field", &field.text());
            match record {
                Some(record) => args.number("record", i64::try_from(record).unwrap_or(i64::MAX)),
                None => args,
            }
        })
    }

    /// docs/spec/sync/remote.yaml, Transited
    fn reads(name: Name, wants: &Wants, writer: Writer) -> Vec<Want> {
        let chunks = wants
            .chunks
            .map(|version| Want::Chunks(name, version.map(|v| (v.counter, v.nonce)), writer.0));
        chunks
            .into_iter()
            .chain(
                wants
                    .status
                    .iter()
                    .map(|(writer, record)| Want::Status(writer.0, name, *record)),
            )
            .collect()
    }

    /// docs/spec/sync/remote.yaml, Transited
    fn unasked(
        &self,
        name: Name,
        last: &Wants,
        asker: Writer,
        next: &Wants,
        asks: &[Want],
    ) -> Vec<Want> {
        let chunks = asks.iter().find(|ask| matches!(ask, Want::Chunks(..)));
        Self::reads(name, last, asker)
            .into_iter()
            .filter_map(|want| {
                #[cfg(feature = "counters")]
                crate::ASKS_COMPARED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                match want {
                    Want::Chunks(_, _, writer) => {
                        let want = self.opened(name, writer).unwrap_or(want);
                        (chunks != Some(&want)).then_some(want)
                    }
                    Want::Status(writer, _, record) => {
                        (next.status.get(&Writer(writer)) != Some(&record)).then_some(want)
                    }
                    Want::Markers(..) => Some(want),
                }
            })
            .collect()
    }

    fn close(&mut self, session: &mut Session, want: &Want) {
        if let Want::Markers(writer, _) = want {
            self.admitted.remove(writer);
            self.listed.remove(writer);
            self.sealed.remove(writer);
        }
        if let Some(open) = self.open.remove(want) {
            let query = open.subscriber.query();
            // docs/spec/sync/driver.yaml, Follow
            let last = self.queries.get_mut(&query).is_none_or(|wants| {
                wants.remove(want);
                wants.is_empty()
            });
            if last {
                self.queries.remove(&query);
                self.asks.remove(&query);
                self.back.remove(&query);
                self.unread.remove(&query);
                session.base.unsubscribe(open.subscriber);
            }
        }
    }

    /// docs/spec/sync/driver.yaml, Follow
    fn carry(&mut self, session: &mut Session, row: &Row) {
        let Some(RowFollow { names, follow, .. }) = self.follows.get_mut(row) else {
            return;
        };
        let (Follow::Asked { query, .. }
        | Follow::Current { query, .. }
        | Follow::Refused { query, .. }
        | Follow::Renewed { query, .. }) = *follow
        else {
            return;
        };
        *follow = Follow::Unasked;
        let names = names.clone();
        let wants: Vec<Want> = names
            .iter()
            .flat_map(|name| self.chunks_of(*name))
            .filter(|(_, open)| open.subscriber.query() == query)
            .map(|(want, _)| *want)
            .collect();
        for want in &wants {
            self.close(session, want);
        }
        self.unreached.insert(std::sync::Arc::clone(row));
        self.reasked.insert(std::sync::Arc::clone(row));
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
            reads.insert(want);
            self.open.insert(want, Open { subscriber, grant });
        }
        Ok(query)
    }

    /// docs/spec/sync/remote.yaml, Transited
    fn locate(store: &storage::Step<'_>, name: Name) -> RemoteResult<Option<Located>> {
        let name = name.text();
        #[cfg(feature = "counters")]
        crate::reread("place", &name);
        // docs/spec/storage/fields/cost.md, Resident, Reopen
        let (located, _) = store.fields().held(&[name.to_owned()], |holds| {
            Ok(holds.places.get(&*name).cloned().map(|place| {
                let field = holds.fields.get(&*name);
                let unwritten = field.and_then(storage::held::Field::unwritten);
                let origin = field.and_then(storage::held::Field::origin);
                (place, unwritten, origin)
            }))
        })?;
        Ok(located)
    }

    /// docs/spec/sync/remote.yaml, Transited
    fn located(
        store: &storage::Step<'_>,
        placements: &mut Placements,
        name: Name,
    ) -> RemoteResult<Option<storage::HeldPlace>> {
        Ok(match placements.found.get(&name) {
            Some(Found::Located(located)) => located.as_ref().map(|(place, ..)| place.clone()),
            Some(Found::Placed(placed)) => placed.as_ref().map(|(place, ..)| place.clone()),
            None => {
                let located = Self::locate(store, name)?;
                let place = located.as_ref().map(|(place, ..)| place.clone());
                placements.found.insert(name, Found::Located(located));
                place
            }
        })
    }

    /// docs/spec/sync/remote.yaml, Transited
    fn placing(
        store: &storage::Step<'_>,
        placements: &mut Placements,
        name: Name,
    ) -> RemoteResult<Option<Placement>> {
        let located = match placements.found.remove(&name) {
            Some(Found::Placed(placed)) => {
                placements.found.insert(name, Found::Placed(placed.clone()));
                return Ok(placed);
            }
            Some(Found::Located(located)) => located,
            None => Self::locate(store, name)?,
        };
        #[cfg(feature = "counters")]
        crate::reread("grant", &name.text());
        let placed = located
            .map(|located| Self::finish(store, &mut placements.ids, located))
            .transpose()?;
        placements.found.insert(name, Found::Placed(placed.clone()));
        Ok(placed)
    }

    /// docs/spec/sync/remote.yaml, Transited
    fn finish(
        store: &storage::Step<'_>,
        ids: &mut super::dispatch::Ids,
        (place, unwritten, origin): Located,
    ) -> RemoteResult<Placement> {
        let row = ids
            .hosted(store, &place.table, &place.row)?
            .unwrap_or_else(|| place.row.clone());
        let grant = store
            .fields()
            .read_grant(&place.table, &place.row, &place.name)?;
        Ok((place, row, grant, unwritten, origin))
    }

    /// docs/spec/sync/peers.yaml, Placed
    fn members(store: &storage::Step<'_>, name: Name) -> RemoteResult<BTreeSet<Writer>> {
        let name = name.text();
        // docs/spec/storage/fields/cost.md, Resident, Reopen
        let (members, _) = store.fields().held(&[name.to_owned()], |holds| {
            Ok(holds
                .fields
                .get(&*name)
                .map_or_else(BTreeSet::new, storage::held::Field::members))
        })?;
        Ok(members)
    }

    /// docs/spec/fields/feeds.yaml, Reasked
    fn ungranted(&mut self, row: Row) {
        let followed = self.follows.entry(std::sync::Arc::clone(&row)).or_default();
        let waits = match std::mem::take(&mut followed.follow) {
            Follow::Ungranted { waits, .. } => waits,
            _ => Waits::Unwaited,
        };
        followed.follow = Follow::Ungranted {
            row: std::sync::Arc::clone(&row),
            waits,
        };
        self.stirred.insert(row);
    }

    /// docs/spec/sync/driver.yaml, Follow
    #[expect(clippy::too_many_lines, reason = "docs/spec/sync/driver.yaml, Follow")]
    fn refollow(
        &mut self,
        session: &mut Session,
        paged: &mut Paged,
        held: &mut Held,
        row: Row,
        placements: &mut Placements,
        seats: &super::rows::Seats,
    ) -> RemoteResult<Option<Ask>> {
        let writer = held.writer;
        let chunked: Vec<(Name, Option<Version>)> = self
            .names(&row)
            .inspect(|_| crate::visit(1))
            .filter_map(|name| {
                let (_, wants) = self.asked.get(&name)?;
                Some((name, wants.chunks?))
            })
            .collect();
        let versions: Versions = session.store.step(Partition, |store| {
            chunked
                .into_iter()
                .map(|(name, version)| {
                    let members = Self::members(store, name)?;
                    Ok((name, Basis { version, members }))
                })
                .collect::<RemoteResult<Versions>>()
        })?;
        let wants: Vec<Want> = versions
            .iter()
            .map(|(name, asking)| {
                Want::Chunks(
                    *name,
                    asking.version.map(|v| (v.counter, v.nonce)),
                    writer.0,
                )
            })
            .collect();
        // docs/spec/sync/driver.yaml, Follow; docs/spec/fields/feeds.yaml, Renewed
        if self.renewed(&row) && !seats.holds(&row) && !self.waited(session, &row)? {
            self.unread(session, &row);
            self.unfollow(held, paged, &row);
            return Ok(None);
        }
        // docs/spec/sync/driver.yaml, Follow
        if let Some(Follow::Current { versions: held, .. }) =
            self.follows.get(&row).map(|followed| &followed.follow)
            && held.len() == versions.len()
            && held
                .iter()
                .zip(&versions)
                .all(|((name, held), (asking, basis))| {
                    name == asking
                        && held.members == basis.members
                        && self.opened(*name, writer.0).is_some()
                })
        {
            return Ok(None);
        }
        let asked = match self.follows.get(&row).map(|followed| &followed.follow) {
            Some(
                Follow::Asked { versions: held, .. }
                | Follow::Current { versions: held, .. }
                | Follow::Refused { versions: held, .. }
                | Follow::Renewed { versions: held, .. },
            ) => *held == versions,
            Some(Follow::Unasked | Follow::Queued { .. } | Follow::Ungranted { .. }) | None => {
                false
            }
        };
        if asked && wants.iter().all(|want| self.open.contains_key(want)) {
            return Ok(None);
        }
        self.unread(session, &row);
        if versions.is_empty() {
            // docs/spec/sync/driver.yaml, Follow
            if !seats.holds(&row) {
                self.unfollow(held, paged, &row);
            } else if let Some(followed) = self.follows.get_mut(&row) {
                followed.follow = Follow::Unasked;
            }
            return Ok(None);
        }
        // docs/spec/sync/driver.yaml, Follow; docs/spec/fields/log.yaml, Unlanded
        if versions.iter().all(|(_, asking)| asking.version.is_some())
            && let Some(push) = self.queued(session, &row)?
            && let Some(followed) = self.follows.get_mut(&row)
        {
            followed.follow = Follow::Queued { push };
            return Ok(None);
        }
        let (placements, page) = session.store.step(Partition, |store| {
            let placements = versions
                .iter()
                .map(|(name, _)| Self::placing(store, placements, *name))
                .collect::<RemoteResult<Vec<_>>>()?;
            let page = match placements.first() {
                Some(Some((place, ..))) => store
                    .fields()
                    .disclosers(&place.table, &place.row)?
                    .into_iter()
                    .min(),
                _ => None,
            };
            Ok((placements, page))
        })?;
        let mut fields = Vec::with_capacity(versions.len());
        let mut grants = Vec::with_capacity(versions.len());
        let mut asked_id = None;
        for ((name, asking), placement) in versions.iter().zip(placements) {
            let Some((place, hosted, grant, unwritten, origin)) = placement else {
                self.deferred.insert(*name);
                return Ok(None);
            };
            paged.place(
                (&place.table, &hosted),
                *name,
                Placed {
                    field: place.name.clone(),
                    unwritten: digest(&unwritten.as_ref().unwrap_or(&Value::Null).encode()),
                    origin,
                },
            );
            let field = storage::reference(&place.table, &hosted, &place.name);
            asked_id.get_or_insert_with(|| hosted.clone());
            self.wired.insert(*name, Name::decode(&field)?);
            let mut asked = Object::default()
                .text("name", &place.name)
                .text("field", &field);
            if let Some(version) = asking.version {
                asked = asked.value("version", crate::push::version(version));
            }
            // docs/spec/sync/peers.yaml, Placed
            if !asking.members.is_empty() {
                let members = asking
                    .members
                    .iter()
                    .map(|member| Value::String(Hex::encode(&member.0)))
                    .collect();
                asked = asked.value("members", Value::Array(members));
            }
            // docs/spec/fields/log.yaml, Confirmed
            if let Some(seed) = origin {
                asked = asked.text("seed", &format!("{seed:032x}"));
            }
            if let Some((cap, up_to)) = &grant {
                asked = asked.text("cap", cap).value("upTo", Value::Int64(*up_to));
            }
            fields.push(asked.finish());
            grants.push(grant);
        }
        if grants.iter().any(Option::is_none) {
            self.ungranted(row);
            return Ok(None);
        }
        let asked = Object::default()
            .text("table", &row.0)
            .text("rowId", asked_id.as_deref().unwrap_or(&row.1))
            .value("fields", Value::Array(fields))
            .finish();
        Ok(Some(Ask {
            row,
            page,
            asked,
            versions,
            wants: wants.into_iter().zip(grants).collect(),
        }))
    }

    /// docs/spec/sync/driver.yaml, Follow
    fn unread(&mut self, session: &mut Session, row: &Row) {
        let stale: Vec<Want> = self
            .names(row)
            .flat_map(|name| self.chunks_of(name).map(|(want, _)| *want))
            .collect();
        for want in &stale {
            self.close(session, want);
        }
        self.stirred.insert(std::sync::Arc::clone(row));
    }

    /// docs/spec/sync/driver.yaml, Follow
    fn queued(&self, session: &Session, row: &Row) -> RemoteResult<Option<(Name, i64)>> {
        let names: Vec<Name> = self.names(row).collect();
        let texts: Vec<String> = names.iter().map(|name| name.owned()).collect();
        let (queued, _) = session.store.step(Partition, |store| {
            Ok(store.fields().held(&texts, |holds| {
                Ok(names
                    .iter()
                    .filter_map(|name| {
                        let counter = holds.fields.get(&*name.text())?.queued()?;
                        Some((*name, counter))
                    })
                    .max_by_key(|(_, counter)| *counter))
            })?)
        })?;
        Ok(queued)
    }

    /// docs/spec/sync/driver.yaml, Follow
    fn drained(&mut self, session: &Session, names: &BTreeSet<Name>) -> RemoteResult<()> {
        let pushes: Vec<(Row, Name, i64)> = names
            .iter()
            .filter_map(|name| {
                let row = self.rows.get(name)?;
                match &self.follows.get(row)?.follow {
                    Follow::Queued { push } if push.0 == *name => {
                        Some((std::sync::Arc::clone(row), push.0, push.1))
                    }
                    _ => None,
                }
            })
            .collect();
        if pushes.is_empty() {
            return Ok(());
        }
        let texts: Vec<String> = pushes.iter().map(|(_, name, _)| name.owned()).collect();
        let (answered, _) = session.store.step(Partition, |store| {
            Ok(store.fields().held(&texts, |holds| {
                Ok(pushes
                    .iter()
                    .filter(|(_, name, counter)| {
                        !holds
                            .fields
                            .get(&*name.text())
                            .is_some_and(|field| field.awaits(*counter))
                    })
                    .map(|(row, ..)| std::sync::Arc::clone(row))
                    .collect::<Vec<Row>>())
            })?)
        })?;
        for row in answered {
            let Some(followed) = self.follows.get_mut(&row) else {
                continue;
            };
            followed.follow = Follow::Unasked;
            let names: Vec<Name> = self.names(&row).collect();
            self.deferred.extend(names);
            self.reasked.insert(row);
        }
        Ok(())
    }

    /// docs/spec/fields/feeds.yaml, Renewed
    fn renewed(&self, row: &Row) -> bool {
        matches!(
            self.follows.get(row).map(|followed| &followed.follow),
            Some(Follow::Renewed { .. })
        )
    }

    /// docs/spec/sync/driver.yaml, Follow
    fn waited(&self, session: &Session, row: &Row) -> RemoteResult<bool> {
        let texts = self.fields_of(row);
        let (waited, _) = session.store.step(Partition, |store| {
            Ok(store.fields().held(&texts, |holds| {
                Ok(texts.iter().any(|name| {
                    holds
                        .fields
                        .get(name)
                        .is_some_and(storage::held::Field::unanswered)
                }))
            })?)
        })?;
        Ok(waited)
    }

    /// docs/spec/sync/driver.yaml, Follow
    pub(crate) fn fields_of(&self, row: &Row) -> Vec<String> {
        self.names(row).map(Name::owned).collect()
    }

    /// docs/spec/sync/driver.yaml, Follow; docs/spec/sync/remote.yaml, Keyless
    pub(crate) fn unhanded(&mut self, field: &str) -> RemoteResult<Option<Unhanded<'_>>> {
        let Some(row) = self.rows.get(&Name::decode(field)?) else {
            return Ok(None);
        };
        Ok(match self.follows.get_mut(row).map(|row| &mut row.follow) {
            Some(
                Follow::Refused { waits, .. }
                | Follow::Renewed { waits, .. }
                | Follow::Ungranted { waits, .. },
            ) => Some(Unhanded::Waits(std::sync::Arc::clone(row), waits)),
            Some(Follow::Unasked) | None => {
                self.reasked.insert(std::sync::Arc::clone(row));
                Some(Unhanded::Asks)
            }
            Some(Follow::Asked { .. } | Follow::Current { .. } | Follow::Queued { .. }) => None,
        })
    }

    /// docs/spec/sync/driver.yaml, Follow; docs/spec/fields/feeds.yaml, Renewed
    fn unfollow(&mut self, held: &mut Held, paged: &mut Paged, row: &Row) {
        paged.unplace(held, row);
        if let Some(followed) = self.follows.get_mut(row) {
            followed.follow = Follow::Unasked;
            if followed.names.is_empty() {
                self.follows.remove(row);
            }
        }
    }

    /// docs/spec/sync/driver.yaml, Follow
    fn ask(&mut self, session: &mut Session, writer: Writer, asked: Vec<Ask>) -> RemoteResult<()> {
        let mut rows = Vec::with_capacity(asked.len());
        let mut wants = Vec::new();
        let mut follows = Vec::with_capacity(asked.len());
        let mut cost: Option<Cost> = None;
        for asking in asked {
            rows.push(asking.asked);
            wants.extend(asking.wants);
            if let Some(held) = self.follows.get(&asking.row).and_then(|row| row.cost) {
                let most = cost.get_or_insert(held);
                for (most, held) in most.iter_mut().zip(held) {
                    *most = (*most).max(held);
                }
            }
            follows.push((asking.row, asking.versions));
        }
        let mut args = Object::default()
            .text("kind", "follow")
            .text("writer", &Hex::encode(&writer.0))
            .value("rows", Value::Array(rows));
        if let Some([queries, documents, bytes]) = cost {
            let number = |count: u64| i64::try_from(count).unwrap_or(i64::MAX);
            let cost = Object::default()
                .number("databaseQueries", number(queries))
                .number("documentsRead", number(documents))
                .number("bytesRead", number(bytes));
            args = args.value("cost", cost.finish());
        }
        let query = self.subscribe_all(session, wants, args)?;
        let mut order = Vec::with_capacity(follows.len());
        for (row, versions) in follows {
            order.push(std::sync::Arc::clone(&row));
            self.follows.entry(row).or_default().follow = Follow::Asked { query, versions };
        }
        self.asks.insert(query, order);
        Ok(())
    }
}

/// docs/spec/sync/driver.yaml, Follow
struct Ask {
    row: Row,
    page: Option<String>,
    asked: Value,
    versions: Versions,
    wants: Vec<(Want, Option<Grant>)>,
}

/// docs/spec/sync/remote.yaml, Transited
type Grant = (String, i64);

/// docs/spec/sync/remote.yaml, Transited
/// docs/spec/sync/remote.yaml, Transited
#[derive(Default)]
struct Placements {
    found: BTreeMap<Name, Found>,
    /// docs/spec/storage/ids.md, Behind
    ids: super::dispatch::Ids,
}

/// docs/spec/sync/remote.yaml, Transited
#[derive(Clone)]
enum Found {
    Located(Option<Located>),
    Placed(Option<Placement>),
}

/// docs/spec/sync/remote.yaml, Transited
type Located = (storage::HeldPlace, Option<Value>, Option<u128>);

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

fn chunks(value: &[u8], writer: Writer) -> RemoteResult<Chunks> {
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
            "retired",
            "members",
            "own",
            "folded",
            "raw",
            "folds",
            "value",
        ],
    )?;
    let page = page(wire.required("row")?)?;
    let own = wire
        .optional_count("own")?
        .map(|own| u32::try_from(own).map_err(|_| undecoded("own")))
        .transpose()?;
    let kind = wire.string("kind")?;
    let landing = match kind.as_str() {
        "unstarted" => {
            return Ok(Chunks::Unstarted {
                page,
                own,
                value: unstarted(&wire)?,
            });
        }
        "followed" => Delivery::Folds(folds(&wire)?),
        "started" => {
            let mut docs = Vec::new();
            for chunk in wire.array("chunks")? {
                let chunk = Spans::exact(chunk, "chunk", &["inc", "chunk"])?;
                let inc = u32::try_from(chunk.count("inc")?).map_err(|_| undecoded("inc"))?;
                docs.push((inc, chunk.bytes("chunk")?));
            }
            Delivery::Chunks {
                containers: containers(&wire)?,
                docs,
                maps: maps(&wire)?,
                retired: retired(&wire)?,
                raw: wire
                    .present("raw")
                    .map(|raw| {
                        Value::decode(raw)
                            .map(Box::new)
                            .map_err(|_| undecoded("raw"))
                    })
                    .transpose()?,
            }
        }
        _ => {
            return Err(RemoteError::protocol(
                "embedded:pull chunks answered neither unstarted, started nor followed",
            ));
        }
    };
    Ok(Chunks::Started {
        control: version(wire.required("control")?)?,
        seed: u128::from_str_radix(&wire.string("seed")?, 16).map_err(|_| undecoded("seed"))?,
        seeded: wire.present("seeded").map(version).transpose()?,
        page,
        writer,
        own,
        members: members(&wire)?,
        folded: wire
            .present("folded")
            .map(|_| wire.integer("folded"))
            .transpose()?,
        landing,
    })
}

/// docs/spec/fields/log.yaml, Repointed
fn maps(wire: &Spans<'_>) -> RemoteResult<Vec<Map>> {
    let mut maps = Vec::new();
    if wire.present("maps").is_some() {
        for map in wire.array("maps")? {
            let Ok(Value::Bytes(bytes)) = Value::decode(map) else {
                return Err(undecoded("map"));
            };
            maps.push(Map::read(&mut Reader::new(&bytes)).map_err(|_| undecoded("map"))?);
        }
    }
    Ok(maps)
}

/// docs/spec/fields/merge.yaml, Floor
fn retired(wire: &Spans<'_>) -> RemoteResult<Option<Inc>> {
    wire.optional_count("retired")?
        .map(|inc| Inc::try_from(inc).map_err(|_| undecoded("retired")))
        .transpose()
}

/// docs/spec/fields/log.yaml, Unstarted
fn unstarted(wire: &Spans<'_>) -> RemoteResult<Option<std::sync::Arc<Value>>> {
    wire.present("value")
        .map(|value| {
            Value::decode(value)
                .map(std::sync::Arc::new)
                .map_err(|_| undecoded("value"))
        })
        .transpose()
}

/// docs/spec/fields/log.yaml, Follow
fn folds(wire: &Spans<'_>) -> RemoteResult<Vec<Kept>> {
    let mut folds: Vec<Kept> = Vec::new();
    for fold in wire.array("folds")? {
        let fold = Spans::exact(
            fold,
            "fold",
            &["counter", "nonce", "next", "records", "entries"],
        )?;
        let records = fold.bytes("records")?;
        folds.push(Kept {
            counter: u32::try_from(fold.count("counter")?).map_err(|_| undecoded("counter"))?,
            nonce: u64::from_str_radix(&fold.string("nonce")?, 16)
                .map_err(|_| undecoded("nonce"))?,
            next: u32::try_from(fold.count("next")?).map_err(|_| undecoded("next"))?,
            followed: Followed::decode(&records).map_err(|_| undecoded("records"))?,
            entries: entries(&fold.bytes("entries")?).ok_or_else(|| undecoded("entries"))?,
        });
    }
    Ok(folds)
}

/// docs/spec/fields/log.yaml, Follow
fn entries(bytes: &[u8]) -> Option<Vec<(Inc, u32)>> {
    let mut reader = Reader::new(bytes);
    let n = reader.count().ok()?;
    let mut entries = Vec::with_capacity(n.min(bytes.len()));
    for _ in 0..n {
        entries.push((reader.u32().ok()?, reader.u32().ok()?));
    }
    reader.finish().ok()?;
    Some(entries)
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
            containers.push(Shape {
                address,
                router: Router::read(&mut Reader::new(&router)).map_err(|_| undecoded("router"))?,
                shelves: nested.present("directory").map(shelves).transpose()?,
                docs,
                maps: maps(&nested)?,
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
                &["writer", "ready", "index", "next", "sealed", "folded"],
            )?;
            let writer = member.string("writer")?;
            let admission = member_status(&member)?;
            let folded = member
                .present("folded")
                .map(|_| member.integer("folded"))
                .transpose()?;
            named.push(Named {
                writer,
                admission,
                folded,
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
fn status(value: &[u8]) -> RemoteResult<Admission> {
    let wire = Spans::exact(value, "status answer", &["index", "next"])?;
    member_status(&wire)
}

/// docs/spec/sync/peers.yaml, Moved
fn member_status(wire: &Spans<'_>) -> RemoteResult<Admission> {
    let (ready, index) = admitted(wire)?;
    let next = match wire.present("next") {
        Some(next) => {
            let next = Spans::exact(next, "successor", &["writer", "from", "ready", "index"])?;
            let writer = Hex::array(&next.string("writer")?).ok_or_else(unsucceeded)?;
            let from = u64::try_from(next.integer("from")?).map_err(|_| unsucceeded())?;
            let (ready, index) = admitted(&next)?;
            Some(Next {
                writer: Writer(writer),
                from,
                ready,
                index,
            })
        }
        None => None,
    };
    Ok(Admission {
        ready,
        index,
        next,
        sealed: wire.optional_boolean("sealed")? == Some(true),
    })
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
    (marks, new): (&BTreeMap<String, u64>, &mut BTreeMap<String, u64>),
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
        let next = u64::try_from(marks.len() + new.len()).unwrap_or(u64::MAX);
        let id = marks
            .get(&wire)
            .copied()
            .unwrap_or_else(|| *new.entry(wire).or_insert(next));
        let field = marker.string("field")?;
        let Some(name) = wired.name(&field) else {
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
            field: name.owned(),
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
