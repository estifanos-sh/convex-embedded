//! A device's replica under protocol v19 (§4.1): one store, one writer, and one record counter
//! for every field it writes (finding 8: a counter is the replica's, and a record names its field).
//! Per text field the value is resident; the canonical branch (the visible tree's pages, `pages`),
//! the walker's events, the pending records and the archive live in the store. A write authors a
//! record against the canonical seq `S` it stands on; the overlay is the canonical state with the
//! pending records rebased by the walker, and carried over a snapshot; each answer page applies its canonical ops through the
//! tree, checking every expected id, and checks the visible root (§2.6), at a cost of the pages
//! its ops touch.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Bound;
use std::sync::Arc;

use lsm::{Batch, Engine, FsIo, Next, Options, Order, Wake};
use sequence::text::pages::{Builder, Id, Items, Page, Tree};
use sequence::text::visible::Run;
use sequence::{
    Branch, Canon, Change, Diff, Digest, Edit as Written, Entries, Entry, Event as Edit,
    GraphEntry, History, Length, Lv, Op, Pages, Record, Run as LogRun, Scope, Sequence, Source,
    StoreKey, Walker, Write, Writer,
};
use value::{Reader, Refusal, Writer as Bytes};

use crate::copy::Copy;

const REPLICA: &[u8] = b"r";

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
    Engine(sequence::Error),
}

impl From<lsm::Error> for Error {
    fn from(error: lsm::Error) -> Self {
        Self::Store(error)
    }
}

