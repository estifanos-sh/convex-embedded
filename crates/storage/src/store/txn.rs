use std::cell::Cell;
use std::sync::MutexGuard;

use super::core::MutableKey;
use super::{lock, EmbeddedStore, StorageError, TursoDriver};

/// The store's operation lock, held. Everything that reads or writes the driver is a method on
/// this guard, so a caller without the lock cannot reach it. The guard exposes only what the
/// store internals need; the store's own lock-taking entry points stay out of reach so a
/// transaction cannot re-enter them and deadlock.
pub struct Txn<'a> {
    store: &'a EmbeddedStore,
    pub(super) driver: &'a TursoDriver,
    pub(super) identity_key: &'a MutableKey,
    _guard: MutexGuard<'a, ()>,
    pub(super) depth: Cell<u32>,
}

impl<'a> Txn<'a> {
    pub(super) const fn store(&self) -> &'a EmbeddedStore {
        self.store
    }
}

impl EmbeddedStore {
    pub(super) fn lock(&self) -> Txn<'_> {
        Txn {
            store: self,
            driver: &self.driver,
            identity_key: &self.identity_key,
            _guard: lock(&self.operation_lock),
            depth: Cell::new(0),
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
