//! docs/spec/storage/layout.md, Keyspaces

pub(crate) mod assets;
pub(crate) mod book;
pub(crate) mod bootstrap;
pub(crate) mod content;
pub(crate) mod counts;
pub(crate) mod documents;
pub(crate) mod fields;
pub(crate) mod fronts;
pub(crate) mod held;
pub(crate) mod hosted;
pub(crate) mod kept;
pub(crate) mod key;
pub(crate) mod keyrings;
pub(crate) mod ledger;
pub(crate) mod lineages;
pub(crate) mod mappings;
pub(crate) mod marks;
pub(crate) mod memberships;
pub(crate) mod names;
pub(crate) mod origin;
pub(crate) mod record;
pub(crate) mod refs;
pub(crate) mod remote;
pub(crate) mod replicas;
pub(crate) mod results;
pub(crate) mod revisions;
pub(crate) mod rooms;
pub(crate) mod schedules;
pub(crate) mod search;
pub(crate) mod table;

use std::cell::{Cell, RefCell};
use std::ops::{Bound, ControlFlow};

use crate::driver::Driver;
use crate::error::StorageError;
use crate::guarded::Guarded;
use key::{Key, Spelled};

pub(crate) struct Keys<'t> {
    txn: &'t mut lsm::Transaction,
    driver: &'t Driver,
    names: &'t Guarded<names::Names>,
    kept: &'t Guarded<kept::Kept>,
    reads: kept::Reads,
    pub(crate) generation: i64,
    writable: bool,
    spare: RefCell<Vec<Vec<u8>>>,
    taken: Cell<usize>,
    handed: usize,
}

impl<'t> Keys<'t> {
    pub(crate) fn new(
        txn: &'t mut lsm::Transaction,
        driver: &'t Driver,
        (names, kept): (&'t Guarded<names::Names>, &'t Guarded<kept::Kept>),
        generation: i64,
        writable: bool,
        spare: Vec<Vec<u8>>,
    ) -> Self {
        Self {
            txn,
            driver,
            names,
            kept,
            reads: kept::Reads::Locked,
            generation,
            writable,
            handed: spare.len(),
            spare: RefCell::new(spare),
            taken: Cell::new(0),
        }
    }

    pub(crate) fn spare(self) -> Vec<Vec<u8>> {
        let mut spare = self.spare.into_inner();
        spare.truncate(self.taken.get().max(self.handed));
        spare
    }

    pub(crate) fn key(&self, space: u8) -> Key {
        Key::within(self.spare_take(), space)
    }

    pub(crate) fn copy(&self, key: &Key) -> Key {
        Key::copied(self.spare_take(), key)
    }

    pub(crate) fn done(&self, key: Spelled<'_>) {
        match key {
            Spelled::Built(key) => self.spare_keep(key.into_bytes()),
            Spelled::Owned(bytes) => self.spare_keep(bytes),
            Spelled::Bytes(_) => {}
        }
    }

    pub(crate) fn spare_take(&self) -> Vec<u8> {
        self.taken.set(self.taken.get() + 1);
        self.spare.borrow_mut().pop().unwrap_or_default()
    }

    pub(crate) fn spare_keep(&self, bytes: Vec<u8>) {
        self.spare.borrow_mut().push(bytes);
    }

    pub(crate) fn reading(
        txn: &'t mut lsm::Transaction,
        driver: &'t Driver,
        (names, kept): (&'t Guarded<names::Names>, &'t Guarded<kept::Kept>),
        generation: i64,
        stamp: Option<u64>,
        spare: Vec<Vec<u8>>,
    ) -> Self {
        Self {
            txn,
            driver,
            names,
            kept,
            reads: kept::Reads::Pinned(stamp),
            generation,
            writable: false,
            handed: spare.len(),
            spare: RefCell::new(spare),
            taken: Cell::new(0),
        }
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn failed(&self, error: lsm::Error) -> StorageError {
        self.driver.failed(error)
    }

    fn peek_last(&self, lower: &[u8], upper: &[u8]) -> Result<Option<Vec<u8>>, StorageError> {
        let mut last = None;
        self.txn
            .visit(
                Bound::Included(lower),
                Bound::Excluded(upper),
                lsm::Order::Desc,
                1,
                &mut |key, _| {
                    last = Some(key.to_vec());
                    ControlFlow::Break(())
                },
            )
            .map_err(|error| self.failed(error))?;
        Ok(last)
    }

    pub(crate) fn read<'k>(
        &self,
        key: impl Into<Spelled<'k>>,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        self.read_spelled(key.into())
    }

    fn read_spelled(&self, key: Spelled<'_>) -> Result<Option<Vec<u8>>, StorageError> {
        let read = self
            .txn
            .read(key.as_bytes())
            .map_err(|error| self.failed(error));
        self.done(key);
        read
    }

