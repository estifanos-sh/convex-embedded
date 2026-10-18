use std::collections::BTreeMap;

use super::{Lease, PendingUpload, StorageError, Txn, UploadClaim, UploadPlace, UploadReceipt};

impl Txn<'_> {
    pub(super) fn upload_write(&self, upload: &PendingUpload) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.upload_create(&identity, upload))
    }

    /// Claims the next upload for this stay past `after`: a pending one, or one an ended stay
    /// claimed and never settled, unless a claim in `posting` holds it, its POST unanswered. With
    /// none past `after`, the first before it, which was stored behind a walk of the queue that
    /// had passed its place.
    pub(super) fn upload_lease_claim_next(
        &self,
        now_ms: i64,
        after: Option<&UploadPlace>,
        posting: &[UploadClaim],
    ) -> Result<Option<PendingUpload>, StorageError> {
        let identity = self.identity_key.read();
        let owner = self.store().owner();
        let posted: BTreeMap<&str, &UploadClaim> = posting
            .iter()
            .filter(|claim| *claim.identity == *identity)
            .map(|claim| (claim.local_storage_id.as_str(), claim))
            .collect();
        let claimable = |upload: &PendingUpload| {
            !upload.lease.held(owner)
                && !posted
                    .get(upload.local_storage_id.as_str())
                    .is_some_and(|claim| claim.holds(&identity, upload))
        };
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

    /// Forgets the receipt of the upload while this stay holds it claimed; answers whether it
    /// held it.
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

    /// The claim this stay holds on the upload, in the partition the store stands in.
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

    /// Whether the store stands in the partition `claim` was taken in, in the stay that took it.
    pub(super) fn upload_claim_current(&self, claim: &UploadClaim) -> bool {
        *self.identity_key.read() == *claim.identity && self.store().owner() == claim.owner
    }

    /// Writes the upload `claim` names, in the partition it was taken in, while the claim still
    /// holds it: `receipt` kept on it, and with `release` its lease let go. Answers whether the
    /// claim held it. No other upload, partition or lease is reached.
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
