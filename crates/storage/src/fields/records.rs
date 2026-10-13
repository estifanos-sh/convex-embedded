use std::collections::BTreeMap;
use std::ops::Bound;

use super::meta::Pending;
use super::text::Prefix;
use super::writes::Writes;
use crate::error::StorageError;
use crate::keyspace::Keys;

#[cold]
#[inline(never)]
fn corrupt(got: String) -> StorageError {
    StorageError::Decode {
        expected: "a field's record",
        index: 0,
        got,
    }
}

/// A field's records of this replica, resident by counter, each stored under its own key
/// (`[FieldPending]…[counter]`), so an operation writes the records it changes and no other.
#[derive(Default)]
pub(crate) struct Records {
    held: BTreeMap<u64, Pending>,
    /// How many of them are pending.
    pending: usize,
}

impl Records {
    pub(crate) fn open(keys: &Keys<'_>, prefix: &Prefix) -> Result<Self, StorageError> {
        let mut records = Self::default();
        let mut failed = None;
        keys.visit(
            Bound::Included(prefix.pending.as_slice()),
            Bound::Excluded(Prefix::end(&prefix.pending).as_slice()),
            lsm::Order::Asc,
            usize::MAX,
            &mut |key, bytes| {
                let counter = key
                    .get(prefix.pending.len()..)
                    .and_then(|rest| <[u8; 8]>::try_from(rest).ok())
                    .map(u64::from_be_bytes);
                match (counter, Pending::decode(bytes)) {
                    (Some(counter), Ok(record)) => {
                        records.pending += usize::from(record.pending());
                        records.held.insert(counter, record);
                    }
                    (None, _) => failed = Some(corrupt("a record's key".to_owned())),
                    (_, Err(refusal)) => failed = Some(corrupt(refusal.to_string())),
                }
            },
        )?;
        failed.map_or(Ok(records), Err)
    }

    pub(crate) fn get(&self, counter: u64) -> Option<&Pending> {
        self.held.get(&counter)
    }

    /// Record `counter`, when it is pending.
    pub(crate) fn pending(&self, counter: u64) -> Option<&Pending> {
        self.held.get(&counter).filter(|record| record.pending())
    }

    /// How many records are pending.
    pub(crate) const fn count(&self) -> usize {
        self.pending
    }

    /// Every record held, pending or kept, oldest first.
    pub(crate) fn all(&self) -> impl DoubleEndedIterator<Item = (u64, &Pending)> {
        self.held.iter().map(|(counter, record)| (*counter, record))
    }

    /// Every record held past `counter`.
    pub(crate) fn after(&self, counter: u64) -> impl Iterator<Item = (u64, &Pending)> {
        self.held
            .range((Bound::Excluded(counter), Bound::Unbounded))
            .map(|(counter, record)| (*counter, record))
    }

    /// The counters of the pending records, oldest first.
    pub(crate) fn counters(&self) -> Vec<u64> {
        self.held
            .iter()
            .filter(|(_, record)| record.pending())
            .map(|(counter, _)| *counter)
            .collect()
    }

    /// Holds `record` as `counter`, staging its write.
    pub(crate) fn put(
        &mut self,
        prefix: &Prefix,
        staged: &mut Writes,
        counter: u64,
        record: Pending,
    ) {
        staged.put(Prefix::at(&prefix.pending, counter), record.encode());
        self.pending += usize::from(record.pending());
        if let Some(old) = self.held.insert(counter, record) {
            self.pending -= usize::from(old.pending());
        }
    }

    /// Changes record `counter` by `change`, staging its write: whether it was held.
    pub(crate) fn update(
        &mut self,
        prefix: &Prefix,
        staged: &mut Writes,
        counter: u64,
        change: &mut dyn FnMut(&mut Pending),
    ) -> bool {
        let Some(record) = self.held.get_mut(&counter) else {
            return false;
        };
        let was = record.pending();
        change(record);
        self.pending = self.pending - usize::from(was) + usize::from(record.pending());
        staged.put(Prefix::at(&prefix.pending, counter), record.encode());
        true
    }

    pub(crate) fn remove(
        &mut self,
        prefix: &Prefix,
        staged: &mut Writes,
        counter: u64,
    ) -> Option<Pending> {
        let record = self.held.remove(&counter)?;
        self.pending -= usize::from(record.pending());
        staged.delete(Prefix::at(&prefix.pending, counter));
        Some(record)
    }

    /// Drops every record.
    pub(crate) fn clear(&mut self, prefix: &Prefix, staged: &mut Writes) {
        if !self.held.is_empty() {
            staged.range(prefix.pending.clone(), Prefix::end(&prefix.pending));
        }
        self.held.clear();
        self.pending = 0;
    }
}
