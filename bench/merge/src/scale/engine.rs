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
//! - `second`: what a row written beside a peer's edit not logged costs to work out without it
//!   (docs/spec/fields/log.yaml, Second), counted in the fold's own work: typed before that edit where
//!   `n` characters were each typed at one spot, typed on either side of an unlogged paste of `n`
//!   characters, deleted with it, and typed after `n` of her own whose row has no such form. And what the log shows of two rows she wrote after that edit, the
//!   later one before the earlier, beside another writer's: the same text in every order they arrive.

use sequence::fold::{Change, Fold, Frontier, PENDING, Row, Second};
use sequence::{Id, Kind, Writer};
use value::{Object, Owned, Validator, Value};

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
    let (usage, refusal) = HEAP
        .measure(|| validator.refusal(&row, &|_, _| Ok::<_, std::convert::Infallible>(Owned::Own)));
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

/// Where her row stands by the edit not logged.
#[derive(Clone, Copy)]
enum Beside {
    Before,
    After,
    Over,
}

/// Her row in "a", `typed` characters each typed right after it, all logged, and `pasted` of a peer's
/// put there and not logged: what working out its second form took, that form checked.
fn second(typed: u64, pasted: usize, beside: Beside) -> Result<Cost, String> {
    let text = |value: String| Value::String(value);
    let (base, bob, alice) = (typist(), Writer::replica("bob"), Writer::replica("alice"));
    let mut fold = Fold::new(Kind::Text, Fold::TOP);
    let logged: String = (0..typed)
        .rev()
        .map(|at| if at % 2 == 0 { 'x' } else { 'y' })
        .collect();
    for at in 0..=typed {
        let kept = usize::try_from(typed - at).unwrap_or(0);
        let value = text(format!("a{}", logged.get(kept..).unwrap_or("")));
        fold.write(None, (&base, at + 1), (&base, at), &value)
            .map_err(fail)?;
        fold.settle(&base, at + 1, at + 1).map_err(fail)?;
    }
    let paste = "b".repeat(pasted);
    let mut write = |writer: &Writer, value: String| {
        let frontier = fold.frontier();
        let ops = fold
            .write(None, (writer, 1), (writer, 0), &text(value))
            .map_err(fail)?;
        Ok::<_, String>(Row {
            writer: *writer,
            counter: 1,
            stamp: PENDING,
            frontier,
            ops,
        })
    };
    write(&bob, format!("a{paste}{logged}"))?;
    let hers = write(
        &alice,
        match beside {
            Beside::Before => format!("ah{paste}{logged}"),
            Beside::After => format!("a{paste}h{logged}"),
            Beside::Over => format!("a{}", logged.get(1..).unwrap_or("")),
        },
    )?;
    let before = fold.work;
    let without = fold
        .second(&alice, 1, &mut |_, below| below)
        .map_err(fail)?;
    let after = fold.work;
    let Second::Either(delta) = without else {
        return Err("a row beside an edit not logged has no second form".to_owned());
    };
    let held = matches!(beside, Beside::Over);
    if !delta.changes.iter().any(|(_, change)| match change {
        Change::Place { left, right, .. } => !held && left.is_some() && right.is_some(),
        Change::Range { .. } => held,
        _ => false,
    }) || delta.derive(&hers).frontier == Frontier::default()
    {
        return Err(format!(
            "a second form other than its case's: {:?}",
            delta.changes
        ));
    }
    Ok(Cost {
        reads: after.sought - before.sought,
        steps: after.steps + after.passed - before.steps - before.passed,
        ..Cost::default()
    })
}

/// Her character after `pasted` of her own, whose row also put a number in a peer's item not logged
/// and so has no second form: what working out hers took, which stands right after the logged "a".
fn alone(pasted: usize) -> Result<Cost, String> {
    let numbers = Kind::List(Box::new(Kind::Value));
    let item = Kind::Map(vec![("sub".to_owned(), numbers)]);
    let kind = Kind::Map(vec![
        ("body".to_owned(), Kind::Text),
        ("items".to_owned(), Kind::List(Box::new(item))),
    ]);
    let row = |body: String, items: Vec<Value>| {
        Value::Object(Object::from([
            ("body", Value::String(body)),
            ("items", Value::Array(items)),
        ]))
    };
    let listed = |fold: &mut Fold| match fold.value(None).map_err(fail)? {
        Value::Object(mut shown) => match shown.remove("items") {
            Some(Value::Array(items)) => Ok(items),
            _ => Err("no items shown".to_owned()),
        },
        _ => Err("no object shown".to_owned()),
    };
    let numbered = |item: Option<Value>, numbers: &[f64]| {
        let mut item = match item {
            Some(Value::Object(item)) => item,
            _ => Object::default(),
        };
        let numbers = numbers.iter().map(|n| Value::Float64(*n)).collect();
        item.insert("sub".to_owned(), Value::Array(numbers));
        vec![Value::Object(item)]
    };
    let (base, bob, alice) = (typist(), Writer::replica("bob"), Writer::replica("alice"));
    let mut fold = Fold::new(kind, Fold::TOP);
    fold.write(
        None,
        (&base, 1),
        (&base, 0),
        &row("a".to_owned(), Vec::new()),
    )
    .map_err(fail)?;
    fold.settle(&base, 1, 1).map_err(fail)?;
    let paste = "h".repeat(pasted);
    let clock = 10 + pasted as u64;
    fold.write(
        None,
        (&bob, 1),
        (&bob, 0),
        &row("a".to_owned(), numbered(None, &[1.0])),
    )
    .map_err(fail)?;
    let his = listed(&mut fold)?.pop();
    fold.write(
        None,
        (&alice, 1),
        (&alice, 0),
        &row(format!("a{paste}"), numbered(his, &[1.0, 2.0])),
    )
    .map_err(fail)?;
    if fold
        .second(&alice, 1, &mut |_, below| below)
        .map_err(fail)?
        != Second::Sole
    {
        return Err("a row inside an item not logged has a second form".to_owned());
    }
    let items = listed(&mut fold)?;
    fold.write(
        None,
        (&alice, 2),
        (&alice, clock),
        &row(format!("a{paste}i"), items),
    )
    .map_err(fail)?;
    let before = fold.work;
    let without = fold
        .second(&alice, 2, &mut |_, below| below)
        .map_err(fail)?;
    let after = fold.work;
    let logged = Id {
        writer: base,
        clock: 0,
    };
    let stands = matches!(&without, Second::Either(delta) if delta.changes.iter().any(|(_, change)|
        matches!(change, Change::Place { left: Some(left), right: None, .. } if *left == logged)));
    if !stands {
        return Err(format!(
            "a second form other than after the logged one: {without:?}"
        ));
    }
    Ok(Cost {
        reads: after.sought - before.sought,
        steps: after.steps + after.passed - before.steps - before.passed,
        ..Cost::default()
    })
}

