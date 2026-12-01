//! What a reader reads: the engine's state at one commit, immutable, swapped whole as commits,
//! folds and merges publish. A reader pins one and reads it without the engine's lock: the live
//! memtable up to the version's stamp, the frozen memtable, and the segments the version names.

use std::ops::Bound;
use std::sync::Arc;

use crate::Error;
use crate::engine::{Admit, Order, Visit};
use crate::filter;
use crate::frame::length;
use crate::frame::{Item, Overlay, Source};
use crate::memtable::Memtable;
use crate::merge::{Member, Merge};
use crate::range::Layer;
use crate::ranged::Ranged;
use crate::segment::{Lane, Near, RESTART, Reach, Segment};
use crate::sorted::{Kept, Sorted};

/// One log's writes: the memtable the latest commits landed in, every version of each key, over
/// the run its earlier commits were sorted into, one entry a key, and the log's range deletions
/// (docs/spec/storage/segments.md, Sorted).
#[derive(Clone)]
pub(crate) struct Mem {
    pub(crate) memtable: Arc<Memtable>,
    pub(crate) sorted: Option<Arc<Sorted>>,
    pub(crate) ranges: Ranged,
}

impl Default for Mem {
    fn default() -> Self {
        Self {
            memtable: Arc::new(Memtable::default()),
            sorted: None,
            ranges: Ranged::default(),
        }
    }
}

/// No range deletions: the shadow of a memtable whose log's deletions its sorted run carries.
static UNRANGED: Ranged = Ranged::EMPTY;

/// docs/spec/storage/segments.md, Clear: what a scan stepped onto, and walked dead past its due.
pub(crate) struct Walk {
    pub(crate) stepped: u64,
    pub(crate) wasted: u64,
    /// The first and last dead keys it stepped onto, once it wasted at least what it was due.
    pub(crate) dead: Option<(Vec<u8>, Vec<u8>)>,
}

impl Walk {
    /// The keys `[lower, upper)` its dead lie in.
    pub(crate) fn span(self) -> Option<Span> {
        let (first, last) = self.dead?;
        let (lower, mut upper) = if first <= last {
            (first, last)
        } else {
            (last, first)
        };
        upper.push(0);
        Some((lower.into(), upper.into()))
    }
}

/// Keys `[lower, upper)`.
pub(crate) type Span = (Box<[u8]>, Box<[u8]>);

/// What a memtable says of one key at a stamp.
enum Found<'a> {
    /// Its value, borrowed from the memtable.
    Value(&'a [u8]),
    Deleted,
    Silent,
}

impl Mem {
    pub(crate) fn write(&self, key: &[u8], value: Option<crate::memtable::Placed>, stamp: u64) {
        self.memtable.write(key, value, stamp);
    }

