use super::Scope;
use crate::sql;
use crate::store::{text_value, FxHashSet, ResultEntry, StorageError};

#[derive(Clone, Copy)]
pub struct Results<'a> {
    pub(super) scope: Scope<'a>,
}

impl Results<'_> {
    pub fn read(&self, key: &str) -> Result<Option<ResultEntry>, StorageError> {
        self.scope.run(|txn| txn.result_read(key))
    }

    pub fn write(&self, entry: &ResultEntry) -> Result<bool, StorageError> {
        self.scope.run(|txn| txn.atomic(|| txn.result_write(entry)))
    }

    pub fn delete(&self, key: &str) -> Result<(), StorageError> {
        self.scope.run(|txn| txn.atomic(|| txn.result_delete(key)))
    }

    pub fn delete_stale(
        &self,
        keep: &FxHashSet<String>,
        schema_hash: &str,
        module_hash: &str,
    ) -> Result<usize, StorageError> {
        self.scope.run(|txn| {
            let mut stale = Vec::new();
            txn.driver.run_rows(
                sql::projections::RESULT_STALE_READ,
                vec![text_value(txn.identity_key)],
                |row| {
                    let key = row.text(0)?;
                    let entry_schema = row.text(1)?;
                    let entry_module = row.text(2)?;
                    if !keep.contains(&key)
                        || entry_schema != schema_hash
                        || entry_module != module_hash
                    {
                        stale.push(key);
                    }
                    Ok(())
                },
            )?;
            txn.atomic(|| {
                for key in &stale {
                    txn.result_delete(key)?;
                }
                Ok(())
            })?;
            Ok(stale.len())
        })
    }

    #[cfg(any(test, feature = "testkit"))]
    #[doc(hidden)]
    pub fn write_in_page(&self, entry: &ResultEntry) -> Result<bool, StorageError> {
        self.scope.run(|txn| txn.atomic(|| txn.result_write(entry)))
    }
}
