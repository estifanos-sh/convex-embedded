//! docs/spec/storage/lsm.yaml, Versioned

use std::ops::{Bound, ControlFlow};
use std::rc::Rc;
use std::sync::Arc;

use crate::Error;
use crate::block::RESTART;
use crate::cache::Numbered;
use crate::engine::{Admit, Order, Visit};
use crate::filter;
use crate::frame::{Item, Source};
use crate::memtable::Memtable;
use crate::merge::{Headed, Member, Merge, walked};
use crate::notes::Notes;
use crate::probe::Probe;
use crate::ranged::Ranged;
use crate::segment::{Lane, Near, Reach, Segment};
use crate::sorted::{Draft, Kept, Sorted};
use crate::staged::{Layer, Staged};

/// docs/spec/storage/segments.md, Sorted
#[derive(Clone, Default)]
pub(crate) struct Mem {
    pub(crate) memtable: Rc<Memtable>,
    /// docs/spec/storage/segments.md, Sorted
    pub(crate) sealed: Option<Sealed>,
    pub(crate) sorted: Option<Arc<Sorted>>,
    pub(crate) ranges: Ranged,
    /// docs/spec/storage/lsm.yaml, Merged
    pub(crate) pierced: Notes,
}

/// docs/spec/storage/segments.md, Sorted
pub(crate) struct Sealed {
    memtable: Rc<Memtable>,
    pierced: Notes,
    /// The writer's sort of it; a clone, which only reads, holds none.
    draft: Option<Box<Draft>>,
}

impl Clone for Sealed {
    fn clone(&self) -> Self {
        Self {
            memtable: Rc::clone(&self.memtable),
            pierced: self.pierced.clone(),
            draft: None,
        }
    }
}

/// Walks the segments newest first, each with what `kept` holds for it, to the first `probe` finds
/// `key` in or whose range deletions cover it.
///
/// docs/spec/storage/lsm.yaml, Point
fn fall<N>(
    segments: &[Rc<Segment>],
    kept: impl IntoIterator<Item = N>,
    key: &[u8],
    probe: &mut dyn FnMut(&Segment, N) -> Result<bool, Error>,
) -> Result<(), Error> {
    for (segment, kept) in segments.iter().zip(kept) {
        if probe(segment, kept)? || segment.ranges().covers(key) {
            break;
        }
    }
    Ok(())
}

/// docs/spec/storage/segments.md, Weight
pub(crate) fn hidden(
    older: &[Rc<Segment>],
    key: &[u8],
    filtered: fn(&[u8]) -> bool,
    held: &mut [Near],
) -> Result<u64, Error> {
    let hash = filter::probe(key, filtered);
    let mut work = None;
    fall(older, held, key, &mut |segment, block| {
        work = segment.weigh(key, hash, block)?;
        Ok(work.is_some())
    })?;
    Ok(work.unwrap_or_default())
}

/// docs/spec/storage/segments.md, Sorted
pub(crate) type Nears = Numbered<u64, Near>;

/// docs/spec/storage/segments.md, Sorted
pub(crate) struct Below<'a> {
    frozen: Option<&'a Mem>,
    segments: &'a [Rc<Segment>],
    filtered: fn(&[u8]) -> bool,
    held: Vec<Near>,
}

impl<'a> Below<'a> {
    pub(crate) fn new(
        frozen: Option<&'a Mem>,
        segments: &'a [Rc<Segment>],
        filtered: fn(&[u8]) -> bool,
    ) -> Self {
        Self {
            frozen,
            segments,
            filtered,
            held: segments.iter().map(|_| Near::default()).collect(),
        }
    }

    /// docs/spec/storage/segments.md, Sorted
    pub(crate) fn resume(&mut self, kept: &mut Nears) {
        self.held.clear();
        self.held.extend(
            self.segments
                .iter()
                .map(|segment| kept.remove(&segment.id).unwrap_or_default()),
        );
        kept.clear();
    }

