//! docs/spec/storage/outbox.md, Records

use super::Probe;
use super::base::Based;
use super::base::unbased;
use super::file::AROUND;
use super::file::HEAD;
use super::file::MARK;
use super::file::PIECE;
use super::file::Reader;
use super::file::Writer;
use super::frame::Called;
use super::frame::id_read;
use super::frame::id_write;
use super::io;
use super::item::Item;
use super::unreadable;
use crate::error::StorageError;
use std::borrow::Cow;
use value::Value;

/// docs/spec/storage/outbox.md, Records
pub(super) const SETTLED: u8 = 3;
pub(super) const BOUND: u8 = 4;
pub(super) const KEPT: u8 = 5;
/// docs/spec/storage/migration.md, Policy
pub(super) const CUT: u8 = 6;
/// docs/spec/storage/outbox.md, Coded
pub(super) const CODED: u8 = 7;
/// docs/spec/storage/outbox.md, Base
pub(super) const BASED: u8 = 8;
/// docs/spec/storage/outbox.md, Kept
pub(super) const ITEM: u8 = 9;
/// docs/spec/storage/outbox.md, Batch
pub(super) fn unpacked(packed: &[u8]) -> Result<Vec<u8>, StorageError> {
    let (block, size) = packed
        .split_last_chunk::<4>()
        .ok_or_else(|| unreadable("a batch lacks its length"))?;
    lsm::unpack(block, u32::from_be_bytes(*size) as usize).map_err(io)
}

/// docs/spec/storage/outbox.md, Records
const PRIVATE: u8 = 0x80;
/// docs/spec/storage/outbox.md, Batch
pub(super) const STORE: u8 = 0x80;
pub(super) const BATCH: u8 = 0x81;
/// docs/spec/storage/outbox.md, Records
pub(super) const RECORD: usize = 5;

/// docs/spec/storage/outbox.md, Records
pub(super) enum Record<'a> {
    Plain(Plain<'a>),
    /// docs/spec/storage/outbox.md, Coded
    Coded {
        id: String,
        identity: &'a str,
        body: &'a [u8],
    },
    /// docs/spec/storage/outbox.md, Base
    Based {
        identity: &'a str,
        table: &'a str,
        key: String,
    },
    Store([u8; 16]),
    Batch {
        sequence: u64,
        synced: u64,
        ops: &'a [u8],
    },
    /// docs/spec/storage/outbox.md, Kept
    Items(Vec<Row>),
}

