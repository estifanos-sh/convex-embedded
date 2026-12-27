//! docs/spec/storage/lsm.yaml, Slabs; docs/spec/storage/segments.md, Sorted

use std::cmp::Ordering;
use std::convert::Infallible;
use std::ops::{Bound, ControlFlow, Range};

use crate::Error;
use crate::block::{Open, RESTART, bisect};
use crate::frame::length;
use crate::memtable::Memtable;
use crate::pages::Slabs;
use crate::probe::Probe;
use crate::ranged::Ranged;
use crate::segment::{View, past, rebuild, short};
use crate::staged::Id;

/// docs/spec/storage/lsm.yaml, Slabs
const BLOCK: usize = 4 * 1024;
/// docs/spec/storage/lsm.yaml, Slabs
const SLAB: usize = 4 * 64 * 1024 - 64;

pub(crate) struct Sorted {
    slabs: Box<[Vec<u8>]>,
    /// docs/spec/storage/lsm.yaml, Slabs
    blocks: Box<[Block]>,
    /// docs/spec/storage/lsm.yaml, Slabs
    restarts: Box<[Restart]>,
    /// docs/spec/storage/lsm.yaml, Slabs
    pub(crate) stamp: u64,
    tally: Tally,
    /// docs/spec/storage/lsm.yaml, Slabs, Backlog
    held: usize,
    /// docs/spec/storage/lsm.yaml, Backlog
    slack: usize,
}

/// What entries weigh.
#[derive(Clone, Copy, Default)]
pub(crate) struct Tally {
    pub(crate) len: u64,
    pub(crate) work: u64,
    pub(crate) deleted: u64,
    pub(crate) deleted_work: u64,
}

impl Tally {
    /// One entry, its `value` length or `None` for a deletion.
    ///
    /// docs/spec/storage/segments.md, Weight
    pub(crate) fn of(key: usize, value: Option<usize>) -> Self {
        let own = key as u64 + 9;
        let dead = u64::from(value.is_none());
        Self {
            len: 1,
            work: own + value.unwrap_or(0) as u64,
            deleted: dead,
            deleted_work: dead * own,
        }
    }

    pub(crate) fn add(&mut self, other: Self) {
        self.len += other.len;
        self.work += other.work;
        self.deleted += other.deleted;
        self.deleted_work += other.deleted_work;
    }

    pub(crate) fn take(&mut self, other: Self) {
        self.len -= other.len;
        self.work -= other.work;
        self.deleted -= other.deleted;
        self.deleted_work -= other.deleted_work;
    }
}

/// Where a block lies: its slab, and its bytes there.
#[derive(Clone, Copy)]
struct Block {
    slab: u32,
    start: u32,
    end: u32,
}

/// docs/spec/storage/lsm.yaml, Slabs
#[derive(Clone, Copy, Default)]
struct Restart {
    block: u32,
    at: u32,
}

/// docs/spec/storage/lsm.yaml, Slabs
#[derive(Default)]
struct Writer {
    slabs: Slabs,
    /// docs/spec/storage/lsm.yaml, Slabs
    left: usize,
    blocks: Vec<Block>,
    index: Vec<Restart>,
    /// docs/spec/storage/lsm.yaml, Slabs
    block: Open,
    open: Tally,
    tally: Tally,
}

impl Writer {
    /// docs/spec/storage/lsm.yaml, Slabs
    fn new(work: u64, entries: usize) -> Self {
        let work = usize::try_from(work).unwrap_or(usize::MAX);
        let blocks = work.div_ceil(BLOCK) + 1;
        let restarts = entries.div_ceil(RESTART) + blocks;
        Self {
            left: work.saturating_add(4 * restarts).saturating_add(4 * blocks),
            ..Self::default()
        }
    }

    fn push(&mut self, key: &[u8], value: Option<&[u8]>) {
        // docs/spec/storage/segments.md, Sorted
        if self.block.bytes.capacity() == 0 {
            self.block.bytes.reserve_exact(self.left.min(2 * BLOCK));
        }
        if let Some(at) = self.block.push(key, value) {
            self.index.push(Restart {
                block: length(self.blocks.len()),
                at,
            });
        }
        self.open.add(Tally::of(key.len(), value.map(<[u8]>::len)));
        if self.block.bytes.len() >= BLOCK {
            self.close();
        }
    }

