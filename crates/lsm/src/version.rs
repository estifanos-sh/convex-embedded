//! docs/spec/storage/lsm.yaml, Versioned

use std::ops::Bound;
use std::sync::Arc;

use crate::Error;
use crate::engine::{Admit, Order, Visit};
use crate::filter;
use crate::frame::{Item, Source};
use crate::memtable::Memtable;
use crate::merge::{Member, Merge};
use crate::ranged::Ranged;
use crate::segment::{Lane, Near, RESTART, Reach, Segment};
use crate::sorted::{Kept, Sorted};
use crate::staged::{Layer, Staged};

/// docs/spec/storage/segments.md, Sorted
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

/// docs/spec/storage/segments.md, Weight
pub(crate) fn hidden(
    older: &[Arc<Segment>],
    key: &[u8],
    filtered: fn(&[u8]) -> bool,
    held: &mut [Near],
) -> Result<u64, Error> {
    let hash = filter::probe(key, filtered);
    for (segment, block) in older.iter().zip(held) {
        if let Some(work) = segment.weigh(key, hash, block)? {
            return Ok(work);
        }
        if segment.ranges().covers(key) {
            break;
        }
    }
    Ok(0)
}

/// docs/spec/storage/segments.md, Sorted
pub(crate) struct Below<'a> {
    frozen: Option<&'a Mem>,
    segments: &'a [Arc<Segment>],
    filtered: fn(&[u8]) -> bool,
    held: Vec<Near>,
}

impl<'a> Below<'a> {
    pub(crate) fn new(
        frozen: Option<&'a Mem>,
        segments: &'a [Arc<Segment>],
        filtered: fn(&[u8]) -> bool,
    ) -> Self {
        Self {
            frozen,
            segments,
            filtered,
            held: segments.iter().map(|_| Near::default()).collect(),
        }
    }

    pub(crate) fn hides(&mut self, key: &[u8]) -> Result<bool, Error> {
        if let Some(frozen) = self.frozen {
            match frozen.find(key, u64::MAX)? {
                Found::Value(_) => return Ok(true),
                Found::Deleted => return Ok(false),
                Found::Silent => {}
            }
        }
        Ok(hidden(self.segments, key, self.filtered, &mut self.held)? > 0)
    }
}

/// docs/spec/storage/lsm.yaml, Fragments
static UNRANGED: Ranged = Ranged::EMPTY;

/// docs/spec/storage/segments.md, Clear
pub(crate) struct Walk {
    pub(crate) stepped: u64,
    pub(crate) wasted: u64,
    /// docs/spec/storage/segments.md, Clear
    pub(crate) dead: Option<(Vec<u8>, Vec<u8>)>,
}

impl Walk {
    /// docs/spec/storage/segments.md, Clear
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

/// docs/spec/storage/segments.md, Clear
pub(crate) type Span = (Box<[u8]>, Box<[u8]>);

/// docs/spec/storage/lsm.yaml, Point
enum Found<'a> {
    /// docs/spec/storage/lsm.yaml, Point
    Value(&'a [u8]),
    Deleted,
    Silent,
}

impl Mem {
    pub(crate) fn write(&self, key: &[u8], value: Option<crate::memtable::Placed>, stamp: u64) {
        self.memtable.write(key, value, stamp);
    }

    /// docs/spec/storage/segments.md, Memtable
    pub(crate) fn shelve<'a>(
        &self,
        values: impl Iterator<Item = &'a [u8]> + Clone,
    ) -> crate::memtable::Along {
        crate::memtable::Along::new(self.memtable.shelve(crate::memtable::packed(values)))
    }

    /// docs/spec/storage/lsm.yaml, Fragments
    pub(crate) fn delete_range(&mut self, lower: &[u8], upper: &[u8], stamp: u64) {
        self.ranges.paint(lower, upper, stamp);
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.memtable.is_empty() && self.sorted.is_none() && self.ranges.is_empty()
    }

    /// docs/spec/storage/segments.md, Sorted
    pub(crate) fn settle(&mut self, stamp: u64, below: &mut Below<'_>) -> Result<(), Error> {
        let held = self.memtable.held();
        let sorted = self.sorted.as_deref().map_or_default(Sorted::held);
        if self.memtable.is_empty() || held < sorted {
            return Ok(());
        }
        self.sort(stamp, below)
    }

