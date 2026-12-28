//! docs/spec/fields/log.yaml, Viewed

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound;
use std::rc::Rc;
use std::sync::Arc;

use rustc_hash::{FxHashMap, FxHashSet};
use sequence::chunk::ChosenSet;
use sequence::chunk::codec::{self, Chunk};
use sequence::chunk::fold::{
    self, Chunks, Content, Doc as Read, Edited, Fold, Names, Scratch, Touch, Unchanged, View, Views,
};
use sequence::chunk::items::{Ids, Index, Item, ItemId, Items, Placed};
use sequence::chunk::key::{Author, Inc, Run, Tie, Who, resolve};
use sequence::chunk::keyed::{Directory, Edit, Slot, Slots};
use sequence::chunk::list;
use sequence::chunk::map::{Map, Maps};
use sequence::chunk::op::Op;
use sequence::chunk::pages::Page;
use sequence::chunk::rank::{PRINCIPAL, Rank as Framed};
use sequence::chunk::router::{Entry, Router};
use sequence::chunk::text::{Span, Text, count};
use sequence::chunk::values::{Valued, Values};
use sequence::{Kind, Writer};

use own::Own;
use value::{Reader, Refusal, Value, Writer as Bytes};

use crate::held::fine::Fine;
use crate::held::flush::Doc;
use crate::held::paged::Paged;
use crate::held::readers::Readers;
use crate::held::record::{Answer, Dot, Emptied, Mutation, Pair, Phase, Place, Stage, Version};

use super::owners::{Owners, Retired};
use super::session;
use super::{BOUND, Shows};
use crate::error::StorageError;
use crate::held::undo::undone;
use crate::held::view::{inc_of, lost};

mod cut;
mod folds;
mod follow;
mod named;
mod own;
mod peer;
mod read;
mod rekey;
mod rerank;
mod send;
mod stored;
mod write;

pub use follow::Written;
pub use write::Unkeyed;
pub(crate) use write::again;

#[cfg(feature = "counters")]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Room {
    pub(crate) capacity: usize,
    pub(crate) slot: usize,
}

#[cfg(feature = "counters")]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tables {
    pub(crate) placed: Room,
    pub reads: Room,
    pub(crate) ranks: usize,
    pub(crate) unsaved: usize,
}

#[derive(Clone, Debug, Default)]
pub struct Head {
    pub router: Router,
    pub chunks: Vec<Chunk>,
    pub ids: Vec<Ids>,
    pub slots: Vec<Slots>,
    pub index: Index,
    pub directory: Directory,
    pub maps: Vec<Map>,
    pub valued: Valued,
    pub values: Vec<Values>,
}

#[derive(Clone, Debug, Default)]
pub struct Docs {
    pub router: Router,
    pub maps: Maps,
    pub chunks: FxHashMap<Inc, Chunk>,
    pub ids: FxHashMap<Inc, Ids>,
    pub slots: FxHashMap<Inc, Slots>,
    pub index: Index,
    pub directory: Directory,
    /// docs/spec/fields/log.yaml, Valued
    pub valued: Valued,
    pub values: FxHashMap<Inc, Values>,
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

    fn values(&mut self, number: Inc) -> Result<Values, sequence::Error> {
        Ok(self
            .values
            .get(&number)
            .cloned()
            .unwrap_or_else(|| Values::new(number)))
    }
}

/// docs/spec/fields/held.yaml, Stale
struct Over<'a> {
    view: &'a mut Docs,
    ground: Option<&'a Docs>,
    head: &'a Docs,
    moved: FxHashSet<Read>,
    valued: FxHashSet<Inc>,
}

impl Over<'_> {
    fn moving(&mut self, doc: Read) -> Result<(), sequence::Error> {
        if self.moved.insert(doc) {
            Ok(())
        } else {
            Err(reread())
        }
    }
}

impl Chunks for Over<'_> {
    fn read(&mut self, inc: Inc) -> Result<Chunk, sequence::Error> {
        if let Some(chunk) = self.view.chunks.remove(&inc) {
            self.moving(Read::Chunk(inc))?;
            return Ok(chunk);
        }
        Ok(self
            .ground
            .and_then(|ground| ground.chunks.get(&inc))
            .cloned()
            .unwrap_or_else(|| self.head.clone_read(inc)))
    }

    fn ids(&mut self, number: Inc) -> Result<Ids, sequence::Error> {
        if let Some(ids) = self.view.ids.remove(&number) {
            self.moving(Read::Ids(number))?;
            return Ok(ids);
        }
        Ok(self
            .ground
            .and_then(|ground| ground.ids.get(&number))
            .or_else(|| self.head.ids.get(&number))
            .cloned()
            .unwrap_or_else(|| Ids::new(number, Vec::new())))
    }

    fn slots(&mut self, number: Inc) -> Result<Slots, sequence::Error> {
        if let Some(slots) = self.view.slots.remove(&number) {
            self.moving(Read::Slots(number))?;
            return Ok(slots);
        }
        Ok(self
            .ground
            .and_then(|ground| ground.slots.get(&number))
            .or_else(|| self.head.slots.get(&number))
            .cloned()
            .unwrap_or_else(|| Slots::new(number, Vec::new())))
    }

    fn values(&mut self, number: Inc) -> Result<Values, sequence::Error> {
        if let Some(values) = self.view.values.remove(&number) {
            self.valued.insert(number);
            return Ok(values);
        }
        Ok(self
            .ground
            .and_then(|ground| ground.values.get(&number))
            .or_else(|| self.head.values.get(&number))
            .cloned()
            .unwrap_or_else(|| Values::new(number)))
    }

    fn unchanged(&mut self, doc: Unchanged) {
        match doc {
            Unchanged::Chunk(chunk) => {
                if self.moved.remove(&Read::Chunk(chunk.inc)) {
                    self.view.chunks.insert(chunk.inc, chunk);
                }
            }
            Unchanged::Ids(ids) => {
                if self.moved.remove(&Read::Ids(ids.number)) {
                    self.view.ids.insert(ids.number, ids);
                }
            }
            Unchanged::Slots(slots) => {
                if self.moved.remove(&Read::Slots(slots.number)) {
                    self.view.slots.insert(slots.number, slots);
                }
            }
            Unchanged::Values(values) => {
                if self.valued.remove(&values.number) {
                    self.view.values.insert(values.number, values);
                }
            }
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

    /// docs/spec/fields/merge.yaml, Born
    fn empty(content: Content, next: &mut Inc) -> Result<Self, StorageError> {
        *next += 1;
        let number = *next;
        let mut docs = Self {
            router: Router::new(vec![Entry {
                inc: number,
                version: 0,
                chars: 0,
            }]),
            ..Self::default()
        };
        match content {
            Content::Keyed => {
                docs.router = Router::default();
                docs.directory = Directory::empty(number);
            }
            Content::List | Content::Tree => {
                docs.chunks.insert(
                    number,
                    Chunk::list(number, Text::default(), Items::default()),
                );
                let empty = ItemId {
                    author: Author::deployment(Who::Index(0)),
                    counter: 0,
                };
                let (index, ids) = list::index(Vec::new(), &BOUND, next, 0, empty)
                    .map_err(crate::fields::engine)?;
                docs.index = index;
                for ids in ids {
                    docs.ids.insert(ids.number, ids);
                }
            }
            Content::Marks => {
                *next += 1;
                docs.valued = Valued::empty(*next);
                docs.values.insert(*next, Values::new(*next));
            }
            Content::Text => {}
        }
        Ok(docs)
    }

    /// docs/spec/fields/kinds.yaml, Composed
    pub fn item(content: Content) -> Result<Self, StorageError> {
        Self::floored(content, 0)
    }

    fn answered(self, maps: Vec<Map>) -> Head {
        Head {
            router: self.router,
            chunks: self.chunks.into_values().collect(),
            ids: self.ids.into_values().collect(),
            slots: self.slots.into_values().collect(),
            index: self.index,
            directory: self.directory,
            maps,
            valued: self.valued,
            values: self.values.into_values().collect(),
        }
    }

    /// docs/spec/fields/log.yaml, Reseeded
    fn floored(content: Content, floor: Inc) -> Result<Self, StorageError> {
        let mut next = floor;
        let mut docs = Self::empty(content, &mut next)?;
        if matches!(content, Content::Text | Content::Marks) {
            let first = floor + fold::FIRST;
            docs.chunks
                .insert(first, Chunk::new(first, Text::default()));
        }
        Ok(docs)
    }

    /// docs/spec/fields/log.yaml, Reseeded
    fn blanks(floor: Inc) -> Result<Box<[Self; 4]>, StorageError> {
        Ok(Box::new([
            Self::floored(Content::Text, floor)?,
            Self::floored(Content::Marks, floor)?,
            Self::floored(Content::List, floor)?,
            Self::floored(Content::Tree, floor)?,
        ]))
    }

    /// docs/spec/fields/kinds.yaml, Composed
    pub(super) fn last(&self) -> Inc {
        self.router
            .entries()
            .iter()
            .map(|entry| entry.inc)
            .chain(self.index.shelves().iter().map(|shelf| shelf.number))
            .chain(self.valued.shelves.iter().map(|shelf| shelf.number))
            .max()
            .unwrap_or(fold::FIRST)
    }

    pub(super) fn named<'a>(
        &self,
        chunks: impl Iterator<Item = &'a Chunk>,
    ) -> FxHashMap<Inc, Values> {
        let mut out: FxHashMap<Inc, Values> = FxHashMap::default();
        let mut ids: Vec<u32> = chunks
            .flat_map(|chunk| chunk.marks.stretches.iter().map(|stretch| stretch.id))
            .collect();
        ids.sort_unstable();
        ids.dedup();
        for id in ids {
            let Some(number) = self.valued.find(id) else {
                continue;
            };
            let Some(entry) = self.values.get(&number).and_then(|values| {
                let at = values
                    .entries
                    .binary_search_by_key(&id, |entry| entry.id)
                    .ok()?;
                values.entries.get(at)
            }) else {
                continue;
            };
            out.entry(number)
                .or_insert_with(|| Values::new(number))
                .entries
                .push(entry.clone());
        }
        out
    }
}