    /// docs/spec/storage/lsm.yaml, Slabs
    fn close(&mut self) {
        if self.block.entries == 0 {
            return;
        }
        let mut block = std::mem::take(&mut self.block);
        let tally = std::mem::take(&mut self.open);
        block.close(&mut |bytes| self.lay(bytes, tally));
        self.block = block;
    }

    /// docs/spec/storage/segments.md, Sorted
    fn carry(&mut self, older: &Sorted, number: usize) -> Result<u64, Error> {
        self.close();
        let view = older.view(number);
        let mut tally = Tally::default();
        let mut at = 0;
        while at < view.end() {
            let (entry, next) = view.entry(at)?;
            tally.add(Tally::of(
                entry.shared + entry.suffix.len(),
                entry.value.map(|value| value.len()),
            ));
            at = next;
        }
        let block = length(self.blocks.len());
        self.index
            .extend((0..view.restarts()).map(|restart| Restart {
                block,
                at: length(view.restart(restart)),
            }));
        self.lay(older.laid(number), tally);
        Ok(tally.work)
    }

    fn lay(&mut self, bytes: &[u8], tally: Tally) {
        let (slab, start) = self.slabs.lay(bytes, self.left.min(SLAB));
        self.blocks.push(Block {
            slab: length(slab),
            start: length(start),
            end: length(start + bytes.len()),
        });
        self.tally.add(tally);
        self.left = self.left.saturating_sub(bytes.len());
    }

    fn finish(mut self, stamp: u64) -> Sorted {
        self.close();
        let slabs = self.slabs.finish();
        Sorted {
            held: self.slabs.reserved
                + self.blocks.len() * size_of::<Block>()
                + self.index.len() * size_of::<Restart>(),
            slack: self.slabs.reserved - self.slabs.laid,
            slabs,
            blocks: self.blocks.into_boxed_slice(),
            restarts: self.index.into_boxed_slice(),
            stamp,
            tally: self.tally,
        }
    }
}

/// docs/spec/storage/segments.md, Sorted
pub(crate) struct Draft {
    writer: Writer,
    walk: Walk,
    /// The sealed memtable's next node.
    node: Option<Id>,
    stamp: u64,
    left: u64,
    /// docs/spec/storage/segments.md, Sorted
    pub(crate) near: crate::version::Nears,
}

impl Draft {
    /// docs/spec/storage/segments.md, Sorted
    pub(crate) fn new(sealed: &Memtable, older: Option<&Sorted>, stamp: u64) -> Self {
        let work = older.map_or_default(Sorted::work) + sealed.work();
        Self {
            writer: Writer::new(work, older.map_or_default(Sorted::len) + sealed.len()),
            walk: Walk::default(),
            node: sealed.first(),
            stamp,
            left: work,
            near: crate::version::Nears::default(),
        }
    }

    /// docs/spec/storage/lsm.yaml, Backlog
    pub(crate) const fn slack(&self) -> usize {
        self.writer.slabs.reserved - self.writer.slabs.laid
    }

    /// docs/spec/storage/maintenance.md, Debt
    pub(crate) const fn left(&self) -> u64 {
        self.left
    }

    /// docs/spec/storage/segments.md, Sorted
    pub(crate) fn advance(
        &mut self,
        sealed: &Memtable,
        older: Option<&Sorted>,
        ranges: &Ranged,
        below: &mut crate::version::Below<'_>,
        mut budget: u64,
    ) -> Result<Option<Sorted>, Error> {
        let _sort = Probe::phase("lsm sort");
        let from = self.node;
        self.node = sealed.newest(from, &mut |key, at, value| {
            self.merge(older, ranges, Some(key), &mut budget)?;
            if budget == 0 {
                return Ok(ControlFlow::Break(()));
            }
            if !ranges.hides(key, at) && (value.is_some() || below.hides(key)?) {
                self.writer.push(key, value);
            }
            self.pay(&mut budget, cost(key, value));
            Ok(ControlFlow::Continue(()))
        })?;
        if self.node.is_some() || !self.merge(older, ranges, None, &mut budget)? {
            return Ok(None);
        }
        let done = std::mem::take(&mut self.writer);
        Ok(Some(done.finish(self.stamp)))
    }

