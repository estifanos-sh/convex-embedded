use super::{CommitOptions, CommitResult, MutationStatus, RowChange, StorageError, Txn};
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
        // A call accepted for a worker that may replay it keeps the answer it commits until that
        // worker acknowledges it; any other commit answers its caller alone.
        if let Some(mutation_id) = options.mutation_id() {
            if let Some(owner) = self
                .store()
                .take_absent_mutation_owner(mutation_id, options)
            {
                let identity = self.identity_key.read();
                self.driver.keys(&mut |keys| {
                    keys.mutation_insert(
                        &identity,
                        mutation_id,
                        &MutationRow {
                            owner: &owner,
                            status: MutationStatus::Committed,
                            result: options.mutation_result(),
                            error: None,
                            data: None,
                        },
                    )
                })?;
            }
        }
        Ok(CommitResult {
            commit_seq,
            commit_ts: None,
            changed_tables,
            rows,
            changes,
            merge_ops: Vec::new(),
            assigned: Vec::new(),
            maintenance: 0,
        })
    }
}
