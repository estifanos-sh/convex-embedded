//! What takes a container's head back over one landing, as ops in the keys the landing stood in:
//! a base at a version before it folds them over the head it holds now, so the base stands in the
//! current incarnations, every key a later re-key moved going through the maps the fold reads
//! (docs/spec/fields/base.yaml, Device). A sequence's chars the landing held are dropped and the
//! chars it replaced put back at their keys, with their marks; an item or node is put back where
//! it stood, with its value, and one the landing added is dropped.

use rustc_hash::{FxHashMap, FxHashSet};
use sequence::Kind;
use sequence::chunk::codec::Chunk;
use sequence::chunk::fold::Content;
use sequence::chunk::items::{Item, ItemId, Placed};
use sequence::chunk::key::{Inc, Run};
use sequence::chunk::list::restored;
use sequence::chunk::op::Op;
use sequence::chunk::text::{Seg, Span, count};
use value::Value;

use super::containers::Docs;
use super::view::lost;
use crate::error::StorageError;

/// The ops that take `now`, a container's head after a landing, back to `was`, what the landing
/// replaced, over the chunks it wrote, `touched`. A mark stretch of `was` whose value `was` does
/// not hold is a refusal, never an op that would unmark it.
pub(super) fn undone(
    (content, kind): (Content, Option<&Kind>),
    was: &Docs,
    now: &Docs,
    touched: &[Inc],
) -> Result<Vec<Op>, StorageError> {
    let mut olds: Vec<&Chunk> = was.chunks.values().collect();
    olds.sort_by_key(|chunk| chunk.inc);
    let mut news: Vec<&Chunk> = touched
        .iter()
        .filter_map(|inc| now.chunks.get(inc))
        .collect();
    news.sort_by_key(|chunk| chunk.inc);
    match content {
        Content::Text | Content::Marks => chars(content, &olds, &news, was),
        Content::List | Content::Tree => {
            let declared = kind.and_then(Kind::item).unwrap_or(&Kind::Value);
            items((content, declared), was, now, &olds, &news)
        }
        Content::Keyed => Ok(Vec::new()),
    }
}

fn spans(chunk: &Chunk) -> Vec<Span> {
    chunk
        .text
        .segs
        .iter()
        .map(|seg| Span {
            run: Run::clone(&seg.run),
            off: seg.off,
            len: seg.len,
        })
        .collect()
}

fn chars(
    content: Content,
    olds: &[&Chunk],
    news: &[&Chunk],
    was: &Docs,
) -> Result<Vec<Op>, StorageError> {
    let mut ops = Vec::new();
    let (lo, ln) = (segs_forward(olds).count(), segs_forward(news).count());
    let (prefix, suffix) = if content == Content::Marks {
        (0, 0)
    } else {
        let prefix = segs_forward(olds)
            .zip(segs_forward(news))
            .take_while(|(was, now)| was == now)
            .count();
        let suffix = segs_forward(olds)
            .rev()
            .zip(segs_forward(news).rev())
            .take(lo.min(ln) - prefix)
            .take_while(|(was, now)| was == now)
            .count();
        (prefix, suffix)
    };
    let held: Vec<Span> = segs_forward(news)
        .skip(prefix)
        .take(ln - prefix - suffix)
        .map(|seg| Span {
            run: Run::clone(&seg.run),
            off: seg.off,
            len: seg.len,
        })
        .collect();
    if !held.is_empty() {
        ops.push(Op::Delete { spans: held });
    }
    let replaced = segs_forward(olds).skip(prefix).take(lo - prefix - suffix);
    for seg in replaced {
        ops.push(Op::Insert {
            spans: vec![Span {
                run: Run::clone(&seg.run),
                off: seg.off,
                len: seg.len,
            }],
            text: String::from(&*seg.text),
        });
    }
    if content != Content::Marks {
        return Ok(ops);
    }
    let mut keys: Vec<&str> = olds
        .iter()
        .chain(news)
        .flat_map(|chunk| {
            chunk
                .marks
                .stretches
                .iter()
                .map(|stretch| stretch.key.as_str())
        })
        .collect();
    keys.sort_unstable();
    keys.dedup();
    for chunk in olds {
        let whole = spans(chunk);
        if whole.is_empty() {
            continue;
        }
        for key in &keys {
            ops.push(Op::Mark {
                key: (*key).to_owned(),
                value: None,
                spans: whole.clone(),
            });
        }
        for stretch in &chunk.marks.stretches {
            let from = stretch.start as usize;
            let value = was
                .valued
                .find(stretch.id)
                .and_then(|number| was.values.get(&number))
                .and_then(|values| values.get(stretch.id))
                .ok_or_else(|| lost("value of a mark stretch"))?;
            ops.push(Op::Mark {
                key: stretch.key.clone(),
                value: Some(value.clone()),
                spans: chunk.text.spans(from, from + stretch.len as usize),
            });
        }
    }
    Ok(ops)
}

