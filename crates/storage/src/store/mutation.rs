use super::{
    lock, row_to_mutation_record, sql, text_at, text_value, CommitOptions, EmbeddedStore,
    MutationCall, MutationRecord, MutationStatus, OriginKind, StorageError, Value,
};

impl EmbeddedStore {
    pub fn mutation_write(&self, call: &MutationCall) -> Result<MutationRecord, StorageError> {
        let _guard = lock(&self.operation_lock);
        if let Some(record) = self.mutation_record_unlocked(&call.mutation_id)? {
            self.clear_absent_mutation(&call.mutation_id);
            self.ensure_mutation_call_matches_unlocked(call)?;
            return Ok(record);
        }
        self.clear_absent_mutation(&call.mutation_id);
        self.transaction_unlocked(|| {
            self.driver.execute(
                sql::ledger::write_mutation(),
                vec![
                    text_value(self.identity_key.clone()),
                    text_value(call.mutation_id.clone()),
                    text_value(call.name.clone()),
                    text_value(call.args.clone()),
                    text_value(MutationStatus::Accepted.as_str().to_owned()),
                ],
            )?;
            self.origin_mutation_write_unlocked(call, MutationStatus::Accepted, None, None, None)?;
            Ok(MutationRecord {
                commit_seq: None,
                error: None,
                mutation_id: call.mutation_id.clone(),
                result: None,
                status: MutationStatus::Accepted,
            })
        })
    }

    pub fn mutation_cache_read(&self, call: &MutationCall) -> Result<MutationRecord, StorageError> {
        let _guard = lock(&self.operation_lock);
        if let Some(record) = self.mutation_record_unlocked(&call.mutation_id)? {
            self.clear_absent_mutation(&call.mutation_id);
            self.ensure_mutation_call_matches_unlocked(call)?;
            return Ok(record);
        }
        self.remember_absent_mutation(call)?;
        Ok(MutationRecord {
            commit_seq: None,
            error: None,
            mutation_id: call.mutation_id.clone(),
            result: None,
            status: MutationStatus::Accepted,
        })
    }

    pub fn mutation_cache_write(
        &self,
        call: &MutationCall,
    ) -> Result<MutationRecord, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.remember_absent_mutation(call)?;
        Ok(MutationRecord {
            commit_seq: None,
            error: None,
            mutation_id: call.mutation_id.clone(),
            result: None,
            status: MutationStatus::Accepted,
        })
    }

    pub fn mutation_fail(&self, mutation_id: &str, error: &str) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        if let Some((name, args)) = self.take_absent_mutation_call_for_fail(mutation_id) {
            return self.transaction_unlocked(|| {
                self.driver.execute(
                    sql::ledger::write_failed_mutation(),
                    vec![
                        text_value(self.identity_key.clone()),
                        text_value(mutation_id.to_owned()),
                        text_value(name),
                        text_value(args),
                        text_value(MutationStatus::Failed.as_str().to_owned()),
                        Value::Null,
                        text_value(error.to_owned()),
                        Value::Null,
                    ],
                )?;
                self.origin_delete_unlocked(OriginKind::Mutation, mutation_id.as_bytes())
            });
        }
        self.clear_absent_mutation(mutation_id);
        self.transaction_unlocked(|| {
            self.driver.execute(
                sql::ledger::fail_mutation(),
                vec![
                    text_value(MutationStatus::Failed.as_str().to_owned()),
                    text_value(error.to_owned()),
                    text_value(self.identity_key.clone()),
                    text_value(mutation_id.to_owned()),
                    text_value(MutationStatus::Committed.as_str().to_owned()),
                ],
            )?;
            self.origin_delete_unlocked(OriginKind::Mutation, mutation_id.as_bytes())
        })
    }

    pub(super) fn mutation_record_unlocked(
        &self,
        mutation_id: &str,
    ) -> Result<Option<MutationRecord>, StorageError> {
        self.driver.run_row(
            sql::ledger::read_mutation(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(mutation_id.to_owned()),
            ],
            row_to_mutation_record,
        )
    }

    pub(super) fn mutation_call_unlocked(
        &self,
        mutation_id: &str,
    ) -> Result<Option<MutationCall>, StorageError> {
        self.driver.run_row(
            sql::ledger::read_mutation_call(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(mutation_id.to_owned()),
            ],
            |row| {
                Ok(MutationCall {
                    mutation_id: mutation_id.to_owned(),
                    name: text_at(row, 0)?,
                    args: text_at(row, 1)?,
                })
            },
        )
    }

    pub(super) fn remember_absent_mutation(&self, call: &MutationCall) -> Result<(), StorageError> {
        let mut absent = lock(&self.absent_mutations);
        if let Some(existing) = absent.get(&call.mutation_id) {
            if existing.name != call.name || existing.args != call.args {
                return Err(StorageError::Unsatisfiable(format!(
                    "mutation id {} was reused with a different call",
                    call.mutation_id
                )));
            }
            return Ok(());
        }
        absent.insert(call.mutation_id.clone(), call.clone());
        Ok(())
    }

    pub(super) fn clear_absent_mutation(&self, mutation_id: &str) {
        lock(&self.absent_mutations).remove(mutation_id);
    }

    pub(super) fn take_absent_mutation_call(
        &self,
        mutation_id: &str,
        options: &CommitOptions,
    ) -> Option<(String, String)> {
        let mut absent = lock(&self.absent_mutations);
        let absent_call = absent.get(mutation_id)?;
        let terminal_call = options.terminal_call()?;
        if absent_call.name != terminal_call.name || absent_call.args != terminal_call.args {
            return None;
        }
        let call = absent.remove(mutation_id)?;
        Some((call.name, call.args))
    }

    pub(super) fn take_absent_mutation_call_for_fail(
        &self,
        mutation_id: &str,
    ) -> Option<(String, String)> {
        let mut absent = lock(&self.absent_mutations);
        let call = absent.remove(mutation_id)?;
        Some((call.name, call.args))
    }

    pub(super) fn ensure_mutation_call_matches_unlocked(
        &self,
        call: &MutationCall,
    ) -> Result<(), StorageError> {
        let existing = self.driver.run_row(
            sql::ledger::read_mutation_call(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(call.mutation_id.clone()),
            ],
            |row| Ok((text_at(row, 0)?, text_at(row, 1)?)),
        )?;
        let Some((existing_name, existing_args)) = existing else {
            return Err(StorageError::Decode {
                expected: "mutation call",
                index: 0,
                got: "missing row".to_owned(),
            });
        };
        if existing_name == call.name && existing_args == call.args {
            return Ok(());
        }
        Err(StorageError::Unsatisfiable(format!(
            "mutation id {} was reused with a different call",
            call.mutation_id
        )))
    }
}
