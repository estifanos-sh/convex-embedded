//! docs/spec/runtime/dispatch.yaml, Scoped, Formed, Served; docs/spec/queries/watches.yaml, Online

use std::borrow::Borrow;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use binding::WatchChange;
use remote::{QueryRefusal, RemoteCursor, RemoteTick, TickEvent};
use storage::{ColValue, ResultEntry, ResultParts, StorageError};
use value::{Digest, Object, Value};

use crate::client::Client;
use crate::few::Few;
use crate::handlers::cursor::{self, Answer, Cursor, Place};
use crate::handlers::registry::Registry;
use crate::handlers::tracker::{Copied, Paged};
use crate::handlers::{Base, Done, End, ReadSet, Reads, Split};
use crate::outbox::Outbox;

use super::Watches;
use super::heard::{Filed, Inbox};
use super::records::Records;
use super::retained::{Cache, Edits, Readback, Spliced};
use super::scope::{Held, Scope, Watch};

mod form;
mod page;
mod pin;
mod retire;
mod scope;
mod serve;

pub(super) use retire::Answered;

/// docs/spec/runtime/dispatch.yaml, Scoped
const SPAN: usize = 32;

/// docs/spec/runtime/dispatch.yaml, Formed
pub(crate) struct Lens<'a> {
    pub(crate) registry: Option<&'a Registry>,
    pub(crate) calls: &'a crate::calls::Calls,
    pub(crate) hashes: (&'a str, &'a str),
    pub(crate) client: Option<&'a Client>,
    /// docs/spec/files/reads.yaml, Local
    pub(crate) directory: Option<&'a str>,
}

impl Lens<'_> {
    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) fn partition(&self) -> &str {
        self.calls.partition()
    }
}

/// docs/spec/runtime/dispatch.yaml, Reach
#[derive(Clone, PartialEq, Default)]
pub(crate) enum Reach {
    #[default]
    Unreplicated,
    Reachable,
    /// docs/spec/mutations/online.yaml, Offline
    Redialed,
    /// docs/spec/mutations/online.yaml, Offline
    Lost,
    /// docs/spec/mutations/online.yaml, Offline
    Missed,
    Offline,
    Failed,
    /// docs/spec/sync/replication.yaml, Terminal
    Refused(binding::Failure),
}

impl Reach {
    /// docs/spec/runtime/dispatch.yaml, Reach
    const fn online(&self) -> bool {
        matches!(self, Self::Reachable | Self::Redialed)
    }

    /// docs/spec/mutations/online.yaml, Offline
    const fn reaches(&self) -> bool {
        matches!(self, Self::Reachable | Self::Lost)
    }

    const fn replicates(&self) -> bool {
        !matches!(self, Self::Unreplicated)
    }

    const fn refused(&self) -> Option<&binding::Failure> {
        match self {
            Self::Refused(failure) => Some(failure),
            _ => None,
        }
    }
}

/// docs/spec/runtime/dispatch.yaml, Served; docs/spec/queries/watches.yaml, Publish
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Last {
    #[default]
    None,
    Unloaded,
    /// docs/spec/queries/watches.yaml, Reconnected, Holds
    Value {
        digest: Digest,
        connected: bool,
    },
    /// docs/spec/queries/watches.yaml, Reconnected, Holds
    Error {
        digest: Digest,
        connected: bool,
    },
}

impl Last {
    /// docs/spec/queries/watches.yaml, Holds
    const fn stands(self) -> bool {
        match self {
            Self::Value { .. } => true,
            Self::Error { connected, .. } => connected,
            Self::None | Self::Unloaded => false,
        }
    }
}

/// docs/spec/runtime/dispatch.yaml, Served; docs/spec/queries/watches.yaml, Holds
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ran {
    Answered,
    Held,
}

/// docs/spec/runtime/dispatch.yaml, Formed
struct Described {
    identity: String,
    held: Option<Held>,
    whole: bool,
}

/// docs/spec/runtime/dispatch.yaml, Served
struct Returned {
    bytes: Vec<u8>,
    value: Option<Value>,
}

impl Returned {
    /// docs/spec/runtime/dispatch.yaml, Served
    fn value(&mut self) -> Result<&Value, StorageError> {
        let value = if let Some(value) = self.value.take() {
            value
        } else {
            #[cfg(feature = "counters")]
            crate::DECODED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Value::decode(&self.bytes).map_err(|_| {
                StorageError::Invariant("a query returned bytes that are not a value".to_owned())
            })?
        };
        Ok(self.value.insert(value))
    }
}

/// docs/spec/runtime/dispatch.yaml, Readback
struct Kept {
    digest: Digest,
    /// docs/spec/runtime/dispatch.yaml, Readback
    held: ResultParts,
    /// docs/spec/queries/pagination.yaml, Split
    split: Split,
    reading: Option<Readback>,
    /// docs/spec/runtime/dispatch.yaml, Readback
    turn: Option<u64>,
    /// docs/spec/queries/watches.yaml, Rebuilt
    proved: Proved,
}

/// docs/spec/queries/watches.yaml, Rebuilt
enum Proved {
    Runs(crate::handlers::Walked),
    /// docs/spec/queries/watches.yaml, Rebuilt
    Based(crate::handlers::Walked),
}

impl Default for Proved {
    fn default() -> Self {
        Self::Runs(crate::handlers::Walked::default())
    }
}

/// docs/spec/queries/watches.yaml, Stood
#[derive(Clone, Copy)]
enum Newest {
    At(i64),
    /// docs/spec/queries/watches.yaml, Stood
    Last,
}

