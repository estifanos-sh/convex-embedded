use std::cell::Cell;
use std::sync::MutexGuard;

use super::Guarded;
use super::{Driver, EmbeddedStore};

/// The store's operation lock, held. Everything that reads or writes the driver is a method on
/// this guard, so a caller without the lock cannot reach it. The guard exposes only what the
/// store internals need; the store's own lock-taking entry points stay out of reach so a
/// transaction cannot re-enter them and deadlock.
pub(crate) struct Txn<'a> {
    store: &'a EmbeddedStore,
    pub(super) driver: &'a Driver,
    pub(super) identity_key: &'a Guarded<std::sync::Arc<str>>,
    _guard: MutexGuard<'a, ()>,
    pub(super) depth: Cell<u32>,
}

impl<'a> Txn<'a> {
    pub(super) const fn store(&self) -> &'a EmbeddedStore {
        self.store
    }
}

/// A store job ends when its guard does, and with it every hydrated field it held that nothing
/// else keeps resident. A device mutation's run is one event across its jobs (its base reads,
/// preview, reservation and commit), held by the store's gate: while any run holds the gate, its
/// fields stay, and the last run out ends their hold ([`super::views::gate::Gate::delete`]).
impl Drop for Txn<'_> {
    fn drop(&mut self) {
        if !std::thread::panicking() && !self.store.gate.lock().held() {
            self.resident_settle();
        }
    }
}

impl EmbeddedStore {
    pub(super) fn lock(&self) -> Txn<'_> {
        Txn {
            store: self,
            driver: &self.driver,
            identity_key: &self.identity_key,
            _guard: self.operation_lock.lock(),
            depth: Cell::new(0),
        }
    }

    pub(crate) fn read<T>(&self, read: impl FnOnce(&Txn<'_>) -> T) -> T {
        read(&self.lock())
    }
}