/// docs/spec/fields/kinds.yaml, Composed
pub(super) type Layer = BTreeMap<usize, Docs>;

/// docs/spec/fields/kinds.yaml, Composed
#[derive(Clone, Debug)]
pub struct Container {
    pub address: Vec<String>,
    pub content: Content,
    pub kind: Kind,
    pub head: Docs,
}

/// docs/spec/sync/push.yaml, Lost
#[derive(Clone, Debug)]
pub struct Draft {
    pub counter: i64,
    pub mutation: Mutation,
    pub client: u32,
    pub sequence: u64,
    pub edits: Vec<Edited>,
    pub stage: Stage,
    pub writer: Option<Writer>,
    pub pair: Pair,
    pub author: Option<u32>,
    /// docs/spec/sync/peers.yaml, Indexed
    pub slot: u32,
    /// docs/spec/sync/peers.yaml, Ranked; docs/spec/fields/merge.yaml, Last
    seat: Seat,
    /// docs/spec/fields/log.yaml, Removed
    pub emptied: Emptied,
    /// docs/spec/fields/log.yaml, Removed
    pub began: bool,
}

/// docs/spec/fields/merge.yaml, Last; docs/spec/sync/peers.yaml, Ranked
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Seat {
    Alone,
    Framed(Roomed),
}

/// docs/spec/sync/peers.yaml, Folded
pub(super) type Rank = (u64, u32, u64, i64);

pub type Roomed = ([u8; PRINCIPAL], sequence::room::Rank);

/// docs/spec/sync/peers.yaml, Folded
fn room_rank(rank: &sequence::room::Rank) -> Rank {
    let depth = rank.depth & ((1 << 62) - 1);
    let device = u64::from(rank.author.device);
    (
        (u64::from(rank.era.successions) << 32) | u64::from(rank.era.removals),
        u32::try_from(depth >> 30).unwrap_or(u32::MAX),
        ((depth & ((1 << 30) - 1)) << 34) | (u64::from(rank.author.account) << 2) | (device >> 30),
        i64::try_from(((device & ((1 << 30) - 1)) << 32) | u64::from(rank.turn))
            .unwrap_or(i64::MAX),
    )
}

type Move = (Arc<[u8]>, Option<Value>, i64);

/// docs/spec/fields/held.yaml, Jumped
enum Moved {
    Fold,
    Keep,
    Put(Option<Value>, i64),
}

const ALONE: u32 = u32::MAX;

/// docs/spec/fields/held.yaml, Floored
#[derive(Clone, Debug, Default)]
struct Landed {
    replaced: Vec<(usize, Docs)>,
    undo: Vec<Undo>,
    folded: Vec<Rc<Draft>>,
}

/// docs/spec/fields/held.yaml, Undone
#[derive(Clone, Debug)]
struct Undo {
    at: usize,
    content: Content,
    was: Docs,
    now: Docs,
    touched: Vec<Inc>,
    ops: std::cell::OnceCell<Vec<Op>>,
}

impl Undo {
    /// docs/spec/fields/kinds.yaml, Composed
    fn ops(&self, kind: Option<&Kind>) -> Result<&[Op], StorageError> {
        if let Some(ops) = self.ops.get() {
            return Ok(ops);
        }
        let made = undone((self.content, kind), &self.was, &self.now, &self.touched)?;
        Ok(self.ops.get_or_init(|| made))
    }
}

impl Landed {
    fn encode(&self, containers: &BTreeMap<usize, Container>) -> Result<Vec<u8>, StorageError> {
        let mut out = Bytes::new();
        out.count(self.replaced.len());
        for (at, docs) in &self.replaced {
            out.u32(ordinal(*at)?);
            write_docs(&mut out, docs)?;
        }
        let edits = self
            .undo
            .iter()
            .map(|each| {
                let held = containers.get(&each.at).ok_or_else(|| lost("container"))?;
                Ok(Edited {
                    address: held.address.clone(),
                    ops: each.ops(Some(&held.kind))?.to_vec(),
                })
            })
            .collect::<Result<Vec<_>, StorageError>>()?;
        out.bytes(&session::written(&edits, &session::Dialect::Stored, None)?);
        out.count(self.folded.len());
        for record in &self.folded {
            out.bytes(&record.encode()?);
        }
        Ok(out.finish())
    }

    fn decode(bytes: &[u8], field: &Containers) -> Result<Self, StorageError> {
        let unread = |refusal: Refusal| StorageError::unread("a held landing", &refusal);
        let mut reader = Reader::new(bytes);
        let mut landing = Self::default();
        for _ in 0..reader.count().map_err(unread)? {
            let at =
                usize::try_from(reader.u32().map_err(unread)?).map_err(|_| lost("container"))?;
            let listed = matches!(field.at(at)?.content, Content::List | Content::Tree);
            landing.replaced.push((at, read_docs(&mut reader, listed)?));
        }
        let edits = session::read(
            reader.slice().map_err(unread)?,
            &mut codec::Names::named(0, None),
        )
        .map_err(unread)?;
        for mut edited in edits {
            session::unspell(&mut edited.ops);
            let at = field
                .slot(&edited.address)
                .ok_or_else(|| lost("container"))?;
            landing.undo.push(Undo {
                at,
                content: field.at(at)?.content,
                was: Docs::default(),
                now: Docs::default(),
                touched: Vec::new(),
                ops: std::cell::OnceCell::from(edited.ops),
            });
        }
        for _ in 0..reader.count().map_err(unread)? {
            landing.folded.push(Rc::new(
                Draft::decode(reader.slice().map_err(unread)?).map_err(unread)?,
            ));
        }
        reader.finish().map_err(unread)?;
        Ok(landing)
    }

