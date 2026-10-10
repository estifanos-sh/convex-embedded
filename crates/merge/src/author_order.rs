//! Every identity an ordered container has ever placed, in order, held in the engine's persistent
//! chunked order with a label index, so an author finds an identity's rank and the identity at a
//! rank without walking the container. Text scalars and sequence and tree placements share it.

use std::hash::Hash;

use imbl::OrdMap as PersistentOrdMap;

use crate::hash::PersistentMap;

use crate::engine::order::{Chunk, Item, Order, CHUNK_MAX};

/// An identity as the run it was written in and its offset there. The scalars one text insert
/// wrote share a run and count up from offset 0; a placement is a run of its own.
pub(crate) trait Located: Copy + Eq + Hash {
    type Run: Copy + Eq + Hash;
    fn located(&self) -> (Self::Run, u16);
    fn at(run: Self::Run, offset: u16) -> Self;
}

impl Located for [u8; 26] {
    type Run = Self;
    fn located(&self) -> (Self, u16) {
        (*self, 0)
    }

    fn at(run: Self, _: u16) -> Self {
        run
    }
}

impl Located for [u8; 28] {
    type Run = [u8; 26];
    fn located(&self) -> ([u8; 26], u16) {
        let mut run = [0; 26];
        run.copy_from_slice(&self[..26]);
        (run, u16::from_be_bytes([self[26], self[27]]))
    }

    fn at(run: [u8; 26], offset: u16) -> Self {
        let mut raw = [0; 28];
        raw[..26].copy_from_slice(&run);
        raw[26..].copy_from_slice(&offset.to_be_bytes());
        raw
    }
}

/// Consecutive identities of one run held side by side: offsets `from..from + len`. The order
/// holds stretches, not identities, so a 16 KiB insert is one entry rather than sixteen thousand
/// copies of its run's bytes.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Stretch<R> {
    run: R,
    from: u16,
    len: u16,
}

impl<R: Clone> Item for Stretch<R> {
    fn weight(&self) -> usize {
        usize::from(self.len)
    }

    fn depth(&self) -> usize {
        0
    }
}

impl<R: Eq> Stretch<R> {
    fn holds(&self, run: &R, offset: u16) -> bool {
        self.run == *run && offset >= self.from && offset - self.from < self.len
    }
}

/// Where each stretch of a run starts, by the label of the chunk holding it. Most runs are one
/// stretch in one chunk, a keystroke or a placement, and are held inline.
#[derive(Clone)]
pub(crate) enum Starts {
    One(u16, u128),
    Many(PersistentOrdMap<u16, u128>),
}

impl Starts {
    pub(crate) fn chunk(&self, offset: u16) -> Option<u128> {
        match self {
            Self::One(start, label) => (*start <= offset).then_some(*label),
            Self::Many(starts) => starts.get_prev(&offset).map(|(_, label)| *label),
        }
    }

    /// The label written for a stretch starting exactly at `start`.
    pub(crate) fn at(&self, start: u16) -> Option<u128> {
        match self {
            Self::One(held, label) => (*held == start).then_some(*label),
            Self::Many(starts) => starts.get(&start).copied(),
        }
    }

    /// The labels of every stretch starting within `first..=last`.
    pub(crate) fn labels(&self, first: u16, last: u16) -> Vec<u128> {
        match self {
            Self::One(start, label) => (first..=last)
                .contains(start)
                .then_some(*label)
                .into_iter()
                .collect(),
            Self::Many(starts) => starts
                .range(first..=last)
                .map(|(_, label)| *label)
                .collect(),
        }
    }

    pub(crate) fn write(&mut self, start: u16, label: u128) {
        match self {
            Self::One(held, at) if *held == start => *at = label,
            Self::One(held, at) => {
                *self = Self::Many(PersistentOrdMap::from(vec![(*held, *at), (start, label)]));
            }
            Self::Many(starts) => {
                starts.insert(start, label);
            }
        }
    }
}

/// An insertion splices at most this many stretches into one chunk, so the chunk splits at
/// most once and every chunk stays within [`CHUNK_MAX`]; one more is left for the tail of a
/// stretch the insertion lands inside.
const SPLICE: usize = CHUNK_MAX / 2 - 1;

#[derive(Clone)]
pub(crate) struct AuthorOrder<K: Located> {
    order: Order<Stretch<K::Run>>,
    /// For each run, the label of the chunk holding each of its stretches: an identity is in the
    /// chunk of the greatest stretch start at or below its offset. Stretches only ever split,
    /// because an insert lands between two identities and chunks only split or relabel, so a
    /// start once written stays a start.
    locations: PersistentMap<K::Run, Starts>,
}

impl<K: Located> Default for AuthorOrder<K> {
    fn default() -> Self {
        Self {
            order: Order::default(),
            locations: PersistentMap::default(),
        }
    }
}

impl<K: Located> AuthorOrder<K> {
    #[must_use]
    pub(crate) fn length(&self) -> usize {
        self.order.length()
    }

