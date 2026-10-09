use super::{CommitOptions, CommitResult, MutationStatus, RowChange, StorageError, Txn};
use crate::keyspace::ledger::{MutationRow, Outcome, Seq};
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
        let mut commit_existing_mutation = false;
        let mut terminal_mutation_call = None;
        if let Some(mutation_id) = options.mutation_id() {
            if let Some(call) = self.store().take_absent_mutation_call(mutation_id, options) {
                terminal_mutation_call = Some(call);
            } else if options.mutation_is_fresh() {
                terminal_mutation_call = Some(options.terminal_call_required(mutation_id)?);
            } else {
                match self.mutation_record(mutation_id)? {
                    Some(record) if record.status == MutationStatus::Accepted => {
                        commit_existing_mutation = true;
                    }
                    Some(record) => {
                        return Err(StorageError::Unsatisfiable(format!(
                            "mutation id {mutation_id} cannot commit from {:?}",
                            record.status
                        )));
                    }
                    None => {
                        terminal_mutation_call = Some(options.terminal_call_required(mutation_id)?);
                    }
                }
            }
        }
        if let Some(mutation_id) = options.mutation_id() {
            if commit_existing_mutation {
                let identity = self.identity_key.read();
                let committed = self.driver.keys(&mut |keys| {
                    keys.mutation_settle(
                        &identity,
                        mutation_id,
                        &|status| status == MutationStatus::Accepted,
                        &Outcome {
                            status: MutationStatus::Committed,
                            result: options.mutation_result(),
                            error: None,
                            commit_seq: Seq::Write(Some(commit_seq)),
                        },
                    )
                })?;
                if !committed {
                    return Err(StorageError::Unsatisfiable(format!(
                        "mutation id {mutation_id} was not accepted when committed"
                    )));
                }
            } else {
                let (name, args) = terminal_mutation_call.take().ok_or_else(|| {
                    StorageError::Unsatisfiable(format!(
                        "mutation id {mutation_id} was committed before mutation_write"
                    ))
                })?;
                let identity = self.identity_key.read();
                self.driver.keys(&mut |keys| {
                    keys.mutation_insert(
                        &identity,
                        mutation_id,
                        &MutationRow {
                            call: Some((&name, &args)),
                            status: MutationStatus::Committed,
                            result: options.mutation_result(),
                            error: None,
                            commit_seq: Some(commit_seq),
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
            maintenance: 0,
        })
    }
}