    /// docs/spec/storage/segments.md, Sorted
    pub(crate) fn sort(&mut self, stamp: u64, below: &mut Below<'_>) -> Result<(), Error> {
        if self.memtable.is_empty() {
            return Ok(());
        }
        #[cfg(feature = "counters")]
        let _sort = crate::counted::Phase::enter("lsm sort");
        let sorted = Sorted::new(
            &self.memtable,
            self.sorted.as_deref(),
            &self.ranges,
            stamp,
            below,
        )?;
        self.sorted = Some(Arc::new(sorted));
        self.memtable = Arc::new(Memtable::default());
        Ok(())
    }

    /// docs/spec/storage/segments.md, Weight
    pub(crate) fn work(&self) -> u64 {
        self.memtable.work() + self.sorted.as_deref().map_or_default(Sorted::work)
    }

    /// docs/spec/storage/segments.md, Weight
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

    /// docs/spec/storage/segments.md, Weight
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
        if let Some(sorted) = &self.sorted {
            #[cfg(feature = "counters")]
            let _read = crate::counted::Phase::enter("lsm run read");
            if let Some(held) = sorted.get(key)? {
                return Ok(match held {
                    Kept::Value(value) if !self.ranges.hides(key, sorted.stamp) => {
                        Found::Value(value)
                    }
                    Kept::Value(_) | Kept::Deleted => Found::Deleted,
                });
            }
        }
        Ok(if self.ranges.covers(key) {
            Found::Deleted
        } else {
            Found::Silent
        })
    }

    /// docs/spec/storage/lsm.yaml, Scanned
    pub(crate) fn members<'a>(
        &'a self,
        (lower, upper): (Bound<&'a [u8]>, Bound<&'a [u8]>),
        descending: bool,
        stamp: u64,
        (members, spare): (&mut Vec<Member<'a>>, &mut Buffers),
    ) {
        let mut copies = |cursor| {
            Source::Mem(Copies {
                cursor,
                mem: self,
                keys: [spare.keys.pop(), spare.keys.pop()],
            })
        };
        let fresh = copies(Cursor::Fresh(
            self.memtable.range(lower, upper, descending, stamp),
        ));
        match &self.sorted {
            Some(sorted) => {
                members.push(Member::new(fresh, &UNRANGED));
                let walk = spare.walks.pop().unwrap_or_default();
                members.push(Member::new(
                    copies(Cursor::Sorted(
                        sorted.entries((lower, upper), descending, walk),
                        sorted.stamp,
                    )),
                    &self.ranges,
                ));
            }
            None => members.push(Member::new(fresh, &self.ranges)),
        }
    }
}

/// docs/spec/storage/lsm.yaml, Scanned
enum Cursor<'a> {
    Fresh(crate::memtable::Entries<'a>),
    Sorted(crate::sorted::Entries<'a>, u64),
}

/// docs/spec/storage/lsm.yaml, Scanned
pub(crate) struct Copies<'a> {
    cursor: Cursor<'a>,
    mem: &'a Mem,
    keys: [Option<Arc<Copied>>; 2],
}

/// docs/spec/storage/lsm.yaml, Scanned
#[derive(Default, Clone)]
pub(crate) struct Copied {
    pub(crate) key: Vec<u8>,
}

impl<'a> Copies<'a> {
    /// docs/spec/storage/lsm.yaml, Scanned
    pub(crate) fn spare(self, spare: &mut Buffers) {
        for held in self.keys.into_iter().flatten() {
            if Arc::strong_count(&held) == 1 {
                spare.keys.push(held);
            }
        }
        if let Cursor::Sorted(entries, _) = self.cursor {
            spare.walks.push(entries.buffers());
        }
    }

    /// docs/spec/storage/lsm.yaml, Scanned
    fn buffer(&mut self) -> Arc<Copied> {
        for held in &mut self.keys {
            if let Some(free) = held.take_if(|held| Arc::get_mut(held).is_some()) {
                return free;
            }
        }
        Arc::default()
    }

    /// docs/spec/storage/lsm.yaml, Scanned
    #[expect(
        clippy::option_option,
        reason = "the walk's end and a deletion are both answers a step gives"
    )]
    fn read(&mut self, key: &mut Vec<u8>) -> Result<Option<Option<&'a [u8]>>, Error> {
        let mem: &'a Mem = self.mem;
        key.clear();
        let (held, at) = match &mut self.cursor {
            Cursor::Fresh(entries) => {
                let Some(spot) = entries.next_into(key) else {
                    return Ok(None);
                };
                let (at, write) = mem.memtable.stamp(spot);
                (write.then(|| mem.memtable.value(spot)), at)
            }
            Cursor::Sorted(entries, stamp) => {
                let Some(held) = entries.next_into(key)? else {
                    return Ok(None);
                };
                (held.value(), *stamp)
            }
        };
        Ok(Some(held.filter(|_| !mem.ranges.hides(key, at))))
    }
}

