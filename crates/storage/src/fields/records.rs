use std::collections::BTreeMap;
use std::ops::Bound;

use super::meta::Pending;
use super::prefix::Prefix;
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
    /// The pending records' pins, each with how many hold it, so the lowest is read without a
    /// scan of the records.
    pins: BTreeMap<u64, u32>,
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
                        records.hold(&record, true);
                        records.held.insert(counter, record);
                    }
                    (None, _) => failed = Some(corrupt("a record's key".to_owned())),
                    (_, Err(refusal)) => failed = Some(corrupt(refusal.to_string())),
                }
            },
        )?;
        failed.map_or(Ok(records), Err)
    }

    /// Record `counter`, when it is pending.
    pub(crate) fn pending(&self, counter: u64) -> Option<&Pending> {
        self.held.get(&counter).filter(|record| record.pending())
    }

    /// How many records are pending.
    pub(crate) const fn count(&self) -> usize {
        self.pending
    }

    /// The lowest pin of a pending record.
    pub(crate) fn floor(&self) -> Option<u64> {
        self.pins.first_key_value().map(|(pin, _)| *pin)
    }

    fn hold(&mut self, record: &Pending, add: bool) {
        if !record.pending() {
            return;
        }
        if add {
            self.pending += 1;
            *self.pins.entry(record.pin).or_default() += 1;
        } else {
            self.pending -= 1;
            if let Some(count) = self.pins.get_mut(&record.pin) {
                *count -= 1;
                if *count == 0 {
                    self.pins.remove(&record.pin);
                }
            }
        }
    }

    /// Every record held, pending or kept, oldest first.
    pub(crate) fn all(&self) -> impl DoubleEndedIterator<Item = (u64, &Pending)> {
        self.held.iter().map(|(counter, record)| (*counter, record))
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
        self.hold(&record, true);
        if let Some(old) = self.held.insert(counter, record) {
            self.hold(&old, false);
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
        let Some(mut record) = self.held.remove(&counter) else {
            return false;
        };
        self.hold(&record, false);
        change(&mut record);
        self.hold(&record, true);
        staged.put(Prefix::at(&prefix.pending, counter), record.encode());
        self.held.insert(counter, record);
        true
    }

    pub(crate) fn remove(
        &mut self,
        prefix: &Prefix,
        staged: &mut Writes,
        counter: u64,
    ) -> Option<Pending> {
        let record = self.held.remove(&counter)?;
        self.hold(&record, false);
        staged.delete(Prefix::at(&prefix.pending, counter));
        Some(record)
    }
}
