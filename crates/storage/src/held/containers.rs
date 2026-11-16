//! A held field of every kind but text (rich, list, tree, map, set, count; arch/writers
//! kinds-api.md): its containers, root first, each the head the deployment last answered (its
//! router, chunks, maps and a tree's id index or a keyed container's directory) and the device's
//! view of it, head ⊕ pending: the fold the deployment runs, over the head, of each pending
//! record's ops in counter order. A record is keyed when it is written (its diff mints against
//! the view), so its ops are what its row sends; a record refused or folded leaves the view by
//! the view's fold again without it. A head is installed as a clean jump: its containers' docs
//! replaced, the pending records kept. Nothing in the product reaches it yet.

use std::collections::{BTreeMap, BTreeSet};

use rustc_hash::FxHashMap;
use sequence::Kind;
use sequence::chunk::codec::Chunk;
use sequence::chunk::fold::{self, Bound, Chunks, Content, Edited, Fold, View, Views};
use sequence::chunk::items::{Ids, Index, ItemId};
use sequence::chunk::key::{Author, El, Inc, Who};
use sequence::chunk::keyed::{Directory, Slots};
use sequence::chunk::map::{Map, Maps};
use sequence::chunk::op::{Op, Row};
use sequence::chunk::router::{Entry, Router};
use sequence::chunk::text::{Span, Text};
use value::{Limits, Reader, Refusal, Value, Writer as Bytes};

use super::flush::{Doc, Flush, Stored, Writing, mapped, shape, unmapped, unshape};

use super::view::lost;
use crate::error::StorageError;

/// A device's fold never re-keys or splits: its chunks are the deployment's, and only the
/// deployment's fold writes new incarnations (docs/spec/fields/log.yaml, Paged).
const UNBOUNDED: Bound = Bound {
    bytes: usize::MAX,
    chars: usize::MAX,
    runs: usize::MAX,
};

/// One container as an answer carries it: what replaced since the device's version, and the maps
/// of the incarnations re-keyed since.
#[derive(Clone, Debug, Default)]
pub struct Head {
    pub router: Router,
    pub chunks: Vec<Chunk>,
    pub ids: Vec<Ids>,
    pub slots: Vec<Slots>,
    pub index: Index,
    pub directory: Directory,
    pub maps: Vec<Map>,
}

/// One container's documents.
#[derive(Clone, Debug, Default)]
pub struct Docs {
    pub router: Router,
    pub maps: Maps,
    pub chunks: FxHashMap<Inc, Chunk>,
    pub ids: FxHashMap<Inc, Ids>,
    pub slots: FxHashMap<Inc, Slots>,
    pub index: Index,
    pub directory: Directory,
}

impl Chunks for Docs {
    fn read(&mut self, inc: Inc) -> Result<Chunk, sequence::Error> {
        Ok(self
            .chunks
            .get(&inc)
            .cloned()
            .unwrap_or_else(|| Chunk::new(inc, Text::default())))
    }

    fn ids(&mut self, number: Inc) -> Result<Ids, sequence::Error> {
        Ok(self
            .ids
            .get(&number)
            .cloned()
            .unwrap_or_else(|| Ids::new(number, Vec::new())))
    }

    fn slots(&mut self, number: Inc) -> Result<Slots, sequence::Error> {
        Ok(self
            .slots
            .get(&number)
            .cloned()
            .unwrap_or_else(|| Slots::new(number, Vec::new())))
    }
}

/// What a fold over the view reads: the view's docs where the pending records changed them, the
/// head's elsewhere.
struct Over<'a> {
    view: &'a Docs,
    head: &'a Docs,
}

