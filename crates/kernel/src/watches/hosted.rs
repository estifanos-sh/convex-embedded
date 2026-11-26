//! What a watch answers while its store replicates (docs/spec/queries/watches.yaml, Online). The core forms each watch's hosted subscription from its
//! arguments and the ends its paginated reads pinned, holds the scope those subscriptions make with
//! the replication client, and reads each answer back from the retained result the client lands.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use remote::{QueryRefusal, RemoteCursor, RemoteTick, TickEvent};
use storage::{ColValue, EmbeddedStore, ResultEntry, StorageError};
use value::{Digest, Object, Value};

use crate::client::Client;
use crate::handlers::cursor::{self, Answer, Cursor};
use crate::handlers::registry::Registry;
use crate::handlers::tracker::{Copied, Paged};
use crate::handlers::{Done, ReadSet, Reads};
use crate::outbox::Outbox;

use super::Watches;
use super::heard::{Filed, Heard, Inbox};
use super::retained::{Edits, Reading};
use super::scope::{Held, Scope, Watch};

mod form;
mod page;
mod pin;
mod retire;
mod scope;
mod serve;

/// The leading hex digits of a result's key, which every page of its query from one start shares.
const SPAN: usize = 32;

/// What the core reads a watch's answer with: the application's functions, the identity
/// partition the store stands in, and the hashes a result is keyed under.
pub(crate) struct Lens<'a> {
    pub(crate) registry: Option<&'a Registry>,
    pub(crate) partition: &'a str,
    pub(crate) hashes: (&'a str, &'a str),
    pub(crate) client: Option<&'a Client>,
}

/// Whether the deployment is reachable, as the replication supervisor derives it. A store that
/// replicates is, until the supervisor says otherwise: a client starting counts as reachable,
/// since no event has yet said the deployment is out of reach.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Link {
    #[default]
    Reachable,
    /// The session's socket is lost while the network is up: watches read the store, yet the
    /// deployment is in reach until an attempt fails (docs/spec/mutations/online.yaml, Offline).
    Lost,
    Offline,
    /// A pull diagnostic, a failed attempt, or a replication ended or stopped.
    Failed,
}

/// What a watch last published.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Last {
    #[default]
    None,
    Loading,
    Value(Digest),
    Error(Digest),
}

/// The subscription a watch formed under one identity partition: `None` for a function of the
/// device alone, which the deployment holds no copy of. `whole` when it names everything the
/// watch pinned; one whose pinned end's row has no hosted twin yet is held without the end and
/// formed again when the settlement that maps that row says so.
struct Described {
    identity: String,
    held: Option<Held>,
    whole: bool,
}

/// A retained result as the store held it at `digest`, and what reading it back keeps, once a
/// run read it back.
struct Kept {
    digest: Digest,
    entry: ResultEntry,
    reading: Option<Reading>,
    /// The remote turn a page with no copy of its own took this one at.
    turn: Option<u64>,
    /// docs/spec/queries/watches.yaml, Upgraded: `entry` holds a withheld member no page returns.
    withheld: bool,
}

/// One watch's part of the hosted scope.
pub(super) struct View {
    /// The host reads the deployment's copy for it while the store replicates.
    hosted: bool,
    /// The pagination cursor its arguments carry, at its pointer; `Err` for more than one.
    cursor: Result<Option<Box<(String, Cursor)>>, ()>,
    /// The `endCursor` its arguments pin their paginated read at, at the pointer of the pagination
    /// options naming it (docs/spec/queries/pagination.yaml, Halves).
    end: Option<Box<(String, Cursor)>>,
    described: Option<Described>,
    /// The retained result the last run decoded, under the digest the store held it at.
    retained: Option<Kept>,
    /// What the store said of the rows its runs returned.
    edits: Edits,
    cover: Cover,
    /// The result the last run could not read back, at its skeleton.
    unresolved: Option<Box<(String, Digest)>>,
    /// The failure its subscription could not be formed under, last reported.
    faulted: Option<String>,
    /// The last run failed before it read anything: no write can change what it read, so it
    /// runs again on what can heal it, a client starting.
    healing: bool,
    last: Last,
    /// The last answer was given while connected (docs/spec/queries/watches.yaml, Reconnected
    /// and Holds).
    connected: bool,
    /// The end each paginated read's first answer that was not done fixed, by read: Convex's
    /// query journal. Every later run reads to it, so a row written into a page grows the page
    /// rather than pushing its last row past the cursor the next page starts at.
    pub(super) ends: BTreeMap<String, String>,
    seam: Option<String>,
    /// docs/spec/queries/pagination.yaml, Halves
    half: Option<(String, String)>,
    id: String,
    /// The rows, by table and local id, whose remote change may move its subscription.
    filed: BTreeSet<(String, String)>,
    /// docs/spec/storage/ids.md, Unnamed
    unnamed: Vec<Arc<str>>,
    /// docs/spec/queries/watches.yaml, Copied
    copied: Copied,
    /// docs/spec/queries/watches.yaml, `OwnWrites`
    ranging: Vec<String>,
    pub(super) inbox: Inbox,
    pub(super) heard: Filed,
}

