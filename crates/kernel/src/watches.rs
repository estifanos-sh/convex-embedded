//! docs/spec/runtime/kernel.yaml, Watched; docs/spec/queries/watches.yaml, Publish, Landed

mod heard;
mod hosted;
mod intervals;
mod order;
mod readers;
mod retained;
mod scope;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use binding::{CallRequest, CoreInput, WatchChange, WatchedDoc};
use remote::{ChangedRow, RemoteTick, TickEvent};
use storage::{EmbeddedStore, Owed, RowKey, StorageError};
use value::Value;

use crate::broken::{Asked, Broken};
use crate::handlers::{Done, Pins, ReadSet, Reads};
use crate::outbox::Outbox;

use self::heard::Heard;
use self::hosted::{Answered, Hosts, View};
use self::readers::{Reader, Readers};
use self::scope::Watch;

/// docs/spec/runtime/kernel.yaml, Watched
pub(crate) type Withheld = BTreeMap<(String, String), Vec<u64>>;

pub(crate) use self::hosted::{Lens, Reach, Uploaded};
#[cfg(feature = "counters")]
pub use self::readers::Refiled;

struct Watched {
    /// docs/spec/runtime/kernel.yaml, Watched
    provider: u32,
    request: CallRequest,
    /// docs/spec/runtime/kernel.yaml, Watched
    args: Option<Value>,
    run: u32,
    reads: ReadSet,
    view: View,
    kept: Option<Kept>,
}

/// docs/spec/runtime/kernel.yaml, Broken; docs/spec/storage/lifecycle.yaml, Owed
struct Budgets {
    withheld: Owed<()>,
    image: Owed<()>,
    heard: Owed<()>,
    whole: Owed<()>,
    settled: Owed<()>,
    bound: Owed<()>,
    formed: Owed<()>,
}

impl Default for Budgets {
    fn default() -> Self {
        Self {
            withheld: Owed::Fresh(()),
            image: Owed::Fresh(()),
            heard: Owed::Fresh(()),
            whole: Owed::Fresh(()),
            settled: Owed::Fresh(()),
            bound: Owed::Fresh(()),
            formed: Owed::Fresh(()),
        }
    }
}

/// docs/spec/queries/watches.yaml, Kept
struct Kept {
    run: u32,
    bytes: Vec<u8>,
    value: Option<Value>,
    reads: Reads,
}

pub(crate) struct Watches {
    store: Arc<EmbeddedStore>,
    /// docs/spec/runtime/kernel.yaml, Watched
    version: u64,
    /// docs/spec/runtime/kernel.yaml, Boxed
    watched: BTreeMap<Watch, Box<Watched>>,
    readers: Readers,
    /// docs/spec/runtime/kernel.yaml, Watched
    ranged: BTreeMap<String, BTreeSet<Watch>>,
    heard: Heard,
    /// docs/spec/runtime/kernel.yaml, Watched
    queued: BTreeSet<Watch>,
    hosts: Hosts,
    /// docs/spec/runtime/kernel.yaml, Watched; docs/spec/fields/sealed.yaml, Served
    sealing: BTreeSet<String>,
    /// docs/spec/runtime/kernel.yaml, Gauged
    runs: u64,
    /// docs/spec/queries/watches.yaml, Late
    behind: BTreeMap<RowKey, Vec<String>>,
    /// docs/spec/queries/watches.yaml, Late
    late: BTreeSet<Watch>,
    /// docs/spec/runtime/kernel.yaml, Reopened
    answered: Answered,
    budgets: Budgets,
    #[cfg(feature = "counters")]
    kept_visits: u64,
    #[cfg(feature = "counters")]
    kept_rows: u64,
    #[cfg(feature = "counters")]
    why: BTreeMap<Watch, Queued>,
    #[cfg(feature = "counters")]
    causes: Vec<(Watch, Queued)>,
}

/// docs/spec/runtime/kernel.yaml, Gauged
#[cfg(feature = "counters")]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Queued {
    Opened,
    Owed,
    Landed,
    Bounded,
    Other,
}

