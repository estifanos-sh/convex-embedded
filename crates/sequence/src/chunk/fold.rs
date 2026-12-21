use std::sync::Arc;

use super::{Chosen, ChosenSet};
use value::{Object, Value};

use crate::error::Error;

use super::codec::Chunk;
use super::directory::Seats;
use super::items::{Ids, Index, Item, ItemId, Items, Shelf};
use super::key::{El, Inc, Key, Run};
use super::keyed::{Directory, Slots};
use super::list::{self, Identity};
use super::map::{Map, Maps, Moved};
use super::marks::{self, Frame, Marks, Shown, Stretch};
use super::mint::{Minted, mint};
use super::op::Op;
use super::pages::Pages;
use super::rank::Rank;
use super::router::Router;
use super::text::{Chars, Seg, Span, Text, count};
use super::tree;
use super::values::{Counts, Valued, Values};
use crate::schema::Kind;

mod keyed;
mod nodes;

mod load;
mod put;
mod step;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Content {
    Text,
    Marks,
    List,
    Tree,
    Keyed,
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unbuilt(content: Content) -> Error {
    Error::mismatch(format!("the chunk fold does not fold {content:?} yet"))
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unmarked() -> Error {
    Error::mismatch("a mark on a container that holds no marks")
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unkinded(content: Content) -> Error {
    Error::mismatch(format!("an op a {content:?} container does not hold"))
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unindexed() -> Error {
    Error::mismatch("a container with no id index")
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unkeyed() -> Error {
    Error::mismatch("an item's key that is not one key of the standing incarnations")
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unaddressed() -> Error {
    Error::mismatch("a container its views do not hold")
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn uncontained() -> Error {
    Error::mismatch("a plain value is no container")
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unstrung() -> Error {
    Error::invalid("a text's value is a string")
}

impl Content {
    pub fn of(kind: &Kind) -> Result<Self, Error> {
        match kind {
            Kind::Text => Ok(Self::Text),
            Kind::Rich => Ok(Self::Marks),
            Kind::List(_) => Ok(Self::List),
            Kind::Tree(_) => Ok(Self::Tree),
            Kind::Map(_) | Kind::Set | Kind::Count | Kind::Cell => Ok(Self::Keyed),
            Kind::Value => Err(uncontained()),
        }
    }
}

/// docs/spec/fields/kinds.yaml, Composed
#[must_use]
pub fn addresses(kind: &Kind) -> Vec<Vec<String>> {
    let mut out = vec![Vec::new()];
    nested(kind, &mut Vec::new(), &mut out);
    out
}

/// docs/spec/fields/kinds.yaml, Composed
#[must_use]
pub fn contained(declared: &Kind) -> Vec<Vec<String>> {
    let mut out = Vec::new();
    nested(declared, &mut Vec::new(), &mut out);
    out
}

/// docs/spec/fields/kinds.yaml, Composed
#[must_use]
pub fn segment(id: ItemId) -> String {
    format!("${}", id.text())
}

/// docs/spec/fields/kinds.yaml, Composed
pub fn named(address: &[String], names: &[u32]) -> Result<Option<Vec<String>>, Error> {
    let mut out: Option<Vec<String>> = None;
    for (at, key) in address.iter().enumerate() {
        let Some(id) = key.strip_prefix('$').and_then(ItemId::decode) else {
            continue;
        };
        if !matches!(id.author.who(), super::key::Who::Named(_)) {
            continue;
        }
        let spelled = segment(id.resolved(names)?);
        if let Some(slot) = out.get_or_insert_with(|| address.to_vec()).get_mut(at) {
            *slot = spelled;
        }
    }
    Ok(out)
}

#[cfg(feature = "counters")]
thread_local! {
    #[cfg_attr(
        target_os = "android",
        expect(
            clippy::missing_const_for_thread_local,
            reason = "docs/engineering/shape.yaml, Types"
        )
    )]
    static MATCHED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// docs/spec/fields/kinds.yaml, Composed
#[cfg(feature = "counters")]
#[must_use]
pub fn matched() -> u64 {
    MATCHED.with(std::cell::Cell::get)
}

fn match_step() {
    #[cfg(feature = "counters")]
    MATCHED.with(|matched| matched.set(matched.get() + 1));
}

/// docs/spec/fields/kinds.yaml, Composed
pub const FIRST: Inc = 1;

/// docs/spec/fields/kinds.yaml, Composed
pub struct Empty {
    router: Router,
    chunk: Chunk,
}

impl Empty {
    #[must_use]
    pub fn new() -> Self {
        Self {
            router: Router::new(vec![super::router::Entry {
                inc: FIRST,
                version: 0,
                chars: 0,
            }]),
            chunk: Chunk::new(FIRST, Text::default()),
        }
    }
}

impl Default for Empty {
    fn default() -> Self {
        Self::new()
    }
}

fn nested(kind: &Kind, path: &mut Vec<String>, out: &mut Vec<Vec<String>>) {
    let Kind::Map(fields) = kind else {
        return;
    };
    for (key, inner) in fields {
        path.push(key.clone());
        match inner {
            Kind::Map(_) => nested(inner, path, out),
            Kind::Text | Kind::Rich | Kind::List(_) | Kind::Tree(_) => out.push(path.clone()),
            Kind::Set | Kind::Count | Kind::Cell | Kind::Value => {}
        }
        path.pop();
    }
}

#[derive(Clone, Copy)]
pub struct View<'a> {
    pub router: &'a Router,
    pub maps: &'a Maps,
    pub chunks: &'a [&'a Chunk],
    pub ids: &'a [&'a Ids],
    pub slots: &'a [&'a Slots],
    pub values: &'a [&'a Values],
}

/// docs/spec/fields/kinds.yaml, Composed
pub trait Views {
    fn view(&self, address: &[String]) -> Result<View<'_>, Error>;
}

impl Views for View<'_> {
    fn view(&self, address: &[String]) -> Result<View<'_>, Error> {
        if address.is_empty() {
            Ok(*self)
        } else {
            Err(unaddressed())
        }
    }
}

