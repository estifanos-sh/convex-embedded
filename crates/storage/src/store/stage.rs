use crate::store::StorageError;
use crate::store::receivers::{Lifecycle, Stepped};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileStage {
    pub stage: u64,
    pub chunk: usize,
}

impl Lifecycle<'_, Stepped> {
    pub fn stage(&self) -> Result<FileStage, StorageError> {
        self.store.read(|txn| {
            Ok(FileStage {
                stage: txn.stage_open()?,
                chunk: crate::arena::CHUNK,
            })
        })
    }

    pub fn append(&self, stage: u64, piece: &[u8]) -> Result<(), StorageError> {
        self.store.read(|txn| txn.stage_append(stage, piece))
    }

    pub fn digest(&self, stage: u64) -> Result<(String, u64), StorageError> {
        self.store.read(|txn| {
            let (sha256, size) = txn.stage_digest(stage)?;
            Ok((value::Hex::encode(&sha256), size))
        })
    }

    pub fn discard(&self, stage: u64) {
        self.store.read(|txn| txn.stage_discard(stage));
    }
}
