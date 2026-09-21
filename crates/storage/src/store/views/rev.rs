use super::Scope;
use crate::sql;
use crate::store::{text_value, RevKey, RevState, RowKey, StorageError};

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
                sql::revisions::READ_DOCUMENT_REVS,
                vec![
                    text_value(txn.identity_key),
                    text_value(&row.table),
                    text_value(&row.document_id),
                ],
                |data| {
                    out.push(RevState {
                        key: RevKey {
                            rev_id: data.text(0)?,
                            row: row.clone(),
                        },
                        snapshot: data.blob(1)?.to_vec(),
                        frontier: data.blob(2)?.to_vec(),
                        lifecycle: data.rev_lifecycle(3)?,
                        updated_time: data.int(10)?,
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
