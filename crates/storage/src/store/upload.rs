use super::{
    combine_rollback, lock, row_to_id_mapping, row_to_pending_upload, sql, text_value,
    EmbeddedStore, IdMapping, IdMappingContent, OriginKind, PendingUpload, StorageError,
    UploadLease, UploadLeaseWrite, Value,
};

impl EmbeddedStore {
    pub fn upload_write(&self, upload: &PendingUpload) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| {
            self.upload_write_unlocked(upload)?;
            self.origin_upload_write_unlocked(upload)
        })
    }

    pub(super) fn upload_write_unlocked(&self, upload: &PendingUpload) -> Result<(), StorageError> {
        self.driver.execute(
            sql::assets::write_upload(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(upload.local_storage_id.clone()),
                text_value(upload.sha256.clone()),
                Value::from_i64(upload.size),
                upload.content_type.clone().map_or(Value::Null, text_value),
                text_value(upload.lease.as_str().to_owned()),
                upload
                    .lease
                    .owner()
                    .map_or(Value::Null, |owner| text_value(owner.to_owned())),
                upload
                    .lease
                    .lease_until()
                    .map_or(Value::Null, Value::from_i64),
                Value::from_i64(upload.created_time),
                Value::from_i64(upload.updated_time),
            ],
        )
    }

    pub fn upload_read(&self) -> Result<Vec<PendingUpload>, StorageError> {
        let mut out = Vec::new();
        let _guard = lock(&self.operation_lock);
        self.driver.run_rows(
            sql::assets::read_uploads(),
            vec![text_value(self.identity_key.clone())],
            |row| {
                out.push(row_to_pending_upload(row)?);
                Ok(())
            },
        )?;
        Ok(out)
    }

    pub fn upload_has_pending(&self) -> Result<bool, StorageError> {
        let _guard = lock(&self.operation_lock);
        Ok(self
            .driver
            .run_row(
                sql::assets::uploads_has(),
                vec![text_value(self.identity_key.clone())],
                |_row| Ok(()),
            )?
            .is_some())
    }

    #[allow(clippy::too_many_lines)]
    pub fn upload_lease_write(
        &self,
        args: UploadLeaseWrite,
    ) -> Result<Option<PendingUpload>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| match args {
            UploadLeaseWrite::Claimed {
                local_storage_id: None,
                owner,
                now_ms,
                lease_until,
            } => {
                let candidate = self.driver.run_row(
                    sql::assets::upload_lease_pending_read(),
                    vec![
                        text_value(self.identity_key.clone()),
                        text_value(UploadLease::PENDING.to_owned()),
                        Value::from_i64(now_ms),
                        Value::from_i64(1),
                    ],
                    row_to_pending_upload,
                )?;
                let Some(candidate) = candidate else {
                    return Ok(None);
                };
                self.driver.execute(
                    sql::assets::upload_lease_next_claimed_write(),
                    vec![
                        text_value(UploadLease::CLAIMED.to_owned()),
                        text_value(owner.clone()),
                        Value::from_i64(lease_until),
                        Value::from_i64(now_ms),
                        text_value(self.identity_key.clone()),
                        text_value(candidate.local_storage_id.clone()),
                        text_value(UploadLease::PENDING.to_owned()),
                        Value::from_i64(now_ms),
                    ],
                )?;
                if self.driver.changes() == 0 {
                    return Ok(None);
                }
                let updated = PendingUpload {
                    lease: UploadLease::Claimed { owner, lease_until },
                    updated_time: now_ms,
                    ..candidate
                };
                self.origin_upload_write_unlocked(&updated)?;
                Ok(Some(updated))
            }
            UploadLeaseWrite::Pending {
                local_storage_id,
                owner,
                now_ms,
            } => {
                self.driver.execute(
                    sql::assets::upload_lease_pending_write(),
                    vec![
                        text_value(UploadLease::PENDING.to_owned()),
                        Value::from_i64(now_ms),
                        text_value(self.identity_key.clone()),
                        text_value(local_storage_id.clone()),
                        text_value(owner),
                    ],
                )?;
                if let Some(updated) = self.driver.run_row(
                    sql::assets::read_upload(),
                    vec![
                        text_value(self.identity_key.clone()),
                        text_value(local_storage_id),
                    ],
                    row_to_pending_upload,
                )? {
                    self.origin_upload_write_unlocked(&updated)?;
                }
                Ok(None)
            }
            UploadLeaseWrite::Claimed {
                local_storage_id: Some(local_storage_id),
                owner,
                now_ms,
                lease_until,
            } => {
                let row = self.driver.run_row(
                    sql::assets::read_upload(),
                    vec![
                        text_value(self.identity_key.clone()),
                        text_value(local_storage_id.clone()),
                    ],
                    row_to_pending_upload,
                )?;
                self.driver.execute(
                    sql::assets::upload_lease_claimed_write(),
                    vec![
                        Value::from_i64(lease_until),
                        Value::from_i64(now_ms),
                        text_value(self.identity_key.clone()),
                        text_value(local_storage_id),
                        text_value(owner.clone()),
                        text_value(UploadLease::CLAIMED.to_owned()),
                    ],
                )?;
                if self.driver.changes() == 0 {
                    return Ok(None);
                }
                let updated = row.map(|row| PendingUpload {
                    lease: UploadLease::Claimed { owner, lease_until },
                    updated_time: now_ms,
                    ..row
                });
                if let Some(updated) = &updated {
                    self.origin_upload_write_unlocked(updated)?;
                }
                Ok(updated)
            }
        })
    }

    pub fn upload_delete(&self, local_storage_id: &str) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| {
            self.driver.execute(
                sql::assets::delete_upload(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(local_storage_id.to_owned()),
                ],
            )?;
            self.origin_delete_unlocked(OriginKind::Upload, local_storage_id.as_bytes())
        })
    }

    pub fn upload_complete(
        &self,
        local_storage_id: &str,
        owner: &str,
        convex_id: &str,
        now_ms: i64,
    ) -> Result<bool, StorageError> {
        if convex_id.is_empty() {
            return Err(StorageError::Unsatisfiable(
                "upload completion requires a hosted _storage id".to_owned(),
            ));
        }

        let _guard = lock(&self.operation_lock);
        self.transaction_begin_unlocked()?;
        let written: Result<bool, StorageError> = (|| {
            let existing = self.driver.run_row(
                sql::replication::read_id_mapping(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value("_storage".to_owned()),
                    text_value(local_storage_id.to_owned()),
                ],
                row_to_id_mapping,
            )?;
            self.driver.execute(
                sql::assets::complete_upload(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(local_storage_id.to_owned()),
                    text_value(owner.to_owned()),
                    text_value(UploadLease::CLAIMED.to_owned()),
                ],
            )?;
            let completed = self.driver.changes() > 0;
            if completed {
                let mapping = IdMapping {
                    table: "_storage".to_owned(),
                    local_id: local_storage_id.to_owned(),
                    mapping: IdMappingContent::Mapped {
                        convex_id: convex_id.to_owned(),
                    },
                    created_time: existing
                        .as_ref()
                        .map_or(now_ms, |mapping| mapping.created_time),
                    updated_time: now_ms,
                };
                self.id_write_unlocked(&mapping)?;
                self.origin_id_mapping_write_unlocked(&mapping)?;
                self.origin_delete_unlocked(OriginKind::Upload, local_storage_id.as_bytes())?;
            }
            Ok(completed)
        })();
        match written {
            Ok(completed) => match self.transaction_commit_unlocked() {
                Ok(()) => Ok(completed),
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
