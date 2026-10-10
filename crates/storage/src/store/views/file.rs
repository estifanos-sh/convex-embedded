use super::scoped;
use crate::store::{
    FileMetadata, FileStore, IdMapping, IdMappingContent, PendingUpload, StorageError, UploadLease,
};

/// The bytes one digest names: their content id, size, and the bytes a chunk holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FileBody {
    pub content: u64,
    pub size: u64,
    pub chunk: usize,
}
use crate::types::Walk;

scoped! { File }

impl File<'_> {
    pub fn read(&self, storage_id: &str) -> Result<Option<FileMetadata>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver
                .keys(&mut |keys| keys.file_read(&identity, storage_id))
        })
    }

    /// The files `page` walks.
    pub fn page(&self, page: &Walk<'_>) -> Result<Vec<FileMetadata>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver.keys(&mut |keys| keys.file_page(&identity, page))
        })
    }

    /// Whether any hosted file a held page names still waits for its bytes.
    pub fn waiting(&self) -> Result<bool, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver.keys(&mut |keys| keys.download_has(&identity))
        })
    }

    pub fn delete(&self, storage_id: &str) -> Result<(), StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.file_delete(storage_id)))
    }

    /// The bytes `sha256` names: their content id, size, and the bytes a chunk holds.
    pub fn body(&self, sha256: &[u8; 32]) -> Result<Option<FileBody>, StorageError> {
        self.store.read(|txn| {
            let chunk = crate::store::Txn::chunk_bytes();
            let content = txn.driver.keys(&mut |keys| keys.content_read(sha256))?;
            Ok(content.map(|content| FileBody {
                content: content.id,
                size: content.size,
                chunk,
            }))
        })
    }

    /// Chunk `index` of `content`, or `None` once the bytes are gone: a body read across calls
    /// whose file was deleted between them reads as absent.
    pub fn chunk(&self, content: u64, index: u32) -> Result<Option<Vec<u8>>, StorageError> {
        self.store.read(|txn| {
            let mut out = None;
            txn.driver.keys(&mut |keys| {
                keys.chunk_read(content, index, &mut |bytes| out = Some(bytes.to_vec()))
            })?;
            Ok(out)
        })
    }

    /// Stores a file: its bytes are staged a chunk per commit, and one commit publishes them with
    /// the file's metadata, id mapping, pending upload and hold. A digest or size other than the
    /// metadata names refuses the file and drops the stage.
    pub fn write(&self, input: FileStore) -> Result<(), StorageError> {
        self.store.read(|txn| {
            let now = input.metadata.updated_time;
            let mapping = IdMapping {
                table: "_storage".to_owned(),
                local_id: input.metadata.storage_id.clone(),
                mapping: IdMappingContent::Local,
                created_time: input.metadata.created_time,
                updated_time: now,
            };
            let upload = PendingUpload {
                local_storage_id: input.metadata.storage_id.clone(),
                sha256: input.metadata.sha256.clone(),
                size: input.metadata.size,
                content_type: input.metadata.content_type.clone(),
                lease: UploadLease::Pending,
                created_time: input.metadata.created_time,
                updated_time: now,
            };

            let FileStore { bytes, metadata } = input;
            let stage = txn.stage_bytes(&bytes)?;
            drop(bytes);
            let (sha256, size) = txn.stage_digest(stage)?;
            let expected = crate::store::content::sha256_hex_decode(&metadata.sha256);
            if expected != Some(sha256) || i64::try_from(size).ok() != Some(metadata.size) {
                txn.stage_discard(stage)?;
                return Err(StorageError::InvalidArgument(
                    "the file's bytes are not the digest and size its metadata names".to_owned(),
                ));
            }
            txn.atomic(|| {
                txn.stage_publish(stage)?;
                txn.file_hold_here(&metadata.storage_id, &sha256)?;
                txn.origin_blob_write(&metadata)?;
                txn.file_meta_write(&metadata)?;
                txn.id_write(&mapping)?;
                txn.upload_write(&upload)?;
                txn.origin_id_mapping_write(&mapping)?;
                txn.origin_upload_write(&upload)
            })
        })
    }
}
