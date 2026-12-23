use super::{scoped, subviews};
use crate::store::refs::Settled;
use crate::store::{
    CommitResult, FileMetadata, IdMap, IdMappingContent, PendingUpload, StorageError, UploadClaim,
    UploadLeaseWrite, UploadReceipt,
};

scoped! { Upload, Lease, Receipt }

subviews!(Upload {
    lease: Lease,
    receipt: Receipt
});

impl Upload<'_> {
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

    pub fn read(&self, local_storage_id: &str) -> Result<Option<PendingUpload>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver
                .keys(&mut |keys| keys.upload_read(&identity, local_storage_id))
        })
    }

    /// docs/spec/files/upload.yaml, Order, Named
    pub fn waits<'v>(
        &self,
        args: &'v value::Value,
        files: &[crate::push::File],
        revisions: impl IntoIterator<Item = &'v value::Value>,
    ) -> Result<bool, StorageError> {
        let mut named = files
            .iter()
            .map(|file| file.storage_id.as_str())
            .collect::<Vec<_>>();
        for value in std::iter::once(args).chain(revisions) {
            value.held_minted(&mut |id| {
                if id.starts_with("_storage|") {
                    named.push(id);
                }
            });
        }
        for id in named {
            if self.read(id)?.is_some() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub fn has_pending(&self) -> Result<bool, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            txn.driver.keys(&mut |keys| keys.upload_has(&identity))
        })
    }

    /// docs/spec/storage/ids.md, Files
    pub fn complete(
        &self,
        local_storage_id: &str,
        convex_id: &str,
        url: Option<&str>,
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
                let completed = txn.driver.keys(&mut |keys| {
                    if !keys.upload_complete(&identity, local_storage_id, owner)? {
                        return Ok(false);
                    }
                    // docs/spec/files/upload.yaml, Bind
                    if let Some(url) = url
                        && let Some(held) = keys.file_read(&identity, local_storage_id)?
                    {
                        keys.file_write(
                            &identity,
                            &FileMetadata {
                                url: Some(url.to_owned()),
                                ..held
                            },
                        )?;
                    }
                    Ok(true)
                })?;
                drop(identity);
                if !completed {
                    return Ok(None);
                }
                let deleted = matches!(
                    existing.as_ref().map(|mapping| &mapping.mapping),
                    Some(IdMappingContent::Deleted { .. })
                );
                let mapping = IdMap {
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
                .map(Some)
                .ok_or_else(|| {
                    StorageError::Invariant("a completed upload maps no file".to_owned())
                })
            })
        })
    }

    pub fn delete(&self, local_storage_id: &str) -> Result<bool, StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                let identity = txn.identity_key.read();
                let owner = txn.store().owner();
                let held = txn
                    .driver
                    .keys(&mut |keys| keys.upload_complete(&identity, local_storage_id, owner))?;
                drop(identity);
                // docs/spec/files/storage.yaml, Delete
                if held
                    && txn
                        .id_read("_storage", local_storage_id)?
                        .is_some_and(|mapping| {
                            matches!(mapping.mapping, IdMappingContent::Deleted { .. })
                        })
                {
                    txn.file_release_here(local_storage_id)?;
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
                UploadLeaseWrite::Claimed {
                    now_ms,
                    after,
                    posting,
                } => txn.upload_lease_claim_next(now_ms, after.as_ref(), &posting),
                UploadLeaseWrite::Unclaimed {
                    local_storage_id,
                    now_ms,
                } => txn.upload_lease_release(&local_storage_id, now_ms),
            })
        })
    }

    pub fn claim(&self, local_storage_id: &str) -> Result<Option<UploadClaim>, StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.upload_claim(local_storage_id)))
    }

    #[must_use]
    pub fn current(&self, claim: &UploadClaim) -> bool {
        self.store.read(|txn| txn.upload_claim_current(claim))
    }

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
    pub fn keep(
        &self,
        claim: &UploadClaim,
        receipt: &UploadReceipt,
        now_ms: i64,
    ) -> Result<bool, StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.upload_claim_write(claim, Some(receipt), false, now_ms)))
    }

    pub fn forget(&self, local_storage_id: &str, now_ms: i64) -> Result<bool, StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.upload_receipt_forget(local_storage_id, now_ms)))
    }
}
