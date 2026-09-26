//! Per-identity high marks the store raises on commit, each `[MARKS][mark][identity]` → a
//! varint: a one-field commit carries its mark in a few bytes rather than a text bootstrap row.

use super::key::Key;
use super::Keys;
use crate::error::StorageError;

const MARKS: u8 = 0x11;

/// A mark the store keeps per identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mark {
    /// The highest commit sequence the identity reserved.
    CommitSeq = 0,
}

fn key(mark: Mark, identity: &str) -> Vec<u8> {
    Key::new(MARKS).tag(mark as u8).text(identity).into_bytes()
}

fn encode(mut value: u64) -> Vec<u8> {
    let mut out = Vec::with_capacity(10);
    loop {
        let low = value.to_le_bytes()[0] & 0x7f;
        value >>= 7;
        if value == 0 {
            out.push(low);
            return out;
        }
        out.push(low | 0x80);
    }
}

#[cold]
fn corrupt() -> StorageError {
    StorageError::IncompatibleStore("a store mark is not a varint".to_owned())
}

fn decode(bytes: &[u8]) -> Result<u64, StorageError> {
    let mut value = 0u64;
    for (at, &byte) in bytes.iter().enumerate() {
        let shift = u32::try_from(at * 7).map_err(|_| corrupt())?;
        if shift >= 64 {
            return Err(corrupt());
        }
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return if at + 1 == bytes.len() {
                Ok(value)
            } else {
                Err(corrupt())
            };
        }
    }
    Err(corrupt())
}

impl Keys<'_> {
    pub(crate) fn mark_read(
        &mut self,
        mark: Mark,
        identity: &str,
    ) -> Result<Option<u64>, StorageError> {
        self.read(&key(mark, identity))?
            .map(|bytes| decode(&bytes))
            .transpose()
    }

    pub(crate) fn mark_write(&mut self, mark: Mark, identity: &str, value: u64) {
        self.write(key(mark, identity), encode(value));
    }

    pub(crate) fn mark_delete(&mut self, mark: Mark, identity: &str) {
        self.delete(key(mark, identity));
    }
}
