//! Gates G9 and G15 (architecture v2 §11), counted on the v2 engine:
//!
//! - `chains`: a pinned chain of 0, 10², 10³ and 10⁴ dropped tombstone runs after one item; the
//!   read-through of a right origin into it (FIX 2) and the `named` raise over its gap each walk
//!   at most the length-0 walk plus 2·Δh nodes.
//! - `hashes`: one-character edits on texts of 1k, 100k and 1M characters typed in runs by ten
//!   writers; the view pages hashed per edit, its mean flat in the text's size and its max at
//!   most h + 2, and none on a device's write.

use sequence::v2::{Hashes, Lazy, Memory, Mint, Placing, Tag, Text, TextEdit, TextOp, FOLD};
use sequence::{Change, Id, Writer};
use std::fmt::Write as _;

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, bound: u64) -> u64 {
        self.next() % bound.max(1)
    }
}

fn writer(index: u64) -> Writer {
    Writer::replica(&format!("gates writer-{index}"))
}

fn order_height(text: &Text) -> u64 {
    text.order
        .top
        .as_ref()
        .map_or(0, |top| u64::from(top.key.position.level) + 1)
}

/// Nodes a call walked (read).
fn counted(store: &Memory, before: (u64, u64)) -> u64 {
    store.counts().0 - before.0
}

/// G9 for one chain length: the walks, and the order tree's height.
fn chain(len: u64) -> Result<(u64, u64, u64), String> {
    let mut store = Memory::new();
    let mut text = Text::new(0);
    let base = writer(0);
    let mut seq = 0u64;
    let mut apply = |text: &mut Text, store: &mut Memory, op: TextOp| -> Result<(), String> {
        seq += 1;
        store.stamp(seq);
        text.apply(store, &op, Tag::new(seq, 0), None)
            .map_err(|error| error.to_string())
    };
    let first = Id {
        writer: base,
        clock: 0,
    };
    apply(
        &mut text,
        &mut store,
        TextOp::Insert {
            left: None,
            first,
            text: "a".repeat(1000),
        },
    )?;
    let anchor = first.add(499);
    // The chain: `len` runs, each its own placement, right after the anchor, all deleted.
    let mut chained = Vec::new();
    for at in 0..len {
        let id = Id {
            writer: writer(1 + at % 2),
            clock: at,
        };
        apply(
            &mut text,
            &mut store,
            TextOp::Insert {
                left: Some(anchor),
                first: id,
                text: "x".to_owned(),
            },
        )?;
        chained.push(id);
    }
    for id in &chained {
        apply(
            &mut text,
            &mut store,
            TextOp::Delete(sequence::v2::Interval {
                first: *id,
                last: *id,
            }),
        )?;
    }
    seq += 1;
    store.stamp(seq);
    for id in &chained {
        text.order
            .drop_run(&mut store, id, 1, seq)
            .map_err(|error| error.to_string())?;
    }
    let spot = text
        .order
        .locate(&store, &anchor)
        .map_err(|error| error.to_string())?
        .ok_or("no anchor")?;
    let from = spot.total + 1;
    let before = store.counts();
    let through = text
        .order
        .undropped(&store, from)
        .map_err(|error| error.to_string())?;
    let read = counted(&store, before);
    if through != from + len {
        return Err(format!(
            "read-through landed at {through}, not {}",
            from + len
        ));
    }
    let before = store.counts();
    seq += 1;
    store.stamp(seq);
    text.order
        .tag(
            &mut store,
            from,
            from + len.max(1),
            Lazy {
                named: seq,
                ..Lazy::default()
            },
        )
        .map_err(|error| error.to_string())?;
    let raise = counted(&store, before);
    Ok((read, raise, order_height(&text)))
}

pub(crate) fn chains() -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let (read0, raise0, h0) = chain(0)?;
    out.push(format!(
        "g9 chain=0 read-through={read0} named-raise={raise0} order-height={h0}"
    ));
    for len in [100u64, 1_000, 10_000] {
        let (read, raise, h) = chain(len)?;
        let slack = 2 * h.saturating_sub(h0);
        out.push(format!(
            "g9 chain={len} read-through={read} (bound {}) named-raise={raise} (bound {}) order-height={h} pass={}",
            read0 + slack,
            raise0 + slack,
            read <= read0 + slack && raise <= raise0 + slack
        ));
    }
    Ok(out)
}

