//! The fold's single-case checks: dependents, readings, cycles, sweeps, clears and crossings.

use super::super::apps::mutate;
use super::super::kinds::named;
use sequence::fold::{Fold, Form, Frontier, Op, PENDING, Row, Side, Work};
use sequence::{Change, Edit, Id, Kind, Step, Values, Writer};
use serde_json::json;
use std::collections::{HashMap, VecDeque};
use value::{Object, Value};

use super::{
    Fail, Folds, Oracle, Seats, Trace, hex, ids, key, less, nodes, object, outline, plain, schema,
};

pub(super) struct Standing {
    pub(in super::super) name: &'static str,
    pub(in super::super) held: Vec<Change>,
    pub(in super::super) replaced: Vec<Change>,
    pub(in super::super) on: Vec<Change>,
    pub(in super::super) then: Vec<Change>,
    pub(in super::super) reheld: u64,
}

pub(super) fn typed(rank: u32, text: &str) -> Change {
    Change::Insert {
        rank,
        text: text.to_owned(),
    }
}

pub(super) fn cut(rank: u32, len: u32) -> Change {
    Change::Delete { rank, len }
}

pub(super) fn marked(from: u32, to: u32) -> Change {
    Change::Mark {
        from,
        to,
        key: "b".to_owned(),
        value: Some(Value::Boolean(true)),
        covers: Vec::new(),
    }
}

/// docs/spec/fields/merge.yaml, Dependents
#[expect(clippy::too_many_lines, reason = "one table of what stands on a row")]
pub(super) fn dependents(out: Option<&String>) -> Result<bool, Fail> {
    let standings = [
        Standing {
            name: "a delete across an insert",
            held: vec![typed(2, "XX")],
            replaced: vec![typed(2, "XYZ")],
            on: vec![cut(1, 4)],
            then: Vec::new(),
            reheld: 1,
        },
        Standing {
            name: "a mark across an insert",
            held: vec![typed(2, "XX")],
            replaced: vec![typed(2, "XYZ")],
            on: vec![marked(1, 5)],
            then: Vec::new(),
            reheld: 1,
        },
        Standing {
            name: "a mark across a delete",
            held: vec![cut(2, 1)],
            replaced: vec![cut(1, 1)],
            on: vec![marked(0, 3)],
            then: Vec::new(),
            reheld: 0,
        },
        Standing {
            name: "a mark over what the answer deletes",
            held: vec![cut(2, 1)],
            replaced: vec![cut(1, 1)],
            on: vec![marked(0, 2)],
            then: Vec::new(),
            reheld: 0,
        },
        Standing {
            name: "a mark naming a delete, both across an insert",
            held: vec![typed(2, "XX")],
            replaced: vec![typed(2, "XYZ")],
            on: vec![cut(1, 4)],
            then: vec![marked(0, 2)],
            reheld: 1,
        },
        Standing {
            name: "a mark and a delete in one row across an insert",
            held: vec![typed(2, "XX")],
            replaced: vec![typed(2, "XYZ")],
            on: vec![marked(1, 5), cut(1, 4)],
            then: Vec::new(),
            reheld: 1,
        },
        Standing {
            name: "an insert on a minted scalar",
            held: vec![typed(2, "XX")],
            replaced: vec![typed(2, "XYZ")],
            on: vec![typed(3, "q")],
            then: Vec::new(),
            reheld: 2,
        },
        Standing {
            name: "a row that only knows",
            held: vec![typed(2, "XX")],
            replaced: vec![typed(2, "XYZ")],
            on: vec![typed(0, "q")],
            then: Vec::new(),
            reheld: 1,
        },
    ];
    let (other, writer) = (Writer::replica("fold other"), Writer::replica("fold own"));
    let edits = |changes: &[Change]| -> Vec<Edit> {
        changes
            .iter()
            .map(|change| Edit {
                path: vec![key("body")],
                change: change.clone(),
            })
            .collect()
    };
    let mut folds = Folds {
        all: (0..standings.len() * 2)
            .map(|_| Fold::new(schema(), Fold::TOP))
            .collect(),
        trace: out.map(|_| Trace::default()),
        seats: Seats::default(),
        seated: false,
        reads: Work::default(),
        read: 0,
        oracle: Oracle::default(),
    };
    let mut agreed = true;
    for (at, standing) in standings.iter().enumerate() {
        let (device, fresh) = (at * 2, at * 2 + 1);
        let mut origin = Fold::new(schema(), Fold::TOP);
        let ops = origin
            .author(
                None,
                (&other, 1),
                (&other, 1000),
                &edits(&[typed(0, "abcd")]),
            )
            .map_err(|error| format!("{error:?}"))?;
        let base = Row {
            writer: other,
            counter: 1,
            stamp: 1,
            frontier: Frontier::default(),
            ops,
        };
        let row =
            |changes: &[Change], counter: u64, clock: u64, on: &[&Row]| -> Result<Row, Fail> {
                let mut view = Fold::new(schema(), Fold::TOP);
                view.apply(&base).map_err(|error| format!("{error:?}"))?;
                for held in on {
                    view.hold(held).map_err(|error| format!("{error:?}"))?;
                }
                let frontier = view.frontier();
                let ops = view
                    .author(
                        Some(&frontier),
                        (&writer, counter),
                        (&writer, clock),
                        &edits(changes),
                    )
                    .map_err(|error| format!("{error:?}"))?;
                Ok(Row {
                    writer,
                    counter,
                    stamp: PENDING,
                    frontier,
                    ops,
                })
            };
        let held = row(&standing.held, 1, 1, &[])?;
        let replaced = row(&standing.replaced, 1, 1, &[])?;
        let on = row(&standing.on, 2, 50, &[&held])?;
        let then = (!standing.then.is_empty())
            .then(|| row(&standing.then, 3, 90, &[&held, &on]))
            .transpose()?;
        let mut ok = folds.apply(device, &base)
            && folds.hold(device, &held)
            && folds.hold(device, &on)
            && folds.apply(fresh, &base)
            && folds.hold(fresh, &replaced)
            && folds.hold(fresh, &on);
        if let Some(then) = &then {
            ok &= folds.hold(device, then) && folds.hold(fresh, then);
        }
        let before = folds.all[device].work;
        ok &= folds.replace(device, &writer, 1, Some(&replaced));
        let work = less(&folds.all[device].work, &before);
        let same = folds.value(device, None).encode() == folds.value(fresh, None).encode()
            && folds.all[device].shape() == folds.all[fresh].shape();
        let counted = work.reheld == standing.reheld;
        agreed &= ok && same && counted;
        println!(
            "{}",
            json!({
                "dependents": standing.name,
                "replaced": ok,
                "equal": same,
                "reheld": work.reheld,
                "counted": counted,
            })
        );
    }
    if let (Some(out), Some(trace)) = (out, folds.trace.take()) {
        let json = json!({
            "folds": standings.len() * 2,
            "writers": trace.writers.iter().map(|writer| hex(&writer.0)).collect::<Vec<_>>(),
            "rows": trace.rows,
            "events": trace.events,
        });
        std::fs::write(out, json.to_string())?;
    }
    Ok(agreed)
}

