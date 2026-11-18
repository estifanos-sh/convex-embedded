//! What takes a container's head back over one landing, as ops in the keys the landing stood in:
//! a base at a version before it folds them over the head it holds now, so the base stands in the
//! current incarnations, every key a later re-key moved going through the maps the fold reads
//! (docs/spec/fields/base.yaml, Device). A sequence's chars the landing held are dropped and the
//! chars it replaced put back at their keys, with their marks; an item or node is put back where
//! it stood, with its value, and one the landing added is dropped.

use rustc_hash::{FxHashMap, FxHashSet};
use sequence::chunk::codec::Chunk;
use sequence::chunk::fold::Content;
use sequence::chunk::items::{Item, ItemId, Placed};
use sequence::chunk::key::{Inc, Run};
use sequence::chunk::list;
use sequence::chunk::op::Op;
use sequence::chunk::text::Span;
use value::Value;

use super::containers::Docs;

/// The ops that take `now`, a container's head after a landing, back to `was`, what the landing
/// replaced, over the chunks it wrote, `touched`.
pub(super) fn undone(content: Content, was: &Docs, now: &Docs, touched: &[Inc]) -> Vec<Op> {
    let mut olds: Vec<&Chunk> = was.chunks.values().collect();
    olds.sort_by_key(|chunk| chunk.inc);
    let news: Vec<&Chunk> = touched
        .iter()
        .filter_map(|inc| now.chunks.get(inc))
        .collect();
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
    let held: Vec<Span> = news.iter().flat_map(|chunk| spans(chunk)).collect();
    if !held.is_empty() {
        ops.push(Op::Delete { spans: held });
    }
    for chunk in olds {
        for seg in &chunk.text.segs {
            ops.push(Op::Insert {
                spans: vec![Span {
                    run: Run::clone(&seg.run),
                    off: seg.off,
                    len: seg.len,
                }],
                text: seg.text.clone(),
            });
        }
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
fn items(content: Content, was: &Docs, now: &Docs, olds: &[&Chunk], news: &[&Chunk]) -> Vec<Op> {
    let tree = content == Content::Tree;
    let then: Vec<(Span, &Item)> = list::keyed(olds);
    let standing: FxHashMap<ItemId, (Span, &Item)> = list::keyed(news)
        .into_iter()
        .map(|(key, item)| (item.id, (key, item)))
        .collect();
    let kept: FxHashSet<ItemId> = then.iter().map(|(_, item)| item.id).collect();
    let parent = |id: &ItemId| {
        placed(was, id)
            .or_else(|| placed(now, id))
            .and_then(|placed| placed.node.as_ref())
            .and_then(|node| node.parent)
    };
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