pub struct Seen<'a> {
    pub router: &'a Router,
    pub maps: &'a Maps,
    pub chunks: Vec<&'a Chunk>,
    pub ids: Vec<&'a Ids>,
    pub slots: Vec<&'a Slots>,
    pub values: Vec<&'a Values>,
}

impl Seen<'_> {
    #[must_use]
    pub fn view(&self) -> View<'_> {
        View {
            router: self.router,
            maps: self.maps,
            chunks: &self.chunks,
            ids: &self.ids,
            slots: &self.slots,
            values: &self.values,
        }
    }
}

impl Views for Seen<'_> {
    fn view(&self, address: &[String]) -> Result<View<'_>, Error> {
        if address.is_empty() {
            Ok(Seen::view(self))
        } else {
            Err(unaddressed())
        }
    }
}

impl Views for Vec<(Vec<String>, View<'_>)> {
    fn view(&self, address: &[String]) -> Result<View<'_>, Error> {
        self.iter()
            .find(|(at, _)| at.as_slice() == address)
            .map(|(_, view)| *view)
            .ok_or_else(unaddressed)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Edited {
    pub address: Vec<String>,
    pub ops: Vec<Op>,
}

pub enum Unchanged {
    Chunk(Chunk),
    Ids(Ids),
    Slots(Slots),
    Values(Values),
}

pub trait Chunks {
    fn read(&mut self, inc: Inc) -> Result<Chunk, Error>;

    fn unchanged(&mut self, doc: Unchanged) {
        drop(doc);
    }

    fn ids(&mut self, number: Inc) -> Result<Ids, Error> {
        let _ = number;
        Err(unindexed())
    }

    fn slots(&mut self, number: Inc) -> Result<Slots, Error> {
        let _ = number;
        Err(unindexed())
    }

    fn values(&mut self, number: Inc) -> Result<Values, Error> {
        let _ = number;
        Err(unindexed())
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Doc {
    Chunk(Inc),
    Ids(Inc),
    Map(Inc),
    Slots(Inc),
    Entry(ItemId),
    Item(ItemId),
    Scan,
}

#[derive(Debug, Default)]
pub(crate) struct Touched {
    #[cfg(feature = "counters")]
    docs: ChosenSet<Doc>,
}

impl Touched {
    pub(crate) fn insert(&mut self, doc: Doc) {
        #[cfg(feature = "counters")]
        self.docs.insert(doc);
        #[cfg(not(feature = "counters"))]
        let _ = (self, doc);
    }

    #[cfg(feature = "counters")]
    pub(crate) fn len(&self) -> usize {
        self.docs.len()
    }

    #[cfg(feature = "counters")]
    pub(crate) fn drain(&mut self) -> impl Iterator<Item = Doc> + '_ {
        self.docs.drain()
    }
}

#[derive(Debug, Default)]
pub struct Names {
    named: Vec<(Arc<[u8]>, Touch)>,
}

impl Names {
    pub fn clear(&mut self) {
        self.named.clear();
    }

    #[must_use]
    pub fn end(&self) -> usize {
        self.named.len()
    }

    pub fn of(&self, range: std::ops::Range<usize>) -> impl Iterator<Item = (&Arc<[u8]>, Touch)> {
        self.named
            .get(range)
            .unwrap_or_default()
            .iter()
            .map(|(name, touch)| (name, *touch))
    }

    fn push(&mut self, name: &Arc<[u8]>, touch: Touch) {
        self.named.push((Arc::clone(name), touch));
    }

    fn dedup(&mut self, from: usize) {
        let Some(tail) = self.named.get_mut(from..) else {
            return;
        };
        tail.sort_unstable_by(|(a, left), (b, right)| a.cmp(b).then(left.cmp(right)));
        let mut kept = from;
        for at in from..self.named.len() {
            let same = kept > from
                && matches!(
                    (self.named.get(kept - 1), self.named.get(at)),
                    (Some((a, left)), Some((b, right))) if left == right && a == b
                );
            if !same {
                self.named.swap(kept, at);
                kept += 1;
            }
        }
        self.named.truncate(kept);
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Touch {
    Put,
    Sum,
    Read,
}

/// docs/spec/fields/log.yaml, Paged
#[derive(Clone, Copy, Debug)]
pub struct Bound {
    pub bytes: usize,
    pub chars: usize,
    pub runs: usize,
}

impl Bound {
    /// docs/spec/fields/log.yaml, Paged
    pub const RUNS: usize = 256;
}

/// docs/spec/fields/merge.yaml, Split
pub enum Split<'a> {
    Never,
    Past { bound: &'a Bound, next: &'a mut Inc },
}

impl Split<'_> {
    pub(super) fn past(
        &mut self,
        encoded: impl FnOnce() -> Result<usize, Error>,
    ) -> Result<Option<&mut Inc>, Error> {
        match self {
            Self::Never => Ok(None),
            Self::Past { bound, next } => Ok((encoded()? > bound.bytes).then_some(&mut **next)),
        }
    }
}

#[derive(Debug)]
pub struct Folded {
    pub router: Router,
    pub chunks: Vec<Chunk>,
    pub maps: Vec<Map>,
    pub reads: usize,
    pub translated: usize,
    pub by_levels: usize,
    pub seated: usize,
    pub walked: usize,
    pub index: Index,
    pub ids: Vec<Ids>,
    pub splits: usize,
    pub documents: usize,
    pub parts: [usize; 3],
    pub cycles: usize,
    pub climbed: usize,
    pub directory: Directory,
    pub slots: Vec<Slots>,
    /// docs/spec/fields/log.yaml, Valued
    pub valued: Valued,
    pub values: Vec<Values>,
    pub counts: Counts,
    /// docs/spec/sync/peers.yaml, Ahead
    pub kept: usize,
    pub met: usize,
    scratch: Scratch,
}

impl Folded {
    #[must_use]
    pub fn into_scratch(self) -> Scratch {
        let mut scratch = self.scratch;
        scratch.chunks = self.chunks;
        scratch.chunks.clear();
        scratch.maps = self.maps;
        scratch.maps.clear();
        scratch.made = self.ids;
        scratch.made.clear();
        scratch.filled = self.slots;
        scratch.filled.clear();
        scratch
    }
}

#[derive(Debug, Default)]
pub struct Scratch {
    held: Chosen<Inc, Chunk>,
    touched: Vec<Inc>,
    translated: ChosenSet<Inc>,
    ids: Chosen<Inc, Ids>,
    shelved: Vec<Inc>,
    changed: ChosenSet<Inc>,
    owned: ChosenSet<ItemId>,
    path: Vec<ItemId>,
    slots: Chosen<Inc, Slots>,
    filed: Vec<Inc>,
    restocked: ChosenSet<Inc>,
    seen: Chosen<Inc, Chunk>,
    seen_ids: Chosen<Inc, Ids>,
    seen_slots: Chosen<Inc, Slots>,
    trace: ChosenSet<Doc>,
    docs: Touched,
    read: ChosenSet<Inc>,
    batch: Vec<Item>,
    seated: Vec<ItemId>,
    pieces: Vec<Span>,
    chunks: Vec<Chunk>,
    maps: Vec<Map>,
    made: Vec<Ids>,
    filled: Vec<Slots>,
}

static CELL: Kind = Kind::Cell;

pub struct Fold<'a> {
    content: Content,
    router: Router,
    maps: &'a Maps,
    reader: &'a mut dyn Chunks,
    held: Chosen<Inc, Chunk>,
    touched: Vec<Inc>,
    translated: ChosenSet<Inc>,
    reads: usize,
    walked: usize,
    index: Index,
    ids: Chosen<Inc, Ids>,
    shelved: Vec<Inc>,
    changed: ChosenSet<Inc>,
    documents: usize,
    parts: [usize; 3],
    cycles: usize,
    climbed: usize,
    owned: ChosenSet<ItemId>,
    path: Vec<ItemId>,
    kind: &'a Kind,
    directory: Directory,
    slots: Chosen<Inc, Slots>,
    filed: Vec<Inc>,
    restocked: ChosenSet<Inc>,
    seen: Chosen<Inc, Chunk>,
    seen_ids: Chosen<Inc, Ids>,
    seen_slots: Chosen<Inc, Slots>,
    valued: Valued,
    held_values: Chosen<Inc, Values>,
    seen_values: Chosen<Inc, Values>,
    counts: Counts,
    trace: ChosenSet<Doc>,
    tracing: bool,
    named: Names,
    marked: usize,
    kept: usize,
    met: usize,
    /// docs/spec/fields/conflicts.yaml, Framed
    rank: Option<Rank>,
    /// docs/spec/fields/held.yaml, Reranked
    blocked: usize,
    op: u32,
    docs: Touched,
    read: ChosenSet<Inc>,
    batch: Vec<Item>,
    seated: Vec<ItemId>,
    pieces: Vec<Span>,
    out: (Vec<Chunk>, Vec<Map>, Vec<Ids>, Vec<Slots>),
}

impl<'a> Fold<'a> {
    pub fn new(
        content: Content,
        router: Router,
        maps: &'a Maps,
        reader: &'a mut dyn Chunks,
    ) -> Self {
        Self {
            content,
            router,
            maps,
            reader,
            held: Chosen::default(),
            touched: Vec::new(),
            translated: ChosenSet::default(),
            reads: 0,
            walked: 0,
            index: Index::default(),
            ids: Chosen::default(),
            shelved: Vec::new(),
            changed: ChosenSet::default(),
            documents: 0,
            parts: [0; 3],
            cycles: 0,
            climbed: 0,
            owned: ChosenSet::default(),
            path: Vec::new(),
            kind: &CELL,
            directory: Directory::default(),
            slots: Chosen::default(),
            filed: Vec::new(),
            restocked: ChosenSet::default(),
            seen: Chosen::default(),
            seen_ids: Chosen::default(),
            seen_slots: Chosen::default(),
            valued: Valued::default(),
            held_values: Chosen::default(),
            seen_values: Chosen::default(),
            counts: Counts::default(),
            trace: ChosenSet::default(),
            tracing: false,
            named: Names::default(),
            marked: 0,
            kept: 0,
            met: 0,
            rank: None,
            blocked: 0,
            op: 0,
            docs: Touched::default(),
            read: ChosenSet::default(),
            batch: Vec::new(),
            seated: Vec::new(),
            pieces: Vec::new(),
            out: (Vec::new(), Vec::new(), Vec::new(), Vec::new()),
        }
    }

    #[must_use]
    pub fn reusing(mut self, scratch: Scratch) -> Self {
        let Scratch {
            held,
            touched,
            translated,
            ids,
            shelved,
            changed,
            owned,
            path,
            slots,
            filed,
            restocked,
            seen,
            seen_ids,
            seen_slots,
            trace,
            docs,
            read,
            batch,
            seated,
            pieces,
            chunks,
            maps,
            made,
            filled,
        } = scratch;
        self.held = held;
        self.touched = touched;
        self.translated = translated;
        self.ids = ids;
        self.shelved = shelved;
        self.changed = changed;
        self.owned = owned;
        self.path = path;
        self.slots = slots;
        self.filed = filed;
        self.restocked = restocked;
        self.seen = seen;
        self.seen_ids = seen_ids;
        self.seen_slots = seen_slots;
        self.trace = trace;
        self.docs = docs;
        self.read = read;
        self.batch = batch;
        self.seated = seated;
        self.pieces = pieces;
        self.out = (chunks, maps, made, filled);
        self
    }

    /// docs/spec/fields/conflicts.yaml, Framed
    pub const fn ranked(&mut self, rank: Option<Rank>) {
        self.rank = rank;
    }

    #[must_use]
    pub fn keyed(mut self, directory: Directory, kind: &'a Kind) -> Self {
        self.directory = directory;
        self.kind = kind;
        self
    }

    #[must_use]
    pub fn indexed(mut self, index: Index) -> Self {
        self.index = index;
        self
    }

    /// docs/spec/fields/merge.yaml, Holds
    #[must_use]
    pub const fn holding(mut self, kind: &'a Kind) -> Self {
        self.kind = kind;
        self
    }

    #[must_use]
    pub fn valued(mut self, valued: Valued) -> Self {
        self.valued = valued;
        self
    }

    #[must_use]
    pub fn reached(&self) -> Vec<Inc> {
        self.valued.reached(&self.counts)
    }

    #[must_use]
    pub fn tracing(mut self, names: Names) -> Self {
        self.tracing = true;
        self.marked = names.end();
        self.named = names;
        self
    }

    pub fn traced(&mut self) -> (impl Iterator<Item = Doc> + '_, std::ops::Range<usize>) {
        let from = self.marked;
        self.named.dedup(from);
        self.marked = self.named.end();
        (self.trace.drain(), from..self.marked)
    }

    /// docs/spec/fields/held.yaml, Reranked
    pub const fn take_blocked(&mut self) -> usize {
        std::mem::replace(&mut self.blocked, 0)
    }

    pub fn take_names(&mut self) -> Names {
        self.marked = 0;
        std::mem::take(&mut self.named)
    }

    fn trace(&mut self, doc: Doc) {
        if self.tracing {
            self.trace.insert(doc);
        }
    }

    fn trace_name(&mut self, name: &Arc<[u8]>, touch: Touch) {
        if self.tracing {
            self.named.push(name, touch);
        }
    }

    #[must_use]
    pub const fn router(&self) -> &Router {
        &self.router
    }
}

impl Fold<'_> {
    fn rekeyed(&mut self, made: &[Map]) -> Result<(), Error> {
        if made.is_empty() {
            return Ok(());
        }
        let mut maps = Maps::default();
        for map in made {
            maps.insert(map.clone());
        }
        let replaced: ChosenSet<Inc> = made.iter().map(|map| map.inc).collect();
        for number in &self.shelved {
            let Some(ids) = self.ids.get_mut(number) else {
                continue;
            };
            for at in 0..ids.entries.len() {
                let Some(entry) = ids.entries.get(at) else {
                    continue;
                };
                if !replaced.contains(&inc_of(&entry.run)?) {
                    continue;
                }
                let span = Span {
                    run: Run::clone(&entry.run),
                    off: entry.off,
                    len: 1,
                };
                let mut pieces = maps.current(&span, u32::MAX, &mut ChosenSet::default())?;
                let (Some(key), true) = (pieces.pop(), pieces.is_empty()) else {
                    return Err(unkeyed());
                };
                ids.entries.update(at, |entry| {
                    entry.run = key.run;
                    entry.off = key.off;
                });
                self.changed.insert(*number);
            }
        }
        Ok(())
    }
}

