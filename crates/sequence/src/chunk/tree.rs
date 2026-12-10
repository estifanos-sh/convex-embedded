//! A tree's value and the ops a whole-tree write authors against a view (arch/writers/wtree.md;
//! docs/spec/fields/kinds.yaml, Diff: `tree`).
//!
//! A tree is a list whose id index entries name each node's parent: its key orders it among its
//! siblings alone, so a node's subtree moves with it and keeps its keys. The diff applies the list
//! law to each sibling array of the write: a node under the parent it had keeps its key when it
//! stands in one longest run of its siblings in their view order, and every other node of the
//! array is moved (a changed parent is a move) or put under the array's parent, arrays taken in
//! the write's order so a parent is placed before its children. Nodes the write leaves out are
//! dropped, one drop a retracted subtree, after every placement, so a node the write keeps from a
//! dropped subtree is moved out first.

#[cfg(feature = "counters")]
use std::cell::Cell;
use std::cell::RefCell;
use std::cmp::Ordering;

use rustc_hash::{FxHashMap, FxHashSet};
use value::Value;

use crate::error::Error;
use crate::flat::{group, grouped};
use crate::schema::Kind;

use super::bits::Bits;
use super::codec::Chunk;
use super::fold::View;
use super::items::{Ids, Item, ItemId, Placed};
use super::key::{Author, El, Key, Run, Tie};
use super::list::{Identity, Lis, assigned, keeps, keyed, nested, unheld};
use super::map::Maps;
use super::mint::mint;
use super::op::Op;
use super::router::Router;
use super::text::{Seg, Span, count};
use super::{Chosen, ChosenSet};

/// One node of a tree as it renders: its key, its item and its parent (none: a root).
#[derive(Clone, Debug)]
pub struct Vertex<'a> {
    pub key: Span,
    pub item: &'a Item,
    pub parent: Option<ItemId>,
}

#[cfg(feature = "counters")]
thread_local! {
    /// The id lookups, entry reads and reads at a place in key order tree diffs have made on this
    /// thread. Bench counters only: shipped builds hold no state.
    static LOOKS: Cell<[u64; 3]> = const { Cell::new([0; 3]) };
}

/// The id lookups, entry reads and reads at a place in key order made on this thread so far.
#[cfg(feature = "counters")]
#[must_use]
pub fn looks() -> [u64; 3] {
    LOOKS.with(Cell::get)
}

#[derive(Clone, Copy)]
enum Look {
    Find,
    Entry,
    Place,
}

#[cfg_attr(
    not(feature = "counters"),
    expect(unused_variables, reason = "counted only by the bench")
)]
fn look(which: Look) {
    #[cfg(feature = "counters")]
    LOOKS.with(|looks| {
        let mut counts = looks.get();
        if let Some(count) = counts.get_mut(which as usize) {
            *count += 1;
        }
        looks.set(counts);
    });
}

/// The keys of a written node that place it rather than hold its value.
const NODE: &[&str] = &["_id", "parent"];

#[cold]
#[optimize(size)]
#[inline(never)]
fn unentered() -> Error {
    Error::mismatch("a tree's node with no index entry")
}

/// A tree's standing nodes in pre-order, siblings in key order, from its chunks in router order
/// and its index chunks. A node an ancestor of which holds no entry is retracted, and renders
/// nowhere.
pub fn render<'a>(chunks: &[&'a Chunk], ids: &[&Ids]) -> Result<Vec<Vertex<'a>>, Error> {
    let mut parents: Chosen<ItemId, Option<ItemId>> = Chosen::default();
    parents.reserve(ids.iter().map(|each| each.entries.len()).sum());
    for each in ids {
        for entry in &each.entries {
            let node = entry.node.as_ref().ok_or_else(unentered)?;
            parents.insert(entry.id, node.parent);
        }
    }
    let keyed = keyed(chunks);
    let mut at: Chosen<ItemId, usize> = Chosen::default();
    at.reserve(keyed.len());
    for (index, (_, item)) in keyed.iter().enumerate() {
        at.insert(item.id, index);
    }
    let (root, unheld) = (keyed.len(), keyed.len() + 1);
    let mut slots = Vec::with_capacity(keyed.len());
    for (_, item) in &keyed {
        let parent = parents.get(&item.id).ok_or_else(unentered)?;
        slots.push(parent.map_or(root, |parent| at.get(&parent).copied().unwrap_or(unheld)));
    }
    let (places, starts) = grouped(&slots, unheld + 1);
    let mut out = Vec::with_capacity(keyed.len());
    let mut stack: Vec<usize> = Vec::new();
    stack.extend(group(&places, &starts, root).iter().rev());
    while let Some(index) = stack.pop() {
        let Some((key, item)) = keyed.get(index) else {
            continue;
        };
        out.push(Vertex {
            key: key.clone(),
            item,
            parent: parents.get(&item.id).copied().flatten(),
        });
        stack.extend(group(&places, &starts, index).iter().rev());
    }
    Ok(out)
}

