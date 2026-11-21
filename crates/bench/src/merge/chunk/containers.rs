//! build2.md §5's containers, `page.blocks: e.tree(v.object({ type, content: e.rich() }))`, in its
//! inline layout (one container a node, its router held in its head chunk), on the same seeded
//! draws as `arch/writers/build2/spike.ts`, with every content byte the real chunk codec's: real
//! keys minted by each writer's one counter, real chunks folded and encoded. Item chunks (lane 3)
//! keep the spike's assumed 4 KB. Chunk bytes a check are reported beside their cause (the
//! segments a head read and the bytes of its keys); the documents a check and a fold stay gated.

use std::collections::{HashMap, HashSet};

use sequence::Writer;
use sequence::chunk::fold::Bound;
use sequence::chunk::key::{Author, Key, Who};
use sequence::chunk::mint::mint;
use sequence::chunk::op::Op;
use sequence::chunk::router::{Entry, Router};
use sequence::chunk::text::Span;
use sequence::chunk::writers::Writers;
use serde_json::json;

use super::world::{
    Container, Control, DICTIONARY_ENTRY, Out, Random, fault, key_bytes, ratio, writer,
};

const ITEM_BYTES: usize = 30;
const ITEM_CHUNK: usize = 4096;

struct Node {
    parent: i64,
    content: Container,
}

/// The head chunk's bytes with its router, its segments and its segments section's bytes.
fn head_bytes(node: &Node) -> Out<(usize, usize, usize)> {
    let mut out = value::Writer::new();
    node.content.router.write(&mut out);
    let mut bytes = (out.finish().len(), 0, 0);
    for entry in node.content.router.entries() {
        if let Some(chunk) = node.content.store.chunks.get(&entry.inc) {
            bytes.0 += chunk.encode().map_err(fault)?.len();
            bytes.1 = chunk.text.segs.len();
            bytes.2 = key_bytes(&chunk.text.segs)?;
            break;
        }
    }
    Ok(bytes)
}