impl From<sequence::Error> for Error {
    fn from(error: sequence::Error) -> Self {
        Self::Engine(error)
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

/// What a field keeps beside its pages and events: fixed size but for the pending records.
#[derive(Clone, Debug, Default)]
struct Meta {
    seq: u64,
    next: Lv,
    frontier: Vec<Lv>,
    /// The visible tree's top page and its level, and the scalars under it.
    top: Option<(Id, u8)>,
    count: u32,
    /// Each pending record's counter and the last event it authored.
    pending: BTreeMap<u64, Lv>,
    /// This writer's events since the field's events were last dropped, by their first: each
    /// record's last event and the place it ranks at among concurrent insertions (`Ranked`).
    own: BTreeMap<Lv, (Lv, Lv)>,
    /// Whether another writer's entry merged into the overlay while records were pending, so a
    /// prediction may have parted from the canonical order (§2.8).
    dirty: bool,
    archived: u64,
    /// The scalars of the snapshot the field's events stand on: what their empty version holds.
    root: u32,
    /// The generation of the field's pages and text copy: a snapshot is staged under the next,
    /// and its last answer page switches to it and drops the old in one transaction (§3.4).
    generation: u32,
}

impl Meta {
    fn encode(&self) -> Vec<u8> {
        let mut out = Bytes::new();
        out.u64(self.seq);
        out.u32(self.next);
        out.count(self.frontier.len());
        for lv in &self.frontier {
            out.u32(*lv);
        }
        out.option(self.top.as_ref(), &mut |out, (id, level)| {
            out.bytes(id);
            out.byte(*level);
        });
        out.u32(self.count);
        out.count(self.pending.len());
        for (counter, last) in &self.pending {
            out.u64(*counter);
            out.u32(*last);
        }
        out.count(self.own.len());
        for (first, (last, place)) in &self.own {
            out.u32(*first);
            out.u32(*last);
            out.u32(*place);
        }
        out.bool(self.dirty);
        out.u64(self.archived);
        out.u32(self.root);
        out.u32(self.generation);
        out.finish()
    }

    fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let seq = reader.u64()?;
        let next = reader.u32()?;
        let mut frontier = Vec::new();
        for _ in 0..reader.count()? {
            frontier.push(reader.u32()?);
        }
        let top = reader.option(&mut |reader| {
            let at = reader.at();
            let id: Id = reader
                .slice()?
                .try_into()
                .map_err(|_| reader.refusal_at(at, "a page id"))?;
            Ok((id, reader.byte()?))
        })?;
        let count = reader.u32()?;
        let mut pending = BTreeMap::new();
        for _ in 0..reader.count()? {
            pending.insert(reader.u64()?, reader.u32()?);
        }
        let mut own = BTreeMap::new();
        for _ in 0..reader.count()? {
            own.insert(reader.u32()?, (reader.u32()?, reader.u32()?));
        }
        let dirty = reader.bool()?;
        let archived = reader.u64()?;
        let root = reader.u32()?;
        let generation = reader.u32()?;
        reader.finish()?;
        Ok(Self {
            seq,
            next,
            frontier,
            top,
            count,
            pending,
            own,
            dirty,
            archived,
            root,
            generation,
        })
    }
}

/// A field's keys: `f ‖ lp(name) ‖ kind ‖ …`. Pages are scoped to their field (`Field(fieldId)`,
/// §P3), so a superseded page is dropped without counting references across fields.
fn key(prefix: &[u8], kind: u8, rest: &[u8]) -> Vec<u8> {
    let mut key = prefix.to_vec();
    key.push(kind);
    key.extend_from_slice(rest);
    key
}

/// A page's key: `f ‖ lp(name) ‖ p ‖ u32be(generation) ‖ id`.
fn page(prefix: &[u8], generation: u32, id: &Id) -> Vec<u8> {
    let mut rest = generation.to_be_bytes().to_vec();
    rest.extend_from_slice(id);
    key(prefix, b'p', &rest)
}

/// Where a generation's text copy lives: `f ‖ lp(name) ‖ t ‖ u32be(generation) ‖ …`.
fn text(prefix: &[u8], generation: u32) -> Vec<u8> {
    key(prefix, b't', &generation.to_be_bytes())
}

/// A snapshot being installed an answer page at a time: the tree built so far (its open pages
/// only, each closed one written as it closes) and the text, which becomes the resident value.
struct Stage {
    seq: u64,
    builder: Builder,
    text: String,
}

/// The walker's events, read from the store: one record a run, keyed by its first event.
struct Events {
    engine: Arc<Engine>,
    prefix: Vec<u8>,
    /// The first event of every stored run, ascending: the one index the store needs resident.
    starts: Vec<Lv>,
    next: Lv,
}

impl Events {
    fn key(&self, lv: Lv) -> Vec<u8> {
        key(&self.prefix, b'e', &lv.to_be_bytes())
    }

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
            Edit::Delete {
                pos, len, content, ..
            } => {
                out.byte(1);
                out.u32(*pos);
                out.u32(*len);
                out.str(&content.iter().collect::<String>());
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
                content: reader.str()?.chars().collect(),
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
        let bytes = self.engine.read(&self.key(start)).ok().flatten();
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

    fn history_dominators(&self, versions: &[Lv]) -> Vec<Lv> {
        History::new(self).dominators(versions)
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

/// The walker's events as the deployment's sequence ranks concurrent insertions into one gap
/// (§2.8): another writer's event at its place in the log, where the feed appends entries in seq
/// order; an own event of a pending record after every other; and an own event of a record the
/// feed made canonical at the place the log stood at then, after every entry before it and before
/// every entry since. Ranking own events by when they were authored would put a pending record
/// before entries sequenced ahead of it, and every path that replays them would part from the
/// deployment's `B` and from each other once canonical ops landed on that order.
struct Ranked<'a> {
    events: &'a Events,
    own: &'a BTreeMap<Lv, (Lv, Lv)>,
}

impl<'a> Ranked<'a> {
    const fn new(events: &'a Events, meta: &'a Meta) -> Self {
        Self {
            events,
            own: &meta.own,
        }
    }
}

impl Source<char> for Ranked<'_> {
    fn entries(&self) -> &dyn Entries {
        self.events
    }

    fn run(&self, version: Lv) -> Cow<'_, LogRun<char>> {
        Cow::Owned(self.events.load(version).1)
    }

    fn rank(&self, version: Lv) -> (u32, Lv) {
        let place = self
            .own
            .range(..=version)
            .next_back()
            .filter(|(_, (last, _))| version <= *last)
            .map_or(version, |(_, (_, place))| *place);
        (place, version)
    }
}

/// The field's pages in the store, read under its generation.
struct Stored<'a> {
    engine: &'a Engine,
    prefix: &'a [u8],
    generation: u32,
}