/// docs/spec/runtime/kernel.yaml, Watched
pub(crate) struct Due {
    pub(crate) watch: Watch,
    pub(crate) run: u32,
    pub(crate) request: CallRequest,
    pub(crate) args: Option<Value>,
    pub(crate) pins: Pins,
}

impl Watches {
    pub(crate) fn new(store: Arc<EmbeddedStore>) -> Self {
        Self {
            store,
            version: 0,
            watched: BTreeMap::new(),
            readers: Readers::default(),
            ranged: BTreeMap::new(),
            heard: Heard::default(),
            queued: BTreeSet::new(),
            hosts: Hosts::default(),
            sealing: BTreeSet::new(),
            runs: 0,
            behind: BTreeMap::new(),
            late: BTreeSet::new(),
            answered: Answered::default(),
            budgets: Budgets::default(),
            #[cfg(feature = "counters")]
            kept_visits: 0,
            #[cfg(feature = "counters")]
            kept_rows: 0,
            #[cfg(feature = "counters")]
            why: BTreeMap::new(),
            #[cfg(feature = "counters")]
            causes: Vec::new(),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Watched
    pub(crate) fn take(&mut self, input: CoreInput, (outbox, broken): (&mut Outbox, &mut Broken)) {
        match input {
            CoreInput::Watch {
                watch,
                provider,
                request,
                hosted,
            } => self.watch(watch, provider, request, hosted, outbox),
            CoreInput::Unwatch { watch } => self.unwatch(watch, (outbox, broken)),
            _ => {}
        }
    }

    fn watch(
        &mut self,
        watch: Watch,
        provider: u32,
        request: CallRequest,
        hosted: bool,
        outbox: &mut Outbox,
    ) {
        if self.watched.contains_key(&watch) {
            return;
        }
        let args = Value::decode(&request.args).ok();
        let view = View::new(args.as_ref().unwrap_or(&Value::Null), hosted);
        self.watched.insert(
            watch,
            Box::new(Watched {
                provider,
                request,
                args,
                run: 0,
                reads: ReadSet::empty(),
                view,
                kept: None,
            }),
        );
        self.reopened(watch);
        self.trail(watch);
        self.rescope(watch, outbox);
        #[cfg(feature = "counters")]
        self.because(watch, Queued::Opened);
        self.again(watch);
    }

    /// docs/spec/runtime/kernel.yaml, Watched
    pub(crate) fn request(&self, watch: Watch) -> Option<CallRequest> {
        self.watched
            .get(&watch)
            .map(|watched| watched.request.clone())
    }

    /// docs/spec/sync/pages.yaml, Held, Closed
    pub(crate) fn unwatch(&mut self, watch: Watch, (outbox, broken): (&mut Outbox, &mut Broken)) {
        self.retire(watch, outbox);
        self.reopened(watch);
        let Some(mut gone) = self.watched.remove(&watch) else {
            return;
        };
        gone.view.unhear(watch, &mut self.heard);
        unrange(&mut self.ranged, watch, gone.view.ranging());
        self.queued.remove(&watch);
        self.late.remove(&watch);
        self.readers.delete(watch, &gone.reads);
        outbox.pay((&self.store, broken), watch);
    }

    /// docs/spec/runtime/kernel.yaml, Watched
    pub(crate) fn reread(&mut self, provider: Option<u32>, _outbox: &mut Outbox) -> u64 {
        let rereads: Vec<Watch> = self
            .watched
            .iter()
            .filter(|(_, entry)| provider.is_none_or(|provider| entry.provider == provider))
            .map(|(watch, _)| *watch)
            .collect();
        for watch in &rereads {
            self.again(*watch);
        }
        rereads.len() as u64
    }

    /// docs/spec/runtime/kernel.yaml, Watched
    pub(crate) fn seal(&mut self, tables: BTreeSet<String>) {
        self.sealing = tables;
    }

    /// docs/spec/runtime/kernel.yaml, Watched, Reopened
    pub(crate) fn follow(&mut self, ended: &Self, emptied: bool) {
        self.version = ended.version;
        if !emptied {
            self.answered = ended.answered();
        }
    }

    /// docs/spec/runtime/kernel.yaml, Watched
    pub(crate) fn at(&self) -> i64 {
        signed(self.version)
    }

    pub(crate) const fn sequence(&self) -> u64 {
        self.version
    }

    fn again(&mut self, watch: Watch) {
        if self.watched.contains_key(&watch) {
            self.queued.insert(watch);
        }
    }

    fn again_all(&mut self) {
        self.late.clear();
        self.queued.extend(self.watched.keys().copied());
    }

    #[cfg(feature = "counters")]
    pub(crate) const fn runs(&self) -> u64 {
        self.runs
    }

    #[cfg(feature = "counters")]
    pub(crate) const fn kept_visits(&self) -> u64 {
        self.kept_visits
    }

    #[cfg(feature = "counters")]
    pub(crate) const fn kept_rows(&self) -> u64 {
        self.kept_rows
    }

    #[cfg(feature = "counters")]
    pub(crate) fn held(&self) -> u64 {
        self.watched
            .values()
            .map(|watched| watched.view.held())
            .sum()
    }

    #[cfg(feature = "counters")]
    pub(crate) const fn shown_refiled(&self) -> u64 {
        self.readers.shown_refiled()
    }

    #[cfg(feature = "counters")]
    pub(crate) fn because(&mut self, watch: Watch, cause: Queued) {
        if self.watched.contains_key(&watch) && !self.queued.contains(&watch) {
            self.why.entry(watch).or_insert(cause);
        }
    }

    #[cfg(feature = "counters")]
    pub(crate) fn causes(&self) -> &[(Watch, Queued)] {
        &self.causes
    }

    /// docs/spec/runtime/kernel.yaml, Watched
    pub(crate) fn owing(&self) -> bool {
        !self.queued.is_empty()
    }

    /// docs/spec/runtime/kernel.yaml, Watched
    pub(crate) fn next(&mut self) -> Option<Due> {
        while let Some(watch) = self.queued.pop_first() {
            if self.stalled(watch) {
                self.late.insert(watch);
                #[cfg(feature = "counters")]
                self.why.remove(&watch);
                continue;
            }
            self.late.remove(&watch);
            let Some(pins) = self.pins(watch) else {
                continue;
            };
            #[cfg(feature = "counters")]
            self.closing(&pins);
            let Some(entry) = self.watched.get_mut(&watch) else {
                continue;
            };
            entry.run = entry.run.wrapping_add(1);
            entry.kept = None;
            self.runs += 1;
            #[cfg(feature = "counters")]
            {
                let cause = self.why.remove(&watch).unwrap_or(Queued::Other);
                self.causes.push((watch, cause));
            }
            return Some(Due {
                watch,
                run: entry.run,
                request: entry.request.clone(),
                args: entry.args.take(),
                pins,
            });
        }
        None
    }

    /// docs/spec/runtime/kernel.yaml, Watched; docs/spec/queries/watches.yaml, Holds
    pub(crate) fn ran(
        &mut self,
        watch: Watch,
        run: u32,
        outcome: Option<(Done, Option<Value>, Reads)>,
        lens: &Lens<'_>,
        outbox: &mut Outbox,
        broken: &mut Broken,
    ) {
        self.finished(watch, run, outcome, false, lens, (outbox, broken));
    }

    /// docs/spec/queries/watches.yaml, Kept
    fn finished(
        &mut self,
        watch: Watch,
        run: u32,
        outcome: Option<(Done, Option<Value>, Reads)>,
        replayed: bool,
        lens: &Lens<'_>,
        (outbox, broken): (&mut Outbox, &mut Broken),
    ) {
        if self
            .watched
            .get(&watch)
            .is_none_or(|entry| entry.run != run)
        {
            return;
        }
        let awaits = outcome.as_ref().is_some_and(|(_, _, reads)| !reads.waiting);
        let (shown, reads, kept) = match outcome {
            Some((done, value, reads)) => {
                let kept = match &done {
                    Done::Returned(bytes) if self.loading(watch) => Some(Kept {
                        run,
                        bytes: bytes.clone(),
                        value: value.clone(),
                        reads: reads.clone(),
                    }),
                    _ => None,
                };
                #[cfg(feature = "counters")]
                let evaluating = storage::Phase::enter("watch evaluated");
                let mut shown =
                    self.evaluated(watch, Some((done, value, &reads)), lens, outbox, broken);
                #[cfg(feature = "counters")]
                drop(evaluating);
                let mut set = reads.set;
                if let Err(error) = self.bound(watch, &reads.pages, &mut set, replayed, broken) {
                    shown = hosted::Shown::Error(binding::CoreAnswer::Failed {
                        failure: binding::Failure::from(error),
                    });
                }
                (shown, set, kept)
            }
            None => (
                self.evaluated(watch, None, lens, outbox, broken),
                ReadSet::empty(),
                None,
            ),
        };
        let Some(entry) = self.watched.get_mut(&watch) else {
            return;
        };
        let mut reads = reads;
        let copied = entry.view.unnamed();
        if !copied.is_empty() {
            reads.unnamed.extend(copied);
            reads.unnamed.sort_unstable();
            reads.unnamed.dedup();
        }
        reads.paired.extend(entry.view.paired());
        reads.paired.sort_unstable();
        reads.paired.dedup();
        if !entry.view.ranging().is_empty() {
            reads.whole.extend_from_slice(entry.view.ranging());
            reads.whole.sort_unstable();
            reads.whole.dedup();
        }
        let copied = entry.view.copied();
        let copy = !copied.is_empty();
        if copy {
            reads.join(copied);
        }
        entry.kept = kept.filter(|_| matches!(shown, hosted::Shown::Unloaded));
        if entry.reads != reads {
            #[cfg(feature = "counters")]
            let _refile = storage::Phase::enter("watch refile");
            self.readers.refile(watch, &entry.reads, &reads, copy);
            if !copy {
                reads.shown = std::mem::take(&mut entry.reads.shown);
            }
            entry.reads = reads;
        }
        #[cfg(feature = "counters")]
        let hearing = storage::Phase::enter("watch heard");
        entry.view.hear(
            watch,
            &mut self.heard,
            &self.store,
            (broken, &mut self.budgets.heard),
        );
        #[cfg(feature = "counters")]
        drop(hearing);
        let holds = awaits && self.holds(watch, &shown);
        self.hold(watch, holds);
        if !holds {
            if self.stalled(watch) {
                self.late.insert(watch);
            } else {
                let publication = self.publication(watch, signed(self.version), shown);
                outbox.answer((&self.store, &mut *broken), watch, publication);
            }
        }
        self.report(outbox);
    }

    /// docs/spec/runtime/kernel.yaml, Watched
    pub(crate) fn commit(
        &mut self,
        change: &WatchChange,
        outbox: &mut Outbox,
        broken: &mut Broken,
    ) -> u64 {
        let rows = change
            .rows
            .iter()
            .map(|row| (row.table.as_str(), row.id.as_str()));
        let read = self.withholding(broken, rows);
        self.delivered(change, read.as_ref(), outbox)
    }

    /// docs/spec/runtime/kernel.yaml, Watched, Recorded
    pub(crate) fn withheld<'a>(
        &self,
        store: &storage::Step<'_>,
        rows: impl Iterator<Item = (&'a str, &'a str)>,
    ) -> Result<Withheld, StorageError> {
        Self::withheld_by(rows, &self.heard, store)
    }

    /// docs/spec/runtime/kernel.yaml, Watched, Broken
    fn withholding<'a>(
        &mut self,
        broken: &mut Broken,
        rows: impl Iterator<Item = (&'a str, &'a str)>,
    ) -> Option<Withheld> {
        if !self.heard.withholds() {
            return Some(Withheld::new());
        }
        let heard = &self.heard;
        broken.read(&self.store, &mut self.budgets.withheld, |step| {
            Self::withheld_by(rows, heard, step)
        })
    }

