use super::{CommitOptions, EmbeddedStore, MutationCall, MutationRecord, StorageError, Txn};

impl EmbeddedStore {
    pub(super) fn remember_absent_mutation(&self, call: &MutationCall) -> Result<(), StorageError> {
        let mut absent = self.absent_mutations.lock();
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
        self.absent_mutations.lock().remove(mutation_id);
    }

    pub(super) fn take_absent_mutation_call(
        &self,
        mutation_id: &str,
        options: &CommitOptions,
    ) -> Option<(String, value::Value)> {
        let mut absent = self.absent_mutations.lock();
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
    ) -> Option<(String, value::Value)> {
        let mut absent = self.absent_mutations.lock();
        let call = absent.remove(mutation_id)?;
        Some((call.name, call.args))
    }
}

impl Txn<'_> {
    pub(super) fn mutation_record(
        &self,
        mutation_id: &str,
    ) -> Result<Option<MutationRecord>, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.mutation_read(&identity, mutation_id))
    }

    pub(super) fn mutation_call(
        &self,
        mutation_id: &str,
    ) -> Result<Option<MutationCall>, StorageError> {
        let identity = self.identity_key.read();
        Ok(self
            .driver
            .keys(&mut |keys| keys.mutation_call_read(&identity, mutation_id))?
            .map(|(name, args)| MutationCall {
                mutation_id: mutation_id.to_owned(),
                name,
                args,
            }))
    }

    pub(super) fn ensure_mutation_call_matches(
        &self,
        call: &MutationCall,
    ) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        let existing = self
            .driver
            .keys(&mut |keys| keys.mutation_call_read(&identity, &call.mutation_id))?;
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
