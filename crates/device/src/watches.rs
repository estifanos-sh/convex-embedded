//! The watched queries: which commit reaches which watch, which watch owes a run, and the order
//! the answers to a commit leave in (sans-IO §2.4). A watch's query runs on its host until
//! handlers move into the core: the core hands the host a run (`Rerun`), takes its reads back
//! (`Ran`), and releases the answer through the outbox, behind which the commit's own `Settle`
//! waits.

//! The watched queries: which commit reaches which watch, which watch owes a run, and the order
//! the answers to a commit leave in (sans-IO §2.4). The core runs a watch's query itself and
//! hands each run's answer to the host (`Evaluated`), which ends the run (`Ran`) once it knows
//! whether the run holds an answer for the watch's subscribers; the core then releases the
//! publication, behind which the commit's own `Settle` waits.

mod intervals;
mod order;
mod readers;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use binding::{CallRequest, CoreInput, Pins, ReadSet, WatchChange, WatchedDoc};
use remote::{ChangedRow, TickEvent};
use storage::EmbeddedStore;

use crate::outbox::Outbox;

use self::readers::{Reader, Readers};

type Watch = u32;

struct Watched {
    /// The token provider whose identity the watch reads as; zero for the store's own.
    provider: u32,
    request: CallRequest,
    run: u32,
    /// The run the host has not ended.
    flight: Option<u32>,
    /// The run owes its query's execution in the core.
    queued: bool,
    /// A commit reached what the run read, or the host asked for another run, while this one was
    /// out.
    dirty: bool,
    reads: ReadSet,
}

pub(crate) struct Watches {
    store: Arc<EmbeddedStore>,
    /// The commit sequence: how many changes have reached the watches.
    version: u64,
    watched: BTreeMap<Watch, Watched>,
    readers: Readers,
}

/// A run the core executes now.
pub(crate) struct Due {
    pub(crate) watch: Watch,
    pub(crate) run: u32,
    pub(crate) request: CallRequest,
}

impl Watches {
    pub(crate) fn new(store: Arc<EmbeddedStore>) -> Self {
        Self {
            store,
            version: 0,
            watched: BTreeMap::new(),
            readers: Readers::default(),
        }
    }

    /// Takes one of the host's inputs that concerns the watches; any other is not theirs.
    pub(crate) fn take(&mut self, input: CoreInput, outbox: &mut Outbox) {
        match input {
            CoreInput::Watch {
                watch,
                provider,
                request,
            } => self.watch(watch, provider, request),
            CoreInput::Unwatch { watch } => self.unwatch(watch, outbox),
            CoreInput::Rerun { watches } => self.rerun(&watches),
            CoreInput::Ran {
                watch,
                run,
                answered,
            } => self.ran(watch, run, answered, outbox),
            _ => {}
        }
    }

    fn watch(&mut self, watch: Watch, provider: u32, request: CallRequest) {
        if self.watched.contains_key(&watch) {
            return;
        }
        self.watched.insert(
            watch,
            Watched {
                provider,
                request,
                run: 0,
                flight: None,
                queued: false,
                dirty: false,
                reads: empty(),
            },
        );
        self.dispatch(watch);
    }

    fn unwatch(&mut self, watch: Watch, outbox: &mut Outbox) {
        let Some(gone) = self.watched.remove(&watch) else {
            return;
        };
        self.readers.delete(watch, &gone.reads);
        outbox.pay(watch);
    }

    /// Moves where `watch` pinned its paginated reads.
    pub(crate) fn pins(&mut self, watch: Watch, pins: Pins) {
        if let Some(entry) = self.watched.get_mut(&watch) {
            entry.request.pins = Some(pins);
        }
    }

    /// The host asks these watches to run again.
    fn rerun(&mut self, watches: &[Watch]) {
        for watch in watches {
            let Some(entry) = self.watched.get_mut(watch) else {
                continue;
            };
            if entry.queued {
                continue;
            }
            if entry.flight.is_some() {
                entry.dirty = true;
            } else {
                self.dispatch(*watch);
            }
        }
    }

    /// Runs the watches of `provider`, or every watch, again: the identity they read as was
    /// admitted or withdrawn, or the store moved to another partition. Answers how many.
    pub(crate) fn reread(&mut self, provider: Option<u32>, _outbox: &mut Outbox) -> u64 {
        let rereads: Vec<Watch> = self
            .watched
            .iter()
            .filter(|(_, entry)| provider.is_none_or(|provider| entry.provider == provider))
            .map(|(watch, _)| *watch)
            .collect();
        self.rerun(&rereads);
        rereads.len() as u64
    }

