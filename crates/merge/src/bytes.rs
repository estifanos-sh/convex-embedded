//! Byte-level primitives every codec in this crate reads and writes.
//!
//! A bounds-checked forward cursor is transport spelling, not semantics.
//! A second copy of them reviews nothing: it cannot disagree with the first in any way that means
//! the protocol was misread, only in a way that means one of the two was typed wrong. The
//! derivations that are worth an independent second opinion live in [`crate::checkpoint`], and the
//! conformance suite re-derives those rather than these.

use crate::wire::WireError;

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
