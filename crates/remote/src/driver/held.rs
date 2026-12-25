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
    fields::Spans,
    held::{
        Admission, Admitted, Chunks, Delivery, Held, Kept, Named, Next, Page, Settled, Shape,
        Transition, Version, Wants,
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

/// docs/spec/sync/pages.yaml, Brought
#[derive(Default)]
pub(crate) struct Paged {
    rows: BTreeMap<String, BTreeMap<String, BTreeMap<Name, Placed>>>,
    pages: BTreeMap<Name, Page>,
    /// docs/spec/sync/remote.yaml, Transited
    values: crate::held::Rows,
    /// docs/spec/sync/remote.yaml, Transited
    pub(crate) taken: u64,
    /// docs/spec/sync/remote.yaml, Transited
    pub(crate) moved: BTreeSet<String>,
    /// docs/spec/sync/pages.yaml, Abreast
    pub(crate) brought: Vec<pull::PullText>,
    /// docs/spec/sync/pages.yaml, Abreast
    texts: Vec<(Name, pull::PullText)>,
    /// docs/spec/fields/merge.yaml, Holds
    back: BTreeMap<Name, pull::PullText>,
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

    /// docs/spec/sync/pages.yaml, Abreast
    fn field(&self, row: &Row, name: Name) -> Option<&str> {
        let (table, row) = &**row;
        let placed = self.rows.get(table)?.get(row)?.get(&name)?;
        Some(&placed.field)
    }

    /// docs/spec/sync/remote.yaml, Transited
    fn unplace(&mut self, row: &Row, name: Name) -> Option<String> {
        let (table, row) = &**row;
        let rows = self.rows.get_mut(table)?;
        let names = rows.get_mut(row)?;
        let placed = names.remove(&name);
        if names.is_empty() {
            rows.remove(row);
        }
        if rows.is_empty() {
            self.rows.remove(table);
        }
        placed.map(|placed| placed.field)
    }

    /// docs/spec/fields/merge.yaml, Holds
    pub(crate) fn withholding(&self) -> bool {
        !self.back.is_empty()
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
        let mut wants = Wants::default();
        for at in 0..self.0 {
            let mut writer = [0; sequence::WRITER];
            if let Some(head) = writer.first_chunk_mut::<4>() {
                *head = at.to_be_bytes();
            }
            wants.status.insert(Writer(writer), Some(1));
        }
        let before = crate::ASKS_COMPARED.load(std::sync::atomic::Ordering::Relaxed);
        let unasked = Watch::unasked(name, &wants, &wants);
        let compared = crate::ASKS_COMPARED.load(std::sync::atomic::Ordering::Relaxed) - before;
        let first = *wants.status.keys().next()?;
        let mut next = wants.clone();
        next.status.insert(first, Some(2));
        let moved = Watch::unasked(name, &wants, &next);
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
    Status([u8; sequence::WRITER], Name, Option<u64>),
    Member([u8; sequence::WRITER]),
}

/// docs/spec/sync/remote.yaml, Transited
type Row = std::sync::Arc<(String, String)>;

/// docs/spec/sync/remote.yaml, Keyless
#[derive(Debug, Default)]
pub(crate) enum Waits {
    /// docs/spec/sync/remote.yaml, Keyless
    #[default]
    Unwaited,
    /// docs/spec/sync/driver.yaml, Heard
    Owed(u64),
    /// docs/spec/sync/driver.yaml, Heard
    Reasked(u64),
    /// docs/spec/sync/driver.yaml, Heard
    Spent,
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

    fn remove(&mut self, name: Name) {
        if let Some(wire) = self.wires.remove(&name) {
            self.names.remove(&wire);
        }
    }
}

/// docs/spec/sync/remote.yaml, Transited
#[derive(Default)]
pub(crate) struct Watch {
    open: BTreeMap<Want, Open>,
    /// docs/spec/storage/ids.md, Settled
    queries: BTreeMap<QueryId, BTreeSet<Want>>,
    /// docs/spec/sync/remote.yaml, Transited
    asked: BTreeMap<Name, Wants>,
    reading: BTreeMap<Writer, usize>,
    /// docs/spec/sync/remote.yaml, Transited
    deferred: BTreeSet<Name>,
    /// docs/spec/sync/remote.yaml, Transited
    rows: BTreeMap<Name, Row>,
    /// docs/spec/sync/remote.yaml, Transited
    filed: BTreeMap<Row, Vec<Name>>,
    /// docs/spec/sync/remote.yaml, Keyless
    keyless: BTreeMap<Row, Waits>,
    /// docs/spec/sync/peers.yaml, Enrolled
    placing: BTreeSet<Name>,
    /// docs/spec/sync/remote.yaml, Transited
    seen: u64,
    unread: BTreeSet<QueryId>,
    wired: Wired,
    /// docs/spec/sync/reclaim.yaml, Wait
    admitted: BTreeMap<[u8; sequence::WRITER], Option<Admitted>>,
    /// docs/spec/sync/reclaim.yaml, Sealed
    sealed: BTreeSet<[u8; sequence::WRITER]>,
    /// docs/spec/sync/remote.yaml, Transited
    pub(crate) transitions: u64,
}

struct Open {
    subscriber: SubscriberId,
}

#[derive(Default)]
struct Changes {
    seen: u64,
    unread: BTreeSet<QueryId>,
    /// docs/spec/sync/pages.yaml, Abreast
    passed: Vec<Name>,
    /// docs/spec/sync/pages.yaml, Abreast
    limit: BTreeSet<Name>,
    admissions: BTreeMap<Writer, (Option<Admitted>, bool)>,
    lifted: BTreeSet<SubscriberId>,
}

/// docs/spec/sync/pages.yaml, Abreast
type Read<'a> = (Name, &'a [u8], (Option<Version>, bool));

#[derive(Default)]
struct Plan<'a> {
    edits: Transition,
    chunks: Vec<Read<'a>>,
}

