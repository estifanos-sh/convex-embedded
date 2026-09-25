use std::collections::BTreeMap;
use std::ops::Bound;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::cache::Cache;
use crate::frame::{Entry, Held, Op, Place, Source};
use crate::log::Log;
use crate::manifest::{Manifest, Slots};
use crate::range::{Layer, Ranges};
use crate::segment::{Hit, Segment};
use crate::{Error, Io};

/// Log bytes past which a commit folds the log into a segment, bounding replay and the memtable.
const BACKLOG: u64 = 8 * 1024 * 1024;
/// Bytes of decoded segment blocks the engine keeps.
const CACHE: usize = 32 * 1024 * 1024;

/// A live key and its value.
pub type Row = (Vec<u8>, Vec<u8>);

/// The writes of one commit, applied together or not at all.
#[derive(Default)]
pub struct Batch {
    ops: Vec<Op>,
}

impl Batch {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn write(&mut self, key: impl Into<Vec<u8>>, value: impl Into<Vec<u8>>) {
        self.ops.push(Op::Write(key.into(), value.into()));
    }

    pub fn delete(&mut self, key: impl Into<Vec<u8>>) {
        self.ops.push(Op::Delete(key.into()));
    }

    /// Deletes every key in `[lower, upper)`, whatever writes before it in the batch staged.
    pub fn delete_range(&mut self, lower: impl Into<Vec<u8>>, upper: impl Into<Vec<u8>>) {
        self.ops.push(Op::Range(lower.into(), upper.into()));
    }
}

/// Bytes the engine holds in memory: its memtable's keys and values, the decoded segment blocks
/// it caches, and its segments' block indexes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Memory {
    pub memtable: usize,
    pub cache: usize,
    pub indexes: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    Asc,
    Desc,
}

pub struct Engine {
    io: Arc<dyn Io>,
    name: String,
    cache: Arc<Cache>,
    state: Mutex<State>,
}

struct State {
    /// Where in the current log each key's newest value sits.
    memtable: Layer<Held>,
    /// Newest first.
    segments: Vec<Segment>,
    log: Log,
    slots: Slots,
    manifest: Manifest,
    ended: bool,
    /// Log bytes past which a commit next tries to fold, after a fold failed short of the end.
    retry: u64,
}

impl Engine {
    /// Opens the store named `name`: its newest manifest, the segments it names, and the valid
    /// prefix of its log.
    pub fn open(io: Arc<dyn Io>, name: &str) -> Result<Self, Error> {
        let (slots, manifest) = Slots::open(io.as_ref(), name)?;
        let cache = Arc::new(Cache::new(CACHE));
        let segments = manifest
            .segments
            .iter()
            .map(|id| Segment::open(io.as_ref(), name, *id, &cache))
            .collect::<Result<Vec<_>, _>>()?;
        let (log, memtable) = Log::open(
            io.as_ref(),
            &Log::name(name, manifest.generation),
            manifest.first,
        )?;
        Self::collect(io.as_ref(), name, &manifest);
        Ok(Self {
            name: name.to_owned(),
            cache,
            state: Mutex::new(State {
                memtable,
                segments,
                log,
                slots,
                manifest,
                ended: false,
                retry: BACKLOG,
            }),
            io,
        })
    }

    /// Deletes every segment and log of the store that `manifest` does not name: what a crash
    /// between a publish and its deletes, or during a fold or merge, left behind. A pool of
    /// files holds a fixed number, so each would otherwise hold a slot for good. A delete that
    /// fails leaves its file for the next open.
    fn collect(io: &dyn Io, name: &str, manifest: &Manifest) {
        let Ok(held) = io.names() else {
            return;
        };
        let segments = format!("{name}.segment.");
        let logs = format!("{name}.log.");
        let current = Log::name(name, manifest.generation);
        for file in held {
            let named = if let Some(id) = file.strip_prefix(&segments) {
                id.parse::<u64>()
                    .is_ok_and(|id| manifest.segments.contains(&id))
            } else if file.starts_with(&logs) {
                file == current
            } else {
                true
            };
            if !named {
                io.delete(&file).ok();
            }
        }
    }

