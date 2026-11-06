//! The watched queries: which commit reaches which watch, which watch owes a run, what each run
//! answers, and the order the answers to a commit leave in. The core runs a watch's
//! query itself, decides its answer from the run and, while the store replicates, the
//! deployment's copy of what it read (`hosted`), and publishes it through the outbox, behind
//! which the commit's own `Settle` waits.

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
use storage::{EmbeddedStore, Shown};
use value::Value;

use crate::handlers::{Done, Pins, ReadSet, Reads};
use crate::outbox::Outbox;

use self::hosted::{Hosts, View};
use self::readers::{Reader, Readers};
use self::scope::Watch;

pub(crate) use self::hosted::{Lens, Link};

struct Watched {
    /// The token provider whose identity the watch reads as; zero for the store's own.
    provider: u32,
    request: CallRequest,
    run: u32,
    reads: ReadSet,
    view: View,
    kept: Option<Kept>,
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
    /// The commit sequence: how many changes have reached the watches.
    version: u64,
    /// Boxed: a watch's state is about a kilobyte, and the map's ids only grow, so inline its
    /// nodes would sit half full of it.
    watched: BTreeMap<Watch, Box<Watched>>,
    readers: Readers,
    /// The watches that owe a run.
    queued: BTreeSet<Watch>,
    hosts: Hosts,
    /// The runs taken so far, which the scale gates count.
    runs: u64,
    /// docs/spec/fields/disclosure.yaml, Shown
    shown: Option<BTreeSet<Shown>>,
}

/// A run the core executes now.
pub(crate) struct Due {
    pub(crate) watch: Watch,
    pub(crate) run: u32,
    pub(crate) request: CallRequest,
    pub(crate) pins: Pins,
}

impl Watches {
    pub(crate) fn new(store: Arc<EmbeddedStore>) -> Self {
        Self {
            store,
            version: 0,
            watched: BTreeMap::new(),
            readers: Readers::default(),
            queued: BTreeSet::new(),
            hosts: Hosts::default(),
            runs: 0,
            shown: None,
        }
    }

    /// Takes one of the host's inputs that concerns the watches; any other is not theirs.
    pub(crate) fn take(&mut self, input: CoreInput, outbox: &mut Outbox) {
        match input {
            CoreInput::Watch {
                watch,
                provider,
                request,
                hosted,
            } => self.watch(watch, provider, request, hosted),
            CoreInput::Unwatch { watch } => self.unwatch(watch, false, outbox),
            _ => {}
        }
    }

    fn watch(&mut self, watch: Watch, provider: u32, request: CallRequest, hosted: bool) {
        if self.watched.contains_key(&watch) {
            return;
        }
        let args = Value::decode(&request.args).unwrap_or(Value::Null);
        self.watched.insert(
            watch,
            Box::new(Watched {
                provider,
                request,
                run: 0,
                reads: ReadSet::empty(),
                view: View::new(&args, hosted),
                kept: None,
            }),
        );
        self.rescope(watch, false);
        self.again(watch);
    }

    /// The request `watch` runs.
    pub(crate) fn request(&self, watch: Watch) -> Option<CallRequest> {
        self.watched
            .get(&watch)
            .map(|watched| watched.request.clone())
    }

    /// docs/spec/sync/pages.yaml, Closing
    pub(crate) fn leave(&mut self, watch: Watch, outbox: &mut Outbox) {
        self.unwatch(watch, true, outbox);
    }

    fn unwatch(&mut self, watch: Watch, left: bool, outbox: &mut Outbox) {
        self.retire(watch, left);
        let Some(gone) = self.watched.remove(&watch) else {
            return;
        };
        self.queued.remove(&watch);
        self.readers.delete(watch, &gone.reads);
        if !left {
            self.unshow(&gone.reads);
        }
        outbox.pay(watch);
    }

    /// docs/spec/fields/disclosure.yaml, Shown
    fn unshow(&mut self, reads: &ReadSet) {
        if reads.disclosed.is_empty() {
            return;
        }
        if self.shown.is_none() {
            let mut listed = None;
            let ran = self.store.job(&mut |store| {
                listed = store.fields().shown().ok();
            });
            let (Ok(()), Some(listed)) = (ran, listed) else {
                return;
            };
            self.shown = Some(listed.into_iter().collect());
        }
        let Some(shown) = &mut self.shown else {
            return;
        };
        let left: Vec<Shown> = shown
            .iter()
            .filter(|held| {
                read(reads, held) && !self.readers.reads(&held.table, &held.row, &held.field)
            })
            .cloned()
            .collect();
        if left.is_empty() {
            return;
        }
        let names: Vec<String> = left.iter().map(|held| held.name.clone()).collect();
        let ran = self.store.job(&mut |store| {
            store.fields().unshow(&names).ok();
        });
        if ran.is_ok() {
            for held in &left {
                shown.remove(held);
            }
        }
    }