pub(super) fn scripted(
    kind: &Kind,
    known: &[&Row],
    dot: (Writer, u64, u64),
    mint: Option<Writer>,
    change: &dyn Fn(&mut Object),
) -> Result<Row, Fail> {
    let (writer, counter, stamp) = dot;
    let mut fold = Fold::new(kind.clone(), Fold::TOP);
    for row in known {
        fold.apply(row).map_err(|error| format!("{error:?}"))?;
    }
    let frontier = fold.frontier();
    let mut root = match fold.value(None) {
        Ok(Value::Object(root)) => root,
        _ => Object::new(),
    };
    change(&mut root);
    let (minter, clock) = mint.map_or((writer, counter * 1000 + 7), |minter| (minter, 0));
    let ops = fold
        .write(
            Some(&frontier),
            (&writer, counter),
            (&minter, clock),
            &Value::Object(root),
        )
        .map_err(|error| format!("{error:?}"))?;
    Ok(Row {
        writer,
        counter,
        stamp,
        frontier,
        ops,
    })
}

/// docs/spec/fields/merge.yaml, Ready
pub(super) fn readings() -> Result<bool, Fail> {
    let kind = schema();
    let (other, device) = (
        Writer::replica("fold reader other"),
        Writer::replica("fold reader own"),
    );
    let body = |text: &'static str| {
        move |root: &mut Object| {
            root.insert(
                "body",
                object(&[
                    ("marks", Value::Array(Vec::new())),
                    ("text", Value::String(text.to_owned())),
                ]),
            );
        }
    };
    let base = scripted(&kind, &[], (other, 1, 1), None, &|root| {
        root.insert("title", Value::String("o".to_owned()));
        body("ab")(root);
    })?;
    let held = scripted(&kind, &[&base], (device, 1, PENDING), None, &body("aXb"))?;
    let mut agreed = true;
    for (answer, mint) in [
        ("re-resolved", None),
        ("re-minted", Some(Writer::head(device, 1))),
    ] {
        let mut committed = scripted(&kind, &[&base], (device, 1, 3), mint, &body("abX"))?;
        committed.frontier = held.frontier.clone();
        let theirs = scripted(
            &kind,
            &[&base, &committed],
            (other, 2, 4),
            None,
            &body("abXY"),
        )?;
        let mut deployment = Fold::new(schema(), Fold::TOP);
        for row in [&base, &committed, &theirs] {
            deployment
                .apply(row)
                .map_err(|error| format!("{error:?}"))?;
        }
        let wanted = deployment
            .value(None)
            .map_err(|error| format!("{error:?}"))?;
        for order in [[device, other], [other, device]] {
            let mut fold = Fold::new(schema(), Fold::TOP);
            fold.apply(&base).map_err(|error| format!("{error:?}"))?;
            fold.hold(&held).map_err(|error| format!("{error:?}"))?;
            let mut log: VecDeque<&Row> = order
                .iter()
                .flat_map(|writer| {
                    [&committed, &theirs]
                        .into_iter()
                        .filter(move |row| row.writer == *writer)
                })
                .collect();
            let (mut errors, mut waits) = (Vec::new(), 0);
            while let Some(row) = log.pop_front() {
                if row.writer == device {
                    let mut answer = row.clone();
                    answer.stamp = PENDING;
                    if let Err(error) = fold.replace(&device, 1, Some(&answer)) {
                        errors.push(format!("replace {error:?}"));
                    }
                    if let Err(error) = fold.settle(&device, 1, row.stamp) {
                        errors.push(format!("settle {error:?}"));
                    }
                    continue;
                }
                match fold.apply(row) {
                    Ok(()) => {}
                    Err(sequence::Error::Missing(_)) if !log.is_empty() => {
                        waits += 1;
                        log.push_back(row);
                    }
                    Err(error) => errors.push(format!("apply {error:?}")),
                }
            }
            let value = fold.value(None).map_err(|error| format!("{error:?}"))?;
            let equal = value.encode() == wanted.encode() && errors.is_empty();
            agreed &= equal;
            println!(
                "{}",
                json!({
                    "reads": answer,
                    "first": if order[0] == device { "own" } else { "other" },
                    "waits": waits,
                    "errors": errors,
                    "equal": equal,
                })
            );
        }
    }
    Ok(agreed)
}

