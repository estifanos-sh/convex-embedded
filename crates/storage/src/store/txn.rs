use std::ops::Deref;
use std::sync::MutexGuard;

use super::{lock, EmbeddedStore, StorageError};

/// The store's operation lock, held. Everything that reads or writes the driver is a method on
/// this guard, so a caller without the lock cannot reach it.
pub struct Txn<'a> {
    store: &'a EmbeddedStore,
    _guard: MutexGuard<'a, ()>,
}

impl Deref for Txn<'_> {
    type Target = EmbeddedStore;

    fn deref(&self) -> &EmbeddedStore {
        self.store
    }
}

impl EmbeddedStore {
    pub(super) fn lock(&self) -> Txn<'_> {
        Txn {
            store: self,
            _guard: lock(&self.operation_lock),
        }
    }

    pub fn read<T>(
        &self,
        read: impl FnOnce(&Txn<'_>) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        read(&self.lock())
    }

    pub fn transaction<T>(
        &self,
        write: impl FnOnce(&Txn<'_>) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let txn = self.lock();
        txn.atomic(|| write(&txn))
    }
}