impl Chunks for Over<'_> {
    fn read(&mut self, inc: Inc) -> Result<Chunk, sequence::Error> {
        match self.view.chunks.get(&inc) {
            Some(chunk) => Ok(chunk.clone()),
            None => Ok(self.head.clone_read(inc)),
        }
    }

    fn ids(&mut self, number: Inc) -> Result<Ids, sequence::Error> {
        match self.view.ids.get(&number) {
            Some(ids) => Ok(ids.clone()),
            None => Ok(self
                .head
                .ids
                .get(&number)
                .cloned()
                .unwrap_or_else(|| Ids::new(number, Vec::new()))),
        }
    }

    fn slots(&mut self, number: Inc) -> Result<Slots, sequence::Error> {
        match self.view.slots.get(&number) {
            Some(slots) => Ok(slots.clone()),
            None => Ok(self
                .head
                .slots
                .get(&number)
                .cloned()
                .unwrap_or_else(|| Slots::new(number, Vec::new()))),
        }
    }
}

impl Docs {
    fn clone_read(&self, inc: Inc) -> Chunk {
        self.chunks
            .get(&inc)
            .cloned()
            .unwrap_or_else(|| Chunk::new(inc, Text::default()))
    }

    /// An empty container of `content`: one incarnation, and a keyed one's one chunk.
    fn empty(content: Content) -> Self {
        let mut docs = Self {
            router: Router::new(vec![Entry {
                inc: 1,
                version: 0,
                chars: 0,
            }]),
            ..Self::default()
        };
        if content == Content::Keyed {
            docs.router = Router::default();
            docs.directory = Directory::empty(1);
        }
        docs
    }
}

/// A pending record: the call that authored it, the landing its commit took, and its ops on each
/// container it changed.
#[derive(Clone, Debug)]
pub struct Pending {
    pub counter: i64,
    pub client: u32,
    pub sequence: u64,
    pub edits: Vec<Edited>,
    pub sent: bool,
}

/// A head's landing, kept while a live client can still name a version before it: each doc it
/// replaced as it stood before, and the records of this device it folded.
#[derive(Clone, Debug, Default)]
struct Landing {
    replaced: Vec<(usize, Docs)>,
    folded: Vec<Pending>,
}

/// Work the view did, counted: what the gates read in place of time.
#[derive(Clone, Copy, Debug, Default)]
pub struct Folds {
    /// Records the view folded, and the folds it ran again from the head.
    pub records: u64,
    pub rebuilt: u64,
}

pub struct Containers {
    pub kind: Kind,
    pub addresses: Vec<Vec<String>>,
    pub contents: Vec<Content>,
    pub kinds: Vec<Kind>,
    pub head: Vec<Docs>,
    view: Vec<Docs>,
    stale: bool,
    pub own: Option<u32>,
    pub counter: i64,
    /// The writer's key counter: the next key or id a diff mints.
    pub offs: i64,
    pub records: BTreeMap<i64, Pending>,
    pub sequence: u64,
    retained: BTreeMap<u64, Landing>,
    pub acks: BTreeMap<u32, u64>,
    pub folds: Folds,
    /// What changed since the last flush: each doc by container, kind and number, each
    /// container's shape, each record.
    unsaved_docs: BTreeSet<(usize, Doc, Inc)>,
    unsaved_shapes: BTreeSet<usize>,
    unsaved_records: BTreeSet<i64>,
    unsaved_maps: Vec<(usize, Map)>,
}

/// The container `address` names in a field of `kind`.
fn kind_at(kind: &Kind, address: &[String]) -> Result<Kind, StorageError> {
    let mut at = kind;
    for key in address {
        let Kind::Map(fields) = at else {
            return Err(lost("container at an address"));
        };
        at = fields
            .iter()
            .find_map(|(name, inner)| (name == key).then_some(inner))
            .ok_or_else(|| lost("container at an address"))?;
    }
    Ok(at.clone())
}

/// The levels a tree at `address` may hold: Convex's document nesting less the document's object
/// and the field's key, two a node (docs/spec/runtime/limits/fields.yaml, Depth), and one less a
/// key it is nested under.
fn levels(address: &[String]) -> usize {
    ((Limits::DOCUMENT_NESTING - 2) / 2).saturating_sub(address.len())
}

/// The containers as a render and a diff read them.
struct Shown<'a> {
    addresses: &'a [Vec<String>],
    routers: Vec<&'a Router>,
    chunks: Vec<Vec<&'a Chunk>>,
    ids: Vec<Vec<&'a Ids>>,
    slots: Vec<Vec<&'a Slots>>,
}