/// docs/spec/queries/watches.yaml, Stood
#[derive(Clone, Copy)]
enum Record {
    Nothing,
    Queued(i64),
    /// docs/spec/queries/watches.yaml, Stood
    Settled,
    Applied(i64),
}

/// docs/spec/runtime/dispatch.yaml, Formed, Pinned
enum Start {
    Unpaged,
    /// docs/spec/runtime/dispatch.yaml, Formed
    Several,
    Page {
        seam: Digest,
        stand: Stand,
    },
}

impl Start {
    const fn seam(&self) -> Option<&Digest> {
        match self {
            Self::Page { seam, .. } => Some(seam),
            Self::Unpaged | Self::Several => None,
        }
    }
}

/// docs/spec/sync/pages.yaml, Stand
#[derive(Clone, Copy)]
enum Stand {
    Placed,
    Past,
    /// docs/spec/queries/pagination.yaml, Provisional
    Chained,
}

/// docs/spec/queries/pagination.yaml, Split
struct Half {
    seam: Digest,
    text: Arc<str>,
    withheld: bool,
}

/// docs/spec/runtime/dispatch.yaml, Localized
#[derive(Default)]
pub(super) struct Localized {
    /// docs/spec/storage/ids.md, Unnamed
    pub(super) unnamed: Vec<Arc<str>>,
    pub(super) paired: Vec<Arc<str>>,
    /// docs/spec/queries/watches.yaml, Copied
    pub(super) copied: Copied,
}

/// docs/spec/runtime/dispatch.yaml, Formed
pub(super) struct View {
    /// docs/spec/runtime/dispatch.yaml, Served
    hosted: bool,
    start: Start,
    half: Option<Box<Half>>,
    described: Option<Described>,
    /// docs/spec/runtime/dispatch.yaml, Readback
    retained: Option<Kept>,
    /// docs/spec/runtime/dispatch.yaml, Readback
    edits: Edits,
    cover: Cover,
    /// docs/spec/runtime/dispatch.yaml, Formed
    unresolved: Option<Box<(String, Digest)>>,
    /// docs/spec/runtime/dispatch.yaml, Formed
    faulted: Option<String>,
    /// docs/spec/runtime/dispatch.yaml, Served
    healing: bool,
    last: Last,
    record: Record,
    ran: Ran,
    /// docs/spec/runtime/dispatch.yaml, Pinned
    pub(super) ends: crate::handlers::Ends,
    id: String,
    /// docs/spec/runtime/dispatch.yaml, Formed
    filed: BTreeSet<(String, String)>,
    localized: Option<Box<Localized>>,
    /// docs/spec/queries/watches.yaml, `OwnWrites`
    ranging: Vec<String>,
    pub(super) inbox: Inbox,
    pub(super) heard: Filed,
}

impl View {
    /// docs/spec/runtime/dispatch.yaml, Scoped
    fn scoped(&self) -> Option<&Held> {
        self.described
            .as_ref()
            .and_then(|described| described.held.as_ref())
    }

    /// docs/spec/queries/pagination.yaml, Complete
    fn spans(&self, key: &str) -> bool {
        !matches!(self.start, Start::Several)
            && self.half.is_none()
            && self.ends.is_empty()
            && self
                .retained
                .as_ref()
                .is_none_or(|kept| kept.held.key() != key)
    }

    /// docs/spec/queries/pagination.yaml, Complete
    fn paged(&self) -> bool {
        self.described
            .as_ref()
            .and_then(|described| described.held.as_ref())
            .is_some_and(|held| {
                held.subscription()
                    .pull_args
                    .pointer("/paginationOpts")
                    .is_some()
            })
    }

    #[cfg(feature = "counters")]
    pub(super) fn held(&self) -> u64 {
        self.edits.len() as u64
    }

    pub(super) fn new(args: &Value, hosted: bool) -> Self {
        let id = match args.pointer("/paginationOpts/id") {
            Some(Value::String(id)) => id.clone(),
            Some(Value::Float64(id)) => id.to_bits().to_string(),
            _ => String::new(),
        };
        let Asked { cursor, end } = Asked::new(args);
        let start = match cursor {
            Err(()) => Start::Several,
            Ok(None) => Start::Unpaged,
            Ok(Some(At { cursor, text, .. })) => Start::Page {
                seam: seam(cursor.scope.as_deref(), text, Some(&cursor), &id),
                stand: match (&cursor.pin, cursor.past.is_empty()) {
                    (Some(_), _) => Stand::Chained,
                    (None, false) => Stand::Past,
                    (None, true) => Stand::Placed,
                },
            },
        };
        let half = end.map(|At { cursor, text, .. }| {
            Box::new(Half {
                seam: seam(cursor.scope.as_deref(), text, Some(&cursor), &id),
                text: Arc::from(text),
                withheld: withheld(Some(&cursor)),
            })
        });
        Self {
            hosted,
            start,
            half,
            described: None,
            retained: None,
            edits: Edits::default(),
            cover: Cover::Uncovered,
            unresolved: None,
            faulted: None,
            healing: false,
            last: Last::None,
            record: Record::Nothing,
            ran: Ran::Answered,
            ends: crate::handlers::Ends::Unpinned,
            id,
            filed: BTreeSet::new(),
            localized: None,
            ranging: Vec::new(),
            inbox: Inbox::default(),
            heard: Filed::default(),
        }
    }