/// The ops that take the tree `view` holds (its chunks in router order, in its router's keys, and
/// its index chunks) to the flat write `written`, minted under `author`'s `counter`, its keys carrying
/// the author's writer's tie: each sibling array's moves and puts, the write's arrays in
/// pre-order, then drops, then sets (docs/spec/fields/kinds.yaml, Diff: `tree`).
///
/// The view is read where it stands: each node is found through the id index, one descent a
/// lookup, and its item and key by its place in key order, found from its entry's key with a
/// descent of its chunk, and only a sibling array the write changed is collected, its siblings matched in place from either end of its
/// run, so a write costs the nodes it reads times a descent and allocates for what it changed
/// (docs/spec/principles.yaml, Cost). A write in pre-order, as a read gives it, is
/// walked as written; one in any other order is put in pre-order first ([`crate::flat::preorder`]).
/// `born`, a first state's adoption (docs/spec/fields/merge.yaml, Born): a new node naming an
/// `_id` [`keeps`] keeps is put under it.
pub fn diff<'w>(
    view: &View<'_>,
    (written, declared): (&'w [Value], &Kind),
    (author, tie): (Author, Tie),
    counter: &mut i64,
    born: bool,
    news: &mut Vec<(ItemId, &'w Value)>,
) -> Result<Vec<Op>, Error> {
    let router = view.router;
    let mut view = Viewed::new(view)?;
    let order = match Order::checked(written) {
        Some(order) => order,
        None => Order::Sorted(crate::flat::preorder(written)?),
    };
    let born = born.then_some(author);
    let Matched {
        marked,
        dirty,
        sets,
        kept,
    } = match matched(&order, &mut view, born, declared) {
        Ok(matched) => matched,
        Err(error) => return Err(refused(written, &mut view, born, declared).unwrap_or(error)),
    };
    let mut placing = Placer {
        view: &view,
        order: &order,
        author,
        tie,
        counter,
        router,
        declared,
        ops: Vec::new(),
        fresh: FxHashMap::default(),
        news,
        kept,
        stretch: Vec::new(),
        lis: Lis::default(),
    };
    let arrays = arrays(&order, &view, &dirty)?;
    for array in arrays.chunk_by(|a, b| a.slot == b.slot) {
        placing.array(array)?;
    }
    let mut ops = placing.ops;
    view.drops(&marked, &mut ops);
    ops.extend(sets?);
    Ok(ops)
}

/// What one walk of a write reads off the view: the entries its nodes name, marked; the slots of
/// the sibling arrays it changed, in pre-order of their parents (0 the roots, `p + 1` node `p`'s
/// children), each beside its stays' [`Ends`]; and its nodes' sets in pre-order, or the first a
/// node refused, which the diff answers once every array is placed; and the new nodes' `_id`s a
/// first state keeps.
struct Matched {
    marked: Bits,
    dirty: Vec<(usize, Ends)>,
    sets: Result<Vec<Op>, Error>,
    kept: ChosenSet<ItemId>,
}

/// Each written node's `_id` checked as a read gives it, standing in the view and named once, in
/// pre-order, each found once: the entries they name marked, the arrays the write changed and the
/// sets it makes. An array is changed where a node of it is new, moved there, or stands before a
/// sibling it stood after; every other array keeps each of its nodes' keys and authors nothing.
/// Given a first state's adoption author `born`, an `_id` none of `view` holds that [`keeps`]
/// keeps is a new node's, once.
fn matched(
    order: &Order<'_>,
    view: &mut Viewed<'_>,
    born: Option<Author>,
    declared: &Kind,
) -> Result<Matched, Error> {
    let mut marked = Bits::new(view.entries.len());
    let mut kept = ChosenSet::default();
    let mut twice = None;
    let mut dirty = Vec::new();
    let mut sets = Ok(Vec::new());
    let mut walk = Walk::new(order, Array::default());
    while let Step::Node(_, node, parent) = walk.next() {
        let found = match super::fold::listed(node, &|_| true)? {
            None => None,
            Some(id) => {
                let found = view.entries.find(&id);
                if found.is_none() && born.is_some_and(|author| keeps(id, author)) {
                    if !kept.insert(id) && twice.is_none() {
                        twice = Some(id);
                    }
                    None
                } else {
                    let Some((found, stood)) =
                        found.and_then(|found| view.stands(found).map(|stood| (found, stood)))
                    else {
                        return Err(super::fold::listed(node, &|_| false)
                            .err()
                            .unwrap_or_else(|| unheld(&id)));
                    };
                    if marked.set(found.0) && twice.is_none() {
                        twice = Some(id);
                    }
                    Some((found.1, stood))
                }
            }
        };
        let slot = parent.map_or_default(|parent| parent + 1);
        let stays = found
            .filter(|(placed, _)| sits(placed, walk.frame().under))
            .map(|(_, (place, _))| place);
        let array = walk.frame();
        match stays {
            Some(place) if array.last.is_none_or(|last| last < place) => {
                if array.dirty.is_none() {
                    array.stays += 1;
                }
                array.last = Some(place);
            }
            _ => {
                if array.dirty.is_none() {
                    array.dirty = Some(dirty.len());
                    dirty.push((slot, Ends::rising(array.stays, array.last)));
                }
            }
        }
        if let Some(((_, ends), place)) = array.dirty.and_then(|at| dirty.get_mut(at)).zip(stays) {
            ends.stay(place);
        }
        if let Some((_, (_, item))) = found
            && let Ok(out) = &mut sets
            && let Err(error) = assigned(item, node, (NODE, declared), out)
        {
            sets = Err(error);
        }
        walk.push(Array {
            under: found.map_or(Under::New, |(placed, _)| Under::Held(placed.id)),
            ..Array::default()
        });
    }
    dirty.sort_unstable_by_key(|(slot, _)| *slot);
    twice.map_or(
        Ok(Matched {
            marked,
            dirty,
            sets,
            kept,
        }),
        |id| Err(unheld(&id)),
    )
}

/// A refusal of a write walked as written spelled as a write put in pre-order spells it: a node
/// that names its parent by an `_id` more than one node holds reads the first of them there.
#[cold]
#[optimize(size)]
#[inline(never)]
fn refused(
    written: &[Value],
    view: &mut Viewed<'_>,
    born: Option<Author>,
    declared: &Kind,
) -> Option<Error> {
    let order = match crate::flat::preorder(written) {
        Ok(sorted) => Order::Sorted(sorted),
        Err(error) => return Some(error),
    };
    matched(&order, view, born, declared).err()
}

/// The `_id` a written node names, none for a new one; [`matched`] refused every other spelling.
fn named(node: &Value) -> Option<ItemId> {
    match node.get("_id") {
        Some(Value::String(named)) => ItemId::decode(named),
        _ => None,
    }
}

/// The nodes of the sibling arrays `dirty` names that a placement reads, each beside its array's
/// slot: grouped by slot in the order of `dirty`, each array in the write's order. One walk of the
/// write gathers them, so an array is read once however deep its parent stands. A stay an array
/// keeps in place from either end ([`Ends`]) is gathered only where it bounds a node between,
/// so an array allocates for the nodes it changed, not for its siblings
/// (docs/spec/principles.yaml, Cost).
fn arrays(
    order: &Order<'_>,
    view: &Viewed<'_>,
    dirty: &[(usize, Ends)],
) -> Result<Vec<Member>, Error> {
    let changed = |slot: usize| dirty.binary_search_by_key(&slot, |(slot, _)| *slot).ok();
    let mut gathered = vec![Gathered::default(); dirty.len()];
    let mut out = Vec::new();
    let mut walk = Walk::new(order, changed(0));
    while let Step::Node(at, node, parent) = walk.next() {
        let slot = parent.map_or_default(|parent| parent + 1);
        if let Some(((_, ends), gathered)) = walk
            .frame()
            .and_then(|index| dirty.get(index).zip(gathered.get_mut(index)))
        {
            let under = parent.map_or(Under::Root, |parent| {
                order
                    .node(parent)
                    .and_then(named)
                    .map_or(Under::New, Under::Held)
            });
            let place = view.stays(node, under);
            gathered.gather(ends, place, (narrow(slot)?, narrow(at)?), &mut out);
        }
        walk.push(changed(at + 1));
    }
    out.sort_unstable_by_key(|member| (member.slot, member.at));
    Ok(out)
}

/// A node of a changed sibling array as [`arrays`] gathers it: its array's slot, its place in the
/// write, in the half the width a place needs at most, and what it is to its array.
#[derive(Clone, Copy)]
struct Member {
    slot: u32,
    at: u32,
    role: Role,
}

/// What a gathered node is to its array: a stay kept in place from either end, a stay between the
/// ends that one longest run of the middle may keep, or a node moved or put there.
#[derive(Clone, Copy, PartialEq)]
enum Role {
    Edge,
    Middle,
    Open,
}

/// docs/spec/fields/kinds.yaml, Diff
#[derive(Clone, Default)]
enum Lead {
    #[default]
    Closed,
    Held(Member),
    Open,
}

/// What [`arrays`] keeps of a changed sibling array as it walks it: the stays seen and those kept
/// from the first, and its [`Lead`].
#[derive(Clone, Default)]
struct Gathered {
    seen: u32,
    prefix: u32,
    lead: Lead,
}

impl Gathered {
    /// The node at `at` of the array of `slot`, standing at `place` when it stays, gathered where a
    /// placement reads it.
    fn gather(
        &mut self,
        ends: &Ends,
        place: Option<u32>,
        (slot, at): (u32, u32),
        out: &mut Vec<Member>,
    ) {
        let role = match place {
            None => Role::Open,
            Some(place) => {
                let rank = self.seen;
                self.seen += 1;
                if !ends.sorted && rank < ends.lead && place < ends.after && rank == self.prefix {
                    self.prefix += 1;
                }
                let suffix = ends.above.map_or_default(|above| ends.stays - above);
                if ends.sorted || rank < self.prefix || rank >= ends.stays - suffix {
                    Role::Edge
                } else {
                    Role::Middle
                }
            }
        };
        let member = Member { slot, at, role };
        let edge = role == Role::Edge;
        if edge && !matches!(self.lead, Lead::Open) {
            self.lead = Lead::Held(member);
            return;
        }
        let lead = std::mem::replace(&mut self.lead, if edge { Lead::Closed } else { Lead::Open });
        if let (false, Lead::Held(held)) = (edge, lead) {
            out.push(held);
        }
        out.push(member);
    }
}

fn narrow(at: usize) -> Result<u32, Error> {
    u32::try_from(at).map_err(|_| uncounted())
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn uncounted() -> Error {
    Error::mismatch("a tree of more nodes than a place counts")
}

fn wide(at: u32) -> usize {
    usize::try_from(at).unwrap_or(usize::MAX)
}

/// What a sibling array is under, as [`matched`] walks it, the last place its staying nodes stood
/// at while they rose, how many rose before it changed, and its place in the changed arrays once
/// it changed, where its stays' [`Ends`] are kept.
#[derive(Default)]
struct Array {
    under: Under,
    last: Option<u32>,
    stays: u32,
    dirty: Option<usize>,
}

/// The parent a sibling array of the write hangs under.
#[derive(Clone, Copy, Default, PartialEq)]
enum Under {
    #[default]
    Root,
    Held(ItemId),
    New,
}

/// A written node's entry as the view holds it: its number and itself.
type Held<'a> = (usize, &'a Placed);

/// The view as a diff reads it: the index's entries, and the place in key order of the item each
/// names, which a standing node's key and item are read at. An entry's place is found from its key
/// when it is asked, through the maps where a re-key left the key stale, so a diff holds no place
/// a node of the view (docs/spec/principles.yaml, Cost).
struct Viewed<'a> {
    chunks: &'a [&'a Chunk],
    router: &'a Router,
    maps: &'a Maps,
    entries: Entries<'a>,
    /// The items before each chunk.
    starts: Vec<usize>,
    known: Bits,
    standing: Bits,
    climb: Vec<usize>,
    /// The run of the key a place is found at, through the maps.
    run: RefCell<Vec<El>>,
}

