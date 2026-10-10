use super::scoped;
use crate::store::{
    FileMetadata, FileStore, IdMapping, IdMappingContent, PendingUpload, StorageError, UploadLease,
};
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
