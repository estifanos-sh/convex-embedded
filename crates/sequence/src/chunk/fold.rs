//! The fold, view and diff of a container of any kind, over its chunks (build2.md §6, build3.md
//! §8). A fold step reads chunks through a [`Chunks`] reader, so a kind whose op reaches past its
//! own chunk (a mark across chunks, a list move, a tree's ancestor walk) reads them the same way,
//! each read counted against the slice. Text, rich text (`Content::Marks`, text with its
//! marks), lists, trees (`nodes.rs`) and keyed values (`keyed.rs`) are built here; every other kind
//! refuses, so nothing passes as folded that was not.
//!
//! A keyed value's op (`keyed.rs`) reads the chunk of the names it touches through the
//! container's directory.
//!
//! A list's op finds its item through the id index (`items.rs`) and applies in commit order: the
//! last committed move stands, an op on an item the list does not hold is no work, and a set
//! assigns or unsets one key of the item, as a Convex patch does a field.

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
use super::rank::{PRINCIPAL, Rank};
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

/// The kinds a container holds.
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
    /// The content of a container of `kind`.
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

/// Every container of a field of `kind`: its root, then each text, rich text, list and tree its
/// declared maps hold, depth first in their declared order (docs/spec/fields/kinds.yaml, Nesting).
#[must_use]
pub fn addresses(kind: &Kind) -> Vec<Vec<String>> {
    let mut out = vec![Vec::new()];
    nested(kind, &mut Vec::new(), &mut out);
    out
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

/// A container as it stands: its router, its chunks in router order (a text's may be a run of
/// them, the window a diff reads), a tree's index chunks, a keyed container's entry chunks in
/// directory order, and a rich text's value chunks in id order, every one its chunks name.
#[derive(Clone, Copy)]
pub struct View<'a> {
    pub router: &'a Router,
    pub chunks: &'a [&'a Chunk],
    pub ids: &'a [&'a Ids],
    pub slots: &'a [&'a Slots],
    pub values: &'a [&'a Values],
}

impl<'a> View<'a> {
    /// The view of a field of one container: its router and chunks alone.
    #[must_use]
    pub const fn alone(router: &'a Router, chunks: &'a [&'a Chunk]) -> Self {
        Self {
            router,
            chunks,
            ids: &[],
            slots: &[],
            values: &[],
        }
    }
}

/// What a render and a diff read a field's containers through, each by its address: the declared
/// keys from the field's root to it, none for the root (docs/spec/fields/kinds.yaml, Nesting).
pub trait Views {
    fn view(&self, address: &[String]) -> Result<View<'_>, Error>;
}

/// A field of one container is its own views.
impl Views for View<'_> {
    fn view(&self, address: &[String]) -> Result<View<'_>, Error> {
        if address.is_empty() {
            Ok(*self)
        } else {
            Err(unaddressed())
        }
    }
}

/// A container as a fold holds it before its finish ([`Fold::view`]): what its [`View`] borrows.
pub struct Seen<'a> {
    pub router: &'a Router,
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

/// A field's containers, each view beside its address: what a caller that holds every container
/// reads a render or a diff through.
impl Views for Vec<(Vec<String>, View<'_>)> {
    fn view(&self, address: &[String]) -> Result<View<'_>, Error> {
        self.iter()
            .find(|(at, _)| at.as_slice() == address)
            .map(|(_, view)| *view)
            .ok_or_else(unaddressed)
    }
}

/// The ops a write authors on one container of its field.
#[derive(Clone, Debug, PartialEq)]
pub struct Edited {
    pub address: Vec<String>,
    pub ops: Vec<Op>,
}

/// A document a fold read and writes nothing to, handed back to its reader by [`Fold::finish`].
pub enum Unchanged {
    Chunk(Chunk),
    Ids(Ids),
    Slots(Slots),
    Values(Values),
}

/// What a fold reads a container's chunks through, and a list's index chunks. A reader may move
/// each document out rather than copy it: [`Fold::finish`] answers every one it read, written
/// in [`Folded`] or handed back through [`Chunks::unchanged`].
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

    /// A rich text's value chunk.
    fn values(&mut self, number: Inc) -> Result<Values, Error> {
        let _ = number;
        Err(unindexed())
    }
}

