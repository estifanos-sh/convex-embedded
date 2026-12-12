//! A held field of every kind but text (rich, list, tree, map, set, count; arch/writers
//! kinds-api.md): its containers, root first, each the head the deployment last answered (its
//! router, chunks, maps and a tree's id index or a keyed container's directory) and the device's
//! view of it, head ⊕ pending: the fold the deployment runs, over the head, of each pending
//! record's ops in counter order. A record is keyed when it is written (its diff mints against
//! the view), so its ops are what its row sends; a record refused or folded leaves the view by
//! the view's fold again without it. A head is installed as a clean jump: its containers' docs
//! replaced, the pending records kept. The view folds again only what a jump or a record leaving
//! moved: each document it replaced, the records whose fold read one, and every document those
//! read, in rank order over the head. A record leaving moves a document under the pending records
//! below it only where they read one item or one name it touched, and two adds to a name never
//! move each other. Each record's fold keeps what takes the view back over it,
//! so a record another session member placed below one folded already costs the records ranked
//! above it: those are taken back, newest first, and folded again after it.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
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
use sequence::chunk::keyed::{Directory, Slot, Slots};
use sequence::chunk::list;
use sequence::chunk::map::{Map, Maps};
use sequence::chunk::op::Op;
use sequence::chunk::pages::Page;
use sequence::chunk::rank::{PRINCIPAL, Rank as Framed};
use sequence::chunk::router::{Entry, Router};
use sequence::chunk::text::{Span, Text, count};
use sequence::chunk::values::{Valued, Values};
use sequence::{Kind, Writer};
use value::{Reader, Refusal, Value, Writer as Bytes};

use crate::held::fine::Fine;
use crate::held::flush::Doc;
use crate::held::paged::Paged;
use crate::held::readers::Readers;
use crate::held::record::{Answer, Dot, Emptied, Mutation, Pair, Phase, Place, Stage, Version};

use super::BOUND;
use super::owners::{Owners, Retired};
use super::session;
use crate::error::StorageError;
use crate::held::undo::undone;
use crate::held::view::{inc_of, lost};

mod cut;
mod folds;
mod follow;
mod named;
mod peer;
mod read;
mod rekey;
mod rerank;
mod send;
mod stored;
mod write;
pub(crate) use write::respelled;

pub use follow::Written;
pub use write::Unkeyed;
pub(crate) use write::again;

/// A hashed table as allocated: the items it holds without growing, and the bytes of a slot.
#[cfg(feature = "counters")]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Room {
    pub capacity: usize,
    pub slot: usize,
}

/// A member's pending tables as allocated ([`Containers::tables`]): the placed records' table,
/// the read index's records' table, and the bytes of an entry of the rank order and of the
/// unsaved records, ordered sets whose nodes hold eleven entries.
#[cfg(feature = "counters")]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tables {
    pub placed: Room,
    pub reads: Room,
    pub ranks: usize,
    pub unsaved: usize,
}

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
    /// A rich text's value directory and the value chunks past the device's version.
    pub valued: Valued,
    pub values: Vec<Values>,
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
    /// A rich text's value directory and its value chunks: a layer's, the value chunks its folds
    /// entered values in, each id past every id the head gave until a jump moves the head's
    /// (docs/spec/fields/log.yaml, Valued).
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

/// What a fold over the view reads: the view's docs where the pending records changed them,
/// moved out of the view rather than copied and handed back as the fold leaves them, else the
/// ground's (the view under a fold that leaves it as it is) or the head's, copied. A fold reads
/// each document once, so one it moved is never read again. A fold over it that fails leaves
/// the view without what it moved: the view is then stale.
struct Over<'a> {
    view: &'a mut Docs,
    ground: Option<&'a Docs>,
    head: &'a Docs,
    moved: FxHashSet<Read>,
    /// The value chunks it moved out of the view, which a rich text's fold reads once each.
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

    /// An empty container of `content` as the deployment starts it (`Container.empty`), its
    /// documents numbered past `next`, the field's one counter: one incarnation, a list's or a
    /// tree's holding no item beside its one index chunk, and a keyed one's one chunk.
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
    pub(super) fn item(content: Content) -> Result<Self, StorageError> {
        let mut next = fold::FIRST - 1;
        let mut docs = Self::empty(content, &mut next)?;
        if matches!(content, Content::Text | Content::Marks) {
            docs.chunks
                .insert(fold::FIRST, Chunk::new(fold::FIRST, Text::default()));
        }
        Ok(docs)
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

    /// The entries of the values `chunks` name, each in a copy of the value chunk that holds it:
    /// what takes a landing back reads a mark's value by, once the head may hold it no longer.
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

/// A pending record: the call that authored it, the mutation whose commit made it, the landing
/// its commit took, its ops on each container it changed, and where it stands on the wire: keyed
/// when written, it is minted by naming the writer whose call carries it and the pair it keyed
/// against, which it goes with again, byte for byte, after a reopen (docs/spec/sync/push.yaml,
/// Lost).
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
    /// The room author whose frame placed it ([`session::ROOMED`]), none for this device's own.
    pub author: Option<u32>,
    /// The slot the field holds a placed record's writer under, which its dot names it by
    /// (docs/spec/sync/peers.yaml, Indexed); 0 for this device's own.
    pub slot: u32,
    /// A room record's room principal and its frame's room rank (docs/spec/sync/peers.yaml,
    /// Ranked), an own one's from its room frame's commit; none for an own one writing no room
    /// row.
    pub room: Option<Roomed>,
    /// Whether its call emptied the field, by a write of the kind's empty value or a removal
    /// (docs/spec/fields/log.yaml, Removed).
    pub emptied: Emptied,
}

