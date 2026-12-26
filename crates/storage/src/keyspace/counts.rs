//! docs/spec/storage/layout.md, Numbers

use super::Keys;
use super::names::Kind;
use super::record::Values;
use super::table::Table;
use crate::error::StorageError;

pub(crate) struct Rows {
    key: Vec<u8>,
    held: i64,
    last: i64,
}

impl Rows {
    /// docs/spec/storage/layout.md, Numbers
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

#[derive(Clone, Copy)]
pub(crate) enum Count {
    Envelopes,
    Uploads,
    /// docs/spec/sync/peers.yaml, Walked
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
        usize::try_from(held?)
            .map_err(|_| StorageError::corrupt("a count", "a stored count is negative".to_owned()))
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

    /// docs/spec/sync/status.yaml, Inflight
    pub(crate) fn count_partitions(
        &mut self,
        count: Count,
    ) -> Result<Vec<(String, usize)>, StorageError> {
        let prefix = self.table(Table::Counts);
        let mut held = Vec::new();
        self.range_from(
            &prefix,
            prefix.as_bytes(),
            None,
            lsm::Order::Asc,
            usize::MAX,
            lsm::Admit::Cache,
            &mut |mut fields, value| {
                let identity = fields.ordinal()?;
                if fields.text()? == count.name() {
                    held.push((identity, Values::new(value).int()?));
                }
                Ok(true)
            },
        )?;
        held.into_iter()
            .map(|(identity, held)| {
                let held = usize::try_from(held).unwrap_or(0);
                Ok((self.named(Kind::Identity, identity)?, held))
            })
            .collect()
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

    fn rows_held(&mut self, key: &[u8]) -> Result<(i64, i64), StorageError> {
        Ok(self
            .kept_decoded(key, |bytes| {
                let mut values = Values::new(bytes);
                Ok((values.int()?, values.int()?))
            })?
            .unwrap_or((0, 0)))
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
