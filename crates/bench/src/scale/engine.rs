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
//! - `paged` (S3): `n` remote inserts applied to a text 3,000,000 long opened at its top
//!   (`Text::paged`), each in a view row of its own, then projected: per insert, the allocations
//!   the projection makes, flat, as a projection reads each row once and projects each stretch
//!   once more for each row it read, never again from the first stretch.
//! - `union` (Q5): a valid value checked against a union of `n` literals, counted in allocations.
//! - `encode` (Q4): an array of `n` nulls encoded; the allocator's bytes stay within four times
//!   the encoding, which one walk into one growing buffer keeps and a walk that first sizes the
//!   value through a stack of its nodes does not.
//! - `sweeps` (Q6): a tree of `n` nodes each holding a child, one of them another writer's
//!   holding its override, and the passes a pin's advance and a retention pass run over it
//!   (`drops`, `frames`, `tombstones`, `expire`, `purge`): they visit the sibling lists holding
//!   anything, never every one, so the order reads summed over every sibling list stay flat.
//! - `assigns` (Q7): the edits a one-field write authors against a map of `n` plain fields, in
//!   allocations.
//! - `tree clones` (Q15): a tree of `n` nodes, none persisted, cloned and placed into once, in
//!   allocations and bytes: a clone shares the items it must rebuild and the lists it must write.
//! - `members` (Q8): the edits one more member authors against a set of `n`, in allocations.
//! - `plain appends` (Q17): the edits one more value at the end authors against a list of `n`
//!   plain values, in allocations: the values written where the base holds them name its items
//!   in place, never through a key each.
//! - `settle` (Q9): a record moving `k` items of a list of plain values, each retracted since or
//!   moved since by another writer, and the laws its placements leave: linear in `k`.
//! - `overlaps` (M1): `n` stretches under `n` keys over a rich text, each overlapping every
//!   other, assigned one by one: within `n log n`, never a pass over what each scalar renders,
//!   counted in the items the mark view's and the starts' walks step onto too, so a lookup of one
//!   key that steps over the others' stretches shows.
//! - `reopened` (M2): that text persisted, opened again and typed into inside every stretch:
//!   within `n log n` too.
//! - `nested decode` (M3): the seed of a list of `n` items, each holding a text 20 long, decoded
//!   (docs/spec/fields/merge.yaml, Seed): linear in `n`, in allocations and bytes, as each text's
//!   rows join the field's one table at an amortized cost.
//! - `leaves` (Q10): a value of `n` and `10n` bytes written by a mark, a set add, a map assign, a
//!   list insert, a tree node's placement (`cycle`) and a record's size check, in the copies of its
//!   encoding each allocates and peaks at: a leaf encodes a value once, into its own buffer.
#![expect(
    clippy::cast_precision_loss,
    reason = "a measurement harness: its sizes and counts stay far below 2^52"
)]

use sequence::fold::Fold;
use sequence::v2::{
    Edit, Field, Hashes, Held, Interval, KeyedEdit, ListEdit, Map, MarkOp, Memory, Mint, Op,
    OpForm, Placing, Range, Set, Tag, Text, TextOp,
};
use sequence::{Diff, Id, Kind, Writer};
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

fn other() -> Writer {
    Writer::replica("costs other")
}

/// The order reads every sibling list of the field's list has taken so far.
fn reads(field: &Field) -> Result<u64, String> {
    Ok(field
        .list(&[])
        .map_err(fail)?
        .siblings()
        .map(|sibling| sibling.order.reads())
        .sum())
}

/// `edits` placed as `writer`'s record at `seq` on base `base`, its ids minted from `clock`.
fn placed(
    field: &mut Field,
    (writer, base, seq, clock): (Writer, u64, u64, u64),
    edits: &[Edit],
) -> Result<(), String> {
    let placing = Placing {
        writer,
        base,
        pin: base,
        seq,
        own: true,
        names: true,
    };
    field
        .place(edits, &placing, &mut Mint::new(writer, clock))
        .map(|_| ())
        .map_err(fail)
}

