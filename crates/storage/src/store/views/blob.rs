use super::Scope;
use crate::store::{blob_at, sql, text_value, StorageError, Value};

#[derive(Clone, Copy)]
pub struct Blob<'a> {
    pub(super) scope: Scope<'a>,
}

impl Blob<'_> {
    pub fn read(&self, key: &str) -> Result<Option<Vec<u8>>, StorageError> {
        self.scope.run(|txn| {
            txn.driver.run_row(
                sql::ledger::read_blob(),
                vec![text_value(&txn.identity_key), text_value(key)],
                |row| blob_at(row, 0),
            )
        })
    }

    pub fn write(&self, key: &str, bytes: Vec<u8>) -> Result<(), StorageError> {
        self.scope.run(|txn| {
            txn.driver.execute(
                sql::ledger::write_blob(),
                vec![
                    text_value(&txn.identity_key),
                    text_value(key),
                    Value::Blob(bytes),
                ],
            )
        })
    }

    pub fn delete(&self, key: &str) -> Result<(), StorageError> {
        self.scope.run(|txn| {
            txn.driver.execute(
                sql::ledger::delete_blob(),
                vec![text_value(&txn.identity_key), text_value(key)],
            )
        })
    }
}