/// A text of `size` characters typed in runs of 1–400 by ten writers, placed as canonical ops.
fn typed(size: u64, random: &mut Random) -> Result<(Memory, Text, u64), String> {
    let mut store = Memory::new();
    let mut text = Text::new(0);
    let mut clocks = [0u64; 10];
    let mut seq = 0u64;
    let mut placed = 0u64;
    let mut last: Option<Id> = None;
    while placed < size {
        let who = random.below(10);
        let run = (1 + random.below(400)).min(size - placed);
        let first = Id {
            writer: writer(10 + who),
            clock: clocks[usize::try_from(who).unwrap_or(0)],
        };
        clocks[usize::try_from(who).unwrap_or(0)] += run;
        seq += 1;
        store.stamp(seq);
        let op = TextOp::Insert {
            left: last,
            first,
            text: "a".repeat(usize::try_from(run).unwrap_or(0)),
        };
        text.apply(&mut store, &op, Tag::new(seq, 0), None)
            .map_err(|error| error.to_string())?;
        last = Some(first.add(u32::try_from(run - 1).unwrap_or(0)));
        placed += run;
    }
    text.root(&mut store, &mut Hashes::default())
        .map_err(|error| error.to_string())?;
    Ok((store, text, seq))
}

/// Pages a delete of `len` characters touches (read and written) on a typed text of `size`,
/// and the view pages its root then hashes.
fn deleted(size: u64, len: u64) -> Result<(u64, u64), String> {
    let mut random = Random(9);
    let (mut store, mut text, seq) = typed(size, &mut random)?;
    let at = size / 2 - len / 2;
    let before = store.counts();
    let mut overlay = sequence::v2::Layer::new(&store, FOLD);
    let mut view = text.clone();
    let editor = writer(98);
    let placing = Placing {
        writer: editor,
        base: seq,
        seq: FOLD + 1,
        own: true,
        names: false,
    };
    let change = Change::Delete {
        rank: u32::try_from(at).unwrap_or(0),
        len: u32::try_from(len).unwrap_or(0),
    };
    let resolved = view
        .resolve(
            &mut overlay,
            std::slice::from_ref(&change),
            &placing,
            &mut Mint::new(editor, 0),
        )
        .map_err(|error| error.to_string())?;
    drop(overlay);
    store.stamp(seq + 1);
    let placing = Placing {
        writer: editor,
        base: seq,
        seq: seq + 1,
        own: true,
        names: true,
    };
    let mut op = 0;
    for edit in &resolved {
        text.place(&mut store, edit, &placing, &mut op)
            .map_err(|error| error.to_string())?;
    }
    let (reads, writes) = store.counts();
    let mut hashes = Hashes::default();
    text.root(&mut store, &mut hashes)
        .map_err(|error| error.to_string())?;
    Ok((reads - before.0 + writes - before.1, hashes.pages))
}

/// D12: a range delete costs O(h), whatever the range holds.
pub(crate) fn ranges() -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for size in [100_000u64, 1_000_000] {
        let mut line = format!("range-delete chars={size}:");
        for len in [10u64, 1_000, 10_000, 50_000] {
            let (touched, hashed) = deleted(size, len)?;
            write!(line, " {len} chars touch {touched} pages, hash {hashed};")
                .map_err(|error| error.to_string())?;
        }
        out.push(line);
    }
    Ok(out)
}