    /// docs/spec/fields/held.yaml, Undone
    fn keep(
        &mut self,
        (at, content): (usize, Content),
        was: Docs,
        (now, touched): (&Docs, &[Inc]),
        whole: bool,
    ) {
        if content == Content::Keyed || whole {
            self.replaced.push((at, was));
            return;
        }
        if was.chunks.is_empty() && touched.is_empty() {
            return;
        }
        let mut after = Docs {
            chunks: touched
                .iter()
                .filter_map(|inc| Some((*inc, now.chunks.get(inc)?.clone())))
                .collect(),
            ..Docs::default()
        };
        if matches!(content, Content::List | Content::Tree) {
            after.index = now.index.clone();
            after.ids.clone_from(&now.ids);
        }
        self.undo.push(Undo {
            at,
            content,
            was,
            now: after,
            touched: touched.to_vec(),
            ops: std::cell::OnceCell::new(),
        });
    }
}

#[derive(Debug, Default)]
pub struct Folds {
    pub records: u64,
    pub rebuilt: u64,
    pub moved: u64,
    pub spread: u64,
    pub stepped: u64,
    pub widest: u64,
    pub changed: u64,
    pub resets: u64,
    pub walked: u64,
    pub chunks: u64,
    pub whole: u64,
    pub tightened: u64,
    pub summed: u64,
    pub reranked: u64,
    /// docs/spec/fields/held.yaml, Reranked
    pub unpassed: u64,
    /// docs/spec/fields/held.yaml, Reranked
    pub reframed: u64,
    /// docs/spec/fields/merge.yaml, Last
    pub lent: u64,
    /// docs/spec/fields/merge.yaml, Last; docs/spec/principles.yaml, Cost
    pub lending: u64,
    /// docs/spec/fields/held.yaml, Reranked
    pub repainted: u64,
    pub unwritten: u64,
    pub named: u64,
    /// docs/spec/sync/reclaim.yaml, Owners
    pub renamed: u64,
    pub recut: u64,
    pub across: u64,
    pub bases: u64,
    pub based: u64,
    pub pending: u64,
    pub rebased: u64,
    pub asked: u64,
    pub reads: u64,
    pub sharing: u64,
    /// docs/spec/fields/log.yaml, Matched
    pub aligned: u64,
    pub keyed: u64,
    pub span: u64,
    pub edits: u64,
    pub steps: u64,
    items: Itemwise,
}

/// docs/spec/fields/log.yaml, Repointed
pub(super) struct Base {
    over: Layer,
    before: Layer,
    window: BTreeSet<usize>,
    folded: u64,
}

/// docs/spec/fields/base.yaml, Device
pub(super) struct Kept {
    version: u64,
    client: u32,
    at: u64,
    last: Option<Rank>,
    base: Base,
}

#[derive(Default)]
struct Traces {
    docs: Vec<(Dot, usize, Read)>,
    spans: Vec<(Dot, usize, std::ops::Range<usize>)>,
    names: Names,
    written: Vec<(usize, Read)>,
    /// docs/spec/fields/kinds.yaml, Composed
    order: Vec<(usize, usize, usize)>,
    moved: FxHashSet<Read>,
    scratch: Scratch,
    spelling: Vec<u8>,
    /// docs/spec/fields/held.yaml, Reranked
    blocked: usize,
}

impl Traces {
    fn empty(&mut self) {
        self.blocked = 0;
        self.docs.clear();
        self.spans.clear();
        self.names.clear();
        self.written.clear();
    }

    fn add(&mut self, dot: Dot, at: usize, fold: &mut Fold<'_>) {
        self.blocked += fold.take_blocked();
        let (docs, names) = fold.traced();
        self.docs.extend(docs.map(|doc| (dot, at, doc)));
        if !names.is_empty() {
            self.spans.push((dot, at, names));
        }
    }

    fn each(&self) -> impl Iterator<Item = (Dot, usize, &Arc<[u8]>, Touch)> {
        self.spans.iter().flat_map(|(dot, at, range)| {
            self.names
                .of(range.clone())
                .map(|(name, touch)| (*dot, *at, name, touch))
        })
    }
}

type Adds<'a> = FxHashMap<usize, FxHashMap<&'a [u8], (bool, Rank)>>;

struct Effects<'a> {
    last: &'a FxHashMap<(usize, Read), Rank>,
    named: &'a FxHashSet<usize>,
    clashed: &'a FxHashSet<usize>,
    itemized: &'a FxHashSet<usize>,
    adds: &'a Adds<'a>,
    leaving: bool,
}

#[derive(Debug, Default)]
struct Itemwise {
    resets: FxHashMap<(usize, ItemId), Option<Placed>>,
    /// docs/spec/fields/log.yaml, Itemized
    loose: FxHashSet<Dot>,
    tighten: BTreeSet<Dot>,
}

/// docs/spec/fields/log.yaml, Sown
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Seed {
    Landed,
    /// docs/spec/fields/log.yaml, Flipped
    Own,
    Stood,
}

/// docs/spec/sync/peers.yaml, Indexed
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Refold {
    #[default]
    Fresh,
    Stale,
    Renamed,
}

impl Refold {
    const fn stale(self) -> bool {
        !matches!(self, Self::Fresh)
    }

    const fn mark(&mut self, stale: bool) {
        if stale && matches!(self, Self::Fresh) {
            *self = Self::Stale;
        }
    }
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "independent facts of the field: its raw value, owners, shown and token unsaved"
)]
pub struct Containers {
    pub kind: Kind,
    /// docs/spec/fields/kinds.yaml, Composed
    pub containers: BTreeMap<usize, Container>,
    slots: BTreeMap<Vec<String>, usize>,
    /// docs/spec/fields/kinds.yaml, Composed
    next_slot: usize,
    /// docs/spec/fields/kinds.yaml, Composed
    blanks: Box<[Docs; 4]>,
    /// docs/spec/fields/log.yaml, Reseeded
    floor: Inc,
    view: Layer,
    refold: Refold,
    readers: Readers,
    traces: Option<Box<Traces>>,
    closure: Option<Box<folds::Closure>>,
    rows: session::Rows,
    fine: Box<Fine>,
    /// docs/spec/fields/held.yaml, Reranked
    ranks: BTreeSet<(Rank, Dot)>,
    dirty: FxHashSet<(usize, Read)>,
    unnoted: Vec<(usize, Read)>,
    replaced: FxHashSet<(usize, Read)>,
    added: FxHashSet<(usize, Read)>,
    reshaped: BTreeSet<usize>,
    retired: BTreeSet<(usize, Inc)>,
    /// docs/spec/fields/kinds.yaml, Composed
    parted: FxHashSet<(usize, ItemId)>,
    was: Layer,
    landed: Vec<Rc<Draft>>,
    unfolded: u64,
    pub own: Option<u32>,
    pub tie: Tie,
    /// docs/spec/sync/reclaim.yaml, Owners
    pub owners: Owners,
    pub counter: i64,
    pub offs: i64,
    /// docs/spec/sync/reclaim.yaml, Ahead
    pub copied: Option<u32>,
    pub records: Own,
    pub foreign: FxHashMap<Dot, Draft>,
    placed_at: std::collections::BTreeSet<(u64, Dot)>,
    /// docs/spec/sync/peers.yaml, Indexed
    pub members: session::Members,
    /// docs/spec/sync/peers.yaml, Indexed
    indexes: BTreeMap<u32, u32>,
    /// docs/spec/fields/held.yaml, Moved
    shifted: std::cell::Cell<bool>,
    pub windowed: std::cell::Cell<u64>,
    /// docs/spec/fields/held.yaml, Stepped
    unsent: i64,
    pub sequence: u64,
    /// docs/spec/fields/base.yaml, Restart
    stands: Shows,
    /// docs/spec/fields/base.yaml, Restart
    token: u64,
    opened: u64,
    /// docs/spec/fields/base.yaml, Restart
    carried: u64,
    /// docs/spec/fields/base.yaml, Restart
    rekeyed_carried: u64,
    retained: BTreeMap<u64, Landed>,
    kept: Option<Box<Kept>>,
    pub acks: BTreeMap<u32, u64>,
    /// docs/spec/sync/peers.yaml, Placed
    pub(crate) fed: BTreeMap<sequence::Writer, i64>,
    /// docs/spec/sync/peers.yaml, Placed
    rooms: BTreeMap<sequence::Writer, usize>,
    pub folds: Box<Folds>,
    /// docs/spec/fields/log.yaml, Raw
    pub raw: Option<Box<Value>>,
    pub(crate) seed: Seed,
    /// docs/spec/fields/log.yaml, Digested
    pub origin: Option<Origin>,
    /// docs/spec/fields/log.yaml, Reseeded
    pub control: Option<Version>,
    unsaved_docs: BTreeSet<(usize, Doc, Inc)>,
    unsaved_shapes: BTreeSet<usize>,
    unsaved_directories: BTreeSet<usize>,
    unsaved_records: Vec<Dot>,
    /// docs/spec/mutations/revisions.yaml, Shown
    unsaved_landings: BTreeSet<u64>,
    stored_landings: BTreeSet<u64>,
    unsaved_raw: bool,
    unsaved_owners: bool,
    unsaved_shown: bool,
    pub(crate) unsaved_token: bool,
    paged: Paged,
}