/// Where `docs`' index chunk of `id` places it, when `docs` holds that chunk.
fn placed<'a>(docs: &'a Docs, id: &ItemId) -> Option<&'a Placed> {
    let number = docs.index.find(id).ok()?;
    docs.ids.get(&number).and_then(|ids| ids.get(id))
}

/// A list's or a tree's items: each the landing moved or changed put back at its key with its
/// value (a tree's under its parent), each it dropped put back, parents before their children,
/// and each it added dropped.
fn items<'a>(
    (content, declared): (Content, &Kind),
    was: &Docs,
    now: &Docs,
    olds: &[&'a Chunk],
    news: &[&'a Chunk],
) -> Result<Vec<Op>, StorageError> {
    let tree = content == Content::Tree;
    let parent = |id: &ItemId| {
        placed(was, id)
            .or_else(|| placed(now, id))
            .and_then(|placed| placed.node.as_ref())
            .and_then(|node| node.parent)
    };
    let hung = |id: &ItemId| {
        placed(now, id)
            .and_then(|placed| placed.node.as_ref())
            .and_then(|node| node.parent)
    };
    let same = |(was, now): &(Keyed<'_>, Keyed<'_>)| {
        was == now && (!tree || parent(&was.2.id) == hung(&was.2.id))
    };
    let (prefix, lo, ln) = middle(olds, news, &same);
    let span = |(run, off, item): Keyed<'a>| {
        (
            Span {
                run: Run::clone(run),
                off,
                len: 1,
            },
            item,
        )
    };
    let then: Vec<(Span, &Item)> = forward(olds).skip(prefix).take(lo).map(span).collect();
    let standing: FxHashMap<ItemId, (Span, &Item)> = forward(news)
        .skip(prefix)
        .take(ln)
        .map(|keyed| (keyed.2.id, span(keyed)))
        .collect();
    let kept: FxHashSet<ItemId> = then.iter().map(|(_, item)| item.id).collect();
    let mut ops = Vec::new();
    let mut dropped: Vec<(usize, Span, &Item)> = Vec::new();
    for (key, item) in &then {
        let Some((_, now_item)) = standing.get(&item.id) else {
            let depth = if tree { depth(&item.id, &parent) } else { 0 };
            dropped.push((depth, key.clone(), item));
            continue;
        };
        if tree {
            ops.push(Op::Hang {
                id: item.id,
                parent: parent(&item.id),
                span: key.clone(),
            });
        } else {
            ops.push(Op::Move {
                id: item.id,
                span: key.clone(),
            });
        }
        sets(item, &now_item.value, &mut ops);
        ops.extend(
            restored(item, now_item.keyed.as_deref(), declared).map_err(crate::fields::engine)?,
        );
    }
    dropped.sort_by_key(|(depth, _, _)| *depth);
    for (_, key, item) in dropped {
        let items = vec![Item::new(item.id, item.value.clone())];
        let entries = restored(item, None, declared).map_err(crate::fields::engine)?;
        if tree {
            ops.push(Op::Nest {
                parent: parent(&item.id),
                spans: vec![key],
                items,
            });
        } else {
            ops.push(Op::Put {
                spans: vec![key],
                items,
            });
        }
        ops.extend(entries);
    }
    let mut added: Vec<ItemId> = standing
        .keys()
        .filter(|id| !kept.contains(id))
        .copied()
        .collect();
    added.sort_by(ItemId::order);
    ops.extend(added.into_iter().map(|id| Op::Drop { id }));
    Ok(ops)
}

