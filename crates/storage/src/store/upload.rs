use super::{text_value, PendingUpload, StorageError, Txn, UploadLease, Value};

impl Txn<'_> {
    pub(super) fn upload_write(&self, upload: &PendingUpload) -> Result<(), StorageError> {
        self.driver.execute(
            self.sql.assets().write_upload(),
            vec![
                text_value(self.identity_key),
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

    pub(super) fn upload_lease_claim_next(
        &self,
        owner: String,
        now_ms: i64,
        lease_until: i64,
    ) -> Result<Option<PendingUpload>, StorageError> {
        let candidate = self.driver.run_row(
            self.sql.assets().upload_lease_pending_read(),
            vec![
                text_value(self.identity_key),
                text_value(UploadLease::PENDING),
                Value::from_i64(now_ms),
                Value::from_i64(1),
            ],
            crate::types::PendingUpload::decode,
        )?;
        let Some(candidate) = candidate else {
            return Ok(None);
        };
        self.driver.execute(
            self.sql.assets().upload_lease_next_claimed_write(),
            vec![
                text_value(UploadLease::CLAIMED),
                text_value(&owner),
                Value::from_i64(lease_until),
                Value::from_i64(now_ms),
                text_value(self.identity_key),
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

    pub(super) fn upload_lease_release(
        &self,
        local_storage_id: &str,
        owner: &str,
        now_ms: i64,
    ) -> Result<Option<PendingUpload>, StorageError> {
        self.driver.execute(
            self.sql.assets().upload_lease_pending_write(),
            vec![
                text_value(UploadLease::PENDING),
                Value::from_i64(now_ms),
                text_value(self.identity_key),
                text_value(local_storage_id),
                text_value(owner),
            ],
        )?;
        if let Some(updated) = self.driver.run_row(
            self.sql.assets().read_upload(),
            vec![text_value(self.identity_key), text_value(local_storage_id)],
            crate::types::PendingUpload::decode,
        )? {
            self.origin_upload_write(&updated)?;
        }
        Ok(None)
    }

    pub(super) fn upload_lease_claim(
        &self,
        local_storage_id: &str,
        owner: String,
        now_ms: i64,
        lease_until: i64,
    ) -> Result<Option<PendingUpload>, StorageError> {
        let row = self.driver.run_row(
            self.sql.assets().read_upload(),
            vec![text_value(self.identity_key), text_value(local_storage_id)],
            crate::types::PendingUpload::decode,
        )?;
        self.driver.execute(
            self.sql.assets().upload_lease_claimed_write(),
            vec![
                Value::from_i64(lease_until),
                Value::from_i64(now_ms),
                text_value(self.identity_key),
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