/// docs/spec/fields/log.yaml, Digested
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Origin {
    pub digest: u128,
    pub named: bool,
}

/// docs/spec/fields/kinds.yaml, Composed
pub(super) fn kind_at(kind: &Kind, address: &[String]) -> Result<Kind, StorageError> {
    let mut at = kind;
    for key in address {
        at = match at {
            Kind::List(item) | Kind::Tree(item) if key.starts_with('$') => item,
            Kind::Map(fields) => fields
                .iter()
                .find_map(|(name, inner)| (name == key).then_some(inner))
                .ok_or_else(|| lost("container at an address"))?,
            _ => return Err(lost("container at an address")),
        };
    }
    Ok(at.clone())
}

/// docs/spec/fields/kinds.yaml, Composed
pub(super) fn itemized(address: &[String]) -> bool {
    address.iter().any(|key| key.starts_with('$'))
}

/// docs/spec/fields/kinds.yaml, Composed
fn readdressed(address: &[String], from: u32, to: u32) -> Option<Vec<String>> {
    let mut out: Option<Vec<String>> = None;
    for (at, key) in address.iter().enumerate() {
        let Some(id) = key.strip_prefix('$').and_then(ItemId::decode) else {
            continue;
        };
        if id.author.who() == Who::Index(from) {
            let out = out.get_or_insert_with(|| address.to_vec());
            if let Some(slot) = out.get_mut(at) {
                *slot = fold::segment(ItemId {
                    author: Author::new(Who::Index(to), id.author.minter()),
                    counter: id.counter,
                });
            }
        }
    }
    out
}

/// docs/spec/fields/kinds.yaml, Composed
struct Viewed<'a> {
    router: &'a Router,
    maps: &'a Maps,
    chunks: Vec<&'a Chunk>,
    ids: Vec<&'a Ids>,
    slots: Vec<&'a Slots>,
    values: Vec<&'a Values>,
}

impl<'a> Viewed<'a> {
    fn of(head: &'a Docs, layers: &[Option<&'a Docs>; 2]) -> Self {
        let layers = || layers.iter().copied().flatten();
        let router = layers()
            .find(|docs| !docs.router.entries().is_empty())
            .map_or(&head.router, |docs| &docs.router);
        let index = layers()
            .find(|docs| !docs.index.shelves().is_empty())
            .map_or(&head.index, |docs| &docs.index);
        let directory = layers()
            .find(|docs| !docs.directory.shelves().is_empty())
            .map_or(&head.directory, |docs| &docs.directory);
        Self {
            router,
            maps: &head.maps,
            chunks: router
                .entries()
                .iter()
                .filter_map(|entry| {
                    layers()
                        .find_map(|docs| docs.chunks.get(&entry.inc))
                        .or_else(|| head.chunks.get(&entry.inc))
                })
                .collect(),
            ids: index
                .shelves()
                .iter()
                .filter_map(|shelf| {
                    layers()
                        .find_map(|docs| docs.ids.get(&shelf.number))
                        .or_else(|| head.ids.get(&shelf.number))
                })
                .collect(),
            slots: directory
                .shelves()
                .iter()
                .filter_map(|shelf| {
                    layers()
                        .find_map(|docs| docs.slots.get(&shelf.number))
                        .or_else(|| head.slots.get(&shelf.number))
                })
                .collect(),
            values: head
                .valued
                .shelves
                .iter()
                .filter_map(|shelf| {
                    layers()
                        .find_map(|docs| docs.values.get(&shelf.number))
                        .or_else(|| head.values.get(&shelf.number))
                })
                .collect(),
        }
    }

    fn view(&self) -> View<'_> {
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

/// docs/spec/fields/kinds.yaml, Composed
pub(super) struct Shown<'a> {
    kind: &'a Kind,
    slots: &'a BTreeMap<Vec<String>, usize>,
    views: FxHashMap<usize, Viewed<'a>>,
    blanks: [Viewed<'a>; 4],
    floor: Inc,
}

impl Views for Shown<'_> {
    fn floor(&self) -> Inc {
        self.floor
    }

    fn view(&self, address: &[String]) -> Result<View<'_>, sequence::Error> {
        let held = self
            .slots
            .get(address)
            .and_then(|at| self.views.get(at))
            .map(Viewed::view);
        if let Some(view) = held {
            return Ok(view);
        }
        let unheld = || sequence::Error::mismatch("a container the held field does not hold");
        if !itemized(address) {
            return Err(unheld());
        }
        let [text, marks, list, tree] = &self.blanks;
        match kind_at(self.kind, address).map_err(|_| unheld())? {
            Kind::Text => Ok(text.view()),
            Kind::Rich => Ok(marks.view()),
            Kind::List(_) => Ok(list.view()),
            Kind::Tree(_) => Ok(tree.view()),
            _ => Err(unheld()),
        }
    }
}

impl Containers {
    /// docs/spec/fields/merge.yaml, Born
    pub fn empty(kind: Kind) -> Result<Self, StorageError> {
        Self::first(kind, &mut 0)
    }