    fn state(&self) -> Result<MutexGuard<'_, State>, Error> {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if state.ended {
            return Err(Error::Ended);
        }
        Ok(state)
    }

    pub fn read(&self, key: &[u8]) -> Result<Option<Vec<u8>>, Error> {
        let state = self.state()?;
        if let Some(place) = state.memtable.read(key) {
            return place.map(|place| state.log.read(&place)).transpose();
        }
        for segment in &state.segments {
            match segment.read(key)? {
                Some(Hit::Value(value)) => return Ok(Some(value)),
                Some(Hit::Deleted) => return Ok(None),
                None if segment.ranges.covers(key) => return Ok(None),
                None => {}
            }
        }
        Ok(None)
    }

    /// Up to `limit` live entries within the bounds, in `order`.
    pub fn scan(
        &self,
        lower: Bound<&[u8]>,
        upper: Bound<&[u8]>,
        order: Order,
        limit: usize,
    ) -> Result<Vec<Row>, Error> {
        self.scan_over(&Layer::default(), lower, upper, order, limit)
    }

    /// A scan with `overlay`'s writes and deletions over what the engine holds.
    pub(crate) fn scan_over(
        &self,
        overlay: &Layer,
        lower: Bound<&[u8]>,
        upper: Bound<&[u8]>,
        order: Order,
        limit: usize,
    ) -> Result<Vec<Row>, Error> {
        let state = self.state()?;
        let descending = order == Order::Desc;
        let mut sources = vec![
            Self::ordered(&overlay.points, lower, upper, descending),
            Self::logged(&state.memtable.points, &state.log, lower, upper, descending),
        ];
        let mut ranges = vec![&overlay.ranges, &state.memtable.ranges];
        for segment in &state.segments {
            sources.push(segment.range(lower, upper, descending));
            ranges.push(&segment.ranges);
        }
        let mut out = Vec::new();
        for entry in Merge::new(sources, ranges, descending) {
            if out.len() >= limit {
                break;
            }
            if let (key, Some(value)) = entry? {
                out.push((key, value));
            }
        }
        Ok(out)
    }

    /// The memtable's entries within the bounds, each value read from the log.
    fn logged<'a>(
        entries: &'a BTreeMap<Vec<u8>, Option<Held>>,
        log: &'a Log,
        lower: Bound<&'a [u8]>,
        upper: Bound<&'a [u8]>,
        descending: bool,
    ) -> Source<'a> {
        let range = entries
            .range::<[u8], _>((lower, upper))
            .map(move |(key, place)| {
                Ok((
                    key.clone(),
                    place.as_ref().map(|place| log.read(place)).transpose()?,
                ))
            });
        if descending {
            Box::new(range.rev())
        } else {
            Box::new(range)
        }
    }

    fn ordered<'a>(
        entries: &'a BTreeMap<Vec<u8>, Option<Vec<u8>>>,
        lower: Bound<&'a [u8]>,
        upper: Bound<&'a [u8]>,
        descending: bool,
    ) -> Source<'a> {
        let range = entries
            .range::<[u8], _>((lower, upper))
            .map(|(key, value)| Ok((key.clone(), value.clone())));
        if descending {
            Box::new(range.rev())
        } else {
            Box::new(range)
        }
    }

    /// A transaction over the engine: its reads see its own writes, and its commit is one frame.
    #[must_use]
    pub fn transaction(self: &Arc<Self>) -> Transaction {
        Transaction {
            engine: Arc::clone(self),
            overlay: Layer::default(),
        }
    }

    /// Appends the batch as one frame; a durable commit returns only once the frame is synced.
    pub fn commit(&self, batch: Batch, durable: bool) -> Result<(), Error> {
        let mut state = self.state()?;
        let State { log, memtable, .. } = &mut *state;
        if let Err(error) = log.append(batch.ops, memtable, durable) {
            if error == Error::Indeterminate {
                state.ended = true;
            }
            return Err(error);
        }
        if state.log.size() > state.retry {
            // The commit is done once its frame landed: a fold that fails after it never
            // becomes the commit's error. One that leaves durability unknown ends the engine; any
            // other is retried once the log grows further, and surfaces from `checkpoint`.
            match self.fold(&mut state) {
                Ok(()) => state.retry = BACKLOG,
                Err(Error::Indeterminate) => state.ended = true,
                Err(_) => state.retry = state.log.size() + BACKLOG / 8,
            }
        }
        Ok(())
    }

    /// Writes sorted, unique `entries` straight into one segment that becomes the newest, after
    /// the memtable folds: each byte is written once, not to the log and again at the fold. The
    /// entries replace what the store held under their keys, and later commits replace them. A
    /// power cut leaves the store before or after the ingest, and keys out of order land nothing.
    pub fn ingest(&self, entries: impl IntoIterator<Item = Row>) -> Result<(), Error> {
        self.ingest_from(&mut entries.into_iter())
    }

    fn ingest_from(&self, entries: &mut dyn Iterator<Item = Row>) -> Result<(), Error> {
        let mut state = self.state()?;
        if !state.memtable.is_empty() {
            let folded = self.fold(&mut state);
            if folded == Err(Error::Indeterminate) {
                state.ended = true;
            }
            folded?;
        }
        let io = self.io.as_ref();
        let id = Self::next_segment(&state.manifest);
        let mut last: Option<Vec<u8>> = None;
        let mut ordered = entries.map(|(key, value)| {
            if last.as_ref().is_some_and(|last| *last >= key) {
                return Err(Error::corrupt("ingest", "keys out of order"));
            }
            last = Some(key.clone());
            Ok((key, Some(value)))
        });
        let written = Segment::write(
            io,
            &self.name,
            id,
            &self.cache,
            &mut ordered,
            Ranges::default(),
        );
        let segment = match written {
            Ok(segment) => segment,
            Err(error) => {
                io.delete(&Segment::name(&self.name, id)).ok();
                if error == Error::Indeterminate {
                    state.ended = true;
                }
                return Err(error);
            }
        };
        let next = Manifest {
            version: state.manifest.version + 1,
            generation: state.manifest.generation,
            first: state.manifest.first,
            segments: std::iter::once(id)
                .chain(state.manifest.segments.iter().copied())
                .collect(),
        };
        if let Err(error) = state.slots.publish(&next) {
            state.ended = true;
            return Err(error);
        }
        state.manifest = next;
        state.segments.insert(0, segment);
        while let Some(run) = Self::tier(&state.segments) {
            self.merge(&mut state, run)?;
        }
        Ok(())
    }

    /// Makes every commit so far durable.
    pub fn flush(&self) -> Result<(), Error> {
        let mut state = self.state()?;
        let synced = state.log.sync();
        if synced.is_err() {
            state.ended = true;
        }
        synced
    }

    /// What the engine holds in memory.
    pub fn memory(&self) -> Result<Memory, Error> {
        let state = self.state()?;
        Ok(Memory {
            memtable: state.memtable.bytes(|held| match held {
                Held::Value(value) => value.len(),
                Held::At(_) => std::mem::size_of::<Place>(),
            }),
            cache: self.cache.bytes(),
            indexes: state.segments.iter().map(Segment::index_bytes).sum(),
        })
    }

    /// The files the engine keeps: its manifest, its current log, and the segments the manifest
    /// names.
    pub fn files(&self) -> Result<Vec<String>, Error> {
        let state = self.state()?;
        let mut files = vec![
            format!("{}.manifest", self.name),
            Log::name(&self.name, state.manifest.generation),
        ];
        files.extend(
            state
                .manifest
                .segments
                .iter()
                .map(|id| Segment::name(&self.name, *id)),
        );
        Ok(files)
    }

    /// Bytes the current log holds: what a checkpoint would fold into a segment.
    pub fn backlog(&self) -> Result<u64, Error> {
        Ok(self.state()?.log.size())
    }

    /// Folds the log into a segment. The log is synced before the segment is written, the segment
    /// before the manifest that names it, and the manifest before anything it replaces is deleted.
    pub fn checkpoint(&self) -> Result<(), Error> {
        let mut state = self.state()?;
        if state.memtable.is_empty() {
            return Ok(());
        }
        match self.fold(&mut state) {
            Ok(()) => {
                state.retry = BACKLOG;
                Ok(())
            }
            Err(error) => {
                if error == Error::Indeterminate {
                    state.ended = true;
                }
                Err(error)
            }
        }
    }

    fn fold(&self, state: &mut State) -> Result<(), Error> {
        let io = self.io.as_ref();
        state.log.sync()?;
        let id = Self::next_segment(&state.manifest);
        let segment = Segment::write(
            io,
            &self.name,
            id,
            &self.cache,
            &mut state.memtable.points.iter().map(|(key, place)| {
                Ok((
                    key.clone(),
                    place
                        .as_ref()
                        .map(|place| state.log.read(place))
                        .transpose()?,
                ))
            }),
            state.memtable.ranges.clone(),
        )?;
        let generation = state.manifest.generation + 1;
        let log_name = Log::name(&self.name, generation);
        // A crash after an earlier fold wrote this generation but before it published leaves the
        // file behind; the new log starts empty whatever it held.
        let file = io.open(&log_name)?;
        file.truncate(0)?;
        file.sync().map_err(|_| Error::Indeterminate)?;
        let next = Manifest {
            version: state.manifest.version + 1,
            generation,
            first: state.log.next(),
            segments: std::iter::once(id)
                .chain(state.manifest.segments.iter().copied())
                .collect(),
        };
        state.slots.publish(&next)?;
        let (log, _) = Log::open(io, &log_name, next.first)?;
        let retired = std::mem::replace(&mut state.manifest, next);
        state.log = log;
        state.memtable.clear();
        state.segments.insert(0, segment);
        io.delete(&Log::name(&self.name, retired.generation))?;
        while let Some(run) = Self::tier(&state.segments) {
            self.merge(state, run)?;
        }
        Ok(())
    }

    fn next_segment(manifest: &Manifest) -> u64 {
        manifest
            .segments
            .iter()
            .max()
            .map_or(1, |newest| newest + 1)
    }

    /// The newest segments to merge: the longest newest run whose bytes reach half the next older
    /// segment's, when that is at least two. Afterwards every segment holds more than twice the
    /// bytes of all newer ones together, so a store keeps at most log3(bytes / fold) + 1 segments
    /// whatever the sizes of its folds, and rewrites each byte about as often. A run must only
    /// reach half: one that had to reach the whole would never merge a fold slightly smaller than
    /// the one before, and a store of shrinking folds would keep one segment per fold.
    fn tier(segments: &[Segment]) -> Option<std::ops::Range<usize>> {
        let mut total = segments.first()?.size;
        let mut end = 1;
        while let Some(older) = segments.get(end) {
            if total.saturating_mul(2) < older.size {
                break;
            }
            total += older.size;
            end += 1;
        }
        (end >= 2).then_some(0..end)
    }

    /// Merges a run of segments into one in their place; a run that reaches the oldest segment
    /// drops the deletions, which nothing older can hold a value under.
    fn merge(&self, state: &mut State, run: std::ops::Range<usize>) -> Result<(), Error> {
        let io = self.io.as_ref();
        let id = Self::next_segment(&state.manifest);
        let oldest = run.end == state.segments.len();
        let members = &state.segments[run.clone()];
        let sources: Vec<Source<'_>> = members
            .iter()
            .map(|segment| segment.range(Bound::Unbounded, Bound::Unbounded, false))
            .collect();
        let shadows = members.iter().map(|segment| &segment.ranges).collect();
        let merged = Merge::new(sources, shadows, false);
        let mut ranges = Ranges::default();
        if !oldest {
            for segment in members {
                ranges.extend(&segment.ranges);
            }
        }
        let segment = Segment::write(
            io,
            &self.name,
            id,
            &self.cache,
            &mut merged.filter(|entry| {
                !oldest || entry.as_ref().map_or(true, |(_, value)| value.is_some())
            }),
            ranges,
        )?;
        let mut segments = state.manifest.segments.clone();
        segments.splice(run.clone(), std::iter::once(id));
        let next = Manifest {
            version: state.manifest.version + 1,
            generation: state.manifest.generation,
            first: state.manifest.first,
            segments,
        };
        state.slots.publish(&next)?;
        state.manifest = next;
        for replaced in state.segments.splice(run, std::iter::once(segment)) {
            io.delete(&Segment::name(&self.name, replaced.id))?;
            self.cache.delete(replaced.id);
        }
        Ok(())
    }

    /// Makes every commit durable and folds the log; the engine is not used after.
    pub fn close(&self) -> Result<(), Error> {
        self.flush()?;
        self.checkpoint()
    }
}

