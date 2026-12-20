//! docs/spec/storage/layout.md, Marks

use super::Keys;
use super::key::Key;
use super::names::Kind;
use crate::error::StorageError;

pub(crate) const MARKS: u8 = 0x11;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mark {
    CommitSeq = 0,
    CreationTimeFloor = 1,
}

fn decode(bytes: &[u8]) -> Result<u64, StorageError> {
    let mut reader = value::Reader::new(bytes);
    reader
        .u64()
        .and_then(|value| reader.finish().map(|()| value))
        .map_err(|_| {
            StorageError::corrupt("a store mark", "a store mark is not a varint".to_owned())
        })
}

impl Keys<'_> {
    fn mark_key(&self, mark: Mark, identity: &str) -> Result<Key, StorageError> {
        let ordinal = self.ordinal(Kind::Identity, identity)?;
        Ok(self.key(MARKS).tag(mark as u8).ordinal(ordinal))
    }

    pub(crate) fn mark_read(
        &mut self,
        mark: Mark,
        identity: &str,
    ) -> Result<Option<u64>, StorageError> {
        self.decoded(self.mark_key(mark, identity)?, decode)
    }

    pub(crate) fn mark_write(
        &mut self,
        mark: Mark,
        identity: &str,
        value: u64,
    ) -> Result<(), StorageError> {
        let key = self.mark_key(mark, identity)?;
        self.write_with(key, &mut |out| value::Writer::varint(out, value));
        Ok(())
    }

    pub(crate) fn mark_delete(&mut self, mark: Mark, identity: &str) -> Result<(), StorageError> {
        let key = self.mark_key(mark, identity)?;
        self.delete(key);
        Ok(())
    }
}
