//! The watched queries: which commit reaches which watch, which watch owes a run, and the order
//! the answers to a commit leave in (sans-IO §2.4). A watch's query runs on its host until
//! handlers move into the core: the core hands the host a run (`Rerun`), takes its reads back
//! (`Ran`), and releases the answer through the outbox, behind which the commit's own `Settle`
//! waits.

mod change;
mod intervals;
mod order;
mod readers;

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::rc::Rc;
use std::sync::Arc;

use binding::{CoreEffect, CoreInput, ReadSet, WatchChange};
use remote::{ChangedRow, TickEvent};
use storage::EmbeddedStore;

use crate::outbox::Outbox;

use self::change::Change;
use self::readers::{Reader, Readers};

type Watch = u32;

/// The run of a watch's query that is out with its host: the commit sequence it reads at.
struct Flight {
    run: u32,
    reading: u64,
}

struct Watched {
    run: u32,
    flight: Option<Flight>,
    /// The host or a commit asked for another run while this one was out.
    dirty: bool,
    reads: ReadSet,
}

pub(crate) struct Watches {
    store: Arc<EmbeddedStore>,
    /// The commit sequence: how many changes have reached the watches.
    version: u64,
    watched: BTreeMap<Watch, Watched>,
    readers: Readers,
    /// The changes since the oldest run in flight began, which a run is judged against when it
    /// ends: a commit during a run reaches it only through what the run read in the end.
    journal: VecDeque<(u64, Rc<Change>)>,
    /// How many runs are in flight at each sequence they read at.
    flying: BTreeMap<u64, usize>,
    /// The watches with a run in flight.
    out: BTreeSet<Watch>,
}

impl Watches {
    pub(crate) fn new(store: Arc<EmbeddedStore>) -> Self {
        Self {
            store,
            version: 0,
            watched: BTreeMap::new(),
            readers: Readers::default(),
            journal: VecDeque::new(),
            flying: BTreeMap::new(),
            out: BTreeSet::new(),
        }
    }

    /// Takes one of the host's inputs that concerns the watches; any other is not theirs.
    pub(crate) fn take(&mut self, input: CoreInput, outbox: &mut Outbox) {
        match input {
            CoreInput::Watch { watch } => self.watch(watch, outbox),
            CoreInput::Unwatch { watch } => self.unwatch(watch, outbox),
            CoreInput::Rerun { watches } => self.rerun(&watches, outbox),
            CoreInput::Ran {
                watch,
                run,
                reads,
                answered,
                failed,
            } => self.ran(watch, run, reads, answered, failed, outbox),
            CoreInput::Commit { call, change } => self.commit(call, change, outbox),
            _ => {}
        }
    }

    fn watch(&mut self, watch: Watch, outbox: &mut Outbox) {
        if self.watched.contains_key(&watch) {
            return;
        }
        self.watched.insert(
            watch,
            Watched {
                run: 0,
                flight: None,
                dirty: false,
                reads: empty(),
            },
        );
        self.dispatch(watch, outbox);
    }

    fn unwatch(&mut self, watch: Watch, outbox: &mut Outbox) {
        let Some(gone) = self.watched.remove(&watch) else {
            return;
        };
        self.readers.delete(watch, &gone.reads);
        self.out.remove(&watch);
        if let Some(flight) = gone.flight {
            self.landed(flight.reading);
        }
        outbox.pay(watch);
    }

    /// The host asks these watches to run again.
    fn rerun(&mut self, watches: &[Watch], outbox: &mut Outbox) {
        for watch in watches {
            let Some(entry) = self.watched.get_mut(watch) else {
                continue;
            };
            if entry.flight.is_some() {
                entry.dirty = true;
            } else {
                self.dispatch(*watch, outbox);
            }
        }
    }

    /// A commit of the host's: the watches it reaches run again, and its call is answered once
    /// every one of them has answered.
    fn commit(&mut self, call: u32, change: WatchChange, outbox: &mut Outbox) {
        let change = Change::decode(change);
        let at = if change.is_empty() {
            self.version
        } else {
            self.reach(change, outbox)
        };
        outbox.settle_at(call, binding::CoreAnswer::Committed { at: signed(at) }, at);
    }

    /// The rows and revisions a remote turn changed. A row of a table some watch scanned or paged
    /// is read back whole, so a write that moves it into a window a watch read reaches that watch;
    /// a change to some collaborative fields travels without one, since it moves none of the
    /// row's keys.
    pub(crate) fn remote(&mut self, events: &[TickEvent], outbox: &mut Outbox) {
        if self.watched.is_empty() {
            return;
        }
        let mut change = Change::default();
        for event in events {
            match event {
                TickEvent::Row(ChangedRow { table, id, fields }) => {
                    if table == "_storage" {
                        change.wholesale(table);
                    } else if fields.is_empty() {
                        let image = self.readers.stabs(table).then(|| self.image(table, id));
                        match image {
                            Some(Ok(image)) => change.row(table, id.clone(), image, None),
                            Some(Err(())) => change.wholesale(table),
                            None => change.row(table, id.clone(), None, None),
                        }
                    } else {
                        change.row(
                            table,
                            id.clone(),
                            None,
                            Some(fields.iter().cloned().collect()),
                        );
                    }
                }
                TickEvent::Revision(revision) => change.wholesale(&revision.table),
                _ => {}
            }
        }
        if !change.is_empty() {
            self.reach(change, outbox);
        }
    }