impl Pages for Stored<'_> {
    fn read(&self, key: &StoreKey) -> Result<Option<Vec<u8>>, sequence::Error> {
        self.engine
            .read(&page(self.prefix, self.generation, &key.id))
            .map_err(|error| sequence::Error::Store(format!("{error:?}")))
    }

    fn write(&mut self, _: StoreKey, _: Vec<u8>) -> Result<(), sequence::Error> {
        Err(sequence::Error::mismatch("a page written through a read"))
    }

    fn delete(&mut self, _: &StoreKey) -> Result<(), sequence::Error> {
        Err(sequence::Error::mismatch("a page deleted through a read"))
    }
}

/// The field's page writes, gathered into the transaction that commits them.
struct Batched<'a> {
    batch: &'a mut Batch,
    prefix: &'a [u8],
    generation: u32,
}

impl Pages for Batched<'_> {
    fn read(&self, _: &StoreKey) -> Result<Option<Vec<u8>>, sequence::Error> {
        Ok(None)
    }

    fn write(&mut self, key: StoreKey, bytes: Vec<u8>) -> Result<(), sequence::Error> {
        self.batch
            .write(page(self.prefix, self.generation, &key.id), bytes);
        Ok(())
    }

    fn delete(&mut self, key: &StoreKey) -> Result<(), sequence::Error> {
        self.batch
            .delete(page(self.prefix, self.generation, &key.id));
        Ok(())
    }
}

struct Field {
    prefix: Vec<u8>,
    meta: Meta,
    events: Events,
    view: Branch<Text>,
    copy: Copy,
    stage: Option<Stage>,
    /// Pending records a snapshot authored again: what each archives is its write as re-authored.
    reauthored: HashSet<u64>,
    divergences: u64,
}

impl Field {
    fn meta_key(&self) -> Vec<u8> {
        key(&self.prefix, b'm', &[])
    }

    /// The canonical text, read from its copy: O(field) bytes in a few-kilobyte chunks, for
    /// repairs.
    fn canonical_text(&self) -> Result<String, Error> {
        self.copy.text(&self.events.engine)
    }

    fn reset_view(&mut self, text: String) {
        self.view = Branch::rooted(Text::new(text), self.meta.frontier.clone(), self.meta.root);
        let pending: Vec<Lv> = self.meta.pending.values().copied().collect();
        if !pending.is_empty() {
            self.view
                .merge(&Ranked::new(&self.events, &self.meta), &pending);
        }
    }

    /// Append `changes` as events, the first standing on `parents`, each delete keeping the text
    /// it removed; answers the last event.
    fn append(
        &mut self,
        batch: &mut Batch,
        parents: &[Lv],
        changes: &[Change],
        removed: &str,
    ) -> Option<Lv> {
        let mut parents = parents.to_vec();
        let mut last = None;
        let mut taken = removed.chars();
        for change in changes {
            let edit = match change {
                Change::Delete { rank, len } => Edit::Delete {
                    pos: *rank,
                    len: *len,
                    forward: true,
                    content: taken.by_ref().take(*len as usize).collect(),
                },
                Change::Insert { rank, text } => Edit::Insert {
                    pos: *rank,
                    content: text.chars().collect(),
                },
                _ => continue,
            };
            let start = self.meta.next;
            let len = edit.len();
            if len == 0 {
                continue;
            }
            let run = LogRun { start, edit };
            batch.write(self.events.key(start), Events::encode(&run, &parents));
            self.events.starts.push(start);
            self.meta.next = start + len;
            self.events.next = self.meta.next;
            parents = vec![start + len - 1];
            last = Some(start + len - 1);
        }
        last
    }

    /// Delete generation `generation`'s pages and text copy.
    fn clear(prefix: &[u8], generation: u32, batch: &mut Batch) {
        let after = generation.wrapping_add(1);
        batch.delete_range(
            page(prefix, generation, &[0; 32]),
            page(prefix, after, &[0; 32]),
        );
        batch.delete_range(text(prefix, generation), text(prefix, after));
    }

    fn rollback(&mut self, saved: Meta) {
        self.events.starts.retain(|start| *start < saved.next);
        self.events.next = saved.next;
        self.meta = saved;
    }
}

pub struct Device {
    engine: Arc<Engine>,
    writer: Writer,
    counter: u64,
    /// The writer's next clock: one sequence across the replica's fields, as its counter is, so the
    /// deployment checks it on the replica's row (§2.1).
    clock: u64,
    fields: HashMap<String, Field>,
}