impl Views for Shown<'_> {
    fn view(&self, address: &[String]) -> Result<View<'_>, sequence::Error> {
        let at = self
            .addresses
            .iter()
            .position(|each| each.as_slice() == address)
            .ok_or_else(|| sequence::Error::mismatch("a container the held field does not hold"))?;
        match (
            self.routers.get(at),
            self.chunks.get(at),
            self.ids.get(at),
            self.slots.get(at),
        ) {
            (Some(router), Some(chunks), Some(ids), Some(slots)) => Ok(View {
                router,
                chunks,
                ids,
                slots,
            }),
            _ => Err(sequence::Error::mismatch(
                "a container the held field does not hold",
            )),
        }
    }
}

impl Containers {
    /// The field as no answer holds it yet: each container empty.
    pub fn empty(kind: Kind) -> Result<Self, StorageError> {
        let addresses = fold::addresses(&kind);
        let mut kinds = Vec::with_capacity(addresses.len());
        let mut contents = Vec::with_capacity(addresses.len());
        let mut head = Vec::with_capacity(addresses.len());
        for address in &addresses {
            let inner = kind_at(&kind, address)?;
            let content = Content::of(&inner).map_err(crate::fields::engine)?;
            head.push(Docs::empty(content));
            contents.push(content);
            kinds.push(inner);
        }
        let view = vec![Docs::default(); head.len()];
        let head_len = head.len();
        Ok(Self {
            kind,
            addresses,
            contents,
            kinds,
            head,
            view,
            stale: false,
            own: None,
            counter: 0,
            offs: 1,
            records: BTreeMap::new(),
            sequence: 0,
            retained: BTreeMap::new(),
            acks: BTreeMap::new(),
            folds: Folds::default(),
            unsaved_docs: BTreeSet::new(),
            unsaved_shapes: (0..head_len).collect(),
            unsaved_records: BTreeSet::new(),
            unsaved_maps: Vec::new(),
        })
    }

    fn author(&self) -> Author {
        Author::device(self.own.map_or(Who::Own, Who::Index))
    }

    fn own_index(&self) -> u32 {
        self.own.unwrap_or(UNINDEXED)
    }

    /// One container's docs where `over` changed them, `under`'s elsewhere, as the views read them.
    fn shown<'a>(&'a self, over: &'a [Docs]) -> Shown<'a> {
        let mut shown = Shown {
            addresses: &self.addresses,
            routers: Vec::with_capacity(self.head.len()),
            chunks: Vec::with_capacity(self.head.len()),
            ids: Vec::with_capacity(self.head.len()),
            slots: Vec::with_capacity(self.head.len()),
        };
        for (at, head) in self.head.iter().enumerate() {
            let view = over.get(at);
            let pick =
                |docs: Option<&'a Docs>| docs.filter(|docs| !docs.router.entries().is_empty());
            let router = pick(view).map_or(&head.router, |docs| &docs.router);
            shown.routers.push(router);
            shown.chunks.push(
                router
                    .entries()
                    .iter()
                    .filter_map(|entry| {
                        view.and_then(|docs| docs.chunks.get(&entry.inc))
                            .or_else(|| head.chunks.get(&entry.inc))
                    })
                    .collect(),
            );
            let index = view
                .filter(|docs| !docs.index.shelves().is_empty())
                .map_or(&head.index, |docs| &docs.index);
            shown.ids.push(
                index
                    .shelves()
                    .iter()
                    .filter_map(|shelf| {
                        view.and_then(|docs| docs.ids.get(&shelf.number))
                            .or_else(|| head.ids.get(&shelf.number))
                    })
                    .collect(),
            );
            let directory = view
                .filter(|docs| !docs.directory.shelves().is_empty())
                .map_or(&head.directory, |docs| &docs.directory);
            shown.slots.push(
                directory
                    .shelves()
                    .iter()
                    .filter_map(|shelf| {
                        view.and_then(|docs| docs.slots.get(&shelf.number))
                            .or_else(|| head.slots.get(&shelf.number))
                    })
                    .collect(),
            );
        }
        shown
    }

