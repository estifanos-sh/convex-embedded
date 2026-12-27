//! docs/spec/storage/layout.md, Keyspaces

use value::{DocId, MutationId, Object};

use super::Keys;
use super::codec::{Field as _, Record, space};
use super::hosted::Hosted;
use super::key::{Fields, Key};
use super::names::Kind;
use super::record::{Record as Columns, Values};
use super::table::Table;
use crate::error::StorageError;
use crate::store::outbox::{Quotes, Waited, Witness};
use crate::types::origin::{allocated_jobs, allocated_write, sealed_images, sealed_write};
use crate::types::push::Push;
use crate::types::write::{Failure, Record as Pended, Uncommitted, Unreleased};
use crate::types::{CommitSeq, Refusal, Rejection, Seals};

pub(crate) type Partition = u64;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Effect {
    Inserted,
    Wrote {
        set: value::Object,
        unset: Box<[Box<str>]>,
        /// docs/spec/sync/keys.yaml, Removed
        held: Option<value::Object>,
    },
    Deleted {
        /// docs/spec/sync/keys.yaml, Removed
        held: Option<value::Object>,
    },
}

impl Effect {
    /// docs/spec/sync/keys.yaml, Removed
    pub(crate) fn hold(&mut self, row: value::Object) {
        match self {
            Self::Inserted => {}
            Self::Wrote { held, .. } | Self::Deleted { held } => *held = Some(row),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Copy {
    Row {
        at: Option<value::Version>,
        row: value::Object,
    },
    Gone {
        at: value::Version,
        last: value::Object,
    },
    Unmade,
}

impl Copy {
    /// docs/spec/sync/pages.yaml, Newer
    pub(crate) fn behind(&self, at: value::Version) -> bool {
        match self {
            Self::Row { at: held, .. } => held.is_none_or(|held| held < at),
            Self::Gone { at: held, .. } => *held < at,
            Self::Unmade => false,
        }
    }
}

const INSERTED: i64 = 0;
const WROTE: i64 = 1;
const DELETED: i64 = 2;
const ROW: i64 = 0;
const GONE: i64 = 1;
const UNMADE: i64 = 2;

impl Record for Effect {
    fn encode(&self, out: &mut Vec<u8>) {
        let columns = Columns::extending(std::mem::take(out));
        let columns = match self {
            Self::Inserted => columns.int(INSERTED),
            Self::Wrote { set, unset, held } => held.iter().fold(
                unset.iter().fold(
                    object(columns.int(WROTE), set).count(unset.len()),
                    |columns, field| columns.text(field),
                ),
                object,
            ),
            Self::Deleted { held } => held.iter().fold(columns.int(DELETED), object),
        };
        *out = columns.into_bytes();
    }

    fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        let effect = match values.int()? {
            INSERTED => Self::Inserted,
            WROTE => {
                let set = fields(&mut values)?;
                let count = values.count()?;
                let unset = (0..count)
                    .map(|_| values.text_ref().map(Box::from))
                    .collect::<Result<_, _>>()?;
                let held = last(&mut values)?;
                Self::Wrote { set, unset, held }
            }
            DELETED => Self::Deleted {
                held: last(&mut values)?,
            },
            _ => return Err(unframed()),
        };
        values.end()?;
        Ok(effect)
    }
}

impl Record for Copy {
    fn encode(&self, out: &mut Vec<u8>) {
        let columns = Columns::extending(std::mem::take(out));
        let columns = match self {
            Self::Row { at, row } => {
                object(columns.int(ROW).opt_int(at.map(value::Version::nanos)), row)
            }
            Self::Gone { at, last } => object(columns.int(GONE).int(at.nanos()), last),
            Self::Unmade => columns.int(UNMADE),
        };
        *out = columns.into_bytes();
    }

    fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        let copy = match values.int()? {
            ROW => Self::Row {
                at: values.opt_int()?.map(value::Version::new),
                row: fields(&mut values)?,
            },
            GONE => Self::Gone {
                at: value::Version::new(values.int()?),
                last: fields(&mut values)?,
            },
            UNMADE => Self::Unmade,
            _ => return Err(unframed()),
        };
        values.end()?;
        Ok(copy)
    }
}

fn object(columns: Columns, object: &value::Object) -> Columns {
    columns.nested(&|columns| {
        columns.written(&|out| value::Value::object(out, object.len(), object.iter()))
    })
}

fn last(values: &mut Values<'_>) -> Result<Option<value::Object>, StorageError> {
    (values.remaining() > 0).then(|| fields(values)).transpose()
}

fn fields(values: &mut Values<'_>) -> Result<value::Object, StorageError> {
    match values.value()? {
        value::Value::Object(object) => Ok(object),
        _ => Err(unframed()),
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unframed() -> StorageError {
    StorageError::corrupt("a write's record", "an unknown shape".to_owned())
}

const PARKED: i64 = 0;
const FORWARDED: i64 = 1;

impl Record for Uncommitted {
    fn encode(&self, out: &mut Vec<u8>) {
        let columns = Columns::extending(std::mem::take(out));
        let columns = match self {
            Self::Parked { laid } => columns
                .int(PARKED)
                .flag(laid.witness.crossed())
                .opt_int(laid.landed),
            Self::Forwarded { barrier, witness } => {
                columns.int(FORWARDED).int(*barrier).flag(witness.crossed())
            }
        };
        *out = columns.into_bytes();
    }

    fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        let call = match values.int()? {
            PARKED => Self::Parked {
                laid: Waited {
                    witness: witness(values.flag()?),
                    landed: values.opt_int()?,
                },
            },
            FORWARDED => Self::Forwarded {
                barrier: values.int()?,
                witness: witness(values.flag()?),
            },
            _ => return Err(unframed()),
        };
        values.end()?;
        Ok(call)
    }
}

const fn witness(crossed: bool) -> Witness {
    if crossed {
        Witness::Crossed
    } else {
        Witness::Uncrossed
    }
}

const QUEUED: i64 = 0;
const REFUSED: i64 = 1;
const CUT: i64 = 2;
const APPLIED: i64 = 3;

impl Unreleased {
    /// docs/spec/principles.yaml, Cost
    pub(crate) fn applied(bytes: &[u8]) -> Result<bool, StorageError> {
        match Values::new(bytes).int()? {
            APPLIED => Ok(true),
            QUEUED | REFUSED | CUT => Ok(false),
            _ => Err(unframed()),
        }
    }
}

impl Record for Unreleased {
    fn encode(&self, out: &mut Vec<u8>) {
        let columns = Columns::extending(std::mem::take(out));
        let columns = match self {
            Self::Queued(record) => write_record(columns.int(QUEUED), record),
            Self::Refused { record, failure } => {
                write_failure(write_record(columns.int(REFUSED), record), failure)
            }
            Self::Applied { at, docs } => write_docs(columns.int(APPLIED).int(at.nanos()), docs),
            Self::Cut { envelope } => columns.int(CUT).bytes(envelope),
        };
        *out = columns.into_bytes();
    }

    fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        let pending = match values.int()? {
            QUEUED => Self::Queued(Box::new(read_record(&mut values)?)),
            REFUSED => Self::Refused {
                record: Box::new(read_record(&mut values)?),
                failure: read_failure(&mut values)?,
            },
            APPLIED => Self::Applied {
                at: value::Version::new(values.int()?),
                docs: read_docs(&mut values)?.into(),
            },
            CUT => Self::Cut {
                envelope: values.bytes()?.into(),
            },
            _ => return Err(unframed()),
        };
        values.end()?;
        Ok(pending)
    }
}

impl Record for Object {
    fn encode(&self, out: &mut Vec<u8>) {
        *out = object(Columns::extending(std::mem::take(out)), self).into_bytes();
    }

    fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        let object = fields(&mut values)?;
        values.end()?;
        Ok(object)
    }
}

fn write_record(columns: Columns, record: &Pended) -> Columns {
    let mut push = value::Writer::new();
    record.push.encode(&mut push);
    let columns = columns
        .bytes(&push.finish())
        .opt_text(record.author.as_deref());
    let columns = write_docs(
        write_docs(write_docs(columns, &record.docs), &record.reads),
        &record.shown,
    );
    let mut seals = value::Writer::new();
    record.seals.write(&mut seals);
    let columns = sealed_write(columns, &record.sealed).bytes(&seals.finish());
    let columns = allocated_write(columns, &record.allocated);
    match record.replayed {
        None => columns.flag(false),
        Some(quotes) => columns.flag(true).flag(quotes.coded()),
    }
}

fn read_record(values: &mut Values<'_>) -> Result<Pended, StorageError> {
    let mut input = value::Reader::new(values.bytes()?);
    let push = Push::decode(&mut input)
        .and_then(|push| input.finish().map(|()| push))
        .map_err(|_| unframed())?;
    let author = values.opt_text()?;
    let docs = read_docs(values)?;
    let reads = read_docs(values)?;
    let shown = read_docs(values)?;
    let sealed = sealed_images(values)?;
    let mut input = value::Reader::new(values.bytes()?);
    let seals = Seals::read(&mut input)
        .and_then(|seals| input.finish().map(|()| seals))
        .map_err(|_| unframed())?;
    let allocated = allocated_jobs(values)?;
    let replayed = if values.flag()? {
        Some(if values.flag()? {
            Quotes::Coded
        } else {
            Quotes::Whole
        })
    } else {
        None
    };
    Ok(Pended {
        push,
        author,
        docs,
        reads,
        shown,
        sealed,
        seals,
        allocated,
        replayed,
    })
}