const NOWHERE: u32 = u32::MAX;

impl<'a> Viewed<'a> {
    fn new(view: &View<'a>) -> Result<Self, Error> {
        let entries = Entries::new(view.ids);
        if view
            .ids
            .iter()
            .any(|each| each.entries.iter().any(|entry| entry.node.is_none()))
        {
            return Err(unentered());
        }
        let mut starts = Vec::with_capacity(view.chunks.len() + 1);
        let mut total = 0;
        for chunk in view.chunks {
            starts.push(total);
            total += chunk
                .items
                .as_ref()
                .map_or_default(|items| chunk.text.chars().min(items.list.len()));
        }
        starts.push(total);
        Ok(Self {
            chunks: view.chunks,
            router: view.router,
            maps: view.maps,
            known: Bits::new(entries.len()),
            standing: Bits::new(entries.len()),
            entries,
            starts,
            climb: Vec::new(),
            run: RefCell::default(),
        })
    }

    /// The place in key order of the item `placed` names, and the item there: its key, through the
    /// maps where a re-key retired its chunk, found in its chunk's segments with one descent; none
    /// where the item does not stand there.
    fn place(&self, placed: &Placed) -> Option<(u32, &'a Item)> {
        look(Look::Place);
        let mut run = self.run.borrow_mut();
        run.clear();
        run.extend_from_slice(&placed.run);
        let off = self.maps.standing(&mut run, placed.off)?;
        let run = run.as_slice();
        let inc = run.first().and_then(El::incarnation)?;
        let rank = self.router.rank(inc).ok()?;
        let at = self.chunks.partition_point(|chunk| {
            self.router
                .rank(chunk.inc)
                .is_ok_and(|standing| standing < rank)
        });
        let chunk = self.chunks.get(at).filter(|chunk| chunk.inc == inc)?;
        let segs = &chunk.text.segs;
        let (index, seg) = segs.search_by(|seg| holding(seg, run, off)).ok()?;
        let place = segs.chars_before(index) + usize::try_from(off - seg.off).ok()?;
        let items = chunk.items.as_ref()?;
        if place >= chunk.text.chars().min(items.list.len()) {
            return None;
        }
        let item = items.list.get(place).filter(|item| item.id == placed.id)?;
        Some((u32::try_from(self.starts.get(at)? + place).ok()?, item))
    }