impl View {
    /// docs/spec/queries/pagination.yaml, Complete
    fn spans(&self, key: &str) -> bool {
        self.cursor.is_ok()
            && self.end.is_none()
            && self.ends.is_empty()
            && self
                .retained
                .as_ref()
                .is_none_or(|kept| kept.entry.key != key)
    }

    #[cfg(feature = "bench")]
    pub(super) fn held(&self) -> u64 {
        self.edits.heard().count() as u64
    }

    pub(super) fn new(args: &Value, hosted: bool) -> Self {
        let mut cursors = Vec::new();
        let mut ends = Vec::new();
        paginated(args, &mut String::new(), &mut cursors, &mut ends);
        let id = match args.pointer("/paginationOpts/id") {
            Some(Value::String(id)) => id.clone(),
            Some(Value::Float64(id)) => id.to_bits().to_string(),
            _ => String::new(),
        };
        let (cursor, seam) = match (cursors.len(), ends.len()) {
            (0 | 1, 0 | 1) => {
                let cursor = cursors.pop();
                let seam = cursor
                    .as_ref()
                    .map(|((_, cursor), text)| seam(&cursor.scope, text, &id));
                (Ok(cursor.map(|(cursor, _)| Box::new(cursor))), seam)
            }
            _ => (Err(()), None),
        };
        let end = ends.pop();
        let half = end
            .as_ref()
            .map(|((_, end), text)| (self::seam(&end.scope, text, &id), text.clone()));
        Self {
            hosted,
            cursor,
            end: end.map(|(end, _)| Box::new(end)),
            described: None,
            retained: None,
            edits: Edits::default(),
            cover: Cover::Uncovered,
            unresolved: None,
            faulted: None,
            healing: false,
            last: Last::None,
            connected: false,
            ends: BTreeMap::new(),
            seam,
            half,
            id,
            filed: BTreeSet::new(),
            unnamed: Vec::new(),
            copied: Copied::default(),
            ranging: Vec::new(),
            inbox: Inbox::default(),
            heard: Filed::default(),
        }
    }

    /// docs/spec/queries/watches.yaml, Unreturned
    pub(super) fn hear(&mut self, watch: Watch, heard: &mut Heard, store: &EmbeddedStore) {
        heard.edits(watch, self.edits.filed());
        let Some((entry, reading)) = self
            .retained
            .as_mut()
            .and_then(|kept| Some((&kept.entry, kept.reading.as_mut()?)))
        else {
            heard.results(watch, &mut self.heard, Vec::new());
            heard.pages(watch, &mut self.heard, Vec::new());
            return;
        };
        if let Some(ids) = reading.heard() {
            heard.results(watch, &mut self.heard, ids);
        }
        if !entry.withheld {
            heard.pages(watch, &mut self.heard, Vec::new());
            return;
        }
        let mut pages = Err(StorageError::Ended);
        let ran = store.job(&mut |store| {
            pages = store.remote().doc().pages(&entry.key);
        });
        match ran.and(pages) {
            Ok(pages) => heard.pages(watch, &mut self.heard, pages),
            Err(_) => heard.unread(watch),
        }
    }

    pub(super) fn unhear(&mut self, watch: Watch, heard: &mut Heard) {
        heard.unfile(watch, &mut self.heard, self.edits.heard());
    }

    /// docs/spec/queries/watches.yaml, Reconnected
    const fn offline(&self) -> bool {
        !self.connected && matches!(self.last, Last::Value(_))
    }

    pub(super) fn unnamed(&mut self) -> Vec<Arc<str>> {
        std::mem::take(&mut self.unnamed)
    }

