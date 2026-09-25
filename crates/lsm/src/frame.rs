//! The log frame: `[payload length u32][crc32c u32][sequence u64][payload]`, the checksum covering
//! the sequence and the payload. A payload is its operations, each `[kind u8][key length u32][key]`
//! and, for a write, `[value length u32][value]`.

use crate::Error;

pub(crate) const HEADER: usize = 16;
const WRITE: u8 = 1;
const DELETE: u8 = 2;
const RANGE: u8 = 3;

/// A key and its value, or `None` for its deletion.
pub(crate) type Entry = (Vec<u8>, Option<Vec<u8>>);

/// One operation of a commit, applied in order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Op {
    Write(Vec<u8>, Vec<u8>),
    Delete(Vec<u8>),
    /// Deletes every key in `[lower, upper)`.
    Range(Vec<u8>, Vec<u8>),
}

/// Values this long or longer stay in the log, and the memtable holds only where: a large value
/// (a text page, a checkpoint) would otherwise sit twice in memory until a fold, while a small one
/// costs less held than a file read does to fetch.
pub(crate) const SEPARATE: usize = 1024;

/// Where the memtable finds one value: held, or at its place in the log.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Held {
    Value(Vec<u8>),
    At(Place),
}

/// Where one value sits in the log: its offset and length.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Place {
    pub(crate) at: u64,
    pub(crate) len: u32,
}

/// Where each write's value sits in the frame that encodes `ops`, relative to the frame's start;
/// `None` for an operation that holds no value.
pub(crate) fn places(ops: &[Op]) -> impl Iterator<Item = Option<(usize, u32)>> + '_ {
    let mut at = HEADER;
    ops.iter().map(move |op| {
        at += 5;
        match op {
            Op::Write(key, value) => {
                let place = (at + key.len() + 4, length(value.len()));
                at += key.len() + 4 + value.len();
                Some(place)
            }
            Op::Range(lower, upper) => {
                at += lower.len() + 4 + upper.len();
                None
            }
            Op::Delete(key) => {
                at += key.len();
                None
            }
        }
    })
}

/// Entries in key order, from one place the engine keeps them.
pub(crate) type Source<'a> = Box<dyn Iterator<Item = Result<Entry, Error>> + 'a>;

pub(crate) fn encode(sequence: u64, ops: &[Op]) -> Vec<u8> {
    let size = ops
        .iter()
        .map(|op| match op {
            Op::Write(key, value) | Op::Range(key, value) => 9 + key.len() + value.len(),
            Op::Delete(key) => 5 + key.len(),
        })
        .sum::<usize>();
    let mut out = Vec::with_capacity(HEADER + size);
    out.extend_from_slice(&length(size).to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&sequence.to_le_bytes());
    for op in ops {
        let (kind, key, second) = match op {
            Op::Write(key, value) => (WRITE, key, Some(value)),
            Op::Delete(key) => (DELETE, key, None),
            Op::Range(lower, upper) => (RANGE, lower, Some(upper)),
        };
        out.push(kind);
        out.extend_from_slice(&length(key.len()).to_le_bytes());
        out.extend_from_slice(key);
        if let Some(second) = second {
            out.extend_from_slice(&length(second.len()).to_le_bytes());
            out.extend_from_slice(second);
        }
    }
    let crc = crc32c::crc32c(&out[8..]);
    out[4..8].copy_from_slice(&crc.to_le_bytes());
    out
}

/// The frame at the start of `bytes` when it is whole, carries `sequence`, and checks: its
/// operations and its length. Anything else ends the log.
pub(crate) fn decode(bytes: &[u8], sequence: u64) -> Option<(Vec<Op>, usize)> {
    let header = bytes.get(..HEADER)?;
    let size = usize::try_from(u32::from_le_bytes(header[0..4].try_into().ok()?)).ok()?;
    let crc = u32::from_le_bytes(header[4..8].try_into().ok()?);
    let end = HEADER.checked_add(size)?;
    let frame = bytes.get(..end)?;
    if crc32c::crc32c(&frame[8..]) != crc
        || u64::from_le_bytes(header[8..16].try_into().ok()?) != sequence
    {
        return None;
    }
    ops(&frame[HEADER..]).ok().map(|ops| (ops, end))
}

fn ops(mut payload: &[u8]) -> Result<Vec<Op>, Error> {
    let mut out = Vec::new();
    while let Some((&kind, rest)) = payload.split_first() {
        let (key, rest) = take(rest)?;
        let (op, rest) = match kind {
            WRITE | RANGE => {
                let (second, rest) = take(rest)?;
                let op = if kind == WRITE {
                    Op::Write(key.to_vec(), second.to_vec())
                } else {
                    Op::Range(key.to_vec(), second.to_vec())
                };
                (op, rest)
            }
            DELETE => (Op::Delete(key.to_vec()), rest),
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
