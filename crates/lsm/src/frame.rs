//! The log frame: `[payload length u32][sequence u64][synced u64]`, then `[salt 12]` when the
//! synced mark's top bit is set, then `[payload][tag 16]`. Its payload is sealed under the store's
//! key and the nonce its log's salt and its sequence make, with the header and the store's id its
//! additional data, so the tag covers the sequence, the synced mark, the salt and the payload
//! (docs/spec/storage/end.md, Torn; docs/spec/storage/cipher.md, Nonce). A sequence counts
//! commits, so a synced mark never reaches the top bit. A payload is its operations, each
//! `[kind u8][key length varint][key]` and, for a write, `[value length varint][value]`.

use std::sync::Arc;

use crate::Error;
use crate::cipher::{Cipher, Data, Kind, NONCE, TAG};
use crate::segment::Keyed;
use crate::version::Copied;

pub(crate) const HEADER: usize = 20;
/// The header of a frame that carries its log's salt.
const SALTED: usize = HEADER + NONCE;
const CARRIES: u64 = 1 << 63;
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

/// The header of a frame whose payload is `size` bytes and carries `sequence` and `synced`, with
/// `salt` when the frame is the first its log seals under it; the header's bytes are those of
/// its answer up to the length it answers.
pub(crate) fn header(
    size: usize,
    sequence: u64,
    synced: u64,
    salt: Option<&[u8; NONCE]>,
) -> ([u8; SALTED], usize) {
    let mut header = [0; SALTED];
    header[0..4].copy_from_slice(&length(size).to_le_bytes());
    header[4..12].copy_from_slice(&sequence.to_le_bytes());
    let Some(salt) = salt else {
        header[12..20].copy_from_slice(&synced.to_le_bytes());
        return (header, HEADER);
    };
    header[12..20].copy_from_slice(&(synced | CARRIES).to_le_bytes());
    header[HEADER..].copy_from_slice(salt);
    (header, SALTED)
}

/// The additional data of the frame `header` begins.
pub(crate) fn data(cipher: &Cipher, header: &[u8]) -> Data {
    Data::new(Kind::Frame, cipher.store(), &[header])
}

/// The bytes of the header at the start of `bytes`.
fn headed(bytes: &[u8]) -> Option<usize> {
    let synced = u64::from_le_bytes(*bytes.get(12..)?.first_chunk()?);
    Some(if synced & CARRIES == 0 {
        HEADER
    } else {
        SALTED
    })
}

/// The salt the frame at the start of `bytes` carries.
pub(crate) fn salt(bytes: &[u8]) -> Option<[u8; NONCE]> {
    (headed(bytes)? == SALTED).then_some(*bytes.get(HEADER..)?.first_chunk()?)
}

/// The sequence the frame at the start of `bytes` names and the sync it records, read from its
/// header without its tag (docs/spec/storage/end.md, Torn).
pub(crate) fn stamped(bytes: &[u8]) -> Option<(u64, u64)> {
    let sequence = u64::from_le_bytes(*bytes.get(4..)?.first_chunk()?);
    let synced = u64::from_le_bytes(*bytes.get(12..)?.first_chunk()?) & !CARRIES;
    Some((sequence, synced))
}

/// The bytes a frame spans, its header, payload and tag, read from its header.
pub(crate) fn spans(bytes: &[u8]) -> Option<usize> {
    let size = u32::from_le_bytes(*bytes.first_chunk()?);
    usize::try_from(size)
        .ok()?
        .checked_add(headed(bytes)? + TAG)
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

/// The frame at the start of `bytes` when it is whole, carries `sequence`, and opens under the
/// salt it carries or else `salt`, opened in place: its operations, its length and its synced
/// mark, `salt` then the one it opened under. Anything else ends the log, and leaves `bytes` and
/// `salt` as they were.
pub(crate) fn decode<'a>(
    bytes: &'a mut [u8],
    sequence: u64,
    salt: &mut Option<[u8; NONCE]>,
    cipher: &Cipher,
) -> Option<(Vec<Framed<'a>>, usize, u64)> {
    let carried = self::salt(bytes);
    let at = headed(bytes)?;
    let (header, rest) = bytes.split_at_mut_checked(at)?;
    let header = &*header;
    let size = usize::try_from(u32::from_le_bytes(*header.first_chunk()?)).ok()?;
    let stamped = u64::from_le_bytes(*header[4..].first_chunk()?);
    let synced = u64::from_le_bytes(*header[12..].first_chunk()?) & !CARRIES;
    let under = carried.or(*salt)?;
    let (payload, rest) = rest.split_at_mut_checked(size)?;
    let tag = rest.get(..TAG)?;
    if stamped != sequence
        || !cipher.open(
            &data(cipher, header),
            &Cipher::at(under, sequence),
            payload,
            tag,
        )
    {
        return None;
    }
    let payload = &*payload;
    let ops = ops(payload).ok()?;
    *salt = Some(under);
    Some((ops, header.len() + size + TAG, synced))
}

/// The operations of a payload whose tag held, so its varints are read lax.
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
