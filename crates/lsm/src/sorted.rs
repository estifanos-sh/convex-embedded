//! docs/spec/storage/lsm.yaml, Slabs; docs/spec/storage/segments.md, Sorted

use std::cmp::Ordering;
use std::ops::{Bound, ControlFlow};

use crate::Error;
use crate::frame::{length, varint};
use crate::memtable::Memtable;
use crate::ranged::Ranged;
use crate::segment::{RESTART, View, common, past, rebuild, short};

/// docs/spec/storage/lsm.yaml, Slabs
const BLOCK: usize = 4 * 1024;
/// docs/spec/storage/lsm.yaml, Slabs
const SLAB: usize = 4 * 64 * 1024 - 64;

pub(crate) struct Sorted {
    slabs: Box<[Vec<u8>]>,
    /// docs/spec/storage/lsm.yaml, Slabs
    blocks: Box<[(u32, u32)]>,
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

#[derive(Clone, Copy, Default)]
struct Tally {
    len: u64,
    work: u64,
    deleted: u64,
    deleted_work: u64,
}

impl Tally {
    fn add(&mut self, other: Self) {
        self.len += other.len;
        self.work += other.work;
        self.deleted += other.deleted;
        self.deleted_work += other.deleted_work;
    }
}

/// docs/spec/storage/lsm.yaml, Slabs
#[derive(Clone, Copy)]
struct Restart {
    block: u32,
    at: u32,
}

/// docs/spec/storage/lsm.yaml, Slabs
#[derive(Default)]
struct Writer {
    slabs: Vec<Vec<u8>>,
    /// docs/spec/storage/lsm.yaml, Slabs
    left: usize,
    blocks: Vec<(u32, u32)>,
    index: Vec<Restart>,
    /// docs/spec/storage/lsm.yaml, Slabs
    block: Vec<u8>,
    /// docs/spec/storage/lsm.yaml, Slabs
    restarts: Vec<u32>,
    /// docs/spec/storage/lsm.yaml, Slabs
    last: Vec<u8>,
    /// docs/spec/storage/lsm.yaml, Slabs
    entries: usize,
    open: Tally,
    tally: Tally,
    /// docs/spec/storage/lsm.yaml, Backlog
    reserved: usize,
    /// docs/spec/storage/lsm.yaml, Backlog
    laid: usize,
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
        if self.block.capacity() == 0 {
            self.block.reserve_exact(self.left.min(2 * BLOCK));
        }
        let shared = if self.entries.is_multiple_of(RESTART) {
            self.restarts.push(length(self.block.len()));
            self.index.push(Restart {
                block: length(self.blocks.len()),
                at: length(self.block.len()),
            });
            0
        } else {
            common(&self.last, key)
        };
        self.entries += 1;
        let suffix = key.get(shared..).unwrap_or_default();
        varint(&mut self.block, shared);
        varint(&mut self.block, suffix.len());
        self.block.extend_from_slice(suffix);
        self.last.truncate(shared);
        self.last.extend_from_slice(suffix);
        let own = key.len() as u64 + 9;
        self.open.len += 1;
        if let Some(value) = value {
            varint(&mut self.block, value.len() + 1);
            self.block.extend_from_slice(value);
            self.open.work += own + value.len() as u64;
        } else {
            varint(&mut self.block, 0);
            self.open.work += own;
            self.open.deleted += 1;
            self.open.deleted_work += own;
        }
        if self.block.len() >= BLOCK {
            self.close();
        }
    }

    /// docs/spec/storage/lsm.yaml, Slabs
    fn close(&mut self) {
        if self.entries == 0 {
            return;
        }
        for restart in &self.restarts {
            self.block.extend_from_slice(&restart.to_le_bytes());
        }
        self.block
            .extend_from_slice(&length(self.restarts.len()).to_le_bytes());
        let block = std::mem::take(&mut self.block);
        let tally = std::mem::take(&mut self.open);
        self.lay(&block, tally);
        self.block = block;
        self.block.clear();
        self.restarts.clear();
        self.entries = 0;
    }

