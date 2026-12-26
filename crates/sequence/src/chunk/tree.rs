//! docs/spec/fields/kinds.yaml, Diff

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
use super::key::{Author, El, Key, Run};
use super::list::{Identity, Lis, assigned, keeps, keyed, nested, unheld};
use super::map::Maps;
use super::mint::Hand;
use super::op::Op;
use super::router::Router;
use super::text::{Seg, Span, count};
use super::{Chosen, ChosenSet};

#[derive(Clone, Debug)]
pub struct Vertex<'a> {
    pub key: Span,
    pub item: &'a Item,
    pub parent: Option<ItemId>,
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
    static LOOKS: Cell<[u64; 3]> = const { Cell::new([0; 3]) };
}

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

const NODE: &[&str] = &["_id", "parent"];

#[cold]
#[optimize(size)]
#[inline(never)]
fn unentered() -> Error {
    Error::mismatch("a tree's node with no index entry")
}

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

/// docs/spec/fields/kinds.yaml, Diff; docs/spec/principles.yaml, Cost; docs/spec/fields/merge.yaml, Born
pub fn diff<'w>(
    view: &View<'_>,
    (written, declared): (&'w [Value], &Kind),
    (author, hand): (Author, Hand<'_>),
    counter: &mut i64,
    born: bool,
    news: &mut Vec<(ItemId, &'w Value)>,
) -> Result<Vec<Op>, Error> {
    diff_over(
        Viewed::new(view)?,
        view.router,
        (written, declared),
        ((author, hand), born),
        (counter, news),
    )
}

pub(super) trait Standings<'a> {
    type Entry: Copy;
    fn len(&self) -> usize;
    fn find(&self, id: &ItemId) -> Option<Self::Entry>;
    fn index(entry: Self::Entry) -> usize;
    fn stands(&mut self, entry: Self::Entry) -> Option<(u32, &'a Item)>;
    fn sits(&self, entry: Self::Entry, under: Under) -> bool;
    fn stays(&self, node: &Value, under: Under) -> Option<u32>;
    fn key(&self, place: u32) -> Option<Span>;
    fn drops(&self, marked: &Bits, ops: &mut Vec<Op>);
}

/// docs/spec/fields/kinds.yaml, Diff
pub(super) fn diff_over<'a, 'w, S: Standings<'a>>(
    mut view: S,
    router: &Router,
    (written, declared): (&'w [Value], &Kind),
    ((author, hand), born): ((Author, Hand<'_>), bool),
    (counter, news): (&mut i64, &mut Vec<(ItemId, &'w Value)>),
) -> Result<Vec<Op>, Error> {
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
        hand,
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

struct Matched {
    marked: Bits,
    dirty: Vec<(usize, Ends)>,
    sets: Result<Vec<Op>, Error>,
    kept: ChosenSet<ItemId>,
}

fn matched<'a, S: Standings<'a>>(
    order: &Order<'_>,
    view: &mut S,
    born: Option<Author>,
    declared: &Kind,
) -> Result<Matched, Error> {
    let mut marked = Bits::new(view.len());
    let mut kept = ChosenSet::default();
    let mut twice = None;
    let mut dirty = Vec::new();
    let mut sets = Ok(Vec::new());
    let mut walk = Walk::new(order, Array::default());
    while let Step::Node(_, node, parent) = walk.next() {
        let found = match super::fold::listed(node, &|_| true)? {
            None => None,
            Some(id) => {
                let found = view.find(&id);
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
                    if marked.set(S::index(found)) && twice.is_none() {
                        twice = Some(id);
                    }
                    Some((id, found, stood))
                }
            }
        };
        let slot = parent.map_or_default(|parent| parent + 1);
        let stays = found
            .filter(|(_, entry, _)| view.sits(*entry, walk.frame().under))
            .map(|(_, _, (place, _))| place);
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
        if let Some((_, _, (_, item))) = found
            && let Ok(out) = &mut sets
            && let Err(error) = assigned(item, node, (NODE, declared), out)
        {
            sets = Err(error);
        }
        walk.push(Array {
            under: found.map_or(Under::New, |(id, _, _)| Under::Held(id)),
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

#[cold]
#[optimize(size)]
#[inline(never)]
fn refused<'a, S: Standings<'a>>(
    written: &[Value],
    view: &mut S,
    born: Option<Author>,
    declared: &Kind,
) -> Option<Error> {
    let order = match crate::flat::preorder(written) {
        Ok(sorted) => Order::Sorted(sorted),
        Err(error) => return Some(error),
    };
    matched(&order, view, born, declared).err()
}

pub(super) fn named(node: &Value) -> Option<ItemId> {
    match node.get("_id") {
        Some(Value::String(named)) => ItemId::decode(named),
        _ => None,
    }
}

/// docs/spec/principles.yaml, Cost
fn arrays<'a, S: Standings<'a>>(
    order: &Order<'_>,
    view: &S,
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

#[derive(Clone, Copy)]
struct Member {
    slot: u32,
    at: u32,
    role: Role,
}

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

#[derive(Clone, Default)]
struct Gathered {
    seen: u32,
    prefix: u32,
    lead: Lead,
}

impl Gathered {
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

#[derive(Default)]
struct Array {
    under: Under,
    last: Option<u32>,
    stays: u32,
    dirty: Option<usize>,
}

#[derive(Clone, Copy, Default, PartialEq)]
pub(super) enum Under {
    #[default]
    Root,
    Held(ItemId),
    New,
}

type Held<'a> = (usize, &'a Placed);

/// docs/spec/principles.yaml, Cost
struct Viewed<'a> {
    chunks: &'a [&'a Chunk],
    router: &'a Router,
    maps: &'a Maps,
    entries: Entries<'a>,
    starts: Vec<usize>,
    known: Bits,
    standing: Bits,
    climb: Vec<usize>,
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

    fn chunk(&self, place: u32) -> Option<(&'a Chunk, usize)> {
        let place = usize::try_from(place).ok()?;
        let chunk = self
            .starts
            .partition_point(|start| *start <= place)
            .checked_sub(1)?;
        Some((self.chunks.get(chunk)?, place - self.starts.get(chunk)?))
    }
}

impl<'a> Standings<'a> for Viewed<'a> {
    type Entry = Held<'a>;

    fn len(&self) -> usize {
        self.entries.len()
    }

    fn find(&self, id: &ItemId) -> Option<Held<'a>> {
        self.entries.find(id)
    }

    fn index((entry, _): Held<'a>) -> usize {
        entry
    }

    fn sits(&self, (_, placed): Held<'a>, under: Under) -> bool {
        sits(placed, under)
    }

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

    fn stays(&self, node: &Value, under: Under) -> Option<u32> {
        let (_, placed) = self.entries.find(&named(node)?)?;
        sits(placed, under)
            .then(|| self.place(placed))
            .flatten()
            .map(|(place, _)| place)
    }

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
        let mut gone = Vec::with_capacity(dropped.len());
        while let Some(entry) = stack.pop() {
            if dropped.contains(&entry)
                && let Some(placed) = self.entries.get(entry)
            {
                gone.push(placed.id);
            }
            stack.extend(under(entry + 1).iter().rev().map(|node| node.2));
        }
        ops.extend(Op::drops(&gone));
    }
}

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

fn sits(placed: &Placed, under: Under) -> bool {
    let parent = parent(placed);
    match under {
        Under::Root => parent.is_none(),
        Under::Held(id) => parent == Some(id),
        Under::New => false,
    }
}

fn parent(placed: &Placed) -> Option<ItemId> {
    placed.node.as_ref().and_then(|node| node.parent)
}

struct Entries<'a> {
    ids: &'a [&'a Ids],
    starts: Vec<usize>,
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

enum Order<'a> {
    Written(&'a [Value]),
    Sorted(Vec<(&'a Value, Option<usize>)>),
}

impl<'a> Order<'a> {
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

enum Step<'a> {
    Node(usize, &'a Value, Option<usize>),
    End,
    Unordered,
}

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

    fn frame(&mut self) -> &mut F {
        match self.open.last_mut() {
            Some((_, frame)) => frame,
            None => &mut self.root,
        }
    }

    fn push(&mut self, frame: F) {
        self.open.push((self.next - 1, frame));
    }
}

struct Placer<'v, 'o, 'w, S> {
    view: &'v S,
    order: &'o Order<'w>,
    author: Author,
    hand: Hand<'v>,
    counter: &'v mut i64,
    router: &'v Router,
    declared: &'v Kind,
    ops: Vec<Op>,
    fresh: FxHashMap<usize, ItemId>,
    news: &'o mut Vec<(ItemId, &'w Value)>,
    kept: ChosenSet<ItemId>,
    stretch: Vec<(usize, Option<ItemId>)>,
    lis: Lis,
}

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

impl<'a, S: Standings<'a>> Placer<'_, '_, '_, S> {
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
        let made = self.hand.mint(
            left.map(|key| Key::char(&key.run, key.off)).as_ref(),
            right.map(|key| Key::char(&key.run, key.off)).as_ref(),
            stretch.len(),
            self.author,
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

fn stored(node: &Value, declared: &Kind) -> Result<Value, Error> {
    let mut value = super::list::stored(node, Identity::Id, declared)?;
    if let Value::Object(fields) = &mut value {
        for key in NODE {
            fields.remove(key);
        }
    }
    Ok(value)
}
