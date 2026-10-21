//! The engine's paths the quadratics audit found growing with what a field held, each run at `n`
//! and `10n` and counted: the order's descents (`Order::reads`) and the allocator's blocks. A
//! path is flat when an operation at `10n` costs at most twice what it costs at `n`.
//!
//! - `purge` (audit 16): one purge call that may take one of `n` dropped runs.
//! - `keys` (12): a keystroke into a rich text holding a stretch under each of `n` mark keys.
//! - `rich` (13): the write law's compile of a keystroke into a rich text `n` long holding 100
//!   marks.
//! - `scans` (19): a field of `n` list items, each a container, and the passes an answer step runs
//!   over it (`drops`, `frames`, `expire`, `purge`) once one item has changed.
//! - `clones` (20): a text `n` long typed apart and persisted, cloned, typed into once and
//!   persisted again, counted in the bytes it allocates too.
//! - `scatter` (S1): `n` remote inserts applied to a text 100,000 long at ranks farther apart than
//!   a projection joins, in an order that scatters them, then projected: per insert, the order's
//!   descents and the steps its changed stretches take, which no later stretch may add to.
//! - `union` (Q5): a valid value checked against a union of `n` literals, counted in allocations.
//! - `encode` (Q4): an array of `n` nulls encoded; the allocator's bytes stay within four times
//!   the encoding, which one walk into one growing buffer keeps and a walk that first sizes the
//!   value through a stack of its nodes does not.
#![expect(
    clippy::cast_precision_loss,
    reason = "a measurement harness: its sizes and counts stay far below 2^52"
)]

use sequence::v2::{
    Field, Hashes, Interval, ListEdit, MarkOp, Memory, Op, OpForm, Tag, Text, TextOp,
};
use sequence::{Diff, Id, Kind};
use value::{Object, Validator, Value};

use super::costs::{edit, id, mark, place, typist};
use crate::HEAP;

/// What an operation cost: the order's descents and the allocator's blocks, for a copy the
/// bytes it allocated, and for a text's remote edits the steps its changed stretches took.
#[derive(Clone, Copy, Default)]
struct Cost {
    reads: u64,
    blocks: u64,
    bytes: u64,
    steps: u64,
}

#[expect(
    clippy::needless_pass_by_value,
    reason = "`map_err` hands the error over by value"
)]
fn fail(error: sequence::Error) -> String {
    error.to_string()
}

fn insert(text: &mut Text, rank: u64, clock: u64, seq: u64) -> Result<(), String> {
    let left = match rank {
        0 => None,
        rank => Some(
            text.order
                .seek_visible(rank - 1)
                .map_err(fail)?
                .ok_or("a rank past the text")?
                .id(),
        ),
    };
    text.apply(
        &OpForm::Text(TextOp::Insert {
            left,
            first: id(clock),
            text: "k".to_owned(),
        }),
        Tag::new(seq, 0),
        None,
    )
    .map_err(fail)
}

/// `n` dropped runs, each one deleted character between two kept ones, the first dropped before
/// the rest: one purge call at a pin that lets go of the first alone.
fn purge(n: u64) -> Result<Cost, String> {
    let mut text = Text::new(0);
    let body: String = "ab".repeat(usize::try_from(n).unwrap_or(0));
    text.apply(
        &OpForm::Text(TextOp::Insert {
            left: None,
            first: id(0),
            text: body,
        }),
        Tag::new(1, 0),
        None,
    )
    .map_err(fail)?;
    let mut seq = 1;
    let mut dropped = Vec::new();
    for at in 0..n {
        let gone = id(2 * at + 1);
        seq += 1;
        text.apply(
            &OpForm::Text(TextOp::Delete(Interval {
                first: gone,
                last: gone,
            })),
            Tag::new(seq, 0),
            None,
        )
        .map_err(fail)?;
        dropped.push((gone, 1));
    }
    // The first run is dropped before the rest, so a purge at its seq may take it alone.
    let rest = dropped.split_off(1);
    seq += 1;
    let first = seq;
    text.apply(&OpForm::Drop(dropped), Tag::new(seq, 0), None)
        .map_err(fail)?;
    seq += 1;
    text.apply(&OpForm::Drop(rest), Tag::new(seq, 0), None)
        .map_err(fail)?;
    let before = text.order.reads();
    let (usage, purged) = HEAP.measure(|| text.purge(first));
    purged.map_err(fail)?;
    Ok(Cost {
        reads: text.order.reads() - before,
        blocks: usage.blocks,
        bytes: 0,
        steps: 0,
    })
}

