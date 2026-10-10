use std::collections::BTreeMap;
use std::ops::Bound;

use crate::frame::Op;

/// Deleted key ranges `[lower, upper)`, disjoint and coalesced.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Ranges(BTreeMap<Box<[u8]>, Box<[u8]>>);

impl Ranges {
    pub(crate) fn insert(&mut self, lower: Box<[u8]>, upper: Box<[u8]>) {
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
                start = start.min(held);
                end = end.max(held_end);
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

    /// Whether a range holds `key`, and the boundary a walk from `key` in its direction crosses
    /// next, where that answer changes: ascending, a key at or past it; descending, a key below
    /// it.
    pub(crate) fn edge(&self, key: &[u8], descending: bool) -> (bool, Option<&[u8]>) {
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

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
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

/// Writes and deletions at one level of recency: the transaction overlay, which holds values, or
/// the memtable, which holds where in the log each value sits. Every point entry is newer than any
/// of the layer's ranges that covers it, since a range deletion drops the points it covers. Keys
/// and values are boxed at their length, so a layer keeps none of a writer's spare capacity.
pub(crate) struct Layer<V = Box<[u8]>> {
    pub(crate) points: BTreeMap<Box<[u8]>, Option<V>>,
    pub(crate) ranges: Ranges,
}

impl<V> Default for Layer<V> {
    fn default() -> Self {
        Self {
            points: BTreeMap::new(),
            ranges: Ranges::default(),
        }
    }
}

impl<V: Clone> Layer<V> {
    pub(crate) fn write(&mut self, key: Box<[u8]>, value: V) {
        self.points.insert(key, Some(value));
    }

    pub(crate) fn delete(&mut self, key: Box<[u8]>) {
        self.points.insert(key, None);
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
            self.points.remove(&key);
        }
        self.ranges.insert(lower, upper);
    }

    /// What the layer holds for `key`: `Some(None)` when it deletes it, `None` when it says
    /// nothing.
    #[expect(
        clippy::option_option,
        reason = "a layer that deletes a key and one that says nothing of it differ"
    )]
    pub(crate) fn read(&self, key: &[u8]) -> Option<Option<V>> {
        if let Some(value) = self.points.get(key) {
            return Some(value.clone());
        }
        self.ranges.covers(key).then_some(None)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.points.is_empty() && self.ranges.is_empty()
    }
}

impl Layer {
    /// The layer as operations that rebuild it: its ranges, then its points.
    pub(crate) fn into_ops(self) -> Vec<Op> {
        self.ranges
            .0
            .into_iter()
            .map(|(lower, upper)| Op::Range(lower, upper))
            .chain(self.points.into_iter().map(|(key, value)| match value {
                Some(value) => Op::Write(key, value),
                None => Op::Delete(key),
            }))
            .collect()
    }
}
