use std::cell::{Cell, RefCell};
use std::sync::Arc;

use super::{Chosen, ChosenSet};
#[cfg(feature = "component")]
use value::Refusal;
use value::{Object, Value};

use crate::error::Error;

use super::codec::Chunk;
use super::directory::Seats;
use super::items::{Ids, Index, Item, ItemId, Items, Shelf};
use super::key::{El, Inc, Key, Run};
use super::keyed::{Directory, Slots};
use super::list::{self, Identity};
use super::map::{Map, Maps};
use super::marks::{self, Frame, Marks, Shown, Stretch};
use super::mint::{Hand, Minted};
use super::op::Op;
use super::pages::Pages;
use super::rank::Rank;
use super::router::Router;
use super::text::{Chars, Seg, Span, Text, count};
use super::tree;
use super::values::{Counts, Valued, Values};
use crate::schema::Kind;
use crate::windows::Window;
use hold::Hold;

mod keyed;
mod nodes;

#[cfg(feature = "component")]
pub(crate) mod correct;
mod hold;
#[cfg(feature = "component")]
pub(crate) mod kept;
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

    /// docs/spec/fields/log.yaml, Parted
    #[cfg(feature = "component")]
    pub(crate) fn chunk(self, bytes: &[u8], inc: Inc) -> Result<Chunk, Refusal> {
        match self {
            Self::List | Self::Tree => Chunk::decode_list(bytes, inc),
            Self::Text | Self::Marks | Self::Keyed => Chunk::decode(bytes, inc),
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
    pub fn new(floor: Inc) -> Self {
        Self {
            router: Router::new(vec![super::router::Entry {
                inc: floor + FIRST,
                version: 0,
                chars: 0,
            }]),
            chunk: Chunk::new(floor + FIRST, Text::default()),
        }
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

    /// docs/spec/fields/log.yaml, Reseeded
    fn floor(&self) -> Inc {
        0
    }

    /// docs/spec/fields/kinds.yaml, Composed
    fn unmoved(&self, _: &[String]) -> bool {
        false
    }

    /// docs/spec/fields/merge.yaml, Assigned
    fn named(&self, _: &[(ItemId, &Value)]) {}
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

impl Edited {
    /// docs/spec/fields/ids.yaml, Named
    pub fn ids(&mut self, each: &mut dyn FnMut(&mut ItemId)) {
        for key in &mut self.address {
            let Some(mut id) = key.strip_prefix('$').and_then(ItemId::decode) else {
                continue;
            };
            let was = id;
            each(&mut id);
            if id != was {
                *key = segment(id);
            }
        }
        for op in &mut self.ops {
            op.ids(&mut *each);
        }
    }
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
    /// docs/spec/fields/log.yaml, Paged
    pub const PAGE: Self = Self {
        bytes: 4096,
        chars: 4096,
        runs: Self::RUNS,
    };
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
    held: Hold<Chunk>,
    translated: ChosenSet<Inc>,
    ids: Hold<Ids>,
    changed: ChosenSet<Inc>,
    owned: ChosenSet<ItemId>,
    path: Vec<ItemId>,
    slots: Hold<Slots>,
    restocked: ChosenSet<Inc>,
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

/// docs/spec/fields/log.yaml, Keeps
#[derive(Clone, Debug, Default)]
pub struct Applied {
    pub ops: Vec<Op>,
    pub whole: bool,
    pub floored: bool,
    /// docs/spec/fields/conflicts.yaml, Retracted
    pub under: Vec<(ItemId, i64)>,
}

fn length(bytes: usize) -> i64 {
    i64::try_from(bytes).unwrap_or(i64::MAX)
}

/// docs/spec/runtime/limits/documents.yaml, Measured
fn sized(value: &Value) -> i64 {
    length(value.size()) - length(Value::String(String::new()).size())
}

pub struct Fold<'a> {
    content: Content,
    router: Router,
    maps: &'a Maps,
    reader: &'a mut dyn Chunks,
    held: Hold<Chunk>,
    translated: ChosenSet<Inc>,
    reads: usize,
    walked: usize,
    index: Index,
    ids: Hold<Ids>,
    changed: ChosenSet<Inc>,
    documents: usize,
    parts: [usize; 3],
    cycles: usize,
    climbed: usize,
    owned: ChosenSet<ItemId>,
    path: Vec<ItemId>,
    /// docs/spec/fields/conflicts.yaml, Retracted
    under: Option<Chosen<ItemId, Vec<ItemId>>>,
    kind: &'a Kind,
    directory: Directory,
    slots: Hold<Slots>,
    restocked: ChosenSet<Inc>,
    /// docs/engineering/shape.yaml, Engines
    resumed: ChosenSet<Inc>,
    valued: Valued,
    values: Hold<Values, ()>,
    counts: Counts,
    trace: ChosenSet<Doc>,
    tracing: bool,
    named: Names,
    marked: usize,
    kept: usize,
    met: usize,
    /// docs/spec/fields/log.yaml, Keeps
    applied: Option<Applied>,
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
            held: Hold::default(),
            translated: ChosenSet::default(),
            reads: 0,
            walked: 0,
            index: Index::default(),
            ids: Hold::default(),
            changed: ChosenSet::default(),
            documents: 0,
            parts: [0; 3],
            cycles: 0,
            climbed: 0,
            owned: ChosenSet::default(),
            path: Vec::new(),
            under: None,
            kind: &CELL,
            directory: Directory::default(),
            slots: Hold::default(),
            restocked: ChosenSet::default(),
            resumed: ChosenSet::default(),
            valued: Valued::default(),
            values: Hold::default(),
            counts: Counts::default(),
            trace: ChosenSet::default(),
            tracing: false,
            named: Names::default(),
            marked: 0,
            kept: 0,
            met: 0,
            applied: None,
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
            translated,
            ids,
            changed,
            owned,
            path,
            slots,
            restocked,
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
        self.translated = translated;
        self.ids = ids;
        self.changed = changed;
        self.owned = owned;
        self.path = path;
        self.slots = slots;
        self.restocked = restocked;
        self.trace = trace;
        self.docs = docs;
        self.read = read;
        self.batch = batch;
        self.seated = seated;
        self.pieces = pieces;
        self.out = (chunks, maps, made, filled);
        self
    }

    /// docs/spec/fields/log.yaml, Keeps
    pub fn following(&mut self) {
        self.applied = Some(Applied::default());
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
        for number in &self.ids.order {
            let Some(ids) = self.ids.held.get_mut(number) else {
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
    let mut map = Map::new(chunk.inc, version);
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
            map.push(
                &seg.run,
                seg.off + count(from),
                n,
                inc,
                count(if part == 0 { done } else { done - cut }),
            );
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

pub(crate) fn kind_at<'a>(kind: &'a Kind, address: &[String]) -> Result<&'a Kind, Error> {
    address
        .iter()
        // docs/spec/fields/kinds.yaml, Composed
        .try_fold(kind, |at, key| {
            if key.starts_with('$') {
                at.item()
            } else {
                at.field(key)
            }
        })
        .ok_or_else(|| Error::mismatch("an address its kind lacks"))
}

pub(crate) fn lodge(
    at: &mut Value,
    path: &[String],
    value: Value,
    shown: bool,
) -> Result<(), Error> {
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

pub(crate) fn reached<'a>(written: &'a Value, path: &[String]) -> Option<&'a Value> {
    path.iter().try_fold(written, |at, key| at.get(key))
}

/// docs/spec/fields/kinds.yaml, Opaque
pub(crate) fn value_of(kind: &Kind, address: &[String], views: &dyn Views) -> Result<Value, Error> {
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
        Kind::Map(_) => Ok(Identity::Id),
        _ => Err(Error::mismatch(
            "a list item or tree node that is neither a plain value nor an object",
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
        (author, counter, born): By<'_>,
        out: &mut Vec<Edited>,
    ) -> Result<(), Error> {
        if self.contained.is_empty() {
            return Ok(());
        }
        let empty = Empty::new(views.floor());
        let maps = Maps::default();
        let chunks = [&empty.chunk];
        let mut placed: Chosen<*const Value, ItemId> = Chosen::default();
        placed.reserve(news.len());
        for (id, value) in news {
            placed.entry(std::ptr::from_ref(*value)).or_insert(*id);
        }
        for each in written.iter().filter(|each| !matches!(each, Value::Null)) {
            match_step();
            let fresh = placed.get(&std::ptr::from_ref(each)).copied();
            let id = match fresh {
                Some(id) => id,
                None => listed(each, &|_| true)?
                    .ok_or_else(|| Error::mismatch("a held item written without its _id"))?,
            };
            if fresh.is_none() && views.unmoved(&self.at(id, &[])) {
                continue;
            }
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
                // docs/spec/fields/merge.yaml, Born
                let (next, mut place) = (Cell::new(0), 0);
                let by = if born && fresh.is_some() {
                    let ids = match inner {
                        Kind::List(item) if identity(item)? == Identity::Value => &mut place,
                        _ => &mut *counter,
                    };
                    ((author.0, Hand::Born(&next)), ids, born)
                } else {
                    (author, &mut *counter, born)
                };
                edited(inner, &address, &view, now, views, by, out)?;
            }
        }
        Ok(())
    }
}

/// docs/spec/fields/kinds.yaml, Composed
fn edited(
    kind: &Kind,
    address: &[String],
    view: &View<'_>,
    now: &Value,
    views: &dyn Views,
    (author, counter, born): By<'_>,
    out: &mut Vec<Edited>,
) -> Result<(), Error> {
    let mut news = Vec::new();
    let ops = ops_of(kind, view, now, (author, counter, born), &mut news)?;
    views.named(&news);
    if !ops.is_empty() {
        out.push(Edited {
            address: address.to_vec(),
            ops,
        });
    }
    if let Kind::List(item) | Kind::Tree(item) = kind
        && let Value::Array(now) = now
    {
        Inner::new(item, address).diff(now, &news, views, (author, counter, born), out)?;
    }
    Ok(())
}

/// docs/spec/fields/merge.yaml, Born
type By<'a> = ((super::key::Author, Hand<'a>), &'a mut i64, bool);

/// docs/spec/fields/merge.yaml, Born
pub const DICTIONARY: u32 = 1 << 31;

/// docs/spec/fields/merge.yaml, Born
pub const APART: i64 = 1 << 32;

/// docs/spec/fields/merge.yaml, Born
#[must_use]
pub fn reserve(kind: &Kind, value: &Value) -> u32 {
    match (kind, value) {
        (Kind::Map(fields), _) => fields
            .iter()
            .filter_map(|(key, inner)| value.get(key).map(|value| reserve(inner, value)))
            .max()
            .unwrap_or(0),
        (Kind::List(item) | Kind::Tree(item), Value::Array(items)) => items
            .iter()
            .map(|each| past(each).max(reserve(item, each)))
            .max()
            .unwrap_or(0),
        _ => 0,
    }
}

fn past(item: &Value) -> u32 {
    if let Some(Value::String(named)) = item.get("_id")
        && let Some(id) = ItemId::decode(named)
        && let super::key::Who::Index(who) = id.author.who()
        && who + 1 < DICTIONARY
    {
        who + 1
    } else {
        0
    }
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
        edited(
            inner,
            &address,
            &view,
            now,
            views,
            ((author.0, Hand::Writer(author.1)), counter, born),
            &mut out,
        )?;
    }
    Ok(out)
}

/// docs/spec/fields/merge.yaml, Assigned
struct Blank<'a> {
    view: View<'a>,
    ids: RefCell<Chosen<*const Value, ItemId>>,
}

