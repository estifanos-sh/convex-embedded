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
use std::sync::Arc;

use rustc_hash::{FxHashMap, FxHashSet};
use sequence::chunk::codec::Chunk;
use sequence::chunk::fold::{
    self, Bound, Chunks, Content, Doc as Read, Edited, Fold, Names, Touch, Unchanged, View, Views,
};
use sequence::chunk::items::{Ids, Index, Item, ItemId, Items, Placed};
use sequence::chunk::key::{Author, Inc, Run, Who, resolve};
use sequence::chunk::keyed::{Directory, Reached, Slot, Slots};
use sequence::chunk::list;
use sequence::chunk::map::{Map, Maps};
use sequence::chunk::op::Op;
use sequence::chunk::pages::Page;
use sequence::chunk::rank::{PRINCIPAL, Rank as Framed};
use sequence::chunk::router::{Entry, Router};
use sequence::chunk::text::{Seg, Span, Text, count};
use sequence::{Kind, SAFE, Writer};
use value::{Reader, Refusal, Value, Writer as Bytes};

use super::fine::{Fine, Reading, Standing};
use super::flush::{Doc, Flush, Stored, Writing, mapped, shape, unmapped, unshape};
use super::paged::Paged;
use super::readers::Readers;
use super::record::{Dot, Mutation, Pair, Phase, Place, Version};

use super::BOUND;
use super::session;
use super::undo::{self, Undo, undone};
use super::view::{inc_of, lost};
use crate::error::StorageError;

/// A device's fold never re-keys or splits: its chunks are the deployment's, and only the
/// deployment's fold and a first state write new incarnations (docs/spec/fields/merge.yaml, Born).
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
            Content::Text | Content::Marks => {}
        }
        Ok(docs)
    }
}

/// A pending record: the call that authored it, the mutation whose commit made it, the landing
/// its commit took, its ops on each container it changed, and where it stands on the wire: keyed
/// when written, it is minted by naming the writer whose call carries it and the pair it keyed
/// against, which it goes with again, byte for byte, after a reopen (docs/spec/sync/push.yaml,
/// Lost).
#[derive(Clone, Debug)]
pub struct Pending {
    pub counter: i64,
    pub mutation: Mutation,
    pub client: u32,
    pub sequence: u64,
    pub edits: Vec<Edited>,
    pub phase: Phase,
    pub writer: Option<Writer>,
    pub pair: Pair,
    /// The session member whose frame placed it, none for this device's own.
    pub author: Option<u32>,
    /// The stamp its frame went or came with, 0 before it went (docs/spec/sync/peers.yaml, Stamp).
    pub stamp: u64,
    /// A placed record's frame counter, its dot among its author's frames: the record its author
    /// pushes it in is one below it (docs/spec/sync/peers.yaml, Stamp).
    pub frame: u64,
    /// A placed record held out of the view until its author's status answers it, for the field's
    /// landed copy may already hold it (docs/spec/sync/peers.yaml, Released).
    pub hidden: bool,
}

/// A pending record's place in the fold: by stamp, then author, then counter, an unsent own
/// record past every stamp (docs/spec/sync/peers.yaml, Placed).
pub(super) type Rank = (u64, u32, i64);