    /// Takes in the older run's entries up to `bound`, the sealed memtable's next key, or all of
    /// them; `false` once the budget is spent with entries left.
    ///
    /// docs/spec/storage/segments.md, Sorted
    fn merge(
        &mut self,
        older: Option<&Sorted>,
        ranges: &Ranged,
        bound: Option<&[u8]>,
        budget: &mut u64,
    ) -> Result<bool, Error> {
        let Some(older) = older else {
            return Ok(true);
        };
        while let Some((held, next)) = self.walk.read(older)? {
            if *budget == 0 {
                return Ok(false);
            }
            let ahead = bound.map_or(Ordering::Less, |bound| self.walk.key.as_slice().cmp(bound));
            match ahead {
                Ordering::Greater => break,
                Ordering::Less
                    if self.walk.at == 0 && older.carries(&self.walk, bound, ranges)? =>
                {
                    let work = self.writer.carry(older, self.walk.block)?;
                    self.pay(budget, work);
                    self.walk.block += 1;
                }
                Ordering::Less => {
                    if !ranges.hides(&self.walk.key, older.stamp) {
                        self.writer.push(&self.walk.key, held.value());
                    }
                    self.pay(budget, cost(&self.walk.key, held.value()));
                    self.walk.at = next;
                }
                // The sealed memtable's version replaces it.
                Ordering::Equal => {
                    self.pay(budget, cost(&self.walk.key, held.value()));
                    self.walk.at = next;
                    break;
                }
            }
        }
        Ok(true)
    }

    fn pay(&mut self, budget: &mut u64, cost: u64) {
        *budget = budget.saturating_sub(cost);
        self.left = self.left.saturating_sub(cost);
    }
}

/// docs/spec/storage/segments.md, Weight
fn cost(key: &[u8], value: Option<&[u8]>) -> u64 {
    (key.len() + value.map_or_default(<[u8]>::len) + 9) as u64
}

impl Sorted {
    /// docs/spec/storage/segments.md, Sorted
    fn carries(&self, walk: &Walk, bound: Option<&[u8]>, ranges: &Ranged) -> Result<bool, Error> {
        let next = self
            .blocks
            .get(walk.block + 1)
            .map(|_| self.view(walk.block + 1).restart_key(0))
            .transpose()?;
        let below = bound.is_none_or(|bound| next.is_some_and(|next| next <= bound));
        Ok(below && !ranges.touches(&walk.key, next, self.stamp))
    }

    fn view(&self, block: usize) -> View<'_> {
        View::new(self.laid(block))
    }

    fn laid(&self, block: usize) -> &[u8] {
        let Some(&Block { slab, start, end }) = self.blocks.get(block) else {
            return &[];
        };
        let laid = self.slabs.get(slab as usize).map_or_default(Vec::as_slice);
        laid.get(start as usize..end as usize).unwrap_or_default()
    }

    /// The restarts whose key is at or before `key`.
    ///
    /// docs/spec/storage/lsm.yaml, Slabs
    fn below(&self, key: &[u8]) -> usize {
        let restarts = &*self.restarts;
        let Ok(below) = bisect(restarts.len(), |middle| {
            Ok::<_, Infallible>(
                restarts
                    .get(middle)
                    .is_some_and(|&restart| self.restart_key(restart) <= key),
            )
        });
        below
    }

    /// The restart run numbered `number`: its block, and where it starts and stops there.
    fn run(&self, number: usize) -> Option<(usize, View<'_>, (usize, usize))> {
        let restart = self.restarts.get(number)?;
        let view = self.view(restart.block as usize);
        let stop = match self.restarts.get(number + 1) {
            Some(next) if next.block == restart.block => next.at as usize,
            _ => view.end(),
        };
        Some((restart.block as usize, view, (restart.at as usize, stop)))
    }

    /// docs/spec/storage/lsm.yaml, Slabs
    fn restart_key(&self, restart: Restart) -> &[u8] {
        let from = restart.at as usize + 1;
        let laid = self.laid(restart.block as usize);
        value::Lax::new(laid.get(from..).unwrap_or_default())
            .field()
            .unwrap_or_default()
    }

    /// docs/spec/storage/lsm.yaml, Slabs
    pub(crate) fn get(&self, key: &[u8]) -> Result<Option<Kept<'_>>, Error> {
        let Some((_, view, run)) = self.below(key).checked_sub(1).and_then(|at| self.run(at))
        else {
            return Ok(None);
        };
        let mut found = None;
        view.walk(key, run, &mut |value| {
            found = Some(Kept::new(value));
        })?;
        Ok(found)
    }

    /// docs/spec/storage/lsm.yaml, Slabs
    pub(crate) fn entries<'a>(
        &'a self,
        (lower, upper): (Bound<&'a [u8]>, Bound<&'a [u8]>),
        descending: bool,
        buffers: Buffers,
    ) -> Entries<'a> {
        let Buffers { key, run, keys } = buffers;
        let (from, to) = if descending {
            (upper, lower)
        } else {
            (lower, upper)
        };
        Entries {
            sorted: self,
            from,
            to,
            descending,
            pass: Pass::Fresh,
            walk: Walk {
                block: 0,
                at: 0,
                key,
            },
            run,
            keys,
        }
    }

    /// docs/spec/storage/lsm.yaml, Slabs
    pub(crate) fn len(&self) -> usize {
        usize::try_from(self.tally.len).unwrap_or(usize::MAX)
    }

    /// docs/spec/storage/lsm.yaml, Slabs
    pub(crate) const fn work(&self) -> u64 {
        self.tally.work
    }

    pub(crate) const fn deleted(&self) -> u64 {
        self.tally.deleted
    }

    pub(crate) const fn deleted_work(&self) -> u64 {
        self.tally.deleted_work
    }

    /// docs/spec/storage/lsm.yaml, Slabs, Backlog
    pub(crate) const fn held(&self) -> usize {
        self.held
    }

    /// docs/spec/storage/lsm.yaml, Backlog
    pub(crate) const fn slack(&self) -> usize {
        self.slack
    }

    /// docs/spec/storage/lsm.yaml, Counted
    #[cfg(feature = "counters")]
    pub(crate) fn values(&self) -> Result<u64, Error> {
        let mut entries = self.entries(
            (Bound::Unbounded, Bound::Unbounded),
            false,
            Buffers::default(),
        );
        let (mut key, mut values) = (Vec::new(), 0);
        while let Some(value) = entries.next_into(&mut key)? {
            values += value.value().map_or_default(<[u8]>::len) as u64;
            key.clear();
        }
        Ok(values)
    }
}

