use std::collections::BTreeMap;
use std::ops::Bound;

use crate::frame::Op;

/// Deleted key ranges `[lower, upper)`, disjoint and coalesced.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Ranges(BTreeMap<Box<[u8]>, Box<[u8]>>);

impl Ranges {
    pub(crate) fn insert(&mut self, lower: Box<[u8]>, upper: Box<[u8]>) {
        self.join(lower, upper, None);
    }

    /// Inserts `[lower, upper)`, noting in `joined` each range it coalesced and took out.
    fn join(&mut self, lower: Box<[u8]>, upper: Box<[u8]>, mut joined: Option<&mut Vec<Bounds>>) {
        if lower >= upper {
            return;
        }
        let mut start = lower;
        let mut end = upper;
        let before = self
            .0
            .range::<[u8], _>((Bound::Unbounded, Bound::Included(&*start)))
            .next_back()
            .filter(|(_, held)| **held >= start)
            .map(|(held, _)| held.clone());
        let touching: Vec<Box<[u8]>> = before
            .into_iter()
            .chain(
                self.0
                    .range::<[u8], _>((Bound::Included(&*start), Bound::Included(&*end)))
                    .map(|(held, _)| held.clone()),
            )
            .collect();
        for held in touching {
            if let Some(held_end) = self.0.remove(&held) {
                if let Some(joined) = joined.as_deref_mut() {
                    start = start.min(held.clone());
                    end = end.max(held_end.clone());
                    joined.push((held, held_end));
                } else {
                    start = start.min(held);
                    end = end.max(held_end);
                }
            }
        }
        self.0.insert(start, end);
    }