    /// Folds `records` into `over`, the containers' overlay of the head, in the order given;
    /// answers the first refusal a record's fold put back whole (a tree past its levels).
    fn fold_into(
        &self,
        over: &mut [Docs],
        records: &[&Pending],
    ) -> Result<Option<StorageError>, StorageError> {
        let mut refusal = None;
        let own = self.own_index();
        for (at, head) in self.head.iter().enumerate() {
            let address = self.addresses.get(at).ok_or_else(|| lost("container"))?;
            let edits: Vec<&[sequence::chunk::op::Op]> = records
                .iter()
                .flat_map(|record| record.edits.iter())
                .filter(|edited| edited.address == *address)
                .map(|edited| edited.ops.as_slice())
                .collect();
            if edits.is_empty() {
                continue;
            }
            let docs = over.get_mut(at).ok_or_else(|| lost("container"))?;
            let content = *self.contents.get(at).ok_or_else(|| lost("container"))?;
            let kind = self.kinds.get(at).ok_or_else(|| lost("container"))?.clone();
            let router = if docs.router.entries().is_empty() && content != Content::Keyed {
                head.router.clone()
            } else {
                docs.router.clone()
            };
            let index = if docs.index.shelves().is_empty() {
                head.index.clone()
            } else {
                docs.index.clone()
            };
            let directory = if docs.directory.shelves().is_empty() {
                head.directory.clone()
            } else {
                docs.directory.clone()
            };
            let mut reader = Over { view: docs, head };
            let mut fold = Fold::new(content, router, &head.maps, &mut reader);
            fold = match content {
                Content::List => fold.indexed(index),
                Content::Tree => fold.indexed(index).levels(levels(address)),
                Content::Keyed => fold.keyed(directory, kind),
                Content::Text | Content::Marks => fold,
            };
            for ops in &edits {
                if let Some(refused) = fold.record(ops, own).map_err(crate::fields::engine)? {
                    refusal.get_or_insert_with(|| crate::fields::engine(refused));
                }
            }
            let mut next = Inc::MAX;
            let folded = fold
                .finish(&UNBOUNDED, &mut next, 0)
                .map_err(crate::fields::engine)?;
            for chunk in folded.chunks {
                docs.chunks.insert(chunk.inc, chunk);
            }
            for ids in folded.ids {
                docs.ids.insert(ids.number, ids);
            }
            for slots in folded.slots {
                docs.slots.insert(slots.number, slots);
            }
            docs.router = folded.router;
            docs.index = folded.index;
            docs.directory = folded.directory;
        }
        Ok(refusal)
    }

    /// The view folded again from the head, when a record left it or a head landed.
    fn fresh(&mut self) -> Result<(), StorageError> {
        if !self.stale {
            return Ok(());
        }
        let mut over = vec![Docs::default(); self.head.len()];
        let records: Vec<&Pending> = self.records.values().collect();
        self.fold_into(&mut over, &records)?;
        self.folds.records += records.len() as u64;
        self.view = over;
        self.stale = false;
        self.folds.rebuilt += 1;
        Ok(())
    }

    /// The field's plain value as the device shows it: head ⊕ pending.
    pub fn read(&mut self) -> Result<Value, StorageError> {
        self.fresh()?;
        fold::render(&self.kind, &self.shown(&self.view)).map_err(crate::fields::engine)
    }

    /// The field's value as the deployment last answered it.
    pub fn head_value(&self) -> Result<Value, StorageError> {
        fold::render(&self.kind, &self.shown(&[])).map_err(crate::fields::engine)
    }

    /// Whether `client` sees a call of `of` committed at `sequence` in its base at `version`.
    const fn sees(version: u64, client: u32, of: u32, sequence: u64) -> bool {
        sequence <= version || of == client
    }