    /// docs/spec/fields/merge.yaml, Born
    pub(super) fn first(kind: Kind, next: &mut Inc) -> Result<Self, StorageError> {
        let mut containers = BTreeMap::new();
        let mut slots = BTreeMap::new();
        for (at, address) in fold::addresses(&kind).into_iter().enumerate() {
            let inner = kind_at(&kind, &address)?;
            let content = Content::of(&inner).map_err(crate::fields::engine)?;
            slots.insert(address.clone(), at);
            containers.insert(
                at,
                Container {
                    address,
                    content,
                    kind: inner,
                    head: Docs::empty(content, next)?,
                },
            );
        }
        let roots = containers.len();
        Ok(Self {
            kind,
            containers,
            slots,
            next_slot: roots,
            blanks: Docs::blanks(0)?,
            floor: 0,
            view: Layer::new(),
            refold: Refold::Fresh,
            readers: Readers::default(),
            traces: None,
            closure: None,
            rows: session::Rows::default(),
            fine: Box::default(),
            ranks: BTreeSet::new(),
            dirty: FxHashSet::default(),
            unnoted: Vec::new(),
            replaced: FxHashSet::default(),
            added: FxHashSet::default(),
            reshaped: BTreeSet::new(),
            retired: BTreeSet::new(),
            parted: FxHashSet::default(),
            was: Layer::new(),
            landed: Vec::new(),
            unfolded: 0,
            own: None,
            tie: 0,
            owners: Owners::default(),
            counter: 0,
            offs: 1,
            copied: None,
            records: Own::default(),
            foreign: FxHashMap::default(),
            placed_at: std::collections::BTreeSet::new(),
            members: session::Members::default(),
            indexes: BTreeMap::new(),
            shifted: std::cell::Cell::new(false),
            unsent: 0,
            windowed: std::cell::Cell::new(0),
            sequence: 0,
            stands: Shows::Head,
            token: 0,
            opened: 0,
            carried: 0,
            rekeyed_carried: 0,
            retained: BTreeMap::new(),
            kept: None,
            acks: BTreeMap::new(),
            fed: BTreeMap::new(),
            rooms: BTreeMap::new(),
            folds: Box::default(),
            raw: None,
            seed: Seed::Landed,
            origin: None,
            control: None,
            unsaved_docs: BTreeSet::new(),
            unsaved_shapes: (0..roots).collect(),
            unsaved_directories: (0..roots).collect(),
            unsaved_records: Vec::new(),
            unsaved_landings: BTreeSet::new(),
            stored_landings: BTreeSet::new(),
            unsaved_raw: false,
            unsaved_owners: false,
            unsaved_shown: false,
            unsaved_token: false,
            paged: Paged::default(),
        })
    }

    /// docs/spec/fields/log.yaml, Itemized
    pub(super) fn itemwise(&self, at: usize, doc: &Read) -> bool {
        matches!(doc, Read::Chunk(_))
            && matches!(
                self.containers.get(&at).map(|held| &held.content),
                Some(Content::List | Content::Tree)
            )
    }

    /// docs/spec/fields/kinds.yaml, Composed
    pub(super) fn at(&self, at: usize) -> Result<&Container, StorageError> {
        self.containers.get(&at).ok_or_else(|| lost("container"))
    }

    pub(super) fn at_mut(&mut self, at: usize) -> Result<&mut Container, StorageError> {
        self.containers
            .get_mut(&at)
            .ok_or_else(|| lost("container"))
    }

    /// docs/spec/fields/kinds.yaml, Composed
    pub fn slot(&self, address: &[String]) -> Option<usize> {
        self.slots.get(address).copied()
    }

    /// docs/spec/fields/kinds.yaml, Composed
    pub fn content_at(&self, address: &[String]) -> Option<Content> {
        if let Some(held) = self.slot(address).and_then(|at| self.containers.get(&at)) {
            return Some(held.content);
        }
        self.declared(address).map(|(_, content)| content)
    }

    /// docs/spec/fields/kinds.yaml, Composed
    pub(super) fn hold_at(&mut self, address: &[String]) -> Result<usize, StorageError> {
        if let Some(at) = self.slot(address) {
            return Ok(at);
        }
        let declared = self.declared(address).ok_or_else(undeclared)?;
        let at = self.next_slot;
        self.held_at(at, address.to_vec(), declared)?;
        self.unsaved_shapes.insert(at);
        self.unsaved_directories.insert(at);
        Ok(at)
    }

    /// docs/spec/fields/log.yaml, Reseeded
    pub fn floored(&mut self, floor: Inc) -> Result<(), StorageError> {
        if self.floor != floor {
            self.blanks = Docs::blanks(floor)?;
            self.floor = floor;
        }
        Ok(())
    }

    /// docs/spec/fields/kinds.yaml, Composed
    pub(super) fn declared(&self, address: &[String]) -> Option<(Kind, Content)> {
        let kind = kind_at(&self.kind, address).ok()?;
        let content = Content::of(&kind).ok()?;
        (itemized(address) && content != Content::Keyed).then_some((kind, content))
    }

    /// docs/spec/fields/kinds.yaml, Composed
    pub(super) fn held_at(
        &mut self,
        at: usize,
        address: Vec<String>,
        (kind, content): (Kind, Content),
    ) -> Result<(), StorageError> {
        self.next_slot = self.next_slot.max(at + 1);
        self.slots.insert(address.clone(), at);
        self.containers.insert(
            at,
            Container {
                address,
                content,
                kind,
                head: Docs::floored(content, self.floor)?,
            },
        );
        Ok(())
    }

    /// docs/spec/fields/kinds.yaml, Composed
    pub(super) fn leave_items(&mut self, record: &Draft) {
        for edited in &record.edits {
            let Ok(address) = self.addressed(record, edited) else {
                continue;
            };
            for (place, key) in address.iter().enumerate() {
                let Some(id) = key.strip_prefix('$').and_then(ItemId::decode) else {
                    continue;
                };
                if let Some(parent) = address.get(..place).and_then(|parent| self.slot(parent)) {
                    self.parted.insert((parent, id));
                }
            }
        }
    }

    /// docs/spec/fields/kinds.yaml, Composed
    pub(super) fn part(&mut self) {
        if self.parted.is_empty() {
            return;
        }
        let named = self.named_addresses();
        let mut kept = FxHashSet::default();
        let mut gone = BTreeSet::new();
        for &(parent, id) in &self.parted {
            let Some(container) = self.containers.get(&parent) else {
                continue;
            };
            let head = &container.head;
            let standing = head
                .index
                .find(&id)
                .ok()
                .and_then(|number| head.ids.get(&number))
                .and_then(|ids| ids.get(&id))
                .is_some();
            if standing {
                continue;
            }
            let mut base = container.address.clone();
            base.push(fold::segment(id));
            let from = (Bound::Included(base.as_slice()), Bound::Unbounded);
            for (address, &at) in self
                .slots
                .range::<[String], _>(from)
                .take_while(|(address, _)| address.starts_with(&base))
            {
                let under = named.range(address.as_slice()..).next();
                if under.is_some_and(|under| under.starts_with(address)) {
                    kept.insert((parent, id));
                } else {
                    gone.insert(at);
                }
            }
        }
        self.parted = kept;
        for at in gone {
            self.unhold(at);
        }
    }

    /// docs/spec/fields/kinds.yaml, Composed
    fn named_addresses(&self) -> BTreeSet<&[String]> {
        let folded = self.retained.values().flat_map(|landing| &landing.folded);
        self.records
            .values()
            .chain(self.foreign.values())
            .chain(folded.map(|record| &**record))
            .flat_map(|record| {
                record
                    .edits
                    .iter()
                    .filter_map(|edited| self.slot_in(record, edited))
            })
            .chain(self.retained.values().flat_map(|landing| {
                let replaced = landing.replaced.iter().map(|(at, _)| *at);
                replaced.chain(landing.undo.iter().map(|undo| undo.at))
            }))
            .filter_map(|at| Some(self.containers.get(&at)?.address.as_slice()))
            .collect()
    }

    /// docs/spec/fields/kinds.yaml, Composed
    fn unhold(&mut self, at: usize) {
        let Some(gone) = self.containers.remove(&at) else {
            return;
        };
        self.slots.remove(&gone.address);
        self.view.remove(&at);
        let docs = &gone.head;
        let chunks = docs.chunks.keys().map(|inc| (at, Doc::Chunk, *inc));
        let ids = docs.ids.keys().map(|number| (at, Doc::Ids, *number));
        let values = docs.values.keys().map(|number| (at, Doc::Values, *number));
        let maps = docs.maps.below(Inc::MAX).into_iter();
        self.unsaved_docs.extend(
            chunks
                .chain(ids)
                .chain(values)
                .chain(maps.map(|inc| (at, Doc::Map, inc))),
        );
        self.unsaved_shapes.insert(at);
        self.unsaved_directories.insert(at);
    }

    /// docs/spec/fields/kinds.yaml, Composed
    pub(super) fn hold_edits(&mut self, record: &Draft) -> Result<(), StorageError> {
        for edited in &record.edits {
            let address = self.addressed(record, edited)?;
            self.hold_at(&address)?;
        }
        Ok(())
    }

