//! docs/spec/storage/layout.md, Keyspaces

use value::{DocId, QueryKey};

use super::codec::{Field, Record, space};
use super::key::{Fields, Key};
use super::record::{Record as Columns, Values};
use super::table::Table;
use super::writes::Partition;
use crate::error::StorageError;
use crate::types::Unreturned;
use crate::types::page::{Body, Failure, Member, Page, Paged, Request};

const RESULT: i64 = 0;
const FAILED: i64 = 1;
const SCAN: i64 = 0;
const UNIQUE: i64 = 1;
const BOTH: i64 = 2;

const fn mark(withheld: Unreturned) -> i64 {
    match withheld {
        Unreturned::Scan => SCAN,
        Unreturned::Unique => UNIQUE,
        Unreturned::Both => BOTH,
    }
}

fn unmark(mark: i64) -> Result<Unreturned, StorageError> {
    match mark {
        SCAN => Ok(Unreturned::Scan),
        UNIQUE => Ok(Unreturned::Unique),
        BOTH => Ok(Unreturned::Both),
        _ => Err(unframed()),
    }
}

fn member(columns: Columns, member: &Member) -> Columns {
    let columns = columns.bytes(member.doc.put(Key::default()).as_bytes());
    match &member.keys {
        None => columns.flag(false),
        Some(keys) => keys
            .iter()
            .fold(columns.flag(true).count(keys.len()), |columns, key| {
                columns.text(key)
            }),
    }
}

fn unmember(values: &mut Values<'_>) -> Result<Member, StorageError> {
    let doc = DocId::take(&mut Fields::new(values.bytes()?, 0)).ok_or_else(unframed)?;
    let keys = if values.flag()? {
        let count = values.count()?;
        Some(
            (0..count)
                .map(|_| values.text_ref().map(Box::from))
                .collect::<Result<_, _>>()?,
        )
    } else {
        None
    };
    Ok(Member { doc, keys })
}

impl Record for Page {
    fn encode(&self, out: &mut Vec<u8>) {
        let Request { path, args, paged } = &self.request;
        let columns = Columns::extending(std::mem::take(out))
            .text(path)
            .value(args);
        let columns = match paged {
            None => columns.flag(false),
            Some(Paged {
                entry,
                position,
                journal,
            }) => columns
                .flag(true)
                .bytes(entry.as_bytes())
                .int(i64::from(*position))
                .opt_text(journal.as_deref()),
        };
        let columns = columns.int(self.landed.nanos());
        let columns = match &self.body {
            Body::Result {
                shape,
                docs,
                withheld,
            } => docs.iter().fold(
                columns
                    .int(RESULT)
                    .value(shape)
                    .opt_int(withheld.map(mark))
                    .count(docs.len()),
                member,
            ),
            Body::Failed(Failure {
                message,
                code,
                refusal,
                data,
            }) => columns
                .int(FAILED)
                .text(message)
                .opt_text(code.as_deref())
                .opt_text(refusal.as_deref())
                .opt_value(data.as_ref()),
        };
        *out = columns.into_bytes();
    }

    fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        let path = values.text_ref()?.into();
        let args = values.value()?;
        let paged = if values.flag()? {
            let entry = <[u8; 32]>::try_from(values.bytes()?).map_err(|_| unframed())?;
            let position = u32::try_from(values.int()?).map_err(|_| unframed())?;
            Some(Paged {
                entry: QueryKey::from_digest(entry),
                position,
                journal: values.opt_text()?.map(Into::into),
            })
        } else {
            None
        };
        let landed = value::Version::new(values.int()?);
        let body = match values.int()? {
            RESULT => {
                let shape = values.value()?;
                let withheld = values.opt_int()?.map(unmark).transpose()?;
                let count = values.count()?;
                let docs = (0..count)
                    .map(|_| unmember(&mut values))
                    .collect::<Result<_, _>>()?;
                Body::Result {
                    shape,
                    docs,
                    withheld,
                }
            }
            FAILED => Body::Failed(Failure {
                message: values.text_ref()?.into(),
                code: values.opt_text()?.map(Into::into),
                refusal: values.opt_text()?.map(Into::into),
                data: values.opt_value()?,
            }),
            _ => return Err(unframed()),
        };
        values.end()?;
        Ok(Self {
            request: Request { path, args, paged },
            landed,
            body,
        })
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unframed() -> StorageError {
    StorageError::corrupt("a page's record", "an unknown shape".to_owned())
}

space!(Pages = Table::Pages, (Partition, QueryKey) => Page);
space!(PagesByDoc = Table::PagesByDoc, (Partition, DocId, QueryKey) => ());