    /// docs/spec/queries/watches.yaml, Unreturned
    pub(super) fn hear(&mut self, watch: Watch, heard: &mut Records) {
        let Some(reading) = self
            .retained
            .as_mut()
            .and_then(|kept| kept.reading.as_mut())
        else {
            heard.results(watch, &mut self.heard, &[]);
            return;
        };
        if let Some(ids) = reading.heard(heard) {
            heard.results(watch, &mut self.heard, &ids);
        }
    }

    /// docs/spec/queries/watches.yaml, Upgraded
    pub(super) fn unprove(&mut self, watch: Watch, heard: &mut Records) {
        heard.results(watch, &mut self.heard, &[]);
        if let Some(kept) = self.retained.as_mut() {
            kept.reading = None;
        }
    }

    pub(super) fn unhear(&mut self, watch: Watch, heard: &mut Records) {
        heard.unfile(watch, &mut self.heard, self.edits.heard());
    }

    /// docs/spec/queries/watches.yaml, Reconnected
    const fn offline(&self) -> bool {
        matches!(
            self.last,
            Last::Value {
                connected: false,
                ..
            }
        )
    }

    pub(super) fn localized(&mut self) -> Localized {
        self.localized
            .take()
            .map_or_else(Localized::default, |localized| *localized)
    }

    pub(super) fn ranging(&self) -> &[String] {
        &self.ranging
    }

    /// docs/spec/queries/watches.yaml, Late
    pub(in super::super) fn held_key(&self) -> Option<&str> {
        self.described
            .as_ref()?
            .held
            .as_ref()
            .map(super::scope::Held::key)
    }
}

/// docs/spec/storage/outbox.md, Hidden
struct Hidden {
    tables: BTreeSet<String>,
    replay: Replay,
}

/// docs/spec/storage/outbox.md, Hidden
enum Replay {
    Queued,
    Replied(Option<i64>),
}

/// docs/spec/runtime/dispatch.yaml, Scoped
#[derive(Default)]
pub(super) struct Hosts {
    reach: Reach,
    scope: Scope,
    scoped: BTreeSet<Watch>,
    /// docs/spec/runtime/dispatch.yaml, Formed
    pending: BTreeSet<Watch>,
    /// docs/spec/runtime/dispatch.yaml, Formed
    moving: BTreeMap<String, Roster>,
    seams: BTreeMap<Digest, Seam>,
    /// docs/spec/runtime/dispatch.yaml, Served
    refusals: BTreeMap<String, QueryRefusal>,
    /// docs/spec/runtime/dispatch.yaml, Formed
    identity: Option<String>,
    /// docs/spec/runtime/dispatch.yaml, Scoped
    fresh: bool,
    /// docs/spec/runtime/dispatch.yaml, Formed
    moved: BTreeSet<Watch>,
    /// docs/spec/queries/watches.yaml, Upgraded
    withheld: BTreeSet<Watch>,
    results: BTreeSet<String>,
    refused: BTreeSet<String>,
    /// docs/spec/queries/watches.yaml, Paged
    copied: BTreeSet<Watch>,
    /// docs/spec/queries/watches.yaml, Late
    pub(in super::super) behind: BTreeSet<String>,
    /// docs/spec/runtime/dispatch.yaml, Formed
    faults: Vec<(&'static str, binding::Failure)>,
    /// docs/spec/runtime/dispatch.yaml, Readback
    turns: u64,
    /// docs/spec/queries/watches.yaml, Stood
    newest: BTreeMap<String, Newest>,
    /// docs/spec/runtime/dispatch.yaml, Formed
    uploads: usize,
    /// docs/spec/storage/outbox.md, Hidden
    hidden: BTreeMap<String, Hidden>,
    /// docs/spec/storage/outbox.md, Hidden
    stalled: bool,
    #[cfg(feature = "counters")]
    written: u64,
    #[cfg(feature = "counters")]
    bounded: u64,
    #[cfg(feature = "counters")]
    closed: u64,
}

/// docs/spec/runtime/kernel.yaml, Supervised; docs/spec/runtime/dispatch.yaml, Formed
#[derive(Default, Clone, Copy)]
pub(crate) struct Uploaded {
    pub(crate) began: bool,
    pub(crate) settled: bool,
}

impl Uploaded {
    pub(crate) const fn then(&mut self, later: Self) {
        self.began |= later.began;
        self.settled |= later.settled;
    }
}

impl Hosts {
    fn pinned(&self, seam: &Digest) -> Option<&Arc<str>> {
        self.seams.get(seam)?.pinned.as_ref()
    }
}

/// docs/spec/sync/pages.yaml, Stand
#[derive(Default)]
struct Seam {
    before: Few<Before>,
    after: Few<Watch>,
    /// docs/spec/queries/pagination.yaml, Provisional
    pinned: Option<Arc<str>>,
}

/// docs/spec/sync/pages.yaml, Stand
struct Before {
    watch: Watch,
    withheld: bool,
}

impl PartialEq for Before {
    fn eq(&self, other: &Self) -> bool {
        self.watch == other.watch
    }
}

impl Eq for Before {}

impl PartialOrd for Before {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Before {
    fn cmp(&self, other: &Self) -> Ordering {
        self.watch.cmp(&other.watch)
    }
}

impl Borrow<Watch> for Before {
    fn borrow(&self) -> &Watch {
        &self.watch
    }
}

impl Seam {
    /// docs/spec/sync/pages.yaml, Stand
    fn precede(&mut self, watch: Watch, withheld: bool) {
        self.before.remove(&watch);
        self.before.insert(Before { watch, withheld });
    }
}

/// docs/spec/sync/pages.yaml, Stand
fn withheld(end: Option<&Cursor>) -> bool {
    end.is_some_and(|end| !end.past.is_empty())
}

/// docs/spec/queries/pagination.yaml, Provisional
/// docs/spec/runtime/dispatch.yaml, Copied
fn seam(scope: Option<&str>, text: &str, decoded: Option<&Cursor>, id: &str) -> Digest {
    if let Some(decoded) = decoded {
        if let (None, Some(sealed)) = (&decoded.pin, &decoded.sealed) {
            return cursor::digest(&format!("sealed\0{sealed}"));
        }
        let id = if decoded.pin.is_some() { id } else { "" };
        let scope = scope.unwrap_or_default();
        return cursor::digest(&format!("{scope}\0{text}\0{id}"));
    }
    let scope = scope.unwrap_or_default();
    cursor::digest(&format!("{scope}\0{text}\0"))
}

impl End {
    /// docs/spec/runtime/dispatch.yaml, Pinned; docs/spec/queries/pagination.yaml, Provisional
    fn new(read: &str, text: Arc<str>, id: &str) -> Self {
        let scope = read.split_once('\0').map_or(read, |(scope, _)| scope);
        let provisional = Answer::provisional(scope, read);
        Self {
            read: cursor::digest(read),
            seam: seam(Some(scope), &text, Cursor::decode(&text).as_ref(), id),
            provisional: cursor::digest(&format!("{scope}\0{provisional}\0{id}")),
            text,
        }
    }
}

/// docs/spec/runtime/dispatch.yaml, Formed
#[derive(Default)]
struct Roster {
    rows: BTreeMap<String, BTreeSet<Watch>>,
    watches: BTreeMap<Watch, usize>,
}

/// docs/spec/queries/pagination.yaml, Complete
struct Run {
    cache: Option<Cache>,
    complete: bool,
    writes: Writes,
    pins: bool,
}

/// docs/spec/queries/watches.yaml, `OwnWrites`
#[derive(Clone, Copy, PartialEq, Eq)]
enum Writes {
    Unread,
    Shown,
    /// docs/spec/runtime/dispatch.yaml, Pinned
    Owed,
}

/// docs/spec/runtime/dispatch.yaml, Served; docs/spec/queries/watches.yaml, Holds
enum Served {
    Run(Run),
    /// docs/spec/queries/watches.yaml, Holds
    Kept,
    /// docs/spec/queries/watches.yaml, Rebuilt
    Based(Base),
}

impl Run {
    /// docs/spec/queries/watches.yaml, `OwnWrites`
    const LOCAL: Self = Self {
        cache: None,
        complete: true,
        writes: Writes::Shown,
        pins: true,
    };

