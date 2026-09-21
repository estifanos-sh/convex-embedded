use super::{
    blob_at, int_at, origin_key, rev_lifecycle_at, row_to_rev_state, sql, text_at, text_value,
    ArchivedRev, AuthoritativeRow, CommitOptions, CommitResult, CommitSource, EmbeddedStore,
    FxHashSet, LocalEditBase, OriginKind, RevKey, RevState, RowKey, StorageError, Txn, Value,
    WriteBatch,
};

impl EmbeddedStore {
    pub fn rev_write(&self, state: &RevState) -> Result<(), StorageError> {
        let txn = self.lock();
        txn.atomic(|| {
            txn.rev_checkpoint_write(state, state.updated_time)?;
            txn.origin_revision_write(state)
        })
    }

    pub fn rev_read(&self, row: &RowKey) -> Result<Vec<RevState>, StorageError> {
        let mut out = Vec::new();
        let txn = self.lock();
        txn.materialize_dirty_heads()?;
        txn.driver.run_rows(
            sql::revisions::read_document_revs(),
            vec![
                text_value(&txn.identity_key),
                text_value(&row.table),
                text_value(&row.document_id),
            ],
            |data| {
                out.push(RevState {
                    key: RevKey {
                        rev_id: text_at(data, 0)?,
                        row: row.clone(),
                    },
                    snapshot: blob_at(data, 1)?,
                    frontier: blob_at(data, 2)?,
                    lifecycle: rev_lifecycle_at(data, 3)?,
                    updated_time: int_at(data, 10)?,
                });
                Ok(())
            },
        )?;
        if !out.iter().any(|state| state.key.rev_id == "main") {
            if let Some(current) = txn.read_rev(&RevKey {
                rev_id: "main".to_owned(),
                row: row.clone(),
            })? {
                out.push(current);
            }
        }
        Ok(out)
    }
}