    /// A run ends: its reads replace the watch's, and it answers if nothing since it began
    /// reached what it read; else it is dropped and runs again.
    fn ran(
        &mut self,
        watch: Watch,
        run: u32,
        reads: ReadSet,
        answered: bool,
        failed: bool,
        outbox: &mut Outbox,
    ) {
        let Some(entry) = self.watched.get_mut(&watch) else {
            return;
        };
        let Some(flight) = entry.flight.take_if(|flight| flight.run == run) else {
            return;
        };
        self.out.remove(&watch);
        let dirty = std::mem::take(&mut entry.dirty);
        self.readers.delete(watch, &entry.reads);
        self.readers.add(watch, &reads);
        entry.reads = reads;
        let stale = dirty || self.reached(watch, flight.reading, failed);
        self.landed(flight.reading);
        if stale {
            self.dispatch(watch, outbox);
        } else {
            outbox.answer(watch, answered.then_some((run, signed(self.version))));
        }
    }

    /// Runs the watch's query as a new run, reading at the sequence as it stands.
    fn dispatch(&mut self, watch: Watch, outbox: &mut Outbox) {
        let Some(entry) = self.watched.get_mut(&watch) else {
            return;
        };
        entry.run = entry.run.wrapping_add(1);
        entry.dirty = false;
        entry.flight = Some(Flight {
            run: entry.run,
            reading: self.version,
        });
        self.out.insert(watch);
        *self.flying.entry(self.version).or_default() += 1;
        outbox.effect(&CoreEffect::Rerun {
            watch,
            run: entry.run,
        });
    }

    /// Takes a change: every watch it reaches owes an answer for it and runs again, and so does
    /// every run in flight, which it may have reached by what the run has yet to report. Answers
    /// the sequence it took.
    fn reach(&mut self, change: Change, outbox: &mut Outbox) -> u64 {
        self.version += 1;
        let at = self.version;
        let mut hit: BTreeSet<Reader> = BTreeSet::new();
        self.readers.reach(&change, &mut hit);
        for watch in &self.out {
            outbox.owe(*watch, at);
        }
        let idle: Vec<Watch> = hit.difference(&self.out).copied().collect();
        for watch in &idle {
            outbox.owe(*watch, at);
        }
        if !self.flying.is_empty() {
            self.journal.push_back((at, Rc::new(change)));
        }
        for watch in idle {
            self.dispatch(watch, outbox);
        }
        at
    }

    /// Whether a change since `reading` reaches what the watch read. A run that failed may be
    /// healed by any change at all, though it read nothing the change hit.
    fn reached(&self, watch: Watch, reading: u64, failed: bool) -> bool {
        let Some(entry) = self.watched.get(&watch) else {
            return false;
        };
        let mut readers = Readers::default();
        readers.add(watch, &entry.reads);
        for (at, change) in &self.journal {
            if *at <= reading {
                continue;
            }
            if failed {
                return true;
            }
            let mut hit = BTreeSet::new();
            readers.reach(change, &mut hit);
            if !hit.is_empty() {
                return true;
            }
        }
        false
    }

    /// A run that read at `reading` is out of flight: the journal keeps only what a run still out
    /// can be judged against.
    fn landed(&mut self, reading: u64) {
        if let Some(count) = self.flying.get_mut(&reading) {
            *count -= 1;
            if *count == 0 {
                self.flying.remove(&reading);
            }
        }
        let oldest = self.flying.keys().next().copied();
        while self
            .journal
            .front()
            .is_some_and(|(at, _)| oldest.is_none_or(|oldest| *at <= oldest))
        {
            self.journal.pop_front();
        }
    }

    /// The row as the store holds it, or `Err` when it cannot be read.
    fn image(&self, table: &str, id: &str) -> Result<Option<value::Value>, ()> {
        let mut image = Err(());
        let ran = self.store.job(&mut |store| {
            image = store.doc().image(table, id).map_err(drop);
        });
        ran.map_err(drop).and(image)
    }
}

fn signed(version: u64) -> i64 {
    i64::try_from(version).unwrap_or(i64::MAX)
}

fn empty() -> ReadSet {
    ReadSet {
        whole: Vec::new(),
        docs: Vec::new(),
        disclosed: Vec::new(),
        points: Vec::new(),
        windows: Vec::new(),
    }
}
