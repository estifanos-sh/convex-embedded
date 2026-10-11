//! A device's text field under protocol v19 (§4.1): the value is resident; the canonical branch
//! (its id runs and text, in pages), the walker's events and the pending records live in the
//! store. A write authors a record against the canonical seq `S` it stands on; the overlay is the
//! canonical state with the pending records rebased by the walker; each answer page applies its
//! canonical ops, checking every expected id, and checks the visible root (§2.6).

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::ops::Bound;
use std::sync::Arc;

use lsm::{Batch, Engine, FsIo, Next, Options, Order, Wake};
use value::{Reader, Refusal, Writer as Bytes};
use walker::{Branch, Edit, Entries, Entry as GraphEntry, Lv, Run as LogRun, Sequence, Source};

use crate::diff::Diff;
use crate::id::{Scalar, Writer};
use crate::op::{Change, Entry, Op, Record};
use crate::visible::{Digest, Runs};

/// The most runs a canonical page holds before it halves.
const PAGE_RUNS: usize = 64;
const META: &[u8] = b"m";

#[derive(Debug)]
pub enum Error {
    Store(lsm::Error),
    Decode(Refusal),
    /// The answer does not continue the canonical seq this device holds: it needs a snapshot.
    Gap {
        holds: u64,
        answer: u64,
    },
    /// An op's expected id, or the root after the page, is not what this device holds.
    Mismatch(&'static str),
    /// Slice 1 installs a snapshot only with no record pending.
    Pending,
}

impl From<lsm::Error> for Error {
    fn from(error: lsm::Error) -> Self {
        Self::Store(error)
    }
}

impl From<Refusal> for Error {
    fn from(error: Refusal) -> Self {
        Self::Decode(error)
    }
}

/// The overlay's content: the field's text, a scalar a character.
#[derive(Default)]
pub(crate) struct Text {
    text: String,
    chars: usize,
}

impl Text {
    fn new(text: String) -> Self {
        let chars = text.chars().count();
        Self { text, chars }
    }

    fn byte(&self, pos: usize) -> usize {
        self.text
            .char_indices()
            .nth(pos)
            .map_or(self.text.len(), |(byte, _)| byte)
    }
}

impl Sequence<char> for Text {
    fn insert(&mut self, pos: usize, content: &[char]) {
        let byte = self.byte(pos);
        let inserted: String = content.iter().collect();
        self.text.insert_str(byte, &inserted);
        self.chars += content.len();
    }

    fn remove(&mut self, pos: usize, len: usize) {
        let start = self.byte(pos);
        let end = self.byte(pos + len);
        self.text.replace_range(start..end, "");
        self.chars -= len;
    }

    fn len(&self) -> usize {
        self.chars
    }
}

/// What the device keeps beside its store: small and fixed per field but for the page index.
#[derive(Clone, Debug, Default)]
struct Meta {
    seq: u64,
    counter: u64,
    next: Lv,
    frontier: Vec<Lv>,
    /// The canonical pages in visible order: their ids and scalar counts.
    pages: Vec<(u32, u32)>,
    next_page: u32,
    /// Each pending record's counter and the last event it authored.
    pending: BTreeMap<u64, Lv>,
}

impl Meta {
    fn encode(&self) -> Vec<u8> {
        let mut out = Bytes::new();
        out.u64(self.seq);
        out.u64(self.counter);
        out.u32(self.next);
        out.count(self.frontier.len());
        for lv in &self.frontier {
            out.u32(*lv);
        }
        out.count(self.pages.len());
        for (id, count) in &self.pages {
            out.u32(*id);
            out.u32(*count);
        }
        out.u32(self.next_page);
        out.count(self.pending.len());
        for (counter, last) in &self.pending {
            out.u64(*counter);
            out.u32(*last);
        }
        out.finish()
    }

    fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let seq = reader.u64()?;
        let counter = reader.u64()?;
        let next = reader.u32()?;
        let mut frontier = Vec::new();
        for _ in 0..reader.count()? {
            frontier.push(reader.u32()?);
        }
        let mut pages = Vec::new();
        for _ in 0..reader.count()? {
            pages.push((reader.u32()?, reader.u32()?));
        }
        let next_page = reader.u32()?;
        let mut pending = BTreeMap::new();
        for _ in 0..reader.count()? {
            pending.insert(reader.u64()?, reader.u32()?);
        }
        reader.finish()?;
        Ok(Self {
            seq,
            counter,
            next,
            frontier,
            pages,
            next_page,
            pending,
        })
    }
}