impl<'a> Iterator for Copies<'a> {
    type Item = Result<Item<'a>, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        let mut key = self.buffer();
        let read = self.read(&mut Arc::make_mut(&mut key).key);
        let back = Arc::clone(&key);
        match self.keys.iter_mut().find(|held| held.is_none()) {
            Some(free) => *free = Some(back),
            None => self.keys[0] = Some(back),
        }
        match read {
            Ok(Some(value)) => Some(Ok(Item::Copied(key, value))),
            Ok(None) => None,
            Err(error) => Some(Err(error)),
        }
    }
}

/// docs/spec/storage/lsm.yaml, Versioned
pub(crate) struct Version {
    pub(crate) live: Mem,
    pub(crate) frozen: Option<Mem>,
    /// docs/spec/storage/lsm.yaml, Versioned
    pub(crate) segments: Arc<[Arc<Segment>]>,
    /// docs/spec/storage/lsm.yaml, Versioned
    pub(crate) stamp: u64,
    /// docs/spec/storage/lsm.yaml, Versioned
    pub(crate) commits: u64,
    /// docs/spec/storage/close.md, Terminal
    pub(crate) stage: crate::maintenance::Stage,
    /// docs/spec/storage/lsm.yaml, Filtered
    pub(crate) filtered: fn(&[u8]) -> bool,
}

impl Version {
    pub(crate) fn mems(&self) -> impl Iterator<Item = &Mem> {
        std::iter::once(&self.live).chain(self.frozen.as_ref())
    }

    /// docs/spec/storage/lsm.yaml, Point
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

    /// docs/spec/storage/lsm.yaml, Point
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
            match overlay.get(key) {
                Some(Staged::Value(value)) => {
                    visit(at, value);
                    continue;
                }
                Some(Staged::Deleted) => continue,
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

    /// docs/spec/storage/lsm.yaml, Scanned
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
        let Scratch {
            lanes,
            members,
            heap,
            buffers,
            first,
            last,
        } = scratch;
        for lane in lanes.iter_mut().take(segments) {
            lane.reset(segments);
        }
        while lanes.len() < segments {
            lanes.push(Lane::new(segments));
        }
        let mut sources: Vec<Member<'_>> = std::mem::take(members);
        sources.reserve(1 + 2 * self.mems().count() + segments);
        sources.push(Member::new(
            ordered(overlay, lower, upper, descending),
            &overlay.ranges,
        ));
        for mem in self.mems() {
            mem.members(
                (lower, upper),
                descending,
                self.stamp,
                (&mut sources, buffers),
            );
        }
        for (segment, lane) in self.segments.iter().zip(lanes.iter_mut()) {
            sources.push(Member::new(
                segment.range(lower, upper, descending, lane, admit),
                segment.ranges(),
            ));
        }
        let mut merge = Merge::new(sources, std::mem::take(heap), descending);
        let mut visited = 0;
        let mut stepped = 0;
        let mut dead = 0;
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
                if dead == 0 {
                    first.clear();
                    first.extend_from_slice(item.key());
                }
                dead += 1;
                last.clear();
                last.extend_from_slice(item.key());
            }
        }
        let fair = visited as u64 + RESTART as u64;
        let wasted = (dead + merge.hidden()).saturating_sub(fair);
        let (sources, held) = merge.into_parts();
        *heap = held;
        // docs/spec/storage/lsm.yaml, Scanned
        *members = sources
            .into_iter()
            .filter_map(|member| {
                member.spare(buffers);
                None::<Member<'static>>
            })
            .collect();
        Ok(Walk {
            stepped,
            wasted,
            dead: (dead > 0 && wasted >= fair)
                .then(|| (std::mem::take(first), std::mem::take(last))),
        })
    }
}

/// docs/spec/storage/lsm.yaml, Scanned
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
    Source::Overlay(overlay.within(lower, upper, descending))
}

/// docs/spec/storage/lsm.yaml, Scanned
#[derive(Default)]
pub struct Scratch {
    lanes: Vec<Lane>,
    members: Vec<Member<'static>>,
    heap: Vec<usize>,
    buffers: Buffers,
    first: Vec<u8>,
    last: Vec<u8>,
}

impl Scratch {
    /// docs/spec/storage/lsm.yaml, Scanned
    pub(crate) fn release(&mut self) {
        self.lanes.iter_mut().for_each(Lane::release);
    }
}

/// docs/spec/storage/lsm.yaml, Scanned
#[derive(Default)]
pub(crate) struct Buffers {
    keys: Vec<Arc<Copied>>,
    walks: Vec<crate::sorted::Buffers>,
}