    /// docs/spec/storage/segments.md, Sorted
    fn carry(&mut self, older: &Sorted, number: usize) -> Result<u64, Error> {
        self.close();
        let view = older.view(number);
        let mut tally = Tally::default();
        let mut at = 0;
        while at < view.end() {
            let (entry, next) = view.entry(at)?;
            let own = (entry.shared + entry.suffix.len()) as u64 + 9;
            tally.len += 1;
            if let Some(value) = entry.value {
                tally.work += own + value.len() as u64;
            } else {
                tally.work += own;
                tally.deleted += 1;
                tally.deleted_work += own;
            }
            at = next;
        }
        let block = length(self.blocks.len());
        for restart in 0..view.restarts() {
            self.index.push(Restart {
                block,
                at: length(view.restart(restart)),
            });
        }
        let work = tally.work;
        self.lay(older.laid(number), tally);
        Ok(work)
    }

    fn lay(&mut self, bytes: &[u8], tally: Tally) {
        let fits = self
            .slabs
            .last()
            .is_some_and(|slab| slab.capacity() - slab.len() >= bytes.len());
        if !fits {
            let made = Vec::with_capacity(self.left.min(SLAB).max(bytes.len()));
            self.reserved += value::region::reserved(made.capacity());
            match self.slabs.last_mut() {
                Some(slab) if slab.is_empty() => {
                    self.reserved -= value::region::reserved(slab.capacity());
                    *slab = made;
                }
                _ => self.slabs.push(made),
            }
        }
        let slab = self.slabs.len() - 1;
        if let Some(laid) = self.slabs.last_mut() {
            self.blocks.push((length(slab), length(laid.len())));
            laid.extend_from_slice(bytes);
        }
        self.tally.add(tally);
        self.laid += bytes.len();
        self.left = self.left.saturating_sub(bytes.len());
    }

    /// docs/spec/storage/lsm.yaml, Slabs, Backlog
    fn held(&self) -> usize {
        self.reserved
            + self.blocks.len() * size_of::<(u32, u32)>()
            + self.index.len() * size_of::<Restart>()
    }