/// A tree of `n` nodes under its root, each holding one child, its last node retracted, and a
/// node another writer placed after that one on a branch that never saw the retraction, which
/// holds its override: a retention pass and the expiry of that writer's pin.
fn sweeps(n: u64) -> Result<Cost, String> {
    let kind = Kind::Tree(Box::new(Kind::Map(Vec::new())));
    let mut field = Field::new(&kind).map_err(fail)?;
    let node = Value::Object(Object::new());
    let mut last: Option<Id> = None;
    for at in 0..n {
        let (parent, child) = (2 * at, 2 * at + 1);
        place(
            &mut field,
            parent + 1,
            parent,
            &edit(
                Vec::new(),
                ListEdit::Place {
                    parent: None,
                    left: last,
                    values: vec![node.clone()],
                },
            ),
        )?;
        place(
            &mut field,
            child + 1,
            child,
            &edit(
                Vec::new(),
                ListEdit::Place {
                    parent: Some(id(parent)),
                    left: None,
                    values: vec![node.clone()],
                },
            ),
        )?;
        last = Some(id(parent));
    }
    let end = id(2 * n - 2);
    place(
        &mut field,
        2 * n + 1,
        2 * n,
        &edit(
            Vec::new(),
            ListEdit::Retract(Range {
                first: end,
                last: end,
                frame: 0,
            }),
        ),
    )?;
    let seq = 2 * n + 2;
    placed(
        &mut field,
        (other(), 2 * n - 1, seq, 0),
        &edit(
            Vec::new(),
            ListEdit::Place {
                parent: None,
                left: Some(end),
                values: vec![node],
            },
        ),
    )?;
    let held = field.frames().0.len();
    if held != 1 {
        return Err(format!("the tree holds {held} overrides, not one"));
    }
    let before = reads(&field)?;
    let (usage, passed) = HEAP.measure(|| -> Result<(), sequence::Error> {
        field.drops(seq, seq)?;
        drop(field.frames());
        std::hint::black_box(field.tombstones());
        field.expire(other(), seq)?;
        field.purge(seq)
    });
    passed.map_err(fail)?;
    if !field.frames().0.is_empty() {
        return Err("the expiry left the override".to_owned());
    }
    Ok(Cost {
        reads: reads(&field)? - before,
        blocks: usage.blocks,
        bytes: 0,
        steps: 0,
    })
}

/// A tree of `n` nodes each holding a child, none persisted, cloned and one more node placed on
/// the clone: what the clone and the placement allocate, which the items changed since the last
/// persist (each a leaf to rebuild, each list unsaved) must not add to.
fn trees(n: u64) -> Result<Cost, String> {
    let kind = Kind::Tree(Box::new(Kind::Map(Vec::new())));
    let mut field = Field::new(&kind).map_err(fail)?;
    let node = Value::Object(Object::new());
    let mut last: Option<Id> = None;
    for at in 0..n {
        let (parent, child) = (2 * at, 2 * at + 1);
        place(
            &mut field,
            parent + 1,
            parent,
            &edit(
                Vec::new(),
                ListEdit::Place {
                    parent: None,
                    left: last,
                    values: vec![node.clone()],
                },
            ),
        )?;
        place(
            &mut field,
            child + 1,
            child,
            &edit(
                Vec::new(),
                ListEdit::Place {
                    parent: Some(id(parent)),
                    left: None,
                    values: vec![node.clone()],
                },
            ),
        )?;
        last = Some(id(parent));
    }
    let more = edit(
        Vec::new(),
        ListEdit::Place {
            parent: None,
            left: last,
            values: vec![node],
        },
    );
    let (usage, placed) = HEAP.measure(|| {
        let mut copy = field.clone();
        place(&mut copy, 2 * n + 1, 2 * n, &more)?;
        Ok::<Field, String>(copy)
    });
    drop(placed?);
    Ok(Cost {
        reads: 0,
        blocks: usage.blocks,
        bytes: usage.allocated,
        steps: 0,
    })
}

