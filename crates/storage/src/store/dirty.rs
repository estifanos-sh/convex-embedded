use super::{
    durable_doc_data, is_fresh_id, lock, map_json_path, millis, parse_json_row, row_to_dirty_head,
    set_json_path, sql, text_value, wall_ms, ControlFlow, DirtyHead, DirtyHeadDebug, EmbeddedStore,
    MergeField, RevKey, RowChangeOp, RowKey, StorageError, TableDef, Txn, Value, WriteBatch,
};

impl EmbeddedStore {
    pub fn dirty_heads_debug_read(&self) -> Result<Vec<DirtyHeadDebug>, StorageError> {
        let txn = self.lock();
        let mut heads = Vec::new();
        txn.driver.run_rows(
            sql::revisions::read_dirty_heads(),
            vec![text_value(&txn.identity_key)],
            |row| {
                let head = row_to_dirty_head(row)?;
                heads.push(DirtyHeadDebug {
                    row: head.row,
                    op: head.change.op,
                    first_commit_seq: head.first_commit_seq,
                    updated_commit_seq: head.updated_commit_seq,
                    created_time: head.created_time,
                    updated_time: head.updated_time,
                    server_document_id: head.server_document_id,
                    base_projection_hash: head.base_projection_hash,
                    base_root_id: head.base_root_id,
                    base_node_id: head.base_node_id,
                    logical_clock: head.logical_clock,
                });
                Ok(())
            },
        )?;
        Ok(heads)
    }
}