    /// docs/spec/fields/kinds.yaml, Composed
    pub(super) fn addressed<'a>(
        &self,
        record: &Draft,
        edited: &'a Edited,
    ) -> Result<std::borrow::Cow<'a, [String]>, StorageError> {
        Ok(
            match fold::named(&edited.address, &[self.names_of(record)])
                .map_err(crate::fields::engine)?
            {
                Some(named) => std::borrow::Cow::Owned(named),
                None => std::borrow::Cow::Borrowed(&edited.address),
            },
        )
    }

    /// docs/spec/fields/kinds.yaml, Composed
    pub(super) fn slot_in(&self, record: &Draft, edited: &Edited) -> Option<usize> {
        self.addressed(record, edited)
            .ok()
            .and_then(|address| self.slot(&address))
    }

    /// docs/spec/fields/kinds.yaml, Composed
    pub(super) fn spell_unindexed(&self, edits: &mut [Edited]) {
        if self.own.is_some() {
            return;
        }
        for edited in edits {
            for key in &mut edited.address {
                let Some(id) = key.strip_prefix('$').and_then(ItemId::decode) else {
                    continue;
                };
                if id.author.who() == Who::Index(UNINDEXED) {
                    *key = fold::segment(ItemId {
                        author: Author::new(Who::OWN, id.author.minter()),
                        counter: id.counter,
                    });
                }
            }
        }
    }

    /// docs/spec/fields/kinds.yaml, Composed
    pub(super) fn readdress(&mut self, from: u32, to: u32) {
        let moved: Vec<(usize, Vec<String>)> = self
            .containers
            .iter()
            .filter_map(|(at, held)| Some((*at, readdressed(&held.address, from, to)?)))
            .collect();
        for (at, address) in moved {
            let Some(held) = self.containers.get_mut(&at) else {
                continue;
            };
            self.slots.remove(&held.address);
            self.slots.insert(address.clone(), at);
            held.address = address;
            self.unsaved_shapes.insert(at);
        }
        let readdress = |edits: &mut [Edited]| {
            let mut changed = false;
            for edited in edits {
                if let Some(address) = readdressed(&edited.address, from, to) {
                    edited.address = address;
                    changed = true;
                }
            }
            changed
        };
        for record in self.records.values_mut().chain(self.foreign.values_mut()) {
            if readdress(&mut record.edits) {
                self.unsaved_records.push(record.dot());
            }
        }
        for record in &mut self.landed {
            readdress(&mut Rc::make_mut(record).edits);
        }
        for (sequence, landing) in &mut self.retained {
            let mut changed = false;
            for record in &mut landing.folded {
                changed |= readdress(&mut Rc::make_mut(record).edits);
            }
            if changed {
                self.unsaved_landings.insert(*sequence);
            }
        }
    }

    /// docs/spec/fields/kinds.yaml, Composed
    pub(super) fn hold(&mut self, containers: BTreeMap<usize, Container>) {
        self.slots = containers
            .iter()
            .map(|(at, held)| (held.address.clone(), *at))
            .collect();
        self.next_slot = self
            .next_slot
            .max(containers.last_key_value().map_or_default(|(at, _)| at + 1));
        self.containers = containers;
    }

    pub(super) fn author(&self) -> (Author, Tie) {
        (
            Author::device(self.own.map_or(Who::OWN, Who::Index)),
            self.tie,
        )
    }

    pub(super) fn own_index(&self) -> u32 {
        self.own.unwrap_or(UNINDEXED)
    }

    /// docs/spec/sync/peers.yaml, Indexed
    pub(super) fn slot_of(&mut self, member: (u32, Tie)) -> Result<u32, StorageError> {
        let before = self.members.find(member);
        let slot = self.members.slot(member, &mut self.owners)?;
        self.unsaved_owners |= before.is_none();
        Ok(slot)
    }

    /// docs/spec/sync/peers.yaml, Indexed
    pub(super) fn member_index(&mut self, member: (u32, Tie)) -> Result<u32, StorageError> {
        if member.0 == session::ROOMED {
            if member.1 == self.tie {
                return Ok(self.own_index());
            }
            if let Some(index) = self.owners.index_of(member.1) {
                return Ok(index);
            }
        }
        let slot = self.slot_of(member)?;
        Ok(self
            .indexes
            .get(&slot)
            .copied()
            .unwrap_or_else(|| session::index(slot)))
    }

    /// docs/spec/sync/peers.yaml, Indexed
    pub(crate) fn writes(&mut self, owners: &Owners, members: session::Members) {
        self.owners.clone_from(owners);
        for index in members.indexes() {
            self.owners.taken.hold(index);
        }
        self.members = members;
        self.tie = owners.writer.map_or_default(|writer| writer.tie());
    }

    pub fn held_of(&self, counter: i64) -> u32 {
        self.owners
            .of(counter)
            .map_or_else(|| self.own_index(), Retired::holds)
    }

    pub(super) fn names_of(&self, record: &Draft) -> u32 {
        match record.author {
            Some(_) => self.own_index(),
            None => self.held_of(record.counter),
        }
    }

    pub(super) fn author_of(&self, counter: i64) -> (Author, Tie) {
        match self.owners.of(counter) {
            Some(retired) => (
                Author::device(retired.index.map_or(Who::OWN, Who::Index)),
                retired.writer.tie(),
            ),
            None => self.author(),
        }
    }

    pub(super) fn pending(&self, dot: Dot) -> Option<&Draft> {
        match dot.owned() {
            Some(counter) => self.records.get(&counter),
            None => self.foreign.get(&dot),
        }
    }

    pub(super) fn rank_of(&self, dot: Dot) -> Rank {
        self.pending(dot).map_or_default(|record| self.rank(record))
    }

    /// docs/spec/sync/peers.yaml, Folded; docs/spec/fields/merge.yaml, Last
    pub(super) fn rank(&self, record: &Draft) -> Rank {
        match record.dot().place {
            Place::Own => self.records.rank(record),
            Place::Member(_) => record.frame_rank(),
        }
    }

    pub(super) fn ranked(&self) -> Vec<&Draft> {
        self.ranks
            .iter()
            .filter_map(|(_, dot)| self.pending(*dot))
            .collect()
    }

    pub(super) fn shown<'a>(&'a self, over: &'a Layer) -> Shown<'a> {
        self.stacked(&|at| [over.get(&at), None])
    }

    pub(super) fn stacked<'a>(
        &'a self,
        layers: &dyn Fn(usize) -> [Option<&'a Docs>; 2],
    ) -> Shown<'a> {
        let [text, marks, list, tree] = &*self.blanks;
        Shown {
            kind: &self.kind,
            slots: &self.slots,
            floor: self.floor,
            views: self
                .containers
                .iter()
                .map(|(at, held)| (*at, Viewed::of(&held.head, &layers(*at))))
                .collect(),
            blanks: [
                Viewed::of(text, &[None, None]),
                Viewed::of(marks, &[None, None]),
                Viewed::of(list, &[None, None]),
                Viewed::of(tree, &[None, None]),
            ],
        }
    }
}

type Routed = (
    FxHashMap<Inc, Vec<Placed>>,
    FxHashMap<Inc, Vec<Page<Placed>>>,
);

/// docs/spec/fields/conflicts.yaml, Framed
fn rejoin(view: &mut Slots, head: Option<&Slot>, name: Arc<[u8]>, value: Option<Value>) {
    let (floor, strip) = head.map_or((None, false), |slot| (slot.floor, slot.strip));
    let named = Arc::clone(&name);
    let slot = (value.is_some() || floor.is_some()).then_some(Slot {
        name,
        value,
        floor,
        strip,
    });
    view.restore(&named, slot);
}