    /// docs/spec/sync/push.yaml, Forward
    pub(crate) fn reshow(&mut self, shown: &[(String, Value)], outbox: &mut Outbox) -> u64 {
        let mut replaced = Vec::new();
        if !shown.is_empty() {
            let ran = self.store.job(&mut |store| {
                if let Ok(places) = store.fields().reshow(shown) {
                    replaced = places;
                }
            });
            if ran.is_err() {
                replaced.clear();
            }
        }
        let rows = replaced
            .into_iter()
            .map(|place| WatchedDoc {
                table: place.table,
                id: place.row,
                doc: None,
                fields: Some(vec![place.field]),
            })
            .collect();
        self.commit(
            &WatchChange {
                tables: Vec::new(),
                rows,
            },
            outbox,
        )
    }

    /// Runs the watches of `provider`, or every watch, again: the identity they read as was
    /// admitted or withdrawn, or the store moved to another partition. Answers how many.
    pub(crate) fn reread(&mut self, provider: Option<u32>, _outbox: &mut Outbox) -> u64 {
        if provider.is_none() {
            self.shown = None;
        }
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

    /// Carries on the commit sequence of the watches of an instance that ended, so no answer of
    /// the reopened one stands below one its host already took.
    pub(crate) const fn follow(&mut self, ended: &Self) {
        self.version = ended.version;
    }

    /// The commit sequence now, which an answer the deployment sent stands at.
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
        self.queued.extend(self.watched.keys().copied());
    }

    #[cfg(feature = "bench")]
    pub(crate) fn shed(&mut self, part: crate::Part) {
        match part {
            crate::Part::Reads => {
                for watched in self.watched.values_mut() {
                    watched.reads = ReadSet::empty();
                }
            }
            crate::Part::Readers => self.readers = Readers::default(),
            crate::Part::Watched => self.watched.clear(),
            _ => {
                for watched in self.watched.values_mut() {
                    watched.view.shed(part);
                }
                self.hosts.shed(part);
            }
        }
    }

    #[cfg(feature = "bench")]
    pub(crate) const fn runs(&self) -> u64 {
        self.runs
    }

    /// Whether some watch owes a run.
    pub(crate) fn owing(&self) -> bool {
        !self.queued.is_empty()
    }

    /// The next run the core executes: it leaves the queue. Its journal is the ends it pinned and
    /// the start of the page its cursor chains from.
    pub(crate) fn next(&mut self) -> Option<Due> {
        let watch = self.queued.pop_first()?;
        let entry = self.watched.get_mut(&watch)?;
        entry.run = entry.run.wrapping_add(1);
        entry.kept = None;
        self.runs += 1;
        let mut pins = Pins {
            ends: entry.view.ends.clone(),
            starts: BTreeMap::new(),
        };
        if let Some(pin) = entry.view.chained() {
            if let Some(start) = self.hosts.starts.get(pin) {
                pins.starts.insert(pin.to_owned(), start.clone());
            }
        }
        Some(Due {
            watch,
            run: entry.run,
            request: entry.request.clone(),
            pins,
        })
    }