    /// Shelves one commit's `values`, in the order its writes follow; answers where they lie.
    pub(crate) fn shelve<'a>(
        &self,
        values: impl Iterator<Item = &'a [u8]> + Clone,
    ) -> crate::memtable::Along {
        crate::memtable::Along::new(self.memtable.shelve(crate::memtable::packed(values)))
    }

    /// Deletes every key in `[lower, upper)` from the operation stamped `stamp` on.
    pub(crate) fn delete_range(&mut self, lower: &[u8], upper: &[u8], stamp: u64) {
        self.ranges.paint(lower, upper, stamp);
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.memtable.is_empty() && self.sorted.is_none() && self.ranges.is_empty()
    }

    /// Sorts the memtable into the run once it holds half the run's bytes, so the memtable, every
    /// version of each key, stays within a third of what the two hold, and each sort adds about a
    /// fifth to the run (docs/spec/storage/segments.md, Sorted). `stamp` is the last operation
    /// applied.
    pub(crate) fn settle(&mut self, stamp: u64) -> Result<(), Error> {
        let held = self.memtable.held();
        let sorted = self.sorted.as_deref().map_or_default(Sorted::held);
        if self.memtable.is_empty() || held.saturating_mul(2) < sorted {
            return Ok(());
        }
        self.sort(stamp)
    }

    /// Sorts the memtable into the run whatever it holds: a frozen log's, which the fold reads.
    pub(crate) fn sort(&mut self, stamp: u64) -> Result<(), Error> {
        if self.memtable.is_empty() {
            return Ok(());
        }
        let sorted = Sorted::new(&self.memtable, self.sorted.as_deref(), &self.ranges, stamp)?;
        self.sorted = Some(Arc::new(sorted));
        self.memtable = Arc::new(Memtable::default());
        Ok(())
    }

    /// The work a fold of its newest versions stands for: each key, value and nine bytes, a key
    /// both the memtable and the run hold counted in each.
    pub(crate) fn work(&self) -> u64 {
        self.memtable.work() + self.sorted.as_deref().map_or_default(Sorted::work)
    }

    /// Keys whose newest version is a deletion, and the work they stand for.
    pub(crate) fn deleted(&self) -> (u64, u64) {
        let (deleted, work) = self
            .sorted
            .as_deref()
            .map_or_default(|sorted| (sorted.deleted(), sorted.deleted_work()));
        (
            self.memtable.deleted() + deleted,
            self.memtable.deleted_work() + work,
        )
    }

    /// Keys it holds, deletions among them.
    pub(crate) fn len(&self) -> usize {
        self.memtable.len() + self.sorted.as_deref().map_or_default(Sorted::len)
    }

    fn find(&self, key: &[u8], stamp: u64) -> Result<Found<'_>, Error> {
        if let Some(spot) = self.memtable.get(key, stamp) {
            let (at, write) = self.memtable.stamp(spot);
            if !write || self.ranges.hides(key, at) {
                return Ok(Found::Deleted);
            }
            return Ok(Found::Value(self.memtable.value(spot)));
        }
        if let Some(sorted) = &self.sorted
            && let Some(held) = sorted.get(key)?
        {
            return Ok(match held {
                Kept::Value(value) if !self.ranges.hides(key, sorted.stamp) => Found::Value(value),
                _ => Found::Deleted,
            });
        }
        Ok(if self.ranges.covers(key) {
            Found::Deleted
        } else {
            Found::Silent
        })
    }

    /// Its entries a reader at `stamp` sees within the bounds, `None` for a deletion, as merge
    /// members: the memtable's, then the run's, which carries the log's range deletions, each
    /// copied out a run at a time into buffers the source reuses.
    pub(crate) fn members<'a>(
        &'a self,
        (lower, upper): (Bound<&'a [u8]>, Bound<&'a [u8]>),
        descending: bool,
        stamp: u64,
        members: &mut Vec<Member<'a>>,
    ) {
        let copies = |cursor| {
            Source::Mem(Copies {
                cursor,
                mem: self,
                current: None,
                spare: None,
                at: 0,
                take: 1,
                failed: None,
            })
        };
        let fresh = copies(Cursor::Fresh(
            self.memtable.range(lower, upper, descending, stamp),
        ));
        match &self.sorted {
            Some(sorted) => {
                members.push(Member::new(fresh, &UNRANGED));
                members.push(Member::new(
                    copies(Cursor::Sorted(sorted.entries(lower, upper, descending))),
                    &self.ranges,
                ));
            }
            None => members.push(Member::new(fresh, &self.ranges)),
        }
    }
}

