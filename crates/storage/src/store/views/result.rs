use super::scoped;
use crate::store::{ResultEntry, ResultSince, StorageError};

scoped! { Results }

impl Results<'_> {
    pub fn read(&self, key: &str) -> Result<Option<ResultEntry>, StorageError> {
        self.store.read(|txn| txn.result_read(key))
    }

    /// The result at `key` as its digest, and its entry unless the digest is `known`: a caller
    /// holding the entry under `known` decodes nothing while the stored result is unchanged.
    pub fn since(
        &self,
        key: &str,
        known: Option<&[u8]>,
    ) -> Result<Option<ResultSince>, StorageError> {
        self.store.read(|txn| txn.result_since(key, known))
    }

    /// docs/spec/queries/watches.yaml, Upgraded
    pub fn withheld(
        &self,
        key: &str,
        live: Option<&dyn Fn(&str) -> bool>,
    ) -> Result<bool, StorageError> {
        self.store.read(|txn| txn.result_withheld(key, live))
    }

    pub fn latest(&self, prefix: &str, except: &str) -> Result<Option<String>, StorageError> {
        self.store.read(|txn| txn.result_latest(prefix, except))
    }

    /// docs/spec/queries/pagination.yaml, Complete
    pub fn confirm(
        &self,
        (epoch, through): ([u8; 16], i64),
        live: &[(String, String)],
        left: &[((String, String), i64)],
    ) -> Result<(), StorageError> {
        self.store
            .read(|txn| txn.atomic(|| txn.result_confirm((epoch, through), live, left)))
    }

    pub fn delete(&self, key: &str) -> Result<(), StorageError> {
        self.store.read(|txn| txn.atomic(|| txn.result_delete(key)))
    }
}