    const fn new(complete: bool) -> Self {
        Self {
            cache: None,
            complete,
            writes: Writes::Unread,
            pins: true,
        }
    }
}

impl Served {
    const fn run(complete: bool) -> Self {
        Self::Run(Run::new(complete))
    }
}

/// docs/spec/runtime/dispatch.yaml, Served
#[derive(Clone, Copy, PartialEq, Eq)]
enum Cover {
    Uncovered,
    /// docs/spec/queries/watches.yaml, Stood
    Sent,
    /// docs/spec/runtime/dispatch.yaml, Served
    Covered,
    /// docs/spec/runtime/dispatch.yaml, Served
    Answered,
}

/// docs/spec/runtime/dispatch.yaml, Served
pub(super) enum Shown {
    Unloaded,
    Value(Vec<u8>),
    Error(binding::CoreAnswer),
    /// docs/spec/queries/watches.yaml, Holds
    Kept,
    /// docs/spec/runtime/dispatch.yaml, Pinned
    Owed,
    /// docs/spec/queries/watches.yaml, Rebuilt
    Based(Base, Box<(Done, Option<Value>)>),
}

/// docs/spec/runtime/dispatch.yaml, Served
enum Landed {
    Copy(Cache),
    Run(bool),
    /// docs/spec/queries/watches.yaml, Rebuilt
    Kept,
    /// docs/spec/queries/watches.yaml, Rebuilt
    Based(Base),
}

/// docs/spec/queries/watches.yaml, Rebuilt
enum Rows {
    Whole,
    Withheld,
    Kept,
    Based(Base),
}

impl Rows {
    const fn of(withheld: bool) -> Self {
        if withheld {
            Self::Withheld
        } else {
            Self::Whole
        }
    }
}

impl Watches {
    /// docs/spec/runtime/dispatch.yaml, Reach
    pub(crate) const fn online(&self) -> bool {
        self.hosts.reach.online()
    }

    /// docs/spec/queries/watches.yaml, Stood
    pub(super) fn wrote(&mut self, change: &WatchChange) {
        let rows = change.rows.iter().map(|row| &row.table);
        for table in change.tables.iter().chain(rows) {
            if let Some(newest) = self.hosts.newest.get_mut(table) {
                *newest = Newest::Last;
            }
        }
    }

    /// docs/spec/storage/outbox.md, Hidden
    pub(crate) fn hide(&mut self, writes: BTreeMap<String, BTreeSet<String>>, outbox: &mut Outbox) {
        let before = std::mem::take(&mut self.hosts.hidden);
        for (mutation, tables) in writes {
            let replay = Replay::Queued;
            self.hosts
                .hidden
                .insert(mutation, Hidden { tables, replay });
        }
        let mut shown = BTreeSet::new();
        for (mutation, hidden) in before {
            if matches!(hidden.replay, Replay::Replied(_)) {
                self.hosts.hidden.insert(mutation, hidden);
            } else if !self.hosts.hidden.contains_key(&mutation) {
                shown.extend(hidden.tables);
            }
        }
        self.show(shown, outbox);
    }

