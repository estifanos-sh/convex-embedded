use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound;

use sequence::{Entry, Writer};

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
    /// The pending records without a kept after-image, which a replay renders.
    unimaged: BTreeSet<u64>,
    /// The bytes the records encode to: what holding them costs.
    bytes: usize,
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
                        records.hold(counter, &record, true);
                        records.bytes += record.encode().len();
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

    /// What the records hold, in the bytes they encode to.
    pub(crate) const fn weight(&self) -> usize {
        self.bytes
    }

    /// How many records are pending.
    pub(crate) const fn count(&self) -> usize {
        self.pending
    }

    /// The lowest pin of a pending record.
    pub(crate) fn floor(&self) -> Option<u64> {
        self.pins.first_key_value().map(|(pin, _)| *pin)
    }

    fn hold(&mut self, counter: u64, record: &Pending, add: bool) {
        if !record.pending() {
            return;
        }
        if record.image.is_none() {
            if add {
                self.unimaged.insert(counter);
            } else {
                self.unimaged.remove(&counter);
            }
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

    /// The records held from counter `from` through `through`, oldest first.
    pub(crate) fn range(&self, from: u64, through: u64) -> impl Iterator<Item = (u64, &Pending)> {
        self.held
            .range(from..=through)
            .map(|(counter, record)| (*counter, record))
    }

    /// The newest record's counter.
    pub(crate) fn last(&self) -> Option<u64> {
        self.held.last_key_value().map(|(counter, _)| *counter)
    }

    /// Refuses pending record `counter`: it folds onto the overlay no more, and is kept while the
    /// after-image of a record pending beside it, within the newest counter held now, replays it.
    /// Answers whether it was pending.
    pub(crate) fn refuse(&mut self, prefix: &Prefix, staged: &mut Writes, counter: u64) -> bool {
        if self.pending(counter).is_none() {
            return false;
        }
        let bound = self.last().unwrap_or(counter);
        self.update(prefix, staged, counter, &mut |held| {
            held.refused = Some(bound);
            held.image = None;
        })
    }

    /// Drops the oldest records while no pending record's after-image replays them: one placed
    /// at or before the version the next pending record without a kept image was authored on
    /// (the versions records were authored on only rise with their counters), and one refused
    /// with no such record from it through its bound. It stops at the first that stays, so a
    /// prune costs what it drops: a record past one that stays goes once that one has.
    pub(crate) fn prune(&mut self, prefix: &Prefix, staged: &mut Writes) {
        while let Some((&counter, held)) = self.held.first_key_value() {
            let next = self.unimaged.range(counter + 1..).next().copied();
            let gone = match (held.settled, held.refused) {
                (_, Some(bound)) => next.is_none_or(|next| next > bound),
                (Some(settled), None) => next
                    .and_then(|next| self.held.get(&next))
                    .is_none_or(|next| settled <= next.authored),
                (None, None) => false,
            };
            if !gone {
                return;
            }
            self.remove(prefix, staged, counter);
        }
    }

    /// Whether every entry of `entries` past `seq` is one of `writer`'s records pending here:
    /// a page that may leave what the overlay renders as it stands.
    pub(crate) fn echoes(&self, writer: Option<Writer>, entries: &[Entry], seq: u64) -> bool {
        writer.is_some_and(|writer| {
            entries
                .iter()
                .filter(|entry| entry.seq > seq)
                .all(|entry| entry.writer == writer && self.pending(entry.counter).is_some())
        })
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
        if let Some(old) = self.held.remove(&counter) {
            self.hold(counter, &old, false);
            self.bytes -= old.encode().len();
        }
        self.hold(counter, &record, true);
        self.bytes += record.encode().len();
        self.held.insert(counter, record);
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
        self.hold(counter, &record, false);
        self.bytes -= record.encode().len();
        change(&mut record);
        self.hold(counter, &record, true);
        self.bytes += record.encode().len();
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
        self.hold(counter, &record, false);
        self.bytes -= record.encode().len();
        staged.delete(Prefix::at(&prefix.pending, counter));
        Some(record)
    }
}