/// A rich text of 20,000 characters with a stretch of five under each of `n` keys, spread over
/// its first half: the mean of 200 keystrokes at places drawn over its second half, which no
/// stretch meets, so only the keys a keystroke could meet may cost it anything.
fn keys(n: u64) -> Result<Cost, String> {
    let size = 20_000u64;
    let mut text = Text::rich(0);
    text.apply(
        &OpForm::Text(TextOp::Insert {
            left: None,
            first: id(0),
            text: "a".repeat(usize::try_from(size).unwrap_or(0)),
        }),
        Tag::new(1, 0),
        None,
    )
    .map_err(fail)?;
    for key in 0..n {
        let from = (key * 7_919) % (size / 2 - 5);
        mark(
            &mut text,
            from,
            from + 5,
            &format!("k{key}"),
            Some(Value::Boolean(true)),
        )?;
    }
    let (mut reads, mut blocks) = (0, 0);
    for (seq, at) in (11..).zip(0..200u64) {
        let rank = size / 2 + (at * 104_729) % (size / 2);
        let before = text.order.reads();
        let (usage, typed) = HEAP.measure(|| insert(&mut text, rank, size + at, seq));
        typed?;
        reads += text.order.reads() - before;
        blocks += usage.blocks;
    }
    Ok(Cost {
        reads: reads / 200,
        blocks: blocks / 200,
        bytes: 0,
        steps: 0,
    })
}

/// A rich text of `n` characters holding 100 marks over three keys: the write law's compile of
/// one character inserted in the middle, which may cost the value's size but no mark map a
/// character.
fn rich(n: u64) -> Result<Cost, String> {
    let size = n;
    let mut field = Field::new(&Kind::Rich).map_err(fail)?;
    let mut text = Text::rich(0);
    let mut ops = vec![OpForm::Text(TextOp::Insert {
        left: None,
        first: id(0),
        text: "a".repeat(usize::try_from(size).unwrap_or(0)),
    })];
    text.apply(&ops[0], Tag::new(1, 0), None).map_err(fail)?;
    for at in 0..100 {
        let from = (at * 7_919) % (size - 5);
        let first = text
            .order
            .seek_visible(from)
            .map_err(fail)?
            .ok_or("past")?
            .id();
        let last = text
            .order
            .seek_visible(from + 2)
            .map_err(fail)?
            .ok_or("past")?
            .id();
        let op = OpForm::Mark(MarkOp {
            interval: Interval { first, last },
            key: ["b", "i", "u"][usize::try_from(at % 3).unwrap_or(0)].to_owned(),
            value: Some(Value::Boolean(true)),
        });
        text.apply(&op, Tag::new(at + 2, 0), None).map_err(fail)?;
        ops.push(op);
    }
    for (at, form) in ops.into_iter().enumerate() {
        field
            .apply(
                &Op {
                    path: Vec::new(),
                    form,
                },
                Tag::new(u64::try_from(at).unwrap_or(0) + 1, 0),
                None,
            )
            .map_err(fail)?;
    }
    let mut written = field.value().map_err(fail)?;
    // One character inserted in the middle, every mark past it moved along.
    let caret = usize::try_from(size / 2).unwrap_or(0);
    if let Value::Object(fields) = &mut written {
        if let Some(Value::String(mut body)) = fields.get("text").cloned() {
            body.insert(caret, 'k');
            fields.insert("text", Value::String(body));
        }
        if let Some(Value::Array(marks)) = fields.get("marks").cloned() {
            let moved = marks
                .into_iter()
                .map(|mark| match mark {
                    Value::Object(mut mark) => {
                        for end in ["from", "to"] {
                            if let Some(Value::Float64(at)) = mark.get(end).cloned() {
                                if at >= caret as f64 {
                                    mark.insert(end, Value::Float64(at + 1.0));
                                }
                            }
                        }
                        Value::Object(mark)
                    }
                    other => other,
                })
                .collect();
            fields.insert("marks", Value::Array(moved));
        }
    }
    let (usage, compiled) = HEAP.measure(|| Diff::edits(&field, &written, typist(), 1 << 20));
    compiled.map_err(fail)?;
    Ok(Cost {
        reads: 0,
        blocks: usage.blocks,
        bytes: 0,
        steps: 0,
    })
}

