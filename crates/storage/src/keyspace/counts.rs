//! Counts a subsystem keeps beside the rows it counts, so reading one is a single key:
//! `[Counts][identity][name]` → the count. Each is written in the transaction that adds or
//! removes a counted row, and lives in the generation that holds those rows. A table's documents
//! count in `[DocumentCounts][identity][table]`, a table no candidate carries, so a candidate's
//! materialization recounts them as it writes the rows.

use super::record::{Record, Values};
use super::table::Table;
use super::Keys;
use crate::error::StorageError;

/// What a count counts.
#[derive(Clone, Copy)]
pub(crate) enum Count {
    Envelopes,
    Uploads,
}

impl Count {
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Envelopes => "envelopes",
            Self::Uploads => "uploads",
        }
    }
}

impl Keys<'_> {
    fn count_key(&self, identity: &str, count: Count) -> Result<Vec<u8>, StorageError> {
        Ok(self
            .keyed(Table::Counts, identity, &[count.name()])?
            .into_bytes())
    }

    fn count_held(&mut self, key: &[u8]) -> Result<usize, StorageError> {
        let Some(bytes) = self.read(key)? else {
            return Ok(0);
        };
        let held = Values::new(&bytes).int()?;
        Ok(usize::try_from(held).unwrap_or(0))
    }

    fn shift(&mut self, key: Vec<u8>, delta: i64) -> Result<(), StorageError> {
        let held = i64::try_from(self.count_held(&key)?).unwrap_or(i64::MAX);
        match held.saturating_add(delta) {
            ..=0 => self.delete(key),
            next => self.write(key, Record::default().int(next).into_bytes()),
        }
        Ok(())
    }

    pub(crate) fn count_read(
        &mut self,
        identity: &str,
        count: Count,
    ) -> Result<usize, StorageError> {
        let key = self.count_key(identity, count)?;
        self.count_held(&key)
    }

    pub(crate) fn count_add(
        &mut self,
        identity: &str,
        count: Count,
        delta: i64,
    ) -> Result<(), StorageError> {
        let key = self.count_key(identity, count)?;
        self.shift(key, delta)
    }

    fn rows_key(&self, identity: &str, table: &str) -> Result<Vec<u8>, StorageError> {
        Ok(self
            .keyed(Table::DocumentCounts, identity, &[table])?
            .into_bytes())
    }

    /// The rows `identity` holds of the store table `table`.
    pub(crate) fn rows_count(
        &mut self,
        identity: &str,
        table: &str,
    ) -> Result<usize, StorageError> {
        let key = self.rows_key(identity, table)?;
        self.count_held(&key)
    }

    pub(crate) fn rows_count_add(
        &mut self,
        identity: &str,
        table: &str,
        delta: i64,
    ) -> Result<(), StorageError> {
        let key = self.rows_key(identity, table)?;
        self.shift(key, delta)
    }

    pub(crate) fn rows_count_clear(
        &mut self,
        identity: &str,
        table: &str,
    ) -> Result<(), StorageError> {
        let key = self.rows_key(identity, table)?;
        self.delete(key);
        Ok(())
    }
}
