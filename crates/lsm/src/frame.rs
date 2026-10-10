//! The log frame: `[payload length u32][checksum u32][sequence u64][payload]`, the checksum covering
//! the sequence and the payload. A payload is its operations, each `[kind u8][key length varint]
//! [key]` and, for a write, `[value length varint][value]`.

use std::sync::Arc;

use crate::segment::Block;
use crate::Error;

pub(crate) const HEADER: usize = 16;
const WRITE: u8 = 1;
const DELETE: u8 = 2;
const RANGE: u8 = 3;

/// One operation of a commit, applied in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Op {
    Write(Box<[u8]>, Box<[u8]>),
    Delete(Box<[u8]>),
    /// Deletes every key in `[lower, upper)`.
    Range(Box<[u8]>, Box<[u8]>),
}

/// Values this long or longer stay in the log, and the memtable holds only where: a large value
/// (a text page, a checkpoint) would otherwise sit twice in memory until a fold, while a small one
/// costs less held than a file read does to fetch.
pub(crate) const SEPARATE: usize = 1024;

/// Where the memtable finds one value: held, or at its place in the log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Held {
    Value(Box<[u8]>),
    At(Place),
}

/// Where one value sits in the log: its offset and length.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Place {
    pub(crate) at: u64,
    pub(crate) len: u32,
}

/// Advances `at` past `op` as the frame encodes it, answering where its second field (a
/// write's value) starts, relative to the frame's start.
pub(crate) fn place(at: &mut usize, op: &Op) -> usize {
    let (key, second) = match op {
        Op::Write(key, second) | Op::Range(key, second) => (key, Some(second)),
        Op::Delete(key) => (key, None),
    };
    *at += 1 + width(key.len()) + key.len();
    if let Some(second) = second {
        *at += width(second.len());
        let start = *at;
        *at += second.len();
        return start;
    }
    *at
}

/// One operation as its frame holds it, borrowed from the frame's bytes; a write carries
/// where its value starts in the frame.
pub(crate) enum Framed<'a> {
    Write(&'a [u8], &'a [u8], usize),
    Delete(&'a [u8]),
    Range(&'a [u8], &'a [u8]),
}

/// The bytes a varint of `value` takes.
pub(crate) fn width(value: usize) -> usize {
    (value | 1).bit_width().div_ceil(7) as usize
}

pub(crate) fn varint(out: &mut Vec<u8>, mut value: usize) {
    loop {
        let low = value.to_le_bytes()[0] & 0x7f;
        value >>= 7;
        if value == 0 {
            out.push(low);
            return;
        }
        out.push(low | 0x80);
    }
}

/// A `[length varint][bytes]` field and what follows it.
fn field(bytes: &[u8]) -> Result<(&[u8], &[u8]), Error> {
    let short = || Error::corrupt("log frame", "truncated field");
    let mut size = 0usize;
    let mut at = 0;
    loop {
        let byte = *bytes.get(at).ok_or_else(short)?;
        size |= usize::from(byte & 0x7f)
            .checked_shl(u32::try_from(at * 7).map_err(|_| short())?)
            .ok_or_else(short)?;
        at += 1;
        if byte & 0x80 == 0 {
            break;
        }
        if at >= 10 {
            return Err(short());
        }
    }
    let end = at.checked_add(size).ok_or_else(short)?;
    let field = bytes.get(at..end).ok_or_else(short)?;
    Ok((field, &bytes[end..]))
}

/// One entry a scan reads where the engine keeps it, without copying it: borrowed from a
/// memtable, its value read from the log, or a slot of a decoded segment block.
pub(crate) enum Item<'a> {
    Borrowed(&'a [u8], Option<&'a [u8]>),
    Logged(&'a [u8], Option<Vec<u8>>),
    Block(Arc<Block>, usize),
}

impl Item<'_> {
    pub(crate) fn key(&self) -> &[u8] {
        match self {
            Self::Borrowed(key, _) | Self::Logged(key, _) => key,
            Self::Block(block, at) => block.key(*at),
        }
    }

    /// The value, or `None` for a deletion.
    pub(crate) fn value(&self) -> Option<&[u8]> {
        match self {
            Self::Borrowed(_, value) => *value,
            Self::Logged(_, value) => value.as_deref(),
            Self::Block(block, at) => block.value(*at),
        }
    }
}

/// Entries in key order, from one place the engine keeps them.
pub(crate) type Source<'a> = Box<dyn Iterator<Item = Result<Item<'a>, Error>> + 'a>;

/// The payload bytes `ops` encode to.
pub(crate) fn size(ops: &[Op]) -> usize {
    ops.iter()
        .map(|op| match op {
            Op::Write(key, value) | Op::Range(key, value) => {
                1 + width(key.len()) + key.len() + width(value.len()) + value.len()
            }
            Op::Delete(key) => 1 + width(key.len()) + key.len(),
        })
        .sum()
}

/// The header of a frame whose payload is `size` bytes and carries `sequence`, its checksum
/// field zero until the payload is checksummed.
pub(crate) fn header(size: usize, sequence: u64) -> [u8; HEADER] {
    let mut header = [0; HEADER];
    header[0..4].copy_from_slice(&length(size).to_le_bytes());
    header[8..16].copy_from_slice(&sequence.to_le_bytes());
    header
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
/// operations and its length. Anything else ends the log.
pub(crate) fn decode(bytes: &[u8], sequence: u64) -> Option<(Vec<Framed<'_>>, usize)> {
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
    ops(frame).ok().map(|ops| (ops, end))
}

fn ops(frame: &[u8]) -> Result<Vec<Framed<'_>>, Error> {
    let mut out = Vec::new();
    let mut payload = &frame[HEADER..];
    while let Some((&kind, rest)) = payload.split_first() {
        let (key, rest) = field(rest)?;
        let (op, rest) = match kind {
            WRITE => {
                let (value, rest) = field(rest)?;
                let at = frame.len() - rest.len() - value.len();
                (Framed::Write(key, value, at), rest)
            }
            RANGE => {
                let (upper, rest) = field(rest)?;
                (Framed::Range(key, upper), rest)
            }
            DELETE => (Framed::Delete(key), rest),
            _ => {
                return Err(Error::corrupt(
                    "log frame",
                    format!("operation kind {kind}"),
                ))
            }
        };
        out.push(op);
        payload = rest;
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

/// A length as the formats store it. Callers bound every key, value, and block far below 4 GiB.
pub(crate) fn length(size: usize) -> u32 {
    u32::try_from(size).unwrap_or(u32::MAX)
}