impl Device {
    pub fn open(dir: &str, deployment: &str, replica: &str) -> Result<Self, Error> {
        let io = Arc::new(FsIo::open(dir)?);
        // A store's memtable and block cache are its own, shared by every field it holds; the
        // prototype keeps them small so what the process holds is the fields'.
        let options = Options {
            backlog: 256 * 1024,
            cache: 256 * 1024,
            ..Options::default()
        };
        let engine = Arc::new(Engine::open_with(io, "proto", options)?);
        let (counter, clock) = match engine.read(REPLICA)? {
            Some(bytes) => {
                let mut reader = Reader::new(&bytes);
                let counter = reader.u64()?;
                let clock = reader.u64()?;
                reader.finish()?;
                (counter, clock)
            }
            None => (0, 0),
        };
        Ok(Self {
            engine,
            writer: Writer::replica(deployment, replica),
            counter,
            clock,
            fields: HashMap::new(),
        })
    }

    #[must_use]
    pub const fn writer(&self) -> Writer {
        self.writer
    }

    /// The field named `name`, opened from the store on first use.
    fn field(&mut self, name: &str) -> Result<&mut Field, Error> {
        if !self.fields.contains_key(name) {
            let mut prefix = b"f".to_vec();
            prefix.extend_from_slice(&u32::try_from(name.len()).unwrap_or(u32::MAX).to_be_bytes());
            prefix.extend_from_slice(name.as_bytes());
            let meta = match self.engine.read(&key(&prefix, b'm', &[]))? {
                Some(bytes) => Meta::decode(&bytes)?,
                None => Meta::default(),
            };
            let low = key(&prefix, b'e', &[]);
            let high = key(&prefix, b'f', &[]);
            let mut starts = Vec::new();
            for (key, _) in self.engine.transaction().scan(
                Bound::Included(low.as_slice()),
                Bound::Excluded(high.as_slice()),
                Order::Asc,
                usize::MAX,
            )? {
                if let Some(bytes) = key.get(low.len()..low.len() + 4) {
                    starts.push(u32::from_be_bytes(bytes.try_into().unwrap_or([0; 4])));
                }
            }
            let events = Events {
                engine: Arc::clone(&self.engine),
                prefix: prefix.clone(),
                starts,
                next: meta.next,
            };
            let (copy, text) = Copy::open(&self.engine, text(&prefix, meta.generation))?;
            let mut field = Field {
                prefix,
                view: Branch::new(Text::default(), Vec::new()),
                meta,
                events,
                copy,
                stage: None,
                reauthored: HashSet::new(),
                divergences: 0,
            };
            field.reset_view(text);
            self.fields.insert(name.to_owned(), field);
        }
        self.fields
            .get_mut(name)
            .ok_or(Error::Mismatch("a field just opened"))
    }

    /// Commit `batch`, then take the fold and merge step the commit owes: the device is its own
    /// store's host, so nothing else runs the engine's maintenance.
    fn commit(engine: &Engine, batch: Batch) -> Result<(), Error> {
        engine.commit(batch, false)?;
        if let Next::Step { budget } = engine.maintenance().wake(Wake::Commit)? {
            engine.maintenance().step(budget)?;
        }
        Ok(())
    }

    pub fn seq(&mut self, name: &str) -> Result<u64, Error> {
        Ok(self.field(name)?.meta.seq)
    }

    #[must_use]
    pub fn len(&self, name: &str) -> usize {
        self.fields
            .get(name)
            .map_or(0, |field| field.view.content.chars)
    }

    /// The field's overlay: what its handler reads.
    #[must_use]
    pub fn text(&self, name: &str) -> Option<String> {
        self.fields
            .get(name)
            .map(|field| field.view.content.text.clone())
    }