/// A document an op read: a chunk, an index chunk, a map or a keyed chunk, each by its number;
/// or, as [`Fold::traced`] names what it read of an index chunk, one entry by its item's id, and
/// of a keyed chunk, every name under a prefix.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Doc {
    Chunk(Inc),
    Ids(Inc),
    Map(Inc),
    Slots(Inc),
    Entry(ItemId),
    /// An entry the fold wrote, beside the [`Doc::Entry`] it read.
    Item(ItemId),
    Scan,
}

/// The documents one op read, which only a bench's counts read: the shipped fold keeps none, so
/// an op allocates nothing to name them.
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

/// The names of keyed chunks that ops touched, by their exact bytes. A name is one shared block,
/// which the index of pending reads keeps as its key, so a name is never copied again.
#[derive(Debug, Default)]
pub struct Names {
    named: Vec<(Arc<[u8]>, Touch)>,
}

impl Names {
    pub fn clear(&mut self) {
        self.named.clear();
    }

    /// Where the next name pushed stands.
    #[must_use]
    pub fn end(&self) -> usize {
        self.named.len()
    }

    /// The names at `range`, each with how it was touched.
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

    /// The names from `from` on, each once for each way it was touched.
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

/// What an op does to the name it reads: overwrites it whatever it held, adds to it, or reads it
/// to decide. Two adds commute; every other pair of ops on one name stands in rank order.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum Touch {
    Put,
    Sum,
    Read,
}

/// Where a fold writes a chunk again as new incarnations: past `bytes` or `chars` in two, past
/// `runs` runs or levels in one (docs/spec/fields/log.yaml, Paged; k4fix.md, fix 2).
#[derive(Clone, Copy, Debug)]
pub struct Bound {
    pub bytes: usize,
    pub chars: usize,
    pub runs: usize,
}

impl Bound {
    /// docs/spec/fields/log.yaml, Paged
    pub const RUNS: usize = 256;

    /// Whether a document whose encoded length `encoded` answers passes its bytes, encoded only
    /// where it can: no encoding is longer than `usize::MAX` bytes, the bound of a device's fold,
    /// which never splits, so a device's view encodes nothing it folds.
    pub(super) fn passed(
        &self,
        encoded: impl FnOnce() -> Result<usize, Error>,
    ) -> Result<bool, Error> {
        if self.bytes == usize::MAX {
            return Ok(false);
        }
        Ok(encoded()? > self.bytes)
    }
}

/// What a fold wrote: the chunks it touched as they now stand, the maps its re-keys made, and the
/// router after them.
#[derive(Debug)]
pub struct Folded {
    pub router: Router,
    pub chunks: Vec<Chunk>,
    pub maps: Vec<Map>,
    /// The chunks it read and the maps its translations went through.
    pub reads: usize,
    pub translated: usize,
    /// Re-keys whose chunk passed the bound by its deepest key's levels alone.
    pub by_levels: usize,
    /// The router entries its re-keys seated again.
    pub seated: usize,
    /// The segments its deletes and marks walked.
    pub walked: usize,
    /// A list's id index after it, the index chunks it wrote and the splits that made some.
    pub index: Index,
    pub ids: Vec<Ids>,
    pub splits: usize,
    /// The documents each list op read, summed: the router, and every chunk, index chunk and
    /// map it reached; and the index chunks, chunks and maps among them.
    pub documents: usize,
    pub parts: [usize; 3],
    /// A tree's moves left where the node stood because its new parent stands under it, and
    /// the nodes its ancestor walks climbed.
    pub cycles: usize,
    pub climbed: usize,
    /// A keyed container's directory after it, and the chunks it wrote.
    pub directory: Directory,
    pub slots: Vec<Slots>,
    /// A rich text's value directory after it, its ids given, the value chunks its ops entered
    /// values in, and the chunks naming each id it wrote less those it read, which
    /// [`Valued::apply`] adds to the value chunks (docs/spec/fields/log.yaml, Valued).
    pub valued: Valued,
    pub values: Vec<Values>,
    pub counts: Counts,
    /// The chars and items its ahead ops kept for an insert or a put not folded yet, and those
    /// its inserts and puts met (docs/spec/sync/peers.yaml, Ahead).
    pub kept: usize,
    pub met: usize,
    scratch: Scratch,
}