impl Views for Blank<'_> {
    fn view(&self, _: &[String]) -> Result<View<'_>, Error> {
        Ok(self.view)
    }

    fn named(&self, news: &[(ItemId, &Value)]) {
        let mut ids = self.ids.borrow_mut();
        for (id, value) in news {
            ids.insert(std::ptr::from_ref(*value), *id);
        }
    }
}

/// docs/spec/fields/merge.yaml, Assigned
pub fn assign(kind: &Kind, value: &Value) -> Result<Value, Error> {
    let empty = Empty::new(0);
    let maps = Maps::default();
    let chunks = [&empty.chunk];
    let blank = Blank {
        view: View {
            router: &empty.router,
            maps: &maps,
            chunks: &chunks,
            ids: &[],
            slots: &[],
            values: &[],
        },
        ids: RefCell::default(),
    };
    let author = super::key::Author::device(super::key::Who::Index(reserve(kind, value)));
    diff(kind, &blank, value, (author, 0), &mut 0, true)?;
    Ok(stamped(kind, value, &blank.ids.borrow()))
}

fn stamped(kind: &Kind, value: &Value, ids: &Chosen<*const Value, ItemId>) -> Value {
    match (kind, value) {
        (Kind::Map(fields), Value::Object(object)) => {
            let mut out = object.clone();
            for (key, inner) in fields {
                if let Some(held) = object.get(key) {
                    out.insert(key.as_str(), stamped(inner, held, ids));
                }
            }
            Value::Object(out)
        }
        (Kind::List(item) | Kind::Tree(item), Value::Array(items))
            if matches!(**item, Kind::Map(_)) =>
        {
            let id = |node: &Value| match node.get("_id") {
                Some(id) => Some(id.clone()),
                None => ids
                    .get(&std::ptr::from_ref(node))
                    .map(|id| Value::String(id.text())),
            };
            let placed = items.iter().map(|each| {
                let mut out = stamped(item, each, ids);
                if let Value::Object(fields) = &mut out {
                    if let Some(id) = id(each) {
                        fields.insert("_id", id);
                    }
                    if matches!(kind, Kind::Tree(_))
                        && let Some(Value::Float64(index)) = each.get("parent")
                        && let Ok(at) = crate::flat::indexed(*index, items.len())
                        && let Some(parent) = items.get(at).and_then(id)
                    {
                        fields.insert("parent", parent);
                    }
                }
                out
            });
            Value::Array(placed.collect())
        }
        _ => value.clone(),
    }
}

