use super::{
    CommitMutation, CommitOptions, CommitResult, MutationStatus, RowChange, StorageError, Txn,
};
use crate::keyspace::ledger::MutationRow;
use crate::types::RowKey;

impl Txn<'_> {
    #[inline(never)]
    pub(super) fn write_commit(
        &self,
        changed_tables: Vec<String>,
        rows: Vec<RowKey>,
        changes: Vec<RowChange>,
        options: &CommitOptions,
    ) -> Result<CommitResult, StorageError> {
        let commit_seq = self.reserve_commit_seq()?;
        if let CommitMutation::Terminal {
            owner,
            mutation_id,
            result,
        } = &options.mutation
        {
            let selector = &self.store().selector_key;
            self.driver.keys(&mut |keys| {
                keys.mutation_write(
                    selector,
                    owner,
                    mutation_id,
                    &MutationRow {
                        status: MutationStatus::Committed,
                        result: Some(result),
                        error: None,
                    },
                )
            })?;
        }
        self.receipts_drain()?;
        Ok(CommitResult {
            commit_seq,
            commit_ts: None,
            changed_tables,
            rows,
            changes,
            maintenance: 0,
        })
    }
}