/// docs/spec/fields/conflicts.yaml, Cycle
#[expect(clippy::too_many_lines, reason = "one shape, moved k times")]
#[expect(
    clippy::cast_precision_loss,
    reason = "a ratio of counts far below 2^52"
)]
pub(super) fn cycled() -> Result<bool, Fail> {
    let fail = |error: sequence::Error| -> Fail { format!("{error:?}").into() };
    let kind = schema();
    let (mover, other) = (
        Writer::replica("fold cycled mover"),
        Writer::replica("fold cycled other"),
    );
    let step = |fold: &mut Fold, (writer, counter, stamp): (Writer, u64, u64), edit: Edit| {
        let frontier = fold.frontier();
        let ops = fold
            .author(
                Some(&frontier),
                (&writer, counter),
                (&writer, counter * 1000),
                &[edit],
            )
            .map_err(fail)?;
        fold.settle(&writer, counter, stamp).map_err(fail)?;
        Ok::<Row, Fail>(Row {
            writer,
            counter,
            stamp,
            frontier,
            ops,
        })
    };
    let node = |root: &mut Object| {
        let empty = || object(&[]);
        root.insert("nodes", Value::Array(vec![empty(), empty(), empty()]));
    };
    let mut rounds: Vec<f64> = Vec::new();
    for moves in [100u64, 1000] {
        let placed = scripted(&kind, &[], (other, 1, 1), None, &node)?;
        let mut theirs = Fold::new(kind.clone(), Fold::TOP);
        theirs.apply(&placed).map_err(fail)?;
        let tree = ids(theirs.value(None).map_err(fail)?.get("nodes"));
        let (a, b, d) = (tree[0], tree[1], tree[2]);
        let nodes = || vec![key("nodes")];
        let nested = step(
            &mut theirs,
            (other, 2, 2),
            Edit {
                path: nodes(),
                change: Change::Move {
                    from: None,
                    at: 1,
                    to: Some(a),
                    rank: 0,
                    id: b,
                },
            },
        )?;
        let mut mine = Fold::new(kind.clone(), Fold::TOP);
        mine.apply(&placed).map_err(fail)?;
        let mut head = Fold::new(kind.clone(), Fold::TOP);
        for row in [&placed, &nested] {
            head.apply(row).map_err(fail)?;
        }
        for counter in 1..=moves {
            let from = if counter == 1 {
                (None, 0)
            } else {
                (Some(b), 0)
            };
            let row = step(
                &mut mine,
                (mover, counter, 2 + counter),
                Edit {
                    path: nodes(),
                    change: Change::Move {
                        from: from.0,
                        at: from.1,
                        to: Some(b),
                        rank: 0,
                        id: a,
                    },
                },
            )?;
            head.apply(&row).map_err(fail)?;
            theirs.apply(&row).map_err(fail)?;
        }
        let before = head.work;
        for counter in 3..moves + 3 {
            let change = if counter % 2 == 1 {
                Change::Move {
                    from: None,
                    at: 1,
                    to: Some(b),
                    rank: 0,
                    id: d,
                }
            } else {
                Change::Move {
                    from: Some(b),
                    at: 0,
                    to: None,
                    rank: 1,
                    id: d,
                }
            };
            let row = step(
                &mut theirs,
                (other, counter, 2 + moves + counter),
                Edit {
                    path: nodes(),
                    change,
                },
            )?;
            head.apply(&row).map_err(fail)?;
        }
        let climbed = (head.work.climbed - before.climbed) as f64 / moves as f64;
        println!(
            "{}",
            json!({ "cycled": moves, "climbed": (climbed * 100.0).round() / 100.0, "redone": head.work.redone - before.redone })
        );
        rounds.push(climbed);
    }
    Ok(rounds[1] <= 3.0 * rounds[0].max(1.0))
}