    /// B(`version`, `client`) (build5.md §9.1), as an overlay of the head: each doc a later
    /// landing replaced as it stood before the first of them, and over it every pending record,
    /// and every record of this device a later landing folded, that the client saw.
    fn base(&self, version: u64, client: u32) -> Result<Vec<Docs>, StorageError> {
        let mut over = vec![Docs::default(); self.head.len()];
        for (_, landing) in self.retained.range(version + 1..).rev() {
            for (at, docs) in &landing.replaced {
                if let Some(slot) = over.get_mut(*at) {
                    merge(slot, docs);
                }
            }
        }
        let mut seen: Vec<&Pending> = self
            .retained
            .range(version + 1..)
            .flat_map(|(_, landing)| landing.folded.iter())
            .chain(self.records.values())
            .filter(|record| Self::sees(version, client, record.client, record.sequence))
            .collect();
        seen.sort_by_key(|record| record.counter);
        self.fold_into(&mut over, &seen)?;
        Ok(over)
    }

    /// The landings past `version` and the other clients' calls committed past it: when there are
    /// any, the kernel runs the handler again on [`Containers::rebase`] (build5.md §9.3).
    #[must_use]
    pub fn window(&self, version: u64, client: u32) -> usize {
        self.retained.range(version + 1..).count()
            + self
                .records
                .values()
                .filter(|record| !Self::sees(version, client, record.client, record.sequence))
                .count()
    }

    fn edits(
        &mut self,
        written: &Value,
        version: u64,
        client: u32,
    ) -> Result<Vec<Edited>, StorageError> {
        let levels = levels(&[]);
        let author = self.author();
        let mut offs = self.offs;
        let mut edits = if self.window(version, client) == 0 {
            self.fresh()?;
            fold::diff(
                &self.kind,
                &self.shown(&self.view),
                written,
                author,
                &mut offs,
                levels,
            )
        } else {
            let base = self.base(version, client)?;
            fold::diff(
                &self.kind,
                &self.shown(&base),
                written,
                author,
                &mut offs,
                levels,
            )
        }
        .map_err(crate::fields::engine)?;
        self.offs = offs;
        if self.own.is_none() {
            for edited in &mut edits {
                for op in &mut edited.ops {
                    unresolved(op);
                }
            }
        }
        Ok(edits)
    }

    /// Writes the whole value `written` as `client`'s call, against its base at `version`: a
    /// record of the diff, or none when it changes nothing. Its keys and ids are minted now.
    pub fn write(
        &mut self,
        written: &Value,
        version: u64,
        client: u32,
    ) -> Result<Option<i64>, StorageError> {
        let edits = self.edits(written, version, client)?;
        if edits.is_empty() {
            return Ok(None);
        }
        self.counter += 1;
        self.sequence += 1;
        let record = Pending {
            counter: self.counter,
            client,
            sequence: self.sequence,
            edits,
            sent: false,
        };
        self.fresh()?;
        let mut view = std::mem::take(&mut self.view);
        let folded = self.fold_into(&mut view, &[&record]);
        self.view = view;
        if let Some(refused) = folded? {
            self.counter -= 1;
            self.sequence -= 1;
            self.stale = true;
            return Err(refused);
        }
        self.folds.records += 1;
        self.unsaved_records.insert(record.counter);
        self.records.insert(record.counter, record);
        Ok(Some(self.counter))
    }

    /// render(head ⊕ diff(B, `argument`)): the argument the handler runs on again when the
    /// window is not empty (build5.md §9.3).
    pub fn rebase(
        &mut self,
        argument: &Value,
        version: u64,
        client: u32,
    ) -> Result<Value, StorageError> {
        let base = self.base(version, client)?;
        let mut offs = self.offs;
        let edits = fold::diff(
            &self.kind,
            &self.shown(&base),
            argument,
            self.author(),
            &mut offs,
            levels(&[]),
        )
        .map_err(crate::fields::engine)?;
        self.fresh()?;
        let mut view = self.view.clone();
        let record = Pending {
            counter: self.counter + 1,
            client,
            sequence: self.sequence + 1,
            edits,
            sent: false,
        };
        self.fold_into(&mut view, &[&record])?;
        fold::render(&self.kind, &self.shown(&view)).map_err(crate::fields::engine)
    }