impl Txn<'_> {
    pub(super) fn materialize_dirty_head_for_row(
        &self,
        table: &str,
        document_id: &str,
    ) -> Result<(), StorageError> {
        let Some(head) = self.read_dirty_head(table, document_id)? else {
            return Ok(());
        };
        self.materialize_dirty_head_state(&head)
    }

    pub(super) fn read_dirty_head(
        &self,
        table: &str,
        document_id: &str,
    ) -> Result<Option<DirtyHead>, StorageError> {
        self.driver.run_row(
            sql::revisions::read_dirty_head(),
            vec![
                text_value(&self.identity_key),
                text_value(table),
                text_value(document_id),
            ],
            row_to_dirty_head,
        )
    }

    pub(super) fn clear_pending_row(
        &self,
        table: &str,
        document_id: &str,
    ) -> Result<(), StorageError> {
        self.driver.execute(
            sql::revisions::delete_dirty_head(),
            vec![
                text_value(&self.identity_key),
                text_value(table),
                text_value(document_id),
            ],
        )?;
        Ok(())
    }

    pub(super) fn write_dirty_heads_for_batch(
        &self,
        commit_seq: i64,
        batch: &WriteBatch,
    ) -> Result<(), StorageError> {
        let logical_clock = lock(&self.clock).now(wall_ms()?);
        let now_ms = millis(logical_clock);
        for doc_write in &batch.doc_writes {
            self.write_dirty_head(
                &RowKey {
                    document_id: doc_write.id.clone(),
                    table: doc_write.table.clone(),
                },
                RowChangeOp::Write,
                commit_seq,
                now_ms,
                logical_clock,
                is_fresh_id(&batch.fresh_ids, &doc_write.table, &doc_write.id),
            )?;
        }
        for delete in &batch.deletes {
            self.write_dirty_head(
                &RowKey {
                    document_id: delete.id.clone(),
                    table: delete.table.clone(),
                },
                RowChangeOp::Delete,
                commit_seq,
                now_ms,
                logical_clock,
                false,
            )?;
        }
        Ok(())
    }

    pub(super) fn write_dirty_head(
        &self,
        row: &RowKey,
        op: RowChangeOp,
        commit_seq: i64,
        now_ms: i64,
        logical_clock: f64,
        fresh: bool,
    ) -> Result<(), StorageError> {
        self.commit_seq_note(commit_seq);
        if fresh {
            let result = self.driver.execute(
                sql::revisions::write_dirty_head_fresh(),
                vec![
                    text_value(&self.identity_key),
                    text_value(&row.table),
                    text_value(&row.document_id),
                    text_value(op.as_str()),
                    Value::from_i64(commit_seq),
                    Value::from_i64(commit_seq),
                    Value::from_i64(now_ms),
                    Value::from_i64(now_ms),
                    Value::from_f64(logical_clock),
                ],
            );
            return result;
        }
        self.driver.execute(
            sql::revisions::write_dirty_head_from_projection(),
            vec![
                text_value(&self.identity_key),
                text_value(&row.table),
                text_value(&row.document_id),
                text_value(op.as_str()),
                Value::from_i64(commit_seq),
                Value::from_i64(commit_seq),
                Value::from_i64(now_ms),
                Value::from_i64(now_ms),
                Value::from_f64(logical_clock),
                text_value(&self.identity_key),
                text_value(&row.table),
                text_value(&row.document_id),
            ],
        )
    }

    pub(super) fn materialize_dirty_heads(&self) -> Result<(), StorageError> {
        if !self.dirty_heads_has()? {
            return Ok(());
        }
        self.atomic(|| self.materialize_dirty_heads_in_tx())
    }

    pub(super) fn materialize_dirty_heads_in_tx(&self) -> Result<(), StorageError> {
        let mut heads = Vec::new();
        self.driver.run_rows(
            sql::revisions::read_dirty_heads(),
            vec![text_value(&self.identity_key)],
            |row| {
                heads.push(row_to_dirty_head(row)?);
                Ok(())
            },
        )?;
        let mut start = 0usize;
        while start < heads.len() {
            let commit_seq = heads[start].first_commit_seq;
            let mut end = start + 1;
            while end < heads.len() && heads[end].first_commit_seq == commit_seq {
                end += 1;
            }
            self.materialize_dirty_head_commit(&heads[start..end])?;
            start = end;
        }
        Ok(())
    }

    pub(super) fn dirty_heads_has(&self) -> Result<bool, StorageError> {
        let mut found = false;
        self.driver.run_rows_until(
            sql::revisions::dirty_heads_has(),
            vec![text_value(&self.identity_key)],
            |_| {
                found = true;
                Ok(ControlFlow::Break(()))
            },
        )?;
        Ok(found)
    }

    pub(super) fn materialize_dirty_head_commit(
        &self,
        heads: &[DirtyHead],
    ) -> Result<(), StorageError> {
        for head in heads {
            self.materialize_dirty_head_state(head)?;
        }
        Ok(())
    }

    pub(super) fn materialize_dirty_head_state(
        &self,
        head: &DirtyHead,
    ) -> Result<(), StorageError> {
        let table_def = self.def(&head.row.table)?;
        let key = RevKey {
            rev_id: "main".to_owned(),
            row: head.row.clone(),
        };
        let projection = match head.change.op {
            RowChangeOp::Write => {
                let Some(row) = self.materialized_doc_row(&head.row)? else {
                    return Ok(());
                };
                Some(durable_doc_data(&table_def, &row, &[])?)
            }
            RowChangeOp::Delete => None,
        };
        let existing = self.read_rev(&key)?;
        if let Some(existing) = existing.as_ref() {
            let current = crate::field::rev_doc_read(existing, &head.row.document_id)?;
            if current == projection {
                return Ok(());
            }
        }
        let state = crate::field::projection_to_state(
            &head.row,
            Some(table_def.as_ref()),
            projection.as_deref(),
            head.updated_time,
        )?;
        self.rev_checkpoint_write(&state, head.updated_time)?;
        Ok(())
    }

    pub(super) fn materialized_doc_row(
        &self,
        row: &RowKey,
    ) -> Result<Option<String>, StorageError> {
        self.doc_read(&row.table, &row.document_id)
    }

    pub(super) fn materialize_merge_row_fields(
        &self,
        table: &TableDef,
        fields: &[crate::types::MergeFieldDef],
        id: &str,
        stored: &str,
    ) -> Result<String, StorageError> {
        if fields.is_empty() {
            return Ok(stored.to_owned());
        }
        let ids = [id.to_owned()];
        let manifests = self.merge_manifests_page_read(&table.name, &ids, fields)?;
        self.materialize_merge_row_with_manifests(fields, id, stored, &manifests)
    }

    pub(super) fn materialize_merge_rows_fields(
        &self,
        table: &TableDef,
        fields: &[crate::types::MergeFieldDef],
        docs: &[(String, String)],
    ) -> Result<Vec<String>, StorageError> {
        if fields.is_empty() {
            return Ok(docs.iter().map(|(_, stored)| stored.clone()).collect());
        }
        let ids: Vec<String> = docs.iter().map(|(id, _)| id.clone()).collect();
        let manifests = self.merge_manifests_page_read(&table.name, &ids, fields)?;
        docs.iter()
            .map(|(id, stored)| {
                self.materialize_merge_row_with_manifests(fields, id, stored, &manifests)
            })
            .collect()
    }

    fn materialize_merge_row_with_manifests(
        &self,
        fields: &[crate::types::MergeFieldDef],
        id: &str,
        stored: &str,
        manifests: &super::MergeManifestIndex,
    ) -> Result<String, StorageError> {
        if fields.is_empty() {
            return Ok(stored.to_owned());
        }
        let serde_json::Value::Object(mut object) = parse_json_row(stored)? else {
            return Err(StorageError::Decode {
                expected: "stored document JSON object",
                index: 0,
                got: stored.chars().take(16).collect(),
            });
        };
        let by_field = manifests.get(id);
        for field in fields {
            let value = by_field
                .and_then(|fields| fields.get(&field.field))
                .map(|manifest| self.merge_repository_value_for_manifest(manifest, field.kind))
                .transpose()?
                .flatten();
            let Some(value) = value else {
                if !field.optional && map_json_path(&object, &field.field).is_none() {
                    let empty = crate::field::merge_doc_value(&MergeField::default(), field.kind)?;
                    set_json_path(&mut object, &field.field, empty);
                }
                continue;
            };
            set_json_path(&mut object, &field.field, value);
        }
        Ok(crate::field::encode_json_iteratively(
            serde_json::Value::Object(object),
        ))
    }
}
