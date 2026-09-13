use super::{
    combine_rollback, lock, row_to_file_metadata, row_to_id_mapping, sql, text_value, wall_ms,
    EmbeddedStore, FileMetadata, FileStore, IdMapping, IdMappingContent, OriginKind, PendingUpload,
    StorageError, UploadLease, Value,
};

impl EmbeddedStore {
    pub fn file_meta_write(&self, metadata: &FileMetadata) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.file_meta_write_unlocked(metadata)
    }

    pub(super) fn file_meta_write_unlocked(
        &self,
        metadata: &FileMetadata,
    ) -> Result<(), StorageError> {
        self.driver.execute(
            sql::assets::write_file(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(metadata.storage_id.clone()),
                text_value(metadata.sha256.clone()),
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

    pub fn file_read(&self, storage_id: &str) -> Result<Option<FileMetadata>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.driver.run_row(
            sql::assets::read_file(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(storage_id.to_owned()),
            ],
            row_to_file_metadata,
        )
    }

    pub fn file_delete(&self, storage_id: &str) -> Result<(), StorageError> {
        let now = wall_ms()? as i64;
        let _guard = lock(&self.operation_lock);
        let existing = self.driver.run_row(
            sql::replication::read_id_mapping(),
            vec![
                text_value(self.identity_key.clone()),
                text_value("_storage".to_owned()),
                text_value(storage_id.to_owned()),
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
        self.transaction_begin_unlocked()?;
        let written: Result<(), StorageError> = (|| {
            self.driver.execute(
                sql::ledger::delete_blob(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(storage_id.to_owned()),
                ],
            )?;
            self.driver.execute(
                sql::assets::delete_file(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(storage_id.to_owned()),
                ],
            )?;
            self.driver.execute(
                sql::assets::delete_upload(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(storage_id.to_owned()),
                ],
            )?;
            self.id_write_unlocked(&deleted)?;
            self.origin_delete_unlocked(OriginKind::Blob, storage_id.as_bytes())?;
            self.origin_delete_unlocked(OriginKind::Upload, storage_id.as_bytes())?;
            self.origin_id_mapping_write_unlocked(&deleted)
        })();
        match written {
            Ok(()) => match self.transaction_commit_unlocked() {
                Ok(()) => Ok(()),
                Err(e) => {
                    let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                    Err(combine_rollback(e, rolled))
                }
            },
            Err(e) => {
                let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                Err(combine_rollback(e, rolled))
            }
        }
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

        let _guard = lock(&self.operation_lock);
        self.transaction_begin_unlocked()?;
        let written: Result<(), StorageError> = (|| {
            self.driver.execute(
                sql::ledger::write_blob(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(input.metadata.storage_id.clone()),
                    Value::Blob(input.bytes.clone()),
                ],
            )?;
            self.file_meta_write_unlocked(&input.metadata)?;
            self.id_write_unlocked(&mapping)?;
            self.upload_write_unlocked(&upload)?;
            self.origin_blob_write_unlocked(input)?;
            self.origin_id_mapping_write_unlocked(&mapping)?;
            self.origin_upload_write_unlocked(&upload)
        })();
        match written {
            Ok(()) => match self.transaction_commit_unlocked() {
                Ok(()) => Ok(()),
                Err(e) => {
                    let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                    Err(combine_rollback(e, rolled))
                }
            },
            Err(e) => {
                let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                Err(combine_rollback(e, rolled))
            }
        }
    }
}
