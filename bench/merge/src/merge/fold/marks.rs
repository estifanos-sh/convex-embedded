//! `fold marks [out.json]`: marks per range at the edges the review of the positional fold found,
//! each a fold of the trace both ports replay (docs/spec/fields/conflicts.yaml, Marks):
//!
//! - `lagged`: a seeded rich text two writers typed in runs, marked by a row whose frontier
//!   names the first writer's runs only in part: the mark covers exactly the scalars it saw;
//! - `nested`: a tree item placed with a rich field and marked by one record, at each depth up to
//!   the nesting bound: a record the fold admits leaves the field readable
//!   (docs/spec/runtime/limits/fields.yaml, Depth);
//! - `seeded`: a seed's mark overlaid whole by a later covered mark of its key, purged: the seed's
//!   mark is dropped (docs/spec/fields/merge.yaml, Purged).

use sequence::fold::{Fold, Frontier, Row, Work};
use sequence::{Change, Edit, Id, Kind, Step, Writer};
use serde_json::{Value as Json, json};
use value::{Object, Value};

use super::{Fail, Folds, Oracle, Seats, Trace, hex, key, object};

const DEPTHS: usize = 8;

fn at(path: &[Step], change: Change) -> Edit {
    Edit {
        path: path.to_vec(),
        change,
    }
}

fn bold(from: u32, to: u32, value: Value) -> Change {
    Change::Mark {
        from,
        to,
        key: "b".to_owned(),
        value: Some(value),
        covers: Vec::new(),
    }
}

fn typed(rank: u32, text: &str) -> Change {
    Change::Insert {
        rank,
        text: text.to_owned(),
    }
}

/// One record authored on `fold` at `frontier` and settled at `stamp`.
fn settled(
    fold: &mut Fold,
    frontier: &Frontier,
    (writer, counter, stamp): (Writer, u64, u64),
    edits: &[Edit],
) -> Result<Row, Fail> {
    let ops = fold
        .author(
            Some(frontier),
            (&writer, counter),
            (&writer, counter * 1000),
            edits,
        )
        .map_err(|error| format!("{error:?}"))?;
    fold.settle(&writer, counter, stamp)
        .map_err(|error| format!("{error:?}"))?;
    Ok(Row {
        writer,
        counter,
        stamp,
        frontier: frontier.clone(),
        ops,
    })
}

fn stretches(value: &Value) -> Vec<(f64, f64)> {
    value
        .get("marks")
        .and_then(Value::as_array)
        .unwrap_or_default()
        .iter()
        .filter_map(|mark| match (mark.get("from"), mark.get("to")) {
            (Some(Value::Float64(from)), Some(Value::Float64(to))) => Some((*from, *to)),
            _ => None,
        })
        .collect()
}

/// The two writers ordered by their bytes, as a seed's floor slots them.
fn pair(names: [&str; 2]) -> (Writer, Writer) {
    let [one, two] = names.map(Writer::replica);
    if one < two { (one, two) } else { (two, one) }
}

fn renew(folds: &mut Folds, fold: usize, kind: Kind, seed: &[u8]) -> Result<(), Fail> {
    folds.record(&|_| json!(["renew", fold, hex(seed)]));
    folds.all[fold] = Fold::decode(kind, Fold::TOP, seed).map_err(|error| format!("{error:?}"))?;
    Ok(())
}

/// docs/spec/fields/conflicts.yaml, Marks
fn lagged(folds: &mut Folds, fold: usize) -> Result<(bool, Json), Fail> {
    let (one, two) = pair(["fold marks lagged one", "fold marks lagged two"]);
    let reader = Writer::replica("fold marks lagged reader");
    let mut scratch = Fold::new(Kind::Rich, Fold::TOP);
    let mut stamp = 0;
    let mut typed_at = |scratch: &mut Fold, writer: Writer, counter: u64, rank: u32| {
        stamp += 1;
        let frontier = scratch.frontier();
        settled(
            scratch,
            &frontier,
            (writer, counter, stamp),
            &[at(&[], typed(rank, "x"))],
        )
        .map(|_| stamp)
    };
    for counter in 1..=5u32 {
        typed_at(&mut scratch, one, u64::from(counter), counter - 1)?;
    }
    for counter in 1..=3u32 {
        typed_at(&mut scratch, two, u64::from(counter), 4 + counter)?;
    }
    let early = scratch.frontier();
    let mut last = 0;
    for counter in 6..=20u32 {
        last = typed_at(&mut scratch, one, u64::from(counter), counter - 1)?;
    }
    let seed = scratch.encode().map_err(|error| format!("{error:?}"))?;
    let row = settled(
        &mut scratch,
        &early,
        (reader, 1, last + 1),
        &[at(&[], bold(0, 8, Value::Boolean(true)))],
    )?;
    renew(folds, fold, Kind::Rich, &seed)?;
    let applied = folds.apply(fold, &row);
    let value = folds
        .read(fold, None)
        .map_err(|error| format!("{error:?}"))?;
    let marked = stretches(&value);
    let agreed = applied && marked == [(0.0, 5.0), (20.0, 23.0)];
    Ok((
        agreed,
        json!({ "marked": format!("{marked:?}"), "agreed": agreed }),
    ))
}

