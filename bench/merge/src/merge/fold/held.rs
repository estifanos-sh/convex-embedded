//! Held-out, woken, carried and restored records, tombstones and deep kinds.

use sequence::fold::{Fold, Form, Frontier, Op, PENDING, Row, Work};
use sequence::{Change, Edit, Id, Kind, Step, Writer};
use serde_json::json;
use value::{Object, Value};

use super::{Fail, Folds, Oracle, Seats, Trace, cut, hex, ids, key, schema, scripted, typed};

/// docs/spec/fields/merge.yaml, Ready
#[expect(clippy::too_many_lines, reason = "two held-out tables")]
pub(super) fn heldout() -> Result<bool, Fail> {
    let fail = |error: sequence::Error| -> Fail { format!("{error:?}").into() };
    let (w, o) = (
        Writer::replica("fold held out w"),
        Writer::replica("fold held out o"),
    );
    let place = Edit {
        path: vec![key("items")],
        change: Change::Place {
            parent: None,
            rank: 0,
            values: vec![Value::Object(Object::new())],
        },
    };
    let cell = |name: &str, at: f64| Edit {
        path: vec![key("meta"), key(name)],
        change: Change::Cell {
            value: Value::Float64(at),
        },
    };
    let row = |scratch: &mut Fold, writer: Writer, counter: u64, edits: &[Edit]| {
        let frontier = scratch.frontier();
        let ops = scratch
            .author(
                Some(&frontier),
                (&writer, counter),
                (&writer, counter * 1000),
                edits,
            )
            .map_err(fail)?;
        scratch.settle(&writer, counter, counter).map_err(fail)?;
        Ok::<Row, Fail>(Row {
            writer,
            counter,
            stamp: counter,
            frontier,
            ops,
        })
    };
    let item = |scratch: &mut Fold| -> Result<Id, Fail> {
        ids(scratch.value(None).map_err(fail)?.get("items"))
            .first()
            .copied()
            .ok_or_else(|| "an item".into())
    };
    let count = |item: Id| Edit {
        path: vec![key("items"), Step::Item(item), key("n")],
        change: Change::Count { delta: 2 },
    };
    let state = |fold: &Fold, writer: &Writer, counter: u64| {
        (fold.pending(writer, counter), fold.holds(writer, counter))
    };
    let settled = |head: &mut Fold, row: &Row| -> Result<bool, Fail> {
        let (pending, folded) = state(head, &row.writer, row.counter);
        if pending && folded {
            return Ok(head.settle(&row.writer, row.counter, row.stamp).is_ok());
        }
        if pending {
            head.remove(&row.writer, row.counter).map_err(fail)?;
        }
        let applied = head.apply(row).is_ok();
        if !applied {
            head.spend(&row.writer, row.counter).map_err(fail)?;
        }
        Ok(applied)
    };
    let fresh = |rows: &[&Row], spent: &Row| -> Result<Value, Fail> {
        let mut fold = Fold::new(schema(), Fold::TOP);
        fold.spend(&spent.writer, spent.counter).map_err(fail)?;
        for row in rows {
            if fold.apply(row).is_err() {
                fold.spend(&row.writer, row.counter).map_err(fail)?;
            }
        }
        fold.value(None).map_err(fail)
    };

    let mut scratch = Fold::new(schema(), Fold::TOP);
    let w1 = row(&mut scratch, w, 1, std::slice::from_ref(&place))?;
    let placed = count(item(&mut scratch)?);
    let o1 = row(&mut scratch, o, 1, &[placed])?;
    let w2 = row(&mut scratch, w, 2, &[cell("c", 2.0)])?;
    let w3 = row(&mut scratch, w, 3, &[cell("c", 3.0)])?;
    let mut head = Fold::new(schema(), Fold::TOP);
    for held in [&w1, &o1, &w2] {
        head.hold(held).map_err(fail)?;
    }
    head.spend(&w, 1).map_err(fail)?;
    head.replace(&w, 1, None).map_err(fail)?;
    let knower = state(&head, &w, 2);
    head.spend(&o, 1).map_err(fail)?;
    let returned = state(&head, &w, 2);
    head.hold(&w3).map_err(fail)?;
    let refused = !settled(&mut head, &o1)?;
    let applied = settled(&mut head, &w2)? && settled(&mut head, &w3)?;
    let equal = head.value(None).map_err(fail)?.encode() == fresh(&[&o1, &w2, &w3], &w1)?.encode();
    let knows = knower == (true, false) && returned == (true, true) && refused && applied && equal;
    println!(
        "{}",
        json!({ "heldout": "a row knowing a held-out row", "knower": [knower.0, knower.1], "returned": [returned.0, returned.1], "refused": refused, "applied": applied, "equal": equal, "agreed": knows })
    );

    let mut scratch = Fold::new(schema(), Fold::TOP);
    let w1 = row(&mut scratch, w, 1, std::slice::from_ref(&place))?;
    let placed = count(item(&mut scratch)?);
    let w2 = row(&mut scratch, w, 2, &[placed])?;
    let w3 = row(&mut scratch, w, 3, &[cell("c", 3.0)])?;
    let w4 = row(&mut scratch, w, 4, &[cell("c", 4.0)])?;
    let mut head = Fold::new(schema(), Fold::TOP);
    for held in [&w1, &w2, &w3] {
        head.hold(held).map_err(fail)?;
    }
    head.spend(&w, 1).map_err(fail)?;
    head.replace(&w, 1, None).map_err(fail)?;
    let later = state(&head, &w, 3);
    head.hold(&w4).map_err(fail)?;
    let pushed = state(&head, &w, 4);
    let refused = !settled(&mut head, &w2)?;
    let returned = (state(&head, &w, 3), state(&head, &w, 4));
    let applied = settled(&mut head, &w3)? && settled(&mut head, &w4)?;
    let equal = head.value(None).map_err(fail)?.encode() == fresh(&[&w2, &w3, &w4], &w1)?.encode();
    let ordered = later == (true, false)
        && pushed == (true, false)
        && refused
        && returned == ((true, true), (true, true))
        && applied
        && equal;
    println!(
        "{}",
        json!({ "heldout": "a writer's rows after its held-out row", "later": [later.0, later.1], "pushed": [pushed.0, pushed.1], "refused": refused, "returned": [returned.0.1, returned.1.1], "applied": applied, "equal": equal, "agreed": ordered })
    );
    Ok(knows && ordered)
}

