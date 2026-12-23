use std::cell::{Cell, RefCell};
use std::ops::Deref;
use std::sync::MutexGuard;

use crate::error::StorageError;
use crate::keyspace::Keys;

use super::Guarded;
use super::{Driver, EmbeddedStore};
use crate::driver::Savepoint;

/// docs/engineering/shape.yaml, Txn
pub(crate) struct Txn<'a> {
    store: &'a EmbeddedStore,
    pub(super) driver: Source<'a>,
    pub(super) identity_key: &'a Guarded<std::sync::Arc<str>>,
    /// docs/spec/storage/ids.md, Unnamed
    unnamed: RefCell<Vec<String>>,
    /// docs/spec/storage/ids.md, Unnamed
    pub(super) filed: RefCell<super::refs::Filed>,
    /// docs/spec/storage/layout.md, `OriginLog`
    spelled: Cell<Vec<u8>>,
}

/// docs/spec/storage/layout.md, `OriginLog`
pub(super) struct RowKey<'t> {
    lent: &'t Cell<Vec<u8>>,
    bytes: Vec<u8>,
}

impl Deref for RowKey<'_> {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        &self.bytes
    }
}

impl Drop for RowKey<'_> {
    fn drop(&mut self) {
        self.lent.set(std::mem::take(&mut self.bytes));
    }
}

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
    fn new(store: &'a EmbeddedStore, mode: Mode<'a>) -> Self {
        Self {
            store,
            driver: Source {
                driver: &store.driver,
                mode,
            },
            identity_key: &store.identity_key,
            unnamed: RefCell::default(),
            filed: RefCell::default(),
            spelled: Cell::default(),
        }
    }

    pub(super) const fn store(&self) -> &'a EmbeddedStore {
        self.store
    }

    /// docs/spec/storage/layout.md, `OriginLog`
    pub(super) fn row_key(&self, table: &str, local_id: &str) -> RowKey<'_> {
        RowKey {
            bytes: super::codec::origin_spelled(
                self.spelled.take(),
                &[table.as_bytes(), local_id.as_bytes()],
            ),
            lent: &self.spelled,
        }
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

    /// docs/spec/storage/durability.md, Savepoint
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
            self.filed.borrow_mut().open(),
            self.store().held.lock().mark(),
            self.store().rooms.lock().mark(),
            self.store().fields.lock().roomed.mark(),
            self.store().replica_id.read(),
        ))
    }

    fn unit_end(
        &self,
        (savepoint, unnamed, filed, held, rooms, waiting, replica_id): &Unit,
        kept: bool,
    ) -> Result<(), StorageError> {
        if kept {
            self.filed.borrow_mut().keep(*filed);
            return self.driver.release(savepoint);
        }
        self.driver.rollback_to(savepoint)?;
        self.unnamed.borrow_mut().truncate(*unnamed);
        self.filed.borrow_mut().undo(*filed);
        self.fields_forget();
        self.store().rowed.write(None);
        self.store().replica_id.write(*replica_id);
        if let Some(held) = held {
            self.store().held.lock().undo(Some(*held));
        }
        self.store().rooms.lock().undo(*rooms);
        self.store().fields.lock().roomed.undo(*waiting);
        Ok(())
    }
}

/// docs/spec/storage/durability.md, Cached
type Unit = (
    Savepoint,
    usize,
    usize,
    Option<super::held::Mark>,
    usize,
    usize,
    Option<crate::Replica>,
);

#[cold]
#[optimize(size)]
#[inline(never)]
fn outside() -> StorageError {
    StorageError::Invariant("a savepoint ran outside a transaction".to_owned())
}

impl EmbeddedStore {
    pub(super) fn lock(&self) -> Txn<'_> {
        Txn::new(
            self,
            Mode::Locked {
                _guard: self.operation_lock.lock(),
                scope: Cell::new(Scope::Outside),
            },
        )
    }

    pub(crate) fn read<T>(&self, read: impl FnOnce(&Txn<'_>) -> T) -> T {
        read(&self.lock())
    }

    pub(crate) fn snapshot<T>(
        &self,
        read: impl FnOnce(&Txn<'_>) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let snapshot = RefCell::new(self.driver.pinned()?);
        read(&Txn::new(self, Mode::Pinned(&snapshot)))
    }
}
