use super::scoped;
use crate::store::StorageError;

scoped! { Stage }

/// A stage a write streams a file's bytes into: its handle, and the bytes a chunk holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileStage {
    pub stage: u64,
    pub chunk: usize,
}

impl Stage<'_> {
    /// Opens a stage in the active arena; nothing is written until a chunk is whole.
    pub fn open(&self) -> Result<FileStage, StorageError> {
        self.store.read(|txn| {
            let chunk = crate::store::Txn::chunk_bytes();
            let stage = txn.stage_open()?;
            Ok(FileStage { stage, chunk })
        })
    }

    /// Appends a piece of any length to `stage`; each chunk it completes is one arena record.
    pub fn append(&self, stage: u64, piece: &[u8]) -> Result<(), StorageError> {
        self.store.read(|txn| txn.stage_append(stage, piece))
    }

    /// The hex digest and size of what `stage` holds so far.
    pub fn digest(&self, stage: u64) -> Result<(String, u64), StorageError> {
        self.store.read(|txn| {
            let (sha256, size) = txn.stage_digest(stage)?;
            Ok((value::Hex::encode(&sha256), size))
        })
    }

    /// Drops `stage`, whose records are dead from now on. Discarding a stage already gone does
    /// nothing.
    pub fn discard(&self, stage: u64) {
        self.store.read(|txn| txn.stage_discard(stage));
    }
}