pub(super) fn shelve(
    index: &mut Index,
    held: &mut Chosen<Inc, Ids>,
    queue: &mut Vec<Inc>,
    out: &mut Vec<Ids>,
    split: &mut Split<'_>,
    version: u32,
) -> Result<usize, Error> {
    let mut splits = 0;
    let mut seats = Seats::default();
    while let Some(number) = queue.pop() {
        let Some(mut ids) = held.remove(&number) else {
            continue;
        };
        if ids.entries.len() + ids.kept.len() >= 2
            && let Some(next) = split.past(|| ids.measured())?
        {
            let mut all: Vec<ItemId> = ids
                .entries
                .iter()
                .map(|placed| placed.id)
                .chain(ids.kept.iter().map(|kept| kept.id))
                .collect();
            all.sort_by(ItemId::order);
            let first = all.get(all.len() / 2).copied().ok_or_else(unread)?;
            let cut = ids
                .entries
                .partition_point(|placed| placed.id.order(&first) == std::cmp::Ordering::Less);
            let half = ids.entries.split_off(cut);
            let cut = ids
                .kept
                .partition_point(|kept| kept.id.order(&first) == std::cmp::Ordering::Less);
            let late = ids.kept.split_off(cut);
            let cut = ids
                .sets
                .partition_point(|set| set.id.order(&first) == std::cmp::Ordering::Less);
            let assigned = ids.sets.split_off(cut);
            *next += 1;
            seats.split(
                number,
                Shelf {
                    number: *next,
                    first,
                    version,
                    entries: 0,
                },
            );
            splits += 1;
            queue.push(number);
            queue.push(*next);
            let mut made = Ids::new(*next, Vec::new());
            made.entries = half;
            made.kept = late;
            made.sets = assigned;
            held.insert(*next, made);
            held.insert(number, ids);
            continue;
        }
        let entries = u32::try_from(ids.entries.len()).unwrap_or(u32::MAX);
        seats.shelf(index, number, |shelf| {
            shelf.version = version;
            shelf.entries = entries;
        })?;
        out.push(ids);
    }
    index.seat(seats)?;
    Ok(splits)
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unread() -> Error {
    Error::mismatch("a chunk the fold read")
}

fn inc_of(run: &[El]) -> Result<Inc, Error> {
    run.first()
        .and_then(El::incarnation)
        .ok_or_else(|| Error::mismatch("a key with no incarnation"))
}

/// docs/spec/sync/peers.yaml, Ahead
fn rekey(
    chunk: &Chunk,
    parts: usize,
    next: &mut Inc,
    version: u32,
    router: &Router,
) -> Result<(Vec<Chunk>, Map), Error> {
    let total = chunk.text.chars();
    let cut = if parts == 2 { total / 2 } else { total };
    let mut incs = Vec::with_capacity(parts);
    for _ in 0..parts {
        *next += 1;
        incs.push(*next);
    }
    let mut texts = vec![String::new(); parts];
    let mut lens = vec![0usize; parts];
    let mut entries = Vec::new();
    let mut done = 0usize;
    for seg in &chunk.text.segs {
        let mut from = 0;
        while from < seg.len {
            let part = usize::from(done >= cut);
            let n = if part == 0 {
                (seg.len - from).min(cut - done)
            } else {
                seg.len - from
            };
            let inc = *incs
                .get(part)
                .ok_or_else(|| Error::mismatch("a re-key's part"))?;
            entries.push(Moved {
                run: Run::clone(&seg.run),
                off: seg.off + count(from),
                len: n,
                inc,
                to: count(if part == 0 { done } else { done - cut }),
            });
            let piece = seg.part(from, from + n);
            if let Some(text) = texts.get_mut(part) {
                text.push_str(&piece.text);
            }
            if let Some(len) = lens.get_mut(part) {
                *len += n;
            }
            from += n;
            done += n;
        }
    }
    let mut made = Vec::with_capacity(parts);
    for (index, ((inc, text), len)) in incs.iter().zip(texts).zip(lens).enumerate() {
        let run: Run = std::rc::Rc::from([El::inc(*inc)].as_slice());
        let segs = if len == 0 {
            Vec::new()
        } else {
            vec![Seg {
                run,
                off: 0,
                len,
                text: text.into(),
            }]
        };
        let lo = if index == 0 { 0 } else { cut };
        let hi = if index == 0 { cut } else { total };
        let items = match chunk.items.as_ref() {
            Some(items) => Some(Items {
                list: {
                    if hi > items.list.len() || lo > hi {
                        return Err(Error::mismatch(
                            "a re-keyed chunk's items as many as its keys",
                        ));
                    }
                    items.list.slice(lo..hi).into()
                },
            }),
            None => None,
        };
        made.push(Chunk {
            inc: *inc,
            text: Text::new(segs),
            marks: slice(&chunk.marks, lo, hi),
            items,
            ahead: Text::default(),
        });
    }
    let map = Map {
        inc: chunk.inc,
        at: version,
        entries,
    };
    file(&chunk.ahead, &map, &mut made, router)?;
    Ok((made, map))
}

pub fn cut(chunk: &Chunk, maps: &Maps, router: &Router) -> Result<Vec<Chunk>, Error> {
    let incs = maps.targets(chunk.inc);
    let mut made: Vec<Chunk> = incs
        .iter()
        .map(|inc| Chunk {
            inc: *inc,
            text: Text::default(),
            marks: Marks::default(),
            items: chunk.items.as_ref().map(|_| Items::default()),
            ahead: Text::default(),
        })
        .collect();
    let mut ranges: Vec<Option<(usize, usize)>> = vec![None; incs.len()];
    let (mut at, mut part) = (0, 0);
    let mut through = ChosenSet::default();
    let mut pieces = Vec::new();
    for seg in &chunk.text.segs {
        let span = Span {
            run: Run::clone(&seg.run),
            off: seg.off,
            len: seg.len,
        };
        let mut byte = 0;
        through.clear();
        pieces.clear();
        maps.current_into(&span, u32::MAX, &mut through, &mut pieces)?;
        for piece in &pieces {
            let inc = inc_of(&piece.run)?;
            part += incs
                .get(part..)
                .and_then(|later| later.iter().position(|each| *each == inc))
                .ok_or_else(uncut)?;
            let rest = seg.text.get(byte..).unwrap_or_default();
            let end = byte + super::text::byte(rest, piece.len);
            let text = seg.text.get(byte..end).unwrap_or_default();
            let to = made.get_mut(part).ok_or_else(uncut)?;
            let joined = to.text.segs.update_last(|last| {
                let joins = last.run == piece.run && last.end() == piece.off;
                if joins {
                    last.text.push_str(text);
                    last.len += piece.len;
                }
                joins
            });
            if joined != Some(true) {
                to.text.segs.push(Seg {
                    run: Run::clone(&piece.run),
                    off: piece.off,
                    len: piece.len,
                    text: seg.text.slice(byte, end),
                });
            }
            byte = end;
            let range = ranges.get_mut(part).ok_or_else(uncut)?;
            range.get_or_insert((at, at)).1 = at + piece.len;
            at += piece.len;
        }
    }
    let mut lo = 0;
    for (to, range) in made.iter_mut().zip(ranges) {
        let (from, until) = range.unwrap_or((lo, lo));
        to.marks = slice(&chunk.marks, from, until);
        if let (Some(items), Some(cut)) = (chunk.items.as_ref(), to.items.as_mut()) {
            if until > items.list.len() || from > until {
                return Err(Error::mismatch("a chunk's items as many as its keys"));
            }
            cut.list = items.list.slice(from..until).into();
        }
        lo = until;
    }
    for seg in &chunk.ahead.segs {
        let span = Span {
            run: Run::clone(&seg.run),
            off: seg.off,
            len: seg.len,
        };
        for piece in maps.current(&span, u32::MAX, &mut ChosenSet::default())? {
            let inc = inc_of(&piece.run)?;
            let to = made
                .iter_mut()
                .find(|made| made.inc == inc)
                .ok_or_else(uncut)?;
            to.keep(
                router,
                Seg {
                    run: piece.run,
                    off: piece.off,
                    len: piece.len,
                    text: Chars::default(),
                },
            )?;
        }
    }
    Ok(made)
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn uncut() -> Error {
    Error::mismatch("a retired chunk's keys out of its parts' order")
}

fn file(ahead: &Text, map: &Map, made: &mut [Chunk], router: &Router) -> Result<(), Error> {
    for seg in &ahead.segs {
        let span = Span {
            run: Run::clone(&seg.run),
            off: seg.off,
            len: seg.len,
        };
        for piece in map.moved(&span)? {
            let inc = inc_of(&piece.run)?;
            let to = made
                .iter_mut()
                .find(|made| made.inc == inc)
                .ok_or_else(|| Error::mismatch("a re-key's part"))?;
            to.keep(
                router,
                Seg {
                    run: piece.run,
                    off: piece.off,
                    len: piece.len,
                    text: Chars::default(),
                },
            )?;
        }
    }
    Ok(())
}

fn slice(marks: &Marks, lo: usize, hi: usize) -> Marks {
    let (lo, hi) = (
        u32::try_from(lo).unwrap_or(u32::MAX),
        u32::try_from(hi).unwrap_or(u32::MAX),
    );
    let mut out = Vec::new();
    for stretch in &marks.stretches {
        let start = stretch.start.max(lo);
        let end = stretch.start.saturating_add(stretch.len).min(hi);
        if start < end {
            out.push(Stretch {
                start: start - lo,
                len: end - start,
                key: stretch.key.clone(),
                id: stretch.id,
            });
        }
    }
    Marks::new(out)
}

/// docs/spec/fields/kinds.yaml, Unwritten
pub fn render(kind: &Kind, views: &dyn Views) -> Result<Value, Error> {
    let mut root = value_of(kind, &[], views)?;
    for address in addresses(kind).iter().skip(1) {
        let inner = kind_at(kind, address)?;
        let value = value_of(inner, address, views)?;
        let shown = inner.empty().as_ref() != Some(&value);
        lodge(&mut root, address, value, shown)?;
    }
    Ok(root)
}

fn kind_at<'a>(kind: &'a Kind, address: &[String]) -> Result<&'a Kind, Error> {
    address
        .iter()
        .try_fold(kind, |at, key| at.field(key))
        .ok_or_else(|| Error::mismatch("an address its kind lacks"))
}