    fn withheld_by<'a>(
        rows: impl Iterator<Item = (&'a str, &'a str)>,
        heard: &Heard,
        store: &storage::Step<'_>,
    ) -> Result<Withheld, StorageError> {
        let mut withheld = Withheld::new();
        if !heard.withholds() {
            return Ok(withheld);
        }
        for (table, id) in rows {
            let pages = store.remote().doc().withholding(table, id)?;
            withheld.insert((table.to_owned(), id.to_owned()), pages);
        }
        Ok(withheld)
    }

    /// docs/spec/runtime/kernel.yaml, Broken; docs/spec/storage/lifecycle.yaml, Owed
    fn stepped<P>(
        &mut self,
        broken: &mut Broken,
        asked: Asked,
        slot: fn(&mut Budgets) -> &mut Owed<()>,
        read: impl FnOnce(&mut Self, &storage::Step<'_>) -> Result<P, StorageError>,
    ) -> Result<P, Option<StorageError>> {
        let mut owed = std::mem::replace(slot(&mut self.budgets), Owed::Fresh(()));
        let store = Arc::clone(&self.store);
        let took = Broken::held(broken.own(&store, asked, &mut owed, |step| read(self, step)));
        *slot(&mut self.budgets) = owed;
        took
    }

    /// docs/spec/runtime/kernel.yaml, Watched
    pub(crate) fn delivered(
        &mut self,
        change: &WatchChange,
        withheld: Option<&Withheld>,
        outbox: &mut Outbox,
    ) -> u64 {
        if change.tables.is_empty() && change.rows.is_empty() {
            return self.version;
        }
        if let Some(mut trace) = outbox.traced() {
            trace.committed("local", change);
        }
        self.reached(
            change
                .rows
                .iter()
                .map(|row| (row.table.as_str(), row.id.as_str())),
            withheld,
        );
        self.reach(change, outbox)
    }

    /// docs/spec/runtime/kernel.yaml, Watched; docs/spec/sync/peers.yaml, Released
    pub(crate) fn placed(
        &mut self,
        rows: &[(String, String)],
        outbox: &mut Outbox,
        broken: &mut Broken,
    ) {
        if rows.is_empty() {
            return;
        }
        let mut change = WatchChange {
            tables: Vec::new(),
            rows: Vec::new(),
        };
        for (table, id) in rows {
            self.moved(&mut change, table, id, broken);
        }
        self.commit(&change, outbox, broken);
    }

    /// docs/spec/runtime/kernel.yaml, Watched
    pub(crate) fn remote(
        &mut self,
        tick: &RemoteTick,
        outbox: &mut Outbox,
        broken: &mut Broken,
    ) -> Uploaded {
        self.deliver(
            tick.events.iter().flat_map(|event| match event {
                TickEvent::Revision(revision, _) => {
                    vec![(revision.table.as_str(), revision.local_document_id.as_str())]
                }
                TickEvent::Settlement(settlement) => settlement
                    .mapped
                    .iter()
                    .flat_map(|(table, minted, hosted)| {
                        [
                            (table.as_str(), minted.as_str()),
                            (table.as_str(), hosted.as_str()),
                        ]
                    })
                    .collect(),
                _ => Vec::new(),
            }),
            broken,
        );
        let uploaded = self.turned(tick);
        self.followed(tick, outbox);
        self.kept(tick, outbox, broken);
        self.named(&tick.named, outbox);
        self.paired_in(tick, outbox);
        if self.watched.is_empty() {
            return uploaded;
        }
        let mut change = WatchChange {
            tables: Vec::new(),
            rows: Vec::new(),
        };
        let mut paged = WatchChange {
            tables: Vec::new(),
            rows: Vec::new(),
        };
        let mut reported: BTreeSet<(bool, &str, &str)> = BTreeSet::new();
        for event in &tick.events {
            let TickEvent::Row(ChangedRow {
                table,
                id,
                fields,
                paged: written,
                ..
            }) = event
            else {
                continue;
            };
            let into = if *written { &mut paged } else { &mut change };
            if table == "_storage" {
                wholesale(into, table);
            } else if fields.is_empty() {
                if reported.insert((*written, table, id)) {
                    self.moved(into, table, id, broken);
                }
            } else {
                into.rows.push(WatchedDoc {
                    table: table.clone(),
                    id: id.clone(),
                    doc: None,
                    fields: Some(fields.clone()),
                });
            }
        }
        // docs/spec/queries/pagination.yaml, Reached
        for event in &tick.events {
            if let TickEvent::Revision(revision, _) = event {
                let (table, id) = (&revision.table, &revision.local_document_id);
                if reported.insert((false, table, id)) {
                    self.moved(&mut change, table, id, broken);
                }
            }
        }
        let mut hit: BTreeSet<Reader> = BTreeSet::new();
        let moved = !change.tables.is_empty() || !change.rows.is_empty();
        if moved {
            self.readers.reach(&change, &mut hit);
        }
        let written = !paged.tables.is_empty() || !paged.rows.is_empty();
        let mut copied = Vec::new();
        if written {
            let mut reached: BTreeSet<Reader> = BTreeSet::new();
            self.readers.reach(&paged, &mut reached);
            for watch in reached {
                if self.paged(watch) {
                    hit.insert(watch);
                } else if self.copies(watch) {
                    copied.push(watch);
                }
            }
        }
        if moved || written || !hit.is_empty() {
            // docs/spec/runtime/kernel.yaml, Watched; docs/spec/queries/watches.yaml, Paged
            let at = self.owe(hit, outbox);
            for watch in copied {
                outbox.owe(watch, at);
            }
        }
        uploaded
    }

    /// docs/spec/queries/watches.yaml, `OwnWrites`
    fn kept(&mut self, tick: &RemoteTick, outbox: &mut Outbox, broken: &mut Broken) {
        let rows: Vec<&RowKey> = tick
            .events
            .iter()
            .filter_map(|event| match event {
                TickEvent::Kept(row) => Some(row),
                _ => None,
            })
            .collect();
        if rows.is_empty() {
            return;
        }
        #[cfg(feature = "counters")]
        {
            self.kept_rows += rows.len() as u64;
        }
        let mut hit = self.deliver(
            rows.iter()
                .map(|row| (row.table.as_str(), row.document_id.as_str())),
            broken,
        );
        hit.retain(|watch| self.waits(*watch));
        let tables: BTreeSet<&str> = rows.iter().map(|row| row.table.as_str()).collect();
        let ranging: BTreeSet<Watch> = tables
            .iter()
            .filter_map(|table| self.ranged.get(*table))
            .flatten()
            .copied()
            .collect();
        #[cfg(feature = "counters")]
        {
            self.kept_visits += ranging.len() as u64;
        }
        hit.extend(ranging);
        if !hit.is_empty() {
            self.owe(hit, outbox);
        }
    }

    /// docs/spec/queries/watches.yaml, Late
    fn followed(&mut self, tick: &RemoteTick, outbox: &mut Outbox) {
        if tick.reconnected {
            self.behind.clear();
            self.hosts.behind.clear();
            let late = std::mem::take(&mut self.late);
            if !late.is_empty() {
                self.owe(late, outbox);
            }
        }
        let mut caught = BTreeMap::new();
        let mut pages_behind = BTreeSet::new();
        let mut pages_caught = BTreeSet::new();
        for event in &tick.events {
            match event {
                TickEvent::Behind(row, fields) => {
                    caught.remove(row);
                    self.behind.insert(row.clone(), fields.clone());
                }
                TickEvent::Caught(row, fields) => {
                    if self.behind.remove(row).is_some() {
                        caught.insert(row.clone(), fields.clone());
                    }
                }
                TickEvent::PageBehind(key) => {
                    pages_caught.remove(key.as_str());
                    self.hosts.behind.insert(key.clone());
                    pages_behind.insert(key.as_str());
                }
                TickEvent::PageCaught(key) => {
                    pages_behind.remove(key.as_str());
                    if self.hosts.behind.remove(key) {
                        pages_caught.insert(key.as_str());
                    }
                }
                _ => {}
            }
        }
        if self.online() && !pages_behind.is_empty() {
            let mut stalled = BTreeSet::new();
            for key in pages_behind {
                stalled.extend(
                    self.holders(key)
                        .filter(|watch| self.watched.contains_key(watch)),
                );
            }
            if !stalled.is_empty() {
                self.late.extend(stalled.iter().copied());
                self.owe(stalled, outbox);
            }
        }
        self.caught(&caught, &pages_caught, outbox);
    }

    /// docs/spec/queries/watches.yaml, Late
    fn caught(
        &mut self,
        rows: &BTreeMap<RowKey, Vec<String>>,
        pages: &BTreeSet<&str>,
        outbox: &mut Outbox,
    ) {
        if (rows.is_empty() && pages.is_empty()) || self.late.is_empty() {
            return;
        }
        let mut hit: BTreeSet<Reader> = BTreeSet::new();
        if !rows.is_empty() {
            self.readers.reach(&fielded(rows.iter()), &mut hit);
        }
        for key in pages {
            hit.extend(self.holders(key));
        }
        hit.retain(|watch| self.late.contains(watch));
        if hit.is_empty() {
            return;
        }
        if self.online() {
            if !self.hosts.behind.is_empty() {
                hit.retain(|watch| {
                    !self
                        .watched
                        .get(watch)
                        .and_then(|entry| entry.view.held_key())
                        .is_some_and(|key| self.hosts.behind.contains(key))
                });
            }
            if !hit.is_empty() && !self.behind.is_empty() {
                let mut still_behind: BTreeSet<Reader> = BTreeSet::new();
                self.readers
                    .reach(&fielded(self.behind.iter()), &mut still_behind);
                hit.retain(|watch| !still_behind.contains(watch));
            }
        }
        for watch in &hit {
            self.late.remove(watch);
        }
        if !hit.is_empty() {
            self.owe(hit, outbox);
        }
    }

    /// docs/spec/queries/watches.yaml, Late
    fn stalled(&self, watch: Watch) -> bool {
        if !self.online() {
            return false;
        }
        if !self.hosts.behind.is_empty()
            && self
                .watched
                .get(&watch)
                .and_then(|entry| entry.view.held_key())
                .is_some_and(|key| self.hosts.behind.contains(key))
        {
            return true;
        }
        if self.behind.is_empty() {
            return false;
        }
        let mut hit: BTreeSet<Reader> = BTreeSet::new();
        self.readers.reach(&fielded(self.behind.iter()), &mut hit);
        hit.contains(&watch)
    }

    /// docs/spec/runtime/dispatch.yaml, Localized
    fn paired_in(&mut self, tick: &RemoteTick, outbox: &mut Outbox) {
        let settled = tick.events.iter().flat_map(|event| match event {
            TickEvent::Settlement(settlement) => settlement
                .mapped
                .iter()
                .map(|(_, _, hosted)| hosted.as_str())
                .collect(),
            _ => Vec::new(),
        });
        self.paired(
            tick.paired.iter().map(String::as_str).chain(settled),
            outbox,
        );
    }

    /// docs/spec/runtime/dispatch.yaml, Localized
    pub(crate) fn paired<'a>(
        &mut self,
        hosted: impl Iterator<Item = &'a str>,
        outbox: &mut Outbox,
    ) {
        let mut hit: BTreeSet<Reader> = BTreeSet::new();
        for id in hosted {
            self.readers.paired(id, &mut hit);
        }
        if !hit.is_empty() {
            self.owe(hit, outbox);
        }
    }

    /// docs/spec/storage/ids.md, Unnamed
    fn named(&mut self, named: &[String], outbox: &mut Outbox) {
        let mut hit: BTreeSet<Reader> = BTreeSet::new();
        for id in named {
            self.readers.named(id, &mut hit);
        }
        if !hit.is_empty() {
            self.owe(hit, outbox);
        }
    }

    /// docs/spec/runtime/kernel.yaml, Watched
    fn reach(&mut self, change: &WatchChange, outbox: &mut Outbox) -> u64 {
        let mut hit: BTreeSet<Reader> = BTreeSet::new();
        self.readers.reach(change, &mut hit);
        self.owe(hit, outbox)
    }

    /// docs/spec/storage/end.md, Watches
    pub(crate) fn owe_watched(&mut self, outbox: &mut Outbox) -> u64 {
        let hit = self.watched.keys().copied().collect();
        self.owe(hit, outbox)
    }

    fn owe(&mut self, hit: BTreeSet<Reader>, outbox: &mut Outbox) -> u64 {
        self.version += 1;
        let at = self.version;
        for watch in hit {
            if !self.watched.contains_key(&watch) {
                continue;
            }
            outbox.owe(watch, at);
            #[cfg(feature = "counters")]
            self.because(watch, Queued::Owed);
            self.again(watch);
        }
        at
    }

    /// docs/spec/runtime/kernel.yaml, Watched; docs/spec/queries/watches.yaml, Unreturned
    fn deliver<'a>(
        &mut self,
        rows: impl Iterator<Item = (&'a str, &'a str)> + Clone,
        broken: &mut Broken,
    ) -> BTreeSet<Reader> {
        let read = self.withholding(broken, rows.clone());
        self.reached(rows, read.as_ref())
    }

    /// docs/spec/runtime/kernel.yaml, Watched; docs/spec/queries/watches.yaml, Unreturned
    fn reached<'a>(
        &mut self,
        rows: impl Iterator<Item = (&'a str, &'a str)>,
        read: Option<&Withheld>,
    ) -> BTreeSet<Reader> {
        let Self { heard, watched, .. } = self;
        let mut reached = BTreeSet::new();
        for (table, id) in rows {
            for watch in heard.row(id) {
                if let Some(entry) = watched.get_mut(&watch) {
                    reached.insert(watch);
                    entry.view.inbox.moved.insert(RowKey {
                        table: table.to_owned(),
                        document_id: id.to_owned(),
                    });
                }
            }
            if !heard.withholds() {
                continue;
            }
            let mut hide = |watch: Watch| {
                if let Some(entry) = watched.get_mut(&watch) {
                    reached.insert(watch);
                    entry.view.inbox.withheld.insert(id.to_owned());
                }
            };
            match read.and_then(|read| read.get(&(table.to_owned(), id.to_owned()))) {
                Some(pages) => {
                    pages
                        .iter()
                        .flat_map(|page| heard.page(*page))
                        .for_each(&mut hide);
                    heard.unread_watches().for_each(&mut hide);
                }
                None => heard.holders().for_each(hide),
            }
        }
        reached
    }

    /// docs/spec/runtime/kernel.yaml, Watched
    fn moved(&mut self, change: &mut WatchChange, table: &str, id: &str, broken: &mut Broken) {
        let doc = if self.readers.stabs(table) {
            // docs/spec/runtime/kernel.yaml, Broken
            let image = broken.read(&self.store, &mut self.budgets.image, |step| {
                step.doc().image(table, id)
            });
            let Some(doc) = image else {
                wholesale(change, table);
                return;
            };
            doc
        } else {
            None
        };
        change.rows.push(WatchedDoc {
            table: table.to_owned(),
            id: id.to_owned(),
            doc,
            fields: None,
        });
    }
}

fn unrange(ranged: &mut BTreeMap<String, BTreeSet<Watch>>, watch: Watch, tables: &[String]) {
    for table in tables {
        if let Some(watches) = ranged.get_mut(table) {
            watches.remove(&watch);
            if watches.is_empty() {
                ranged.remove(table);
            }
        }
    }
}

fn wholesale(change: &mut WatchChange, table: &str) {
    if !change.tables.iter().any(|held| held == table) {
        change.tables.push(table.to_owned());
    }
}

fn signed(version: u64) -> i64 {
    i64::try_from(version).unwrap_or(i64::MAX)
}

/// docs/spec/queries/watches.yaml, Late
fn fielded<'a>(rows: impl Iterator<Item = (&'a RowKey, &'a Vec<String>)>) -> WatchChange {
    WatchChange {
        tables: Vec::new(),
        rows: rows
            .map(|(row, fields)| WatchedDoc {
                table: row.table.clone(),
                id: row.document_id.clone(),
                doc: None,
                fields: Some(fields.clone()),
            })
            .collect(),
    }
}
