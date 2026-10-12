//! Byte-level primitives every codec in this crate reads and writes.
//!
//! Hex and a bounds-checked forward cursor are transport spelling, not semantics.
//! A second copy of them reviews nothing: it cannot disagree with the first in any way that means
//! the protocol was misread, only in a way that means one of the two was typed wrong. The
//! derivations that are worth an independent second opinion live in [`crate::checkpoint`], and the
//! conformance suite re-derives those rather than these.

use crate::wire::WireError;

/// Lowercase hex, the only spelling this protocol writes.
#[must_use]
pub fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        output.push(char::from(DIGITS[usize::from(byte >> 4)]));
        output.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    output
}

/// Why hex text names no canonical byte string.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HexError {
    /// An odd digit count, which names no whole final byte.
    OddLength,
    /// A digit outside `0-9a-f`. Uppercase is a second spelling of one value, so it is rejected
    /// rather than accepted and normalized.
    NotCanonical,
}

impl std::fmt::Display for HexError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::OddLength => "hex text must have an even digit count",
            Self::NotCanonical => "hex text must be canonical lowercase",
        })
    }
}

impl std::error::Error for HexError {}

const fn nibble(digit: u8) -> Result<u8, HexError> {
    match digit {
        b'0'..=b'9' => Ok(digit - b'0'),
        b'a'..=b'f' => Ok(digit - b'a' + 10),
        _ => Err(HexError::NotCanonical),
    }
}

/// Decodes canonical lowercase hex.
pub fn decode_hex(value: &str) -> Result<Vec<u8>, HexError> {
    if !value.len().is_multiple_of(2) {
        return Err(HexError::OddLength);
    }
    value
        .as_bytes()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| Ok((nibble(pair[0])? << 4) | nibble(pair[1])?))
        .collect()
}

/// Decodes canonical lowercase hex into a fixed-width array.
pub fn decode_hex_array<const N: usize>(value: &str) -> Result<[u8; N], HexError> {
    let bytes = decode_hex(value)?;
    bytes.try_into().map_err(|_| HexError::OddLength)
}

/// The value crate's strict cursor speaking a frame decoder's vocabulary: a short read is
/// truncation, a second spelling is noncanonical, and a canonically spelled value too wide for its
/// field is a limit, not a malformed frame. Every merge codec reads through it, as TypeScript's
/// merge codecs read through `ByteReader`.
pub(crate) struct Cursor<'a>(value::Reader<'a>);

impl<'a> Cursor<'a> {
    pub(crate) fn new(bytes: &'a [u8]) -> Self {
        Self(value::Reader::new(bytes))
    }

    pub(crate) fn take(&mut self, count: usize) -> Result<&'a [u8], WireError> {
        self.0.take(count).map_err(fault)
    }

    pub(crate) fn array<const N: usize>(&mut self) -> Result<[u8; N], WireError> {
        self.0.array().map_err(fault)
    }

    pub(crate) fn byte(&mut self) -> Result<u8, WireError> {
        self.0.byte().map_err(fault)
    }

    /// A count or length: a varint within 32 bits.
    pub(crate) fn count(&mut self) -> Result<usize, WireError> {
        let value = self.0.u32().map_err(fault)?;
        usize::try_from(value).map_err(|_| WireError::LimitExceeded)
    }

    pub(crate) fn u64(&mut self) -> Result<u64, WireError> {
        self.0.u64().map_err(fault)
    }

    /// A length-prefixed field.
    pub(crate) fn framed(&mut self) -> Result<&'a [u8], WireError> {
        let length = self.count()?;
        self.take(length)
    }

    /// A signed magnitude of at most `most` bytes.
    pub(crate) fn magnitude(&mut self, most: usize) -> Result<(bool, &'a [u8]), WireError> {
        self.0.magnitude(most).map_err(fault)
    }

    pub(crate) fn rest(&self) -> &'a [u8] {
        self.0.rest()
    }

    /// Refuses bytes after the last field.
    pub(crate) fn finish(&self) -> Result<(), WireError> {
        self.0.finish().map_err(fault)
    }
}

const fn fault(refusal: value::Refusal) -> WireError {
    match refusal.fault {
        value::Fault::Truncated => WireError::Truncated,
        value::Fault::Overflow => WireError::LimitExceeded,
        value::Fault::Trailing => WireError::TrailingBytes,
        value::Fault::NonCanonical | value::Fault::Malformed => WireError::NonCanonical,
    }
}
