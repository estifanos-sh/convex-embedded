use std::sync::Arc;

use crate::{Entries, Refusal, Value};

/// docs/spec/runtime/value.yaml, Unbuilt
#[derive(Debug, Clone)]
pub struct Shared {
    buffer: Arc<[u8]>,
    start: usize,
    end: usize,
}

impl Shared {
    /// docs/spec/runtime/value.yaml, Unbuilt
    #[must_use]
    pub fn new(bytes: Vec<u8>) -> Self {
        let end = bytes.len();
        Self {
            buffer: Arc::from(bytes),
            start: 0,
            end,
        }
    }

    /// docs/spec/runtime/value.yaml, Unbuilt
    pub fn filled<E>(len: usize, fill: impl FnOnce(&mut [u8]) -> Result<(), E>) -> Result<Self, E> {
        let mut buffer: Arc<[u8]> = std::iter::repeat_n(0, len).collect();
        fill(Arc::get_mut(&mut buffer).unwrap_or_default())?;
        Ok(Self {
            buffer,
            start: 0,
            end: len,
        })
    }

    /// docs/spec/runtime/value.yaml, Unbuilt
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

    /// docs/spec/runtime/value.yaml, Unbuilt
    pub fn value(&self) -> Result<Value, Refusal> {
        Value::decode(self.bytes())
    }

    /// docs/spec/runtime/value.yaml, Unbuilt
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
