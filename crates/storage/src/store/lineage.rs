use merge::checkpoint::{CausalScope, FieldLineage};

use rustc_hash::FxHashSet;
use sha2::{Digest, Sha256};

use super::{hex, origin_key, EmbeddedStore, FieldAt, Txn, IDENTITY_STATE_META};
use crate::keyspace::record::{Record, Values};
use crate::types::IdentityState;
use crate::{CommitOptions, StorageError, WriteBatch};

const LINEAGE_ALIAS_DEPTH_LIMIT: usize = 256;

pub(super) struct InsertProvenance {
    pub(super) identity_key: [u8; 32],
    pub(super) mutation_id: String,
    pub(super) insert_ordinal: u32,
}

impl InsertProvenance {
    fn encode(&self) -> Vec<u8> {
        Record::default()
            .bytes(&self.identity_key)
            .text(&self.mutation_id)
            .int(i64::from(self.insert_ordinal))
            .into_bytes()
    }

    fn decode(bytes: &[u8]) -> Result<Self, StorageError> {
        let mut values = Values::new(bytes);
        let identity_key = <[u8; 32]>::try_from(values.bytes()?)
            .map_err(|_| StorageError::Unsatisfiable("identity key is not 32 bytes".into()))?;
        let mutation_id = values.text()?;
        let insert_ordinal = u32::try_from(values.int()?)
            .map_err(|_| StorageError::Unsatisfiable("insert ordinal is out of range".into()))?;
        Ok(Self {
            identity_key,
            mutation_id,
            insert_ordinal,
        })
    }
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
    fn lineage_key(&self, prefix: &str, at: &FieldAt<'_>) -> String {
        let identity = self.identity_key.read();
        let key = origin_key(&[
            identity.as_bytes(),
            at.table.as_bytes(),
            at.row_id.as_bytes(),
            at.field.as_bytes(),
        ]);
        format!("{prefix}{}", hex(&Sha256::digest(key)))
    }
}