/// "a" logged, a peer's "b" after it not logged, then her "x" after the "b" and her "y" between the
/// two, and another writer's "z" after the "a": the texts the log shows as hers, in their second
/// forms, and that one arrive in each order.
fn arrived() -> Result<std::collections::BTreeSet<String>, String> {
    let text = |value: &str| Value::String(value.to_owned());
    let [base, bob, alice, carol] = ["base", "bob", "alice", "carol"].map(Writer::replica);
    let logged = || {
        let mut fold = Fold::new(Kind::Text, Fold::TOP);
        fold.write(None, (&base, 1), (&base, 0), &text("a"))?;
        fold.settle(&base, 1, 1)?;
        Ok(fold)
    };
    let write = |fold: &mut Fold, (writer, counter): (&Writer, u64), clock, value: &str| {
        let mut frontier = fold.frontier();
        if counter > 1 {
            frontier.raise(*writer, counter - 1);
        }
        let ops = fold.write(None, (writer, counter), (writer, clock), &text(value))?;
        Ok(Row {
            writer: *writer,
            counter,
            stamp: PENDING,
            frontier,
            ops,
        })
    };
    let mut screen = logged().map_err(fail)?;
    write(&mut screen, (&bob, 1), 0, "ab").map_err(fail)?;
    let mut hers = Vec::new();
    for (counter, clock, value) in [(1, 0, "abx"), (2, 100, "abyx")] {
        let row = write(&mut screen, (&alice, counter), clock, value).map_err(fail)?;
        let without = screen
            .second(&alice, counter, &mut |_, below| below)
            .map_err(fail)?;
        let Second::Either(delta) = without else {
            return Err("a row after an edit not logged has no second form".to_owned());
        };
        hers.push(delta.derive(&row));
    }
    let another = write(&mut logged().map_err(fail)?, (&carol, 1), 50, "az").map_err(fail)?;
    let [first, later] = hers.as_slice() else {
        return Err("she wrote other than twice".to_owned());
    };
    [
        [&another, first, later],
        [first, &another, later],
        [first, later, &another],
    ]
    .into_iter()
    .map(|order| {
        let mut fold = logged()?;
        for (stamp, row) in (2..).zip(order) {
            fold.apply(&Row {
                stamp,
                ..row.clone()
            })?;
        }
        Ok(match fold.value(None)? {
            Value::String(shown) => shown,
            _ => String::new(),
        })
    })
    .collect::<Result<_, sequence::Error>>()
    .map_err(fail)
}

fn seconds() -> Result<Vec<String>, String> {
    let mut lines = line(
        "second",
        "typed before an unlogged edit, where the text was typed at one spot",
        100,
        second(100, 1, Beside::Before)?,
        second(1_000, 1, Beside::Before)?,
    );
    for (name, beside) in [
        ("typed before an unlogged paste", Beside::Before),
        ("typed after an unlogged paste", Beside::After),
        ("deleted with an unlogged paste", Beside::Over),
    ] {
        let [small, large] = [second(10, 1_000, beside)?, second(10, 10_000, beside)?];
        lines.extend(line("second", name, 1_000, small, large));
    }
    lines.extend(line(
        "second",
        "typed after her own paste, whose row has no second form",
        1_000,
        alone(1_000)?,
        alone(10_000)?,
    ));
    let shown = arrived()?.len() as u64;
    lines.push(super::gate(
        "second",
        "texts shown of second forms and another's row as they arrive in each order",
        "texts",
        (3, 3),
        (shown, shown),
        "= 1",
        shown == 1,
    ));
    Ok(lines)
}

pub(crate) fn run() -> Result<Vec<String>, String> {
    Ok([
        line("Q5", "union", 100, union(100), union(1_000)),
        encode_lines(100_000),
        linear("M3", "nested decode", 800, nested(800)?, nested(8_000)?),
        seconds()?,
    ]
    .concat())
}
