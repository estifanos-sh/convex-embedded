use super::{
    combine_rollback, durable_doc_data, is_fresh_id, lock, map_json_path, parse_json_row,
    row_to_dirty_head, set_json_path, sql, text_value, wall_ms, ControlFlow, CrdtField, DirtyHead,
    DirtyHeadDebug, EmbeddedStore, RevKey, RowChangeOp, RowKey, StorageError, TableDef, Value,
    WriteBatch,
};

impl EmbeddedStore {
    pub(super) fn materialize_dirty_head_for_row_unlocked(
        &self,
        table: &str,
        document_id: &str,
    ) -> Result<(), StorageError> {
        let Some(head) = self.read_dirty_head_unlocked(table, document_id)? else {
            return Ok(());
        };
        self.materialize_dirty_head_state_unlocked(&head)
    }

    pub(super) fn read_dirty_head_unlocked(
        &self,
        table: &str,
        document_id: &str,
    ) -> Result<Option<DirtyHead>, StorageError> {
        self.driver.run_row(
            sql::revisions::read_dirty_head(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(table.to_owned()),
                text_value(document_id.to_owned()),
            ],
            row_to_dirty_head,
        )
    }

    pub(super) fn clear_pending_row_unlocked(
        &self,
        table: &str,
        document_id: &str,
    ) -> Result<(), StorageError> {
        self.driver.execute(
            sql::revisions::delete_dirty_head(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(table.to_owned()),
                text_value(document_id.to_owned()),
            ],
        )?;
        Ok(())
    }