    /// The chunk holding `place` in key order, and the place in it.
    fn chunk(&self, place: u32) -> Option<(&'a Chunk, usize)> {
        let place = usize::try_from(place).ok()?;
        let chunk = self
            .starts
            .partition_point(|start| *start <= place)
            .checked_sub(1)?;
        Some((self.chunks.get(chunk)?, place - self.starts.get(chunk)?))
    }

    /// The key at `place` in key order: one descent of its chunk's segments.
    fn key(&self, place: u32) -> Option<Span> {
        look(Look::Place);
        let (chunk, at) = self.chunk(place)?;
        let (_, seg, before) = chunk.text.segs.seek(at)?;
        Some(Span {
            run: Run::clone(&seg.run),
            off: seg.off + count(at - before),
            len: 1,
        })
    }

    /// The place and item of the entry's node where it renders: its item held, and its parent's
    /// node rendering, or none. Each entry is climbed once a diff, and the node itself placed once.
    fn stands(&mut self, (entry, placed): Held<'a>) -> Option<(u32, &'a Item)> {
        if self.known.get(entry) && !self.standing.get(entry) {
            return None;
        }
        let stood = self.place(placed);
        let mut climb = std::mem::take(&mut self.climb);
        climb.clear();
        let (mut at, mut placed, mut held) = (entry, placed, Some(stood.is_some()));
        let stands = loop {
            if self.known.get(at) {
                break self.standing.get(at);
            }
            climb.push(at);
            let held = held.take().unwrap_or_else(|| self.place(placed).is_some());
            if !held || climb.len() > self.entries.len() {
                break false;
            }
            match parent(placed) {
                None => break true,
                Some(parent) => match self.entries.find(&parent) {
                    Some(next) => (at, placed) = next,
                    None => break false,
                },
            }
        };
        for each in &climb {
            self.known.set(*each);
            if stands {
                self.standing.set(*each);
            }
        }
        self.climb = climb;
        stood.filter(|_| stands)
    }