    fn finish(mut self, stamp: u64) -> Sorted {
        self.close();
        if let Some(last) = self.slabs.last_mut() {
            self.reserved -= value::region::reserved(last.capacity());
            last.shrink_to_fit();
            self.reserved += value::region::reserved(last.capacity());
        }
        Sorted {
            held: self.held(),
            slack: self.reserved - self.laid,
            slabs: self.slabs.into_boxed_slice(),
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
    node: Option<u32>,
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

    /// docs/spec/storage/lsm.yaml, Counted, Backlog
    #[cfg(feature = "counters")]
    pub(crate) fn held(&self) -> usize {
        self.writer.held()
    }

    /// docs/spec/storage/lsm.yaml, Counted, Backlog
    #[cfg(feature = "counters")]
    pub(crate) const fn laid(&self) -> usize {
        self.writer.laid
    }

    /// docs/spec/storage/lsm.yaml, Counted, Backlog
    #[cfg(feature = "counters")]
    pub(crate) fn own(&self) -> usize {
        self.writer.blocks.len() * size_of::<(u32, u32)>()
            + self.writer.index.len() * size_of::<Restart>()
    }

    /// docs/spec/storage/lsm.yaml, Backlog
    pub(crate) const fn slack(&self) -> usize {
        self.writer.reserved - self.writer.laid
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
        budget: u64,
    ) -> Result<Option<Sorted>, Error> {
        #[cfg(feature = "counters")]
        let _sort = crate::counted::Phase::enter("lsm sort");
        let older_stamp = older.map_or_default(|older| older.stamp);
        let mut spent = 0u64;
        let Self {
            writer,
            walk,
            node,
            left,
            stamp,
            ..
        } = self;
        if let Some(from) = *node {
            *node = sealed.newest(from, &mut |key, at, value| {
                while let Some(older) = older {
                    if spent >= budget {
                        return Ok(ControlFlow::Break(()));
                    }
                    let Some(held) = walk.head(older)? else {
                        break;
                    };
                    match walk.key.as_slice().cmp(key) {
                        Ordering::Less
                            if walk.first && older.carries(walk, Some(key), ranges)? =>
                        {
                            paid(&mut spent, left, writer.carry(older, walk.block)?);
                            walk.skip();
                        }
                        Ordering::Less => {
                            if !ranges.hides(&walk.key, older_stamp) {
                                writer.push(&walk.key, held.value());
                            }
                            paid(&mut spent, left, cost(&walk.key, held.value()));
                            walk.pass();
                        }
                        Ordering::Equal => {
                            paid(&mut spent, left, cost(&walk.key, held.value()));
                            walk.pass();
                            break;
                        }
                        Ordering::Greater => break,
                    }
                }
                if spent >= budget {
                    return Ok(ControlFlow::Break(()));
                }
                if !ranges.hides(key, at) && (value.is_some() || below.hides(key)?) {
                    writer.push(key, value);
                }
                paid(&mut spent, left, cost(key, value));
                Ok(ControlFlow::Continue(()))
            })?;
            if node.is_some() {
                return Ok(None);
            }
        }
        if let Some(older) = older {
            while let Some(held) = walk.head(older)? {
                if spent >= budget {
                    return Ok(None);
                }
                if walk.first && older.carries(walk, None, ranges)? {
                    paid(&mut spent, left, writer.carry(older, walk.block)?);
                    walk.skip();
                    continue;
                }
                if !ranges.hides(&walk.key, older_stamp) {
                    writer.push(&walk.key, held.value());
                }
                paid(&mut spent, left, cost(&walk.key, held.value()));
                walk.pass();
            }
        }
        let done = std::mem::take(writer);
        Ok(Some(done.finish(*stamp)))
    }
}

fn paid(spent: &mut u64, left: &mut u64, cost: u64) {
    *spent += cost;
    *left = left.saturating_sub(cost);
}

/// docs/spec/storage/segments.md, Weight
fn cost(key: &[u8], value: Option<&[u8]>) -> u64 {
    (key.len() + value.map_or_default(<[u8]>::len) + 9) as u64
}

impl Sorted {
    /// docs/spec/storage/segments.md, Sorted
    fn carries(&self, walk: &Walk, bound: Option<&[u8]>, ranges: &Ranged) -> Result<bool, Error> {
        let next = match self.blocks.get(walk.block + 1) {
            Some(_) => Some(self.view(walk.block + 1).restart_key(0)?),
            None => None,
        };
        let below = match (next, bound) {
            (Some(next), Some(bound)) => next <= bound,
            (_, None) => true,
            (None, Some(_)) => false,
        };
        Ok(below && !ranges.touches(&walk.key, next, self.stamp))
    }

    fn blocks(&self) -> usize {
        self.blocks.len()
    }

    fn view(&self, block: usize) -> View<'_> {
        View::new(self.laid(block))
    }

    fn laid(&self, block: usize) -> &[u8] {
        let Some(&(slab, start)) = self.blocks.get(block) else {
            return &[];
        };
        let laid = self.slabs.get(slab as usize).map_or_default(Vec::as_slice);
        let end = match self.blocks.get(block + 1) {
            Some(&(next, end)) if next == slab => end as usize,
            _ => laid.len(),
        };
        laid.get(start as usize..end).unwrap_or_default()
    }

    /// docs/spec/storage/lsm.yaml, Slabs
    fn block(&self, key: &[u8]) -> Result<Option<usize>, Error> {
        let (mut low, mut high) = (0, self.blocks());
        while low < high {
            let middle = low + (high - low) / 2;
            if self.view(middle).restart_key(0)? <= key {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        Ok(low.checked_sub(1))
    }

    /// docs/spec/storage/lsm.yaml, Slabs
    fn restart_key(&self, restart: Restart) -> &[u8] {
        let Some(&(slab, start)) = self.blocks.get(restart.block as usize) else {
            return &[];
        };
        let from = start as usize + restart.at as usize + 1;
        let laid = self.slabs.get(slab as usize).map_or_default(Vec::as_slice);
        value::Lax::new(laid.get(from..).unwrap_or_default())
            .field()
            .unwrap_or_default()
    }

    /// docs/spec/storage/lsm.yaml, Slabs
    pub(crate) fn get(&self, key: &[u8]) -> Result<Option<Kept<'_>>, Error> {
        let restarts = &*self.restarts;
        let (mut low, mut high) = (0, restarts.len());
        while low < high {
            let middle = low + (high - low) / 2;
            let below = restarts
                .get(middle)
                .is_some_and(|&restart| self.restart_key(restart) <= key);
            if below {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        let Some(&restart) = low.checked_sub(1).and_then(|run| restarts.get(run)) else {
            return Ok(None);
        };
        let view = self.view(restart.block as usize);
        let stop = match restarts.get(low) {
            Some(next) if next.block == restart.block => next.at as usize,
            _ => view.end(),
        };
        let mut found = None;
        view.walk(key, (restart.at as usize, stop), &mut |value| {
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
        Entries {
            sorted: self,
            lower,
            upper,
            descending,
            pass: Pass::Fresh,
            walk: Walk {
                block: 0,
                at: 0,
                key,
                first: false,
                after: 0,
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

    /// docs/spec/storage/lsm.yaml, Counted, Backlog
    #[cfg(feature = "counters")]
    pub(crate) fn own(&self) -> usize {
        self.blocks.len() * size_of::<(u32, u32)>() + self.restarts.len() * size_of::<Restart>()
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
    first: bool,
    /// docs/spec/storage/segments.md, Sorted
    after: usize,
}

impl Walk {
    /// docs/spec/storage/lsm.yaml, Slabs
    fn next<'a>(&mut self, sorted: &'a Sorted) -> Result<Option<Kept<'a>>, Error> {
        let Some((kept, next)) = self.read(sorted)? else {
            return Ok(None);
        };
        self.at = next;
        Ok(Some(kept))
    }

    /// docs/spec/storage/segments.md, Sorted
    fn head<'a>(&mut self, sorted: &'a Sorted) -> Result<Option<Kept<'a>>, Error> {
        let Some((kept, next)) = self.read(sorted)? else {
            return Ok(None);
        };
        self.after = next;
        Ok(Some(kept))
    }

    /// docs/spec/storage/lsm.yaml, Slabs
    #[inline]
    fn read<'a>(&mut self, sorted: &'a Sorted) -> Result<Option<(Kept<'a>, usize)>, Error> {
        let mut view = sorted.view(self.block);
        while self.at >= view.end() {
            if self.block + 1 >= sorted.blocks() {
                return Ok(None);
            }
            self.block += 1;
            self.at = 0;
            view = sorted.view(self.block);
        }
        self.first = self.at == 0;
        let (entry, next) = view.entry(self.at)?;
        rebuild(&mut self.key, &entry)?;
        let value = entry
            .value
            .map(|value| view.entries().get(value).ok_or_else(overrun))
            .transpose()?;
        Ok(Some((Kept::new(value), next)))
    }

    const fn pass(&mut self) {
        self.at = self.after;
    }

    const fn skip(&mut self) {
        self.block += 1;
        self.at = 0;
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
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pass {
    Fresh,
    Begun,
    Ended,
}

pub(crate) struct Entries<'a> {
    sorted: &'a Sorted,
    lower: Bound<&'a [u8]>,
    upper: Bound<&'a [u8]>,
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
    fn start(&mut self) -> Result<(), Error> {
        self.pass = Pass::Begun;
        let sorted = self.sorted;
        if sorted.blocks() == 0 {
            self.pass = Pass::Ended;
            return Ok(());
        }
        if self.descending {
            let block = match self.upper {
                Bound::Included(bound) | Bound::Excluded(bound) => sorted.block(bound)?,
                Bound::Unbounded => sorted.blocks().checked_sub(1),
            };
            let Some(block) = block else {
                self.pass = Pass::Ended;
                return Ok(());
            };
            let view = sorted.view(block);
            let run = match self.upper {
                Bound::Included(bound) | Bound::Excluded(bound) => view.run(bound)?,
                Bound::Unbounded => view.restarts().checked_sub(1),
            };
            self.walk.block = block;
            self.walk.at = run.map_or_default(|run| run + 1);
        } else {
            let block = match self.lower {
                Bound::Included(bound) | Bound::Excluded(bound) => sorted.block(bound)?,
                Bound::Unbounded => None,
            };
            let view = sorted.view(block.unwrap_or(0));
            let run = match (self.lower, block) {
                (Bound::Included(bound) | Bound::Excluded(bound), Some(_)) => view.run(bound)?,
                _ => None,
            };
            self.walk.block = block.unwrap_or(0);
            self.walk.at = run.map_or_default(|run| view.restart(run));
        }
        Ok(())
    }

    /// docs/spec/storage/lsm.yaml, Merged
    pub(crate) fn seek(&mut self, edge: Bound<&'a [u8]>) {
        if self.descending {
            self.upper = edge;
        } else {
            self.lower = edge;
        }
        self.run.clear();
        self.keys.clear();
        self.pass = Pass::Fresh;
    }

    /// docs/spec/storage/lsm.yaml, Slabs
    pub(crate) fn next_into(&mut self, out: &mut Vec<u8>) -> Result<Option<Kept<'a>>, Error> {
        if self.pass == Pass::Fresh {
            self.start()?;
        }
        if self.descending {
            self.back(out)
        } else {
            self.forth(out)
        }
    }

    fn forth(&mut self, out: &mut Vec<u8>) -> Result<Option<Kept<'a>>, Error> {
        while self.pass != Pass::Ended {
            let Some(kept) = self.walk.next(self.sorted)? else {
                self.pass = Pass::Ended;
                break;
            };
            if past(&self.walk.key, self.upper) {
                self.pass = Pass::Ended;
                break;
            }
            if short(&self.walk.key, self.lower) {
                continue;
            }
            out.extend_from_slice(&self.walk.key);
            return Ok(Some(kept));
        }
        Ok(None)
    }

    fn back(&mut self, out: &mut Vec<u8>) -> Result<Option<Kept<'a>>, Error> {
        let sorted = self.sorted;
        loop {
            if let Some(held) = self.run.pop() {
                let (start, end) = (held.key.0 as usize, held.key.1 as usize);
                out.extend_from_slice(self.keys.get(start..end).ok_or_else(overrun)?);
                self.keys.truncate(start);
                let entries = sorted.view(self.walk.block).entries();
                let value = held
                    .value
                    .map(|(start, end)| {
                        entries
                            .get(start as usize..end as usize)
                            .ok_or_else(overrun)
                    })
                    .transpose()?;
                return Ok(Some(Kept::new(value)));
            }
            if self.pass == Pass::Ended {
                return Ok(None);
            }
            if self.walk.at == 0 {
                if self.walk.block == 0 {
                    self.pass = Pass::Ended;
                    return Ok(None);
                }
                self.walk.block -= 1;
                self.walk.at = sorted.view(self.walk.block).restarts();
                continue;
            }
            self.walk.at -= 1;
            let view = sorted.view(self.walk.block);
            let (mut at, stop) = (view.restart(self.walk.at), view.run_end(self.walk.at));
            self.walk.key.clear();
            self.keys.clear();
            while at < stop {
                let (entry, next) = view.entry(at)?;
                rebuild(&mut self.walk.key, &entry)?;
                at = next;
                if past(&self.walk.key, self.upper) {
                    break;
                }
                if short(&self.walk.key, self.lower) {
                    self.pass = Pass::Ended;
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
        }
    }
}
