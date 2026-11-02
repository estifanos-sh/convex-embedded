use super::{
    durable_doc_data, millis, DirtyHead, RevKey, RowChangeOp, RowKey, StorageError, TableDef, Txn,
    WriteBatch,
};
use crate::keyspace::revisions::Base;

/// Who a row is rendered for: a caller naming the fields it reads, which waits on one the device
/// has not caught up on (`FieldPending`); a caller reading the row whole, which reads every field
/// the device holds and waits only on those; or the store itself, which reads what it holds.
#[derive(Clone, Copy)]
pub(super) enum Reader {
    Caller,
    Whole,
    Store,
    /// A row beside the one a handler read: a field it lacks refuses uncounted.
    Beside,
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
        let logical_clock = self.store().clock.lock().next();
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
                projection_hash: head.and_then(|head| head.server_base),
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
                Some(durable_doc_data(&table_def, row))
            }
            RowChangeOp::Delete => None,
        };
        let existing = self.read_rev(&key)?;
        if let Some(existing) = existing.as_ref() {
            let current = super::snapshot::rev_doc_read(existing, &head.row.document_id)?;
            if current == projection {
                return Ok(());
            }
        }
        let state = super::snapshot::projection_to_state(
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

    /// The collaborative `fields` of the row `id` as `reader` renders them, each with its name: a
    /// field `reader` does not wait on that the device has not caught up on is left out.
    pub(super) fn rendered(
        &self,
        table: &TableDef,
        fields: &[crate::types::MergeFieldDef],
        id: &str,
        reader: Reader,
    ) -> Result<Vec<(String, value::Value)>, StorageError> {
        self.rendered_shown(table, fields, id, reader, true)
    }

    /// docs/spec/fields/disclosure.yaml, Shown
    pub(super) fn run_rendered(
        &self,
        table: &TableDef,
        fields: &[crate::types::MergeFieldDef],
        id: &str,
        reader: Reader,
    ) -> Result<Vec<(String, value::Value)>, StorageError> {
        self.rendered_shown(table, fields, id, reader, false)
    }

    pub(super) fn rendered_shown(
        &self,
        table: &TableDef,
        fields: &[crate::types::MergeFieldDef],
        id: &str,
        reader: Reader,
        shown: bool,
    ) -> Result<Vec<(String, value::Value)>, StorageError> {
        let mut set = Vec::with_capacity(fields.len());
        for field in fields {
            let mut value = match self.fields_render(&table.name, id, &field.field, shown) {
                Ok(value) => value,
                Err(refusal @ StorageError::FieldPending(_)) => {
                    let held = self.fields_held(&table.name, id, &field.field)?;
                    // docs/spec/fields/disclosure.yaml, Absent
                    if field.optional
                        && !held
                        && !self.fields_started(&table.name, id, &field.field)?
                    {
                        continue;
                    }
                    if matches!(reader, Reader::Store) || (matches!(reader, Reader::Whole) && !held)
                    {
                        continue;
                    }
                    if matches!(reader, Reader::Beside) {
                        return Err(refusal);
                    }
                    return Err(self.met(refusal));
                }
                Err(error) => return Err(error),
            };
            self.localize_ids(table, &field.field, &mut value)?;
            set.push((field.field.clone(), value));
        }
        Ok(set)
    }

    /// Rewrites each `v.id` the table declares inside a collaborative value from the row's
    /// lineage id, as the group holds it, to this replica's id for the row
    /// (docs/spec/fields/lineage.yaml, Pair). An id another replica minted names the row filed under
    /// the hosted id it is the lineage of, and one this replica minted is its own; a hosted id
    /// names the row this replica inserted under the id it minted, else the row filed under it.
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
            if let Some(minted) = value::Minted::decode(id) {
                if !tables.iter().any(|table| table == minted.table) {
                    return Ok(None);
                }
                let hosted = self.lineage_read(minted.table, id)?;
                if hosted.is_none() {
                    self.unname(id);
                }
                return Ok(hosted);
            }
            self.local_for(tables, id, super::id::Alias::Derive)
        })?;
        Ok(())
    }
}
