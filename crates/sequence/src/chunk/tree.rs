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

use super::codec::Chunk;
use super::items::{Ids, Item, ItemId};
use super::key::{Author, Key, Run};
use super::list::{assigned, increasing, keyed, unheld};
use super::mint::mint;
use super::op::Op;
use super::router::Router;
use super::text::{Span, count};

/// One node of a tree as it renders: its key, its item, its parent (none: a root) and its level
/// (a root's 1).
#[derive(Clone, Debug)]
pub struct Standing<'a> {
    pub key: Span,
    pub item: &'a Item,
    pub parent: Option<ItemId>,
    pub level: usize,
}

/// One node of a whole-tree write, in pre-order: the id it was read with (none for a new node),
/// its value without its children, and its parent's place in the write (none: a root).
#[derive(Clone, Debug, PartialEq)]
pub struct Written {
    pub id: Option<ItemId>,
    pub value: Value,
    pub parent: Option<usize>,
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
    for each in ids {
        for entry in &each.entries {
            let node = entry.node.as_ref().ok_or_else(unentered)?;
            parents.insert(entry.id, node.parent);
        }
    }
    let keyed = keyed(chunks);
    let mut children: FxHashMap<Option<ItemId>, Vec<usize>> = FxHashMap::default();
    for (at, (_, item)) in keyed.iter().enumerate() {
        let parent = parents.get(&item.id).ok_or_else(unentered)?;
        children.entry(*parent).or_default().push(at);
    }
    let mut out = Vec::with_capacity(keyed.len());
    let mut stack: Vec<(usize, usize)> = Vec::new();
    let push = |stack: &mut Vec<(usize, usize)>, parent: Option<ItemId>, level: usize| {
        if let Some(kids) = children.get(&parent) {
            stack.extend(kids.iter().rev().map(|at| (*at, level)));
        }
    };
    push(&mut stack, None, 1);
    while let Some((at, level)) = stack.pop() {
        let Some((key, item)) = keyed.get(at) else {
            continue;
        };
        out.push(Standing {
            key: key.clone(),
            item,
            parent: parents.get(&item.id).copied().flatten(),
            level,
        });
        push(&mut stack, Some(item.id), level + 1);
    }
    Ok(out)
}

/// Each written node's level, a root's 1: refused when a node comes before its parent, and past
/// `levels` as `limitExceeded` (docs/spec/runtime/limits/fields.yaml, Depth).
fn leveled(written: &[Written], levels: usize) -> Result<Vec<usize>, Error> {
    let mut out: Vec<usize> = Vec::with_capacity(written.len());
    for (at, each) in written.iter().enumerate() {
        let level = match each.parent {
            None => 1,
            Some(parent) if parent < at => out.get(parent).map_or(1, |level| level + 1),
            Some(_) => return Err(Error::invalid("a tree's node written before its parent")),
        };
        if level > levels {
            return Err(Error::limit(format!(
                "a tree written {level} levels deep, past its {levels}"
            )));
        }
        out.push(level);
    }
    Ok(out)
}

/// The ops that take the tree of `view` (in `router`'s keys) to `written`, minted under
/// `author`'s `counter`: each sibling array's moves and puts, the write's arrays in order, then
/// drops, then sets.
pub fn diff(
    view: &[Standing<'_>],
    written: &[Written],
    author: Author,
    counter: &mut i64,
    router: &Router,
    levels: usize,
) -> Result<Vec<Op>, Error> {
    leveled(written, levels)?;
    let mut at: FxHashMap<ItemId, usize> = FxHashMap::default();
    for (index, node) in view.iter().enumerate() {
        at.insert(node.item.id, index);
    }
    let mut matched: Vec<Option<usize>> = Vec::with_capacity(written.len());
    for each in written {
        matched.push(match each.id {
            None => None,
            Some(id) => Some(at.remove(&id).ok_or_else(|| unheld(&id))?),
        });
    }
    let mut arrays: Vec<Vec<usize>> = vec![Vec::new(); written.len() + 1];
    for (index, each) in written.iter().enumerate() {
        if let Some(array) = arrays.get_mut(each.parent.map_or_default(|parent| parent + 1)) {
            array.push(index);
        }
    }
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
        counter,
        router,
        ops: Vec::new(),
    };
    for (slot, array) in arrays.iter().enumerate() {
        let parent =
            match slot.checked_sub(1) {
                None => None,
                Some(index) => {
                    Some(placing.ids.get(index).copied().flatten().ok_or_else(|| {
                        Error::mismatch("a tree's parent placed before its children")
                    })?)
                }
            };
        placing.array(array, parent)?;
    }
    let mut ops = placing.ops;
    let mut held = vec![false; view.len()];
    for view_at in matched.iter().flatten() {
        if let Some(slot) = held.get_mut(*view_at) {
            *slot = true;
        }
    }
    let kept: FxHashMap<ItemId, bool> = view
        .iter()
        .zip(&held)
        .map(|(node, held)| (node.item.id, *held))
        .collect();
    for (node, held) in view.iter().zip(&held) {
        let parent_kept = node
            .parent
            .is_none_or(|parent| kept.get(&parent).copied().unwrap_or(false));
        if !held && parent_kept {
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
            assigned(node.item, &each.value, &mut ops)?;
        }
    }
    Ok(ops)
}

/// What a diff's placements read and mint: the view, the write, each written node's view node
/// and id, the writer's counter and the ops so far.
struct Placing<'a, 'v> {
    view: &'a [Standing<'v>],
    written: &'a [Written],
    matched: &'a [Option<usize>],
    ids: &'a mut [Option<ItemId>],
    author: Author,
    counter: &'a mut i64,
    router: &'a Router,
    ops: Vec<Op>,
}

impl Placing<'_, '_> {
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
        let stays: Vec<(usize, usize)> = array
            .iter()
            .enumerate()
            .filter_map(|(rank, index)| {
                self.standing(*index)
                    .filter(|(_, node)| node.parent == parent)
                    .map(|(at, _)| (rank, at))
            })
            .collect();
        let seq: Vec<usize> = stays.iter().map(|(_, at)| *at).collect();
        let mut kept = vec![false; array.len()];
        for index in increasing(&seq) {
            if let Some(slot) = stays.get(index).and_then(|(rank, _)| kept.get_mut(*rank)) {
                *slot = true;
            }
        }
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
                self.author,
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
            let value = self
                .written
                .get(index)
                .ok_or_else(|| Error::mismatch("a written node past the write"))?
                .value
                .clone();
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
