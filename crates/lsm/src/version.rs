//! What a reader reads: the engine's state at one commit, immutable, swapped whole as commits,
//! folds and merges publish. A reader pins one and reads it without the engine's lock: the live
//! memtable up to the version's stamp, the frozen memtable, and the segments the version names.

use std::ops::Bound;
use std::sync::Arc;

use crate::Error;
use crate::engine::{Admit, Order, Visit};
use crate::filter;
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

    /// Sorts the memtable into the run once it holds as many bytes as the run, so the memtable,
    /// every version of each key, stays within half of what the two hold, the run grows by about a
    /// third a sort, and the sorts write about twice the bytes logged
    /// (docs/spec/storage/segments.md, Sorted). `stamp` is the last operation applied.
    pub(crate) fn settle(&mut self, stamp: u64) -> Result<(), Error> {
        let held = self.memtable.held();
        let sorted = self.sorted.as_deref().map_or_default(Sorted::held);
        if self.memtable.is_empty() || held < sorted {
            return Ok(());
        }
        self.sort(stamp)
    }

    /// Sorts the memtable into the run whatever it holds: a frozen log's, which the fold reads.
    pub(crate) fn sort(&mut self, stamp: u64) -> Result<(), Error> {
        if self.memtable.is_empty() {
            return Ok(());
        }
        #[cfg(feature = "counters")]
        let _sort = crate::counted::Phase::enter("lsm sort");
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

    /// Its entries a reader at `stamp` sees within the bounds, `None` for a deletion, as merge
    /// members: the memtable's, then the run's, which carries the log's range deletions. Their
    /// buffers come from `spare`, and go back to it through [`Member::spare`].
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

/// Where a memtable source reads its entries: the memtable's versions a reader sees, or the
/// sorted run's, all stamped at the run's stamp.
enum Cursor<'a> {
    Fresh(crate::memtable::Entries<'a>),
    Sorted(crate::sorted::Entries<'a>, u64),
}

/// A memtable's or its sorted run's entries as a scan reads them: each value borrowed where it
/// lies, in the memtable's shelf or the run's slab, and each key copied out, since neither keeps
/// it whole, into one of two buffers. The merge holds at most the item it hands out and the head
/// it reads past, so a buffer no item holds any more is refilled, and a scan allocates two.
pub(crate) struct Copies<'a> {
    cursor: Cursor<'a>,
    mem: &'a Mem,
    keys: [Option<Arc<Copied>>; 2],
}

/// One key a memtable source copied out.
#[derive(Default, Clone)]
pub(crate) struct Copied {
    pub(crate) key: Vec<u8>,
}

impl<'a> Copies<'a> {
    /// Hands its buffers back to `spare`: its key buffers no item holds any more, and its run's.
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

    /// A buffer no item holds: one of its two, else a new one.
    fn buffer(&mut self) -> Arc<Copied> {
        for held in &mut self.keys {
            if let Some(free) = held.take_if(|held| Arc::get_mut(held).is_some()) {
                return free;
            }
        }
        Arc::default()
    }

    /// Copies the next key into `key` and answers its value, `None` for a deletion or a key a
    /// range deletion stamped later hides; `None` once the walk ends.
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
    /// `overlay`'s writes and deletions over them, until it breaks; what the scan sets up comes
    /// from the transaction's `scratch` and goes back to it.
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
        // std collects a vector's own iterator in place, so the members, emptied, keep this
        // scan's allocation for the next.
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

/// What a transaction's scans keep from one to the next, which its owner lends it and takes back
/// for the next transaction (`Transaction::lend`, `Transaction::scratch`), so a scan allocates
/// none of it once one before it ran: each segment's lane, the merge's members and heap, the
/// memtable sources' key buffers and the sorted runs' walks, and the first and last dead key a
/// scan stepped onto. Taken back, it holds no block, partition or bytes read ahead.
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
    /// Lets go of what its scans read, keeping its buffers' room.
    pub(crate) fn release(&mut self) {
        self.lanes.iter_mut().for_each(Lane::release);
    }
}

/// The buffers a memtable's sources take: two key buffers each, and a sorted run's walk.
#[derive(Default)]
pub(crate) struct Buffers {
    keys: Vec<Arc<Copied>>,
    walks: Vec<crate::sorted::Buffers>,
}
