//! `reach <n>`: one record that writes a list of `n` items, each a map holding a text, from empty,
//! at `n` and ten times it, on the counting allocator: the writer's `write` and `settle`, and
//! another device's `apply` of the row as a reopen replays it. Each phase prints its bytes and
//! blocks allocated an op, and the live bytes an item the applied fold holds, by part. The record
//! reaches one text an item, so every phase is red when its bytes or blocks an op grow past three
//! times from `n` to `10n`. The `replace` phase settles such a record while it is still pending
//! with one more op, a delete in a text another writer placed, so its reach gains a path as its
//! ops are reseated (`arch/review-wqreach.md`, Q4).
use std::collections::BTreeMap;

use sequence::fold::{Fold, Row};
use sequence::{Change, Edit, Kind, Step, Writer};
use serde_json::json;
use value::{Object, Value};

use super::resident::{fail, per};

type Fail = Box<dyn std::error::Error>;

const PHASES: [&str; 4] = ["write", "settle", "apply", "replace"];

fn kind() -> Kind {
    Kind::List(Box::new(Kind::Map(vec![("body".to_owned(), Kind::Text)])))
}

fn case(n: u64) -> Result<serde_json::Value, Fail> {
    let items = (0..n)
        .map(|at| Value::Object(Object::from([("body", Value::String(format!("{at:020}")))])))
        .collect();
    let written = Value::Array(items);
    let writer = Writer::replica("reach writer");
    let mut fold = Fold::new(kind(), Fold::TOP);
    let frontier = fold.frontier();
    let (wrote, ops) =
        crate::HEAP.measure(|| fold.write(None, (&writer, 1), (&writer, 0), &written));
    let ops = ops.map_err(fail)?;
    let (settled, done) = crate::HEAP.measure(|| fold.settle(&writer, 1, 1));
    done.map_err(fail)?;
    let row = Row {
        writer,
        counter: 1,
        stamp: 1,
        frontier,
        ops,
    };
    let count = row.ops.len();
    let mut other = Fold::new(kind(), Fold::TOP);
    let (applied, done) = crate::HEAP.measure(|| other.apply(&row));
    done.map_err(fail)?;
    let one = fold.value(None).map_err(fail)?.encode() == other.value(None).map_err(fail)?.encode();
    if !one {
        return Err("the applied row parts from its writer's view".into());
    }
    let phase = |usage: &heap::Usage| {
        json!({
            "bytes an op": per(usage.allocated, count),
            "blocks an op": per(usage.blocks, count),
        })
    };
    let live = u64::try_from(applied.live).unwrap_or(0);
    let items = usize::try_from(n)?;
    let mut held: BTreeMap<&'static str, u64> = BTreeMap::new();
    let mut before = crate::HEAP.thread().live;
    other.shed(&mut |part| {
        let now = crate::HEAP.thread().live;
        *held.entry(part).or_insert(0) += u64::try_from(before - now).unwrap_or(0);
        before = now;
    });
    let parts: serde_json::Map<String, serde_json::Value> = held
        .into_iter()
        .map(|(part, bytes)| (part.to_owned(), json!(per(bytes, items))))
        .collect();
    let report = json!({
        "case": "reach",
        "n": n,
        "ops": count,
        "write": phase(&wrote),
        "settle": phase(&settled),
        "apply": phase(&applied),
        "live an item": per(live, items),
        "parts an item": parts,
    });
    println!("{report}");
    Ok(report)
}

fn body(text: &str) -> Value {
    Value::Object(Object::from([("body", Value::String(text.to_owned()))]))
}

/// The record of `case` written after another writer's item, replaced by its settled ops and a
/// delete in that item's text.
fn replaced(n: u64) -> Result<serde_json::Value, Fail> {
    let other = Writer::replica("reach other");
    let mut placing = Fold::new(kind(), Fold::TOP);
    let empty = placing.frontier();
    let ops = placing.write(
        None,
        (&other, 1),
        (&other, 0),
        &Value::Array(vec![body("q")]),
    );
    let placed = Row {
        writer: other,
        counter: 1,
        stamp: 1,
        frontier: empty,
        ops: ops.map_err(fail)?,
    };
    let mut fold = Fold::new(kind(), Fold::TOP);
    fold.apply(&placed).map_err(fail)?;
    let frontier = fold.frontier();
    let Value::Array(placed_items) = fold.value(None).map_err(fail)? else {
        return Err("the other writer's list".into());
    };
    let written = Value::Array(
        placed_items
            .into_iter()
            .chain((0..n).map(|at| body(&format!("{at:020}"))))
            .collect(),
    );
    let writer = Writer::replica("reach writer");
    let mut ops = fold
        .write(None, (&writer, 1), (&writer, 0), &written)
        .map_err(fail)?;
    let mut struck = Fold::new(kind(), Fold::TOP);
    struck.apply(&placed).map_err(fail)?;
    let item = struck
        .walk(&[], None)
        .first()
        .map(|placed| placed.id)
        .ok_or("the other writer's item")?;
    let delete = struck
        .author(
            None,
            (&writer, 2),
            (&writer, 0),
            &[Edit {
                path: vec![Step::Item(item), Step::Key("body".to_owned())],
                change: Change::Delete { rank: 0, len: 1 },
            }],
        )
        .map_err(fail)?;
    ops.extend(delete);
    let row = Row {
        writer,
        counter: 1,
        stamp: 1,
        frontier,
        ops,
    };
    let (usage, done) = crate::HEAP.measure(|| fold.replace(&writer, 1, Some(&row)));
    done.map_err(fail)?;
    let Value::Array(items) = fold.value(None).map_err(fail)? else {
        return Err("the replaced row's value is no list".into());
    };
    let bodies = |text: &str| {
        items
            .iter()
            .filter(|item| item.get("body") == Some(&Value::String(text.to_owned())))
            .count()
    };
    if bodies("") != 1 || bodies("q") != 0 {
        return Err("the replaced row's delete parts from its text".into());
    }
    let count = row.ops.len();
    let report = json!({
        "case": "reach replace",
        "n": n,
        "ops": count,
        "replace": {
            "bytes an op": per(usage.allocated, count),
            "blocks an op": per(usage.blocks, count),
        },
    });
    println!("{report}");
    Ok(report)
}

pub(crate) fn run(args: &[String]) -> Result<(), String> {
    let n: u64 = args
        .first()
        .and_then(|n| n.parse().ok())
        .ok_or("usage: bench-merge merge reach <n>")?;
    let mut small = case(n).map_err(|error| error.to_string())?;
    let mut large = case(n * 10).map_err(|error| error.to_string())?;
    small["replace"] = replaced(n).map_err(|error| error.to_string())?["replace"].take();
    large["replace"] = replaced(n * 10).map_err(|error| error.to_string())?["replace"].take();
    let mut grown = Vec::new();
    for phase in PHASES {
        for counter in ["bytes an op", "blocks an op"] {
            let at = |line: &serde_json::Value| line[phase][counter].as_f64().unwrap_or(0.0);
            let (from, to) = (at(&small), at(&large));
            if to > 3.0 * from.max(1.0) {
                grown.push(format!("{phase}.{counter} {from} -> {to}"));
            }
        }
    }
    println!("{}", json!({ "case": "reach", "grown": grown }));
    if grown.is_empty() {
        Ok(())
    } else {
        Err("a record's reach grows past a log factor an op".to_owned())
    }
}
