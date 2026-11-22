//! What takes a container's head back over one landing, as ops in the keys the landing stood in:
//! a base at a version before it folds them over the head it holds now, so the base stands in the
//! current incarnations, every key a later re-key moved going through the maps the fold reads
//! (docs/spec/fields/base.yaml, Device). A sequence's chars the landing held are dropped and the
//! chars it replaced put back at their keys, with their marks; an item or node is put back where
//! it stood, with its value, and one the landing added is dropped.

use rustc_hash::{FxHashMap, FxHashSet};
use sequence::chunk::codec::Chunk;
use sequence::chunk::fold::{Content, Fold, Standing};
use sequence::chunk::items::{Item, ItemId, Kept, Placed};
use sequence::chunk::key::{Inc, Run};
use sequence::chunk::keyed::Stood;
use sequence::chunk::op::Op;
use sequence::chunk::text::{Seg, Span, count};
use value::Value;

use super::containers::Docs;

/// The ops that take `now`, a container's head after a landing, back to `was`, what the landing
/// replaced, over the chunks it wrote, `touched`.
pub(super) fn undone(content: Content, was: &Docs, now: &Docs, touched: &[Inc]) -> Vec<Op> {
    let mut olds: Vec<&Chunk> = was.chunks.values().collect();
    olds.sort_by_key(|chunk| chunk.inc);
    let mut news: Vec<&Chunk> = touched
        .iter()
        .filter_map(|inc| now.chunks.get(inc))
        .collect();
    news.sort_by_key(|chunk| chunk.inc);
    match content {
        Content::Text | Content::Marks => chars(content, &olds, &news),
        Content::List | Content::Tree => items(content, was, now, &olds, &news),
        Content::Keyed => Vec::new(),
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

fn chars(content: Content, olds: &[&Chunk], news: &[&Chunk]) -> Vec<Op> {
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
            text: seg.text.clone(),
        });
    }
    if content != Content::Marks {
        return ops;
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
            ops.push(Op::Mark {
                key: stretch.key.clone(),
                value: Some(stretch.value.clone()),
                spans: chunk.text.spans(from, from + stretch.len as usize),
            });
        }
    }
    ops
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
    content: Content,
    was: &Docs,
    now: &Docs,
    olds: &[&'a Chunk],
    news: &[&'a Chunk],
) -> Vec<Op> {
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
    }
    dropped.sort_by_key(|(depth, _, _)| *depth);
    for (_, key, item) in dropped {
        let items = vec![Item {
            id: item.id,
            value: item.value.clone(),
        }];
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
    }
    let mut added: Vec<ItemId> = standing
        .keys()
        .filter(|id| !kept.contains(id))
        .copied()
        .collect();
    added.sort_by(ItemId::order);
    ops.extend(added.into_iter().map(|id| Op::Drop { id }));
    ops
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

/// What takes a view back over one pending record's fold in one container, each as it stood
/// before the record: a list's or a tree's ops and what it kept for each item's put, a keyed
/// container's entries each op changed, a text's chunks (docs/spec/sync/peers.yaml, Placed).
#[derive(Clone, Debug, Default)]
pub(super) struct Undo {
    pub ops: Vec<Op>,
    pub kept: Vec<(ItemId, Option<Kept>)>,
    pub steps: Vec<Vec<Stood>>,
    pub chunks: Vec<Chunk>,
}

/// One record's `ops` in a container of `content`, folded by `fold` under `names`: its refusal,
/// and what takes the fold back over it. What it costs is what the record names: each item it
/// puts, drops, moves or sets read before and after, each keyed entry before; a text's changed
/// chunks.
pub(super) fn folded(
    fold: &mut Fold<'_>,
    content: Content,
    ops: &[Op],
    names: &[u32],
) -> Result<(Option<sequence::Error>, Undo), sequence::Error> {
    let mut undo = Undo::default();
    match content {
        Content::Keyed => {
            let (refused, returned) = fold.journaled(ops, names)?;
            if refused.is_none() {
                undo.steps = returned.steps;
            }
            Ok((refused, undo))
        }
        Content::List | Content::Tree => {
            let mut ids = Vec::new();
            for op in ops {
                named(op, names, &mut ids)?;
            }
            let mut seen = FxHashSet::default();
            ids.retain(|id| seen.insert(*id));
            let mut was = Vec::with_capacity(ids.len());
            for id in &ids {
                was.push(fold.found(id)?);
            }
            let refused = fold.record(ops, names)?;
            if refused.is_some() {
                return Ok((refused, undo));
            }
            let tree = content == Content::Tree;
            for (id, (before, kept)) in ids.iter().zip(was).rev() {
                let (here, holds) = fold.present(id)?;
                let now = match before {
                    Some(_) if here => fold.found(id)?.0,
                    _ => None,
                };
                reverted(
                    tree,
                    *id,
                    before.as_ref(),
                    now.as_ref(),
                    here,
                    &mut undo.ops,
                );
                if kept != holds {
                    undo.kept.push((*id, kept));
                }
            }
            Ok((None, undo))
        }
        Content::Text | Content::Marks => {
            let (refused, returned) = fold.journaled(ops, names)?;
            if refused.is_none() {
                undo.chunks = returned.chunks;
            }
            Ok((refused, undo))
        }
    }
}

/// The items `op` names, resolved under `names`, in the order it names them.
fn named(op: &Op, names: &[u32], out: &mut Vec<ItemId>) -> Result<(), sequence::Error> {
    match op {
        Op::Put { items, .. } | Op::Nest { items, .. } => {
            for item in items {
                out.push(item.id.resolved(names)?);
            }
        }
        Op::Drop { id } | Op::Move { id, .. } | Op::Set { id, .. } | Op::Hang { id, .. } => {
            out.push(id.resolved(names)?);
        }
        Op::Ahead(inner) => named(inner, names, out)?,
        Op::Insert { .. } | Op::Delete { .. } | Op::Mark { .. } | Op::Keyed { .. } => {}
    }
    Ok(())
}

/// The ops that take item `id` back from `now` to `was`: dropped where it was not, put back
/// where it was, moved back and its keys set back where both hold it.
fn reverted(
    tree: bool,
    id: ItemId,
    was: Option<&Standing>,
    now: Option<&Standing>,
    here: bool,
    ops: &mut Vec<Op>,
) {
    match (was, now) {
        (None, _) => {
            if here {
                ops.push(Op::Drop { id });
            }
        }
        (Some(was), None) => {
            let items = vec![was.item.clone()];
            let spans = vec![was.key.clone()];
            ops.push(if tree {
                Op::Nest {
                    parent: was.parent,
                    spans,
                    items,
                }
            } else {
                Op::Put { spans, items }
            });
        }
        (Some(was), Some(now)) => {
            if was.key != now.key || was.parent != now.parent {
                ops.push(if tree {
                    Op::Hang {
                        id,
                        parent: was.parent,
                        span: was.key.clone(),
                    }
                } else {
                    Op::Move {
                        id,
                        span: was.key.clone(),
                    }
                });
            }
            sets(&was.item, &now.item.value, ops);
        }
    }
}