fn event_key(lv: Lv) -> Vec<u8> {
    let mut key = b"e".to_vec();
    key.extend_from_slice(&lv.to_be_bytes());
    key
}

fn page_key(id: u32) -> Vec<u8> {
    let mut key = b"c".to_vec();
    key.extend_from_slice(&id.to_be_bytes());
    key
}

/// The walker's events, read from the store: one record a run, keyed by its first event.
struct Events {
    engine: Arc<Engine>,
    /// The first event of every stored run, ascending: the one index the store needs resident.
    starts: Vec<Lv>,
    next: Lv,
}

impl Events {
    fn encode(run: &LogRun<char>, parents: &[Lv]) -> Vec<u8> {
        let mut out = Bytes::new();
        out.u32(run.start);
        out.count(parents.len());
        for parent in parents {
            out.u32(*parent);
        }
        match &run.edit {
            Edit::Insert { pos, content } => {
                out.byte(0);
                out.u32(*pos);
                out.str(&content.iter().collect::<String>());
            }
            Edit::Delete { pos, len, .. } => {
                out.byte(1);
                out.u32(*pos);
                out.u32(*len);
            }
        }
        out.finish()
    }

    fn decode(bytes: &[u8]) -> Result<(GraphEntry, LogRun<char>), Refusal> {
        let mut reader = Reader::new(bytes);
        let start = reader.u32()?;
        let mut parents = Vec::new();
        for _ in 0..reader.count()? {
            parents.push(reader.u32()?);
        }
        let edit = match reader.tag(2)? {
            0 => Edit::Insert {
                pos: reader.u32()?,
                content: reader.str()?.chars().collect(),
            },
            _ => Edit::Delete {
                pos: reader.u32()?,
                len: reader.u32()?,
                forward: true,
                content: Vec::new(),
            },
        };
        reader.finish()?;
        let end = start + edit.len();
        Ok((
            GraphEntry {
                start,
                end,
                parents,
            },
            LogRun { start, edit },
        ))
    }

    fn load(&self, version: Lv) -> (GraphEntry, LogRun<char>) {
        let at = self.starts.partition_point(|start| *start <= version);
        let start = self.starts[at.saturating_sub(1)];
        let bytes = self.engine.read(&event_key(start)).ok().flatten();
        bytes
            .and_then(|bytes| Self::decode(&bytes).ok())
            .unwrap_or_else(|| {
                (
                    GraphEntry {
                        start,
                        end: start + 1,
                        parents: Vec::new(),
                    },
                    LogRun {
                        start,
                        edit: Edit::Delete {
                            pos: 0,
                            len: 0,
                            forward: true,
                            content: Vec::new(),
                        },
                    },
                )
            })
    }
}

impl Entries for Events {
    fn entry(&self, version: Lv) -> Cow<'_, GraphEntry> {
        Cow::Owned(self.load(version).0)
    }

    fn next(&self) -> Lv {
        self.next
    }
}

impl Source<char> for Events {
    fn entries(&self) -> &dyn Entries {
        self
    }

    fn run(&self, version: Lv) -> Cow<'_, LogRun<char>> {
        Cow::Owned(self.load(version).1)
    }

    fn rank(&self, version: Lv) -> (u32, Lv) {
        (0, version)
    }
}

pub struct Device {
    writer: Writer,
    meta: Meta,
    events: Events,
    view: Branch<Text>,
    divergences: u64,
}

impl Device {
    pub fn open(dir: &str, deployment: &str, replica: &str) -> Result<Self, Error> {
        let io = Arc::new(FsIo::open(dir)?);
        // A store's memtable and block cache are its own, shared by every field it holds; the
        // prototype keeps them small so what the process holds is the field's.
        let options = Options {
            backlog: 256 * 1024,
            cache: 256 * 1024,
            ..Options::default()
        };
        let engine = Arc::new(Engine::open_with(io, "proto", options)?);
        let meta = match engine.read(META)? {
            Some(bytes) => Meta::decode(&bytes)?,
            None => Meta::default(),
        };
        let mut starts = Vec::new();
        for (key, _) in engine.transaction().scan(
            Bound::Included(b"e".as_slice()),
            Bound::Excluded(b"f".as_slice()),
            Order::Asc,
            usize::MAX,
        )? {
            if let Some(bytes) = key.get(1..5) {
                starts.push(u32::from_be_bytes(bytes.try_into().unwrap_or([0; 4])));
            }
        }
        let events = Events {
            engine,
            starts,
            next: meta.next,
        };
        let mut device = Self {
            writer: Writer::replica(deployment, replica),
            view: Branch::new(Text::default(), Vec::new()),
            meta,
            events,
            divergences: 0,
        };
        device.reset_view()?;
        Ok(device)
    }

