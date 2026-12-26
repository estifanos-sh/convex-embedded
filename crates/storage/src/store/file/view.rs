use base64::Engine as _;

use crate::arena::Arenas;
use crate::store::receivers::scoped;
use crate::store::{FileMetadata, FileStoreInput, StorageError};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileBody {
    pub content: u64,
    pub size: u64,
    pub chunk: usize,
}
use crate::types::Walk;

scoped! { File }

pub const CHUNK_ROOM: usize = crate::arena::ROOM;

/// docs/spec/runtime/dispatch.yaml, Fetched
pub const CHUNK_BYTES: usize = crate::arena::CHUNK;

impl File<'_> {
    pub fn read(&self, storage_id: &str) -> Result<Option<FileMetadata>, StorageError> {
        self.store.snapshot(|txn| {
            let identity = txn.identity_key.read();
            txn.driver
                .keys(&mut |keys| keys.file_read(&identity, storage_id))
        })
    }

    pub fn page(&self, page: &Walk<'_>) -> Result<Vec<FileMetadata>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver.keys(&mut |keys| keys.file_page(&identity, page))
        })
    }

    pub fn body(&self, sha256: &str) -> Result<Option<FileBody>, StorageError> {
        let Some(sha256) = value::Hex::array::<32>(sha256) else {
            return Ok(None);
        };
        self.store.read(|txn| {
            let chunk = crate::store::Txn::chunk_bytes();
            let content = txn.driver.keys(&mut |keys| keys.content_read(&sha256))?;
            Ok(content.map(|content| FileBody {
                content: content.id,
                size: content.size,
                chunk,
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
        self.store.read(|txn| {
            let Some((arena, at, len)) = Self::record(txn, content, index)? else {
                return Ok(false);
            };
            head(out, usize::try_from(len).unwrap_or(usize::MAX));
            txn.driver
                .arenas()
                .read_into(arena, at, len, out)
                .map_err(|error| txn.driver.failed(error))?;
            Ok(true)
        })
    }

    /// docs/spec/sync/seal.yaml, Streamed
    pub fn sealed_head(&self, storage_id: &str) -> Result<Option<Vec<u8>>, StorageError> {
        self.store.read(|txn| txn.file_sealed_head(storage_id))
    }

    /// docs/spec/sync/seal.yaml, Streamed
    pub fn head(&self, content: u64) -> Result<Option<Vec<u8>>, StorageError> {
        let mut bytes = vec![0; CHUNK_ROOM];
        if !self.read_chunk(content, 0, &mut bytes, &mut |_, _| {})? {
            return Ok(None);
        }
        Ok(Some(bytes.split_off(CHUNK_ROOM)))
    }

    fn record(
        txn: &crate::store::Txn<'_>,
        content: u64,
        index: u32,
    ) -> Result<Option<(u8, u64, u64)>, StorageError> {
        let Some(body) = txn.driver.keys(&mut |keys| keys.body_read(content))? else {
            return Ok(None);
        };
        Ok(body
            .runs
            .at(index)
            .map(|at| (body.arena, at, Arenas::chunk(body.size, index))))
    }

    pub fn write(&self, stage: u64, input: FileStoreInput) -> Result<FileMetadata, StorageError> {
        self.stored(stage, input, true)
    }

    /// docs/spec/fields/sealed.yaml, Attached
    pub fn keep(&self, stage: u64, input: FileStoreInput) -> Result<FileMetadata, StorageError> {
        self.stored(stage, input, false)
    }

    pub fn unnamed(&self, storage_id: &str) -> Result<bool, StorageError> {
        self.store.read(|txn| txn.file_unnamed(storage_id))
    }

    pub fn name(&self, storage_id: &str) -> Result<bool, StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                if !txn.file_unnamed(storage_id)? {
                    return Ok(false);
                }
                let identity = txn.identity_key.read();
                let metadata = txn
                    .driver
                    .keys(&mut |keys| keys.file_read(&identity, storage_id))?;
                drop(identity);
                match metadata {
                    Some(metadata) => txn.file_upload(&metadata).map(|()| true),
                    None => Ok(false),
                }
            })
        })
    }

    pub fn seal(&self, storage_id: &str, stage: u64) -> Result<FileMetadata, StorageError> {
        self.store.read(|txn| {
            let sealed = txn.atomic(|| {
                if !txn.file_unnamed(storage_id)? {
                    return Err(StorageError::InvalidArgument(format!(
                        "file {storage_id} was named before it was sealed"
                    )));
                }
                let identity = txn.identity_key.read();
                let metadata = txn
                    .driver
                    .keys(&mut |keys| keys.file_read(&identity, storage_id))?;
                drop(identity);
                let metadata = metadata.ok_or(StorageError::Ended)?;
                txn.file_reseal(stage, &metadata)
            });
            match sealed {
                Ok(sealed) => {
                    txn.stage_forget(stage);
                    Ok(sealed)
                }
                Err(error) => {
                    txn.stage_discard(stage);
                    Err(error)
                }
            }
        })
    }

    /// docs/spec/files/hosted.yaml, Rows
    pub fn told(&self, result_key: &str) -> Result<Vec<(String, crate::HostedFile)>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            let told = txn
                .driver
                .keys(&mut |keys| keys.files_told(&identity, result_key, None))?;
            drop(identity);
            let mut files = Vec::with_capacity(told.len());
            for (hosted, file) in told {
                let mapping = txn
                    .id_hosted("_storage", &hosted)?
                    .ok_or_else(|| crate::store::file::unmapped(&hosted))?;
                files.push((mapping.local_id, file));
            }
            Ok(files)
        })
    }

    fn stored(
        &self,
        stage: u64,
        input: FileStoreInput,
        named: bool,
    ) -> Result<FileMetadata, StorageError> {
        self.store.read(|txn| {
            let (sha256, size) = txn.stage_digest(stage)?;
            let size = i64::try_from(size).map_err(|_| {
                StorageError::InvalidArgument("the file is too large to size".to_owned())
            })?;
            if let Some(expected) = &input.sha256 {
                let actual = base64::engine::general_purpose::STANDARD.encode(sha256);
                if *expected != actual {
                    txn.stage_discard(stage);
                    return Err(StorageError::InvalidArgument(format!(
                        "Sha256 mismatch. Expected: {expected} Actual: {actual}"
                    )));
                }
            }
            let FileStoreInput {
                storage_id,
                content_type,
                sha256: _,
                created_time,
                updated_time,
            } = input;
            let metadata = FileMetadata {
                storage_id,
                sha256: value::Hex::encode(&sha256),
                size,
                content_type,
                created_time: Some(created_time),
                updated_time,
                state: crate::FileState::Own {
                    seal: crate::FileSeal::Plain,
                },
            };
            txn.atomic(|| {
                if named {
                    txn.file_store(stage, &metadata)
                } else {
                    txn.file_keep(stage, &metadata)
                }
            })?;
            txn.stage_forget(stage);
            Ok(metadata)
        })
    }
}

impl crate::store::Txn<'_> {
    /// docs/spec/sync/seal.yaml, Streamed
    pub(crate) fn file_sealed_head(
        &self,
        storage_id: &str,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        let identity = self.identity_key.read();
        let metadata = self
            .driver
            .keys(&mut |keys| keys.file_read(&identity, storage_id))?;
        let Some(sha256) = metadata
            .filter(FileMetadata::sealed)
            .and_then(|metadata| value::Hex::array::<32>(&metadata.sha256))
        else {
            return Ok(None);
        };
        let Some(content) = self.driver.keys(&mut |keys| keys.content_read(&sha256))? else {
            return Ok(None);
        };
        let Some((arena, at, len)) = File::record(self, content.id, 0)? else {
            return Ok(None);
        };
        let mut bytes = vec![0; CHUNK_ROOM];
        self.driver
            .arenas()
            .read_into(arena, at, len, &mut bytes)
            .map_err(|error| self.driver.failed(error))?;
        Ok(Some(bytes.split_off(CHUNK_ROOM)))
    }
}
