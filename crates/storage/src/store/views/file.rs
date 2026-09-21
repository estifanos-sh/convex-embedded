use super::Scope;
use crate::store::{
    millis, row_to_file_metadata, row_to_id_mapping, sql, text_value, wall_ms, FileMetadata,
    FileStore, IdMapping, IdMappingContent, OriginKind, PendingUpload, StorageError, UploadLease,
    Value,
};

#[derive(Clone, Copy)]
pub struct File<'a> {
    pub(super) scope: Scope<'a>,
}

impl<'a> File<'a> {
    #[must_use]
    pub fn meta(&self) -> Meta<'a> {
        Meta { scope: self.scope }
    }

    pub fn read(&self, storage_id: &str) -> Result<Option<FileMetadata>, StorageError> {
        self.scope.run(|txn| {
            txn.driver.run_row(
                sql::assets::read_file(),
                vec![text_value(&txn.identity_key), text_value(storage_id)],
                row_to_file_metadata,
            )
        })
    }

    pub fn delete(&self, storage_id: &str) -> Result<(), StorageError> {
        self.scope.run(|txn| {
            let now = millis(wall_ms()?);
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
        })
    }

    pub fn write(&self, input: &FileStore) -> Result<(), StorageError> {
        self.scope.run(|txn| {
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
        })
    }
}

#[derive(Clone, Copy)]
pub struct Meta<'a> {
    pub(super) scope: Scope<'a>,
}

impl Meta<'_> {
    pub fn write(&self, metadata: &FileMetadata) -> Result<(), StorageError> {
        self.scope.run(|txn| txn.file_meta_write(metadata))
    }
}