    /// docs/spec/storage/segments.md, Sorted
    pub(crate) fn keep(&mut self, kept: &mut Nears) {
        kept.clear();
        kept.extend(
            self.segments
                .iter()
                .zip(&mut self.held)
                .map(|(segment, near)| (segment.id, std::mem::take(near))),
        );
    }

    pub(crate) fn hides(&mut self, key: &[u8]) -> Result<bool, Error> {
        if let Some(frozen) = self.frozen
            && let Some(held) = frozen.find(key, u64::MAX)?
        {
            return Ok(held.value().is_some());
        }
        Ok(hidden(self.segments, key, self.filtered, &mut self.held)? > 0)
    }
}

/// docs/spec/storage/lsm.yaml, Fragments
static UNRANGED: Ranged = Ranged::EMPTY;

/// docs/spec/storage/segments.md, Clear
#[derive(Default)]
pub(crate) struct Walk {
    pub(crate) stepped: u64,
    pub(crate) wasted: u64,
    /// The first and last deleted keys, in the walk's order.
    ///
    /// docs/spec/storage/segments.md, Clear
    pub(crate) dead: Option<[Vec<u8>; 2]>,
    /// docs/spec/storage/lsm.yaml, Buried
    pub(crate) run: bool,
}

impl Walk {
    /// docs/spec/storage/segments.md, Clear
    pub(crate) fn span(self) -> Option<Span> {
        let mut ends = self.dead?;
        ends.sort_unstable();
        let [lower, mut upper] = ends;
        upper.push(0);
        Some((lower.into(), upper.into()))
    }
}

/// docs/spec/storage/segments.md, Clear
pub(crate) type Span = (Box<[u8]>, Box<[u8]>);

impl Mem {
    pub(crate) fn write(&mut self, key: &[u8], value: Option<crate::memtable::Placed>, stamp: u64) {
        if self.ranges.older(key, stamp) {
            self.pierced.note(key);
        }
        self.memtable.write(key, value, stamp);
    }