/// A list of `n` items, each a map holding a count, every item placed and one item's count
/// changed since: the passes an answer step runs over the field.
fn scans(n: u64) -> Result<Cost, String> {
    let kind = Kind::List(Box::new(Kind::Map(vec![("n".to_owned(), Kind::Count)])));
    let mut field = Field::new(&kind).map_err(fail)?;
    let item = Value::Object(Object::from([("v", Value::Float64(1.0))]));
    let mut last: Option<Id> = None;
    for at in 0..n {
        place(
            &mut field,
            at + 1,
            at,
            &edit(
                Vec::new(),
                ListEdit::Place {
                    parent: None,
                    left: last,
                    values: vec![item.clone()],
                },
            ),
        )?;
        last = Some(id(at));
    }
    let seq = n;
    let (usage, passed) = HEAP.measure(|| -> Result<(), sequence::Error> {
        field.drops(seq, seq)?;
        let (overrides, marks) = field.frames();
        drop((overrides, marks));
        field.expire(typist(), seq)?;
        field.purge(seq)
    });
    passed.map_err(fail)?;
    Ok(Cost {
        reads: 0,
        blocks: usage.blocks,
        bytes: 0,
        steps: 0,
    })
}

/// A gate's lines, as `run.ts --race scale` reads them (`gate` and its JSON): one for each count
/// it measured, each flat when its count at `10n` is at most twice its count at `n`.
fn line(
    item: impl std::fmt::Display + Copy,
    name: &str,
    n: u64,
    small: Cost,
    large: Cost,
) -> Vec<String> {
    [
        ("order reads", small.reads, large.reads),
        ("allocations", small.blocks, large.blocks),
        ("bytes allocated", small.bytes, large.bytes),
        ("stretch steps", small.steps, large.steps),
    ]
    .into_iter()
    .filter(|(_, at, at10)| *at > 0 || *at10 > 0)
    .map(|(unit, at, at10)| {
        super::gate(
            item,
            name,
            unit,
            (n, 10 * n),
            (at, at10),
            "<= 2x",
            at10 <= 2 * at.max(1),
        )
    })
    .collect()
}

/// A text of `n` characters typed apart and persisted, cloned, typed into once and persisted again: what the clone and the write
/// copy, the path to what they change and never a table of the text.
fn clones(n: u64) -> Result<Cost, String> {
    let mut text = Text::new(0);
    for at in 0..n {
        insert(&mut text, 0, at, at + 1)?;
    }
    let mut memory = Memory::new();
    memory.stamp(1);
    text.persist(&mut memory, &mut Hashes::default())
        .map_err(fail)?;
    let (usage, typed) = HEAP.measure(|| {
        let mut copy = text.clone();
        insert(&mut copy, n / 2, n, n + 1)?;
        copy.persist(&mut memory, &mut Hashes::default())
            .map_err(fail)?;
        Ok::<(), String>(())
    });
    typed?;
    Ok(Cost {
        reads: 0,
        blocks: usage.blocks,
        bytes: usage.allocated,
        steps: 0,
    })
}