/// A pending record's place in the fold: a room record's by its room rank ([`room_rank`]), and an
/// own record writing no room row past every room record, by its counter, its store's, none two
/// alike.
pub(super) type Rank = (u64, u32, u64, i64);

/// A room record's principal and room rank ([`Draft::room`]).
pub type Roomed = ([u8; PRINCIPAL], sequence::room::Rank);

/// docs/spec/sync/peers.yaml, Ranked: a room record's place in the fold, its room rank's
/// `(era, depth, author, turn)` spelled big-endian across the four words of a [`Rank`], which
/// compare as that spelling does: successions and removals the first word, the depth's high 32 bits
/// the second, its low 30 bits, the account and the device's high 2 bits the third, the device's
/// low 30 bits and the turn the last, which stays below 2^62. An honest depth is below 2^62
/// (`sequence::room::BOUND`), and a frame past it convicts its author, never places.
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

/// A name a jump moves in the view: the entry it takes (none when it is a sum) and the difference
/// its sum moves by.
type Move = (Arc<[u8]>, Option<Value>, i64);

/// What a jump does to a name the pending records touched, as [`Containers::jumped`] decides.
enum Moved {
    Fold,
    Keep,
    Put(Option<Value>, i64),
}

/// The author an own record writing no room row ranks as.
const ALONE: u32 = u32::MAX;

/// A head's landing, kept while a live client can still name a version before it: each keyed
/// container's docs it replaced as they stood before, what takes each sequence container back
/// over it, and the records of this device it folded.
#[derive(Clone, Debug, Default)]
struct Landed {
    replaced: Vec<(usize, Docs)>,
    undo: Vec<Undo>,
    folded: Vec<Rc<Draft>>,
}

/// What takes a sequence container back over a landing: the docs it replaced, and the chunks it
/// wrote with the index that places their items, as they stood after it. Its ops ([`undone`])
/// walk both, so they are made when a base before the landing first asks for them, not at every
/// landing, which no write may ever base before.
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
    /// Its bytes in its store, what the landing touched and no more: `uv(replaced) (u32(at)
    /// docs)* lp(edits) uv(folded) lp(record)*`, a keyed container's replaced docs as
    /// [`write_docs`] lays them, the ops taking each sequence container back as an own record's
    /// edits, and each record it folded as [`Draft::encode`] keeps it.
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

    /// What takes container `at` back over this landing: `was`, the docs it replaced, for a keyed
    /// one or a `whole` landing, else the ops that take `now` back to them over the chunks it
    /// wrote, `touched`. A whole landing's documents share incarnations with those it replaced but
    /// none of their content (a seed's and a log born from another value name one index under two
    /// ties), so no ops take one to the other.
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