    /// docs/spec/storage/segments.md, Memtable
    pub(crate) fn shelve<'a>(
        &self,
        points: impl Iterator<Item = (&'a [u8], Option<&'a [u8]>)> + Clone,
    ) -> crate::memtable::Along {
        self.memtable.hold(points.clone().map(|(key, _)| key.len()));
        crate::memtable::Along::new(self.memtable.shelve(crate::memtable::packed(
            points.filter_map(|(_, value)| value),
        )))
    }

    /// docs/spec/storage/lsm.yaml, Fragments
    pub(crate) fn delete_range(&mut self, lower: &[u8], upper: &[u8], stamp: u64) {
        self.ranges.paint(lower, upper, stamp);
        self.pierced.erase(lower, upper);
        if let Some(sealed) = &mut self.sealed {
            sealed.pierced.erase(lower, upper);
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.memtable.is_empty()
            && self.sealed.is_none()
            && self.sorted.is_none()
            && self.ranges.is_empty()
    }

    pub(crate) fn memtables(&self) -> impl Iterator<Item = &Memtable> {
        let sealed = self.sealed.as_ref().map(|sealed| &*sealed.memtable);
        std::iter::once(&*self.memtable).chain(sealed)
    }

    fn draft(&self) -> Option<&Draft> {
        self.sealed.as_ref()?.draft.as_deref()
    }

    /// docs/spec/storage/segments.md, Sorted
    pub(crate) fn settle(
        &mut self,
        before: usize,
        stamp: u64,
        below: &mut Below<'_>,
    ) -> Result<(), Error> {
        let held = self.memtable.held();
        if let Some(Sealed {
            memtable: sealed,
            draft: Some(draft),
            ..
        }) = &self.sealed
        {
            let room = sealed.held().saturating_sub(before) as u64;
            let part = held.saturating_sub(before) as u64;
            let budget = crate::engine::Engine::share(draft.left(), part, room).max(1);
            self.sort(budget, below)?;
        }
        let sorted = self.sorted.as_deref().map_or_default(Sorted::held);
        if self.sealed.is_none() && !self.memtable.is_empty() && held >= sorted {
            let memtable = std::mem::take(&mut self.memtable);
            let draft = Draft::new(&memtable, self.sorted.as_deref(), stamp);
            self.sealed = Some(Sealed {
                memtable,
                pierced: std::mem::take(&mut self.pierced),
                draft: Some(Box::new(draft)),
            });
        }
        Ok(())
    }

    /// docs/spec/storage/segments.md, Sorted
    pub(crate) fn sort(&mut self, budget: u64, below: &mut Below<'_>) -> Result<bool, Error> {
        let Some(Sealed {
            memtable,
            draft: Some(draft),
            ..
        }) = &mut self.sealed
        else {
            return Ok(false);
        };
        below.resume(&mut draft.near);
        let advanced = draft.advance(
            memtable,
            self.sorted.as_deref(),
            &self.ranges,
            below,
            budget,
        );
        below.keep(&mut draft.near);
        let Some(sorted) = advanced? else {
            return Ok(false);
        };
        self.sorted = Some(Arc::new(sorted));
        self.sealed = None;
        Ok(true)
    }

    /// docs/spec/storage/lsm.yaml, Backlog
    pub(crate) fn slack(&self) -> u64 {
        (self.memtables().map(Memtable::slack).sum::<usize>()
            + self.sorted.as_deref().map_or_default(Sorted::slack)
            + self.draft().map_or_default(Draft::slack)) as u64
    }

    /// docs/spec/storage/maintenance.md, Owed
    pub(crate) fn drafting(&self) -> u64 {
        self.draft().map_or_default(Draft::left)
    }

    /// docs/spec/storage/segments.md, Sorted
    pub(crate) fn hold(&mut self) {
        *self = self.clone();
    }

    /// docs/spec/storage/segments.md, Weight
    pub(crate) fn work(&self) -> u64 {
        self.memtables().map(Memtable::work).sum::<u64>()
            + self.sorted.as_deref().map_or_default(Sorted::work)
    }

    /// docs/spec/storage/segments.md, Weight
    pub(crate) fn deleted(&self) -> (u64, u64) {
        let (deleted, work) = self
            .sorted
            .as_deref()
            .map_or_default(|sorted| (sorted.deleted(), sorted.deleted_work()));
        (
            self.memtables().map(Memtable::deleted).sum::<u64>() + deleted,
            self.memtables().map(Memtable::deleted_work).sum::<u64>() + work,
        )
    }

    /// docs/spec/storage/segments.md, Weight
    pub(crate) fn len(&self) -> usize {
        self.memtables().map(Memtable::len).sum::<usize>()
            + self.sorted.as_deref().map_or_default(Sorted::len)
    }

    /// What this mem says of `key`; `None` where it says nothing.
    ///
    /// docs/spec/storage/lsm.yaml, Point
    fn find(&self, key: &[u8], stamp: u64) -> Result<Option<Kept<'_>>, Error> {
        for memtable in self.memtables() {
            if let Some(spot) = memtable.get(key, stamp) {
                let (at, write) = memtable.stamp(spot);
                let value = write.then(|| memtable.value(spot));
                return Ok(Some(self.standing(key, at, value)));
            }
        }
        if let Some(sorted) = &self.sorted {
            let _read = Probe::phase("lsm run read");
            if let Some(held) = sorted.get(key)? {
                return Ok(Some(self.standing(key, sorted.stamp, held.value())));
            }
        }
        Ok(self.ranges.covers(key).then_some(Kept::Deleted))
    }

    /// An entry under a range deletion stamped after it reads as deleted.
    fn standing<'a>(&self, key: &[u8], at: u64, value: Option<&'a [u8]>) -> Kept<'a> {
        value
            .filter(|_| !self.ranges.hides(key, at))
            .map_or(Kept::Deleted, Kept::Value)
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
            let copies = Copies {
                cursor,
                mem: self,
                descending,
                key: spare.keys.pop().unwrap_or_default(),
            };
            Member::new(Source::Mem(copies), &UNRANGED)
        };
        let sealed = self.sealed.as_ref();
        let sealed = sealed.map(|sealed| (&*sealed.memtable, &sealed.pierced));
        for (memtable, pierced) in std::iter::once((&*self.memtable, &self.pierced)).chain(sealed) {
            let entries = memtable.range(lower, upper, descending, stamp);
            members.push(copies(Cursor::Fresh(memtable, pierced, entries)));
        }
        if let Some(sorted) = &self.sorted {
            let walk = spare.walks.pop().unwrap_or_default();
            let entries = sorted.entries((lower, upper), descending, walk);
            members.push(copies(Cursor::Sorted(entries, sorted.stamp)));
        }
        // The range deletions hide only what comes after this mem: its own entries compare stamps.
        members.push(Member::new(Source::Empty, &self.ranges));
    }
}