    /// The handler's write on the device: `remove` scalars at `pos` replaced by `text`. Answers
    /// the record it authors, against the canonical seq this device holds and its earlier
    /// records, numbered by the replica's one counter.
    pub fn edit(&mut self, name: &str, pos: u32, remove: u32, text: &str) -> Result<Record, Error> {
        let counter = self.counter;
        let clock = self.clock;
        let engine = Arc::clone(&self.engine);
        let field = self.field(name)?;
        let view = &field.view.content;
        let pos = (pos as usize).min(view.chars);
        let from = view.byte(pos);
        let to = view.byte(pos + (remove as usize).min(view.chars - pos));
        let base = view.text.as_str();
        let written = [&base[..from], text, &base[to..]].concat();
        let changes = Diff::text_changes(base, &written);
        let removed = Diff::removed(base, &changes);
        let record = Record {
            counter,
            clock,
            fields: vec![Write {
                field: name.as_bytes().to_vec(),
                base: field.meta.seq,
                cap: None,
                edits: changes
                    .into_iter()
                    .map(|change| Written {
                        path: Vec::new(),
                        change,
                    })
                    .collect(),
                sig: None,
            }],
        };
        let changes = Self::changes(&record);
        let mut batch = Batch::new();
        let parents = field.view.version.clone();
        let first = field.meta.next;
        if let Some(last) = field.append(&mut batch, &parents, &changes, &removed) {
            field.meta.pending.insert(record.counter, last);
            field.meta.own.insert(first, (last, Lv::MAX));
            batch.write(
                key(&field.prefix, b'r', &record.counter.to_be_bytes()),
                record.encode(),
            );
        }
        batch.write(field.meta_key(), field.meta.encode());
        let minted = record.minted();
        let mut replica = Bytes::new();
        replica.u64(counter + 1);
        replica.u64(clock + minted);
        batch.write(REPLICA.to_vec(), replica.finish());
        Self::commit(&engine, batch)?;
        if let Some(last) = field.meta.pending.get(&record.counter).copied() {
            field
                .view
                .merge(&Ranked::new(&field.events, &field.meta), &[last]);
        }
        self.counter = counter + 1;
        self.clock = clock + minted;
        Ok(record)
    }

    /// The push's answer for record `counter`: a Head outcome never becomes canonical as this
    /// device's, so its events leave the overlay, and its after-image (the field as the device
    /// rendered it after the write, §2.7) is archived as a `rejected` revision.
    /// Answers whether a snapshot had authored the record again.
    pub fn settle(&mut self, name: &str, counter: u64, merged: bool) -> Result<bool, Error> {
        let field = self.field(name)?;
        let reauthored = if merged {
            field.reauthored.contains(&counter)
        } else {
            field.reauthored.remove(&counter)
        };
        if merged {
            return Ok(reauthored);
        }
        let Some(last) = field.meta.pending.remove(&counter) else {
            return Ok(reauthored);
        };
        let content: Vec<char> = field.view.content.text.chars().collect();
        let image = Walker::render(
            &Ranked::new(&field.events, &field.meta),
            &field.view.version,
            &content,
            Length::Rooted {
                shown: content.len(),
                root: field.meta.root,
            },
            &[last],
        )
        .ok_or(Error::Mismatch("a record's after-image"))?;
        let mut batch = Batch::new();
        batch.delete(key(&field.prefix, b'r', &counter.to_be_bytes()));
        batch.write(
            key(&field.prefix, b'a', &counter.to_be_bytes()),
            image.into_iter().collect::<String>().into_bytes(),
        );
        field.meta.archived += 1;
        field.meta.dirty = true;
        batch.write(field.meta_key(), field.meta.encode());
        Self::commit(&field.events.engine, batch)?;
        Self::repair(field)?;
        Ok(reauthored)
    }

    /// With nothing pending the overlay is the canonical state, and the events' only use, rebasing
    /// pending records, is gone: the canonical text becomes the events' root, as a snapshot is
    /// (§4.1), and the stored events are dropped. A prediction that parted from the canonical
    /// state (law "Hidden", §2.8) is replaced first. Only a drain after another writer's entry
    /// merged over pending records, or a record answered Head, can part, so only that reads the
    /// canonical text. Keeping the old events under a repaired text would leave the walker
    /// ordering them as the device predicted while the text holds them in canonical order, so
    /// every later rebase and after-image over that stretch would read the wrong place.
    fn repair(field: &mut Field) -> Result<(), Error> {
        if !field.meta.pending.is_empty() || (field.meta.next == 0 && !field.meta.dirty) {
            return Ok(());
        }
        let text = if field.meta.dirty {
            let canonical = field.canonical_text()?;
            if canonical != field.view.content.text {
                field.divergences += 1;
            }
            canonical
        } else {
            std::mem::take(&mut field.view.content.text)
        };
        let mut batch = Batch::new();
        batch.delete_range(field.events.key(0), key(&field.prefix, b'f', &[]));
        field.events.starts.clear();
        field.events.next = 0;
        field.meta.next = 0;
        field.meta.frontier = Vec::new();
        field.meta.own.clear();
        field.meta.root = field.meta.count;
        field.meta.dirty = false;
        batch.write(field.meta_key(), field.meta.encode());
        Self::commit(&field.events.engine, batch)?;
        field.view = Branch::rooted(Text::new(text), Vec::new(), field.meta.root);
        Ok(())
    }