fn lodge(at: &mut Value, path: &[String], value: Value, shown: bool) -> Result<(), Error> {
    let Value::Object(fields) = at else {
        return Err(Error::mismatch(
            "a nested container under a value not a map",
        ));
    };
    let Some((key, rest)) = path.split_first() else {
        return Ok(());
    };
    if rest.is_empty() {
        if fields.contains_key(key) || shown {
            fields.insert(key.as_str(), value);
        }
        return Ok(());
    }
    if !fields.contains_key(key) {
        if !shown {
            return Ok(());
        }
        fields.insert(key.as_str(), Value::Object(Object::new()));
    }
    let child = fields
        .get_mut(key)
        .ok_or_else(|| Error::mismatch("a key it placed"))?;
    lodge(child, rest, value, shown)
}

fn reached<'a>(written: &'a Value, path: &[String]) -> Option<&'a Value> {
    path.iter().try_fold(written, |at, key| at.get(key))
}

/// docs/spec/fields/kinds.yaml, Opaque
fn value_of(kind: &Kind, address: &[String], views: &dyn Views) -> Result<Value, Error> {
    let view = &views.view(address)?;
    match kind {
        Kind::Text => Ok(Value::String(joined(view).render())),
        Kind::Rich => {
            let mut out = Object::new();
            let marks = marks::shown(view.chunks, view.values)?
                .iter()
                .map(Shown::value)
                .collect();
            out.insert("marks", Value::Array(marks));
            out.insert("text", Value::String(joined(view).render()));
            Ok(Value::Object(out))
        }
        Kind::List(declared) => {
            let identity = identity(declared)?;
            let inner = Inner::new(declared, address);
            list::render(view.chunks)
                .into_iter()
                .map(|item| match identity {
                    Identity::Value => Ok(item.value.clone()),
                    Identity::Id => inner.shown(item, None, views),
                })
                .collect::<Result<Vec<_>, Error>>()
                .map(Value::Array)
        }
        Kind::Tree(declared) => {
            identity(declared)?;
            let inner = Inner::new(declared, address);
            tree::render(view.chunks, view.ids)?
                .iter()
                .map(|node| inner.shown(node.item, node.parent, views))
                .collect::<Result<Vec<_>, Error>>()
                .map(Value::Array)
        }
        Kind::Map(_) | Kind::Set | Kind::Count | Kind::Cell => {
            super::keyed::render(kind, view.slots)
        }
        Kind::Value => Err(uncontained()),
    }
}