    /// A head lands as a clean jump: each container's docs the answer carries, by its address,
    /// replace the head's,
    /// its maps join the head's, the records stay pending. `own` is this writer's index once
    /// the field's dictionary gave it one; a key or id the pending records minted under `Own`
    /// names it from then on.
    pub fn jump(
        &mut self,
        heads: Vec<(Vec<String>, Head)>,
        own: Option<u32>,
    ) -> Result<(), StorageError> {
        if self.own.is_none() {
            self.own = own;
        }
        self.sequence += 1;
        let mut landing = Landing::default();
        for (address, head) in heads {
            let at = self
                .addresses
                .iter()
                .position(|held| *held == address)
                .ok_or_else(undeclared)?;
            let docs = self.head.get_mut(at).ok_or_else(|| lost("container"))?;
            let mut was = Docs {
                router: docs.router.clone(),
                index: docs.index.clone(),
                directory: docs.directory.clone(),
                ..Docs::default()
            };
            self.unsaved_shapes.insert(at);
            for chunk in head.chunks {
                self.unsaved_docs.insert((at, Doc::Chunk, chunk.inc));
                if let Some(old) = docs.chunks.insert(chunk.inc, chunk) {
                    was.chunks.insert(old.inc, old);
                }
            }
            for ids in head.ids {
                self.unsaved_docs.insert((at, Doc::Ids, ids.number));
                if let Some(old) = docs.ids.insert(ids.number, ids) {
                    was.ids.insert(old.number, old);
                }
            }
            for slots in head.slots {
                self.unsaved_docs.insert((at, Doc::Slots, slots.number));
                if let Some(old) = docs.slots.insert(slots.number, slots) {
                    was.slots.insert(old.number, old);
                }
            }
            for map in head.maps {
                self.unsaved_docs.insert((at, Doc::Chunk, map.inc));
                self.unsaved_maps.push((at, map.clone()));
                if let Some(old) = docs.chunks.remove(&map.inc) {
                    was.chunks.insert(old.inc, old);
                }
                docs.maps.insert(map);
            }
            docs.router = head.router;
            docs.index = head.index;
            docs.directory = head.directory;
            landing.replaced.push((at, was));
        }
        self.retained.insert(self.sequence, landing);
        self.stale = true;
        self.collect();
        Ok(())
    }

    /// A folded record leaves pending: the head holds it now. A live client that can name a
    /// version before the landing still bases on it.
    pub fn forget(&mut self, counter: i64) {
        let Some(record) = self.records.remove(&counter) else {
            return;
        };
        self.unsaved_records.insert(counter);
        if let Some((_, landing)) = self.retained.iter_mut().next_back() {
            landing.folded.push(record);
        }
        self.stale = true;
    }

    /// A record the deployment refused leaves the view; its revision is the caller's to keep
    /// (docs/spec/mutations/revisions.yaml).
    pub fn refuse(&mut self, counter: i64) -> Option<Pending> {
        let record = self.records.remove(&counter)?;
        self.unsaved_records.insert(counter);
        self.stale = true;
        Some(record)
    }

    /// The first `count` unsent records go on the wire: their ops, in counter order.
    pub fn send(&mut self, count: usize) -> Vec<(i64, Vec<Edited>)> {
        let mut out = Vec::new();
        for record in self.records.values_mut() {
            if out.len() == count {
                break;
            }
            if record.sent {
                continue;
            }
            record.sent = true;
            out.push((record.counter, record.edits.clone()));
        }
        out
    }

    /// A record on the wire the deployment answered not run, or whose call closed: it leads the
    /// next call byte for byte.
    pub fn keep(&mut self, counter: i64) {
        if let Some(record) = self.records.get_mut(&counter) {
            record.sent = false;
        }
    }

    #[must_use]
    pub fn floor(&self) -> u64 {
        self.acks.values().copied().min().unwrap_or(self.sequence)
    }

    /// `client` applied the transition at `sequence` (build5.md §9.2).
    pub fn ack(&mut self, client: u32, sequence: u64) {
        let held = self.acks.entry(client).or_insert(sequence);
        *held = (*held).max(sequence);
        self.collect();
    }

