use super::{
    millis, row_to_file_metadata, row_to_id_mapping, sql, text_value, wall_ms, EmbeddedStore,
    FileMetadata, FileStore, IdMapping, IdMappingContent, OriginKind, PendingUpload, StorageError,
    Txn, UploadLease, Value,
};

impl EmbeddedStore {
    pub fn file_meta_write(&self, metadata: &FileMetadata) -> Result<(), StorageError> {
        let txn = self.lock();
        txn.file_meta_write(metadata)
    }

    pub fn file_read(&self, storage_id: &str) -> Result<Option<FileMetadata>, StorageError> {
        let txn = self.lock();
        txn.driver.run_row(
            sql::assets::read_file(),
            vec![text_value(&txn.identity_key), text_value(storage_id)],
            row_to_file_metadata,
        )
    }

    pub fn file_delete(&self, storage_id: &str) -> Result<(), StorageError> {
        let now = millis(wall_ms()?);
        let txn = self.lock();
        let existing = txn.driver.run_row(
            sql::replication::read_id_mapping(),
            vec![
                text_value(&txn.identity_key),
                text_value("_storage"),
                text_value(storage_id),
            ],
            row_to_id_mapping,
        )?;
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
        txn.atomic(|| {
            txn.driver.execute(
                sql::ledger::delete_blob(),
                vec![text_value(&txn.identity_key), text_value(storage_id)],
            )?;
            txn.driver.execute(
                sql::assets::delete_file(),
                vec![text_value(&txn.identity_key), text_value(storage_id)],
            )?;
            txn.driver.execute(
                sql::assets::delete_upload(),
                vec![text_value(&txn.identity_key), text_value(storage_id)],
            )?;
            txn.id_write(&deleted)?;
            txn.origin_delete(OriginKind::Blob, storage_id.as_bytes())?;
            txn.origin_delete(OriginKind::Upload, storage_id.as_bytes())?;
            txn.origin_id_mapping_write(&deleted)
        })
    }

    pub fn file_write(&self, input: &FileStore) -> Result<(), StorageError> {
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

        let txn = self.lock();
        txn.atomic(|| {
            txn.driver.execute(
                sql::ledger::write_blob(),
                vec![
                    text_value(&txn.identity_key),
                    text_value(&input.metadata.storage_id),
                    Value::Blob(input.bytes.clone()),
                ],
            )?;
            txn.file_meta_write(&input.metadata)?;
            txn.id_write(&mapping)?;
            txn.upload_write(&upload)?;
            txn.origin_blob_write(input)?;
            txn.origin_id_mapping_write(&mapping)?;
            txn.origin_upload_write(&upload)
        })
    }
}

impl Txn<'_> {
    pub(super) fn file_meta_write(&self, metadata: &FileMetadata) -> Result<(), StorageError> {
        self.driver.execute(
            sql::assets::write_file(),
            vec![
                text_value(&self.identity_key),
                text_value(&metadata.storage_id),
                text_value(&metadata.sha256),
                Value::from_i64(metadata.size),
                metadata
                    .content_type
                    .clone()
                    .map_or(Value::Null, text_value),
                metadata.source.clone().map_or(Value::Null, text_value),
                Value::from_i64(metadata.created_time),
                Value::from_i64(metadata.updated_time),
            ],
        )
    }
}
