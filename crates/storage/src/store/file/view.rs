use base64::Engine as _;

use crate::arena::{Arenas, CHUNK};
use crate::store::receivers::scoped;
use crate::store::{FileMetadata, FileSeal, FileState, FileStoreInput, StorageError, Txn};
use crate::types::Walk;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileBody {
    pub content: u64,
    pub size: u64,
    pub chunk: usize,
}

scoped! { Files }

const OWN: FileState = FileState::Own {
    seal: FileSeal::Plain,
};

pub const CHUNK_ROOM: usize = crate::arena::ROOM;

/// docs/spec/runtime/dispatch.yaml, Fetched
pub const CHUNK_BYTES: usize = CHUNK;

impl Files<'_> {
    pub fn read(&self, storage_id: &str) -> Result<Option<FileMetadata>, StorageError> {
        self.store
            .snapshot(|txn| txn.own(&mut |keys, identity| keys.file_read(identity, storage_id)))
    }

    pub fn page(&self, page: &Walk<'_>) -> Result<Vec<FileMetadata>, StorageError> {
        self.store
            .read(|txn| txn.own(&mut |keys, identity| keys.file_page(identity, page)))
    }

    pub fn body(&self, sha256: &str) -> Result<Option<FileBody>, StorageError> {
        let Some(sha256) = value::Hex::array::<32>(sha256) else {
            return Ok(None);
        };
        self.store.read(|txn| {
            let content = txn.driver.keys(&mut |keys| keys.content_read(&sha256))?;
            Ok(content.map(|content| FileBody {
                content: content.id,
                size: content.size,
                chunk: CHUNK,
            }))
        })
    }

    pub fn read_chunk(
        &self,
        content: u64,
        index: u32,
        out: &mut Vec<u8>,
        head: &mut dyn FnMut(&mut Vec<u8>, usize),
    ) -> Result<bool, StorageError> {
        self.store
            .read(|txn| txn.chunk_read(content, index, out, head))
    }

    /// docs/spec/sync/seal.yaml, Streamed
    pub fn sealed_head(&self, storage_id: &str) -> Result<Option<Vec<u8>>, StorageError> {
        self.store.read(|txn| txn.file_sealed_head(storage_id))
    }

    /// docs/spec/sync/seal.yaml, Streamed
    pub fn head(&self, content: u64) -> Result<Option<Vec<u8>>, StorageError> {
        self.store.read(|txn| txn.content_head(content))
    }

    pub fn write(&self, stage: u64, input: FileStoreInput) -> Result<FileMetadata, StorageError> {
        self.stored(stage, input, OWN, true)
    }

    /// docs/spec/files/storage.yaml, Local
    pub fn write_local(
        &self,
        stage: u64,
        input: FileStoreInput,
    ) -> Result<FileMetadata, StorageError> {
        self.stored(stage, input, FileState::Local, false)
    }

    /// docs/spec/files/storage.yaml, Delete
    pub fn remove(&self, storage_id: &str) -> Result<(), StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.file_delete(storage_id)))
    }

    /// docs/spec/fields/sealed.yaml, Attached
    pub fn keep(&self, stage: u64, input: FileStoreInput) -> Result<FileMetadata, StorageError> {
        self.stored(stage, input, OWN, false)
    }

    pub fn unnamed(&self, storage_id: &str) -> Result<bool, StorageError> {
        self.store
            .read(|txn| Ok(txn.file_unnamed(storage_id)?.is_some()))
    }

    pub fn name(&self, storage_id: &str) -> Result<bool, StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                let unnamed = txn.file_unnamed(storage_id)?;
                if let Some(metadata) = &unnamed {
                    txn.file_upload(metadata)?;
                }
                Ok(unnamed.is_some())
            })
        })
    }

    pub fn seal(&self, storage_id: &str, stage: u64) -> Result<FileMetadata, StorageError> {
        self.store.read(|txn| {
            let sealed = txn.atomic(|| {
                let metadata = txn.file_unnamed(storage_id)?.ok_or_else(|| {
                    StorageError::InvalidArgument(format!(
                        "file {storage_id} was named before it was sealed"
                    ))
                })?;
                txn.file_reseal(stage, metadata)
            });
            match &sealed {
                Ok(_) => txn.stage_forget(stage),
                Err(_) => txn.stage_discard(stage),
            }
            sealed
        })
    }

    fn stored(
        &self,
        stage: u64,
        input: FileStoreInput,
        held: FileState,
        named: bool,
    ) -> Result<FileMetadata, StorageError> {
        self.store.read(|txn| {
            let (sha256, size) = txn.stage_digest(stage)?;
            let size = super::file_size(size)?;
            let actual = base64::engine::general_purpose::STANDARD.encode(sha256);
            if let Some(expected) = input.sha256.as_ref().filter(|sha| **sha != actual) {
                txn.stage_discard(stage);
                return Err(StorageError::InvalidArgument(format!(
                    "Sha256 mismatch. Expected: {expected} Actual: {actual}"
                )));
            }
            let metadata = FileMetadata {
                storage_id: input.storage_id,
                sha256: value::Hex::encode(&sha256),
                size,
                content_type: input.content_type,
                created_time: Some(input.created_time),
                updated_time: input.updated_time,
                state: held,
            };
            txn.atomic(|| {
                txn.file_keep(stage, &metadata)?;
                if named {
                    txn.file_upload(&metadata)?;
                }
                Ok(())
            })?;
            txn.stage_forget(stage);
            Ok(metadata)
        })
    }
}

impl Txn<'_> {
    fn chunk_read(
        &self,
        content: u64,
        index: u32,
        out: &mut Vec<u8>,
        head: &mut dyn FnMut(&mut Vec<u8>, usize),
    ) -> Result<bool, StorageError> {
        let Some(body) = self.driver.keys(&mut |keys| keys.body_read(content))? else {
            return Ok(false);
        };
        let Some(at) = body.runs.at(index) else {
            return Ok(false);
        };
        let len = Arenas::chunk(body.size, index);
        head(out, usize::try_from(len).unwrap_or(usize::MAX));
        self.driver
            .arenas()
            .read_into(body.arena, at, len, out)
            .map_err(|error| self.driver.failed(error))?;
        Ok(true)
    }

    fn content_head(&self, content: u64) -> Result<Option<Vec<u8>>, StorageError> {
        let mut bytes = vec![0; CHUNK_ROOM];
        let read = self.chunk_read(content, 0, &mut bytes, &mut |_, _| {})?;
        Ok(read.then(|| bytes.split_off(CHUNK_ROOM)))
    }

    /// docs/spec/sync/seal.yaml, Streamed
    pub(crate) fn file_sealed_head(
        &self,
        storage_id: &str,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        let metadata = self.own(&mut |keys, identity| keys.file_read(identity, storage_id))?;
        let Some(sha256) = metadata
            .filter(FileMetadata::sealed)
            .and_then(|metadata| value::Hex::array::<32>(&metadata.sha256))
        else {
            return Ok(None);
        };
        match self.driver.keys(&mut |keys| keys.content_read(&sha256))? {
            Some(content) => self.content_head(content.id),
            None => Ok(None),
        }
    }
}