    /// `client`'s port closed: it names no version any more.
    pub fn leave(&mut self, client: u32) {
        self.acks.remove(&client);
        self.collect();
    }

    /// What changed since the last flush, for its store to write ([`crate::held::Field::flush`]'s
    /// layout, a doc of each container by its place among the field's).
    pub fn flush(&mut self) -> Result<Flush, StorageError> {
        let mut flush = Flush {
            head: Writing {
                containers: true,
                own: self.own,
                counter: self.counter,
                offs: self.offs,
            }
            .encode(),
            ..Flush::default()
        };
        for at in std::mem::take(&mut self.unsaved_shapes) {
            let docs = self.head.get(at).ok_or_else(|| lost("container"))?;
            flush.docs.push((
                ordinal(at)?,
                Doc::Container,
                0,
                Some(shape(&docs.router, &docs.index, &docs.directory)),
            ));
        }
        for (at, doc, number) in std::mem::take(&mut self.unsaved_docs) {
            let docs = self.head.get(at).ok_or_else(|| lost("container"))?;
            let bytes = match doc {
                Doc::Chunk => docs
                    .chunks
                    .get(&number)
                    .map(Chunk::encode)
                    .transpose()
                    .map_err(crate::fields::engine)?,
                Doc::Ids => docs.ids.get(&number).map(Ids::encode),
                Doc::Slots => docs.slots.get(&number).map(Slots::encode),
                Doc::Map | Doc::Container => None,
            };
            flush.docs.push((ordinal(at)?, doc, number, bytes));
        }
        for (at, map) in std::mem::take(&mut self.unsaved_maps) {
            flush
                .docs
                .push((ordinal(at)?, Doc::Map, map.inc, Some(mapped(&map))));
        }
        for counter in std::mem::take(&mut self.unsaved_records) {
            flush
                .records
                .push((counter, self.records.get(&counter).map(Pending::encode)));
        }
        Ok(flush)
    }

    /// The field its store's entries hold, of `kind`: the head's docs as stored, the records
    /// pending, none on the wire. It folds the view on its first read.
    pub fn open(kind: Kind, stored: &Stored) -> Result<Self, StorageError> {
        let writing = Writing::decode(&stored.head)?;
        let mut field = Self::empty(kind)?;
        field.own = writing.own;
        field.counter = writing.counter;
        field.offs = writing.offs;
        for (at, doc, number, bytes) in &stored.docs {
            let at = usize::try_from(*at).map_err(|_| lost("container"))?;
            let content = *field.contents.get(at).ok_or_else(|| lost("container"))?;
            let docs = field.head.get_mut(at).ok_or_else(|| lost("container"))?;
            let unread = |refusal: Refusal| super::flush::unread("a held doc", &refusal);
            match doc {
                Doc::Container => {
                    (docs.router, docs.index, docs.directory) = unshape(bytes)?;
                }
                Doc::Chunk if matches!(content, Content::List | Content::Tree) => {
                    docs.chunks
                        .insert(*number, Chunk::decode_list(bytes, *number).map_err(unread)?);
                }
                Doc::Chunk => {
                    docs.chunks
                        .insert(*number, Chunk::decode(bytes, *number).map_err(unread)?);
                }
                Doc::Ids => {
                    docs.ids
                        .insert(*number, Ids::decode(bytes, *number).map_err(unread)?);
                }
                Doc::Slots => {
                    docs.slots
                        .insert(*number, Slots::decode(bytes, *number).map_err(unread)?);
                }
                Doc::Map => docs.maps.insert(unmapped(bytes)?),
            }
        }
        for (_, bytes) in &stored.records {
            let record = Pending::decode(bytes)
                .map_err(|refusal| super::flush::unread("a held record", &refusal))?;
            field.records.insert(record.counter, record);
        }
        field.unsaved_shapes.clear();
        field.stale = true;
        Ok(field)
    }

    fn collect(&mut self) {
        let floor = self.floor();
        self.retained = self.retained.split_off(&(floor + 1));
    }
}

/// The index a fold reads `Own` as while the field's dictionary has given this writer none: the
/// view holds the writer's own keys and ids under it, so a diff over the view names them so.
const UNINDEXED: u32 = u32::MAX;