    #[must_use]
    pub(crate) fn holds(&self, key: &K) -> bool {
        self.locate(key).is_some()
    }

    #[must_use]
    pub(crate) fn rank(&self, key: &K) -> Option<usize> {
        let (label, at, within) = self.locate(key)?;
        let chunk = self.order.find(label)?;
        let before: usize = chunk.entries[..at].iter().map(Item::weight).sum();
        Some(self.order.prefix(label) + before + within)
    }

    #[must_use]
    pub(crate) fn get(&self, index: usize) -> Option<K> {
        let mut cursor = self.order.position(index);
        let skip = cursor.skip;
        let stretch = self.order.next(&mut cursor)?;
        Some(K::at(stretch.run, stretch.from + u16::try_from(skip).ok()?))
    }

    #[must_use]
    pub(crate) fn last(&self) -> Option<K> {
        self.length()
            .checked_sub(1)
            .and_then(|index| self.get(index))
    }

    /// Whether any identity strictly between ranks `from` and `to` satisfies `test`; the walk
    /// covers only the identities between them.
    pub(crate) fn any_between(&self, from: usize, to: usize, test: impl Fn(&K) -> bool) -> bool {
        let Some(mut between) = to.checked_sub(from + 1).filter(|between| *between > 0) else {
            return false;
        };
        let mut cursor = self.order.position(from + 1);
        let mut skip = cursor.skip;
        while between > 0 {
            let Some(stretch) = self.order.next(&mut cursor) else {
                return false;
            };
            let first = usize::from(stretch.from) + skip;
            let end = usize::from(stretch.from) + usize::from(stretch.len);
            for offset in first..end {
                if between == 0 {
                    return false;
                }
                between -= 1;
                let Ok(offset) = u16::try_from(offset) else {
                    return false;
                };
                if test(&K::at(stretch.run, offset)) {
                    return true;
                }
            }
            skip = 0;
        }
        false
    }

    /// Place `keys` in order right after `after`, or first when `after` is `None` or an identity
    /// this order does not hold. An identity already held keeps its place.
    pub(crate) fn insert(&mut self, after: Option<&K>, keys: impl IntoIterator<Item = K>) {
        let mut stretches: Vec<Stretch<K::Run>> = Vec::new();
        for key in keys {
            let (run, offset) = key.located();
            if self.locations.contains_key(&run) && self.holds(&key) {
                continue;
            }
            match stretches.last_mut() {
                Some(last)
                    if last.run == run
                        && last.len < u16::MAX
                        && u32::from(last.from) + u32::from(last.len) == u32::from(offset) =>
                {
                    last.len += 1;
                }
                _ => stretches.push(Stretch {
                    run,
                    from: offset,
                    len: 1,
                }),
            }
        }
        let mut anchor = after.and_then(|key| self.locate(key));
        for splice in stretches.chunks(SPLICE) {
            let Some(last) = splice.last() else {
                continue;
            };
            let last = K::at(last.run, last.from + (last.len - 1));
            let Self { order, locations } = self;
            let mut index = |chunk: &Chunk<Stretch<K::Run>>| {
                // A rewritten chunk keeps most of its stretches where they were; writing those
                // again would path-copy the run index once per stretch on every edit.
                for stretch in &chunk.entries {
                    if locations
                        .get(&stretch.run)
                        .is_some_and(|starts| starts.at(stretch.from) == Some(chunk.label))
                    {
                        continue;
                    }
                    locations
                        .entry(stretch.run)
                        .and_modify(|starts| starts.write(stretch.from, chunk.label))
                        .or_insert(Starts::One(stretch.from, chunk.label));
                }
            };
            match (anchor, order.first().map(|chunk| chunk.label)) {
                (Some((label, at, within)), _) => {
                    order.edit(
                        label,
                        |entries| {
                            let held = entries[at];
                            let kept = u16::try_from(within + 1).unwrap_or(held.len);
                            if kept < held.len {
                                entries[at].len = kept;
                                entries.insert(
                                    at + 1,
                                    Stretch {
                                        run: held.run,
                                        from: held.from + kept,
                                        len: held.len - kept,
                                    },
                                );
                            }
                            let after = at + 1;
                            entries.splice(after..after, splice.iter().copied());
                        },
                        &mut index,
                    );
                }
                (None, Some(label)) => {
                    order.edit(
                        label,
                        |entries| {
                            entries.splice(0..0, splice.iter().copied());
                        },
                        &mut index,
                    );
                }
                (None, None) => {
                    order.replace(splice, &mut index);
                }
            }
            anchor = self.locate(&last);
        }
    }

    /// The chunk holding `key`, the stretch's index in it, and how far into the stretch it sits.
    fn locate(&self, key: &K) -> Option<(u128, usize, usize)> {
        let (run, offset) = key.located();
        let label = self.locations.get(&run)?.chunk(offset)?;
        let chunk = self.order.find(label)?;
        let at = chunk
            .entries
            .iter()
            .position(|stretch| stretch.holds(&run, offset))?;
        Some((label, at, usize::from(offset - chunk.entries[at].from)))
    }
}