/// docs/spec/fields/conflicts.yaml, Reflowed
pub(super) fn restood() -> Result<(), Fail> {
    let fail = |error: sequence::Error| -> Fail { format!("{error:?}").into() };
    let kind = schema();
    let (mover, other, late) = (
        Writer::replica("fold restood mover"),
        Writer::replica("fold restood other"),
        Writer::replica("fold restood late"),
    );
    let step = |fold: &mut Fold, (writer, counter, stamp): (Writer, u64, u64), edit: Edit| {
        let frontier = fold.frontier();
        let ops = fold
            .author(
                Some(&frontier),
                (&writer, counter),
                (&writer, counter * 1000),
                &[edit],
            )
            .map_err(fail)?;
        fold.settle(&writer, counter, stamp).map_err(fail)?;
        Ok::<Row, Fail>(Row {
            writer,
            counter,
            stamp,
            frontier,
            ops,
        })
    };
    let node = |root: &mut Object| {
        let empty = || object(&[]);
        root.insert("nodes", Value::Array(vec![empty(), empty(), empty()]));
    };
    let hop = |from: Option<Id>, at: u32, to: Option<Id>, rank: u32, id: Id| Edit {
        path: vec![key("nodes")],
        change: Change::Move {
            from,
            at,
            to,
            rank,
            id,
        },
    };
    let mut rounds: Vec<f64> = Vec::new();
    for moves in [100u64, 1000] {
        let placed = scripted(&kind, &[], (other, 1, 1), None, &node)?;
        let mut theirs = Fold::new(kind.clone(), Fold::TOP);
        theirs.apply(&placed).map_err(fail)?;
        let tree = ids(theirs.value(None).map_err(fail)?.get("nodes"));
        let (a, b, d) = (tree[0], tree[1], tree[2]);
        let nested = step(&mut theirs, (other, 2, 2), hop(None, 1, Some(a), 0, b))?;
        let shifted = step(
            &mut theirs,
            (late, 1, 10 * (moves / 2) + 5),
            hop(None, 1, Some(a), 1, d),
        )?;
        let mut mine = Fold::new(kind.clone(), Fold::TOP);
        mine.apply(&placed).map_err(fail)?;
        let mut head = Fold::new(kind.clone(), Fold::TOP);
        for row in [&placed, &nested] {
            head.apply(row).map_err(fail)?;
        }
        for counter in 1..=moves {
            let from = if counter == 1 { None } else { Some(b) };
            let row = step(
                &mut mine,
                (mover, counter, 10 * (counter + 1)),
                hop(from, 0, Some(b), 0, a),
            )?;
            head.apply(&row).map_err(fail)?;
        }
        let before = head.work;
        head.apply(&shifted).map_err(fail)?;
        let climbed = head.work.climbed - before.climbed;
        let redone = head.work.redone - before.redone;
        #[expect(clippy::cast_precision_loss, reason = "a report's ratio")]
        let per = climbed as f64 / moves as f64;
        println!(
            "{}",
            json!({ "restood": moves, "climbed": climbed, "redone": redone, "per": (per * 100.0).round() / 100.0 })
        );
        rounds.push(per);
    }
    println!(
        "{}",
        json!({ "restood": "a late move under a node moved k times", "grown": rounds[1] > 3.0 * rounds[0].max(1.0) })
    );
    Ok(())
}

