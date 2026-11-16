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
use value::Value;

use crate::error::Error;

use super::codec::Chunk;
use super::items::{Ids, Index, Item, ItemId, Items, Node, Placed, Shelf};
use super::key::{El, Inc, Key, Run, resolve};
use super::keyed::{Directory, Slots};
use super::map::{Map, Maps, Moved};
use super::marks::{Marks, Stretch};
use super::mint::{Minted, mint};
use super::op::Op;
use super::router::{Entry, Router};
use super::text::{Seg, Span, Text, count};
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
#[inline(never)]
fn unbuilt(content: Content) -> Error {
    Error::mismatch(format!("the chunk fold does not fold {content:?} yet"))
}

#[cold]
#[inline(never)]
fn unmarked() -> Error {
    Error::mismatch("a mark on a container that holds no marks")
}

#[cold]
#[inline(never)]
fn unkinded(content: Content) -> Error {
    Error::mismatch(format!("an op a {content:?} container does not hold"))
}

#[cold]
#[inline(never)]
fn unindexed() -> Error {
    Error::mismatch("a container with no id index")
}

#[cold]
#[inline(never)]
fn too_deep(deepest: usize, levels: usize) -> Error {
    Error::limit(format!(
        "a tree's node {deepest} levels deep, past its {levels}"
    ))
}

#[cold]
#[inline(never)]
fn unkeyed() -> Error {
    Error::mismatch("an item's key that is not one key of the standing incarnations")
}

#[cold]
#[inline(never)]
fn unaddressed() -> Error {
    Error::mismatch("a nested container of a field of one")
}

#[cold]
#[inline(never)]
fn uncontained() -> Error {
    Error::mismatch("a plain value is no container")
}

#[cold]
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

/// The ops a write authors on one container of its field.
#[derive(Clone, Debug, PartialEq)]
pub struct Edited {
    pub address: Vec<String>,
    pub ops: Vec<Op>,
}

/// What a fold reads a container's chunks through, and a list's index chunks.
pub trait Chunks {
    fn read(&mut self, inc: Inc) -> Result<Chunk, Error>;

    fn ids(&mut self, number: Inc) -> Result<Ids, Error> {
        let _ = number;
        Err(unindexed())
    }

    fn slots(&mut self, number: Inc) -> Result<Slots, Error> {
        let _ = number;
        Err(unindexed())
    }
}

/// A document an op read: a chunk, an index chunk, a map or a keyed chunk, each by its number.
#[derive(Clone, Copy, Eq, Hash, PartialEq)]
enum Doc {
    Chunk(Inc),
    Ids(Inc),
    Map(Inc),
    Slots(Inc),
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
}

/// What a record of a tree touched, as it stood before, so a record past Depth is put back whole.
#[derive(Default)]
struct Journal {
    chunks: FxHashMap<Inc, Chunk>,
    ids: FxHashMap<Inc, Ids>,
    changed: Vec<Inc>,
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
    pub fn chunk(&mut self, inc: Inc) -> Result<&mut Chunk, Error> {
        self.load(inc)?;
        self.held
            .get_mut(&inc)
            .ok_or_else(|| Error::mismatch("a chunk the fold read"))
    }

