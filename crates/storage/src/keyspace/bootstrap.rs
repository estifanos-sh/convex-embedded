//! The bootstrap table, which outlives every generation: `[bootstrap][key]` → the value's bytes.

use std::ops::Bound;

use super::table::Table;
use super::Keys;
use crate::error::StorageError;

/// What a store's keyspace holds before it is opened.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Layout {
    Empty,
    Bootstrapped,
    /// Keys, but no bootstrap record: not a store this layout wrote.
    Foreign,
}

impl Keys<'_> {
    pub(crate) fn bootstrap_read(&mut self, key: &str) -> Result<Option<Vec<u8>>, StorageError> {
        self.read(self.table(Table::Bootstrap).text(key).as_bytes())
    }

    pub(crate) fn bootstrap_write(&mut self, key: &str, value: &[u8]) {
        let key = self.table(Table::Bootstrap).text(key).into_bytes();
        self.write(key, value.to_vec());
    }

    pub(crate) fn bootstrap_delete(&mut self, key: &str) {
        let key = self.table(Table::Bootstrap).text(key).into_bytes();
        self.delete(key);
    }

    /// Reads the bootstrap table before the whole keyspace: an unbounded seek touches every
    /// segment, and a bootstrapped store answers without one.
    pub(crate) fn layout(&mut self) -> Result<Layout, StorageError> {
        let prefix = self.table(Table::Bootstrap);
        let mut held = false;
        self.range(&prefix, None, lsm::Order::Asc, 1, &mut |_, _| {
            held = true;
            Ok(false)
        })?;
        if held {
            return Ok(Layout::Bootstrapped);
        }
        let mut any = false;
        self.visit(Bound::Unbounded, Bound::Unbounded, lsm::Order::Asc, 1, &mut |_, _| {
            any = true;
        })?;
        Ok(if any { Layout::Foreign } else { Layout::Empty })
    }
}
