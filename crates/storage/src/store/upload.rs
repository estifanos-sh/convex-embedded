use super::{
    row_to_id_mapping, row_to_pending_upload, sql, text_value, EmbeddedStore, IdMapping,
    IdMappingContent, OriginKind, PendingUpload, StorageError, Txn, UploadLease, UploadLeaseWrite,
    Value,
};

impl EmbeddedStore {
    pub fn upload_write(&self, upload: &PendingUpload) -> Result<(), StorageError> {
        let txn = self.lock();
        txn.atomic(|| {
            txn.upload_write(upload)?;
            txn.origin_upload_write(upload)
        })
    }

    pub fn upload_read(&self) -> Result<Vec<PendingUpload>, StorageError> {
        let mut out = Vec::new();
        let txn = self.lock();
        txn.driver.run_rows(
            sql::assets::read_uploads(),
            vec![text_value(&txn.identity_key)],
            |row| {
                out.push(row_to_pending_upload(row)?);
                Ok(())
            },
        )?;
        Ok(out)
    }

    pub fn upload_has_pending(&self) -> Result<bool, StorageError> {
        let txn = self.lock();
        Ok(txn
            .driver
            .run_row(
                sql::assets::uploads_has(),
                vec![text_value(&txn.identity_key)],
                |_row| Ok(()),
            )?
            .is_some())
    }

    pub fn upload_lease_write(
        &self,
        args: UploadLeaseWrite,
    ) -> Result<Option<PendingUpload>, StorageError> {
        let txn = self.lock();
        txn.atomic(|| match args {
            UploadLeaseWrite::Claimed {
                local_storage_id: None,
                owner,
                now_ms,
                lease_until,
            } => txn.upload_lease_claim_next(owner, now_ms, lease_until),
            UploadLeaseWrite::Pending {
                local_storage_id,
                owner,
                now_ms,
            } => txn.upload_lease_release(&local_storage_id, &owner, now_ms),
            UploadLeaseWrite::Claimed {
                local_storage_id: Some(local_storage_id),
                owner,
                now_ms,
                lease_until,
            } => txn.upload_lease_claim(&local_storage_id, owner, now_ms, lease_until),
        })
    }

    pub fn upload_delete(&self, local_storage_id: &str) -> Result<(), StorageError> {
        let txn = self.lock();
        txn.atomic(|| {
            txn.driver.execute(
                sql::assets::delete_upload(),
                vec![text_value(&txn.identity_key), text_value(local_storage_id)],
            )?;
            txn.origin_delete(OriginKind::Upload, local_storage_id.as_bytes())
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

        let txn = self.lock();
        txn.atomic(|| {
            let existing = txn.driver.run_row(
                sql::replication::read_id_mapping(),
                vec![
                    text_value(&txn.identity_key),
                    text_value("_storage"),
                    text_value(local_storage_id),
                ],
                row_to_id_mapping,
            )?;
            txn.driver.execute(
                sql::assets::complete_upload(),
                vec![
                    text_value(&txn.identity_key),
                    text_value(local_storage_id),
                    text_value(owner),
                    text_value(UploadLease::CLAIMED),
                ],
            )?;
            let completed = txn.driver.changes() > 0;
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
                txn.id_write(&mapping)?;
                txn.origin_id_mapping_write(&mapping)?;
                txn.origin_delete(OriginKind::Upload, local_storage_id.as_bytes())?;
            }
            Ok(completed)
        })
    }
}

impl Txn<'_> {
    pub(super) fn upload_write(&self, upload: &PendingUpload) -> Result<(), StorageError> {
        self.driver.execute(
            sql::assets::write_upload(),
            vec![
                text_value(&self.identity_key),
                text_value(&upload.local_storage_id),
                text_value(&upload.sha256),
                Value::from_i64(upload.size),
                upload.content_type.clone().map_or(Value::Null, text_value),
                text_value(upload.lease.as_str()),
                upload.lease.owner().map_or(Value::Null, text_value),
                upload
                    .lease
                    .lease_until()
                    .map_or(Value::Null, Value::from_i64),
                Value::from_i64(upload.created_time),
                Value::from_i64(upload.updated_time),
            ],
        )
    }

    fn upload_lease_claim_next(
        &self,
        owner: String,
        now_ms: i64,
        lease_until: i64,
    ) -> Result<Option<PendingUpload>, StorageError> {
        let candidate = self.driver.run_row(
            sql::assets::upload_lease_pending_read(),
            vec![
                text_value(&self.identity_key),
                text_value(UploadLease::PENDING),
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
                text_value(UploadLease::CLAIMED),
                text_value(&owner),
                Value::from_i64(lease_until),
                Value::from_i64(now_ms),
                text_value(&self.identity_key),
                text_value(&candidate.local_storage_id),
                text_value(UploadLease::PENDING),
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
        self.origin_upload_write(&updated)?;
        Ok(Some(updated))
    }

    fn upload_lease_release(
        &self,
        local_storage_id: &str,
        owner: &str,
        now_ms: i64,
    ) -> Result<Option<PendingUpload>, StorageError> {
        self.driver.execute(
            sql::assets::upload_lease_pending_write(),
            vec![
                text_value(UploadLease::PENDING),
                Value::from_i64(now_ms),
                text_value(&self.identity_key),
                text_value(local_storage_id),
                text_value(owner),
            ],
        )?;
        if let Some(updated) = self.driver.run_row(
            sql::assets::read_upload(),
            vec![text_value(&self.identity_key), text_value(local_storage_id)],
            row_to_pending_upload,
        )? {
            self.origin_upload_write(&updated)?;
        }
        Ok(None)
    }

    fn upload_lease_claim(
        &self,
        local_storage_id: &str,
        owner: String,
        now_ms: i64,
        lease_until: i64,
    ) -> Result<Option<PendingUpload>, StorageError> {
        let row = self.driver.run_row(
            sql::assets::read_upload(),
            vec![text_value(&self.identity_key), text_value(local_storage_id)],
            row_to_pending_upload,
        )?;
        self.driver.execute(
            sql::assets::upload_lease_claimed_write(),
            vec![
                Value::from_i64(lease_until),
                Value::from_i64(now_ms),
                text_value(&self.identity_key),
                text_value(local_storage_id),
                text_value(&owner),
                text_value(UploadLease::CLAIMED),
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
            self.origin_upload_write(updated)?;
        }
        Ok(updated)
    }
}
