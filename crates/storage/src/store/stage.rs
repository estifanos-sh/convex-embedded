use crate::store::StorageError;
use crate::store::receivers::scoped;

scoped! { Stage }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileStage {
    pub stage: u64,
    pub chunk: usize,
}

impl Stage<'_> {
    pub fn open(&self) -> Result<FileStage, StorageError> {
        self.store.read(|txn| {
            let chunk = crate::store::Txn::chunk_bytes();
            let stage = txn.stage_open()?;
            Ok(FileStage { stage, chunk })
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
