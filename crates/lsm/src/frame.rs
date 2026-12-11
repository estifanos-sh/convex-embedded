//! docs/spec/storage/lsm.yaml, Batched

use std::sync::Arc;

use crate::Error;
use crate::segment::{Entries, Keyed};
use crate::version::{Copied, Copies};

/// docs/spec/storage/lsm.yaml, Journaled
pub(crate) const HEADER: usize = 20;
const WRITE: u8 = 1;
const DELETE: u8 = 2;
const RANGE: u8 = 3;

/// docs/spec/storage/lsm.yaml, Batched; docs/spec/storage/segments.md, Lengths
struct Field {
    most: usize,
    what: &'static str,
    bound: &'static str,
}

const KEY: Field = Field {
    most: 1 << 24,
    what: "a key",
    bound: "2^24 bytes",
};
const VALUE: Field = Field {
    most: 1 << 31,
    what: "a value",
    bound: "2^31 bytes",
};

/// docs/spec/storage/lsm.yaml, Batched
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Op<'a> {
    Write(&'a [u8], &'a [u8]),
    Delete(&'a [u8]),
    /// docs/spec/storage/lsm.yaml, Batched
    Range(&'a [u8], &'a [u8]),
}

/// docs/spec/storage/lsm.yaml, Batched
#[derive(Clone, Copy)]
pub(crate) enum Framed<'a> {
    Write(&'a [u8], &'a [u8]),
    Delete(&'a [u8]),
    Range(&'a [u8], &'a [u8]),
}

/// docs/spec/storage/lsm.yaml, Batched
pub(crate) const fn width(value: usize) -> usize {
    value::Writer::width(value as u64)
}

pub(crate) fn varint(out: &mut Vec<u8>, value: usize) {
    value::Writer::varint(out, value as u64);
}

/// docs/spec/storage/lsm.yaml, Scanned
pub(crate) enum Item<'a> {
    Borrowed(&'a [u8], Option<&'a [u8]>),
    Copied(Arc<Copied>, Option<&'a [u8]>),
    Block(Arc<Keyed>, usize),
}

impl Item<'_> {
    pub(crate) fn key(&self) -> &[u8] {
        match self {
            Self::Borrowed(key, _) => key,
            Self::Copied(copied, _) => &copied.key,
            Self::Block(block, at) => block.key(*at),
        }
    }

    /// docs/spec/storage/lsm.yaml, Scanned
    pub(crate) fn value(&self) -> Option<&[u8]> {
        match self {
            Self::Borrowed(_, value) | Self::Copied(_, value) => *value,
            Self::Block(block, at) => block.value(*at),
        }
    }
}

/// docs/spec/storage/lsm.yaml, Scanned
pub(crate) enum Source<'a> {
    Empty,
    /// docs/spec/storage/lsm.yaml, Scanned
    Overlay(crate::staged::Overlay<'a>),
    Mem(Copies<'a>),
    Segment(Entries<'a>),
}

impl<'a> Source<'a> {
    /// docs/spec/storage/lsm.yaml, Scanned
    pub(crate) fn seek(&mut self, key: &'a [u8]) {
        if let Self::Segment(entries) = self {
            entries.seek(key);
        }
    }

    /// docs/spec/storage/segments.md, Partitions
    pub(crate) fn floor(&self) -> Option<&'a [u8]> {
        match self {
            Self::Segment(entries) => Some(entries.floor()),
            Self::Empty | Self::Overlay(_) | Self::Mem(_) => None,
        }
    }
}

impl<'a> Iterator for Source<'a> {
    type Item = Result<Item<'a>, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Self::Empty => None,
            Self::Overlay(overlay) => overlay.next(),
            Self::Mem(copies) => copies.next(),
            Self::Segment(entries) => entries.next(),
        }
    }
}

/// docs/spec/storage/lsm.yaml, Batched; docs/spec/storage/segments.md, Lengths
pub(crate) fn size<'a>(ops: impl Iterator<Item = Op<'a>>) -> Result<usize, Error> {
    let mut size = 0usize;
    for op in ops {
        size = size.saturating_add(match op {
            Op::Write(key, value) => 1 + KEY.take(key)? + VALUE.take(value)?,
            Op::Range(lower, upper) => 1 + KEY.take(lower)? + KEY.take(upper)?,
            Op::Delete(key) => 1 + KEY.take(key)?,
        });
    }
    if u32::try_from(size).is_err() {
        return Err(Error::limit("a commit", "4 GiB"));
    }
    Ok(size)
}

impl Field {
    /// docs/spec/storage/lsm.yaml, Batched
    fn take(&self, field: &[u8]) -> Result<usize, Error> {
        if field.len() >= self.most {
            return Err(Error::limit(self.what, self.bound));
        }
        Ok(width(field.len()) + field.len())
    }
}

/// docs/spec/storage/lsm.yaml, Batched
pub(crate) fn head<'a>(out: &mut Vec<u8>, op: Op<'a>) -> Option<&'a [u8]> {
    let (kind, key, second) = match op {
        Op::Write(key, value) => (WRITE, key, Some(value)),
        Op::Delete(key) => (DELETE, key, None),
        Op::Range(lower, upper) => (RANGE, lower, Some(upper)),
    };
    out.push(kind);
    varint(out, key.len());
    out.extend_from_slice(key);
    let second = second?;
    varint(out, second.len());
    Some(second)
}

/// docs/spec/storage/lsm.yaml, Batched
pub(crate) fn ops(payload: &[u8]) -> Result<Vec<Framed<'_>>, Error> {
    let mut out = Vec::new();
    let mut payload = value::Lax::new(payload);
    let short = || Error::corrupt("log frame", "truncated field");
    while let Some(&[kind]) = payload.take(1) {
        let key = payload.field().ok_or_else(short)?;
        let op = match kind {
            WRITE => Framed::Write(key, payload.field().ok_or_else(short)?),
            RANGE => Framed::Range(key, payload.field().ok_or_else(short)?),
            DELETE => Framed::Delete(key),
            _ => {
                return Err(Error::corrupt(
                    "log frame",
                    format!("operation kind {kind}"),
                ));
            }
        };
        out.push(op);
    }
    Ok(out)
}

/// docs/spec/storage/lsm.yaml, Batched
pub(crate) fn take(bytes: &[u8]) -> Result<(&[u8], &[u8]), Error> {
    let short = || Error::corrupt("record", "truncated field");
    let (size, rest) = bytes.split_first_chunk::<4>().ok_or_else(short)?;
    let size = usize::try_from(u32::from_le_bytes(*size)).map_err(|_| short())?;
    rest.split_at_checked(size).ok_or_else(short)
}

/// docs/spec/storage/segments.md, Lengths
pub(crate) fn length(size: usize) -> u32 {
    u32::try_from(size).unwrap_or(u32::MAX)
}
