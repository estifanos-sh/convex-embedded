//! The core's reads: every read of the store a host asks for, many to a call, answered in order
//! at the one state the core stands in (sans-IO §2.2, lane P3). A read that fails answers
//! `Failed` and the others still answer.

use std::cell::Cell;

use binding::{Failure, Read, ReadAnswer, ReadCounts, Readings};
use storage::{EmbeddedStore, StorageError};

use crate::calls::Calls;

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

    pub(crate) fn page(&self, page: &binding::Page) {
        self.pages.set(self.pages.get() + 1);
        self.decoded
            .set(self.decoded.get() + page.records.len() as u64);
    }
}

pub(crate) struct Reads<'a> {
    pub(crate) functions: Option<&'a value::Value>,
    pub(crate) store: &'a EmbeddedStore,
    pub(crate) tally: &'a Tally,
    pub(crate) calls: &'a Calls,
}

fn count(value: u64) -> i64 {
    i64::try_from(value).unwrap_or(i64::MAX)
}

impl Reads<'_> {
    #[expect(clippy::too_many_lines, reason = "one arm per declared read")]
    fn one(&self, read: Read<'_>) -> Result<ReadAnswer, Failure> {
        let store = self.store;
        let tally = self.tally;
        Ok(match read {
            Read::Doc {
                table,
                ids,
                merge,
                early,
            } => {
                let page: binding::Page = store
                    .doc()
                    .read(&table, &ids, merge.as_deref(), early == Some(true))?
                    .try_into()?;
                tally.page(&page);
                ReadAnswer::Page { page }
            }
            Read::Rows {
                table,
                ids,
                times,
                merge,
            } => {
                let rows = rows(ids, times)?;
                let page: binding::Page = store.doc().rows(&table, &rows, &merge)?.try_into()?;
                tally.page(&page);
                ReadAnswer::Page { page }
            }
            Read::Names { shape } => ReadAnswer::Names {
                names: store.doc().names(shape)?,
            },
            Read::Held { table, ids, fields } => ReadAnswer::Flags {
                flags: store.doc().held(&table, &ids, &fields)?,
            },
            Read::Version { table, id } => ReadAnswer::Number {
                value: store.doc().version().read(&table, &id)?,
            },
            Read::Page { spec } => {
                let page: binding::Page = store.doc().page().read(&spec.try_into()?)?.try_into()?;
                tally.page(&page);
                ReadAnswer::Page { page }
            }
            Read::Plan { spec } => {
                let plan: binding::PlanPage =
                    store.doc().plan().read(&spec.try_into()?)?.try_into()?;
                tally.page(&plan.page);
                ReadAnswer::Plan { plan }
            }
            Read::Filter { filters, rows } => ReadAnswer::Flags {
                flags: binding::admits(filters, &rows)?,
            },
            Read::Count { spec } => ReadAnswer::Number {
                value: store.doc().count().read(&spec.into())?,
            },
            Read::Search { spec, rows, merge } => {
                let ranked: binding::SearchRanked = store
                    .doc()
                    .search()
                    .read(
                        &spec.try_into()?,
                        usize::try_from(rows).unwrap_or(usize::MAX),
                        merge.as_deref(),
                    )?
                    .try_into()?;
                tally.page(&ranked.page);
                ReadAnswer::Ranked { ranked }
            }
            Read::SearchRows {
                table,
                ids,
                times,
                version,
                merge,
            } => {
                let rows = rows(ids, times)?;
                let page = store
                    .doc()
                    .search()
                    .rows(&table, &rows, version, merge.as_deref())?
                    .map(binding::Page::try_from)
                    .transpose()?;
                if let Some(page) = &page {
                    tally.page(page);
                }
                ReadAnswer::Rows { page }
            }
            Read::Base { table, id } => ReadAnswer::Value {
                value: store.remote().doc().base(&table, &id)?,
            },
            Read::Step => ReadAnswer::Number {
                value: Some(binding::store_step()),
            },
            Read::Field {
                table,
                id,
                field,
                seq,
            } => {
                let seq = u64::try_from(seq).map_err(|_| {
                    Failure::from(StorageError::InvalidArgument(
                        "invalid a field's seq".to_owned(),
                    ))
                })?;
                ReadAnswer::Value {
                    value: store.fields().canonical(&table, &id, &field, seq)?,
                }
            }
            Read::Ahead { places } => ReadAnswer::Flag {
                flag: store.fields().ahead(&binding::places(places))?,
            },
            Read::File { storage_id } => ReadAnswer::File {
                file: store.file().read(&storage_id)?.map(Into::into),
            },
            Read::Files { walk } => ReadAnswer::Files {
                files: store
                    .file()
                    .page(&walk.storage())?
                    .into_iter()
                    .map(Into::into)
                    .collect(),
            },
            Read::Job { job_id } => ReadAnswer::Job {
                job: store
                    .schedule()
                    .read(&job_id)?
                    .map(TryInto::try_into)
                    .transpose()?,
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
            Read::Waiting => ReadAnswer::Flag {
                flag: store.file().waiting()?,
            },
            Read::Stand { stand } => ReadAnswer::Standing {
                serves: self.calls.serves(&stand),
                moves: self.calls.moves(),
                identity: self.calls.identity(),
            },
            Read::Functions => ReadAnswer::Value {
                value: self.functions.cloned(),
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

#[cold]
#[inline(never)]
fn unpaired() -> Failure {
    StorageError::Unsatisfiable("a read of rows names each id with its creation time".to_owned())
        .into()
}

fn rows(ids: Vec<String>, times: Vec<f64>) -> Result<Vec<(String, f64)>, Failure> {
    if ids.len() == times.len() {
        Ok(ids.into_iter().zip(times).collect())
    } else {
        Err(unpaired())
    }
}

impl Readings for Reads<'_> {
    fn read(&self, read: Read<'_>) -> ReadAnswer {
        let tally = self.tally;
        tally.reads.set(tally.reads.get() + 1);
        self.one(read)
            .unwrap_or_else(|Failure(error)| ReadAnswer::Failed { error })
    }
}