/// docs/spec/fields/conflicts.yaml, Reflowed
pub(super) fn swept() -> Result<bool, Fail> {
    let fail = |error: sequence::Error| -> Fail { format!("{error:?}").into() };
    let kind = schema();
    let writers = [
        Writer::replica("fold swept a"),
        Writer::replica("fold swept b"),
        Writer::replica("fold swept c"),
    ];
    let builder = Writer::replica("fold swept builder");
    let placed = scripted(&kind, &[], (builder, 1, 1), None, &|root: &mut Object| {
        let empty = || object(&[]);
        root.insert("nodes", Value::Array(vec![empty(), empty(), empty()]));
    })?;
    let mut fold = Fold::new(kind, Fold::TOP);
    fold.apply(&placed).map_err(fail)?;
    let tree = ids(fold.value(None).map_err(fail)?.get("nodes"));
    let [x, y, z] = tree[..] else {
        return Err("three nodes".into());
    };
    let frontier = fold.frontier();
    let moves = [(1, x, 0, Some(y)), (0, y, 1, Some(x)), (2, z, 2, None)];
    for (writer, id, at, to) in moves {
        let edit = Edit {
            path: vec![key("nodes")],
            change: Change::Move {
                from: None,
                at,
                to,
                rank: 0,
                id,
            },
        };
        fold.author(
            Some(&frontier),
            (&writers[writer], 1),
            (&writers[writer], 1000),
            &[edit],
        )
        .map_err(fail)?;
    }
    let before = fold.work;
    for (writer, stamp) in [(1, 6), (2, 7), (0, 5)] {
        fold.settle(&writers[writer], 1, stamp).map_err(fail)?;
    }
    let (mut stood, mut children) = (Vec::new(), HashMap::new());
    nodes(
        outline(&fold.value(None).map_err(fail)?).as_ref(),
        None,
        &mut stood,
        &mut children,
    );
    let parent = |id: Id| stood.iter().find(|node| node.0 == id).map(|node| node.1);
    let agreed = fold.audit() && parent(x) == Some(None) && parent(y) == Some(Some(x));
    println!(
        "{}",
        json!({ "swept": "a cycle settled out of stamp order", "redone": fold.work.redone - before.redone, "climbed": fold.work.climbed - before.climbed, "agreed": agreed })
    );
    Ok(agreed)
}

/// docs/spec/fields/kinds.yaml, Unwritten
pub(super) fn cleared(out: Option<&String>) -> Result<bool, Fail> {
    let writer = Writer::replica("fold cleared cell");
    let mut folds = Folds {
        all: vec![Fold::new(schema(), Fold::TOP)],
        trace: out.map(|_| Trace::default()),
        seats: Seats::default(),
        seated: false,
        reads: Work::default(),
        read: 0,
        oracle: Oracle::default(),
    };
    let mut agreed = true;
    let cells = [
        object(&[("meta", object(&[("c", Value::Float64(1.0))]))]),
        object(&[("meta", object(&[]))]),
        object(&[(
            "meta",
            object(&[("c", Value::Float64(2.0)), ("n", Value::Float64(3.0))]),
        )]),
        object(&[("meta", object(&[("n", Value::Float64(3.0))]))]),
        object(&[("meta", object(&[]))]),
    ];
    for (counter, written) in (1..).zip(&cells) {
        let frontier = folds.all[0].frontier();
        let wrote = folds
            .write(0, &frontier, (&writer, counter, 100 * counter), written)
            .is_ok()
            && folds.settle(0, &writer, counter, counter);
        let read = folds.value(0, None);
        let equal = wrote && plain(&read).encode() == plain(written).encode();
        agreed &= equal;
        println!(
            "{}",
            json!({ "cleared": counter, "read": format!("{:?}", plain(&read)), "equal": equal })
        );
    }
    if let (Some(out), Some(trace)) = (out, folds.trace.take()) {
        let json = json!({
            "folds": 1,
            "writers": trace.writers.iter().map(|writer| hex(&writer.0)).collect::<Vec<_>>(),
            "rows": trace.rows,
            "events": trace.events,
        });
        std::fs::write(out, json.to_string())?;
    }
    Ok(agreed)
}

