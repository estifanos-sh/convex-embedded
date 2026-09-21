use super::Scope;
use crate::sql;
use crate::store::{text_value, DeleteResult, StorageError, Value};

#[derive(Clone, Copy)]
pub struct Ledger<'a> {
    pub(super) scope: Scope<'a>,
}

impl Ledger<'_> {
    pub fn delete(&self, up_to_seq: i64) -> Result<DeleteResult, StorageError> {
        self.scope.run(|txn| {
            let max_seq = txn.max_commit_seq()?;
            let bound = up_to_seq.min(max_seq - 1);
            if bound < 1 {
                return Ok(DeleteResult::default());
            }
            txn.driver.execute(
                sql::ledger::DELETE_COMMITS,
                vec![text_value(txn.identity_key), Value::from_i64(bound)],
            )?;
            let commits_deleted = txn.driver.changes();
            txn.driver.execute(
                sql::ledger::DELETE_MUTATIONS,
                vec![text_value(txn.identity_key), Value::from_i64(bound)],
            )?;
            let mutations_deleted = txn.driver.changes();
            Ok(DeleteResult {
                commits_deleted,
                mutations_deleted,
            })
        })
    }
}