/// Work the view did, counted: what the gates read in place of time.
#[derive(Debug, Default)]
pub struct Folds {
    /// Records the view folded, and the folds it ran again from the head.
    pub records: u64,
    pub rebuilt: u64,
    /// Of the records a closure folded again, those that read a document a jump or a leaving
    /// record moved, and those that read one a record folded again had read.
    pub moved: u64,
    pub spread: u64,
    /// Records a mint or a send stepped over to reach the unsent ones.
    pub stepped: u64,
    /// The most readers one lookup of a document's first reader looked at.
    pub widest: u64,
    /// Items a landing left apart from the head the view was folded over, the items put back
    /// to the head's in the view's chunks, the items and chunks a landing's comparison walked,
    /// and the records folded by a fold of every record again.
    pub changed: u64,
    pub resets: u64,
    pub walked: u64,
    pub chunks: u64,
    pub whole: u64,
    /// Records a question whether one stands folded again, for reading every part of a re-cut
    /// chunk, or a crossing placement, or a released one, or a first send's chain.
    pub tightened: u64,
    /// Own records whose rank moved that folded nothing again, their sums standing at both ranks
    /// alike, and the records a move folded again by the names it touched.
    pub summed: u64,
    pub reranked: u64,
    /// Entries a closure's records read that no pending record writes, left as the view holds
    /// them (flat-tree.md §4.3).
    pub unwritten: u64,
    /// Records folded by a fold of every record again that a writer's naming caused (Indexed),
    /// the records a status or a landing named a writer's index under, and the placed
    /// readers below the asking record that `stands` looked at, over the documents it read.
    pub named: u64,
    /// The documents, the segments and entries in them, and the pending records' reads a
    /// naming walked to rename the view where it stands (Indexed), and the head's documents a
    /// retiring or named writer's rename read (docs/spec/sync/reclaim.yaml, Owners).
    pub renamed: u64,
    /// List and tree chunks a re-cut of the deployment's made the view cut again, and items a
    /// landing took from one chunk of the view and put in another.
    pub recut: u64,
    pub across: u64,
    /// Calls diffed against a base the view stood past (a landing or a record they did not see
    /// since their version), the records their bases folded, the records pending at them, and
    /// the bases folded again from the head rather than extended.
    pub bases: u64,
    pub based: u64,
    pub pending: u64,
    pub rebased: u64,
    pub asked: u64,
    pub reads: u64,
    pub sharing: u64,
    /// A seeded re-key (docs/spec/fields/log.yaml, Unlanded): the containers it mapped to the
    /// log's, the chars of its texts it kept by key, the chars its alignment compared (N + M), the chars
    /// that alignment deleted and inserted (D), and the steps it took.
    pub aligned: u64,
    pub keyed: u64,
    pub span: u64,
    pub edits: u64,
    pub steps: u64,
    /// What a list's and a tree's items cost a landing, in the box the counters are in so the
    /// field stays small.
    items: Itemwise,
}

/// B(version, client) as [`Containers::base`] answers it: each container of its window, folded
/// again over the head, in `over`; every other is the view's. `folded` counts the records the
/// call folded. `before` holds, for each container a landing's replaced docs took back, the maps
/// its folds read: those of the head while the router it was taken back to stood
/// (docs/spec/fields/log.yaml, Repointed).
pub(super) struct Base {
    over: Layer,
    before: Layer,
    window: BTreeSet<usize>,
    folded: u64,
}

/// B(version, client) kept past the call it answered, standing at sequence `at`, `last` the rank
/// of the last record it folded.
pub(super) struct Kept {
    version: u64,
    client: u32,
    at: u64,
    last: Option<Rank>,
    base: Base,
}

/// What each record's fold read, beside its counter and container: documents, and the keyed
/// names by their exact bytes.
#[derive(Default)]
struct Traces {
    docs: Vec<(Dot, usize, Read)>,
    spans: Vec<(Dot, usize, std::ops::Range<usize>)>,
    names: Names,
    /// The documents the folds wrote, by container.
    written: Vec<(usize, Read)>,
    /// docs/spec/fields/kinds.yaml, Composed
    order: Vec<(usize, usize, usize)>,
    /// The documents a fold moved out of the view, empty between folds, and the tables a fold
    /// builds: kept so a fold allocates none for them.
    moved: FxHashSet<Read>,
    scratch: Scratch,
    /// The name a placement's check spells each of its record's names into
    /// ([`Containers::unfloored`]).
    spelling: Vec<u8>,
}

impl Traces {
    /// Emptied for the next fold, its buffers keeping their capacity.
    fn empty(&mut self) {
        self.docs.clear();
        self.spans.clear();
        self.names.clear();
        self.written.clear();
    }

    fn add(&mut self, dot: Dot, at: usize, fold: &mut Fold<'_>) {
        let (docs, names) = fold.traced();
        self.docs.extend(docs.map(|doc| (dot, at, doc)));
        if !names.is_empty() {
            self.spans.push((dot, at, names));
        }
    }

    /// Each name a record read, with its record's counter and container.
    fn each(&self) -> impl Iterator<Item = (Dot, usize, &Arc<[u8]>, Touch)> {
        self.spans.iter().flat_map(|(dot, at, range)| {
            self.names
                .of(range.clone())
                .map(|(name, touch)| (*dot, *at, name, touch))
        })
    }
}

/// What the landed records did to each name of a container: whether they only added to it, and
/// the rank of the last.
type Adds<'a> = FxHashMap<usize, FxHashMap<&'a [u8], (bool, Rank)>>;

/// What a landing's records did, as the view's comparison with the head reads it: the rank of
/// the last that read each document, the containers whose names and whose items they touched,
/// those where a pending record below one of them read what it touched, what they did to each
/// name, and whether any left pending.
struct Effects<'a> {
    last: &'a FxHashMap<(usize, Read), Rank>,
    named: &'a FxHashSet<usize>,
    clashed: &'a FxHashSet<usize>,
    itemized: &'a FxHashSet<usize>,
    adds: &'a Adds<'a>,
    leaving: bool,
}

