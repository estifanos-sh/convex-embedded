//! docs/spec/fields/kinds.yaml, Diff

use value::{Object, Value, Writer as Bytes};

use crate::Values;
use crate::error::Error;
use crate::schema::Kind;

use super::codec::Chunk;
use super::fold::Bound;
use super::items::{Ids, Index, Item, ItemId, Placed, Shelf};
use super::key::{Author, Inc, Key, Run, Who};
use super::keyed::Slots;
use super::mint::Hand;
use super::op::Op;
use super::router::Router;
use super::text::{Span, count};
use super::{Chosen, ChosenSet};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Identity {
    /// docs/spec/fields/kinds.yaml, Opaque
    Id,
    /// docs/spec/fields/kinds.yaml, Values
    Value,
}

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

#[must_use]
pub fn render<'a>(chunks: &[&'a Chunk]) -> Vec<&'a Item> {
    chunks
        .iter()
        .filter_map(|chunk| chunk.items.as_ref())
        .flat_map(|items| items.list.iter())
        .collect()
}

pub fn forward<'a>(
    chunks: &[&'a Chunk],
    mut start: usize,
) -> impl Iterator<Item = (Span, &'a Item)> {
    chunks
        .iter()
        .copied()
        .filter_map(|chunk| chunk.items.as_ref().map(|items| (chunk, items)))
        .flat_map(move |(chunk, items)| {
            let paired = chunk.text.chars().min(items.list.len());
            let skip = start.min(paired);
            start -= skip;
            let segs = &chunk.text.segs;
            let sought = (skip < paired).then(|| segs.seek(skip)).flatten();
            let (from, mut first) = sought.map_or_else(
                || (segs.len(), segs.chars()),
                |(from, _, first)| (from, first),
            );
            segs.range(from..segs.len())
                .flat_map(move |seg| {
                    let base = first;
                    first += seg.len;
                    (skip.saturating_sub(base).min(seg.len)..seg.len).map(move |at| Span {
                        run: Run::clone(&seg.run),
                        off: seg.off + count(at),
                        len: 1,
                    })
                })
                .zip(items.list.range(skip..paired))
        })
}

