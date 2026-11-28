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

use rustc_hash::FxHashMap;
use value::Value;

use crate::error::Error;
use crate::flat::{group, grouped};

use super::codec::Chunk;
use super::items::{Ids, Item, ItemId};
use super::key::{Author, Key, Run, Tie};
use super::list::{Lis, assigned, keyed, unheld};
use super::mint::mint;
use super::op::Op;
use super::router::Router;
use super::text::{Span, count};

/// One node of a tree as it renders: its key, its item and its parent (none: a root).
#[derive(Clone, Debug)]
pub struct Standing<'a> {
    pub key: Span,
    pub item: &'a Item,
    pub parent: Option<ItemId>,
}

/// One node of a whole-tree write, in pre-order: the id it was read with (none for a new node),
/// the node as written, whose `_id` and `parent` are its place and no keys of it ([`NODE`]), and
/// its parent's place in the write (none: a root).
#[derive(Clone, Debug, PartialEq)]
pub struct Written<'a> {
    pub id: Option<ItemId>,
    pub value: &'a Value,
    pub parent: Option<usize>,
}

/// The keys of a written node that place it rather than hold its value.
const NODE: &[&str] = &["_id", "parent"];

/// The view's nodes by id, each at its place in the view: what a write's nodes are matched
/// through.
#[must_use]
pub fn placed(view: &[Standing<'_>]) -> FxHashMap<ItemId, usize> {
    let mut at = FxHashMap::default();
    at.reserve(view.len());
    for (index, node) in view.iter().enumerate() {
        at.insert(node.item.id, index);
    }
    at
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unentered() -> Error {
    Error::mismatch("a tree's node with no index entry")
}

/// A tree's standing nodes in pre-order, siblings in key order, from its chunks in router order
/// and its index chunks. A node an ancestor of which holds no entry is retracted, and renders
/// nowhere.
pub fn render<'a>(chunks: &[&'a Chunk], ids: &[&Ids]) -> Result<Vec<Standing<'a>>, Error> {
    let mut parents: FxHashMap<ItemId, Option<ItemId>> = FxHashMap::default();
    parents.reserve(ids.iter().map(|each| each.entries.len()).sum());
    for each in ids {
        for entry in &each.entries {
            let node = entry.node.as_ref().ok_or_else(unentered)?;
            parents.insert(entry.id, node.parent);
        }
    }
    let keyed = keyed(chunks);
    let mut at: FxHashMap<ItemId, usize> = FxHashMap::default();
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
        out.push(Standing {
            key: key.clone(),
            item,
            parent: parents.get(&item.id).copied().flatten(),
        });
        stack.extend(group(&places, &starts, index).iter().rev());
    }
    Ok(out)
}

/// The ops that take the tree of `view` (in `router`'s keys, its nodes by id as [`placed`] holds
/// them) to `written`, minted under `author`'s `counter`, its keys carrying the author's writer's
/// tie: each sibling array's moves and puts, the
/// write's arrays in order, then drops, then sets.
#[expect(
    clippy::implicit_hasher,
    reason = "the map [`placed`] builds, under the one hasher the crate keys ids by"
)]
pub fn diff(
    view: &[Standing<'_>],
    at: &FxHashMap<ItemId, usize>,
    written: &[Written<'_>],
    (author, tie): (Author, Tie),
    counter: &mut i64,
    router: &Router,
) -> Result<Vec<Op>, Error> {
    let mut held = vec![false; view.len()];
    let mut matched: Vec<Option<usize>> = Vec::with_capacity(written.len());
    for each in written {
        matched.push(match each.id {
            None => None,
            Some(id) => {
                let index = at.get(&id).copied().ok_or_else(|| unheld(&id))?;
                let taken = held.get_mut(index).ok_or_else(|| unheld(&id))?;
                if *taken {
                    return Err(unheld(&id));
                }
                *taken = true;
                Some(index)
            }
        });
    }
    let parents: Vec<usize> = written
        .iter()
        .map(|each| each.parent.map_or_default(|parent| parent + 1))
        .collect();
    let (places, starts) = grouped(&parents, written.len() + 1);
    let mut ids: Vec<Option<ItemId>> = matched
        .iter()
        .map(|view_at| view_at.and_then(|at| view.get(at)).map(|node| node.item.id))
        .collect();
    let mut placing = Placing {
        view,
        written,
        matched: &matched,
        ids: &mut ids,
        author,
        tie,
        counter,
        router,
        ops: Vec::new(),
        stays: Vec::new(),
        seq: Vec::new(),
        kept: Vec::new(),
        lis: Lis::default(),
    };
    for slot in 0..=written.len() {
        let parent =
            match slot.checked_sub(1) {
                None => None,
                Some(index) => {
                    Some(placing.ids.get(index).copied().flatten().ok_or_else(|| {
                        Error::mismatch("a tree's parent placed before its children")
                    })?)
                }
            };
        placing.array(group(&places, &starts, slot), parent)?;
    }
    let mut ops = placing.ops;
    for (node, held_here) in view.iter().zip(&held) {
        let parent_kept = node.parent.is_none_or(|parent| {
            at.get(&parent)
                .and_then(|index| held.get(*index))
                .copied()
                .unwrap_or(false)
        });
        if !held_here && parent_kept {
            ops.push(Op::Drop { id: node.item.id });
        }
    }
    for (index, each) in written.iter().enumerate() {
        if let Some(node) = matched
            .get(index)
            .copied()
            .flatten()
            .and_then(|at| view.get(at))
        {
            assigned(node.item, each.value, NODE, &mut ops)?;
        }
    }
    Ok(ops)
}

/// What a diff's placements read and mint: the view, the write, each written node's view node
/// and id, the writer's counter and the ops so far.
struct Placing<'a, 'v, 'w> {
    view: &'a [Standing<'v>],
    written: &'a [Written<'w>],
    matched: &'a [Option<usize>],
    ids: &'a mut [Option<ItemId>],
    author: Author,
    tie: Tie,
    counter: &'a mut i64,
    router: &'a Router,
    ops: Vec<Op>,
    /// Each array's scratch, kept from one array to the next so the arrays allocate once.
    stays: Vec<(usize, usize)>,
    seq: Vec<usize>,
    kept: Vec<bool>,
    lis: Lis,
}