    fn load(&mut self, inc: Inc) -> Result<(), Error> {
        if !self.held.contains_key(&inc) {
            self.router.rank(inc)?;
            let chunk = self.reader.read(inc)?;
            self.reads += 1;
            self.held.insert(inc, chunk);
            self.touched.push(inc);
        }
        if let Some(journal) = self.journal.as_mut()
            && let (false, Some(chunk)) = (journal.chunks.contains_key(&inc), self.held.get(&inc))
        {
            journal.chunks.insert(inc, chunk.clone());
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

    /// A span of a record by the writer of index `own`, in the keys of the standing
    /// incarnations.
    pub fn current(&mut self, span: &Span, own: u32) -> Result<Vec<Span>, Error> {
        let span = Span {
            run: resolve(&span.run, own),
            off: span.off,
            len: span.len,
        };
        self.maps.current(&span, u32::MAX, &mut self.translated)
    }

    /// One record by the writer of index `own`, in commit order. A tree's record folds all or
    /// nothing: one that leaves a node it placed past the tree's levels is put back whole and
    /// answered as its refusal (docs/spec/runtime/limits/fields.yaml, Depth).
    pub fn record(&mut self, ops: &[Op], own: u32) -> Result<Option<Error>, Error> {
        if self.content != Content::Tree {
            for op in ops {
                self.step(op, own)?;
            }
            return Ok(None);
        }
        self.journal = Some(Journal::default());
        let mut placed = Vec::new();
        for op in ops {
            self.node(op, own, &mut placed)?;
        }
        let deepest = self.deepest(&placed)?;
        let journal = self.journal.take().unwrap_or_default();
        if deepest <= self.levels {
            return Ok(None);
        }
        self.held.extend(journal.chunks);
        self.ids.extend(journal.ids);
        for number in journal.changed {
            self.changed.remove(&number);
        }
        Ok(Some(too_deep(deepest, self.levels)))
    }

    /// One op of a record by the writer of index `own`, in commit order; a tree's folds by its
    /// record.
    pub fn step(&mut self, op: &Op, own: u32) -> Result<(), Error> {
        if self.content == Content::List {
            return self.list(op, own);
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
                    for piece in self.current(span, own)? {
                        let cut = super::text::byte(from, piece.len);
                        let (part, after) = from.split_at(cut);
                        from = after;
                        self.held(&piece.run)?;
                        let chunk = self.held.get_mut(&inc_of(&piece.run)?);
                        let seg = Seg::new(piece.run, piece.off, part.to_owned());
                        if let Some(chunk) = chunk {
                            chunk.place(&self.router, seg)?;
                        }
                    }
                }
                Ok(())
            }
            Op::Delete { spans } => {
                for span in spans {
                    for piece in self.current(span, own)? {
                        self.held(&piece.run)?;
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
                    for piece in self.current(span, own)? {
                        self.held(&piece.run)?;
                        if let Some(chunk) = self.held.get_mut(&inc_of(&piece.run)?) {
                            self.walked +=
                                chunk.paint(&self.router, &piece, key, value.as_ref())?;
                        }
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

    /// A span of a record by the writer of index `own` in the standing keys, each map it went
    /// through named in `docs`.
    fn translate(
        &mut self,
        span: &Span,
        own: u32,
        docs: &mut FxHashSet<Doc>,
    ) -> Result<Vec<Span>, Error> {
        let span = Span {
            run: resolve(&span.run, own),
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
        self.shelf(id, docs)
    }

    fn shelf(&mut self, id: &ItemId, docs: &mut FxHashSet<Doc>) -> Result<&mut Ids, Error> {
        let number = self.index.find(id)?;
        docs.insert(Doc::Ids(number));
        if !self.ids.contains_key(&number) {
            let ids = self.reader.ids(number)?;
            self.reads += 1;
            self.ids.insert(number, ids);
            self.shelved.push(number);
        }
        if let Some(journal) = self.journal.as_mut()
            && let (false, Some(ids)) = (journal.ids.contains_key(&number), self.ids.get(&number))
        {
            journal.ids.insert(number, ids.clone());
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
        let mut pieces = self.translate(&span, 0, docs)?;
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
    /// stands there; its entry keeps its node. Answers whether it moved.
    fn moved(
        &mut self,
        id: &ItemId,
        span: &Span,
        own: u32,
        docs: &mut FxHashSet<Doc>,
    ) -> Result<bool, Error> {
        let mut to = self.translate(span, own, docs)?;
        let (Some(to), true) = (to.pop(), to.is_empty()) else {
            return Err(unkeyed());
        };
        if let Some(key) = self.locate(id, docs)? {
            let into = inc_of(&to.run)?;
            docs.insert(Doc::Chunk(into));
            self.load(into)?;
            let held = self.held.get(&into).ok_or_else(unread)?;
            if held.text.held(&self.router, &to)?.pieces.is_empty() {
                let from = self.held.get_mut(&inc_of(&key.run)?).ok_or_else(unread)?;
                if let Some(item) = from.take(&self.router, &key)? {
                    let keys = Seg {
                        run: Run::clone(&to.run),
                        off: to.off,
                        len: 1,
                        text: String::new(),
                    };
                    let chunk = self.held.get_mut(&into).ok_or_else(unread)?;
                    chunk.put(&self.router, keys, vec![item])?;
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
    /// none where an item stands already.
    fn put(
        &mut self,
        spans: &[Span],
        items: &[Item],
        own: u32,
        node: Option<&Node>,
        docs: &mut FxHashSet<Doc>,
    ) -> Result<Vec<ItemId>, Error> {
        let mut out = Vec::new();
        let mut items = items.iter();
        for span in spans {
            for piece in self.translate(span, own, docs)? {
                let mut placed = Vec::with_capacity(piece.len);
                let mut ids = Vec::with_capacity(piece.len);
                for _ in 0..piece.len {
                    let item = items
                        .next()
                        .ok_or_else(|| Error::mismatch("a put's items as many as its keys"))?;
                    ids.push(item.id.resolved(own));
                    placed.push(Item {
                        id: item.id.resolved(own),
                        value: item.value.clone(),
                    });
                }
                let inc = inc_of(&piece.run)?;
                docs.insert(Doc::Chunk(inc));
                self.load(inc)?;
                let keys = Seg {
                    run: Run::clone(&piece.run),
                    off: piece.off,
                    len: piece.len,
                    text: String::new(),
                };
                let chunk = self.held.get_mut(&inc).ok_or_else(unread)?;
                if !chunk.put(&self.router, keys, placed)? {
                    continue;
                }
                for (at, id) in ids.into_iter().enumerate() {
                    out.push(id);
                    self.entry(&id, docs)?.set(Placed {
                        id,
                        run: Run::clone(&piece.run),
                        off: piece.off + count(at),
                        node: node.cloned(),
                    });
                }
            }
        }
        Ok(out)
    }

    fn list(&mut self, op: &Op, own: u32) -> Result<(), Error> {
        let mut docs = FxHashSet::default();
        match op {
            Op::Put { spans, items } => {
                self.put(spans, items, own, None, &mut docs)?;
            }
            Op::Drop { id } => {
                let id = id.resolved(own);
                if let Some(key) = self.locate(&id, &mut docs)? {
                    let chunk = self.held.get_mut(&inc_of(&key.run)?).ok_or_else(unread)?;
                    chunk.take(&self.router, &key)?;
                    self.entry(&id, &mut docs)?.remove(&id);
                }
            }
            Op::Move { id, span } => {
                self.moved(&id.resolved(own), span, own, &mut docs)?;
            }
            Op::Set { id, key, value } => {
                self.assign(&id.resolved(own), key, value.as_ref(), &mut docs)?;
            }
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
            if let Some(item) = chunk.item(&self.router, &at)? {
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
                Doc::Ids(_) => 0,
                Doc::Chunk(_) | Doc::Slots(_) => 1,
                Doc::Map(_) => 2,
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
        while let Some(inc) = queue.pop() {
            let Some(chunk) = self.held.remove(&inc) else {
                continue;
            };
            let bytes = chunk.encode()?.len();
            let chars = chunk.text.chars();
            let (runs, deep) = chunk.runs();
            let over = bytes > bound.bytes || chars > bound.chars;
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
                let entry = self.router.entry(inc)?;
                entry.version = version;
                entry.chars = u32::try_from(chars).unwrap_or(u32::MAX);
                chunks.push(chunk);
                continue;
            }
            if !over && runs <= bound.runs {
                by_levels += 1;
            }
            let (made, map) = rekey(&chunk, parts, next, version)?;
            let entries: Vec<Entry> = made
                .iter()
                .map(|made| Entry {
                    inc: made.inc,
                    version,
                    chars: u32::try_from(made.text.chars()).unwrap_or(u32::MAX),
                })
                .collect();
            self.router.seat(inc, &entries)?;
            maps.push(map);
            for made in made {
                queue.push(made.inc);
                self.held.insert(made.inc, made);
            }
        }
        self.rekeyed(&maps)?;
        let mut queue = std::mem::take(&mut self.shelved);
        queue.retain(|number| self.changed.contains(number));
        let (ids, mut splits) =
            shelve(&mut self.index, &mut self.ids, queue, bound, next, version)?;
        let slots = self.restock(bound, next, version, &mut splits)?;
        Ok(Folded {
            router: self.router,
            chunks,
            maps,
            reads: self.reads,
            translated: self.translated.len(),
            by_levels,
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
            for entry in &mut ids.entries {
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
                entry.run = key.run;
                entry.off = key.off;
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
    while let Some(number) = queue.pop() {
        let Some(mut ids) = held.remove(&number) else {
            continue;
        };
        if ids.entries.len() >= 2 && ids.encode().len() > bound.bytes {
            let half = ids.entries.split_off(ids.entries.len() / 2);
            let first = half.first().map(|placed| placed.id).ok_or_else(unread)?;
            *next += 1;
            index.seat(
                number,
                Shelf {
                    number: *next,
                    first,
                    version,
                    entries: 0,
                },
            )?;
            splits += 1;
            queue.push(number);
            queue.push(*next);
            held.insert(*next, Ids::new(*next, half));
            held.insert(number, ids);
            continue;
        }
        let shelf = index.shelf(number)?;
        shelf.version = version;
        shelf.entries = u32::try_from(ids.entries.len()).unwrap_or(u32::MAX);
        out.push(ids);
    }
    Ok((out, splits))
}

#[cold]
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
/// two-part one cuts them where the text is cut.
fn rekey(
    chunk: &Chunk,
    parts: usize,
    next: &mut Inc,
    version: u32,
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
                list: items
                    .list
                    .get(lo..hi)
                    .ok_or_else(|| Error::mismatch("a re-keyed chunk's items as many as its keys"))?
                    .to_vec(),
            }),
            None => None,
        };
        made.push(Chunk {
            inc: *inc,
            text: Text::new(segs),
            marks: slice(&chunk.marks, lo, hi),
            items,
        });
    }
    Ok((
        made,
        Map {
            inc: chunk.inc,
            at: version,
            entries,
        },
    ))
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

/// A field of `kind`'s value, from its containers as `views` holds them.
pub fn render(kind: &Kind, views: &dyn Views) -> Result<Value, Error> {
    let content = Content::of(kind)?;
    if content != Content::Text {
        return Err(unbuilt(content));
    }
    let mut out = String::new();
    for chunk in views.view(&[])?.chunks {
        out.push_str(&chunk.text.render());
    }
    Ok(Value::String(out))
}

/// The ops that take a field of `kind`, its containers as `views` holds them, to `written`,
/// minted under `author`'s `counter`, one entry a container they change; `levels` is a root
/// tree's (docs/spec/runtime/limits/fields.yaml, Depth). A text's: the chars between the common
/// prefix and suffix deleted, and `written`'s middle inserted between the two.
pub fn diff(
    kind: &Kind,
    views: &dyn Views,
    written: &Value,
    author: super::key::Author,
    counter: &mut i64,
    levels: usize,
) -> Result<Vec<Edited>, Error> {
    let _ = levels;
    let content = Content::of(kind)?;
    if content != Content::Text {
        return Err(unbuilt(content));
    }
    let Value::String(written) = written else {
        return Err(unstrung());
    };
    let view = views.view(&[])?;
    let text = Text::new(
        view.chunks
            .iter()
            .flat_map(|chunk| chunk.text.segs.iter().cloned())
            .collect(),
    );
    let ops = text_diff(&text, written, author, counter, view.router)?;
    Ok(if ops.is_empty() {
        Vec::new()
    } else {
        vec![Edited {
            address: Vec::new(),
            ops,
        }]
    })
}

fn text_diff(
    view: &Text,
    written: &str,
    author: super::key::Author,
    counter: &mut i64,
    router: &Router,
) -> Result<Vec<Op>, Error> {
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
        ops.push(Op::Insert {
            spans: vec![Span { run, off, len }],
            text: middle,
        });
    }
    Ok(ops)
}
