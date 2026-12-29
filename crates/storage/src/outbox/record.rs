//! docs/spec/storage/outbox.md, Records

use super::Probe;
use super::base::Based;
use super::base::unbased;
use super::file::MARK;
use super::frame::Called;
use super::frame::id_read;
use super::frame::id_write;
use super::io;
use super::unreadable;
use crate::error::StorageError;
use std::borrow::Cow;
use value::Value;

/// docs/spec/storage/outbox.md, Records
pub(super) const SETTLED: u8 = 3;
pub(super) const BOUND: u8 = 4;
/// docs/spec/storage/migration.md, Policy
pub(super) const CUT: u8 = 6;
/// docs/spec/storage/outbox.md, Coded
pub(super) const CODED: u8 = 7;
/// docs/spec/storage/outbox.md, Base
pub(super) const BASED: u8 = 8;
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
            SETTLED | BOUND | CUT => Record::Plain(Plain::decode(kind, body)?),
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

/// docs/spec/storage/outbox.md, Records
pub(super) enum Plain<'a> {
    Settled(Cow<'a, [String]>),
    Bound {
        identity: Cow<'a, str>,
        pairs: Cow<'a, [(String, String)]>,
    },
    Cut(Cow<'a, str>),
}

impl Plain<'_> {
    pub(super) const fn kind(&self) -> u8 {
        match self {
            Self::Settled(_) => SETTLED,
            Self::Bound { .. } => BOUND,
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
                _ => Plain::Bound {
                    identity: Cow::Owned(input.str()?),
                    pairs: Cow::Owned(
                        (0..input.count()?)
                            .map(|_| Ok((input.str()?, input.str()?)))
                            .collect::<Result<_, value::Refusal>>()?,
                    ),
                },
            };
            input.finish()?;
            Ok(plain)
        };
        read().map_err(|_| unreadable("a record's body is not its kind's"))
    }
}
