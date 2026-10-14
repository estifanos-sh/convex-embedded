//! A text field on the device (protocol §4.1): its value resident as the overlay, its canonical
//! branch as the visible tree's pages and a copy of its text in chunks, the walker's events, and
//! its pending records, all in the store. A write appends its changes as events standing on the
//! overlay's version; each feed answer page applies its canonical ops through the tree, checking
//! every expected id, and checks the visible root (§2.6), at a cost of the pages its ops touch.

use std::borrow::Cow;
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound;

use sequence::text::pages::{Builder, Id as PageId, Items, Page, Tree};
use sequence::text::pieces::Pieces;
use sequence::text::visible::Run;
use sequence::{
    Branch, Canon, Change, Diff, Digest, Edit, Entries, Entry, Event, GraphEntry, History, Id,
    Length, Lv, Op, Pages, Run as LogRun, Scope, Sequence, Source, StoreKey, Walker, Writer,
};
use value::{Reader, Refusal, Value, Writer as Bytes};

use super::copy::Copy;
use super::meta::{Meta, Pending};
use super::records::Records;
use super::writes::Writes;
use super::Fed;
use crate::error::StorageError;
use crate::keyspace::search::Moved;
use crate::keyspace::Keys;

#[cold]
#[inline(never)]
fn broken(what: &str) -> StorageError {
    StorageError::Invariant(format!("a text field: {what}"))
}

/// The engine's failure as the store answers it: a write the API refuses, a bound crossed, or a
/// state that does not hold what the engine expected.
#[cold]
#[inline(never)]
pub(crate) fn engine(error: sequence::Error) -> StorageError {
    match error {
        sequence::Error::Invalid(what) => StorageError::InvalidArgument(what),
        sequence::Error::Limit(_) => {
            StorageError::Inadmissible(crate::types::Refusal::LimitExceeded)
        }
        sequence::Error::Decode(refusal) => StorageError::Invariant(refusal.to_string()),
        sequence::Error::Mismatch(what) | sequence::Error::Store(what) => {
            StorageError::Invariant(what)
        }
    }
}

#[cold]
#[inline(never)]
fn refused(refusal: &Refusal) -> StorageError {
    StorageError::Invariant(format!("a text field's stored bytes: {refusal}"))
}

/// The overlay's content: the field's text, a scalar a character, and the window each change
/// moved since the windows were last taken, which the search indexes over the text read.
#[derive(Default)]
pub(crate) struct Chars {
    text: String,
    scalars: usize,
    changed: Vec<(String, String)>,
}

impl Chars {
    fn new(text: String) -> Self {
        let scalars = text.chars().count();
        Self {
            text,
            scalars,
            changed: Vec::new(),
        }
    }

    fn byte(&self, pos: usize) -> usize {
        self.text
            .char_indices()
            .nth(pos)
            .map_or(self.text.len(), |(byte, _)| byte)
    }

    /// Bytes `start..end` widened over the alphanumeric characters beside them, so the window's
    /// tokens are the same whatever lies outside it.
    fn widen(&self, start: usize, end: usize) -> (usize, usize) {
        let from = self.text[..start]
            .char_indices()
            .rev()
            .take_while(|(_, ch)| ch.is_alphanumeric())
            .last()
            .map_or(start, |(at, _)| at);
        let to = self.text[end..]
            .char_indices()
            .find(|(_, ch)| !ch.is_alphanumeric())
            .map_or(self.text.len(), |(at, _)| end + at);
        (from, to)
    }
}

impl Sequence<char> for Chars {
    fn insert(&mut self, pos: usize, content: &[char]) {
        let byte = self.byte(pos);
        let inserted: String = content.iter().collect();
        let (from, to) = self.widen(byte, byte);
        let after = [&self.text[from..byte], &inserted, &self.text[byte..to]].concat();
        self.changed.push((self.text[from..to].to_owned(), after));
        self.text.insert_str(byte, &inserted);
        self.scalars += content.len();
    }

    fn remove(&mut self, pos: usize, len: usize) {
        let start = self.byte(pos);
        let end = self.byte(pos + len);
        let (from, to) = self.widen(start, end);
        let after = [&self.text[from..start], &self.text[end..to]].concat();
        self.changed.push((self.text[from..to].to_owned(), after));
        self.text.replace_range(start..end, "");
        self.scalars -= len;
    }

    fn len(&self) -> usize {
        self.scalars
    }
}

/// The walker's events with each element tagged by the event that holds it, so a merge's output
/// names where each scalar came from.
struct Tagged<'r>(&'r dyn Source<char>);

impl Source<(char, Lv)> for Tagged<'_> {
    fn entries(&self) -> &dyn Entries {
        self.0.entries()
    }

    fn run(&self, version: Lv) -> Cow<'_, LogRun<(char, Lv)>> {
        let run = self.0.run(version);
        let tag = |content: &[char]| -> Vec<(char, Lv)> {
            content.iter().copied().zip(run.start..).collect()
        };
        Cow::Owned(LogRun {
            start: run.start,
            edit: match &run.edit {
                Event::Insert { pos, content } => Event::Insert {
                    pos: *pos,
                    content: tag(content),
                },
                Event::Delete {
                    pos,
                    len,
                    forward,
                    content,
                } => Event::Delete {
                    pos: *pos,
                    len: *len,
                    forward: *forward,
                    content: tag(content),
                },
            },
        })
    }

    fn rank(&self, version: Lv) -> (u32, Lv) {
        self.0.rank(version)
    }
}

