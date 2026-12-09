//! The core's reads: every read of the store a host asks for, many to a call, answered in order
//! at the one state the core stands in. A read that fails answers
//! `Failed` and the others still answer.

use std::cell::Cell;

use binding::{Failure, Read, ReadAnswer, ReadCounts, Readings};
use storage::EmbeddedStore;

use crate::calls::Calls;
use crate::handlers::Handlers;

/// What the core's reads cost so far, as plain integers the bench reads.
#[derive(Default)]
pub(crate) struct Tally {
    reads: Cell<u64>,
    pages: Cell<u64>,
    decoded: Cell<u64>,
    rereads: Cell<u64>,
}

impl Tally {
    /// Watches run again because an identity was admitted, withdrawn, or the store moved.
    pub(crate) fn reread(&self, count: u64) {
        self.rereads.set(self.rereads.get() + count);
    }

    pub(crate) fn page(&self, rows: usize) {
        self.pages.set(self.pages.get() + 1);
        self.decoded.set(self.decoded.get() + rows as u64);
    }
}

pub(crate) struct Reads<'a> {
    pub(crate) handlers: Option<&'a Handlers>,
    pub(crate) store: &'a EmbeddedStore,
    pub(crate) tally: &'a Tally,
    pub(crate) calls: &'a Calls,
}

fn count(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

impl Reads<'_> {
    fn one(&self, read: Read) -> Result<ReadAnswer, Failure> {
        let store = self.store;
        let tally = self.tally;
        Ok(match read {
            Read::Page { spec } => {
                let page = store.doc().page().read(&spec.try_into()?)?;
                tally.page(page.0.len());
                page.try_into()?
            }
            Read::File { storage_id } => ReadAnswer::File {
                file: store.file().read(&storage_id)?.map(Into::into),
            },
            Read::Jobs { walk } => ReadAnswer::Jobs {
                jobs: store
                    .schedule()
                    .page(&walk.storage())?
                    .into_iter()
                    .map(TryInto::try_into)
                    .collect::<Result<_, Failure>>()?,
            },
            Read::Uploads { after, limit } => ReadAnswer::Uploads {
                uploads: store
                    .upload()
                    .page(after.as_deref(), limit as usize)?
                    .into_iter()
                    .map(Into::into)
                    .collect(),
            },
            Read::Stand { stand } => ReadAnswer::Stood {
                serves: self.calls.serves(&stand),
                moves: self.calls.moves(),
                identity: self.calls.identity(),
            },
            Read::Functions => ReadAnswer::Value {
                value: self.handlers.map(Handlers::functions),
            },
            Read::Counts => {
                let engine = store.maintenance().counters();
                ReadAnswer::Counts {
                    counts: ReadCounts {
                        reads: count(tally.reads.get()),
                        pages: count(tally.pages.get()),
                        decoded: count(tally.decoded.get()),
                        operations: count(engine.operations),
                        steps: count(engine.steps),
                        hits: count(engine.hits),
                        misses: count(engine.misses),
                        rereads: count(tally.rereads.get()),
                    },
                }
            }
        })
    }
}

impl Readings for Reads<'_> {
    fn read(&self, read: Read) -> ReadAnswer {
        let tally = self.tally;
        tally.reads.set(tally.reads.get() + 1);
        self.one(read)
            .unwrap_or_else(|failure| ReadAnswer::Failed { failure })
    }
}