impl Txn<'_> {
    pub(super) fn rev_checkpoint_write(
        &self,
        state: &RevState,
        now_ms: i64,
    ) -> Result<(), StorageError> {
        let archived = state.lifecycle.archived();
        self.driver.execute(
            sql::revisions::write_rev(),
            vec![
                text_value(&self.identity_key),
                text_value(&state.key.row.table),
                text_value(&state.key.row.document_id),
                text_value(&state.key.rev_id),
                Value::Blob(state.snapshot.clone()),
                Value::Blob(state.frontier.clone()),
                text_value(state.lifecycle.as_str()),
                archived.map_or(Value::Null, |value| text_value(&value.parent)),
                archived
                    .and_then(|value| value.server_rev_id.clone())
                    .map_or(Value::Null, text_value),
                archived
                    .and_then(|value| value.server_root_id.clone())
                    .map_or(Value::Null, text_value),
                archived
                    .and_then(|value| value.server_node_id.clone())
                    .map_or(Value::Null, text_value),
                archived
                    .and_then(|value| value.base_root_id.clone())
                    .map_or(Value::Null, text_value),
                archived
                    .and_then(|value| value.base_node_id.clone())
                    .map_or(Value::Null, text_value),
                Value::from_i64(now_ms),
                Value::from_i64(now_ms),
            ],
        )?;
        Ok(())
    }

    pub(super) fn archive_current_rev(
        &self,
        table: &str,
        local_id: &str,
        archived: ArchivedRev,
        now_ms: i64,
    ) -> Result<Option<String>, StorageError> {
        let current_key = RevKey {
            rev_id: "main".to_owned(),
            row: RowKey {
                table: table.to_owned(),
                document_id: local_id.to_owned(),
            },
        };
        let Some(current) = self.read_rev(&current_key)? else {
            return Ok(None);
        };
        let archive_id = crate::field::archive_rev_id(&current.frontier);
        self.rev_checkpoint_write(
            &RevState {
                key: RevKey {
                    rev_id: archive_id.clone(),
                    row: current.key.row,
                },
                snapshot: current.snapshot,
                frontier: current.frontier,
                lifecycle: crate::types::RevLifecycle::Archived(ArchivedRev {
                    parent: current.key.rev_id,
                    ..archived
                }),
                updated_time: now_ms,
            },
            now_ms,
        )?;
        Ok(Some(archive_id))
    }

    pub(super) fn detach_stale_projection_document(
        &self,
        record: &AuthoritativeRow,
        stale_id: &str,
        reroots: &mut Vec<crate::types::RetainedRevision>,
    ) -> Result<(), StorageError> {
        if self
            .read_pending_local_edit(&record.table, stale_id)?
            .is_some()
        {
            self.materialize_dirty_head_for_row(&record.table, stale_id)?;
            if let Some(archived_rev_id) = self.archive_current_rev(
                &record.table,
                stale_id,
                ArchivedRev::default(),
                record.received_time,
            )? {
                reroots.push(crate::types::RetainedRevision {
                    table: record.table.clone(),
                    local_document_id: stale_id.to_owned(),
                    archived_rev_id,
                    server_rev_id: None,
                });
            }
        }
        self.rev_delete_current(&record.table, stale_id)?;
        self.origin_delete(
            OriginKind::RemoteProjection,
            &origin_key(&[record.table.as_bytes(), stale_id.as_bytes()]),
        )
    }

    pub(super) fn delete_stale_projection_rows(
        &self,
        table: &str,
        stale_document_ids: &FxHashSet<String>,
    ) -> Result<Option<CommitResult>, StorageError> {
        if stale_document_ids.is_empty() {
            return Ok(None);
        }
        let runtime = self.runtime(table)?;
        let mut deletes = Vec::new();
        for stale_id in stale_document_ids {
            if self.row_has_pending_edit(table, stale_id)? {
                continue;
            }
            let exists = self.driver.run_row(
                &runtime.read_sql,
                vec![text_value(&self.identity_key), text_value(stale_id)],
                |_| Ok(()),
            )?;
            if exists.is_some() {
                deletes.push(crate::types::DeleteIn {
                    id: stale_id.clone(),
                    table: table.to_owned(),
                });
            }
        }
        if deletes.is_empty() {
            return Ok(None);
        }
        deletes.sort_by(|a, b| a.id.cmp(&b.id));
        let commit = self.commit(
            &WriteBatch {
                deletes,
                ..WriteBatch::default()
            },
            &CommitOptions {
                source: CommitSource::Remote,
                ..CommitOptions::default()
            },
        )?;
        Ok(Some(commit))
    }

    pub(super) fn row_has_pending_edit(
        &self,
        table: &str,
        document_id: &str,
    ) -> Result<bool, StorageError> {
        let dirty = self.driver.run_row(
            sql::revisions::dirty_head_has(),
            vec![
                text_value(&self.identity_key),
                text_value(table),
                text_value(document_id),
            ],
            |_| Ok(()),
        )?;
        Ok(dirty.is_some())
    }

    pub(super) fn read_pending_local_edit(
        &self,
        table: &str,
        document_id: &str,
    ) -> Result<Option<LocalEditBase>, StorageError> {
        let head = self.read_dirty_head(table, document_id)?;
        Ok(head.map(|head| LocalEditBase {
            root_id: head.base_root_id,
            node_id: head.base_node_id,
            projection_hash: head.base_projection_hash,
        }))
    }

    pub(super) fn rev_delete_current(
        &self,
        table: &str,
        document_id: &str,
    ) -> Result<(), StorageError> {
        self.clear_current_rev(table, document_id)?;
        self.clear_pending_row(table, document_id)?;
        let params = || {
            vec![
                text_value(&self.identity_key),
                text_value(table),
                text_value(document_id),
            ]
        };
        self.driver
            .execute(sql::projections::delete_projection_row(), params())?;
        self.remote_subscription_state_cache_clear();
        Ok(())
    }

    pub(super) fn clear_current_rev(
        &self,
        table: &str,
        document_id: &str,
    ) -> Result<(), StorageError> {
        let params = || {
            vec![
                text_value(&self.identity_key),
                text_value(table),
                text_value(document_id),
                text_value("main"),
            ]
        };
        self.driver.execute(sql::revisions::delete_rev(), params())
    }

    pub(super) fn read_rev(&self, key: &RevKey) -> Result<Option<RevState>, StorageError> {
        let stored = self.driver.run_row(
            sql::revisions::read_rev(),
            vec![
                text_value(&self.identity_key),
                text_value(&key.row.table),
                text_value(&key.row.document_id),
                text_value(&key.rev_id),
            ],
            row_to_rev_state,
        )?;
        if let Some(state) = stored {
            return Ok(Some(state));
        }
        if key.rev_id != "main" {
            return Ok(None);
        }
        let Some(projection) = self.remote_doc_read(&key.row.table, &key.row.document_id)? else {
            return Ok(None);
        };
        if projection.current_rev_id != key.rev_id {
            return Ok(None);
        }
        let row = self.materialized_doc_row(&key.row)?;
        let table = self.def(&key.row.table)?;
        Ok(Some(crate::field::projection_to_state(
            &key.row,
            Some(table.as_ref()),
            row.as_deref(),
            projection.updated_time,
        )?))
    }
}
