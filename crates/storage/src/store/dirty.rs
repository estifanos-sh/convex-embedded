use super::{
    durable_doc_data, millis, wall_ms, DirtyHead, MergeField, RevKey, RowChangeOp, RowKey,
    StorageError, TableDef, Txn, WriteBatch,
};
use crate::keyspace::revisions::Base;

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
        let identity = self.identity_key.read();
        let row = RowKey {
            table: table.to_owned(),
            document_id: document_id.to_owned(),
        };
        Ok(self
            .driver
            .keys(&mut |keys| keys.dirty_read(&identity, &row))?
            .map(DirtyHead::new))
    }

    pub(super) fn clear_pending_row(
        &self,
        table: &str,
        document_id: &str,
    ) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        let row = RowKey {
            table: table.to_owned(),
            document_id: document_id.to_owned(),
        };
        self.driver
            .keys(&mut |keys| keys.dirty_delete(&identity, &row))
    }

    #[inline(never)]
    pub(super) fn write_dirty_heads_for_batch(
        &self,
        commit_seq: i64,
        batch: &WriteBatch,
        rows: &super::batch::BatchRows<'_>,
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
                rows.fresh(&doc_write.table, &doc_write.id),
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
        let identity = self.identity_key.read();
        let mut base = if fresh {
            None
        } else {
            let head = self.remote_doc_read(&row.table, &row.document_id)?;
            Some(Base {
                server_document_id: head.as_ref().map(|head| head.server_document_id.clone()),
                projection_hash: head.as_ref().and_then(|head| head.server_base.clone()),
                root_id: head.as_ref().and_then(|head| head.current_root_id.clone()),
                node_id: head.and_then(|head| head.current_node_id),
            })
        };
        self.driver.keys(&mut |keys| {
            keys.dirty_write(
                &identity,
                row,
                op,
                commit_seq,
                now_ms,
                logical_clock,
                base.take(),
            )
        })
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
                Some(durable_doc_data(&table_def, row, &[]))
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
            projection.as_ref(),
            head.updated_time,
        )?;
        self.rev_checkpoint_write(&state, head.updated_time)?;
        Ok(())
    }

    pub(super) fn materialized_doc_row(
        &self,
        row: &RowKey,
    ) -> Result<Option<value::Value>, StorageError> {
        self.doc_read(&row.table, &row.document_id)
    }

    /// The document's `fields` with the merge `fields` it declares rendered into them.
    pub(super) fn materialize_merge_row_fields(
        &self,
        table: &TableDef,
        fields: &[crate::types::MergeFieldDef],
        id: &str,
        data: &mut crate::data::Fields,
        reader: Reader,
    ) -> Result<(), StorageError> {
        if fields.is_empty() {
            return Ok(());
        }
        let ids = [id.to_owned()];
        let manifests = self.merge_manifests_page_read(&table.name, &ids, fields)?;
        self.materialize_merge_row_with_manifests(table, fields, id, data, &manifests, reader)
    }

    /// Each document of a page with the merge `fields` its table declares rendered into it.
    pub(super) fn materialize_merge_rows_fields(
        &self,
        table: &TableDef,
        fields: &[crate::types::MergeFieldDef],
        docs: &mut [(String, crate::data::Fields)],
        reader: Reader,
    ) -> Result<(), StorageError> {
        if fields.is_empty() {
            return Ok(());
        }
        let ids: Vec<String> = docs.iter().map(|(id, _)| id.clone()).collect();
        let manifests = self.merge_manifests_page_read(&table.name, &ids, fields)?;
        for (id, data) in docs {
            self.materialize_merge_row_with_manifests(table, fields, id, data, &manifests, reader)?;
        }
        Ok(())
    }

    fn materialize_merge_row_with_manifests(
        &self,
        table: &TableDef,
        fields: &[crate::types::MergeFieldDef],
        id: &str,
        data: &mut crate::data::Fields,
        manifests: &super::MergeManifestIndex,
        reader: Reader,
    ) -> Result<(), StorageError> {
        let by_field = manifests.get(id);
        let mut set = Vec::with_capacity(fields.len());
        for field in fields {
            let manifest = by_field.and_then(|fields| fields.get(&field.field));
            if let (Reader::Caller, Some(manifest)) = (reader, manifest) {
                if !manifest.held {
                    return Err(StorageError::FieldPending(format!(
                        "{}.{} of {id}",
                        table.name, field.field
                    )));
                }
            }
            let value = manifest
                .map(|manifest| self.merge_rendered_read(manifest, field.kind))
                .transpose()?
                .map(|value| match reader {
                    Reader::Caller => crate::field::Bounds::checked(value),
                    Reader::Store => Ok(value),
                })
                .transpose()?;
            let Some(mut value) = value else {
                if !field.optional && crate::data::Data::path(data, &field.field).is_none() {
                    let empty = crate::field::merge_doc_value(
                        &MergeField::default(),
                        field.kind,
                        field.shape.as_ref(),
                    )?;
                    set.push((field.field.clone(), empty));
                }
                continue;
            };
            self.localize_ids(table, &field.field, &mut value)?;
            set.push((field.field.clone(), value));
        }
        crate::data::Data::set(data, set);
        Ok(())
    }

    /// Rewrites each `v.id` the table declares inside a collaborative value from the row's
    /// lineage id, as the group holds it, to this replica's id for the row (AGENTS.md, "Row
    /// lineage"). An id this replica minted, or one it adopted from a pull, is its own; a hosted
    /// id names the row this replica holds under it, or the id it would give the row on pull.
    pub(super) fn localize_ids(
        &self,
        table: &TableDef,
        field: &str,
        value: &mut value::Value,
    ) -> Result<(), StorageError> {
        let runtime = self.store().runtime(&table.name)?;
        let Some(walk) = runtime.walk.as_ref().and_then(|walk| walk.field(field)) else {
            return Ok(());
        };
        walk.rewrite(value, &mut |tables, id| {
            self.local_for(tables, id, super::id::Alias::Derive)
        })?;
        Ok(())
    }
}
