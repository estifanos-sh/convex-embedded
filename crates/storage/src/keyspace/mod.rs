//! The store's typed keyspaces over the log-structured engine: each subsystem keeps its records
//! under keys it builds field by field ([`key`]), and reads and writes them through [`Keys`], one
//! engine transaction.

pub(crate) mod assets;
pub(crate) mod bootstrap;
pub(crate) mod counts;
pub(crate) mod documents;
pub(crate) mod key;
pub(crate) mod ledger;
pub(crate) mod mappings;
pub(crate) mod marks;
pub(crate) mod memberships;
pub(crate) mod merge;
pub(crate) mod names;
pub(crate) mod origin;
pub(crate) mod pages;
pub(crate) mod projections;
pub(crate) mod record;
pub(crate) mod remote;
pub(crate) mod replicas;
pub(crate) mod revisions;
pub(crate) mod schedules;
pub(crate) mod search;
pub(crate) mod table;

use std::ops::Bound;

use crate::error::StorageError;

/// An engine failure as the store answers it: a failed durable sync is indeterminate, and an
/// engine it ended answers every later call as ended.
#[cold]
pub(crate) fn engine(error: lsm::Error) -> StorageError {
    match error {
        lsm::Error::Indeterminate | lsm::Error::Withdrawn => {
            StorageError::CommitIndeterminate(Box::new(StorageError::Engine(error)))
        }
        lsm::Error::Ended | lsm::Error::Closing => StorageError::Ended,
        other => StorageError::Engine(other),
    }
}

/// The store's keyspaces within one engine transaction, in its active generation.
pub(crate) struct Keys<'t> {
    txn: &'t mut lsm::Transaction,
    names: &'t mut names::Names,
    pub(crate) generation: i64,
    /// Engine keys read and written: the work a cost gate counts.
    pub(crate) work: u64,
}

impl<'t> Keys<'t> {
    pub(crate) fn new(
        txn: &'t mut lsm::Transaction,
        names: &'t mut names::Names,
        generation: i64,
    ) -> Self {
        Self {
            txn,
            names,
            generation,
            work: 0,
        }
    }

    pub(crate) fn read(&mut self, key: &[u8]) -> Result<Option<Vec<u8>>, StorageError> {
        self.work += 1;
        self.txn.read(key).map_err(engine)
    }

    /// Hands the value `key` holds to `visit`, borrowed from where the engine keeps it; answers
    /// whether it holds one.
    pub(crate) fn read_with(
        &mut self,
        key: &[u8],
        visit: &mut dyn FnMut(&[u8]),
    ) -> Result<bool, StorageError> {
        self.work += 1;
        self.txn.read_with(key, visit).map_err(engine)
    }

    /// Hands the value each of `keys` holds to `visit` with its position among them. Keys in
    /// ascending order share the engine's seeks, and the work counted is the seeks it made.
    pub(crate) fn read_many(
        &mut self,
        keys: &[&[u8]],
        visit: &mut dyn FnMut(usize, &[u8]),
    ) -> Result<(), StorageError> {
        let seeks = self.txn.read_many(keys, visit).map_err(engine)?;
        self.work += seeks as u64;
        Ok(())
    }

    pub(crate) fn write(&mut self, key: Vec<u8>, value: Vec<u8>) {
        self.work += 1;
        self.txn.write(key, value);
    }

    pub(crate) fn delete(&mut self, key: Vec<u8>) {
        self.work += 1;
        self.txn.delete(key);
    }

    pub(crate) fn delete_range(&mut self, lower: Vec<u8>, upper: Vec<u8>) {
        self.work += 1;
        self.txn.delete_range(lower, upper);
    }

    /// Hands up to `limit` entries within the bounds to `visit`, borrowed from where the engine
    /// keeps them.
    pub(crate) fn visit(
        &mut self,
        lower: Bound<&[u8]>,
        upper: Bound<&[u8]>,
        order: lsm::Order,
        limit: usize,
        visit: &mut dyn FnMut(&[u8], &[u8]),
    ) -> Result<(), StorageError> {
        let mut visited = 0u64;
        self.txn
            .visit(lower, upper, order, limit, &mut |key, value| {
                visited += 1;
                visit(key, value);
            })
            .map_err(engine)?;
        self.work += visited + 1;
        Ok(())
    }

    pub(crate) fn scan(
        &mut self,
        lower: Bound<&[u8]>,
        upper: Bound<&[u8]>,
        order: lsm::Order,
        limit: usize,
    ) -> Result<Vec<lsm::Row>, StorageError> {
        let rows = self.txn.scan(lower, upper, order, limit).map_err(engine)?;
        self.work += rows.len() as u64 + 1;
        Ok(rows)
    }
}