pub(crate) fn hashes(edits: u64) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for size in [1_000u64, 100_000, 1_000_000] {
        let mut random = Random(5);
        let (mut store, mut text, mut seq) = typed(size, &mut random)?;
        let height = u64::from(text.view.height());
        let editor = writer(99);
        let mut clock = 0u64;
        let mut typed_at = random.below(size);
        for mode in ["insert", "type", "delete"] {
            let mut pages = Vec::new();
            for _ in 0..edits {
                let len = text.view.weight();
                let change = match mode {
                    "insert" => Change::Insert {
                        rank: u32::try_from(random.below(len + 1)).unwrap_or(0),
                        text: "b".to_owned(),
                    },
                    "type" => {
                        typed_at = typed_at.min(len);
                        let change = Change::Insert {
                            rank: u32::try_from(typed_at).unwrap_or(0),
                            text: "c".to_owned(),
                        };
                        typed_at += 1;
                        change
                    }
                    _ => Change::Delete {
                        rank: u32::try_from(random.below(len)).unwrap_or(0),
                        len: 1,
                    },
                };
                // The device's write: resolved on its overlay, which hashes nothing.
                let mut overlay = sequence::v2::Layer::new(&store, FOLD);
                let mut view = text.clone();
                let placing = Placing {
                    writer: editor,
                    base: seq,
                    seq: FOLD + 1,
                    own: true,
                    names: false,
                };
                let mut mint = Mint::new(editor, clock);
                let resolved: Vec<TextEdit> = view
                    .resolve(
                        &mut overlay,
                        std::slice::from_ref(&change),
                        &placing,
                        &mut mint,
                    )
                    .map_err(|error| error.to_string())?;
                clock = mint.clock;
                seq += 1;
                store.stamp(seq);
                let mut hashes = Hashes::default();
                let placing = Placing {
                    writer: editor,
                    base: seq - 1,
                    seq,
                    own: true,
                    names: true,
                };
                let mut op = 0;
                for edit in &resolved {
                    text.place(&mut store, edit, &placing, &mut op)
                        .map_err(|error| error.to_string())?;
                }
                text.root(&mut store, &mut hashes)
                    .map_err(|error| error.to_string())?;
                pages.push(hashes.pages);
            }
            let mean = pages.iter().sum::<u64>() as f64 / pages.len().max(1) as f64;
            let max = pages.iter().copied().max().unwrap_or(0);
            let h = u64::from(text.view.height()).max(height);
            out.push(format!(
                "g15 chars={size} edit={mode} view-pages-hashed mean={mean:.2} max={max} h={h} max<=h+2={} device-hashes-per-write=0",
                max <= h + 2
            ));
        }
    }
    Ok(out)
}

/// §8.3's boundary: a record whose base is a drop's own seq. Its gap's right origin is the first
/// item after its left that it holds, which a drop at its base has taken out, and its placement
/// reads its right through drops either way.
pub(crate) fn dropcase() -> Result<Vec<String>, String> {
    let mut store = Memory::new();
    let mut text = Text::new(0);
    let typist = writer(0);
    let first = Id {
        writer: typist,
        clock: 0,
    };
    let fail = |error: sequence::Error| error.to_string();
    store.stamp(1);
    text.apply(
        &mut store,
        &TextOp::Insert {
            left: None,
            first,
            text: "abc".to_owned(),
        },
        Tag::new(1, 0),
        None,
    )
    .map_err(fail)?;
    store.stamp(2);
    let b = first.add(1);
    text.apply(
        &mut store,
        &TextOp::Delete(sequence::v2::Interval { first: b, last: b }),
        Tag::new(2, 0),
        None,
    )
    .map_err(fail)?;
    store.stamp(3);
    text.order.drop_run(&mut store, &b, 1, 3).map_err(fail)?;
    let author = writer(1);
    let placing = Placing {
        writer: author,
        base: 3,
        seq: 4,
        own: true,
        names: false,
    };
    let mut mint = Mint::new(author, 0);
    let edits = text
        .resolve(
            &mut store,
            &[Change::Insert {
                rank: 1,
                text: "X".to_owned(),
            }],
            &placing,
            &mut mint,
        )
        .map_err(fail)?;
    let short =
        |id: &Option<Id>| id.map_or_else(|| "none".to_owned(), |id| format!("{}", id.clock));
    let mut out = Vec::new();
    if let Some(TextEdit::Insert { left, right, .. }) = edits.first() {
        out.push(format!(
            "drop at 3 of b (clock 1); record at base 3 inserts after a (clock 0): left {} right {} (absent at base = drop seq: {}); text now {:?}",
            short(left),
            short(right),
            sequence::v2::absent(Some(3), 3),
            text.render(&store).map_err(fail)?
        ));
    }
    Ok(out)
}