/// The overlay as `Pieces` over canonical(S): each scalar a merge places is named by the id its
/// record minted for the event that inserted it (`minted`, by event); one no record names leaves
/// the view nameless.
struct Shown<'m> {
    pieces: Pieces,
    minted: &'m [(Lv, Lv, Id)],
    nameless: bool,
}

impl Shown<'_> {
    fn id(&self, lv: Lv) -> Option<Id> {
        let at = self.minted.partition_point(|(_, end, _)| *end <= lv);
        let (start, _, first) = self.minted.get(at)?;
        (*start <= lv).then(|| first.add(lv - start))
    }
}

impl Sequence<(char, Lv)> for Shown<'_> {
    fn insert(&mut self, pos: usize, content: &[(char, Lv)]) {
        let mut rank = u32::try_from(pos).unwrap_or(u32::MAX);
        let mut run: Option<(Id, String)> = None;
        for (ch, lv) in content {
            let Some(id) = self.id(*lv) else {
                self.nameless = true;
                return;
            };
            match &mut run {
                Some((first, text))
                    if first
                        .add(u32::try_from(text.chars().count()).unwrap_or(u32::MAX) - 1)
                        .precedes(&id) =>
                {
                    text.push(*ch);
                }
                _ => {
                    if let Some((first, text)) = run.take() {
                        self.pieces.insert(rank, first, &text);
                        rank += u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
                    }
                    run = Some((id, ch.to_string()));
                }
            }
        }
        if let Some((first, text)) = run {
            self.pieces.insert(rank, first, &text);
        }
    }

    fn remove(&mut self, pos: usize, len: usize) {
        self.pieces.delete(
            u32::try_from(pos).unwrap_or(u32::MAX),
            u32::try_from(len).unwrap_or(u32::MAX),
        );
    }

    fn len(&self) -> usize {
        self.pieces.len() as usize
    }
}

/// Where a field's records live in the store: each key's prefix, which a generation, an event, or
/// a counter extends.
pub(crate) struct Prefix {
    pub(crate) meta: Vec<u8>,
    pub(crate) pages: Vec<u8>,
    pub(crate) copy: Vec<u8>,
    pub(crate) events: Vec<u8>,
    pub(crate) archive: Vec<u8>,
    pub(crate) state: Vec<u8>,
    pub(crate) rows: Vec<u8>,
    pub(crate) bases: Vec<u8>,
    pub(crate) pending: Vec<u8>,
    pub(crate) anchor: Vec<u8>,
}

impl Prefix {
    pub(crate) fn page(&self, generation: u32, id: &PageId) -> Vec<u8> {
        let mut key = self.pages.clone();
        key.extend_from_slice(&generation.to_be_bytes());
        key.extend_from_slice(id);
        key
    }

    fn pages_of(&self, generation: u32) -> Vec<u8> {
        let mut key = self.pages.clone();
        key.extend_from_slice(&generation.to_be_bytes());
        key
    }

    pub(crate) fn copy_of(&self, generation: u32) -> Vec<u8> {
        let mut key = self.copy.clone();
        key.extend_from_slice(&generation.to_be_bytes());
        key
    }

    fn event(&self, lv: Lv) -> Vec<u8> {
        let mut key = self.events.clone();
        key.extend_from_slice(&lv.to_be_bytes());
        key
    }

    pub(crate) fn archived(&self, counter: u64) -> Vec<u8> {
        Self::at(&self.archive, counter)
    }

    /// `prefix` extended by a seq or a counter.
    pub(crate) fn at(prefix: &[u8], at: u64) -> Vec<u8> {
        let mut key = prefix.to_vec();
        key.extend_from_slice(&at.to_be_bytes());
        key
    }

    /// The key past every key `prefix` starts.
    pub(crate) fn end(prefix: &[u8]) -> Vec<u8> {
        let mut out = prefix.to_vec();
        while let Some(last) = out.pop() {
            if last < 0xFF {
                out.push(last + 1);
                return out;
            }
        }
        vec![0xFF; prefix.len() + 1]
    }

    /// Delete generation `generation`'s pages and text copy.
    fn clear(&self, generation: u32, staged: &mut Writes) {
        let pages = self.pages_of(generation);
        let copy = self.copy_of(generation);
        staged.range(pages.clone(), Self::end(&pages));
        staged.range(copy.clone(), Self::end(&copy));
    }
}

/// The walker's events, read from the store and from those this operation appended: one record a
/// run, keyed by its first event.
struct Events<'a, 'k> {
    keys: &'a Keys<'k>,
    prefix: &'a Prefix,
    fresh: &'a BTreeMap<Lv, Vec<u8>>,
    /// The first event of every stored run, ascending: the one index the store needs resident.
    starts: &'a [Lv],
    next: Lv,
    /// The first read or decode that failed. The walker's port cannot fail, so a run the store
    /// could not answer reads as an empty deletion standing on nothing, which no merge places,
    /// and the operation answers this error once the walker returns (`Ranked::check`).
    failed: Cell<Option<StorageError>>,
}