/// A directory's shelves by number and least name.
fn layout(directory: &Directory) -> Vec<(Inc, Vec<u8>)> {
    directory
        .shelves()
        .iter()
        .map(|shelf| (shelf.number, shelf.first.clone()))
        .collect()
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

/// The author an own record ranks as while no session names its place.
const ALONE: u32 = u32::MAX;

/// A head's landing, kept while a live client can still name a version before it: each keyed
/// container's docs it replaced as they stood before, the ops that take each sequence container
/// back over it ([`undone`]), and the records of this device it folded.
#[derive(Clone, Debug, Default)]
struct Landing {
    replaced: Vec<(usize, Docs)>,
    undo: Vec<(usize, Vec<Op>)>,
    folded: Vec<Pending>,
}

impl Landing {
    /// What takes container `at` back over this landing: `was`, the docs it replaced, for a keyed
    /// one, else the ops that take `now` back to them over the chunks it wrote, `touched`.
    fn keep(&mut self, at: usize, content: Content, was: Docs, now: &Docs, touched: &[Inc]) {
        if content == Content::Keyed {
            self.replaced.push((at, was));
            return;
        }
        let ops = undone(content, &was, now, touched);
        if !ops.is_empty() {
            self.undo.push((at, ops));
        }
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
    /// Records placed below one folded already, and the records those took back over and
    /// folded again above them.
    pub late: u64,
    pub reverted: u64,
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
    /// chunk.
    pub tightened: u64,
    /// Records folded by a fold of every record again that a writer's naming caused (Indexed),
    /// the records a status or a first landing named a writer's index under, and the placed
    /// readers below the asking record that `stands` looked at, over the documents it read.
    pub named: u64,
    /// List and tree chunks a re-cut of the deployment's made the view cut again, and items a
    /// landing took from one chunk of the view and put in another.
    pub recut: u64,
    pub across: u64,
    pub asked: u64,
    pub reads: u64,
    pub sharing: u64,
    /// What a list's and a tree's items cost a landing, in the box the counters are in so the
    /// field stays small.
    items: Itemwise,
}

/// What each record's fold read, beside its counter and container: documents, and the keyed
/// names by their exact bytes.
#[derive(Default)]
struct Traces {
    docs: Vec<(Dot, usize, Read)>,
    spans: Vec<(Dot, usize, std::ops::Range<usize>)>,
    names: Names,
}

impl Traces {
    fn add(&mut self, dot: Dot, at: usize, fold: &mut Fold<'_>) {
        let (docs, names) = fold.traced();
        self.docs.extend(docs.iter().map(|doc| (dot, at, *doc)));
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

/// What ranks the frames a member placed (docs/spec/fields/conflicts.yaml, Framed): the
/// principal of its session, and the greatest stamp of each principal's floors the chunks landed
/// since the store last took them, which its clock absorbs (docs/spec/sync/peers.yaml, Stamp).
/// Boxed, so a field never placed in carries one pointer of it.
#[derive(Default)]
struct Framing {
    principal: Option<[u8; PRINCIPAL]>,
    absorbed: FxHashMap<[u8; PRINCIPAL], u64>,
}

impl Framing {
    /// The floors of the keyed entries and the items `heads` carry, each raising its principal's
    /// greatest stamp.
    fn absorb(&mut self, heads: &[(Vec<String>, Head)]) {
        let keyed = heads
            .iter()
            .flat_map(|(_, head)| head.slots.iter())
            .flat_map(|slots| slots.entries.iter())
            .filter_map(|slot| slot.floor.as_ref());
        let items = heads
            .iter()
            .flat_map(|(_, head)| head.ids.iter())
            .flat_map(|ids| {
                let kept = ids.kept.iter().filter_map(|kept| kept.rank.as_ref());
                ids.entries
                    .iter()
                    .filter_map(|placed| placed.floor.as_ref())
                    .chain(kept)
            });
        for floor in keyed.chain(items) {
            let stamp = self.absorbed.entry(floor.principal).or_default();
            *stamp = (*stamp).max(floor.stamp);
        }
    }
}

pub struct Containers {
    pub kind: Kind,
    pub addresses: Vec<Vec<String>>,
    pub contents: Vec<Content>,
    pub kinds: Vec<Kind>,
    pub head: Vec<Docs>,
    view: Vec<Docs>,
    /// Whether the view folds every pending record again: none folded since the field opened,
    /// or the writer's index resolved under the keys its records name as its own.
    stale: bool,
    /// Whether the fold of every record again `stale` calls for is a writer's naming's (Indexed).
    naming: bool,
    /// The documents each pending record's fold read, by container, and the records that read
    /// each one, ordered by rank.
    readers: Readers,
    /// What the last fold read, emptied: a placement's fold reuses its buffers.
    traces: Option<Box<Traces>>,
    /// What each pending record's fold read of a keyed container by name, ordered by rank.
    fine: Box<Fine>,
    /// What takes the view back over each pending record's fold, by container, and the pending
    /// records by rank.
    undos: FxHashMap<Dot, Vec<(usize, Undo)>>,
    ranks: BTreeMap<Rank, Dot>,
    /// The documents the view folds again from the head; those a jump replaced since its last
    /// fold, which fold again unless the landed records leave them as the head holds them; and
    /// the containers whose router, index or directory a jump replaced; and the chunks a jump
    /// retired, by container.
    dirty: FxHashSet<(usize, Read)>,
    replaced: FxHashSet<(usize, Read)>,
    /// Of those, the ones the head did not hold before the jump: a pending record that read
    /// one read its absence, so it folds again unless the landed records wrote it.
    added: FxHashSet<(usize, Read)>,
    reshaped: BTreeSet<usize>,
    retired: BTreeSet<(usize, Inc)>,
    /// Each container a jump replaced since the view's last fold as it stood then: its router,
    /// index, directory and maps, and each document a jump replaced as it stood.
    was: Vec<Option<Docs>>,
    /// The records that left pending since the view's last fold, own and placed, folded or
    /// refused.
    landed: Vec<Pending>,
    pub own: Option<u32>,
    pub counter: i64,
    /// The writer's key counter: the next key or id a diff mints.
    pub offs: i64,
    pub records: BTreeMap<i64, Pending>,
    /// Each other session member's record placed over the view, by its dot.
    pub foreign: BTreeMap<Dot, Pending>,
    /// This member's place while a session is open, whose index its unindexed writer folds as.
    pub session: Option<u32>,
    /// The index of the field's dictionary each member's writer holds, by its place, once a
    /// status answer named it (docs/spec/sync/peers.yaml, Indexed).
    indexes: BTreeMap<u32, u32>,
    /// The record through which each member's pushes are decided, by its place, as the latest
    /// status answered here, none where it answered none decided (docs/spec/sync/peers.yaml,
    /// Released).
    decided: BTreeMap<u32, Option<u64>>,
    framing: Box<Framing>,
    /// Records a window stepped over.
    pub windowed: std::cell::Cell<u64>,
    /// Every record below it is on the wire: where a mint, a size or a send starts.
    unsent: i64,
    pub sequence: u64,
    retained: BTreeMap<u64, Landing>,
    pub acks: BTreeMap<u32, u64>,
    pub folds: Box<Folds>,
    /// What changed since the last flush: each doc by container, kind and number, each
    /// container's shape, each record.
    unsaved_docs: BTreeSet<(usize, Doc, Inc)>,
    unsaved_shapes: BTreeSet<usize>,
    unsaved_records: BTreeSet<Dot>,
    unsaved_maps: Vec<(usize, Map)>,
    /// The pages the store holds of each list chunk and index chunk.
    paged: Paged,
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
        Self::first(kind, &mut 0)
    }

    /// The field's containers empty, numbered from the field's one counter `next` in address order
    /// as the deployment's first state numbers them.
    fn first(kind: Kind, next: &mut Inc) -> Result<Self, StorageError> {
        let addresses = fold::addresses(&kind);
        let mut kinds = Vec::with_capacity(addresses.len());
        let mut contents = Vec::with_capacity(addresses.len());
        let mut head = Vec::with_capacity(addresses.len());
        for address in &addresses {
            let inner = kind_at(&kind, address)?;
            let content = Content::of(&inner).map_err(crate::fields::engine)?;
            head.push(Docs::empty(content, next)?);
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
            naming: false,
            readers: Readers::default(),
            traces: None,
            fine: Box::default(),
            undos: FxHashMap::default(),
            ranks: BTreeMap::new(),
            dirty: FxHashSet::default(),
            replaced: FxHashSet::default(),
            added: FxHashSet::default(),
            reshaped: BTreeSet::new(),
            retired: BTreeSet::new(),
            was: vec![None; head_len],
            landed: Vec::new(),
            own: None,
            counter: 0,
            offs: 1,
            records: BTreeMap::new(),
            foreign: BTreeMap::new(),
            session: None,
            indexes: BTreeMap::new(),
            decided: BTreeMap::new(),
            framing: Box::default(),
            unsent: 0,
            windowed: std::cell::Cell::new(0),
            sequence: 0,
            retained: BTreeMap::new(),
            acks: BTreeMap::new(),
            folds: Box::default(),
            unsaved_docs: BTreeSet::new(),
            unsaved_shapes: (0..head_len).collect(),
            unsaved_records: BTreeSet::new(),
            unsaved_maps: Vec::new(),
            paged: Paged::default(),
        })
    }

    /// Whether `doc` of container `at` is a list's or a tree's chunk, which the view follows by
    /// its items (docs/spec/fields/log.yaml, Itemized).
    fn itemwise(&self, at: usize, doc: &Read) -> bool {
        matches!(doc, Read::Chunk(_))
            && matches!(self.contents.get(at), Some(Content::List | Content::Tree))
    }

    fn author(&self) -> Author {
        Author::device(self.own.map_or(Who::OWN, Who::Index))
    }

    fn own_index(&self) -> u32 {
        self.own
            .unwrap_or_else(|| self.session.map_or(UNINDEXED, session::index))
    }

    /// The pending record `dot` names, own or placed.
    fn pending(&self, dot: Dot) -> Option<&Pending> {
        match dot.owned() {
            Some(counter) => self.records.get(&counter),
            None => self.foreign.get(&dot),
        }
    }

    /// The sequence of the record another member's frame placed that `dot` names.
    fn placed_at(&self, dot: Dot) -> Option<u64> {
        self.foreign.get(&dot).map(|record| record.sequence)
    }

    /// The rank of pending record `dot`, the least where none is.
    fn rank_of(&self, dot: Dot) -> Rank {
        self.pending(dot).map_or_default(|record| self.rank(record))
    }

    fn rank(&self, record: &Pending) -> Rank {
        match record.author {
            Some(author) => (record.stamp, author, record.counter),
            None if record.stamp == 0 => (u64::MAX, self.session.unwrap_or(ALONE), record.counter),
            None => (record.stamp, self.session.unwrap_or(ALONE), record.counter),
        }
    }

    /// docs/spec/fields/conflicts.yaml, Framed: the rank a placed record's keyed resets fold at,
    /// its principal's framed record: none for an own record, which stands above every placed
    /// one until it lands, nor for one placed before this member knew its principal.
    fn framing(&self, record: &Pending) -> Option<Framed> {
        let (Some(_), Some(principal), Some(writer)) =
            (record.author, self.framing.principal, record.writer)
        else {
            return None;
        };
        let counter = u64::try_from(record.counter).ok()?;
        (record.stamp > 0 && record.stamp < SAFE)
            .then(|| Framed::new(principal, record.stamp, writer, counter))
    }

    /// Every pending record, own and placed, in rank order.
    fn ranked(&self) -> Vec<&Pending> {
        self.ranks
            .values()
            .filter_map(|dot| self.pending(*dot))
            .collect()
    }

    /// One container's docs where `over` changed them, `under`'s elsewhere, as the views read them.
    fn shown<'a>(&'a self, over: &'a [Docs]) -> Shown<'a> {
        self.layered(&[], over)
    }

    /// The containers as the views read them through `over` laid on `ground` laid on the head:
    /// each doc from the first that holds it.
    fn layered<'a>(&'a self, ground: &'a [Docs], over: &'a [Docs]) -> Shown<'a> {
        let mut shown = Shown {
            addresses: &self.addresses,
            routers: Vec::with_capacity(self.head.len()),
            chunks: Vec::with_capacity(self.head.len()),
            ids: Vec::with_capacity(self.head.len()),
            slots: Vec::with_capacity(self.head.len()),
        };
        for (at, head) in self.head.iter().enumerate() {
            let layers = [over.get(at), ground.get(at)];
            let layers = || layers.iter().copied().flatten();
            let router = layers()
                .find(|docs| !docs.router.entries().is_empty())
                .map_or(&head.router, |docs| &docs.router);
            shown.routers.push(router);
            shown.chunks.push(
                router
                    .entries()
                    .iter()
                    .filter_map(|entry| {
                        layers()
                            .find_map(|docs| docs.chunks.get(&entry.inc))
                            .or_else(|| head.chunks.get(&entry.inc))
                    })
                    .collect(),
            );
            let index = layers()
                .find(|docs| !docs.index.shelves().is_empty())
                .map_or(&head.index, |docs| &docs.index);
            shown.ids.push(
                index
                    .shelves()
                    .iter()
                    .filter_map(|shelf| {
                        layers()
                            .find_map(|docs| docs.ids.get(&shelf.number))
                            .or_else(|| head.ids.get(&shelf.number))
                    })
                    .collect(),
            );
            let directory = layers()
                .find(|docs| !docs.directory.shelves().is_empty())
                .map_or(&head.directory, |docs| &docs.directory);
            shown.slots.push(
                directory
                    .shelves()
                    .iter()
                    .filter_map(|shelf| {
                        layers()
                            .find_map(|docs| docs.slots.get(&shelf.number))
                            .or_else(|| head.slots.get(&shelf.number))
                    })
                    .collect(),
            );
        }
        shown
    }

    /// Folds `records` into `over`, the containers' overlay of `ground` (none, or the view a fold
    /// leaves as it is) over the head, in the order given, each
    /// document a record's fold read named in `traced` beside its counter and container; answers
    /// the first refusal a record's fold answered, having folded nothing of it. A container
    /// `before` holds folds through the maps it held. `undos`, when the fold is the view's, takes
    /// what takes the view back over each record.
    fn fold_into(
        &self,
        before: &[Option<Docs>],
        ground: &[Docs],
        over: &mut [Docs],
        records: &[&Pending],
        traced: &mut Traces,
        undos: Option<&mut FxHashMap<Dot, Vec<(usize, Undo)>>>,
    ) -> Result<Option<StorageError>, StorageError> {
        self.fold_cut(before, ground, over, records, traced, undos, None)
    }

    /// [`Containers::fold_into`], each container finished under [`BOUND`] with its re-keys and
    /// splits numbered from the field's counter `next` when one is given: a first state's cut
    /// (docs/spec/fields/merge.yaml, Born). Without one it never re-keys.
    #[expect(
        clippy::too_many_arguments,
        clippy::too_many_lines,
        reason = "one fold body behind fold_into and a first state's cut"
    )]
    fn fold_cut(
        &self,
        before: &[Option<Docs>],
        ground: &[Docs],
        over: &mut [Docs],
        records: &[&Pending],
        traced: &mut Traces,
        mut undos: Option<&mut FxHashMap<Dot, Vec<(usize, Undo)>>>,
        mut next: Option<&mut Inc>,
    ) -> Result<Option<StorageError>, StorageError> {
        let mut refusal = None;
        let own = self.own_index();
        if let Some(undos) = undos.as_deref_mut() {
            for record in records {
                undos.remove(&record.dot());
            }
        }
        for (at, head) in self.head.iter().enumerate() {
            let address = self.addresses.get(at).ok_or_else(|| lost("container"))?;
            let edits: Vec<(Dot, Option<Framed>, &[sequence::chunk::op::Op])> = records
                .iter()
                .flat_map(|record| {
                    let rank = self.framing(record);
                    record
                        .edits
                        .iter()
                        .map(move |edited| (record.dot(), rank, edited))
                })
                .filter(|(_, _, edited)| edited.address == *address)
                .map(|(dot, rank, edited)| (dot, rank, edited.ops.as_slice()))
                .collect();
            if edits.is_empty() {
                continue;
            }
            let docs = over.get_mut(at).ok_or_else(|| lost("container"))?;
            let content = *self.contents.get(at).ok_or_else(|| lost("container"))?;
            let kind = self.kinds.get(at).ok_or_else(|| lost("container"))?.clone();
            let under = ground.get(at);
            let router = if docs.router.entries().is_empty() && content != Content::Keyed {
                under
                    .filter(|docs| !docs.router.entries().is_empty())
                    .map_or(&head.router, |docs| &docs.router)
                    .clone()
            } else {
                std::mem::take(&mut docs.router)
            };
            let index = if docs.index.shelves().is_empty() {
                under
                    .filter(|docs| !docs.index.shelves().is_empty())
                    .map_or(&head.index, |docs| &docs.index)
                    .clone()
            } else {
                std::mem::take(&mut docs.index)
            };
            let directory = if docs.directory.shelves().is_empty() {
                under
                    .filter(|docs| !docs.directory.shelves().is_empty())
                    .map_or(&head.directory, |docs| &docs.directory)
                    .clone()
            } else {
                std::mem::take(&mut docs.directory)
            };
            let maps = before
                .get(at)
                .and_then(Option::as_ref)
                .map_or(&head.maps, |was| &was.maps);
            let mut reader = Over {
                view: docs,
                ground: under,
                head,
                moved: FxHashSet::default(),
            };
            let mut fold = Fold::new(content, router, maps, &mut reader)
                .tracing(std::mem::take(&mut traced.names));
            fold = match content {
                Content::List | Content::Tree => fold.indexed(index),
                Content::Keyed => fold.keyed(directory, kind),
                Content::Text | Content::Marks => fold,
            };
            for (dot, rank, ops) in &edits {
                fold.ranked(*rank);
                let refused = match undos.as_deref_mut() {
                    Some(undos) => {
                        let (refused, undo) = undo::folded(&mut fold, content, ops, &[own])
                            .map_err(crate::fields::engine)?;
                        undos.entry(*dot).or_default().push((at, undo));
                        refused
                    }
                    None => fold.record(ops, &[own]).map_err(crate::fields::engine)?,
                };
                if let Some(refused) = refused {
                    refusal.get_or_insert_with(|| crate::fields::engine(refused));
                }
                traced.add(*dot, at, &mut fold);
            }
            traced.names = fold.take_names();
            let mut never = Inc::MAX;
            let (bound, counter) = match next.as_deref_mut() {
                Some(next) => (&BOUND, next),
                None => (&UNBOUNDED, &mut never),
            };
            let folded = fold
                .finish(bound, counter, 0)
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

    /// The view as head ⊕ pending once more: every record folded again when it is stale, and
    /// otherwise only the closure of what moved under it: each document a jump replaced or a
    /// record that left had read, the records that read one, the documents those read, and so on;
    /// those documents put back to the head's and those records folded again in counter order. A
    /// record that now reads a document another record outside the closure read joins it, and
    /// the closure folds again. One that fails part way leaves the view stale, so the next folds
    /// every record again.
    fn fresh(&mut self) -> Result<(), StorageError> {
        let freshened = self.refresh();
        self.stale |= freshened.is_err();
        freshened
    }

    /// What a jump or a leaving record moved since the view's last fold, as the view now holds it.
    fn cleared(&mut self) {
        self.dirty.clear();
        self.replaced.clear();
        self.added.clear();
        self.reshaped.clear();
        self.retired.clear();
        self.landed.clear();
        self.folds.items.resets.clear();
        self.was = vec![None; self.head.len()];
    }

    fn refresh(&mut self) -> Result<(), StorageError> {
        if self.stale {
            let mut over = vec![Docs::default(); self.head.len()];
            let records = self.ranked();
            let mut traced = Traces::default();
            let mut undos = FxHashMap::default();
            self.fold_into(&[], &[], &mut over, &records, &mut traced, Some(&mut undos))?;
            let whole = records.len() as u64;
            self.folds.records += whole;
            if std::mem::take(&mut self.naming) {
                self.folds.named += whole;
            } else {
                self.folds.whole += whole;
            }
            self.folds.rebuilt += 1;
            self.view = over;
            self.undos = undos;
            self.readers.clear();
            self.fine.clear();
            self.note(&traced);
            self.stale = false;
            self.cleared();
            return Ok(());
        }
        self.land()?;
        if self.dirty.is_empty() && self.reshaped.is_empty() && self.folds.items.tighten.is_empty()
        {
            self.folds.items.resets.clear();
            return Ok(());
        }
        let mut docs = std::mem::take(&mut self.dirty);
        let mut seeds: Vec<(usize, Read)> = docs.iter().copied().collect();
        let moved: BTreeSet<Dot> = seeds.iter().flat_map(|doc| self.readers.of(doc)).collect();
        let mut again = BTreeSet::new();
        for dot in std::mem::take(&mut self.folds.items.tighten) {
            if again.insert(dot) {
                self.folds.tightened += 1;
                for read in self.unnote(dot) {
                    if !self.itemwise(read.0, &read.1) && docs.insert(read) {
                        seeds.push(read);
                    }
                }
            }
        }
        let mut reshaped = std::mem::take(&mut self.reshaped);
        loop {
            while let Some(doc) = seeds.pop() {
                let readers: Vec<Dot> = self.readers.of(&doc).collect();
                for dot in readers {
                    if !again.insert(dot) {
                        continue;
                    }
                    for read in self.unnote(dot) {
                        if !self.itemwise(read.0, &read.1) && docs.insert(read) {
                            seeds.push(read);
                        }
                    }
                }
            }
            for (at, doc) in &docs {
                reshaped.insert(*at);
                self.unfold(*at, *doc)?;
            }
            for at in &reshaped {
                self.reshape(*at)?;
            }
            let mut view = std::mem::take(&mut self.view);
            let mut undos = std::mem::take(&mut self.undos);
            let mut records: Vec<&Pending> =
                again.iter().filter_map(|dot| self.pending(*dot)).collect();
            records.sort_by_key(|record| self.rank(record));
            let count = records.len() as u64;
            let mut traced = Traces::default();
            let folded =
                self.fold_into(&[], &[], &mut view, &records, &mut traced, Some(&mut undos));
            drop(records);
            self.view = view;
            self.undos = undos;
            self.stale |= folded.is_err();
            folded?;
            self.folds.records += count;
            self.folds.rebuilt += 1;
            for (_, at, doc) in &traced.docs {
                let doc = (*at, *doc);
                if !self.itemwise(doc.0, &doc.1) && !docs.contains(&doc) && self.readers.read(&doc)
                {
                    docs.insert(doc);
                    seeds.push(doc);
                }
            }
            if seeds.is_empty() {
                self.note(&traced);
                self.folds.items.resets.clear();
                self.folds.moved += moved.len() as u64;
                self.folds.spread += again.len().saturating_sub(moved.len()) as u64;
                return Ok(());
            }
        }
    }

    /// Document `doc` of container `at` in the view put back to the head's: an index entry to the
    /// head's entry for its item, in the view's index chunk that holds it.
    fn unfold(&mut self, at: usize, doc: Read) -> Result<(), StorageError> {
        let (Some(view), Some(head)) = (self.view.get_mut(at), self.head.get(at)) else {
            return Err(lost("container"));
        };
        match doc {
            Read::Chunk(inc) => drop(view.chunks.remove(&inc)),
            Read::Ids(number) => drop(view.ids.remove(&number)),
            Read::Slots(number) => drop(view.slots.remove(&number)),
            Read::Entry(id) => {
                let number = head.index.find(&id).map_err(crate::fields::engine)?;
                let standing = head.ids.get(&number).and_then(|held| held.get(&id));
                let itemwise = matches!(self.contents.get(at), Some(Content::List | Content::Tree));
                if itemwise {
                    let stood = match self.folds.items.resets.remove(&(at, id)) {
                        Some(stood) => stood,
                        None => view
                            .ids
                            .get(&number)
                            .or_else(|| head.ids.get(&number))
                            .and_then(|ids| ids.get(&id))
                            .cloned(),
                    };
                    let mut taken_from = None;
                    if let Some(stood) = stood {
                        let key = standing_key(&head.maps, &stood)?;
                        taken_from = Some(inc_of(&key.run)?);
                        if let Some(chunk) = view.chunks.get_mut(&inc_of(&key.run)?) {
                            chunk
                                .take(&head.router, &key)
                                .map_err(crate::fields::engine)?;
                        }
                    }
                    if let Some(placed) = standing {
                        let key = standing_key(&head.maps, placed)?;
                        let inc = inc_of(&key.run)?;
                        self.folds.across += u64::from(taken_from.is_some_and(|from| from != inc));
                        if let Some(chunk) = view.chunks.get_mut(&inc) {
                            let from = head
                                .chunks
                                .get(&inc)
                                .ok_or_else(|| lost("the head's chunk of a standing item"))?;
                            let item = item_at(from, &head.router, &key)?
                                .ok_or_else(|| lost("a standing item in its chunk"))?;
                            let keys = Seg {
                                run: key.run,
                                off: key.off,
                                len: 1,
                                text: String::new(),
                            };
                            chunk
                                .put(&head.router, keys, vec![item.clone()])
                                .map_err(crate::fields::engine)?;
                        }
                    }
                    self.folds.resets += 1;
                }
                if let Some(ids) = view.ids.get_mut(&number) {
                    match standing {
                        Some(placed) => ids.set(placed.clone()),
                        None => ids.remove(&id),
                    }
                    if itemwise {
                        match head.ids.get(&number).and_then(|held| held.awaits(&id)) {
                            Some(kept) => ids.keep(kept.clone()),
                            None => drop(ids.met(&id)),
                        }
                    }
                }
            }
            Read::Map(_) | Read::Scan | Read::Item(_) => {}
        }
        Ok(())
    }

    /// What the jumps since the view's last fold moved under it. The records that left pending
    /// since, folded or refused, are folded again over the head as it stood then (`was`): a
    /// document they
    /// read or a jump replaced that they leave as the head holds it now, which no pending record
    /// before one of them read, stands in the view as it is (every pending record that read it
    /// folded after them already); any other folds again. An index is compared entry by entry,
    /// and the view's index chunks a jump replaced are cut again at the head's.
    fn land(&mut self) -> Result<(), StorageError> {
        let was = std::mem::replace(&mut self.was, vec![None; self.head.len()]);
        let landed = std::mem::take(&mut self.landed);
        let leaving = !landed.is_empty();
        let mut replaced = std::mem::take(&mut self.replaced);
        let mut added = std::mem::take(&mut self.added);
        let mut over: Vec<Docs> = was
            .iter()
            .map(|before| before.clone().unwrap_or_default())
            .collect();
        let mut records: Vec<&Pending> = landed.iter().collect();
        records.sort_by_key(|record| self.rank(record));
        let mut traced = Traces::default();
        if !records.is_empty() {
            self.fold_into(&was, &[], &mut over, &records, &mut traced, None)?;
            self.folds.records += records.len() as u64;
        }
        let moved = self.items_changed(&was, &over, &replaced)?;
        let mut changed = self.recuts(&was, &over, &mut replaced)?;
        changed.extend(moved);
        self.folds.changed += changed.len() as u64;
        let ranks: FxHashMap<Dot, Rank> = landed
            .iter()
            .map(|record| (record.dot(), self.rank(record)))
            .collect();
        let mut last: FxHashMap<(usize, Read), Rank> = FxHashMap::default();
        let mut named: FxHashSet<usize> = FxHashSet::default();
        let mut named_items: FxHashSet<(usize, ItemId)> = FxHashSet::default();
        let mut clashed: FxHashSet<usize> = FxHashSet::default();
        for &(dot, at, doc) in &traced.docs {
            let rank = ranks.get(&dot).copied().unwrap_or_default();
            match Reading::decode(&doc) {
                Some(Reading::Item(id)) => {
                    named_items.insert((at, id));
                }
                Some(reading) => {
                    named.insert(at);
                    if self.fine.disagrees(at, rank, &reading) {
                        clashed.insert(at);
                    }
                }
                None => {
                    let held = last.entry((at, doc)).or_insert(rank);
                    *held = (*held).max(rank);
                }
            }
        }
        let adds = self.adding(&traced, &ranks, &mut named, &mut clashed);
        let itemized = self.itemized(&last, &named_items, &mut clashed);
        let retired = std::mem::take(&mut self.retired);
        self.retire(&was, &mut over, &mut last, retired)?;
        if !leaving {
            self.resplit(&was, &over, &mut replaced, &mut added);
        }
        let candidates: Vec<(usize, Read)> = replaced
            .into_iter()
            .chain(last.keys().copied())
            .chain(changed.iter().map(|(at, id)| (*at, Read::Entry(*id))))
            .collect();
        for doc in candidates {
            if self.itemwise(doc.0, &doc.1) {
                continue;
            }
            if !self.readers.read(&doc) {
                self.dirty.insert(doc);
                continue;
            }
            let after = match doc {
                (at, Read::Chunk(_)) if itemized.contains(&at) => !clashed.contains(&at),
                (at, Read::Slots(_)) if named.contains(&at) => !clashed.contains(&at),
                _ => {
                    let first = self.readers.first(&doc);
                    last.get(&doc)
                        .is_none_or(|landed| first.is_some_and(|reader| reader > *landed))
                }
            };
            let mut alike = match doc {
                (at, Read::Entry(id)) => !changed.contains(&(at, id)),
                _ => (!added.contains(&doc) || holds(&over, doc)) && self.alike(&over, doc)?,
            };
            if let (false, true, (at, Read::Slots(number))) = (alike, after, doc) {
                alike = self.settled(&was, &over, at, number, &adds, leaving);
            }
            if !(after && alike) {
                self.dirty.insert(doc);
            }
        }
        self.folds.widest = self.folds.widest.max(self.readers.widest());
        Ok(())
    }

    /// What the landed records did to each name of a container, `named` and `clashed` taking the
    /// containers whose names they read and those where a pending record below a landed one read a
    /// name it touched.
    fn adding<'a>(
        &self,
        traced: &'a Traces,
        ranks: &FxHashMap<Dot, Rank>,
        named: &mut FxHashSet<usize>,
        clashed: &mut FxHashSet<usize>,
    ) -> Adds<'a> {
        let mut adds: Adds<'a> = FxHashMap::default();
        for (dot, at, name, touch) in traced.each() {
            let rank = ranks.get(&dot).copied().unwrap_or_default();
            named.insert(at);
            if self.fine.disagrees_name(at, rank, name, touch) {
                clashed.insert(at);
            }
            let (only, top) = adds
                .entry(at)
                .or_default()
                .entry(&**name)
                .or_insert((true, rank));
            *only &= touch == Touch::Sum;
            *top = (*top).max(rank);
        }
        adds
    }

    /// The containers whose items the landed records touched, `last` naming each document by the
    /// rank of the last that read it; of those, the ones where a pending record below a landed
    /// one read an item it touched go in `clashed`.
    fn itemized(
        &self,
        last: &FxHashMap<(usize, Read), Rank>,
        written: &FxHashSet<(usize, ItemId)>,
        clashed: &mut FxHashSet<usize>,
    ) -> FxHashSet<usize> {
        let mut itemized = FxHashSet::default();
        for ((at, doc), landed) in last {
            let Read::Entry(id) = doc else {
                continue;
            };
            itemized.insert(*at);
            let crossed = if written.contains(&(*at, *id)) {
                self.readers
                    .first(&(*at, *doc))
                    .is_some_and(|reader| reader < *landed)
            } else {
                self.fine.written(*at, *id, *landed)
            };
            if crossed {
                clashed.insert(*at);
            }
        }
        itemized
    }

    /// Each container's index chunks a jump replaced, cut again at the head's; the items whose
    /// entries they leave apart from the head's.
    fn recuts(
        &mut self,
        was: &[Option<Docs>],
        over: &[Docs],
        replaced: &mut FxHashSet<(usize, Read)>,
    ) -> Result<FxHashSet<(usize, ItemId)>, StorageError> {
        let mut changed: FxHashSet<(usize, ItemId)> = FxHashSet::default();
        for (at, before) in was.iter().enumerate() {
            let (Some(before), Some(folded)) = (before, over.get(at)) else {
                continue;
            };
            let numbers: Vec<Inc> = replaced
                .iter()
                .filter_map(|(each, doc)| match doc {
                    Read::Ids(number) if *each == at => Some(*number),
                    _ => None,
                })
                .collect();
            for number in &numbers {
                replaced.remove(&(at, Read::Ids(*number)));
            }
            if !numbers.is_empty() || !folded.ids.is_empty() {
                self.recut(at, before, folded, &numbers, &mut changed)?;
            }
        }
        Ok(changed)
    }

    /// Each item of a list or a tree whose key or value the head holds apart from the head the
    /// view was folded over with the landed records folded into it (`over`), by its container; an
    /// item the old chunk held twice is apart. Where the view held each is kept for its reset.
    fn items_changed(
        &mut self,
        was: &[Option<Docs>],
        over: &[Docs],
        replaced: &FxHashSet<(usize, Read)>,
    ) -> Result<FxHashSet<(usize, ItemId)>, StorageError> {
        let mut changed = FxHashSet::default();
        for (at, folded) in over.iter().enumerate() {
            if !matches!(self.contents.get(at), Some(Content::List | Content::Tree)) {
                continue;
            }
            let (Some(head), Some(view)) = (self.head.get(at), self.view.get(at)) else {
                return Err(lost("container"));
            };
            let mut incs: BTreeSet<Inc> = replaced
                .iter()
                .filter_map(|(each, doc)| match doc {
                    Read::Chunk(inc) if *each == at => Some(*inc),
                    _ => None,
                })
                .collect();
            incs.extend(folded.chunks.keys().copied());
            if incs.is_empty() {
                continue;
            }
            let mut then: FxHashMap<ItemId, (Span, &Item)> = FxHashMap::default();
            let mut apart: Vec<(ItemId, Option<Span>)> = Vec::new();
            for chunk in folded.chunks.values() {
                let retired = !head.router.holds(chunk.inc);
                for (run, off, item) in keyed(chunk) {
                    let mut key = Span {
                        run: Run::clone(run),
                        off,
                        len: 1,
                    };
                    if retired {
                        key = standing_key(
                            &head.maps,
                            &Placed {
                                id: item.id,
                                run: key.run,
                                off,
                                node: None,
                                floor: None,
                            },
                        )?;
                    }
                    self.folds.walked += 1;
                    if let Some((twice, _)) = then.insert(item.id, (key, item)) {
                        apart.push((item.id, Some(twice)));
                    }
                }
            }
            for inc in &incs {
                if !head.router.holds(*inc) {
                    continue;
                }
                let Some(chunk) = head.chunks.get(inc) else {
                    continue;
                };
                self.folds.chunks += 1;
                for (run, off, item) in keyed(chunk) {
                    self.folds.walked += 1;
                    match then.remove(&item.id) {
                        Some((key, was))
                            if key.run == *run && key.off == off && was.value == item.value => {}
                        Some((key, _)) => apart.push((item.id, Some(key))),
                        None => apart.push((item.id, None)),
                    }
                }
            }
            apart.extend(then.into_iter().map(|(id, (key, _))| (id, Some(key))));
            let index = was
                .get(at)
                .and_then(Option::as_ref)
                .map_or(&head.index, |before| &before.index);
            for (id, key) in apart {
                let number = index.find(&id).map_err(crate::fields::engine)?;
                let shown = match view.ids.get(&number) {
                    Some(ids) => ids.get(&id).cloned(),
                    None => key.map(|key| Placed {
                        id,
                        run: key.run,
                        off: key.off,
                        node: None,
                        floor: None,
                    }),
                };
                self.folds.items.resets.insert((at, id), shown);
                changed.insert((at, id));
            }
        }
        Ok(changed)
    }

    /// The containers whose keyed documents the jump cut, each [`Containers::split`] the view
    /// takes up leaving its documents out of `replaced` and `added`.
    fn resplit(
        &mut self,
        was: &[Option<Docs>],
        over: &[Docs],
        replaced: &mut FxHashSet<(usize, Read)>,
        added: &mut FxHashSet<(usize, Read)>,
    ) {
        for at in 0..self.head.len() {
            let cut = was
                .get(at)
                .and_then(Option::as_ref)
                .zip(self.head.get(at))
                .is_some_and(|(before, now)| layout(&before.directory) != layout(&now.directory));
            if !cut {
                continue;
            }
            let group: BTreeSet<Inc> = replaced
                .iter()
                .chain(added.iter())
                .filter_map(|doc| match doc {
                    (held, Read::Slots(number)) if *held == at => Some(*number),
                    _ => None,
                })
                .collect();
            if self.split(was, over, at, &group) {
                for number in group {
                    replaced.remove(&(at, Read::Slots(number)));
                    added.remove(&(at, Read::Slots(number)));
                }
            }
        }
    }

    /// What a jump that left name `name` of container `at` apart from the view's base (`now`
    /// against the head's `then`) does to the view: nothing where a pending record overwrites
    /// it; the head's entry where no pending record touched it, or where they only read it and it
    /// stands in both; the view's sum moved by the difference where they only add to it and it
    /// stands in both; else its readers fold again.
    fn jumped(&self, at: usize, name: &[u8], now: Option<&Value>, then: Option<&Value>) -> Moved {
        if !self.fine.whole(at) {
            return Moved::Fold;
        }
        match (self.fine.standing(at, name), now, then) {
            (Standing::Put, _, _) => Moved::Keep,
            (Standing::Sums, Some(Value::Int64(now)), Some(Value::Int64(then))) => {
                match now.checked_sub(*then) {
                    Some(difference) => Moved::Put(None, difference),
                    None => Moved::Fold,
                }
            }
            (Standing::Free, _, _) | (Standing::Reads, Some(_), Some(_)) => {
                Moved::Put(then.cloned(), 0)
            }
            _ => Moved::Fold,
        }
    }

    /// Keyed documents a jump cut: each old document kept its first name and the documents made
    /// from it (`group`, with every one the jump replaced) hold what it held. The view's copies
    /// of the old documents, moved by what the jump changed as [`Containers::jumped`] says, are
    /// cut again at the head's directory, and each record that read an old document reads the
    /// documents its names stand in now. Answers whether the view stands so; it is left as it
    /// was when not.
    fn split(
        &mut self,
        was: &[Option<Docs>],
        over: &[Docs],
        at: usize,
        group: &BTreeSet<Inc>,
    ) -> bool {
        let Some(Some(before)) = was.get(at) else {
            return false;
        };
        let Some(head) = self.head.get(at) else {
            return false;
        };
        let refines = before.directory.shelves().iter().all(|old| {
            head.directory
                .shelves()
                .iter()
                .any(|now| now.number == old.number && now.first == old.first)
        }) && head.directory.shelves().iter().all(|now| {
            group.contains(&now.number)
                || before
                    .directory
                    .shelves()
                    .iter()
                    .any(|old| old.number == now.number && old.first == now.first)
        });
        if !refines {
            return false;
        }
        let stood: Vec<Inc> = group
            .iter()
            .copied()
            .filter(|number| {
                before
                    .directory
                    .shelves()
                    .iter()
                    .any(|old| old.number == *number)
                    && self
                        .view
                        .get(at)
                        .is_some_and(|docs| docs.slots.contains_key(number))
            })
            .collect();
        let Some(moves) = self.cut_moves(before, over, at, group, &stood) else {
            return false;
        };
        let Some(reads) = self.cut_reads(before, at, group) else {
            return false;
        };
        if !self.cut_view(at, &stood, moves) {
            return false;
        }
        for (dot, number, stands) in reads {
            let rank = self.rank_of(dot);
            let placed = self.placed_at(dot);
            self.readers.replace(
                rank,
                dot,
                placed,
                (at, Read::Slots(number)),
                stands.into_iter().map(|each| (at, Read::Slots(each))),
            );
        }
        true
    }

    /// What the jump changed in the names of `group`'s documents, as [`Containers::jumped`]
    /// moves each one, for the old documents the view holds (`stood`); none when a name must fold
    /// its readers again.
    fn cut_moves(
        &self,
        before: &Docs,
        over: &[Docs],
        at: usize,
        group: &BTreeSet<Inc>,
        stood: &[Inc],
    ) -> Option<Vec<Move>> {
        let (now_docs, folded) = (self.head.get(at)?, over.get(at)?);
        let mut then: Vec<(&[u8], &Value)> = Vec::new();
        let mut now: Vec<(&[u8], &Value)> = Vec::new();
        for number in group {
            for slot in now_docs.slots.get(number).into_iter().flat_map(Slots::live) {
                if let Some(value) = &slot.value {
                    then.push((&*slot.name, value));
                }
            }
            for slot in folded.slots.get(number).into_iter().flat_map(Slots::live) {
                if let Some(value) = &slot.value {
                    now.push((&*slot.name, value));
                }
            }
        }
        then.sort_by(|a, b| a.0.cmp(b.0));
        now.sort_by(|a, b| a.0.cmp(b.0));
        let mut moves = Vec::new();
        let (mut left, mut right) = (now.iter().peekable(), then.iter().peekable());
        loop {
            let order = match (left.peek(), right.peek()) {
                (None, None) => break,
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (Some(a), Some(b)) => a.0.cmp(b.0),
            };
            let (a, b) = match order {
                Ordering::Less => (left.next(), None),
                Ordering::Greater => (None, right.next()),
                Ordering::Equal => (left.next(), right.next()),
            };
            let Some(name) = a.or(b).map(|entry| entry.0) else {
                break;
            };
            let (a, b) = (a.map(|entry| entry.1), b.map(|entry| entry.1));
            if a == b || !stood.contains(&before.directory.find(name).ok()?) {
                continue;
            }
            match self.jumped(at, name, a, b) {
                Moved::Fold => return None,
                Moved::Keep => {}
                Moved::Put(value, difference) => moves.push((Arc::from(name), value, difference)),
            }
        }
        Some(moves)
    }

    /// Each record that read an old document of `group`, with that document and the documents
    /// the names of its ops stand in now; none when an op names a range.
    fn cut_reads(
        &self,
        before: &Docs,
        at: usize,
        group: &BTreeSet<Inc>,
    ) -> Option<Vec<(Dot, Inc, Vec<Inc>)>> {
        let head = self.head.get(at)?;
        let address = self.addresses.get(at)?;
        let kind = self.kinds.get(at)?;
        let mut reads = Vec::new();
        for number in group {
            if !before
                .directory
                .shelves()
                .iter()
                .any(|old| old.number == *number)
            {
                continue;
            }
            for dot in self.readers.of(&(at, Read::Slots(*number))) {
                let mut stands: Vec<Inc> = Vec::new();
                for op in self
                    .pending(dot)?
                    .edits
                    .iter()
                    .filter(|edited| edited.address == *address)
                    .flat_map(|edited| edited.ops.iter())
                {
                    let sequence::chunk::op::Op::Keyed { path, edit } = op else {
                        return None;
                    };
                    for name in sequence::chunk::keyed::names(kind, path, edit).ok()?? {
                        let found = head.directory.find(&name).ok()?;
                        if !stands.contains(&found) {
                            stands.push(found);
                        }
                    }
                }
                reads.push((dot, *number, stands));
            }
        }
        Some(reads)
    }

    /// The view's copies of the old documents `stood` with `moves` applied, cut at the head's
    /// directory; they are left as they were when a sum cannot move.
    fn cut_view(&mut self, at: usize, stood: &[Inc], moves: Vec<Move>) -> bool {
        let (Some(view), Some(heads)) = (self.view.get_mut(at), self.head.get(at)) else {
            return false;
        };
        let taken: Vec<Slots> = stood
            .iter()
            .filter_map(|number| view.slots.remove(number))
            .collect();
        let mut entries: Vec<Slot> = taken
            .iter()
            .flat_map(|slots| slots.entries.iter().cloned())
            .collect();
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        let mut cutting = Slots::new(0, entries);
        let mut cut: FxHashMap<Inc, Vec<Slot>> = FxHashMap::default();
        let applied = moves.into_iter().all(|(name, value, difference)| {
            let value = match (value, cutting.get(&name)) {
                (None, Some(Value::Int64(standing))) if difference != 0 => {
                    standing.checked_sub(difference).map(Value::Int64)
                }
                (None, _) if difference != 0 => return false,
                (value, _) => value,
            };
            if value.is_none() && difference != 0 {
                return false;
            }
            let held = heads
                .directory
                .find(&name)
                .ok()
                .and_then(|number| heads.slots.get(&number))
                .and_then(|slots| slots.slot(&name));
            rejoin(&mut cutting, held, name, value);
            true
        }) && cutting.entries.drain(..).all(|slot| {
            match heads.directory.find(&slot.name) {
                Ok(number) => {
                    cut.entry(number).or_default().push(slot);
                    true
                }
                Err(_) => false,
            }
        });
        if !applied {
            for slots in taken {
                view.slots.insert(slots.number, slots);
            }
            return false;
        }
        for (number, entries) in cut {
            view.slots.insert(number, Slots::new(number, entries));
        }
        true
    }

    /// Whether keyed document `number` of container `at` stands as the view holds it, each name
    /// the landed records' fold over it (`over`) leaves apart from the head's one of three ways:
    /// landed records only added to it and no pending record overwrote or read it, the view
    /// holding the sum with the landed adds counted again over the head, which the head's sum
    /// already holds, so it is put back by the difference; a pending record above every landed
    /// one overwrites it in the document the head holds it in, so the view shows what that one
    /// leaves; or no pending record read it, so the view holds the head's. Any other name folds
    /// its readers again.
    fn settled(
        &mut self,
        was: &[Option<Docs>],
        over: &[Docs],
        at: usize,
        number: Inc,
        landed: &Adds<'_>,
        leaving: bool,
    ) -> bool {
        let (Some(head), Some(folded)) = (
            self.head.get(at).and_then(|docs| docs.slots.get(&number)),
            over.get(at).and_then(|docs| docs.slots.get(&number)),
        ) else {
            return false;
        };
        let cut = was
            .get(at)
            .and_then(Option::as_ref)
            .zip(self.head.get(at))
            .is_some_and(|(before, now)| layout(&before.directory) != layout(&now.directory));
        if cut {
            return false;
        }
        let mut apart: Vec<(&[u8], Option<&Value>, Option<&Value>)> = Vec::new();
        let (mut now, mut then) = (
            folded.entries.iter().peekable(),
            head.entries.iter().peekable(),
        );
        loop {
            let order = match (now.peek(), then.peek()) {
                (None, None) => break,
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (Some(left), Some(right)) => left.name.cmp(&right.name),
            };
            let (left, right) = match order {
                Ordering::Less => (now.next(), None),
                Ordering::Greater => (None, then.next()),
                Ordering::Equal => (now.next(), then.next()),
            };
            let name = left.or(right).map(|slot| &*slot.name);
            let (left, right) = (
                left.and_then(|slot| slot.value.as_ref()),
                right.and_then(|slot| slot.value.as_ref()),
            );
            if let (Some(name), true) = (name, left != right) {
                apart.push((name, left, right));
            }
        }
        let mut moves: Vec<Move> = Vec::with_capacity(apart.len());
        for (name, now, then) in apart {
            if leaving {
                let top = landed.get(&at).and_then(|names| names.get(name));
                if let (Some((true, _)), Some(Value::Int64(now)), Some(Value::Int64(then))) =
                    (top, now, then)
                    && self.fine.sums(at, name)
                {
                    let Some(difference) = now.checked_sub(*then) else {
                        return false;
                    };
                    moves.push((Arc::from(name), None, difference));
                } else if !self.fine.whole(at) {
                    return false;
                } else if then.is_none()
                    || !self.fine.shadowed(
                        at,
                        name,
                        top.map_or_else(Rank::default, |(_, rank)| *rank),
                    )
                {
                    if self.fine.read(at, name) {
                        return false;
                    }
                    moves.push((Arc::from(name), then.cloned(), 0));
                }
                continue;
            }
            match self.jumped(at, name, now, then) {
                Moved::Fold => return false,
                Moved::Keep => {}
                Moved::Put(value, difference) => moves.push((Arc::from(name), value, difference)),
            }
        }
        let Some(view) = self
            .view
            .get_mut(at)
            .and_then(|docs| docs.slots.get_mut(&number))
        else {
            return false;
        };
        let mut puts = Vec::with_capacity(moves.len());
        for (name, value, difference) in moves {
            let value = match (value, view.get(&name)) {
                (None, Some(Value::Int64(standing))) if difference != 0 => {
                    let Some(sum) = standing.checked_sub(difference) else {
                        return false;
                    };
                    Some(Value::Int64(sum))
                }
                (None, _) if difference != 0 => return false,
                (value, _) => value,
            };
            puts.push((name, value));
        }
        for (name, value) in puts {
            let landed = head.slot(&name);
            rejoin(view, landed, name, value);
        }
        true
    }

    /// docs/spec/fields/log.yaml, Paged: each chunk a jump retired since the view's last fold,
    /// which a re-key of the deployment's fold wrote again as new incarnations. When the landed
    /// records' fold of it as it stood (`over`), cut by the head's maps, is the head's new
    /// incarnations, and no pending record before one of them read it, the view's copy is cut the
    /// same way ([`fold::cut`]) and each record that read it reads the parts its keys translate
    /// into; else its readers fold again, unless the chunk is a list's or a tree's, whose view
    /// is cut whatever the head's parts hold (docs/spec/fields/log.yaml, Itemized). A chunk made
    /// and retired since that fold is cut through with the one it was made from.
    fn retire(
        &mut self,
        was: &[Option<Docs>],
        over: &mut [Docs],
        last: &mut FxHashMap<(usize, Read), Rank>,
        retired: BTreeSet<(usize, Inc)>,
    ) -> Result<(), StorageError> {
        for (at, inc) in retired {
            let doc = (at, Read::Chunk(inc));
            let landed = last.remove(&doc);
            let stood = was
                .get(at)
                .and_then(Option::as_ref)
                .is_some_and(|before| before.router.entries().iter().any(|entry| entry.inc == inc));
            if !stood {
                continue;
            }
            let after = landed.is_none_or(|landed| {
                self.readers
                    .first(&doc)
                    .is_none_or(|reader| reader > landed)
            });
            let (Some(head), Some(folded)) = (self.head.get(at), over.get(at)) else {
                return Err(lost("container"));
            };
            let empty = Chunk::new(inc, Text::default());
            let parts = fold::cut(
                folded.chunks.get(&inc).unwrap_or(&empty),
                &head.maps,
                &head.router,
            )
            .map_err(crate::fields::engine)?;
            let mut alike = after;
            for part in &parts {
                if !alike {
                    break;
                }
                alike = match head.chunks.get(&part.inc) {
                    Some(now) => {
                        part.encode().map_err(crate::fields::engine)?
                            == now.encode().map_err(crate::fields::engine)?
                    }
                    None => false,
                };
            }
            if !alike && !self.itemwise(at, &doc.1) {
                self.dirty.insert(doc);
                continue;
            }
            let incs: Vec<Inc> = parts.iter().map(|part| part.inc).collect();
            // Parts equal to the head's are what the landed records' fold left, so the candidates
            // loop finds them alike and leaves their readers unfolded.
            if alike
                && !self.itemwise(at, &doc.1)
                && let Some(folded) = over.get_mut(at)
            {
                for part in &parts {
                    folded.chunks.insert(part.inc, part.clone());
                }
            }
            let view = self.view.get_mut(at).ok_or_else(|| lost("container"))?;
            self.folds.recut += u64::from(
                self.contents
                    .get(at)
                    .is_some_and(|content| matches!(content, Content::List | Content::Tree)),
            );
            if let Some(held) = view.chunks.remove(&inc) {
                for part in
                    fold::cut(&held, &head.maps, &head.router).map_err(crate::fields::engine)?
                {
                    view.chunks.insert(part.inc, part);
                }
            }
            self.reread(at, inc, &incs)?;
        }
        Ok(())
    }

    /// docs/spec/fields/log.yaml, Repointed: each record that read retired chunk `inc` of
    /// container `at`, cut into `incs`, reads the one part of a chunk cut whole, in place of the
    /// chunk it read; else those its ops' spans translate into, and every part for a record that
    /// names an item by id ([`names`]).
    fn reread(&mut self, at: usize, inc: Inc, incs: &[Inc]) -> Result<(), StorageError> {
        let doc = (at, Read::Chunk(inc));
        if !self.readers.read(&doc) {
            return Ok(());
        }
        if let [part] = incs {
            self.readers.rename(&doc, (at, Read::Chunk(*part)));
            return Ok(());
        }
        let readers = self.readers.take(&doc);
        let own = self.own_index();
        let (Some(address), Some(head)) = (self.addresses.get(at), self.head.get(at)) else {
            return Err(lost("container"));
        };
        for dot in readers {
            let mut spans: Vec<Span> = Vec::new();
            let mut whole = false;
            let ops = self
                .pending(dot)
                .into_iter()
                .flat_map(|record| record.edits.iter())
                .filter(|edited| edited.address == *address)
                .flat_map(|edited| edited.ops.iter());
            for op in ops {
                spans.extend(op.spans().iter().cloned());
                whole |= names(op);
            }
            let reached = if whole {
                incs.to_vec()
            } else {
                reached(&head.maps, inc, incs, spans, own)?
            };
            let rank = self.rank_of(dot);
            let placed = self.placed_at(dot);
            self.readers.replace(
                rank,
                dot,
                placed,
                doc,
                reached.into_iter().map(|part| (at, Read::Chunk(part))),
            );
            if self.itemwise(at, &doc.1) {
                self.folds.items.loose.insert(dot);
            }
        }
        Ok(())
    }

    /// The view's index chunks of container `at` that a jump replaced (`numbers`, as the head now
    /// holds them), cut again at the head's: each holding the head's entries, and the view's own
    /// where the view's index chunk that held the item before held it. `before` is the container
    /// as it stood at the view's last fold, `folded` its index chunks the landed records changed
    /// or a jump replaced as they left them; an item whose entry they leave apart from the head's
    /// is `changed`, and holds the head's.
    fn recut(
        &mut self,
        at: usize,
        before: &Docs,
        folded: &Docs,
        numbers: &[Inc],
        changed: &mut FxHashSet<(usize, ItemId)>,
    ) -> Result<(), StorageError> {
        let (Some(view), Some(head)) = (self.view.get_mut(at), self.head.get(at)) else {
            return Err(lost("container"));
        };
        let mut was: FxHashMap<ItemId, &Placed> = FxHashMap::default();
        for ids in folded.ids.values() {
            for placed in &ids.entries {
                was.insert(placed.id, placed);
            }
        }
        let mut now: FxHashMap<ItemId, &Placed> = FxHashMap::default();
        for number in numbers {
            for placed in head
                .ids
                .get(number)
                .into_iter()
                .flat_map(|ids| ids.entries.iter())
            {
                now.insert(placed.id, placed);
            }
        }
        let mut kept: Vec<(ItemId, Option<Placed>)> = Vec::new();
        for (id, placed) in &was {
            let standing = now.get(id).copied();
            if standing != Some(*placed) && !rekeyed(&head.maps, placed, standing)? {
                changed.insert((at, *id));
                kept.push((*id, Some((*placed).clone())));
            }
        }
        for id in now.keys() {
            if !was.contains_key(id) {
                changed.insert((at, *id));
                kept.push((*id, None));
            }
        }
        if matches!(self.contents.get(at), Some(Content::List | Content::Tree)) {
            for (id, stood) in kept {
                let number = before.index.find(&id).map_err(crate::fields::engine)?;
                let shown = match view.ids.get(&number) {
                    Some(ids) => ids.get(&id).cloned(),
                    None => stood,
                };
                self.folds.items.resets.insert((at, id), shown);
            }
        }
        let covered: FxHashSet<Inc> = before
            .ids
            .keys()
            .copied()
            .filter(|number| view.ids.contains_key(number))
            .collect();
        if covered.is_empty() {
            return Ok(());
        }
        let taken: Vec<Ids> = covered
            .iter()
            .filter_map(|number| view.ids.remove(number))
            .collect();
        let (mut cut, mut grafts) = routed(at, &taken, &head.index, changed)?;
        for number in numbers {
            let Some(standing) = head.ids.get(number) else {
                continue;
            };
            let mut ids = standing.clone();
            for placed in &standing.entries {
                let held_before = before
                    .index
                    .find(&placed.id)
                    .map_err(crate::fields::engine)?;
                if covered.contains(&held_before) && !changed.contains(&(at, placed.id)) {
                    ids.remove(&placed.id);
                }
            }
            for placed in cut.remove(number).unwrap_or_default() {
                ids.set(placed);
            }
            for page in grafts.remove(number).unwrap_or_default() {
                if let Some(first) = page.items().first() {
                    let at = ids
                        .entries
                        .partition_point(|placed| placed.id.order(&first.id) == Ordering::Less);
                    ids.entries.graft(at, &page);
                }
            }
            if ids != *standing {
                view.ids.insert(*number, ids);
            }
        }
        Ok(())
    }

    /// Whether document `doc` stands in `over`, or where `over` does not hold it the head, as the
    /// head holds it now.
    fn alike(&self, over: &[Docs], (at, doc): (usize, Read)) -> Result<bool, StorageError> {
        let (Some(head), Some(over)) = (self.head.get(at), over.get(at)) else {
            return Err(lost("container"));
        };
        Ok(match doc {
            Read::Chunk(inc) => match (over.chunks.get(&inc), head.chunks.get(&inc)) {
                (Some(was), Some(now)) => {
                    was.encode().map_err(crate::fields::engine)?
                        == now.encode().map_err(crate::fields::engine)?
                }
                (None, Some(_)) => true,
                _ => false,
            },
            Read::Ids(number) => match (over.ids.get(&number), head.ids.get(&number)) {
                (Some(was), Some(now)) => was == now,
                (None, Some(_)) => true,
                _ => false,
            },
            Read::Slots(number) => match (over.slots.get(&number), head.slots.get(&number)) {
                (Some(was), Some(now)) => was == now,
                (None, Some(_)) => true,
                _ => false,
            },
            Read::Map(_) | Read::Entry(_) | Read::Scan | Read::Item(_) => true,
        })
    }

    /// The documents each record's fold read, kept beside it.
    fn note(&mut self, traced: &Traces) {
        for &(dot, at, doc) in &traced.docs {
            if let Some(reading) = Reading::decode(&doc) {
                self.note_reading(dot, at, reading);
                continue;
            }
            let rank = self.rank_of(dot);
            let placed = self.placed_at(dot);
            self.readers.note(rank, dot, (at, doc), placed);
        }
        for (dot, at, name, touch) in traced.each() {
            if let Some(rank) = self.pending(dot).map(|record| self.rank(record)) {
                self.fine.note_name(rank, dot, at, name, touch);
            }
        }
    }

    /// `traced`, noted, emptied and kept for the next fold: its buffers keep their capacity, so a
    /// placement allocates none for what its fold read.
    fn recycle(&mut self, mut traced: Box<Traces>) {
        traced.docs.clear();
        traced.spans.clear();
        traced.names.clear();
        self.traces = Some(traced);
    }

    fn note_reading(&mut self, dot: Dot, at: usize, reading: Reading) {
        if let Some(rank) = self.pending(dot).map(|record| self.rank(record)) {
            self.fine.note(rank, dot, at, reading);
        }
    }

    /// The documents a record's fold read, no longer kept beside it.
    fn unnote(&mut self, dot: Dot) -> Vec<(usize, Read)> {
        self.folds.items.loose.remove(&dot);
        self.fine.unnote(dot);
        self.readers.unnote(dot)
    }

    /// Container `at`'s router, index and directory in the view: the head's, each entry of a
    /// document the view holds as the view's fold writes it (docs/spec/fields/log.yaml, Paged:
    /// a device's fold writes no new incarnation, so the head names every document it holds);
    /// none when it holds no document of the container.
    fn reshape(&mut self, at: usize) -> Result<(), StorageError> {
        let head = self.head.get(at).ok_or_else(|| lost("container"))?;
        let view = self.view.get_mut(at).ok_or_else(|| lost("container"))?;
        if view.chunks.is_empty() && view.ids.is_empty() && view.slots.is_empty() {
            view.router = Router::default();
            view.index = Index::default();
            view.directory = Directory::default();
            return Ok(());
        }
        let mut router = head.router.clone();
        for (inc, chunk) in &view.chunks {
            let entry = router.entry(*inc).map_err(crate::fields::engine)?;
            entry.version = 0;
            entry.chars = u32::try_from(chunk.text.chars()).unwrap_or(u32::MAX);
        }
        let mut index = head.index.clone();
        for (number, ids) in &view.ids {
            let counted = index.shelf(*number).map_err(crate::fields::engine)?;
            counted.version = 0;
            counted.entries = u32::try_from(ids.entries.len()).unwrap_or(u32::MAX);
        }
        let mut directory = head.directory.clone();
        for (number, slots) in &view.slots {
            let filed = directory.shelf(*number).map_err(crate::fields::engine)?;
            filed.version = 0;
            filed.entries = u32::try_from(slots.entries.len()).unwrap_or(u32::MAX);
        }
        view.router = router;
        view.index = index;
        view.directory = directory;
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

    /// B(`version`, `client`) (build5.md §9.1) in the head's own incarnations: each later
    /// landing taken back, newest first, a sequence container's by the ops that undo it and a
    /// keyed one's by the docs it replaced, and over that every pending record, and every record
    /// of this device a later landing folded, that the client saw (docs/spec/fields/base.yaml,
    /// Device).
    fn base(&self, version: u64, client: u32) -> Result<Vec<Docs>, StorageError> {
        let mut over = vec![Docs::default(); self.head.len()];
        let mut undo: Vec<Vec<Op>> = vec![Vec::new(); self.head.len()];
        for (_, landing) in self.retained.range(version + 1..).rev() {
            for (at, docs) in &landing.replaced {
                if let Some(slot) = over.get_mut(*at) {
                    merge(slot, docs);
                }
            }
            for (at, ops) in &landing.undo {
                if let Some(slot) = undo.get_mut(*at) {
                    slot.extend(ops.iter().cloned());
                }
            }
        }
        let edits: Vec<Edited> = self
            .addresses
            .iter()
            .zip(undo)
            .filter(|(_, ops)| !ops.is_empty())
            .map(|(address, ops)| Edited {
                address: address.clone(),
                ops,
            })
            .collect();
        let undone = Pending::new(0, Mutation::default(), client, 0, edits);
        let mut seen: Vec<&Pending> = self
            .retained
            .range(version + 1..)
            .flat_map(|(_, landing)| landing.folded.iter())
            .chain(self.records.values())
            .chain(self.foreign.values().filter(|record| !record.hidden))
            .filter(|record| Self::sees(version, client, record.client, record.sequence))
            .collect();
        seen.sort_by_key(|record| self.rank(record));
        seen.insert(0, &undone);
        self.fold_into(&[], &[], &mut over, &seen, &mut Traces::default(), None)?;
        Ok(over)
    }

    /// The landings past `version` and the other clients' calls committed past it: when there are
    /// any, the kernel runs the handler again on [`Containers::rebase`] (build5.md §9.3).
    /// Records commit in counter order at rising sequences, so those past `version` are a
    /// suffix of them, the only ones it steps over.
    #[must_use]
    pub fn window(&self, version: u64, client: u32) -> usize {
        let mut stepped = 0;
        let committed = self
            .records
            .values()
            .rev()
            .take_while(|record| record.sequence > version)
            .inspect(|_| stepped += 1)
            .filter(|record| !Self::sees(version, client, record.client, record.sequence))
            .count();
        self.windowed.set(self.windowed.get() + stepped);
        let placed = self
            .foreign
            .values()
            .filter(|record| !record.hidden && record.sequence > version)
            .count();
        self.retained.range(version + 1..).count() + committed + placed
    }

    fn edits(
        &mut self,
        written: &Value,
        version: u64,
        client: u32,
    ) -> Result<Vec<Edited>, StorageError> {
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
            )
        } else {
            let base = self.base(version, client)?;
            fold::diff(&self.kind, &self.shown(&base), written, author, &mut offs)
        }
        .map_err(crate::fields::engine)?;
        self.offs = offs;
        if self.own.is_none() {
            let own = Who::Index(self.own_index());
            for edited in &mut edits {
                for op in &mut edited.ops {
                    session::rename(op, &mut |who| if who == own { Who::OWN } else { who });
                }
            }
        }
        Ok(edits)
    }

    /// The field's value as one fold of every pending record again over the head shows it, and how
    /// many index entries of the field's trees the view holds apart from that fold (a node's
    /// parent or its heights): what a gate holds the view to.
    #[cfg(feature = "bench")]
    pub fn refolded(&self) -> Result<(Value, usize), StorageError> {
        let mut over = vec![Docs::default(); self.head.len()];
        self.fold_into(
            &[],
            &[],
            &mut over,
            &self.ranked(),
            &mut Traces::default(),
            None,
        )?;
        let (shown, again) = (self.shown(&self.view), self.shown(&over));
        let mut apart = 0;
        for (at, content) in self.contents.iter().enumerate() {
            if *content != Content::Tree {
                continue;
            }
            let nodes = |ids: Option<&Vec<&Ids>>| -> FxHashMap<ItemId, Option<sequence::chunk::items::Node>> {
                ids.into_iter()
                    .flatten()
                    .flat_map(|ids| ids.entries.iter())
                    .map(|placed| (placed.id, placed.node.clone()))
                    .collect()
            };
            let (held, folded) = (nodes(shown.ids.get(at)), nodes(again.ids.get(at)));
            apart += held
                .iter()
                .filter(|(id, node)| folded.get(*id) != Some(*node))
                .count();
            apart += folded.keys().filter(|id| !held.contains_key(*id)).count();
        }
        let value = fold::render(&self.kind, &again).map_err(crate::fields::engine)?;
        Ok((value, apart))
    }

    /// What [`Containers::write`] folds again before its diff, alone: what a gate counts apart.
    #[cfg(feature = "bench")]
    pub fn freshen(&mut self) -> Result<(), StorageError> {
        self.fresh()
    }

    /// The base [`Containers::rebase`] folds, alone: what a gate counts apart from its fold.
    #[cfg(feature = "bench")]
    pub fn based(&self, version: u64, client: u32) -> Result<(), StorageError> {
        self.base(version, client).map(drop)
    }

    /// The diff [`Containers::write`] folds, alone and minting nothing: what a gate counts apart
    /// from its fold.
    #[cfg(feature = "bench")]
    pub fn diffed(
        &mut self,
        written: &Value,
        version: u64,
        client: u32,
    ) -> Result<Vec<Edited>, StorageError> {
        let offs = self.offs;
        let edits = self.edits(written, version, client);
        self.offs = offs;
        edits
    }

    /// Writes the whole value `written` as `client`'s call in `mutation`, against its base at
    /// `version`: a record of the diff, or none when it changes nothing. Its keys and ids are
    /// minted now.
    pub fn write(
        &mut self,
        written: &Value,
        version: u64,
        client: u32,
        mutation: Mutation,
    ) -> Result<Option<i64>, StorageError> {
        let edits = self.edits(written, version, client)?;
        if edits.is_empty() {
            return Ok(None);
        }
        self.counter += 1;
        self.sequence += 1;
        let record = Pending::new(self.counter, mutation, client, self.sequence, edits);
        self.fresh()?;
        let mut view = std::mem::take(&mut self.view);
        let mut undos = std::mem::take(&mut self.undos);
        let mut traced = self.traces.take().unwrap_or_default();
        let folded = self.fold_into(
            &[],
            &[],
            &mut view,
            &[&record],
            &mut traced,
            Some(&mut undos),
        );
        self.view = view;
        self.undos = undos;
        self.stale |= folded.is_err();
        if let Some(refused) = folded? {
            self.undos.remove(&record.dot());
            self.counter -= 1;
            self.sequence -= 1;
            self.dirty.extend(
                traced
                    .docs
                    .into_iter()
                    .filter(|(_, _, doc)| Reading::decode(doc).is_none())
                    .map(|(_, at, doc)| (at, doc)),
            );
            return Err(refused);
        }
        self.ranks.insert(self.rank(&record), record.dot());
        self.folds.records += 1;
        self.unsaved_records.insert(record.dot());
        self.records.insert(record.counter, record);
        self.note(&traced);
        self.recycle(traced);
        Ok(Some(self.counter))
    }

    /// render(head ⊕ diff(B, `argument`)): the argument the handler runs on again when the
    /// window is not empty (build5.md §9.3). The diff folds over the view as a layer of its own,
    /// holding only what it reads, so the view stays as it is.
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
        )
        .map_err(crate::fields::engine)?;
        self.fresh()?;
        let mut over = vec![Docs::default(); self.head.len()];
        let record = Pending::new(
            self.counter + 1,
            Mutation::default(),
            client,
            self.sequence + 1,
            edits,
        );
        self.fold_into(
            &[],
            &self.view,
            &mut over,
            &[&record],
            &mut Traces::default(),
            None,
        )?;
        fold::render(&self.kind, &self.layered(&self.view, &over)).map_err(crate::fields::engine)
    }

    /// A head lands as a clean jump: each container's docs the answer carries, by its address,
    /// replace the head's,
    /// its maps join the head's, the records stay pending. `own` is this writer's index once
    /// the field's dictionary gave it one; a key or id the pending records minted under `Who::OWN`
    /// names it from then on.
    pub fn jump(
        &mut self,
        heads: Vec<(Vec<String>, Head)>,
        own: Option<u32>,
    ) -> Result<(), StorageError> {
        if self.own.is_none()
            && let Some(own) = own
        {
            self.own = Some(own);
            self.stale = true;
            self.naming = true;
            if let Some(me) = self.session {
                self.index(me, own);
            }
        }
        self.sequence += 1;
        self.framing.absorb(&heads);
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
            let before = self
                .was
                .get_mut(at)
                .ok_or_else(|| lost("container"))?
                .get_or_insert_with(|| Docs {
                    router: docs.router.clone(),
                    index: docs.index.clone(),
                    directory: docs.directory.clone(),
                    maps: docs.maps.clone(),
                    ..Docs::default()
                });
            self.unsaved_shapes.insert(at);
            self.reshaped.insert(at);
            let touched: Vec<Inc> = head.chunks.iter().map(|chunk| chunk.inc).collect();
            for chunk in head.chunks {
                self.replaced.insert((at, Read::Chunk(chunk.inc)));
                self.unsaved_docs.insert((at, Doc::Chunk, chunk.inc));
                let inc = chunk.inc;
                if let Some(old) = docs.chunks.insert(inc, chunk) {
                    before.chunks.entry(old.inc).or_insert_with(|| old.clone());
                    was.chunks.insert(old.inc, old);
                } else if !before.chunks.contains_key(&inc) {
                    self.added.insert((at, Read::Chunk(inc)));
                }
            }
            for ids in head.ids {
                self.replaced.insert((at, Read::Ids(ids.number)));
                self.unsaved_docs.insert((at, Doc::Ids, ids.number));
                let number = ids.number;
                if let Some(old) = docs.ids.insert(number, ids) {
                    before.ids.entry(old.number).or_insert_with(|| old.clone());
                    was.ids.insert(old.number, old);
                } else if !before.ids.contains_key(&number) {
                    self.added.insert((at, Read::Ids(number)));
                }
            }
            for slots in head.slots {
                self.replaced.insert((at, Read::Slots(slots.number)));
                self.unsaved_docs.insert((at, Doc::Slots, slots.number));
                let number = slots.number;
                if let Some(old) = docs.slots.insert(number, slots) {
                    before
                        .slots
                        .entry(old.number)
                        .or_insert_with(|| old.clone());
                    was.slots.insert(old.number, old);
                } else if !before.slots.contains_key(&number) {
                    self.added.insert((at, Read::Slots(number)));
                }
            }
            for map in head.maps {
                self.retired.insert((at, map.inc));
                self.unsaved_docs.insert((at, Doc::Chunk, map.inc));
                self.unsaved_maps.push((at, map.clone()));
                if let Some(old) = docs.chunks.remove(&map.inc) {
                    before.chunks.entry(old.inc).or_insert_with(|| old.clone());
                    was.chunks.entry(old.inc).or_insert(old);
                }
                docs.maps.insert(map);
            }
            docs.router = head.router;
            docs.index = head.index;
            docs.directory = head.directory;
            let content = *self.contents.get(at).ok_or_else(|| lost("container"))?;
            landing.keep(at, content, was, docs, &touched);
        }
        self.retained.insert(self.sequence, landing);
        self.collect();
        Ok(())
    }

    /// docs/spec/sync/peers.yaml, Released: a record leaves pending, this device's own or another
    /// member's, folded by the deployment or refused there. The view folds again only what the
    /// head left unlike the record's fold over it, and the record joins the landing at the
    /// current sequence, so every live client that saw it still bases on it, and its window
    /// names the leave (docs/spec/fields/base.yaml, Device). A placed record held out of the view
    /// leaves nothing behind. Answers the record, whose revision is the caller's to keep on a
    /// refusal (docs/spec/mutations/revisions.yaml).
    pub fn forget(&mut self, dot: Dot) -> Option<Pending> {
        let record = match dot.place {
            Place::Own => self.records.remove(&dot.counter),
            Place::Member(_) => self.foreign.remove(&dot),
        }?;
        self.unsaved_records.insert(dot);
        if record.hidden {
            return Some(record);
        }
        self.unnote(dot);
        self.unrank(&record);
        self.landed.push(record.clone());
        if self
            .retained
            .last_key_value()
            .is_none_or(|(sequence, _)| *sequence != self.sequence)
        {
            self.sequence += 1;
            self.retained.insert(self.sequence, Landing::default());
        }
        if let Some((_, landing)) = self.retained.iter_mut().next_back() {
            landing.folded.push(record.clone());
        }
        self.collect();
        Some(record)
    }

    /// This member's place while a session is open: its unindexed writer folds under the
    /// place's index, which a fold of every record again takes up.
    pub fn name(&mut self, session: Option<u32>) {
        if self.session == session {
            return;
        }
        self.session = session;
        self.stale |= self.own.is_none();
        if let (Some(me), Some(own)) = (session, self.own) {
            self.index(me, own);
        }
        let ranks: BTreeMap<Rank, Dot> = self
            .records
            .values()
            .chain(self.foreign.values().filter(|record| !record.hidden))
            .map(|record| (self.rank(record), record.dot()))
            .collect();
        self.ranks = ranks;
        for dot in self.fine.dots().into_iter().chain(self.readers.dots()) {
            if let Some(rank) = self.pending(dot).map(|record| self.rank(record)) {
                self.fine.refile(dot, rank);
                self.readers.refile(dot, rank);
            }
        }
    }

    /// The own record `counter` went out on a session's link with `stamp`, which ranks it. Records
    /// go out in counter order, each stamp past every stamp placed (docs/spec/sync/peers.yaml,
    /// Stamp), so it stands where it folded: above every record placed, below every unsent one.
    pub fn stamped(&mut self, counter: i64, stamp: u64) {
        let Some(record) = self.records.get(&counter) else {
            return;
        };
        let was = self.rank(record);
        if let Some(record) = self.records.get_mut(&counter) {
            record.stamp = stamp;
        }
        self.unsaved_records.insert(Dot::own(counter));
        let rank = (stamp, self.session.unwrap_or(ALONE), counter);
        if let Some(dot) = self.ranks.remove(&was) {
            self.ranks.insert(rank, dot);
        }
        self.fine.refile(Dot::own(counter), rank);
        self.readers.refile(Dot::own(counter), rank);
    }

    /// The own record `counter`'s rows as a frame of member `me` carries them.
    pub fn framed(&self, counter: i64, me: u32) -> Result<Option<Vec<u8>>, StorageError> {
        self.records
            .get(&counter)
            .map(|record| session::written(&record.edits, me))
            .transpose()
    }

    /// docs/spec/sync/peers.yaml, Placed: member `author`'s record `counter`, pushed under
    /// `writer`, sent with `stamp` in its frame `frame`, its `edits` as that frame spells them,
    /// folded over the view at its rank: each record ranked above it taken back over, newest
    /// first, by what takes the view back over its fold, then it and they folded again in rank
    /// order. A record placed already, or one its author's pushes are decided through, places
    /// nothing, and answers false; one whose author no status has answered here is held out of
    /// the view until one does (docs/spec/sync/peers.yaml, Released).
    pub fn place(
        &mut self,
        (author, writer): (u32, Writer),
        counter: i64,
        (stamp, frame): (u64, u64),
        edits: Vec<Edited>,
        principal: [u8; PRINCIPAL],
    ) -> Result<bool, StorageError> {
        self.framing.principal = Some(principal);
        let dot = Dot {
            place: Place::Member(author),
            counter,
        };
        let decided = self
            .decided
            .get(&author)
            .copied()
            .flatten()
            .is_some_and(|through| frame <= through.saturating_add(1));
        if self.foreign.contains_key(&dot) || decided {
            return Ok(false);
        }
        let mut read = edits;
        for edited in &mut read {
            edited.ops = session::unspelled(&edited.ops, Some(author))?;
            for (place, index) in &self.indexes {
                session::indexed(&mut edited.ops, *place, *index);
            }
        }
        self.fresh()?;
        self.sequence += 1;
        let mut record = Pending::new(counter, Mutation::default(), u32::MAX, self.sequence, read);
        record.author = Some(author);
        record.stamp = stamp;
        record.frame = frame;
        record.writer = Some(writer);
        if !self.decided.contains_key(&author) {
            record.hidden = true;
            self.foreign.insert(dot, record);
            self.unsaved_records.insert(dot);
            return Ok(true);
        }
        self.enter(dot, record)
    }

    /// docs/spec/sync/peers.yaml, Waited: whether own record `counter` sums a count that a placed
    /// record it saw resets, one the deployment has not admitted, so that it goes after it.
    pub fn rests(&mut self, counter: i64) -> Result<bool, StorageError> {
        self.fresh()?;
        let Some(record) = self.records.get(&counter) else {
            return Ok(false);
        };
        let mut sums = BTreeSet::new();
        for edited in &record.edits {
            let Some(at) = self
                .addresses
                .iter()
                .position(|held| *held == edited.address)
            else {
                continue;
            };
            let kind = self.kinds.get(at).ok_or_else(|| lost("container"))?;
            for op in &edited.ops {
                if let sequence::chunk::op::Op::Keyed { path, edit } = op
                    && let Some((name, Some(_))) = sequence::chunk::keyed::reaches(kind, path, edit)
                        .map_err(crate::fields::engine)?
                {
                    sums.insert((at, name));
                }
            }
        }
        if sums.is_empty() {
            return Ok(false);
        }
        let seen = record.sequence;
        let mine = Dot::own(counter);
        self.folds.asked += 1;
        let mut placed = FxHashSet::default();
        for doc in self.readers.reads(mine).into_iter().flatten() {
            self.folds.reads += 1;
            placed.extend(self.readers.placed_below(doc, seen));
        }
        self.folds.sharing += placed.len() as u64;
        for dot in placed {
            let Some(record) = self.foreign.get(&dot) else {
                continue;
            };
            for edited in &record.edits {
                let Some(at) = self
                    .addresses
                    .iter()
                    .position(|held| *held == edited.address)
                else {
                    continue;
                };
                let kind = self.kinds.get(at).ok_or_else(|| lost("container"))?;
                for op in &edited.ops {
                    let sequence::chunk::op::Op::Keyed { path, edit } = op else {
                        continue;
                    };
                    let Some((name, under)) = sequence::chunk::keyed::resets(kind, path, edit)
                        .map_err(crate::fields::engine)?
                    else {
                        continue;
                    };
                    let rests = if under {
                        sums.range((at, Arc::clone(&name))..)
                            .next()
                            .is_some_and(|(held, sum)| *held == at && sum.starts_with(&name))
                    } else {
                        sums.contains(&(at, name))
                    };
                    if rests {
                        return Ok(true);
                    }
                }
            }
        }
        Ok(false)
    }

    /// docs/spec/sync/peers.yaml, Released: member `author`'s pushes are decided through record
    /// `through`, none where none is, so a frame of one at or below it places no more, and each
    /// record of it held out past it enters the view, for no chunks this device holds can carry
    /// it. One at or below it stays out until its status releases it.
    pub fn decide(&mut self, author: u32, through: Option<u64>) -> Result<(), StorageError> {
        let at = self.decided.entry(author).or_insert(through);
        *at = (*at).max(through);
        let through = *at;
        let shown: Vec<Dot> = self
            .foreign
            .iter()
            .filter(|(_, record)| {
                record.hidden
                    && record.author == Some(author)
                    && through.is_none_or(|through| record.frame > through.saturating_add(1))
            })
            .map(|(dot, _)| *dot)
            .collect();
        if shown.is_empty() {
            return Ok(());
        }
        self.fresh()?;
        for dot in shown {
            let Some(mut record) = self.foreign.remove(&dot) else {
                continue;
            };
            record.hidden = false;
            self.sequence += 1;
            record.sequence = self.sequence;
            self.enter(dot, record)?;
        }
        Ok(())
    }

    /// `record` folded into the view where it ranks: every record ranked above it taken back,
    /// newest first, and folded again over it.
    fn enter(&mut self, dot: Dot, record: Pending) -> Result<bool, StorageError> {
        let rank = self.rank(&record);
        let above: Vec<Dot> = self
            .ranks
            .range((std::ops::Bound::Excluded(rank), std::ops::Bound::Unbounded))
            .map(|(_, dot)| *dot)
            .collect();
        for dot in above.iter().rev() {
            self.revert(*dot)?;
        }
        self.ranks.insert(rank, dot);
        self.foreign.insert(dot, record);
        self.unsaved_records.insert(dot);
        let mut folded = Vec::with_capacity(above.len() + 1);
        folded.push(dot);
        folded.extend(above);
        let refolded = self.refold(&folded);
        self.stale |= refolded.is_err();
        refolded?;
        self.folds.records += folded.len() as u64;
        self.folds.late += u64::from(folded.len() > 1);
        self.folds.reverted += folded.len() as u64 - 1;
        Ok(true)
    }

    /// The pending record `dot` taken back over in the view, its reads no longer kept: its ops'
    /// undo folded over the view, then what it kept for an item's put, each keyed entry and each
    /// text chunk put back as it stood before it.
    fn revert(&mut self, dot: Dot) -> Result<(), StorageError> {
        let Some(undos) = self.undos.remove(&dot) else {
            return Ok(());
        };
        let mut edits = Vec::new();
        let mut rest = Vec::with_capacity(undos.len());
        for (at, mut undo) in undos {
            if !undo.ops.is_empty() {
                edits.push(Edited {
                    address: self
                        .addresses
                        .get(at)
                        .ok_or_else(|| lost("container"))?
                        .clone(),
                    ops: std::mem::take(&mut undo.ops),
                });
            }
            rest.push((at, undo));
        }
        if !edits.is_empty() {
            let undone = Pending::new(0, Mutation::default(), 0, 0, edits);
            let mut view = std::mem::take(&mut self.view);
            let folded = self.fold_into(
                &[],
                &[],
                &mut view,
                &[&undone],
                &mut Traces::default(),
                None,
            );
            self.view = view;
            folded?;
        }
        for (at, undo) in rest {
            let reached = self.reached(dot, at, undo.steps.len())?;
            self.restore(at, undo, reached)?;
        }
        self.unnote(dot);
        Ok(())
    }

    /// The name each of the first `steps` keyed ops of record `dot` in container `at` puts or
    /// sums where none stands, in op order: the ops a put's name is derived from rather than kept
    /// beside its undo, and the difference a sum adds, which takes its entry back whatever the
    /// head holds.
    fn reached(
        &self,
        dot: Dot,
        at: usize,
        steps: usize,
    ) -> Result<Vec<Option<Reached>>, StorageError> {
        if steps == 0 {
            return Ok(Vec::new());
        }
        let address = self.addresses.get(at).ok_or_else(|| lost("container"))?;
        let kind = self.kinds.get(at).ok_or_else(|| lost("container"))?;
        let record = self.pending(dot).ok_or_else(|| lost("record"))?;
        let mut out = Vec::with_capacity(steps);
        for op in record
            .edits
            .iter()
            .filter(|edited| edited.address == *address)
            .flat_map(|edited| edited.ops.iter())
        {
            let sequence::chunk::op::Op::Keyed { path, edit } = op else {
                return Err(lost("keyed op"));
            };
            out.push(
                sequence::chunk::keyed::reaches(kind, path, edit).map_err(crate::fields::engine)?,
            );
        }
        Ok(out)
    }

    /// Container `at`'s kept drops and moves, keyed entries and text chunks `undo` holds, put
    /// back in the view as they stood; `reached` is [`Containers::reached`]'s.
    fn restore(
        &mut self,
        at: usize,
        undo: Undo,
        reached: Vec<Option<Reached>>,
    ) -> Result<(), StorageError> {
        if undo.kept.is_empty() && undo.steps.is_empty() && undo.chunks.is_empty() {
            return Ok(());
        }
        let (Some(view), Some(head)) = (self.view.get_mut(at), self.head.get(at)) else {
            return Err(lost("container"));
        };
        for (id, kept) in undo.kept {
            let index = if view.index.shelves().is_empty() {
                &head.index
            } else {
                &view.index
            };
            let number = index.find(&id).map_err(crate::fields::engine)?;
            let ids = view.ids.entry(number).or_insert_with(|| {
                head.ids
                    .get(&number)
                    .cloned()
                    .unwrap_or_else(|| Ids::new(number, Vec::new()))
            });
            match kept {
                Some(kept) => ids.keep(kept),
                None => drop(ids.met(&id)),
            }
        }
        for (stood, reached) in undo.steps.into_iter().zip(reached).rev() {
            let (reached_name, sum) = reached.unzip();
            let sum = sum.flatten();
            let added = reached_name
                .clone()
                .filter(|name| stood.iter().all(|(held, _)| held != name));
            for (name, slot) in added.map(|name| (name, None)).into_iter().chain(stood) {
                let directory = if view.directory.shelves().is_empty() {
                    &head.directory
                } else {
                    &view.directory
                };
                let number = directory.find(&name).map_err(crate::fields::engine)?;
                let slots = view.slots.entry(number).or_insert_with(|| {
                    head.slots
                        .get(&number)
                        .cloned()
                        .unwrap_or_else(|| Slots::new(number, Vec::new()))
                });
                let summed = match (&slot, sum, slots.get(&name)) {
                    (
                        Some(
                            prior @ Slot {
                                value: Some(Value::Int64(_)),
                                ..
                            },
                        ),
                        Some(difference),
                        Some(Value::Int64(standing)),
                    ) if reached_name.as_deref() == Some(&*name) => {
                        standing.checked_sub(difference).map(|sum| Slot {
                            value: Some(Value::Int64(sum)),
                            ..prior.clone()
                        })
                    }
                    _ => None,
                };
                slots.restore(&name, summed.or(slot));
            }
        }
        for chunk in undo.chunks {
            view.chunks.insert(chunk.inc, chunk);
        }
        self.reshape(at)
    }

    /// The pending records `dots`, in rank order, folded over the view after every record ranked
    /// below them, each one's reads and undo kept beside it.
    fn refold(&mut self, dots: &[Dot]) -> Result<(), StorageError> {
        for dot in dots {
            self.unnote(*dot);
        }
        let mut view = std::mem::take(&mut self.view);
        let mut undos = std::mem::take(&mut self.undos);
        let mut traced = self.traces.take().unwrap_or_default();
        let records: Vec<&Pending> = dots.iter().filter_map(|dot| self.pending(*dot)).collect();
        let folded = self.fold_into(&[], &[], &mut view, &records, &mut traced, Some(&mut undos));
        drop(records);
        self.view = view;
        self.undos = undos;
        folded?;
        self.note(&traced);
        self.recycle(traced);
        Ok(())
    }

    /// A record leaving pending leaves the rank order and its undo.
    fn unrank(&mut self, record: &Pending) {
        let rank = self.rank(record);
        self.ranks.remove(&rank);
        self.undos.remove(&record.dot());
    }

    /// docs/spec/sync/peers.yaml, Stamp: the greatest stamp of `principal`'s floors the chunks
    /// landed since the last take, 0 for none; the rest are dropped with it.
    pub fn absorbed(&mut self, principal: [u8; PRINCIPAL]) -> u64 {
        std::mem::take(&mut self.framing.absorbed)
            .get(&principal)
            .copied()
            .unwrap_or_default()
    }

    /// docs/spec/sync/peers.yaml, Indexed: member `place`'s writer holds `index` in the field's
    /// dictionary, so every record naming it by its member index names it by `index` instead,
    /// as the deployment's chunks do, and the view folds again.
    pub fn index(&mut self, place: u32, index: u32) {
        if self.indexes.insert(place, index) == Some(index) {
            return;
        }
        for record in self.records.values_mut().chain(self.foreign.values_mut()) {
            let mut renamed = false;
            for edited in &mut record.edits {
                renamed |= session::indexed(&mut edited.ops, place, index);
            }
            if renamed {
                self.unsaved_records.insert(record.dot());
                self.stale = true;
                self.naming = true;
            }
        }
    }

    /// Whether member `place`'s writer holds an index in the field's dictionary here
    /// (docs/spec/sync/peers.yaml, Indexed).
    #[must_use]
    pub fn indexed(&self, place: u32) -> bool {
        self.indexes.contains_key(&place)
    }

    /// C2 for a field whose records are keyed when written: the first `limit` unsent records,
    /// in counter order, are minted, each local one now; answers those it minted now.
    pub fn mint(&mut self, limit: usize) -> Vec<i64> {
        let mut minted = Vec::new();
        let from = self.unsent();
        for (_, record) in self
            .records
            .range_mut(from..)
            .filter(|(_, record)| record.phase != Phase::Sent)
            .take(limit)
        {
            if record.phase == Phase::Local {
                record.phase = Phase::Minted;
                minted.push(record.counter);
            }
        }
        self.unsaved_records
            .extend(minted.iter().copied().map(Dot::own));
        minted
    }

    /// The first record not on the wire, the bound moved past every record sent since: each
    /// record is stepped over once, until one before the bound leaves the wire again.
    fn unsent(&mut self) -> i64 {
        let mut stepped = 0;
        let first = self
            .records
            .range(self.unsent..)
            .inspect(|_| stepped += 1)
            .find(|(_, record)| record.phase != Phase::Sent)
            .map_or(self.counter + 1, |(counter, _)| *counter);
        self.folds.stepped += stepped;
        self.unsent = first;
        first
    }

    /// The records `minted` name the writer whose call carries them and the pair they keyed
    /// against.
    pub fn stamp(&mut self, minted: &[i64], writer: Writer, pair: Pair) {
        for counter in minted {
            if let Some(record) = self.records.get_mut(counter) {
                record.writer = Some(writer);
                record.pair = pair;
                self.unsaved_records.insert(Dot::own(*counter));
            }
        }
    }

    /// C3: how many of the minted unsent records, in counter order, one call carries: the longest
    /// prefix whose rows fit `bound` bytes. A record alone past it is refused.
    pub fn size(&self, bound: usize) -> Result<usize, StorageError> {
        let mut bytes = 0;
        let mut taken = 0;
        for (_, record) in self.records.range(self.unsent..) {
            match record.phase {
                Phase::Sent => continue,
                Phase::Local => break,
                Phase::Minted => {}
            }
            let row = record.row()?.len();
            if bytes + row > bound {
                if taken == 0 {
                    return Err(super::call::oversized(row, bound));
                }
                break;
            }
            bytes += row;
            taken += 1;
        }
        Ok(taken)
    }

    /// The first `count` minted records go on the wire: their ops, in counter order.
    pub fn send(&mut self, count: usize) -> Vec<(i64, Vec<Edited>)> {
        let mut out = Vec::new();
        let from = self.unsent();
        for (_, record) in self.records.range_mut(from..) {
            if out.len() == count || record.phase == Phase::Local {
                break;
            }
            if record.phase == Phase::Sent {
                continue;
            }
            record.phase = Phase::Sent;
            out.push((record.counter, record.edits.clone()));
        }
        out
    }

    /// A record on the wire the deployment answered not run, or whose call closed: it leads the
    /// next call byte for byte.
    pub fn keep(&mut self, counter: i64) {
        if let Some(record) = self.records.get_mut(&counter)
            && record.phase == Phase::Sent
        {
            self.unsent = self.unsent.min(counter);
            record.phase = Phase::Minted;
        }
    }

    /// C6: a minted record the deployment never logged goes back to local, for the next call to
    /// mint under the writer it carries. Its ops were keyed when written, under the keys and ids
    /// its fold holds in the view, so they stay.
    pub fn release(&mut self, counter: i64) {
        if let Some(record) = self.records.get_mut(&counter)
            && record.phase != Phase::Local
        {
            self.unsent = self.unsent.min(counter);
            record.phase = Phase::Local;
            record.writer = None;
            record.pair = Pair::default();
            self.unsaved_records.insert(Dot::own(counter));
        }
    }

    /// The view as it showed once the record `counter` was written: head ⊕ the pending records
    /// through it.
    // docs/spec/mutations/revisions.yaml, AfterImage
    pub fn image(&mut self, counter: i64) -> Result<Value, StorageError> {
        if self.records.range(counter + 1..).next().is_none() {
            return self.read();
        }
        let mut over = vec![Docs::default(); self.head.len()];
        let rank = self
            .records
            .get(&counter)
            .map(|record| self.rank(record))
            .ok_or_else(|| lost("record"))?;
        let records: Vec<&Pending> = self
            .ranks
            .range(..=rank)
            .filter_map(|(_, dot)| self.pending(*dot))
            .filter(|record| record.author.is_some() || record.counter <= counter)
            .collect();
        self.fold_into(&[], &[], &mut over, &records, &mut Traces::default(), None)?;
        fold::render(&self.kind, &self.shown(&over)).map_err(crate::fields::engine)
    }

    /// The first state of a field no answer holds yet: each container empty, the row's `value`
    /// then adopted into them as an outside write, as the deployment's first state adopts it
    /// (build5.md §2.2), under the outside writer's author at the dictionary's first index.
    pub fn seed(kind: Kind, value: &Value) -> Result<Self, StorageError> {
        let mut next = 0;
        let mut field = Self::first(kind, &mut next)?;
        let mut counter = 0;
        let edits = fold::diff(
            &field.kind,
            &field.shown(&[]),
            value,
            Author::device(Who::Index(0)),
            &mut counter,
        )
        .map_err(crate::fields::engine)?;
        if !edits.is_empty() {
            field.headed(
                &Pending::new(0, Mutation::default(), 0, 0, edits),
                Some(&mut next),
            )?;
        }
        field.unsaved_shapes = (0..field.head.len()).collect();
        Ok(field)
    }

    /// `record` folded into the head as a fold of the deployment's would: each document it moved
    /// replaced in the head, the view folding again over it. Answers each container it moved as
    /// it stood before, for a base before it.
    fn headed(
        &mut self,
        record: &Pending,
        next: Option<&mut Inc>,
    ) -> Result<Landing, StorageError> {
        let mut landing = Landing::default();
        let mut over = vec![Docs::default(); self.head.len()];
        let cut = next.is_some();
        if let Some(refused) = self.fold_cut(
            &[],
            &[],
            &mut over,
            &[record],
            &mut Traces::default(),
            None,
            next,
        )? {
            return Err(refused);
        }
        for (at, folded) in over.into_iter().enumerate() {
            if folded.chunks.is_empty()
                && folded.ids.is_empty()
                && folded.slots.is_empty()
                && folded.router.entries().is_empty()
            {
                continue;
            }
            let head = self.head.get_mut(at).ok_or_else(|| lost("container"))?;
            let mut was = Docs {
                router: head.router.clone(),
                index: head.index.clone(),
                directory: head.directory.clone(),
                ..Docs::default()
            };
            let touched: Vec<Inc> = folded.chunks.keys().copied().collect();
            for (inc, chunk) in folded.chunks {
                self.unsaved_docs.insert((at, Doc::Chunk, inc));
                if let Some(old) = head.chunks.insert(inc, chunk) {
                    was.chunks.insert(inc, old);
                }
            }
            for (number, ids) in folded.ids {
                self.unsaved_docs.insert((at, Doc::Ids, number));
                if let Some(old) = head.ids.insert(number, ids) {
                    was.ids.insert(number, old);
                }
            }
            for (number, slots) in folded.slots {
                self.unsaved_docs.insert((at, Doc::Slots, number));
                if let Some(old) = head.slots.insert(number, slots) {
                    was.slots.insert(number, old);
                }
            }
            head.router = folded.router;
            head.index = folded.index;
            head.directory = folded.directory;
            if cut {
                let Docs { chunks, router, .. } = head;
                chunks.retain(|inc, _| router.holds(*inc));
            }
            self.unsaved_shapes.insert(at);
            let content = *self.contents.get(at).ok_or_else(|| lost("container"))?;
            landing.keep(at, content, was, head, &touched);
        }
        self.stale = true;
        Ok(landing)
    }

    /// docs/spec/mutations/scheduler.yaml, Unreplicated: the local record `counter` folds into
    /// the head as the deployment folds one, the device its own folder. It lands as no client's
    /// call, so a base handed before it lacks it, and nothing of it stays pending or goes on the
    /// wire.
    pub fn fold(&mut self, counter: i64) -> Result<(), StorageError> {
        let record = self
            .records
            .remove(&counter)
            .ok_or_else(|| lost("record"))?;
        self.unsaved_records.insert(Dot::own(counter));
        self.unnote(Dot::own(counter));
        self.unrank(&record);
        let landing = self.headed(&record, None)?;
        self.sequence += 1;
        self.retained.insert(self.sequence, landing);
        self.collect();
        Ok(())
    }

    #[must_use]
    pub fn floor(&self) -> u64 {
        self.acks.values().copied().min().unwrap_or(self.sequence)
    }

    /// The landings kept for a client behind the floor.
    #[must_use]
    pub fn trailing(&self) -> usize {
        self.retained.len()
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

    /// Whether its store holds it as it stands.
    #[must_use]
    pub fn flushed(&self) -> bool {
        self.unsaved_docs.is_empty()
            && self.unsaved_shapes.is_empty()
            && self.unsaved_records.is_empty()
            && self.unsaved_maps.is_empty()
    }

    /// What changed since the last flush, for its store to write ([`crate::held::Chars::flush`]'s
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
                Some(shape(&docs.router, &docs.index, &docs.directory)?),
            ));
        }
        for (at, doc, number) in std::mem::take(&mut self.unsaved_docs) {
            let docs = self.head.get(at).ok_or_else(|| lost("container"))?;
            let content = *self.contents.get(at).ok_or_else(|| lost("container"))?;
            let written = match doc {
                Doc::Chunk if matches!(content, Content::List | Content::Tree) => {
                    self.paged.chunk(at, number, docs.chunks.get(&number))?
                }
                Doc::Ids => self.paged.ids(at, number, docs.ids.get(&number))?,
                Doc::Chunk => vec![(
                    doc,
                    number,
                    docs.chunks
                        .get(&number)
                        .map(Chunk::encode)
                        .transpose()
                        .map_err(crate::fields::engine)?,
                )],
                Doc::Slots => vec![(doc, number, docs.slots.get(&number).map(Slots::encode))],
                Doc::Map | Doc::Container | Doc::Page => vec![(doc, number, None)],
            };
            let at = ordinal(at)?;
            flush.docs.extend(
                written
                    .into_iter()
                    .map(|(doc, number, bytes)| (at, doc, number, bytes)),
            );
        }
        for (at, map) in std::mem::take(&mut self.unsaved_maps) {
            flush
                .docs
                .push((ordinal(at)?, Doc::Map, map.inc, Some(mapped(&map)?)));
        }
        for dot in std::mem::take(&mut self.unsaved_records) {
            flush
                .records
                .push((dot, self.pending(dot).map(Pending::encode).transpose()?));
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
        let mut pages: Vec<FxHashMap<u32, &[u8]>> = vec![FxHashMap::default(); field.head.len()];
        for (at, doc, id, bytes) in &stored.docs {
            if *doc == Doc::Page {
                let at = usize::try_from(*at).map_err(|_| lost("container"))?;
                pages
                    .get_mut(at)
                    .ok_or_else(|| lost("container"))?
                    .insert(*id, bytes.as_slice());
                field.paged.stored(*id);
            }
        }
        for (at, doc, number, bytes) in &stored.docs {
            let at = usize::try_from(*at).map_err(|_| lost("container"))?;
            let content = *field.contents.get(at).ok_or_else(|| lost("container"))?;
            let docs = field.head.get_mut(at).ok_or_else(|| lost("container"))?;
            let unread = |refusal: Refusal| super::flush::unread("a held doc", &refusal);
            let held = pages.get(at).ok_or_else(|| lost("container"))?;
            match doc {
                Doc::Container => {
                    (docs.router, docs.index, docs.directory) = unshape(bytes)?;
                }
                Doc::Chunk if matches!(content, Content::List | Content::Tree) => {
                    let chunk = field
                        .paged
                        .read_chunk(at, *number, bytes, held)
                        .map_err(unread)?;
                    docs.chunks.insert(*number, chunk);
                }
                Doc::Chunk => {
                    docs.chunks
                        .insert(*number, Chunk::decode(bytes, *number).map_err(unread)?);
                }
                Doc::Ids => {
                    let ids = field
                        .paged
                        .read_ids(at, *number, bytes, held)
                        .map_err(unread)?;
                    docs.ids.insert(*number, ids);
                }
                Doc::Page => {}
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
            if !record.hidden {
                field.ranks.insert(field.rank(&record), record.dot());
            }
            match record.author {
                Some(_) => drop(field.foreign.insert(record.dot(), record)),
                None => drop(field.records.insert(record.counter, record)),
            }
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
        .filter(|(container, _)| *container == at)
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
        .current(&span, u32::MAX, &mut FxHashSet::default())
        .map_err(crate::fields::engine)?;
    Ok(matches!(pieces.as_slice(), [key] if key.run == now.run && key.off == now.off))
}

/// The parts `incs` of retired chunk `inc` that a record's `spans`, keyed under its call's table
/// of one place `own`, translate into through `maps`: a key that names a part already, a span's
/// ends where `inc`'s map holds both, its every piece otherwise.
fn reached(
    maps: &Maps,
    inc: Inc,
    incs: &[Inc],
    spans: Vec<Span>,
    own: u32,
) -> Result<Vec<Inc>, StorageError> {
    let mut reached = Vec::new();
    let mut through = FxHashSet::default();
    for span in spans {
        let span = Span {
            run: resolve(&span.run, &[own]).map_err(crate::fields::engine)?,
            ..span
        };
        let standing = inc_of(&span.run)?;
        let parts = if incs.contains(&standing) {
            vec![standing]
        } else if let Some((first, last)) = maps.ends(inc, &span).map_err(crate::fields::engine)? {
            let lo = incs.iter().position(|part| *part == first);
            let hi = incs.iter().position(|part| *part == last);
            let (Some(lo), Some(hi)) = (lo, hi) else {
                return Ok(incs.to_vec());
            };
            incs.get(lo..=hi).unwrap_or_default().to_vec()
        } else if maps.holds(standing) {
            through.clear();
            let pieces = maps
                .current(&span, u32::MAX, &mut through)
                .map_err(crate::fields::engine)?;
            let mut parts = Vec::with_capacity(pieces.len());
            for piece in pieces {
                parts.push(inc_of(&piece.run)?);
            }
            parts
        } else {
            return Ok(incs.to_vec());
        };
        for part in parts {
            if incs.contains(&part) && !reached.contains(&part) {
                reached.push(part);
            }
        }
    }
    Ok(reached)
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
        .current(&span, u32::MAX, &mut FxHashSet::default())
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
        Op::Drop { .. } | Op::Move { .. } | Op::Set { .. } | Op::Hang { .. } => true,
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

impl Pending {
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
            phase: Phase::Local,
            writer: None,
            pair: Pair {
                control: None,
                row: None,
            },
            author: None,
            stamp: 0,
            frame: 0,
            hidden: false,
        }
    }

    /// Its dot: its author's place and its counter there.
    #[must_use]
    pub const fn dot(&self) -> Dot {
        Dot {
            place: match self.author {
                Some(author) => Place::Member(author),
                None => Place::Own,
            },
            counter: self.counter,
        }
    }

    /// Its ops as the call's row carries them, each container's at its address.
    pub fn row(&self) -> Result<Vec<u8>, StorageError> {
        sequence::chunk::op::Addressed {
            edits: self.edits.clone(),
        }
        .encode()
        .map_err(crate::fields::engine)
    }

    /// Its bytes in its store: `zig(counter) lp(mutation id) u64(time bits) opt(u32 author)
    /// [opt(writer) bool(hidden) where placed] u64(stamp) u64(frame) edits opt(opt(writer) pair)`, its edits as its author's frame spells
    /// them ([`session::written`]), the last present once minted, a `pair` being `opt(u64 u64)`
    /// for its control's version, then for its row's.
    pub fn encode(&self) -> Result<Vec<u8>, StorageError> {
        let mut out = Bytes::new();
        out.i64(self.counter);
        out.str(&self.mutation.id);
        out.u64(self.mutation.time.to_bits());
        out.option(self.author.as_ref(), &mut |out, author| out.u32(*author));
        if self.author.is_some() {
            out.option(self.writer.as_ref(), &mut |out, writer| out.raw(&writer.0));
            out.bool(self.hidden);
        }
        out.u64(self.stamp);
        out.u64(self.frame);
        out.raw(&session::written(
            &self.edits,
            self.author.unwrap_or(UNINDEXED),
        )?);
        if self.phase == Phase::Local {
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
        let author = reader.option(&mut |reader| reader.u32())?;
        let placed = match author {
            Some(_) => Some((
                reader.option(&mut |reader| reader.array().map(Writer))?,
                reader.bool()?,
            )),
            None => None,
        };
        let stamp = reader.u64()?;
        let frame = reader.u64()?;
        let mut edits = session::read_from(&mut reader)?;
        for edited in &mut edits {
            edited.ops = session::unspelled(&edited.ops, author)
                .map_err(|_| reader.refusal_at(0, "a held record's writers"))?;
        }
        let mut record = Self::new(counter, mutation, 0, 0, edits);
        record.author = author;
        record.stamp = stamp;
        record.frame = frame;
        if let Some((writer, hidden)) = placed {
            record.writer = writer;
            record.hidden = hidden;
        }
        if reader.bool()? {
            record.phase = Phase::Minted;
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
            };
        }
        reader.finish()?;
        Ok(record)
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

/// Whether `over` holds document `doc`.
fn holds(over: &[Docs], (at, doc): (usize, Read)) -> bool {
    over.get(at).is_some_and(|over| match doc {
        Read::Chunk(inc) => over.chunks.contains_key(&inc),
        Read::Ids(number) => over.ids.contains_key(&number),
        Read::Slots(number) => over.slots.contains_key(&number),
        Read::Map(_) | Read::Entry(_) | Read::Scan | Read::Item(_) => true,
    })
}
