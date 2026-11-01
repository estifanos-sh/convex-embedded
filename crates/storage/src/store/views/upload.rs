use super::{scoped, subviews};
use crate::store::refs::Settled;
use crate::store::{
    CommitResult, IdMapping, IdMappingContent, PendingUpload, StorageError, UploadClaim,
    UploadLeaseWrite, UploadReceipt,
};

scoped! { Upload, Lease, Receipt }

subviews!(Upload {
    lease: Lease,
    receipt: Receipt
});

impl Upload<'_> {
    /// Up to `limit` uploads past the upload `after`, by local storage id.
    pub fn page(
        &self,
        after: Option<&str>,
        limit: usize,
    ) -> Result<Vec<PendingUpload>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver
                .keys(&mut |keys| keys.upload_page(&identity, after, limit))
        })
    }

    /// The upload of `local_storage_id` while it is held, pending or claimed.
    pub fn read(&self, local_storage_id: &str) -> Result<Option<PendingUpload>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver
                .keys(&mut |keys| keys.upload_read(&identity, local_storage_id))
        })
    }

    pub fn has_pending(&self) -> Result<bool, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver.keys(&mut |keys| keys.upload_has(&identity))
        })
    }

    /// Records the hosted id of an upload this stay holds claimed, deletes the upload and files
    /// the file under the hosted id, its minted id kept as its lineage (docs/spec/storage/ids.md,
    /// Files); answers the commit that rewrote the rows naming it, or `None` when it held no
    /// such upload.
    pub fn complete(
        &self,
        local_storage_id: &str,
        convex_id: &str,
        now_ms: i64,
    ) -> Result<Option<CommitResult>, StorageError> {
        self.store.read(|txn| {
            if convex_id.is_empty() {
                return Err(StorageError::Unsatisfiable(
                    "upload completion requires a hosted _storage id".to_owned(),
                ));
            }

            txn.atomic(|| {
                let existing = txn.id_read("_storage", local_storage_id)?;
                let identity = txn.identity_key.read();
                let owner = txn.store().owner();
                let completed = txn
                    .driver
                    .keys(&mut |keys| keys.upload_complete(&identity, local_storage_id, owner))?;
                drop(identity);
                if !completed {
                    return Ok(None);
                }
                let deleted = matches!(
                    existing.as_ref().map(|mapping| &mapping.mapping),
                    Some(IdMappingContent::Deleted { .. })
                );
                let mapping = IdMapping {
                    table: "_storage".to_owned(),
                    local_id: local_storage_id.to_owned(),
                    mapping: if deleted {
                        IdMappingContent::Deleted {
                            convex_id: Some(convex_id.to_owned()),
                        }
                    } else {
                        IdMappingContent::Mapped {
                            convex_id: convex_id.to_owned(),
                        }
                    },
                    created_time: existing
                        .as_ref()
                        .map_or(now_ms, |mapping| mapping.created_time),
                    updated_time: now_ms,
                };
                txn.id_write(&mapping)?;
                if deleted {
                    txn.file_release_here(local_storage_id)?;
                }
                txn.rekey(&[Settled {
                    table: "_storage",
                    minted: local_storage_id,
                    hosted: convex_id,
                }])?
                .0
                .map(Some)
                .ok_or_else(|| {
                    StorageError::Invariant("a completed upload maps no file".to_owned())
                })
            })
        })
    }

    /// Drops an upload this stay holds claimed whose bytes the store does not hold as it names
    /// them, so no upload will ever map its file: a replay naming the file then settles as one
    /// naming a row no replay maps. Answers whether it held it.
    pub fn delete(&self, local_storage_id: &str) -> Result<bool, StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                let identity = txn.identity_key.read();
                let owner = txn.store().owner();
                let held = txn
                    .driver
                    .keys(&mut |keys| keys.upload_complete(&identity, local_storage_id, owner))?;
                Ok(held)
            })
        })
    }
}

impl Lease<'_> {
    pub fn write(&self, args: UploadLeaseWrite) -> Result<Option<PendingUpload>, StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| match args {
                UploadLeaseWrite::Claimed {
                    now_ms,
                    after,
                    posting,
                } => txn.upload_lease_claim_next(now_ms, after.as_ref(), &posting),
                UploadLeaseWrite::Pending {
                    local_storage_id,
                    now_ms,
                } => txn.upload_lease_release(&local_storage_id, now_ms),
            })
        })
    }

    /// The claim this stay holds on the upload of `local_storage_id`, which a POST of its bytes
    /// carries, or `None` when this stay does not hold it.
    pub fn claim(&self, local_storage_id: &str) -> Result<Option<UploadClaim>, StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.upload_claim(local_storage_id)))
    }

    /// Whether the store stands in the partition `claim` was taken in, in the stay that took it.
    #[must_use]
    pub fn current(&self, claim: &UploadClaim) -> bool {
        self.store.read(|txn| txn.upload_claim_current(claim))
    }

    /// Lets go of `claim` in the partition it was taken in, `receipt` kept on its upload, wherever
    /// the store stands now; answers whether the claim still held the upload.
    pub fn release(
        &self,
        claim: &UploadClaim,
        receipt: Option<&UploadReceipt>,
        now_ms: i64,
    ) -> Result<bool, StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.upload_claim_write(claim, receipt, true, now_ms)))
    }
}

impl Receipt<'_> {
    /// Keeps the file the upload's POST stored on the upload `claim` holds, which stays claimed;
    /// answers whether the claim still held it.
    pub fn keep(
        &self,
        claim: &UploadClaim,
        receipt: &UploadReceipt,
        now_ms: i64,
    ) -> Result<bool, StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.upload_claim_write(claim, Some(receipt), false, now_ms)))
    }

    /// Forgets the file the upload's POST stored while this stay holds it claimed, so it posts
    /// again; answers whether it held it.
    pub fn forget(&self, local_storage_id: &str, now_ms: i64) -> Result<bool, StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.upload_receipt_forget(local_storage_id, now_ms)))
    }
}