/// Writes staged over an engine. Dropping it abandons them.
pub struct Transaction {
    engine: Arc<Engine>,
    overlay: Layer,
}

impl Transaction {
    pub fn read(&self, key: &[u8]) -> Result<Option<Vec<u8>>, Error> {
        match self.overlay.read(key) {
            Some(value) => Ok(value),
            None => self.engine.read(key),
        }
    }

    pub fn scan(
        &self,
        lower: Bound<&[u8]>,
        upper: Bound<&[u8]>,
        order: Order,
        limit: usize,
    ) -> Result<Vec<Row>, Error> {
        self.engine
            .scan_over(&self.overlay, lower, upper, order, limit)
    }

    pub fn write(&mut self, key: impl Into<Vec<u8>>, value: impl Into<Vec<u8>>) {
        self.overlay.apply(Op::Write(key.into(), value.into()));
    }

    pub fn delete(&mut self, key: impl Into<Vec<u8>>) {
        self.overlay.apply(Op::Delete(key.into()));
    }

    /// Deletes every key in `[lower, upper)`, including what the transaction staged there.
    pub fn delete_range(&mut self, lower: impl Into<Vec<u8>>, upper: impl Into<Vec<u8>>) {
        self.overlay.apply(Op::Range(lower.into(), upper.into()));
    }