fn write_failure(columns: Columns, failure: &Failure) -> Columns {
    let rejection = match failure.rejection {
        Rejection::Rejected => 0,
        Rejection::Inadmissible(Refusal::LimitExceeded) => 1,
        Rejection::Reclaimed => 2,
    };
    columns
        .int(rejection)
        .opt_text(failure.reason.as_deref())
        .opt_value(failure.data.as_ref())
}

fn read_failure(values: &mut Values<'_>) -> Result<Failure, StorageError> {
    let rejection = match values.int()? {
        0 => Rejection::Rejected,
        1 => Rejection::Inadmissible(Refusal::LimitExceeded),
        2 => Rejection::Reclaimed,
        _ => return Err(unframed()),
    };
    Ok(Failure {
        rejection,
        reason: values.opt_text()?,
        data: values.opt_value()?,
    })
}

fn write_docs(columns: Columns, docs: &[DocId]) -> Columns {
    docs.iter().fold(columns.count(docs.len()), |columns, doc| {
        columns.bytes(&doc.put(Key::default()).into_bytes())
    })
}

fn read_docs(values: &mut Values<'_>) -> Result<Vec<DocId>, StorageError> {
    let count = values.count()?;
    let mut docs = Vec::with_capacity(count.min(values.remaining()));
    for _ in 0..count {
        docs.push(DocId::take(&mut Fields::new(values.bytes()?, 0)).ok_or_else(unframed)?);
    }
    Ok(docs)
}

impl Keys<'_> {
    /// docs/spec/principles.yaml, Cost
    pub(crate) fn applied_at(&self, key: &(Partition, CommitSeq)) -> Result<bool, StorageError> {
        let applied = self.decoded(
            key.put(self.table(Table::PendingWrites)),
            Unreleased::applied,
        )?;
        Ok(applied.unwrap_or(false))
    }

    /// docs/spec/storage/ids.md, Spelled
    pub(crate) fn doc_names(&self, doc: DocId) -> Result<(String, String), StorageError> {
        let mut id = String::new();
        let table = self.doc_spell(doc, &mut id)?;
        Ok((table, id))
    }

    /// docs/spec/storage/ids.md, Spelled
    pub(crate) fn doc_spell(&self, doc: DocId, out: &mut String) -> Result<String, StorageError> {
        let table = self.named(Kind::Table, u64::from(doc.table.ordinal()))?;
        match doc.row {
            value::RowKey::Minted(bits) => value::Minted {
                table: &table,
                bits,
            }
            .push(out),
            value::RowKey::Hosted { number, internal } => Hosted {
                table: number,
                internal,
            }
            .push(out),
        }
        Ok(table)
    }
}

space!(PendingWrites = Table::PendingWrites, (Partition, CommitSeq) => Unreleased);
space!(Uncarried = Table::Uncarried, (Partition, DocId) => ());
space!(UncommittedCalls = Table::Uncommitted, (Partition, MutationId) => Uncommitted);
space!(PendingByDoc = Table::PendingByDoc, (Partition, DocId, CommitSeq) => Effect);
space!(Copies = Table::Copies, (Partition, DocId) => Copy);
space!(QueuedBases = Table::QueuedBases, (Partition, DocId) => Object);
