//! What a watch answers while its store replicates (docs/spec/queries/watches.yaml, Online). The core forms each watch's hosted subscription from its
//! arguments and the ends its paginated reads pinned, holds the scope those subscriptions make with
//! the replication client, and reads each answer back from the retained result the client lands.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use binding::Scalar;
use remote::{QueryRefusal, RemoteCursor, RemoteSubscription, RemoteTick, TickEvent};
use storage::{ColValue, EmbeddedStore, ResultEntry, StorageError};
use value::{Digest, Domain, Object, Value};

use crate::client::Client;
use crate::handlers::cursor::{self, Answer, Cursor};
use crate::handlers::registry::{self, Placement, Registry};
use crate::handlers::tracker::{Copied, Paged, ReadEnd};
use crate::handlers::{Done, Pins, ReadSet, Reads, stood};
use crate::outbox::Outbox;

use super::heard::{Filed, Heard, Inbox};
use super::retained::{Edits, Hold, Reading, Retained};
use super::scope::{Held, Scope, Watch};
use super::{Watches, unrange};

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

    /// docs/spec/queries/watches.yaml, Kept
    fn landing(&mut self, watch: Watch, lens: &Lens<'_>, outbox: &mut Outbox) {
        let written = self.hosts.copied.remove(&watch);
        let kept = self
            .watched
            .get_mut(&watch)
            .and_then(|entry| entry.kept.take())
            .filter(|kept| {
                !self.queued.contains(&watch)
                    && !kept.reads.set.reaches(&self.sealing)
                    && (!written || self.whole(watch))
            });
        let Some(kept) = kept else {
            #[cfg(feature = "bench")]
            self.because(watch, super::Queued::Landed);
            self.again(watch);
            return;
        };
        self.finished(
            watch,
            kept.run,
            Some((Done::Returned(kept.bytes), kept.value, kept.reads)),
            true,
            lens,
            outbox,
        );
    }

    /// docs/spec/queries/pagination.yaml, Reached
    pub(super) fn bound(
        &self,
        watch: Watch,
        pages: &[Paged],
        set: &mut ReadSet,
        kept: bool,
    ) -> Result<(), StorageError> {
        let Some(view) = self.watched.get(&watch).map(|entry| &entry.view) else {
            return Ok(());
        };
        let mut unread = Vec::new();
        for read in pages.iter().filter(|read| !read.pinned) {
            let Some(((at, descending), end)) = read.window.zip(
                view.ends
                    .get(&read.key)
                    .and_then(|end| Cursor::decode(end))
                    .filter(|end| end.pin.is_none() && end.past.is_empty()),
            ) else {
                continue;
            };
            if end.is_start() {
                unread.push(at);
                continue;
            }
            let Some((table, key)) = set
                .windows
                .get(at)
                .map(|window| window.table.as_str())
                .zip(end.key())
                .filter(|_| kept)
            else {
                continue;
            };
            let key = stood(key, &read.fields, &mut |id| {
                self.image(table, id).map(|row| match row {
                    Some(Value::Object(row)) => Some(row),
                    _ => None,
                })
            })?;
            let Some(window) = set.windows.get_mut(at) else {
                continue;
            };
            let end = Some(ReadEnd {
                key: key.into_iter().map(Scalar::from).collect(),
                after: !descending,
            });
            if descending {
                window.lower = end;
            } else {
                window.upper = end;
            }
        }
        unread.sort_unstable();
        for at in unread.into_iter().rev() {
            if at < set.windows.len() {
                set.windows.remove(at);
            }
        }
        Ok(())
    }

    /// docs/spec/queries/watches.yaml, Paged
    pub(super) fn paged(&mut self, watch: Watch) -> bool {
        let Some(view) = self
            .watched
            .get(&watch)
            .map(|entry| &entry.view)
            .filter(|_| self.online() && self.hosts.scoped.contains(&watch))
        else {
            return true;
        };
        let Some(held) = view
            .described
            .as_ref()
            .and_then(|described| described.held.as_ref())
        else {
            return true;
        };
        if self.hosts.results.contains(held.key()) {
            self.hosts.copied.insert(watch);
            return false;
        }
        view.ends.is_empty()
    }

    /// docs/spec/queries/watches.yaml, Kept
    fn whole(&mut self, watch: Watch) -> bool {
        let store = Arc::clone(&self.store);
        let mut whole = false;
        let Some(entry) = self.watched.get_mut(&watch) else {
            return false;
        };
        let Some(key) = entry
            .view
            .described
            .as_ref()
            .and_then(|described| described.held.as_ref())
            .map(|held| held.key().to_owned())
        else {
            return false;
        };
        let view = &mut entry.view;
        #[expect(
            clippy::unused_result_ok,
            reason = "a store job that fails ends the store, whose next job reports it"
        )]
        store
            .job(&mut |store| {
                whole = retained(store, view, &key).unwrap_or(false)
                    && view.retained.as_ref().is_some_and(|kept| {
                        !kept.entry.withheld
                            && kept
                                .entry
                                .skeleton
                                .get("continueCursor")
                                .and_then(Value::as_str)
                                .is_none_or(keyed)
                    });
            })
            .ok();
        whole
    }

    /// docs/spec/queries/watches.yaml, Pending: whether `watch` waits on a write of this device,
    /// its last answer not a value or its run answering over a refusal.
    pub(super) fn waits(&self, watch: Watch) -> bool {
        self.watched.get(&watch).is_some_and(|entry| {
            !matches!(entry.view.last, Last::Value(_))
                || entry
                    .view
                    .described
                    .as_ref()
                    .and_then(|described| described.held.as_ref())
                    .is_some_and(|held| self.hosts.refusals.contains_key(held.key()))
        })
    }

    /// Whether a run of `watch` that answers `undefined` now is kept.
    pub(super) fn loading(&self, watch: Watch) -> bool {
        self.online()
            && self.hosts.scoped.contains(&watch)
            && self.watched.get(&watch).is_some_and(|entry| {
                entry.view.offline() || matches!(entry.view.last, Last::None | Last::Loading)
            })
    }

    /// Hands the client what moved in the scope: everything, to a client that holds none of it.
    /// A client takes a scope write only behind its rows' pass, and lines its pages up with it
    /// on the pull that follows.
    pub(crate) fn write(&mut self, lens: &Lens<'_>, client: &mut Client) {
        if !self.hosts.scoped.is_empty() {
            self.settled(lens);
        }
        let whole = std::mem::take(&mut self.hosts.fresh);
        if !whole && !self.hosts.scope.moved() {
            return;
        }
        let scope = self.hosts.scope.write(whole);
        #[cfg(feature = "bench")]
        {
            self.hosts.written.0 += scope.release.len() as u64;
            self.hosts.written.1 += scope.leave.len() as u64;
        }
        if whole || !scope.hold.is_empty() || !scope.release.is_empty() || !scope.leave.is_empty() {
            client.scope(scope);
        }
    }

    #[cfg(feature = "bench")]
    pub(crate) const fn written(&self) -> (u64, u64) {
        self.hosts.written
    }

    #[cfg(feature = "bench")]
    pub(crate) const fn owed_bounds(&self) -> u64 {
        self.hosts.bounded
    }

    #[cfg(feature = "bench")]
    pub(crate) const fn closed_ends(&self) -> u64 {
        self.hosts.closed
    }

    #[cfg(feature = "bench")]
    pub(super) fn closing(&mut self, pins: &Pins) {
        let ends = pins.from.len() + pins.bounds.len();
        self.hosts.closed += u64::try_from(ends).unwrap_or(u64::MAX);
    }

    /// Whether the client owes a scope write the watches moved.
    pub(crate) fn unwritten(&self) -> bool {
        self.hosts.scope.moved() || self.hosts.fresh
    }

    /// `settle` as one store job: a subscription that cannot be formed now waits for the event
    /// that maps a row it names.
    fn settled(&mut self, lens: &Lens<'_>) {
        if self.hosts.pending.is_empty() && self.hosts.identity.as_deref() == Some(lens.partition) {
            return;
        }
        let store = Arc::clone(&self.store);
        #[expect(
            clippy::unused_result_ok,
            reason = "a store job that fails ends the store, whose next job reports it"
        )]
        store.job(&mut |_| self.settle(lens)).ok();
    }

    /// Forms the subscription of every scoped watch that has none kept: only the pending ones,
    /// unless the identity partition moved, which moves every subscription.
    fn settle(&mut self, lens: &Lens<'_>) {
        if self.hosts.identity.as_deref() != Some(lens.partition) {
            self.hosts.identity = Some(lens.partition.to_owned());
            let scoped: Vec<Watch> = self.hosts.scoped.iter().copied().collect();
            for watch in scoped {
                self.keep(watch, None);
            }
        }
        for watch in std::mem::take(&mut self.hosts.pending) {
            self.scoping(watch, lens);
        }
    }

    /// Asks every watch its scope again and drops every formed subscription. A watch it scopes
    /// anew runs again, as does one healing.
    fn forget(&mut self) {
        let watches: Vec<Watch> = self.watched.keys().copied().collect();
        for watch in watches {
            let was = self.hosts.scoped.contains(&watch);
            let scoped = self.rescope(watch, false);
            self.keep(watch, None);
            let healing = self
                .watched
                .get(&watch)
                .is_some_and(|entry| entry.view.healing);
            if (scoped && !was) || healing {
                self.again(watch);
            }
        }
    }

    /// The watches that answer into the retained result `key`.
    pub(crate) fn holders(&self, key: &str) -> impl Iterator<Item = Watch> + use<'_> {
        self.hosts.scope.holders(key)
    }

    /// The host moved whether `watch` reads the deployment's copy: whether it reads that copy
    /// from now on where it did not, `None` for a watch it does not run. A watch that does
    /// publishes its next answer, whatever it last published, which was not that copy.
    pub(crate) fn scoped(&mut self, watch: Watch, hosted: bool, left: bool) -> Option<bool> {
        let entry = self.watched.get_mut(&watch)?;
        if entry.view.hosted == hosted {
            return Some(false);
        }
        entry.view.hosted = hosted;
        let was = self.hosts.scoped.contains(&watch);
        let scoped = self.rescope(watch, left);
        if scoped == was {
            return Some(false);
        }
        self.again(watch);
        if scoped && let Some(entry) = self.watched.get_mut(&watch) {
            entry.view.last = Last::Loading;
        }
        Some(scoped)
    }

    /// Whether the store replicates, so a watch asked for the deployment's copy reads it.
    pub(crate) const fn replicating(&self) -> bool {
        self.hosts.replicates
    }

    /// Whether `watch` reads the deployment's copy now, enrolling it accordingly.
    pub(super) fn rescope(&mut self, watch: Watch, left: bool) -> bool {
        let scoped = self.hosts.replicates
            && self
                .watched
                .get(&watch)
                .is_some_and(|entry| entry.view.hosted);
        self.enroll(watch, scoped, left);
        scoped
    }

    fn enroll(&mut self, watch: Watch, scoped: bool, left: bool) {
        if scoped == self.hosts.scoped.contains(&watch) {
            return;
        }
        if scoped {
            // A done answer pinned while no hosted copy existed said only what the device held;
            // kept, it would pin the hosted page at the end of the range and pull the whole table.
            if let Some(entry) = self.watched.get_mut(&watch) {
                let before = entry.view.ends.clone();
                entry
                    .view
                    .ends
                    .retain(|_, end| Cursor::decode(end).is_some_and(|end| !end.is_end()));
                if entry.view.ends.len() != before.len() {
                    self.keep(watch, None);
                    self.ended(watch, &before);
                }
            }
            self.hosts.scoped.insert(watch);
            match self
                .watched
                .get(&watch)
                .and_then(|entry| entry.view.described.as_ref())
            {
                None => {
                    self.hosts.pending.insert(watch);
                }
                Some(described) => {
                    if let Some(held) = &described.held {
                        self.hosts.scope.hold(watch, held);
                    }
                }
            }
            return;
        }
        self.hosts.scoped.remove(&watch);
        self.hosts.pending.remove(&watch);
        if let Some(held) = self
            .watched
            .get(&watch)
            .and_then(|entry| entry.view.described.as_ref())
            .and_then(|described| described.held.as_ref())
        {
            self.hosts.scope.release(watch, held, left);
        }
    }

    /// Replaces the subscription kept for `watch`, keeping the scope and its indexes in step.
    fn keep(&mut self, watch: Watch, described: Option<Described>) {
        let scoped = self.hosts.scoped.contains(&watch);
        let Some(entry) = self.watched.get_mut(&watch) else {
            return;
        };
        let old = std::mem::replace(&mut entry.view.described, described);
        let old = old.as_ref().and_then(|old| old.held.as_ref());
        let new = entry
            .view
            .described
            .as_ref()
            .and_then(|described| described.held.as_ref());
        // A subscription formed again as it was holds as it did: the client hears nothing of it.
        let unmoved = matches!((old, new), (Some(old), Some(new)) if old.same(new));
        if scoped
            && !unmoved
            && let Some(held) = old
        {
            self.hosts.scope.release(watch, held, false);
        }
        let Some(described) = &entry.view.described else {
            if scoped {
                self.hosts.pending.insert(watch);
            }
            return;
        };
        if !scoped {
            return;
        }
        self.hosts.pending.remove(&watch);
        if let (Some(held), false) = (&described.held, unmoved) {
            self.hosts.scope.hold(watch, held);
        }
    }

    /// The hosted subscription `watch` forms in the partition the store stands in, kept when it
    /// could be formed; the result key it answers into, `None` for a function of the device
    /// alone or one not formed yet.
    fn describe(&mut self, watch: Watch, lens: &Lens<'_>) -> Result<Option<String>, StorageError> {
        let Some(entry) = self.watched.get(&watch) else {
            return Ok(None);
        };
        if let Some(described) = &entry.view.described
            && described.whole
            && described.identity == lens.partition
        {
            return Ok(described.held.as_ref().map(|held| held.key().to_owned()));
        }
        let name = registry::canonical(&entry.request.name);
        let Some((registry, function)) = lens
            .registry
            .and_then(|registry| Some((registry, registry.get(name)?)))
        else {
            return Ok(None);
        };
        if function.placement == Placement::Local {
            self.keep(
                watch,
                Some(Described {
                    identity: lens.partition.to_owned(),
                    held: None,
                    whole: true,
                }),
            );
            return Ok(None);
        }
        let mut touched = BTreeSet::new();
        let walk = registry.declared(function)?.walk.as_ref();
        let formed = self.form(watch, walk, &mut touched);
        // A watch's arguments and boundary name the same rows whatever their mappings, so it
        // stays filed under them until it closes; one not formed waits on their mapping.
        self.file(watch, touched);
        let Some(formed) = formed? else {
            return Ok(None);
        };
        let Some(entry) = self.watched.get(&watch) else {
            return Ok(None);
        };
        let mut spanned = formed.args.clone();
        unpaged(&mut spanned);
        let mut keyed = Object::new();
        keyed.insert("functionPath", Value::String(entry.request.name.clone()));
        keyed.insert("args", spanned);
        keyed.insert("start", formed.start);
        keyed.insert("identity", Value::String(lens.partition.to_owned()));
        keyed.insert("schemaHash", Value::String(lens.hashes.0.to_owned()));
        keyed.insert("moduleGraphHash", Value::String(lens.hashes.1.to_owned()));
        let mut key =
            value::Hex::encode(&Domain::VALUE.hash(&Value::Object(keyed.clone()).encode()));
        key.truncate(SPAN);
        keyed.insert("args", formed.args.clone());
        let whole = value::Hex::encode(&Domain::VALUE.hash(&Value::Object(keyed).encode()));
        key.push_str(whole.get(SPAN..).unwrap_or_default());
        let whole =
            (entry.view.ends.is_empty() && entry.view.end.is_none()) || formed.end.is_some();
        let subscription = RemoteSubscription {
            pull_fn: entry.request.name.clone(),
            pull_args: formed.args,
            result_cache_key: key.clone(),
            cursor: formed.cursor,
            end: formed.end,
        };
        self.keep(
            watch,
            Some(Described {
                identity: lens.partition.to_owned(),
                held: Some(Held::new(subscription)),
                whole,
            }),
        );
        Ok(Some(key))
    }

    /// Files `watch` under each of the rows `touched` names that it is not filed under yet.
    fn file(&mut self, watch: Watch, touched: BTreeSet<(String, String)>) {
        let Some(entry) = self.watched.get_mut(&watch) else {
            return;
        };
        for (table, id) in touched {
            if entry.view.filed.contains(&(table.clone(), id.clone())) {
                continue;
            }
            let moving = self.hosts.moving.entry(table.clone()).or_default();
            *moving.watches.entry(watch).or_default() += 1;
            moving.rows.entry(id.clone()).or_default().insert(watch);
            entry.view.filed.insert((table, id));
        }
    }

    /// The hosted subscription's arguments for `watch`: each local id its validator types and
    /// the pagination cursor's boundary row mapped to their hosted ids, and the end its
    /// arguments' `endCursor` or its journal pinned its paginated read at. `None` while an id or
    /// cursor row they name has no hosted twin yet; a pinned end whose row has none is left out
    /// until it does. `touched` gains every row,
    /// by table and local id, whose mapping it read, since only a change to that row moves it.
    fn form(
        &self,
        watch: Watch,
        walk: Option<&storage::walk::Walk>,
        touched: &mut BTreeSet<(String, String)>,
    ) -> Result<Option<Formed>, StorageError> {
        let Some(entry) = self.watched.get(&watch) else {
            return Ok(None);
        };
        let view = &entry.view;
        let mut args = Value::decode(&entry.request.args).unwrap_or(Value::Null);
        if !self.hosted_args(&mut args, walk, touched)? {
            return Ok(None);
        }
        let Ok(cursor) = &view.cursor else {
            return Ok(None);
        };
        let mut ends = view.ends.values();
        let (pinned, others) = (ends.next(), ends.next());
        if others.is_some() {
            return Ok(None);
        }
        // docs/spec/queries/pagination.yaml, Halves
        if let Some(end) = &view.end {
            let apart = cursor
                .as_ref()
                .is_some_and(|cursor| cursor.0.strip_suffix("/cursor") != Some(end.0.as_str()));
            if pinned.is_some() || apart {
                return Ok(None);
            }
        }
        let asked = view.end.as_ref().map(|end| {
            let end = &end.1;
            end.pin
                .as_ref()
                .and_then(|_| self.hosts.pinned(view.half.as_ref().map(|(seam, _)| seam)))
                .and_then(|start| Cursor::decode(start))
                .unwrap_or_else(|| end.clone())
        });
        let end = match self.boundary(
            asked
                .or_else(|| pinned.and_then(|end| Cursor::decode(end)))
                .as_ref(),
            touched,
        )? {
            Boundary::None | Boundary::Unmapped => None,
            Boundary::End => Some(boundary(Value::Null)),
            Boundary::Row(row) => Some(boundary(row)),
            Boundary::Sealed(sealed) => Some(boundary(sealed_boundary(sealed))),
        };
        let Some((path, cursor)) = cursor.as_deref() else {
            return Ok(Some(Formed {
                args,
                start: Value::Null,
                cursor: None,
                end,
            }));
        };
        let anchored = cursor
            .pin
            .as_ref()
            .and_then(|_| self.hosts.pinned(view.seam.as_ref()))
            .and_then(|start| Cursor::decode(start));
        let start = anchored.as_ref().unwrap_or(cursor);
        let row = match self.boundary(Some(start), touched)? {
            Boundary::Row(row) => row,
            // docs/spec/sync/pages.yaml, Stand
            Boundary::Sealed(sealed) => {
                if let Some(slot) = args.pointer_mut(path) {
                    *slot = Value::String(sealed.clone());
                }
                return Ok(Some(Formed {
                    args,
                    start: sealed_boundary(sealed),
                    cursor: None,
                    end,
                }));
            }
            Boundary::None | Boundary::Unmapped | Boundary::End => return Ok(None),
        };
        if let Some(slot) = args.pointer_mut(path) {
            *slot = Value::Null;
        }
        Ok(Some(Formed {
            args,
            start: row.clone(),
            cursor: Some(RemoteCursor {
                path: path.clone(),
                boundary: row,
            }),
            end,
        }))
    }

    /// Swaps each id `args` names for its hosted twin, `false` while one has none yet.
    fn hosted_args(
        &self,
        args: &mut Value,
        walk: Option<&storage::walk::Walk>,
        touched: &mut BTreeSet<(String, String)>,
    ) -> Result<bool, StorageError> {
        let mut pointers = Vec::new();
        if let Some(walk) = walk {
            walk.references(args, "", &mut pointers);
        }
        for pointer in pointers {
            let Some(Value::String(local)) = args.pointer(&pointer) else {
                return Ok(false);
            };
            let Some(id) = value::RowId::decode(local) else {
                continue;
            };
            let Some(table) = id.table() else {
                continue;
            };
            touched.insert((table.to_owned(), local.clone()));
            let Some(hosted) = self.hosted_id(table, id)? else {
                return Ok(false);
            };
            if let Some(slot) = args.pointer_mut(&pointer) {
                *slot = Value::String(hosted);
            }
        }
        Ok(true)
    }

    /// The hosted id of the row this device minted `id` for, its deleted row's included: `None`
    /// until its insert settles. A settled row is filed under its hosted id with `id` kept as its
    /// lineage, so no mapping is keyed by `id` any more.
    fn hosted_id(&self, table: &str, id: value::RowId<'_>) -> Result<Option<String>, StorageError> {
        Ok(self.store.id().resolve(table, id)?.hosted())
    }

    /// Whether a write still pending may give the row this device minted `id` for a hosted twin.
    fn pending(&self, table: &str, id: value::RowId<'_>) -> Result<bool, StorageError> {
        let filing = self.store.id().resolve(table, id)?;
        self.store.id().pending(table, &filing)
    }

    /// The hosted boundary a device cursor stands after: its row and the index values it read
    /// there, mapped to hosted ids, or the end of the range.
    fn boundary(
        &self,
        cursor: Option<&Cursor>,
        touched: &mut BTreeSet<(String, String)>,
    ) -> Result<Boundary, StorageError> {
        let Some(cursor) = cursor else {
            return Ok(Boundary::None);
        };
        if let Some(sealed) = &cursor.sealed {
            return Ok(Boundary::Sealed(sealed.clone()));
        }
        let Some(position) = &cursor.position else {
            return Ok(Boundary::End);
        };
        let Some((_, ColValue::Text(row))) = position.last() else {
            return Err(StorageError::InvalidArgument(
                "pagination cursor has no document boundary".to_owned(),
            ));
        };
        let named = value::RowId::decode(row);
        let convex_id = if let Some((table, id)) = named.and_then(|id| Some((id.table()?, id))) {
            touched.insert((table.to_owned(), row.clone()));
            match self.hosted_id(table, id)? {
                Some(convex_id) => convex_id,
                // docs/spec/queries/pagination.yaml, Refused
                None if !self.pending(table, id)? => row.clone(),
                None => return Ok(Boundary::Unmapped),
            }
        } else if named.is_some() {
            row.clone()
        } else {
            return Err(StorageError::InvalidArgument(
                "Local pagination cursor boundary is not an Embedded document ID.".to_owned(),
            ));
        };
        let mut values = Vec::with_capacity(position.len());
        for (field, col) in position {
            if field == "_creationTime" {
                continue;
            }
            let mut entry = Object::new();
            entry.insert("field", Value::String(field.clone()));
            if field == "_id" {
                entry.insert("value", Value::String(convex_id.clone()));
            } else {
                match col.value() {
                    None => {
                        entry.insert("missing", Value::Boolean(true));
                    }
                    Some(Value::String(text)) => {
                        let named =
                            value::RowId::decode(&text).and_then(|id| Some((id.table()?, id)));
                        let mapped = match named {
                            Some((table, id)) => {
                                touched.insert((table.to_owned(), text.clone()));
                                self.hosted_id(table, id)?
                            }
                            None => None,
                        };
                        let mapped = mapped.unwrap_or(text);
                        entry.insert("value", Value::String(mapped));
                    }
                    Some(value) => {
                        entry.insert("value", value);
                    }
                }
            }
            values.push(Value::Object(entry));
        }
        let mut row = Object::new();
        row.insert("rowId", Value::String(convex_id));
        row.insert("values", Value::Array(values));
        Ok(Boundary::Row(Value::Object(row)))
    }

    /// The run `run` of `watch` ended with `outcome` (`None`: the identity it reads as is not
    /// admitted): what it answers, from its value and the deployment's copy of what it read,
    /// leaves through the outbox behind the commits it must not overtake.
    pub(super) fn evaluated(
        &mut self,
        watch: Watch,
        outcome: Option<(Done, Option<Value>, &Reads)>,
        lens: &Lens<'_>,
    ) -> Shown {
        let Some((done, value, reads)) = outcome else {
            return Shown::Loading;
        };
        let scoped = self.rescope(watch, false);
        // Replication ended with a failure no restart outlives: that is the copy a watch that
        // reads one answers, as Convex's client answers a query the deployment failed.
        if let Some(failure) = self.hosts.terminal.as_ref().filter(|_| scoped) {
            let shown = Shown::Error(binding::CoreAnswer::Failed {
                failure: failure.clone(),
            });
            return shown;
        }

        match done {
            Done::Returned(bytes) => {
                let store = Arc::clone(&self.store);
                let mut outcome = Err(StorageError::Ended);
                let job = store.job(&mut |_| {
                    outcome = self.hosted(watch, (&bytes, value.as_ref()), reads, scoped, lens);
                    self.prune(watch);
                });
                match job.and(outcome) {
                    Ok(Ok(served)) => self.shown(watch, bytes, reads, served),
                    Ok(Err(refused)) => self.failed(watch, reads, refused, true),
                    Err(error) => self.failed(watch, reads, failed(error), true),
                }
            }
            done => {
                let store = Arc::clone(&self.store);
                let mut outcome = Err(StorageError::Ended);
                let job = store.job(&mut |_| {
                    outcome = self.landed(watch, reads, scoped, lens);
                });
                match job.and(outcome) {
                    Ok(Ok(Landed::Copy(value))) => self.shown(
                        watch,
                        Vec::new(),
                        reads,
                        Served {
                            cache: Some(value),
                            complete: true,
                            local: false,
                            pins: true,
                        },
                    ),
                    Ok(Ok(Landed::Run(landed))) => {
                        self.failed(watch, reads, answer_of(done), landed)
                    }
                    Ok(Err(refused)) => self.failed(watch, reads, refused, true),
                    Err(error) => self.failed(watch, reads, failed(error), true),
                }
            }
        }
    }

    /// What a run that returned `bytes` answers once the subscription it reads is current: the
    /// deployment's refusal of it, or the answer served from the run and the retained result.
    fn hosted(
        &mut self,
        watch: Watch,
        (bytes, value): (&[u8], Option<&Value>),
        reads: &Reads,
        scoped: bool,
        lens: &Lens<'_>,
    ) -> Result<Result<Served, binding::CoreAnswer>, StorageError> {
        if reads.unreturned && !self.online() {
            let name = self
                .watched
                .get(&watch)
                .map(|entry| entry.request.name.clone());
            return Err(StorageError::Pending(name.unwrap_or_default()));
        }
        if scoped {
            let key = self.scoping(watch, lens);
            let (own, archived) = if reads.waiting {
                (false, false)
            } else {
                self.own(watch, reads, (key.as_deref(), lens))?
            };
            let mut withheld = false;
            if let Some(key) = key.as_deref().filter(|_| !reads.waiting) {
                withheld = self.unreturned(watch, (key, lens), own)?;
            }
            if (own || archived && !withheld) && !reads.unpinned() {
                return Ok(Ok(Served {
                    cache: None,
                    complete: true,
                    local: true,
                    pins: true,
                }));
            }
            if let Some(refused) = self.refusal(watch) {
                return Ok(Err(refused));
            }
        }
        self.serve(watch, (bytes, value), reads, scoped, lens)
            .map(Ok)
    }

    /// Whether the device's own commit answers the run (docs/spec/queries/watches.yaml, Overlay,
    /// `OwnWrites`, Refused), and whether it read an archived row
    /// (docs/spec/mutations/revisions.yaml, Listed). Each row is asked of the store once, then
    /// again only once a write of this device reaches it, or while it is an edit.
    fn own(
        &mut self,
        watch: Watch,
        reads: &Reads,
        (key, lens): (Option<&str>, &Lens<'_>),
    ) -> Result<(bool, bool), StorageError> {
        let store = Arc::clone(&self.store);
        let online = self.online();
        let spans = (!online).then_some(self.hosts.turns);
        let current = key.filter(|key| !online || self.hosts.scope.landed(key));
        let refused = key
            .filter(|_| online)
            .and_then(|key| self.hosts.refusals.get(key))
            .map(|refusal| refusal.at);
        let Some(entry) = self.watched.get_mut(&watch) else {
            return Ok((false, false));
        };
        let view = &mut entry.view;
        let Inbox { moved, withheld } = std::mem::take(&mut view.inbox);
        let moved: Vec<_> = moved.into_iter().collect();
        let withheld: Vec<_> = withheld.into_iter().collect();
        view.edits.refresh(lens.partition, &moved);
        if let Some(Kept {
            entry,
            reading: Some(reading),
            ..
        }) = view.retained.as_mut()
        {
            reading.touch(entry, &store, (&moved, &withheld))?;
        }
        let (held, archived) = view.edits.read(&store, &reads.set.docs)?;
        let mut own = match held {
            Hold::Edit => true,
            Hold::Applied(commit) => match (refused, current) {
                (Some(at), _) => at.is_some_and(|at| at < commit),
                (None, Some(key)) => kept(&store, view, key, spans)?,
                (None, None) => false,
            },
            Hold::Archived | Hold::Free => false,
        };
        let ranging: Vec<String> = match refused {
            Some(Some(at)) => {
                let tables = ranged(&reads.set);
                if !own && store.remote().settled().written(&tables, at)? {
                    own = true;
                }
                tables.into_iter().map(str::to_owned).collect()
            }
            _ => Vec::new(),
        };
        unrange(&mut self.ranged, watch, &view.ranging);
        for table in &ranging {
            self.ranged.entry(table.clone()).or_default().insert(watch);
        }
        view.ranging = ranging;
        Ok((own, archived))
    }

    fn prune(&mut self, watch: Watch) {
        if let Some(entry) = self.watched.get_mut(&watch) {
            entry.view.edits.forget();
        }
    }

    /// docs/spec/queries/watches.yaml, Unreturned
    fn unreturned(
        &mut self,
        watch: Watch,
        (key, lens): (&str, &Lens<'_>),
        own: bool,
    ) -> Result<bool, StorageError> {
        let store = Arc::clone(&self.store);
        let online = self.online();
        let spans = (!online).then_some(self.hosts.turns);
        if !self.current(key) {
            return Ok(false);
        }
        let Some(entry) = self.watched.get_mut(&watch) else {
            return Ok(false);
        };
        let view = &mut entry.view;
        if !kept(&store, view, key, spans)? {
            return Ok(false);
        }
        let Some(kept) = view.retained.as_mut().filter(|kept| kept.entry.withheld) else {
            return Ok(false);
        };
        let awake = |page: &str| lens.client.is_some_and(|client| client.awake(page));
        let live: Option<&dyn Fn(&str) -> bool> = online.then_some(&awake);
        kept.withheld = store.result().withheld(&kept.entry.key, live)?;
        if !kept.withheld {
            return Ok(false);
        }
        view.cover = Cover::Uncovered;
        let reading = match &mut kept.reading {
            Some(reading) => reading,
            None => kept.reading.insert(Reading::new(&kept.entry, &store)?),
        };
        if own || reading.moved(&store)? {
            return Err(StorageError::Pending(entry.request.name.clone()));
        }
        Ok(true)
    }

    /// `describe`, reporting a failure once per distinct message and holding the watch's
    /// subscription unformed until the next write.
    fn scoping(&mut self, watch: Watch, lens: &Lens<'_>) -> Option<String> {
        let described = self.describe(watch, lens);
        let entry = self.watched.get_mut(&watch)?;
        match described {
            Ok(key) => {
                entry.view.faulted = None;
                key
            }
            Err(error) => {
                let message = binding::Failure::from(error).message;
                if entry.view.faulted.as_ref() != Some(&message) {
                    self.hosts.faults.push(("remote.scope", message.clone()));
                    entry.view.faulted = Some(message);
                }
                None
            }
        }
    }

    /// Hands the host the spans of what the core's own work failed in.
    pub(crate) fn report(&mut self, outbox: &mut Outbox) {
        for (span, error) in std::mem::take(&mut self.hosts.faults) {
            outbox.effect(&binding::CoreEffect::Trace {
                span: span.to_owned(),
                error,
            });
        }
    }

    /// What a run that returned answers: while the deployment is reachable, a watch with a
    /// hosted subscription answers only once the deployment's copy of what it reads has landed,
    /// loading until then, so no app renders or saves against an answer the store holds only
    /// part of; so does any watch whose run met a file whose bytes are pending, even one that
    /// caught the refusal (docs/spec/files/reads.yaml, Pending), and any whose own run, with no
    /// copy of the deployment's to show, caught the refusal of a field the device does not hold
    /// (docs/spec/fields/disclosure.yaml, Manifest) or met a withheld row
    /// (docs/spec/queries/watches.yaml, Named); offline it answers from the store.
    fn shown(&mut self, watch: Watch, bytes: Vec<u8>, reads: &Reads, served: Served) -> Shown {
        let online = self.online();
        // Whether the run was served under a subscription, read before a page end it pins lets
        // that go to be formed again at the end: a first page is held all the same
        // (docs/spec/queries/watches.yaml, Online).
        let held = self
            .watched
            .get(&watch)
            .and_then(|entry| entry.view.described.as_ref())
            .is_some_and(|described| described.held.is_some());
        self.pin(watch, reads, &served);
        let Some(entry) = self.watched.get_mut(&watch) else {
            return Shown::Loading;
        };
        entry.view.healing = false;
        entry.view.cover = match (served.local, entry.view.cover) {
            (true, _) => Cover::Answering,
            (false, Cover::Uncovered) => Cover::Uncovered,
            (false, _) => Cover::Covered,
        };
        if online
            && (reads.waiting
                || (!served.complete && held)
                || ((reads.unreached || reads.unreturned) && served.cache.is_none()))
        {
            return Shown::Loading;
        }
        match served.cache {
            Some(value) => Shown::Value(value.encode()),
            None => Shown::Value(bytes),
        }
    }

    /// What a run that failed answers: while the deployment is reachable, a watch whose
    /// deployment's copy has not `landed` loads, as one that returned does, since the store it
    /// threw against holds only part of what it reads; so does one that read a field the device
    /// holds only as a manifest, which this watch's own page loads. Offline the watch answers why.
    fn failed(
        &mut self,
        watch: Watch,
        reads: &Reads,
        answer: binding::CoreAnswer,
        landed: bool,
    ) -> Shown {
        let online = self.online();
        let Some(entry) = self.watched.get_mut(&watch) else {
            return Shown::Loading;
        };
        if entry.view.cover == Cover::Answering {
            entry.view.cover = Cover::Covered;
        }
        entry.view.healing = untouched(reads);
        if online && (!landed || (pending(&answer) && !reads.opened)) {
            return Shown::Loading;
        }
        Shown::Error(answer)
    }

    /// What a run that threw answers by (docs/spec/queries/watches.yaml, Throws): online, the
    /// deployment's copy of what `watch` reads, read back once it landed; else whether its error
    /// answers, or the deployment's refusal. A watch of the device alone, one whose subscription
    /// is not formed, one whose pinned run read the device's own write, one whose run read a
    /// file whose bytes are pending and one whose run read a sealed file's URL
    /// (docs/spec/fields/sealed.yaml, Served) have no copy to wait for.
    fn landed(
        &mut self,
        watch: Watch,
        reads: &Reads,
        scoped: bool,
        lens: &Lens<'_>,
    ) -> Result<Result<Landed, binding::CoreAnswer>, StorageError> {
        if !scoped || reads.opened {
            return Ok(Ok(Landed::Run(true)));
        }
        let Some(key) = self.scoping(watch, lens) else {
            return Ok(Ok(Landed::Run(true)));
        };
        let (own, _) = self.own(watch, reads, (Some(&key), lens))?;
        let withheld = self.unreturned(watch, (&key, lens), own)?;
        if own && !reads.unpinned() {
            return Ok(Ok(Landed::Run(true)));
        }
        if let Some(refused) = self.refusal(watch) {
            return Ok(Err(refused));
        }
        let current = self.current(&key);
        let Some(entry) = self.watched.get_mut(&watch) else {
            return Ok(Ok(Landed::Run(true)));
        };
        if !current || !retained(&self.store, &mut entry.view, &key)? {
            return Ok(Ok(Landed::Run(false)));
        }
        if (!self.online() && !withheld) || reads.waiting {
            return Ok(Ok(Landed::Run(true)));
        }
        let Some(mut kept) = self
            .watched
            .get_mut(&watch)
            .and_then(|entry| entry.view.retained.take())
        else {
            return Ok(Ok(Landed::Run(false)));
        };
        let copy = self.copy(watch, reads, &mut kept, None, lens);
        if let Some(entry) = self.watched.get_mut(&watch) {
            entry.view.retained = Some(kept);
        }
        Ok(Ok(copy?.map_or(Landed::Run(false), Landed::Copy)))
    }

    /// Whether the retained result `key` may answer as the deployment's copy: offline the store
    /// is the device's whole truth, and online only a result whose page the client landed since
    /// it held it is the copy the deployment answers now (docs/spec/queries/watches.yaml, Call).
    fn current(&self, key: &str) -> bool {
        !self.online() || self.hosts.scope.landed(key)
    }

    /// The deployment's refusal of the subscription `watch` holds, if it refused it.
    fn refusal(&self, watch: Watch) -> Option<binding::CoreAnswer> {
        let entry = self.watched.get(&watch)?;
        let held = entry.view.described.as_ref()?.held.as_ref()?;
        let refusal = self.hosts.refusals.get(held.key())?;
        Some(refused(&entry.request.name, refusal))
    }

    /// What a run that returned `bytes` answers before the deployment's reachability decides it.
    fn serve(
        &mut self,
        watch: Watch,
        (bytes, value): (&[u8], Option<&Value>),
        reads: &Reads,
        scoped: bool,
        lens: &Lens<'_>,
    ) -> Result<Served, StorageError> {
        // A hosted file the run read has not landed (docs/spec/files/reads.yaml, Pending): online
        // the watch waits for its bytes, as for a page.
        if reads.waiting {
            return Ok(Served::run(false));
        }
        if !scoped {
            return Ok(Served::run(true));
        }
        let covered = self
            .watched
            .get(&watch)
            .is_some_and(|entry| entry.view.cover != Cover::Uncovered);
        if covered && !reads.foreign && !reads.unreached && reads.misses.is_empty() {
            return Ok(Served {
                cache: None,
                complete: true,
                local: true,
                pins: true,
            });
        }
        let key = self.scoping(watch, lens);
        let spans = (!self.online()).then_some(self.hosts.turns);
        let current = key.as_deref().is_some_and(|key| self.current(key));
        let Some(entry) = self.watched.get_mut(&watch) else {
            return Ok(Served::run(true));
        };
        let Some(key) = key else {
            return Ok(Served::run(entry.view.described.is_some()));
        };
        let kept = kept(&self.store, &mut entry.view, &key, spans)?;
        if !current || !kept {
            return Ok(Served {
                pins: kept || spans.is_some(),
                ..Served::run(false)
            });
        }
        // docs/spec/fields/sealed.yaml, Served: the deployment's copy names its URL of the
        // envelope, so once that copy landed the run's, naming the opened bytes, answers.
        if reads.opened {
            return Ok(Served {
                cache: None,
                complete: true,
                local: true,
                pins: true,
            });
        }
        let Some(mut kept) = entry.view.retained.take() else {
            return Ok(Served::run(false));
        };
        let mut edits = std::mem::take(&mut entry.view.edits);
        let served = self.answer(watch, (bytes, value), reads, (&mut kept, &mut edits), lens);
        if let Some(entry) = self.watched.get_mut(&watch) {
            entry.view.retained = Some(kept);
            entry.view.edits = edits;
        }
        served
    }

    /// The retained result `kept` read back over the run that returned `bytes`, which the run
    /// decoded to `value` when it did: the value is decoded once a run, and the store asked only of
    /// the rows a write since reached (`edits`, refreshed by [`Self::own`]).
    fn answer(
        &mut self,
        watch: Watch,
        (bytes, value): (&[u8], Option<&Value>),
        reads: &Reads,
        (kept, edits): (&mut Kept, &mut Edits),
        lens: &Lens<'_>,
    ) -> Result<Served, StorageError> {
        let decoded;
        let value = if let Some(value) = value {
            value
        } else {
            decoded = Value::decode(bytes).map_err(|_| {
                StorageError::Invariant("a query returned bytes that are not a value".to_owned())
            })?;
            &decoded
        };
        let store = Arc::clone(&self.store);
        let reading = match &mut kept.reading {
            Some(reading) => reading,
            None => kept.reading.insert(Reading::new(&kept.entry, &store)?),
        };
        let standing = reading.stands(&store, edits, (reads.foreign, &reads.misses), value)?;
        let withheld = kept.withheld;
        // docs/spec/queries/pagination.yaml, Short
        let open = kept.entry.skeleton.get("isDone") == Some(&Value::Boolean(false));
        let short = !standing.own
            && reads.pages.iter().any(|read| !read.pinned && read.is_done)
            && open
            && (standing.covered
                || value
                    .get("page")
                    .and_then(Value::as_array)
                    .is_some_and(<[Value]>::is_empty));
        let Some(entry) = self.watched.get_mut(&watch) else {
            return Ok(Served::run(true));
        };
        entry.view.cover = if standing.covered && !short && !withheld {
            Cover::Covered
        } else {
            Cover::Uncovered
        };
        // docs/spec/queries/pagination.yaml, Complete
        let ends = !standing.own && open && reads.pages.iter().any(|read| !read.pinned);
        if !standing.retained && !short && !ends && !reads.unreached && !withheld {
            return Ok(Served::run(true));
        }
        Ok(match self.copy(watch, reads, kept, Some(value), lens)? {
            None if withheld && !self.online() => {
                return Err(StorageError::Pending(kept.entry.key.clone()));
            }
            None => Served::run(false),
            Some(value) => Served {
                cache: Some(value),
                complete: true,
                local: false,
                pins: true,
            },
        })
    }

    /// The retained result `kept` read back as the value `watch` answers, its cursor at the
    /// device's end; `None` while the store cannot read it whole yet.
    fn copy(
        &mut self,
        watch: Watch,
        reads: &Reads,
        kept: &mut Kept,
        run: Option<&Value>,
        lens: &Lens<'_>,
    ) -> Result<Option<Value>, StorageError> {
        let store = Arc::clone(&self.store);
        let reading = match &mut kept.reading {
            Some(reading) => reading,
            None => kept.reading.insert(Reading::new(&kept.entry, &store)?),
        };
        let result = &kept.entry;
        let past = past(result);
        let mut retained = Retained::new(result, &store, reading);
        let Some(entry) = self.watched.get_mut(&watch) else {
            return Ok(None);
        };
        let returns = match lens.registry.and_then(|registry| {
            Some((
                registry,
                registry.get(registry::canonical(&entry.request.name))?,
            ))
        }) {
            Some((registry, function)) => registry.declared(function)?.returns_walk.as_ref(),
            None => None,
        };
        let reconstructed = retained.reconstruct(returns, run);
        entry.view.unnamed = retained.unnamed;
        match reconstructed {
            // A field the result names is held at another seq: the copy is read once it reaches it.
            Ok(None) => Ok(None),
            Ok(Some(value)) => {
                entry.view.unresolved = None;
                entry.view.copied = retained.copied;
                Ok(self.end(watch, reads, value, kept.turn.is_some(), past))
            }
            // The deployment's copy cannot be read back over what the store holds: the device's
            // own run is no stand-in for it, so a connected watch loads until a copy it can read
            // lands.
            Err(error) => {
                entry.view.cover = Cover::Uncovered;
                let seen = (result.key.clone(), result.skeleton_hash);
                if !matches!(error, StorageError::Pending(_))
                    && entry.view.unresolved.as_deref() != Some(&seen)
                {
                    entry.view.unresolved = Some(Box::new(seen));
                    self.hosts
                        .faults
                        .push(("cache.serve", binding::Failure::from(error).message));
                }
                Ok(None)
            }
        }
    }

    /// A served page with the device's cursor at its end, never the deployment's
    /// (docs/spec/queries/pagination.yaml, Unnamed): the `endCursor` its arguments asked, once its
    /// subscription was formed with that end; its provisional end once it is done (the end it
    /// pinned, once it has); or else the device's cursor at the position the deployment's cursor
    /// names, which holds even once the rows of the page were deleted. A value that paginated
    /// nothing is served as it is; one that paginated and answers no page is not served.
    fn end(
        &self,
        watch: Watch,
        reads: &Reads,
        value: Value,
        taken: bool,
        past: Vec<String>,
    ) -> Option<Value> {
        let [read] = reads.pages.as_slice() else {
            return reads.pages.is_empty().then_some(value);
        };
        let Value::Object(mut fields) = value else {
            return None;
        };
        if !matches!(fields.get("continueCursor"), Some(Value::String(_))) {
            return None;
        }
        // A copy whose end row was deleted or moved is still its page
        // (docs/spec/queries/pagination.yaml, Position). An end re-anchored at another page's pin
        // formed the subscription at that pin instead.
        let asked = self.watched.get(&watch).and_then(|entry| {
            let end = &entry.view.end.as_ref()?.1;
            let whole = entry.view.described.as_ref()?.whole;
            let anchored = end.pin.is_some()
                && self
                    .hosts
                    .pinned(entry.view.half.as_ref().map(|(seam, _)| seam))
                    .is_some();
            (whole
                && !anchored
                && read.pinned
                && Cursor::decode(&read.continue_cursor).as_ref() == Some(end))
            .then_some(end)
        });
        // docs/spec/queries/pagination.yaml, Cursors
        if let Some(Value::String(split)) = fields.get("splitCursor") {
            let inside = asked.is_none_or(|end| ends_at(&fields, read, end));
            let split = ended_at(split, read, None).filter(|_| inside);
            if split.is_none()
                && fields.get("pageStatus").and_then(Value::as_str) == Some("SplitRequired")
            {
                return None;
            }
            let split = split.map_or(Value::Null, |at| Value::String(at.encode()));
            fields.insert("splitCursor", split);
        }
        if let Some(end) = asked {
            fields.insert("isDone", Value::Boolean(end.is_end()));
            fields.insert(
                "continueCursor",
                Value::String(read.continue_cursor.clone()),
            );
            return Some(Value::Object(fields));
        }
        if fields.get("isDone") != Some(&Value::Boolean(false)) {
            let continued = if !read.pinned {
                cursor::Answer::provisional(&read.scope, &read.key)
            } else if Cursor::decode(&read.continue_cursor).is_some_and(|end| end.is_end()) {
                read.continue_cursor.clone()
            } else {
                return None;
            };
            fields.insert("continueCursor", Value::String(continued));
            return Some(Value::Object(fields));
        }
        // docs/spec/queries/pagination.yaml, Taken
        let run = if taken {
            last(&fields, read)
        } else {
            ran(read)
        };
        let mut at = fields
            .get("continueCursor")
            .and_then(Value::as_str)
            .and_then(|ended| ended_at(ended, read, run))?;
        if !read.pinned {
            at.past = past;
            fields.insert("continueCursor", Value::String(at.encode()));
            return Some(Value::Object(fields));
        }
        let pinned = Cursor::decode(&read.continue_cursor)?;
        if !same(&at, &pinned, "_creationTime") {
            return None;
        }
        fields.insert(
            "continueCursor",
            Value::String(read.continue_cursor.clone()),
        );
        Some(Value::Object(fields))
    }

    /// Keeps the ends of the paginated reads the answered run made, as Convex's journal holds
    /// only the latest run's, and pins each unpinned one at the end it answered: a page not done
    /// at its cursor, and a done page at the end of the range once the answer is complete, as
    /// Convex pins one. A done answer given before the deployment's copy of the page reached the
    /// device only says what the device holds so far, so it pins nothing. A moved pin forms the
    /// watch's hosted subscription again, so the deployment's page ends where the device's does.
    fn pin(&mut self, watch: Watch, reads: &Reads, served: &Served) {
        // docs/spec/queries/pagination.yaml, Reloaded
        let emptied = served.cache.as_ref().is_some_and(|value| {
            value.get("isDone") == Some(&Value::Boolean(false))
                && value
                    .get("page")
                    .and_then(Value::as_array)
                    .is_some_and(<[Value]>::is_empty)
        });
        let unpinned: BTreeSet<&String> = match self.watched.get(&watch) {
            Some(entry) if emptied => reads
                .pages
                .iter()
                .filter(|read| read.pinned)
                .filter(|read| {
                    entry
                        .view
                        .ends
                        .get(&read.key)
                        .is_some_and(|end| !self.followed_at(watch, &read.key, end))
                })
                .map(|read| &read.key)
                .collect(),
            _ => BTreeSet::new(),
        };
        let Some(entry) = self.watched.get_mut(&watch) else {
            return;
        };
        let answered = served.cache.as_ref().and_then(|value| {
            let continued = value.get("continueCursor").and_then(Value::as_str)?;
            Some((
                value.get("isDone") != Some(&Value::Boolean(false)),
                continued.to_owned(),
            ))
        });
        let mut ends = BTreeMap::new();
        for read in &reads.pages {
            if unpinned.contains(&read.key) {
                continue;
            }
            if let Some(pinned) = entry.view.ends.get(&read.key) {
                ends.insert(read.key.clone(), pinned.clone());
                continue;
            }
            if read.pinned {
                continue;
            }
            let (done, continued) = answered
                .clone()
                .unwrap_or_else(|| (read.is_done, read.continue_cursor.clone()));
            if served.complete || (!done && served.pins) {
                ends.insert(read.key.clone(), continued);
            }
        }
        if ends == entry.view.ends {
            return;
        }
        let before = std::mem::replace(&mut entry.view.ends, ends);
        if entry.view.described.is_some() {
            self.keep(watch, None);
        }
        self.ended(watch, &before);
    }

    /// Whether a page other than `watch`'s starts at the end `end`.
    fn followed_at(&self, watch: Watch, read: &str, end: &str) -> bool {
        let Some(view) = self.watched.get(&watch).map(|entry| &entry.view) else {
            return false;
        };
        let [at, _] = following(read, end, &view.id);
        self.hosts
            .seams
            .get(&at)
            .is_some_and(|seam| seam.after.iter().any(|other| *other != watch))
    }

    pub(super) fn pins(&self, watch: Watch) -> Option<Pins> {
        let view = &self.watched.get(&watch)?.view;
        let mut pins = Pins {
            ends: view.ends.clone(),
            starts: BTreeMap::new(),
            from: Vec::new(),
            bounds: Vec::new(),
        };
        let cursor = view.cursor.as_ref().ok().and_then(Option::as_deref);
        let start = view.chained().zip(self.hosts.pinned(view.seam.as_ref()));
        if let Some((pin, start)) = start {
            pins.starts.insert(pin.to_owned(), start.clone());
        }
        if let Some(((_, cursor), seam)) = cursor.zip(view.seam.as_ref())
            && (!cursor.past.is_empty() || start.is_some())
        {
            self.closed(seam, &mut pins.from);
            if let Some((_, start)) = start {
                self.closed(&self::seam(&cursor.scope, start, &view.id), &mut pins.from);
            }
        }
        for (read, end) in view.ends.iter().filter(|(_, end)| withheld(end)) {
            for seam in following(read, end, &view.id) {
                self.closed(&seam, &mut pins.bounds);
            }
        }
        if let Some((seam, _)) = view.half.as_ref().filter(|(_, end)| withheld(end)) {
            self.closed(seam, &mut pins.bounds);
        }
        Some(pins)
    }

    fn closed(&self, seam: &str, out: &mut Vec<String>) {
        let Some(seam) = self.hosts.seams.get(seam) else {
            return;
        };
        for watch in &seam.after {
            if let Some(view) = self.watched.get(watch).map(|entry| &entry.view) {
                out.extend(view.half.iter().map(|(_, end)| end.clone()));
                out.extend(view.ends.values().cloned());
            }
        }
    }

    fn ended(&mut self, watch: Watch, before: &BTreeMap<String, String>) {
        let Some(view) = self.watched.get(&watch).map(|entry| &entry.view) else {
            return;
        };
        let (ends, id, start) = (view.ends.clone(), view.id.clone(), view.seam.clone());
        let half = view.half.as_ref().map(|(seam, _)| seam.clone());
        let mut moved = false;
        let added = ends.keys().filter(|read| !before.contains_key(*read));
        for read in before.keys().chain(added) {
            let (old, new) = (before.get(read), ends.get(read));
            if old == new {
                continue;
            }
            moved = true;
            let gone = old.into_iter().flat_map(|old| following(read, old, &id));
            for seam in gone.filter(|seam| half.as_ref() != Some(seam)) {
                self.depart(watch, &seam);
            }
            if let Some(end) = new {
                for seam in following(read, end, &id) {
                    let seam = self.hosts.seams.entry(seam).or_default();
                    seam.before.insert(watch, withheld(end));
                }
            }
            let chained = provisional(read, &id);
            let pinned = new.cloned().or_else(|| self.holding(&chained, read));
            self.repin(&chained, pinned);
        }
        if let Some(start) = start.filter(|_| moved) {
            self.bounded(&start, watch);
        }
    }

    fn holding(&self, seam: &str, read: &str) -> Option<String> {
        self.hosts
            .seams
            .get(seam)?
            .before
            .keys()
            .find_map(|held| self.watched.get(held)?.view.ends.get(read).cloned())
    }

    /// docs/spec/queries/pagination.yaml, Repin
    fn repin(&mut self, seam: &str, pinned: Option<String>) {
        let Some(held) = self.hosts.seams.get_mut(seam) else {
            return;
        };
        if held.pinned == pinned {
            return;
        }
        held.pinned = pinned;
        let chained: Vec<Watch> = held.after.iter().copied().collect();
        for chained in chained {
            self.keep(chained, None);
            self.again(chained);
        }
    }

    fn depart(&mut self, watch: Watch, seam: &str) {
        if let Some(held) = self.hosts.seams.get_mut(seam) {
            held.before.remove(&watch);
            if held.before.is_empty() && held.after.is_empty() {
                self.hosts.seams.remove(seam);
            }
        }
    }

    /// docs/spec/sync/pages.yaml, Stand
    fn bounded(&mut self, seam: &str, moved: Watch) {
        let Some(held) = self.hosts.seams.get(seam) else {
            return;
        };
        let mut behind: Vec<Watch> = held
            .before
            .iter()
            .filter(|(_, withheld)| **withheld)
            .map(|(watch, _)| *watch)
            .collect();
        let mut starts = vec![held];
        for watch in held.before.keys() {
            let Some(view) = self.watched.get(watch).map(|entry| &entry.view) else {
                continue;
            };
            for (read, end) in &view.ends {
                let [at, chained] = following(read, end, &view.id);
                if at != seam {
                    continue;
                }
                starts.extend(
                    self.hosts
                        .seams
                        .get(&chained)
                        .filter(|chained| chained.pinned.as_ref() == Some(end)),
                );
            }
        }
        behind.extend(
            starts
                .iter()
                .flat_map(|start| &start.after)
                .filter(|after| **after != moved && self.stands(**after)),
        );
        for behind in behind {
            #[cfg(feature = "bench")]
            {
                self.hosts.bounded += 1;
            }
            #[cfg(feature = "bench")]
            self.because(behind, super::Queued::Bounded);
            self.again(behind);
        }
    }

    fn stands(&self, watch: Watch) -> bool {
        let Some(view) = self.watched.get(&watch).map(|entry| &entry.view) else {
            return false;
        };
        match view.chained() {
            Some(_) => self
                .hosts
                .pinned(view.seam.as_ref())
                .is_some_and(|start| withheld(start)),
            None => view
                .cursor
                .as_ref()
                .ok()
                .and_then(Option::as_deref)
                .is_some_and(|(_, cursor)| !cursor.past.is_empty()),
        }
    }

    pub(super) fn trail(&mut self, watch: Watch) {
        let Some(view) = self.watched.get(&watch).map(|entry| &entry.view) else {
            return;
        };
        let (start, half) = (view.seam.clone(), view.half.clone());
        if let Some((seam, end)) = &half {
            let seam = self.hosts.seams.entry(seam.clone()).or_default();
            seam.before.insert(watch, withheld(end));
        }
        if let Some(seam) = start {
            self.hosts
                .seams
                .entry(seam.clone())
                .or_default()
                .after
                .insert(watch);
            if half.is_some() {
                self.bounded(&seam, watch);
            }
        }
    }

    /// Takes `watch` out of the hosted scope as it closes.
    pub(super) fn retire(&mut self, watch: Watch, left: bool) {
        let Some(entry) = self.watched.get(&watch) else {
            return;
        };
        let (ends, id) = (entry.view.ends.clone(), entry.view.id.clone());
        let (start, half) = (entry.view.seam.clone(), entry.view.half.clone());
        let key = entry
            .view
            .described
            .as_ref()
            .and_then(|described| described.held.as_ref())
            .map(|held| held.key().to_owned());
        let filed: Vec<(String, String)> = entry.view.filed.iter().cloned().collect();
        for (read, end) in &ends {
            for seam in following(read, end, &id) {
                self.depart(watch, &seam);
            }
            let chained = provisional(read, &id);
            if let Some(end) = self.holding(&chained, read) {
                self.repin(&chained, Some(end));
            }
        }
        if let Some((seam, _)) = &half {
            self.depart(watch, seam);
        }
        if let Some(seam) = start {
            if let Some(held) = self.hosts.seams.get_mut(&seam) {
                held.after.remove(&watch);
            }
            if half.is_some() || !ends.is_empty() {
                self.bounded(&seam, watch);
            }
            self.depart(watch, &seam);
        }
        self.enroll(watch, false, left);
        for (table, id) in filed {
            let Some(moving) = self.hosts.moving.get_mut(&table) else {
                continue;
            };
            if let Some(watches) = moving.rows.get_mut(&id) {
                watches.remove(&watch);
                if watches.is_empty() {
                    moving.rows.remove(&id);
                }
            }
            if let Some(count) = moving.watches.get_mut(&watch) {
                *count -= 1;
                if *count == 0 {
                    moving.watches.remove(&watch);
                }
            }
            if moving.rows.is_empty() {
                self.hosts.moving.remove(&table);
            }
        }
        // The retained result stays (docs/spec/sync/pages.yaml, Closing).
        if let Some(key) = key
            && self.hosts.scope.holders(&key).next().is_none()
        {
            self.hosts.refusals.remove(&key);
        }
    }

    /// docs/spec/queries/watches.yaml, Holds
    pub(super) fn holds(&self, watch: Watch, shown: &Shown) -> bool {
        matches!(shown, Shown::Loading)
            && self.online()
            && self
                .watched
                .get(&watch)
                .filter(|entry| {
                    entry
                        .view
                        .described
                        .as_ref()
                        .is_some_and(|described| described.held.is_some())
                })
                .is_some_and(|entry| match entry.view.last {
                    Last::Value(_) => true,
                    Last::Error(_) => entry.view.connected,
                    Last::None | Last::Loading => false,
                })
    }

    /// A clear emptied the partition every answer was read from: no watch keeps what it showed of
    /// it, so each runs again from loading (docs/spec/sync/auth/partitions.yaml, Clear).
    pub(crate) fn cleared(&mut self, outbox: &mut Outbox) -> u64 {
        for entry in self.watched.values_mut() {
            entry.view.last = Last::None;
        }
        self.reread(None, outbox)
    }

    /// What a run publishes at `at`, unless it is what the watch last published.
    pub(super) fn publication(
        &mut self,
        watch: Watch,
        at: i64,
        shown: Shown,
    ) -> Option<(i64, Option<binding::CoreAnswer>)> {
        let online = self.online();
        let entry = self.watched.get_mut(&watch)?;
        if online && entry.view.offline() && matches!(shown, Shown::Loading) {
            return None;
        }
        entry.view.connected = online;
        let (last, answer) = match shown {
            Shown::Loading => (Last::Loading, None),
            Shown::Value(bytes) => (
                Last::Value(Domain::VALUE.hash(&bytes)),
                Some(binding::CoreAnswer::Returned { value: bytes }),
            ),
            Shown::Error(answer) => {
                let mut encoded = binding::Writer::default();
                answer.encode(&mut encoded);
                (
                    Last::Error(Domain::VALUE.hash(&encoded.finish())),
                    Some(answer),
                )
            }
        };
        if entry.view.last == last {
            return None;
        }
        entry.view.last = last;
        Some((at, answer))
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