/// A list of `k + 1` plain values, each of its first `k` items moved since its record's base: by
/// another writer after the last item (`moved`), which leaves the newest placement for the laws to
/// find beside the one the record names, or retracted. The record moving every one of them, from
/// its first placement to the start, where each lands with no scan.
fn settle(k: u64, moved: bool) -> Result<Cost, String> {
    let mut field = Field::new(&Kind::List(Box::new(Kind::Value))).map_err(fail)?;
    let clock = k + 1;
    #[expect(
        clippy::cast_possible_wrap,
        reason = "a measurement harness: `k` stays far below 2^63"
    )]
    let values = (0..=k).map(|at| Value::Int64(at as i64)).collect();
    place(
        &mut field,
        1,
        0,
        &edit(
            Vec::new(),
            ListEdit::Place {
                parent: None,
                left: None,
                values,
            },
        ),
    )?;
    let every = |left: Option<Id>| -> Vec<Edit> {
        (0..k)
            .flat_map(|at| {
                edit(
                    Vec::new(),
                    ListEdit::Move {
                        item: id(at),
                        leaves: id(at),
                        parent: None,
                        left,
                        value: None,
                    },
                )
            })
            .collect()
    };
    if moved {
        placed(&mut field, (other(), 1, 2, 0), &every(Some(id(k))))?;
    } else {
        place(
            &mut field,
            2,
            clock,
            &edit(
                Vec::new(),
                ListEdit::Retract(Range {
                    first: id(0),
                    last: id(k - 1),
                    frame: 0,
                }),
            ),
        )?;
    }
    let edits = every(None);
    let before = reads(&field)?;
    let (usage, passed) = HEAP.measure(|| placed(&mut field, (typist(), 1, 3, clock), &edits));
    passed?;
    Ok(Cost {
        reads: reads(&field)? - before,
        blocks: usage.blocks,
        bytes: 0,
        steps: 0,
    })
}

/// Both of `settle`'s records at `k`, summed.
fn settles(k: u64) -> Result<Cost, String> {
    let (moved, retracted) = (settle(k, true)?, settle(k, false)?);
    Ok(Cost {
        reads: moved.reads + retracted.reads,
        blocks: moved.blocks + retracted.blocks,
        bytes: 0,
        steps: 0,
    })
}

/// A field of `kind` holding what `held` applies, then the allocator's blocks for the edits
/// `written` authors against it.
fn authored(kind: &Kind, held: Vec<KeyedEdit>, written: &Value) -> Result<Cost, String> {
    let mut field = Field::new(kind).map_err(fail)?;
    for (at, edit) in (1..).zip(held) {
        field
            .apply(
                &Op {
                    path: Vec::new(),
                    form: OpForm::Keyed(edit),
                },
                Tag::new(at, 0),
                None,
            )
            .map_err(fail)?;
    }
    let (usage, authored) = HEAP.measure(|| Diff::edits(&field, written, typist(), 1 << 20));
    let edits = authored.map_err(fail)?;
    if edits.len() != 1 {
        return Err(format!("the write authors {} edits, not one", edits.len()));
    }
    Ok(Cost {
        reads: 0,
        blocks: usage.blocks,
        bytes: 0,
        steps: 0,
    })
}

/// A rich text `2n` long with the stretch of key `k` over ranks `k..k + n`, so every stretch
/// overlaps every other.
fn overlapping(n: u64) -> Result<Text, String> {
    let mut text = Text::rich(0);
    text.apply(
        &OpForm::Text(TextOp::Insert {
            left: None,
            first: id(0),
            text: "a".repeat(usize::try_from(2 * n).unwrap_or(0)),
        }),
        Tag::new(1, 0),
        None,
    )
    .map_err(fail)?;
    Ok(text)
}

/// The items a rich text's mark view and starts stepped onto so far.
fn stepped(text: &Text) -> u64 {
    text.rich
        .as_ref()
        .map_or(0, |rich| rich.view.steps() + rich.starts.steps())
}

