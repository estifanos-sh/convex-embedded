//! The store's typed keyspaces over the log-structured engine: each subsystem keeps its records
//! under keys it builds field by field ([`key`]), and reads and writes them through [`Keys`], one
//! engine transaction.

pub(crate) mod documents;
pub(crate) mod key;
pub(crate) mod marks;
pub(crate) mod names;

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
        lsm::Error::Ended => StorageError::Ended,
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
