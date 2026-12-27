//! docs/spec/fields/base.yaml, Device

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

/// docs/spec/fields/held.yaml, Undone; docs/spec/mutations/revisions.yaml, Items
pub(super) fn undone(
    (content, kind): (Content, Option<&Kind>),
    was: &Docs,
    now: &Docs,
    touched: &[Inc],
) -> Result<Vec<Op>, StorageError> {
    let mut olds: Vec<&Chunk> = was.chunks.values().collect();
    olds.sort_by_key(inc);
    let mut news: Vec<&Chunk> = touched
        .iter()
        .filter_map(|inc| now.chunks.get(inc))
        .collect();
    news.sort_by_key(inc);
    match content {
        Content::Text | Content::Marks => chars(content, &olds, &news, was),
        Content::List | Content::Tree => {
            let declared = kind.and_then(Kind::item).unwrap_or(&Kind::Value);
            items((content, declared), was, now, &olds, &news)
        }
        Content::Keyed => Ok(Vec::new()),
    }
}

/// docs/engineering/size.yaml, Generics
#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "docs/engineering/size.yaml, Generics"
)]
const fn inc(chunk: &&Chunk) -> Inc {
    chunk.inc
}

fn spans(chunk: &Chunk) -> Vec<Span> {
    chunk.text.segs.iter().map(span_of).collect()
}

fn span_of(seg: &Seg) -> Span {
    Span {
        run: Run::clone(&seg.run),
        off: seg.off,
        len: seg.len,
    }
}

/// docs/spec/fields/held.yaml, Undone
fn lacking(chunks: &[&Chunk], against: &[&Chunk]) -> Vec<Seg> {
    let mut held: FxHashMap<&Run, Vec<&Seg>> = FxHashMap::default();
    for seg in segs_forward(against) {
        held.entry(&seg.run).or_default().push(seg);
    }
    for segs in held.values_mut() {
        segs.sort_by_key(|seg| seg.off);
    }
    let part = |seg: &Seg, from: i64, to: i64| {
        let at = |off: i64| usize::try_from(off - seg.off).unwrap_or(0);
        seg.part(at(from), at(to))
    };
    let mut out = Vec::new();
    for seg in segs_forward(chunks) {
        let mut from = seg.off;
        let others = held.get(&seg.run).map_or(&[][..], Vec::as_slice);
        let first = others.partition_point(|other| other.end() <= seg.off);
        for other in others
            .iter()
            .skip(first)
            .take_while(|other| other.off < seg.end())
        {
            let (low, high) = (other.off.max(from), other.end().min(seg.end()));
            if low < high && part(seg, low, high).text == part(other, low, high).text {
                if low > from {
                    out.push(part(seg, from, low));
                }
                from = high;
            }
        }
        if from < seg.end() {
            out.push(part(seg, from, seg.end()));
        }
    }
    out
}

fn chars(
    content: Content,
    olds: &[&Chunk],
    news: &[&Chunk],
    was: &Docs,
) -> Result<Vec<Op>, StorageError> {
    let mut ops = Vec::new();
    let (added, removed) = if content == Content::Marks {
        (lacking(news, &[]), lacking(olds, &[]))
    } else {
        (lacking(news, olds), lacking(olds, news))
    };
    if !added.is_empty() {
        ops.push(Op::Delete {
            spans: added.iter().map(span_of).collect(),
        });
    }
    if !removed.is_empty() {
        ops.push(Op::Insert {
            spans: removed.iter().map(span_of).collect(),
            text: removed.iter().map(|seg| &*seg.text).collect(),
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

fn placed<'a>(docs: &'a Docs, id: &ItemId) -> Option<&'a Placed> {
    let number = docs.index.find(id).ok()?;
    docs.ids.get(&number).and_then(|ids| ids.get(id))
}

/// docs/spec/fields/held.yaml, Undone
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
    let mut seated: Vec<(usize, Span, &Item)> = Vec::with_capacity(then.len());
    let mut depths = FxHashMap::default();
    for (key, item) in then {
        let depth = if tree {
            depth(item.id, &parent, &mut depths)
        } else {
            0
        };
        seated.push((depth, key, item));
    }
    seated.sort_by_key(|(depth, _, _)| *depth);
    for (_, key, item) in seated {
        let now_item = standing.get(&item.id).map(|(_, now_item)| *now_item);
        if let Some(now_item) = now_item {
            ops.push(if tree {
                Op::Hang {
                    id: item.id,
                    parent: parent(&item.id),
                    span: key,
                }
            } else {
                Op::Move {
                    id: item.id,
                    span: key,
                }
            });
            sets(item, &now_item.value, &mut ops);
        } else {
            let items = vec![Item::new(item.id, item.value.clone())];
            ops.push(if tree {
                Op::Nest {
                    parent: parent(&item.id),
                    spans: vec![key],
                    items,
                }
            } else {
                Op::Put {
                    spans: vec![key],
                    items,
                }
            });
        }
        let keyed = now_item.and_then(|now_item| now_item.keyed.as_deref());
        ops.extend(restored(item, keyed, declared).map_err(crate::fields::engine)?);
    }
    let mut added: Vec<ItemId> = standing
        .keys()
        .filter(|id| !kept.contains(id))
        .copied()
        .collect();
    added.sort_by(ItemId::order);
    ops.extend(Op::drops(&added));
    Ok(ops)
}

fn segs_forward<'a>(chunks: &[&'a Chunk]) -> impl DoubleEndedIterator<Item = &'a Seg> {
    chunks.iter().flat_map(|chunk| chunk.text.segs.iter())
}

type Keyed<'a> = (&'a Run, i64, &'a Item);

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

/// docs/spec/principles.yaml, Cost
fn depth(
    id: ItemId,
    parent: &dyn Fn(&ItemId) -> Option<ItemId>,
    depths: &mut FxHashMap<ItemId, usize>,
) -> usize {
    let mut path = Vec::new();
    let mut at = Some(id);
    let mut depth = loop {
        let Some(node) = at else {
            break 0;
        };
        if let Some(depth) = depths.get(&node) {
            break *depth;
        }
        path.push(node);
        at = parent(&node);
    };
    for node in path.into_iter().rev() {
        depth += 1;
        depths.insert(node, depth);
    }
    depth
}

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