    /// The place a written node stands at when it stays under the array's parent `under`: a node
    /// the view holds whose parent is that one.
    fn stays(&self, node: &Value, under: Under) -> Option<u32> {
        let (_, placed) = self.entries.find(&named(node)?)?;
        sits(placed, under)
            .then(|| self.place(placed))
            .flatten()
            .map(|(place, _)| place)
    }

    /// A drop of each standing node the write leaves out whose parent it keeps, or a root, in the
    /// view's pre-order: each drop and its ancestors are climbed once, and the pre-order is read
    /// off the nodes climbed, children in key order, so the drops cost the nodes above them.
    fn drops(&self, marked: &Bits, ops: &mut Vec<Op>) {
        let mut dropped = FxHashSet::default();
        let mut climbed = FxHashSet::default();
        let mut nodes: Vec<(usize, u32, usize)> = Vec::new();
        for (entry, placed) in self.entries.iter().enumerate() {
            if marked.get(entry) || self.place(placed).is_none() {
                continue;
            }
            let kept = parent(placed).is_none_or(|parent| {
                self.entries
                    .find(&parent)
                    .is_some_and(|(at, _)| marked.get(at))
            });
            if !kept {
                continue;
            }
            dropped.insert(entry);
            let (mut at, mut placed) = (entry, placed);
            while climbed.insert(at) {
                let up = parent(placed).and_then(|parent| self.entries.find(&parent));
                nodes.push((
                    up.map_or_default(|(up, _)| up + 1),
                    self.place(placed).map_or(NOWHERE, |(place, _)| place),
                    at,
                ));
                match up {
                    Some(next) => (at, placed) = next,
                    None => break,
                }
            }
        }
        nodes.sort_unstable();
        let under = |slot: usize| {
            let from = nodes.partition_point(|node| node.0 < slot);
            let to = nodes.partition_point(|node| node.0 <= slot);
            nodes.get(from..to).unwrap_or_default()
        };
        let mut stack: Vec<usize> = under(0).iter().rev().map(|node| node.2).collect();
        while let Some(entry) = stack.pop() {
            if dropped.contains(&entry)
                && let Some(placed) = self.entries.get(entry)
            {
                ops.push(Op::Drop { id: placed.id });
            }
            stack.extend(under(entry + 1).iter().rev().map(|node| node.2));
        }
    }
}