/// The `n` overlapping stretches assigned one by one, summed.
fn overlaps(n: u64) -> Result<Cost, String> {
    let mut text = overlapping(n)?;
    let before = text.order.reads();
    let steps = stepped(&text);
    let (usage, marked) = HEAP.measure(|| {
        for key in 0..n {
            mark(
                &mut text,
                key,
                key + n,
                &format!("k{key}"),
                Some(Value::Boolean(true)),
            )?;
        }
        Ok::<(), String>(())
    });
    marked?;
    Ok(Cost {
        reads: text.order.reads() - before,
        blocks: usage.blocks,
        bytes: 0,
        steps: stepped(&text) - steps,
    })
}

/// The text of `overlaps` persisted, opened again from its pages and typed into at rank `n`,
/// inside every stretch.
fn reopened(n: u64) -> Result<Cost, String> {
    let mut text = overlapping(n)?;
    for key in 0..n {
        mark(
            &mut text,
            key,
            key + n,
            &format!("k{key}"),
            Some(Value::Boolean(true)),
        )?;
    }
    let mut memory = Memory::new();
    memory.stamp(1);
    let roots = text
        .persist(&mut memory, &mut Hashes::default())
        .map_err(fail)?;
    let lists = Text::read_lists(&text.lists()).map_err(|error| error.to_string())?;
    let (usage, typed) = HEAP.measure(|| {
        let mut opened = Text::open(0, &memory, &roots, lists, true).map_err(fail)?;
        insert(&mut opened, n, 10 * n, 2)?;
        Ok::<(u64, u64), String>((opened.order.reads(), stepped(&opened)))
    });
    let (reads, steps) = typed?;
    Ok(Cost {
        reads,
        blocks: usage.blocks,
        bytes: 0,
        steps,
    })
}

/// A map of `n` plain string fields, one of them written anew.
fn assigns(n: u64) -> Result<Cost, String> {
    let name = |at: u64| format!("k{at:08}");
    let held = (0..n)
        .map(|at| KeyedEdit::Assign {
            key: name(at),
            value: Value::String(format!("value {at}")),
        })
        .collect();
    let mut written: Object = (0..n)
        .map(|at| (name(at), Value::String(format!("value {at}"))))
        .collect();
    written.insert(name(n / 2), Value::String("anew".to_owned()));
    authored(&Kind::Map(Vec::new()), held, &Value::Object(written))
}

/// A set of `n` string members, one more written.
fn members(n: u64) -> Result<Cost, String> {
    let member = |at: u64| Value::String(format!("member {at}"));
    let held = (0..n)
        .map(|at| KeyedEdit::Add { value: member(at) })
        .collect();
    let mut written: Vec<Value> = (0..n).map(member).collect();
    written.push(Value::String("another".to_owned()));
    authored(&Kind::Set, held, &Value::Array(written))
}

/// A list of `n` plain values, one more written at its end.
fn appends(n: u64) -> Result<Cost, String> {
    let mut field = Field::new(&Kind::List(Box::new(Kind::Value))).map_err(fail)?;
    let value = |at: u64| Value::Int64(i64::try_from(at).unwrap_or(i64::MAX));
    let values: Vec<Value> = (0..n).map(value).collect();
    place(
        &mut field,
        1,
        0,
        &edit(
            Vec::new(),
            ListEdit::Place {
                parent: None,
                left: None,
                values: values.clone(),
            },
        ),
    )?;
    let written = Value::Array(values.into_iter().chain([value(n)]).collect());
    let (usage, authored) = HEAP.measure(|| Diff::edits(&field, &written, typist(), 1 << 20));
    if authored.map_err(fail)?.len() != 1 {
        return Err("the append authors more than one edit".to_owned());
    }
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

/// A linear gate's lines: each count at `10n` at most twenty times its count at `n`.
fn linear(item: &str, name: &str, n: u64, small: Cost, large: Cost) -> Vec<String> {
    [
        ("order reads", small.reads, large.reads),
        ("allocations", small.blocks, large.blocks),
        ("bytes allocated", small.bytes, large.bytes),
        ("view steps", small.steps, large.steps),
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
            "<= 20x",
            at10 <= 20 * at.max(1),
        )
    })
    .collect()
}

