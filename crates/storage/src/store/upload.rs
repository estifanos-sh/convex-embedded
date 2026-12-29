use super::file::view::Files;
use super::refs::Settled;
use super::{
    CommitResult, IdMappingContent, Lease, PendingUpload, StorageError, Txn, UploadClaim,
    UploadLeaseWrite, UploadReceipt,
};

impl Files<'_> {
    pub fn uploads(
        &self,
        after: Option<&str>,
        limit: usize,
    ) -> Result<Vec<PendingUpload>, StorageError> {
        self.store
            .read(|txn| txn.own(&mut |keys, identity| keys.upload_page(identity, after, limit)))
    }

    pub fn pending(&self) -> Result<bool, StorageError> {
        self.store
            .read(|txn| txn.own(&mut |keys, identity| keys.upload_has(identity)))
    }

    /// docs/spec/files/upload.yaml, Order, Named
    pub fn waits<'v>(
        &self,
        args: &'v value::Value,
        files: &[crate::push::File],
        revisions: &mut dyn Iterator<Item = &'v value::Value>,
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
        self.store.read(|txn| {
            txn.own(&mut |keys, identity| {
                for id in &named {
                    if keys.upload_read(identity, id)?.is_some() {
                        return Ok(true);
                    }
                }
                Ok(false)
            })
        })
    }

    pub fn lease(&self, write: UploadLeaseWrite) -> Result<Option<PendingUpload>, StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                let owner = txn.store().owner();
                let identity = txn.identity_key.read();
                match write {
                    UploadLeaseWrite::Claimed {
                        now_ms,
                        after,
                        posting,
                    } => txn.driver.keys(&mut |keys| {
                        let claimable = |upload: &PendingUpload| {
                            !upload.lease.held(owner) && !posting.holds(&identity, upload)
                        };
                        let found =
                            match keys.upload_first(&identity, after.as_ref(), &claimable)? {
                                None if after.is_some() => {
                                    keys.upload_first(&identity, None, &claimable)?
                                }
                                found => found,
                            };
                        let Some(found) = found else {
                            return Ok(None);
                        };
                        let claimed = PendingUpload {
                            lease: Lease::Held { owner },
                            updated_time: now_ms,
                            ..found
                        };
                        keys.upload_write(&identity, &claimed)?;
                        Ok(Some(claimed))
                    }),
                    UploadLeaseWrite::Unclaimed {
                        local_storage_id,
                        now_ms,
                    } => txn.driver.keys(&mut |keys| {
                        keys.upload_amend(&identity, &local_storage_id, owner, &|upload| {
                            PendingUpload {
                                lease: Lease::Free,
                                updated_time: now_ms,
                                ..upload
                            }
                        })?;
                        Ok(None)
                    }),
                }
            })
        })
    }

    pub fn claim(&self, local_storage_id: &str) -> Result<Option<UploadClaim>, StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                let owner = txn.store().owner();
                txn.own(&mut |keys, identity| {
                    let held = keys.upload_held(identity, local_storage_id, owner)?;
                    Ok(held.map(|_| UploadClaim {
                        identity: identity.to_owned(),
                        local_storage_id: local_storage_id.to_owned(),
                        owner,
                    }))
                })
            })
        })
    }

    #[must_use]
    pub fn current(&self, claim: &UploadClaim) -> bool {
        self.store.read(|txn| {
            *txn.identity_key.read() == *claim.identity && txn.store().owner() == claim.owner
        })
    }

    pub fn release(
        &self,
        claim: &UploadClaim,
        receipt: Option<&UploadReceipt>,
        now_ms: i64,
    ) -> Result<bool, StorageError> {
        self.store.read(|txn| {
            txn.claim_amend(claim, &|upload| PendingUpload {
                receipt: receipt.cloned().or(upload.receipt),
                lease: Lease::Free,
                updated_time: now_ms,
                ..upload
            })
        })
    }

    pub fn kept(
        &self,
        claim: &UploadClaim,
        receipt: &UploadReceipt,
        now_ms: i64,
    ) -> Result<bool, StorageError> {
        self.store.read(|txn| {
            txn.claim_amend(claim, &|upload| PendingUpload {
                receipt: Some(receipt.clone()),
                updated_time: now_ms,
                ..upload
            })
        })
    }

    pub fn forget(&self, local_storage_id: &str, now_ms: i64) -> Result<bool, StorageError> {
        self.store.read(|txn| {
            txn.atomic(|| {
                let owner = txn.store().owner();
                txn.own(&mut |keys, identity| {
                    let amended =
                        keys.upload_amend(identity, local_storage_id, owner, &|upload| {
                            PendingUpload {
                                receipt: None,
                                updated_time: now_ms,
                                ..upload
                            }
                        })?;
                    Ok(amended.is_some())
                })
            })
        })
    }

    /// docs/spec/storage/ids.md, Files
    pub fn uploaded(
        &self,
        local_storage_id: &str,
        convex_id: &str,
        now_ms: i64,
    ) -> Result<Option<CommitResult>, StorageError> {
        if convex_id.is_empty() {
            return Err(StorageError::Unsatisfiable(
                "upload completion requires a hosted _storage id".to_owned(),
            ));
        }
        self.store.read(|txn| {
            txn.atomic(|| {
                let existing = txn.id_read("_storage", local_storage_id)?;
                if !txn.upload_complete_here(local_storage_id)? {
                    return Ok(None);
                }
                txn.changed.borrow_mut().upload();
                let removed = super::file::deleted(existing.as_ref());
                let hosted = convex_id.to_owned();
                txn.id_write(&super::file::storage_map(
                    local_storage_id,
                    if removed {
                        IdMappingContent::Deleted {
                            convex_id: Some(hosted),
                        }
                    } else {
                        IdMappingContent::Mapped { convex_id: hosted }
                    },
                    existing.map_or(now_ms, |mapping| mapping.created_time),
                    now_ms,
                ))?;
                if removed {
                    txn.file_release_here(local_storage_id)?;
                }
                txn.file_item(local_storage_id)?;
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
                let held = txn.upload_complete_here(local_storage_id)?;
                // docs/spec/files/storage.yaml, Delete
                if held && super::file::deleted(txn.id_read("_storage", local_storage_id)?.as_ref())
                {
                    txn.file_release_here(local_storage_id)?;
                }
                // docs/spec/storage/outbox.md, Kept
                txn.file_item(local_storage_id)?;
                Ok(held)
            })
        })
    }
}

impl Txn<'_> {
    fn claim_amend(
        &self,
        claim: &UploadClaim,
        amend: &dyn Fn(PendingUpload) -> PendingUpload,
    ) -> Result<bool, StorageError> {
        self.atomic(|| {
            self.driver.keys(&mut |keys| {
                let amended = keys.upload_amend(
                    &claim.identity,
                    &claim.local_storage_id,
                    claim.owner,
                    amend,
                )?;
                Ok(amended.is_some())
            })
        })
    }

    fn upload_complete_here(&self, local_storage_id: &str) -> Result<bool, StorageError> {
        let owner = self.store().owner();
        self.own(&mut |keys, identity| keys.upload_complete(identity, local_storage_id, owner))
    }
}
