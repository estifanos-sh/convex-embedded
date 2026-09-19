use merge::checkpoint::{CausalScope, FieldLineage};

use rustc_hash::FxHashSet;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::{hex, origin_key, EmbeddedStore, IDENTITY_STATE_META};
#[cfg(any(test, feature = "testkit"))]
use super::{lock, validate_merge_repository_key};
use crate::{CommitOptions, StorageError, WriteBatch};

const LINEAGE_ALIAS_DEPTH_LIMIT: usize = 256;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct InsertProvenance {
    identity_key: [u8; 32],
    mutation_id: String,
    insert_ordinal: u32,
}

struct LineageRecord {
    scope: CausalScope,
    cleared: bool,
}

impl LineageRecord {
    fn encode(&self) -> [u8; 41] {
        let mut bytes = [0; 41];
        bytes[..32].copy_from_slice(&self.scope.lineage_key);
        bytes[32..40].copy_from_slice(&self.scope.epoch.to_be_bytes());
        bytes[40] = u8::from(self.cleared);
        bytes
    }

    fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        if bytes.len() != 41 || bytes[40] > 1 {
            return Err(StorageError::Unsatisfiable(
                "invalid durable merge lineage record".into(),
            ));
        }
        let mut lineage_key = [0; 32];
        lineage_key.copy_from_slice(&bytes[..32]);
        let mut epoch = [0; 8];
        epoch.copy_from_slice(&bytes[32..40]);
        Ok(Self {
            scope: CausalScope {
                lineage_key,
                epoch: u64::from_be_bytes(epoch),
            },
            cleared: bytes[40] == 1,
        })
    }
}

impl EmbeddedStore {
    fn lineage_resolved_row(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
    ) -> Result<String, StorageError> {
        let mut row = row_id.to_owned();
        let mut path: Vec<String> = Vec::new();
        let mut seen = FxHashSet::default();
        loop {
            if !seen.insert(row.clone()) {
                return Err(StorageError::IncompatibleStore(
                    "cyclic merge lineage alias".into(),
                ));
            }
            let Some(bytes) = self.bootstrap_read_unlocked(&self.lineage_key(
                "merge_alias:",
                table,
                &row,
                field,
            ))?
            else {
                for alias in path {
                    self.write_bootstrap_unlocked(
                        &self.lineage_key("merge_alias:", table, &alias, field),
                        row.as_bytes(),
                    )?;
                }
                return Ok(row);
            };
            if path.len() == LINEAGE_ALIAS_DEPTH_LIMIT {
                return Err(StorageError::IncompatibleStore(
                    "merge lineage alias depth exceeds limit".into(),
                ));
            }
            path.push(row);
            row = String::from_utf8(bytes).map_err(|_| {
                StorageError::IncompatibleStore("invalid merge lineage alias".into())
            })?;
        }
    }

    fn lineage_resolved_key(
        &self,
        prefix: &str,
        table: &str,
        row_id: &str,
        field: &str,
    ) -> Result<String, StorageError> {
        let row = self.lineage_resolved_row(table, row_id, field)?;
        Ok(self.lineage_key(prefix, table, &row, field))
    }