/// docs/spec/storage/outbox.md, Records, Incompatible
pub(super) fn records(payload: &[u8]) -> Result<Vec<(Record<'_>, usize, usize)>, StorageError> {
    let mut out: Vec<(Record<'_>, usize, usize)> = Vec::new();
    let mut unnamed: Vec<usize> = Vec::new();
    let mut at = MARK;
    while at < payload.len() {
        let Some(&[kind, a, b, c, d]) = payload.get(at..at + RECORD) else {
            return Err(unreadable("a record's head is cut short"));
        };
        let size = u32::from_be_bytes([a, b, c, d]) as usize;
        let from = at + RECORD;
        let body = payload
            .get(from..from.saturating_add(size))
            .ok_or_else(|| unreadable("a record is cut short"))?;
        at = from + size;
        let record = match kind {
            SETTLED..=CUT => Record::Plain(Plain::decode(kind, body)?),
            CODED => {
                let (id, identity) = Called::head(body)?;
                // docs/spec/storage/outbox.md, Base
                for base in std::mem::take(&mut unnamed) {
                    Probe::naming();
                    if let Some((
                        Record::Based {
                            identity: named, ..
                        },
                        ..,
                    )) = out.get_mut(base)
                    {
                        *named = identity;
                    }
                }
                Record::Coded { id, identity, body }
            }
            BASED => {
                let (identity, table, key) = Based::head(body)?;
                if identity.is_none() {
                    unnamed.push(out.len());
                }
                Record::Based {
                    identity: identity.unwrap_or_default(),
                    table,
                    key,
                }
            }
            ITEM => Record::Items(Item::keys(body)?),
            STORE => Record::Store(
                body.try_into()
                    .map_err(|_| unreadable("a store record is not 16 bytes"))?,
            ),
            BATCH => {
                let (sequence, rest) = body
                    .split_first_chunk::<8>()
                    .ok_or_else(|| unreadable("a batch lacks its marks"))?;
                let (synced, ops) = rest
                    .split_first_chunk::<8>()
                    .ok_or_else(|| unreadable("a batch lacks its marks"))?;
                Record::Batch {
                    sequence: u64::from_be_bytes(*sequence),
                    synced: u64::from_be_bytes(*synced),
                    ops,
                }
            }
            kind if kind >= PRIVATE => continue,
            _ => return Err(unreadable("a record of a kind this version does not hold")),
        };
        out.push((record, from, size));
    }
    if !unnamed.is_empty() {
        return Err(unbased());
    }
    Ok(out)
}

#[derive(Clone, Copy)]
pub(super) struct Spot {
    pub(super) at: u64,
    pub(super) length: u64,
    pub(super) from: usize,
    pub(super) size: usize,
    pub(super) weight: u64,
}

/// docs/spec/runtime/tabs.yaml, Receipt
#[derive(Clone)]
pub struct Receipt {
    pub(crate) owner: String,
    pub(crate) mutation: String,
    pub(crate) result: Value,
}

pub(crate) type Row = (String, String, String);

#[derive(Clone)]
pub struct Run {
    pub(super) identity: String,
    pub at: u64,
    pub length: u64,
}

/// docs/spec/storage/outbox.md, Shelved
#[derive(Clone, Default)]
pub struct Kept {
    pub file: usize,
    pub runs: Vec<Run>,
}

impl Kept {
    /// docs/spec/storage/outbox.md, Compact
    pub(super) const fn names(&self, file: usize) -> bool {
        file == self.file && !self.runs.is_empty()
    }

    pub(super) const fn any(&self) -> bool {
        !self.runs.is_empty()
    }
}

/// docs/spec/storage/outbox.md, Records
pub(super) enum Plain<'a> {
    Settled(Cow<'a, [String]>),
    Bound {
        identity: Cow<'a, str>,
        pairs: Cow<'a, [(String, String)]>,
    },
    Kept(Cow<'a, Kept>),
    Cut(Cow<'a, str>),
}

impl Plain<'_> {
    pub(super) const fn kind(&self) -> u8 {
        match self {
            Self::Settled(_) => SETTLED,
            Self::Bound { .. } => BOUND,
            Self::Kept(_) => KEPT,
            Self::Cut(_) => CUT,
        }
    }

    pub(super) fn payload(&self, out: &mut Vec<u8>) {
        let mut writer = value::Writer::extending(std::mem::take(out));
        match self {
            Self::Cut(id) => id_write(&mut writer, id),
            Self::Settled(ids) => {
                settled_write(&mut writer, ids.len(), &mut ids.iter().map(String::as_str));
            }
            Self::Bound { identity, pairs } => {
                writer.str(identity);
                writer.count(pairs.len());
                for (from, to) in pairs.iter() {
                    writer.str(from);
                    writer.str(to);
                }
            }
            Self::Kept(kept) => {
                writer.u64(kept.file as u64);
                writer.count(kept.runs.len());
                for run in &kept.runs {
                    writer.str(&run.identity);
                    writer.u64(run.at);
                    writer.u64(run.length);
                }
            }
        }
        *out = writer.finish();
    }
}

pub(super) fn settled_write(
    out: &mut value::Writer,
    count: usize,
    ids: &mut dyn Iterator<Item = &str>,
) {
    out.count(count);
    for id in ids {
        id_write(out, id);
    }
}

impl Plain<'_> {
    pub(super) fn decode(kind: u8, body: &[u8]) -> Result<Plain<'static>, StorageError> {
        let mut input = value::Reader::new(body);
        let mut read = || -> Result<Plain<'static>, value::Refusal> {
            let plain = match kind {
                SETTLED => Plain::Settled(Cow::Owned(
                    (0..input.count()?)
                        .map(|_| id_read(&mut input))
                        .collect::<Result<_, _>>()?,
                )),
                CUT => Plain::Cut(Cow::Owned(id_read(&mut input)?)),
                BOUND => Plain::Bound {
                    identity: Cow::Owned(input.str()?),
                    pairs: Cow::Owned(
                        (0..input.count()?)
                            .map(|_| Ok((input.str()?, input.str()?)))
                            .collect::<Result<_, value::Refusal>>()?,
                    ),
                },
                _ => {
                    let file = usize::from(input.tag(2)? != 0);
                    let runs = (0..input.count()?)
                        .map(|_| {
                            Ok(Run {
                                identity: input.str()?,
                                at: input.u64()?,
                                length: input.u64()?,
                            })
                        })
                        .collect::<Result<_, value::Refusal>>()?;
                    Plain::Kept(Cow::Owned(Kept { file, runs }))
                }
            };
            input.finish()?;
            Ok(plain)
        };
        read().map_err(|_| unreadable("a record's body is not its kind's"))
    }
}

