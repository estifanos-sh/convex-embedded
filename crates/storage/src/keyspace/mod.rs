//! The store's typed keyspaces over the log-structured engine: each subsystem keeps its records
//! under keys it builds field by field ([`key`]), and reads and writes them through [`Keys`], one
//! engine transaction.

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
pub(crate) mod session;
pub(crate) mod table;

use std::cell::{Cell, RefCell};
use std::ops::{Bound, ControlFlow};

use crate::error::StorageError;
use crate::guarded::Guarded;
use key::{Key, Spelled};

/// An engine failure as the store answers it: a failed durable sync is indeterminate, and an
/// engine it ended answers every later call as ended.
#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn engine(error: lsm::Error) -> StorageError {
    match error {
        lsm::Error::Indeterminate | lsm::Error::Withdrawn => {
            StorageError::CommitIndeterminate(Box::new(StorageError::Engine(error)))
        }
        lsm::Error::Ended | lsm::Error::Closing => StorageError::Ended,
        lsm::Error::Limit { .. } => StorageError::Exceeded(error.to_string()),
        other => StorageError::Engine(other),
    }
}

/// The store's keyspaces within one engine transaction, in its active generation.
pub(crate) struct Keys<'t> {
    txn: &'t mut lsm::Transaction,
    names: &'t Guarded<names::Names>,
    kept: &'t Guarded<kept::Kept>,
    reads: kept::Reads,
    pub(crate) generation: i64,
    /// Whether it may stage writes, a name's ordinal among them: a snapshot read may not.
    writable: bool,
    /// The buffers of keys its reads and writes are done with, each the next key's.
    spare: RefCell<Vec<Vec<u8>>>,
    /// The keys it built in a buffer of `spare`'s, and the buffers it was handed: what it hands
    /// back is at most as many as the larger.
    taken: Cell<usize>,
    handed: usize,
}

impl<'t> Keys<'t> {
    pub(crate) fn new(
        txn: &'t mut lsm::Transaction,
        (names, kept): (&'t Guarded<names::Names>, &'t Guarded<kept::Kept>),
        generation: i64,
        writable: bool,
        spare: Vec<Vec<u8>>,
    ) -> Self {
        Self {
            txn,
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

    /// The buffers it holds for keys, for the next keyspaces over the store to build in: no more
    /// than the keys it built in them, or the buffers it was handed when those are more, so an
    /// operation building fewer keys than the last leaves the next its buffers. A key built
    /// elsewhere (a prefix's clone, a key of no keyspace's own) comes back to `spare` too, so what
    /// an operation hands on is bounded by the most keys one operation built, never by the rows
    /// it touched.
    pub(crate) fn spare(self) -> Vec<Vec<u8>> {
        let mut spare = self.spare.into_inner();
        spare.truncate(self.taken.get().max(self.handed));
        spare
    }

    /// A key in the keyspace named by `space`, in a buffer an earlier key left.
    pub(crate) fn key(&self, space: u8) -> Key {
        Key::within(self.spare_take(), space)
    }

    /// A copy of `key` in a buffer an earlier key left, for fields built after it.
    pub(crate) fn copy(&self, key: &Key) -> Key {
        Key::copied(self.spare_take(), key)
    }

    /// Keeps `key`'s buffer for the next key, once the operation it names is done.
    pub(crate) fn done(&self, key: Spelled<'_>) {
        match key {
            Spelled::Built(key) => self.spare_keep(key.into_bytes()),
            Spelled::Owned(bytes) => self.spare_keep(bytes),
            Spelled::Bytes(_) => {}
        }
    }

    /// A buffer an earlier key left, or a new one.
    pub(crate) fn spare_take(&self) -> Vec<u8> {
        self.taken.set(self.taken.get() + 1);
        self.spare.borrow_mut().pop().unwrap_or_default()
    }

    pub(crate) fn spare_keep(&self, bytes: Vec<u8>) {
        self.spare.borrow_mut().push(bytes);
    }

    /// Keyspaces over `txn` that only read: a name they do not find they read as absent.
    pub(crate) fn reading(
        txn: &'t mut lsm::Transaction,
        (names, kept): (&'t Guarded<names::Names>, &'t Guarded<kept::Kept>),
        generation: i64,
        stamp: Option<u64>,
        spare: Vec<Vec<u8>>,
    ) -> Self {
        Self {
            txn,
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

    /// The last key in `[lower, upper)`.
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
            .map_err(engine)?;
        Ok(last)
    }

    pub(crate) fn read<'k>(
        &self,
        key: impl Into<Spelled<'k>>,
    ) -> Result<Option<Vec<u8>>, StorageError> {
        self.read_spelled(key.into())
    }

    fn read_spelled(&self, key: Spelled<'_>) -> Result<Option<Vec<u8>>, StorageError> {
        let read = self.txn.read(key.as_bytes()).map_err(engine);
        self.done(key);
        read
    }

    /// Hands the value `key` holds to `visit`, borrowed from where the engine keeps it; answers
    /// whether it holds one.
    pub(crate) fn read_with<'k>(
        &self,
        key: impl Into<Spelled<'k>>,
        visit: &mut dyn FnMut(&[u8]),
    ) -> Result<bool, StorageError> {
        self.read_spelled_as(key.into(), lsm::Admit::Cache, visit)
    }

    /// The value `key` holds, decoded where the engine keeps it rather than copied out first.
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

    /// Whether `key` holds a value, read without a copy.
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
            .map_err(engine);
        self.done(key);
        read
    }