    /// Commits every staged write as one frame; nothing staged commits nothing.
    pub fn commit(self, durable: bool) -> Result<(), Error> {
        if self.overlay.is_empty() {
            return if durable { self.engine.flush() } else { Ok(()) };
        }
        self.engine.commit(
            Batch {
                ops: self.overlay.into_ops(),
            },
            durable,
        )
    }
}

/// Sorted sources merged into one, the earliest source winning a key several hold, and a key
/// an earlier source's range deletes left out.
struct Merge<'a> {
    sources: Vec<std::iter::Peekable<Source<'a>>>,
    /// Each source's range deletions, which hide what later sources hold.
    shadows: Vec<&'a Ranges>,
    descending: bool,
}

impl<'a> Merge<'a> {
    fn new(sources: Vec<Source<'a>>, shadows: Vec<&'a Ranges>, descending: bool) -> Self {
        Self {
            sources: sources.into_iter().map(Iterator::peekable).collect(),
            shadows,
            descending,
        }
    }
}

impl Iterator for Merge<'_> {
    type Item = Result<Entry, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let mut best: Option<(usize, Vec<u8>)> = None;
            for (index, source) in self.sources.iter_mut().enumerate() {
                match source.peek() {
                    None => {}
                    Some(Err(_)) => return source.next(),
                    Some(Ok((key, _))) => {
                        let better = best.as_ref().is_none_or(|(_, current)| {
                            if self.descending {
                                key > current
                            } else {
                                key < current
                            }
                        });
                        if better {
                            best = Some((index, key.clone()));
                        }
                    }
                }
            }
            let (winner, key) = best?;
            let entry = self.sources[winner].next();
            for source in &mut self.sources[winner + 1..] {
                while matches!(source.peek(), Some(Ok((other, _))) if *other == key) {
                    source.next();
                }
            }
            if !self.shadows[..winner]
                .iter()
                .any(|ranges| ranges.covers(&key))
            {
                return entry;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{Batch, Engine};
    use crate::MemoryIo;

    /// A publish writes the slot not holding the store, so a torn publish leaves the store: every
    /// fold and every merge advances the manifest version.
    #[test]
    fn every_publish_advances_the_manifest_version() {
        let engine = Engine::open(Arc::new(MemoryIo::new()), "store").expect("open");
        let mut last = (0, 0);
        let mut merges = 0;
        for round in 0..12u8 {
            let mut batch = Batch::new();
            batch.write(vec![round], vec![round; 64]);
            engine.commit(batch, false).expect("commit");
            engine.checkpoint().expect("checkpoint");
            let state = engine.state().expect("state");
            let now = (state.manifest.version, state.manifest.segments.len());
            if now.1 <= last.1 {
                merges += 1;
                assert!(
                    now.0 >= last.0 + 2,
                    "a merge published no new version: {last:?} -> {now:?}"
                );
            } else {
                assert_eq!(now.0, last.0 + 1, "a fold published no new version");
            }
            last = now;
        }
        assert!(merges > 0, "no checkpoint merged");
    }
}
