use super::scoped;
use crate::sql;
use crate::store::{text_value, DirtyHead, DirtyHeadDebug, StorageError};
scoped! {
    Probe,
}

impl Probe<'_> {
    pub fn dirty_heads(&self) -> Result<Vec<DirtyHeadDebug>, StorageError> {
        self.store.read(|txn| {
            let mut heads = Vec::new();
            txn.driver.run_rows(
                sql::revisions::READ_DIRTY_HEADS,
                vec![text_value(txn.identity_key)],
                |row| {
                    let head = DirtyHead::decode(row)?;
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
        })
    }
}