    /// Install one answer page of canonical entries (§4.1): apply each entry's ops through the
    /// tree, checking expected ids; merge other writers' entries into the overlay; check the
    /// root after the last entry; commit the page in one transaction. Answers the counters of
    /// this device's records the page made canonical.
    pub fn answer(&mut self, name: &str, entries: &[Entry]) -> Result<Vec<u64>, Error> {
        let writer = self.writer;
        let engine = Arc::clone(&self.engine);
        let field = self.field(name)?;
        let saved = field.meta.clone();
        let chunks = field.copy.chunks();
        let mut batch = Batch::new();
        let mut merged: Vec<Lv> = Vec::new();
        let mut own = Vec::new();
        let mut root = None;
        let prefix = field.prefix.clone();
        let generation = field.meta.generation;
        let stored = Stored {
            engine: &engine,
            prefix: &prefix,
            generation,
        };
        let scope = Scope::Field(name.as_bytes().to_vec());
        let mut tree = Tree::new(&stored, scope, field.meta.top, field.meta.count);
        let result = (|| {
            for entry in entries {
                if entry.seq <= field.meta.seq {
                    continue;
                }
                if entry.seq != field.meta.seq + 1 {
                    return Err(Error::Gap {
                        holds: field.meta.seq,
                        answer: entry.seq,
                    });
                }
                let mut changes = Vec::with_capacity(entry.ops.len());
                let mut removed = String::new();
                for op in &entry.ops {
                    let change = Self::apply(&mut tree, op, &mut removed)?;
                    field.copy.apply(&engine, &change)?;
                    changes.push(change);
                }
                let mine =
                    entry.writer == writer && field.meta.pending.contains_key(&entry.counter);
                if mine {
                    own.push(entry.counter);
                    field.reauthored.remove(&entry.counter);
                    batch.delete(key(&field.prefix, b'r', &entry.counter.to_be_bytes()));
                    if let Some(last) = field.meta.pending.remove(&entry.counter) {
                        let next = field.meta.next;
                        if let Some((_, (_, place))) = field.meta.own.range_mut(..=last).next_back()
                        {
                            *place = next;
                        }
                        let mut both = field.meta.frontier.clone();
                        both.push(last);
                        field.meta.frontier = field.events.history_dominators(&both);
                    }
                } else {
                    if !field.meta.pending.is_empty() {
                        field.meta.dirty = true;
                    }
                    let parents = field.meta.frontier.clone();
                    if let Some(last) = field.append(&mut batch, &parents, &changes, &removed) {
                        field.meta.frontier = vec![last];
                        merged.push(last);
                    }
                }
                field.meta.seq = entry.seq;
                root = Some(entry.root);
            }
            Ok(())
        })();
        if let Err(error) = result {
            field.rollback(saved);
            field.copy.restore(chunks);
            return Err(error);
        }
        let Some(root) = root else {
            return Ok(own);
        };
        if tree.root() != root {
            field.rollback(saved);
            field.copy.restore(chunks);
            return Err(Error::Mismatch("the visible root"));
        }
        tree.flush(&mut Batched {
            batch: &mut batch,
            prefix: &prefix,
            generation,
        })?;
        field.copy.flush(&mut batch);
        field.meta.top = tree.top();
        field.meta.count = tree.count();
        batch.write(field.meta_key(), field.meta.encode());
        Self::commit(&engine, batch)?;
        if !merged.is_empty() {
            field
                .view
                .merge(&Ranked::new(&field.events, &field.meta), &merged);
        }
        Self::repair(field)?;
        Ok(own)
    }