/// Where `seg` stands to the char at `off` of `run`, a key of its chunk: holding it, or wholly
/// before or after it.
fn holding(seg: &Seg, run: &[El], off: i64) -> Ordering {
    if *seg.run != *run {
        return seg.key().raw(&Key::char(run, off));
    }
    if off < seg.off {
        Ordering::Greater
    } else if off - seg.off >= count(seg.len) {
        Ordering::Less
    } else {
        Ordering::Equal
    }
}

/// Whether the node an entry the view holds names hangs under the array's parent `under`.
fn sits(placed: &Placed, under: Under) -> bool {
    let parent = parent(placed);
    match under {
        Under::Root => parent.is_none(),
        Under::Held(id) => parent == Some(id),
        Under::New => false,
    }
}

/// The parent an entry names, none for a root.
fn parent(placed: &Placed) -> Option<ItemId> {
    placed.node.as_ref().and_then(|node| node.parent)
}

/// The id index's entries numbered in id order across its chunks.
struct Entries<'a> {
    ids: &'a [&'a Ids],
    /// The entries before each chunk.
    starts: Vec<usize>,
    /// Each chunk holding entries, by its place in `ids`, beside its last entry's id: an id
    /// stands in the first whose last is not before it.
    lasts: Vec<(usize, ItemId)>,
}

impl<'a> Entries<'a> {
    fn new(ids: &'a [&'a Ids]) -> Self {
        let mut starts = Vec::with_capacity(ids.len() + 1);
        let mut lasts = Vec::with_capacity(ids.len());
        let mut total = 0;
        for (chunk, each) in ids.iter().enumerate() {
            starts.push(total);
            total += each.entries.len();
            if let Some(last) = each.entries.last() {
                lasts.push((chunk, last.id));
            }
        }
        starts.push(total);
        Self { ids, starts, lasts }
    }

    fn len(&self) -> usize {
        self.starts.last().copied().unwrap_or(0)
    }

    fn iter(&self) -> impl Iterator<Item = &'a Placed> {
        self.ids.iter().flat_map(|each| each.entries.iter())
    }

    fn get(&self, at: usize) -> Option<&'a Placed> {
        look(Look::Entry);
        let chunk = self
            .starts
            .partition_point(|start| *start <= at)
            .checked_sub(1)?;
        let first = self.starts.get(chunk).copied()?;
        self.ids.get(chunk)?.entries.get(at - first)
    }

    /// `id`'s entry and its number: its chunk found among the chunks' last ids, then one descent
    /// of that chunk's entries.
    fn find(&self, id: &ItemId) -> Option<Held<'a>> {
        look(Look::Find);
        let at = self
            .lasts
            .partition_point(|(_, last)| last.order(id) == Ordering::Less);
        let (chunk, _) = self.lasts.get(at)?;
        let (at, placed) = self
            .ids
            .get(*chunk)?
            .entries
            .search_by(|entry| entry.id.order(id))
            .ok()?;
        Some((self.starts.get(*chunk)? + at, placed))
    }
}