    /// docs/spec/storage/outbox.md, Hidden
    pub(crate) fn replied(
        &mut self,
        mutation: &str,
        (refused, at): (bool, Option<i64>),
        outbox: &mut Outbox,
    ) {
        if refused {
            if let Some(hidden) = self.hosts.hidden.remove(mutation) {
                self.show(hidden.tables, outbox);
            }
        } else if let Some(hidden) = self.hosts.hidden.get_mut(mutation) {
            hidden.replay = Replay::Replied(at);
        }
    }

    /// docs/spec/storage/outbox.md, Hidden
    pub(crate) fn hiding(&self) -> bool {
        !self.hosts.hidden.is_empty()
    }

    /// docs/spec/storage/outbox.md, Hidden
    pub(crate) fn paced(&mut self, (owed, through): (bool, Option<i64>), outbox: &mut Outbox) {
        let moved = std::mem::replace(&mut self.hosts.stalled, !owed) == owed;
        let mut shown = BTreeSet::new();
        self.hosts.hidden.retain(|_, hidden| match hidden.replay {
            Replay::Queued => {
                if moved {
                    shown.extend(hidden.tables.iter().cloned());
                }
                true
            }
            Replay::Replied(at) => {
                let landed = through.is_some_and(|through| at.is_none_or(|at| through >= at));
                if landed {
                    shown.append(&mut hidden.tables);
                }
                !landed
            }
        });
        self.show(shown, outbox);
    }

    /// docs/spec/storage/outbox.md, Hidden
    fn show(&mut self, tables: BTreeSet<String>, outbox: &mut Outbox) {
        if !tables.is_empty() {
            self.reach(
                &WatchChange {
                    tables: tables.into_iter().collect(),
                    rows: Vec::new(),
                },
                outbox,
            );
        }
    }

    /// docs/spec/storage/outbox.md, Hidden; docs/spec/queries/watches.yaml, Holds
    fn hides(&self, reads: &ReadSet) -> bool {
        !self.hosts.hidden.is_empty()
            && self.online()
            && super::readers::tables(reads).any(|table| {
                self.hosts.hidden.values().any(|hidden| {
                    (!self.hosts.stalled || matches!(hidden.replay, Replay::Replied(_)))
                        && hidden.tables.contains(table)
                })
            })
    }

    /// docs/spec/mutations/online.yaml, Offline
    pub(crate) const fn reaches(&self) -> bool {
        self.hosts.reach.reaches()
    }

