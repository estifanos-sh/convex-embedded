use crate::Fault;

/// A cursor that reads varints without asking that they be minimal, for bytes a checksum
/// already proved are the bytes their writer wrote (a log frame, a segment block): the
/// canonical check a strict [`crate::Reader`] makes cannot fail there, so it is not paid for. Every
/// other read of a varint is strict. Its reads are `#[inline]`: a block's point read parses three
/// varints an entry through them from `lsm`, which neither a crate-split nor a fat-LTO build
/// inlined across the crate boundary without it.
#[derive(Debug)]
pub struct Lax<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Lax<'a> {
    #[must_use]
    pub const fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }

    /// The offset of the next byte to read.
    #[must_use]
    pub const fn at(&self) -> usize {
        self.at
    }

    /// A varint within 64 bits.
    #[inline]
    pub fn u64(&mut self) -> Option<u64> {
        Self::varint(self.bytes, &mut self.at).ok()
    }

    /// A varint that fits a `usize`.
    #[inline]
    pub fn usize(&mut self) -> Option<usize> {
        self.u64().and_then(|value| usize::try_from(value).ok())
    }

    /// The next `count` bytes.
    #[inline]
    pub fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(count)?;
        let taken = self.bytes.get(self.at..end)?;
        self.at = end;
        Some(taken)
    }

    /// A length-prefixed field, as [`crate::Writer::bytes`] writes one.
    #[inline]
    pub fn field(&mut self) -> Option<&'a [u8]> {
        let length = self.usize()?;
        self.take(length)
    }

    /// The one LEB128 loop of the workspace, read from `at`: the value of the groups up to the
    /// first without a continuation bit, refused when they run out or pass 64 bits. Whether the
    /// spelling was minimal is the strict reader's question.
    #[inline]
    pub(crate) fn varint(bytes: &[u8], at: &mut usize) -> Result<u64, (Fault, &'static str)> {
        let mut value = 0u64;
        for shift in (0..64).step_by(7) {
            let Some(&byte) = bytes.get(*at) else {
                return Err((Fault::Truncated, "a varint's next group"));
            };
            let bits = u64::from(byte & 0x7f);
            if shift == 63 && byte > 1 {
                return Err((Fault::Overflow, "a varint within 64 bits"));
            }
            *at += 1;
            value |= bits << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err((Fault::Overflow, "a varint within 64 bits"))
    }
}