    #[must_use]
    pub const fn writer(&self) -> Writer {
        self.writer
    }

    #[must_use]
    pub fn text(&self) -> &str {
        &self.view.content.text
    }

    #[must_use]
    pub const fn seq(&self) -> u64 {
        self.meta.seq
    }

    #[must_use]
    pub fn pending(&self) -> usize {
        self.meta.pending.len()
    }

    #[must_use]
    pub const fn divergences(&self) -> u64 {
        self.divergences
    }

    /// Commit `batch`, then take the fold and merge step the commit owes: the device is its own
    /// store's host, so nothing else runs the engine's maintenance.
    fn commit(&self, batch: Batch) -> Result<(), Error> {
        let engine = &self.events.engine;
        engine.commit(batch, false)?;
        if let Next::Step { budget } = engine.maintenance().wake(Wake::Commit)? {
            engine.maintenance().step(budget)?;
        }
        Ok(())
    }

    fn page(&self, id: u32, cache: &mut HashMap<u32, Runs>) -> Result<(), Error> {
        if let std::collections::hash_map::Entry::Vacant(slot) = cache.entry(id) {
            let runs = match self.events.engine.read(&page_key(id))? {
                Some(bytes) => Runs::decode(&bytes)?,
                None => Runs::default(),
            };
            slot.insert(runs);
        }
        Ok(())
    }

    /// The canonical runs, page by page, in visible order.
    fn canonical(&self) -> Result<Vec<Runs>, Error> {
        let mut out = Vec::with_capacity(self.meta.pages.len());
        for (id, _) in &self.meta.pages {
            out.push(match self.events.engine.read(&page_key(*id))? {
                Some(bytes) => Runs::decode(&bytes)?,
                None => Runs::default(),
            });
        }
        Ok(out)
    }

    /// The canonical text, read from the store.
    pub fn canonical_text(&self) -> Result<String, Error> {
        Ok(self.canonical()?.iter().map(Runs::text).collect())
    }

    /// The canonical visible root, read from the store.
    pub fn root(&self) -> Result<[u8; 32], Error> {
        let mut digest = Digest::default();
        for runs in self.canonical()? {
            digest.feed(&runs.0);
        }
        Ok(digest.finish())
    }

    /// The overlay rebuilt: the canonical text with every pending record merged by the walker.
    fn reset_view(&mut self) -> Result<(), Error> {
        let text = self.canonical_text()?;
        self.view = Branch::new(Text::new(text), self.meta.frontier.clone());
        let pending: Vec<Lv> = self.meta.pending.values().copied().collect();
        if !pending.is_empty() {
            self.view.merge(&self.events, &pending);
        }
        Ok(())
    }

    /// Append `changes` as events, the first standing on `parents`; answers the last event.
    fn append(&mut self, batch: &mut Batch, parents: &[Lv], changes: &[Change]) -> Option<Lv> {
        let mut parents = parents.to_vec();
        let mut last = None;
        for change in changes {
            let edit = match change {
                Change::Delete { rank, len } => Edit::Delete {
                    pos: *rank,
                    len: *len,
                    forward: true,
                    content: Vec::new(),
                },
                Change::Insert { rank, text } => Edit::Insert {
                    pos: *rank,
                    content: text.chars().collect(),
                },
            };
            let start = self.meta.next;
            let len = edit.len();
            if len == 0 {
                continue;
            }
            let run = LogRun { start, edit };
            batch.write(event_key(start), Events::encode(&run, &parents));
            self.events.starts.push(start);
            self.meta.next = start + len;
            self.events.next = self.meta.next;
            parents = vec![start + len - 1];
            last = Some(start + len - 1);
        }
        last
    }

