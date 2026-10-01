use super::{
    hex, origin_key, ArchivedRev, AuthoritativeRow, CommitOptions, CommitResult, CommitSource,
    Digest, DocWrite, FieldAt, FxHashSet, LocalEditBase, OriginKind, RevKey, RevState, RowKey,
    Sha256, StorageError, Txn, WriteBatch, REMOTE_PUSH_ENVELOPE_PREFIX,
};
use crate::types::{Bound, ColValue};
use base64::Engine as _;
use serde_json::{json, Map, Value};

/// The component's revisions table as the device store holds it; `revisions(table)` reads it.
pub(super) const REVISIONS: &str = "__e_revisions";

impl Txn<'_> {
    /// Lists every revision a refused push retained in the component's revisions table, in the
    /// settlement's own transaction: the row's after-image from the push, and the bytes of each
    /// group it authored there, under the deployment's revision id where it named one. A store
    /// without that table (one no runtime set up) keeps the archive alone.
    #[cold]
    #[inline(never)]
    pub(super) fn rev_list_retained(
        &self,
        mutation_id: &str,
        rejection: crate::types::Rejection,
        retained: &[crate::types::RetainedRevision],
        now_ms: i64,
    ) -> Result<Option<CommitResult>, StorageError> {
        if retained.is_empty() {
            return Ok(None);
        }
        let Ok(def) = self.store().def(REVISIONS) else {
            return Ok(None);
        };
        let envelope = self
            .watermark_read(&format!("{REMOTE_PUSH_ENVELOPE_PREFIX}{mutation_id}"))?
            .and_then(|row| row.envelope)
            .ok_or_else(|| {
                StorageError::Unsatisfiable("rejected push envelope is missing".to_owned())
            })?;
        let envelope = serde_json::from_str::<Value>(&envelope)
            .map_err(|error| super::json_decode(&error.to_string()))?;
        let origin = if rejection == crate::types::Rejection::Conflict {
            "conflict"
        } else {
            "rejected"
        };
        let mut doc_writes = Vec::with_capacity(retained.len());
        for revision in retained {
            let rev_id = revision
                .server_rev_id
                .as_deref()
                .unwrap_or(&revision.archived_rev_id);
            let row = self.rev_listing(&envelope, revision, rev_id, mutation_id, origin, now_ms)?;
            let id = self.rev_local_id(rev_id)?;
            doc_writes.push(DocWrite::decode(&def, &id, &row.to_string(), now_ms)?);
        }
        self.commit(
            &WriteBatch {
                doc_writes,
                ..WriteBatch::default()
            },
            &CommitOptions {
                source: CommitSource::Remote,
                ..CommitOptions::default()
            },
        )
        .map(Some)
    }

    /// The id this replica holds a revision under: its own copy's, whichever way that arrived
    /// first, else the one derived from the revision's id, so one revision is one row here.
    fn rev_local_id(&self, rev_id: &str) -> Result<String, StorageError> {
        let runtime = self.store().runtime(REVISIONS)?;
        let (scan, filter) = super::documents::doc_scan(
            &runtime,
            Some("by_revid"),
            &[Bound::Eq {
                value: ColValue::Text(rev_id.to_owned()),
            }],
            false,
        )?;
        let hits = super::documents::doc_scan_run(self, &runtime, scan, filter.as_deref(), 1, 0)?;
        Ok(hits.first().map_or_else(
            || {
                format!(
                    "{REVISIONS}|{}",
                    &hex(&Sha256::digest(rev_id.as_bytes()))[..32]
                )
            },
            |(hit, _)| hit.id().to_owned(),
        ))
    }

    /// A revision a page disclosed, as this replica holds it: under the id its own copy of the
    /// revision has, naming its row by the id this replica gives that row. A revision is never an
    /// edit awaiting its verdict here, so a pulled copy settles any local one.
    #[cold]
    #[inline(never)]
    pub(super) fn rev_pulled(
        &self,
        record: &AuthoritativeRow,
    ) -> Result<AuthoritativeRow, StorageError> {
        let Some(row) = record.row.as_deref() else {
            return Ok(record.clone());
        };
        let mut value = serde_json::from_str::<Value>(row)
            .map_err(|error| super::json_decode(&error.to_string()))?;
        let rev_id = super::json_str(&value, "revId")?.to_owned();
        let table = super::json_str(&value, "table")?.to_owned();
        let hosted = super::json_str(&value, "rowId")?.to_owned();
        let row_id = match self.local_id_for_server(&table, &hosted)? {
            Some(local) => local,
            None => super::remote::remote_doc_id_encode(&table, &hosted),
        };
        if let Some(fields) = value.as_object_mut() {
            fields.insert("rowId".to_owned(), row_id.into());
        }
        let id = self.rev_local_id(&rev_id)?;
        self.clear_pending_row(REVISIONS, &id)?;
        Ok(AuthoritativeRow {
            local_document_id: Some(id),
            row: Some(value.to_string()),
            ..record.clone()
        })
    }

    #[inline(never)]
    fn rev_listing(
        &self,
        envelope: &Value,
        revision: &crate::types::RetainedRevision,
        rev_id: &str,
        mutation_id: &str,
        origin: &str,
        now_ms: i64,
    ) -> Result<Value, StorageError> {
        let (table, local_id) = (revision.table.as_str(), revision.local_document_id.as_str());
        let addresses = |entry: &&Value| {
            entry.get("table").and_then(Value::as_str) == Some(table)
                && entry.get("rowId").and_then(Value::as_str) == Some(local_id)
        };
        let list = |key: &str| {
            envelope
                .get(key)
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
        };
        let mut row = Map::new();
        row.insert("revId".to_owned(), rev_id.into());
        row.insert("groupId".to_owned(), mutation_id.into());
        row.insert("table".to_owned(), table.into());
        row.insert("rowId".to_owned(), local_id.into());
        row.insert("origin".to_owned(), origin.into());
        row.insert("status".to_owned(), "retained".into());
        row.insert(
            "fingerprint".to_owned(),
            revision.archived_rev_id.clone().into(),
        );
        // The deployment dates its copy by when the device ran the write; so does this one.
        let created = envelope.get("mutationTime").and_then(Value::as_f64);
        row.insert(
            "createdAt".to_owned(),
            json!(created.unwrap_or_else(|| crate::clock::float(now_ms))),
        );
        let image = list("afterImages").find(addresses);
        let deleted = image
            .and_then(|image| image.get("content"))
            .and_then(Value::as_str)
            == Some("deleted");
        row.insert("deleted".to_owned(), deleted.into());
        if let Some(value) = image.and_then(|image| image.get("value")) {
            if !deleted {
                row.insert("value".to_owned(), value.clone());
            }
        }
        let mut groups = Vec::new();
        for reference in list("merge").filter(addresses) {
            let field = super::json_str(reference, "field")?;
            let effect_id = super::json_str(reference, "effectId")?;
            let epoch = super::json_i64(reference, "epoch")?;
            let effect = self
                .merge_effect_row_read(&FieldAt::new(table, local_id, field), epoch, effect_id)?
                .ok_or_else(|| {
                    StorageError::Unsatisfiable("rejected merge effect is missing".to_owned())
                })?;
            groups.push(json!({
                "field": field,
                "kind": effect.kind,
                "bytes": { "$bytes": base64::engine::general_purpose::STANDARD.encode(&effect.payload) },
            }));
        }
        row.insert("groups".to_owned(), Value::Array(groups));
        Ok(Value::Object(row))
    }

    pub(super) fn rev_checkpoint_write(
        &self,
        state: &RevState,
        now_ms: i64,
    ) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver.keys(&mut |keys| {
            keys.rev_write(&identity, state, now_ms);
            Ok(())
        })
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
        let mut deletes = Vec::new();
        for stale_id in stale_document_ids {
            if self.row_has_pending_edit(table, stale_id)? {
                continue;
            }
            if self.doc_has(table, stale_id)? {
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
        let identity = self.identity_key.read();
        let row = RowKey {
            table: table.to_owned(),
            document_id: document_id.to_owned(),
        };
        self.driver
            .keys(&mut |keys| keys.dirty_has(&identity, &row))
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
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.projection_delete(&identity, table, document_id))?;
        Ok(())
    }

    pub(super) fn clear_current_rev(
        &self,
        table: &str,
        document_id: &str,
    ) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        let key = RevKey {
            rev_id: "main".to_owned(),
            row: RowKey {
                table: table.to_owned(),
                document_id: document_id.to_owned(),
            },
        };
        self.driver.keys(&mut |keys| {
            keys.rev_delete(&identity, &key);
            Ok(())
        })
    }

    pub(super) fn read_rev(&self, key: &RevKey) -> Result<Option<RevState>, StorageError> {
        let identity = self.identity_key.read();
        let stored = self
            .driver
            .keys(&mut |keys| keys.rev_read(&identity, key))?;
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
        let table = self.store().def(&key.row.table)?;
        Ok(Some(crate::field::projection_to_state(
            &key.row,
            Some(table.as_ref()),
            row.as_deref(),
            projection.updated_time,
        )?))
    }
}
