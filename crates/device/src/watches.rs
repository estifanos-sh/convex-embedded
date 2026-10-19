//! The watched queries: which commit reaches which watch, which watch owes a run, and the order
//! the answers to a commit leave in (sans-IO §2.4). A watch's query runs on its host until
//! handlers move into the core: the core hands the host a run (`Rerun`), takes its reads back
//! (`Ran`), and releases the answer through the outbox, behind which the commit's own `Settle`
//! waits.

mod intervals;
mod order;
mod readers;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use binding::{CoreEffect, CoreInput, ReadSet, Running, WatchChange, WatchedDoc};
use remote::{ChangedRow, TickEvent};
use storage::EmbeddedStore;

use crate::outbox::Outbox;

use self::readers::{Reader, Readers};

type Watch = u32;

struct Watched {
    /// The token provider whose identity the watch reads as; zero for the store's own.
    provider: u32,
    run: u32,
    /// The run out with the host.
    flight: Option<u32>,
    /// The host asked for another run while this one was out, or a commit reached what it has
    /// read so far.
    dirty: bool,
    reads: ReadSet,
}

pub(crate) struct Watches {
    store: Arc<EmbeddedStore>,
    /// The commit sequence: how many changes have reached the watches.
    version: u64,
    watched: BTreeMap<Watch, Watched>,
    readers: Readers,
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
            out: BTreeSet::new(),
        }
    }

    /// Takes one of the host's inputs that concerns the watches; any other is not theirs.
    pub(crate) fn take(&mut self, input: CoreInput, outbox: &mut Outbox) {
        match input {
            CoreInput::Watch { watch, provider } => self.watch(watch, provider, outbox),
            CoreInput::Unwatch { watch } => self.unwatch(watch, outbox),
            CoreInput::Rerun { watches } => self.rerun(&watches, outbox),
            CoreInput::Ran {
                watch,
                run,
                reads,
                answered,
            } => self.ran(watch, run, reads, answered, outbox),
            CoreInput::Commit {
                call,
                change,
                running,
            } => self.commit(call, &change, &running, outbox),
            _ => {}
        }
    }

    fn watch(&mut self, watch: Watch, provider: u32, outbox: &mut Outbox) {
        if self.watched.contains_key(&watch) {
            return;
        }
        self.watched.insert(
            watch,
            Watched {
                provider,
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

    /// Runs the watches of `provider`, or every watch, again: the identity they read as was
    /// admitted or withdrawn, or the store moved to another partition. Answers how many.
    pub(crate) fn reread(&mut self, provider: Option<u32>, outbox: &mut Outbox) -> u64 {
        let rereads: Vec<Watch> = self
            .watched
            .iter()
            .filter(|(_, entry)| provider.is_none_or(|provider| entry.provider == provider))
            .map(|(watch, _)| *watch)
            .collect();
        self.rerun(&rereads, outbox);
        rereads.len() as u64
    }

    /// A commit of the host's: the watches it reaches run again, and its call is answered once
    /// every one of them has answered. A run out is reached by what it has read so far, which the
    /// host reports: a read it makes after the commit sees it.
    fn commit(
        &mut self,
        call: u32,
        change: &WatchChange,
        running: &[Running],
        outbox: &mut Outbox,
    ) {
        let at = if change.tables.is_empty() && change.rows.is_empty() {
            self.version
        } else {
            self.reach(change, Some(running), outbox)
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
            self.reach(&change, None, outbox);
        }
    }

    /// A run ends: its reads replace the watch's, and it answers unless something reached what
    /// it had read while it ran; else it is dropped and runs again.
    fn ran(&mut self, watch: Watch, run: u32, reads: ReadSet, answered: bool, outbox: &mut Outbox) {
        let Some(entry) = self.watched.get_mut(&watch) else {
            return;
        };
        if entry.flight.take_if(|flight| *flight == run).is_none() {
            return;
        }
        self.out.remove(&watch);
        let stale = std::mem::take(&mut entry.dirty);
        if entry.reads != reads {
            self.readers.delete(watch, &entry.reads);
            self.readers.add(watch, &reads);
            entry.reads = reads;
        }
        if stale {
            self.dispatch(watch, outbox);
        } else {
            outbox.answer(watch, answered.then_some((run, signed(self.version))));
        }
    }

    /// Runs the watch's query as a new run.
    fn dispatch(&mut self, watch: Watch, outbox: &mut Outbox) {
        let Some(entry) = self.watched.get_mut(&watch) else {
            return;
        };
        entry.run = entry.run.wrapping_add(1);
        entry.dirty = false;
        entry.flight = Some(entry.run);
        self.out.insert(watch);
        outbox.effect(&CoreEffect::Rerun {
            watch,
            run: entry.run,
        });
    }

    /// Takes a change: every watch it reaches owes an answer for it and runs again. A watch with
    /// a run out is reached by what that run has read so far, as the host reported it with a
    /// commit (`running`); a change with no report, a remote turn's, reaches every run out, whose
    /// reads are not known. Answers the sequence it took.
    fn reach(
        &mut self,
        change: &WatchChange,
        running: Option<&[Running]>,
        outbox: &mut Outbox,
    ) -> u64 {
        self.version += 1;
        let at = self.version;
        let mut hit: BTreeSet<Reader> = BTreeSet::new();
        self.readers.reach(change, &mut hit);
        let mut met: BTreeSet<Reader> = BTreeSet::new();
        match running {
            None => met.clone_from(&self.out),
            Some(running) if !self.out.is_empty() => {
                let mut read = Readers::default();
                for run in running {
                    if self.out.contains(&run.watch) {
                        read.add(run.watch, &run.reads);
                    }
                }
                read.reach(change, &mut met);
            }
            Some(_) => {}
        }
        for watch in met {
            outbox.owe(watch, at);
            if let Some(entry) = self.watched.get_mut(&watch) {
                entry.dirty = true;
            }
        }
        for watch in hit {
            if self.out.contains(&watch) {
                continue;
            }
            outbox.owe(watch, at);
            self.dispatch(watch, outbox);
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
