//! Counts a subsystem keeps beside the rows it counts, so reading one is a single key:
//! `[Counts][identity][name]` → the count. Each is written in the transaction that adds or
//! removes a counted row, and lives in the generation that holds those rows. A table's documents
//! count in `[DocumentCounts][identity][table]`, beside the number its last inserted row took
//! ([`super::documents`]), a table no candidate carries, so a candidate's
//! materialization recounts them as it writes the rows.

use super::Keys;
use super::record::Values;
use super::table::Table;
use crate::error::StorageError;

pub(crate) struct Rows {
    key: Vec<u8>,
    held: i64,
    last: i64,
}

impl Rows {
    /// Moves the count by `delta`, and answers the number the last inserted row took: a row added
    /// takes the next. The numbers never start again, even once the table holds no row, so no
    /// number a search key held names a later row.
    pub(crate) fn add(&mut self, delta: i64) -> u64 {
        if delta > 0 {
            self.last = self.last.saturating_add(1);
        }
        self.held = self.held.saturating_add(delta).max(0);
        self.last.cast_unsigned()
    }

    pub(crate) fn held(&self) -> usize {
        usize::try_from(self.held).unwrap_or(0)
    }
}

/// What a count counts.
#[derive(Clone, Copy)]
pub(crate) enum Count {
    Envelopes,
    Uploads,
    /// docs/spec/sync/peers.yaml, Released: the rows a room's render left standing on.
    Stood,
}

impl Count {
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Envelopes => "envelopes",
            Self::Uploads => "uploads",
            Self::Stood => "stood",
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
        let mut held = Ok(0);
        self.kept_with(key, &mut |bytes| {
            if let Some(bytes) = bytes {
                held = Values::new(bytes).int();
            }
        })?;
        Ok(usize::try_from(held?).unwrap_or(0))
    }

    fn shift(&mut self, key: Vec<u8>, delta: i64) -> Result<(), StorageError> {
        let held = i64::try_from(self.count_held(&key)?).unwrap_or(i64::MAX);
        match held.saturating_add(delta) {
            ..=0 => self.delete(key),
            next => self.write_record(key, &|record| record.int(next)),
        }
        Ok(())
    }

    pub(crate) fn count_read(
        &mut self,
        identity: &str,
        count: Count,
    ) -> Result<usize, StorageError> {
        let key = self.count_key(identity, count)?;
        let held = self.count_held(&key);
        self.done(key.into());
        held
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
        let held = self.count_held(&key);
        self.done(key.into());
        held
    }

    /// The rows the count at `key` holds, and the number its table's last inserted row took.
    fn rows_held(&mut self, key: &[u8]) -> Result<(i64, i64), StorageError> {
        let Some(bytes) = self.kept(key)? else {
            return Ok((0, 0));
        };
        let mut values = Values::new(&bytes);
        Ok((values.int()?, values.int()?))
    }

    pub(crate) fn rows_read(&mut self, identity: &str, table: &str) -> Result<Rows, StorageError> {
        let key = self.rows_key(identity, table)?;
        let (held, last) = self.rows_held(&key)?;
        Ok(Rows { key, held, last })
    }

    pub(crate) fn rows_write(&mut self, rows: Rows) {
        let Rows { key, held, last } = rows;
        self.write_record(key, &|record| record.int(held).int(last));
    }

    /// Counts no row of `table`, keeping the number its last inserted row took.
    pub(crate) fn rows_count_clear(
        &mut self,
        identity: &str,
        table: &str,
    ) -> Result<(), StorageError> {
        let key = self.rows_key(identity, table)?;
        let (_, last) = self.rows_held(&key)?;
        self.write_record(key, &|record| record.int(0).int(last));
        Ok(())
    }
}