/// A write's nodes in pre-order: as written, when each node follows its parent's subtree so far as
/// a read gives them, or as [`crate::flat::preorder`] put them, each with its parent's place.
enum Order<'a> {
    Written(&'a [Value]),
    Sorted(Vec<(&'a Value, Option<usize>)>),
}

impl<'a> Order<'a> {
    /// The write as written, when every node's parent is a node its walk holds open.
    fn checked(written: &'a [Value]) -> Option<Self> {
        let order = Order::Written(written);
        let mut walk = Walk::new(&order, ());
        loop {
            match walk.next() {
                Step::Node(..) => walk.push(()),
                Step::End => break,
                Step::Unordered => return None,
            }
        }
        drop(walk);
        Some(order)
    }

    fn node(&self, at: usize) -> Option<&'a Value> {
        match self {
            Self::Written(written) => written.get(at),
            Self::Sorted(sorted) => sorted.get(at).map(|(node, _)| *node),
        }
    }

    /// Whether the node at `at` names node `parent` as its parent; `None`, a root.
    fn names(&self, at: usize, parent: Option<usize>) -> Option<bool> {
        match self {
            Self::Sorted(sorted) => sorted.get(at).map(|(_, named)| *named == parent),
            Self::Written(written) => {
                let node = written.get(at)?;
                match (node.get("parent"), parent) {
                    (None, parent) => Some(parent.is_none()),
                    (Some(Value::Float64(index)), Some(parent)) => {
                        Some(crate::flat::indexed(*index, written.len()).ok() == Some(parent))
                    }
                    (Some(Value::String(id)), Some(parent)) => Some(
                        written
                            .get(parent)
                            .and_then(|parent| parent.get("_id"))
                            .is_some_and(
                                |named| matches!(named, Value::String(named) if named == id),
                            ),
                    ),
                    (Some(_), _) => Some(false),
                }
            }
        }
    }
}

/// One step of a [`Walk`].
enum Step<'a> {
    /// A node, its place in pre-order and its parent's.
    Node(usize, &'a Value, Option<usize>),
    /// Past the last node.
    End,
    /// A node naming a parent none of the nodes the walk holds open is: the write is not in
    /// pre-order.
    Unordered,
}

/// A walk of a write in pre-order from its first node, holding the nodes it is under open with a
/// frame each: what the walker keeps of each sibling array.
struct Walk<'o, 'a, F> {
    order: &'o Order<'a>,
    next: usize,
    root: F,
    open: Vec<(usize, F)>,
}

impl<'o, 'a, F> Walk<'o, 'a, F> {
    const fn new(order: &'o Order<'a>, root: F) -> Self {
        Self {
            order,
            next: 0,
            root,
            open: Vec::new(),
        }
    }

    /// The next node, the nodes it is not under closed.
    fn next(&mut self) -> Step<'a> {
        let at = self.next;
        let Some(node) = self.order.node(at) else {
            return Step::End;
        };
        loop {
            let parent = self.open.last().map(|(open, _)| *open);
            match self.order.names(at, parent) {
                Some(true) => break,
                None => return Step::Unordered,
                Some(false) => {
                    if self.open.pop().is_none() {
                        return Step::Unordered;
                    }
                }
            }
        }
        self.next += 1;
        let parent = self.open.last().map(|(open, _)| *open);
        Step::Node(at, node, parent)
    }

    /// The frame of the array the last node stands in.
    fn frame(&mut self) -> &mut F {
        match self.open.last_mut() {
            Some((_, frame)) => frame,
            None => &mut self.root,
        }
    }

    /// The last node held open, with the frame of its children's array.
    fn push(&mut self, frame: F) {
        self.open.push((self.next - 1, frame));
    }
}

/// What a diff's placements read and mint: the view, the write, the writer's counter, the ops so
/// far and the ids it minted, by their place in the write.
struct Placer<'v, 'o, 'a, 'w> {
    view: &'v Viewed<'a>,
    order: &'o Order<'w>,
    author: Author,
    tie: Tie,
    counter: &'v mut i64,
    router: &'v Router,
    /// The keys an object node's kind declares, which its entries hold.
    declared: &'v Kind,
    ops: Vec<Op>,
    fresh: FxHashMap<usize, ItemId>,
    news: &'o mut Vec<(ItemId, &'w Value)>,
    /// The new nodes' `_id`s a first state keeps ([`Matched`]).
    kept: ChosenSet<ItemId>,
    /// Each array's scratch, kept from one array to the next so the arrays allocate once.
    stretch: Vec<(usize, Option<ItemId>)>,
    lis: Lis,
}

/// What a sibling array's staying nodes hold alike with the view from either end, as [`matched`]
/// meets them in one walk: how many stays it holds, how many from the first rise while every
/// earlier one did and the least place a stay after them stands at, and the first stay past which
/// every stay stands after every earlier one. The stays from the first that stand before that
/// least place, and those from that first stay on, keep their keys in every longest run of the
/// array's view order, so only the stays between are matched for it.
#[derive(Clone, Copy)]
struct Ends {
    stays: u32,
    lead: u32,
    sorted: bool,
    after: u32,
    above: Option<u32>,
    last: Option<u32>,
    before: Option<u32>,
}

impl Ends {
    /// An array's ends once its first `stays` stays each rose, the last at `last`.
    const fn rising(stays: u32, last: Option<u32>) -> Self {
        Self {
            stays,
            lead: stays,
            sorted: true,
            after: u32::MAX,
            above: if stays > 0 { Some(0) } else { None },
            last,
            before: None,
        }
    }

    /// The array's next stay, standing at `place`.
    fn stay(&mut self, place: u32) {
        let rising = self.last.is_none_or(|last| last < place);
        if self.sorted && rising {
            self.lead += 1;
        } else {
            self.sorted = false;
            self.after = self.after.min(place);
        }
        if !rising {
            self.before = self.before.max(self.last);
            self.above = None;
        }
        if self.above.is_none() && self.before.is_none_or(|before| place > before) {
            self.above = Some(self.stays);
        }
        self.last = Some(place);
        self.stays += 1;
    }
}

impl Placer<'_, '_, '_, '_> {
    /// The id of the node a slot's array hangs under, none for the roots.
    fn under(&self, slot: usize) -> Result<Option<ItemId>, Error> {
        let Some(at) = slot.checked_sub(1) else {
            return Ok(None);
        };
        self.order
            .node(at)
            .and_then(named)
            .or_else(|| self.fresh.get(&at).copied())
            .map(Some)
            .ok_or_else(|| Error::mismatch("a tree's parent placed before its children"))
    }

