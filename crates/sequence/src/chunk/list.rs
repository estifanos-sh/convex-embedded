//! A list's value, the ops a whole-array write authors against a view, and its ids minted again
//! at a reset (build2.md §5, build3.md §8; docs/spec/fields/kinds.yaml, Diff and Values).
//!
//! The diff matches the written items to the view's, by `_id` for a list of objects and by value
//! and occurrence for a list of plain values, keeps one longest run of matched items standing in
//! their view order (O(n log n)), and moves only the others, so a write that moves one item
//! authors one move. Items the write leaves out are dropped, new ones put with ids minted under
//! the writer's counter, and each key a matched object item changed is set, by its bytes, one op a
//! key, by the object law a keyed map holds (`keyed.rs`; docs/spec/fields/kinds.yaml, Diff: other
//! keys as a map).

use rustc_hash::FxHashMap;
use value::{Value, Writer as Bytes};

use crate::Values;
use crate::error::Error;

use super::codec::Chunk;
use super::fold::Bound;
use super::items::{Ids, Index, Item, ItemId, Placed, Shelf};
use super::key::{Author, Inc, Key, Run};
use super::mint::mint;
use super::op::Op;
use super::router::Router;
use super::text::{Span, count};

/// How a write's items are matched to the view's.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Identity {
    /// By `_id` (docs/spec/fields/kinds.yaml, Opaque): an id the view does not hold, or one written
    /// twice, is refused.
    Id,
    /// By value and occurrence (docs/spec/fields/kinds.yaml, Values).
    Value,
}

/// One item of a whole-array write: the id it was read with, none for a new item, and the value
/// as written, an object item's `_id` beside its keys.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Written<'a> {
    pub id: Option<ItemId>,
    pub value: &'a Value,
}

/// A list's items in key order, each with its key, from its chunks in router order.
#[must_use]
pub fn keyed<'a>(chunks: &[&'a Chunk]) -> Vec<(Span, &'a Item)> {
    let mut out = Vec::with_capacity(
        chunks
            .iter()
            .filter_map(|chunk| chunk.items.as_ref())
            .map(|items| items.list.len())
            .sum(),
    );
    for chunk in chunks {
        let Some(items) = &chunk.items else {
            continue;
        };
        let mut list = items.list.iter();
        for seg in &chunk.text.segs {
            for at in 0..seg.len {
                if let Some(item) = list.next() {
                    let key = Span {
                        run: Run::clone(&seg.run),
                        off: seg.off + count(at),
                        len: 1,
                    };
                    out.push((key, item));
                }
            }
        }
    }
    out
}

/// A list's items in key order.
#[must_use]
pub fn render<'a>(chunks: &[&'a Chunk]) -> Vec<&'a Item> {
    chunks
        .iter()
        .filter_map(|chunk| chunk.items.as_ref())
        .flat_map(|items| items.list.iter())
        .collect()
}

/// The indices of `seq` in one longest strictly increasing subsequence, the leftmost tails.
pub(super) fn increasing(seq: &[usize]) -> Vec<usize> {
    let mut tails: Vec<usize> = Vec::new();
    let mut back: Vec<Option<usize>> = Vec::with_capacity(seq.len());
    for (index, value) in seq.iter().enumerate() {
        let at = tails.partition_point(|&tail| seq.get(tail).is_some_and(|tail| tail < value));
        back.push(
            at.checked_sub(1)
                .and_then(|before| tails.get(before).copied()),
        );
        if at == tails.len() {
            tails.push(index);
        } else if let Some(tail) = tails.get_mut(at) {
            *tail = index;
        }
    }
    let mut out = Vec::with_capacity(tails.len());
    let mut at = tails.last().copied();
    while let Some(index) = at {
        out.push(index);
        at = back.get(index).copied().flatten();
    }
    out.reverse();
    out
}

#[cold]
#[optimize(size)]
#[inline(never)]
pub(super) fn unheld(id: &ItemId) -> Error {
    Error::invalid(format!(
        "a write naming an _id its base does not hold, or twice ({})",
        id.counter
    ))
}

