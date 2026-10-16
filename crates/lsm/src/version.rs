//! What a reader reads: the engine's state at one commit, immutable, swapped whole as commits,
//! folds and merges publish. A reader pins one and reads it without the engine's lock: the live
//! memtable up to the version's stamp, the frozen memtable, and the segments the version names.

use std::ops::Bound;
use std::sync::Arc;

use crate::engine::{Admit, Order};
use crate::filter;
use crate::frame::{Item, Source};
use crate::memtable::Memtable;
use crate::merge::Merge;
use crate::range::{Layer, Ranges};
use crate::segment::{Reach, Reader, Run, Segment};
use crate::Error;

/// What a fold's walk hands each entry to, its value `None` for a deletion: whether to go on.
pub(crate) type Fold<'a> = dyn FnMut(&[u8], Option<&[u8]>) -> Result<bool, Error> + 'a;

/// A range deletion `[lower, upper)` and the stamp of its operation.
type Deletion = (Box<[u8]>, Box<[u8]>, u64);

/// A memtable's range deletions: each with the stamp of the operation that made it, and all of
/// them coalesced, which shadow every older layer. They are rare, so each one copies the set the
/// versions before it share.
#[derive(Clone, Default)]
pub(crate) struct Ranged {
    list: Vec<Deletion>,
    pub(crate) merged: Ranges,
}

impl Ranged {
    /// Whether a deletion stamped after `stamp` covers `key`: the entry at `stamp` is deleted.
    fn hides(&self, key: &[u8], stamp: u64) -> bool {
        self.list
            .iter()
            .any(|(lower, upper, at)| *at > stamp && &**lower <= key && key < &**upper)
    }
}

/// One memtable and its range deletions.
#[derive(Clone)]
pub(crate) struct Mem {
    pub(crate) memtable: Arc<Memtable>,
    pub(crate) ranges: Arc<Ranged>,
}

impl Default for Mem {
    fn default() -> Self {
        Self {
            memtable: Arc::new(Memtable::default()),
            ranges: Arc::new(Ranged::default()),
        }
    }
}

/// What a memtable says of one key at a stamp.
enum Found {
    /// Its value, appended to the caller's buffer.
    Value,
    Deleted,
    Silent,
}

impl Mem {
    pub(crate) fn write(&self, key: &[u8], value: Option<&[u8]>, stamp: u64) {
        self.memtable.write(key, value, stamp);
    }

    /// Deletes every key in `[lower, upper)` from the operation stamped `stamp` on.
    pub(crate) fn delete_range(&mut self, lower: &[u8], upper: &[u8], stamp: u64) {
        if lower >= upper {
            return;
        }
        let ranges = Arc::make_mut(&mut self.ranges);
        ranges.list.push((lower.into(), upper.into(), stamp));
        ranges.merged.insert(lower.into(), upper.into());
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.memtable.is_empty() && self.ranges.merged.is_empty()
    }

    fn find(&self, key: &[u8], stamp: u64, value: &mut Vec<u8>) -> Found {
        if let Some(spot) = self.memtable.get(key, stamp) {
            let (at, write) = self.memtable.stamp(spot);
            if !write || self.ranges.hides(key, at) {
                return Found::Deleted;
            }
            value.clear();
            self.memtable.value(spot, value);
            return Found::Value;
        }
        if self.ranges.merged.covers(key) {
            Found::Deleted
        } else {
            Found::Silent
        }
    }

    /// Every entry past `lower` (all with `None`), ascending, its value `None` for a deletion,
    /// until `visit` answers false, as a fold writes them: the newest version of each key, read
    /// into buffers the walk reuses.
    pub(crate) fn walk(&self, lower: Option<&[u8]>, visit: &mut Fold<'_>) -> Result<(), Error> {
        let memtable = &*self.memtable;
        let ranges = &*self.ranges;
        let mut value = Vec::new();
        memtable.walk(lower, u64::MAX, &mut |key, spot| {
            let (at, write) = memtable.stamp(spot);
            if !write || ranges.hides(key, at) {
                return visit(key, None);
            }
            value.clear();
            memtable.value(spot, &mut value);
            visit(key, Some(&value))
        })
    }

    /// Its entries a reader at `stamp` sees within the bounds, each as an owned key and value,
    /// `None` for a deletion.
    pub(crate) fn source<'a>(
        &'a self,
        lower: Bound<&'a [u8]>,
        upper: Bound<&'a [u8]>,
        descending: bool,
        stamp: u64,
    ) -> Source<'a> {
        let memtable = &*self.memtable;
        let ranges = &*self.ranges;
        Box::new(
            memtable
                .range(lower, upper, descending, stamp)
                .map(move |(key, spot)| {
                    let (at, write) = memtable.stamp(spot);
                    if !write || ranges.hides(&key, at) {
                        return Ok(Item::Owned(key, None));
                    }
                    let mut value = Vec::with_capacity(memtable.value_len(spot));
                    memtable.value(spot, &mut value);
                    Ok(Item::Owned(key, Some(value)))
                }),
        )
    }
}

/// The engine's state at one commit.
pub(crate) struct Version {
    pub(crate) live: Mem,
    pub(crate) frozen: Option<Mem>,
    /// Newest first.
    pub(crate) segments: Arc<[Arc<Segment>]>,
    /// The stamp of the last operation it holds: a reader sees no later entry of `live`.
    pub(crate) stamp: u64,
    /// Commits attempted when it was published: two reads under one count read one state.
    pub(crate) commits: u64,
    /// Whether the engine closed and let go of what it held.
    pub(crate) closed: bool,
}