/// docs/spec/fields/kinds.yaml, Diff
fn ops_of<'w>(
    kind: &Kind,
    view: &View<'_>,
    written: &'w Value,
    (author, counter, born): By<'_>,
    news: &mut Vec<(ItemId, &'w Value)>,
) -> Result<Vec<Op>, Error> {
    match kind {
        Kind::Text => {
            let Value::String(written) = written else {
                return Err(unstrung());
            };
            Ok(text_diff(&joined(view), (written, None), author, counter, view.router)?.0)
        }
        Kind::Rich => {
            let (text, marks) = marks::written(written)?;
            let joined = joined(view);
            let (mut ops, frame) = text_diff(&joined, (text, None), author, counter, view.router)?;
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

/// docs/spec/fields/kinds.yaml, Diff
fn text_diff(
    view: &Text,
    (written, cut): (&str, Option<Vec<Window>>),
    (author, hand): (super::key::Author, Hand<'_>),
    counter: &mut i64,
    router: &Router,
) -> Result<(Vec<Op>, Frame), Error> {
    let base = || -> Box<dyn Iterator<Item = char> + '_> {
        Box::new(view.segs.iter().flat_map(|seg| seg.text.chars()))
    };
    let (windows, old, new) = match cut {
        Some(windows) => (windows, base().count(), written.chars().count()),
        None => crate::windows::streamed(&base, written),
    };
    let texts = crate::windows::texts(written, &windows);
    let (mut spans, mut inserts, mut cuts) = (Vec::new(), Vec::new(), Vec::new());
    for (window, text) in windows.into_iter().zip(texts) {
        spans.extend(view.spans(window.from, window.to));
        let mut inserted = None;
        if window.len > 0 {
            let left = window.from.checked_sub(1).and_then(|index| view.at(index));
            let right = view.at(window.to);
            let left_key = left.as_ref().map(|span| Key::char(&span.run, span.off));
            let right_key = right.as_ref().map(|span| Key::char(&span.run, span.off));
            let Minted { run, off } = hand.mint(
                left_key.as_ref(),
                right_key.as_ref(),
                window.len,
                author,
                counter,
                router,
            )?;
            let span = Span {
                run,
                off,
                len: window.len,
            };
            inserts.push(Op::Insert {
                spans: vec![span.clone()],
                text: text.to_owned(),
            });
            inserted = Some(span);
        }
        cuts.push((window, inserted));
    }
    let mut ops = Vec::new();
    if !spans.is_empty() {
        ops.push(Op::Delete { spans });
    }
    ops.extend(inserts);
    let frame = Frame { old, new, cuts };
    Ok((ops, frame))
}