/// docs/spec/runtime/limits/fields.yaml, Depth
fn nested(folds: &mut Folds, first: usize) -> (bool, Json) {
    let writer = Writer::replica("fold marks nested");
    let blocks = [key("blocks")];
    let deep = object(&[(
        "a",
        object(&[("b", object(&[("c", Value::Boolean(true))]))]),
    )]);
    let mut agreed = true;
    let mut outcomes = Vec::new();
    for depth in 0..DEPTHS {
        let fold = first + depth;
        let mut parent: Option<Id> = None;
        let mut counter = 0;
        let mut built = true;
        for _ in 0..depth {
            counter += 1;
            let frontier = folds.all[fold].frontier();
            let placed = folds.author(
                fold,
                &frontier,
                (&writer, counter),
                (&writer, counter * 1000),
                &[at(
                    &blocks,
                    Change::Place {
                        parent,
                        rank: 0,
                        values: vec![Value::Object(Object::new())],
                    },
                )],
            );
            built &= placed.is_ok() && folds.settle(fold, &writer, counter, counter);
            parent = Some(Id {
                writer,
                clock: counter * 1000,
            });
        }
        if !built {
            outcomes.push("unbuilt");
            continue;
        }
        counter += 1;
        let item = Id {
            writer,
            clock: counter * 1000,
        };
        let content = [key("blocks"), Step::Item(item), key("content")];
        let frontier = folds.all[fold].frontier();
        let authored = folds.author(
            fold,
            &frontier,
            (&writer, counter),
            (&writer, counter * 1000),
            &[
                at(
                    &blocks,
                    Change::Place {
                        parent,
                        rank: 0,
                        values: vec![Value::Object(Object::new())],
                    },
                ),
                at(&content, typed(0, "x")),
                at(&content, bold(0, 1, deep.clone())),
            ],
        );
        let outcome = match authored {
            Err(_) => "refused",
            Ok(_) if folds.read(fold, None).is_ok() => "admitted",
            Ok(_) => "unreadable",
        };
        agreed &= outcome != "unreadable";
        outcomes.push(outcome);
    }
    (agreed, json!({ "depths": outcomes, "agreed": agreed }))
}

/// docs/spec/fields/merge.yaml, Purged
fn seeded(folds: &mut Folds, fold: usize) -> Result<(bool, Json), Fail> {
    let writer = Writer::replica("fold marks seeded");
    let mut scratch = Fold::new(Kind::Rich, Fold::TOP);
    let frontier = scratch.frontier();
    settled(
        &mut scratch,
        &frontier,
        (writer, 1, 1),
        &[at(&[], typed(0, "abcdefghij"))],
    )?;
    let frontier = scratch.frontier();
    settled(
        &mut scratch,
        &frontier,
        (writer, 2, 2),
        &[at(&[], bold(0, 10, Value::Boolean(true)))],
    )?;
    let seed = scratch.encode().map_err(|error| format!("{error:?}"))?;
    renew(folds, fold, Kind::Rich, &seed)?;
    let before = folds.all[fold].marks();
    let frontier = folds.all[fold].frontier();
    let authored = folds
        .author(
            fold,
            &frontier,
            (&writer, 3),
            (&writer, 3000),
            &[at(&[], bold(0, 10, Value::Boolean(false)))],
        )
        .is_ok();
    let settled = folds.settle(fold, &writer, 3, 3);
    let floor = folds.all[fold].frontier();
    folds.purge(fold, &floor);
    let after = folds.all[fold].marks();
    let value = folds
        .read(fold, None)
        .map_err(|error| format!("{error:?}"))?;
    let agreed = authored && settled && after == 1 && stretches(&value) == [(0.0, 10.0)];
    Ok((
        agreed,
        json!({ "marks": [before, after], "agreed": agreed }),
    ))
}

pub(super) fn run(out: Option<&String>) -> Result<bool, Fail> {
    let kinds: Vec<&str> = ["rich", "rich"]
        .into_iter()
        .chain(std::iter::repeat_n("doc", DEPTHS))
        .collect();
    let mut folds = Folds {
        all: kinds
            .iter()
            .map(|kind| Fold::new(super::named(kind).unwrap_or(Kind::Rich), Fold::TOP))
            .collect(),
        trace: out.map(|_| Trace::default()),
        seats: Seats::default(),
        seated: false,
        reads: Work::default(),
        read: 0,
        oracle: Oracle::default(),
    };
    let mut agreed = true;
    for (name, (held, line)) in [
        ("lagged", lagged(&mut folds, 0)?),
        ("seeded", seeded(&mut folds, 1)?),
        ("nested", nested(&mut folds, 2)),
    ] {
        agreed &= held;
        println!("{}", json!({ "marks": name, "line": line }));
    }
    if let (Some(out), Some(trace)) = (out, folds.trace.take()) {
        let json = json!({
            "folds": kinds.len(),
            "kinds": kinds,
            "writers": trace.writers.iter().map(|writer| hex(&writer.0)).collect::<Vec<_>>(),
            "rows": trace.rows,
            "events": trace.events,
        });
        std::fs::write(out, json.to_string())?;
    }
    Ok(agreed)
}