fn backward<'a>(chunks: &[&'a Chunk]) -> impl Iterator<Item = (Span, &'a Item)> {
    chunks
        .iter()
        .copied()
        .rev()
        .filter_map(|chunk| chunk.items.as_ref().map(|items| (chunk, items)))
        .flat_map(|(chunk, items)| {
            let paired = chunk.text.chars().min(items.list.len());
            let mut end = chunk.text.chars();
            chunk
                .text
                .segs
                .iter()
                .rev()
                .flat_map(move |seg| {
                    end -= seg.len;
                    let from = end;
                    (0..seg.len)
                        .rev()
                        .filter(move |at| from + at < paired)
                        .map(move |at| Span {
                            run: Run::clone(&seg.run),
                            off: seg.off + count(at),
                            len: 1,
                        })
                })
                .zip(items.list.iter().rev().skip(items.list.len() - paired))
        })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Named {
    New,
    Id(ItemId),
    Unread,
}

fn named(written: &Value) -> Named {
    let Value::Object(fields) = written else {
        return Named::Unread;
    };
    match fields.get("_id") {
        None => Named::New,
        Some(Value::String(named)) => ItemId::decode(named).map_or(Named::Unread, Named::Id),
        Some(_) => Named::Unread,
    }
}

fn alike(item: &Item, each: &Value, identity: Identity) -> bool {
    match identity {
        Identity::Value => Values::same(&item.value, each),
        Identity::Id => named(each) == Named::Id(item.id),
    }
}

#[derive(Default)]
pub(super) struct Lis {
    tails: Vec<usize>,
    back: Vec<Option<usize>>,
    out: Vec<usize>,
}

impl Lis {
    pub(super) fn increasing(&mut self, seq: &[usize]) -> &[usize] {
        let Self { tails, back, out } = self;
        tails.clear();
        back.clear();
        out.clear();
        back.reserve(seq.len());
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
        out.reserve(tails.len());
        let mut at = tails.last().copied();
        while let Some(index) = at {
            out.push(index);
            at = back.get(index).copied().flatten();
        }
        out.reverse();
        out
    }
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

/// docs/spec/fields/kinds.yaml, Values
fn matched(
    view: &[(Span, &Item)],
    written: &[Value],
    identity: Identity,
    born: Option<Author>,
) -> Option<Vec<Option<usize>>> {
    let mut out = Vec::with_capacity(written.len());
    match identity {
        Identity::Id => {
            let mut at: Chosen<ItemId, Option<usize>> = Chosen::default();
            at.reserve(view.len());
            for (index, (_, item)) in view.iter().enumerate() {
                at.insert(item.id, Some(index));
            }
            let mut fresh = ChosenSet::default();
            for each in written {
                out.push(match named(each) {
                    Named::New => None,
                    Named::Id(id) => match at.get_mut(&id) {
                        Some(slot @ Some(_)) => slot.take(),
                        None if born.is_some_and(|author| keeps(id, author))
                            && fresh.insert(id) =>
                        {
                            None
                        }
                        Some(_) | None => return None,
                    },
                    Named::Unread => return None,
                });
            }
        }
        Identity::Value => {
            let mut digests: Vec<([u8; 32], usize)> = view
                .iter()
                .enumerate()
                .map(|(at, (_, item))| (Values::digest(&item.value), at))
                .collect();
            digests.sort_unstable();
            let mut taken = vec![0usize; digests.len()];
            for each in written {
                let digest = Values::digest(each);
                let from = digests.partition_point(|(held, _)| *held < digest);
                out.push(taken.get_mut(from).and_then(|taken| {
                    let (held, at) = digests.get(from + *taken)?;
                    (*held == digest).then(|| {
                        *taken += 1;
                        *at
                    })
                }));
            }
        }
    }
    Some(out)
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn refused(chunks: &[&Chunk], written: &[Value]) -> Error {
    let ids: ChosenSet<ItemId> = forward(chunks, 0).map(|(_, item)| item.id).collect();
    let mut named = Vec::with_capacity(written.len());
    for each in written {
        match super::fold::listed(each, &|id| ids.contains(id)) {
            Err(error) => return error,
            Ok(id) => named.push(id),
        }
    }
    let mut seen = ChosenSet::default();
    if let Some(id) = named.into_iter().flatten().find(|id| !seen.insert(*id)) {
        return unheld(&id);
    }
    Error::mismatch("a write of objects its match refused that a whole-field match takes")
}

fn drops(view: &[(Span, &Item)], matched: &[Option<usize>]) -> Vec<Op> {
    let mut held = vec![false; view.len()];
    for view in matched.iter().flatten() {
        if let Some(slot) = held.get_mut(*view) {
            *slot = true;
        }
    }
    let gone: Vec<ItemId> = view
        .iter()
        .zip(&held)
        .filter(|(_, held)| !**held)
        .map(|((_, item), _)| item.id)
        .collect();
    Op::drops(&gone).collect()
}

struct Ends {
    held: usize,
    prefix: usize,
    suffix: usize,
    left: Option<Span>,
    right: Option<Span>,
}

fn ends(chunks: &[&Chunk], written: &[Value], identity: Identity) -> Ends {
    let held: usize = chunks
        .iter()
        .filter_map(|chunk| {
            chunk
                .items
                .as_ref()
                .map(|items| chunk.text.chars().min(items.list.len()))
        })
        .sum();
    let (mut prefix, mut left) = (0, None);
    for ((key, item), each) in forward(chunks, 0).zip(written) {
        if !alike(item, each, identity) {
            break;
        }
        prefix += 1;
        left = Some(key);
    }
    let (mut suffix, mut right) = (0, None);
    for ((key, item), each) in backward(chunks)
        .zip(written.iter().rev())
        .take(held.min(written.len()) - prefix)
    {
        if !alike(item, each, identity) {
            break;
        }
        suffix += 1;
        right = Some(key);
    }
    Ends {
        held,
        prefix,
        suffix,
        left,
        right,
    }
}

fn kept(matched: &[Option<usize>]) -> Vec<bool> {
    let order: Vec<(usize, usize)> = matched
        .iter()
        .enumerate()
        .filter_map(|(at, view)| view.map(|view| (at, view)))
        .collect();
    let seq: Vec<usize> = order.iter().map(|(_, view)| *view).collect();
    let mut kept = vec![false; matched.len()];
    for index in Lis::default().increasing(&seq) {
        if let Some(slot) = order.get(*index).and_then(|(at, _)| kept.get_mut(*at)) {
            *slot = true;
        }
    }
    kept
}

fn minted(values: Vec<(Value, Option<ItemId>)>, author: Author, counter: &mut i64) -> Vec<Item> {
    values
        .into_iter()
        .map(|(value, kept)| {
            let id = kept.unwrap_or_else(|| {
                let id = ItemId {
                    author,
                    counter: *counter,
                };
                *counter += 1;
                id
            });
            Item::new(id, value)
        })
        .collect()
}

/// docs/spec/fields/merge.yaml, Born
pub(super) fn keeps(id: ItemId, author: Author) -> bool {
    matches!(
        (id.author.who(), author.who()),
        (Who::Index(at), Who::Index(past)) if at < past && at < super::fold::DICTIONARY
    )
}

/// docs/spec/principles.yaml, Cost; docs/spec/fields/merge.yaml, Born
#[expect(
    clippy::too_many_lines,
    reason = "one walk of the middle's stretches, each read where it stands"
)]
pub fn diff<'w>(
    chunks: &[&Chunk],
    written: &'w [Value],
    (identity, declared): (Identity, &Kind),
    (author, hand): (Author, Hand<'_>),
    counter: &mut i64,
    router: &Router,
    (born, news): (bool, &mut Vec<(ItemId, &'w Value)>),
) -> Result<Vec<Op>, Error> {
    let ends = ends(chunks, written, identity);
    let middle = written
        .get(ends.prefix..written.len() - ends.suffix)
        .unwrap_or_default();
    let len = ends.held - ends.prefix - ends.suffix;
    if let Some(turn) = rotation(chunks, middle, ends.prefix, len, identity) {
        return turned(
            chunks,
            written,
            (turn, declared),
            ends,
            (author, hand),
            counter,
            router,
        );
    }
    let Ends {
        held,
        prefix,
        suffix,
        left,
        right,
    } = ends;
    let view: Vec<(Span, &Item)> = forward(chunks, prefix)
        .take(held - prefix - suffix)
        .collect();
    let matched = matched(&view, middle, identity, born.then_some(author))
        .ok_or_else(|| refused(chunks, written))?;
    let kept = kept(&matched);
    let mut ops = drops(&view, &matched);
    let item_at = |index: usize| {
        matched
            .get(index)
            .copied()
            .flatten()
            .and_then(|at| view.get(at))
    };
    let is_kept = |index: usize| kept.get(index).copied().unwrap_or(false);
    let mut left: Option<&Span> = left.as_ref();
    let mut at = 0;
    while at < middle.len() {
        if is_kept(at) {
            left = item_at(at).map(|(key, _)| key);
            at += 1;
            continue;
        }
        let end = (at..middle.len())
            .find(|&index| is_kept(index))
            .unwrap_or(middle.len());
        let right = item_at(end).map(|(key, _)| key).or(right.as_ref());
        let made = hand.mint(
            left.map(|key| Key::char(&key.run, key.off)).as_ref(),
            right.map(|key| Key::char(&key.run, key.off)).as_ref(),
            end - at,
            author,
            counter,
            router,
        )?;
        let mut spans: Vec<Span> = Vec::new();
        let mut values = Vec::new();
        let mut fresh = Vec::new();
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
            if let Some(each) = middle.get(index) {
                let kept = match named(each) {
                    Named::Id(id) if born && keeps(id, author) => Some(id),
                    _ => None,
                };
                values.push((stored(each, identity, declared)?, kept));
                fresh.push(each);
            }
        }
        put(
            spans,
            values,
            (&fresh, declared),
            (author, counter),
            (&mut ops, &mut *news),
        )?;
        at = end;
    }
    if identity == Identity::Id {
        let mut matched = middle
            .iter()
            .enumerate()
            .filter_map(|(index, each)| item_at(index).map(|(_, item)| (*item, each)));
        let ends = (prefix, held - suffix, suffix);
        sets(chunks, written, ends, &mut matched, declared, &mut ops)?;
    }
    Ok(ops)
}

/// docs/spec/fields/merge.yaml, Holds
fn put<'w>(
    spans: Vec<Span>,
    values: Vec<(Value, Option<ItemId>)>,
    (written, declared): (&[&'w Value], &Kind),
    (author, counter): (Author, &mut i64),
    (ops, news): (&mut Vec<Op>, &mut Vec<(ItemId, &'w Value)>),
) -> Result<(), Error> {
    if values.is_empty() {
        return Ok(());
    }
    let items = minted(values, author, counter);
    let mut keyed = Vec::new();
    for (item, each) in items.iter().zip(written) {
        nested(item.id, None, declared, each, &mut keyed)?;
        news.push((item.id, *each));
    }
    ops.push(Op::Put { spans, items });
    ops.append(&mut keyed);
    Ok(())
}

fn sets<'a>(
    chunks: &[&'a Chunk],
    written: &[Value],
    (prefix, tail, suffix): (usize, usize, usize),
    matched: &mut dyn Iterator<Item = (&'a Item, &Value)>,
    declared: &Kind,
    ops: &mut Vec<Op>,
) -> Result<(), Error> {
    for ((_, item), each) in forward(chunks, 0).zip(written).take(prefix) {
        assigned(item, each, (LISTED, declared), ops)?;
    }
    for (item, each) in matched {
        assigned(item, each, (LISTED, declared), ops)?;
    }
    let last = written.get(written.len() - suffix..).unwrap_or_default();
    for ((_, item), each) in forward(chunks, tail).zip(last) {
        assigned(item, each, (LISTED, declared), ops)?;
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum Rotation {
    Front,
    Back,
}

fn rotation(
    chunks: &[&Chunk],
    middle: &[Value],
    from: usize,
    len: usize,
    identity: Identity,
) -> Option<Rotation> {
    if identity != Identity::Id || len < 2 || middle.len() != len {
        return None;
    }
    let (first, last) = (middle.first()?, middle.last()?);
    let rest = |skip: usize, written: &[Value]| {
        forward(chunks, from + skip)
            .zip(written)
            .all(|((_, item), each)| alike(item, each, identity))
    };
    let (_, moved) = forward(chunks, from + len - 1).next()?;
    if alike(moved, first, identity) && rest(0, middle.get(1..)?) {
        return Some(Rotation::Front);
    }
    let (_, moved) = forward(chunks, from).next()?;
    if alike(moved, last, identity) && rest(1, middle.get(..len - 1)?) {
        return Some(Rotation::Back);
    }
    None
}

fn turned(
    chunks: &[&Chunk],
    written: &[Value],
    (turn, declared): (Rotation, &Kind),
    ends: Ends,
    (author, hand): (Author, Hand<'_>),
    counter: &mut i64,
    router: &Router,
) -> Result<Vec<Op>, Error> {
    let Ends {
        held,
        prefix,
        suffix,
        left,
        right,
    } = ends;
    let len = held - prefix - suffix;
    let first = forward(chunks, prefix).next().ok_or_else(unturned)?;
    let last = forward(chunks, prefix + len - 1)
        .next()
        .ok_or_else(unturned)?;
    let (moved, low, high) = match turn {
        Rotation::Front => (last.1, left.as_ref(), Some(&first.0)),
        Rotation::Back => (first.1, Some(&last.0), right.as_ref()),
    };
    let made = hand.mint(
        low.map(|key| Key::char(&key.run, key.off)).as_ref(),
        high.map(|key| Key::char(&key.run, key.off)).as_ref(),
        1,
        author,
        counter,
        router,
    )?;
    let mut ops = vec![Op::Move {
        id: moved.id,
        span: Span {
            run: Run::clone(&made.run),
            off: made.off,
            len: 1,
        },
    }];
    let middle = written
        .get(prefix..written.len() - suffix)
        .unwrap_or_default();
    for ((_, item), each) in forward(chunks, 0).zip(written).take(prefix) {
        assigned(item, each, (LISTED, declared), &mut ops)?;
    }
    match turn {
        Rotation::Front => {
            if let Some(each) = middle.first() {
                assigned(moved, each, (LISTED, declared), &mut ops)?;
            }
            let rest = middle.get(1..).unwrap_or_default();
            for ((_, item), each) in forward(chunks, prefix).zip(rest) {
                assigned(item, each, (LISTED, declared), &mut ops)?;
            }
        }
        Rotation::Back => {
            let rest = middle.get(..len - 1).unwrap_or_default();
            for ((_, item), each) in forward(chunks, prefix + 1).zip(rest) {
                assigned(item, each, (LISTED, declared), &mut ops)?;
            }
            if let Some(each) = middle.last() {
                assigned(moved, each, (LISTED, declared), &mut ops)?;
            }
        }
    }
    let tail = written.get(written.len() - suffix..).unwrap_or_default();
    for ((_, item), each) in forward(chunks, held - suffix).zip(tail) {
        assigned(item, each, (LISTED, declared), &mut ops)?;
    }
    Ok(ops)
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unturned() -> Error {
    Error::mismatch("a moved list's middle past its view")
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unobject() -> Error {
    Error::invalid("a list item matched by _id that is not an object")
}

pub(super) fn stored(value: &Value, identity: Identity, declared: &Kind) -> Result<Value, Error> {
    match (identity, value) {
        (Identity::Value, _) => Ok(value.clone()),
        (Identity::Id, Value::Object(fields)) => {
            let mut fields = fields.clone();
            fields.remove("_id");
            if let Kind::Map(keys) = declared {
                for (key, _) in keys {
                    fields.remove(key);
                }
            }
            Ok(Value::Object(fields))
        }
        (Identity::Id, _) => Err(unobject()),
    }
}

/// docs/spec/fields/merge.yaml, Holds
pub(super) fn nested(
    id: ItemId,
    keyed: Option<&Slots>,
    declared: &Kind,
    now: &Value,
    ops: &mut Vec<Op>,
) -> Result<(), Error> {
    let Kind::Map(keys) = declared else {
        return Ok(());
    };
    if keys.is_empty() {
        return Ok(());
    }
    let Value::Object(now) = now else {
        return Err(unobject());
    };
    let mut written = Object::new();
    for (key, _) in keys {
        if let Some(value) = now.get(key) {
            written.insert(key.as_str(), value.clone());
        }
    }
    let held: Vec<&Slots> = keyed.into_iter().collect();
    for (path, edit) in super::keyed::edits(declared, &held, &Value::Object(written))? {
        ops.push(Op::Keyed {
            item: Some(id),
            path,
            edit,
        });
    }
    Ok(())
}

const LISTED: &[&str] = &["_id"];

/// docs/spec/fields/base.yaml, Device
pub fn restored(item: &Item, now: Option<&Slots>, declared: &Kind) -> Result<Vec<Op>, Error> {
    let mut ops = Vec::new();
    if item.keyed.as_deref() == now {
        return Ok(ops);
    }
    let held: Vec<&Slots> = item.keyed.as_deref().into_iter().collect();
    let then = super::keyed::render(declared, &held)?;
    nested(item.id, now, declared, &then, &mut ops)?;
    Ok(ops)
}

pub(super) fn assigned(
    item: &Item,
    now: &Value,
    (ignored, declared): (&[&str], &Kind),
    ops: &mut Vec<Op>,
) -> Result<(), Error> {
    nested(item.id, item.keyed.as_deref(), declared, now, ops)?;
    let (Value::Object(was), Value::Object(now)) = (&item.value, now) else {
        return if Values::same(&item.value, now) {
            Ok(())
        } else {
            Err(unobject())
        };
    };
    let mut was = was
        .iter()
        .filter(|(key, _)| declared.field(key).is_none())
        .peekable();
    let mut now = now
        .iter()
        .filter(|(key, _)| !ignored.contains(key) && declared.field(key).is_none())
        .peekable();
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

/// docs/spec/sync/reset.md, Ids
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

#[derive(Default)]
struct Built {
    shelves: Vec<Shelf>,
    ids: Vec<Ids>,
    entries: Vec<Placed>,
    bytes: usize,
}

impl Built {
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
    placed.write(&mut out, prev, &mut super::codec::Names::weighed())?;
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