/// What the view follows a list's or a tree's items by.
#[derive(Debug, Default)]
struct Itemwise {
    /// Where the view held each item of a list or a tree a landing changed, before the landing
    /// put it back to the head's.
    resets: FxHashMap<(usize, ItemId), Option<Placed>>,
    /// The pending records of a list or a tree that read every part a re-cut chunk's parts their
    /// ops might reach, not the ones their folds read (docs/spec/fields/log.yaml, Itemized), and
    /// those a fold of is due before the next read.
    loose: FxHashSet<Dot>,
    tighten: BTreeSet<Dot>,
}

/// docs/spec/fields/log.yaml, Unlanded: whose state the head is.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Seed {
    /// A chunk answer laid it, or confirmed the seed, as the store holds.
    Landed,
    /// The device's own seed of the row's value, which no chunk answer confirmed: a record keyed
    /// against it waits, and the answer re-keys it.
    Own,
    /// An answer confirmed the seed since the last flush.
    Stood,
}

/// Whether the view folds every pending record again: none folded since the field opened or its
/// head was laid again, an unindexed writer's session changed, or a fold failed part way
/// (docs/spec/sync/peers.yaml, Indexed).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Refold {
    #[default]
    Fresh,
    Stale,
    /// A writer's naming calls for it.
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
    slots: FxHashMap<Vec<String>, usize>,
    /// docs/spec/fields/kinds.yaml, Composed
    next_slot: usize,
    /// docs/spec/fields/kinds.yaml, Composed
    blanks: Box<[Docs; 2]>,
    view: Layer,
    refold: Refold,
    /// The documents each pending record's fold read, by container, and the records that read
    /// each one, ordered by rank.
    readers: Readers,
    /// What the last fold read, emptied: a placement's fold and a refresh's reuse its buffers.
    traces: Option<Box<Traces>>,
    /// What the last refresh's closure took, emptied: the next one reuses its buffers.
    closure: Option<Box<folds::Closure>>,
    /// What a frame's rows are read through, reset for each: a placement allocates none for
    /// its ties, runs and tables.
    rows: session::Rows,
    /// What each pending record's fold read of a keyed container by name, ordered by rank.
    fine: Box<Fine>,
    /// The pending records by rank.
    ranks: BTreeMap<Rank, Dot>,
    /// The documents the view folds again from the head; those a jump replaced since its last
    /// fold, which fold again unless the landed records leave them as the head holds them; and
    /// the containers whose router, index or directory a jump replaced; and the chunks a jump
    /// retired, by container.
    dirty: FxHashSet<(usize, Read)>,
    /// What the last record that left the read index had read, kept so each one that leaves
    /// fills the same buffer.
    unnoted: Vec<(usize, Read)>,
    replaced: FxHashSet<(usize, Read)>,
    /// Of those, the ones the head did not hold before the jump: a pending record that read
    /// one read its absence, so it folds again unless the landed records wrote it.
    added: FxHashSet<(usize, Read)>,
    reshaped: BTreeSet<usize>,
    retired: BTreeSet<(usize, Inc)>,
    /// docs/spec/fields/kinds.yaml, Composed
    parted: FxHashSet<(usize, ItemId)>,
    /// Each container a jump replaced since the view's last fold as it stood then: its router,
    /// index, directory and maps, and each document a jump replaced as it stood.
    was: Layer,
    /// The records that left pending since the view's last fold, own and placed, folded or
    /// refused.
    landed: Vec<Rc<Draft>>,
    /// The sequence at the last landing the records laid through it never folded over
    /// ([`Containers::whole`]): such a record leaving folds the view again whole.
    unfolded: u64,
    pub own: Option<u32>,
    /// The tie of the writer this device mints under ([`sequence::Writer::tie`]).
    pub tie: Tie,
    /// The writer `own` and `tie` are, and each writer it succeeded whose records the field still
    /// holds (docs/spec/sync/reclaim.yaml, Owners).
    pub owners: Owners,
    pub counter: i64,
    /// The writer's key counter: the next key or id a diff mints.
    pub offs: i64,
    pub records: BTreeMap<i64, Draft>,
    /// Each room record placed over the view, by its dot. Hashed, not ordered: a placement's
    /// insert reuses the room a landing's removals left, where an ordered map's nodes of whole
    /// records split and merge again; what reads them in order sorts their dots.
    pub foreign: FxHashMap<Dot, Draft>,
    placed_at: std::collections::BTreeSet<(u64, Dot)>,
    /// The room writers the field holds items of, each under its slot
    /// (docs/spec/sync/peers.yaml, Indexed).
    pub members: session::Members,
    /// The index of the field's dictionary each room writer holds, by its slot, once a status
    /// answer named it (docs/spec/sync/peers.yaml, Indexed).
    indexes: BTreeMap<u32, u32>,
    /// Whether a fold wrote the view, or put a document of it back to the head's, since the
    /// field's row last showed it, which [`Containers::moved`] answers and clears: a store
    /// decides from it, not from a render, whether the row shows a new view, and only a write
    /// of the row clears it.
    shifted: std::cell::Cell<bool>,
    /// Records a window stepped over.
    pub windowed: std::cell::Cell<u64>,
    /// Every record below it is on the wire: where a mint, a size or a send starts.
    unsent: i64,
    pub sequence: u64,
    /// docs/spec/fields/log.yaml, Unrendered: the sequence its document shows while its view waits
    /// filed unrendered, kept in its store (docs/spec/fields/base.yaml, Restart).
    shown_at: Option<u64>,
    /// docs/spec/fields/base.yaml, Restart: the store's landing token of its last landing past
    /// its own calls, kept in its store, and the one its store held when it was read in.
    token: u64,
    opened: u64,
    retained: BTreeMap<u64, Landed>,
    /// The last call's base, for its client's next call past the same version.
    kept: Option<Box<Kept>>,
    pub acks: BTreeMap<u32, u64>,
    pub folds: Box<Folds>,
    /// The row's value while the deployment holds the field raw (docs/spec/fields/log.yaml, Raw).
    pub raw: Option<Box<Value>>,
    pub(crate) seed: Seed,
    /// docs/spec/fields/log.yaml, Unlanded: the value the head was seeded from, while no started
    /// answer laid it.
    pub origin: Option<Origin>,
    /// docs/spec/fields/log.yaml, Reseeded
    pub control: Option<Version>,
    /// What changed since the last flush: each doc by container, kind and number, each
    /// container's shape, each record.
    unsaved_docs: BTreeSet<(usize, Doc, Inc)>,
    unsaved_shapes: BTreeSet<usize>,
    /// Each container whose directory a fold laid out anew.
    unsaved_directories: BTreeSet<usize>,
    unsaved_records: Vec<Dot>,
    unsaved_maps: Vec<(usize, Map)>,
    /// The retained landings put or changed since the last flush, and those its store holds:
    /// a landing past the first own record pending is written beside the held rows
    /// (docs/spec/mutations/revisions.yaml, Shown).
    unsaved_landings: BTreeSet<u64>,
    stored_landings: BTreeSet<u64>,
    /// Whether the field's raw value changed, whether its writers did, whether the sequence its
    /// document shows did, and whether the token of its last landing did.
    unsaved_raw: bool,
    unsaved_owners: bool,
    unsaved_shown: bool,
    pub(crate) unsaved_token: bool,
    /// The pages the store holds of each list chunk and index chunk.
    paged: Paged,
}