fn nested(n: u64) -> Result<Cost, String> {
    let kind = Kind::List(Box::new(Kind::Map(vec![("body".to_owned(), Kind::Text)])));
    let mut fold = Fold::new(kind.clone(), Fold::TOP);
    let items = (0..n)
        .map(|at| Value::Object(Object::from([("body", Value::String(format!("{at:020}")))])))
        .collect();
    let writer = typist();
    fold.write(None, (&writer, 1), (&writer, 0), &Value::Array(items))
        .map_err(fail)?;
    fold.settle(&writer, 1, 1).map_err(fail)?;
    let seed = fold.encode().map_err(fail)?;
    let (usage, decoded) = HEAP.measure(|| Fold::decode(kind.clone(), Fold::TOP, &seed));
    decoded.map_err(fail)?;
    Ok(Cost {
        reads: 0,
        blocks: usage.blocks,
        bytes: usage.allocated,
        steps: 0,
    })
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
    text.project(&sequence::v2::store::Memory::default())
        .map_err(fail)?;
    let (reads, steps) = (text.order.reads(), text.stretches());
    let gap = LONG / n;
    for (seq, at) in (2..).zip(0..n) {
        let place = (at * 7_919) % n;
        insert(&mut text, place * gap, LONG + at, seq)?;
    }
    text.project(&sequence::v2::store::Memory::default())
        .map_err(fail)?;
    Ok(Cost {
        reads: (text.order.reads() - reads).div_ceil(n),
        blocks: 0,
        bytes: 0,
        steps: (text.stretches() - steps).div_ceil(n),
    })
}

