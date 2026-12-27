use std::collections::BTreeMap;
use std::ops::Bound;

use crate::merge::walked;

/// docs/spec/storage/lsm.yaml, Merged
pub(crate) type Bounds = (Box<[u8]>, Box<[u8]>);

/// docs/spec/storage/lsm.yaml, Merged
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Ranges(BTreeMap<Box<[u8]>, Box<[u8]>>);

impl Ranges {
    pub(crate) fn insert(&mut self, lower: Box<[u8]>, upper: Box<[u8]>) {
        self.join(lower, upper, None);
    }

    /// docs/spec/storage/lsm.yaml, Merged
    pub(crate) fn join(
        &mut self,
        lower: Box<[u8]>,
        upper: Box<[u8]>,
        mut joined: Option<&mut Vec<Bounds>>,
    ) {
        if lower >= upper {
            return;
        }
        let (mut start, mut end) = (lower, upper);
        // The held ranges neither overlap nor abut, so those `start..end` touches are the run of
        // them that ends at the last one starting by `end`.
        while let Some(held) = self
            .below(&end)
            .filter(|&(_, held_end)| held_end >= &*start)
            .map(|(held, _)| Box::<[u8]>::from(held))
            && let Some((held, held_end)) = self.0.remove_entry(&held)
        {
            if let Some(joined) = joined.as_deref_mut() {
                joined.push((held.clone(), held_end.clone()));
            }
            start = start.min(held);
            end = end.max(held_end);
        }
        self.0.insert(start, end);
    }

    pub(crate) fn covers(&self, key: &[u8]) -> bool {
        self.below(key).is_some_and(|(_, upper)| key < upper)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// docs/spec/storage/lsm.yaml, Buried
    pub(crate) fn from<'a>(&'a self, key: &'a [u8]) -> Option<&'a [u8]> {
        if self.covers(key) {
            return Some(key);
        }
        self.0
            .range::<[u8], _>((Bound::Included(key), Bound::Unbounded))
            .next()
            .map(|(lower, _)| &**lower)
    }

    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }

    /// docs/spec/storage/lsm.yaml, Merged
    pub(crate) fn unjoin(&mut self, lower: &[u8], joined: Vec<Bounds>) {
        let first = joined
            .iter()
            .map(|(lower, _)| &**lower)
            .fold(lower, |first, lower| first.min(lower));
        self.0.remove(first);
        self.0.extend(joined);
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

/// docs/spec/storage/lsm.yaml, Merged
pub(crate) trait Shadow {
    /// The range starting last at or before `key`.
    fn below(&self, key: &[u8]) -> Option<(&[u8], &[u8])>;

    /// The lower bound of the first range starting after `key`.
    fn above(&self, key: &[u8]) -> Option<&[u8]>;

    /// Whether a range holds `key`, and the next boundary past it in the walk's direction.
    ///
    /// docs/spec/storage/lsm.yaml, Merged
    fn edge(&self, key: &[u8], descending: bool) -> (bool, Option<&[u8]>) {
        let below = self.below(key);
        match below.filter(|&(_, upper)| key < upper) {
            Some((lower, upper)) => (true, Some(walked(descending, (upper, lower)).0)),
            None if descending => (false, below.map(|(_, upper)| upper)),
            None => (false, self.above(key)),
        }
    }
}

impl Shadow for Ranges {
    fn below(&self, key: &[u8]) -> Option<(&[u8], &[u8])> {
        self.0
            .range::<[u8], _>((Bound::Unbounded, Bound::Included(key)))
            .next_back()
            .map(|(lower, upper)| (&**lower, &**upper))
    }

    fn above(&self, key: &[u8]) -> Option<&[u8]> {
        self.0
            .range::<[u8], _>((Bound::Excluded(key), Bound::Unbounded))
            .next()
            .map(|(lower, _)| &**lower)
    }
}