    /// Hands the value each of `keys` holds to `visit` with its position among them. Keys in
    /// ascending order share the engine's seeks.
    pub(crate) fn read_many(
        &self,
        keys: &[&[u8]],
        visit: &mut dyn FnMut(usize, &[u8]),
    ) -> Result<(), StorageError> {
        self.txn.read_many(keys, visit).map_err(engine)?;
        Ok(())
    }

    /// Stages `value` under `key`, both copied into the transaction's staging buffer
    /// (docs/spec/storage/segments.md, Staged), so the key's buffer serves the next key.
    pub(crate) fn write<'k>(&mut self, key: impl Into<Spelled<'k>>, value: Vec<u8>) {
        self.write_spelled(key.into(), value);
    }

    fn write_spelled(&mut self, key: Spelled<'_>, value: Vec<u8>) {
        self.kept_write(key.as_bytes(), Some(&value));
        self.txn.write(key.as_bytes(), value);
        self.done(key);
    }

    /// Stages under `key` the value `encode` appends, encoded straight into the transaction's
    /// staging buffer (docs/spec/storage/segments.md, Staged) rather than into a buffer of its own
    /// the engine copies.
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

    /// Stages under `key` the record `build` writes, as [`Self::write_with`] stages a value.
    pub(crate) fn write_record<'k>(
        &mut self,
        key: impl Into<Spelled<'k>>,
        build: &dyn Fn(record::Record) -> record::Record,
    ) {
        self.write_with(key, &mut |out| {
            *out = build(record::Record::extending(std::mem::take(out))).into_bytes();
        });
    }

    /// Stages the deletion of `key`, copied as [`Self::write`] copies it.
    pub(crate) fn delete<'k>(&mut self, key: impl Into<Spelled<'k>>) {
        self.delete_spelled(key.into());
    }

    fn delete_spelled(&mut self, key: Spelled<'_>) {
        self.kept_write(key.as_bytes(), None);
        self.txn.delete(key.as_bytes());
        self.done(key);
    }

    /// Deletes `key` only when it holds a value, so a key never written leaves no tombstone.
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

    /// Hands up to `limit` entries within the bounds to `visit`, borrowed from where the engine
    /// keeps them, until it breaks.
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

    /// [`Self::visit`], keeping what the engine decodes in its cache as `admit` says.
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
            .map_err(engine)
    }

    pub(crate) fn scan(
        &self,
        lower: Bound<&[u8]>,
        upper: Bound<&[u8]>,
        order: lsm::Order,
        limit: usize,
    ) -> Result<Vec<lsm::Row>, StorageError> {
        let rows = self.txn.scan(lower, upper, order, limit).map_err(engine)?;
        Ok(rows)
    }
}