    /// The handler's write on the device: `remove` scalars at `pos` replaced by `text`. Answers
    /// the record it authors, against the canonical seq this device holds and its earlier
    /// records.
    pub fn edit(&mut self, pos: u32, remove: u32, text: &str) -> Result<Record, Error> {
        let base = self.view.content.text.clone();
        let mut written = Text::new(base.clone());
        written.remove(pos as usize, remove as usize);
        written.insert(pos as usize, &text.chars().collect::<Vec<_>>());
        let changes = Diff::changes(&base, &written.text);
        let record = Record {
            counter: self.meta.counter,
            base: self.meta.seq,
            changes,
        };
        let mut batch = Batch::new();
        let parents = self.view.version.clone();
        if let Some(last) = self.append(&mut batch, &parents, &record.changes) {
            self.meta.pending.insert(record.counter, last);
        }
        self.meta.counter += 1;
        batch.write(META, self.meta.encode());
        self.commit(batch)?;
        if let Some(last) = self.meta.pending.get(&record.counter).copied() {
            self.view.merge(&self.events, &[last]);
        }
        Ok(record)
    }

    /// The push's answer for record `counter`: a Head outcome never becomes canonical as this
    /// device's, so its events leave the overlay.
    pub fn settle(&mut self, counter: u64, merged: bool) -> Result<(), Error> {
        if merged {
            return Ok(());
        }
        if self.meta.pending.remove(&counter).is_some() {
            let mut batch = Batch::new();
            batch.write(META, self.meta.encode());
            self.commit(batch)?;
            self.repair()?;
        }
        Ok(())
    }

    /// With nothing pending the overlay is the canonical state; a prediction that parted from it
    /// (law "Hidden", §2.8) is replaced.
    fn repair(&mut self) -> Result<(), Error> {
        if !self.meta.pending.is_empty() {
            return Ok(());
        }
        let canonical = self.canonical_text()?;
        if canonical != self.view.content.text {
            self.divergences += 1;
        }
        self.view = Branch::new(Text::new(canonical), self.meta.frontier.clone());
        Ok(())
    }

    /// The page holding scalar `rank`, its index and the rank within it; an insert at the end
    /// lands in the last page.
    fn find(&self, rank: u32, inserting: bool) -> Option<(usize, u32)> {
        let mut left = rank;
        for (index, (_, count)) in self.meta.pages.iter().enumerate() {
            if left < *count || (inserting && left == *count && index + 1 == self.meta.pages.len())
            {
                return Some((index, left));
            }
            left -= count;
        }
        None
    }

    fn id(&self, rank: u32, cache: &mut HashMap<u32, Runs>) -> Result<Option<Scalar>, Error> {
        let Some((index, local)) = self.find(rank, false) else {
            return Ok(None);
        };
        let id = self.meta.pages[index].0;
        self.page(id, cache)?;
        Ok(cache.get(&id).and_then(|runs| runs.id(local)))
    }

    fn apply(&mut self, op: &Op, cache: &mut HashMap<u32, Runs>) -> Result<(), Error> {
        match op {
            Op::Insert {
                rank,
                left,
                first,
                text,
            } => {
                let held = if *rank == 0 {
                    None
                } else {
                    self.id(rank - 1, cache)?
                };
                if held != *left {
                    return Err(Error::Mismatch("an insert's left id"));
                }
                if self.meta.pages.is_empty() {
                    self.meta.pages.push((self.meta.next_page, 0));
                    self.meta.next_page += 1;
                }
                let (index, local) = self
                    .find(*rank, true)
                    .ok_or(Error::Mismatch("an insert's rank"))?;
                let id = self.meta.pages[index].0;
                self.page(id, cache)?;
                let runs = cache.get_mut(&id).ok_or(Error::Mismatch("a page"))?;
                runs.insert(local, *first, text);
                self.meta.pages[index].1 += u32::try_from(text.chars().count()).unwrap_or(0);
                if runs.0.len() > PAGE_RUNS {
                    let tail = runs.halve();
                    let moved = tail.len();
                    let fresh = self.meta.next_page;
                    self.meta.next_page += 1;
                    cache.insert(fresh, tail);
                    self.meta.pages[index].1 -= moved;
                    self.meta.pages.insert(index + 1, (fresh, moved));
                }
            }
            Op::Delete { rank, len, first } => {
                if self.id(*rank, cache)? != Some(*first) {
                    return Err(Error::Mismatch("a delete's first id"));
                }
                let mut left = *len;
                while left > 0 {
                    let (index, local) = self
                        .find(*rank, false)
                        .ok_or(Error::Mismatch("a delete's rank"))?;
                    let id = self.meta.pages[index].0;
                    self.page(id, cache)?;
                    let runs = cache.get_mut(&id).ok_or(Error::Mismatch("a page"))?;
                    let taken = left.min(self.meta.pages[index].1 - local);
                    runs.delete(local, taken);
                    self.meta.pages[index].1 -= taken;
                    left -= taken;
                }
            }
        }
        Ok(())
    }