pub(super) fn extend(runs: &mut Vec<Run>, identity: &str, at: u64, length: u64) {
    if length == 0 {
        return;
    }
    if let Some(last) = runs.last_mut()
        && last.identity == identity
        && last.at + last.length == at
    {
        last.length += length;
        return;
    }
    runs.push(Run {
        identity: identity.to_owned(),
        at,
        length,
    });
}

/// docs/spec/storage/outbox.md, Damaged
pub(super) fn sorted(runs: &mut [Run]) {
    runs.sort_unstable_by(|one, two| (&one.identity, one.at).cmp(&(&two.identity, two.at)));
}

/// docs/spec/storage/outbox.md, Frame, Damaged
pub(super) fn copy(
    reader: &mut Reader,
    source: &dyn lsm::File,
    runs: &[Run],
    writer: &mut Writer<'_>,
    into: u8,
    piece: &mut Vec<u8>,
    moved: &mut Vec<Run>,
) -> Result<Result<(), StorageError>, StorageError> {
    let (lead, around) = (HEAD, AROUND);
    for run in runs {
        let begin = writer.end();
        reader.seek(run.at, run.at + run.length);
        while reader.at() < reader.limit {
            let at = reader.at();
            match reader.frame() {
                Ok(Some(frame)) => {
                    writer.laid(frame.payload(), &[])?;
                    continue;
                }
                Ok(None) => {}
                Err(error) => return Ok(Err(error)),
            }
            let held = match reader.pass() {
                Ok(held) => held,
                Err(error) => return Ok(Err(error)),
            };
            if !held {
                reader.end_run();
            }
            let length = usize::try_from(reader.at() - at).unwrap_or(usize::MAX);
            let mut carried = Vec::with_capacity(1);
            if held {
                carried.push((at + lead as u64, length - around));
            } else {
                let mut done = 0;
                while done < length {
                    let take = (length - done).min(PIECE);
                    carried.push((at + done as u64, take));
                    done += take;
                }
            }
            for (from, length) in carried {
                if let Err(error) = writer.carried(into, source, from, length, piece)? {
                    return Ok(Err(error));
                }
            }
        }
        writer.flush()?;
        extend(moved, &run.identity, begin, writer.end() - begin);
    }
    Ok(Ok(()))
}

pub(super) fn subtract(run: Run, restored: &[(u64, u64)], out: &mut Vec<Run>) {
    let end = run.at + run.length;
    let first = restored.partition_point(|&(at, _)| at < run.at);
    let mut cursor = run.at;
    for &(at, length) in restored[first..].iter().take_while(|&&(at, _)| at < end) {
        if at > cursor {
            out.push(Run {
                identity: run.identity.clone(),
                at: cursor,
                length: at - cursor,
            });
        }
        cursor = cursor.max(at + length);
    }
    if cursor < end {
        out.push(Run {
            identity: run.identity,
            at: cursor,
            length: end - cursor,
        });
    }
}
