//! The store's typed keyspaces over the log-structured engine: each subsystem keeps its records
//! under keys it builds field by field ([`key`]), and reads and writes them through [`Keys`], one
//! engine transaction.

pub(crate) mod assets;
pub(crate) mod bootstrap;
pub(crate) mod content;
pub(crate) mod counts;
pub(crate) mod documents;
pub(crate) mod fields;
pub(crate) mod fronts;
pub(crate) mod holders;
pub(crate) mod hosted;
pub(crate) mod key;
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
pub(crate) mod schedules;
pub(crate) mod search;
pub(crate) mod table;

use std::cell::{Cell, RefCell};
use std::ops::{Bound, ControlFlow};

use crate::error::StorageError;
use crate::guarded::Guarded;
use key::{Key, Owned, Spelled};

/// An engine failure as the store answers it: a failed durable sync is indeterminate, and an
/// engine it ended answers every later call as ended.
#[cold]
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

/// The bytes of the field pages the store's operations decoded so far, and under the bench's
/// feature their counts, of order trees and of the rest: a relaxed count, never a lock.
#[derive(Default)]
pub(crate) struct Pages {
    #[cfg(feature = "bench")]
    order: std::sync::atomic::AtomicU64,
    #[cfg(feature = "bench")]
    view: std::sync::atomic::AtomicU64,
    bytes: std::sync::atomic::AtomicU64,
}

impl Pages {
    pub(crate) fn read(&self, tree: sequence::v2::Tree, bytes: usize) {
        #[cfg(feature = "bench")]
        {
            let held = match tree {
                sequence::v2::Tree::Order => &self.order,
                _ => &self.view,
            };
            held.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        #[cfg(not(feature = "bench"))]
        let _ = tree;
        self.bytes.fetch_add(
            u64::try_from(bytes).unwrap_or(u64::MAX),
            std::sync::atomic::Ordering::Relaxed,
        );
    }

    /// The bytes of every page read so far.
    pub(crate) fn bytes(&self) -> u64 {
        self.bytes.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// The order pages and the other pages read so far.
    #[cfg(feature = "bench")]
    pub(crate) fn counts(&self) -> (u64, u64) {
        (
            self.order.load(std::sync::atomic::Ordering::Relaxed),
            self.view.load(std::sync::atomic::Ordering::Relaxed),
        )
    }
}

/// The store's keyspaces within one engine transaction, in its active generation.
pub(crate) struct Keys<'t> {
    txn: &'t mut lsm::Transaction,
    names: &'t Guarded<names::Names>,
    pub(crate) pages: &'t Pages,
    pub(crate) generation: i64,
    /// Whether it may stage writes, a name's ordinal among them: a snapshot read may not.
    writable: bool,
    /// The buffers of keys its reads and writes are done with, each the next key's.
    spare: RefCell<Vec<Vec<u8>>>,
    /// The keys it built in a buffer of `spare`'s: what it hands back is at most as many.
    taken: Cell<usize>,
}

impl<'t> Keys<'t> {
    pub(crate) fn new(
        txn: &'t mut lsm::Transaction,
        names: &'t Guarded<names::Names>,
        pages: &'t Pages,
        generation: i64,
        writable: bool,
        spare: Vec<Vec<u8>>,
    ) -> Self {
        Self {
            txn,
            names,
            pages,
            generation,
            writable,
            spare: RefCell::new(spare),
            taken: Cell::new(0),
        }
    }

    /// The buffers it holds for keys, for the next keyspaces over the store to build in: no more
    /// than the keys it built in them. A key built elsewhere (a prefix's clone, a key of no
    /// keyspace's own) comes back to `spare` too, so what an operation hands on is bounded by its
    /// own keys, never by the rows it touched.
    pub(crate) fn spare(self) -> Vec<Vec<u8>> {
        let mut spare = self.spare.into_inner();
        spare.truncate(self.taken.get());
        spare
    }

    /// A key in the keyspace named by `space`, in a buffer an earlier key left.
    pub(crate) fn key(&self, space: u8) -> Key {
        Key::within(self.spare_take(), space)
    }

    /// Keeps `key`'s buffer for the next key, once the operation it names is done.
    pub(crate) fn done(&self, key: Spelled<'_>) {
        if let Spelled::Built(key) = key {
            self.spare_keep(key.into_bytes());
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
        names: &'t Guarded<names::Names>,
        pages: &'t Pages,
        generation: i64,
        spare: Vec<Vec<u8>>,
    ) -> Self {
        Self {
            txn,
            names,
            pages,
            generation,
            writable: false,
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

    pub(crate) fn write(&mut self, key: impl Into<Owned>, value: Vec<u8>) {
        self.write_owned(key.into(), value);
    }

    fn write_owned(&mut self, key: Owned, value: Vec<u8>) {
        match key {
            Owned::Built(key) => {
                self.txn.write(key.as_bytes(), value);
                self.done(Spelled::Built(key));
            }
            Owned::Bytes(key) => self.txn.write(key, value),
        }
    }

    pub(crate) fn delete(&mut self, key: impl Into<Owned>) {
        self.delete_owned(key.into());
    }

    fn delete_owned(&mut self, key: Owned) {
        match key {
            Owned::Built(key) => {
                self.txn.delete(key.as_bytes());
                self.done(Spelled::Built(key));
            }
            Owned::Bytes(key) => self.txn.delete(key),
        }
    }

    /// Deletes `key` only when it holds a value, so a key never written leaves no tombstone.
    pub(crate) fn delete_held(&mut self, key: Vec<u8>) -> Result<(), StorageError> {
        if self.read_with(&key, &mut |_| {})? {
            self.delete(key);
        }
        Ok(())
    }

    pub(crate) fn delete_range(&mut self, lower: Vec<u8>, upper: Vec<u8>) {
        self.txn.delete_range(lower, upper);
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