/// A text 100,000 long applied `n` remote inserts at ranks spread over it, each farther from the
/// next than a projection joins, in an order that scatters them, then projected: the mean per
/// insert of the order's descents and of the steps the changed stretches take.
fn scatter(n: u64) -> Result<Cost, String> {
    const LONG: u64 = 100_000;
    let mut text = Text::new(0);
    text.apply(
        &OpForm::Text(TextOp::Insert {
            left: None,
            first: id(0),
            text: "a".repeat(usize::try_from(LONG).unwrap_or(0)),
        }),
        Tag::new(1, 0),
        None,
    )
    .map_err(fail)?;
    text.project().map_err(fail)?;
    let (reads, steps) = (text.order.reads(), text.stretches());
    let gap = LONG / n;
    for (seq, at) in (2..).zip(0..n) {
        let place = (at * 7_919) % n;
        insert(&mut text, place * gap, LONG + at, seq)?;
    }
    text.project().map_err(fail)?;
    Ok(Cost {
        reads: (text.order.reads() - reads).div_ceil(n),
        blocks: 0,
        bytes: 0,
        steps: (text.stretches() - steps).div_ceil(n),
    })
}

/// A row whose one field is held by a union of `n` literals, which the value equals the last of.
fn union(n: u64) -> Cost {
    let members = (0..n)
        .map(|at| {
            Value::Object(Object::from([
                ("type", Value::String("literal".to_owned())),
                ("value", Value::String(format!("member {at}"))),
            ]))
        })
        .collect();
    let field = Value::Object(Object::from([
        (
            "fieldType",
            Value::Object(Object::from([
                ("type", Value::String("union".to_owned())),
                ("value", Value::Array(members)),
            ])),
        ),
        ("optional", Value::Boolean(false)),
    ]));
    let validator = Validator::compile(
        &Value::Object(Object::from([
            ("type", Value::String("object".to_owned())),
            ("value", Value::Object(Object::from([("kind", field)]))),
        ])),
        &[],
    );
    let row = Value::Object(Object::from([(
        "kind",
        Value::String(format!("member {}", n - 1)),
    )]));
    let (usage, refusal) = HEAP.measure(|| validator.refusal(&row, "documents"));
    assert!(refusal.is_none(), "the value holds the union");
    Cost {
        reads: 0,
        blocks: usage.blocks,
        bytes: 0,
        steps: 0,
    }
}

/// An array of `n` nulls encoded: the bytes the allocator was asked for, and the encoding's.
fn encode(n: u64) -> (u64, u64) {
    let value = Value::Array(vec![Value::Null; usize::try_from(n).unwrap_or(0)]);
    let (usage, bytes) = HEAP.measure(|| value.encode());
    (usage.allocated, bytes.len() as u64)
}

fn encode_lines(n: u64) -> Vec<String> {
    let ((small, small_bytes), (large, large_bytes)) = (encode(n), encode(10 * n));
    vec![super::gate(
        "Q4",
        "encode",
        "bytes allocated",
        (n, 10 * n),
        (small, large),
        "<= 4x the encoding",
        small <= 4 * small_bytes && large <= 4 * large_bytes,
    )]
}

pub(crate) fn run() -> Result<Vec<String>, String> {
    Ok([
        line(16, "purge", 1_000, purge(1_000)?, purge(10_000)?),
        line(12, "keys", 20, keys(20)?, keys(200)?),
        line(13, "rich", 20_000, rich(20_000)?, rich(200_000)?),
        line(19, "scans", 600, scans(600)?, scans(6_000)?),
        line(20, "clones", 100_000, clones(100_000)?, clones(1_000_000)?),
        line("S1", "scatter", 18, scatter(18)?, scatter(180)?),
        line("Q5", "union", 100, union(100), union(1_000)),
        encode_lines(100_000),
    ]
    .concat())
}