    pub(super) fn merge_lineage_rekey_unlocked(
        &self,
        table: &str,
        from: &str,
        to: &str,
    ) -> Result<(), StorageError> {
        if from == to {
            return Ok(());
        }
        for field in &self.def(table)?.merge_fields {
            for prefix in ["merge_lineage:", "merge_insert:"] {
                let source = self.lineage_resolved_key(prefix, table, from, &field.field)?;
                let target = self.lineage_resolved_key(prefix, table, to, &field.field)?;
                if source == target {
                    continue;
                }
                if let Some(bytes) = self.bootstrap_read_unlocked(&source)? {
                    if let Some(existing) = self.bootstrap_read_unlocked(&target)? {
                        if existing != bytes {
                            return Err(StorageError::Unsatisfiable(
                                "merge lineage reconciliation conflicts with existing field".into(),
                            ));
                        }
                    } else {
                        self.write_bootstrap_unlocked(&target, &bytes)?;
                    }
                }
            }
            let target = self.lineage_resolved_row(table, to, &field.field)?;
            if from != target {
                self.write_bootstrap_unlocked(
                    &self.lineage_key("merge_alias:", table, from, &field.field),
                    target.as_bytes(),
                )?;
            }
        }
        Ok(())
    }
    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn merge_lineage_read(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
    ) -> Result<Option<CausalScope>, StorageError> {
        validate_merge_repository_key(table, row_id, field)?;
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| self.merge_lineage_scope_unlocked(table, row_id, field))
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn merge_lineage_rekey_for_testkit(
        &self,
        table: &str,
        from: &str,
        to: &str,
    ) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| self.merge_lineage_rekey_unlocked(table, from, to))
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn merge_lineage_ensure(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
    ) -> Result<CausalScope, StorageError> {
        validate_merge_repository_key(table, row_id, field)?;
        let _guard = lock(&self.operation_lock);
        if !self
            .def(table)?
            .merge_fields
            .iter()
            .any(|entry| entry.field == field)
        {
            return Err(StorageError::Unsatisfiable(
                "merge lineage targets undeclared field".into(),
            ));
        }
        self.transaction_unlocked(|| self.merge_lineage_ensure_unlocked(table, row_id, field))
    }

    pub(super) fn merge_capture_insert_provenance_unlocked(
        &self,
        batch: &WriteBatch,
        options: &CommitOptions,
    ) -> Result<(), StorageError> {
        let Some(mutation_id) = options.mutation_id() else {
            return Ok(());
        };
        if !options.is_local() || batch.fresh_ids.is_empty() {
            return Ok(());
        }
        if batch
            .fresh_ids
            .iter()
            .map(|row| self.def(&row.table))
            .collect::<Result<Vec<_>, _>>()?
            .iter()
            .all(|table| table.merge_fields.is_empty())
        {
            return Ok(());
        }
        let state = self
            .read_meta_for_identity_unlocked(&self.selector_key, IDENTITY_STATE_META)?
            .map(|state| serde_json::from_str::<(String, Option<String>)>(&state))
            .transpose()
            .map_err(|error| {
                StorageError::IncompatibleStore(format!("invalid identity provenance: {error}"))
            })?;
        let identity_key = if let Some((namespace, Some(json))) = state {
            if namespace != self.identity_key.read() {
                return Err(StorageError::IncompatibleStore(
                    "identity provenance partition mismatch".into(),
                ));
            }
            let identity: serde_json::Value = serde_json::from_str(&json).map_err(|error| {
                StorageError::IncompatibleStore(format!("invalid identity provenance: {error}"))
            })?;
            let token = identity
                .get("tokenIdentifier")
                .and_then(serde_json::Value::as_str)
                .ok_or_else(|| {
                    StorageError::IncompatibleStore(
                        "authenticated identity provenance has no tokenIdentifier".into(),
                    )
                })?;
            merge::checkpoint::authenticated_identity_key(token).map_err(|error| {
                StorageError::IncompatibleStore(format!("invalid identity provenance: {error}"))
            })?
        } else {
            if !matches!(self.identity_key.read().as_str(), "" | "unauthenticated") {
                return Err(StorageError::IncompatibleStore(
                    "authenticated insert requires persisted identity provenance".into(),
                ));
            }
            merge::checkpoint::unauthenticated_identity_key()
        };
        for (ordinal, row) in batch.fresh_ids.iter().enumerate() {
            let insert_ordinal = u32::try_from(ordinal)
                .map_err(|_| StorageError::Unsatisfiable("insert ordinal overflow".into()))?;
            for field in &self.def(&row.table)?.merge_fields {
                let provenance = InsertProvenance {
                    identity_key,
                    mutation_id: mutation_id.to_owned(),
                    insert_ordinal,
                };
                self.merge_insert_provenance_write_unlocked(
                    &row.table,
                    &row.document_id,
                    &field.field,
                    &provenance,
                )?;
                self.merge_lineage_ensure_unlocked(&row.table, &row.document_id, &field.field)?;
            }
        }
        Ok(())
    }

    pub(super) fn merge_lineage_epoch_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
    ) -> Result<Option<i64>, StorageError> {
        self.lineage_record_read_unlocked(table, row_id, field)?
            .map(|record| {
                i64::try_from(record.scope.epoch).map_err(|_| {
                    StorageError::Unsatisfiable("merge lineage epoch exceeds storage range".into())
                })
            })
            .transpose()
    }

    fn lineage_key(&self, prefix: &str, table: &str, row_id: &str, field: &str) -> String {
        let identity = self.identity_key.read();
        let key = origin_key(&[
            identity.as_bytes(),
            table.as_bytes(),
            row_id.as_bytes(),
            field.as_bytes(),
        ]);
        format!("{prefix}{}", hex(&Sha256::digest(key)))
    }

    fn lineage_record_read_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
    ) -> Result<Option<LineageRecord>, StorageError> {
        self.bootstrap_read_unlocked(&self.lineage_resolved_key(
            "merge_lineage:",
            table,
            row_id,
            field,
        )?)?
        .map(|bytes| LineageRecord::decode(&bytes))
        .transpose()
    }

    fn lineage_record_write_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        record: &LineageRecord,
    ) -> Result<(), StorageError> {
        self.write_bootstrap_unlocked(
            &self.lineage_resolved_key("merge_lineage:", table, row_id, field)?,
            &record.encode(),
        )
    }

    pub(super) fn merge_lineage_scope_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
    ) -> Result<Option<CausalScope>, StorageError> {
        Ok(self
            .lineage_record_read_unlocked(table, row_id, field)?
            .filter(|record| !record.cleared)
            .map(|record| record.scope))
    }

    pub(super) fn merge_lineage_ensure_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
    ) -> Result<CausalScope, StorageError> {
        if let Some(mut record) = self.lineage_record_read_unlocked(table, row_id, field)? {
            if record.cleared {
                record.cleared = false;
                self.lineage_record_write_unlocked(table, row_id, field, &record)?;
            }
            return Ok(record.scope);
        }
        let lineage = if let Some(bytes) =
            self.bootstrap_read_unlocked(&self.lineage_key("merge_insert:", table, row_id, field))?
        {
            let provenance: InsertProvenance = serde_json::from_slice(&bytes).map_err(|error| {
                StorageError::Unsatisfiable(format!("invalid merge insert provenance: {error}"))
            })?;
            FieldLineage::from_insert_provenance(
                &provenance.identity_key,
                &provenance.mutation_id,
                provenance.insert_ordinal,
                table,
                field,
            )
            .map_err(|error| {
                StorageError::Unsatisfiable(format!("invalid merge insert provenance: {error}"))
            })?
        } else {
            let mapping = self.id_read_unlocked(table, row_id)?.ok_or_else(|| {
                StorageError::Unsatisfiable("merge lineage requires durable row provenance".into())
            })?;
            let hosted_row_id = mapping.convex_id().ok_or_else(|| {
                StorageError::Unsatisfiable(
                    "merge lineage requires durable insert provenance for a local row".into(),
                )
            })?;
            FieldLineage::Final {
                table: table.to_owned(),
                hosted_row_id: hosted_row_id.to_owned(),
                field: field.to_owned(),
            }
        };
        let epoch = self
            .merge_manifest_read_unlocked(table, row_id, field)?
            .map_or(Ok(0), |manifest| {
                u64::try_from(manifest.epoch)
                    .map_err(|_| StorageError::Unsatisfiable("invalid merge lineage epoch".into()))
            })?;
        let record = LineageRecord {
            scope: CausalScope::new(&lineage, epoch),
            cleared: false,
        };
        self.lineage_record_write_unlocked(table, row_id, field, &record)?;
        Ok(record.scope)
    }

    pub(super) fn merge_lineage_transition_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        previous_epoch: i64,
        epoch: i64,
    ) -> Result<CausalScope, StorageError> {
        let previous_epoch = u64::try_from(previous_epoch)
            .map_err(|_| StorageError::Unsatisfiable("invalid merge lineage epoch".into()))?;
        let epoch = u64::try_from(epoch)
            .map_err(|_| StorageError::Unsatisfiable("invalid merge lineage epoch".into()))?;
        let mut record = self
            .lineage_record_read_unlocked(table, row_id, field)?
            .ok_or_else(|| {
                StorageError::Unsatisfiable(
                    "remote merge epoch change requires durable lineage".into(),
                )
            })?;
        if record.scope.epoch != previous_epoch {
            return Err(StorageError::Unsatisfiable(
                "remote merge lineage epoch does not match its manifest".into(),
            ));
        }
        record.scope.epoch = epoch;
        record.cleared = false;
        self.lineage_record_write_unlocked(table, row_id, field, &record)?;
        Ok(record.scope)
    }

    pub(super) fn merge_lineage_advance_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        cleared: bool,
    ) -> Result<Option<CausalScope>, StorageError> {
        let mut record = match self.lineage_record_read_unlocked(table, row_id, field)? {
            Some(record) => record,
            None => LineageRecord {
                scope: self.merge_lineage_ensure_unlocked(table, row_id, field)?,
                cleared: false,
            },
        };
        record.scope.epoch =
            record.scope.epoch.checked_add(1).ok_or_else(|| {
                StorageError::Unsatisfiable("merge lineage epoch exhausted".into())
            })?;
        record.cleared = cleared;
        self.lineage_record_write_unlocked(table, row_id, field, &record)?;
        Ok(Some(record.scope))
    }

    fn merge_insert_provenance_write_unlocked(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        provenance: &InsertProvenance,
    ) -> Result<(), StorageError> {
        let key = self.lineage_key("merge_insert:", table, row_id, field);
        let bytes = serde_json::to_vec(provenance).map_err(|error| {
            StorageError::Unsatisfiable(format!("invalid merge insert provenance: {error}"))
        })?;
        if let Some(existing) = self.bootstrap_read_unlocked(&key)? {
            if existing != bytes {
                return Err(StorageError::Unsatisfiable(
                    "merge insert provenance cannot change".into(),
                ));
            }
            return Ok(());
        }
        self.write_bootstrap_unlocked(&key, &bytes)
    }

    #[cfg(any(test, feature = "testkit"))]
    pub(crate) fn install_merge_insert_provenance_for_testkit(
        &self,
        table: &str,
        row_id: &str,
        field: &str,
        identity_key: &[u8; 32],
        mutation_id: &str,
        insert_ordinal: u32,
    ) -> Result<(), StorageError> {
        validate_merge_repository_key(table, row_id, field)?;
        let _guard = lock(&self.operation_lock);
        self.transaction_unlocked(|| {
            self.merge_insert_provenance_write_unlocked(
                table,
                row_id,
                field,
                &InsertProvenance {
                    identity_key: *identity_key,
                    mutation_id: mutation_id.to_owned(),
                    insert_ordinal,
                },
            )
        })
    }
}