/// docs/spec/storage/lsm.yaml, Scanned
enum Cursor<'a> {
    Fresh(&'a Memtable, &'a Notes, crate::memtable::Entries<'a>),
    Sorted(crate::sorted::Entries<'a>, u64),
}

/// docs/spec/storage/lsm.yaml, Scanned
pub(crate) struct Copies<'a> {
    cursor: Cursor<'a>,
    mem: &'a Mem,
    descending: bool,
    /// Reused each step: the merge drops a member's item before it asks for the next.
    key: Arc<Copied>,
}

/// docs/spec/storage/lsm.yaml, Scanned
#[derive(Default, Clone)]
pub(crate) struct Copied {
    pub(crate) key: Vec<u8>,
}

impl<'a> Cursor<'a> {
    /// The next entry's value, its key copied into `key`; an entry a range deletion hides moves
    /// the cursor past the deletion.
    ///
    /// docs/spec/storage/lsm.yaml, Scanned, Fragments
    #[expect(
        clippy::option_option,
        reason = "the walk's end and a deletion are both answers a step gives"
    )]
    fn read(
        &mut self,
        mem: &'a Mem,
        descending: bool,
        key: &mut Vec<u8>,
    ) -> Result<Option<Option<&'a [u8]>>, Error> {
        key.clear();
        let entry = match self {
            Self::Fresh(memtable, _, entries) => entries.next_into(key).map(|spot| {
                let (at, write) = memtable.stamp(spot);
                (write.then(|| memtable.value(spot)), at)
            }),
            Self::Sorted(entries, stamp) => {
                entries.next_into(key)?.map(|held| (held.value(), *stamp))
            }
        };
        let Some((value, at)) = entry else {
            return Ok(None);
        };
        let Some((lower, upper)) = mem.ranges.hiding(key, at) else {
            return Ok(Some(value));
        };
        let edges = (Bound::Included(upper), Bound::Excluded(lower));
        let (edge, _) = walked(descending, edges);
        match self {
            Self::Fresh(_, pierced, entries) => {
                let pierced: &'a Notes = pierced;
                let noted = pierced
                    .after(key, descending)
                    .filter(|noted| (lower..upper).contains(noted));
                entries.seek(noted.map_or(edge, Bound::Included));
            }
            Self::Sorted(entries, _) => entries.seek(edge),
        }
        Ok(Some(None))
    }
}

impl Copies<'_> {
    /// docs/spec/storage/lsm.yaml, Scanned
    pub(crate) fn spare(self, spare: &mut Buffers) {
        spare.keys.push(self.key);
        if let Cursor::Sorted(entries, _) = self.cursor {
            spare.walks.push(entries.buffers());
        }
    }
}

impl<'a> Iterator for Copies<'a> {
    type Item = Result<Item<'a>, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        let key = &mut Arc::make_mut(&mut self.key).key;
        let read = self.cursor.read(self.mem, self.descending, key);
        read.map(|read| read.map(|value| Item::Copied(Arc::clone(&self.key), value)))
            .transpose()
    }
}

/// A segment's point read, given what the batch keeps for it, the key's hash and the visit.
type Read<'a, N> =
    dyn FnMut(&Segment, N, Option<u64>, &mut dyn FnMut(Option<&[u8]>)) -> Result<bool, Error> + 'a;

