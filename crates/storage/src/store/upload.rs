use super::{Lease, PendingUpload, StorageError, Txn, UploadReceipt};

impl Txn<'_> {
    pub(super) fn upload_write(&self, upload: &PendingUpload) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.upload_create(&identity, upload))
    }

    /// Claims the next upload for this stay: a pending one, or one an ended stay claimed and
    /// never settled.
    pub(super) fn upload_lease_claim_next(
        &self,
        now_ms: i64,
    ) -> Result<Option<PendingUpload>, StorageError> {
        let identity = self.identity_key.read();
        let owner = self.store().owner();
        let candidate = self
            .driver
            .keys(&mut |keys| keys.upload_first(&identity, &|upload| !upload.lease.held(owner)))?;
        let Some(candidate) = candidate else {
            return Ok(None);
        };
        let updated = PendingUpload {
            lease: Lease::Held { owner },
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
        let owner = self.store().owner();
        let current = self.driver.keys(&mut |keys| {
            let Some(upload) = keys.upload_read(&identity, local_storage_id)? else {
                return Ok(None);
            };
            if !upload.lease.held(owner) {
                return Ok(Some(upload));
            }
            let released = PendingUpload {
                lease: Lease::Free,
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

    /// Keeps `receipt` on the upload while this stay holds it claimed; answers whether it held
    /// it.
    pub(super) fn upload_receipt_write(
        &self,
        local_storage_id: &str,
        receipt: Option<UploadReceipt>,
        now_ms: i64,
    ) -> Result<bool, StorageError> {
        let Some(held) = self.upload_lease_held(local_storage_id)? else {
            return Ok(false);
        };
        let identity = self.identity_key.read();
        let updated = PendingUpload {
            receipt,
            updated_time: now_ms,
            ..held
        };
        self.driver
            .keys(&mut |keys| keys.upload_write(&identity, &updated))?;
        self.origin_upload_write(&updated)?;
        Ok(true)
    }

    /// The upload while this stay holds it claimed.
    pub(super) fn upload_lease_held(
        &self,
        local_storage_id: &str,
    ) -> Result<Option<PendingUpload>, StorageError> {
        let identity = self.identity_key.read();
        let owner = self.store().owner();
        Ok(self
            .driver
            .keys(&mut |keys| keys.upload_read(&identity, local_storage_id))?
            .filter(|upload| upload.lease.held(owner)))
    }
}
