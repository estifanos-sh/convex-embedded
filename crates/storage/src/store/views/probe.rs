use super::scoped;
use crate::sql;
use crate::store::{text_value, DirtyHead, DirtyHeadDebug, StorageError};
scoped! {
    Probe,
}

impl Probe<'_> {
    pub fn dirty_heads(&self) -> Result<Vec<DirtyHeadDebug>, StorageError> {
        self.store.read(|txn| {
            let identity = txn.identity_key.read();
            let mut heads = Vec::new();
            for head in txn.driver.keys(|keys| keys.dirty_list(&identity))? {
                let head = DirtyHead::new(head);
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
            }
            Ok(heads)
        })
    }
}