    pub(super) fn copied(&mut self) -> Copied {
        std::mem::take(&mut self.copied)
    }

    pub(super) fn ranging(&self) -> &[String] {
        &self.ranging
    }

    #[cfg(feature = "bench")]
    pub(super) fn shed(&mut self, part: crate::Part) {
        match part {
            crate::Part::Retained => self.retained = None,
            crate::Part::Edits => self.edits = Edits::default(),
            crate::Part::Described => self.described = None,
            _ => {}
        }
    }

    /// The page its arguments' cursor starts at the pinned end of.
    pub(super) fn chained(&self) -> Option<&str> {
        self.cursor.as_ref().ok()?.as_ref()?.1.pin.as_deref()
    }
}

/// The global part of the hosted scope.
#[derive(Default)]
pub(super) struct Hosts {
    /// The store replicates: its watches read the deployment's copy.
    replicates: bool,
    link: Link,
    /// The failure replication ended by: what every watch that reads the deployment's copy
    /// answers.
    terminal: Option<binding::Failure>,
    scope: Scope,
    scoped: BTreeSet<Watch>,
    /// Scoped watches whose subscription is to be formed at the next write. One that cannot be
    /// formed then waits, filed in `moving` under the rows it names, for the event that maps one.
    pending: BTreeSet<Watch>,
    /// The watches whose subscription a remote change may move, by the table and local id of the
    /// row whose change can: a row's change, or the settlement that maps it.
    moving: BTreeMap<String, Moving>,
    seams: BTreeMap<String, Seam>,
    /// Each refused retained result's refusal, which every watch answering into it reports.
    refusals: BTreeMap<String, QueryRefusal>,
    /// The identity partition the subscriptions were formed in.
    identity: Option<String>,
    /// The client holds nothing of the scope: the next write is the whole of it.
    fresh: bool,
    /// What remote turns changed since the watches last took it up: the watches whose
    /// subscription may move, the results, the refusals.
    moved: BTreeSet<Watch>,
    results: BTreeSet<String>,
    refused: BTreeSet<String>,
    /// docs/spec/queries/watches.yaml, Paged
    copied: BTreeSet<Watch>,
    /// What the core's own work failed in since the host last heard: a span and its error.
    faults: Vec<(&'static str, String)>,
    /// The remote turns taken up, which alone change the retained results.
    turns: u64,
    /// The uploads the replication client last held: one that leaves maps or drops its file,
    /// which writes no row a turn reports.
    uploads: usize,
    #[cfg(feature = "bench")]
    written: (u64, u64),
    #[cfg(feature = "bench")]
    bounded: u64,
    #[cfg(feature = "bench")]
    closed: u64,
}

impl Hosts {
    #[cfg(feature = "bench")]
    pub(super) fn shed(&mut self, part: crate::Part) {
        match part {
            crate::Part::Scope => self.scope = Scope::default(),
            crate::Part::Hosts => *self = Self::default(),
            _ => {}
        }
    }

    fn pinned(&self, seam: Option<&String>) -> Option<&String> {
        self.seams.get(seam?)?.pinned.as_ref()
    }
}

/// docs/spec/sync/pages.yaml, Stand
#[derive(Default)]
struct Seam {
    before: BTreeMap<Watch, bool>,
    after: BTreeSet<Watch>,
    /// docs/spec/queries/pagination.yaml, Provisional
    pinned: Option<String>,
}

/// docs/spec/sync/pages.yaml, Stand
fn withheld(end: &str) -> bool {
    Cursor::decode(end).is_some_and(|end| !end.past.is_empty())
}

/// docs/spec/queries/pagination.yaml, Provisional
fn seam(scope: &str, text: &str, id: &str) -> String {
    let id = if Cursor::decode(text).is_some_and(|cursor| cursor.pin.is_some()) {
        id
    } else {
        ""
    };
    cursor::pin(&format!("{scope}\0{text}\0{id}"))
}

fn provisional(read: &str, id: &str) -> String {
    let scope = read.split_once('\0').map_or(read, |(scope, _)| scope);
    seam(scope, &Answer::provisional(scope, read), id)
}

fn following(read: &str, end: &str, id: &str) -> [String; 2] {
    let scope = read.split_once('\0').map_or(read, |(scope, _)| scope);
    [seam(scope, end, id), provisional(read, id)]
}

/// The watches filed under one table's rows: by row, and each with how many of its rows it is
/// filed under, so a change to the whole table reaches its watches without visiting its rows.
#[derive(Default)]
struct Moving {
    rows: BTreeMap<String, BTreeSet<Watch>>,
    watches: BTreeMap<Watch, usize>,
}

/// What a run answers before a deployment's copy decides it: the run's own value or the retained
/// result read back, whether the answer is complete, whether it read the copy, and whether an
/// incomplete answer may pin (docs/spec/queries/pagination.yaml, Complete).
struct Served {
    cache: Option<Value>,
    complete: bool,
    local: bool,
    pins: bool,
}

impl Served {
    const fn run(complete: bool) -> Self {
        Self {
            cache: None,
            complete,
            local: false,
            pins: true,
        }
    }
}

/// How the retained result last read back stood against the run's own value.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Cover {
    Uncovered,
    /// It agreed with the run's value row for row: while no read defers to the deployment, the
    /// run's value answers.
    Covered,
    /// Covered, and the last answer is the run's own value, whatever the retained result holds.
    Answering,
}