impl Folded {
    /// The fold's tables and what it wrote, emptied, for the next fold to reuse: what the
    /// caller left of `chunks`, `maps`, `ids` and `slots` is dropped, their room kept.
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

/// The tables a fold builds, empty, as [`Folded::into_scratch`] leaves them: a fold made
/// [`Fold::reusing`] one fills them again without allocating what they already hold room for.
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
    /// The index chunks an op or a re-key changed: the only ones the fold writes again.
    changed: ChosenSet<Inc>,
    documents: usize,
    parts: [usize; 3],
    cycles: usize,
    climbed: usize,
    /// The tree's nodes this record's climbs found standing, each with every node above it
    /// (flat-tree.md §2.4): a climb stops at one, so a record's ops cost the ancestors it reads
    /// once, not once an op. A prune empties it, and so does the next record, whose reads its own
    /// climbs trace.
    owned: ChosenSet<ItemId>,
    path: Vec<ItemId>,
    /// A keyed container's kind, its directory, the chunks the fold read in the order it read them
    /// and those an op changed.
    kind: &'a Kind,
    directory: Directory,
    slots: Chosen<Inc, Slots>,
    filed: Vec<Inc>,
    restocked: ChosenSet<Inc>,
    /// What [`Fold::view`] read that no op has: a later op takes it from here, never read twice,
    /// and the fold writes it again only once an op has.
    seen: Chosen<Inc, Chunk>,
    seen_ids: Chosen<Inc, Ids>,
    seen_slots: Chosen<Inc, Slots>,
    /// A rich text's value directory, the value chunks its ops entered values in and those
    /// [`Fold::view`] read, and the ids its chunks name counted as the fold reads and writes them,
    /// with the ids its ops gave.
    valued: Valued,
    held_values: Chosen<Inc, Values>,
    seen_values: Chosen<Inc, Values>,
    counts: Counts,
    /// What the ops read since [`Fold::traced`] last took it, kept when the fold was made
    /// [`Fold::tracing`].
    trace: ChosenSet<Doc>,
    tracing: bool,
    /// The names the ops touched since [`Fold::traced`] last took them, when the fold was made
    /// [`Fold::tracing`].
    named: Names,
    marked: usize,
    kept: usize,
    met: usize,
    /// The rank of the record folding, none for an unframed one, and the place of the op folding
    /// among its ops (docs/spec/fields/conflicts.yaml, Framed).
    rank: Option<Rank>,
    op: u32,
    /// Each principal whose floors the chunks this fold writes drop at or below its front, and
    /// that front (docs/spec/fields/conflicts.yaml, Front).
    pub(super) fronts: Vec<([u8; PRINCIPAL], u64)>,
    /// One op's documents, a translation's maps and pieces, a put's items and the ids it seats,
    /// and what the finish writes: each kept from one use to the next.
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
            op: 0,
            fronts: Vec::new(),
            docs: Touched::default(),
            read: ChosenSet::default(),
            batch: Vec::new(),
            seated: Vec::new(),
            pieces: Vec::new(),
            out: (Vec::new(), Vec::new(), Vec::new(), Vec::new()),
        }
    }

    /// The fold that builds its tables in `scratch`'s, which an earlier fold's finish emptied.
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

    /// The records folded next are framed at `rank`, none for unframed ones: their keyed resets
    /// stand in session order among the same principal's (docs/spec/fields/conflicts.yaml, Framed).
    pub const fn ranked(&mut self, rank: Option<Rank>) {
        self.rank = rank;
    }

    /// The keyed chunks this fold writes drop each principal's floors stamped at or below its
    /// front in `fronts` (docs/spec/fields/conflicts.yaml, Front).
    pub fn collect(&mut self, fronts: Vec<([u8; PRINCIPAL], u64)>) {
        self.fronts = fronts;
    }

    /// The fold of a keyed container of `kind`, finding its entries through `directory`.
    #[must_use]
    pub fn keyed(mut self, directory: Directory, kind: &'a Kind) -> Self {
        self.directory = directory;
        self.kind = kind;
        self
    }

    /// The fold of a list, finding its items through `index`.
    #[must_use]
    pub fn indexed(mut self, index: Index) -> Self {
        self.index = index;
        self
    }

    /// The fold of a list or tree of `kind`, whose object items' declared keys its keyed ops
    /// name (docs/spec/fields/merge.yaml, Holds).
    #[must_use]
    pub const fn holding(mut self, kind: &'a Kind) -> Self {
        self.kind = kind;
        self
    }

    /// The fold of a rich text, its values found through `valued`.
    #[must_use]
    pub fn valued(mut self, valued: Valued) -> Self {
        self.valued = valued;
        self
    }

    /// The value chunks a finish reads: those of each id whose entry it changes.
    #[must_use]
    pub fn reached(&self) -> Vec<Inc> {
        self.valued.reached(&self.counts)
    }

    /// The fold that answers, after each record, the documents it read ([`Fold::traced`]).
    #[must_use]
    pub fn tracing(mut self, names: Names) -> Self {
        self.tracing = true;
        self.marked = names.end();
        self.named = names;
        self
    }

    /// The chunks, index entries and keyed chunks the ops read since the last call: every
    /// document a later fold of them over the same documents reads, so one whose document
    /// changes under them is folded again. An index chunk is named by the entries read of it:
    /// a split of it moves no entry.
    pub fn traced(&mut self) -> (impl Iterator<Item = Doc> + '_, std::ops::Range<usize>) {
        let from = self.marked;
        self.named.dedup(from);
        self.marked = self.named.end();
        (self.trace.drain(), from..self.marked)
    }

    /// The names the traced records touched, [`Fold::traced`] having answered where each
    /// record's stand.
    pub fn take_names(&mut self) -> Names {
        self.marked = 0;
        std::mem::take(&mut self.named)
    }

    fn trace(&mut self, doc: Doc) {
        if self.tracing {
            self.trace.insert(doc);
        }
    }

    /// `name`, as an op touched it; shared, not copied, by a fold that traces.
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
    /// The entries of every index chunk the fold read whose key a re-key of this fold moved,
    /// written at their new keys.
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