fn zipf(r: &mut Random, n: usize) -> usize {
    if r.next() < 0.8 {
        r.below(1.max(n / 5))
    } else {
        r.below(n)
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "one model and its counts, as the spike's"
)]
pub(super) fn containers(nodes0: usize, writers: usize, ops_each: usize) -> Out<serde_json::Value> {
    let bound = Bound {
        bytes: 4096,
        chars: usize::MAX,
        runs: Bound::RUNS,
    };
    let mut r = Random::new(7);
    let mut edits = Random::new(11);
    let mut nodes: HashMap<usize, Node> = HashMap::new();
    let mut live: Vec<usize> = Vec::new();
    for i in 0..nodes0 {
        let parent = if i < 20 {
            -1
        } else {
            i64::try_from(r.below(i)).unwrap_or(-1)
        };
        let chars = 10 + r.below(100);
        nodes.insert(
            i,
            Node {
                parent,
                content: Container::new(&".".repeat(chars), bound, Control::None)?,
            },
        );
        live.push(i);
    }
    let mut next_id = nodes0;
    let mut counters = vec![1i64; writers];
    let ids_of: Vec<Writer> = (0..writers).map(|w| writer(w + 1)).collect();
    let mut dictionary = Writers::default();
    let (mut looked, mut entries_written) = (0usize, 0usize);
    let item_chunks = |live: usize| 1.max((live * ITEM_BYTES).div_ceil(ITEM_CHUNK));
    let (mut checks, mut check_docs, mut check_chunk, mut check_router) = (0, 0, 0, 0);
    let (mut heads, mut head_segments, mut head_keys) = (0usize, 0usize, 0usize);
    let (mut folds, mut fold_docs, mut written_total, mut records) =
        (0usize, 0usize, 0usize, 0usize);
    for _ in 0..ops_each / 2 {
        let mut touched: Vec<usize> = Vec::new();
        let mut rows: HashMap<usize, Vec<(Writer, Vec<Op>)>> = HashMap::new();
        let mut items: HashSet<usize> = HashSet::new();
        let mut row_docs = 0;
        for w in 0..writers {
            row_docs += 1;
            checks += 1;
            let mut docs = 1;
            let me = *ids_of.get(w).ok_or("a writer")?;
            let author = Author::device(dictionary.get(&me).map_or(Who::OWN, Who::Index));
            if author.who == Who::OWN {
                docs += 1;
                looked += 1;
                check_chunk += DICTIONARY_ENTRY;
            }
            let ids = live.clone();
            for _ in 0..2 {
                records += 1;
                let x = r.next();
                let id = *ids.get(zipf(&mut r, ids.len())).ok_or("a node")?;
                if x < 0.9 {
                    let insert = r.next() < 0.9;
                    let node = nodes.get_mut(&id).ok_or("a node")?;
                    docs += 1;
                    let (bytes, segs, keys) = head_bytes(node)?;
                    heads += 1;
                    head_segments += segs;
                    head_keys += keys;
                    let mut out = value::Writer::new();
                    node.content.router.write(&mut out);
                    let router = out.finish().len();
                    check_router += router;
                    check_chunk += bytes - router;
                    let head = node.content.head().text;
                    let n = head.chars();
                    let op = if insert {
                        let pos = edits.below(n + 1);
                        let left = pos.checked_sub(1).and_then(|at| head.at(at));
                        let right = head.at(pos);
                        let counter = counters.get_mut(w).ok_or("a counter")?;
                        let made = mint(
                            left.as_ref().map(|s| Key::char(&s.run, s.off)).as_ref(),
                            right.as_ref().map(|s| Key::char(&s.run, s.off)).as_ref(),
                            1,
                            author,
                            counter,
                            &node.content.router,
                        )
                        .map_err(fault)?;
                        Some(Op::Insert {
                            spans: vec![Span {
                                run: made.run,
                                off: made.off,
                                len: 1,
                            }],
                            text: "a".to_owned(),
                        })
                    } else if n > 0 {
                        head.at(edits.below(n))
                            .map(|span| Op::Delete { spans: vec![span] })
                    } else {
                        None
                    };
                    if !touched.contains(&id) {
                        touched.push(id);
                    }
                    rows.entry(id)
                        .or_default()
                        .push((me, op.into_iter().collect()));
                } else if x < 0.95 {
                    let to = if r.next() < 0.2 {
                        -1
                    } else {
                        i64::try_from(*ids.get(r.below(ids.len())).ok_or("a node")?).unwrap_or(-1)
                    };
                    let node = nodes.get_mut(&id).ok_or("a node")?;
                    if to != i64::try_from(id).unwrap_or(-1) {
                        node.parent = to;
                    }
                    docs += 1;
                    items.insert(id % item_chunks(live.len()));
                } else if x < 0.98 {
                    let nid = next_id;
                    next_id += 1;
                    let parent =
                        i64::try_from(*ids.get(r.below(ids.len())).ok_or("a node")?).unwrap_or(-1);
                    let chars = r.below(20);
                    nodes.insert(
                        nid,
                        Node {
                            parent,
                            content: Container::new(&".".repeat(chars), bound, Control::None)?,
                        },
                    );
                    live.push(nid);
                    docs += 1;
                    items.insert(nid % item_chunks(live.len()));
                    if !touched.contains(&nid) {
                        touched.push(nid);
                    }
                } else {
                    live.retain(|each| *each != id);
                    docs += 1;
                    items.insert(id % item_chunks(live.len()));
                    if !touched.contains(&id) {
                        touched.push(id);
                    }
                }
            }
            docs += 1;
            check_docs += docs;
        }
        folds += 1;
        let given = dictionary.given();
        let mut written = 0;
        for id in &touched {
            let Some(node) = nodes.get_mut(id) else {
                continue;
            };
            if let Some(ops) = rows.get(id) {
                let ops: Vec<(&[Writer], &[Op])> = ops
                    .iter()
                    .map(|(writer, ops)| (std::slice::from_ref(writer), ops.as_slice()))
                    .collect();
                node.content.fold(&ops, &[], &mut dictionary)?;
            }
            if live.contains(id) {
                written += head_bytes(node)?.0;
            }
        }
        let mut control = value::Writer::new();
        Router::new(vec![Entry {
            inc: 1,
            version: u32::try_from(folds).unwrap_or(u32::MAX),
            chars: 0,
        }])
        .write(&mut control);
        written += control.finish().len();
        written += items.len() * ITEM_CHUNK;
        let admitted = usize::try_from(dictionary.given() - given).unwrap_or(0);
        entries_written += admitted;
        written += admitted * DICTIONARY_ENTRY;
        fold_docs += 2 + row_docs + touched.len() + items.len() + admitted;
        written_total += written;
    }
    let (mut chars, mut chunks, mut content_bytes, mut segments) = (0, 0, 0, 0);
    for id in &live {
        if let Some(node) = nodes.get(id) {
            let head = node.content.head().text;
            chars += head.chars();
            segments += head.segs.len();
            chunks += node.content.router.entries().len();
            content_bytes += head_bytes(node)?.0;
            let _ = node.parent;
        }
    }
    Ok(json!({
        "containers": format!("inline, {nodes0} nodes, {writers} writers, {ops_each} ops a writer"),
        "nodes": live.len(),
        "chars": chars,
        "contentChunks": chunks,
        "storedDocs": 1 + chunks + item_chunks(live.len()),
        "docsACheck": ratio(check_docs, checks),
        "chunkBytesACheck": ratio(check_chunk, checks),
        "headsACheck": ratio(heads, checks),
        "segmentsAHeadRead": ratio(head_segments, heads),
        "keyBytesAHeadRead": ratio(head_keys, heads),
        "keyBytesASegment": ratio(head_keys, head_segments),
        "routerBytesACheck": ratio(check_router, checks),
        "docsAFold": ratio(fold_docs, folds),
        "bytesWrittenARecord": ratio(written_total, records),
        "contentBytes/liveChar": ratio(content_bytes, chars),
        "dictionary: writers": dictionary.given(),
        "dictionary: entries written": entries_written,
        "dictionary: reads a check": ratio(looked, checks),
        "segments/node": ratio(segments, live.len()),
    }))
}
