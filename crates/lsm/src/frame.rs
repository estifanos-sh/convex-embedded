//! The log frame: `[payload length u32][crc32c u32][sequence u64][payload]`, the checksum covering
//! the sequence and the payload. A payload is its operations, each `[kind u8][key length u32][key]`
//! and, for a write, `[value length u32][value]`.

use crate::Error;

pub(crate) const HEADER: usize = 16;
const WRITE: u8 = 1;
const DELETE: u8 = 2;

/// One operation: a key and its new value, or `None` for a delete.
pub(crate) type Entry = (Vec<u8>, Option<Vec<u8>>);

/// Entries in key order, from one place the engine keeps them.
pub(crate) type Source<'a> = Box<dyn Iterator<Item = Result<Entry, Error>> + 'a>;

pub(crate) fn encode(sequence: u64, entries: &[Entry]) -> Vec<u8> {
    let size = entries
        .iter()
        .map(|(key, value)| 5 + key.len() + value.as_ref().map_or(0, |value| 4 + value.len()))
        .sum::<usize>();
    let mut out = Vec::with_capacity(HEADER + size);
    out.extend_from_slice(&length(size).to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&sequence.to_le_bytes());
    for (key, value) in entries {
        out.push(if value.is_some() { WRITE } else { DELETE });
        out.extend_from_slice(&length(key.len()).to_le_bytes());
        out.extend_from_slice(key);
        if let Some(value) = value {
            out.extend_from_slice(&length(value.len()).to_le_bytes());
            out.extend_from_slice(value);
        }
    }
    let crc = crc32c::crc32c(&out[8..]);
    out[4..8].copy_from_slice(&crc.to_le_bytes());
    out
}

/// The frame at the start of `bytes` when it is whole, carries `sequence`, and checks: its
/// entries and its length. Anything else ends the log.
pub(crate) fn decode(bytes: &[u8], sequence: u64) -> Option<(Vec<Entry>, usize)> {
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
    entries(&frame[HEADER..]).ok().map(|entries| (entries, end))
}

fn entries(mut payload: &[u8]) -> Result<Vec<Entry>, Error> {
    let mut out = Vec::new();
    while let Some((&kind, rest)) = payload.split_first() {
        let (key, rest) = take(rest)?;
        let (value, rest) = match kind {
            WRITE => {
                let (value, rest) = take(rest)?;
                (Some(value.to_vec()), rest)
            }
            DELETE => (None, rest),
            _ => {
                return Err(Error::corrupt(
                    "log frame",
                    format!("operation kind {kind}"),
                ))
            }
        };
        out.push((key.to_vec(), value));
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