/// The segments of `chunks` in their order.
fn segs_forward<'a>(chunks: &[&'a Chunk]) -> impl DoubleEndedIterator<Item = &'a Seg> {
    chunks.iter().flat_map(|chunk| chunk.text.segs.iter())
}

/// An item of a list's chunks with its key: the key's run and offset.
type Keyed<'a> = (&'a Run, i64, &'a Item);

/// Where the items `olds` and `news` hold apart from those they share at either end, as `same`
/// answers, start, and how many of each there are.
fn middle(
    olds: &[&Chunk],
    news: &[&Chunk],
    same: &dyn Fn(&(Keyed<'_>, Keyed<'_>)) -> bool,
) -> (usize, usize, usize) {
    let total = |chunks: &[&Chunk]| -> usize {
        chunks
            .iter()
            .filter_map(|chunk| chunk.items.as_ref())
            .map(|items| items.list.len())
            .sum()
    };
    let (lo, ln) = (total(olds), total(news));
    let prefix = forward(olds)
        .zip(forward(news))
        .take_while(|pair| same(pair))
        .count();
    let suffix = backward(olds)
        .zip(backward(news))
        .take(lo.min(ln) - prefix)
        .take_while(|pair| same(pair))
        .count();
    (prefix, lo - prefix - suffix, ln - prefix - suffix)
}

/// The items of `chunks` in their order, each with its key.
fn forward<'a>(chunks: &[&'a Chunk]) -> impl Iterator<Item = Keyed<'a>> {
    chunks.iter().flat_map(|chunk| {
        let keys = chunk
            .text
            .segs
            .iter()
            .flat_map(|seg| (0..seg.len).map(move |at| (&seg.run, seg.off + count(at))));
        keys.zip(chunk.items.iter().flat_map(|items| items.list.iter()))
            .map(|((run, off), item)| (run, off, item))
    })
}

/// [`forward`] from the last item back.
fn backward<'a>(chunks: &[&'a Chunk]) -> impl Iterator<Item = Keyed<'a>> {
    chunks.iter().rev().flat_map(|chunk| {
        let keys = chunk.text.segs.iter().rev().flat_map(|seg| {
            (0..seg.len)
                .rev()
                .map(move |at| (&seg.run, seg.off + count(at)))
        });
        keys.zip(chunk.items.iter().flat_map(|items| items.list.iter().rev()))
            .map(|((run, off), item)| (run, off, item))
    })
}

/// How many ancestors `id` stands under.
fn depth(id: &ItemId, parent: &dyn Fn(&ItemId) -> Option<ItemId>) -> usize {
    let mut depth = 0;
    let mut at = *id;
    while let Some(up) = parent(&at) {
        depth += 1;
        at = up;
    }
    depth
}

/// The sets that take an object item's value `now` back to `item`'s.
fn sets(item: &Item, now: &Value, ops: &mut Vec<Op>) {
    let (Value::Object(then), Value::Object(now)) = (&item.value, now) else {
        return;
    };
    for (key, value) in then.iter() {
        if now.get(key) != Some(value) {
            ops.push(Op::Set {
                id: item.id,
                key: (*key).to_owned(),
                value: Some(value.clone()),
            });
        }
    }
    for (key, _) in now.iter() {
        if then.get(key).is_none() {
            ops.push(Op::Set {
                id: item.id,
                key: (*key).to_owned(),
                value: None,
            });
        }
    }
}