/// Every index chunk of `queue` into `out`, one past `bound`'s bytes split in two by id, new
/// numbers counted from `next`; `queue` left empty.
pub(super) fn shelve(
    index: &mut Index,
    held: &mut Chosen<Inc, Ids>,
    queue: &mut Vec<Inc>,
    out: &mut Vec<Ids>,
    bound: &Bound,
    next: &mut Inc,
    version: u32,
) -> Result<usize, Error> {
    let mut splits = 0;
    let mut seats = Seats::default();
    while let Some(number) = queue.pop() {
        let Some(mut ids) = held.remove(&number) else {
            continue;
        };
        if ids.entries.len() + ids.kept.len() >= 2 && bound.passed(|| ids.measured())? {
            // The middle of its entries and its kept ops together: a writer's kept ops lie past
            // its last put, so the entries' middle alone would leave every one in the upper half.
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

/// A chunk written again as `parts` runs of new incarnations, offsets 0 to n - 1 each, and the map
/// of its old keys. Its marks are positional, so a one-part re-key keeps them as they are and a
/// two-part one cuts them where the text is cut. Its ahead spans go through the map as any stale
/// key does, each piece kept in the part the map names, so the insert that comes later meets them
/// at the key it is translated to (docs/spec/sync/peers.yaml, Ahead).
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

/// A chunk of an incarnation `maps` retired, cut as the incarnations that stand where it stood
/// hold it, in their key order: each segment through the maps, a re-key's own chars at their new
/// offsets and any other key under the char it followed; each part's marks and items those of the
/// chars it holds; each ahead piece kept in the part the maps name. The chunk a re-key read cuts
/// as [`rekey`] wrote it. The same chunk with other keys among its chars, as a device's view holds
/// its pending records, cuts as their fold over the parts would leave them: a translation keeps
/// every key's order, and a part holds the chars between its first and last.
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

/// Each ahead piece of a re-keyed chunk kept in the part the re-key's map names, so the insert
/// that comes later meets it at the key it is translated to.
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

/// A field of `kind`'s value, from its containers as `views` holds them: a nested container's key
/// renders its value while its entry stands or its value is not its kind's empty one, and is
/// absent otherwise (docs/spec/fields/kinds.yaml, Unwritten and Omitted).
pub fn render(kind: &Kind, views: &dyn Views) -> Result<Value, Error> {
    let mut root = value_of(kind, &views.view(&[])?)?;
    for address in addresses(kind).iter().skip(1) {
        let inner = kind_at(kind, address)?;
        let value = value_of(inner, &views.view(address)?)?;
        let shown = inner.empty().as_ref() != Some(&value);
        lodge(&mut root, address, value, shown)?;
    }
    Ok(root)
}

/// The kind at a container's address.
fn kind_at<'a>(kind: &'a Kind, address: &[String]) -> Result<&'a Kind, Error> {
    address
        .iter()
        .try_fold(kind, |at, key| at.field(key))
        .ok_or_else(|| Error::mismatch("an address its kind lacks"))
}

/// `at` with `value` at `path`, where its entry stands or `shown`; the maps on the way rendered
/// when `shown` and absent.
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

/// The value `written` holds at `path`, none where a key on the way is absent.
fn reached<'a>(written: &'a Value, path: &[String]) -> Option<&'a Value> {
    path.iter().try_fold(written, |at, key| at.get(key))
}