/// docs/spec/fields/log.yaml, Removed
pub(super) fn emptied(out: Option<&String>) -> Result<bool, Fail> {
    const CASES: [&str; 4] = ["unstated", "cleared", "removed", "standing"];
    let names = [
        "count", "set", "map", "text", "rich", "list", "tree", "doc", "ids", "optional",
    ];
    let mut kinds = Vec::new();
    let mut all = Vec::new();
    for name in &names {
        for _ in CASES {
            kinds.push(*name);
            all.push(Fold::new(named(name).ok_or("a root kind")?, Fold::TOP));
        }
    }
    let mut folds = Folds {
        all,
        trace: out.map(|_| Trace::default()),
        seats: Seats::default(),
        seated: false,
        reads: Work::default(),
        read: 0,
        oracle: Oracle::default(),
    };
    let writer = Writer::replica("fold emptied root");
    let mut agreed = true;
    for (at, name) in names.iter().enumerate() {
        let empty = named(name)
            .and_then(|kind| kind.empty())
            .ok_or("a root kind")?;
        let held = (0..64)
            .map(|seed| mutate(name, &empty, [seed, seed + 1, seed + 2, seed + 3]))
            .find(|value| !Values::same(value, &empty))
            .ok_or("a root kind's non-empty value")?;
        for (case, label) in CASES.into_iter().enumerate() {
            let fold = at * CASES.len() + case;
            let steps: Vec<&Value> = match label {
                "unstated" => vec![&empty],
                "cleared" => vec![&Value::Null, &empty],
                "removed" => vec![&held, &Value::Null, &empty],
                _ => vec![&held, &empty],
            };
            let mut cells = Vec::new();
            let mut wrote = true;
            for (counter, value) in (1..).zip(steps) {
                let frontier = folds.all[fold].frontier();
                let ops = folds.write(fold, &frontier, (&writer, counter, 100 * counter), value);
                wrote &= match ops {
                    Ok(ops) => {
                        cells.push(ops.iter().any(|op| {
                            op.path == Step::presence() && matches!(op.form, Form::Cell { .. })
                        }));
                        folds.settle(fold, &writer, counter, counter)
                    }
                    Err(_) => false,
                };
            }
            let read = folds.value(fold, None);
            let last = cells.last().copied().unwrap_or(false);
            let want = label != "standing";
            let equal = wrote && plain(&read).encode() == plain(&empty).encode();
            let ok = equal && last == want;
            agreed &= ok;
            println!(
                "{}",
                json!({ "emptied": name, "case": label, "cell": last, "equal": equal, "agreed": ok })
            );
        }
    }
    if let (Some(out), Some(trace)) = (out, folds.trace.take()) {
        let json = json!({
            "folds": names.len() * CASES.len(),
            "kinds": kinds,
            "writers": trace.writers.iter().map(|writer| hex(&writer.0)).collect::<Vec<_>>(),
            "rows": trace.rows,
            "events": trace.events,
        });
        std::fs::write(out, json.to_string())?;
    }
    Ok(agreed)
}

/// docs/spec/fields/merge.yaml, Ready: a row held out at a reopen returns behind its writer's
/// later row whose range encloses it, and renders as every other fold does.
#[expect(
    clippy::too_many_lines,
    reason = "one scripted reopen, live and replayed"
)]
pub(super) fn enclosed(out: Option<&String>) -> Result<bool, Fail> {
    let fail = |error: sequence::Error| -> Fail { format!("{error:?}").into() };
    let (other, gone, own) = (
        Writer::replica("fold enclosed other"),
        Writer::replica("fold enclosed gone"),
        Writer::replica("fold enclosed own"),
    );
    let body = |change: Change| {
        vec![Edit {
            path: vec![key("body")],
            change,
        }]
    };
    let mut scratch = Fold::new(schema(), Fold::TOP);
    let row = |scratch: &mut Fold, (writer, counter, stamp): (Writer, u64, u64), change: Change| {
        let frontier = scratch.frontier();
        let ops = scratch
            .author(
                Some(&frontier),
                (&writer, counter),
                (&writer, counter * 1000),
                &body(change),
            )
            .map_err(fail)?;
        scratch.settle(&writer, counter, stamp).map_err(fail)?;
        Ok::<Row, Fail>(Row {
            writer,
            counter,
            stamp,
            frontier,
            ops,
        })
    };
    let base = row(&mut scratch, (other, 1, 1), typed(0, "abcd"))?;
    let carried = row(&mut scratch, (gone, 1, 2), typed(2, "Z"))?;
    let mut folds = Folds {
        all: (0..3).map(|_| Fold::new(schema(), Fold::TOP)).collect(),
        trace: out.map(|_| Trace::default()),
        seats: Seats::default(),
        seated: false,
        reads: Work::default(),
        read: 0,
        oracle: Oracle::default(),
    };
    let (head, live, reopened) = (0, 1, 2);
    let mut agreed = folds.apply(live, &base) && folds.hold(live, &carried);
    let authored = |folds: &mut Folds, (counter, change): (u64, Change)| {
        let frontier = folds.all[live].frontier();
        let edits = body(change);
        let ops = folds
            .author(
                live,
                &frontier,
                (&own, counter),
                (&own, counter * 1000),
                &edits,
            )
            .ok()?;
        Some((
            Row {
                writer: own,
                counter,
                stamp: PENDING,
                frontier,
                ops,
            },
            edits,
        ))
    };
    let (Some((inside, edits)), Some((enclosing, _))) = (
        authored(&mut folds, (1, typed(3, "XX"))),
        authored(&mut folds, (2, cut(0, 7))),
    ) else {
        return Err("a device could not author".into());
    };
    agreed &= folds.apply(head, &base) && folds.spend(head, &gone, 1);
    let Ok(ops) = folds.author(head, &inside.frontier, (&own, 1), (&own, 1000), &edits) else {
        return Err("the head could not resolve the inside row".into());
    };
    let answer = Row {
        stamp: 3,
        ops,
        ..inside.clone()
    };
    agreed &= folds.settle(head, &own, 1, 3);
    agreed &= folds.hold(head, &enclosing) && folds.settle(head, &own, 2, 4);
    agreed &= folds.replace(live, &gone, 1, None) && folds.spend(live, &gone, 1);
    agreed &= folds.apply(reopened, &base)
        && folds.spend(reopened, &gone, 1)
        && folds.restore(reopened, &inside, &own)
        && folds.restore(reopened, &enclosing, &own)
        && folds.refold(reopened);
    let withheld = (
        folds.all[reopened].pending(&own, 1),
        folds.all[reopened].holds(&own, 1),
    );
    let mut values = Vec::new();
    for fold in [live, reopened] {
        agreed &= folds.replace(fold, &own, 1, Some(&answer));
        values.push(folds.value(fold, None).encode());
        agreed &= folds.settle(fold, &own, 1, 3) && folds.settle(fold, &own, 2, 4);
    }
    let answered = values[0] == values[1];
    let rendered = folds.value(head, None);
    let settled = [live, reopened]
        .iter()
        .all(|fold| folds.value(*fold, None).encode() == rendered.encode());
    let agreed = agreed && withheld == (true, false) && answered && settled;
    println!(
        "{}",
        json!({ "enclosed": "a row held out at a reopen, inside its writer's later delete", "withheld": [withheld.0, withheld.1], "answered": answered, "settled": settled, "read": format!("{:?}", plain(&rendered)), "agreed": agreed })
    );
    if let (Some(out), Some(trace)) = (out, folds.trace.take()) {
        let json = json!({
            "folds": 3,
            "writers": trace.writers.iter().map(|writer| hex(&writer.0)).collect::<Vec<_>>(),
            "rows": trace.rows,
            "events": trace.events,
        });
        std::fs::write(out, json.to_string())?;
    }
    Ok(agreed)
}

