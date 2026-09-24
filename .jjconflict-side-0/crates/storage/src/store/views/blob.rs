use super::scoped;
use crate::sql;
use crate::store::{text_value, StorageError, Value};

scoped! { Blob }

impl Blob<'_> {
    pub fn read(&self, key: &str) -> Result<Option<Vec<u8>>, StorageError> {
        self.store.read(|txn| {
            txn.driver.run_row(
                sql::ledger::READ_BLOB,
                vec![text_value(txn.identity_key), text_value(key)],
                |row| Ok(row.blob(0)?.to_vec()),
            )
        })
    }

    pub fn write(&self, key: &str, bytes: Vec<u8>) -> Result<(), StorageError> {
        self.store.read(|txn| {
            txn.driver.execute(
                sql::ledger::WRITE_BLOB,
                vec![
                    text_value(txn.identity_key),
                    text_value(key),
                    Value::Blob(bytes),
                ],
            )
        })
    }

    pub fn delete(&self, key: &str) -> Result<(), StorageError> {
        self.store.read(|txn| {
            txn.driver.execute(
                sql::ledger::DELETE_BLOB,
                vec![text_value(txn.identity_key), text_value(key)],
            )
        })
    }
}