/// One container of `kind`'s value: a text's string, a rich text's `{ marks, text }`, a list's
/// items and a tree's nodes in pre-order, each object item with its `_id`
/// (docs/spec/fields/kinds.yaml, Opaque) and each node but a root with its `parent`'s, and a keyed
/// container's value.
fn value_of(kind: &Kind, view: &View<'_>) -> Result<Value, Error> {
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
            list::render(view.chunks)
                .into_iter()
                .map(|item| match identity {
                    Identity::Value => Ok(item.value.clone()),
                    Identity::Id => shown(item, None, declared),
                })
                .collect::<Result<Vec<_>, Error>>()
                .map(Value::Array)
        }
        Kind::Tree(declared) => {
            identity(declared)?;
            tree::render(view.chunks, view.ids)?
                .iter()
                .map(|node| shown(node.item, node.parent, declared))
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

/// How a list's or tree's items of `item` are told apart: an object item by its `_id`, a plain
/// value by value and occurrence (docs/spec/fields/kinds.yaml, Values). An object item's declared
/// keys are counts, sets, cells and maps of those, which it holds as its own keyed entries
/// (docs/spec/fields/merge.yaml, Holds); a sequence kind nested in an item the chunk core keys
/// none of.
fn identity(item: &Kind) -> Result<Identity, Error> {
    match item {
        Kind::Value => Ok(Identity::Value),
        Kind::Map(fields) if fields.iter().all(|(_, inner)| entries(inner)) => Ok(Identity::Id),
        _ => Err(Error::mismatch(
            "a sequence kind nested in a list item or tree node: the chunk core keys none",
        )),
    }
}

/// Whether a declared key of `kind` is held as keyed entries alone.
fn entries(kind: &Kind) -> bool {
    match kind {
        Kind::Count | Kind::Set | Kind::Cell => true,
        Kind::Map(fields) => fields.iter().all(|(_, inner)| entries(inner)),
        Kind::Text | Kind::Rich | Kind::List(_) | Kind::Tree(_) | Kind::Value => false,
    }
}

/// An object item as it renders: its plain keys, its declared keys as its entries render them
/// under `declared`, its `_id`, and a node's `parent`.
fn shown(item: &Item, parent: Option<ItemId>, declared: &Kind) -> Result<Value, Error> {
    let Value::Object(fields) = &item.value else {
        return Err(Error::mismatch(
            "an object list's item that is not an object",
        ));
    };
    let mut out = fields.clone();
    if let Some(keyed) = &item.keyed
        && let Value::Object(nested) = super::keyed::render(declared, &[&**keyed])?
    {
        for (key, value) in nested.iter() {
            out.insert(key, value.clone());
        }
    }
    out.insert("_id", Value::String(item.id.text()));
    if let Some(parent) = parent {
        out.insert("parent", Value::String(parent.text()));
    }
    Ok(Value::Object(out))
}

/// The first index the writer dictionary never gives: a device holds its session's members at it
/// and above (`crates/storage/src/held/session.rs`), so an `_id` naming one is never kept
/// (docs/spec/fields/merge.yaml, Born). `packages/embedded/src/sequence/chunk/key.ts`
/// (`DICTIONARY`) is the same.
pub const DICTIONARY: u32 = 1 << 31;

/// docs/spec/fields/log.yaml, Paged: the most bytes a chunk spells past what it holds (its
/// segments, marks and text's length), a list's or tree's item past its value's Convex size (its id
/// and key) and an index entry, as `bench/oracle` `carry` measured each (2026-11-30).
const SPELLED_CHUNK: usize = 16;
const SPELLED_ITEM: usize = 6;
const SPELLED_ENTRY: usize = 16;

/// docs/spec/runtime/limits/transactions.yaml, Replay: the documents past its control a field of
/// `kind` holding `value` takes once a fold writes it whole, as a hold's start does, each once
/// (docs/spec/fields/log.yaml, Started): a container's first chunk, and a list's or tree's index;
/// and past `bound`, each chunk a re-key cuts from them and its map, which halves a chunk until each
/// part is within `bound` (so its pieces are the least power of two that holds its Convex size),
/// and each index chunk and keyed container's entry chunk a split cuts, which halves alike and
/// writes no map. A re-key halves a text by its chars, not its bytes, so a text's part is counted
/// as though each of its chars were as wide as its widest, which no cut of it exceeds.
/// `packages/embedded/src/sequence/chunk/fold.ts` (`Fold.documents`) is the same.
#[must_use]
pub fn documents(kind: &Kind, value: &Value, bound: &Bound) -> usize {
    let pieces = |bytes: usize| {
        let mut parts = 1_usize;
        while bytes.div_ceil(parts) + SPELLED_CHUNK > bound.bytes {
            parts *= 2;
        }
        parts
    };
    let cuts = |text: &str, bytes: usize| {
        let chars = text.chars().count();
        let widest = text.chars().map(char::len_utf8).max().unwrap_or_default();
        let spelled = bytes.saturating_sub(text.len()) + SPELLED_CHUNK;
        let mut parts = 1_usize;
        while chars.div_ceil(parts) * widest + spelled > bound.bytes
            || chars.div_ceil(parts) > bound.chars
        {
            parts *= 2;
        }
        parts
    };
    let mut documents = 0;
    let mut nested = 0;
    let mut keyed = 0;
    for address in addresses(kind) {
        let at = if address.is_empty() {
            Some(value)
        } else {
            reached(value, &address)
        };
        let bytes = at.map_or_default(Value::size);
        match kind_at(kind, &address).and_then(Content::of) {
            Ok(Content::Text | Content::Marks) => {
                let parts = match at {
                    Some(Value::String(text)) => cuts(text, bytes),
                    _ => pieces(bytes),
                };
                documents += 1 + 2 * (parts - 1);
            }
            Ok(Content::List | Content::Tree) => {
                let items = match at {
                    Some(Value::Array(items)) => items.len(),
                    _ => 0,
                };
                documents += 2
                    + 2 * (pieces(bytes + items * SPELLED_ITEM) - 1)
                    + (pieces(items * SPELLED_ENTRY) - 1);
            }
            Ok(Content::Keyed) => {
                keyed = bytes;
                documents += 1;
                continue;
            }
            Err(_) => continue,
        }
        if !address.is_empty() {
            nested += bytes;
        }
    }
    documents + pieces(keyed.saturating_sub(nested)) - 1
}

/// docs/spec/runtime/limits/transactions.yaml, Replay: the bytes a fold writing a field of `kind`
/// holding `value` whole writes into the documents [`documents`] counts, past each one's framing:
/// a container's content at its Convex size and a chunk's spelling, a list's or tree's items each
/// spelled with its id and key and its index entry, and a keyed container's own content past the
/// containers nested in it: the most a hold of it writes, which the device holds back, the
/// deployment measuring what its hold writes instead (`packages/embedded/src/server/folds.ts`).
#[must_use]
pub fn bytes(kind: &Kind, value: &Value) -> usize {
    let mut bytes = 0;
    let mut nested = 0;
    let mut keyed = None;
    for address in addresses(kind) {
        let at = if address.is_empty() {
            Some(value)
        } else {
            reached(value, &address)
        };
        let size = at.map_or_default(Value::size);
        match kind_at(kind, &address).and_then(Content::of) {
            Ok(Content::Text | Content::Marks) => bytes += size + SPELLED_CHUNK,
            Ok(Content::List | Content::Tree) => {
                let items = match at {
                    Some(Value::Array(items)) => items.len(),
                    _ => 0,
                };
                bytes += size + items * (SPELLED_ITEM + SPELLED_ENTRY) + 2 * SPELLED_CHUNK;
            }
            Ok(Content::Keyed) => {
                keyed = Some(size);
                continue;
            }
            Err(_) => continue,
        }
        if !address.is_empty() {
            nested += size;
        }
    }
    bytes + keyed.map_or_default(|keyed| keyed.saturating_sub(nested) + SPELLED_CHUNK)
}

/// docs/spec/fields/merge.yaml, Born: the index a first state of `kind` adopts `value` under,
/// past every one an item of its lists and trees names by `_id` below the last index under
/// [`DICTIONARY`], so no id the adoption or a later writer mints meets one it keeps
/// ([`list::keeps`]) and the adoption itself stays under [`DICTIONARY`]; 0 where it names none.
/// `packages/embedded/src/sequence/chunk/fold.ts` (`Fold.reserve`) is the same.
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

/// The ops that take a field of `kind`, its containers as `views` holds them, to `written`,
/// minted under `author`'s `counter`, its places carrying the author's writer's tie, one entry a
/// container they change. `born`, a first state's adoption under the index [`reserve`] gives: each
/// new list or tree item naming an `_id` keeps it (docs/spec/fields/merge.yaml, Born).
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
        let ops = ops_of(inner, &view, now, author, counter, born)?;
        if !ops.is_empty() {
            out.push(Edited { address, ops });
        }
    }
    Ok(out)
}