/// A text 3,000,000 long persisted and opened at its top, `n` remote inserts applied to it, each
/// in a view row of its own (a row holds about `BUDGET` bytes of pages), in an order that
/// scatters them, then projected: the mean per insert of the projection's allocations.
fn paged(n: u64) -> Result<Cost, String> {
    const LONG: u64 = 3_000_000;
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
    let mut memory = Memory::new();
    memory.stamp(1);
    let roots = text
        .persist(&mut memory, &mut Hashes::default())
        .map_err(fail)?;
    let lists = (Held::default(), Held::default());
    let mut text = Text::paged(0, &memory, &roots, lists, false).map_err(fail)?;
    let gap = LONG / n;
    for (seq, at) in (2..).zip(0..n) {
        let rank = (at * 7_919) % n * gap;
        text.reach(&memory, |text| {
            let left = match rank.checked_sub(1) {
                Some(before) => text.order.seek_visible(before)?.map(|spot| spot.id()),
                None => None,
            };
            text.apply(
                &OpForm::Text(TextOp::Insert {
                    left,
                    first: id(LONG + at),
                    text: "k".to_owned(),
                }),
                Tag::new(seq, 0),
                None,
            )
        })
        .map_err(fail)?;
    }
    let (usage, projected) = HEAP.measure(|| text.project(&memory));
    projected.map_err(fail)?;
    Ok(Cost {
        reads: 0,
        blocks: usage.blocks.div_ceil(n),
        bytes: 0,
        steps: 0,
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
    let (usage, refusal) = HEAP.measure(|| validator.refusal(&row, "documents", &|_| None));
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

/// A list of `kind` holding nothing, then the allocator's work placing one item of `value` in it.
fn inserted(kind: &Kind, value: Value) -> Result<heap::Usage, String> {
    let mut field = Field::new(kind).map_err(fail)?;
    let edits = edit(
        Vec::new(),
        ListEdit::Place {
            parent: None,
            left: None,
            values: vec![value],
        },
    );
    let (usage, done) = HEAP.measure(|| place(&mut field, 1, 0, &edits));
    done?;
    Ok(usage)
}

/// A value of `n` bytes written into a leaf by a mark, a set, a map, a list, a tree (the kinds
/// harness's `cycle`) and the size check of a record's write: what the allocator did in each, and
/// the encoding's size. A set member is also its own key, which the leaf names and the tree
/// searches by.
fn leaves(n: u64) -> Result<Vec<(&'static str, heap::Usage, u64)>, String> {
    let value = Value::Bytes(vec![7; usize::try_from(n).unwrap_or(0)]);
    let size = value.encode().len() as u64;
    let mut text = Text::rich(0);
    text.apply(
        &OpForm::Text(TextOp::Insert {
            left: None,
            first: id(0),
            text: "a".repeat(100),
        }),
        Tag::new(1, 0),
        None,
    )
    .map_err(fail)?;
    let input = value.clone();
    let (marked, done) = HEAP.measure(|| mark(&mut text, 10, 20, "k", Some(input)));
    done?;
    let mut set = Set::new(0);
    let added = KeyedEdit::Add {
        value: value.clone(),
    };
    let (member, done) = HEAP.measure(|| set.apply(&added, 0));
    done.map_err(fail)?;
    let mut map = Map::new(0, std::sync::Arc::from([])).map_err(fail)?;
    let input = value.clone();
    let (assigned, done) = HEAP.measure(|| map.assign("k", input));
    done.map_err(fail)?;
    let item = inserted(&Kind::List(Box::new(Kind::Value)), value.clone())?;
    let mut node = Object::new();
    node.insert("v", value);
    let cycle = inserted(
        &Kind::Tree(Box::new(Kind::Map(Vec::new()))),
        Value::Object(node),
    )?;
    Ok(vec![
        ("mark", marked, size),
        ("set add", member, size),
        ("map assign", assigned, size),
        ("list insert", item, size),
        ("cycle", cycle, size),
    ])
}

/// A leaf's copies of its value at `n` and `10n` bytes: what an operation allocates and peaks at
/// more for the larger value, over its encoding's growth, so what holds no value (the view's
/// pages, the order's runs) counts nowhere. Its allocations stay the same at both sizes.
fn leaf_lines(n: u64) -> Result<Vec<String>, String> {
    let (small, large) = (leaves(n)?, leaves(10 * n)?);
    let mut out = Vec::new();
    for ((name, small, small_size), (_, large, large_size)) in small.into_iter().zip(large) {
        let copies = match name {
            "map assign" => 1,
            "cycle" => 3,
            _ => 2,
        };
        let grown = large_size.saturating_sub(small_size);
        let bound = format!("<= {copies}x the encoding's growth");
        for (unit, at, at10) in [
            ("bytes allocated", small.allocated, large.allocated),
            ("peak bytes", small.peak, large.peak),
        ] {
            out.push(super::gate(
                "Q10",
                name,
                unit,
                (n, 10 * n),
                (at, at10),
                &bound,
                at10.saturating_sub(at) <= copies * grown,
            ));
        }
        out.push(super::gate(
            "Q10",
            name,
            "allocations",
            (n, 10 * n),
            (small.blocks, large.blocks),
            "equal",
            small.blocks == large.blocks,
        ));
    }
    Ok(out)
}

pub(crate) fn run() -> Result<Vec<String>, String> {
    Ok([
        line(16, "purge", 1_000, purge(1_000)?, purge(10_000)?),
        line(12, "keys", 20, keys(20)?, keys(200)?),
        line(13, "rich", 20_000, rich(20_000)?, rich(200_000)?),
        line(19, "scans", 600, scans(600)?, scans(6_000)?),
        line(20, "clones", 100_000, clones(100_000)?, clones(1_000_000)?),
        line("S1", "scatter", 18, scatter(18)?, scatter(180)?),
        line("S3", "paged", 10, paged(10)?, paged(100)?),
        line("Q5", "union", 100, union(100), union(1_000)),
        encode_lines(100_000),
        line("Q6", "sweeps", 600, sweeps(600)?, sweeps(6_000)?),
        line("Q7", "assigns", 100, assigns(100)?, assigns(1_000)?),
        line("Q15", "tree clones", 600, trees(600)?, trees(6_000)?),
        line("Q8", "members", 500, members(500)?, members(5_000)?),
        line("Q17", "plain appends", 800, appends(800)?, appends(8_000)?),
        linear("Q9", "settle", 1_000, settles(1_000)?, settles(10_000)?),
        linear("M1", "overlaps", 50, overlaps(50)?, overlaps(500)?),
        linear("M2", "reopened", 50, reopened(50)?, reopened(500)?),
        linear("M3", "nested decode", 800, nested(800)?, nested(8_000)?),
        leaf_lines(1_000)?,
    ]
    .concat())
}