impl Version {
    fn mems(&self) -> impl Iterator<Item = &Mem> {
        std::iter::once(&self.live).chain(self.frozen.as_ref())
    }

    /// Hands the live value of `key` to `visit`; answers whether there was one.
    pub(crate) fn read_with(
        &self,
        key: &[u8],
        admit: Admit,
        visit: &mut dyn FnMut(&[u8]),
    ) -> Result<bool, Error> {
        let mut value = Vec::new();
        for mem in self.mems() {
            match mem.find(key, self.stamp, &mut value) {
                Found::Value => {
                    visit(&value);
                    return Ok(true);
                }
                Found::Deleted => return Ok(false),
                Found::Silent => {}
            }
        }
        let mut live = false;
        let hash = filter::hash(key);
        for segment in self.segments.iter() {
            let held = segment.read(key, hash, admit, &mut |value| {
                if let Some(value) = value {
                    visit(value);
                    live = true;
                }
            })?;
            if held {
                return Ok(live);
            }
            if segment.ranges().covers(key) {
                return Ok(false);
            }
        }
        Ok(false)
    }

    /// Hands the live value of each of `keys` to `visit` with its position among them. Keys in
    /// ascending order share their segment lookups: one within the blocks a segment last read is
    /// found without a seek, so a batch of neighbouring keys costs about one seek per block it
    /// spans. Answers the seeks it made.
    pub(crate) fn read_many(
        &self,
        overlay: &Layer,
        keys: &[&[u8]],
        visit: &mut dyn FnMut(usize, &[u8]),
    ) -> Result<usize, Error> {
        let mut held: Vec<Option<Run>> = self.segments.iter().map(|_| None).collect();
        let last = keys.last().copied().unwrap_or_default();
        let mut seeks = 0;
        let mut value = Vec::new();
        'keys: for (at, &key) in keys.iter().enumerate() {
            match overlay.points.get(key) {
                Some(Some(value)) => {
                    visit(at, value);
                    continue;
                }
                Some(None) => continue,
                None if overlay.ranges.covers(key) => continue,
                None => {}
            }
            for mem in self.mems() {
                match mem.find(key, self.stamp, &mut value) {
                    Found::Value => {
                        visit(at, &value);
                        continue 'keys;
                    }
                    Found::Deleted => continue 'keys,
                    Found::Silent => {}
                }
            }
            let reach = Reach {
                last,
                remaining: keys.len() - at,
            };
            let hash = filter::hash(key);
            for (segment, block) in self.segments.iter().zip(&mut held) {
                let found =
                    segment.read_near(key, hash, block, reach, &mut seeks, &mut |value| {
                        if let Some(value) = value {
                            visit(at, value);
                        }
                    })?;
                if found || segment.ranges().covers(key) {
                    break;
                }
            }
        }
        Ok(seeks)
    }

    /// Hands up to `limit` live entries within the bounds to `visit`, in `order`, with
    /// `overlay`'s writes and deletions over them.
    pub(crate) fn visit_over(
        &self,
        overlay: &Layer,
        (lower, upper): (Bound<&[u8]>, Bound<&[u8]>),
        order: Order,
        limit: usize,
        admit: Admit,
        visit: &mut dyn FnMut(&[u8], &[u8]),
    ) -> Result<(), Error> {
        if crossed(lower, upper) {
            return Ok(());
        }
        let descending = order == Order::Desc;
        let mut readers: Vec<Reader> = self
            .segments
            .iter()
            .map(|_| Reader::new(self.segments.len()))
            .collect();
        let mut sources = vec![ordered(overlay, lower, upper, descending)];
        let mut ranges = vec![&overlay.ranges];
        for mem in self.mems() {
            sources.push(mem.source(lower, upper, descending, self.stamp));
            ranges.push(&mem.ranges.merged);
        }
        for (segment, reader) in self.segments.iter().zip(readers.iter_mut()) {
            sources.push(segment.range(lower, upper, descending, reader, admit));
            ranges.push(segment.ranges());
        }
        let mut visited = 0;
        for item in Merge::new(sources, ranges, descending) {
            if visited >= limit {
                break;
            }
            let item = item?;
            if let Some(value) = item.value() {
                visit(item.key(), value);
                visited += 1;
            }
        }
        Ok(())
    }
}

/// Whether no key lies within the bounds, which `BTreeMap::range` refuses by panicking.
fn crossed(lower: Bound<&[u8]>, upper: Bound<&[u8]>) -> bool {
    match (lower, upper) {
        (Bound::Included(low), Bound::Included(high)) => low > high,
        (
            Bound::Included(low) | Bound::Excluded(low),
            Bound::Included(high) | Bound::Excluded(high),
        ) => low >= high,
        _ => false,
    }
}

fn ordered<'a>(
    overlay: &'a Layer,
    lower: Bound<&'a [u8]>,
    upper: Bound<&'a [u8]>,
    descending: bool,
) -> Source<'a> {
    let range = overlay
        .points
        .range::<[u8], _>((lower, upper))
        .map(|(key, value)| Ok(Item::Borrowed(key, value.as_deref())));
    if descending {
        Box::new(range.rev())
    } else {
        Box::new(range)
    }
}
