use super::{blob_at, sql, text_value, EmbeddedStore, StorageError, Value};

impl EmbeddedStore {
    pub fn blob_read(&self, key: &str) -> Result<Option<Vec<u8>>, StorageError> {
        let txn = self.lock();
        txn.driver.run_row(
            sql::ledger::read_blob(),
            vec![text_value(&txn.identity_key), text_value(key)],
            |row| blob_at(row, 0),
        )
    }

    pub fn blob_write(&self, key: &str, bytes: Vec<u8>) -> Result<(), StorageError> {
        let txn = self.lock();
        txn.driver.execute(
            sql::ledger::write_blob(),
            vec![
                text_value(&txn.identity_key),
                text_value(key),
                Value::Blob(bytes),
            ],
        )
    }

    pub fn blob_delete(&self, key: &str) -> Result<(), StorageError> {
        let txn = self.lock();
        txn.driver.execute(
            sql::ledger::delete_blob(),
            vec![text_value(&txn.identity_key), text_value(key)],
        )
    }
}
