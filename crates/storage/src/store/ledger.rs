use super::{CommitMutation, CommitOptions, CommitResult, MutationStatus, StorageError, Txn};
use crate::keyspace::ledger::MutationRow;
use crate::types::RowKey;

impl Txn<'_> {
    /// docs/spec/runtime/tabs.yaml, Receipt
    pub(super) fn receipt_write(
        &self,
        owner: &str,
        mutation_id: &str,
        result: &value::Value,
    ) -> Result<(), StorageError> {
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
        })
    }

    #[inline(never)]
    pub(super) fn write_commit(
        &self,
        rows: Vec<RowKey>,
        options: &CommitOptions,
    ) -> Result<CommitResult, StorageError> {
        let commit_seq = self.reserve_commit_seq()?;
        if let CommitMutation::Terminal {
            owner,
            mutation_id,
            result,
        } = &options.mutation
        {
            self.receipt_write(owner, mutation_id, result)?;
        }
        self.receipts_drain()?;
        Ok(CommitResult {
            commit_seq,
            commit_ts: None,
            rows,
            maintenance: 0,
        })
    }
}
