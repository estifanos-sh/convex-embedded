use super::{
    durable_doc_data, map_json_path, millis, parse_json_row, set_json_path, sql, text_value,
    wall_ms, DirtyHead, MergeField, RevKey, RowChangeOp, RowKey, StorageError, TableDef, Txn,
    Value, WriteBatch,
};

/// Who a row is materialized for: a caller, who is answered the typed `limitExceeded` in place of
/// an inline merge field past a Convex document's bounds, or the store itself, which reads what
/// it holds so a pull or a commit never stalls on a projection the deployment's order produced.
#[derive(Clone, Copy)]
pub(super) enum Reader {
    Caller,
    Store,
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
            sql::revisions::READ_DIRTY_HEAD,
            vec![
                text_value(self.identity_key),
                text_value(table),
                text_value(document_id),
            ],
            DirtyHead::decode,
        )
    }

    pub(super) fn clear_pending_row(
        &self,
        table: &str,
        document_id: &str,
    ) -> Result<(), StorageError> {
        self.driver.execute(
            sql::revisions::DELETE_DIRTY_HEAD,
            vec![
                text_value(self.identity_key),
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
        let logical_clock = self.store().clock.lock().now(wall_ms()?);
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
                batch
                    .fresh_ids
                    .iter()
                    .any(|row| row.is(&doc_write.table, &doc_write.id)),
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
                sql::revisions::WRITE_DIRTY_HEAD_FRESH,
                vec![
                    text_value(self.identity_key),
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
            sql::revisions::WRITE_DIRTY_HEAD_FROM_PROJECTION,
            vec![
                text_value(self.identity_key),
                text_value(&row.table),
                text_value(&row.document_id),
                text_value(op.as_str()),
                Value::from_i64(commit_seq),
                Value::from_i64(commit_seq),
                Value::from_i64(now_ms),
                Value::from_i64(now_ms),
                Value::from_f64(logical_clock),
                text_value(self.identity_key),
                text_value(&row.table),
                text_value(&row.document_id),
            ],
        )
    }

    pub(super) fn materialize_dirty_heads_in_tx(&self) -> Result<(), StorageError> {
        let mut heads = Vec::new();
        self.driver.run_rows(
            sql::revisions::READ_DIRTY_HEADS,
            vec![text_value(self.identity_key)],
            |row| {
                heads.push(DirtyHead::decode(row)?);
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
        let table_def = self.store().def(&head.row.table)?;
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
        (id, stored): (&str, &str),
        reader: Reader,
    ) -> Result<String, StorageError> {
        if fields.is_empty() {
            return Ok(stored.to_owned());
        }
        let ids = [id.to_owned()];
        let manifests = self.merge_manifests_page_read(&table.name, &ids, fields)?;
        self.materialize_merge_row_with_manifests(
            &table.name,
            fields,
            (id, stored),
            &manifests,
            reader,
        )
    }

    pub(super) fn materialize_merge_rows_fields(
        &self,
        table: &TableDef,
        fields: &[crate::types::MergeFieldDef],
        docs: &[(String, String)],
        reader: Reader,
    ) -> Result<Vec<String>, StorageError> {
        if fields.is_empty() {
            return Ok(docs.iter().map(|(_, stored)| stored.clone()).collect());
        }
        let ids: Vec<String> = docs.iter().map(|(id, _)| id.clone()).collect();
        let manifests = self.merge_manifests_page_read(&table.name, &ids, fields)?;
        docs.iter()
            .map(|(id, stored)| {
                self.materialize_merge_row_with_manifests(
                    &table.name,
                    fields,
                    (id, stored),
                    &manifests,
                    reader,
                )
            })
            .collect()
    }

    fn materialize_merge_row_with_manifests(
        &self,
        table: &str,
        fields: &[crate::types::MergeFieldDef],
        (id, stored): (&str, &str),
        manifests: &super::MergeManifestIndex,
        reader: Reader,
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
            let manifest = by_field.and_then(|fields| fields.get(&field.field));
            if field.paged {
                if manifest.is_some() || !field.optional {
                    set_json_path(
                        &mut object,
                        &field.field,
                        serde_json::json!({
                            "field": field.field,
                            "kind": "docField",
                            "rowId": id,
                            "table": table,
                        }),
                    );
                }
                continue;
            }
            let value = manifest
                .map(|manifest| self.merge_repository_value_for_manifest(manifest, field.kind))
                .transpose()?
                .flatten()
                .map(|value| match reader {
                    Reader::Caller => crate::field::Bounds::checked(value),
                    Reader::Store => Ok(value),
                })
                .transpose()?;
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