/// docs/spec/storage/lsm.yaml, Slabs
#[derive(Default)]
struct Walk {
    block: usize,
    /// docs/spec/storage/lsm.yaml, Slabs
    at: usize,
    key: Vec<u8>,
}

impl Walk {
    /// The entry at the walk's place, its key in `self.key`, and the place after it.
    ///
    /// docs/spec/storage/lsm.yaml, Slabs
    #[inline]
    fn read<'a>(&mut self, sorted: &'a Sorted) -> Result<Option<(Kept<'a>, usize)>, Error> {
        let mut view = sorted.view(self.block);
        while self.at >= view.end() {
            if self.block + 1 >= sorted.blocks.len() {
                return Ok(None);
            }
            self.block += 1;
            self.at = 0;
            view = sorted.view(self.block);
        }
        let (entry, next) = view.entry(self.at)?;
        rebuild(&mut self.key, &entry)?;
        Ok(Some((Kept::of(view, entry.value)?, next)))
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn overrun() -> Error {
    Error::corrupt("a sorted run", "an entry overruns its block")
}

/// docs/spec/storage/lsm.yaml, Slabs
#[derive(Clone, Copy)]
pub(crate) enum Kept<'a> {
    Value(&'a [u8]),
    Deleted,
}

impl<'a> Kept<'a> {
    const fn new(value: Option<&'a [u8]>) -> Self {
        match value {
            Some(value) => Self::Value(value),
            None => Self::Deleted,
        }
    }

    /// The entry whose value lies at `value` in the block's entries.
    fn of(view: View<'a>, value: Option<Range<usize>>) -> Result<Self, Error> {
        let value = value
            .map(|value| view.entries().get(value).ok_or_else(overrun))
            .transpose()?;
        Ok(Self::new(value))
    }

    /// docs/spec/storage/lsm.yaml, Slabs
    pub(crate) const fn value(self) -> Option<&'a [u8]> {
        match self {
            Self::Value(value) => Some(value),
            Self::Deleted => None,
        }
    }
}

/// docs/spec/storage/lsm.yaml, Slabs
struct Held {
    key: (u32, u32),
    value: Option<(u32, u32)>,
}

/// docs/spec/storage/lsm.yaml, Slabs
#[derive(Default)]
pub(crate) struct Buffers {
    key: Vec<u8>,
    run: Vec<Held>,
    keys: Vec<u8>,
}

/// docs/spec/storage/lsm.yaml, Slabs, Scanned
#[derive(Clone, Copy)]
enum Pass {
    Fresh,
    Forth,
    /// The restart runs not yet read.
    Back(usize),
    Ended,
}

