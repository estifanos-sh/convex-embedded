use super::{MutationRecord, StorageError, Txn};

impl Txn<'_> {
    pub(super) fn mutation_record(
        &self,
        owner: &str,
        mutation_id: &str,
    ) -> Result<Option<MutationRecord>, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.mutation_read(&identity, owner, mutation_id))
    }

    pub(super) fn receipts_drain(&self) -> Result<(), StorageError> {
        let acks = std::mem::take(&mut *self.store().acks.lock());
        if acks.is_empty() {
            return Ok(());
        }
        self.driver.keys(&mut |keys| {
            for (identity, owner, mutation_id) in &acks {
                keys.mutation_delete(identity, owner, mutation_id)?;
            }
            Ok(())
        })
    }
}