/// Where a memtable source reads its entries: the memtable's versions a reader sees, or the
/// sorted run's.
enum Cursor<'a> {
    Fresh(crate::memtable::Entries<'a>),
    Sorted(crate::sorted::Entries<'a>),
}

/// Bytes of entries a memtable source copies out at most at once: about a segment block's.
const COPIED: usize = 4 * 1024;

/// Entries a memtable source copied out together: each key and then its value, end to end, which
/// the items handing them out read in place.
#[derive(Default)]
pub(crate) struct Copied {
    bytes: Vec<u8>,
    slots: Vec<Slot>,
}

/// Where one entry lies in a run's bytes: its key from `start` to `key`, then its value up to
/// `value`, `None` for a deletion.
struct Slot {
    start: u32,
    key: u32,
    value: Option<u32>,
}

impl Copied {
    pub(crate) fn key(&self, at: usize) -> &[u8] {
        let slot = &self.slots[at];
        &self.bytes[slot.start as usize..slot.key as usize]
    }

    pub(crate) fn value(&self, at: usize) -> Option<&[u8]> {
        let slot = &self.slots[at];
        Some(&self.bytes[slot.key as usize..slot.value? as usize])
    }
}

/// A memtable's or its sorted run's entries copied out a run at a time. A run takes twice the
/// entries of the one before, up to `COPIED` bytes, so a short scan copies about what it reads; and
/// it fills the buffers of the run before the last once nothing reads them, so a long walk, a
/// fold's, copies every entry without allocating.
pub(crate) struct Copies<'a> {
    cursor: Cursor<'a>,
    mem: &'a Mem,
    current: Option<Arc<Copied>>,
    /// The run before, whose buffers the next run reuses once no item holds them.
    spare: Option<Arc<Copied>>,
    /// The slot of `current` handed out next.
    at: usize,
    /// Entries the next run takes at most.
    take: usize,
    /// A failure reading the sorted run, which the next step answers.
    failed: Option<Error>,
}

impl Copies<'_> {
    fn fill(&mut self, copied: &mut Copied) -> Result<(), Error> {
        let memtable = &*self.mem.memtable;
        let ranges = &self.mem.ranges;
        copied.bytes.clear();
        copied.slots.clear();
        while copied.slots.len() < self.take && copied.bytes.len() < COPIED {
            let start = copied.bytes.len();
            let (held, at) = match &mut self.cursor {
                Cursor::Fresh(entries) => {
                    let Some(spot) = entries.next_into(&mut copied.bytes) else {
                        break;
                    };
                    let (at, write) = memtable.stamp(spot);
                    (write.then(|| memtable.value(spot)), at)
                }
                Cursor::Sorted(entries) => {
                    let Some(held) = entries.next_into(&mut copied.bytes)? else {
                        break;
                    };
                    let at = self
                        .mem
                        .sorted
                        .as_deref()
                        .map_or_default(|sorted| sorted.stamp);
                    (held.value(), at)
                }
            };
            let key = copied.bytes.len();
            let value = match held {
                Some(value) if !ranges.hides(&copied.bytes[start..key], at) => {
                    copied.bytes.extend_from_slice(value);
                    Some(length(copied.bytes.len()))
                }
                _ => None,
            };
            copied.slots.push(Slot {
                start: length(start),
                key: length(key),
                value,
            });
        }
        self.take = self.take.saturating_mul(2);
        Ok(())
    }
}

impl<'a> Iterator for Copies<'a> {
    type Item = Result<Item<'a>, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        if let Some(error) = self.failed.take() {
            return Some(Err(error));
        }
        let held = self
            .current
            .as_ref()
            .map_or_default(|copied| copied.slots.len());
        if self.at == held {
            let mut run = self.spare.take().unwrap_or_default();
            if Arc::get_mut(&mut run).is_none() {
                run = Arc::default();
            }
            if let Some(copied) = Arc::get_mut(&mut run)
                && let Err(error) = self.fill(copied)
            {
                self.failed = Some(error);
            }
            self.spare = self.current.replace(run);
            self.at = 0;
        }
        let current = self.current.as_ref()?;
        if self.at == current.slots.len() {
            return None;
        }
        self.at += 1;
        Some(Ok(Item::Copied(Arc::clone(current), self.at - 1)))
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
    /// Which keys the segments' filters hold (`Options::filtered`).
    pub(crate) filtered: fn(&[u8]) -> bool,
}

impl Version {
    pub(crate) fn mems(&self) -> impl Iterator<Item = &Mem> {
        std::iter::once(&self.live).chain(self.frozen.as_ref())
    }