/// docs/spec/fields/merge.yaml, Withheld
pub(super) fn woken() -> Result<bool, Fail> {
    let fail = |error: sequence::Error| -> Fail { format!("{error:?}").into() };
    let (w, s) = (
        Writer::replica("fold woken w"),
        Writer::replica("fold woken s"),
    );
    let cell = |name: &str, at: f64| Edit {
        path: vec![key("meta"), key(name)],
        change: Change::Cell {
            value: Value::Float64(at),
        },
    };
    let row = |scratch: &mut Fold, counter: u64, edits: &[Edit]| {
        let frontier = scratch.frontier();
        let ops = scratch
            .author(Some(&frontier), (&w, counter), (&w, counter * 1000), edits)
            .map_err(fail)?;
        scratch.settle(&w, counter, counter).map_err(fail)?;
        Ok::<Row, Fail>(Row {
            writer: w,
            counter,
            stamp: counter,
            frontier,
            ops,
        })
    };
    let mut scratch = Fold::new(schema(), Fold::TOP);
    let w1 = row(
        &mut scratch,
        1,
        &[Edit {
            path: vec![key("items")],
            change: Change::Place {
                parent: None,
                rank: 0,
                values: vec![Value::Object(Object::new())],
            },
        }],
    )?;
    let item = ids(scratch.value(None).map_err(fail)?.get("items"))
        .first()
        .copied()
        .ok_or("an item")?;
    let w2 = row(
        &mut scratch,
        2,
        &[Edit {
            path: vec![key("items"), Step::Item(item), key("n")],
            change: Change::Count { delta: 2 },
        }],
    )?;
    let w3 = row(&mut scratch, 3, &[cell("c", 3.0)])?;
    let mut head = Fold::new(schema(), Fold::TOP);
    head.hold(&w1).map_err(fail)?;
    head.hold(&w2).map_err(fail)?;
    let frontier = head.frontier();
    let liked = Edit {
        path: vec![key("likes")],
        change: Change::Count { delta: 1 },
    };
    head.author(Some(&frontier), (&s, 1), (&s, 1000), &[liked])
        .map_err(fail)?;
    head.hold(&w3).map_err(fail)?;
    head.spend(&w, 1).map_err(fail)?;
    head.replace(&w, 1, None).map_err(fail)?;
    let state = |head: &Fold| (head.pending(&w, 3), head.holds(&w, 3));
    let withheld = state(&head);
    head.settle(&s, 1, 4).map_err(fail)?;
    let answered = state(&head);
    let agreed = withheld == (true, false) && answered == (true, true);
    println!(
        "{}",
        json!({ "woken": "a withheld row once what held it out is answered", "withheld": [withheld.0, withheld.1], "answered": [answered.0, answered.1], "agreed": agreed })
    );

    let mut head = Fold::new(schema(), Fold::TOP);
    for held in [&w1, &w2, &w3] {
        head.hold(held).map_err(fail)?;
    }
    head.spend(&w, 1).map_err(fail)?;
    head.replace(&w, 1, None).map_err(fail)?;
    head.remove(&w, 2).map_err(fail)?;
    let removed = state(&head);
    let refused = head.apply(&w2).is_err();
    head.spend(&w, 2).map_err(fail)?;
    let spent = state(&head);
    let ordered = removed == (true, false) && refused && spent == (true, true);
    println!(
        "{}",
        json!({ "woken": "a withheld row waits on its removed blocker's apply or spend", "removed": [removed.0, removed.1], "refused": refused, "spent": [spent.0, spent.1], "agreed": ordered })
    );
    Ok(agreed && ordered)
}

