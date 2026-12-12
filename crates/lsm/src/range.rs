use std::collections::BTreeMap;
use std::ops::Bound;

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
    /// docs/spec/storage/lsm.yaml, Merged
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
