//! docs/spec/storage/lsm.yaml, Versioned

use std::ops::{Bound, ControlFlow};
use std::sync::Arc;

use crate::Error;
use crate::cache::Numbered;
use crate::engine::{Admit, Order, Visit};
use crate::filter;
use crate::frame::{Item, Source};
use crate::memtable::Memtable;
use crate::merge::{Member, Merge};
use crate::notes::Notes;
use crate::ranged::Ranged;
use crate::segment::{Lane, Near, RESTART, Reach, Segment};
use crate::sorted::{Draft, Kept, Sorted};
use crate::staged::{Layer, Staged};

/// docs/spec/storage/segments.md, Sorted
pub(crate) struct Mem {
    pub(crate) memtable: Arc<Memtable>,
    /// docs/spec/storage/segments.md, Sorted
    pub(crate) sealed: Option<Sealed>,
    pub(crate) sorted: Option<Arc<Sorted>>,
    pub(crate) ranges: Ranged,
    /// docs/spec/storage/lsm.yaml, Merged
    pub(crate) pierced: Notes,
    /// docs/spec/storage/lsm.yaml, Counted, Slabs, Backlog
    #[cfg(feature = "counters")]
    pub(crate) installing: Option<Install>,
}

/// docs/spec/storage/lsm.yaml, Counted, Slabs, Backlog
#[cfg(feature = "counters")]
pub(crate) struct Install {
    pub(crate) reserved: u64,
    pub(crate) own: u64,
    pub(crate) installed: u64,
}

/// docs/spec/storage/segments.md, Sorted
pub(crate) enum Sealed {
    Drafted(Arc<Memtable>, Notes, Box<Draft>),
    Held(Arc<Memtable>, Notes),
}

impl Sealed {
    pub(crate) fn memtable(&self) -> &Memtable {
        self.layer().0
    }

    fn layer(&self) -> (&Memtable, &Notes) {
        match self {
            Self::Drafted(memtable, pierced, _) | Self::Held(memtable, pierced) => {
                (memtable, pierced)
            }
        }
    }
}

impl Clone for Mem {
    fn clone(&self) -> Self {
        Self {
            memtable: Arc::clone(&self.memtable),
            sealed: self.sealed.as_ref().map(|sealed| match sealed {
                Sealed::Drafted(memtable, pierced, _) | Sealed::Held(memtable, pierced) => {
                    Sealed::Held(Arc::clone(memtable), pierced.clone())
                }
            }),
            sorted: self.sorted.clone(),
            ranges: self.ranges.clone(),
            pierced: self.pierced.clone(),
            #[cfg(feature = "counters")]
            installing: None,
        }
    }
}

