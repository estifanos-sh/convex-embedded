use std::cell::{Cell, RefCell};
use std::ops::Deref;
use std::sync::MutexGuard;

use crate::error::StorageError;
use crate::keyspace::Keys;

use super::Guarded;
use super::{Driver, EmbeddedStore};
use crate::driver::Savepoint;

/// The store's operation lock, held. Everything that reads or writes the driver is a method on
/// this guard, so a caller without the lock cannot reach it. The guard exposes only what the
/// store internals need; the store's own lock-taking entry points stay out of reach so a
/// transaction cannot re-enter them and deadlock.
pub(crate) struct Txn<'a> {
    store: &'a EmbeddedStore,
    pub(super) driver: Source<'a>,
    pub(super) identity_key: &'a Guarded<std::sync::Arc<str>>,
    /// docs/spec/storage/ids.md, Unnamed
    unnamed: RefCell<Vec<String>>,
}

/// Where a transaction's keyspace work runs: the driver's open transaction under the store's
/// lock, or one pinned engine version, which a read answers from whatever store job runs.
pub(crate) struct Source<'a> {
    driver: &'a Driver,
    mode: Mode<'a>,
}

/// docs/spec/storage/durability.md, Savepoint
enum Mode<'a> {
    Locked {
        _guard: MutexGuard<'a, super::core::Found>,
        scope: Cell<Scope>,
    },
    Pinned(&'a RefCell<(lsm::Transaction, Option<u64>)>),
}

/// docs/spec/storage/durability.md, Savepoint
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Scope {
    Outside,
    Within,
}

impl Source<'_> {
    /// Runs `work` on the store's keyspaces ([`Driver::keys`]), in the pinned version for a
    /// snapshot read, every call of one read in the same one.
    pub(crate) fn keys<T>(
        &self,
        work: &mut dyn FnMut(&mut Keys<'_>) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        match &self.mode {
            Mode::Pinned(snapshot) => {
                let (snapshot, stamp) = &mut *snapshot.borrow_mut();
                self.driver.snapshot_keys((snapshot, *stamp), work)
            }
            Mode::Locked { .. } => self.driver.keys(work),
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

    /// docs/spec/storage/durability.md, Savepoint
    pub(super) fn scope(&self) -> Option<Scope> {
        match &self.driver.mode {
            Mode::Locked { scope, .. } => Some(scope.get()),
            Mode::Pinned(_) => None,
        }
    }

    pub(super) fn enter(&self, entered: Scope) {
        if let Mode::Locked { scope, .. } = &self.driver.mode {
            scope.set(entered);
        }
    }

    pub(super) fn unname(&self, id: &str) {
        self.unnamed.borrow_mut().push(id.to_owned());
    }

    pub(super) fn unnamed(&self) -> Vec<String> {
        self.unnamed.take()
    }

    /// Runs `write` under a savepoint of the open transaction (docs/spec/storage/durability.md,
    /// Savepoint): a write answering `None`, or refused, is taken back alone, and what the
    /// transaction staged before it stands.
    pub(super) fn unit<T>(
        &self,
        write: impl FnOnce() -> Result<Option<T>, StorageError>,
    ) -> Result<Option<T>, StorageError> {
        let savepoint = self.unit_begin()?;
        let written = write();
        let kept = match &written {
            Ok(written) => written.is_some(),
            Err(error) if error.refuses() => false,
            Err(_) => return written,
        };
        self.unit_end(&savepoint, kept)?;
        written
    }

    fn unit_begin(&self) -> Result<Unit, StorageError> {
        if self.scope() != Some(Scope::Within) {
            return Err(outside());
        }
        Ok((
            self.driver.savepoint()?,
            self.unnamed.borrow().len(),
            self.store().held.lock().mark(),
            self.store().rooms.lock().mark(),
        ))
    }

    fn unit_end(
        &self,
        (savepoint, unnamed, held, rooms): &Unit,
        kept: bool,
    ) -> Result<(), StorageError> {
        if kept {
            return self.driver.release(savepoint);
        }
        self.driver.rollback_to(savepoint)?;
        self.unnamed.borrow_mut().truncate(*unnamed);
        self.fields_forget();
        if let Some(held) = held {
            self.store().held.lock().undo(Some(*held));
        }
        self.store().rooms.lock().undo(*rooms);
        Ok(())
    }
}

/// A unit's savepoint, how many ids the transaction unnamed before it, where the held fields'
/// journal stood (docs/spec/storage/durability.md, Cached), and how many room orders the
/// transaction had lent.
type Unit = (Savepoint, usize, Option<super::held::Mark>, usize);

#[cold]
#[optimize(size)]
#[inline(never)]
fn outside() -> StorageError {
    StorageError::Invariant("a savepoint ran outside a transaction".to_owned())
}

impl EmbeddedStore {
    pub(super) fn lock(&self) -> Txn<'_> {
        Txn {
            store: self,
            driver: Source {
                driver: &self.driver,
                mode: Mode::Locked {
                    _guard: self.operation_lock.lock(),
                    scope: Cell::new(Scope::Outside),
                },
            },
            identity_key: &self.identity_key,
            unnamed: RefCell::new(Vec::new()),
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
        let snapshot = RefCell::new(self.driver.pinned()?);
        read(&Txn {
            store: self,
            driver: Source {
                driver: &self.driver,
                mode: Mode::Pinned(&snapshot),
            },
            identity_key: &self.identity_key,
            unnamed: RefCell::new(Vec::new()),
        })
    }
}