    /// One sibling array of the write as [`arrays`] gathered it, its nodes each beside the slot
    /// naming its parent: its nodes that kept their parent and stand in one longest run of their
    /// view order keep their keys; every other one is moved there or put, each stretch between two
    /// kept nodes minted between their keys.
    fn array(&mut self, array: &[Member]) -> Result<(), Error> {
        let parent = self.under(array.first().map_or_default(|member| wide(member.slot)))?;
        let (view, order) = (self.view, self.order);
        let under = parent.map_or(Under::Root, Under::Held);
        let place = |member: &Member| {
            order
                .node(wide(member.at))
                .and_then(|node| view.stays(node, under))
        };
        let seq: Vec<usize> = array
            .iter()
            .filter(|member| member.role == Role::Middle)
            .filter_map(place)
            .map(|place| usize::try_from(place).unwrap_or(usize::MAX))
            .collect();
        let mut middle = vec![false; seq.len()];
        for index in self.lis.increasing(&seq) {
            if let Some(slot) = middle.get_mut(*index) {
                *slot = true;
            }
        }
        let mut stretch = std::mem::take(&mut self.stretch);
        stretch.clear();
        let mut left: Option<Span> = None;
        let mut rank = 0;
        for member in array {
            let at = wide(member.at);
            let Some(node) = order.node(at) else {
                continue;
            };
            let kept = match member.role {
                Role::Edge => true,
                Role::Open => false,
                Role::Middle => {
                    rank += 1;
                    middle.get(rank - 1).copied().unwrap_or(false)
                }
            };
            let place = if kept { place(member) } else { None };
            let Some(place) = place else {
                stretch.push((at, named(node)));
                continue;
            };
            let key = view.key(place);
            self.flush(&mut stretch, parent, left.as_ref(), key.as_ref())?;
            left = key;
        }
        self.flush(&mut stretch, parent, left.as_ref(), None)?;
        self.stretch = stretch;
        Ok(())
    }

    /// The nodes of one stretch at keys minted between `left` and `right`: each held node moved,
    /// the new ones put in one nest.
    fn flush(
        &mut self,
        stretch: &mut Vec<(usize, Option<ItemId>)>,
        parent: Option<ItemId>,
        left: Option<&Span>,
        right: Option<&Span>,
    ) -> Result<(), Error> {
        if stretch.is_empty() {
            return Ok(());
        }
        let made = mint(
            left.map(|key| Key::char(&key.run, key.off)).as_ref(),
            right.map(|key| Key::char(&key.run, key.off)).as_ref(),
            stretch.len(),
            (self.author, self.tie),
            self.counter,
            self.router,
        )?;
        let mut spans: Vec<Span> = Vec::new();
        let mut items = Vec::new();
        let mut nodes = Vec::new();
        let mut fresh = Vec::new();
        for (step, (_, id)) in stretch.iter().enumerate() {
            let key = Span {
                run: Run::clone(&made.run),
                off: made.off + count(step),
                len: 1,
            };
            if let Some(id) = id.filter(|id| !self.kept.contains(id)) {
                self.ops.push(Op::Hang {
                    id,
                    parent,
                    span: key,
                });
                continue;
            }
            match spans.last_mut() {
                Some(last) if last.off + count(last.len) == key.off => last.len += 1,
                _ => spans.push(key),
            }
            fresh.push(step);
        }
        for step in fresh {
            let Some((at, kept)) = stretch.get(step).copied() else {
                continue;
            };
            let id = kept.unwrap_or_else(|| {
                let id = ItemId {
                    author: self.author,
                    counter: *self.counter,
                };
                *self.counter += 1;
                id
            });
            self.fresh.insert(at, id);
            let node = self
                .order
                .node(at)
                .ok_or_else(|| Error::mismatch("a written node past the write"))?;
            items.push(Item::new(id, stored(node, self.declared)?));
            nodes.push((id, node));
            self.news.push((id, node));
        }
        if !items.is_empty() {
            self.ops.push(Op::Nest {
                parent,
                spans,
                items,
            });
            for (id, node) in nodes {
                nested(id, None, self.declared, node, &mut self.ops)?;
            }
        }
        stretch.clear();
        Ok(())
    }
}

/// A new node as the tree holds it: as written, without the keys that place it and those
/// `declared` declares, which its entries hold.
fn stored(node: &Value, declared: &Kind) -> Result<Value, Error> {
    let mut value = super::list::stored(node, Identity::Id, declared)?;
    if let Value::Object(fields) = &mut value {
        for key in NODE {
            fields.remove(key);
        }
    }
    Ok(value)
}