    /// The runs the core executes now: each leaves the queue.
    pub(crate) fn due(&mut self) -> Vec<Due> {
        let mut due = Vec::new();
        for (watch, entry) in &mut self.watched {
            if std::mem::take(&mut entry.queued) {
                due.push(Due {
                    watch: *watch,
                    run: entry.run,
                    request: entry.request.clone(),
                });
            }
        }
        due
    }

    /// The run `run` of `watch` read `reads`.
    pub(crate) fn read(&mut self, watch: Watch, run: u32, reads: ReadSet) {
        let Some(entry) = self.watched.get_mut(&watch) else {
            return;
        };
        if entry.run != run {
            return;
        }
        if entry.reads != reads {
            self.readers.delete(watch, &entry.reads);
            self.readers.add(watch, &reads);
            entry.reads = reads;
        }
    }

    /// A commit: the watches it reaches run again. Answers the sequence it took, which the
    /// commit's own answer waits behind.
    pub(crate) fn commit(&mut self, change: &WatchChange, outbox: &mut Outbox) -> u64 {
        if change.tables.is_empty() && change.rows.is_empty() {
            return self.version;
        }
        self.reach(change, outbox)
    }

    /// The rows and revisions a remote turn changed. A row of a table some watch scanned or paged
    /// is read back whole, so a write that moves it into a window a watch read reaches that watch;
    /// a change to some collaborative fields travels without one, since it moves none of the
    /// row's keys.
    pub(crate) fn remote(&mut self, events: &[TickEvent], outbox: &mut Outbox) {
        if self.watched.is_empty() {
            return;
        }
        let mut change = WatchChange {
            tables: Vec::new(),
            rows: Vec::new(),
        };
        for event in events {
            match event {
                TickEvent::Row(ChangedRow { table, id, fields }) => {
                    if table == "_storage" {
                        wholesale(&mut change, table);
                    } else if fields.is_empty() {
                        let doc = if self.readers.stabs(table) {
                            let Ok(doc) = self.image(table, id) else {
                                wholesale(&mut change, table);
                                continue;
                            };
                            doc
                        } else {
                            None
                        };
                        change.rows.push(WatchedDoc {
                            table: table.clone(),
                            id: id.clone(),
                            doc,
                            fields: None,
                        });
                    } else {
                        change.rows.push(WatchedDoc {
                            table: table.clone(),
                            id: id.clone(),
                            doc: None,
                            fields: Some(fields.clone()),
                        });
                    }
                }
                TickEvent::Revision(revision) => wholesale(&mut change, &revision.table),
                _ => {}
            }
        }
        if !change.tables.is_empty() || !change.rows.is_empty() {
            self.reach(&change, outbox);
        }
    }

    /// The host ends a run: it answers unless something reached what it had read while it was
    /// out; else it is dropped and runs again.
    fn ran(&mut self, watch: Watch, run: u32, answered: bool, outbox: &mut Outbox) {
        let Some(entry) = self.watched.get_mut(&watch) else {
            return;
        };
        if entry.flight.take_if(|flight| *flight == run).is_none() {
            return;
        }
        let stale = std::mem::take(&mut entry.dirty);
        if stale {
            self.dispatch(watch);
        } else {
            outbox.answer(watch, answered.then_some((run, signed(self.version))));
        }
    }

    /// Queues the watch's query as a new run.
    fn dispatch(&mut self, watch: Watch) {
        let Some(entry) = self.watched.get_mut(&watch) else {
            return;
        };
        entry.run = entry.run.wrapping_add(1);
        entry.dirty = false;
        entry.flight = Some(entry.run);
        entry.queued = true;
    }

    /// Takes a change: every watch it reaches owes an answer for it and runs again. Answers the
    /// sequence it took.
    fn reach(&mut self, change: &WatchChange, outbox: &mut Outbox) -> u64 {
        self.version += 1;
        let at = self.version;
        let mut hit: BTreeSet<Reader> = BTreeSet::new();
        self.readers.reach(change, &mut hit);
        for watch in hit {
            outbox.owe(watch, at);
            let Some(entry) = self.watched.get_mut(&watch) else {
                continue;
            };
            if entry.queued {
                continue;
            }
            if entry.flight.is_some() {
                entry.dirty = true;
            } else {
                self.dispatch(watch);
            }
        }
        at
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

fn wholesale(change: &mut WatchChange, table: &str) {
    if !change.tables.iter().any(|held| held == table) {
        change.tables.push(table.to_owned());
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