/// An op as a record carries it before the writer has an index: what it names of the writer's
/// own under [`UNINDEXED`] named `Own`, which every later fold resolves to the index it gets.
fn unresolved(op: &mut Op) {
    let id = |id: &mut ItemId| {
        if id.author.who == Who::Index(UNINDEXED) {
            id.author.who = Who::Own;
        }
    };
    let span = |span: &mut Span| {
        let unindexed = |element: &El| matches!(element, El::At(_, author) if author.who == Who::Index(UNINDEXED));
        if span.run.iter().any(unindexed) {
            span.run = span
                .run
                .iter()
                .map(|element| match element {
                    El::At(position, author) if author.who == Who::Index(UNINDEXED) => El::At(
                        *position,
                        Author {
                            who: Who::Own,
                            minter: author.minter,
                        },
                    ),
                    other => other.clone(),
                })
                .collect();
        }
    };
    match op {
        Op::Insert { spans, .. } | Op::Delete { spans } | Op::Mark { spans, .. } => {
            spans.iter_mut().for_each(span);
        }
        Op::Put { spans, items } => {
            spans.iter_mut().for_each(span);
            for item in items.iter_mut() {
                id(&mut item.id);
            }
        }
        Op::Nest {
            parent,
            spans,
            items,
        } => {
            parent.iter_mut().for_each(id);
            spans.iter_mut().for_each(span);
            for item in items.iter_mut() {
                id(&mut item.id);
            }
        }
        Op::Drop { id: item } | Op::Set { id: item, .. } => id(item),
        Op::Move { id: item, span: at } => {
            id(item);
            span(at);
        }
        Op::Hang {
            id: item,
            parent,
            span: at,
        } => {
            id(item);
            parent.iter_mut().for_each(id);
            span(at);
        }
        Op::Keyed { .. } => {}
    }
}

#[cold]
#[inline(never)]
fn undeclared() -> StorageError {
    StorageError::Decode {
        expected: "an address the field's kind declares",
        index: 0,
        got: "an undeclared container".to_owned(),
    }
}

fn ordinal(at: usize) -> Result<u32, StorageError> {
    u32::try_from(at).map_err(|_| lost("container"))
}

impl Pending {
    /// Its bytes in its store: `zig(counter) uv(edits) (uv(address) str* lp(row))*`.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Bytes::new();
        out.i64(self.counter);
        out.count(self.edits.len());
        for edited in &self.edits {
            out.count(edited.address.len());
            for key in &edited.address {
                out.str(key);
            }
            out.bytes(
                &Row {
                    ops: edited.ops.clone(),
                }
                .encode(),
            );
        }
        out.finish()
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let counter = reader.i64()?;
        let n = reader.count()?;
        let mut edits = Vec::with_capacity(n.min(reader.rest().len()));
        for _ in 0..n {
            let keys = reader.count()?;
            let mut address = Vec::with_capacity(keys.min(reader.rest().len()));
            for _ in 0..keys {
                address.push(reader.str()?);
            }
            let ops = Row::decode(reader.slice()?)?.ops;
            edits.push(Edited { address, ops });
        }
        reader.finish()?;
        Ok(Self {
            counter,
            client: 0,
            sequence: 0,
            edits,
            sent: false,
        })
    }
}

/// `docs` over `into`: each doc it holds replaces `into`'s, and its router, index and directory
/// when it holds any.
fn merge(into: &mut Docs, docs: &Docs) {
    for (inc, chunk) in &docs.chunks {
        into.chunks.insert(*inc, chunk.clone());
    }
    for (number, ids) in &docs.ids {
        into.ids.insert(*number, ids.clone());
    }
    for (number, slots) in &docs.slots {
        into.slots.insert(*number, slots.clone());
    }
    if !docs.router.entries().is_empty() {
        into.router = docs.router.clone();
    }
    if !docs.index.shelves().is_empty() {
        into.index = docs.index.clone();
    }
    if !docs.directory.shelves().is_empty() {
        into.directory = docs.directory.clone();
    }
}