    /// The run `run` of `watch` ended with `outcome`, `None` when the identity it reads as is not
    /// admitted: what it read reaches it from now on, and what it answers is published unless it
    /// is what the watch last published, or the watch holds its last answer and the commits it owes
    /// while the run loads for an answer of the deployment's (docs/spec/queries/watches.yaml, Holds).
    pub(crate) fn ran(
        &mut self,
        watch: Watch,
        run: u32,
        outcome: Option<(Done, Option<Value>, Reads)>,
        lens: &Lens<'_>,
        outbox: &mut Outbox,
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
                (
                    self.evaluated(watch, Some((done, value, &reads)), lens),
                    reads.set,
                    kept,
                )
            }
            None => (self.evaluated(watch, None, lens), ReadSet::empty(), None),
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
        entry.kept = kept.filter(|_| matches!(shown, hosted::Shown::Loading));
        if entry.reads != reads {
            self.readers.refile(watch, &entry.reads, &reads);
            let left = std::mem::replace(&mut entry.reads, reads);
            self.unshow(&left);
        }
        if !(awaits && self.holds(watch, &shown)) {
            let publication = self.publication(watch, signed(self.version), shown);
            outbox.answer(watch, publication);
        }
        self.report(outbox);
    }

    /// A commit: the watches it reaches run again. Answers the sequence it took, which the
    /// commit's own answer waits behind.
    pub(crate) fn commit(&mut self, change: &WatchChange, outbox: &mut Outbox) -> u64 {
        if change.tables.is_empty() && change.rows.is_empty() {
            return self.version;
        }
        self.reach(change, outbox)
    }

    /// What a remote turn reported. A row of a table some watch scanned or paged is read back
    /// whole, so a write that moves it into a window a watch read reaches that watch; a change to
    /// some collaborative fields travels without one, since it moves none of the row's keys.
    pub(crate) fn remote(&mut self, tick: &RemoteTick, outbox: &mut Outbox) {
        self.turned(tick);
        self.named(&tick.named, outbox);
        if let Some(shown) = &mut self.shown {
            shown.extend(tick.shown.iter().cloned());
        }
        if self.watched.is_empty() {
            return;
        }
        let mut change = WatchChange {
            tables: Vec::new(),
            rows: Vec::new(),
        };
        let mut ahead = WatchChange {
            tables: Vec::new(),
            rows: Vec::new(),
        };
        let mut reported: BTreeSet<(&str, &str)> = BTreeSet::new();
        for event in &tick.events {
            let (into, ChangedRow { table, id, fields }) = match event {
                TickEvent::Row(row) => (&mut change, row),
                TickEvent::Ahead(row) => (&mut ahead, row),
                _ => continue,
            };
            if table == "_storage" {
                wholesale(into, table);
            } else if fields.is_empty() {
                if reported.insert((table, id)) {
                    self.moved(into, table, id);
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
            if let TickEvent::Revision(revision) = event {
                let (table, id) = (&revision.table, &revision.local_document_id);
                if reported.insert((table, id)) {
                    self.moved(&mut change, table, id);
                }
            }
        }
        let mut hit: BTreeSet<Reader> = BTreeSet::new();
        self.readers.reach(&ahead, &mut hit);
        hit.retain(|watch| self.loading(*watch));
        let changed = !change.tables.is_empty() || !change.rows.is_empty();
        if changed {
            self.readers.reach(&change, &mut hit);
        }
        if changed || !hit.is_empty() {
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

    /// Takes a change: every watch it reaches owes an answer for it and runs again. Answers the
    /// sequence it took.
    fn reach(&mut self, change: &WatchChange, outbox: &mut Outbox) -> u64 {
        let mut hit: BTreeSet<Reader> = BTreeSet::new();
        self.readers.reach(change, &mut hit);
        self.owe(hit, outbox)
    }

    fn owe(&mut self, hit: BTreeSet<Reader>, outbox: &mut Outbox) -> u64 {
        self.version += 1;
        let at = self.version;
        for watch in hit {
            outbox.owe(watch, at);
            self.again(watch);
        }
        at
    }

    /// Adds the row to `change`, its image read back for the readers whose windows it may move.
    fn moved(&self, change: &mut WatchChange, table: &str, id: &str) {
        let doc = if self.readers.stabs(table) {
            let Ok(doc) = self.image(table, id) else {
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

    /// The row as the store holds it, or `Err` when it cannot be read.
    fn image(&self, table: &str, id: &str) -> Result<Option<Value>, ()> {
        let mut image = Err(());
        let ran = self.store.job(&mut |store| {
            image = store.doc().image(table, id).map_err(drop);
        });
        ran.map_err(drop).and(image)
    }
}

fn read(reads: &ReadSet, held: &Shown) -> bool {
    let named = reads
        .disclosed
        .iter()
        .any(|read| read.table == held.table && read.fields.contains(&held.field));
    named
        && (reads.whole.contains(&held.table)
            || reads.docs.iter().any(|read| {
                read.table == held.table
                    && read
                        .ids
                        .binary_search_by(|id| (**id).cmp(held.row.as_str()))
                        .is_ok()
            }))
}

fn wholesale(change: &mut WatchChange, table: &str) {
    if !change.tables.iter().any(|held| held == table) {
        change.tables.push(table.to_owned());
    }
}

fn signed(version: u64) -> i64 {
    i64::try_from(version).unwrap_or(i64::MAX)
}