fn joined(view: &View<'_>) -> Text {
    Text {
        segs: Pages::joined(view.chunks.iter().map(|chunk| &chunk.text.segs)),
    }
}

/// docs/spec/fields/kinds.yaml, Values; docs/spec/fields/merge.yaml, Holds
fn identity(item: &Kind) -> Result<Identity, Error> {
    match item {
        Kind::Value => Ok(Identity::Value),
        Kind::Map(fields)
            if fields
                .iter()
                .all(|(_, inner)| inner.entries() || matches!(inner, Kind::Text | Kind::Rich)) =>
        {
            Ok(Identity::Id)
        }
        _ => Err(Error::mismatch(
            "a list or tree nested in a list item or tree node: the chunk core keys none",
        )),
    }
}

/// docs/spec/fields/kinds.yaml, Composed
struct Inner<'a> {
    declared: &'a Kind,
    address: &'a [String],
    contained: Vec<Vec<String>>,
}

impl<'a> Inner<'a> {
    fn new(declared: &'a Kind, address: &'a [String]) -> Self {
        Self {
            declared,
            address,
            contained: contained(declared),
        }
    }

    fn at(&self, id: ItemId, path: &[String]) -> Vec<String> {
        let mut out = Vec::with_capacity(self.address.len() + 1 + path.len());
        out.extend_from_slice(self.address);
        out.push(segment(id));
        out.extend_from_slice(path);
        out
    }