pub(crate) struct Entries<'a> {
    sorted: &'a Sorted,
    /// The bound the walk starts at, which a seek moves, and the one it ends at.
    from: Bound<&'a [u8]>,
    to: Bound<&'a [u8]>,
    descending: bool,
    pass: Pass,
    /// docs/spec/storage/lsm.yaml, Slabs
    walk: Walk,
    /// docs/spec/storage/lsm.yaml, Slabs
    run: Vec<Held>,
    keys: Vec<u8>,
}

impl<'a> Entries<'a> {
    /// docs/spec/storage/lsm.yaml, Slabs
    pub(crate) fn buffers(self) -> Buffers {
        let (mut key, mut run, mut keys) = (self.walk.key, self.run, self.keys);
        key.clear();
        run.clear();
        keys.clear();
        Buffers { key, run, keys }
    }

    /// docs/spec/storage/lsm.yaml, Slabs
    fn start(&mut self) -> Pass {
        let below = match self.from {
            Bound::Included(key) | Bound::Excluded(key) => Some(self.sorted.below(key)),
            Bound::Unbounded => None,
        };
        if self.descending {
            return Pass::Back(below.unwrap_or(self.sorted.restarts.len()));
        }
        let restart = below
            .and_then(|below| self.sorted.restarts.get(below.checked_sub(1)?))
            .copied()
            .unwrap_or_default();
        self.walk.block = restart.block as usize;
        self.walk.at = restart.at as usize;
        Pass::Forth
    }

    /// docs/spec/storage/lsm.yaml, Merged
    pub(crate) fn seek(&mut self, edge: Bound<&'a [u8]>) {
        self.from = edge;
        self.run.clear();
        self.keys.clear();
        self.pass = Pass::Fresh;
    }

    /// docs/spec/storage/lsm.yaml, Slabs
    pub(crate) fn next_into(&mut self, out: &mut Vec<u8>) -> Result<Option<Kept<'a>>, Error> {
        match self.pass {
            Pass::Fresh => {
                self.pass = self.start();
                self.next_into(out)
            }
            Pass::Forth => self.forth(out),
            Pass::Back(_) => self.back(out),
            Pass::Ended => Ok(None),
        }
    }

    fn forth(&mut self, out: &mut Vec<u8>) -> Result<Option<Kept<'a>>, Error> {
        while let Some((kept, next)) = self.walk.read(self.sorted)? {
            self.walk.at = next;
            if past(&self.walk.key, self.to) {
                break;
            }
            if !short(&self.walk.key, self.from) {
                out.extend_from_slice(&self.walk.key);
                return Ok(Some(kept));
            }
        }
        self.pass = Pass::Ended;
        Ok(None)
    }

    fn back(&mut self, out: &mut Vec<u8>) -> Result<Option<Kept<'a>>, Error> {
        loop {
            if let Some(held) = self.run.pop() {
                let (start, end) = (held.key.0 as usize, held.key.1 as usize);
                out.extend_from_slice(self.keys.get(start..end).ok_or_else(overrun)?);
                self.keys.truncate(start);
                let value = held.value.map(|(start, end)| start as usize..end as usize);
                return Kept::of(self.sorted.view(self.walk.block), value).map(Some);
            }
            let Pass::Back(runs) = self.pass else {
                return Ok(None);
            };
            let Some(number) = runs.checked_sub(1) else {
                return Ok(None);
            };
            self.pass = Pass::Back(number);
            self.gather(number)?;
        }
    }

    /// Reads the restart run numbered `number`, to hand out last first.
    fn gather(&mut self, number: usize) -> Result<(), Error> {
        let Some((block, view, (mut at, stop))) = self.sorted.run(number) else {
            return Ok(());
        };
        self.walk.block = block;
        self.walk.key.clear();
        self.keys.clear();
        while at < stop {
            let (entry, next) = view.entry(at)?;
            rebuild(&mut self.walk.key, &entry)?;
            at = next;
            if past(&self.walk.key, self.from) {
                break;
            }
            if short(&self.walk.key, self.to) {
                self.pass = Pass::Back(0);
                continue;
            }
            let start = length(self.keys.len());
            self.keys.extend_from_slice(&self.walk.key);
            self.run.push(Held {
                key: (start, length(self.keys.len())),
                value: entry
                    .value
                    .map(|value| (length(value.start), length(value.end))),
            });
        }
        Ok(())
    }
}