/// The view position each written item matches, none for a new one: a plain value by value and
/// occurrence, past the prefix and suffix the view and the write hold alike, which match in place
/// (docs/spec/fields/kinds.yaml, Values). Values compare where they stand, and only those between
/// the prefix and the suffix are digested, to be found by their digest.
fn matched(
    view: &[(Span, &Item)],
    written: &[Written<'_>],
    identity: Identity,
) -> Result<Vec<Option<usize>>, Error> {
    let mut out = Vec::with_capacity(written.len());
    match identity {
        Identity::Id => {
            let mut at: FxHashMap<ItemId, usize> = FxHashMap::default();
            at.reserve(view.len());
            for (index, (_, item)) in view.iter().enumerate() {
                at.insert(item.id, index);
            }
            for each in written {
                let Some(id) = each.id else {
                    out.push(None);
                    continue;
                };
                out.push(Some(at.remove(&id).ok_or_else(|| unheld(&id))?));
            }
        }
        Identity::Value => {
            let alike = |(held, wrote): (&(Span, &Item), &Written<'_>)| {
                Values::same(&held.1.value, wrote.value)
            };
            let prefix = view
                .iter()
                .zip(written)
                .take_while(|pair| alike(*pair))
                .count();
            let suffix = view
                .iter()
                .skip(prefix)
                .rev()
                .zip(written.iter().skip(prefix).rev())
                .take_while(|pair| alike(*pair))
                .count();
            let middle = view.get(prefix..view.len() - suffix).unwrap_or_default();
            let mut digests: Vec<([u8; 32], usize)> = middle
                .iter()
                .enumerate()
                .map(|(at, (_, item))| (Values::digest(&item.value), prefix + at))
                .collect();
            digests.sort_unstable();
            let mut taken = vec![0usize; digests.len()];
            for (index, each) in written.iter().enumerate() {
                out.push(if index < prefix {
                    Some(index)
                } else if index >= written.len() - suffix {
                    Some(index + view.len() - written.len())
                } else {
                    let digest = Values::digest(each.value);
                    let from = digests.partition_point(|(held, _)| *held < digest);
                    taken.get_mut(from).and_then(|taken| {
                        let (held, at) = digests.get(from + *taken)?;
                        (*held == digest).then(|| {
                            *taken += 1;
                            *at
                        })
                    })
                });
            }
        }
    }
    Ok(out)
}

/// A drop of every item of `view` no written item matched, in view order.
fn drops(view: &[(Span, &Item)], matched: &[Option<usize>]) -> Vec<Op> {
    let mut held = vec![false; view.len()];
    for view in matched.iter().flatten() {
        if let Some(slot) = held.get_mut(*view) {
            *slot = true;
        }
    }
    view.iter()
        .zip(&held)
        .filter(|(_, held)| !**held)
        .map(|((_, item), _)| Op::Drop { id: item.id })
        .collect()
}

/// The ops that take the list of `chunks` (a view, in `router`'s keys) to `written`, minted
/// under `author`'s `counter`: drops, then each stretch between two kept items as its moves and
/// one put, then sets.
pub fn diff(
    chunks: &[&Chunk],
    written: &[Written<'_>],
    identity: Identity,
    author: Author,
    counter: &mut i64,
    router: &Router,
) -> Result<Vec<Op>, Error> {
    let view = keyed(chunks);
    let matched = matched(&view, written, identity)?;
    let order: Vec<(usize, usize)> = matched
        .iter()
        .enumerate()
        .filter_map(|(at, view)| view.map(|view| (at, view)))
        .collect();
    let seq: Vec<usize> = order.iter().map(|(_, view)| *view).collect();
    let mut kept = vec![false; written.len()];
    for index in increasing(&seq) {
        if let Some(slot) = order.get(index).and_then(|(at, _)| kept.get_mut(*at)) {
            *slot = true;
        }
    }
    let mut ops = drops(&view, &matched);
    let item_at = |index: usize| {
        matched
            .get(index)
            .copied()
            .flatten()
            .and_then(|at| view.get(at))
    };
    let is_kept = |index: usize| kept.get(index).copied().unwrap_or(false);
    let mut left: Option<&Span> = None;
    let mut at = 0;
    while at < written.len() {
        if is_kept(at) {
            left = item_at(at).map(|(key, _)| key);
            at += 1;
            continue;
        }
        let end = (at..written.len())
            .find(|&index| is_kept(index))
            .unwrap_or(written.len());
        let right = item_at(end).map(|(key, _)| key);
        let made = mint(
            left.map(|key| Key::char(&key.run, key.off)).as_ref(),
            right.map(|key| Key::char(&key.run, key.off)).as_ref(),
            end - at,
            author,
            counter,
            router,
        )?;
        let mut spans: Vec<Span> = Vec::new();
        let mut values = Vec::new();
        for (step, index) in (at..end).enumerate() {
            let key = Span {
                run: Run::clone(&made.run),
                off: made.off + count(step),
                len: 1,
            };
            if let Some((_, item)) = item_at(index) {
                ops.push(Op::Move {
                    id: item.id,
                    span: key,
                });
                continue;
            }
            match spans.last_mut() {
                Some(last) if last.off + count(last.len) == key.off => last.len += 1,
                _ => spans.push(key),
            }
            if let Some(each) = written.get(index) {
                values.push(stored(each.value, identity)?);
            }
        }
        if !values.is_empty() {
            let items = values
                .into_iter()
                .map(|value| {
                    let id = ItemId {
                        author,
                        counter: *counter,
                    };
                    *counter += 1;
                    Item { id, value }
                })
                .collect();
            ops.push(Op::Put { spans, items });
        }
        at = end;
    }
    if identity == Identity::Id {
        for (index, each) in written.iter().enumerate() {
            if let Some((_, item)) = item_at(index) {
                assigned(item, each.value, &mut ops)?;
            }
        }
    }
    Ok(ops)
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unobject() -> Error {
    Error::invalid("a list item matched by _id that is not an object")
}

/// A written item as the list holds it: a plain value whole, an object without its `_id`.
fn stored(value: &Value, identity: Identity) -> Result<Value, Error> {
    match (identity, value) {
        (Identity::Value, _) => Ok(value.clone()),
        (Identity::Id, Value::Object(fields)) => {
            let mut fields = fields.clone();
            fields.remove("_id");
            Ok(Value::Object(fields))
        }
        (Identity::Id, _) => Err(unobject()),
    }
}

/// A set of each key `now` changed on `item`, by the object law of a map that declares no key
/// (`keyed.rs`): assigned when its bytes changed, unset when `now` lacks it, in key order. `now`'s
/// `_id` is the item's identity, not a key of it.
pub(super) fn assigned(item: &Item, now: &Value, ops: &mut Vec<Op>) -> Result<(), Error> {
    let (Value::Object(was), Value::Object(now)) = (&item.value, now) else {
        return if Values::same(&item.value, now) {
            Ok(())
        } else {
            Err(unobject())
        };
    };
    let mut was = was.iter().peekable();
    let mut now = now.iter().filter(|(key, _)| *key != "_id").peekable();
    loop {
        let (key, value) = match (was.peek().copied(), now.peek().copied()) {
            (None, None) => break,
            (Some((held, old)), Some((key, new))) if held == key => {
                was.next();
                now.next();
                if Values::same(old, new) {
                    continue;
                }
                (key, Some(new.clone()))
            }
            (Some((held, _)), Some((key, _))) if held < key => {
                was.next();
                (held, None)
            }
            (Some((held, _)), None) => {
                was.next();
                (held, None)
            }
            (_, Some((key, new))) => {
                now.next();
                (key, Some(new.clone()))
            }
        };
        ops.push(Op::Set {
            id: item.id,
            key: key.to_owned(),
            value,
        });
    }
    Ok(())
}

/// A reset's ids (docs/spec/sync/reset.md, Ids): every item of `chunks` (in router order) takes a
/// new id under `author`, past its `counter` and past every id `author` minted before, in key
/// order, keeping its key and value, and the id index is built again from nothing in one pass, its
/// chunks filled to `bound` in id order and numbered from `next`. Answers the index and its chunks.
pub fn remint(
    chunks: &mut [Chunk],
    author: Author,
    counter: &mut i64,
    bound: &Bound,
    next: &mut Inc,
    version: u32,
) -> Result<(Index, Vec<Ids>), Error> {
    for chunk in chunks.iter() {
        for item in &chunk.items.as_ref().ok_or_else(itemless)?.list {
            if item.id.author == author {
                *counter = (*counter).max(item.id.counter.saturating_add(1));
            }
        }
    }
    let mut entries = Vec::new();
    for chunk in chunks.iter_mut() {
        let items = chunk.items.as_mut().ok_or_else(itemless)?;
        let mut list = std::mem::take(&mut items.list).into_iter();
        let mut minted = Vec::with_capacity(chunk.text.chars());
        for seg in &chunk.text.segs {
            for at in 0..seg.len {
                let mut item = list.next().ok_or_else(unitemed)?;
                item.id = ItemId {
                    author,
                    counter: *counter,
                };
                *counter += 1;
                entries.push(Placed {
                    id: item.id,
                    run: Run::clone(&seg.run),
                    off: seg.off + count(at),
                    node: None,
                    floor: None,
                });
                minted.push(item);
            }
        }
        if list.next().is_some() {
            return Err(unitemed());
        }
        items.list = minted.into();
    }
    let empty = ItemId {
        author,
        counter: *counter,
    };
    index(entries, bound, next, version, empty)
}

/// An id index built from nothing in one pass from `entries` in id order, its chunks filled to
/// `bound` and numbered from `next`; `empty` is the least id of its one chunk when there are none.
pub fn index(
    entries: Vec<Placed>,
    bound: &Bound,
    next: &mut Inc,
    version: u32,
    empty: ItemId,
) -> Result<(Index, Vec<Ids>), Error> {
    let mut built = Built::default();
    for placed in entries {
        built.place(placed, bound, next, version)?;
    }
    built.close(empty, next, version);
    Ok((Index::new(built.shelves), built.ids))
}

/// A reset's id index as it is built: the chunks closed so far and the entries of the one open.
#[derive(Default)]
struct Built {
    shelves: Vec<Shelf>,
    ids: Vec<Ids>,
    entries: Vec<Placed>,
    bytes: usize,
}

impl Built {
    /// `placed` after every entry before it, in a new chunk when the open one would pass `bound`.
    /// Its bytes count the tree flag and the empty kept section, a byte each, beside the entries.
    fn place(
        &mut self,
        placed: Placed,
        bound: &Bound,
        next: &mut Inc,
        version: u32,
    ) -> Result<(), Error> {
        let mut size = spelled(&placed, self.entries.last())?;
        let count = u64::try_from(self.entries.len() + 1).unwrap_or(u64::MAX);
        if !self.entries.is_empty() && 2 + Bytes::width(count) + self.bytes + size > bound.bytes {
            self.close(placed.id, next, version);
            size = spelled(&placed, None)?;
        }
        self.bytes += size;
        self.entries.push(placed);
        Ok(())
    }

    /// The open chunk closed; `empty` is its least id when it holds none.
    fn close(&mut self, empty: ItemId, next: &mut Inc, version: u32) {
        *next += 1;
        let entries = std::mem::take(&mut self.entries);
        self.bytes = 0;
        self.shelves.push(Shelf {
            number: *next,
            first: entries.first().map_or(empty, |placed| placed.id),
            version,
            entries: u32::try_from(entries.len()).unwrap_or(u32::MAX),
        });
        self.ids.push(Ids::new(*next, entries));
    }
}

fn spelled(placed: &Placed, prev: Option<&Placed>) -> Result<usize, Error> {
    let mut out = Bytes::measure();
    placed.write(&mut out, prev)?;
    Ok(out.size())
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn itemless() -> Error {
    Error::mismatch("a reset's ids for a chunk that holds no items")
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unitemed() -> Error {
    Error::mismatch("a chunk's items apart from its keys")
}
