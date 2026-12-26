pub(crate) mod view;

use super::{
    Lease, PendingUpload, StorageError, Txn, UploadClaim, UploadClaims, UploadPlace, UploadReceipt,
};

impl Txn<'_> {
    pub(super) fn upload_write(&self, upload: &PendingUpload) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.upload_create(&identity, upload))
    }

    pub(super) fn upload_lease_claim_next(
        &self,
        now_ms: i64,
        after: Option<&UploadPlace>,
        posting: &UploadClaims,
    ) -> Result<Option<PendingUpload>, StorageError> {
        let identity = self.identity_key.read();
        let owner = self.store().owner();
        let claimable =
            |upload: &PendingUpload| !upload.lease.held(owner) && !posting.holds(&identity, upload);
        let candidate = self.driver.keys(&mut |keys| match keys
            .upload_first(&identity, after, &claimable)?
        {
            None if after.is_some() => keys.upload_first(&identity, None, &claimable),
            found => Ok(found),
        })?;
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
        Ok(Some(updated))
    }

    pub(super) fn upload_lease_release(
        &self,
        local_storage_id: &str,
        now_ms: i64,
    ) -> Result<Option<PendingUpload>, StorageError> {
        let identity = self.identity_key.read();
        let owner = self.store().owner();
        self.driver.keys(&mut |keys| {
            let Some(upload) = keys.upload_read(&identity, local_storage_id)? else {
                return Ok(());
            };
            if !upload.lease.held(owner) {
                return Ok(());
            }
            let released = PendingUpload {
                lease: Lease::Free,
                updated_time: now_ms,
                ..upload
            };
            keys.upload_write(&identity, &released)
        })?;
        Ok(None)
    }

    pub(super) fn upload_receipt_forget(
        &self,
        local_storage_id: &str,
        now_ms: i64,
    ) -> Result<bool, StorageError> {
        let identity = self.identity_key.read();
        let owner = self.store().owner();
        self.driver.keys(&mut |keys| {
            let Some(upload) = keys.upload_read(&identity, local_storage_id)? else {
                return Ok(false);
            };
            if !upload.lease.held(owner) {
                return Ok(false);
            }
            let updated = PendingUpload {
                receipt: None,
                updated_time: now_ms,
                ..upload
            };
            keys.upload_write(&identity, &updated)?;
            Ok(true)
        })
    }

    pub(super) fn upload_claim(
        &self,
        local_storage_id: &str,
    ) -> Result<Option<UploadClaim>, StorageError> {
        let identity = self.identity_key.read();
        let owner = self.store().owner();
        let held = self
            .driver
            .keys(&mut |keys| keys.upload_read(&identity, local_storage_id))?
            .is_some_and(|upload| upload.lease.held(owner));
        Ok(held.then(|| UploadClaim {
            identity: identity.as_ref().to_owned(),
            local_storage_id: local_storage_id.to_owned(),
            owner,
        }))
    }

    pub(super) fn upload_claim_current(&self, claim: &UploadClaim) -> bool {
        *self.identity_key.read() == *claim.identity && self.store().owner() == claim.owner
    }

    pub(super) fn upload_claim_write(
        &self,
        claim: &UploadClaim,
        receipt: Option<&UploadReceipt>,
        release: bool,
        now_ms: i64,
    ) -> Result<bool, StorageError> {
        self.driver.keys(&mut |keys| {
            let Some(upload) = keys.upload_read(&claim.identity, &claim.local_storage_id)? else {
                return Ok(false);
            };
            if !upload.lease.held(claim.owner) {
                return Ok(false);
            }
            let updated = PendingUpload {
                receipt: receipt.cloned().or(upload.receipt),
                lease: if release { Lease::Free } else { upload.lease },
                updated_time: now_ms,
                ..upload
            };
            keys.upload_write(&claim.identity, &updated)?;
            Ok(true)
        })
    }
}
