use super::{
    DirtyHead, RevKey, RowChangeOp, RowKey, StorageError, TableDef, Txn, WriteBatch,
    durable_doc_data,
};
use crate::keyspace::revisions::Base;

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
        Ok(self
            .driver
            .keys(&mut |keys| keys.dirty_read(&identity, table, document_id))?
            .map(DirtyHead::new))
    }

    /// The commit sequence that last changed `table`'s row `document_id`, when it is pending.
    pub(super) fn dirty_updated(
        &self,
        table: &str,
        document_id: &str,
    ) -> Result<Option<i64>, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.dirty_updated(&identity, table, document_id))
    }

    pub(super) fn clear_pending_row(
        &self,
        table: &str,
        document_id: &str,
    ) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.dirty_delete(&identity, table, document_id))
    }

    #[inline(never)]
    pub(super) fn write_dirty_heads_for_batch(
        &self,
        commit_seq: i64,
        batch: &WriteBatch,
        rows: &super::batch::BatchRows<'_>,
    ) -> Result<(), StorageError> {
        let now_ms = self.store().clock.lock().reading.now_ms();
        for doc_write in &batch.doc_writes {
            self.write_dirty_head(
                &RowKey {
                    document_id: doc_write.id.clone(),
                    table: doc_write.table.clone(),
                },
                RowChangeOp::Write,
                commit_seq,
                now_ms,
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
        fresh: bool,
    ) -> Result<(), StorageError> {
        self.commit_seq_note(commit_seq);
        let identity = self.identity_key.read();
        if fresh {
            return self
                .driver
                .keys(&mut |keys| keys.dirty_minted(&identity, row, op, commit_seq, now_ms));
        }
        let head = self.remote_doc_read(&row.table, &row.document_id)?;
        let mut base = Some(Base {
            server_document_id: head.as_ref().map(|head| head.server_document_id.clone()),
            projection_hash: head.and_then(|head| head.server_base),
        });
        self.driver.keys(&mut |keys| {
            keys.dirty_write(&identity, row, op, commit_seq, now_ms, None, base.take())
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
        let projection = match head.op {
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
