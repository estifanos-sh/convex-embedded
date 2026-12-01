//! A commit's batch: its operations, each `[kind u8][key length varint][key]` and, for a write,
//! `[value length varint][value]`, which the journal frames and seals beside the calls the commit
//! wrote (docs/spec/storage/outbox.md, Batch).

use std::sync::Arc;

use crate::Error;
use crate::segment::{Entries, Keyed};
use crate::version::{Copied, Copies};

/// The bytes a batch's frame header takes, counted with its tag in a log's size.
pub(crate) const HEADER: usize = 20;
const WRITE: u8 = 1;
const DELETE: u8 = 2;
const RANGE: u8 = 3;

/// One field of an operation, its bytes below `most` (docs/spec/storage/segments.md, Lengths).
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

/// One operation of a commit, applied in order, borrowed from the transaction's layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Op<'a> {
    Write(&'a [u8], &'a [u8]),
    Delete(&'a [u8]),
    /// Deletes every key in `[lower, upper)`.
    Range(&'a [u8], &'a [u8]),
}

/// One operation as its frame holds it, borrowed from the frame's bytes.
#[derive(Clone, Copy)]
pub(crate) enum Framed<'a> {
    Write(&'a [u8], &'a [u8]),
    Delete(&'a [u8]),
    Range(&'a [u8], &'a [u8]),
}

/// The bytes a varint of `value` takes.
pub(crate) const fn width(value: usize) -> usize {
    value::Writer::width(value as u64)
}

pub(crate) fn varint(out: &mut Vec<u8>, value: usize) {
    value::Writer::varint(out, value as u64);
}

/// One entry a scan reads: borrowed from a transaction, a slot of the entries a memtable source
/// copied out together, or a slot of a segment block whose keys the scan rebuilt.
pub(crate) enum Item<'a> {
    Borrowed(&'a [u8], Option<&'a [u8]>),
    Copied(Arc<Copied>, usize),
    Block(Arc<Keyed>, usize),
}

impl Item<'_> {
    pub(crate) fn key(&self) -> &[u8] {
        match self {
            Self::Borrowed(key, _) => key,
            Self::Copied(copied, at) => copied.key(*at),
            Self::Block(block, at) => block.key(*at),
        }
    }

    /// The value, or `None` for a deletion.
    pub(crate) fn value(&self) -> Option<&[u8]> {
        match self {
            Self::Borrowed(_, value) => *value,
            Self::Copied(copied, at) => copied.value(*at),
            Self::Block(block, at) => block.value(*at),
        }
    }
}

/// Entries in key order, from one place the engine keeps them: one of a fixed set of kinds, so a
/// scan's sources sit in its one vector without an allocation each.
pub(crate) enum Source<'a> {
    Empty,
    /// The transaction's own writes and deletions, borrowed.
    Overlay(Overlay<'a>),
    Mem(Copies<'a>),
    Segment(Entries<'a>),
}

impl<'a> Source<'a> {
    /// Moves on to its entries at or past `key` ascending, or below it descending, if it can.
    pub(crate) fn seek(&mut self, key: &'a [u8]) {
        if let Self::Segment(entries) = self {
            entries.seek(key);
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

/// A transaction's own entries within a scan's bounds, in its order.
pub(crate) struct Overlay<'a> {
    pub(crate) range: std::collections::btree_map::Range<'a, Box<[u8]>, Option<Box<[u8]>>>,
    pub(crate) descending: bool,
}

impl<'a> Iterator for Overlay<'a> {
    type Item = Result<Item<'a>, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        let (key, value) = if self.descending {
            self.range.next_back()?
        } else {
            self.range.next()?
        };
        Some(Ok(Item::Borrowed(key, value.as_deref())))
    }
}

/// The payload bytes `ops` encode to, or the refusal of the first length past its bound
/// (docs/spec/storage/segments.md, Lengths).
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
    /// The bytes `field` takes in a payload.
    fn take(&self, field: &[u8]) -> Result<usize, Error> {
        if field.len() >= self.most {
            return Err(Error::limit(self.what, self.bound));
        }
        Ok(width(field.len()) + field.len())
    }
}

/// Appends `op` to `out` up to its second field (a write's value, a range's upper bound), and
/// answers that field: the caller writes it next.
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

/// The operations of a batch the journal opened, so its varints are read lax.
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

/// A `[length u32][bytes]` field and what follows it.
pub(crate) fn take(bytes: &[u8]) -> Result<(&[u8], &[u8]), Error> {
    let short = || Error::corrupt("record", "truncated field");
    let (size, rest) = bytes.split_first_chunk::<4>().ok_or_else(short)?;
    let size = usize::try_from(u32::from_le_bytes(*size)).map_err(|_| short())?;
    rest.split_at_checked(size).ok_or_else(short)
}

/// A length as the formats store it, far below 4 GiB once each commit is within its bounds
/// (docs/spec/storage/segments.md, Lengths).
pub(crate) fn length(size: usize) -> u32 {
    u32::try_from(size).unwrap_or(u32::MAX)
}