/// docs/spec/fields/merge.yaml, Withheld
pub(super) fn carried() -> Result<bool, Fail> {
    let fail = |error: sequence::Error| -> Fail { format!("{error:?}").into() };
    let (other, own, third) = (
        Writer::replica("fold carried other"),
        Writer::replica("fold carried own"),
        Writer::replica("fold carried third"),
    );
    let body = |change: Change| {
        vec![Edit {
            path: vec![key("body")],
            change,
        }]
    };
    let authored = |fold: &mut Fold, (writer, counter): (Writer, u64), change: Change| {
        let frontier = fold.frontier();
        let ops = fold
            .author(
                Some(&frontier),
                (&writer, counter),
                (&writer, counter * 1000),
                &body(change),
            )
            .map_err(fail)?;
        Ok::<Row, Fail>(Row {
            writer,
            counter,
            stamp: PENDING,
            frontier,
            ops,
        })
    };
    let mut origin = Fold::new(schema(), Fold::TOP);
    let mut base = authored(&mut origin, (other, 1), typed(0, "abcd"))?;
    base.stamp = 1;
    let mut view = Fold::new(schema(), Fold::TOP);
    view.apply(&base).map_err(fail)?;
    let w1 = authored(&mut view, (own, 1), typed(2, "XX"))?;
    let w2 = authored(&mut view, (own, 2), typed(3, "Y"))?;
    let mut x = authored(&mut view, (third, 1), typed(0, "Q"))?;
    x.stamp = 2;
    let mut device = Fold::new(schema(), Fold::TOP);
    device.apply(&base).map_err(fail)?;
    device.restore(&w1, &own).map_err(fail)?;
    device.restore(&w2, &own).map_err(fail)?;
    device.replace(&own, 1, None).map_err(fail)?;
    device.restore(&x, &own).map_err(fail)?;
    let state = |device: &Fold| (device.pending(&third, 1), device.holds(&third, 1));
    let withheld = state(&device);
    device.spend(&own, 2).map_err(fail)?;
    let spent = state(&device);
    let agreed = withheld == (true, false) && spent == (true, true);
    println!(
        "{}",
        json!({ "carried": "another writer's restored row naming its reader's held-out row", "withheld": [withheld.0, withheld.1], "spent": [spent.0, spent.1], "agreed": agreed })
    );
    Ok(agreed)
}