    /// docs/spec/runtime/dispatch.yaml, Reach
    pub(crate) fn link(&mut self, reach: Reach, outbox: &mut Outbox) {
        if self.hosts.reach == reach {
            return;
        }
        let before = std::mem::replace(&mut self.hosts.reach, reach);
        if before.replicates() != self.hosts.reach.replicates() {
            self.forget(outbox);
        }
        if before.online() != self.hosts.reach.online()
            || before.refused() != self.hosts.reach.refused()
        {
            self.again_all();
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Scoped
    pub(crate) fn started(&mut self, outbox: &mut Outbox) {
        self.hosts.fresh = true;
        self.behind.clear();
        self.hosts.behind.clear();
        let late = std::mem::take(&mut self.late);
        if !late.is_empty() {
            self.owe(late, outbox);
        }
        self.forget(outbox);
    }

    /// docs/spec/runtime/dispatch.yaml, Formed; docs/spec/runtime/kernel.yaml, Supervised
    pub(crate) fn turned(&mut self, tick: &RemoteTick) -> Uploaded {
        self.hosts.turns = self.hosts.turns.wrapping_add(1);
        let mut uploaded = Uploaded::default();
        if let Some(pending) = &tick.pending {
            uploaded = Uploaded {
                began: self.hosts.uploads == 0 && pending.uploads > 0,
                settled: pending.uploads < self.hosts.uploads,
            };
            if uploaded.settled {
                self.moves("_storage", None);
            }
            self.hosts.uploads = pending.uploads;
        }
        // docs/spec/queries/watches.yaml, Stood
        let settled = (tick.events.iter()).filter_map(|event| match event {
            TickEvent::Settlement(settlement) => Some(settlement.commit_seq),
            _ => None,
        });
        if let Some(through) = settled.max() {
            for entry in self.watched.values_mut() {
                if matches!(entry.view.record, Record::Queued(seq) if seq <= through) {
                    entry.view.record = Record::Settled;
                }
            }
        }
        for event in &tick.events {
            match event {
                TickEvent::Row(row) => {
                    // docs/spec/runtime/dispatch.yaml, Formed
                    if row.fields.is_empty() {
                        self.moves(&row.table, Some(&row.id));
                    }
                }
                TickEvent::Revision(revision, _) => {
                    self.moves(&revision.table, Some(&revision.local_document_id));
                }
                TickEvent::Settlement(settlement) => {
                    for (table, id, _) in &settlement.mapped {
                        self.moves(table, Some(id));
                    }
                }
                TickEvent::Result(key) => {
                    self.hosts.scope.land(key);
                    let holders: Vec<Watch> = self.hosts.scope.holders(key).collect();
                    for watch in holders {
                        if let Some(entry) = self.watched.get_mut(&watch) {
                            if let Some(kept) = &mut entry.view.retained {
                                kept.proved = Proved::default();
                            }
                            entry.view.unprove(watch, &mut self.readers.records);
                        }
                    }
                    self.hosts.results.insert(key.clone());
                }
                TickEvent::Refusal(refusal) => {
                    self.hosts.refused.insert(refusal.result_cache_key.clone());
                    if refusal.message.is_some() {
                        self.hosts
                            .refusals
                            .insert(refusal.result_cache_key.clone(), refusal.clone());
                    } else {
                        self.hosts.refusals.remove(&refusal.result_cache_key);
                    }
                }
                TickEvent::Kept(_)
                | TickEvent::Landed(_)
                | TickEvent::Diagnostic(_)
                | TickEvent::PushError(_)
                | TickEvent::Behind(..)
                | TickEvent::Caught(..)
                | TickEvent::PageBehind(_)
                | TickEvent::PageCaught(_) => {}
            }
        }
        uploaded
    }

    /// docs/spec/runtime/dispatch.yaml, Formed
    fn moves(&mut self, table: &str, id: Option<&str>) {
        let Some(moving) = self.hosts.moving.get(table) else {
            return;
        };
        match id {
            Some(id) => self
                .hosts
                .moved
                .extend(moving.rows.get(id).into_iter().flatten().copied()),
            None => self.hosts.moved.extend(moving.watches.keys().copied()),
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Formed
    #[inline(never)]
    pub(crate) fn took(
        &mut self,
        lens: &Lens<'_>,
        outbox: &mut Outbox,
        broken: &mut crate::broken::Broken,
    ) {
        if self.hosts.moved.is_empty()
            && self.hosts.results.is_empty()
            && self.hosts.refused.is_empty()
        {
            return;
        }
        for watch in std::mem::take(&mut self.hosts.moved) {
            self.keep(watch, None);
        }
        // docs/spec/queries/watches.yaml, Upgraded
        if !self.hosts.results.is_empty() {
            for watch in self.hosts.withheld.clone() {
                self.keep(watch, None);
            }
        }
        let results = std::mem::take(&mut self.hosts.results);
        let refused = std::mem::take(&mut self.hosts.refused);
        if self.hosts.scoped.is_empty() {
            return;
        }
        self.settled(lens, broken);
        self.recopied(&results, broken);
        let mut again = BTreeSet::new();
        let online = self.online();
        for key in results.iter().chain(&refused) {
            let spanning = if online || refused.contains(key) {
                Vec::new()
            } else {
                self.hosts
                    .scope
                    .spanning(key, SPAN)
                    .filter(|(held, watch)| {
                        *held != key.as_str()
                            && self
                                .watched
                                .get(watch)
                                .is_some_and(|entry| entry.view.spans(held))
                    })
                    .map(|(_, watch)| watch)
                    .collect()
            };
            let holders = self.hosts.scope.holders(key).chain(spanning);
            // docs/spec/queries/watches.yaml, Rewritten
            for watch in holders {
                let refusal = self.hosts.refusals.contains_key(key);
                if let Some(entry) = self.watched.get_mut(&watch) {
                    entry.view.cover = Cover::Uncovered;
                    if refusal {
                        entry.view.last = Last::None;
                    }
                }
                again.insert(watch);
            }
        }
        if !again.is_empty() || !self.hosts.copied.is_empty() {
            self.version += 1;
            let at = self.version;
            for watch in again.iter().chain(&self.hosts.copied) {
                if self.watched.contains_key(watch) {
                    outbox.owe(*watch, at);
                }
            }
        }
        for watch in again {
            self.landing(watch, lens, outbox, broken);
        }
        for watch in std::mem::take(&mut self.hosts.copied) {
            self.again(watch);
        }
    }

    /// docs/spec/sync/pages.yaml, Sealed
    fn recopied(&mut self, results: &BTreeSet<String>, broken: &mut crate::broken::Broken) {
        let landed: Vec<(&str, Watch)> = results
            .iter()
            .flat_map(|key| {
                self.hosts
                    .scope
                    .holders(key)
                    .map(move |watch| (key.as_str(), watch))
            })
            .collect();
        if landed.is_empty() {
            return;
        }
        let _recopied = self.stepped(
            broken,
            crate::broken::Asked::Nobody,
            |budgets| &mut budgets.landed,
            |watches, step| {
                for (key, watch) in &landed {
                    watches.recopy(step, *watch, key)?;
                }
                Ok(())
            },
        );
    }

    /// docs/spec/sync/pages.yaml, Sealed
    fn recopy(
        &mut self,
        step: &storage::Step<'_>,
        watch: Watch,
        key: &str,
    ) -> Result<(), StorageError> {
        let Some(entry) = self.watched.get_mut(&watch) else {
            return Ok(());
        };
        retained(step, &mut entry.view, key).map(drop)
    }
}

/// docs/spec/runtime/dispatch.yaml, Formed
struct Formed {
    args: Value,
    /// docs/spec/queries/pagination.yaml, Complete
    start: Value,
    cursor: Option<RemoteCursor>,
    end: Option<Value>,
}

enum Boundary {
    /// docs/spec/runtime/dispatch.yaml, Formed
    None,
    /// docs/spec/runtime/dispatch.yaml, Formed
    Unmapped,
    End,
    Row(Value),
    /// docs/spec/runtime/dispatch.yaml, Formed
    Sealed(String),
}

fn boundary(row: Value) -> Value {
    let mut end = Object::with_capacity(1);
    end.insert("boundary", row);
    Value::Object(end)
}

fn sealed_boundary(sealed: String) -> Value {
    let mut at = Object::with_capacity(1);
    at.insert("cursor", Value::String(sealed));
    Value::Object(at)
}

fn keyed(ended: &str) -> bool {
    storage::json::object(ended).is_ok_and(|body| body.contains_key("k"))
}

/// docs/spec/sync/pages.yaml, Stand
fn past(entry: &ResultEntry) -> Vec<String> {
    let Some(page) = entry
        .withheld
        .and_then(|_| entry.skeleton.get("page").and_then(Value::as_array))
    else {
        return Vec::new();
    };
    let carried: BTreeSet<usize> = entry
        .rows
        .iter()
        .filter_map(|row| {
            let rest = row.path.strip_prefix("/page/")?;
            rest.split('/').next()?.parse().ok()
        })
        .collect();
    let mut past = Vec::new();
    for (at, item) in page.iter().enumerate().rev() {
        match row_of(item, carried.contains(&at)) {
            Some(id) => past.push(id.to_owned()),
            None => break,
        }
    }
    past.reverse();
    past
}

/// docs/spec/sync/pages.yaml, Stand
fn row_of(item: &Value, carries: bool) -> Option<&str> {
    if let Some(Value::String(id)) = item.get("_id") {
        return Some(id);
    }
    let Value::Object(fields) = item else {
        return None;
    };
    if carries {
        return None;
    }
    let mut ids = fields.values().filter_map(|field| match field.get("_id") {
        Some(Value::String(id)) => Some(id.as_str()),
        _ => None,
    });
    let id = ids.next()?;
    ids.next().is_none().then_some(id)
}

/// docs/spec/runtime/dispatch.yaml, Pinned
fn ends_at(fields: &Spliced<'_>, read: &Paged, end: &Cursor) -> bool {
    if end.is_end() {
        return fields.field("isDone") == Some(&Value::Boolean(true));
    }
    fields
        .field("continueCursor")
        .and_then(Value::as_str)
        .and_then(|ended| read.ended_at(ended, ran(read)))
        .is_some_and(|at| same(&at, end, "_creationTime"))
}

/// docs/spec/runtime/dispatch.yaml, Pinned
fn ran(read: &Paged) -> Option<cursor::Position> {
    match Cursor::decode(&read.continue_cursor)?.position {
        Place::At(position) => Some(position),
        Place::Start | Place::Unplaced => None,
    }
}

/// docs/spec/runtime/dispatch.yaml, Pinned
fn last(row: &Value, read: &Paged) -> Option<cursor::Position> {
    let Value::Object(row) = row else {
        return None;
    };
    Some(
        read.fields
            .iter()
            .map(|field| {
                (
                    field.clone(),
                    ColValue::of(crate::handlers::convert::at(row, field)),
                )
            })
            .collect(),
    )
}

/// docs/spec/runtime/dispatch.yaml, Pinned
fn same(left: &Cursor, right: &Cursor, ignored: &str) -> bool {
    if left.scope != right.scope {
        return false;
    }
    if let (Some(left), Some(right)) = (&left.sealed, &right.sealed) {
        return left == right;
    }
    match (&left.position, &right.position) {
        (Place::At(a), Place::At(b)) => {
            a.len() == b.len()
                && a.iter().zip(b).all(|((field, value), (other, held))| {
                    field == other && (field == ignored || value.compare(held).is_eq())
                })
        }
        (Place::Start, Place::Start) => left.pin == right.pin,
        _ => false,
    }
}

/// docs/spec/runtime/dispatch.yaml, Formed
struct At<'a> {
    path: String,
    cursor: Cursor,
    text: &'a str,
}

/// docs/spec/runtime/dispatch.yaml, Formed
struct Asked<'a> {
    cursor: Result<Option<At<'a>>, ()>,
    end: Option<At<'a>>,
}

impl<'a> Asked<'a> {
    fn new(args: &'a Value) -> Self {
        let mut cursors = Vec::new();
        let mut ends = Vec::new();
        paginated(args, &mut String::new(), &mut cursors, &mut ends);
        let cursor = match (cursors.len(), ends.len()) {
            (0 | 1, 0 | 1) => Ok(cursors.pop()),
            _ => Err(()),
        };
        Self {
            cursor,
            end: ends.pop(),
        }
    }
}

/// docs/spec/runtime/dispatch.yaml, Formed
fn paginated<'a>(
    value: &'a Value,
    pointer: &mut String,
    out: &mut Vec<At<'a>>,
    ends: &mut Vec<At<'a>>,
) {
    match value {
        Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                let at = pointer.len();
                pointer.push('/');
                pointer.push_str(&index.to_string());
                paginated(item, pointer, out, ends);
                pointer.truncate(at);
            }
        }
        Value::Object(fields) => {
            if let Some(Value::Float64(_)) = fields.get("numItems") {
                if let Some(Value::String(text)) = fields.get("cursor")
                    && let Some(cursor) = Cursor::decode(text)
                {
                    out.push(At {
                        path: format!("{pointer}/cursor"),
                        cursor,
                        text,
                    });
                }
                if let Some(Value::String(text)) = fields.get("endCursor")
                    && let Some(cursor) = Cursor::decode(text)
                {
                    ends.push(At {
                        path: pointer.clone(),
                        cursor,
                        text,
                    });
                }
            }
            for (key, field) in fields.iter() {
                let at = pointer.len();
                pointer.push('/');
                pointer.push_str(&key.replace('~', "~0").replace('/', "~1"));
                paginated(field, pointer, out, ends);
                pointer.truncate(at);
            }
        }
        _ => {}
    }
}

/// docs/spec/runtime/dispatch.yaml, Served
fn untouched(reads: &Reads) -> bool {
    reads.set.whole.is_empty()
        && reads.set.docs.is_empty()
        && reads.set.points.is_empty()
        && reads.set.windows.is_empty()
        && reads.set.unnamed.is_empty()
        && reads.set.paired.is_empty()
}

/// docs/spec/runtime/dispatch.yaml, Served
fn unheld(answer: &binding::CoreAnswer) -> bool {
    const CODE: &str = "EMBEDDED_UNHELD";
    match answer {
        binding::CoreAnswer::Threw { failure } | binding::CoreAnswer::Failed { failure } => {
            failure.code.as_deref() == Some(CODE)
        }
        _ => false,
    }
}

fn answer_of(done: Done) -> binding::CoreAnswer {
    match done {
        Done::Returned(value) => binding::CoreAnswer::Returned { value },
        Done::Threw(failure) | Done::Kept(failure) => {
            binding::CoreAnswer::Threw { failure: *failure }
        }
        Done::Failed(failure) => binding::CoreAnswer::Failed { failure: *failure },
        Done::Unread(error) => binding::CoreAnswer::Failed {
            failure: error.into(),
        },
        Done::Refused(reason) => binding::CoreAnswer::Failed {
            failure: reason.error().into(),
        },
        Done::Unsettled(..) => crate::failed(&crate::indeterminate().into()),
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn failed(error: StorageError) -> binding::CoreAnswer {
    binding::CoreAnswer::Failed {
        failure: binding::Failure::from(error),
    }
}

/// docs/spec/runtime/dispatch.yaml, Served
#[cold]
#[optimize(size)]
#[inline(never)]
fn refused(path: &str, refusal: &QueryRefusal) -> binding::CoreAnswer {
    binding::CoreAnswer::Threw {
        failure: binding::Failure {
            code: refusal.code.clone().or_else(|| {
                refusal
                    .data
                    .is_none()
                    .then(|| "EMBEDDED_REPLICATION".to_owned())
            }),
            refusal: refusal.refusal.clone(),
            message: refusal.message.clone().unwrap_or_default(),
            name: None,
            data: refusal.data.clone(),
            path: Some(path.to_owned()),
        },
    }
}

fn ranged(set: &ReadSet) -> Vec<&str> {
    let mut tables: Vec<&str> = set
        .whole
        .iter()
        .map(String::as_str)
        .chain(set.points.iter().map(|point| &*point.table))
        .chain(set.windows.iter().map(|window| window.table.as_str()))
        .collect();
    tables.sort_unstable();
    tables.dedup();
    tables
}

/// docs/spec/runtime/dispatch.yaml, Readback
fn retained(store: &storage::Step<'_>, view: &mut View, key: &str) -> Result<bool, StorageError> {
    let known = view
        .retained
        .as_ref()
        .filter(|kept| kept.held.key() == key)
        .map(|kept| kept.digest);
    let Some(since) = store
        .result()
        .since(key, known.as_ref().map(<[u8; 32]>::as_slice))?
    else {
        view.retained = None;
        return Ok(false);
    };
    let (held, decoded) = match since.entry {
        Some(held) => held,
        None if known.is_some() => return Ok(true),
        None => {
            view.retained = None;
            return Ok(false);
        }
    };
    let text = |field: &str| {
        decoded
            .skeleton
            .get(field)
            .and_then(Value::as_str)
            .map(str::to_owned)
    };
    let split = Split {
        status: text("pageStatus"),
        cursor: text("splitCursor"),
    };
    view.retained = Some(Kept {
        digest: since.digest,
        held,
        split,
        reading: None,
        turn: None,
        proved: Proved::default(),
    });
    Ok(true)
}

/// docs/spec/runtime/dispatch.yaml, Readback
fn kept(
    store: &storage::Step<'_>,
    view: &mut View,
    key: &str,
    spans: Option<u64>,
) -> Result<bool, StorageError> {
    let other = view.retained.take_if(|kept| kept.held.key() != key);
    if retained(store, view, key)? {
        return Ok(true);
    }
    let Some(turn) = spans else {
        return Ok(false);
    };
    view.retained = other;
    spanned(store, view, key, turn)
}

/// docs/spec/queries/pagination.yaml, Complete
fn spanned(
    store: &storage::Step<'_>,
    view: &mut View,
    key: &str,
    turn: u64,
) -> Result<bool, StorageError> {
    let Some(span) = key.get(..SPAN).filter(|_| {
        view.paged()
            && !matches!(view.start, Start::Several)
            && view.half.is_none()
            && view.ends.is_empty()
    }) else {
        view.retained = None;
        return Ok(false);
    };
    let taken = view
        .retained
        .as_ref()
        .filter(|kept| kept.turn == Some(turn) && kept.held.key().starts_with(span))
        .map(|kept| kept.held.key().to_owned());
    if let Some(taken) = taken
        && retained(store, view, &taken)?
    {
        return Ok(true);
    }
    let Some(latest) = store.result().latest(span, key)? else {
        view.retained = None;
        return Ok(false);
    };
    if !retained(store, view, &latest)? {
        return Ok(false);
    }
    if let Some(kept) = view.retained.as_mut() {
        kept.turn = Some(turn);
    }
    Ok(true)
}

/// docs/spec/runtime/dispatch.yaml, Formed
fn unpaged(args: &mut Value) {
    if let Some(Value::Object(options)) = args.pointer_mut("/paginationOpts") {
        for name in ["cursor", "endCursor", "numItems", "id"] {
            options.remove(name);
        }
    }
}