impl Placing<'_, '_, '_> {
    /// The view node a written node matched, and its place in the view.
    fn standing(&self, index: usize) -> Option<(usize, &Standing<'_>)> {
        self.matched
            .get(index)
            .copied()
            .flatten()
            .and_then(|at| self.view.get(at).map(|node| (at, node)))
    }

    /// One sibling array of the write, under `parent`: its nodes that kept their parent and stand
    /// in one longest run of their view order keep their keys; every other one is moved there or
    /// put, each stretch between two kept nodes minted between their keys.
    fn array(&mut self, array: &[usize], parent: Option<ItemId>) -> Result<(), Error> {
        let mut stays = std::mem::take(&mut self.stays);
        stays.clear();
        stays.extend(array.iter().enumerate().filter_map(|(rank, index)| {
            self.standing(*index)
                .filter(|(_, node)| node.parent == parent)
                .map(|(at, _)| (rank, at))
        }));
        let mut seq = std::mem::take(&mut self.seq);
        seq.clear();
        seq.extend(stays.iter().map(|(_, at)| *at));
        let mut kept = std::mem::take(&mut self.kept);
        kept.clear();
        kept.resize(array.len(), false);
        for index in self.lis.increasing(&seq) {
            if let Some(slot) = stays.get(*index).and_then(|(rank, _)| kept.get_mut(*rank)) {
                *slot = true;
            }
        }
        let placed = self.place(array, parent, &kept);
        (self.stays, self.seq, self.kept) = (stays, seq, kept);
        placed
    }

    /// Array `array`'s stretches between the nodes `kept` names, each minted between their keys.
    fn place(
        &mut self,
        array: &[usize],
        parent: Option<ItemId>,
        kept: &[bool],
    ) -> Result<(), Error> {
        let is_kept = |rank: usize| kept.get(rank).copied().unwrap_or(false);
        let key_at = |placing: &Self, rank: usize| {
            array
                .get(rank)
                .and_then(|index| placing.standing(*index))
                .map(|(_, node)| node.key.clone())
        };
        let mut left: Option<Span> = None;
        let mut rank = 0;
        while rank < array.len() {
            if is_kept(rank) {
                left = key_at(self, rank);
                rank += 1;
                continue;
            }
            let end = (rank..array.len())
                .find(|&rank| is_kept(rank))
                .unwrap_or(array.len());
            let right = key_at(self, end);
            let made = mint(
                left.as_ref()
                    .map(|key| Key::char(&key.run, key.off))
                    .as_ref(),
                right
                    .as_ref()
                    .map(|key| Key::char(&key.run, key.off))
                    .as_ref(),
                end - rank,
                (self.author, self.tie),
                self.counter,
                self.router,
            )?;
            let stretch = array
                .get(rank..end)
                .ok_or_else(|| Error::mismatch("a stretch within its array"))?;
            self.stretch(stretch, parent, &made.run, made.off)?;
            rank = end;
        }
        Ok(())
    }

    /// The nodes of one stretch at the keys minted for it from `off`: each matched node moved,
    /// the new ones put in one nest.
    fn stretch(
        &mut self,
        stretch: &[usize],
        parent: Option<ItemId>,
        run: &Run,
        off: i64,
    ) -> Result<(), Error> {
        let mut spans: Vec<Span> = Vec::new();
        let mut fresh = Vec::new();
        for (step, index) in stretch.iter().enumerate() {
            let key = Span {
                run: Run::clone(run),
                off: off + count(step),
                len: 1,
            };
            if let Some(id) = self.standing(*index).map(|(_, node)| node.item.id) {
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
            fresh.push(*index);
        }
        if fresh.is_empty() {
            return Ok(());
        }
        let mut items = Vec::with_capacity(fresh.len());
        for index in fresh {
            let id = ItemId {
                author: self.author,
                counter: *self.counter,
            };
            *self.counter += 1;
            if let Some(slot) = self.ids.get_mut(index) {
                *slot = Some(id);
            }
            let value = stored(
                self.written
                    .get(index)
                    .ok_or_else(|| Error::mismatch("a written node past the write"))?
                    .value,
            );
            items.push(Item { id, value });
        }
        self.ops.push(Op::Nest {
            parent,
            spans,
            items,
        });
        Ok(())
    }
}

/// A new node as the tree holds it: as written, without the keys that place it.
fn stored(node: &Value) -> Value {
    let mut value = node.clone();
    if let Value::Object(fields) = &mut value {
        for key in NODE {
            fields.remove(key);
        }
    }
    value
}