    pub(crate) fn covers(&self, key: &[u8]) -> bool {
        self.0
            .range::<[u8], _>((Bound::Unbounded, Bound::Included(key)))
            .next_back()
            .is_some_and(|(_, upper)| key < &**upper)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn into_inner(self) -> BTreeMap<Box<[u8]>, Box<[u8]>> {
        self.0
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (&[u8], &[u8])> {
        self.0.iter().map(|(lower, upper)| (&**lower, &**upper))
    }

    pub(crate) fn extend(&mut self, other: &Self) {
        for (lower, upper) in other.iter() {
            self.insert(lower.into(), upper.into());
        }
    }
}

/// Disjoint deleted key ranges a merge sweeps as it walks.
pub(crate) trait Shadow {
    /// Whether a range holds `key`, and the boundary a walk from `key` in its direction crosses
    /// next, where that answer changes: ascending, a key at or past it; descending, a key below
    /// it.
    fn edge(&self, key: &[u8], descending: bool) -> (bool, Option<&[u8]>);
}

impl Shadow for Ranges {
    fn edge(&self, key: &[u8], descending: bool) -> (bool, Option<&[u8]>) {
        let below = self
            .0
            .range::<[u8], _>((Bound::Unbounded, Bound::Included(key)))
            .next_back();
        match below {
            Some((lower, upper)) if key < &**upper => {
                (true, Some(if descending { lower } else { upper }))
            }
            Some((_, upper)) if descending => (false, Some(upper)),
            _ if descending => (false, None),
            _ => (
                false,
                self.0
                    .range::<[u8], _>((Bound::Excluded(key), Bound::Unbounded))
                    .next()
                    .map(|(lower, _)| &**lower),
            ),
        }
    }
}

/// A transaction's writes and deletions over the engine. Every point entry is newer than any of
/// the layer's ranges that covers it, since a range deletion drops the points it covers. Keys
/// and values are boxed at their length, so a layer keeps none of a writer's spare capacity.
#[derive(Default)]
pub(crate) struct Layer {
    pub(crate) points: BTreeMap<Box<[u8]>, Option<Box<[u8]>>>,
    pub(crate) ranges: Ranges,
    /// docs/spec/storage/durability.md, Savepoint: what each write staged under an open savepoint
    /// replaced, newest last, and the keys those entries name, end to end, so a staged write
    /// copies its key into room the transaction keeps rather than into an allocation of its own.
    undo: Vec<Undo>,
    keys: Vec<u8>,
    /// Whether an open savepoint takes back by the undo log: one opened over an empty layer takes
    /// back by clearing it, so the writes staged under it note nothing.
    noting: bool,
}

/// docs/spec/storage/durability.md, Savepoint: where a transaction stood when it was opened.
#[derive(Debug, Clone, Copy)]
pub struct Savepoint {
    /// Where it begins in the undo log, or `None` when the layer was empty.
    at: Option<usize>,
    /// Whether the savepoint around it notes writes.
    noting: bool,
}

/// A range's lower and upper bounds.
type Bounds = (Box<[u8]>, Box<[u8]>);

/// Where a key lies in the undo log's keys.
type Span = (usize, usize);

/// What one staged write replaced in its layer.
enum Undo {
    /// A point the layer did not hold.
    Absent(Span),
    /// A point's entry before the write: a deletion or a value.
    Point(Span, Option<Box<[u8]>>),
    /// A range inserted from `lower`, and the ranges it coalesced and took out.
    Range(Span, Vec<Bounds>),
}

impl Layer {
    pub(crate) fn write(&mut self, key: Box<[u8]>, value: Box<[u8]>) {
        self.stage(key, Some(value));
    }

    pub(crate) fn delete(&mut self, key: Box<[u8]>) {
        self.stage(key, None);
    }

    fn stage(&mut self, key: Box<[u8]>, value: Option<Box<[u8]>>) {
        if !self.noting {
            self.points.insert(key, value);
            return;
        }
        let span = self.note(&key);
        let undo = match self.points.insert(key, value) {
            Some(before) => Undo::Point(span, before),
            None => Undo::Absent(span),
        };
        self.undo.push(undo);
    }

    fn note(&mut self, key: &[u8]) -> Span {
        let start = self.keys.len();
        self.keys.extend_from_slice(key);
        (start, self.keys.len())
    }

    pub(crate) fn delete_range(&mut self, lower: Box<[u8]>, upper: Box<[u8]>) {
        if lower >= upper {
            return;
        }
        let covered: Vec<Box<[u8]>> = self
            .points
            .range::<[u8], _>((Bound::Included(&*lower), Bound::Excluded(&*upper)))
            .map(|(key, _)| key.clone())
            .collect();
        for key in covered {
            if let Some(before) = self.points.remove(&key)
                && self.noting
            {
                let span = self.note(&key);
                self.undo.push(Undo::Point(span, before));
            }
        }
        if !self.noting {
            self.ranges.insert(lower, upper);
            return;
        }
        let mut joined = Vec::new();
        let span = self.note(&lower);
        self.ranges.join(lower, upper, Some(&mut joined));
        self.undo.push(Undo::Range(span, joined));
    }

    /// docs/spec/storage/durability.md, Savepoint: opens a savepoint over what the layer stages
    /// next.
    pub(crate) fn savepoint(&mut self) -> Savepoint {
        let at = (!self.is_empty()).then_some(self.undo.len());
        let savepoint = Savepoint {
            at,
            noting: self.noting,
        };
        self.noting |= at.is_some();
        savepoint
    }

    /// Takes back every write staged since `savepoint`, and closes it.
    pub(crate) fn rollback_to(&mut self, savepoint: Savepoint) {
        let Some(mark) = savepoint.at else {
            self.points.clear();
            self.ranges.0.clear();
            return self.close(savepoint);
        };
        while self.undo.len() > mark {
            match self.undo.pop() {
                Some(Undo::Point((start, end), before)) => {
                    self.points
                        .insert(Box::from(&self.keys[start..end]), before);
                }
                Some(Undo::Absent((start, end))) => {
                    self.points.remove(&self.keys[start..end]);
                }
                Some(Undo::Range((start, end), joined)) => {
                    let lower = &self.keys[start..end];
                    let first = joined
                        .iter()
                        .map(|(lower, _)| &**lower)
                        .fold(lower, |first, lower| first.min(lower));
                    self.ranges.0.remove(first);
                    self.ranges.0.extend(joined);
                }
                None => break,
            }
        }
        self.close(savepoint);
    }

    /// Keeps every write staged since `savepoint`, and closes it: a savepoint around it still
    /// takes them back.
    pub(crate) fn release(&mut self, savepoint: Savepoint) {
        self.close(savepoint);
    }

    /// The undo log's room is kept for the transaction's next savepoint, and freed with it.
    fn close(&mut self, savepoint: Savepoint) {
        self.noting = savepoint.noting;
        if !self.noting {
            self.undo.clear();
            self.keys.clear();
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.points.is_empty() && self.ranges.is_empty()
    }

    /// The layer as operations that rebuild it: its ranges, then its points.
    pub(crate) fn ops(&self) -> impl Iterator<Item = Op<'_>> {
        self.ranges
            .0
            .iter()
            .map(|(lower, upper)| Op::Range(lower, upper))
            .chain(self.points.iter().map(|(key, value)| match value {
                Some(value) => Op::Write(key, value),
                None => Op::Delete(key),
            }))
    }
}
