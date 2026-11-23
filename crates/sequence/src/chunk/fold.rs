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

use rustc_hash::{FxHashMap, FxHashSet};
use value::{Object, Value};

use crate::error::Error;

use super::codec::{Chunk, Patch};
use super::directory::Seats;
use super::items::{Hung, Ids, Index, Item, ItemId, Items, Kept, Node, Placed, Shelf, Then};
use super::key::{El, Inc, Key, Run, author, resolve};
use super::keyed::{Directory, Edit, Slots, Stood};
use super::list::{self, Identity};
use super::map::{Map, Maps, Moved};
use super::marks::{self, Frame, Marks, Shown, Stretch};
use super::mint::{Minted, mint};
use super::op::Op;
use super::pages::Pages;
use super::router::{Entry, Router};
use super::text::{Seg, Span, Text, count};
use super::tree;
use crate::schema::Kind;

mod keyed;
mod nodes;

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
fn too_deep(deepest: usize, levels: usize) -> Error {
    Error::limit(format!(
        "a tree's node {deepest} levels deep, past its {levels}"
    ))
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
/// them, the window a diff reads), a tree's index chunks, and a keyed container's entry chunks in
/// directory order.
#[derive(Clone, Copy)]
pub struct View<'a> {
    pub router: &'a Router,
    pub chunks: &'a [&'a Chunk],
    pub ids: &'a [&'a Ids],
    pub slots: &'a [&'a Slots],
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
}

