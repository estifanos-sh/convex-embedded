use super::{EmbeddedStore, IdMapping, StorageError, Txn};

impl EmbeddedStore {
    pub(super) fn validate_id_mapping_table(&self, table: &str) -> Result<(), StorageError> {
        if matches!(table, "_storage" | "_scheduled_functions") {
            return Ok(());
        }
        self.replicated_def(table).map(|_| ())
    }
}

impl Txn<'_> {
    pub(super) fn id_write(&self, mapping: &IdMapping) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.id_mapping_write(&identity, mapping))
    }

    pub(super) fn id_read(
        &self,
        table: &str,
        local_id: &str,
    ) -> Result<Option<IdMapping>, StorageError> {
        let identity = self.identity_key.read();
        self.driver
            .keys(&mut |keys| keys.id_mapping_read(&identity, table, local_id))
    }
}
