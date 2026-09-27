use super::{PendingUpload, StorageError, Txn, UploadLease};

impl Txn<'_> {
    pub(super) fn upload_write(&self, upload: &PendingUpload) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.upload_create(&identity, upload))
    }

    pub(super) fn upload_lease_claim_next(
        &self,
        owner: String,
        now_ms: i64,
        lease_until: i64,
    ) -> Result<Option<PendingUpload>, StorageError> {
        let identity = self.identity_key.read();
        let candidate = self.driver.keys(&mut |keys| {
            keys.upload_first(&identity, &|upload| match &upload.lease {
                UploadLease::Pending => true,
                UploadLease::Claimed { lease_until, .. } => *lease_until <= now_ms,
            })
        })?;
        let Some(candidate) = candidate else {
            return Ok(None);
        };
        let updated = PendingUpload {
            lease: UploadLease::Claimed { owner, lease_until },
            updated_time: now_ms,
            ..candidate
        };
        self.driver.keys(&mut |keys| {
            keys.upload_write(&identity, &updated)?;
            Ok(())
        })?;
        self.origin_upload_write(&updated)?;
        Ok(Some(updated))
    }

    pub(super) fn upload_lease_release(
        &self,
        local_storage_id: &str,
        owner: &str,
        now_ms: i64,
    ) -> Result<Option<PendingUpload>, StorageError> {
        let identity = self.identity_key.read();
        let current = self.driver.keys(&mut |keys| {
            let Some(upload) = keys.upload_read(&identity, local_storage_id)? else {
                return Ok(None);
            };
            if upload.lease.owner() != Some(owner) {
                return Ok(Some(upload));
            }
            let released = PendingUpload {
                lease: UploadLease::Pending,
                updated_time: now_ms,
                ..upload
            };
            keys.upload_write(&identity, &released)?;
            Ok(Some(released))
        })?;
        if let Some(current) = current {
            self.origin_upload_write(&current)?;
        }
        Ok(None)
    }

    pub(super) fn upload_lease_claim(
        &self,
        local_storage_id: &str,
        owner: &str,
        now_ms: i64,
        lease_until: i64,
    ) -> Result<Option<PendingUpload>, StorageError> {
        let identity = self.identity_key.read();
        let updated = self.driver.keys(&mut |keys| {
            let Some(upload) = keys.upload_read(&identity, local_storage_id)? else {
                return Ok(None);
            };
            if !matches!(&upload.lease, UploadLease::Claimed { owner: held, .. } if held == owner) {
                return Ok(None);
            }
            let updated = PendingUpload {
                lease: UploadLease::Claimed {
                    owner: owner.to_owned(),
                    lease_until,
                },
                updated_time: now_ms,
                ..upload
            };
            keys.upload_write(&identity, &updated)?;
            Ok(Some(updated))
        })?;
        if let Some(updated) = &updated {
            self.origin_upload_write(updated)?;
        }
        Ok(updated)
    }
}