    /// The counters of the field's pending records, oldest first: the merged records a push
    /// names so the deployment renders `B` with them when its base lacks them.
    pub fn pending(&mut self, name: &str) -> Result<Vec<u64>, Error> {
        Ok(self.field(name)?.meta.pending.keys().copied().collect())
    }

    /// Apply one canonical op through the tree, checking the ids it expects; answers it as a
    /// change, and adds what a delete removed to `removed`.
    fn apply(tree: &mut Tree<'_>, canon: &Canon, removed: &mut String) -> Result<Change, Error> {
        if !canon.path.is_empty() || canon.fixup {
            return Err(Error::Mismatch("an op a text field does not hold"));
        }
        match &canon.op {
            Op::Insert {
                rank,
                left,
                first,
                text,
            } => {
                let held = if *rank == 0 { None } else { tree.id(rank - 1)? };
                if held != *left || *rank > tree.count() {
                    return Err(Error::Mismatch("an insert's left id"));
                }
                tree.replace(
                    *rank,
                    *rank,
                    &[Run {
                        first: *first,
                        text: text.clone(),
                    }],
                )?;
                Ok(Change::Insert {
                    rank: *rank,
                    text: text.clone(),
                })
            }
            Op::Delete { rank, len, first } => {
                if tree.id(*rank)? != Some(*first) || rank + len > tree.count() {
                    return Err(Error::Mismatch("a delete's first id"));
                }
                removed.push_str(&tree.text(*rank, *len)?);
                tree.replace(*rank, rank + len, &[])?;
                Ok(Change::Delete {
                    rank: *rank,
                    len: *len,
                })
            }
            _ => Err(Error::Mismatch("an op a text field does not hold")),
        }
    }

    /// A text record's changes: its one field's edits, at the field's root.
    fn changes(record: &Record) -> Vec<Change> {
        record
            .fields
            .iter()
            .flat_map(|write| write.edits.iter().map(|edit| edit.change.clone()))
            .collect()
    }

    /// Stage one answer page of a snapshot at `seq` (§3.4, §4.1), its leaf pages in visible
    /// order, in one transaction: the pages it closes are written under the field's next
    /// generation, and only the tree's open pages and the text stay in memory. The last page
    /// (`root` given) finishes the tree, checks `root`, and in one transaction writes the text
    /// copy, switches the field to the new generation, drops the old one and carries the pending
    /// records over; the feed then continues from `seq`. `held` are the pending records the
    /// snapshot holds, as its open answered. Answers, on the last page, the records it holds.
    pub fn stage(
        &mut self,
        name: &str,
        seq: u64,
        pages: &[Vec<u8>],
        root: Option<[u8; 32]>,
        held: &[u64],
    ) -> Result<Option<Vec<u64>>, Error> {
        let field = self.field(name)?;
        let next = field.meta.generation.wrapping_add(1);
        let mut batch = Batch::new();
        if field.stage.as_ref().is_none_or(|stage| stage.seq != seq) {
            // A new answer clears whatever an earlier one staged (P5).
            Field::clear(&field.prefix, next, &mut batch);
            field.stage = Some(Stage {
                seq,
                builder: Builder::default(),
                text: String::new(),
            });
        }
        let stage = field.stage.as_mut().ok_or(Error::Mismatch("a stage"))?;
        for bytes in pages {
            let decoded = Page::decode(bytes)?;
            let Items::Leaves(leaves) = decoded.items else {
                return Err(Error::Mismatch("a snapshot page above level 0"));
            };
            for leaf in &leaves {
                stage.text.push_str(&leaf.text);
            }
            stage.builder.feed(&leaves);
        }
        for built in std::mem::take(&mut stage.builder.pages) {
            batch.write(page(&field.prefix, next, &built.id), built.encode());
        }
        let Some(root) = root else {
            Self::commit(&field.events.engine, batch)?;
            return Ok(None);
        };
        let Stage {
            builder,
            text: whole,
            ..
        } = field.stage.take().ok_or(Error::Mismatch("a stage"))?;
        let (top, count, built) = builder.finish();
        if Digest::text(top) != root {
            let mut clear = Batch::new();
            Field::clear(&field.prefix, next, &mut clear);
            Self::commit(&field.events.engine, clear)?;
            return Err(Error::Mismatch("the snapshot's root"));
        }
        for page_built in &built {
            batch.write(
                page(&field.prefix, next, &page_built.id),
                page_built.encode(),
            );
        }
        Field::clear(&field.prefix, field.meta.generation, &mut batch);
        field.copy = Copy::write(text(&field.prefix, next), &whole, &mut batch);
        field.meta.generation = next;
        field.meta.top = top;
        field.meta.count = count;
        field.meta.seq = seq;
        field.meta.frontier = Vec::new();
        field.meta.root = count;
        let (overlay, last, held) = Self::reauthor(field, &mut batch, held, &whole)?;
        field.meta.dirty = last.is_some();
        batch.write(field.meta_key(), field.meta.encode());
        Self::commit(&field.events.engine, batch)?;
        field.view = Branch::rooted(
            Text::new(overlay),
            last.into_iter().collect(),
            field.meta.root,
        );
        Ok(Some(held))
    }