/// What a run publishes.
pub(super) enum Shown {
    Loading,
    Value(Vec<u8>),
    Error(binding::CoreAnswer),
}

/// What a run that threw answers by: the deployment's copy, read back, or whether its error
/// answers.
enum Landed {
    Copy(Value),
    Run(bool),
}

impl Watches {
    /// Whether a watch answers now from the store only: offline, or a store that replicates not.
    /// Whether the deployment is reachable: a field the device holds only as a manifest loads.
    pub(crate) fn online(&self) -> bool {
        self.hosts.replicates && self.hosts.link == Link::Reachable
    }

    /// docs/spec/mutations/online.yaml, Offline
    pub(crate) fn reachable(&self) -> bool {
        self.hosts.replicates && matches!(self.hosts.link, Link::Reachable | Link::Lost)
    }

    /// The host says whether the store replicates.
    pub(crate) fn replicates(&mut self, replicates: bool) {
        if self.hosts.replicates == replicates {
            return;
        }
        let online = self.online();
        self.hosts.replicates = replicates;
        self.forget();
        if online != self.online() {
            self.again_all();
        }
    }

    /// Moves the deployment's reachability; every watch answers again when it moves.
    pub(crate) fn link(&mut self, link: Link) {
        let online = self.online();
        self.hosts.link = link;
        if online != self.online() {
            self.again_all();
        }
    }

    /// Moves the failure replication ended by; every watch answers again when it moves.
    pub(crate) fn refuse(&mut self, terminal: Option<&binding::Failure>) {
        if self.hosts.terminal.as_ref() == terminal {
            return;
        }
        self.hosts.terminal = terminal.cloned();
        self.again_all();
    }

    /// A replication client started: it holds none of the scope.
    pub(crate) fn started(&mut self) {
        self.hosts.fresh = true;
        self.forget();
    }