/// docs/spec/fields/conflicts.yaml, Seat
#[expect(clippy::too_many_lines, reason = "one scripted history")]
pub(super) fn inverted(out: Option<&String>) -> Result<bool, Fail> {
    let mut writers = [
        Writer::replica("fold inverted one"),
        Writer::replica("fold inverted two"),
    ];
    writers.sort();
    let [other, own] = writers;
    let id = |writer: Writer, clock: u64| Id { writer, clock };
    let (end, anchor, crossing) = (id(other, 1), id(other, 2), id(other, 3));
    let (origin, sibling, dependent) = (id(own, 1001), id(own, 1002), id(own, 1003));
    let row = |(writer, counter, stamp): (Writer, u64, u64),
               known: &[(Writer, u64)],
               (left, right, side, first): (Option<Id>, Option<Id>, Side, Id)| Row {
        writer,
        counter,
        stamp,
        frontier: Frontier::new(known.to_vec()),
        ops: vec![Op {
            path: vec![key("nodes")],
            form: Form::Place {
                parent: None,
                left,
                right,
                side,
                first,
                values: vec![Value::Object(Object::new())],
            },
        }],
    };
    let base = [
        row((other, 1, 1), &[], (None, None, Side::Right, end)),
        row(
            (other, 2, 2),
            &[(other, 1)],
            (None, Some(end), Side::Left, anchor),
        ),
    ];
    let crossed = row(
        (other, 3, 3),
        &[(other, 2)],
        (Some(anchor), Some(end), Side::Right, crossing),
    );
    let held = [
        row(
            (own, 1, PENDING),
            &[(other, 2)],
            (Some(anchor), Some(end), Side::Right, origin),
        ),
        row(
            (own, 2, PENDING),
            &[(other, 2), (own, 1)],
            (Some(end), None, Side::Right, sibling),
        ),
        row(
            (own, 3, PENDING),
            &[(other, 2), (own, 2)],
            (Some(anchor), Some(origin), Side::Right, dependent),
        ),
    ];
    let answers = [
        row(
            (own, 1, PENDING),
            &[(other, 2)],
            (None, Some(anchor), Side::Left, origin),
        ),
        row(
            (own, 2, PENDING),
            &[(other, 2), (own, 1)],
            (Some(anchor), Some(end), Side::Right, sibling),
        ),
        row(
            (own, 3, PENDING),
            &[(other, 2), (own, 2)],
            (Some(anchor), Some(end), Side::Right, dependent),
        ),
    ];
    let mut folds = Folds {
        all: vec![
            Fold::new(schema(), Fold::TOP),
            Fold::new(schema(), Fold::TOP),
        ],
        trace: out.map(|_| Trace::default()),
        seats: Seats::default(),
        seated: false,
        reads: Work::default(),
        read: 0,
        oracle: Oracle::default(),
    };
    let (device, fresh) = (0, 1);
    let mut agreed = true;
    for row in &base {
        agreed &= folds.apply(device, row) && folds.apply(fresh, row);
    }
    for row in &held {
        agreed &= folds.hold(device, row);
    }
    agreed &= folds.apply(device, &crossed) && folds.apply(fresh, &crossed);
    for (answer, stamp) in answers.iter().zip(4..) {
        agreed &= folds.replace(device, &own, answer.counter, Some(answer));
        agreed &= folds.apply(
            fresh,
            &Row {
                stamp,
                ..answer.clone()
            },
        );
    }
    for (answer, stamp) in answers.iter().zip(4..) {
        agreed &= folds.settle(device, &own, answer.counter, stamp);
    }
    let rendered = folds.value(fresh, None);
    let equal = folds.value(device, None).encode() == rendered.encode()
        && folds.all[device].shape() == folds.all[fresh].shape();
    let agreed = agreed && equal;
    println!(
        "{}",
        json!({ "inverted": "an answer that reseats a held row's right origin before its left", "equal": equal, "agreed": agreed })
    );
    if let (Some(out), Some(trace)) = (out, folds.trace.take()) {
        let json = json!({
            "folds": 2,
            "writers": trace.writers.iter().map(|writer| hex(&writer.0)).collect::<Vec<_>>(),
            "rows": trace.rows,
            "events": trace.events,
        });
        std::fs::write(out, json.to_string())?;
    }
    Ok(agreed)
}

