use std::sync::Arc;

use crate::{Entries, Refusal, Value};

/// A value's canonical encoding as a range of a buffer other values share: each row of a page
/// names its part of the one answer it arrived in, so taking the rows up copies none of them.
#[derive(Debug, Clone)]
pub struct Shared {
    buffer: Arc<[u8]>,
    start: usize,
    end: usize,
}

impl Shared {
    /// The whole of `bytes`, which the value's parts then share.
    #[must_use]
    pub fn new(bytes: Vec<u8>) -> Self {
        let end = bytes.len();
        Self {
            buffer: Arc::from(bytes),
            start: 0,
            end,
        }
    }

    /// The `len` bytes `fill` writes, in the one allocation the value's parts then share.
    pub fn filled<E>(len: usize, fill: impl FnOnce(&mut [u8]) -> Result<(), E>) -> Result<Self, E> {
        let mut buffer: Arc<[u8]> = std::iter::repeat_n(0, len).collect();
        fill(Arc::get_mut(&mut buffer).unwrap_or_default())?;
        Ok(Self {
            buffer,
            start: 0,
            end: len,
        })
    }

    /// The part `bytes` of this value's buffer, sharing it; `None` when `bytes` lies outside it.
    #[must_use]
    pub fn part(&self, bytes: &[u8]) -> Option<Self> {
        let base = self.buffer.as_ptr().addr();
        let start = bytes.as_ptr().addr().checked_sub(base)?;
        let end = start.checked_add(bytes.len())?;
        (start >= self.start && end <= self.end).then(|| Self {
            buffer: Arc::clone(&self.buffer),
            start,
            end,
        })
    }

    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        self.buffer.get(self.start..self.end).unwrap_or_default()
    }

    /// The value it encodes, built.
    pub fn value(&self) -> Result<Value, Refusal> {
        Value::decode(self.bytes())
    }

    /// The object this encodes with each of `edits` in place: a field named `Some` takes that
    /// encoding, one named `None` is removed, every other field copied as its own encoding.
    pub fn patched(&self, edits: &mut [(&str, Option<&[u8]>)]) -> Result<Vec<u8>, Refusal> {
        Entries::patched(self.bytes(), edits)
    }
}

impl From<&Value> for Shared {
    fn from(value: &Value) -> Self {
        Self::new(value.encode())
    }
}

impl PartialEq for Shared {
    fn eq(&self, other: &Self) -> bool {
        self.bytes() == other.bytes()
    }
}

impl Eq for Shared {}