/// docs/spec/fields/merge.yaml, Replaced
pub(super) fn restored() -> Result<bool, Fail> {
    let fail = |error: sequence::Error| -> Fail { format!("{error:?}").into() };
    let (other, gone, own) = (
        Writer::replica("fold restored other"),
        Writer::replica("fold restored gone"),
        Writer::replica("fold restored own"),
    );
    let authored = |fold: &mut Fold, (writer, counter): (Writer, u64), changes: Vec<Change>| {
        let frontier = fold.frontier();
        let edits: Vec<Edit> = changes
            .into_iter()
            .map(|change| Edit {
                path: vec![key("body")],
                change,
            })
            .collect();
        let ops = fold
            .author(
                Some(&frontier),
                (&writer, counter),
                (&writer, counter * 1000),
                &edits,
            )
            .map_err(fail)?;
        Ok::<Row, Fail>(Row {
            writer,
            counter,
            stamp: PENDING,
            frontier,
            ops,
        })
    };
    let mut view = Fold::new(schema(), Fold::TOP);
    let mut base = authored(&mut view, (other, 1), vec![typed(0, "abcd")])?;
    base.stamp = 1;
    view.settle(&other, 1, 1).map_err(fail)?;
    let mut lost = authored(&mut view, (gone, 1), vec![typed(2, "Z")])?;
    lost.stamp = 2;
    view.settle(&gone, 1, 2).map_err(fail)?;
    let w1 = authored(&mut view, (own, 1), vec![typed(1, "XX"), cut(2, 3)])?;
    let mut device = Fold::new(schema(), Fold::TOP);
    device.apply(&base).map_err(fail)?;
    device.spend(&gone, 1).map_err(fail)?;
    let named = device.restore(&w1, &own).is_ok();
    let withheld = (device.pending(&own, 1), device.holds(&own, 1));
    let mut clashing = Fold::new(schema(), Fold::TOP);
    clashing.apply(&base).map_err(fail)?;
    let clash = Row {
        writer: own,
        counter: 1,
        stamp: PENDING,
        frontier: base.frontier.clone(),
        ops: base.ops.clone(),
    };
    let raised = clashing.restore(&clash, &own).is_err();
    let agreed = named && withheld == (true, false) && raised;
    println!(
        "{}",
        json!({ "restored": "an own row naming its own and a gone id, and one whose kind the field refuses", "named": named, "withheld": [withheld.0, withheld.1], "raised": raised, "agreed": agreed })
    );
    Ok(agreed)
}

