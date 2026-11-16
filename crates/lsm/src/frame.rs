//! The log frame: `[payload length u32][checksum u32][sequence u64][synced u64][payload]`, the
//! checksum covering the sequence, the synced mark and the payload (docs/spec/storage/end.md,
//! Torn). A payload is its operations, each `[kind u8][key length varint][key]` and, for a write,
//! `[value length varint][value]`.

use std::sync::Arc;

use crate::segment::Keyed;
use crate::version::Copied;
use crate::Error;

pub(crate) const HEADER: usize = 24;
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

/// One operation of a commit, applied in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Op {
    Write(Box<[u8]>, Box<[u8]>),
    Delete(Box<[u8]>),
    /// Deletes every key in `[lower, upper)`.
    Range(Box<[u8]>, Box<[u8]>),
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

/// Entries in key order, from one place the engine keeps them.
pub(crate) type Source<'a> = Box<dyn Cursor<'a> + 'a>;

/// A source a merge can move past what a range deletion hides.
pub(crate) trait Cursor<'a>: Iterator<Item = Result<Item<'a>, Error>> {
    /// Moves on to its entries at or past `key` ascending, or below it descending, if it can.
    fn seek(&mut self, _key: &'a [u8]) {}
}

/// A source that reads on past a seek.
pub(crate) struct Plain<I>(pub(crate) I);

impl<'a, I: Iterator<Item = Result<Item<'a>, Error>>> Iterator for Plain<I> {
    type Item = Result<Item<'a>, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        self.0.next()
    }
}

impl<'a, I: Iterator<Item = Result<Item<'a>, Error>>> Cursor<'a> for Plain<I> {}

/// The payload bytes `ops` encode to, or the refusal of the first length past its bound
/// (docs/spec/storage/segments.md, Lengths).
pub(crate) fn size(ops: &[Op]) -> Result<usize, Error> {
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

/// The header of a frame whose payload is `size` bytes and carries `sequence` and `synced`, its
/// checksum field zero until the payload is checksummed.
pub(crate) fn header(size: usize, sequence: u64, synced: u64) -> [u8; HEADER] {
    let mut header = [0; HEADER];
    header[0..4].copy_from_slice(&length(size).to_le_bytes());
    header[8..16].copy_from_slice(&sequence.to_le_bytes());
    header[16..24].copy_from_slice(&synced.to_le_bytes());
    header
}

pub(crate) fn spans(bytes: &[u8]) -> Option<usize> {
    let size = u32::from_le_bytes(bytes.get(0..4)?.try_into().ok()?);
    usize::try_from(size).ok()?.checked_add(HEADER)
}

/// Appends `op` to `out` up to its second field (a write's value, a range's upper bound), and
/// answers that field: the caller writes it next.
pub(crate) fn head<'a>(out: &mut Vec<u8>, op: &'a Op) -> Option<&'a [u8]> {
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

/// The frame at the start of `bytes` when it is whole, carries `sequence`, and checks: its
/// operations, its length and its synced mark. Anything else ends the log.
pub(crate) fn decode(bytes: &[u8], sequence: u64) -> Option<(Vec<Framed<'_>>, usize, u64)> {
    let header = bytes.get(..HEADER)?;
    let size = usize::try_from(u32::from_le_bytes(header[0..4].try_into().ok()?)).ok()?;
    let checksum = u32::from_le_bytes(header[4..8].try_into().ok()?);
    let end = HEADER.checked_add(size)?;
    let frame = bytes.get(..end)?;
    if crate::checksum::of(&frame[8..]) != checksum
        || u64::from_le_bytes(header[8..16].try_into().ok()?) != sequence
    {
        return None;
    }
    let synced = u64::from_le_bytes(header[16..24].try_into().ok()?);
    ops(frame).ok().map(|ops| (ops, end, synced))
}

/// The operations of a frame whose checksum held, so its varints are read lax.
fn ops(frame: &[u8]) -> Result<Vec<Framed<'_>>, Error> {
    let mut out = Vec::new();
    let mut payload = value::Lax::new(&frame[HEADER..]);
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
    let size = bytes.get(..4).ok_or_else(short)?;
    let size = usize::try_from(u32::from_le_bytes(size.try_into().map_err(|_| short())?))
        .map_err(|_| short())?;
    let end = 4usize.checked_add(size).ok_or_else(short)?;
    let field = bytes.get(4..end).ok_or_else(short)?;
    Ok((field, &bytes[end..]))
}

/// A length as the formats store it, far below 4 GiB once each commit is within its bounds
/// (docs/spec/storage/segments.md, Lengths).
pub(crate) fn length(size: usize) -> u32 {
    u32::try_from(size).unwrap_or(u32::MAX)
}