    /// Carry the pending records over a snapshot (§2.7): a record in `placed` is in it and
    /// leaves; every other one is authored again, in order, as fresh events standing on the
    /// snapshot, its changes as written. That overlay is a prediction: the deployment's record
    /// is unchanged, and the drain's repair replaces any part it got wrong (§2.8). Answers the
    /// overlay's text, its last event, and the counters the snapshot holds.
    fn reauthor(
        field: &mut Field,
        batch: &mut Batch,
        placed: &[u64],
        text: &str,
    ) -> Result<(String, Option<Lv>, Vec<u64>), Error> {
        let mut overlay = Text::new(text.to_owned());
        let mut parents: Vec<Lv> = Vec::new();
        let mut held = Vec::new();
        let counters: Vec<u64> = field.meta.pending.keys().copied().collect();
        for counter in counters {
            let record_key = key(&field.prefix, b'r', &counter.to_be_bytes());
            if placed.contains(&counter) {
                field.meta.pending.remove(&counter);
                batch.delete(record_key);
                held.push(counter);
                continue;
            }
            let bytes = field
                .events
                .engine
                .read(&record_key)?
                .ok_or(Error::Mismatch("a pending record's changes"))?;
            let changes = Self::changes(&Record::decode(&bytes)?);
            let removed = Diff::removed(&overlay.text, &changes);
            for change in &changes {
                match change {
                    Change::Delete { rank, len } => {
                        let at = (*rank as usize).min(overlay.chars);
                        let len = (*len as usize).min(overlay.chars - at);
                        overlay.remove(at, len);
                    }
                    Change::Insert { rank, text } => {
                        let at = (*rank as usize).min(overlay.chars);
                        overlay.insert(at, &text.chars().collect::<Vec<_>>());
                    }
                    _ => {}
                }
            }
            let first = field.meta.next;
            if let Some(last) = field.append(batch, &parents, &changes, &removed) {
                field.meta.pending.insert(counter, last);
                field.meta.own.insert(first, (last, Lv::MAX));
                field.reauthored.insert(counter);
                parents = vec![last];
            } else {
                field.meta.pending.remove(&counter);
                batch.delete(record_key);
            }
        }
        Ok((overlay.text, parents.first().copied(), held))
    }

    /// The field as the device holds it: its overlay, its canonical text and root (read from the
    /// store), its seq, its pending records, its repairs and its archived after-images.
    pub fn state(&mut self, name: &str) -> Result<State, Error> {
        let field = self.field(name)?;
        let canonical = field.canonical_text()?;
        let low = key(&field.prefix, b'a', &[]);
        let high = key(&field.prefix, b'b', &[]);
        let mut archive = Vec::new();
        for (_, value) in field.events.engine.transaction().scan(
            Bound::Included(low.as_slice()),
            Bound::Excluded(high.as_slice()),
            Order::Asc,
            usize::MAX,
        )? {
            archive.push(String::from_utf8_lossy(&value).into_owned());
        }
        Ok(State {
            text: field.view.content.text.clone(),
            canonical,
            root: Digest::text(field.meta.top),
            seq: field.meta.seq,
            pending: field.meta.pending.len(),
            divergences: field.divergences,
            archive,
        })
    }
}

/// A field's state, as `Device::state` reports it.
pub struct State {
    pub text: String,
    pub canonical: String,
    pub root: [u8; 32],
    pub seq: u64,
    pub pending: usize,
    pub divergences: u64,
    pub archive: Vec<String>,
}
