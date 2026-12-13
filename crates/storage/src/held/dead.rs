//! docs/spec/principles.yaml, Cost

use std::collections::{BTreeMap, BTreeSet};

use super::Arrived;
use super::view::Handle;

type Removal = (u64, Option<u32>);

/// docs/spec/principles.yaml, Cost
#[derive(Clone, Debug)]
struct Stretch {
    len: u32,
    least: Removal,
    more: Vec<Removal>,
}

/// docs/spec/principles.yaml, Cost
#[derive(Clone, Debug, Default)]
pub struct Dead {
    stretches: BTreeMap<Handle, Stretch>,
    least: BTreeSet<(u64, Handle)>,
}

/// docs/spec/principles.yaml, Cost
fn least(removal: &Removal) -> u64 {
    #[cfg(feature = "counters")]
    crate::GAPS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    removal.0
}

impl Dead {
    #[must_use]
    pub fn len(&self) -> usize {
        self.stretches
            .values()
            .map(|stretch| stretch.len as usize)
            .sum()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.stretches.is_empty()
    }

    fn at(&self, handle: Handle) -> Option<(Handle, &Stretch)> {
        self.stretches
            .range(..=handle)
            .next_back()
            .filter(|(first, stretch)| handle - **first < stretch.len)
            .map(|(first, stretch)| (*first, stretch))
    }

    #[must_use]
    pub fn contains_key(&self, handle: Handle) -> bool {
        self.at(handle).is_some()
    }

    fn split(&mut self, at: Handle) {
        let Some((first, stretch)) = self.at(at) else {
            return;
        };
        if first == at {
            return;
        }
        let right = Stretch {
            len: stretch.len - (at - first),
            least: stretch.least,
            more: stretch.more.clone(),
        };
        self.least.insert((least(&right.least), at));
        self.stretches.insert(at, right);
        if let Some(left) = self.stretches.get_mut(&first) {
            left.len = at - first;
        }
    }

    fn place(&mut self, first: Handle, len: u32, removal: Removal) {
        let alone = |stretch: &Stretch| stretch.least == removal && stretch.more.is_empty();
        let (mut first, mut len) = (first, len);
        if let Some((before, stretch)) = self.at(first.wrapping_sub(1))
            && first > 0
            && alone(stretch)
        {
            len += first - before;
            first = before;
            self.stretches.remove(&before);
            self.least.remove(&(least(&removal), before));
        }
        if let Some(after) = self.stretches.get(&(first + len))
            && alone(after)
        {
            let at = first + len;
            len += after.len;
            self.stretches.remove(&at);
            self.least.remove(&(least(&removal), at));
        }
        self.least.insert((least(&removal), first));
        self.stretches.insert(
            first,
            Stretch {
                len,
                least: removal,
                more: Vec::new(),
            },
        );
    }

    pub fn insert(&mut self, first: Handle, len: u32, removal: Removal) {
        self.remove(first, len);
        self.place(first, len, removal);
    }

    pub fn first(&mut self, first: Handle, len: u32, removal: Removal) {
        let end = first + len;
        let mut at = first;
        while at < end {
            if let Some((from, stretch)) = self.at(at) {
                at = from + stretch.len;
                continue;
            }
            let next = self
                .stretches
                .range(at..end)
                .next()
                .map_or(end, |(from, _)| *from);
            self.place(at, next - at, removal);
            at = next;
        }
    }

    pub fn push(&mut self, first: Handle, len: u32, removal: Removal) {
        let end = first + len;
        self.split(first);
        self.split(end);
        let Self {
            stretches,
            least: by,
        } = self;
        for (at, stretch) in stretches.range_mut(first..end) {
            let was = least(&stretch.least);
            if removal.0 < was {
                let held = std::mem::replace(&mut stretch.least, removal);
                stretch.more.push(held);
                by.remove(&(was, *at));
                by.insert((removal.0, *at));
            } else {
                stretch.more.push(removal);
            }
        }
    }

    pub fn remove(&mut self, first: Handle, len: u32) {
        let end = first + len;
        self.split(first);
        self.split(end);
        while let Some((&at, _)) = self.stretches.range(first..end).next() {
            if let Some(stretch) = self.stretches.remove(&at) {
                self.least.remove(&(least(&stretch.least), at));
            }
        }
    }

    pub fn retain(&mut self, keep: &mut dyn FnMut(&Handle) -> bool) {
        let stretches = std::mem::take(&mut self.stretches);
        self.least.clear();
        for (first, stretch) in stretches {
            let mut kept: Option<Handle> = None;
            for handle in first..=first + stretch.len {
                let keeps = handle < first + stretch.len && keep(&handle);
                match (kept, keeps) {
                    (None, true) => kept = Some(handle),
                    (Some(from), false) => {
                        self.least.insert((least(&stretch.least), from));
                        self.stretches.insert(
                            from,
                            Stretch {
                                len: handle - from,
                                least: stretch.least,
                                more: stretch.more.clone(),
                            },
                        );
                        kept = None;
                    }
                    _ => {}
                }
            }
        }
    }