    /// docs/spec/fields/kinds.yaml, Composed; docs/spec/storage/component/rendered.md, Json
    fn shown(
        &self,
        item: &Item,
        parent: Option<ItemId>,
        views: &dyn Views,
    ) -> Result<Value, Error> {
        let Value::Object(fields) = &item.value else {
            return Err(Error::mismatch(
                "an object list's item that is not an object",
            ));
        };
        let mut out = Value::Object(fields.clone());
        if let Some(keyed) = &item.keyed
            && let Value::Object(nested) = super::keyed::render(self.declared, &[&**keyed])?
            && let Value::Object(fields) = &mut out
        {
            for (key, value) in nested.iter() {
                fields.insert(key, value.clone());
            }
        }
        for path in &self.contained {
            let inner = kind_at(self.declared, path)?;
            let value = value_of(inner, &self.at(item.id, path), views)?;
            lodge(&mut out, path, value, true)?;
        }
        let Value::Object(fields) = &mut out else {
            return Err(Error::mismatch("an object item rendered as no object"));
        };
        fields.insert("_id", Value::String(item.id.text()));
        if let Some(parent) = parent {
            fields.insert("parent", Value::String(parent.text()));
        }
        Ok(out)
    }

    /// docs/spec/fields/kinds.yaml, Composed
    fn diff<'w>(
        &self,
        written: &'w [Value],
        news: &[(ItemId, &'w Value)],
        views: &dyn Views,
        (author, counter): ((super::key::Author, super::key::Tie), &mut i64),
        out: &mut Vec<Edited>,
    ) -> Result<(), Error> {
        if self.contained.is_empty() {
            return Ok(());
        }
        let empty = Empty::new();
        let maps = Maps::default();
        let chunks = [&empty.chunk];
        let mut placed: Chosen<*const Value, ItemId> = Chosen::default();
        placed.reserve(news.len());
        for (id, value) in news {
            placed.entry(std::ptr::from_ref(*value)).or_insert(*id);
        }
        for each in written {
            match_step();
            let fresh = placed.get(&std::ptr::from_ref(each)).copied();
            let id = match fresh {
                Some(id) => id,
                None => listed(each, &|_| true)?
                    .ok_or_else(|| Error::mismatch("a held item written without its _id"))?,
            };
            for path in &self.contained {
                let inner = kind_at(self.declared, path)?;
                let blank;
                let now = if let Some(now) = reached(each, path) {
                    now
                } else {
                    blank = inner.empty().unwrap_or(Value::Null);
                    &blank
                };
                let address = self.at(id, path);
                let view = if fresh.is_some() {
                    View {
                        router: &empty.router,
                        maps: &maps,
                        chunks: &chunks,
                        ids: &[],
                        slots: &[],
                        values: &[],
                    }
                } else {
                    views.view(&address)?
                };
                let ops = ops_of(inner, &view, now, (author, counter, false), &mut Vec::new())?;
                if !ops.is_empty() {
                    out.push(Edited { address, ops });
                }
            }
        }
        Ok(())
    }
}

/// docs/spec/fields/merge.yaml, Born
pub const DICTIONARY: u32 = 1 << 31;

/// docs/spec/fields/merge.yaml, Born
#[must_use]
pub fn reserve(kind: &Kind, value: &Value) -> u32 {
    let mut index = 0;
    for address in addresses(kind) {
        let Ok(Kind::List(_) | Kind::Tree(_)) = kind_at(kind, &address) else {
            continue;
        };
        let items = if address.is_empty() {
            Some(value)
        } else {
            reached(value, &address)
        };
        let Some(Value::Array(items)) = items else {
            continue;
        };
        for item in items {
            if let Some(Value::String(named)) = item.get("_id")
                && let Some(id) = ItemId::decode(named)
                && let super::key::Who::Index(who) = id.author.who()
                && who + 1 < DICTIONARY
            {
                index = index.max(who + 1);
            }
        }
    }
    index
}

/// docs/spec/fields/merge.yaml, Born
pub fn diff(
    kind: &Kind,
    views: &dyn Views,
    written: &Value,
    author: (super::key::Author, super::key::Tie),
    counter: &mut i64,
    born: bool,
) -> Result<Vec<Edited>, Error> {
    let mut out = Vec::new();
    for address in addresses(kind) {
        let inner = kind_at(kind, &address)?;
        let empty;
        let now = if address.is_empty() {
            written
        } else if let Some(now) = reached(written, &address) {
            now
        } else {
            empty = inner.empty().unwrap_or(Value::Null);
            &empty
        };
        let view = views.view(&address)?;
        let mut news = Vec::new();
        let ops = ops_of(inner, &view, now, (author, counter, born), &mut news)?;
        if !ops.is_empty() {
            out.push(Edited {
                address: address.clone(),
                ops,
            });
        }
        if let Kind::List(item) | Kind::Tree(item) = inner
            && let Value::Array(written) = now
        {
            let inner = Inner::new(item, &address);
            inner.diff(written, &news, views, (author, counter), &mut out)?;
        }
    }
    Ok(out)
}

/// docs/spec/fields/kinds.yaml, Diff
fn ops_of<'w>(
    kind: &Kind,
    view: &View<'_>,
    written: &'w Value,
    (author, counter, born): ((super::key::Author, super::key::Tie), &mut i64, bool),
    news: &mut Vec<(ItemId, &'w Value)>,
) -> Result<Vec<Op>, Error> {
    match kind {
        Kind::Text => {
            let Value::String(written) = written else {
                return Err(unstrung());
            };
            Ok(text_diff(&joined(view), written, author, counter, view.router)?.0)
        }
        Kind::Rich => {
            let (text, marks) = marks::written(written)?;
            let joined = joined(view);
            let (mut ops, frame) = text_diff(&joined, text, author, counter, view.router)?;
            ops.extend(marks::diff(
                &joined,
                view.chunks,
                view.values,
                &frame,
                marks,
            )?);
            Ok(ops)
        }
        Kind::List(item) => {
            let identity = identity(item)?;
            let items = items(written, "a list's value is an array")?;
            list::diff(
                view.chunks,
                items,
                (identity, item),
                author,
                counter,
                view.router,
                (born, news),
            )
        }
        Kind::Tree(item) => {
            identity(item)?;
            let written = items(written, "a tree's value is an array")?;
            tree::diff(view, (written, item), author, counter, born, news)
        }
        Kind::Map(_) | Kind::Set | Kind::Count | Kind::Cell => {
            super::keyed::diff(kind, view.slots, written)
        }
        Kind::Value => Err(uncontained()),
    }
}

fn items<'a>(written: &'a Value, refusal: &str) -> Result<&'a [Value], Error> {
    match written {
        Value::Array(items) => Ok(items),
        _ => Err(Error::invalid(refusal.to_owned())),
    }
}

