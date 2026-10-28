use std::collections::{BTreeMap, BTreeSet};
use std::ops::{Bound, ControlFlow};

use sequence::{Entry, Writer};
use value::{Reader, Refusal, Writer as Bytes};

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

/// What a field's records of this replica come to, kept in its meta so that no operation walks
/// them for it: how many are pending, the newest pending one with its pin, and the oldest pending
/// one without a kept after-image.
///
/// A record's pin is the lowest of its base and the pins of the records pending when it was
/// authored, so among pending records pins never rise with their counters: the newest pending
/// record's pin is the lowest, the floor the replica's pin holds the field at.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Tally {
    pub(crate) pending: u64,
    pub(crate) newest: Option<(u64, u64)>,
    pub(crate) bare: Option<u64>,
}

impl Tally {
    pub(crate) fn write(&self, out: &mut Bytes) {
        out.u64(self.pending);
        out.option(self.newest.as_ref(), &mut |out, (counter, pin)| {
            out.u64(*counter);
            out.u64(*pin);
        });
        out.option(self.bare.as_ref(), &mut |out, counter| out.u64(*counter));
    }

    pub(crate) fn read(reader: &mut Reader<'_>) -> Result<Self, Refusal> {
        Ok(Self {
            pending: reader.u64()?,
            newest: reader.option(&mut |reader| Ok((reader.u64()?, reader.u64()?)))?,
            bare: reader.option(&mut |reader| reader.u64())?,
        })
    }
}

/// A field's records of this replica, each stored under its own key (`[FieldPending]…[counter]`)
/// and read only where an operation reaches it: a point read by counter, a seek to the next one,
/// or a walk of the span a step replays. What an operation read or wrote is held for the rest of
/// it, so it writes the records it changes and no other, and its tally stays exact without a walk.
#[derive(Default)]
pub(crate) struct Records {
    held: BTreeMap<u64, Pending>,
    /// Records this operation removed, which the store holds until its writes apply.
    gone: BTreeSet<u64>,
    /// Whether every record is held.
    whole: bool,
    tally: Tally,
}

/// Whether a record is pending, and pending with no after-image kept.
fn state(record: Option<&Pending>) -> (bool, bool) {
    record.map_or((false, false), |record| {
        (record.pending(), record.pending() && record.image.is_none())
    })
}

/// One end of a walk of the records, in the order it walks.
fn bounds(from: Bound<u64>, order: lsm::Order) -> (Bound<u64>, Bound<u64>) {
    match order {
        lsm::Order::Asc => (from, Bound::Unbounded),
        lsm::Order::Desc => (Bound::Unbounded, from),
    }
}

impl Records {
    pub(crate) fn new(tally: Tally) -> Self {
        Self {
            tally,
            ..Self::default()
        }
    }

    pub(crate) const fn tally(&self) -> Tally {
        self.tally
    }

    /// How many records are pending.
    pub(crate) const fn count(&self) -> u64 {
        self.tally.pending
    }

    /// The lowest pin of a pending record.
    pub(crate) fn floor(&self) -> Option<u64> {
        self.tally.newest.map(|(_, pin)| pin)
    }

