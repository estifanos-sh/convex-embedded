use std::cell::{Cell, RefCell};
use std::ops::Deref;
use std::sync::MutexGuard;

use crate::error::StorageError;
use crate::keyspace::Keys;

use super::Guarded;
use super::{Driver, EmbeddedStore};

/// The store's operation lock, held. Everything that reads or writes the driver is a method on
/// this guard, so a caller without the lock cannot reach it. The guard exposes only what the
/// store internals need; the store's own lock-taking entry points stay out of reach so a
/// transaction cannot re-enter them and deadlock.
pub(crate) struct Txn<'a> {
    store: &'a EmbeddedStore,
    pub(super) driver: Source<'a>,
    pub(super) identity_key: &'a Guarded<std::sync::Arc<str>>,
    /// The operation lock, which a snapshot read does not take.
    _guard: Option<MutexGuard<'a, ()>>,
    pub(super) depth: Cell<u32>,
}

/// Where a transaction's keyspace work runs: the driver's open transaction under the store's
/// lock, or one pinned engine version, which a read answers from whatever store job runs.
pub(crate) struct Source<'a> {
    driver: &'a Driver,
    snapshot: Option<RefCell<lsm::Transaction>>,
}

impl Source<'_> {
    /// Runs `work` on the store's keyspaces ([`Driver::keys`]), in the pinned version for a
    /// snapshot read, every call of one read in the same one.
    pub(crate) fn keys<T>(
        &self,
        work: &mut dyn FnMut(&mut Keys<'_>) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        match &self.snapshot {
            Some(snapshot) => self.driver.snapshot_keys(&mut snapshot.borrow_mut(), work),
            None => self.driver.keys(work),
        }
    }
}

impl Deref for Source<'_> {
    type Target = Driver;

    fn deref(&self) -> &Driver {
        self.driver
    }
}

impl<'a> Txn<'a> {
    pub(super) const fn store(&self) -> &'a EmbeddedStore {
        self.store
    }

    /// Whether it reads a pinned version, holding no lock and writing nothing.
    pub(super) const fn pinned(&self) -> bool {
        self.driver.snapshot.is_some()
    }
}

/// A store job ends when its guard does, and with it every hydrated field it held that nothing
/// else keeps resident. A device mutation's run is one event across its jobs (its base reads,
/// preview, reservation and commit), held by the store's gate: while any run holds the gate, its
/// fields stay, and the last run out ends their hold ([`super::views::gate::Gate::delete`]).
impl Drop for Txn<'_> {
    fn drop(&mut self) {
        if !std::thread::panicking() && !self.pinned() && !self.store.gate.lock().held() {
            self.resident_settle();
        }
    }
}

impl EmbeddedStore {
    pub(super) fn lock(&self) -> Txn<'_> {
        Txn {
            store: self,
            driver: Source {
                driver: &self.driver,
                snapshot: None,
            },
            identity_key: &self.identity_key,
            _guard: Some(self.operation_lock.lock()),
            depth: Cell::new(0),
        }
    }

    pub(crate) fn read<T>(&self, read: impl FnOnce(&Txn<'_>) -> T) -> T {
        read(&self.lock())
    }

    /// Runs `read` on the store's current version, pinned, without the store's lock: it never
    /// waits behind a store job, and answers the state the last commit left, never one a job
    /// has staged. `read` only reads keyspaces; a write it stages fails it.
    pub(crate) fn snapshot<T>(
        &self,
        read: impl FnOnce(&Txn<'_>) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let snapshot = self.driver.snapshot()?;
        read(&Txn {
            store: self,
            driver: Source {
                driver: &self.driver,
                snapshot: Some(RefCell::new(snapshot)),
            },
            identity_key: &self.identity_key,
            _guard: None,
            depth: Cell::new(0),
        })
    }
}
