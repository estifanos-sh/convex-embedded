use super::{blob_at, lock, sql, text_value, EmbeddedStore, StorageError, Value};

impl EmbeddedStore {
    pub fn blob_read(&self, key: &str) -> Result<Option<Vec<u8>>, StorageError> {
        let _guard = lock(&self.operation_lock);
        self.driver.run_row(
            sql::ledger::read_blob(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(key.to_owned()),
            ],
            |row| blob_at(row, 0),
        )
    }

    pub fn blob_write(&self, key: &str, bytes: Vec<u8>) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.driver.execute(
            sql::ledger::write_blob(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(key.to_owned()),
                Value::Blob(bytes),
            ],
        )
    }

    pub fn blob_delete(&self, key: &str) -> Result<(), StorageError> {
        let _guard = lock(&self.operation_lock);
        self.driver.execute(
            sql::ledger::delete_blob(),
            vec![
                text_value(self.identity_key.clone()),
                text_value(key.to_owned()),
            ],
        )
    }
}