impl Events<'_, '_> {
    fn encode(run: &LogRun<char>, parents: &[Lv]) -> Vec<u8> {
        let mut out = Bytes::new();
        out.u32(run.start);
        out.count(parents.len());
        for parent in parents {
            out.u32(*parent);
        }
        match &run.edit {
            Event::Insert { pos, content } => {
                out.byte(0);
                out.u32(*pos);
                out.str(&content.iter().collect::<String>());
            }
            Event::Delete {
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
            0 => Event::Insert {
                pos: reader.u32()?,
                content: reader.str()?.chars().collect(),
            },
            _ => Event::Delete {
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

    /// The run holding `version`, or, when the store cannot answer it, a run no merge places,
    /// with the failure kept for `Ranked::check`.
    fn load(&self, version: Lv) -> (GraphEntry, LogRun<char>) {
        let at = self.starts.partition_point(|start| *start <= version);
        let start = self
            .starts
            .get(at.saturating_sub(1))
            .copied()
            .unwrap_or_default();
        let read = match self.fresh.get(&start) {
            Some(bytes) => Ok(Some(Cow::Borrowed(bytes.as_slice()))),
            None => self
                .keys
                .read(&self.prefix.event(start))
                .map(|bytes| bytes.map(Cow::Owned)),
        };
        let decoded = match read {
            Ok(Some(bytes)) => Self::decode(&bytes).map_err(|refusal| refused(&refusal)),
            Ok(None) => Err(broken("an event the field's index names")),
            Err(error) => Err(error),
        };
        decoded.unwrap_or_else(|error| {
            let first = self.failed.take();
            self.failed.set(Some(first.unwrap_or(error)));
            (
                GraphEntry {
                    start,
                    end: start + 1,
                    parents: Vec::new(),
                },
                LogRun {
                    start,
                    edit: Event::Delete {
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

impl Entries for Events<'_, '_> {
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
/// feed made canonical at the place the log stood at then.
struct Ranked<'a, 'k> {
    events: Events<'a, 'k>,
    own: &'a BTreeMap<Lv, (Lv, Lv)>,
}

impl Ranked<'_, '_> {
    /// The first read the walker's reads hid, now that it has returned.
    fn check(&self) -> Result<(), StorageError> {
        self.events.failed.take().map_or(Ok(()), Err)
    }
}

impl Source<char> for Ranked<'_, '_> {
    fn entries(&self) -> &dyn Entries {
        &self.events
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
struct Stored<'a, 'k> {
    keys: &'a Keys<'k>,
    prefix: &'a Prefix,
    generation: u32,
}

impl Pages for Stored<'_, '_> {
    fn read(&self, key: &StoreKey) -> Result<Option<Vec<u8>>, sequence::Error> {
        self.keys
            .read(&self.prefix.page(self.generation, &key.id))
            .map_err(|error| sequence::Error::Store(error.to_string()))
    }

    fn write(&mut self, _: StoreKey, _: Vec<u8>) -> Result<(), sequence::Error> {
        Err(sequence::Error::mismatch("a page written through a read"))
    }

    fn delete(&mut self, _: &StoreKey) -> Result<(), sequence::Error> {
        Err(sequence::Error::mismatch("a page deleted through a read"))
    }
}

/// The field's page writes, gathered into the operation's writes.
struct Batched<'a> {
    staged: &'a mut Writes,
    prefix: &'a Prefix,
    generation: u32,
}

impl Pages for Batched<'_> {
    fn read(&self, _: &StoreKey) -> Result<Option<Vec<u8>>, sequence::Error> {
        Ok(None)
    }

    fn write(&mut self, key: StoreKey, bytes: Vec<u8>) -> Result<(), sequence::Error> {
        self.staged
            .put(self.prefix.page(self.generation, &key.id), bytes);
        Ok(())
    }

    fn delete(&mut self, key: &StoreKey) -> Result<(), sequence::Error> {
        self.staged
            .delete(self.prefix.page(self.generation, &key.id));
        Ok(())
    }
}

/// A snapshot being installed an answer page at a time: the tree built so far (its open pages
/// only, each closed one written as it closes) and the text, which becomes the overlay.
struct Stage {
    answer: Vec<u8>,
    seq: u64,
    builder: Builder,
    text: String,
}

/// A text field as the store holds it resident: its meta, the index of its events, the overlay,
/// the copy's chunk index, and a snapshot being staged.
pub(crate) struct Text {
    pub(crate) meta: Meta,
    starts: Vec<Lv>,
    /// Runs appended by the operation in progress, until its writes reach the store.
    fresh: BTreeMap<Lv, Vec<u8>>,
    view: Branch<Chars>,
    copy: Copy,
    stage: Option<Stage>,
    /// This writer's records whose events still stand, pending or settled.
    pub(crate) records: Records,
    /// Each of those records by its first event: its last, and the place it ranks at among
    /// concurrent insertions (`Lv::MAX` while pending).
    own: BTreeMap<Lv, (Lv, Lv)>,
    pub(crate) divergences: u64,
    /// The overlay was replaced whole since the last `moved`, so its windows say nothing.
    rebuilt: bool,
}

impl Text {
    /// The field `meta` describes, read from the store.
    pub(crate) fn open(keys: &Keys<'_>, prefix: &Prefix, meta: Meta) -> Result<Self, StorageError> {
        let mut starts = Vec::new();
        let low = prefix.events.clone();
        let high = Prefix::end(&low);
        keys.visit(
            Bound::Included(low.as_slice()),
            Bound::Excluded(high.as_slice()),
            lsm::Order::Asc,
            usize::MAX,
            &mut |key, _| {
                if let Some(bytes) = key.get(low.len()..low.len() + 4) {
                    starts.push(u32::from_be_bytes(bytes.try_into().unwrap_or([0; 4])));
                }
            },
        )?;
        let (copy, text) = Copy::open(keys, prefix.copy_of(meta.generation))?;
        let records = Records::open(keys, prefix)?;
        let own = records
            .all()
            .map(|(_, held)| (held.first, (held.last, held.place)))
            .collect();
        let mut field = Self {
            meta,
            starts,
            fresh: BTreeMap::new(),
            view: Branch::new(Chars::default(), Vec::new()),
            copy,
            stage: None,
            records,
            own,
            divergences: 0,
            rebuilt: false,
        };
        field.reset(keys, prefix, text)?;
        field.view.content.changed.clear();
        Ok(field)
    }

    fn ranked<'a, 'k>(&'a self, keys: &'a Keys<'k>, prefix: &'a Prefix) -> Ranked<'a, 'k> {
        Ranked {
            events: Events {
                keys,
                prefix,
                fresh: &self.fresh,
                starts: &self.starts,
                next: self.meta.next,
                failed: Cell::new(None),
            },
            own: &self.own,
        }
    }

    /// The pending records' last events.
    fn lasts(&self) -> Vec<Lv> {
        self.records
            .all()
            .filter(|(_, held)| held.pending())
            .map(|(_, held)| held.last)
            .collect()
    }

    /// Merges `heads` into the overlay.
    fn merge(
        &mut self,
        keys: &Keys<'_>,
        prefix: &Prefix,
        heads: &[Lv],
    ) -> Result<(), StorageError> {
        let mut view = std::mem::replace(&mut self.view, Branch::new(Chars::default(), vec![]));
        let ranked = self.ranked(keys, prefix);
        view.merge(&ranked, heads);
        ranked.check()?;
        self.view = view;
        Ok(())
    }

    /// The overlay as the store holds it: rooted at the canonical copy at the frontier, or,
    /// past a refusal that left records pending, at the anchor's text and version with the
    /// frontier merged forward; the pending records merged on top.
    fn reset(
        &mut self,
        keys: &Keys<'_>,
        prefix: &Prefix,
        text: String,
    ) -> Result<(), StorageError> {
        let mut heads = self.lasts();
        self.view = match &self.meta.anchor {
            Some(version) => {
                heads.extend_from_slice(&self.meta.frontier);
                let (_, anchored) = Copy::open(keys, prefix.anchor.clone())?;
                Branch::rooted(Chars::new(anchored), version.clone(), self.meta.root)
            }
            None => Branch::rooted(Chars::new(text), self.meta.frontier.clone(), self.meta.root),
        };
        if heads.is_empty() {
            return Ok(());
        }
        self.merge(keys, prefix, &heads)
    }

    /// Drops the anchor: the events it stood among are dropped.
    fn unanchor(&mut self, prefix: &Prefix, staged: &mut Writes) {
        if self.meta.anchor.take().is_some() {
            staged.range(prefix.anchor.clone(), Prefix::end(&prefix.anchor));
        }
    }

    /// The overlay: what a handler reads.
    pub(crate) fn overlay(&self) -> &str {
        &self.view.content.text
    }

    /// What the overlay's text did since the last call: the windows its changes moved, or the
    /// whole text when it was replaced.
    pub(crate) fn moved(&mut self) -> Option<Moved> {
        let windows = std::mem::take(&mut self.view.content.changed);
        if std::mem::take(&mut self.rebuilt) {
            return Some(Moved::Whole(self.view.content.text.clone()));
        }
        (!windows.is_empty()).then_some(Moved::Edits(windows))
    }

    /// The scalars the overlay holds.
    pub(crate) fn len(&self) -> usize {
        self.view.content.scalars
    }

    /// The canonical text, read from its copy.
    pub(crate) fn canonical(&self, keys: &Keys<'_>) -> Result<String, StorageError> {
        self.copy.text(keys)
    }

    pub(crate) fn root(&self) -> [u8; 32] {
        Digest::text(self.meta.top)
    }

    /// The root of the view a record authored now stands on (§4.4): the overlay as pieces of
    /// canonical(S), whose root names it, and the scalars the pending records minted, each by its
    /// id, as the walker merges them onto canonical(S). It costs the pending records' events, never
    /// the text. An overlay the walker does not reproduce, or a scalar no record of `writer`
    /// minted, has no root a `B` can share: such a record settles Head.
    pub(crate) fn view(
        &self,
        keys: &Keys<'_>,
        prefix: &Prefix,
        writer: Writer,
    ) -> Result<[u8; 32], StorageError> {
        let canonical = self.root();
        let lasts = self.lasts();
        if lasts.is_empty() {
            return Ok(canonical);
        }
        let minted = self.minted(writer);
        let shown = Shown {
            pieces: Pieces::new(self.meta.count),
            minted: &minted,
            nameless: false,
        };
        let ranked = self.ranked(keys, prefix);
        let mut branch = Branch::rooted(shown, self.meta.frontier.clone(), self.meta.root);
        branch.merge(&Tagged(&ranked), &lasts);
        ranked.check()?;
        if branch.content.nameless || branch.content.len() != self.len() {
            return Ok([0; 32]);
        }
        Ok(branch.content.pieces.root(&canonical))
    }

    /// The ids the records whose events stand minted, by event: each insertion's events and the
    /// first id they took, ascending.
    fn minted(&self, writer: Writer) -> Vec<(Lv, Lv, Id)> {
        let mut minted = Vec::new();
        for (_, held) in self.records.all() {
            let mut lv = held.first;
            let mut clock = held.clock;
            for edit in &held.edits {
                match &edit.change {
                    Change::Insert { text, .. } => {
                        let len = u32::try_from(text.chars().count()).unwrap_or(u32::MAX);
                        if len > 0 {
                            minted.push((lv, lv + len, Id { writer, clock }));
                        }
                        lv += len;
                        clock += u64::from(len);
                    }
                    Change::Delete { len, .. } => lv += len,
                    _ => {}
                }
            }
        }
        minted.sort_unstable_by_key(|(start, _, _)| *start);
        minted
    }

    /// Records `moved` (each counter with its write's first clock as authored again) take their
    /// new clocks: a plain text's records name no id, so nothing else moves.
    pub(crate) fn reclock(&mut self, prefix: &Prefix, staged: &mut Writes, moved: &[(u64, u64)]) {
        for (counter, clock) in moved {
            self.records
                .update(prefix, staged, *counter, &mut |held| held.clock = *clock);
        }
    }

    /// The writes an operation leaves once it succeeds: its meta. The runs it appended are in the
    /// store from here on.
    pub(crate) fn finish(&mut self, prefix: &Prefix, staged: &mut Writes) {
        staged.put(prefix.meta.clone(), self.meta.encode());
        self.fresh.clear();
    }

    /// Append `changes` as events, the first standing on `parents`, each delete keeping the text
    /// it removed; answers the last event.
    fn append(
        &mut self,
        prefix: &Prefix,
        staged: &mut Writes,
        parents: &[Lv],
        changes: &[Change],
        removed: &str,
    ) -> Option<Lv> {
        let mut parents = parents.to_vec();
        let mut last = None;
        let mut taken = removed.chars();
        for change in changes {
            let edit = match change {
                Change::Delete { rank, len } => Event::Delete {
                    pos: *rank,
                    len: *len,
                    forward: true,
                    content: taken.by_ref().take(*len as usize).collect(),
                },
                Change::Insert { rank, text } => Event::Insert {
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
            let bytes = Events::encode(&run, &parents);
            staged.put(prefix.event(start), bytes.clone());
            self.fresh.insert(start, bytes);
            self.starts.push(start);
            self.meta.next = start + len;
            parents = vec![start + len - 1];
            last = Some(start + len - 1);
        }
        last
    }

    /// The handler's write on the device: the changes from the overlay to `written`, appended as
    /// pending record `counter`'s events and merged into the overlay. Answers the changes, none
    /// when `written` is the overlay.
    pub(crate) fn edit(
        &mut self,
        keys: &Keys<'_>,
        prefix: &Prefix,
        staged: &mut Writes,
        counter: u64,
        written: &str,
        clock: u64,
    ) -> Result<Option<Vec<Change>>, StorageError> {
        let base = self.view.content.text.as_str();
        let changes = Diff::text_changes(base, written);
        if changes.is_empty() {
            return Ok(None);
        }
        let removed = Diff::removed(base, &changes);
        let parents = self.view.version.clone();
        let first = self.meta.next;
        let Some(last) = self.append(prefix, staged, &parents, &changes, &removed) else {
            return Ok(None);
        };
        self.hold(
            prefix,
            staged,
            counter,
            (first, last),
            clock,
            &changes,
            false,
        );
        self.merge(keys, prefix, &[last])?;
        Ok(Some(changes))
    }

    /// Holds pending record `counter`, its events `first..=last`, which its `changes` made, their
    /// insertions minting from `clock`.
    #[expect(clippy::too_many_arguments, reason = "a record's whole hold")]
    fn hold(
        &mut self,
        prefix: &Prefix,
        staged: &mut Writes,
        counter: u64,
        (first, last): (Lv, Lv),
        clock: u64,
        changes: &[Change],
        reauthored: bool,
    ) {
        let authored = self.meta.tick;
        self.meta.tick += 1;
        self.records.put(
            prefix,
            staged,
            counter,
            Pending {
                first,
                last,
                place: Lv::MAX,
                reauthored,
                clock,
                edits: changes
                    .iter()
                    .map(|change| Edit {
                        path: Vec::new(),
                        change: change.clone(),
                    })
                    .collect(),
                authored,
                ..Pending::default()
            },
        );
        self.own.insert(first, (last, Lv::MAX));
    }

    fn render(
        &self,
        keys: &Keys<'_>,
        prefix: &Prefix,
        version: &[Lv],
    ) -> Result<Option<String>, StorageError> {
        let content: Vec<char> = self.view.content.text.chars().collect();
        let ranked = self.ranked(keys, prefix);
        let rendered = Walker::render(
            &ranked,
            &self.view.version,
            &content,
            Length::Rooted {
                shown: content.len(),
                root: self.meta.root,
            },
            version,
        );
        ranked.check()?;
        Ok(rendered.map(|rendered| rendered.into_iter().collect()))
    }

    /// The field as the device rendered it right after pending record `counter`'s write.
    pub(crate) fn image(
        &self,
        keys: &Keys<'_>,
        prefix: &Prefix,
        counter: u64,
    ) -> Result<Option<String>, StorageError> {
        let Some(held) = self.records.pending(counter) else {
            return Ok(None);
        };
        self.render(keys, prefix, &[held.last])?
            .map(Some)
            .ok_or_else(|| broken("a record's after-image"))
    }

    /// A record that settled without merging leaves the overlay, its after-image (the field as
    /// the device rendered it after the write, §2.7) archived. Answers whether it was pending
    /// here.
    pub(crate) fn refuse(
        &mut self,
        keys: &Keys<'_>,
        prefix: &Prefix,
        staged: &mut Writes,
        counter: u64,
    ) -> Result<bool, StorageError> {
        if !self.archive(keys, prefix, staged, counter)? {
            return Ok(false);
        }
        self.leave(keys, prefix, staged, counter)?;
        self.repair(keys, prefix, staged)?;
        Ok(true)
    }

    /// Archives pending record `counter`'s after-image, the field as the device rendered it right
    /// after the write (§2.7). Answers whether it was pending here.
    pub(crate) fn archive(
        &mut self,
        keys: &Keys<'_>,
        prefix: &Prefix,
        staged: &mut Writes,
        counter: u64,
    ) -> Result<bool, StorageError> {
        let Some(image) = self.image(keys, prefix, counter)? else {
            return Ok(false);
        };
        staged.put(prefix.archived(counter), Value::String(image).encode());
        self.meta.archived += 1;
        Ok(true)
    }

    /// Pending record `counter` leaves the overlay: it settled another way than as written.
    fn leave(
        &mut self,
        keys: &Keys<'_>,
        prefix: &Prefix,
        staged: &mut Writes,
        counter: u64,
    ) -> Result<(), StorageError> {
        let settled = self.meta.tick;
        self.meta.tick += 1;
        self.records.update(prefix, staged, counter, &mut |held| {
            held.settled = Some(settled);
        });
        self.meta.dirty = true;
        // A record pending past the refused one stood on it, and its own entry can bring the
        // refused events into the canonical frontier, whose text is then not the canonical copy.
        // Until then the frontier's text is the copy, so it is anchored there now.
        if self.records.count() > 0 && self.meta.anchor.is_none() {
            let text = self.copy_text(keys)?;
            Copy::write(prefix.anchor.clone(), &text, staged);
            self.meta.anchor = Some(self.meta.frontier.clone());
        }
        Ok(())
    }

    /// With nothing pending the overlay is the canonical state, and the events' only use,
    /// rebasing pending records, is gone: the canonical text becomes the events' root, as a
    /// snapshot is (§4.1), and the stored events are dropped. A prediction that parted from the
    /// canonical state (law "Hidden", §2.8) is replaced first: only a drain after another
    /// writer's entry merged over pending records, or a record answered Head, can part, so only
    /// that reads the canonical text.
    fn repair(
        &mut self,
        keys: &Keys<'_>,
        prefix: &Prefix,
        staged: &mut Writes,
    ) -> Result<(), StorageError> {
        if self.records.count() > 0 || (self.meta.next == 0 && !self.meta.dirty) {
            return Ok(());
        }
        let text = if self.meta.dirty {
            let canonical = self.copy_text(keys)?;
            if canonical != self.view.content.text {
                self.divergences += 1;
                self.rebuilt = true;
            }
            canonical
        } else {
            std::mem::take(&mut self.view.content.text)
        };
        let changed = std::mem::take(&mut self.view.content.changed);
        staged.range(prefix.events.clone(), Prefix::end(&prefix.events));
        self.starts.clear();
        self.fresh.clear();
        self.meta.next = 0;
        self.meta.frontier = Vec::new();
        self.records.clear(prefix, staged);
        self.own.clear();
        self.unanchor(prefix, staged);
        self.meta.root = self.meta.count;
        self.meta.dirty = false;
        self.view = Branch::rooted(Chars::new(text), Vec::new(), self.meta.root);
        self.view.content.changed = changed;
        Ok(())
    }

    /// The canonical text, with the copy's changes this operation has not written yet.
    fn copy_text(&self, keys: &Keys<'_>) -> Result<String, StorageError> {
        self.copy.text(keys)
    }

    /// Install one answer page of canonical entries (§4.1): apply each entry's ops through the
    /// tree, checking expected ids; merge other writers' entries into the overlay; check the root
    /// after the last entry. A page that does not continue the field, or whose ids or root do not
    /// hold, writes nothing, and the caller drops this resident copy.
    pub(crate) fn answer(
        &mut self,
        keys: &Keys<'_>,
        prefix: &Prefix,
        staged: &mut Writes,
        author: Option<Writer>,
        entries: &[Entry],
    ) -> Result<Fed, StorageError> {
        let mut page = Writes::default();
        let mut merged: Vec<Lv> = Vec::new();
        let mut own = Vec::new();
        let mut root = None;
        let generation = self.meta.generation;
        let stored = Stored {
            keys,
            prefix,
            generation,
        };
        let scope = Scope::Field(self.meta.name.clone());
        let mut tree = Tree::new(&stored, scope, self.meta.top, self.meta.count);
        for entry in entries {
            if entry.seq <= self.meta.seq {
                continue;
            }
            if entry.seq != self.meta.seq + 1 {
                return Ok(Fed::Gap {
                    holds: self.meta.seq,
                    answer: entry.seq,
                });
            }
            // The deployment's write for a record of this replica it answered Head: the record,
            // shown as written until now, leaves for it.
            if let (Some(writer), Some((of, counter))) = (author, entry.head_of) {
                if of == writer && self.archive(keys, prefix, &mut page, counter)? {
                    own.push(counter);
                    self.leave(keys, prefix, &mut page, counter)?;
                }
            }
            let mut changes = Vec::with_capacity(entry.ops.len());
            let mut removed = String::new();
            for op in &entry.ops {
                let change = match Self::apply(&mut tree, op, &mut removed) {
                    Ok(change) => change,
                    Err(sequence::Error::Mismatch(what)) => return Ok(Fed::Mismatch(what)),
                    Err(error) => return Err(engine(error)),
                };
                self.copy.apply(keys, &change)?;
                changes.push(change);
            }
            let mine = match author {
                Some(writer) if writer == entry.writer => self
                    .records
                    .pending(entry.counter)
                    .map(|held| (held.first, held.last)),
                _ => None,
            };
            let mut adopted = false;
            if let Some((first, last)) = mine {
                own.push(entry.counter);
                adopted = self.placed(keys, prefix, &mut page, entry.counter, first, last)?;
            }
            if !adopted {
                if mine.is_some() || self.records.count() > 0 {
                    self.meta.dirty = true;
                }
                let parents = self.meta.frontier.clone();
                if let Some(last) = self.append(prefix, &mut page, &parents, &changes, &removed) {
                    self.meta.frontier = vec![last];
                    merged.push(last);
                }
            }
            self.meta.seq = entry.seq;
            root = Some(entry.root);
        }
        let seq = self.meta.seq;
        let Some(root) = root else {
            return Ok(Fed::Applied { seq, own });
        };
        if tree.root() != root {
            return Ok(Fed::Mismatch("the visible root".to_owned()));
        }
        tree.flush(&mut Batched {
            staged: &mut page,
            prefix,
            generation,
        })
        .map_err(engine)?;
        self.meta.top = tree.top();
        self.meta.count = tree.count();
        drop(tree);
        if !merged.is_empty() {
            self.merge(keys, prefix, &merged)?;
        }
        // The repair reads the canonical text through the copy's unwritten chunks, and drops the
        // events after the page's own.
        self.repair(keys, prefix, &mut page)?;
        self.copy.flush(&mut page);
        page.append(staged);
        Ok(Fed::Applied { seq, own })
    }

    /// This replica's pending record `counter`, its events `first..=last`, placed by the feed:
    /// it settles, and its events join the canonical frontier when everything they stood on is
    /// there. Answers whether they joined. One authored on a record that left (answered Head, or
    /// refused) stands on events the deployment never placed, so the frontier, whose text must
    /// stay the canonical copy, takes its entry as the deployment wrote it.
    fn placed(
        &mut self,
        keys: &Keys<'_>,
        prefix: &Prefix,
        staged: &mut Writes,
        counter: u64,
        first: Lv,
        last: Lv,
    ) -> Result<bool, StorageError> {
        let (next, settled) = (self.meta.next, self.meta.tick);
        self.meta.tick += 1;
        self.records.update(prefix, staged, counter, &mut |held| {
            held.place = next;
            held.settled = Some(settled);
        });
        if let Some((_, place)) = self.own.get_mut(&first) {
            *place = next;
        }
        let ranked = self.ranked(keys, prefix);
        let history = History::new(&ranked.events);
        let (stood, _) = ranked.events.load(first);
        let frontier = stood
            .parents
            .iter()
            .all(|parent| history.contains(&self.meta.frontier, *parent))
            .then(|| {
                let mut both = self.meta.frontier.clone();
                both.push(last);
                history.dominators(&both)
            });
        ranked.check()?;
        let joined = frontier.is_some();
        if let Some(frontier) = frontier {
            self.meta.frontier = frontier;
        }
        Ok(joined)
    }

    /// Apply one canonical op through the tree, checking the ids it expects; answers it as a
    /// change, and adds what a delete removed to `removed`.
    fn apply(
        tree: &mut Tree<'_>,
        canon: &Canon,
        removed: &mut String,
    ) -> Result<Change, sequence::Error> {
        if !canon.path.is_empty() || canon.fixup {
            return Err(sequence::Error::mismatch(
                "an op a text field does not hold",
            ));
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
                    return Err(sequence::Error::mismatch("an insert's left id"));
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
                    return Err(sequence::Error::mismatch("a delete's first id"));
                }
                removed.push_str(&tree.text(*rank, *len)?);
                tree.replace(*rank, rank + len, &[])?;
                Ok(Change::Delete {
                    rank: *rank,
                    len: *len,
                })
            }
            _ => Err(sequence::Error::mismatch(
                "an op a text field does not hold",
            )),
        }
    }

    /// Stage one page of snapshot answer `answer` at `seq` (§3.4, §4.1), its leaf pages in
    /// visible order: the pages it closes are written under the field's next generation, and
    /// only the tree's open pages and the text stay in memory. The last page (`root` given)
    /// finishes the tree, checks `root`, and writes the text copy, switches the field to the new
    /// generation, drops the old one and carries the pending records over; the feed then
    /// continues from `seq`. `held` are the pending records the snapshot holds, as its open
    /// answered. Answers, on the last page, the records it holds, or `Err` with a root that did
    /// not check, the staged generation cleared.
    #[expect(clippy::too_many_arguments, reason = "an answer page's whole place")]
    pub(crate) fn stage(
        &mut self,
        prefix: &Prefix,
        staged: &mut Writes,
        answer: &[u8],
        seq: u64,
        pages: &[Vec<u8>],
        root: Option<[u8; 32]>,
        held: &[u64],
        records: &dyn Fn(u64) -> Result<Vec<Change>, StorageError>,
    ) -> Result<Result<Option<Vec<u64>>, String>, StorageError> {
        let next = self.meta.generation.wrapping_add(1);
        if self
            .stage
            .as_ref()
            .is_none_or(|stage| stage.answer != answer || stage.seq != seq)
        {
            // A new answer clears whatever an earlier one staged (P5).
            prefix.clear(next, staged);
            self.stage = Some(Stage {
                answer: answer.to_vec(),
                seq,
                builder: Builder::default(),
                text: String::new(),
            });
        }
        let stage = self.stage.as_mut().ok_or_else(|| broken("a stage"))?;
        for bytes in pages {
            let decoded = Page::decode(bytes).map_err(|refusal| refused(&refusal))?;
            let Items::Leaves(leaves) = decoded.items else {
                return Err(broken("a snapshot page above level 0"));
            };
            for leaf in &leaves {
                stage.text.push_str(&leaf.text);
            }
            stage.builder.feed(&leaves);
        }
        for built in std::mem::take(&mut stage.builder.pages) {
            staged.put(prefix.page(next, &built.id), built.encode());
        }
        let Some(root) = root else {
            return Ok(Ok(None));
        };
        let Stage {
            builder,
            text: whole,
            ..
        } = self.stage.take().ok_or_else(|| broken("a stage"))?;
        let (top, count, built) = builder.finish();
        if Digest::text(top) != root {
            prefix.clear(next, staged);
            return Ok(Err("the snapshot's root".to_owned()));
        }
        for page in &built {
            staged.put(prefix.page(next, &page.id), page.encode());
        }
        prefix.clear(self.meta.generation, staged);
        self.copy = Copy::write(prefix.copy_of(next), &whole, staged);
        self.meta.generation = next;
        self.meta.top = top;
        self.meta.count = count;
        self.meta.seq = seq;
        self.meta.frontier = Vec::new();
        self.meta.root = count;
        // The events stood on the generation this replaces.
        staged.range(prefix.events.clone(), Prefix::end(&prefix.events));
        self.unanchor(prefix, staged);
        self.starts.clear();
        self.fresh.clear();
        self.meta.next = 0;
        let (overlay, last, held) = self.reauthor(prefix, staged, held, &whole, records)?;
        self.meta.dirty = last.is_some();
        self.rebuilt = true;
        self.view = Branch::rooted(
            Chars::new(overlay),
            last.into_iter().collect(),
            self.meta.root,
        );
        Ok(Ok(Some(held)))
    }

    /// Carry the pending records over a snapshot (§2.7): a record in `placed` is in it and
    /// leaves; every other one is authored again, in order, as fresh events standing on the
    /// snapshot, its changes as written (`records` reads them). That overlay is a prediction: the
    /// deployment's record is unchanged, and the drain's repair replaces any part it got wrong
    /// (§2.8). Answers the overlay's text, its last event, and the counters the snapshot holds.
    fn reauthor(
        &mut self,
        prefix: &Prefix,
        staged: &mut Writes,
        placed: &[u64],
        text: &str,
        records: &dyn Fn(u64) -> Result<Vec<Change>, StorageError>,
    ) -> Result<(String, Option<Lv>, Vec<u64>), StorageError> {
        let mut overlay = Chars::new(text.to_owned());
        let mut parents: Vec<Lv> = Vec::new();
        let mut held = Vec::new();
        let placed: BTreeSet<u64> = placed.iter().copied().collect();
        let counters = self.records.counters();
        let clocks: BTreeMap<u64, u64> = self
            .records
            .all()
            .map(|(counter, held)| (counter, held.clock))
            .collect();
        // Every record's events stood on the generation this replaces.
        self.records.clear(prefix, staged);
        self.own.clear();
        for counter in counters {
            if placed.contains(&counter) {
                held.push(counter);
                continue;
            }
            let changes = records(counter)?;
            let removed = Diff::removed(&overlay.text, &changes);
            for change in &changes {
                match change {
                    Change::Delete { rank, len } => {
                        let at = (*rank as usize).min(overlay.scalars);
                        let len = (*len as usize).min(overlay.scalars - at);
                        overlay.remove(at, len);
                    }
                    Change::Insert { rank, text } => {
                        let at = (*rank as usize).min(overlay.scalars);
                        overlay.insert(at, &text.chars().collect::<Vec<_>>());
                    }
                    _ => {}
                }
            }
            let first = self.meta.next;
            if let Some(last) = self.append(prefix, staged, &parents, &changes, &removed) {
                let clock = clocks.get(&counter).copied().unwrap_or(0);
                self.hold(
                    prefix,
                    staged,
                    counter,
                    (first, last),
                    clock,
                    &changes,
                    true,
                );
                parents = vec![last];
            }
        }
        Ok((overlay.text, parents.first().copied(), held))
    }
}