fn routed(
    at: usize,
    taken: &[Ids],
    index: &Index,
    changed: &FxHashSet<(usize, ItemId)>,
) -> Result<Routed, StorageError> {
    let mut moved: Vec<ItemId> = changed
        .iter()
        .filter(|(held, _)| *held == at)
        .map(|(_, id)| *id)
        .collect();
    moved.sort_by(ItemId::order);
    let mut cut: FxHashMap<Inc, Vec<Placed>> = FxHashMap::default();
    let mut grafts: FxHashMap<Inc, Vec<Page<Placed>>> = FxHashMap::default();
    for page in taken.iter().flat_map(|ids| ids.entries.parts()) {
        let (Some(first), Some(last)) = (page.items().first(), page.items().last()) else {
            continue;
        };
        let to = index.find(&first.id).map_err(crate::fields::engine)?;
        let whole = to == index.find(&last.id).map_err(crate::fields::engine)?
            && moved.partition_point(|id| id.order(&first.id) == Ordering::Less)
                == moved.partition_point(|id| id.order(&last.id) != Ordering::Greater);
        if whole {
            grafts.entry(to).or_default().push(page.clone());
            continue;
        }
        for placed in page.items() {
            if !changed.contains(&(at, placed.id)) {
                let number = index.find(&placed.id).map_err(crate::fields::engine)?;
                cut.entry(number).or_default().push(placed.clone());
            }
        }
    }
    Ok((cut, grafts))
}

/// docs/spec/sync/peers.yaml, Indexed
const UNINDEXED: u32 = u32::MAX;

fn rekeyed(maps: &Maps, was: &Placed, now: Option<&Placed>) -> Result<bool, StorageError> {
    let Some(now) = now.filter(|now| now.node == was.node) else {
        return Ok(false);
    };
    if !maps.holds(inc_of(&was.run)?) {
        return Ok(false);
    }
    let span = Span {
        run: Run::clone(&was.run),
        off: was.off,
        len: 1,
    };
    let pieces = maps
        .current(&span, u32::MAX, &mut ChosenSet::default())
        .map_err(crate::fields::engine)?;
    Ok(matches!(pieces.as_slice(), [key] if key.run == now.run && key.off == now.off))
}

/// docs/spec/fields/log.yaml, Repointed
fn reach(
    maps: &Maps,
    inc: Inc,
    incs: &[Inc],
    spans: &mut dyn Iterator<Item = &Span>,
    own: u32,
    reached: &mut Vec<Inc>,
) -> Result<(), StorageError> {
    let mut through = ChosenSet::default();
    let mut pieces = Vec::new();
    let add = |part: Inc, reached: &mut Vec<Inc>| {
        if incs.contains(&part) && !reached.contains(&part) {
            reached.push(part);
        }
    };
    for span in spans {
        let span = Span {
            run: resolve(&span.run, &[own]).map_err(crate::fields::engine)?,
            ..span.clone()
        };
        let standing = inc_of(&span.run)?;
        if incs.contains(&standing) {
            add(standing, reached);
        } else if let Some((first, last)) = maps.ends(inc, &span).map_err(crate::fields::engine)? {
            let lo = incs.iter().position(|part| *part == first);
            let hi = incs.iter().position(|part| *part == last);
            let (Some(lo), Some(hi)) = (lo, hi) else {
                reached.clear();
                reached.extend_from_slice(incs);
                return Ok(());
            };
            for part in incs.get(lo..=hi).unwrap_or_default() {
                add(*part, reached);
            }
        } else if maps.holds(standing) {
            through.clear();
            pieces.clear();
            maps.current_into(&span, u32::MAX, &mut through, &mut pieces)
                .map_err(crate::fields::engine)?;
            for piece in &pieces {
                add(inc_of(&piece.run)?, reached);
            }
        } else {
            reached.clear();
            reached.extend_from_slice(incs);
            return Ok(());
        }
    }
    Ok(())
}

fn standing_key(maps: &Maps, placed: &Placed) -> Result<Span, StorageError> {
    let span = Span {
        run: Run::clone(&placed.run),
        off: placed.off,
        len: 1,
    };
    if !maps.holds(inc_of(&span.run)?) {
        return Ok(span);
    }
    let mut pieces = maps
        .current(&span, u32::MAX, &mut ChosenSet::default())
        .map_err(crate::fields::engine)?;
    match (pieces.pop(), pieces.is_empty()) {
        (Some(key), true) => Ok(key),
        _ => Err(lost("an item's key through the maps")),
    }
}

fn item_at<'a>(
    chunk: &'a Chunk,
    router: &Router,
    key: &Span,
) -> Result<Option<&'a Item>, StorageError> {
    let held = chunk
        .text
        .held(router, key)
        .map_err(crate::fields::engine)?;
    Ok(held
        .pieces
        .first()
        .and_then(|piece| chunk.items.as_ref()?.list.get(piece.at)))
}

fn keyed(chunk: &Chunk) -> impl Iterator<Item = (&Run, i64, &Item)> {
    let keys = chunk
        .text
        .segs
        .iter()
        .flat_map(|seg| (0..seg.len).map(move |at| (&seg.run, seg.off + count(at))));
    keys.zip(chunk.items.iter().flat_map(|items| items.list.iter()))
        .map(|((run, off), item)| (run, off, item))
}

