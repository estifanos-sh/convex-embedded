use super::{PendingUpload, StorageError, Txn, UploadLease};

impl Txn<'_> {
    pub(super) fn upload_write(&self, upload: &PendingUpload) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.upload_create(&identity, upload))
    }

    /// Claims the next upload for this store instance: a pending one, or one an ended instance
    /// claimed and never settled.
    pub(super) fn upload_lease_claim_next(
        &self,
        now_ms: i64,
    ) -> Result<Option<PendingUpload>, StorageError> {
        let identity = self.identity_key.read();
        let owner = self.store().open_id;
        let candidate = self.driver.keys(&mut |keys| {
            keys.upload_first(&identity, &|upload| upload.lease.owner() != Some(owner))
        })?;
        let Some(candidate) = candidate else {
            return Ok(None);
        };
        let updated = PendingUpload {
            lease: UploadLease::Claimed { owner },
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
        now_ms: i64,
    ) -> Result<Option<PendingUpload>, StorageError> {
        let identity = self.identity_key.read();
        let owner = self.store().open_id;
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

    /// The upload while this store instance holds it claimed.
    pub(super) fn upload_lease_held(
        &self,
        local_storage_id: &str,
    ) -> Result<Option<PendingUpload>, StorageError> {
        let identity = self.identity_key.read();
        let owner = self.store().open_id;
        Ok(self
            .driver
            .keys(&mut |keys| keys.upload_read(&identity, local_storage_id))?
            .filter(|upload| upload.lease.owner() == Some(owner)))
    }
}
