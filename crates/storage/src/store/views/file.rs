use super::{scoped, subviews};
use crate::store::{
    millis, wall_ms, FileMetadata, FileStore, IdMapping, IdMappingContent, OriginKind,
    PendingUpload, StorageError, UploadLease,
};

scoped! { File, Meta }

subviews!(File { meta: Meta });

impl File<'_> {
    pub fn read(&self, storage_id: &str) -> Result<Option<FileMetadata>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver
                .keys(&mut |keys| keys.file_read(&identity, storage_id))
        })
    }

    pub fn delete(&self, storage_id: &str) -> Result<(), StorageError> {
        self.store.read(|txn| {
            let now = millis(wall_ms()?);
            let existing = txn.id_read("_storage", storage_id)?;
            let deleted = IdMapping {
                table: "_storage".to_owned(),
                local_id: storage_id.to_owned(),
                mapping: IdMappingContent::Deleted {
                    convex_id: existing
                        .as_ref()
                        .and_then(|mapping| mapping.convex_id().map(str::to_owned)),
                },
                created_time: existing
                    .as_ref()
                    .map_or(now, |mapping| mapping.created_time),
                updated_time: now,
            };
            // A file whose upload is still held keeps its bytes and its upload: the mutations
            // queued before this delete replay against the hosted file, and the delete's own
            // replay removes it there. The upload's completion drops the bytes.
            txn.atomic(|| {
                let identity = txn.identity_key.read();
                let uploading = txn
                    .driver
                    .keys(&mut |keys| keys.upload_read(&identity, storage_id))?
                    .is_some();
                txn.driver.keys(&mut |keys| {
                    keys.file_delete(&identity, storage_id);
                    if !uploading {
                        keys.blob_delete(&identity, storage_id);
                    }
                    Ok(())
                })?;
                txn.id_write(&deleted)?;
                if uploading {
                    txn.origin_blob_retire(storage_id)?;
                } else {
                    txn.origin_delete(OriginKind::Blob, storage_id.as_bytes())?;
                }
                txn.origin_id_mapping_write(&deleted)
            })
        })
    }

    /// Stores a file; its bytes move into the store, so the caller's buffer is the only copy
    /// it hands over.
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
            txn.atomic(|| {
                txn.origin_blob_write(&metadata, &bytes)?;
                let mut bytes = Some(bytes);
                txn.driver.keys(&mut |keys| {
                    keys.blob_write(
                        &txn.identity_key.read(),
                        &metadata.storage_id,
                        bytes.take().unwrap_or_default(),
                    );
                    Ok(())
                })?;
                txn.file_meta_write(&metadata)?;
                txn.id_write(&mapping)?;
                txn.upload_write(&upload)?;
                txn.origin_id_mapping_write(&mapping)?;
                txn.origin_upload_write(&upload)
            })
        })
    }
}

impl Meta<'_> {
    pub fn write(&self, metadata: &FileMetadata) -> Result<(), StorageError> {
        self.store.read(|txn| txn.file_meta_write(metadata))
    }
}