impl Watch {
    #[cfg(feature = "counters")]
    pub(crate) fn count(&self) -> usize {
        self.open.len()
    }

    /// docs/spec/sync/remote.yaml, Counted
    #[cfg(feature = "counters")]
    pub(crate) fn follows(&self) -> usize {
        self.filed.len()
    }

    /// docs/spec/fields/sequencer.yaml, Lag
    pub(crate) fn listed(&self, name: &str, seats: &super::rows::Seats) -> bool {
        Name::decode(name)
            .is_ok_and(|name| self.rows.get(&name).is_some_and(|row| seats.holds(row)))
    }

    /// docs/spec/sync/remote.yaml, Transited
    fn names(&self, row: &Row) -> impl Iterator<Item = Name> + use<'_> {
        self.filed.get(row).into_iter().flatten().copied()
    }

    /// docs/spec/fields/sequencer.yaml, Lag; docs/spec/fields/base.yaml, Trailed
    pub(crate) fn followed(&self, name: &str) -> bool {
        Name::decode(name).is_ok_and(|name| self.rows.contains_key(&name))
    }

    /// docs/spec/sync/peers.yaml, Placed
    pub(crate) fn rejoin(&mut self, name: &str) {
        if let Ok(name) = Name::decode(name) {
            self.deferred.insert(name);
        }
    }

    /// docs/spec/sync/remote.yaml, Transited
    fn file(&mut self, name: Name, row: Row) {
        let row = match self.filed.get_key_value(&row) {
            Some((held, _)) => std::sync::Arc::clone(held),
            None => row,
        };
        self.rows.insert(name, std::sync::Arc::clone(&row));
        let names = self.filed.entry(row).or_default();
        if let Err(at) = names.binary_search(&name) {
            names.insert(at, name);
        }
    }

    /// docs/spec/sync/remote.yaml, Transited
    fn place(
        &mut self,
        paged: &mut Paged,
        seats: &mut super::rows::Seats,
        name: Name,
        (place, hosted, unwritten, origin): Placement,
    ) -> RemoteResult<()> {
        let row = std::sync::Arc::new((place.table, hosted));
        if self.rows.get(&name).is_some_and(|filed| *filed != row) {
            self.unfile(name, paged, seats);
        }
        let wire = storage::reference(&row.0, &row.1, &place.name);
        self.wired.insert(name, Name::decode(&wire)?);
        paged.place(
            (&row.0, &row.1),
            name,
            Placed {
                field: place.name,
                unwritten: digest(&unwritten.as_ref().unwrap_or(&Value::Null).encode()),
                origin,
            },
        );
        self.file(name, row);
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Transited
    fn unfile(&mut self, name: Name, paged: &mut Paged, seats: &mut super::rows::Seats) {
        let Some(row) = self.rows.remove(&name) else {
            return;
        };
        if let Some(field) = paged.unplace(&row, name) {
            seats.unname(&row, &field);
        }
        self.wired.remove(name);
        if let Some(names) = self.filed.get_mut(&row) {
            names.retain(|filed| *filed != name);
            if names.is_empty() {
                self.filed.remove(&row);
                self.keyless.remove(&row);
            }
        }
    }

    /// docs/spec/fields/log.yaml, Unshown
    pub(crate) fn fields_of(&self, row: &Row) -> Vec<String> {
        self.names(row).map(Name::owned).collect()
    }

    /// docs/spec/sync/remote.yaml, Keyless
    pub(crate) fn unhanded(&mut self, field: &str) -> RemoteResult<Option<(Row, &mut Waits)>> {
        let Some(row) = self.rows.get(&Name::decode(field)?) else {
            return Ok(None);
        };
        let row = std::sync::Arc::clone(row);
        let waits = self.keyless.entry(std::sync::Arc::clone(&row)).or_default();
        Ok(Some((row, waits)))
    }

    /// docs/spec/sync/remote.yaml, Transited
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
        paged.texts.clear();
        self.seen = changes.seen;
        self.unread = changes.unread;
        for (writer, (admission, sealed)) in changes.admissions {
            self.admitted.insert(writer.0, admission);
            if sealed {
                self.sealed.insert(writer.0);
            } else {
                self.sealed.remove(&writer.0);
            }
        }
        for subscriber in changes.lifted {
            drop(session.base.lift(subscriber));
        }
    }

    /// docs/spec/sync/remote.yaml, Transited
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
                        && self.open.contains_key(&Want::Member(*writer))
                }
                Want::Status(_, _, None) | Want::Member(..) => false,
            })
            .map(|(_, subscriber)| *subscriber)
            .collect()
    }

    /// docs/spec/sync/remote.yaml, Transited
    fn answers<'a>(
        session: &'a Session,
        answered: &BTreeMap<Want, SubscriberId>,
        blocked: &BTreeSet<SubscriberId>,
    ) -> BTreeMap<SubscriberId, &'a FunctionResult> {
        let mut lifted = BTreeMap::new();
        for (want, subscriber) in answered {
            if !matches!(want, Want::Member(..))
                && !blocked.contains(subscriber)
                && !lifted.contains_key(subscriber)
                && let Some(result) = session.base.latest_results().get(subscriber)
            {
                lifted.insert(*subscriber, result);
            }
        }
        lifted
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
        self.bring(session, held, paged, seats, ts)?;
        if let Some(taken) = self.take(session, held, paged, seats, ts)? {
            super::dispatch::told(tick, taken);
        }
        #[cfg(feature = "counters")]
        let _resolutions = crate::Resolutions::open();
        self.hold(session, held, paged, seats)
    }

    /// docs/spec/sync/pages.yaml, Abreast; docs/spec/fields/merge.yaml, Holds
    fn bring(
        &mut self,
        session: &Session,
        held: &Held,
        paged: &mut Paged,
        seats: &mut super::rows::Seats,
        ts: u64,
    ) -> RemoteResult<()> {
        if paged.brought.is_empty() && paged.back.is_empty() {
            return Ok(());
        }
        let brought = std::mem::take(&mut paged.brought);
        let ts = i64::try_from(ts).unwrap_or(i64::MAX);
        session.store.step(Partition, |store| {
            let places: Vec<(&str, &str, &str)> = brought
                .iter()
                .map(|text| (&*text.table, &*text.row, &*text.name))
                .collect();
            let names = store.fields().texts(&places)?;
            let mut turn: Vec<(Name, pull::PullText)> =
                std::mem::take(&mut paged.back).into_iter().collect();
            for (text, name) in brought.into_iter().zip(names) {
                let Some(name) = name.filter(|name| held.holds(name)) else {
                    continue;
                };
                let name = Name::decode(&name)?;
                if self.rows.get(&name).is_none_or(|row| *row.1 != *text.row)
                    && let Some((place, unwritten, origin)) = Self::locate(store, name)?
                {
                    let placement = (place, text.row.to_string(), unwritten, origin);
                    self.place(paged, seats, name, placement)?;
                }
                turn.push((name, text));
            }
            turn.sort_by_key(|(name, _)| *name);
            let mut names: Vec<String> = turn.iter().map(|(name, _)| name.owned()).collect();
            names.dedup();
            let waiting = store.fields().waiting(&names, ts)?;
            for (name, text) in turn {
                if !waiting.contains(&*name.text()) {
                    paged.texts.push((name, text));
                } else if left(&text)?.is_none()
                    || match paged.back.get(&name) {
                        Some(kept) => left(kept)?.is_some(),
                        None => true,
                    }
                {
                    paged.back.insert(name, text);
                }
            }
            Ok(())
        })
    }

    /// docs/spec/sync/remote.yaml, Transited
    fn admit(
        &self,
        session: &Session,
        answered: &mut BTreeMap<Want, SubscriberId>,
        changes: &mut Changes,
    ) -> RemoteResult<()> {
        let mut members = Vec::new();
        for (want, subscriber) in answered.iter() {
            let Want::Member(writer) = want else {
                continue;
            };
            changes.lifted.insert(*subscriber);
            let Some(FunctionResult::Value(value)) = session.base.latest_results().get(subscriber)
            else {
                continue;
            };
            let (admission, sealed) = member(value.bytes())?;
            if self.admitted.get(writer) != Some(&admission)
                || self.sealed.contains(writer) != sealed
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
        }
        for (want, subscriber) in members {
            answered.entry(want).or_insert(subscriber);
        }
        Ok(())
    }

    /// docs/spec/sync/remote.yaml, Transited
    fn take(
        &mut self,
        session: &mut Session,
        held: &mut Held,
        paged: &mut Paged,
        seats: &mut super::rows::Seats,
        ts: u64,
    ) -> RemoteResult<Option<Taken>> {
        let (mut changes, plan) = self.transition(session, held, paged, seats, ts)?;
        let mut unlanded = std::mem::take(&mut changes.passed);
        let limit = std::mem::take(&mut changes.limit);
        let mut brought: Vec<Name> = plan
            .iter()
            .flat_map(|plan| plan.chunks.iter().map(|read| read.0))
            .collect();
        brought.dedup();
        let landed = plan
            .map(|plan| Self::land(session, held, paged, &plan))
            .transpose()?;
        let (taken, delta) = match landed {
            Some((taken, delta, [unfit, outweighed])) => {
                brought.retain(|name| !unfit.contains(name));
                unlanded.extend(unfit);
                // docs/spec/sync/pages.yaml, Restated
                for name in outweighed {
                    if let Some(row) = self.rows.get(&name) {
                        seats.outweigh(row);
                    }
                }
                (Some(taken), Some(delta))
            }
            None => (None, None),
        };
        let answered = std::mem::take(&mut paged.pages);
        self.apply(session, held, paged, changes, delta);
        // docs/spec/sync/pages.yaml, Brought
        unlanded.extend(answered.into_keys().filter(|name| {
            let text = name.text();
            held.holds(&text)
                && !held.current(&text)
                && !paged.back.contains_key(name)
                && !limit.contains(name)
        }));
        for name in unlanded {
            if let Some(row) = self.rows.get(&name) {
                seats.strand(row);
            }
        }
        // docs/spec/sync/pages.yaml, Restated
        for name in brought {
            if let Some(row) = self.rows.get(&name)
                && let Some(field) = paged.field(row, name)
            {
                seats.brought(row, field);
            }
        }
        Ok(taken)
    }

    /// docs/spec/sync/remote.yaml, Transited
    fn transition<'a>(
        &self,
        session: &'a Session,
        held: &Held,
        paged: &'a Paged,
        seats: &super::rows::Seats,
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
            .flat_map(|query| self.queries.get(&query).into_iter().flatten())
            .filter_map(|want| Some((*want, self.open.get(want)?.subscriber)))
            .collect();
        changes.seen = latest;
        self.admit(session, &mut answered, &mut changes)?;
        let mut moved = !transition.pages.is_empty();
        let blocked = self.blocked(&answered, &changes);
        let lifted = Self::answers(session, &answered, &blocked);
        changes.lifted.extend(lifted.keys().copied());
        for (want, subscriber) in &answered {
            if blocked.contains(subscriber) {
                changes.unread.insert(subscriber.query());
                continue;
            }
            let (Want::Status(writer, name, record), Some(FunctionResult::Value(value))) =
                (want, lifted.get(subscriber))
            else {
                continue;
            };
            moved = true;
            let mut answer = status(value.bytes())?;
            if record.is_some() {
                let admission = changes.admissions.get(&Writer(*writer)).map_or_else(
                    || self.admitted.get(writer).copied().flatten(),
                    |entry| entry.0,
                );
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
        // docs/spec/sync/pages.yaml, Abreast
        for (name, text) in &paged.texts {
            match left(text)? {
                Some(Left::Passed) => changes.passed.push(*name),
                Some(Left::Limit) => drop(changes.limit.insert(*name)),
                None => {
                    moved = true;
                    reads.push((*name, text.read.bytes(), text.named.unwrap_or_default()));
                }
            }
        }
        let brought = |name: &Name| reads.binary_search_by_key(name, |read| read.0).is_ok();
        changes.passed.retain(|name| !brought(name));
        changes.limit.retain(|name| !brought(name));
        if !moved {
            return Ok((changes, None));
        }
        transition.current = self.current(held, paged, seats)?;
        Ok((
            changes,
            Some(Plan {
                edits: transition,
                chunks: reads,
            }),
        ))
    }

    /// docs/spec/sync/remote.yaml, Transited
    fn current(
        &self,
        held: &Held,
        paged: &Paged,
        seats: &super::rows::Seats,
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
            if !held.placing(&name.text())
                || paged.back.contains_key(&name)
                || paged
                    .texts
                    .binary_search_by_key(&name, |(brought, _)| *brought)
                    .is_ok()
            {
                continue;
            }
            if self.rows.get(&name).is_some_and(|row| seats.stands(row)) {
                current.push(name.owned());
            }
        }
        Ok(current)
    }

    /// docs/spec/sync/remote.yaml, Transited
    fn land(
        session: &Session,
        held: &Held,
        paged: &Paged,
        plan: &Plan<'_>,
    ) -> RemoteResult<(Taken, crate::held::Delta, [Vec<Name>; 2])> {
        let heard = session
            .store
            .step(Partition, |store| Ok(store.fields().heard()?))?;
        let mut touched = held.moving(&plan.edits, heard);
        touched.extend(plan.chunks.iter().map(|read| read.0.owned()));
        touched.sort_unstable();
        touched.dedup();
        let ts = i64::try_from(plan.edits.ts).unwrap_or(i64::MAX);
        session.store.step(Partition, |store| {
            let ((settled, delta, names), written) =
                store.fields().transition(&touched, ts, |holds| {
                    let mut transition = plan.edits.clone();
                    // docs/spec/sync/pages.yaml, Abreast
                    let mut fits: BTreeMap<Name, Option<Chunks>> = BTreeMap::new();
                    let mut outweighed = Vec::new();
                    for (name, bytes, named) in plan.chunks.iter().rev() {
                        let answer = chunks(bytes, held.writer)?;
                        // docs/spec/sync/pages.yaml, Restated
                        if held.outweighs(&holds.fields, &name.text(), &answer)? {
                            outweighed.push(*name);
                        }
                        if matches!(fits.get(name), Some(Some(_))) {
                            continue;
                        }
                        let fit = answer.fits(*named, held.stands(&name.text()));
                        if fit.is_some() || !fits.contains_key(name) {
                            fits.insert(*name, fit);
                        }
                    }
                    let mut unfit = Vec::new();
                    for (name, fit) in fits {
                        match fit {
                            Some(landed) => transition.chunks.push((name.owned(), landed)),
                            None => unfit.push(name),
                        }
                    }
                    let (settled, delta) =
                        held.transition(&mut holds.fields, transition, &paged.values, heard)?;
                    let passed = storage::Passed {
                        rejected: rejected(&settled, None),
                        unborn: Held::unborn(&delta, &holds.fields),
                        ..storage::Passed::default()
                    };
                    Ok(((settled, delta, [unfit, outweighed]), passed))
                })?;
            Ok(((settled, written), delta, names))
        })
    }

    /// docs/spec/sync/remote.yaml, Transited
    #[expect(
        clippy::too_many_lines,
        reason = "docs/spec/sync/remote.yaml, Transited"
    )]
    fn hold(
        &mut self,
        session: &mut Session,
        held: &mut Held,
        paged: &mut Paged,
        seats: &mut super::rows::Seats,
    ) -> RemoteResult<()> {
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
                Want::Member(writer) => Some(Writer(*writer)),
                Want::Status(..) => None,
            }));
            for name in held.names() {
                names.insert(Name::decode(&name)?);
            }
        }
        for name in &paged.moved {
            names.insert(Name::decode(name)?);
        }
        for row in seats.turned() {
            for name in self.names(&row) {
                // docs/spec/fields/sequencer.yaml, Lag
                held.turned(name.owned());
                names.insert(name);
            }
        }
        let (stored, plain): (Vec<Name>, Vec<Name>) = names.into_iter().partition(|name| {
            let text = name.text();
            held.holds(&text) || paged.moved.contains(&*text)
        });
        let mut plans = Vec::with_capacity(stored.len() + plain.len());
        if !stored.is_empty() {
            let mut ids = super::dispatch::Ids::default();
            session.store.step(Partition, |store| {
                // docs/spec/fields/merge.yaml, Holds
                let unheld = stored
                    .iter()
                    .map(|name| name.text().to_string())
                    .filter(|name| !held.holds(name))
                    .collect::<Vec<_>>();
                for name in store.fields().listed(unheld)? {
                    held.hold(&name);
                }
                for name in stored {
                    let next = held.wants(&name.text());
                    let placed = self.rows.get(&name).is_some_and(|row| seats.holds(row));
                    let placement = if held.holds(&name.text()) && !placed {
                        Self::locate(store, name)?
                            .map(|located| Self::finish(store, &mut ids, located))
                            .transpose()?
                    } else {
                        None
                    };
                    plans.push((name, next, placement));
                }
                Ok(())
            })?;
        }
        for name in plain {
            plans.push((name, held.wants(&name.text()), None));
        }
        plans.sort_unstable_by_key(|plan| plan.0);
        held.changed();
        self.deferred.clear();
        paged.moved.clear();
        for (name, next, placement) in plans {
            let text = name.text();
            if held.placing(&text) {
                self.placing.insert(name);
            } else {
                self.placing.remove(&name);
            }
            let last = self.asked.remove(&name).unwrap_or_default();
            for want in Self::unasked(name, &last, &next) {
                self.close(session, &want);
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
            if let Some(placement) = placement {
                self.place(paged, seats, name, placement)?;
            }
            if !held.holds(&text) {
                self.unfile(name, paged, seats);
                continue;
            }
            if !self.rows.contains_key(&name) {
                self.deferred.insert(name);
            }
            for want in Self::reads(name, &next) {
                if self.open.contains_key(&want) {
                    continue;
                }
                let Want::Status(writer, _, record) = &want else {
                    continue;
                };
                match self.status_args(name, writer, *record) {
                    Some(args) => self.subscribe(session, want, args)?,
                    None => {
                        self.deferred.insert(name);
                    }
                }
            }
            self.tell(held, paged, seats, name);
            if next != Wants::default() {
                self.asked.insert(name, next);
            }
        }
        for writer in writers {
            // docs/spec/sync/reclaim.yaml, Ahead
            let want = Want::Member(writer.0);
            let wanted = writer != held.writer && self.reading.contains_key(&writer);
            match (wanted, self.open.contains_key(&want)) {
                (true, false) => {
                    let args = Object::default()
                        .text("kind", "markers")
                        .text("member", &Hex::encode(&writer.0));
                    self.subscribe(session, want, args)?;
                }
                (false, true) => self.close(session, &want),
                _ => {}
            }
        }
        Ok(())
    }

    /// docs/spec/sync/pages.yaml, Abreast
    fn tell(&self, held: &Held, paged: &Paged, seats: &mut super::rows::Seats, name: Name) {
        let Some(row) = self.rows.get(&name) else {
            return;
        };
        let Some(field) = paged.field(row, name) else {
            return;
        };
        match held.tells(&name.text()) {
            Some(told) => seats.name(
                row,
                crate::page::Text {
                    table: row.0.as_str().into(),
                    row: row.1.as_str().into(),
                    name: field.into(),
                    version: told.version,
                    adopted: told.adopted,
                    pair: told.pair,
                },
                told.members
                    .iter()
                    .map(|member| Hex::encode(&member.0))
                    .collect(),
            ),
            None => seats.unname(row, field),
        }
    }

    /// docs/spec/sync/pages.yaml, Abreast
    pub(crate) fn restate(
        &self,
        held: &Held,
        paged: &Paged,
        seats: &mut super::rows::Seats,
    ) -> RemoteResult<()> {
        for name in held.dirtied().into_iter().flatten() {
            self.tell(held, paged, seats, Name::decode(name)?);
        }
        Ok(())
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
        Ok((place, row, unwritten, origin))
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
    fn reads(name: Name, wants: &Wants) -> Vec<Want> {
        wants
            .status
            .iter()
            .map(|(writer, record)| Want::Status(writer.0, name, *record))
            .collect()
    }

    /// docs/spec/sync/remote.yaml, Transited
    fn unasked(name: Name, last: &Wants, next: &Wants) -> Vec<Want> {
        Self::reads(name, last)
            .into_iter()
            .filter(|want| {
                #[cfg(feature = "counters")]
                crate::ASKS_COMPARED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                match want {
                    Want::Status(writer, _, record) => {
                        next.status.get(&Writer(*writer)) != Some(record)
                    }
                    Want::Member(..) => true,
                }
            })
            .collect()
    }

    fn close(&mut self, session: &mut Session, want: &Want) {
        if let Want::Member(writer) = want {
            self.admitted.remove(writer);
            self.sealed.remove(writer);
        }
        if let Some(open) = self.open.remove(want) {
            let query = open.subscriber.query();
            self.queries.remove(&query);
            self.unread.remove(&query);
            session.base.unsubscribe(open.subscriber);
        }
    }

    fn subscribe(&mut self, session: &mut Session, want: Want, args: Object) -> RemoteResult<()> {
        let subscriber = session.pull(args.request())?;
        let query = subscriber.query();
        if session.base.latest_results().stamp(&subscriber).is_some() {
            self.unread.insert(query);
        }
        self.queries.entry(query).or_default().insert(want);
        self.open.insert(want, Open { subscriber });
        Ok(())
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
}

/// docs/spec/sync/remote.yaml, Transited
type Located = (storage::HeldPlace, Option<Value>, Option<u128>);

/// docs/spec/sync/remote.yaml, Transited
type Placement = (storage::HeldPlace, String, Option<Value>, Option<u128>);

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

/// docs/spec/sync/pages.yaml, Abreast
enum Left {
    Passed,
    Limit,
}

/// docs/spec/sync/pages.yaml, Abreast
fn left(text: &pull::PullText) -> RemoteResult<Option<Left>> {
    let wire = Spans::open(text.read.bytes(), "a page's text")?;
    if wire.word("kind")? != "left" {
        return Ok(None);
    }
    Ok(Some(if wire.word("room")? == "passed" {
        Left::Passed
    } else {
        Left::Limit
    }))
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
            "adopted",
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
fn member(value: &[u8]) -> RemoteResult<(Option<Admitted>, bool)> {
    let wire = Spans::exact(value, "member answer", &["ready", "clock", "sealed"])?;
    let admitted = wire
        .optional_count("ready")?
        .map(|ready| {
            Ok::<_, RemoteError>(Admitted {
                ready,
                clock: wire.count("clock")?,
            })
        })
        .transpose()?;
    Ok((admitted, wire.optional_boolean("sealed")? == Some(true)))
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
