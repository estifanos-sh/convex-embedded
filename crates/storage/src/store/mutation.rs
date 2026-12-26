pub(crate) mod view;

use super::{MutationRecord, StorageError, Txn};

impl Txn<'_> {
    pub(super) fn mutation_record(
        &self,
        owner: &str,
        mutation_id: &str,
    ) -> Result<Option<MutationRecord>, StorageError> {
        let selector = &self.store().selector_key;
        self.driver
            .keys(&mut |keys| keys.mutation_read(selector, owner, mutation_id))
    }

    pub(super) fn receipts_drain(&self) -> Result<(), StorageError> {
        let acks = self.store().acks.lock();
        if acks.is_empty() {
            return Ok(());
        }
        let selector = &self.store().selector_key;
        self.driver.keys(&mut |keys| {
            for (owner, mutation_id) in &*acks {
                keys.mutation_delete(selector, owner, mutation_id)?;
            }
            Ok(())
        })
    }
}
