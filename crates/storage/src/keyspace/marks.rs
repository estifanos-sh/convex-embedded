//! Per-identity high marks the store raises on commit, each `[MARKS][mark][identity]` → a
//! varint, the identity by its ordinal: a one-field commit carries its mark in a few bytes rather
//! than a text bootstrap row.

use super::key::Key;
use super::names::Kind;
use super::Keys;
use crate::error::StorageError;

pub(crate) const MARKS: u8 = 0x11;

/// A mark the store keeps per identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mark {
    /// The highest commit sequence the identity reserved.
    CommitSeq = 0,
    /// The latest creation time a row of the identity holds, as its `f64` bits, which a new
    /// row's creation time stays above.
    CreationTimeFloor = 1,
}

fn encode(value: u64) -> Vec<u8> {
    let mut out = value::Writer::with_capacity(value::Writer::width(value));
    out.u64(value);
    out.finish()
}

fn decode(bytes: &[u8]) -> Result<u64, StorageError> {
    let mut reader = value::Reader::new(bytes);
    reader
        .u64()
        .and_then(|value| reader.finish().map(|()| value))
        .map_err(|_| StorageError::IncompatibleStore("a store mark is not a varint".to_owned()))
}

impl Keys<'_> {
    fn mark_key(&self, mark: Mark, identity: &str) -> Result<Vec<u8>, StorageError> {
        Ok(Key::new(MARKS)
            .tag(mark as u8)
            .ordinal(self.ordinal(Kind::Identity, identity)?)
            .into_bytes())
    }

    pub(crate) fn mark_read(
        &mut self,
        mark: Mark,
        identity: &str,
    ) -> Result<Option<u64>, StorageError> {
        self.read(&self.mark_key(mark, identity)?)?
            .map(|bytes| decode(&bytes))
            .transpose()
    }

    pub(crate) fn mark_write(
        &mut self,
        mark: Mark,
        identity: &str,
        value: u64,
    ) -> Result<(), StorageError> {
        let key = self.mark_key(mark, identity)?;
        self.write(key, encode(value));
        Ok(())
    }

    pub(crate) fn mark_delete(&mut self, mark: Mark, identity: &str) -> Result<(), StorageError> {
        let key = self.mark_key(mark, identity)?;
        self.delete(key);
        Ok(())
    }
}
