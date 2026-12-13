//! The engine's paths the quadratics audit found growing with what a field held, each run at `n`
//! and `10n` and counted in the allocator's blocks and bytes. A path is flat when an operation at
//! `10n` costs at most twice what it costs at `n`.
//!
//! - `union` (Q5): a valid value checked against a union of `n` literals, counted in allocations.
//! - `encode` (Q4): an array of `n` nulls encoded; the allocator's bytes stay within four times
//!   the encoding, which one walk into one growing buffer keeps and a walk that first sizes the
//!   value through a stack of its nodes does not.
//! - `nested decode` (M3): the seed of a list of `n` items, each holding a text 20 long, decoded
//!   (docs/spec/fields/merge.yaml, Seed): linear in `n`, in allocations and bytes, as each text's
//!   rows join the field's one table at an amortized cost.

use sequence::fold::Fold;
use sequence::{Kind, Writer};
use value::{Object, Validator, Value};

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

fn typist() -> Writer {
    Writer::replica("costs typist")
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
    let (usage, refusal) = HEAP.measure(|| {
        validator.refusal(&row, "documents", &|_| {
            Ok::<_, std::convert::Infallible>(None)
        })
    });
    assert!(matches!(refusal, Ok(None)), "the value holds the union");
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
        line("Q5", "union", 100, union(100), union(1_000)),
        encode_lines(100_000),
        linear("M3", "nested decode", 800, nested(800)?, nested(8_000)?),
    ]
    .concat())
}