pub(super) fn listed(
    written: &Value,
    held: &dyn Fn(&ItemId) -> bool,
) -> Result<Option<ItemId>, Error> {
    let Value::Object(fields) = written else {
        return Err(Error::invalid("an object list's item is an object"));
    };
    match fields.get("_id") {
        None => Ok(None),
        Some(Value::String(named)) => ItemId::decode(named)
            .filter(|id| held(id))
            .map(Some)
            .ok_or_else(|| Error::invalid(format!("an _id the field does not hold: {named}"))),
        Some(_) => Err(Error::invalid("an _id is the string a read gave")),
    }
}

fn text_diff(
    view: &Text,
    written: &str,
    author: (super::key::Author, super::key::Tie),
    counter: &mut i64,
    router: &Router,
) -> Result<(Vec<Op>, Frame), Error> {
    let (prefix, before) = common_prefix(view, written);
    let old = view.chars();
    let new = written.chars().count();
    let (suffix, after) = common_suffix(view, written, old.min(new) - prefix);
    let mut ops = Vec::new();
    let spans = view.spans(prefix, old - suffix);
    if !spans.is_empty() {
        ops.push(Op::Delete { spans });
    }
    let middle = written
        .get(before..written.len() - after)
        .unwrap_or_default()
        .to_owned();
    let mut inserted = None;
    if !middle.is_empty() {
        let left = prefix.checked_sub(1).and_then(|index| view.at(index));
        let right = view.at(old - suffix);
        let left_key = left.as_ref().map(|span| Key::char(&span.run, span.off));
        let right_key = right.as_ref().map(|span| Key::char(&span.run, span.off));
        let len = middle.chars().count();
        let Minted { run, off } = mint(
            left_key.as_ref(),
            right_key.as_ref(),
            len,
            author,
            counter,
            router,
        )?;
        let span = Span { run, off, len };
        inserted = Some(span.clone());
        ops.push(Op::Insert {
            spans: vec![span],
            text: middle,
        });
    }
    let frame = Frame {
        prefix,
        kept: old - suffix,
        chars: new,
        inserted,
    };
    Ok((ops, frame))
}