/// docs/spec/fields/log.yaml, Unlanded: the value a seed was taken from.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Origin {
    /// Its 16 B digest, which a record keyed on the seed carries in its pair.
    pub digest: u128,
    /// Whether it named its items by `_id`, which the log placed, so the seed's items hold the
    /// log's ids and not the positions of their value.
    pub named: bool,
}

/// docs/spec/fields/kinds.yaml, Composed
fn kind_at(kind: &Kind, address: &[String]) -> Result<Kind, StorageError> {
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
    slots: &'a FxHashMap<Vec<String>, usize>,
    views: FxHashMap<usize, Viewed<'a>>,
    blanks: [Viewed<'a>; 2],
}

impl Views for Shown<'_> {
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
        let [text, marks] = &self.blanks;
        match kind_at(self.kind, address).map_err(|_| unheld())? {
            Kind::Text => Ok(text.view()),
            Kind::Rich => Ok(marks.view()),
            _ => Err(unheld()),
        }
    }
}

impl Containers {
    /// The field as no answer holds it yet: each container empty.
    pub fn empty(kind: Kind) -> Result<Self, StorageError> {
        Self::first(kind, &mut 0)
    }

    /// The field's containers empty, numbered from the field's one counter `next` in address order
    /// as the deployment's first state numbers them.
    pub(super) fn first(kind: Kind, next: &mut Inc) -> Result<Self, StorageError> {
        let mut containers = BTreeMap::new();
        let mut slots = FxHashMap::default();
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
            blanks: Box::new([Docs::item(Content::Text)?, Docs::item(Content::Marks)?]),
            view: Layer::new(),
            refold: Refold::Fresh,
            readers: Readers::default(),
            traces: None,
            closure: None,
            rows: session::Rows::default(),
            fine: Box::default(),
            ranks: BTreeMap::new(),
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
            records: BTreeMap::new(),
            foreign: FxHashMap::default(),
            placed_at: std::collections::BTreeSet::new(),
            members: session::Members::default(),
            indexes: BTreeMap::new(),
            shifted: std::cell::Cell::new(false),
            unsent: 0,
            windowed: std::cell::Cell::new(0),
            sequence: 0,
            shown_at: None,
            token: 0,
            opened: 0,
            retained: BTreeMap::new(),
            kept: None,
            acks: BTreeMap::new(),
            folds: Box::default(),
            raw: None,
            seed: Seed::Landed,
            origin: None,
            control: None,
            unsaved_docs: BTreeSet::new(),
            unsaved_shapes: (0..roots).collect(),
            unsaved_directories: (0..roots).collect(),
            unsaved_records: Vec::new(),
            unsaved_maps: Vec::new(),
            unsaved_landings: BTreeSet::new(),
            stored_landings: BTreeSet::new(),
            unsaved_raw: false,
            unsaved_owners: false,
            unsaved_shown: false,
            unsaved_token: false,
            paged: Paged::default(),
        })
    }

    /// Whether `doc` of container `at` is a list's or a tree's chunk, which the view follows by
    /// its items (docs/spec/fields/log.yaml, Itemized).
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
        let kind = kind_at(&self.kind, address).ok()?;
        (itemized(address) && matches!(kind, Kind::Text | Kind::Rich))
            .then(|| Content::of(&kind).ok())
            .flatten()
    }

    /// docs/spec/fields/kinds.yaml, Composed
    pub(super) fn hold_at(&mut self, address: &[String]) -> Result<usize, StorageError> {
        if let Some(at) = self.slot(address) {
            return Ok(at);
        }
        if !itemized(address) {
            return Err(undeclared());
        }
        let at = self.next_slot;
        self.held_at(at, address.to_vec())?;
        self.unsaved_shapes.insert(at);
        self.unsaved_directories.insert(at);
        Ok(at)
    }

    /// docs/spec/fields/kinds.yaml, Composed
    pub(super) fn held_at(&mut self, at: usize, address: Vec<String>) -> Result<(), StorageError> {
        let kind = kind_at(&self.kind, &address).map_err(|_| undeclared())?;
        let content = Content::of(&kind).map_err(crate::fields::engine)?;
        if !itemized(&address) || !matches!(content, Content::Text | Content::Marks) {
            return Err(undeclared());
        }
        self.next_slot = self.next_slot.max(at + 1);
        self.slots.insert(address.clone(), at);
        self.containers.insert(
            at,
            Container {
                address,
                content,
                kind,
                head: Docs::item(content)?,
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
            let Some(place) = address.iter().position(|key| key.starts_with('$')) else {
                continue;
            };
            let parent = address.get(..place).and_then(|parent| self.slot(parent));
            let id = address
                .get(place)
                .and_then(|key| key.strip_prefix('$'))
                .and_then(ItemId::decode);
            if let (Some(parent), Some(id)) = (parent, id) {
                self.parted.insert((parent, id));
            }
        }
    }

    /// docs/spec/fields/kinds.yaml, Composed
    pub(super) fn part(&mut self) {
        let mut kept = FxHashSet::default();
        for (parent, id) in std::mem::take(&mut self.parted) {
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
            let (Kind::List(item) | Kind::Tree(item)) = &container.kind else {
                continue;
            };
            let mut base = container.address.clone();
            base.push(fold::segment(id));
            for path in fold::contained(item) {
                let mut address = base.clone();
                address.extend(path);
                let Some(at) = self.slot(&address) else {
                    continue;
                };
                let named = self
                    .records
                    .values()
                    .chain(self.foreign.values())
                    .any(|record| {
                        record
                            .edits
                            .iter()
                            .any(|edited| self.slot_in(record, edited) == Some(at))
                    })
                    || self.retained.values().any(|landing| {
                        landing.replaced.iter().any(|(each, _)| *each == at)
                            || landing.undo.iter().any(|each| each.at == at)
                    });
                if named {
                    kept.insert((parent, id));
                    continue;
                }
                self.slots.remove(&address);
                self.view.remove(&at);
                if let Some(gone) = self.containers.remove(&at) {
                    let docs = &gone.head;
                    self.unsaved_docs.extend(
                        docs.chunks
                            .keys()
                            .map(|inc| (at, Doc::Chunk, *inc))
                            .chain(docs.values.keys().map(|number| (at, Doc::Values, *number))),
                    );
                }
                self.unsaved_shapes.insert(at);
                self.unsaved_directories.insert(at);
            }
        }
        self.parted = kept;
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
    pub(super) fn readdress(&mut self, own: u32) {
        let moved: Vec<(usize, Vec<String>)> = self
            .containers
            .iter()
            .filter_map(|(at, held)| {
                let mut changed = false;
                let address = held
                    .address
                    .iter()
                    .map(|key| match key.strip_prefix('$').and_then(ItemId::decode) {
                        Some(id) if id.author.who() == Who::Index(UNINDEXED) => {
                            changed = true;
                            fold::segment(ItemId {
                                author: Author::new(Who::Index(own), id.author.minter()),
                                counter: id.counter,
                            })
                        }
                        _ => key.clone(),
                    })
                    .collect();
                changed.then_some((*at, address))
            })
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

    /// The slot session writer `member` is held under, taken where the field holds none, past
    /// every held index a retired writer of this device's own holds.
    pub(super) fn slot_of(&mut self, member: (u32, Tie)) -> Result<u32, StorageError> {
        let before = self.members.find(member);
        let slot = self.members.slot(member, &mut self.owners)?;
        self.unsaved_owners |= before.is_none();
        Ok(slot)
    }

    /// The index this member holds session writer `member` under: this device's own writers'
    /// where `member` is one of them, current, retired or spent, else its slot's dictionary
    /// index or its slot's own. A room frame names this device's own writers by their ties
    /// ([`session::ROOMED`]).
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

    /// The writers `owners` names, the tie its current one mints under this field's, and the
    /// session writers `members` holds by slot, whose indexes the owners' set holds beside the
    /// retired writers'.
    pub(crate) fn writes(&mut self, owners: &Owners, members: session::Members) {
        self.owners.clone_from(owners);
        for index in members.indexes() {
            self.owners.taken.hold(index);
        }
        self.members = members;
        self.tie = owners.writer.map_or_default(|writer| writer.tie());
    }

    /// The index the view holds the items of own record `counter`'s writer under.
    pub fn held_of(&self, counter: i64) -> u32 {
        self.owners
            .of(counter)
            .map_or_else(|| self.own_index(), Retired::holds)
    }

    /// The index a pending record's own writer's name (`Who::OWN`) folds as: its writer's, for
    /// an own record; a placed record names its author by member index.
    pub(super) fn names_of(&self, record: &Draft) -> u32 {
        match record.author {
            Some(_) => self.own_index(),
            None => self.held_of(record.counter),
        }
    }

    /// The author own record `counter`'s keys and ids are minted under.
    pub(super) fn author_of(&self, counter: i64) -> (Author, Tie) {
        match self.owners.of(counter) {
            Some(retired) => (
                Author::device(retired.index.map_or(Who::OWN, Who::Index)),
                retired.writer.tie(),
            ),
            None => self.author(),
        }
    }

    /// The pending record `dot` names, own or placed.
    pub(super) fn pending(&self, dot: Dot) -> Option<&Draft> {
        match dot.owned() {
            Some(counter) => self.records.get(&counter),
            None => self.foreign.get(&dot),
        }
    }

    /// The rank of pending record `dot`, the least where none is.
    pub(super) fn rank_of(&self, dot: Dot) -> Rank {
        self.pending(dot).map_or_default(Draft::rank)
    }

    /// Every pending record, own and placed, in rank order.
    pub(super) fn ranked(&self) -> Vec<&Draft> {
        self.ranks
            .values()
            .filter_map(|dot| self.pending(*dot))
            .collect()
    }

    /// One container's docs where `over` changed them, `under`'s elsewhere, as the views read them.
    pub(super) fn shown<'a>(&'a self, over: &'a Layer) -> Shown<'a> {
        self.stacked(&|at| [over.get(&at), None])
    }

    /// The containers as the views read them through the layers `layers` names for each, laid on
    /// the head: each doc from the first that holds it.
    pub(super) fn stacked<'a>(
        &'a self,
        layers: &dyn Fn(usize) -> [Option<&'a Docs>; 2],
    ) -> Shown<'a> {
        let [text, marks] = &*self.blanks;
        Shown {
            kind: &self.kind,
            slots: &self.slots,
            views: self
                .containers
                .iter()
                .map(|(at, held)| (*at, Viewed::of(&held.head, &layers(*at))))
                .collect(),
            blanks: [
                Viewed::of(text, &[None, None]),
                Viewed::of(marks, &[None, None]),
            ],
        }
    }
}

/// Entries by the head's index chunk that takes them: one by one, and as whole pages.
type Routed = (
    FxHashMap<Inc, Vec<Placed>>,
    FxHashMap<Inc, Vec<Page<Placed>>>,
);

/// Where the view's entries of `taken`, its index chunks a jump cut again, stand in the head's
/// index: each page whose entries one head chunk holds and no `changed` item of container `at`
/// falls among, whole, to be grafted by pointer, and the entries of every other page one by one,
/// apart from the changed, which hold the head's.
/// `name` in `view` holding `value` as a jump to the head leaves it, the floor the head holds at
/// it kept with it (docs/spec/fields/conflicts.yaml, Framed).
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

/// The index a fold reads `Who::OWN` as while the field's dictionary has given this writer none: the
/// view holds the writer's own keys and ids under it, so a diff over the view names them so.
const UNINDEXED: u32 = u32::MAX;

/// Whether entry `was`, through `maps`, stands at `now`'s key, the two alike otherwise: a re-key
/// of the deployment's fold writes each entry it moved again at its new key.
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

/// The parts `incs` of retired chunk `inc` that a record's `spans`, keyed under its call's table
/// of one place `own`, translate into through `maps`, pushed onto `reached` in the order first
/// reached: a key that names a part already, a span's ends where `inc`'s map holds both, its every
/// piece otherwise.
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

/// The item key `placed` names through `maps`.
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

/// The item `chunk` holds at `key`.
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

/// The items of a list's chunk, each with its key.
fn keyed(chunk: &Chunk) -> impl Iterator<Item = (&Run, i64, &Item)> {
    let keys = chunk
        .text
        .segs
        .iter()
        .flat_map(|seg| (0..seg.len).map(move |at| (&seg.run, seg.off + count(at))));
    keys.zip(chunk.items.iter().flat_map(|items| items.list.iter()))
        .map(|((run, off), item)| (run, off, item))
}

/// The items an op names by id: the one it drops, moves, sets or hangs, and a node's parent.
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
            room: self.room,
            emptied: self.emptied,
        }
    }

    pub(super) fn rank(&self) -> Rank {
        if let Some((_, rank)) = &self.room {
            return room_rank(rank);
        }
        (u64::MAX, ALONE, 0, self.counter)
    }

    /// docs/spec/fields/conflicts.yaml, Framed: the rank a room record's ops fold at, own or
    /// placed (docs/spec/sync/peers.yaml, Ranked); none for an own record writing no room row.
    pub(super) fn framing(&self) -> Option<Framed> {
        self.room
            .map(|(principal, rank)| Framed::room(principal, rank))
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
            room: None,
            emptied: Emptied::No,
        }
    }

    /// Its dot: its writer's slot and its counter there.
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

    /// Its ops as the call's row carries them, each container's at its address, its writer's
    /// tie `own`.
    pub fn row(&self, own: Tie) -> Result<Vec<u8>, StorageError> {
        sequence::chunk::op::Addressed {
            edits: self.edits.clone(),
        }
        .encode(own)
        .map_err(crate::fields::engine)
    }

    /// Its bytes in its store: `zig(counter) lp(mutation id) u64(time bits) u8(emptied, retracted) opt(u32 author)
    /// [u32(slot) opt(writer) bool(landed) where placed] opt(raw(principal 8) u32 u32 u64 u32 u32 u32) u64(sequence) edits opt(opt(writer) pair)`, its edits as its author's frame spells
    /// them ([`session::written`]), the last present once minted, a `pair` being `opt(u64 u64)`
    /// for its control's version, then for its row's, then `opt(raw 16)` for its seed's digest.
    pub fn encode(&self) -> Result<Vec<u8>, StorageError> {
        let mut out = Bytes::new();
        out.i64(self.counter);
        out.str(&self.mutation.id);
        out.u64(self.mutation.time.to_bits());
        out.byte(self.emptied.flags(self.stage.retracted()));
        out.option(self.author.as_ref(), &mut |out, author| out.u32(*author));
        if self.author.is_some() {
            out.u32(self.slot);
            out.option(self.writer.as_ref(), &mut |out, writer| out.raw(&writer.0));
            out.bool(self.stage.answered());
        }
        out.option(self.room.as_ref(), &mut |out, (principal, rank)| {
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
        let mutation = Mutation {
            id: reader.str()?,
            time: f64::from_bits(reader.u64()?),
        };
        let at = reader.at();
        let (emptied, retracted) = Emptied::unflag(reader.byte()?)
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
        record.author = author;
        record.room = room;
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

/// A keyed container's docs a landing replaced, or a whole landing's: `lp(shape) lp(directory) uv(chunks) (u32 lp)*
/// uv(ids) (u32 lp)* uv(slots) (u32 lp)*`.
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

/// Whether `over` holds document `doc`.
fn holds(over: &Layer, (at, doc): (usize, Read)) -> bool {
    let over = over.get(&at);
    match doc {
        Read::Chunk(inc) => over.is_some_and(|over| over.chunks.contains_key(&inc)),
        Read::Ids(number) => over.is_some_and(|over| over.ids.contains_key(&number)),
        Read::Slots(number) => over.is_some_and(|over| over.slots.contains_key(&number)),
        Read::Map(_) | Read::Entry(_) | Read::Scan | Read::Item(_) => true,
    }
}