impl Default for Mem {
    fn default() -> Self {
        Self {
            memtable: Arc::new(Memtable::default()),
            sealed: None,
            sorted: None,
            ranges: Ranged::default(),
            pierced: Notes::default(),
            #[cfg(feature = "counters")]
            installing: None,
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
pub(crate) type Nears = Numbered<u64, Near>;

/// docs/spec/storage/segments.md, Sorted
fn resume(older: &[Arc<Segment>], held: &mut [Near], kept: &mut Nears) {
    for (segment, near) in older.iter().zip(held) {
        if let Some(found) = kept.remove(&segment.id) {
            *near = found;
        }
    }
    kept.clear();
}

/// docs/spec/storage/segments.md, Sorted
fn keep(older: &[Arc<Segment>], held: &mut [Near], kept: &mut Nears) {
    kept.clear();
    kept.extend(
        older
            .iter()
            .zip(held)
            .map(|(segment, near)| (segment.id, std::mem::take(near))),
    );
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

    /// docs/spec/storage/segments.md, Sorted
    pub(crate) fn resume(&mut self, kept: &mut Nears) {
        resume(self.segments, &mut self.held, kept);
    }

    /// docs/spec/storage/segments.md, Sorted
    pub(crate) fn keep(&mut self, kept: &mut Nears) {
        keep(self.segments, &mut self.held, kept);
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
    /// docs/spec/storage/lsm.yaml, Buried
    pub(crate) run: bool,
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
        if let Some(Sealed::Drafted(_, pierced, _) | Sealed::Held(_, pierced)) = &mut self.sealed {
            pierced.erase(lower, upper);
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.memtable.is_empty()
            && self.sealed.is_none()
            && self.sorted.is_none()
            && self.ranges.is_empty()
    }

    pub(crate) fn memtables(&self) -> impl Iterator<Item = &Memtable> {
        std::iter::once(&*self.memtable).chain(self.sealed.as_ref().map(Sealed::memtable))
    }

    /// docs/spec/storage/segments.md, Sorted
    pub(crate) fn settle(
        &mut self,
        before: usize,
        stamp: u64,
        below: &mut Below<'_>,
    ) -> Result<(), Error> {
        let held = self.memtable.held();
        if let Some(Sealed::Drafted(sealed, _, draft)) = &self.sealed {
            let room = sealed.held().saturating_sub(before) as u64;
            let part = held.saturating_sub(before) as u64;
            let budget = crate::engine::Engine::share(draft.left(), part, room).max(1);
            if !self.sort(budget, below)? {
                return Ok(());
            }
        }
        let sorted = self.sorted.as_deref().map_or_default(Sorted::held);
        if self.sealed.is_some() || self.memtable.is_empty() || held < sorted {
            return Ok(());
        }
        let sealed = std::mem::take(&mut self.memtable);
        let pierced = std::mem::take(&mut self.pierced);
        let draft = Draft::new(&sealed, self.sorted.as_deref(), stamp);
        self.sealed = Some(Sealed::Drafted(sealed, pierced, Box::new(draft)));
        Ok(())
    }

    /// docs/spec/storage/segments.md, Sorted
    pub(crate) fn sort(&mut self, budget: u64, below: &mut Below<'_>) -> Result<bool, Error> {
        let Some(Sealed::Drafted(sealed, _, draft)) = &mut self.sealed else {
            return Ok(false);
        };
        below.resume(&mut draft.near);
        let advanced = draft.advance(sealed, self.sorted.as_deref(), &self.ranges, below, budget);
        below.keep(&mut draft.near);
        let Some(sorted) = advanced? else {
            return Ok(false);
        };
        #[cfg(feature = "counters")]
        {
            self.installing = Some(Install {
                reserved: (self.memtables().map(Memtable::held).sum::<usize>()
                    + self.sorted.as_deref().map_or_default(Sorted::held)
                    + sorted.held()) as u64,
                own: (self.memtables().map(Memtable::own).sum::<usize>()
                    + self.sorted.as_deref().map_or_default(Sorted::own)
                    + sorted.own()) as u64,
                installed: (sorted.held() - sorted.own()) as u64,
            });
        }
        self.sorted = Some(Arc::new(sorted));
        self.sealed = None;
        Ok(true)
    }

    /// docs/spec/storage/lsm.yaml, Counted, Backlog
    #[cfg(feature = "counters")]
    pub(crate) fn reserved(&self) -> u64 {
        let draft = match &self.sealed {
            Some(Sealed::Drafted(_, _, draft)) => draft.held(),
            Some(Sealed::Held(..)) | None => 0,
        };
        (self.memtables().map(Memtable::held).sum::<usize>()
            + self.sorted.as_deref().map_or_default(Sorted::held)
            + draft) as u64
    }

    /// docs/spec/storage/lsm.yaml, Backlog
    pub(crate) fn slack(&self) -> u64 {
        let draft = match &self.sealed {
            Some(Sealed::Drafted(_, _, draft)) => draft.slack(),
            Some(Sealed::Held(..)) | None => 0,
        };
        (self.memtables().map(Memtable::slack).sum::<usize>()
            + self.sorted.as_deref().map_or_default(Sorted::slack)
            + draft) as u64
    }

    /// docs/spec/storage/lsm.yaml, Counted, Backlog
    #[cfg(feature = "counters")]
    pub(crate) fn drafted(&self) -> u64 {
        match &self.sealed {
            Some(Sealed::Drafted(_, _, draft)) => draft.slack() as u64,
            Some(Sealed::Held(..)) | None => 0,
        }
    }

    /// docs/spec/storage/lsm.yaml, Counted, Backlog
    #[cfg(feature = "counters")]
    pub(crate) fn laid(&self) -> u64 {
        match &self.sealed {
            Some(Sealed::Drafted(_, _, draft)) => draft.laid() as u64,
            Some(Sealed::Held(..)) | None => 0,
        }
    }

    /// docs/spec/storage/lsm.yaml, Counted, Backlog
    #[cfg(feature = "counters")]
    pub(crate) fn own(&self) -> u64 {
        let draft = match &self.sealed {
            Some(Sealed::Drafted(_, _, draft)) => draft.own(),
            Some(Sealed::Held(..)) | None => 0,
        };
        (self.memtables().map(Memtable::own).sum::<usize>()
            + self.sorted.as_deref().map_or_default(Sorted::own)
            + draft) as u64
    }

    /// docs/spec/storage/maintenance.md, Owed
    pub(crate) fn drafting(&self) -> u64 {
        match &self.sealed {
            Some(Sealed::Drafted(_, _, draft)) => draft.left(),
            Some(Sealed::Held(..)) | None => 0,
        }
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

    fn find(&self, key: &[u8], stamp: u64) -> Result<Found<'_>, Error> {
        for memtable in self.memtables() {
            if let Some(spot) = memtable.get(key, stamp) {
                let (at, write) = memtable.stamp(spot);
                if !write || self.ranges.hides(key, at) {
                    return Ok(Found::Deleted);
                }
                return Ok(Found::Value(memtable.value(spot)));
            }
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
        let sealed = self.sealed.as_ref().map(Sealed::layer);
        let sorted = self
            .sorted
            .as_ref()
            .map(|sorted| (sorted, spare.walks.pop().unwrap_or_default()));
        let mut copies = |cursor| {
            Source::Mem(Copies {
                cursor,
                mem: self,
                descending,
                keys: [spare.keys.pop(), spare.keys.pop()],
            })
        };
        let fresh = 1 + usize::from(sealed.is_some());
        for (at, (memtable, pierced)) in std::iter::once((&*self.memtable, &self.pierced))
            .chain(sealed)
            .enumerate()
        {
            let ranges = if sorted.is_none() && at + 1 == fresh {
                &self.ranges
            } else {
                &UNRANGED
            };
            let cursor = Cursor::Fresh(
                memtable,
                pierced,
                memtable.range(lower, upper, descending, stamp),
            );
            members.push(Member::new(copies(cursor), ranges));
        }
        if let Some((sorted, walk)) = sorted {
            let cursor = Cursor::Sorted(
                sorted.entries((lower, upper), descending, walk),
                sorted.stamp,
            );
            members.push(Member::new(copies(cursor), &self.ranges));
        }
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
            Cursor::Fresh(memtable, _, entries) => {
                let Some(spot) = entries.next_into(key) else {
                    return Ok(None);
                };
                let (at, write) = memtable.stamp(spot);
                (write.then(|| memtable.value(spot)), at)
            }
            Cursor::Sorted(entries, stamp) => {
                let Some(held) = entries.next_into(key)? else {
                    return Ok(None);
                };
                (held.value(), *stamp)
            }
        };
        if !mem.ranges.hides(key, at) {
            return Ok(Some(held));
        }
        let Some((lower, upper)) = mem.ranges.fragment(key) else {
            return Ok(Some(None));
        };
        let descending = self.descending;
        let shown = |pierced: &'a Notes| {
            pierced
                .after(key, descending)
                .filter(|&at| if descending { at >= lower } else { at < upper })
                .map(Bound::Included)
        };
        let fragment = if descending {
            Bound::Excluded(lower)
        } else {
            Bound::Included(upper)
        };
        match &mut self.cursor {
            Cursor::Fresh(_, pierced, entries) => entries.seek(shown(pierced).unwrap_or(fragment)),
            Cursor::Sorted(entries, _) => entries.seek(fragment),
        }
        Ok(Some(None))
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
                run: false,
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
            runs,
            stop,
        } = scratch;
        runs.begin();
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
        let mut take = |key: &[u8], value: Option<&[u8]>| {
            if visited >= limit {
                return ControlFlow::Break(());
            }
            stepped += 1;
            if let Some(value) = value {
                visited += 1;
                runs.live(key, (lower, upper), descending);
                if visit(key, value).is_break() || visited >= limit {
                    return ControlFlow::Break(());
                }
            } else {
                runs.dead(key);
                if dead == 0 {
                    first.clear();
                    first.extend_from_slice(key);
                }
                dead += 1;
                last.clear();
                last.extend_from_slice(key);
            }
            ControlFlow::Continue(())
        };
        let ended = merge.walk(stop, &mut take)?;
        if ended {
            runs.end((lower, upper), descending);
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
    runs: Runs,
    /// docs/spec/storage/lsm.yaml, Scanned
    stop: Vec<u8>,
}

/// docs/spec/storage/lsm.yaml, Buried
#[derive(Default)]
struct Runs {
    from: Vec<u8>,
    last: Vec<u8>,
    dead: u64,
    start: Start,
    longest: u64,
    lower: Vec<u8>,
    upper: Vec<u8>,
}

/// docs/spec/storage/lsm.yaml, Buried
#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Start {
    #[default]
    Bound,
    Live,
}

/// docs/spec/storage/lsm.yaml, Buried
#[derive(Clone, Copy)]
enum End<'a> {
    Live(&'a [u8]),
    Bound,
}

impl Runs {
    fn begin(&mut self) {
        self.dead = 0;
        self.start = Start::Bound;
        self.longest = 0;
    }

    fn dead(&mut self, key: &[u8]) {
        if self.dead == 0 {
            self.from.clear();
            self.from.extend_from_slice(key);
        }
        self.dead += 1;
        self.last.clear();
        self.last.extend_from_slice(key);
    }

    fn live(&mut self, key: &[u8], bounds: (Bound<&[u8]>, Bound<&[u8]>), descending: bool) {
        self.close(End::Live(key), bounds, descending);
        self.start = Start::Live;
    }

    fn end(&mut self, bounds: (Bound<&[u8]>, Bound<&[u8]>), descending: bool) {
        self.close(End::Bound, bounds, descending);
    }

    /// docs/spec/storage/lsm.yaml, Buried
    fn close(
        &mut self,
        end: End<'_>,
        (lower, upper): (Bound<&[u8]>, Bound<&[u8]>),
        descending: bool,
    ) {
        let dead = std::mem::take(&mut self.dead);
        if dead < 2 || dead <= self.longest {
            return;
        }
        self.longest = dead;
        let (from, last) = (self.from.as_slice(), self.last.as_slice());
        let (near, far) = if descending {
            (upper, lower)
        } else {
            (lower, upper)
        };
        let started = match (self.start, near) {
            (Start::Bound, Bound::Included(bound)) => Edge::At(bound),
            (Start::Bound, Bound::Excluded(bound)) => Edge::Past(bound),
            (Start::Bound, Bound::Unbounded) if !descending => Edge::At(&[]),
            _ => Edge::At(from),
        };
        let ended = match (end, far) {
            (End::Live(key), _) | (End::Bound, Bound::Excluded(key)) => Edge::At(key),
            (End::Bound, Bound::Included(key)) => Edge::Past(key),
            (End::Bound, Bound::Unbounded) if descending => Edge::Past(&[]),
            (End::Bound, Bound::Unbounded) => Edge::Past(last),
        };
        let (low, high) = if descending {
            (ended.flip(), started.flip())
        } else {
            (started, ended)
        };
        low.write(&mut self.lower);
        high.write(&mut self.upper);
    }

    fn found(&self) -> bool {
        self.longest > 0 && self.lower < self.upper
    }
}

/// docs/spec/storage/lsm.yaml, Buried
#[derive(Clone, Copy)]
enum Edge<'a> {
    At(&'a [u8]),
    Past(&'a [u8]),
}

impl Edge<'_> {
    const fn flip(self) -> Self {
        match self {
            Self::At(key) => Self::Past(key),
            Self::Past(key) => Self::At(key),
        }
    }

    fn write(self, out: &mut Vec<u8>) {
        out.clear();
        match self {
            Self::At(key) => out.extend_from_slice(key),
            Self::Past(key) => {
                out.extend_from_slice(key);
                out.push(0);
            }
        }
    }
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