    fn cells<'a>(
        &'a self,
        by: impl Iterator<Item = Handle> + 'a,
    ) -> impl Iterator<Item = Handle> + 'a {
        by.flat_map(|first| {
            let len = self
                .stretches
                .get(&first)
                .map_or_default(|stretch| stretch.len);
            first..first + len
        })
    }

    pub fn past(&self, version: u64) -> impl Iterator<Item = Handle> + '_ {
        self.cells(
            self.least
                .range((version.saturating_add(1), 0)..)
                .map(|(_, first)| *first),
        )
    }

    pub fn removals(&self, handle: Handle) -> impl Iterator<Item = &Removal> + '_ {
        self.at(handle)
            .into_iter()
            .flat_map(|(_, stretch)| std::iter::once(&stretch.least).chain(&stretch.more))
    }

    pub fn through(&self, floor: u64) -> impl Iterator<Item = (Handle, u32)> + '_ {
        self.least
            .range(..=(floor, Handle::MAX))
            .filter_map(|(_, first)| Some((*first, self.stretches.get(first)?.len)))
    }
}

/// docs/spec/mutations/revisions.yaml, Shown
#[derive(Clone, Debug, Default)]
pub struct Arrivals {
    by: BTreeMap<u64, Arrived>,
    pins: Pins,
}

/// docs/spec/principles.yaml, Cost
#[derive(Clone, Debug, Default)]
struct Pins(BTreeMap<Handle, u32>);

impl Pins {
    fn count(&self, handle: Handle) -> u32 {
        self.0
            .range(..=handle)
            .next_back()
            .map_or_default(|(_, count)| *count)
    }

    fn split(&mut self, at: Handle) {
        if !self.0.contains_key(&at) {
            let count = self.count(at);
            self.0.insert(at, count);
        }
    }

    fn merge(&mut self, at: Handle) {
        let Some(&count) = self.0.get(&at) else {
            return;
        };
        let before = self
            .0
            .range(..at)
            .next_back()
            .map_or_default(|(_, count)| *count);
        if count == before {
            self.0.remove(&at);
        }
    }

    fn add(&mut self, first: Handle, len: u32, pin: bool) {
        if len == 0 {
            return;
        }
        let end = first + len;
        self.split(first);
        self.split(end);
        for (_, count) in self.0.range_mut(first..end) {
            *count = if pin {
                *count + 1
            } else {
                count.saturating_sub(1)
            };
        }
        self.merge(end);
        self.merge(first);
    }

    /// docs/spec/fields/held.yaml, Gap
    fn unpinned(&self, first: Handle, len: u32) -> impl Iterator<Item = (Handle, u32)> + '_ {
        let end = first + len;
        let inside = (first + 1).min(end)..end;
        let starts = std::iter::once((first, self.count(first))).chain(
            self.0
                .range(inside.clone())
                .map(|(at, count)| (*at, *count)),
        );
        let ends = self
            .0
            .range(inside)
            .map(|(at, _)| *at)
            .chain(std::iter::once(end));
        starts
            .zip(ends)
            .filter(move |((_, count), next)| *count == 0 && *next > first)
            .map(|((at, _), next)| (at, next - at))
    }
}

impl Arrivals {
    pub fn insert(&mut self, sequence: u64, arrived: Arrived) {
        if let Some(was) = self.by.remove(&sequence) {
            self.unpin(&was);
        }
        for (handle, len) in &arrived.hid {
            self.pins.add(*handle, *len, true);
        }
        self.by.insert(sequence, arrived);
    }

    fn unpin(&mut self, arrived: &Arrived) {
        for (handle, len) in &arrived.hid {
            self.pins.add(*handle, *len, false);
        }
    }

    pub fn leave(&mut self, through: Option<u64>) -> Vec<u64> {
        let kept = match through {
            Some(through) => self.by.split_off(&(through.saturating_add(1))),
            None => BTreeMap::new(),
        };
        let left = std::mem::replace(&mut self.by, kept);
        let mut sequences = Vec::with_capacity(left.len());
        for (sequence, arrived) in left {
            self.unpin(&arrived);
            sequences.push(sequence);
        }
        sequences
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.by.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.by.is_empty()
    }

    /// docs/spec/fields/held.yaml, Gap
    pub fn unpinned(&self, first: Handle, len: u32) -> impl Iterator<Item = (Handle, u32)> + '_ {
        self.pins.unpinned(first, len)
    }

    #[must_use]
    pub fn get(&self, sequence: u64) -> Option<&Arrived> {
        self.by.get(&sequence)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&u64, &Arrived)> {
        self.by.iter()
    }

    pub fn range(
        &self,
        range: impl std::ops::RangeBounds<u64>,
    ) -> impl Iterator<Item = (&u64, &Arrived)> {
        self.by.range(range)
    }
}
