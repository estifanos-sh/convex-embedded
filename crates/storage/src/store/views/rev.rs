use super::Scope;
use crate::store::{
    blob_at, int_at, rev_lifecycle_at, sql, text_at, text_value, RevKey, RevState, RowKey,
    StorageError,
};

#[derive(Clone, Copy)]
pub struct Rev<'a> {
    pub(super) scope: Scope<'a>,
}

impl Rev<'_> {
    pub fn write(&self, state: &RevState) -> Result<(), StorageError> {
        self.scope.run(|txn| {
            txn.atomic(|| {
                txn.rev_checkpoint_write(state, state.updated_time)?;
                txn.origin_revision_write(state)
            })
        })
    }

    pub fn read(&self, row: &RowKey) -> Result<Vec<RevState>, StorageError> {
        self.scope.run(|txn| {
            let mut out = Vec::new();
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
        })
    }
}