/// An answer whose frontier names a held-out row holds its row out as a reopened fold does.
/// docs/spec/fields/merge.yaml, Withheld
#[expect(
    clippy::too_many_lines,
    reason = "one scripted history, held and authored"
)]
pub(super) fn outnamed(out: Option<&String>) -> Result<bool, Fail> {
    let fail = |error: sequence::Error| -> Fail { format!("{error:?}").into() };
    let (other, gone, holder, own) = (
        Writer::replica("fold outnamed other"),
        Writer::replica("fold outnamed gone"),
        Writer::replica("fold outnamed holder"),
        Writer::replica("fold outnamed own"),
    );
    let row = |scratch: &mut Fold, (writer, counter, stamp): (Writer, u64, u64), change: Change| {
        let frontier = scratch.frontier();
        let ops = scratch
            .author(
                Some(&frontier),
                (&writer, counter),
                (&writer, counter * 1000),
                &[Edit {
                    path: vec![key("body")],
                    change,
                }],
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
    let mut named = Fold::new(schema(), Fold::TOP);
    let base = row(&mut named, (other, 1, 1), typed(0, "abcd"))?;
    let lost = row(&mut named, (gone, 1, 2), typed(2, "Z"))?;
    let behind = row(&mut named, (gone, 2, 3), typed(3, "Y"))?;
    let mut apart = Fold::new(schema(), Fold::TOP);
    apart.apply(&base).map_err(fail)?;
    let carried = row(&mut apart, (holder, 1, 4), typed(0, "Q"))?;
    let answer = Row {
        frontier: named.frontier(),
        ..carried.clone()
    };
    let mut folds = Folds {
        all: (0..4).map(|_| Fold::new(schema(), Fold::TOP)).collect(),
        trace: out.map(|_| Trace::default()),
        seats: Seats::default(),
        seated: false,
        reads: Work::default(),
        read: 0,
        oracle: Oracle::default(),
    };
    let mut agreed = true;
    for authored in [false, true] {
        let (reader, live, reopened) = if authored {
            (holder, 2, 3)
        } else {
            (own, 0, 1)
        };
        let mut ok = folds.apply(live, &base);
        if authored {
            let edits = [Edit {
                path: vec![key("body")],
                change: typed(0, "Q"),
            }];
            let ops = folds
                .author(
                    live,
                    &carried.frontier,
                    (&holder, 1),
                    (&holder, 1000),
                    &edits,
                )
                .map_err(fail)?;
            ok &= ops == carried.ops;
        } else {
            ok &= folds.hold(live, &carried);
        }
        ok &= folds.hold(live, &lost)
            && folds.hold(live, &behind)
            && folds.replace(live, &gone, 1, None)
            && folds.spend(live, &gone, 1);
        let held = folds.all[live].pending(&gone, 2) && !folds.all[live].holds(&gone, 2);
        ok &= folds.replace(live, &holder, 1, Some(&answer))
            && folds.apply(reopened, &base)
            && folds.spend(reopened, &gone, 1)
            && folds.restore(reopened, &behind, &reader)
            && folds.restore(reopened, &answer, &reader)
            && folds.refold(reopened);
        let withheld = [live, reopened]
            .map(|fold| folds.all[fold].pending(&holder, 1) && !folds.all[fold].holds(&holder, 1));
        let equal = folds.value(live, None).encode() == folds.value(reopened, None).encode();
        let ok = ok && held && withheld == [!authored; 2] && equal;
        agreed &= ok;
        println!(
            "{}",
            json!({ "outnamed": "an answer whose frontier names a held-out row, then a reopen", "authored": authored, "held": held, "withheld": withheld, "equal": equal, "agreed": ok })
        );
    }
    if let (Some(path), Some(trace)) = (out, folds.trace.take()) {
        let json = json!({
            "folds": 4,
            "writers": trace.writers.iter().map(|writer| hex(&writer.0)).collect::<Vec<_>>(),
            "rows": trace.rows,
            "events": trace.events,
        });
        std::fs::write(path, json.to_string())?;
    }
    Ok(agreed)
}

/// docs/spec/fields/kinds.yaml, Commands
pub(super) fn crowded() -> bool {
    let writer = Writer::replica("fold crowded");
    let tags = (0..300)
        .map(|at| Value::String(format!("tag {at}")))
        .collect();
    let written = object(&[("tags", Value::Array(tags))]);
    let mut fold = Fold::new(schema(), Fold::TOP);
    let edits = fold.write(None, (&writer, 1), (&writer, 1), &written);
    let compiled = edits.as_ref().map_or_default(Vec::len);
    let agreed = compiled > 256;
    println!("{}", json!({ "crowded": compiled, "agreed": agreed }));
    agreed
}

/// docs/spec/fields/merge.yaml, Seed
pub(super) fn tombstone() -> Result<bool, Fail> {
    let fail = |error: sequence::Error| -> Fail { format!("{error:?}").into() };
    let (w, v) = (
        Writer::replica("fold tombstone w"),
        Writer::replica("fold tombstone v"),
    );
    let mut plain = Fold::new(schema(), Fold::TOP);
    let row = |fold: &mut Fold, writer: Writer, counter: u64, edits: &[Edit]| {
        let frontier = fold.frontier();
        let ops = fold
            .author(
                Some(&frontier),
                (&writer, counter),
                (&writer, counter * 1000),
                edits,
            )
            .map_err(fail)?;
        fold.settle(&writer, counter, counter).map_err(fail)?;
        Ok::<Vec<Op>, Fail>(ops)
    };
    let objects = vec![Value::Object(Object::new()), Value::Object(Object::new())];
    row(
        &mut plain,
        w,
        1,
        &[Edit {
            path: vec![key("items")],
            change: Change::Place {
                parent: None,
                rank: 0,
                values: objects,
            },
        }],
    )?;
    let first = ids(plain.value(None).map_err(fail)?.get("items"))
        .first()
        .copied()
        .ok_or("an item")?;
    let moved = |at: u32, rank: u32| Edit {
        path: vec![key("items")],
        change: Change::Move {
            from: None,
            at,
            to: None,
            rank,
            id: first,
        },
    };
    let tomb = row(&mut plain, w, 2, &[moved(0, 1)])?
        .iter()
        .find_map(|op| match &op.form {
            Form::Move { key, .. } => Some(*key),
            _ => None,
        })
        .ok_or("a move")?;
    row(&mut plain, w, 3, &[moved(1, 0)])?;
    let mut seeded =
        Fold::decode(schema(), Fold::TOP, &plain.encode().map_err(fail)?).map_err(fail)?;
    let mut scratch = Fold::new(schema(), Fold::TOP);
    let mut ops = row(
        &mut scratch,
        v,
        1,
        &[Edit {
            path: vec![key("items")],
            change: Change::Place {
                parent: None,
                rank: 0,
                values: vec![Value::Object(Object::new())],
            },
        }],
    )?;
    if let Some(Form::Place { first: minted, .. }) = ops.first_mut().map(|op| &mut op.form) {
        *minted = tomb;
    }
    let minting = Row {
        writer: v,
        counter: 1,
        stamp: 4,
        frontier: plain.frontier(),
        ops,
    };
    let refused = (
        plain.apply(&minting).is_err(),
        seeded.apply(&minting).is_err(),
    );
    let agreed = refused == (true, true);
    println!(
        "{}",
        json!({ "tombstone": "a minted id equal to a moved item's old key", "refused": [refused.0, refused.1], "agreed": agreed })
    );
    Ok(agreed)
}

/// docs/spec/fields/kinds.yaml, Unwritten
pub(super) fn nested() -> bool {
    const DEPTH: usize = 3;
    const TEXT: usize = 200;
    let writer = Writer::replica("fold nested");
    let mut kind = Kind::Map(vec![("t".to_owned(), Kind::Text)]);
    let mut written = object(&[("t", Value::String("x".repeat(TEXT)))]);
    for name in ["c", "b", "a"].into_iter().take(DEPTH) {
        kind = Kind::Map(vec![(name.to_owned(), kind)]);
        written = object(&[(name, written)]);
    }
    let mut fold = Fold::new(kind, Fold::TOP);
    let wrote = fold
        .write(None, (&writer, 1), (&writer, 1), &written)
        .is_ok();
    let before = fold.work.rendered;
    let value = fold.value(Some(&Frontier::default()));
    let rendered = fold.work.rendered - before;
    let agreed = wrote
        && value.is_ok_and(|value| value == Value::Object(Object::new()))
        && rendered <= TEXT as u64;
    println!(
        "{}",
        json!({ "nested": DEPTH, "text": TEXT, "rendered": rendered, "agreed": agreed })
    );
    agreed
}

/// docs/spec/runtime/limits/fields.yaml, Depth: a tree's nodes stand at one nesting however tall
/// the tree, so a chain far past Convex's 16 levels is written, moved and read whole.
pub(super) fn deepest() -> Result<bool, Fail> {
    let tree = || Kind::Tree(Box::new(Kind::Map(Vec::new())));
    let top = deep(tree(), None, 64, Fold::TOP)?;
    let mapped = deep(schema(), Some("nodes"), 64, Fold::TOP)?;
    let routed = deep(tree(), None, 64, Fold::TOP + 1)?;
    Ok(top && mapped && routed)
}

pub(super) fn deep(
    kind: Kind,
    under: Option<&str>,
    levels: usize,
    level: usize,
) -> Result<bool, Fail> {
    let fail = |error: sequence::Error| -> Fail { format!("{error:?}").into() };
    let writer = Writer::replica("fold deepest");
    let empty = || object(&[]);
    let nodes = Value::Array((0..levels).map(|_| empty()).collect());
    let (written, path) = match under {
        Some(name) => (object(&[(name, nodes)]), vec![key(name)]),
        None => (nodes, Vec::new()),
    };
    let mut fold = Fold::new(kind, level);
    fold.write(None, (&writer, 1), (&writer, 7), &written)
        .map_err(fail)?;
    fold.settle(&writer, 1, 1).map_err(fail)?;
    let flat = fold.value(None).map_err(fail)?;
    let tree = ids(under.map_or(Some(&flat), |name| flat.get(name)));
    let mut counter = 1;
    let mut moved = 0;
    for pair in tree.windows(2) {
        counter += 1;
        let frontier = fold.frontier();
        let hopped = fold.author(
            Some(&frontier),
            (&writer, counter),
            (&writer, counter * 1000),
            &[Edit {
                path: path.clone(),
                change: Change::Move {
                    from: None,
                    at: 1,
                    to: Some(pair[0]),
                    rank: 0,
                    id: pair[1],
                },
            }],
        );
        if hopped.is_ok() {
            fold.settle(&writer, counter, counter).map_err(fail)?;
            moved += 1;
        }
    }
    let chained = fold.value(None).map_err(fail)?;
    let read = under.map_or(Some(&chained), |name| chained.get(name));
    let parented = matches!(read, Some(Value::Array(nodes)) if nodes.len() == levels
    && nodes.iter().zip(&tree).enumerate().all(|(at, (node, id))| {
        node.get("_id") == Some(&Value::String(id.text()))
            && node.get("parent")
                == at.checked_sub(1).and_then(|above| tree.get(above)).map(|above| Value::String(above.text())).as_ref()
    }));
    let nesting = (flat.nesting(), chained.nesting());
    let agreed = moved == levels - 1 && parented && nesting.0 == nesting.1;
    println!(
        "{}",
        json!({ "deepest": levels, "under": under, "level": level, "moved": moved, "parented": parented, "nesting": [nesting.0, nesting.1], "agreed": agreed })
    );
    Ok(agreed)
}

/// docs/spec/fields/merge.yaml, Seed
#[expect(clippy::too_many_lines, reason = "one table of retired rows")]
pub(super) fn retirings() -> Result<bool, Fail> {
    let kind = schema();
    let fail = |error: sequence::Error| -> Fail { format!("{error:?}").into() };
    let (author, device) = (
        Writer::replica("fold retire author"),
        Writer::replica("fold retire device"),
    );
    let node = |id: Option<&Id>, children: Vec<Value>| {
        let mut out = Object::new();
        if let Some(id) = id {
            out.insert("_id", Value::String(id.text()));
        }
        out.insert("children", Value::Array(children));
        Value::Object(out)
    };
    let placed = scripted(&kind, &[], (author, 1, 1), None, &|root| {
        root.insert(
            "items",
            Value::Array(vec![object(&[("n", Value::Float64(1.0))])]),
        );
        root.insert(
            "nodes",
            crate::nested::flat(&Value::Array(vec![
                node(None, Vec::new()),
                node(None, Vec::new()),
            ])),
        );
    })?;
    let mut seen = Fold::new(kind.clone(), Fold::TOP);
    seen.apply(&placed).map_err(fail)?;
    let value = seen.value(None).map_err(fail)?;
    let (item, tree) = (ids(value.get("items"))[0], ids(value.get("nodes")));
    let (parent, child) = (tree[0], tree[1]);
    let nested = scripted(&kind, &[&placed], (author, 2, 2), None, &|root| {
        root.insert(
            "nodes",
            crate::nested::flat(&Value::Array(vec![node(
                Some(&parent),
                vec![node(Some(&child), Vec::new())],
            )])),
        );
    })?;
    let retired = scripted(&kind, &[&placed, &nested], (author, 3, 3), None, &|root| {
        root.insert("items", Value::Array(Vec::new()));
        root.insert("nodes", Value::Array(Vec::new()));
    })?;
    let floor = [&placed, &nested, &retired];
    let cases = [
        (
            "an edit of a retracted item",
            Edit {
                path: vec![key("items"), Step::Item(item), key("n")],
                change: Change::Count { delta: 1 },
            },
        ),
        (
            "a move of a node hidden under a retracted one",
            Edit {
                path: vec![key("nodes")],
                change: Change::Move {
                    from: Some(parent),
                    at: 0,
                    to: None,
                    rank: 0,
                    id: child,
                },
            },
        ),
    ];
    let mut agreed = true;
    for (case, edit) in cases {
        let mut head = Fold::new(kind.clone(), Fold::TOP);
        for row in floor {
            head.apply(row).map_err(fail)?;
        }
        let at = head.frontier();
        let snapshot = head.encode().map_err(fail)?;
        let ops = head.author(
            Some(&at),
            (&device, 1),
            (&device, 7),
            std::slice::from_ref(&edit),
        );
        let row = match ops {
            Ok(ops) => Row {
                writer: device,
                counter: 1,
                stamp: 4,
                frontier: at,
                ops,
            },
            Err(error) => {
                println!(
                    "{}",
                    json!({ "retired": case, "resolved": format!("{error:?}") })
                );
                continue;
            }
        };
        let mut seeded = Fold::decode(kind.clone(), Fold::TOP, &snapshot).map_err(fail)?;
        let mut head = Fold::new(kind.clone(), Fold::TOP);
        for row in floor {
            head.apply(row).map_err(fail)?;
        }
        let replayed = head.apply(&row).map_err(|error| format!("{error:?}"));
        let folded = seeded.apply(&row).map_err(|error| format!("{error:?}"));
        let (wanted, loaded) = (
            head.value(None).map_err(fail)?,
            seeded.value(None).map_err(fail)?,
        );
        let equal = replayed.is_ok() && folded.is_ok() && wanted.encode() == loaded.encode();
        agreed &= equal;
        println!(
            "{}",
            json!({
                "retired": case,
                "ops": row.ops.len(),
                "snapshot": snapshot.len(),
                "replayed": format!("{replayed:?}"),
                "seeded": format!("{folded:?}"),
                "equal": equal,
            })
        );
    }
    let mut floored = Fold::new(kind.clone(), Fold::TOP);
    for row in floor {
        floored.apply(row).map_err(fail)?;
    }
    let mut seeded =
        Fold::decode(kind.clone(), Fold::TOP, &floored.encode().map_err(fail)?).map_err(fail)?;
    let tied = scripted(&kind, &floor, (device, 1, retired.stamp), None, &|root| {
        root.insert("title", Value::String("tied".to_owned()));
    })?;
    let refused = seeded.apply(&tied).is_err();
    agreed &= refused;
    println!(
        "{}",
        json!({ "retired": "a row at the floor's stamp", "refused": refused })
    );
    Ok(agreed)
}

/// docs/spec/fields/merge.yaml, Unheld
pub(super) fn unheld(
    fold: &Fold,
    writer: &Writer,
    counter: u64,
    frontier: &Frontier,
) -> Vec<(Writer, u64)> {
    let folded = fold.frontier();
    let out = |writer: &Writer, counter: u64| {
        fold.pending(writer, counter) && !fold.holds(writer, counter)
    };
    let mut spent: Vec<(Writer, u64)> = (folded.get(writer) + 1..counter)
        .filter(|counter| out(writer, *counter))
        .map(|counter| (*writer, counter))
        .collect();
    for (named, through) in frontier.entries() {
        if named != writer {
            spent.extend(
                (folded.get(named) + 1..=*through)
                    .filter(|counter| out(named, *counter))
                    .map(|counter| (*named, counter)),
            );
        }
    }
    spent
}

pub(super) fn waited(
    fold: &mut Fold,
    queue: &mut Vec<(&Row, bool)>,
) -> Result<(), sequence::Error> {
    let mut at = 0;
    while at < queue.len() {
        let (row, applied) = queue[at];
        if queue[..at]
            .iter()
            .all(|(held, _)| held.writer != row.writer)
            && fold.ready(row)
        {
            queue.remove(at);
            for (writer, counter) in unheld(fold, &row.writer, row.counter, &row.frontier) {
                fold.spend(&writer, counter)?;
            }
            let held = if applied {
                fold.apply(row).is_ok()
            } else {
                fold.hold(row).is_ok()
            };
            if !held {
                fold.spend(&row.writer, row.counter)?;
            }
            at = 0;
        } else {
            at += 1;
        }
    }
    Ok(())
}

pub(super) fn object(fields: &[(&str, Value)]) -> Value {
    let mut out = Object::new();
    for (name, value) in fields {
        out.insert(*name, value.clone());
    }
    Value::Object(out)
}