fn common_prefix(view: &Text, written: &str) -> (usize, usize) {
    let (mut chars, mut bytes) = (0, 0);
    let rest = written.as_bytes();
    for seg in &view.segs {
        let ahead = rest.get(bytes..).unwrap_or_default();
        let mut same = seg
            .text
            .bytes()
            .zip(ahead)
            .take_while(|(a, b)| a == *b)
            .count();
        if same == seg.text.len() {
            chars += seg.len;
            bytes += same;
            continue;
        }
        while !seg.text.is_char_boundary(same) {
            same -= 1;
        }
        chars += seg.text.get(..same).unwrap_or_default().chars().count();
        bytes += same;
        break;
    }
    (chars, bytes)
}

fn common_suffix(view: &Text, written: &str, most: usize) -> (usize, usize) {
    let (mut chars, mut bytes) = (0, 0);
    let rest = written.as_bytes();
    for seg in view.segs.iter().rev() {
        let behind = rest.get(..rest.len() - bytes).unwrap_or_default();
        let mut same = seg
            .text
            .bytes()
            .rev()
            .zip(behind.iter().rev())
            .take_while(|(a, b)| a == *b)
            .count();
        let whole = same == seg.text.len();
        while !seg.text.is_char_boundary(seg.text.len() - same) {
            same -= 1;
        }
        let tail = seg.text.get(seg.text.len() - same..).unwrap_or_default();
        let n = if whole { seg.len } else { tail.chars().count() };
        if chars + n >= most {
            let take = most - chars;
            let cut = tail
                .char_indices()
                .rev()
                .nth(take.wrapping_sub(1))
                .map_or(tail.len(), |(at, _)| at);
            let kept = if take == 0 { 0 } else { tail.len() - cut };
            return (most, bytes + kept);
        }
        chars += n;
        bytes += same;
        if !whole {
            break;
        }
    }
    (chars, bytes)
}
