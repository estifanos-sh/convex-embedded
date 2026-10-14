use super::{scoped, subviews};
use crate::store::{
    IdMapping, IdMappingContent, OriginKind, PendingUpload, StorageError, UploadLeaseWrite,
    UploadReceipt,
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

    /// Records the hosted id of an upload this stay holds claimed, and deletes the
    /// upload; answers whether it held it.
    pub fn complete(
        &self,
        local_storage_id: &str,
        convex_id: &str,
        now_ms: i64,
    ) -> Result<bool, StorageError> {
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
                if completed {
                    let deleted = matches!(
                        existing.as_ref().map(|mapping| &mapping.mapping),
                        Some(IdMappingContent::Deleted { .. })
                    );
                    let convex_id = convex_id.to_owned();
                    let mapping = IdMapping {
                        table: "_storage".to_owned(),
                        local_id: local_storage_id.to_owned(),
                        mapping: if deleted {
                            IdMappingContent::Deleted {
                                convex_id: Some(convex_id),
                            }
                        } else {
                            IdMappingContent::Mapped { convex_id }
                        },
                        created_time: existing
                            .as_ref()
                            .map_or(now_ms, |mapping| mapping.created_time),
                        updated_time: now_ms,
                    };
                    txn.id_write(&mapping)?;
                    txn.origin_id_mapping_write(&mapping)?;
                    txn.origin_delete(OriginKind::Upload, local_storage_id.as_bytes())?;
                    if deleted {
                        txn.file_release_here(local_storage_id)?;
                        txn.origin_delete(OriginKind::Blob, local_storage_id.as_bytes())?;
                    }
                }
                Ok(completed)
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
                if held {
                    txn.origin_delete(OriginKind::Upload, local_storage_id.as_bytes())?;
                }
                Ok(held)
            })
        })
    }
}

impl Lease<'_> {
    pub fn write(&self, args: UploadLeaseWrite) -> Result<Option<PendingUpload>, StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| match args {
                UploadLeaseWrite::Claimed { now_ms } => txn.upload_lease_claim_next(now_ms),
                UploadLeaseWrite::Pending {
                    local_storage_id,
                    now_ms,
                } => txn.upload_lease_release(&local_storage_id, now_ms),
            })
        })
    }

    /// The upload of `local_storage_id` while this stay holds it claimed.
    pub fn held(&self, local_storage_id: &str) -> Result<Option<PendingUpload>, StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.upload_lease_held(local_storage_id)))
    }
}

impl Receipt<'_> {
    /// Keeps the file the upload's POST stored, or with `None` forgets it, while this stay holds
    /// the upload claimed; answers whether it held it.
    pub fn write(
        &self,
        local_storage_id: &str,
        receipt: Option<UploadReceipt>,
        now_ms: i64,
    ) -> Result<bool, StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.upload_receipt_write(local_storage_id, receipt, now_ms)))
    }
}