/// docs/spec/storage/lsm.yaml, Versioned
pub(crate) struct Version {
    pub(crate) live: Mem,
    pub(crate) frozen: Option<Mem>,
    /// docs/spec/storage/lsm.yaml, Versioned
    pub(crate) segments: Rc<[Rc<Segment>]>,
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

    /// The newest answer for `key` below the transaction: the mems', else the first segment's
    /// that `read` finds it in. True once a live value was visited.
    ///
    /// docs/spec/storage/lsm.yaml, Point
    fn point<N>(
        &self,
        key: &[u8],
        kept: impl IntoIterator<Item = N>,
        visit: &mut dyn FnMut(&[u8]),
        read: &mut Read<'_, N>,
    ) -> Result<bool, Error> {
        let mut live = false;
        let mut show = |value: Option<&[u8]>| {
            if let Some(value) = value {
                visit(value);
                live = true;
            }
        };
        for mem in self.mems() {
            if let Some(held) = mem.find(key, self.stamp)? {
                show(held.value());
                return Ok(live);
            }
        }
        let hash = filter::probe(key, self.filtered);
        fall(&self.segments, kept, key, &mut |segment, kept| {
            read(segment, kept, hash, &mut show)
        })?;
        Ok(live)
    }

    /// docs/spec/storage/lsm.yaml, Point
    pub(crate) fn read_with(
        &self,
        key: &[u8],
        admit: Admit,
        visit: &mut dyn FnMut(&[u8]),
    ) -> Result<bool, Error> {
        let kept = std::iter::repeat(());
        self.point(key, kept, visit, &mut |segment, (), hash, show| {
            segment.read(key, hash, admit, show)
        })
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
        for (at, &key) in keys.iter().enumerate() {
            let staged = overlay
                .get(key)
                .or_else(|| overlay.ranges.covers(key).then_some(Staged::Deleted));
            match staged {
                Some(Staged::Value(value)) => visit(at, value),
                Some(Staged::Deleted) => {}
                None => {
                    let reach = Reach {
                        last,
                        remaining: keys.len() - at,
                    };
                    let seeks = &mut seeks;
                    self.point(
                        key,
                        &mut held,
                        &mut |value| visit(at, value),
                        &mut |segment, block, hash, show| {
                            segment.read_near(key, hash, block, reach, seeks, admit, show)
                        },
                    )?;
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
            return Ok(Walk::default());
        }
        let descending = order == Order::Desc;
        let ends = walked(descending, (lower, upper));
        let segments = self.segments.len();
        let Scratch {
            lanes,
            members,
            heap,
            buffers,
            dead,
            runs,
            stop,
        } = scratch;
        dead.count = 0;
        runs.begin();
        lanes.resize_with(lanes.len().max(segments), || Lane::new(segments));
        let mut sources: Vec<Member<'_>> = std::mem::take(members);
        // Each mem gives at most four: two memtables, its run and its range deletions.
        sources.reserve(1 + 4 * self.mems().count() + segments);
        sources.push(Member::new(
            Source::Overlay(overlay.within(lower, upper, descending)),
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
            lane.reset(segments);
            sources.push(Member::new(
                segment.range(lower, upper, descending, lane, admit),
                segment.ranges(),
            ));
        }
        let mut merge = Merge::new(sources, std::mem::take(heap), descending);
        let mut visited = 0;
        let mut stepped = 0;
        let mut take = |key: &[u8], value: Option<&[u8]>| {
            if visited >= limit {
                return ControlFlow::Break(());
            }
            stepped += 1;
            let Some(value) = value else {
                runs.run.add(key);
                dead.add(key);
                return ControlFlow::Continue(());
            };
            visited += 1;
            runs.live(key, ends, descending);
            if visit(key, value).is_break() || visited >= limit {
                return ControlFlow::Break(());
            }
            ControlFlow::Continue(())
        };
        if merge.walk(stop, &mut take)? {
            runs.end(ends, descending);
        }
        let fair = visited as u64 + RESTART as u64;
        let wasted = (dead.count + merge.hidden()).saturating_sub(fair);
        let (sources, heads) = merge.into_parts();
        // docs/spec/storage/lsm.yaml, Scanned
        *heap = heads
            .into_iter()
            .filter_map(|head| {
                drop(head);
                None::<Headed<'static>>
            })
            .collect();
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
            dead: (dead.count > 0 && wasted >= fair)
                .then(|| [&mut dead.first, &mut dead.last].map(std::mem::take)),
            run: runs.found(),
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

/// docs/spec/storage/lsm.yaml, Scanned
#[derive(Default)]
pub struct Scratch {
    lanes: Vec<Lane>,
    members: Vec<Member<'static>>,
    heap: Vec<Headed<'static>>,
    buffers: Buffers,
    /// The deleted keys the whole walk passed.
    dead: Dead,
    runs: Runs,
    /// docs/spec/storage/lsm.yaml, Scanned
    stop: Vec<u8>,
}

/// The deleted keys a walk passed: how many, and the first and last in its order.
#[derive(Default)]
struct Dead {
    count: u64,
    first: Vec<u8>,
    last: Vec<u8>,
}

impl Dead {
    fn add(&mut self, key: &[u8]) {
        if self.count == 0 {
            self.first.clear();
            self.first.extend_from_slice(key);
        }
        self.count += 1;
        self.last.clear();
        self.last.extend_from_slice(key);
    }
}

/// docs/spec/storage/lsm.yaml, Buried
#[derive(Default)]
struct Runs {
    /// The deleted keys since the last live one.
    run: Dead,
    start: Start,
    longest: u64,
    lower: Vec<u8>,
    upper: Vec<u8>,
}

/// docs/spec/storage/lsm.yaml, Buried
#[derive(Default, Clone, Copy)]
enum Start {
    #[default]
    Bound,
    Live,
}

impl Runs {
    fn begin(&mut self) {
        self.run.count = 0;
        self.start = Start::Bound;
        self.longest = 0;
    }

    /// `near` and `far` are the scan's bounds as the walk meets them.
    fn live(&mut self, key: &[u8], (near, _): (Bound<&[u8]>, Bound<&[u8]>), descending: bool) {
        self.close(near, Bound::Excluded(key), descending);
        self.start = Start::Live;
    }

    fn end(&mut self, (near, far): (Bound<&[u8]>, Bound<&[u8]>), descending: bool) {
        self.close(near, far, descending);
    }

    /// Ends the run at `ahead` and, where it is the longest yet, holds the half-open range it
    /// proves dead.
    ///
    /// docs/spec/storage/lsm.yaml, Buried
    fn close(&mut self, near: Bound<&[u8]>, ahead: Bound<&[u8]>, descending: bool) {
        let dead = std::mem::take(&mut self.run.count);
        if dead <= self.longest.max(1) {
            return;
        }
        self.longest = dead;
        let behind = match self.start {
            Start::Bound => near,
            Start::Live => Bound::Included(self.run.first.as_slice()),
        };
        let (low, high) = walked(descending, (behind, ahead));
        let (_, highest) = walked(descending, (&self.run.first, &self.run.last));
        let (key, past) = match low {
            Bound::Included(key) => (key, false),
            Bound::Excluded(key) => (key, true),
            Bound::Unbounded => (&[][..], false),
        };
        edge(&mut self.lower, key, past);
        let (key, past) = match high {
            Bound::Excluded(key) => (key, false),
            Bound::Included(key) => (key, true),
            Bound::Unbounded => (highest.as_slice(), true),
        };
        edge(&mut self.upper, key, past);
    }

    fn found(&self) -> bool {
        self.longest > 0 && self.lower < self.upper
    }
}

/// Writes `key`, or with `past` the first key after it.
fn edge(out: &mut Vec<u8>, key: &[u8], past: bool) {
    out.clear();
    out.extend_from_slice(key);
    out.resize(key.len() + usize::from(past), 0);
}

impl Scratch {
    /// docs/spec/storage/lsm.yaml, Buried
    pub(crate) fn run(&self) -> (&[u8], &[u8]) {
        (&self.runs.lower, &self.runs.upper)
    }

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