fn names(op: &Op) -> bool {
    match op {
        Op::Drop { .. }
        | Op::Move { .. }
        | Op::Set { .. }
        | Op::Hang { .. }
        | Op::Keyed { item: Some(_), .. } => true,
        Op::Nest { parent, .. } => parent.is_some(),
        Op::Ahead(inner) => names(inner),
        Op::Insert { .. }
        | Op::Delete { .. }
        | Op::Mark { .. }
        | Op::Put { .. }
        | Op::Keyed { .. } => false,
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn reread() -> sequence::Error {
    sequence::Error::mismatch("a document one fold read twice")
}

#[cold]
#[optimize(size)]
#[inline(never)]
pub(super) fn undeclared() -> StorageError {
    StorageError::undecoded(
        "an address the field's kind declares",
        "an undeclared container".to_owned(),
    )
}

fn ordinal(at: usize) -> Result<u32, StorageError> {
    u32::try_from(at).map_err(|_| lost("container"))
}

impl Draft {
    /// docs/spec/fields/log.yaml, Reseeded
    pub(super) fn keyed(&self, edits: Vec<Edited>) -> Self {
        Self {
            counter: self.counter,
            mutation: self.mutation.clone(),
            client: self.client,
            sequence: 0,
            edits,
            stage: self.stage,
            writer: self.writer,
            pair: self.pair,
            author: self.author,
            slot: self.slot,
            seat: self.seat,
            emptied: self.emptied,
            began: self.began,
        }
    }

    /// docs/spec/sync/peers.yaml, Folded
    #[must_use]
    pub const fn room(&self) -> Option<Roomed> {
        match self.seat {
            Seat::Framed(room) => Some(room),
            Seat::Alone => None,
        }
    }

    /// docs/spec/sync/peers.yaml, Folded
    #[must_use]
    pub const fn seat(&self) -> Seat {
        self.seat
    }

    /// docs/spec/sync/peers.yaml, Folded
    #[must_use]
    pub const fn with_room(mut self, room: Roomed) -> Self {
        self.seat = Seat::Framed(room);
        self
    }

    /// docs/spec/sync/peers.yaml, Folded; docs/spec/fields/merge.yaml, Last
    pub(super) fn frame_rank(&self) -> Rank {
        match &self.seat {
            Seat::Framed((_, rank)) => room_rank(rank),
            Seat::Alone => (u64::MAX, ALONE, 0, self.counter),
        }
    }

    /// docs/spec/fields/conflicts.yaml, Framed; docs/spec/sync/peers.yaml, Folded
    pub(super) fn framing(&self) -> Option<Framed> {
        self.room()
            .map(|(principal, rank)| Framed::room(principal, rank))
    }

    /// docs/spec/fields/conflicts.yaml, Framed
    fn counts(&self) -> bool {
        self.edits.iter().flat_map(|edited| &edited.ops).any(|op| {
            matches!(
                op,
                Op::Keyed {
                    edit: Edit::Count(_) | Edit::Over(..),
                    ..
                }
            )
        })
    }

    #[must_use]
    pub const fn new(
        counter: i64,
        mutation: Mutation,
        client: u32,
        sequence: u64,
        edits: Vec<Edited>,
    ) -> Self {
        Self {
            counter,
            mutation,
            client,
            sequence,
            edits,
            stage: Stage::Local,
            writer: None,
            pair: Pair {
                control: None,
                row: None,
                seed: None,
            },
            author: None,
            slot: 0,
            seat: Seat::Alone,
            emptied: Emptied::No,
            began: false,
        }
    }

    #[must_use]
    pub const fn dot(&self) -> Dot {
        Dot {
            place: match self.author {
                Some(_) => Place::Member(self.slot),
                None => Place::Own,
            },
            counter: self.counter,
        }
    }

    pub fn encode(&self) -> Result<Vec<u8>, StorageError> {
        let mut out = Bytes::new();
        out.i64(self.counter);
        self.mutation.encode(&mut out);
        out.byte(self.emptied.flags(self.stage.retracted(), self.began));
        out.option(self.author.as_ref(), &mut |out, author| out.u32(*author));
        if self.author.is_some() {
            out.u32(self.slot);
            out.option(self.writer.as_ref(), &mut |out, writer| out.raw(&writer.0));
            out.bool(self.stage.answered());
        }
        out.option(self.room().as_ref(), &mut |out, (principal, rank)| {
            out.raw(principal);
            out.u32(rank.era.successions);
            out.u32(rank.era.removals);
            out.u64(rank.depth);
            out.u32(rank.author.account);
            out.u32(rank.author.device);
            out.u32(rank.turn);
        });
        out.u64(self.sequence);
        out.raw(&session::written(
            &self.edits,
            &session::Dialect::Stored,
            None,
        )?);
        if self.stage.phase() == Phase::Local {
            out.bool(false);
        } else {
            out.bool(true);
            out.option(self.writer.as_ref(), &mut |out, writer| out.raw(&writer.0));
            for version in [self.pair.control, self.pair.row] {
                out.option(version.as_ref(), &mut |out, version| {
                    out.u64(version.counter);
                    out.u64(version.nonce);
                });
            }
            out.option(self.pair.seed.as_ref(), &mut |out, seed| {
                out.raw(&seed.to_be_bytes());
            });
        }
        Ok(out.finish())
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, Refusal> {
        let mut reader = Reader::new(bytes);
        let counter = reader.i64()?;
        let mutation = Mutation::decode(&mut reader)?;
        let at = reader.at();
        let (emptied, retracted, began) = Emptied::unflag(reader.byte()?)
            .ok_or_else(|| reader.refusal_at(at, "a record's removal"))?;
        let author = reader.option(&mut |reader| reader.u32())?;
        let placed = match author {
            Some(_) => Some((
                reader.u32()?,
                reader.option(&mut |reader| reader.array().map(Writer))?,
                reader.bool()?,
            )),
            None => None,
        };
        let room = reader.option(&mut |reader| {
            Ok((
                reader.array::<PRINCIPAL>()?,
                sequence::room::Rank {
                    era: sequence::room::Era {
                        successions: reader.u32()?,
                        removals: reader.u32()?,
                    },
                    depth: reader.u64()?,
                    author: sequence::room::Author {
                        account: reader.u32()?,
                        device: reader.u32()?,
                    },
                    turn: reader.u32()?,
                    op: 0,
                },
            ))
        })?;
        let sequence = reader.u64()?;
        let mut edits = session::read_from(&mut reader, &mut codec::Names::named(0, None))?;
        for edited in &mut edits {
            session::unspell(&mut edited.ops);
        }
        let mut record = Self::new(counter, mutation, 0, sequence, edits);
        record.emptied = emptied;
        record.began = began;
        record.author = author;
        record.seat = room.map_or(Seat::Alone, Seat::Framed);
        let landed = placed.is_some_and(|(.., landed)| landed);
        if let Some((slot, writer, _)) = placed {
            record.slot = slot;
            record.writer = writer;
        }
        let row = reader.bool()?;
        record.stage = Stage::kept(retracted, row)
            .ok_or_else(|| reader.refusal_at(at, "a record's retraction"))?;
        if landed {
            record.stage.settle(Answer::Answered);
        }
        if row {
            record.writer = reader.option(&mut |reader| reader.array().map(Writer))?;
            let version = |reader: &mut Reader<'_>| {
                reader.option(&mut |reader| {
                    Ok(Version {
                        counter: reader.u64()?,
                        nonce: reader.u64()?,
                    })
                })
            };
            record.pair = Pair {
                control: version(&mut reader)?,
                row: version(&mut reader)?,
                seed: reader.option(&mut |reader| reader.array().map(u128::from_be_bytes))?,
            };
        }
        reader.finish()?;
        Ok(record)
    }
}

fn write_docs(out: &mut Bytes, docs: &Docs) -> Result<(), StorageError> {
    out.bytes(&crate::held::flush::shape(&docs.router, &docs.index)?);
    out.bytes(&crate::held::flush::laid(&docs.directory));
    out.count(docs.chunks.len());
    for (inc, chunk) in &docs.chunks {
        out.u32(*inc);
        out.bytes(&chunk.encode().map_err(crate::fields::engine)?);
    }
    out.count(docs.ids.len());
    for (number, ids) in &docs.ids {
        out.u32(*number);
        out.bytes(&ids.encode().map_err(crate::fields::engine)?);
    }
    out.count(docs.slots.len());
    for (number, slots) in &docs.slots {
        out.u32(*number);
        out.bytes(&slots.encode());
    }
    Ok(())
}

fn read_docs(reader: &mut Reader<'_>, listed: bool) -> Result<Docs, StorageError> {
    let unread = |refusal: Refusal| StorageError::unread("a held landing", &refusal);
    let (router, index) = crate::held::flush::unshape(reader.slice().map_err(unread)?)?;
    let directory = crate::held::flush::unlaid(reader.slice().map_err(unread)?)?;
    let mut docs = Docs {
        router,
        index,
        directory,
        ..Docs::default()
    };
    for _ in 0..reader.count().map_err(unread)? {
        let inc = reader.u32().map_err(unread)?;
        let bytes = reader.slice().map_err(unread)?;
        let chunk = if listed {
            Chunk::decode_list(bytes, inc)
        } else {
            Chunk::decode(bytes, inc)
        }
        .map_err(unread)?;
        docs.chunks.insert(inc, chunk);
    }
    for _ in 0..reader.count().map_err(unread)? {
        let number = reader.u32().map_err(unread)?;
        let ids = Ids::decode(reader.slice().map_err(unread)?, number).map_err(unread)?;
        docs.ids.insert(number, ids);
    }
    for _ in 0..reader.count().map_err(unread)? {
        let number = reader.u32().map_err(unread)?;
        let slots = Slots::decode(reader.slice().map_err(unread)?, number).map_err(unread)?;
        docs.slots.insert(number, slots);
    }
    Ok(docs)
}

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

fn holds(over: &Layer, (at, doc): (usize, Read)) -> bool {
    let over = over.get(&at);
    match doc {
        Read::Chunk(inc) => over.is_some_and(|over| over.chunks.contains_key(&inc)),
        Read::Ids(number) => over.is_some_and(|over| over.ids.contains_key(&number)),
        Read::Slots(number) => over.is_some_and(|over| over.slots.contains_key(&number)),
        Read::Map(_) | Read::Entry(_) | Read::Scan | Read::Item(_) => true,
    }
}