    /// Holds the stored records within `range` this operation has not, the first `limit` of them
    /// in `order`: the counter of the last one the store holds there, removed or not.
    fn read(
        &mut self,
        (keys, prefix): (&Keys<'_>, &Prefix),
        (lower, upper): (Bound<u64>, Bound<u64>),
        order: lsm::Order,
        limit: usize,
    ) -> Result<Option<u64>, StorageError> {
        let at = |bound: Bound<u64>, end: bool| match bound {
            Bound::Included(counter) => Bound::Included(Prefix::at(&prefix.pending, counter)),
            Bound::Excluded(counter) => Bound::Excluded(Prefix::at(&prefix.pending, counter)),
            Bound::Unbounded if end => Bound::Excluded(Prefix::end(&prefix.pending)),
            Bound::Unbounded => Bound::Included(prefix.pending.clone()),
        };
        let (from, to) = (at(lower, false), at(upper, true));
        let mut failed = None;
        let mut last = None;
        let (held, gone) = (&mut self.held, &self.gone);
        keys.visit(
            from.as_ref().map(Vec::as_slice),
            to.as_ref().map(Vec::as_slice),
            order,
            limit,
            &mut |key, bytes| {
                let counter = key
                    .get(prefix.pending.len()..)
                    .and_then(|rest| <[u8; 8]>::try_from(rest).ok())
                    .map(u64::from_be_bytes);
                let Some(counter) = counter else {
                    failed = Some(corrupt("a record's key".to_owned()));
                    return ControlFlow::Break(());
                };
                last = Some(counter);
                if gone.contains(&counter) || held.contains_key(&counter) {
                    return ControlFlow::Continue(());
                }
                match Pending::decode(bytes) {
                    Ok(record) => {
                        held.insert(counter, record);
                        ControlFlow::Continue(())
                    }
                    Err(refusal) => {
                        failed = Some(corrupt(refusal.to_string()));
                        ControlFlow::Break(())
                    }
                }
            },
        )?;
        failed.map_or(Ok(last), Err)
    }

    /// Holds record `counter` when the store holds it: one point read.
    fn load(&mut self, keys: &Keys<'_>, prefix: &Prefix, counter: u64) -> Result<(), StorageError> {
        if self.whole || self.held.contains_key(&counter) || self.gone.contains(&counter) {
            return Ok(());
        }
        if let Some(bytes) = keys.read(&Prefix::at(&prefix.pending, counter))? {
            let record = Pending::decode(&bytes).map_err(|refusal| corrupt(refusal.to_string()))?;
            self.held.insert(counter, record);
        }
        Ok(())
    }

    /// The counter of the record next past `from` in `order`, held once found: a seek of the
    /// store for each record it passes that this operation removed.
    fn next(
        &mut self,
        (keys, prefix): (&Keys<'_>, &Prefix),
        mut from: Bound<u64>,
        order: lsm::Order,
    ) -> Result<Option<u64>, StorageError> {
        if !self.whole {
            while let Some(counter) = self.read((keys, prefix), bounds(from, order), order, 1)? {
                if !self.gone.contains(&counter) {
                    break;
                }
                from = Bound::Excluded(counter);
            }
        }
        let mut held = self.held.range(bounds(from, order));
        Ok(match order {
            lsm::Order::Asc => held.next(),
            lsm::Order::Desc => held.next_back(),
        }
        .map(|(counter, _)| *counter))
    }

    /// Record `counter`, when the field holds it, pending or kept.
    pub(crate) fn get(
        &mut self,
        keys: &Keys<'_>,
        prefix: &Prefix,
        counter: u64,
    ) -> Result<Option<&Pending>, StorageError> {
        self.load(keys, prefix, counter)?;
        Ok(self.held.get(&counter))
    }

    /// Record `counter`, when it is pending.
    pub(crate) fn pending(
        &mut self,
        keys: &Keys<'_>,
        prefix: &Prefix,
        counter: u64,
    ) -> Result<Option<&Pending>, StorageError> {
        Ok(self
            .get(keys, prefix, counter)?
            .filter(|record| record.pending()))
    }

    /// Every record, pending or kept, oldest first: a walk of all of them, for the steps that
    /// rewrite or replay them all.
    pub(crate) fn all(
        &mut self,
        keys: &Keys<'_>,
        prefix: &Prefix,
    ) -> Result<impl DoubleEndedIterator<Item = (u64, &Pending)>, StorageError> {
        self.whole(keys, prefix)?;
        Ok(self.held.iter().map(|(counter, record)| (*counter, record)))
    }

    /// Holds every record, which `held` then walks: a walk of all of them.
    pub(crate) fn whole(&mut self, keys: &Keys<'_>, prefix: &Prefix) -> Result<(), StorageError> {
        if !self.whole {
            self.read(
                (keys, prefix),
                (Bound::Unbounded, Bound::Unbounded),
                lsm::Order::Asc,
                usize::MAX,
            )?;
            self.whole = true;
        }
        Ok(())
    }

    /// The records from counter `from` through `through`, oldest first: a walk of that span.
    pub(crate) fn range(
        &mut self,
        keys: &Keys<'_>,
        prefix: &Prefix,
        from: u64,
        through: u64,
    ) -> Result<impl Iterator<Item = (u64, &Pending)>, StorageError> {
        let through = through.max(from);
        if !self.whole {
            self.read(
                (keys, prefix),
                (Bound::Included(from), Bound::Included(through)),
                lsm::Order::Asc,
                usize::MAX,
            )?;
        }
        Ok(self
            .held
            .range(from..=through)
            .map(|(counter, record)| (*counter, record)))
    }

    /// The records this operation holds, oldest first: every one once `all` walked them.
    pub(crate) fn held(&self) -> impl Iterator<Item = (u64, &Pending)> {
        self.held.iter().map(|(counter, record)| (*counter, record))
    }

    /// Record `counter` among those this operation holds, when it is pending.
    pub(crate) fn holding(&self, counter: u64) -> Option<&Pending> {
        self.held.get(&counter).filter(|record| record.pending())
    }

    /// The counters of the pending records, oldest first: a walk of all of them.
    pub(crate) fn counters(
        &mut self,
        keys: &Keys<'_>,
        prefix: &Prefix,
    ) -> Result<Vec<u64>, StorageError> {
        Ok(self
            .all(keys, prefix)?
            .filter(|(_, record)| record.pending())
            .map(|(counter, _)| counter)
            .collect())
    }

    /// Refuses pending record `counter`: it folds onto the overlay no more, and is kept while the
    /// after-image of a record pending beside it, within the newest counter held now, replays it.
    /// Answers whether it was pending.
    pub(crate) fn refuse(
        &mut self,
        (keys, prefix, staged): (&Keys<'_>, &Prefix, &mut Writes),
        counter: u64,
    ) -> Result<bool, StorageError> {
        if self.pending(keys, prefix, counter)?.is_none() {
            return Ok(false);
        }
        let bound = self
            .next((keys, prefix), Bound::Unbounded, lsm::Order::Desc)?
            .unwrap_or(counter);
        self.update((keys, prefix, staged), counter, &mut |held| {
            held.refused = Some(bound);
            held.image = None;
        })
    }

    /// Drops the oldest records while no pending record's after-image replays them: one placed
    /// at or before the version the next pending record without a kept image was authored on
    /// (the versions records were authored on only rise with their counters), and one refused
    /// with no such record from it through its bound. It stops at the first that stays, so a
    /// prune costs what it drops: a record past one that stays goes once that one has.
    pub(crate) fn prune(
        &mut self,
        (keys, prefix, staged): (&Keys<'_>, &Prefix, &mut Writes),
    ) -> Result<(), StorageError> {
        // Each record dropped is the oldest, so the next walk starts past it rather than seeking
        // again past every record this operation dropped.
        let mut from = Bound::Unbounded;
        while let Some(counter) = self.next((keys, prefix), from, lsm::Order::Asc)? {
            // Every other record is past the oldest, so the oldest pending record without a kept
            // image past it is the tally's, unless that is the oldest itself, which stays.
            let next = self.tally.bare.filter(|next| *next > counter);
            let authored = match next {
                Some(next) => self.get(keys, prefix, next)?.map(|next| next.authored),
                None => None,
            };
            let Some(held) = self.held.get(&counter) else {
                return Ok(());
            };
            let gone = match (held.settled, held.refused) {
                (_, Some(bound)) => next.is_none_or(|next| next > bound),
                (Some(settled), None) => authored.is_none_or(|authored| settled <= authored),
                (None, None) => false,
            };
            if !gone {
                return Ok(());
            }
            self.remove((keys, prefix, staged), counter)?;
            from = Bound::Excluded(counter);
        }
        Ok(())
    }

    /// Whether every entry of `entries` past `seq` is one of `writer`'s records pending here:
    /// a page that may leave what the overlay renders as it stands.
    pub(crate) fn echoes(
        &mut self,
        (keys, prefix): (&Keys<'_>, &Prefix),
        writer: Option<Writer>,
        entries: &[Entry],
        seq: u64,
    ) -> Result<bool, StorageError> {
        let Some(writer) = writer else {
            return Ok(false);
        };
        for entry in entries.iter().filter(|entry| entry.seq > seq) {
            if entry.writer != writer || self.pending(keys, prefix, entry.counter)?.is_none() {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Holds `record` as `counter`, staging its write.
    pub(crate) fn put(
        &mut self,
        (keys, prefix, staged): (&Keys<'_>, &Prefix, &mut Writes),
        counter: u64,
        record: Pending,
    ) -> Result<(), StorageError> {
        self.load(keys, prefix, counter)?;
        staged.put(Prefix::at(&prefix.pending, counter), record.encode());
        self.gone.remove(&counter);
        let was = state(self.held.insert(counter, record).as_ref());
        self.moved((keys, prefix), counter, was)
    }

    /// Changes record `counter` by `change`, staging its write: whether it was held.
    pub(crate) fn update(
        &mut self,
        (keys, prefix, staged): (&Keys<'_>, &Prefix, &mut Writes),
        counter: u64,
        change: &mut dyn FnMut(&mut Pending),
    ) -> Result<bool, StorageError> {
        self.load(keys, prefix, counter)?;
        let Some(record) = self.held.get_mut(&counter) else {
            return Ok(false);
        };
        let was = state(Some(record));
        change(record);
        staged.put(Prefix::at(&prefix.pending, counter), record.encode());
        self.moved((keys, prefix), counter, was)?;
        Ok(true)
    }

    pub(crate) fn remove(
        &mut self,
        (keys, prefix, staged): (&Keys<'_>, &Prefix, &mut Writes),
        counter: u64,
    ) -> Result<Option<Pending>, StorageError> {
        self.load(keys, prefix, counter)?;
        let Some(record) = self.held.remove(&counter) else {
            return Ok(None);
        };
        self.gone.insert(counter);
        staged.delete(Prefix::at(&prefix.pending, counter));
        self.moved((keys, prefix), counter, state(Some(&record)))?;
        Ok(Some(record))
    }

    /// Keeps the tally exact once record `counter` changed from what `was` says to what is held
    /// now. A
    /// walk runs only when the newest or the oldest bare pending record is the one that left,
    /// over records that are no longer either: the newest moves back over refused records, the
    /// oldest bare one forward over records that settled or keep their image, each passed once
    /// before it leaves or the next record is authored past it.
    fn moved(
        &mut self,
        (keys, prefix): (&Keys<'_>, &Prefix),
        counter: u64,
        (was, was_bare): (bool, bool),
    ) -> Result<(), StorageError> {
        let new = self.held.get(&counter);
        let (now, now_bare) = state(new);
        let pin = new.map(|record| record.pin);
        match (was, now) {
            (false, true) => self.tally.pending += 1,
            (true, false) => self.tally.pending -= 1,
            _ => {}
        }
        match (now, self.tally.newest) {
            (true, newest) if newest.is_none_or(|(newest, _)| counter >= newest) => {
                self.tally.newest = pin.map(|pin| (counter, pin));
            }
            (false, Some((newest, _))) if newest == counter => {
                self.tally.newest = None;
                let mut from = Bound::Excluded(counter);
                while self.tally.pending > 0 {
                    let Some(at) = self.next((keys, prefix), from, lsm::Order::Desc)? else {
                        break;
                    };
                    if let Some(record) = self.held.get(&at).filter(|it| it.pending()) {
                        self.tally.newest = Some((at, record.pin));
                        break;
                    }
                    from = Bound::Excluded(at);
                }
            }
            _ => {}
        }
        if now_bare && self.tally.bare.is_none_or(|first| counter < first) {
            self.tally.bare = Some(counter);
        }
        if was_bare && !now_bare && self.tally.bare == Some(counter) {
            self.tally.bare = None;
            let mut from = Bound::Excluded(counter);
            while self.tally.pending > 0 {
                let Some(at) = self.next((keys, prefix), from, lsm::Order::Asc)? else {
                    break;
                };
                if state(self.held.get(&at)).1 {
                    self.tally.bare = Some(at);
                    break;
                }
                from = Bound::Excluded(at);
            }
        }
        Ok(())
    }
}