    /// Install one answer page of canonical entries (§4.1): apply each entry's ops, checking
    /// expected ids; merge other writers' entries into the overlay; check the root after the
    /// last entry; commit the page in one transaction.
    pub fn answer(&mut self, entries: &[Entry]) -> Result<(), Error> {
        let saved = self.meta.clone();
        let mut cache: HashMap<u32, Runs> = HashMap::new();
        let mut batch = Batch::new();
        let mut merged: Vec<Lv> = Vec::new();
        let mut root = None;
        let result = (|| {
            for entry in entries {
                if entry.seq <= self.meta.seq {
                    continue;
                }
                if entry.seq != self.meta.seq + 1 {
                    return Err(Error::Gap {
                        holds: self.meta.seq,
                        answer: entry.seq,
                    });
                }
                let mut changes = Vec::with_capacity(entry.ops.len());
                for op in &entry.ops {
                    self.apply(op, &mut cache)?;
                    changes.push(match op {
                        Op::Delete { rank, len, .. } => Change::Delete {
                            rank: *rank,
                            len: *len,
                        },
                        Op::Insert { rank, text, .. } => Change::Insert {
                            rank: *rank,
                            text: text.clone(),
                        },
                    });
                }
                let own =
                    entry.writer == self.writer && self.meta.pending.contains_key(&entry.counter);
                if own {
                    if let Some(last) = self.meta.pending.remove(&entry.counter) {
                        let mut both = self.meta.frontier.clone();
                        both.push(last);
                        self.meta.frontier = self.events.history_dominators(&both);
                    }
                } else {
                    let parents = self.meta.frontier.clone();
                    if let Some(last) = self.append(&mut batch, &parents, &changes) {
                        self.meta.frontier = vec![last];
                        merged.push(last);
                    }
                }
                self.meta.seq = entry.seq;
                root = Some(entry.root);
            }
            Ok(())
        })();
        if let Err(error) = result {
            self.rollback(saved);
            return Err(error);
        }
        let Some(root) = root else {
            return Ok(());
        };
        let mut digest = Digest::default();
        for (id, _) in &self.meta.pages {
            self.page(*id, &mut cache)?;
            if let Some(runs) = cache.get(id) {
                digest.feed(&runs.0);
            }
        }
        if digest.finish() != root {
            self.rollback(saved);
            return Err(Error::Mismatch("the visible root"));
        }
        for (id, runs) in &cache {
            batch.write(page_key(*id), runs.encode());
        }
        batch.write(META, self.meta.encode());
        self.commit(batch)?;
        if !merged.is_empty() {
            self.view.merge(&self.events, &merged);
        }
        self.repair()
    }

    fn rollback(&mut self, saved: Meta) {
        self.events.starts.retain(|start| *start < saved.next);
        self.events.next = saved.next;
        self.meta = saved;
    }

    /// Install a snapshot: the visible runs at `seq`, checked against `root`, then the feed
    /// continues from `seq`.
    pub fn snapshot(&mut self, seq: u64, runs: Runs, root: [u8; 32]) -> Result<(), Error> {
        if !self.meta.pending.is_empty() {
            return Err(Error::Pending);
        }
        if Digest::of(&runs.0) != root {
            return Err(Error::Mismatch("the snapshot's root"));
        }
        let mut batch = Batch::new();
        batch.delete_range(b"c".to_vec(), b"d".to_vec());
        let mut pages = Vec::new();
        let mut rest = runs.0;
        let mut id = self.meta.next_page;
        while !rest.is_empty() {
            let tail = rest.split_off(rest.len().min(PAGE_RUNS / 2));
            let page = Runs(rest);
            pages.push((id, page.len()));
            batch.write(page_key(id), page.encode());
            id += 1;
            rest = tail;
        }
        self.meta.pages = pages;
        self.meta.next_page = id;
        self.meta.seq = seq;
        self.meta.frontier = Vec::new();
        batch.write(META, self.meta.encode());
        self.commit(batch)?;
        self.reset_view()
    }
}

impl Events {
    fn history_dominators(&self, versions: &[Lv]) -> Vec<Lv> {
        (self as &dyn Source<char>).history().dominators(versions)
    }
}