impl Seen<'_> {
    #[must_use]
    pub fn view(&self) -> View<'_> {
        View {
            router: self.router,
            chunks: &self.chunks,
            ids: &self.ids,
            slots: &self.slots,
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

/// The names of keyed chunks that ops touched, by their exact bytes, kept in one buffer: a name
/// is a range of it, so a record's names cost no block of their own.
#[derive(Debug, Default)]
pub struct Names {
    bytes: Vec<u8>,
    spans: Vec<(usize, usize, Touch)>,
}

impl Names {
    pub fn clear(&mut self) {
        self.bytes.clear();
        self.spans.clear();
    }

    /// Where the next name pushed stands.
    #[must_use]
    pub fn end(&self) -> usize {
        self.spans.len()
    }

    /// The names at `range`, each with how it was touched.
    pub fn of(&self, range: std::ops::Range<usize>) -> impl Iterator<Item = (&[u8], Touch)> {
        self.spans
            .get(range)
            .unwrap_or_default()
            .iter()
            .map(|(start, end, touch)| (self.bytes.get(*start..*end).unwrap_or_default(), *touch))
    }

    fn push(&mut self, name: &[u8], touch: Touch) {
        let start = self.bytes.len();
        self.bytes.extend_from_slice(name);
        self.spans.push((start, self.bytes.len(), touch));
    }

    /// The names from `from` on, each once for each way it was touched.
    fn dedup(&mut self, from: usize) {
        let bytes = &self.bytes;
        let Some(tail) = self.spans.get_mut(from..) else {
            return;
        };
        tail.sort_unstable_by(|(a, b, left), (c, d, right)| {
            bytes
                .get(*a..*b)
                .cmp(&bytes.get(*c..*d))
                .then(left.cmp(right))
        });
        let mut kept = from;
        for at in from..self.spans.len() {
            let same = kept > from
                && matches!(
                    (self.spans.get(kept - 1), self.spans.get(at)),
                    (Some((a, b, left)), Some((c, d, right)))
                        if left == right && self.bytes.get(*a..*b) == self.bytes.get(*c..*d)
                );
            if !same && let Some(span) = self.spans.get(at).copied() {
                if let Some(slot) = self.spans.get_mut(kept) {
                    *slot = span;
                }
                kept += 1;
            }
        }
        self.spans.truncate(kept);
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
    /// The chars and items its ahead ops kept for an insert or a put not folded yet, and those
    /// its inserts and puts met (docs/spec/sync/peers.yaml, Ahead).
    pub kept: usize,
    pub met: usize,
}

/// An item as a fold holds it: its key, its value and a tree node's parent.
#[derive(Clone, Debug, PartialEq)]
pub struct Standing {
    pub key: Span,
    pub item: Item,
    pub parent: Option<ItemId>,
}

/// What takes a journaled record back: a text's chunks, a keyed container's steps.
#[derive(Default)]
pub struct Returned {
    pub chunks: Vec<Chunk>,
    pub steps: Vec<Vec<Stood>>,
}

/// What a record of a tree changed, as it stood before, so a record past Depth is put back whole:
/// each change of a chunk in order, and each item's entry and what was kept for it before the
/// record first changed them, by the index chunk that holds them.
#[derive(Default)]
struct Journal {
    patches: Vec<Patch>,
    /// A text's chunks as they stood before the record first changed each.
    chunks: FxHashMap<Inc, Chunk>,
    /// A keyed container's entries each op replaced or removed, as they stood, an op to a step.
    stood: Vec<Vec<Stood>>,
    entries: Vec<(Inc, ItemId, Option<Placed>, Option<Kept>)>,
    named: FxHashSet<ItemId>,
    changed: Vec<Inc>,
    kept: usize,
    met: usize,
}

pub struct Fold<'a> {
    content: Content,
    router: Router,
    maps: &'a Maps,
    reader: &'a mut dyn Chunks,
    held: FxHashMap<Inc, Chunk>,
    touched: Vec<Inc>,
    translated: FxHashSet<Inc>,
    reads: usize,
    walked: usize,
    index: Index,
    ids: FxHashMap<Inc, Ids>,
    shelved: Vec<Inc>,
    /// The index chunks an op or a re-key changed: the only ones the fold writes again.
    changed: FxHashSet<Inc>,
    documents: usize,
    parts: [usize; 3],
    /// A tree's levels (docs/spec/runtime/limits/fields.yaml, Depth), and the record it folds.
    levels: usize,
    journal: Option<Journal>,
    cycles: usize,
    climbed: usize,
    /// A keyed container's kind, its directory, the chunks the fold read in the order it read them
    /// and those an op changed.
    kind: Kind,
    directory: Directory,
    slots: FxHashMap<Inc, Slots>,
    filed: Vec<Inc>,
    restocked: FxHashSet<Inc>,
    /// What [`Fold::view`] read that no op has: a later op takes it from here, never read twice,
    /// and the fold writes it again only once an op has.
    seen: FxHashMap<Inc, Chunk>,
    seen_ids: FxHashMap<Inc, Ids>,
    seen_slots: FxHashMap<Inc, Slots>,
    /// What the ops read since [`Fold::traced`] last took it, when the fold was made
    /// [`Fold::tracing`].
    trace: Option<FxHashSet<Doc>>,
    /// The names the ops touched since [`Fold::traced`] last took them, when the fold was made
    /// [`Fold::tracing`].
    named: Names,
    marked: usize,
    kept: usize,
    met: usize,
    /// A tree's nodes a put placed under the parent an ahead move named, for its record's Depth.
    arrived: Vec<ItemId>,
    #[cfg(feature = "bench")]
    acyclic: bool,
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
            held: FxHashMap::default(),
            touched: Vec::new(),
            translated: FxHashSet::default(),
            reads: 0,
            walked: 0,
            index: Index::default(),
            ids: FxHashMap::default(),
            shelved: Vec::new(),
            changed: FxHashSet::default(),
            documents: 0,
            parts: [0; 3],
            levels: 0,
            journal: None,
            cycles: 0,
            climbed: 0,
            kind: Kind::Cell,
            directory: Directory::default(),
            slots: FxHashMap::default(),
            filed: Vec::new(),
            restocked: FxHashSet::default(),
            seen: FxHashMap::default(),
            seen_ids: FxHashMap::default(),
            seen_slots: FxHashMap::default(),
            trace: None,
            named: Names::default(),
            marked: 0,
            kept: 0,
            met: 0,
            arrived: Vec::new(),
            #[cfg(feature = "bench")]
            acyclic: true,
        }
    }

    /// The fold of a keyed container of `kind`, finding its entries through `directory`.
    #[must_use]
    pub fn keyed(mut self, directory: Directory, kind: Kind) -> Self {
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

    /// The fold that answers, after each record, the documents it read ([`Fold::traced`]).
    #[must_use]
    pub fn tracing(mut self, names: Names) -> Self {
        self.trace = Some(FxHashSet::default());
        self.marked = names.end();
        self.named = names;
        self
    }

    /// The chunks, index entries and keyed chunks the ops read since the last call: every
    /// document a later fold of them over the same documents reads, so one whose document
    /// changes under them is folded again. An index chunk is named by the entries read of it:
    /// a split of it moves no entry.
    pub fn traced(&mut self) -> (FxHashSet<Doc>, std::ops::Range<usize>) {
        let from = self.marked;
        self.named.dedup(from);
        self.marked = self.named.end();
        let docs = self
            .trace
            .as_mut()
            .map_or_else(FxHashSet::default, std::mem::take);
        (docs, from..self.marked)
    }

    /// The names the traced records touched, [`Fold::traced`] having answered where each
    /// record's stand.
    pub fn take_names(&mut self) -> Names {
        self.marked = 0;
        std::mem::take(&mut self.named)
    }

    fn trace(&mut self, doc: Doc) {
        if let Some(trace) = self.trace.as_mut() {
            trace.insert(doc);
        }
    }

    /// `name`, as an op touched it; copied only by a fold that traces.
    fn trace_name(&mut self, name: &[u8], touch: Touch) {
        if self.trace.is_some() {
            self.named.push(name, touch);
        }
    }

    /// The fold of a tree of at most `levels` levels.
    #[must_use]
    pub const fn levels(mut self, levels: usize) -> Self {
        self.levels = levels;
        self
    }

    /// The fold of a tree without the cycle rule: the control that shows the tree search sees
    /// what the rule prevents.
    #[cfg(feature = "bench")]
    #[must_use]
    pub const fn cyclic(mut self) -> Self {
        self.acyclic = false;
        self
    }

    #[must_use]
    pub const fn router(&self) -> &Router {
        &self.router
    }

    /// A chunk of the container, read once a fold.
    /// The container as the fold holds it now, before [`Fold::finish`]: its router, its chunks in
    /// router order, a tree's index chunks and a keyed container's chunks in directory order, each
    /// the fold's own copy where an op has reached it, a tree's record past Depth put back
    /// (docs/spec/runtime/limits/fields.yaml, Depth). Each chunk is read once a fold.
    pub fn view(&mut self) -> Result<Seen<'_>, Error> {
        for entry in self.router.entries() {
            if !self.held.contains_key(&entry.inc) && !self.seen.contains_key(&entry.inc) {
                self.reads += 1;
                self.seen.insert(entry.inc, self.reader.read(entry.inc)?);
            }
        }
        let indexed = matches!(self.content, Content::List | Content::Tree);
        let shelves = if indexed { self.index.shelves() } else { &[] };
        for shelf in shelves {
            if !self.ids.contains_key(&shelf.number) && !self.seen_ids.contains_key(&shelf.number) {
                self.reads += 1;
                self.seen_ids
                    .insert(shelf.number, self.reader.ids(shelf.number)?);
            }
        }
        let filed = if self.content == Content::Keyed {
            self.directory.shelves()
        } else {
            &[]
        };
        for shelf in filed {
            if !self.slots.contains_key(&shelf.number)
                && !self.seen_slots.contains_key(&shelf.number)
            {
                self.reads += 1;
                self.seen_slots
                    .insert(shelf.number, self.reader.slots(shelf.number)?);
            }
        }
        let unseen = || Error::mismatch("a chunk the fold's view read");
        Ok(Seen {
            router: &self.router,
            chunks: self
                .router
                .entries()
                .iter()
                .map(|entry| {
                    self.held
                        .get(&entry.inc)
                        .or_else(|| self.seen.get(&entry.inc))
                        .ok_or_else(unseen)
                })
                .collect::<Result<_, _>>()?,
            ids: shelves
                .iter()
                .map(|shelf| {
                    self.ids
                        .get(&shelf.number)
                        .or_else(|| self.seen_ids.get(&shelf.number))
                        .ok_or_else(unseen)
                })
                .collect::<Result<_, _>>()?,
            slots: filed
                .iter()
                .map(|shelf| {
                    self.slots
                        .get(&shelf.number)
                        .or_else(|| self.seen_slots.get(&shelf.number))
                        .ok_or_else(unseen)
                })
                .collect::<Result<_, _>>()?,
        })
    }

    pub fn chunk(&mut self, inc: Inc) -> Result<&mut Chunk, Error> {
        self.load(inc)?;
        self.held
            .get_mut(&inc)
            .ok_or_else(|| Error::mismatch("a chunk the fold read"))
    }

    fn load(&mut self, inc: Inc) -> Result<(), Error> {
        self.trace(Doc::Chunk(inc));
        if !self.held.contains_key(&inc) {
            self.router.rank(inc)?;
            let chunk = if let Some(chunk) = self.seen.remove(&inc) {
                chunk
            } else {
                self.reads += 1;
                self.reader.read(inc)?
            };
            self.held.insert(inc, chunk);
            self.touched.push(inc);
        }
        Ok(())
    }

    fn held(&mut self, run: &[El]) -> Result<&mut Chunk, Error> {
        let inc = inc_of(run)?;
        self.load(inc)?;
        self.held
            .get_mut(&inc)
            .ok_or_else(|| Error::mismatch("a chunk the fold read"))
    }

    /// A span of a record by a call whose table `names` gives each place its index, in the keys of the standing
    /// incarnations.
    pub fn current(&mut self, span: &Span, names: &[u32]) -> Result<Vec<Span>, Error> {
        let span = Span {
            run: resolve(&span.run, names)?,
            off: span.off,
            len: span.len,
        };
        self.maps.current(&span, u32::MAX, &mut self.translated)
    }

    /// One record by a call whose table `names` gives each place its index, in commit order. One that writes an entry past
    /// [`ENTRY`] folds nothing and is answered as its refusal. A tree's record folds all or
    /// nothing: one that leaves a node it placed past the tree's levels is put back whole and
    /// answered as its refusal (docs/spec/runtime/limits/fields.yaml, Depth).
    pub fn record(&mut self, ops: &[Op], names: &[u32]) -> Result<Option<Error>, Error> {
        if let Some(over) = oversized(ops) {
            return Ok(Some(over));
        }
        if self.content != Content::Tree {
            for op in ops {
                self.step(op, names)?;
            }
            return Ok(None);
        }
        self.journal = Some(Journal {
            kept: self.kept,
            met: self.met,
            ..Journal::default()
        });
        let mut placed = Vec::new();
        for op in ops {
            self.node(op, names, &mut placed)?;
        }
        let deepest = self.deepest(&placed)?;
        let journal = self.journal.take().unwrap_or_default();
        if deepest <= self.levels {
            return Ok(None);
        }
        for patch in journal.patches.into_iter().rev() {
            self.held
                .get_mut(&patch.inc())
                .ok_or_else(unread)?
                .revert(patch)?;
        }
        for (number, id, placed, kept) in journal.entries {
            let ids = self.ids.get_mut(&number).ok_or_else(unread)?;
            match placed {
                Some(placed) => ids.set(placed),
                None => ids.remove(&id),
            }
            match kept {
                Some(kept) => ids.keep(kept),
                None => drop(ids.met(&id)),
            }
        }
        self.kept = journal.kept;
        self.met = journal.met;
        for number in journal.changed {
            self.changed.remove(&number);
        }
        Ok(Some(too_deep(deepest, self.levels)))
    }

    /// One record of a text or keyed container folded as [`Fold::record`] folds it, answered
    /// beside its refusal with what takes it back over the record: each text chunk the record
    /// changed as it stood before it, each keyed op's replaced or removed entries as they stood.
    pub fn journaled(
        &mut self,
        ops: &[Op],
        names: &[u32],
    ) -> Result<(Option<Error>, Returned), Error> {
        self.journal = Some(Journal::default());
        let refused = self.record(ops, names);
        let journal = self.journal.take().unwrap_or_default();
        Ok((
            refused?,
            Returned {
                chunks: journal.chunks.into_values().collect(),
                steps: journal.stood,
            },
        ))
    }

    /// The text chunk `run` names as it stands, kept once a record while one is journaled.
    fn journal_chunk(&mut self, run: &[El]) -> Result<(), Error> {
        let Some(journal) = self.journal.as_mut() else {
            return Ok(());
        };
        let inc = inc_of(run)?;
        if let (std::collections::hash_map::Entry::Vacant(entry), Some(chunk)) =
            (journal.chunks.entry(inc), self.held.get(&inc))
        {
            entry.insert(chunk.clone());
        }
        Ok(())
    }

    /// `id`'s item as the fold holds it now, and what it keeps for the item's put: what takes a
    /// list or a tree back over a record that moved it (docs/spec/sync/peers.yaml, Placed).
    pub fn found(&mut self, id: &ItemId) -> Result<(Option<Standing>, Option<Kept>), Error> {
        let mut docs = FxHashSet::default();
        let ids = self.shelf(id, &mut docs)?;
        let kept = ids.awaits(id).cloned();
        let parent = ids
            .get(id)
            .and_then(|placed| placed.node.as_ref())
            .and_then(|node| node.parent);
        let Some(key) = self.locate(id, &mut docs)? else {
            return Ok((None, kept));
        };
        let chunk = self.held.get_mut(&inc_of(&key.run)?).ok_or_else(unread)?;
        let item = chunk
            .item(&self.router, &key, None)?
            .map(|item| item.clone());
        Ok((item.map(|item| Standing { key, item, parent }), kept))
    }

    /// Whether the fold holds `id`'s item, and what it keeps for the item's put: [`Fold::found`]
    /// without the item's copy.
    pub fn present(&mut self, id: &ItemId) -> Result<(bool, Option<Kept>), Error> {
        let mut docs = FxHashSet::default();
        let kept = self.shelf(id, &mut docs)?.awaits(id).cloned();
        let here = self.locate(id, &mut docs)?.is_some();
        Ok((here, kept))
    }

    /// One op of a record by a call whose table `names` gives each place its index, in commit order; a tree's folds by its
    /// record.
    pub fn step(&mut self, op: &Op, names: &[u32]) -> Result<(), Error> {
        if self.content == Content::List {
            return self.list(op, names);
        }
        if self.content == Content::Keyed {
            return self.entry_op(op);
        }
        if self.content == Content::Tree {
            return Err(Error::mismatch("a tree's op folded outside its record"));
        }
        if !matches!(self.content, Content::Text | Content::Marks) {
            return Err(unbuilt(self.content));
        }
        match op {
            Op::Insert { spans, text } => {
                let mut rest = text.as_str();
                for span in spans {
                    let cut = super::text::byte(rest, span.len);
                    let (head, tail) = rest.split_at(cut);
                    rest = tail;
                    let mut from = head;
                    for piece in self.current(span, names)? {
                        let cut = super::text::byte(from, piece.len);
                        let (part, after) = from.split_at(cut);
                        from = after;
                        self.held(&piece.run)?;
                        self.journal_chunk(&piece.run)?;
                        let chunk = self.held.get_mut(&inc_of(&piece.run)?);
                        let seg = Seg::new(piece.run, piece.off, part.to_owned());
                        if let Some(chunk) = chunk {
                            let ahead = chunk.ahead.chars();
                            chunk.place(&self.router, seg)?;
                            self.met += ahead - chunk.ahead.chars();
                        }
                    }
                }
                Ok(())
            }
            Op::Delete { spans } => {
                for span in spans {
                    for piece in self.current(span, names)? {
                        self.held(&piece.run)?;
                        self.journal_chunk(&piece.run)?;
                        if let Some(chunk) = self.held.get_mut(&inc_of(&piece.run)?) {
                            self.walked += chunk.strike(&self.router, &piece)?;
                        }
                    }
                }
                Ok(())
            }
            Op::Mark { key, value, spans } => {
                if self.content != Content::Marks {
                    return Err(unmarked());
                }
                for span in spans {
                    for piece in self.current(span, names)? {
                        self.held(&piece.run)?;
                        self.journal_chunk(&piece.run)?;
                        if let Some(chunk) = self.held.get_mut(&inc_of(&piece.run)?) {
                            self.walked +=
                                chunk.paint(&self.router, &piece, key, value.as_ref())?;
                        }
                    }
                }
                Ok(())
            }
            Op::Ahead(inner) => {
                let Op::Delete { spans } = &**inner else {
                    return Err(unkinded(self.content));
                };
                for span in spans {
                    let writer = author(&resolve(&span.run, names)?);
                    for piece in self.current(span, names)? {
                        self.held(&piece.run)?;
                        self.journal_chunk(&piece.run)?;
                        let Some(chunk) = self.held.get_mut(&inc_of(&piece.run)?) else {
                            continue;
                        };
                        // A piece the maps gave a re-key's own run was held at that re-key.
                        if writer.is_none() || author(&piece.run) != writer {
                            self.walked += chunk.strike(&self.router, &piece)?;
                            continue;
                        }
                        let (walked, kept) = chunk.defer(&self.router, &piece)?;
                        self.walked += walked;
                        self.kept += kept;
                    }
                }
                Ok(())
            }
            Op::Put { .. }
            | Op::Drop { .. }
            | Op::Move { .. }
            | Op::Set { .. }
            | Op::Nest { .. }
            | Op::Hang { .. }
            | Op::Keyed { .. } => Err(unkinded(self.content)),
        }
    }

    /// What an ahead drop or move keeps of an item the container does not hold, in the index
    /// chunk its id routes to: a drop kept already stands over a move, a later move replaces one.
    pub(super) fn keep(
        &mut self,
        id: &ItemId,
        then: Then,
        docs: &mut FxHashSet<Doc>,
    ) -> Result<(), Error> {
        let ids = self.entry(id, docs)?;
        let had = ids.awaits(id).map(|kept| kept.then == Then::Drop);
        if had == Some(true) {
            return Ok(());
        }
        ids.keep(Kept { id: *id, then });
        self.kept += usize::from(had.is_none());
        Ok(())
    }

    /// An ahead move of an item the container does not hold, kept at the key `span` names now,
    /// under `parent` for a tree's.
    pub(super) fn keep_move(
        &mut self,
        id: &ItemId,
        span: &Span,
        parent: Hung,
        names: &[u32],
        docs: &mut FxHashSet<Doc>,
    ) -> Result<(), Error> {
        let mut to = self.translate(span, names, docs)?;
        let (Some(to), true) = (to.pop(), to.is_empty()) else {
            return Err(unkeyed());
        };
        self.keep(
            id,
            Then::Move {
                run: to.run,
                off: to.off,
                parent,
            },
            docs,
        )
    }

    /// A span of a record by a call whose table `names` gives each place its index in the standing keys, each map it went
    /// through named in `docs`.
    fn translate(
        &mut self,
        span: &Span,
        names: &[u32],
        docs: &mut FxHashSet<Doc>,
    ) -> Result<Vec<Span>, Error> {
        let span = Span {
            run: resolve(&span.run, names)?,
            off: span.off,
            len: span.len,
        };
        let mut read = FxHashSet::default();
        let pieces = self.maps.current(&span, u32::MAX, &mut read)?;
        for inc in read {
            docs.insert(Doc::Map(inc));
            self.translated.insert(inc);
        }
        Ok(pieces)
    }

    /// The index chunk that holds `id`'s entry, read once a fold, marked to be written again.
    fn entry(&mut self, id: &ItemId, docs: &mut FxHashSet<Doc>) -> Result<&mut Ids, Error> {
        let number = self.index.find(id)?;
        if self.changed.insert(number)
            && let Some(journal) = self.journal.as_mut()
        {
            journal.changed.push(number);
        }
        self.shelf(id, docs)?;
        self.trace(Doc::Item(*id));
        let ids = self
            .ids
            .get_mut(&number)
            .ok_or_else(|| Error::mismatch("an index chunk the fold read"))?;
        if let Some(journal) = self.journal.as_mut()
            && journal.named.insert(*id)
        {
            journal
                .entries
                .push((number, *id, ids.get(id).cloned(), ids.awaits(id).cloned()));
        }
        Ok(ids)
    }

    fn shelf(&mut self, id: &ItemId, docs: &mut FxHashSet<Doc>) -> Result<&mut Ids, Error> {
        let number = self.index.find(id)?;
        docs.insert(Doc::Ids(number));
        self.trace(Doc::Entry(*id));
        if !self.ids.contains_key(&number) {
            let ids = if let Some(ids) = self.seen_ids.remove(&number) {
                ids
            } else {
                self.reads += 1;
                self.reader.ids(number)?
            };
            self.ids.insert(number, ids);
            self.shelved.push(number);
        }
        self.ids
            .get_mut(&number)
            .ok_or_else(|| Error::mismatch("an index chunk the fold read"))
    }

    /// The key `id`'s item stands at, its chunk read; none when the list does not hold it. An
    /// entry a re-key left behind is written again at the key it translated to, so no op
    /// translates it twice.
    fn locate(&mut self, id: &ItemId, docs: &mut FxHashSet<Doc>) -> Result<Option<Span>, Error> {
        let Some(placed) = self.shelf(id, docs)?.get(id).cloned() else {
            return Ok(None);
        };
        let span = Span {
            run: Run::clone(&placed.run),
            off: placed.off,
            len: 1,
        };
        let mut pieces = self.translate(&span, &[], docs)?;
        let (Some(key), true) = (pieces.pop(), pieces.is_empty()) else {
            return Err(unkeyed());
        };
        if key.run != placed.run || key.off != placed.off {
            self.entry(id, docs)?.set(Placed {
                id: *id,
                run: Run::clone(&key.run),
                off: key.off,
                node: placed.node,
            });
        }
        let inc = inc_of(&key.run)?;
        docs.insert(Doc::Chunk(inc));
        self.load(inc)?;
        Ok(Some(key))
    }

    /// A list's move: the item to the one key `span` names, when the list holds it and no item
    /// stands there; its entry keeps its node. Answers whether it moved. The key is translated
    /// only for an item the list holds, so a move of one another writer dropped reads no map.
    fn moved(
        &mut self,
        id: &ItemId,
        span: &Span,
        names: &[u32],
        docs: &mut FxHashSet<Doc>,
    ) -> Result<bool, Error> {
        if let Some(key) = self.locate(id, docs)? {
            let mut to = self.translate(span, names, docs)?;
            let (Some(to), true) = (to.pop(), to.is_empty()) else {
                return Err(unkeyed());
            };
            let into = inc_of(&to.run)?;
            docs.insert(Doc::Chunk(into));
            self.load(into)?;
            let held = self.held.get(&into).ok_or_else(unread)?;
            if held.text.held(&self.router, &to)?.pieces.is_empty() {
                let from = self.held.get_mut(&inc_of(&key.run)?).ok_or_else(unread)?;
                let journal = self.journal.as_mut().map(|journal| &mut journal.patches);
                if let Some(item) = from.take(&self.router, &key, journal)? {
                    let keys = Seg {
                        run: Run::clone(&to.run),
                        off: to.off,
                        len: 1,
                        text: String::new(),
                    };
                    let chunk = self.held.get_mut(&into).ok_or_else(unread)?;
                    let journal = self.journal.as_mut().map(|journal| &mut journal.patches);
                    chunk.put(&self.router, keys, vec![item], journal)?;
                    let ids = self.entry(id, docs)?;
                    let node = ids.get(id).and_then(|placed| placed.node.clone());
                    ids.set(Placed {
                        id: *id,
                        run: to.run,
                        off: to.off,
                        node,
                    });
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// Items at the keys `spans` name, one an item, each entry holding `node`: the ids placed,
    /// none where an item stands already, wherever a later move took it
    /// (docs/spec/sync/peers.yaml, Once). An item an ahead drop named is not placed, and one an
    /// ahead move named is placed where [`Self::arrive`] finds; either way what was kept is met
    /// (docs/spec/sync/peers.yaml, Ahead).
    fn put(
        &mut self,
        spans: &[Span],
        items: &[Item],
        names: &[u32],
        node: Option<&Node>,
        docs: &mut FxHashSet<Doc>,
    ) -> Result<Vec<ItemId>, Error> {
        let mut out = Vec::new();
        let mut items = items.iter();
        for span in spans {
            for piece in self.translate(span, names, docs)? {
                let mut batch: Vec<Item> = Vec::with_capacity(piece.len);
                let mut start = 0;
                for at in 0..piece.len {
                    let item = items
                        .next()
                        .ok_or_else(|| Error::mismatch("a put's items as many as its keys"))?;
                    let item = Item {
                        id: item.id.resolved(names)?,
                        value: item.value.clone(),
                    };
                    let entries = self.shelf(&item.id, docs)?;
                    let stands = entries.get(&item.id).is_some();
                    let kept = if stands {
                        None
                    } else {
                        entries.awaits(&item.id).cloned()
                    };
                    if !stands && kept.is_none() {
                        batch.push(item);
                        continue;
                    }
                    let run = std::mem::take(&mut batch);
                    self.seat(
                        &piece.run,
                        piece.off + count(start),
                        run,
                        node,
                        docs,
                        &mut out,
                    )?;
                    start = at + 1;
                    let Some(kept) = kept else {
                        continue;
                    };
                    self.entry(&kept.id, docs)?.met(&kept.id);
                    self.met += 1;
                    if let Then::Move { run, off, parent } = kept.then {
                        let home = (&piece.run, piece.off + count(at));
                        self.arrive(item, (run, off), parent, home, node, docs, &mut out)?;
                    }
                }
                self.seat(
                    &piece.run,
                    piece.off + count(start),
                    batch,
                    node,
                    docs,
                    &mut out,
                )?;
            }
        }
        Ok(out)
    }

    /// `items` at consecutive keys of `run` from `off`, in the parts [`Text::cut`] makes, their
    /// entries holding `node`; none where an item stands already. Answers whether it placed any.
    fn seat(
        &mut self,
        run: &Run,
        off: i64,
        items: Vec<Item>,
        node: Option<&Node>,
        docs: &mut FxHashSet<Doc>,
        out: &mut Vec<ItemId>,
    ) -> Result<bool, Error> {
        if items.is_empty() {
            return Ok(false);
        }
        let inc = inc_of(run)?;
        docs.insert(Doc::Chunk(inc));
        self.load(inc)?;
        let mut rest = Some(Seg {
            run: Run::clone(run),
            off,
            len: items.len(),
            text: String::new(),
        });
        let mut items = items.into_iter();
        let mut any = false;
        while let Some(keys) = rest.take() {
            let chunk = self.held.get_mut(&inc).ok_or_else(unread)?;
            let cut = chunk.text.cut(&self.router, &keys)?;
            let keys = if cut < keys.len {
                rest = Some(keys.part(cut, keys.len));
                keys.part(0, cut)
            } else {
                keys
            };
            let group: Vec<Item> = items.by_ref().take(keys.len).collect();
            #[expect(
                clippy::needless_collect,
                reason = "the ids outlive the items `put` takes"
            )]
            let ids: Vec<ItemId> = group.iter().map(|item| item.id).collect();
            let from = keys.off;
            let journal = self.journal.as_mut().map(|journal| &mut journal.patches);
            if !chunk.put(&self.router, keys, group, journal)? {
                continue;
            }
            any = true;
            for (at, id) in ids.into_iter().enumerate() {
                out.push(id);
                self.entry(&id, docs)?.set(Placed {
                    id,
                    run: Run::clone(run),
                    off: from + count(at),
                    node: node.cloned(),
                });
            }
        }
        Ok(any)
    }

    /// An item whose put folds after an ahead move of it: at the key the move named, translated
    /// through the re-keys since, under the parent it named, where no item stands there and that
    /// parent stands; else at `home`, the key its put names.
    #[expect(
        clippy::too_many_arguments,
        reason = "one item, its two places and the fold's reads"
    )]
    fn arrive(
        &mut self,
        item: Item,
        to: (Run, i64),
        parent: Hung,
        home: (&Run, i64),
        node: Option<&Node>,
        docs: &mut FxHashSet<Doc>,
        out: &mut Vec<ItemId>,
    ) -> Result<(), Error> {
        let span = Span {
            run: to.0,
            off: to.1,
            len: 1,
        };
        let mut pieces = self.translate(&span, &[], docs)?;
        let (Some(key), true) = (pieces.pop(), pieces.is_empty()) else {
            return Err(unkeyed());
        };
        let stands = match parent {
            Hung::Under(parent) => self.standing(Some(&parent), docs)?,
            Hung::List | Hung::Root => true,
        };
        let into = inc_of(&key.run)?;
        docs.insert(Doc::Chunk(into));
        self.load(into)?;
        let free = self
            .held
            .get(&into)
            .ok_or_else(unread)?
            .text
            .held(&self.router, &key)?
            .pieces
            .is_empty();
        if !(stands && free) {
            self.seat(home.0, home.1, vec![item], node, docs, out)?;
            return Ok(());
        }
        let hung = match (parent, node) {
            (Hung::List, _) | (_, None) => node.cloned(),
            (Hung::Root, Some(_)) => Some(Node {
                parent: None,
                heights: Vec::new(),
            }),
            (Hung::Under(parent), Some(_)) => Some(Node {
                parent: Some(parent),
                heights: Vec::new(),
            }),
        };
        let id = item.id;
        let mut placed = Vec::new();
        if self.seat(
            &key.run,
            key.off,
            vec![item],
            hung.as_ref(),
            docs,
            &mut placed,
        )? {
            match hung {
                Some(hung) => {
                    self.regrow(hung.parent, 0, 1, docs)?;
                    self.arrived.push(id);
                }
                None => out.extend(placed),
            }
        }
        Ok(())
    }

    fn list(&mut self, op: &Op, names: &[u32]) -> Result<(), Error> {
        let mut docs = FxHashSet::default();
        match op {
            Op::Put { spans, items } => {
                self.put(spans, items, names, None, &mut docs)?;
            }
            Op::Drop { id } => {
                let id = id.resolved(names)?;
                if let Some(key) = self.locate(&id, &mut docs)? {
                    let chunk = self.held.get_mut(&inc_of(&key.run)?).ok_or_else(unread)?;
                    let journal = self.journal.as_mut().map(|journal| &mut journal.patches);
                    chunk.take(&self.router, &key, journal)?;
                    self.entry(&id, &mut docs)?.remove(&id);
                }
            }
            Op::Move { id, span } => {
                self.moved(&id.resolved(names)?, span, names, &mut docs)?;
            }
            Op::Set { id, key, value } => {
                self.assign(&id.resolved(names)?, key, value.as_ref(), &mut docs)?;
            }
            Op::Ahead(inner) => match &**inner {
                Op::Drop { id } => {
                    let id = id.resolved(names)?;
                    if let Some(key) = self.locate(&id, &mut docs)? {
                        let chunk = self.held.get_mut(&inc_of(&key.run)?).ok_or_else(unread)?;
                        let journal = self.journal.as_mut().map(|journal| &mut journal.patches);
                        chunk.take(&self.router, &key, journal)?;
                        self.entry(&id, &mut docs)?.remove(&id);
                    } else {
                        self.keep(&id, Then::Drop, &mut docs)?;
                    }
                }
                Op::Move { id, span } => {
                    let id = id.resolved(names)?;
                    if self.locate(&id, &mut docs)?.is_some() {
                        self.moved(&id, span, names, &mut docs)?;
                    } else {
                        self.keep_move(&id, span, Hung::List, names, &mut docs)?;
                    }
                }
                _ => return Err(unkinded(self.content)),
            },
            Op::Insert { .. }
            | Op::Delete { .. }
            | Op::Mark { .. }
            | Op::Nest { .. }
            | Op::Hang { .. }
            | Op::Keyed { .. } => {
                return Err(unkinded(self.content));
            }
        }
        self.tally(docs);
        Ok(())
    }

    /// One key of `id`'s item assigned `value`, or unset when there is none, when the list holds
    /// it.
    fn assign(
        &mut self,
        id: &ItemId,
        key: &str,
        value: Option<&Value>,
        docs: &mut FxHashSet<Doc>,
    ) -> Result<(), Error> {
        if let Some(at) = self.locate(id, docs)? {
            let chunk = self.held.get_mut(&inc_of(&at.run)?).ok_or_else(unread)?;
            let journal = self.journal.as_mut().map(|journal| &mut journal.patches);
            if let Some(item) = chunk.item(&self.router, &at, journal)? {
                let Value::Object(object) = &mut item.value else {
                    return Err(Error::mismatch("a set on an item that is not an object"));
                };
                match value {
                    Some(value) => {
                        object.insert(key, value.clone());
                    }
                    None => {
                        object.remove(key);
                    }
                }
            }
        }
        Ok(())
    }

    /// The documents one op read: the router and every document in `docs`.
    fn tally(&mut self, docs: FxHashSet<Doc>) {
        self.documents += docs.len() + 1;
        for doc in docs {
            let part = match doc {
                Doc::Ids(_) | Doc::Entry(_) => 0,
                Doc::Chunk(_) | Doc::Slots(_) => 1,
                Doc::Map(_) => 2,
                Doc::Scan | Doc::Item(_) => continue,
            };
            if let Some(count) = self.parts.get_mut(part) {
                *count += 1;
            }
        }
    }

    /// Writes every chunk the fold touched, re-keying one past `bound`; new incarnations count
    /// from `next`, and the maps are made at `version`.
    pub fn finish(mut self, bound: &Bound, next: &mut Inc, version: u32) -> Result<Folded, Error> {
        let mut queue = std::mem::take(&mut self.touched);
        let mut chunks = Vec::new();
        let mut maps = Vec::new();
        let mut by_levels = 0;
        let mut seats = FxHashMap::default();
        while let Some(inc) = queue.pop() {
            let Some(chunk) = self.held.remove(&inc) else {
                continue;
            };
            let chars = chunk.text.chars();
            let (runs, deep) = chunk.runs();
            let over = chars > bound.chars || bound.passed(|| Ok(chunk.encode()?.len()))?;
            let flat = chunk.text.segs.len() <= 1
                && chunk
                    .text
                    .segs
                    .first()
                    .is_none_or(|seg| seg.run.len() == 1 && seg.off == 0);
            let parts = if over && chars >= 2 {
                2
            } else {
                usize::from((over || runs > bound.runs || deep > bound.runs) && !flat)
            };
            if parts == 0 {
                // A chunk this finish made is seated at its end, its entry as it was made.
                if self.router.holds(inc) {
                    let entry = self.router.entry(inc)?;
                    entry.version = version;
                    entry.chars = u32::try_from(chars).unwrap_or(u32::MAX);
                }
                chunks.push(chunk);
                continue;
            }
            if !over && runs <= bound.runs {
                by_levels += 1;
            }
            let (made, map) = rekey(&chunk, parts, next, version, &self.router)?;
            let entries: Vec<Entry> = made
                .iter()
                .map(|made| Entry {
                    inc: made.inc,
                    version,
                    chars: u32::try_from(made.text.chars()).unwrap_or(u32::MAX),
                })
                .collect();
            seats.insert(inc, entries);
            maps.push(map);
            for made in made {
                queue.push(made.inc);
                self.held.insert(made.inc, made);
            }
        }
        let seated = self.router.seat(&seats)?;
        self.rekeyed(&maps)?;
        let mut queue = std::mem::take(&mut self.shelved);
        queue.retain(|number| self.changed.contains(number));
        let (ids, mut splits) =
            shelve(&mut self.index, &mut self.ids, queue, bound, next, version)?;
        let slots = self.restock(bound, next, version, &mut splits)?;
        for (_, chunk) in self.seen.drain() {
            self.reader.unchanged(Unchanged::Chunk(chunk));
        }
        for (_, ids) in self.ids.drain().chain(self.seen_ids.drain()) {
            self.reader.unchanged(Unchanged::Ids(ids));
        }
        for (_, slots) in self.slots.drain().chain(self.seen_slots.drain()) {
            self.reader.unchanged(Unchanged::Slots(slots));
        }
        Ok(Folded {
            router: self.router,
            chunks,
            maps,
            reads: self.reads,
            translated: self.translated.len(),
            by_levels,
            seated,
            walked: self.walked,
            index: self.index,
            ids,
            splits,
            documents: self.documents,
            parts: self.parts,
            cycles: self.cycles,
            climbed: self.climbed,
            directory: self.directory,
            slots,
            kept: self.kept,
            met: self.met,
        })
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
        let replaced: FxHashSet<Inc> = made.iter().map(|map| map.inc).collect();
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
                let mut pieces = maps.current(&span, u32::MAX, &mut FxHashSet::default())?;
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

/// Every index chunk of `queue`, one past `bound`'s bytes split in two by id, new numbers counted
/// from `next`.
pub(super) fn shelve(
    index: &mut Index,
    held: &mut FxHashMap<Inc, Ids>,
    mut queue: Vec<Inc>,
    bound: &Bound,
    next: &mut Inc,
    version: u32,
) -> Result<(Vec<Ids>, usize), Error> {
    let mut out = Vec::new();
    let mut splits = 0;
    let mut seats = Seats::default();
    while let Some(number) = queue.pop() {
        let Some(mut ids) = held.remove(&number) else {
            continue;
        };
        if ids.entries.len() + ids.kept.len() >= 2 && bound.passed(|| Ok(ids.encode()?.len()))? {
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
            held.insert(*next, made);
            held.insert(number, ids);
            continue;
        }
        let shelf = seats.shelf(index, number)?;
        shelf.version = version;
        shelf.entries = u32::try_from(ids.entries.len()).unwrap_or(u32::MAX);
        out.push(ids);
    }
    index.seat(seats)?;
    Ok((out, splits))
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unread() -> Error {
    Error::mismatch("a chunk the fold read")
}

fn inc_of(run: &[El]) -> Result<Inc, Error> {
    match run.first() {
        Some(El::Inc(inc)) => Ok(*inc),
        _ => Err(Error::mismatch("a key with no incarnation")),
    }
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
        let run: Run = std::rc::Rc::from([El::Inc(*inc)].as_slice());
        let segs = if len == 0 {
            Vec::new()
        } else {
            vec![Seg {
                run,
                off: 0,
                len,
                text,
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
    let mut through = FxHashSet::default();
    for seg in &chunk.text.segs {
        let span = Span {
            run: Run::clone(&seg.run),
            off: seg.off,
            len: seg.len,
        };
        let mut rest = seg.text.as_str();
        through.clear();
        for piece in maps.current(&span, u32::MAX, &mut through)? {
            let inc = inc_of(&piece.run)?;
            part += incs
                .get(part..)
                .and_then(|later| later.iter().position(|each| *each == inc))
                .ok_or_else(uncut)?;
            let (text, after) = rest.split_at(super::text::byte(rest, piece.len));
            rest = after;
            let to = made.get_mut(part).ok_or_else(uncut)?;
            match to.text.segs.last_mut() {
                Some(last) if last.run == piece.run && last.end() == piece.off => {
                    last.text.push_str(text);
                    last.len += piece.len;
                }
                _ => to.text.segs.push(Seg {
                    run: piece.run,
                    off: piece.off,
                    len: piece.len,
                    text: text.to_owned(),
                }),
            }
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
        for piece in maps.current(&span, u32::MAX, &mut FxHashSet::default())? {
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
                    text: String::new(),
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
                    text: String::new(),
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
                value: stretch.value.clone(),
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
/// items and a tree's roots, each object item with its `_id` (docs/spec/fields/kinds.yaml,
/// Opaque) and each node with its `children`, and a keyed container's value.
fn value_of(kind: &Kind, view: &View<'_>) -> Result<Value, Error> {
    match kind {
        Kind::Text => Ok(Value::String(joined(view).render())),
        Kind::Rich => {
            let mut out = Object::new();
            let marks = marks::shown(view.chunks).iter().map(Shown::value).collect();
            out.insert("marks", Value::Array(marks));
            out.insert("text", Value::String(joined(view).render()));
            Ok(Value::Object(out))
        }
        Kind::List(item) => {
            let identity = identity(item)?;
            list::render(view.chunks)
                .into_iter()
                .map(|item| match identity {
                    Identity::Value => Ok(item.value.clone()),
                    Identity::Id => shown(item, None),
                })
                .collect::<Result<Vec<_>, Error>>()
                .map(Value::Array)
        }
        Kind::Tree(item) => {
            identity(item)?;
            let standing = tree::render(view.chunks, view.ids)?;
            let mut below: FxHashMap<ItemId, Vec<usize>> = FxHashMap::default();
            let mut roots = Vec::new();
            for (at, node) in standing.iter().enumerate() {
                match node.parent {
                    Some(parent) => below.entry(parent).or_default().push(at),
                    None => roots.push(at),
                }
            }
            let mut built: Vec<Option<Value>> = vec![None; standing.len()];
            for (at, node) in standing.iter().enumerate().rev() {
                let children = below
                    .get(&node.item.id)
                    .map_or(&[][..], Vec::as_slice)
                    .iter()
                    .map(|child| {
                        built
                            .get_mut(*child)
                            .and_then(Option::take)
                            .ok_or_else(unread)
                    })
                    .collect::<Result<Vec<_>, Error>>()?;
                let value = shown(node.item, Some(children))?;
                if let Some(slot) = built.get_mut(at) {
                    *slot = Some(value);
                }
            }
            roots
                .iter()
                .map(|root| {
                    built
                        .get_mut(*root)
                        .and_then(Option::take)
                        .ok_or_else(unread)
                })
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
/// value by value and occurrence (docs/spec/fields/kinds.yaml, Values).
fn identity(item: &Kind) -> Result<Identity, Error> {
    match item {
        Kind::Value => Ok(Identity::Value),
        Kind::Map(fields) if fields.is_empty() => Ok(Identity::Id),
        _ => Err(Error::mismatch(
            "a kind nested in a list item or tree node: the chunk core keys none",
        )),
    }
}

/// An object item as it renders: its keys, its `_id`, and a node's `children`.
fn shown(item: &Item, children: Option<Vec<Value>>) -> Result<Value, Error> {
    let Value::Object(fields) = &item.value else {
        return Err(Error::mismatch(
            "an object list's item that is not an object",
        ));
    };
    let mut out = fields.clone();
    out.insert("_id", Value::String(item.id.text()));
    if let Some(children) = children {
        out.insert("children", Value::Array(children));
    }
    Ok(Value::Object(out))
}

/// The ops that take a field of `kind`, its containers as `views` holds them, to `written`,
/// minted under `author`'s `counter`, one entry a container they change; `levels` is a root
/// tree's (docs/spec/runtime/limits/fields.yaml, Depth).
pub fn diff(
    kind: &Kind,
    views: &dyn Views,
    written: &Value,
    author: super::key::Author,
    counter: &mut i64,
    levels: usize,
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
        let ops = ops_of(
            inner,
            &view,
            now,
            author,
            counter,
            levels.saturating_sub(address.len()),
        )?;
        if let Some(over) = oversized(&ops) {
            return Err(over);
        }
        if !ops.is_empty() {
            out.push(Edited { address, ops });
        }
    }
    Ok(out)
}

/// The bound one entry of a chunk holds on its own, a chunk being a document of at most half
/// Convex's limit (docs/spec/fields/log.yaml, Paged): an item's or a keyed entry's value past it
/// is refused, never split.
pub const ENTRY: usize = value::Limits::DOCUMENT_BYTES / 2;

/// The refusal of `ops` when one writes an entry past [`ENTRY`]: `limitExceeded`.
#[must_use]
pub fn oversized(ops: &[Op]) -> Option<Error> {
    for op in ops {
        let values: Vec<&Value> = match op {
            Op::Put { items, .. } | Op::Nest { items, .. } => {
                items.iter().map(|item| &item.value).collect()
            }
            Op::Set {
                value: Some(value), ..
            }
            | Op::Keyed {
                edit: Edit::Assign(value) | Edit::Add(value) | Edit::Remove(value),
                ..
            } => vec![value],
            _ => Vec::new(),
        };
        for value in values {
            let mut measured = value::Writer::measure();
            value.write(&mut measured);
            let bytes = measured.size();
            if bytes > ENTRY {
                return Some(over_entry(bytes));
            }
        }
    }
    None
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn over_entry(bytes: usize) -> Error {
    Error::limit(format!(
        "an entry of {bytes} bytes, past the {ENTRY} a chunk holds"
    ))
}

/// One container's ops (docs/spec/fields/kinds.yaml, Diff): a text's window deleted and
/// inserted, a rich text's then its marks, a list's and a tree's by `_id` or value, a keyed
/// container's by key.
fn ops_of(
    kind: &Kind,
    view: &View<'_>,
    written: &Value,
    author: super::key::Author,
    counter: &mut i64,
    levels: usize,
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
                &marks::shown(view.chunks),
                &frame,
                &marks,
            ));
            Ok(ops)
        }
        Kind::List(item) => {
            let identity = identity(item)?;
            let items = items(written, "a list's value is an array")?;
            let ids = match identity {
                Identity::Id => named(list::render(view.chunks).into_iter()),
                Identity::Value => FxHashSet::default(),
            };
            let out = items
                .iter()
                .map(|each| {
                    let id = match identity {
                        Identity::Value => None,
                        Identity::Id => listed(each, &ids)?,
                    };
                    Ok(list::Written { id, value: each })
                })
                .collect::<Result<Vec<_>, Error>>()?;
            list::diff(view.chunks, &out, identity, author, counter, view.router)
        }
        Kind::Tree(item) => {
            identity(item)?;
            let standing = tree::render(view.chunks, view.ids)?;
            let ids = named(standing.iter().map(|node| node.item));
            let mut out = Vec::new();
            nodes(
                items(written, "a tree's value is an array")?,
                None,
                &ids,
                &mut out,
            )?;
            tree::diff(&standing, &out, author, counter, view.router, levels)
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

/// The ids of `items`.
fn named<'a>(items: impl Iterator<Item = &'a Item>) -> FxHashSet<ItemId> {
    items.map(|item| item.id).collect()
}

/// The id an object item of a write names by its `_id` among `ids`, none for a new one.
fn listed(written: &Value, ids: &FxHashSet<ItemId>) -> Result<Option<ItemId>, Error> {
    let Value::Object(fields) = written else {
        return Err(Error::invalid("an object list's item is an object"));
    };
    match fields.get("_id") {
        None => Ok(None),
        Some(Value::String(named)) => ItemId::decode(named)
            .filter(|id| ids.contains(id))
            .map(Some)
            .ok_or_else(|| Error::invalid(format!("an _id the field does not hold: {named}"))),
        Some(_) => Err(Error::invalid("an _id is the string a read gave")),
    }
}

/// A tree's written nodes in pre-order, each under the place of its parent in `out`, its value
/// without its `_id` and `children`.
fn nodes(
    written: &[Value],
    parent: Option<usize>,
    ids: &FxHashSet<ItemId>,
    out: &mut Vec<tree::Written>,
) -> Result<(), Error> {
    for node in written {
        let id = listed(node, ids)?;
        let mut value = node.clone();
        if let Value::Object(fields) = &mut value {
            fields.remove("_id");
            fields.remove("children");
        }
        out.push(tree::Written { id, value, parent });
        let at = out.len() - 1;
        match node.get("children") {
            None => {}
            Some(Value::Array(children)) => nodes(children, Some(at), ids, out)?,
            Some(_) => return Err(Error::invalid("a tree node's children are an array")),
        }
    }
    Ok(())
}

/// A text's diff and its frame: the chars between the common prefix and suffix deleted, and
/// `written`'s middle inserted between the two.
fn text_diff(
    view: &Text,
    written: &str,
    author: super::key::Author,
    counter: &mut i64,
    router: &Router,
) -> Result<(Vec<Op>, Frame), Error> {
    let old: Vec<char> = view.render().chars().collect();
    let new: Vec<char> = written.chars().collect();
    let prefix = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let suffix = old
        .iter()
        .rev()
        .zip(new.iter().rev())
        .take(old.len().min(new.len()) - prefix)
        .take_while(|(a, b)| a == b)
        .count();
    let mut ops = Vec::new();
    let spans = view.spans(prefix, old.len() - suffix);
    if !spans.is_empty() {
        ops.push(Op::Delete { spans });
    }
    let middle: String = new
        .get(prefix..new.len() - suffix)
        .unwrap_or_default()
        .iter()
        .collect();
    let mut inserted = None;
    if !middle.is_empty() {
        let left = prefix.checked_sub(1).and_then(|index| view.at(index));
        let right = view.at(old.len() - suffix);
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
        kept: old.len() - suffix,
        chars: new.len(),
        inserted,
    };
    Ok((ops, frame))
}
