//! Byte-level primitives every codec in this crate reads and writes.
//!
//! Hex, minimal LEB128, and a bounds-checked forward cursor are transport spelling, not semantics.
//! A second copy of them reviews nothing: it cannot disagree with the first in any way that means
//! the protocol was misread, only in a way that means one of the two was typed wrong. The
//! derivations that are worth an independent second opinion live in [`crate::checkpoint`], and the
//! conformance suite re-derives those rather than these.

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

/// Appends `value` as minimal LEB128.
pub fn write_varint(mut value: u64, out: &mut Vec<u8>) {
    loop {
        let byte = (value & 0x7f) as u8;
        value >>= 7;
        if value == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

/// `value` as minimal LEB128.
#[must_use]
pub fn varint(value: u64) -> Vec<u8> {
    let mut out = Vec::new();
    write_varint(value, &mut out);
    out
}

/// Why a varint does not name a canonical `u32`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VarintError {
    /// The continuation byte the encoding promised is not there.
    Truncated,
    /// A redundant continuation byte. Two spellings of one length would be two spellings of one
    /// frame, so the longer one is rejected rather than accepted.
    NonCanonical,
    /// Canonically spelled, but wider than the `u32` the field is declared to hold.
    Overflow,
}

/// A bounds-checked forward cursor over a byte string.
///
/// Every read returns an `Option` rather than a codec's own error, because which error a short
/// read is — truncation, a limit, a malformed frame — is the caller's vocabulary and not this
/// cursor's.
pub struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    /// A cursor positioned at the start of `bytes`.
    #[must_use]
    pub const fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }

    /// The current offset.
    #[must_use]
    pub const fn position(&self) -> usize {
        self.at
    }

    /// The bytes not yet read.
    #[must_use]
    pub const fn remaining(&self) -> usize {
        self.bytes.len() - self.at
    }

    /// Whether the cursor sits exactly at the end.
    #[must_use]
    pub const fn done(&self) -> bool {
        self.at == self.bytes.len()
    }

    /// The unread remainder, without advancing.
    #[must_use]
    pub fn rest(&self) -> &'a [u8] {
        &self.bytes[self.at..]
    }

    /// Advances over `count` bytes and returns them.
    pub fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(count)?;
        let taken = self.bytes.get(self.at..end)?;
        self.at = end;
        Some(taken)
    }

    /// Advances over one byte.
    pub fn byte(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    /// Advances over `N` bytes and returns them as an array.
    pub fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        Some(self.take(N)?.try_into().expect("checked width"))
    }

    /// Advances over `domain` and reports whether the bytes there were exactly it.
    pub fn expect_domain(&mut self, domain: &[u8]) -> Option<bool> {
        Some(self.take(domain.len())? == domain)
    }

    /// Reads one big-endian `u64`.
    pub fn u64(&mut self) -> Option<u64> {
        Some(u64::from_be_bytes(self.array()?))
    }

    /// Reads one big-endian `i64`.
    pub fn i64(&mut self) -> Option<i64> {
        Some(i64::from_be_bytes(self.array()?))
    }

    /// Reads one big-endian `u32`.
    pub fn u32(&mut self) -> Option<u32> {
        Some(u32::from_be_bytes(self.array()?))
    }

    /// Reads one big-endian `u16`.
    pub fn u16(&mut self) -> Option<u16> {
        Some(u16::from_be_bytes(self.array()?))
    }

    /// Reads one minimal LEB128 `u32`.
    ///
    /// The fifth byte may carry only the four bits a `u32` has left, so a wider value is reported
    /// as [`VarintError::Overflow`] whether or not the encoding itself was minimal.
    pub fn vu32(&mut self) -> Result<u32, VarintError> {
        let mut value: u64 = 0;
        for index in 0..5u32 {
            let byte = self.byte().ok_or(VarintError::Truncated)?;
            if index == 4 && byte > 0x0f {
                return Err(if byte & 0x80 == 0 {
                    VarintError::Overflow
                } else {
                    VarintError::NonCanonical
                });
            }
            value |= u64::from(byte & 0x7f) << (index * 7);
            if byte & 0x80 == 0 {
                if index > 0 && byte == 0 {
                    return Err(VarintError::NonCanonical);
                }
                return u32::try_from(value).map_err(|_| VarintError::Overflow);
            }
        }
        Err(VarintError::NonCanonical)
    }
}

#[cfg(test)]
mod tests {
    use super::{decode_hex, hex, varint, HexError, Reader, VarintError};

    #[test]
    fn hex_round_trips_every_byte() {
        let all: Vec<u8> = (0..=255).collect();
        let text = hex(&all);
        assert_eq!(text.len(), 512);
        assert_eq!(decode_hex(&text).expect("canonical"), all);
    }

    #[test]
    fn hex_decoding_rejects_uppercase_and_odd_width() {
        assert_eq!(decode_hex("AB"), Err(HexError::NotCanonical));
        assert_eq!(decode_hex("abc"), Err(HexError::OddLength));
    }

    #[test]
    fn varint_round_trips_and_stays_minimal() {
        for value in [0u64, 1, 127, 128, 16_383, 16_384, u64::from(u32::MAX)] {
            let bytes = varint(value);
            assert_eq!(
                Reader::new(&bytes).vu32(),
                u32::try_from(value).map_err(|_| VarintError::Overflow)
            );
        }
    }

    #[test]
    fn varint_rejects_a_redundant_continuation() {
        assert_eq!(
            Reader::new(&[0x80, 0x00]).vu32(),
            Err(VarintError::NonCanonical)
        );
    }

    #[test]
    fn varint_separates_overflow_from_noncanonical() {
        assert_eq!(
            Reader::new(&[0xff, 0xff, 0xff, 0xff, 0x10]).vu32(),
            Err(VarintError::Overflow)
        );
        assert_eq!(
            Reader::new(&[0xff, 0xff, 0xff, 0xff, 0x90]).vu32(),
            Err(VarintError::NonCanonical)
        );
        assert_eq!(Reader::new(&[0x80]).vu32(), Err(VarintError::Truncated));
    }
}
