use super::Scope;
use crate::store::{
    row_to_id_mapping, row_to_pending_upload, sql, text_value, IdMapping, IdMappingContent,
    OriginKind, PendingUpload, StorageError, UploadLease, UploadLeaseWrite,
};

#[derive(Clone, Copy)]
pub struct Upload<'a> {
    pub(super) scope: Scope<'a>,
}

impl<'a> Upload<'a> {
    #[must_use]
    pub fn lease(&self) -> Lease<'a> {
        Lease { scope: self.scope }
    }

    pub fn write(&self, upload: &PendingUpload) -> Result<(), StorageError> {
        self.scope.run(|txn| {
            txn.atomic(|| {
                txn.upload_write(upload)?;
                txn.origin_upload_write(upload)
            })
        })
    }

    pub fn list(&self) -> Result<Vec<PendingUpload>, StorageError> {
        self.scope.run(|txn| {
            let mut out = Vec::new();
            txn.driver.run_rows(
                sql::assets::read_uploads(),
                vec![text_value(&txn.identity_key)],
                |row| {
                    out.push(row_to_pending_upload(row)?);
                    Ok(())
                },
            )?;
            Ok(out)
        })
    }

    pub fn has_pending(&self) -> Result<bool, StorageError> {
        self.scope.run(|txn| {
            Ok(txn
                .driver
                .run_row(
                    sql::assets::uploads_has(),
                    vec![text_value(&txn.identity_key)],
                    |_row| Ok(()),
                )?
                .is_some())
        })
    }

    pub fn delete(&self, local_storage_id: &str) -> Result<(), StorageError> {
        self.scope.run(|txn| {
            txn.atomic(|| {
                txn.driver.execute(
                    sql::assets::delete_upload(),
                    vec![text_value(&txn.identity_key), text_value(local_storage_id)],
                )?;
                txn.origin_delete(OriginKind::Upload, local_storage_id.as_bytes())
            })
        })
    }

    pub fn complete(
        &self,
        local_storage_id: &str,
        owner: &str,
        convex_id: &str,
        now_ms: i64,
    ) -> Result<bool, StorageError> {
        self.scope.run(|txn| {
            if convex_id.is_empty() {
                return Err(StorageError::Unsatisfiable(
                    "upload completion requires a hosted _storage id".to_owned(),
                ));
            }

            txn.atomic(|| {
                let existing = txn.driver.run_row(
                    sql::replication::read_id_mapping(),
                    vec![
                        text_value(&txn.identity_key),
                        text_value("_storage"),
                        text_value(local_storage_id),
                    ],
                    row_to_id_mapping,
                )?;
                txn.driver.execute(
                    sql::assets::complete_upload(),
                    vec![
                        text_value(&txn.identity_key),
                        text_value(local_storage_id),
                        text_value(owner),
                        text_value(UploadLease::CLAIMED),
                    ],
                )?;
                let completed = txn.driver.changes() > 0;
                if completed {
                    let mapping = IdMapping {
                        table: "_storage".to_owned(),
                        local_id: local_storage_id.to_owned(),
                        mapping: IdMappingContent::Mapped {
                            convex_id: convex_id.to_owned(),
                        },
                        created_time: existing
                            .as_ref()
                            .map_or(now_ms, |mapping| mapping.created_time),
                        updated_time: now_ms,
                    };
                    txn.id_write(&mapping)?;
                    txn.origin_id_mapping_write(&mapping)?;
                    txn.origin_delete(OriginKind::Upload, local_storage_id.as_bytes())?;
                }
                Ok(completed)
            })
        })
    }
}

#[derive(Clone, Copy)]
pub struct Lease<'a> {
    pub(super) scope: Scope<'a>,
}

impl Lease<'_> {
    pub fn write(&self, args: UploadLeaseWrite) -> Result<Option<PendingUpload>, StorageError> {
        self.scope.run(|txn| {
            txn.atomic(|| match args {
                UploadLeaseWrite::Claimed {
                    local_storage_id: None,
                    owner,
                    now_ms,
                    lease_until,
                } => txn.upload_lease_claim_next(owner, now_ms, lease_until),
                UploadLeaseWrite::Pending {
                    local_storage_id,
                    owner,
                    now_ms,
                } => txn.upload_lease_release(&local_storage_id, &owner, now_ms),
                UploadLeaseWrite::Claimed {
                    local_storage_id: Some(local_storage_id),
                    owner,
                    now_ms,
                    lease_until,
                } => txn.upload_lease_claim(&local_storage_id, owner, now_ms, lease_until),
            })
        })
    }
}
