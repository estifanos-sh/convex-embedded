//! Counts a subsystem keeps beside the rows it counts, so reading one is a single key:
//! `[Counts][identity][name]` → the count. Each is written in the transaction that adds or
//! removes a counted row, and lives in the generation that holds those rows.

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

    pub(crate) fn count_read(
        &mut self,
        identity: &str,
        count: Count,
    ) -> Result<usize, StorageError> {
        let Some(bytes) = self.read(&self.count_key(identity, count)?)? else {
            return Ok(0);
        };
        let held = Values::new(&bytes).int()?;
        Ok(usize::try_from(held).unwrap_or(0))
    }

    pub(crate) fn count_add(
        &mut self,
        identity: &str,
        count: Count,
        delta: i64,
    ) -> Result<(), StorageError> {
        let held = i64::try_from(self.count_read(identity, count)?).unwrap_or(i64::MAX);
        let key = self.count_key(identity, count)?;
        match held.saturating_add(delta) {
            ..=0 => self.delete(key),
            next => self.write(key, Record::default().int(next).into_bytes()),
        }
        Ok(())
    }
}
