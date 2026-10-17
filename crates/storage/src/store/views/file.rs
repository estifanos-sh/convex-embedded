use base64::Engine as _;

use super::scoped;
use crate::arena::Arenas;
use crate::store::{
    FileMetadata, FileStoreInput, IdMapping, IdMappingContent, Lease, PendingUpload, StorageError,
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

    /// The bytes the hex digest `sha256` names: their content id, size, and the bytes a chunk
    /// holds; `None` when the store holds none.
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

    /// Hands chunk `index` of `content` to `visit`, once its record's checksum holds; `false`
    /// once the bytes are gone: a body read across calls whose file was deleted between them reads
    /// as absent.
    pub fn chunk(
        &self,
        content: u64,
        index: u32,
        visit: &mut dyn FnMut(&[u8]),
    ) -> Result<bool, StorageError> {
        self.store.read(|txn| {
            let Some((arena, at, len)) = Self::record(txn, content, index)? else {
                return Ok(false);
            };
            txn.driver
                .arenas()
                .read(arena, at, len, visit)
                .map_err(|error| txn.driver.failed(error))?;
            Ok(true)
        })
    }

    /// Appends chunk `index` of `content` to `out`, read in place once its record's checksum
    /// holds, after `head` has written what goes before it for its length; `false` once the
    /// bytes are gone, as [`Self::chunk`] answers.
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

    /// Where chunk `index` of `content` lies: its arena, its record's offset and its length.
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

    /// Stores the file whose bytes `stage` holds: one commit publishes them with the file's
    /// metadata, id mapping, pending upload and hold. A digest other than the one `input`
    /// expects refuses the file and drops the stage.
    pub fn write(&self, stage: u64, input: FileStoreInput) -> Result<FileMetadata, StorageError> {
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
                        "The stored file's sha256 {actual} does not match the expected {expected}."
                    )));
                }
            }
            let FileStoreInput {
                storage_id,
                content_type,
                source,
                sha256: _,
                created_time,
                updated_time,
            } = input;
            let metadata = FileMetadata {
                storage_id,
                sha256: value::Hex::encode(&sha256),
                size,
                content_type,
                source,
                created_time,
                updated_time,
            };
            let mapping = IdMapping {
                table: "_storage".to_owned(),
                local_id: metadata.storage_id.clone(),
                mapping: IdMappingContent::Local,
                created_time,
                updated_time,
            };
            let upload = PendingUpload {
                local_storage_id: metadata.storage_id.clone(),
                sha256: metadata.sha256.clone(),
                size,
                content_type: metadata.content_type.clone(),
                lease: Lease::Free,
                receipt: None,
                created_time,
                updated_time,
            };
            txn.atomic(|| {
                txn.stage_publish(stage)?;
                txn.file_hold_here(&metadata.storage_id, &sha256)?;
                txn.origin_blob_write(&metadata)?;
                txn.file_meta_write(&metadata)?;
                txn.id_write(&mapping)?;
                txn.upload_write(&upload)?;
                txn.origin_id_mapping_write(&mapping)?;
                txn.origin_upload_write(&upload)
            })?;
            txn.stage_forget(stage);
            Ok(metadata)
        })
    }
}
