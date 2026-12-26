use crate::store::receivers::scoped;
use crate::store::{ResultSince, StorageError};
use crate::types::PageStand;

scoped! { Results }

impl Results<'_> {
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
        rows: &[(&str, &str)],
        live: Option<&dyn Fn(&str) -> bool>,
    ) -> Result<bool, StorageError> {
        self.store.read(|txn| txn.result_withheld(rows, live))
    }

    /// docs/spec/mutations/online.yaml, Woken
    pub fn unconfirmed(
        &self,
        read: &[(&str, &str)],
        stand: &dyn Fn(&str) -> PageStand,
    ) -> Result<Option<Vec<String>>, StorageError> {
        self.store.read(|txn| txn.result_unconfirmed(read, stand))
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

    pub fn delete(&self, key: &str) -> Result<Vec<String>, StorageError> {
        self.store.read(|txn| txn.atomic(|| txn.result_delete(key)))
    }
}
