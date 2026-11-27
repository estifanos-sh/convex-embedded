use std::sync::Arc;

use crate::{Entries, Refusal, Value};

/// The one buffer a [`Shared`] names a range of.
#[derive(Debug)]
struct Buffer(Box<[u8]>);

/// A value's canonical encoding as a range of a buffer other values share: each row of a page
/// names its part of the one answer it arrived in, so taking the rows up copies none of them.
#[derive(Debug, Clone)]
pub struct Shared {
    buffer: Arc<Buffer>,
    start: usize,
    end: usize,
}

impl Shared {
    /// The whole of `bytes`, which the value's parts then share.
    #[must_use]
    pub fn new(bytes: Box<[u8]>) -> Self {
        let end = bytes.len();
        Self {
            buffer: Arc::new(Buffer(bytes)),
            start: 0,
            end,
        }
    }

    /// The part `bytes` of this value's buffer, sharing it; `None` when `bytes` lies outside it.
    #[must_use]
    pub fn part(&self, bytes: &[u8]) -> Option<Self> {
        let base = self.buffer.0.as_ptr().addr();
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
        self.buffer.0.get(self.start..self.end).unwrap_or_default()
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
        Self::new(value.encode().into_boxed_slice())
    }
}

impl PartialEq for Shared {
    fn eq(&self, other: &Self) -> bool {
        self.bytes() == other.bytes()
    }
}

impl Eq for Shared {}
