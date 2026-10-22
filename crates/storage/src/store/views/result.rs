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

    /// The deployment's digest of the part of the result at `key` the page at `position` holds,
    /// as its page answered it.
    pub fn hosted(&self, key: &str, position: &str) -> Result<Option<String>, StorageError> {
        self.store.read(|txn| txn.result_part_hosted(key, position))
    }

    pub fn delete(&self, key: &str) -> Result<(), StorageError> {
        self.store.read(|txn| txn.atomic(|| txn.result_delete(key)))
    }
}