    pub(super) fn write_dirty_heads_for_batch_unlocked(
        &self,
        commit_seq: i64,
        batch: &WriteBatch,
    ) -> Result<(), StorageError> {
        let logical_clock = lock(&self.clock).now(wall_ms()?);
        let now_ms = logical_clock as i64;
        for doc_write in &batch.doc_writes {
            self.write_dirty_head_unlocked(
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
            self.write_dirty_head_unlocked(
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

    pub(super) fn write_dirty_head_unlocked(
        &self,
        row: &RowKey,
        op: RowChangeOp,
        commit_seq: i64,
        now_ms: i64,
        logical_clock: f64,
        fresh: bool,
    ) -> Result<(), StorageError> {
        // The single funnel for both dirty-head statements, and the only writer of
        // `updated_commit_seq` — the term `max_commit_seq` takes from this table. Origin replay
        // reaches it with a sequence the allocator never handed out, so the note belongs here
        // rather than being inferred from the allocator.
        self.commit_seq_note_unlocked(commit_seq);
        if fresh {
            let result = self.driver.execute(
                sql::revisions::write_dirty_head_fresh(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(row.table.clone()),
                    text_value(row.document_id.clone()),
                    text_value(op.as_str().to_owned()),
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
                text_value(self.identity_key.clone()),
                text_value(row.table.clone()),
                text_value(row.document_id.clone()),
                text_value(op.as_str().to_owned()),
                Value::from_i64(commit_seq),
                Value::from_i64(commit_seq),
                Value::from_i64(now_ms),
                Value::from_i64(now_ms),
                Value::from_f64(logical_clock),
                text_value(self.identity_key.clone()),
                text_value(row.table.clone()),
                text_value(row.document_id.clone()),
            ],
        )
    }

    pub fn dirty_heads_debug_read(&self) -> Result<Vec<DirtyHeadDebug>, StorageError> {
        let _guard = lock(&self.operation_lock);
        let mut heads = Vec::new();
        self.driver.run_rows(
            sql::revisions::read_dirty_heads(),
            vec![text_value(self.identity_key.clone())],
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

    pub(super) fn materialize_dirty_heads_unlocked(&self) -> Result<(), StorageError> {
        if !self.dirty_heads_has_unlocked()? {
            return Ok(());
        }
        self.transaction_begin_unlocked()?;
        let materialized = self.materialize_dirty_heads_in_tx_unlocked();
        match materialized {
            Ok(()) => match self.transaction_commit_unlocked() {
                Ok(()) => Ok(()),
                Err(e) => {
                    let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                    Err(combine_rollback(e, rolled))
                }
            },
            Err(e) => {
                let rolled = self.driver.execute(sql::bootstrap::ROLLBACK, Vec::new());
                Err(combine_rollback(e, rolled))
            }
        }
    }

    pub(super) fn materialize_dirty_heads_in_tx_unlocked(&self) -> Result<(), StorageError> {
        let mut heads = Vec::new();
        self.driver.run_rows(
            sql::revisions::read_dirty_heads(),
            vec![text_value(self.identity_key.clone())],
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
            self.materialize_dirty_head_commit_unlocked(&heads[start..end])?;
            start = end;
        }
        Ok(())
    }

    pub(super) fn dirty_heads_has_unlocked(&self) -> Result<bool, StorageError> {
        let mut found = false;
        self.driver.run_rows_until(
            sql::revisions::dirty_heads_has(),
            vec![text_value(self.identity_key.clone())],
            |_| {
                found = true;
                Ok(ControlFlow::Break(()))
            },
        )?;
        Ok(found)
    }

    pub(super) fn materialize_dirty_head_commit_unlocked(
        &self,
        heads: &[DirtyHead],
    ) -> Result<(), StorageError> {
        for head in heads {
            self.materialize_dirty_head_state_unlocked(head)?;
        }
        Ok(())
    }

    pub(super) fn materialize_dirty_head_state_unlocked(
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
                let Some(row) = self.materialized_doc_row_unlocked(&head.row)? else {
                    return Ok(());
                };
                Some(durable_doc_data(&table_def, &row, &[])?)
            }
            RowChangeOp::Delete => None,
        };
        let existing = self.read_rev_unlocked(&key)?;
        if let Some(existing) = existing.as_ref() {
            let current = crate::crdt::rev_doc_read(existing, &head.row.document_id)?;
            if current == projection {
                return Ok(());
            }
        }
        let state = crate::crdt::projection_to_state(
            &head.row,
            Some(table_def.as_ref()),
            projection.as_deref(),
            head.updated_time,
        )?;
        self.rev_checkpoint_write_unlocked(&state, head.updated_time)?;
        Ok(())
    }

    pub(super) fn materialized_doc_row_unlocked(
        &self,
        row: &RowKey,
    ) -> Result<Option<String>, StorageError> {
        self.doc_read_unlocked(&row.table, &row.document_id)
    }

    /// Build an application row at the read boundary from ordinary row fields and causal bytes.
    pub(super) fn materialize_crdt_row_unlocked(
        &self,
        table: &TableDef,
        id: &str,
        stored: &str,
    ) -> Result<String, StorageError> {
        if table.crdt_fields.is_empty() {
            return Ok(stored.to_owned());
        }
        let row = parse_json_row(stored)?;
        if !row.is_object() {
            return Err(StorageError::Decode {
                expected: "stored document JSON object",
                index: 0,
                got: stored.chars().take(16).collect(),
            });
        }
        let mut row = crate::types::CrdtProjectedValue::from_json(row);
        for field in &table.crdt_fields {
            let Some(value) =
                self.crdt_repository_value_unlocked(&table.name, id, &field.field, field.kind)?
            else {
                // A required field with no causal state reads as its kind's empty value. A value
                // already at the path is the retained plain seed the rule leaves
                // behind, and overwriting it would lose the value the first local edit seeds from.
                let object = row.as_json().as_object().expect("row was checked");
                if !field.optional && map_json_path(object, &field.field).is_none() {
                    let empty = crate::crdt::crdt_doc_value(&CrdtField::default(), field.kind)?;
                    let object = row.as_json_mut().as_object_mut().expect("row was checked");
                    set_json_path(object, &field.field, empty);
                }
                continue;
            };
            let object = row.as_json_mut().as_object_mut().expect("row was checked");
            set_json_path(object, &field.field, value);
        }
        Ok(row.into_json())
    }
}