    /// What a remote turn reported: the tables it changed, and the retained results it rewrote or
    /// refused.
    pub(crate) fn turned(&mut self, tick: &RemoteTick) {
        self.hosts.turns = self.hosts.turns.wrapping_add(1);
        if let Some(pending) = &tick.pending {
            if pending.uploads < self.hosts.uploads {
                self.moves("_storage", None);
            }
            self.hosts.uploads = pending.uploads;
        }
        for event in &tick.events {
            match event {
                TickEvent::Row(row) => {
                    // A change to collaborative fields alone moves no id or cursor row.
                    if row.fields.is_empty() {
                        self.moves(&row.table, Some(&row.id));
                    }
                }
                TickEvent::Revision(revision) => {
                    self.moves(&revision.table, Some(&revision.local_document_id));
                }
                TickEvent::Settlement(settlement) => {
                    for (table, id, _) in &settlement.mapped {
                        self.moves(table, Some(id));
                    }
                }
                TickEvent::Result(key) => {
                    self.hosts.scope.land(key);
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
                TickEvent::Kept(_) | TickEvent::Diagnostic(_) | TickEvent::PushError(_) => {}
            }
        }
    }

    /// Marks the watches filed under the row `id` of `table`, or under any row of it, as moved.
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

    /// Takes up what remote turns changed, once the watches' subscriptions are formed: a
    /// subscription filed under a changed table is formed again, and every watch answering into
    /// a rewritten or refused result answers again.
    pub(crate) fn took(&mut self, lens: &Lens<'_>, outbox: &mut Outbox) {
        if self.hosts.moved.is_empty()
            && self.hosts.results.is_empty()
            && self.hosts.refused.is_empty()
        {
            return;
        }
        for watch in std::mem::take(&mut self.hosts.moved) {
            self.keep(watch, None);
        }
        let results = std::mem::take(&mut self.hosts.results);
        let refused = std::mem::take(&mut self.hosts.refused);
        if self.hosts.scoped.is_empty() {
            return;
        }
        self.settled(lens);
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
        for watch in again {
            self.landing(watch, lens, outbox);
        }
        for watch in std::mem::take(&mut self.hosts.copied) {
            self.again(watch);
        }
    }
}

/// The parts of a hosted subscription a watch formed.
struct Formed {
    args: Value,
    /// docs/spec/queries/pagination.yaml, Complete
    start: Value,
    cursor: Option<RemoteCursor>,
    end: Option<Value>,
}

enum Boundary {
    /// No cursor of ours.
    None,
    /// The cursor's row has no hosted twin yet.
    Unmapped,
    End,
    Row(Value),
    /// The deployment's sealed cursor the device's stands in for.
    Sealed(String),
}

fn boundary(row: Value) -> Value {
    let mut end = Object::new();
    end.insert("boundary", row);
    Value::Object(end)
}

fn sealed_boundary(sealed: String) -> Value {
    let mut at = Object::new();
    at.insert("cursor", Value::String(sealed));
    Value::Object(at)
}

fn keyed(ended: &str) -> bool {
    storage::json::object(ended).is_ok_and(|body| body.contains_key("k"))
}

/// Where the deployment's cursor `ended` says the page `read` ends, as the device positions it
/// (docs/spec/sync/pages.yaml, Stand), `run` where the rows it answers end. The cursor,
/// not the page's last item, names the end, so a page whose rows were all deleted still ends there.
fn ended_at(ended: &str, read: &Paged, run: Option<cursor::Position>) -> Option<Cursor> {
    let body = storage::json::object(ended).ok()?;
    let Value::String(sealed) = storage::json::value(body.get("e")?.get()).ok()? else {
        return None;
    };
    let Some(key) = body.get("k") else {
        let start = read.key.split_once('\0').map_or_default(|(_, start)| start);
        let position = match run {
            Some(run) => Some(run),
            None if start.is_empty() => None,
            None => Cursor::decode(start)?.position,
        };
        return Some(Cursor::sealed(&read.scope, position, sealed));
    };
    let key = storage::json::array(key.get()).ok()?;
    if read.equal.len() + key.len() != read.fields.len() {
        return None;
    }
    let mut values = read.equal.clone();
    for entry in key {
        let entry = storage::json::array(entry.get()).ok()?;
        values.push(match entry.first() {
            None => ColValue::Undefined,
            Some(value) => ColValue::of(Some(&storage::json::value(value.get()).ok()?)),
        });
    }
    let position = read.fields.iter().cloned().zip(values).collect();
    Some(Cursor::sealed(&read.scope, Some(position), sealed))
}

/// docs/spec/sync/pages.yaml, Stand
fn past(entry: &ResultEntry) -> Vec<String> {
    let Some(page) = entry
        .withheld
        .then(|| entry.skeleton.get("page").and_then(Value::as_array))
        .flatten()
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

/// Whether the copy `fields` ends at the pinned `end`, so its split falls inside the page.
fn ends_at(fields: &Object, read: &Paged, end: &Cursor) -> bool {
    if end.is_end() {
        return fields.get("isDone") == Some(&Value::Boolean(true));
    }
    fields
        .get("continueCursor")
        .and_then(Value::as_str)
        .and_then(|ended| ended_at(ended, read, ran(read)))
        .is_some_and(|at| same(&at, end, "_creationTime"))
}

/// Where the device's own run of the page `read` ended, when its cursor names a place.
fn ran(read: &Paged) -> Option<cursor::Position> {
    Cursor::decode(&read.continue_cursor)?.position
}

/// Where the last row of the page `fields` answers stands in the order `read` walks.
fn last(fields: &Object, read: &Paged) -> Option<cursor::Position> {
    let Some(Value::Object(row)) = fields.get("page")?.as_array()?.last() else {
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

/// Whether two cursors stand at one place, ignoring the field `ignored`.
fn same(left: &Cursor, right: &Cursor, ignored: &str) -> bool {
    if left.scope != right.scope {
        return false;
    }
    if let (Some(left), Some(right)) = (&left.sealed, &right.sealed) {
        return left == right;
    }
    match (&left.position, &right.position) {
        (Some(a), Some(b)) => {
            a.len() == b.len()
                && a.iter().zip(b).all(|((field, value), (other, held))| {
                    field == other && (field == ignored || value.compare(held).is_eq())
                })
        }
        (None, None) => left.pin == right.pin,
        _ => false,
    }
}

/// Every pagination cursor `value` carries, by its pointer, and every `endCursor`: an object with
/// a `cursor` or `endCursor` that is one of ours beside a `numItems`.
fn paginated<'a>(
    value: &'a Value,
    pointer: &mut String,
    out: &mut Vec<((String, Cursor), &'a str)>,
    ends: &mut Vec<((String, Cursor), String)>,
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
                    out.push(((format!("{pointer}/cursor"), cursor), text.as_str()));
                }
                if let Some(Value::String(text)) = fields.get("endCursor")
                    && let Some(end) = Cursor::decode(text)
                {
                    ends.push(((pointer.clone(), end), text.clone()));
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

/// Whether the run read nothing: no write can change what it read.
fn untouched(reads: &Reads) -> bool {
    reads.set.whole.is_empty()
        && reads.set.docs.is_empty()
        && reads.set.points.is_empty()
        && reads.set.windows.is_empty()
        && reads.set.unnamed.is_empty()
}

/// Whether the answer is a field the device holds only as a manifest.
fn pending(answer: &binding::CoreAnswer) -> bool {
    const CODE: &str = "EMBEDDED_PENDING";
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
        Done::Threw(failure) => binding::CoreAnswer::Threw { failure: *failure },
        Done::Failed(failure) => binding::CoreAnswer::Failed { failure: *failure },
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

/// The failure a query the deployment refused as `refusal` throws, which its host reads as the
/// deployment typed it: an Embedded code, an application's `ConvexError`, or a replication
/// failure.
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
        .chain(set.points.iter().map(|point| &point.table))
        .chain(set.windows.iter().map(|window| &window.table))
        .map(String::as_str)
        .collect();
    tables.sort_unstable();
    tables.dedup();
    tables
}

/// Whether the store holds the retained result `key`, decoded into `view` only when the store
/// holds it at another digest than the one the view last decoded it at.
fn retained(
    store: &storage::EmbeddedStore,
    view: &mut View,
    key: &str,
) -> Result<bool, StorageError> {
    let known = view
        .retained
        .as_ref()
        .filter(|kept| kept.entry.key == key)
        .map(|kept| kept.digest);
    let Some(since) = store
        .result()
        .since(key, known.as_ref().map(<[u8; 32]>::as_slice))?
    else {
        view.retained = None;
        return Ok(false);
    };
    let entry = match since.entry {
        Some(entry) => entry,
        None if known.is_some() => return Ok(true),
        None => {
            let Some(entry) = store.result().read(key)? else {
                view.retained = None;
                return Ok(false);
            };
            entry
        }
    };
    view.retained = Some(Kept {
        digest: since.digest,
        entry,
        reading: None,
        turn: None,
        withheld: false,
    });
    Ok(true)
}

/// Whether the store holds the copy a run of `key` answers from, decoded into `view`.
fn kept(
    store: &storage::EmbeddedStore,
    view: &mut View,
    key: &str,
    spans: Option<u64>,
) -> Result<bool, StorageError> {
    let other = view.retained.take_if(|kept| kept.entry.key != key);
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
    store: &storage::EmbeddedStore,
    view: &mut View,
    key: &str,
    turn: u64,
) -> Result<bool, StorageError> {
    let Some(span) = key
        .get(..SPAN)
        .filter(|_| view.cursor.is_ok() && view.end.is_none() && view.ends.is_empty())
    else {
        view.retained = None;
        return Ok(false);
    };
    let taken = view
        .retained
        .as_ref()
        .filter(|kept| kept.turn == Some(turn) && kept.entry.key.starts_with(span))
        .map(|kept| kept.entry.key.clone());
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

/// Takes from the query's pagination options what names a page, not where it starts.
fn unpaged(args: &mut Value) {
    if let Some(Value::Object(options)) = args.pointer_mut("/paginationOpts") {
        for name in ["cursor", "endCursor", "numItems", "id"] {
            options.remove(name);
        }
    }
}
