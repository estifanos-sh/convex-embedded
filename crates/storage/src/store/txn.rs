use crate::types::{Changed, ChangedMark, RowChangeOp, Shown};
use std::cell::{Cell, RefCell};
use std::ops::Deref;
use std::sync::MutexGuard;
use value::DocId;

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
    /// docs/spec/storage/layout.md, Changed
    pub(super) changed: RefCell<Changed>,
    pub(super) gathered: RefCell<Option<Changed>>,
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
            changed: RefCell::default(),
            gathered: RefCell::default(),
        }
    }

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

    pub(super) fn drained(&self) -> Changed {
        let changed = self.changed.take();
        if let Some(gathered) = self.gathered.borrow_mut().as_mut() {
            gathered.append(changed.clone());
        }
        changed
    }

    pub(super) fn gathered<T>(
        &self,
        work: impl FnOnce() -> Result<T, StorageError>,
    ) -> Result<(T, Changed), StorageError> {
        let outer = self.gathered.replace(Some(Changed::default()));
        let done = work();
        let left = self.changed.take();
        let mut gathered = self.gathered.replace(outer).unwrap_or_default();
        gathered.append(left);
        if let Some(outer) = self.gathered.borrow_mut().as_mut() {
            outer.append(gathered.clone());
        }
        Ok((done?, gathered))
    }

    pub(super) fn shown(
        &self,
        moved: impl IntoIterator<Item = (DocId, RowChangeOp)>,
    ) -> Result<Vec<Shown>, StorageError> {
        moved
            .into_iter()
            .map(|(doc, op)| {
                let (table, id) = self.driver.keys(&mut |keys| keys.doc_names(doc))?;
                Ok(Shown {
                    doc,
                    op,
                    table,
                    id,
                    image: None,
                    fields: None,
                })
            })
            .collect()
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
            self.changed.borrow().mark(),
            self.gathered.borrow().as_ref().map(Changed::mark),
            self.store().held.lock().mark(),
            self.store().rooms.lock().mark(),
            self.store().replica_id.read(),
        ))
    }

    fn unit_end(
        &self,
        (savepoint, unnamed, filed, changed, gathered, held, rooms, replica_id): &Unit,
        kept: bool,
    ) -> Result<(), StorageError> {
        if kept {
            self.filed.borrow_mut().keep(*filed);
            return self.driver.release(savepoint);
        }
        self.driver.rollback_to(savepoint)?;
        self.unnamed.borrow_mut().truncate(*unnamed);
        self.filed.borrow_mut().undo(*filed);
        self.changed.borrow_mut().rewind(*changed);
        if let Some((gathered, mark)) = self.gathered.borrow_mut().as_mut().zip(*gathered) {
            gathered.rewind(mark);
        }
        self.store().rowed.write(None);
        self.store().printed.lock().clear();
        self.store().replica_id.write(*replica_id);
        if let Some(held) = held {
            self.store().held.lock().undo(Some(*held));
        }
        self.store().rooms.lock().undo(*rooms);
        Ok(())
    }
}

/// docs/spec/storage/durability.md, Cached
type Unit = (
    Savepoint,
    usize,
    usize,
    ChangedMark,
    Option<ChangedMark>,
    Option<super::held::Mark>,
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
