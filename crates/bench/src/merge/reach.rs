//! `reach <n>`: one record that writes a list of `n` items, each a map holding a text, from empty,
//! at `n` and ten times it, on the counting allocator: the writer's `write` and `settle`, and
//! another device's `apply` of the row as a reopen replays it. Each phase prints its bytes and
//! blocks allocated an op, and the live bytes an item the applied fold holds, by part. The record
//! reaches one text an item, so every phase is red when its bytes or blocks an op grow past three
//! times from `n` to `10n`.
use std::collections::BTreeMap;

use sequence::fold::{Fold, Row};
use sequence::{Kind, Writer};
use serde_json::json;
use value::{Object, Value};

use super::resident::{fail, per};

type Fail = Box<dyn std::error::Error>;

const PHASES: [&str; 3] = ["write", "settle", "apply"];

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

pub(crate) fn run(args: &[String]) -> Result<(), String> {
    let n: u64 = args
        .first()
        .and_then(|n| n.parse().ok())
        .ok_or("usage: bench merge reach <n>")?;
    let small = case(n).map_err(|error| error.to_string())?;
    let large = case(n * 10).map_err(|error| error.to_string())?;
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
