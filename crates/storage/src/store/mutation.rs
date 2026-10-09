use super::{CommitOptions, EmbeddedStore, MutationCall, MutationRecord, StorageError, Txn};

/// A call accepted in memory for a worker that may replay it, until it commits or fails.
pub(super) struct Accepted {
    call: MutationCall,
    owner: String,
}

impl EmbeddedStore {
    pub(super) fn remember_absent_mutation(
        &self,
        call: &MutationCall,
        owner: &str,
    ) -> Result<(), StorageError> {
        let mut absent = self.absent_mutations.lock();
        if let Some(existing) = absent.get(&call.mutation_id) {
            if existing.call.name != call.name || existing.call.args != call.args {
                return Err(StorageError::Unsatisfiable(format!(
                    "mutation id {} was reused with a different call",
                    call.mutation_id
                )));
            }
            return Ok(());
        }
        absent.insert(
            call.mutation_id.clone(),
            Accepted {
                call: call.clone(),
                owner: owner.to_owned(),
            },
        );
        Ok(())
    }

    /// Forgets an accepted call; answers the owner it was accepted for.
    pub(super) fn clear_absent_mutation(&self, mutation_id: &str) -> Option<String> {
        self.absent_mutations
            .lock()
            .remove(mutation_id)
            .map(|accepted| accepted.owner)
    }

    /// Takes the accepted call `options` commits, answering the owner its receipt is kept for.
    pub(super) fn take_absent_mutation_owner(
        &self,
        mutation_id: &str,
        options: &CommitOptions,
    ) -> Option<String> {
        let mut absent = self.absent_mutations.lock();
        let accepted = absent.get(mutation_id)?;
        let terminal_call = options.terminal_call()?;
        if accepted.call.name != terminal_call.name || accepted.call.args != terminal_call.args {
            return None;
        }
        absent.remove(mutation_id).map(|accepted| accepted.owner)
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
}
