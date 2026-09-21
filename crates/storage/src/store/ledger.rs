use super::{
    require_terminal_mutation_call, sql, text_value, CommitOptions, CommitResult, CommitSource,
    DeleteResult, EmbeddedStore, MutationStatus, RowChange, StorageError, Txn, Value,
};

impl EmbeddedStore {
    pub fn ledger_delete(&self, up_to_seq: i64) -> Result<DeleteResult, StorageError> {
        let txn = self.lock();
        let max_seq = txn.max_commit_seq()?;
        let bound = up_to_seq.min(max_seq - 1);
        if bound < 1 {
            return Ok(DeleteResult::default());
        }
        txn.driver.execute(
            sql::ledger::delete_commits(),
            vec![text_value(&txn.identity_key), Value::from_i64(bound)],
        )?;
        let commits_deleted = txn.driver.changes();
        txn.driver.execute(
            sql::ledger::delete_mutations(),
            vec![text_value(&txn.identity_key), Value::from_i64(bound)],
        )?;
        let mutations_deleted = txn.driver.changes();
        Ok(DeleteResult {
            commits_deleted,
            mutations_deleted,
        })
    }
}

impl Txn<'_> {
    pub(super) fn write_commit(
        &self,
        changed_tables: Vec<String>,
        changes: Vec<RowChange>,
        options: &CommitOptions,
    ) -> Result<CommitResult, StorageError> {
        let commit_seq = self.reserve_commit_seq()?;
        let mut commit_existing_mutation = false;
        let mut terminal_mutation_call = None;
        if let Some(mutation_id) = options.mutation_id() {
            if let Some(call) = self.take_absent_mutation_call(mutation_id, options) {
                terminal_mutation_call = Some(call);
            } else if options.mutation_is_fresh() {
                terminal_mutation_call =
                    Some(require_terminal_mutation_call(options, mutation_id)?);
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
                        terminal_mutation_call =
                            Some(require_terminal_mutation_call(options, mutation_id)?);
                    }
                }
            }
        }
        let write_commit_row = !options.is_local();
        if write_commit_row {
            self.driver.execute(
                sql::ledger::write_commit(),
                [
                    text_value(&self.identity_key),
                    Value::from_i64(commit_seq),
                    text_value(
                        match options.source {
                            CommitSource::Remote => "remote",
                            CommitSource::Device => "device",
                            CommitSource::Local => "local",
                        }
                        .to_owned(),
                    ),
                    options.mutation_id().map_or(Value::Null, text_value),
                    text_value(changed_tables.join("\n")),
                ],
            )?;
        }
        if let Some(mutation_id) = options.mutation_id() {
            if commit_existing_mutation {
                self.driver.execute(
                    sql::ledger::commit_mutation(),
                    [
                        text_value(MutationStatus::Committed.as_str().to_owned()),
                        options.mutation_result().map_or(Value::Null, text_value),
                        Value::from_i64(commit_seq),
                        text_value(&self.identity_key),
                        text_value(mutation_id),
                        text_value(MutationStatus::Accepted.as_str().to_owned()),
                    ],
                )?;
                if self.driver.changes() == 0 {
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
                self.driver.execute(
                    sql::ledger::write_committed_mutation_ok(),
                    [
                        text_value(&self.identity_key),
                        text_value(mutation_id),
                        text_value(name),
                        text_value(args),
                        text_value(MutationStatus::Committed.as_str().to_owned()),
                        options.mutation_result().map_or(Value::Null, text_value),
                        Value::from_i64(commit_seq),
                    ],
                )?;
            }
        }
        Ok(CommitResult {
            commit_seq,
            commit_ts: None,
            changed_tables,
            changes,
            merge_ops: Vec::new(),
            wal_checkpoint_due: false,
        })
    }

    pub(super) fn commit_has(&self, commit_seq: i64) -> Result<bool, StorageError> {
        let found = self.driver.run_row(
            sql::ledger::commit_has(),
            vec![text_value(&self.identity_key), Value::from_i64(commit_seq)],
            |_| Ok(()),
        )?;
        if found.is_some() {
            return Ok(true);
        }
        let dirty = self.driver.run_row(
            sql::ledger::dirty_head_commit_has(),
            vec![text_value(&self.identity_key), Value::from_i64(commit_seq)],
            |_| Ok(()),
        )?;
        if dirty.is_some() {
            return Ok(true);
        }
        let mutation = self.driver.run_row(
            sql::ledger::mutation_commit_has(),
            vec![text_value(&self.identity_key), Value::from_i64(commit_seq)],
            |_| Ok(()),
        )?;
        Ok(mutation.is_some())
    }
}