impl Txn<'_> {
    fn lineage_resolved_key(&self, prefix: &str, at: &FieldAt<'_>) -> Result<String, StorageError> {
        let row = self.lineage_resolved_row(at)?;
        Ok(self
            .store()
            .lineage_key(prefix, &FieldAt::new(at.table, &row, at.field)))
    }

    fn lineage_resolved_row(&self, at: &FieldAt<'_>) -> Result<String, StorageError> {
        let mut row = at.row_id.to_owned();
        let mut path: Vec<String> = Vec::new();
        let mut seen = FxHashSet::default();
        loop {
            if !seen.insert(row.clone()) {
                return Err(StorageError::IncompatibleStore(
                    "cyclic merge lineage alias".into(),
                ));
            }
            let Some(bytes) = self.bootstrap_read(
                &self
                    .store()
                    .lineage_key("merge_alias:", &FieldAt::new(at.table, &row, at.field)),
            )?
            else {
                for alias in path {
                    self.write_bootstrap(
                        &self
                            .store()
                            .lineage_key("merge_alias:", &FieldAt::new(at.table, &alias, at.field)),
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

    pub(super) fn merge_lineage_rekey(
        &self,
        table: &str,
        from: &str,
        to: &str,
    ) -> Result<(), StorageError> {
        if from == to {
            return Ok(());
        }
        for prefix in ["merge_insert:", "merge_local:"] {
            let inserted = |row| {
                self.store()
                    .lineage_key(prefix, &FieldAt::new(table, row, ""))
            };
            if let Some(bytes) = self.bootstrap_read(&inserted(from))? {
                if self.bootstrap_read(&inserted(to))?.is_none() {
                    self.write_bootstrap(&inserted(to), &bytes)?;
                }
            }
        }
        for field in &self.store().def(table)?.merge_fields {
            for prefix in ["merge_lineage:", "merge_insert:"] {
                let source =
                    self.lineage_resolved_key(prefix, &FieldAt::new(table, from, &field.field))?;
                let target =
                    self.lineage_resolved_key(prefix, &FieldAt::new(table, to, &field.field))?;
                if source == target {
                    continue;
                }
                if let Some(bytes) = self.bootstrap_read(&source)? {
                    if let Some(existing) = self.bootstrap_read(&target)? {
                        if existing != bytes {
                            return Err(StorageError::Unsatisfiable(
                                "merge lineage reconciliation conflicts with existing field".into(),
                            ));
                        }
                    } else {
                        self.write_bootstrap(&target, &bytes)?;
                    }
                }
            }
            let target = self.lineage_resolved_row(&FieldAt::new(table, to, &field.field))?;
            if from != target {
                self.write_bootstrap(
                    &self
                        .store()
                        .lineage_key("merge_alias:", &FieldAt::new(table, from, &field.field)),
                    target.as_bytes(),
                )?;
            }
        }
        Ok(())
    }
    #[inline(never)]
    pub(super) fn merge_capture_insert_provenance(
        &self,
        batch: &WriteBatch,
        options: &CommitOptions,
    ) -> Result<(), StorageError> {
        // A device's pushed insert records its mutation on the push, not as a ledger mutation, and
        // its collaborative fields need that insert's lineage before any settlement arrives.
        if !options.is_local() || batch.fresh_ids.is_empty() {
            return Ok(());
        }
        let mutation_id = options
            .mutation_id()
            .or_else(|| options.push().map(|push| push.mutation_id.as_str()));
        let state = self
            .read_meta_for_identity(&self.store().selector_key, IDENTITY_STATE_META)?
            .map(|state| IdentityState::decode(&state))
            .transpose()
            .map_err(|error| {
                StorageError::IncompatibleStore(format!("invalid identity provenance: {error}"))
            })?;
        let identity_key = if let Some(IdentityState {
            identity_key: namespace,
            identity_json: Some(json),
        }) = state
        {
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
        // Every insert is recorded, whatever its table declares now: the deployment records every
        // pushed insert, so a field a later schema adds derives the key it will. An insert no
        // mutation carries is never pushed, so its row alone names it.
        for (ordinal, row) in batch.fresh_ids.iter().enumerate() {
            let at = FieldAt::new(&row.table, &row.document_id, "");
            let Some(mutation_id) = mutation_id else {
                let provenance = InsertProvenance {
                    identity_key,
                    mutation_id: format!("local:{}", row.document_id),
                    insert_ordinal: 0,
                };
                self.merge_provenance_write("merge_local:", &at, &provenance)?;
                continue;
            };
            let provenance = InsertProvenance {
                identity_key,
                mutation_id: mutation_id.to_owned(),
                insert_ordinal: u32::try_from(ordinal)
                    .map_err(|_| StorageError::Unsatisfiable("insert ordinal overflow".into()))?,
            };
            self.merge_provenance_write("merge_insert:", &at, &provenance)?;
            for field in &self.store().def(&row.table)?.merge_fields {
                self.merge_lineage_ensure(&FieldAt::new(
                    &row.table,
                    &row.document_id,
                    &field.field,
                ))?;
            }
        }
        Ok(())
    }

    pub(super) fn merge_lineage_epoch(
        &self,
        at: &FieldAt<'_>,
    ) -> Result<Option<i64>, StorageError> {
        self.lineage_record_read(at)?
            .map(|record| {
                i64::try_from(record.scope.epoch).map_err(|_| {
                    StorageError::Unsatisfiable("merge lineage epoch exceeds storage range".into())
                })
            })
            .transpose()
    }

    fn lineage_record_read(&self, at: &FieldAt<'_>) -> Result<Option<LineageRecord>, StorageError> {
        self.bootstrap_read(&self.lineage_resolved_key("merge_lineage:", at)?)?
            .map(|bytes| LineageRecord::decode(&bytes))
            .transpose()
    }

    fn lineage_record_write(
        &self,
        at: &FieldAt<'_>,
        record: &LineageRecord,
    ) -> Result<(), StorageError> {
        self.write_bootstrap(
            &self.lineage_resolved_key("merge_lineage:", at)?,
            &record.encode(),
        )
    }

    /// Record that this store deleted the field's row. Row ids are never reused, so the mark
    /// holds for the life of the store and outlives the field's reclamation.
    pub(super) fn merge_row_deleted_write(&self, at: &FieldAt<'_>) -> Result<(), StorageError> {
        self.write_bootstrap(&self.store().lineage_key("merge_deleted:", at), &[1])
    }

    /// Whether this store deleted the row and holds it no longer: a row written again after its
    /// delete (a settlement re-rooting it, or a pull) is live.
    pub(super) fn merge_row_deleted(&self, at: &FieldAt<'_>) -> Result<bool, StorageError> {
        Ok(self
            .bootstrap_read(&self.store().lineage_key("merge_deleted:", at))?
            .is_some()
            && !self.doc_has(at.table, at.row_id)?)
    }

    pub(super) fn merge_lineage_scope(
        &self,
        at: &FieldAt<'_>,
    ) -> Result<Option<CausalScope>, StorageError> {
        Ok(self
            .lineage_record_read(at)?
            .filter(|record| !record.cleared)
            .map(|record| record.scope))
    }

    pub(super) fn merge_lineage_ensure(
        &self,
        at: &FieldAt<'_>,
    ) -> Result<CausalScope, StorageError> {
        if let Some(mut record) = self.lineage_record_read(at)? {
            if record.cleared {
                record.cleared = false;
                self.lineage_record_write(at, &record)?;
            }
            return Ok(record.scope);
        }
        let lineage = self.lineage_derive(at)?;
        let epoch = self.merge_manifest_read(at)?.map_or(Ok(0), |manifest| {
            u64::try_from(manifest.epoch)
                .map_err(|_| StorageError::Unsatisfiable("invalid merge lineage epoch".into()))
        })?;
        let record = LineageRecord {
            scope: CausalScope::new(&lineage, epoch),
            cleared: false,
        };
        self.lineage_record_write(at, &record)?;
        Ok(record.scope)
    }

    /// The canonical lineage key every group of the field names: the recorded one, else the one
    /// its first write will record, derived without recording it. A field neither this replica's
    /// insert nor a pull disclosed is `LineagePending`: nothing is written or read under a key no
    /// deployment would admit.
    pub(super) fn merge_lineage_key(&self, at: &FieldAt<'_>) -> Result<[u8; 32], StorageError> {
        if let Some(record) = self.lineage_record_read(at)? {
            return Ok(record.scope.lineage_key);
        }
        Ok(self.lineage_derive(at)?.key())
    }

    /// The field's lineage: its row's inserting mutation's provisional key, else the final key of
    /// the hosted row a pull mapped it to, else, for a row this replica inserted outside any
    /// mutation and so never pushes, the key that insert alone names.
    fn lineage_derive(&self, at: &FieldAt<'_>) -> Result<FieldLineage, StorageError> {
        let row = FieldAt::new(at.table, at.row_id, "");
        let inserted = match self.bootstrap_read(&self.store().lineage_key("merge_insert:", at))? {
            Some(bytes) => Some(bytes),
            None => self.bootstrap_read(&self.store().lineage_key("merge_insert:", &row))?,
        };
        if let Some(bytes) = inserted {
            return Self::lineage_provisional(&bytes, at);
        }
        if let Some(hosted_row_id) = self
            .id_read(at.table, at.row_id)?
            .and_then(|mapping| mapping.convex_id().map(str::to_owned))
        {
            return Ok(FieldLineage::Final {
                table: at.table.to_owned(),
                hosted_row_id,
                field: at.field.to_owned(),
            });
        }
        match self.bootstrap_read(&self.store().lineage_key("merge_local:", &row))? {
            Some(bytes) => Self::lineage_provisional(&bytes, at),
            None => Err(StorageError::LineagePending(format!(
                "{}.{}:{}",
                at.table, at.field, at.row_id
            ))),
        }
    }

    fn lineage_provisional(bytes: &[u8], at: &FieldAt<'_>) -> Result<FieldLineage, StorageError> {
        let invalid = |error: &dyn std::fmt::Display| {
            StorageError::Unsatisfiable(format!("invalid merge insert provenance: {error}"))
        };
        let provenance = InsertProvenance::decode(bytes).map_err(|error| invalid(&error))?;
        FieldLineage::from_insert_provenance(
            &provenance.identity_key,
            &provenance.mutation_id,
            provenance.insert_ordinal,
            at.table,
            at.field,
        )
        .map_err(|error| invalid(&error))
    }

    /// Adopt the canonical lineage a pull disclosed for the field, replacing a key this replica
    /// derived itself. The epoch stays the record's; epoch changes arrive through
    /// [`Self::merge_lineage_transition`].
    pub(super) fn merge_lineage_adopt(
        &self,
        change: &crate::types::RemoteMergeChange,
        local_id: &str,
    ) -> Result<(), StorageError> {
        let at = &FieldAt::new(&change.table, local_id, &change.field);
        let (lineage_key, epoch) = (change.lineage, change.epoch);
        let existing = self.lineage_record_read(at)?;
        if existing
            .as_ref()
            .is_some_and(|record| record.scope.lineage_key == lineage_key)
        {
            return Ok(());
        }
        let epoch = match &existing {
            Some(record) => record.scope.epoch,
            None => u64::try_from(epoch)
                .map_err(|_| StorageError::Unsatisfiable("invalid merge lineage epoch".into()))?,
        };
        self.lineage_record_write(
            at,
            &LineageRecord {
                scope: CausalScope { lineage_key, epoch },
                cleared: existing.is_some_and(|record| record.cleared),
            },
        )
    }

    pub(super) fn merge_lineage_transition(
        &self,
        at: &FieldAt<'_>,
        previous_epoch: i64,
        epoch: i64,
    ) -> Result<CausalScope, StorageError> {
        let previous_epoch = u64::try_from(previous_epoch)
            .map_err(|_| StorageError::Unsatisfiable("invalid merge lineage epoch".into()))?;
        let epoch = u64::try_from(epoch)
            .map_err(|_| StorageError::Unsatisfiable("invalid merge lineage epoch".into()))?;
        let mut record = self.lineage_record_read(at)?.ok_or_else(|| {
            StorageError::Unsatisfiable("remote merge epoch change requires durable lineage".into())
        })?;
        if record.scope.epoch != previous_epoch {
            return Err(StorageError::Unsatisfiable(
                "remote merge lineage epoch does not match its manifest".into(),
            ));
        }
        record.scope.epoch = epoch;
        record.cleared = false;
        self.lineage_record_write(at, &record)?;
        Ok(record.scope)
    }

    pub(super) fn merge_lineage_advance(
        &self,
        at: &FieldAt<'_>,
        cleared: bool,
    ) -> Result<Option<CausalScope>, StorageError> {
        let mut record = match self.lineage_record_read(at)? {
            Some(record) => record,
            None => LineageRecord {
                scope: self.merge_lineage_ensure(at)?,
                cleared: false,
            },
        };
        record.scope.epoch =
            record.scope.epoch.checked_add(1).ok_or_else(|| {
                StorageError::Unsatisfiable("merge lineage epoch exhausted".into())
            })?;
        record.cleared = cleared;
        self.lineage_record_write(at, &record)?;
        Ok(Some(record.scope))
    }

    pub(super) fn merge_provenance_write(
        &self,
        prefix: &str,
        at: &FieldAt<'_>,
        provenance: &InsertProvenance,
    ) -> Result<(), StorageError> {
        let key = self.store().lineage_key(prefix, at);
        let bytes = provenance.encode();
        if let Some(existing) = self.bootstrap_read(&key)? {
            if existing != bytes {
                return Err(StorageError::Unsatisfiable(
                    "merge insert provenance cannot change".into(),
                ));
            }
            return Ok(());
        }
        self.write_bootstrap(&key, &bytes)
    }
}