/// docs/spec/fields/conflicts.yaml, Seat
pub(super) fn crossed(out: Option<&String>) -> Result<bool, Fail> {
    let kind = schema();
    let (base, one, two) = (
        Writer::replica("fold crossed base"),
        Writer::replica("fold crossed placer"),
        Writer::replica("fold crossed mover"),
    );
    let node = || object(&[]);
    let first = scripted(&kind, &[], (base, 1, 1), None, &|root| {
        root.insert(
            "nodes".to_owned(),
            Value::Array(vec![node(), node(), node()]),
        );
    })?;
    let nodes = |root: &Object| -> Vec<Value> {
        root.get("nodes")
            .and_then(Value::as_array)
            .unwrap_or_default()
            .to_vec()
    };
    let placed = scripted(&kind, &[&first], (one, 1, 2), None, &|root| {
        let mut held = nodes(root);
        held.insert(1, node());
        root.insert("nodes".to_owned(), Value::Array(held));
    })?;
    let moved = scripted(&kind, &[&first], (two, 1, 3), None, &|root| {
        let mut held = nodes(root);
        let origin = held.remove(1);
        held.insert(0, origin);
        root.insert("nodes".to_owned(), Value::Array(held));
    })?;
    let mut folds = Folds {
        all: vec![
            Fold::new(kind.clone(), Fold::TOP),
            Fold::new(kind, Fold::TOP),
        ],
        trace: out.map(|_| Trace::default()),
        seats: Seats::default(),
        seated: true,
        reads: Work::default(),
        read: 0,
        oracle: Oracle::default(),
    };
    let mut agreed = true;
    for (fold, rows) in [
        (0, [&first, &placed, &moved]),
        (1, [&first, &moved, &placed]),
    ] {
        for row in rows {
            agreed &= folds.apply(fold, row);
        }
    }
    let value = folds.value(0, None);
    let mut start = Fold::new(schema(), Fold::TOP);
    let made = start.apply(&first).is_ok();
    let three = ids(start
        .value(None)
        .ok()
        .as_ref()
        .and_then(|root| root.get("nodes")));
    let order = ids(value.get("nodes"));
    let fourth = order.iter().find(|id| !three.contains(id)).copied();
    let landed = made
        && three.len() == 3
        && fourth.is_some_and(|x| order == [three[1], three[0], x, three[2]]);
    let equal = value.encode() == folds.value(1, None).encode()
        && folds.all[0].shape() == folds.all[1].shape();
    let seated = folds.seats.checked > 0 && folds.seats.failed == 0;
    let agreed = agreed && equal && seated && landed;
    println!(
        "{}",
        json!({ "crossed": "a placement concurrent with a move of its right origin", "equal": equal, "landed": landed, "seats": format!("{}/{}", folds.seats.checked - folds.seats.failed, folds.seats.checked), "agreed": agreed })
    );
    if let (Some(out), Some(trace)) = (out, folds.trace.take()) {
        let json = json!({
            "folds": 2,
            "writers": trace.writers.iter().map(|writer| hex(&writer.0)).collect::<Vec<_>>(),
            "rows": trace.rows,
            "events": trace.events,
        });
        std::fs::write(out, json.to_string())?;
    }
    Ok(agreed)
}