    /// Hands the live value of `key` to `visit`, borrowed from a memtable or a segment's block;
    /// answers whether there was one.
    pub(crate) fn read_with(
        &self,
        key: &[u8],
        admit: Admit,
        visit: &mut dyn FnMut(&[u8]),
    ) -> Result<bool, Error> {
        for mem in self.mems() {
            match mem.find(key, self.stamp)? {
                Found::Value(value) => {
                    visit(value);
                    return Ok(true);
                }
                Found::Deleted => return Ok(false),
                Found::Silent => {}
            }
        }
        let mut live = false;
        let hash = filter::probe(key, self.filtered);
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
        admit: Admit,
        visit: &mut dyn FnMut(usize, &[u8]),
    ) -> Result<usize, Error> {
        let mut held: Vec<Near> = self.segments.iter().map(|_| Near::default()).collect();
        let last = keys.last().copied().unwrap_or_default();
        let mut seeks = 0;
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
                match mem.find(key, self.stamp)? {
                    Found::Value(value) => {
                        visit(at, value);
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
            let hash = filter::probe(key, self.filtered);
            for (segment, block) in self.segments.iter().zip(&mut held) {
                let found = segment.read_near(
                    key,
                    hash,
                    block,
                    reach,
                    &mut seeks,
                    admit,
                    &mut |value| {
                        if let Some(value) = value {
                            visit(at, value);
                        }
                    },
                )?;
                if found || segment.ranges().covers(key) {
                    break;
                }
            }
        }
        Ok(seeks)
    }

    /// Hands up to `limit` live entries within the bounds to `visit`, in `order`, with
    /// `overlay`'s writes and deletions over them, until it breaks; the scan's buffers come from
    /// the transaction's `scratch`.
    pub(crate) fn visit_over(
        &self,
        (overlay, scratch): (&Layer, &mut Scratch),
        (lower, upper): (Bound<&[u8]>, Bound<&[u8]>),
        order: Order,
        limit: usize,
        admit: Admit,
        visit: &mut Visit<'_>,
    ) -> Result<Walk, Error> {
        if crossed(lower, upper) {
            return Ok(Walk {
                stepped: 0,
                wasted: 0,
                dead: None,
            });
        }
        let descending = order == Order::Desc;
        let segments = self.segments.len();
        let Scratch { lanes, heap } = scratch;
        for lane in lanes.iter_mut().take(segments) {
            lane.reset(segments);
        }
        while lanes.len() < segments {
            lanes.push(Lane::new(segments));
        }
        let mut members = Vec::with_capacity(1 + 2 * self.mems().count() + segments);
        members.push(Member::new(
            ordered(overlay, lower, upper, descending),
            &overlay.ranges,
        ));
        for mem in self.mems() {
            mem.members((lower, upper), descending, self.stamp, &mut members);
        }
        for (segment, lane) in self.segments.iter().zip(lanes.iter_mut()) {
            members.push(Member::new(
                segment.range(lower, upper, descending, lane, admit),
                segment.ranges(),
            ));
        }
        let mut merge = Merge::new(members, std::mem::take(heap), descending);
        let mut visited = 0;
        let mut stepped = 0;
        let mut dead = 0;
        let mut span: Option<(Vec<u8>, Vec<u8>)> = None;
        for item in merge.by_ref() {
            if visited >= limit {
                break;
            }
            let item = item?;
            stepped += 1;
            if let Some(value) = item.value() {
                visited += 1;
                if visit(item.key(), value).is_break() || visited >= limit {
                    break;
                }
            } else {
                dead += 1;
                match &mut span {
                    Some((_, last)) => {
                        last.clear();
                        last.extend_from_slice(item.key());
                    }
                    None => span = Some((item.key().to_vec(), item.key().to_vec())),
                }
            }
        }
        let fair = visited as u64 + RESTART as u64;
        let wasted = (dead + merge.hidden()).saturating_sub(fair);
        *heap = merge.heap();
        Ok(Walk {
            stepped,
            wasted,
            dead: span.filter(|_| wasted >= fair),
        })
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
    Source::Overlay(Overlay {
        range: overlay.points.range::<[u8], _>((lower, upper)),
        descending,
    })
}

/// What a transaction's scans keep from one to the next: each segment's lane and the merge's
/// heap, so a scan after the first allocates neither again.
#[derive(Default)]
pub(crate) struct Scratch {
    lanes: Vec<Lane>,
    heap: Vec<usize>,
}