/// One container's ops (docs/spec/fields/kinds.yaml, Diff): a text's window deleted and
/// inserted, a rich text's then its marks, a list's and a tree's by `_id` or value, a keyed
/// container's by key.
fn ops_of(
    kind: &Kind,
    view: &View<'_>,
    written: &Value,
    author: (super::key::Author, super::key::Tie),
    counter: &mut i64,
    born: bool,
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
                &marks::shown(view.chunks, view.values)?,
                &frame,
                &marks,
            ));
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
                born,
            )
        }
        Kind::Tree(item) => {
            identity(item)?;
            let written = items(written, "a tree's value is an array")?;
            tree::diff(
                view.chunks,
                view.ids,
                (written, item),
                author,
                counter,
                view.router,
                born,
            )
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

/// The id an object item of a write names by its `_id` among those `held` holds, none for a new
/// one.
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

/// A text's diff and its frame: the chars between the common prefix and suffix deleted, and
/// `written`'s middle inserted between the two.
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

/// The chars and bytes `view` and `written` share from their start, compared byte-wise a segment
/// at a time against `written`, backed off to a char boundary: equal bytes up to a boundary are
/// equal chars, and nothing renders the view or collects either text.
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

/// The chars and bytes `view` and `written` share at their end, at most `most` chars, compared as
/// [`common_prefix`] compares from the end.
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