    pub(crate) fn read_with<'k>(
        &self,
        key: impl Into<Spelled<'k>>,
        visit: &mut dyn FnMut(&[u8]),
    ) -> Result<bool, StorageError> {
        self.read_spelled_as(key.into(), lsm::Admit::Cache, visit)
    }

    pub(crate) fn decoded<'k, T>(
        &self,
        key: impl Into<Spelled<'k>>,
        decode: impl FnOnce(&[u8]) -> Result<T, StorageError>,
    ) -> Result<Option<T>, StorageError> {
        let mut decode = Some(decode);
        let mut decoded = None;
        self.read_with(key, &mut |bytes| {
            decoded = decode.take().map(|decode| decode(bytes));
        })?;
        decoded.transpose()
    }

    pub(crate) fn holds<'k>(&self, key: impl Into<Spelled<'k>>) -> Result<bool, StorageError> {
        self.read_with(key, &mut |_| {})
    }

    fn read_spelled_as(
        &self,
        key: Spelled<'_>,
        admit: lsm::Admit,
        visit: &mut dyn FnMut(&[u8]),
    ) -> Result<bool, StorageError> {
        let read = self
            .txn
            .read_as(key.as_bytes(), admit, visit)
            .map_err(|error| self.failed(error));
        self.done(key);
        read
    }

    pub(crate) fn read_many(
        &self,
        keys: &[&[u8]],
        visit: &mut dyn FnMut(usize, &[u8]),
    ) -> Result<(), StorageError> {
        self.txn
            .read_many(keys, visit)
            .map_err(|error| self.failed(error))?;
        Ok(())
    }

    /// docs/spec/storage/segments.md, Staged
    pub(crate) fn write<'k>(&mut self, key: impl Into<Spelled<'k>>, value: Vec<u8>) {
        self.write_spelled(key.into(), value);
    }

    fn write_spelled(&mut self, key: Spelled<'_>, value: Vec<u8>) {
        self.kept_write(key.as_bytes(), Some(&value));
        self.txn.write(key.as_bytes(), value);
        self.done(key);
    }

    /// docs/spec/storage/segments.md, Staged
    pub(crate) fn write_with<'k>(
        &mut self,
        key: impl Into<Spelled<'k>>,
        encode: &mut dyn FnMut(&mut Vec<u8>),
    ) {
        let key = key.into();
        let (kept, reads) = (self.kept, self.reads);
        let value = self.txn.write_with(key.as_bytes(), encode);
        if matches!(reads, kept::Reads::Locked) {
            kept.lock().write(key.as_bytes(), Some(value));
        }
        self.done(key);
    }

    pub(crate) fn write_record<'k>(
        &mut self,
        key: impl Into<Spelled<'k>>,
        build: &dyn Fn(record::Record) -> record::Record,
    ) {
        self.write_with(key, &mut |out| {
            *out = build(record::Record::extending(std::mem::take(out))).into_bytes();
        });
    }

    pub(crate) fn delete<'k>(&mut self, key: impl Into<Spelled<'k>>) {
        self.delete_spelled(key.into());
    }

    fn delete_spelled(&mut self, key: Spelled<'_>) {
        self.kept_write(key.as_bytes(), None);
        self.txn.delete(key.as_bytes());
        self.done(key);
    }

    pub(crate) fn delete_held(&mut self, key: Vec<u8>) -> Result<(), StorageError> {
        if self.read_with(&key, &mut |_| {})? {
            self.delete(key);
        } else {
            self.spare_keep(key);
        }
        Ok(())
    }

    pub(crate) fn delete_range<'k, 'u>(
        &mut self,
        lower: impl Into<Spelled<'k>>,
        upper: impl Into<Spelled<'u>>,
    ) {
        let (lower, upper) = (lower.into(), upper.into());
        self.kept_range(lower.as_bytes(), upper.as_bytes());
        self.txn.delete_range(lower.as_bytes(), upper.as_bytes());
        self.done(lower);
        self.done(upper);
    }

    pub(crate) fn visit(
        &self,
        lower: Bound<&[u8]>,
        upper: Bound<&[u8]>,
        order: lsm::Order,
        limit: usize,
        visit: &mut lsm::Visit<'_>,
    ) -> Result<(), StorageError> {
        self.visit_as(lower, upper, order, limit, lsm::Admit::Cache, visit)
    }

    pub(crate) fn visit_as(
        &self,
        lower: Bound<&[u8]>,
        upper: Bound<&[u8]>,
        order: lsm::Order,
        limit: usize,
        admit: lsm::Admit,
        visit: &mut lsm::Visit<'_>,
    ) -> Result<(), StorageError> {
        self.txn
            .visit_as(lower, upper, order, limit, admit, visit)
            .map_err(|error| self.failed(error))
    }

    pub(crate) fn scan(
        &self,
        lower: Bound<&[u8]>,
        upper: Bound<&[u8]>,
        order: lsm::Order,
        limit: usize,
    ) -> Result<Vec<lsm::Row>, StorageError> {
        let rows = self
            .txn
            .scan(lower, upper, order, limit)
            .map_err(|error| self.failed(error))?;
        Ok(rows)
    }
}
